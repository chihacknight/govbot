// Package hybrid answers a question with two searches at once, exact-word (BM25)
// and meaning-based (dense), and merges their rankings by Reciprocal Rank Fusion.
//
// Each method covers the other's blind spot. Measured on the real corpus, BM25
// finds a bill by its identifier every time and dense almost never (recall 1.000
// vs 0.094), while dense finds bills by meaning where BM25 mostly cannot.
package hybrid

import (
	"context"
	"fmt"
	"strconv"
	"sync"

	"github.com/chihacknight/govbot/actions/rag/internal/dense"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

// Granularity is what gets fused: individual documents, or whole bills.
type Granularity string

const (
	// DocLevel fuses the two rankings of chunks by document number. It is the
	// standard form of RRF, and returns a bill more than once if several of its
	// chunks rank well.
	DocLevel Granularity = "doc"

	// BillLevel first reduces each ranking to bills, each at the position of its
	// best chunk, then fuses those. A bill has around thirty chunks, so BM25's
	// best chunk and the dense search's best chunk of the same bill are usually
	// different documents; fusing chunks would not notice that the two methods
	// agree about the bill. Results are one passage per bill.
	BillLevel Granularity = "bill"
)

// DefaultDepth is how many documents each method contributes to the fusion.
const DefaultDepth = 1000

// Options configures a Searcher. Zero values mean defaults.
type Options struct {
	// K is the RRF smoothing constant; zero or less means search.DefaultRRFK.
	K int

	// Depth is how many documents each method contributes. A query for more
	// results than Depth raises it to that many.
	Depth int

	// Granularity is DocLevel (the default) or BillLevel.
	Granularity Granularity

	// DenseWeight scales the dense search's vote against BM25's, which counts as 1.
	// Zero or less means 1, plain RRF. See search.FuseRRFWeighted for why a weight
	// is a blunt tool.
	DenseWeight float64

	// NoIdentifierShortcut sends bill identifiers through the fusion like any
	// other query. By default an identifier is answered directly, before any
	// ranking, because plain fusion can demote an exact match: see
	// TestFuseRRF_PlainFusionCanDemoteAnExactMatch. The switch exists to measure
	// how much that shortcut is worth.
	NoIdentifierShortcut bool
}

// Recommended is the configuration the eval favored: RRF at k=60, fusing whole
// bills, with the dense search's vote counting double.
//
// Measured on il+usa+wy+ca (nDCG@10; see docs/design.md, Phase 6):
//
//	                          plain RRF (w=1)   recommended (w=2)   best single method
//	title, 300 queries            0.990              0.979            0.988  (BM25)
//	Gold A topic, 24              0.521              0.536            0.529  (dense)
//	Gold A paraphrase, 15         0.064              0.094            0.134  (dense)
//
// It is a compromise, not a win everywhere: it is close to the best method on
// every kind of question rather than the best on any. The weight trades exact-word
// questions against paraphrases, so the right value depends on what people
// actually ask, which the hand-written Gold B set is meant to answer and does not
// yet, being unlabeled. The values were chosen on the same queries they are
// reported on, so the numbers above are mildly optimistic.
func Recommended() Options {
	return Options{K: search.DefaultRRFK, Granularity: BillLevel, DenseWeight: 2}
}

func (o Options) withDefaults() Options {
	if o.K <= 0 {
		o.K = search.DefaultRRFK
	}
	if o.Depth <= 0 {
		o.Depth = DefaultDepth
	}
	if o.Granularity == "" {
		o.Granularity = DocLevel
	}
	if o.DenseWeight <= 0 {
		o.DenseWeight = 1
	}
	return o
}

// Searcher runs hybrid queries.
type Searcher struct {
	idx   *index.Index
	dense *dense.Searcher
	opts  Options
	cache *cache
}

// New returns a Searcher over idx, using ds for the meaning-based half.
func New(idx *index.Index, ds *dense.Searcher, opts Options) *Searcher {
	return &Searcher{idx: idx, dense: ds, opts: opts.withDefaults(), cache: &cache{m: map[string]*rankings{}}}
}

// With returns a Searcher with different options that shares this one's saved
// rankings. Trying several values of K over the same queries then embeds each
// query once instead of once per value.
func (s *Searcher) With(opts Options) *Searcher {
	return &Searcher{idx: s.idx, dense: s.dense, opts: opts.withDefaults(), cache: s.cache}
}

// rankings are the two methods' answers to one query, before fusion.
type rankings struct {
	bm25     []search.DocScore
	dense    []vector.Hit
	queryCut bool
}

type cache struct {
	mu sync.Mutex
	m  map[string]*rankings
}

func (s *Searcher) rankings(ctx context.Context, text string, depth int) (*rankings, error) {
	key := strconv.Itoa(depth) + "|" + text
	s.cache.mu.Lock()
	r, ok := s.cache.m[key]
	s.cache.mu.Unlock()
	if ok {
		return r, nil
	}

	r = &rankings{bm25: search.RankBM25(s.idx, text)}
	if len(r.bm25) > depth {
		r.bm25 = r.bm25[:depth]
	}
	var err error
	r.dense, r.queryCut, err = s.dense.Rank(ctx, text, depth)
	if err != nil {
		return nil, err
	}

	s.cache.mu.Lock()
	s.cache.m[key] = r
	s.cache.mu.Unlock()
	return r, nil
}

// Query returns the limit best documents by fusion of BM25 and dense rankings,
// with Mode "hybrid". If the dense half fails (say the embedding server is down)
// the query fails; quietly returning BM25 alone would make a broken setup look
// like a working one.
func (s *Searcher) Query(ctx context.Context, text string, limit int) (search.Response, error) {
	o := s.opts
	if limit <= 0 {
		limit = dense.DefaultLimit
	}
	if !o.NoIdentifierShortcut {
		if resp, ok := search.IdentifierMatch(s.idx, text, limit); ok {
			return resp, nil
		}
	}

	depth := o.Depth
	if limit > depth {
		depth = limit
	}
	r, err := s.rankings(ctx, text, depth)
	if err != nil {
		return search.Response{}, err
	}

	bm25Score := make(map[int]float64, len(r.bm25))
	bm25Keys := make([]string, len(r.bm25))
	for i, d := range r.bm25 {
		bm25Score[d.DocID] = d.Score
		bm25Keys[i] = strconv.Itoa(d.DocID)
	}
	denseScore := make(map[int]float64, len(r.dense))
	denseKeys := make([]string, len(r.dense))
	for i, h := range r.dense {
		denseScore[h.DocID] = float64(h.Score)
		denseKeys[i] = strconv.Itoa(h.DocID)
	}

	// List order matters: on a tie the first list wins, so BM25 goes first.
	weights := []float64{1, o.DenseWeight}
	docFused, err := search.FuseRRFWeighted([][]string{bm25Keys, denseKeys}, weights, o.K)
	if err != nil {
		return search.Response{}, err
	}

	type pick struct {
		docID int
		rrf   float64
	}
	var picks []pick
	switch o.Granularity {
	case BillLevel:
		billFused, err := search.FuseRRFWeighted([][]string{s.billOrder(bm25Keys), s.billOrder(denseKeys)}, weights, o.K)
		if err != nil {
			return search.Response{}, err
		}
		// A bill is shown by its best document: the first of its documents in the
		// document-level fusion, which is best first.
		best := map[string]int{}
		for _, f := range docFused {
			id, _ := strconv.Atoi(f.Key)
			if _, seen := best[s.billKey(id)]; !seen {
				best[s.billKey(id)] = id
			}
		}
		for _, f := range billFused {
			picks = append(picks, pick{best[f.Key], f.Score})
		}
	default:
		for _, f := range docFused {
			id, _ := strconv.Atoi(f.Key)
			picks = append(picks, pick{id, f.Score})
		}
	}

	total := len(picks)
	if len(picks) > limit {
		picks = picks[:limit]
	}
	results := make([]search.Result, 0, len(picks))
	for _, p := range picks {
		doc := s.idx.Docs[p.docID]
		rrf := p.rrf
		res := search.Result{
			BillID:       doc.BillID,
			Jurisdiction: doc.Jurisdiction,
			Session:      doc.Session,
			Title:        doc.Title,
			Section:      doc.Section,
			Snippet:      snippet(doc.Body, 240),
			Scores:       search.Scores{BM25: bm25Score[p.docID], RRF: &rrf},
			Repository:   doc.Repository,
			Commit:       doc.Commit,
			Path:         doc.Path,
			Kind:         doc.Kind,
		}
		if d, ok := denseScore[p.docID]; ok {
			res.Scores.Dense = &d // absent means the dense search did not rank this document
		}
		results = append(results, res)
	}

	k := o.K
	caveats := append([]string{
		fmt.Sprintf("Hybrid: BM25 and dense rankings fused by Reciprocal Rank Fusion (k=%d, dense weight %g, %s level, top %d of each).", k, o.DenseWeight, o.Granularity, depth),
		"Amendments are excluded from the index; only each bill's authoritative version is indexed.",
	}, s.dense.Caveats(r.queryCut)...)

	return search.Response{
		Query:      search.QueryEcho{Text: text, Mode: "hybrid", RRFK: &k},
		Results:    results,
		Truncation: search.Truncation{Returned: len(results), TotalMatching: total, Limit: limit},
		Caveats:    caveats,
	}, nil
}

func (s *Searcher) billKey(docID int) string {
	d := s.idx.Docs[docID]
	return d.Jurisdiction + "/" + d.Session + "/" + d.BillID
}

// billOrder reduces a ranking of document numbers to the bills they belong to,
// each at the position of its best document.
func (s *Searcher) billOrder(docKeys []string) []string {
	seen := map[string]bool{}
	var bills []string
	for _, k := range docKeys {
		id, _ := strconv.Atoi(k)
		b := s.billKey(id)
		if !seen[b] {
			seen[b] = true
			bills = append(bills, b)
		}
	}
	return bills
}

func snippet(s string, maxRunes int) string {
	r := []rune(s)
	if len(r) <= maxRunes {
		return s
	}
	return string(r[:maxRunes]) + "…"
}
