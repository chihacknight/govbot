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
	if results, total, ok := matchByIdentifier(idx, queryText, limit); ok {
		return Response{
			Query:   QueryEcho{Text: queryText, Mode: "identifier"},
			Results: results,
			Truncation: Truncation{
				Returned:      len(results),
				TotalMatching: total,
				Limit:         limit,
			},
			Caveats: []string{"Matched by bill identifier, not free-text relevance."},
		}
	}

	// The whole query isn't an identifier — but a phrase around one might be
	// ("show me HB0002"). Try every id-shaped substring found in the query,
	// in the order they appear, before falling to BM25. This is what makes
	// bill-id search work in a real sentence, not only a bare id typed
	// alone — see extractIdentifierCandidates's doc comment.
	for _, candidate := range extractIdentifierCandidates(queryText) {
		results, total, ok := matchByIdentifier(idx, candidate, limit)
		if !ok {
			continue
		}
		return Response{
			Query:   QueryEcho{Text: queryText, Mode: "identifier"},
			Results: results,
			Truncation: Truncation{
				Returned:      len(results),
				TotalMatching: total,
				Limit:         limit,
			},
			Caveats: []string{
				fmt.Sprintf("Matched %q as a bill identifier found in the query, not free-text relevance.", candidate),
			},
		}
	}

	terms := tokenize.Tokenize(queryText)
	scores := Score(idx, terms, DefaultParams)

	type scoredDoc struct {
		docID int
		score float64
	}
	ranked := make([]scoredDoc, 0, len(scores))
	for id, s := range scores {
		ranked = append(ranked, scoredDoc{id, s})
	}
	sort.Slice(ranked, func(i, j int) bool {
		if ranked[i].score != ranked[j].score {
			return ranked[i].score > ranked[j].score
		}
		return ranked[i].docID < ranked[j].docID // stable tiebreak: deterministic output for equal scores
	})

	total := len(ranked)
	if limit > 0 && len(ranked) > limit {
		ranked = ranked[:limit]
	}

	results := make([]Result, 0, len(ranked))
	for _, r := range ranked {
		doc := idx.Docs[r.docID]
		results = append(results, Result{
			BillID:       doc.BillID,
			Jurisdiction: doc.Jurisdiction,
			Session:      doc.Session,
			Title:        doc.Title,
			Section:      doc.Section,
			Snippet:      truncateSnippet(doc.Body, snippetMaxRunes),
			Scores:       Scores{BM25: r.score},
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

// identifierPattern matches a bill-id shape anywhere in a string: 1-4
// letters (a chamber prefix, e.g. "HB", "SB", "HR", "HJR"), an optional
// space, then 1-6 digits (the bill number) — e.g. "HB0002", "SB575",
// "HR 1". The letter count is capped at 4 specifically so an ordinary word
// followed by a number can't match it: "chapter 13" doesn't qualify
// because "chapter" alone is 7 letters, already over the cap; a real
// statute citation like "16-13-101" has no letters at all. This is a
// necessary condition, not sufficient — matchByIdentifier still requires
// the candidate to exist in the index before it's ever treated as an id
// lookup, so a coincidental match like "SEC 5" only fires if some bill is
// actually identified "SEC5".
var identifierPattern = regexp.MustCompile(`(?i)\b([A-Za-z]{1,4})\s?(\d{1,6})\b`)

// extractIdentifierCandidates returns every id-shaped substring found
// anywhere in queryText, in the order they appear — so "show me HB0002"
// yields ["HB0002"], letting Query recognize a bill id embedded in an
// ordinary sentence, not only a query that is nothing but the id. Found
// during Phase 3 testing: without this, "show me HB0002" fell straight to
// BM25 and returned Illinois's HB2 (see matchByIdentifier's doc comment).
func extractIdentifierCandidates(queryText string) []string {
	return identifierPattern.FindAllString(queryText, -1)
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
