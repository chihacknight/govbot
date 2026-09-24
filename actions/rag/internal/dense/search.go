package dense

import (
	"context"
	"fmt"
	"strings"

	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

// DefaultLimit is how many results a query returns when the caller gives none.
const DefaultLimit = 20

// Searcher answers a question by meaning: it turns the question into a vector
// and returns the indexed documents whose vectors are nearest.
type Searcher struct {
	idx   *index.Index
	store *vector.Store
	emb   embed.Embedder
}

// NewSearcher checks that the three parts belong together, and refuses if not.
//
// Each check guards against an answer that would look fine and be wrong: vectors
// from another model live in a different space and compare meaninglessly; a
// different vector length can't be compared at all; and vectors built from
// another version of the index are keyed by document numbers that now name
// different text.
func NewSearcher(idx *index.Index, store *vector.Store, emb embed.Embedder) (*Searcher, error) {
	if store.Model != emb.Model() {
		return nil, fmt.Errorf("%w: the vectors were made by model %q but the query would be embedded with %q",
			vector.ErrMismatch, store.Model, emb.Model())
	}
	if store.Dim != emb.Dim() {
		return nil, fmt.Errorf("%w: the vectors have %d numbers each but the model produces %d",
			vector.ErrMismatch, store.Dim, emb.Dim())
	}
	if fp := idx.Fingerprint(); store.IndexFingerprint != fp {
		return nil, fmt.Errorf("%w: these vectors were built from a different index (fingerprint %.12s, this index is %.12s); run 'embed' again on this index",
			vector.ErrMismatch, store.IndexFingerprint, fp)
	}
	return &Searcher{idx: idx, store: store, emb: emb}, nil
}

// Rank returns the limit nearest documents, best first, without turning them
// into results. queryCut reports whether the query was longer than the model's
// input limit and was cut short. It is what Query is built on, and what a hybrid
// search fuses with BM25.
func (s *Searcher) Rank(ctx context.Context, text string, limit int) (hits []vector.Hit, queryCut bool, err error) {
	if strings.TrimSpace(text) == "" {
		return nil, false, fmt.Errorf("empty query")
	}
	if limit <= 0 {
		limit = DefaultLimit
	}
	res, err := s.emb.Embed(ctx, []string{text})
	if err != nil {
		return nil, false, fmt.Errorf("embedding the query: %w", err)
	}
	hits, err = s.store.TopK(res.Vectors[0], limit)
	return hits, len(res.Truncated) > 0, err
}

// Caveats says what a caller should know about the answers: how much of the
// index has vectors, how many documents were cut to fit the model, and whether
// the query itself was cut.
func (s *Searcher) Caveats(queryCut bool) []string {
	var caveats []string
	if s.store.Len() < len(s.idx.Docs) {
		caveats = append(caveats, fmt.Sprintf("Only %d of %d indexed documents have vectors, so dense search cannot return the rest.", s.store.Len(), len(s.idx.Docs)))
	}
	if len(s.store.Truncated) > 0 {
		caveats = append(caveats, fmt.Sprintf("%d documents were longer than the model's input limit; their vectors describe only the start of their text.", len(s.store.Truncated)))
	}
	if queryCut {
		caveats = append(caveats, "The query was longer than the model's input limit and was cut short.")
	}
	return caveats
}

// Query returns the limit documents nearest the question, best first, in the
// same response shape as BM25 search, with Scores.Dense set to the cosine
// similarity and Mode "dense". Results are documents (passages and identity
// documents), not bills; collapse them to bills to compare with bill-level labels.
func (s *Searcher) Query(ctx context.Context, text string, limit int) (search.Response, error) {
	if limit <= 0 {
		limit = DefaultLimit
	}
	hits, queryCut, err := s.Rank(ctx, text, limit)
	if err != nil {
		return search.Response{}, err
	}

	results := make([]search.Result, 0, len(hits))
	for _, h := range hits {
		doc := s.idx.Docs[h.DocID]
		score := float64(h.Score)
		results = append(results, search.Result{
			BillID:       doc.BillID,
			Jurisdiction: doc.Jurisdiction,
			Session:      doc.Session,
			Title:        doc.Title,
			Section:      doc.Section,
			Snippet:      truncate(doc.Body, 240),
			Scores:       search.Scores{Dense: &score},
			Repository:   doc.Repository,
			Commit:       doc.Commit,
			Path:         doc.Path,
			Kind:         doc.Kind,
		})
	}

	return search.Response{
		Query:   search.QueryEcho{Text: text, Mode: "dense"},
		Results: results,
		// Dense search ranks every vector but only keeps the top results, so there
		// is no count of "matching" documents beyond what was returned.
		Truncation: search.Truncation{Returned: len(results), TotalMatching: len(results), Limit: limit},
		Caveats:    s.Caveats(queryCut),
	}, nil
}

func truncate(s string, maxRunes int) string {
	r := []rune(s)
	if len(r) <= maxRunes {
		return s
	}
	return string(r[:maxRunes]) + "…"
}
