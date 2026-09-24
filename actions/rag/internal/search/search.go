package search

import (
	"fmt"
	"regexp"
	"sort"
	"strings"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
)

// Result is one ranked, cited passage — the project plan's §8 JSON shape,
// kept stable across phases: Dense and Scores.RRF stay present but null
// until Phase 5-6 actually compute them, so this shape never changes out
// from under a caller (a future MCP server, or a person's own script)
// once it exists.
type Result struct {
	BillID       string     `json:"bill_id"`
	Jurisdiction string     `json:"jurisdiction"`
	Session      string     `json:"session"`
	Title        string     `json:"title"`
	Section      string     `json:"section"`
	Snippet      string     `json:"snippet"`
	Scores       Scores     `json:"scores"`
	Repository   string     `json:"repository"`
	Commit       string     `json:"commit"`
	Path         string     `json:"path"`
	Kind         index.Kind `json:"kind"` // "identity" or "passage" — see index.Doc.Kind
}

// Scores holds every ranking signal a result carries. Dense and RRF are
// pointers specifically so they marshal to JSON null (not 0.0, which would
// look like a real, poor score) until Phase 5-6 fill them in.
type Scores struct {
	BM25  float64  `json:"bm25"`
	Dense *float64 `json:"dense"`
	RRF   *float64 `json:"rrf"`
}

// Response is the top-level shape `govbot-rag search` prints.
type Response struct {
	Query      QueryEcho  `json:"query"`
	Results    []Result   `json:"results"`
	Truncation Truncation `json:"truncation"`
	Caveats    []string   `json:"caveats,omitempty"`
}

// QueryEcho reports back what was actually run, so the response is
// self-describing without needing the original request alongside it.
type QueryEcho struct {
	Text string `json:"text"`
	Mode string `json:"mode"`
	RRFK *int   `json:"rrf_k"`
}

// Truncation reports what was cut, per PR #122's rule that "no results"
// must never be silently confused with "there were results, but only the
// first few are shown."
type Truncation struct {
	Returned      int `json:"returned"`
	TotalMatching int `json:"total_matching"`
	Limit         int `json:"limit"`
}

const snippetMaxRunes = 240

// Query either (a) returns every chunk of a bill whose identifier exactly
// matches queryText, if one does, (b) returns every chunk of a bill whose
// identifier is found as a substring of queryText (see
// extractIdentifierCandidates — "show me HB0002" still resolves this way),
// or (c) tokenizes queryText with the same tokenizer the index was built
// with, scores every matching document with BM25 (including each bill's
// own identity document — see internal/index/build.go), and returns the
// top limit results in ranked order.
//
// Identifier lookup is a separate path, not folded into BM25 scoring — a
// real design point found by testing this end to end, not assumed up
// front. A well-cleaned bill's own identifier is often *removed* from its
// own body text as repeated page furniture: verified on Wyoming's HB0002,
// whose "BILL NO. HB0002" running page header is exactly the kind of thing
// Clean() (internal/corpus) is supposed to strip, and does. So free-text
// search over cleaned body text cannot reliably find a bill by its own ID
// — and worse, it can surface a coincidental match instead: Illinois's HB2
// happens to contain the literal string "HB0002" in its own ILGA.GOV page
// header (that jurisdiction's own zero-padding convention, unrelated to
// Wyoming's real bill of that name), so a body-text search for "HB0002"
// returned HB2, not HB0002. This mirrors govbot's own existing CLI, where
// `--identifier` is a separate field match from `--text` free-text search,
// not part of it.
func Query(idx *index.Index, queryText string, limit int) Response {
	if resp, ok := IdentifierMatch(idx, queryText, limit); ok {
		return resp
	}

	ranked := RankBM25(idx, queryText)

	total := len(ranked)
	if limit > 0 && len(ranked) > limit {
		ranked = ranked[:limit]
	}

	results := make([]Result, 0, len(ranked))
	for _, r := range ranked {
		doc := idx.Docs[r.DocID]
		results = append(results, Result{
			BillID:       doc.BillID,
			Jurisdiction: doc.Jurisdiction,
			Session:      doc.Session,
			Title:        doc.Title,
			Section:      doc.Section,
			Snippet:      truncateSnippet(doc.Body, snippetMaxRunes),
			Scores:       Scores{BM25: r.Score},
			Repository:   doc.Repository,
			Commit:       doc.Commit,
			Path:         doc.Path,
			Kind:         doc.Kind,
		})
	}

	return Response{
		Query:   QueryEcho{Text: queryText, Mode: "bm25"},
		Results: results,
		Truncation: Truncation{
			Returned:      len(results),
			TotalMatching: total,
			Limit:         limit,
		},
		Caveats: []string{
			"Amendments are excluded from the index; only each bill's authoritative version is indexed.",
		},
	}
}

