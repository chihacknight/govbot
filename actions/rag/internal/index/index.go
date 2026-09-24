// Package index is a hand-written inverted index for BM25 search over
// govbot's chunked bill text — no third-party search engine. At the
// corpus's current size (~500K chunks), a term->postings map fits
// comfortably in memory; see the design notes in the project plan for why
// this was chosen over a library like Bleve for the lexical half
// specifically (Bleve's own Search() computes its own relevance score
// internally, which would make hand-written BM25 not actually true).
package index

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/gob"
	"encoding/hex"
	"fmt"
	"os"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
)

// Kind distinguishes what a Doc's Body actually contains, since one bill
// contributes two different kinds of document to the index (see build.go):
// its own identity (id, title, jurisdiction, session) and its text
// passages. Both are scored by the same BM25 (internal/search/bm25.go) —
// Kind exists so a caller can tell which one matched, not so scoring
// treats them differently.
type Kind string

const (
	// KindPassage is a chunk of a bill's actual text — what every Doc was,
	// before identity docs existed.
	KindPassage Kind = "passage"
	// KindIdentity is the one synthetic per-bill document holding a bill's
	// id, title, jurisdiction, and session — see chunk.Identity.Header.
	// It exists so a query like "HB0002" or a bill's own title can score
	// well on a short, focused document instead of only ever competing
	// against much longer passage text.
	KindIdentity Kind = "identity"
)

// Doc is one indexed document: everything needed to both score it
// (WordCount, for BM25's length normalization) and cite it once it's been
// retrieved. Most Docs are chunks of a bill's text (Kind == KindPassage);
// each bill also contributes exactly one KindIdentity Doc (see build.go).
type Doc struct {
	ID           int
	Kind         Kind
	BillID       string
	Jurisdiction string
	Session      string
	Title        string
	Section      string
	Repository   string // e.g. "wy-legislation"
	Commit       string
	Path         string // absolute path to the *_extracted.txt this chunk's text came from
	Body         string // the chunk's own text, for snippets and citation verification
	WordCount    int
}

// EmbedText is the text a document is turned into a vector from.
//
// A passage is its identity header (bill id, title, jurisdiction, session,
// section) followed by its body, so a chunk found on its own still says what
// bill it came from; this is the same text as chunk.Chunk.Text. An identity
// document is just its header, which is already its whole Body.
//
// It lives here, next to Doc, so the code that builds vectors and any code that
// later re-derives them can never disagree about what was embedded.
func (d Doc) EmbedText() string {
	if d.Kind == KindIdentity {
		return d.Body
	}
	id := chunk.Identity{BillID: d.BillID, Title: d.Title, Jurisdiction: d.Jurisdiction, Session: d.Session}
	return id.Header(d.Section) + "\n\n" + d.Body
}

// Posting is one (document, term-frequency) pair in a term's postings
// list — how many times that term appears in that specific document.
type Posting struct {
	DocID int
	Freq  int
}

// Index holds the postings lists and the corpus-wide statistics BM25
// needs (N, AvgDocLen). It holds data only — no ranking logic; that's
// internal/search/bm25.go, which reads an Index but never mutates one.
type Index struct {
	Postings  map[string][]Posting
	Docs      []Doc
	N         int
	AvgDocLen float64
}

// New returns an empty Index ready for AddDoc calls.
func New() *Index {
	return &Index{Postings: make(map[string][]Posting)}
}

// AddDoc records doc's postings from its pre-tokenized terms and appends
// it to the index. It assigns doc.ID itself — overwriting whatever the
// caller set — so ID always matches the document's position in Docs,
// which the postings lists depend on.
//
// terms is passed in rather than tokenized here so callers can reuse one
// tokenizer (internal/tokenize.Tokenize) for both indexing and querying —
// see that function's doc comment for why the two must never drift apart.
func (idx *Index) AddDoc(doc Doc, terms []string) {
	doc.ID = len(idx.Docs)

	freq := make(map[string]int, len(terms))
	for _, term := range terms {
		freq[term]++
	}
	for term, f := range freq {
		idx.Postings[term] = append(idx.Postings[term], Posting{DocID: doc.ID, Freq: f})
	}
	idx.Docs = append(idx.Docs, doc)
}

// Finalize computes corpus-wide statistics from the documents added so
// far. Must be called once, after every AddDoc and before any scoring —
// BM25's length normalization needs AvgDocLen for the whole corpus, not a
// running partial average that would shift as more documents arrive.
func (idx *Index) Finalize() {
	idx.N = len(idx.Docs)
	if idx.N == 0 {
		idx.AvgDocLen = 0
		return
	}
	total := 0
	for _, d := range idx.Docs {
		total += d.WordCount
	}
	idx.AvgDocLen = float64(total) / float64(idx.N)
}

// Save persists the index with encoding/gob — no schema to design, and
// this file is always rebuilt from source text rather than hand-edited, so
// a Go-version-coupled binary format is an acceptable tradeoff.
func (idx *Index) Save(path string) error {
	f, err := os.Create(path)
	if err != nil {
		return fmt.Errorf("creating %s: %w", path, err)
	}
	defer f.Close()
	if err := gob.NewEncoder(f).Encode(idx); err != nil {
		return fmt.Errorf("encoding index: %w", err)
	}
	return nil
}

// Load reads an index previously written by Save.
func Load(path string) (*Index, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, fmt.Errorf("opening %s: %w", path, err)
	}
	defer f.Close()

	var idx Index
	if err := gob.NewDecoder(f).Decode(&idx); err != nil {
		return nil, fmt.Errorf("decoding %s: %w", path, err)
	}
	return &idx, nil
}

// Fingerprint identifies this index's documents: their kind, identity, section,
// title, and text, in order. A vector store built from the index records it,
// because the vectors are keyed by document number. Rebuild the index with
// different chunking or cleaning and the numbers shift or the text changes,
// and every old vector would describe the wrong document.
//
// Path, Commit, and Repository are left out on purpose. They change when the
// corpus is cloned somewhere else or updated, without changing any document's
// text, and must not make good vectors look stale.
func (idx *Index) Fingerprint() string {
	h := sha256.New()
	var n [8]byte
	field := func(s string) { // length-prefixed, so ("ab","c") and ("a","bc") differ
		binary.LittleEndian.PutUint64(n[:], uint64(len(s)))
		h.Write(n[:])
		h.Write([]byte(s))
	}
	binary.LittleEndian.PutUint64(n[:], uint64(len(idx.Docs)))
	h.Write(n[:])
	for _, d := range idx.Docs {
		field(string(d.Kind))
		field(d.Jurisdiction)
		field(d.Session)
		field(d.BillID)
		field(d.Section)
		field(d.Title)
		field(d.Body)
	}
	return hex.EncodeToString(h.Sum(nil))
}