// IdentifierMatch answers a query that names a bill: either the whole query is a
// bill identifier, or an identifier-shaped substring of it ("show me HB0002")
// matches a bill in the index. It returns that bill's chunks with Mode
// "identifier", and false when the query names no bill, in which case the caller
// ranks by words or meaning instead. Query calls this first; a hybrid search does
// too, so an exact identifier is never at the mercy of a fusion of rankings.
func IdentifierMatch(idx *index.Index, queryText string, limit int) (Response, bool) {
	if results, total, ok := matchByIdentifier(idx, queryText, limit); ok {
		return Response{
			Query:      QueryEcho{Text: queryText, Mode: "identifier"},
			Results:    results,
			Truncation: Truncation{Returned: len(results), TotalMatching: total, Limit: limit},
			Caveats:    []string{"Matched by bill identifier, not free-text relevance."},
		}, true
	}

	// The whole query isn't an identifier — but a phrase around one might be
	// ("show me HB0002"). Try every id-shaped substring found in the query,
	// in the order they appear. This is what makes bill-id search work in a
	// real sentence, not only a bare id typed alone — see
	// extractIdentifierCandidates's doc comment.
	for _, candidate := range extractIdentifierCandidates(queryText) {
		results, total, ok := matchByIdentifier(idx, candidate, limit)
		if !ok {
			continue
		}
		return Response{
			Query:      QueryEcho{Text: queryText, Mode: "identifier"},
			Results:    results,
			Truncation: Truncation{Returned: len(results), TotalMatching: total, Limit: limit},
			Caveats: []string{
				fmt.Sprintf("Matched %q as a bill identifier found in the query, not free-text relevance.", candidate),
			},
		}, true
	}
	return Response{}, false
}

// DocScore is one document and its BM25 score.
type DocScore struct {
	DocID int
	Score float64
}

// RankBM25 scores every document containing at least one query term and returns
// them best first. Equal scores order by document number, so the ranking is the
// same on every run. It does no identifier lookup; that is Query's job. It is
// exported so a second ranker can be fused with this one (see FuseRRF).
func RankBM25(idx *index.Index, queryText string) []DocScore {
	scores := Score(idx, tokenize.Tokenize(queryText), DefaultParams)
	ranked := make([]DocScore, 0, len(scores))
	for id, s := range scores {
		ranked = append(ranked, DocScore{id, s})
	}
	sort.Slice(ranked, func(i, j int) bool {
		if ranked[i].Score != ranked[j].Score {
			return ranked[i].Score > ranked[j].Score
		}
		return ranked[i].DocID < ranked[j].DocID // stable tiebreak: deterministic output for equal scores
	})
	return ranked
}

// matchByIdentifier returns every chunk of the bill whose identifier
// exactly equals queryText (case- and whitespace-insensitive), in
// original document order — idx.Docs is already in that order, since
// internal/index.AddDoc appends sequentially and internal/index.Build
// processes one bill's chunks fully before moving to the next.
//
// Deliberately not fuzzy: this normalizes case and whitespace only, never
// leading zeros. Wyoming's own identifier is genuinely "HB0002" and
// Illinois's is genuinely "HB2" for a *different* bill — collapsing those
// would conflate two unrelated bills from two different states, the exact
// mistake this function exists to avoid.
//
// The matching bill's own KindIdentity doc is deliberately excluded here:
// once a bill is identified by id, the caller wants that bill's actual
// text, and the identity doc is just the header text repeated (its
// Body equals what Title already reports on every other result) — mixing
// it in among real chunks would be noise, not an answer.
func matchByIdentifier(idx *index.Index, queryText string, limit int) (results []Result, total int, matched bool) {
	normalized := normalizeIdentifier(queryText)
	if normalized == "" {
		return nil, 0, false
	}

	var docs []index.Doc
	for _, doc := range idx.Docs {
		if doc.Kind == index.KindIdentity {
			continue
		}
		if normalizeIdentifier(doc.BillID) == normalized {
			docs = append(docs, doc)
		}
	}
	if len(docs) == 0 {
		return nil, 0, false
	}

	docs = interleaveByBill(docs)
	total = len(docs)
	if limit > 0 && len(docs) > limit {
		docs = docs[:limit]
	}
	results = make([]Result, 0, len(docs))
	for _, doc := range docs {
		results = append(results, Result{
			BillID:       doc.BillID,
			Jurisdiction: doc.Jurisdiction,
			Session:      doc.Session,
			Title:        doc.Title,
			Section:      doc.Section,
			Snippet:      truncateSnippet(doc.Body, snippetMaxRunes),
			// BM25 left at its zero value: no relevance score was computed
			// for a direct identifier match. Query.Mode is "identifier",
			// distinguishing this from a real (possibly low) BM25 score.
			Scores:     Scores{},
			Repository: doc.Repository,
			Commit:     doc.Commit,
			Path:       doc.Path,
			Kind:       doc.Kind,
		})
	}
	return results, total, true
}

// identifierPattern matches a bill-id shape anywhere in a string: 1-8
// letters (a chamber/type prefix, e.g. "HB", "SB", "HR", "HJR", and the
// federal "HJRES" and "SCONRES"), an optional space, then 1-6 digits (the
// bill number) — e.g. "HB0002", "SB575", "HR 1", "HJRES 5".
//
// The letter cap was 4 at first, chosen to keep ordinary words like
// "chapter" from looking like ids. Measured against real federal ids, that
// was wrong: "HJRES" (5) and "SCONRES" (7) are real bill types and the cap
// silently missed them. The cap now only bounds the work, and the real
// protection is the existence check, not the shape: this pattern is a
// necessary condition, and matchByIdentifier still requires the candidate to
// equal some bill's identifier before it is ever treated as an id lookup, so
// "chapter 13" produces a candidate that simply matches nothing and the query
// falls through to BM25. The cost of a wrongly-shaped candidate is one wasted
// lookup (a linear scan, see matchByIdentifier), never a wrong answer.
var identifierPattern = regexp.MustCompile(`(?i)\b([A-Za-z]{1,8})\s?(\d{1,6})\b`)

// extractIdentifierCandidates returns every id-shaped substring found
// anywhere in queryText, in the order they appear — so "show me HB0002"
// yields ["HB0002"], letting Query recognize a bill id embedded in an
// ordinary sentence, not only a query that is nothing but the id. Found
// during Phase 3 testing: without this, "show me HB0002" fell straight to
// BM25 and returned Illinois's HB2 (see matchByIdentifier's doc comment).
func extractIdentifierCandidates(queryText string) []string {
	return identifierPattern.FindAllString(queryText, -1)
}

// interleaveByBill reorders chunks so that when an identifier names several
// bills, they alternate: bill A's first chunk, bill B's first chunk, A's
// second, and so on. Each bill keeps its own document order. With a single
// bill this is the identity.
//
// Without it, one very large bill hides the others behind any limit.
// Measured on the real corpus: "SB105" is both a California bill with 797
// chunks and an Illinois bill with 33; in document order the first Illinois
// chunk is result number 797, so a default --limit 20 (and the eval's
// 500-chunk window) showed only California and never revealed that a second
// bill existed.
func interleaveByBill(docs []index.Doc) []index.Doc {
	var order []string
	byBill := map[string][]index.Doc{}
	for _, d := range docs {
		key := d.Jurisdiction + "\x00" + d.Session + "\x00" + d.BillID
		if _, seen := byBill[key]; !seen {
			order = append(order, key)
		}
		byBill[key] = append(byBill[key], d)
	}
	if len(order) < 2 {
		return docs
	}
	out := make([]index.Doc, 0, len(docs))
	for round := 0; len(out) < len(docs); round++ {
		for _, key := range order {
			if round < len(byBill[key]) {
				out = append(out, byBill[key][round])
			}
		}
	}
	return out
}

// normalizeIdentifier lowercases and removes all whitespace, so "HR 1" and
// "hr1" compare equal without treating "HB2" and "HB0002" as the same
// identifier — see matchByIdentifier's doc comment for why that
// distinction matters.
func normalizeIdentifier(s string) string {
	return strings.ToLower(strings.Join(strings.Fields(s), ""))
}

// truncateSnippet cuts s to at most maxRunes runes, on a rune boundary
// (never mid-character), appending an ellipsis when it does.
func truncateSnippet(s string, maxRunes int) string {
	r := []rune(s)
	if len(r) <= maxRunes {
		return s
	}
	return string(r[:maxRunes]) + "…"
}
