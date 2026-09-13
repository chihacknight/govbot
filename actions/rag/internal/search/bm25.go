package search

import (
	"math"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
)

// Params are BM25's two tuning constants.
type Params struct {
	K1 float64 // term-frequency saturation: higher lets repeated terms matter more before flattening
	B  float64 // length normalization: 0 disables it, 1 fully normalizes by document length
}

// DefaultParams are the conventional BM25 defaults.
var DefaultParams = Params{K1: 1.2, B: 0.75}

// Score computes each matching document's BM25 score against terms (an
// already-tokenized query — see internal/tokenize.Tokenize, the one
// definition of a term shared with how the index itself was built), by
// summing each query term's contribution:
//
//	score(D,Q) = Σ IDF(q) · f(q,D)·(k1+1) / (f(q,D) + k1·(1 - b + b·|D|/avgdl))
//
// Only documents containing at least one query term appear in the
// returned map — a document matching nothing has no meaningful score to
// report, not a score of zero competing against real matches.
func Score(idx *index.Index, terms []string, params Params) map[int]float64 {
	scores := make(map[int]float64)
	if idx.N == 0 {
		return scores
	}

	// A repeated query term ("rent rent control") should count once for
	// IDF purposes — IDF is a property of the corpus, not of how many
	// times the user happened to type the word.
	seen := make(map[string]bool, len(terms))
	for _, term := range terms {
		if seen[term] {
			continue
		}
		seen[term] = true

		postings := idx.Postings[term]
		if len(postings) == 0 {
			continue
		}
		idf := idfOf(idx.N, len(postings))

		for _, p := range postings {
			doc := idx.Docs[p.DocID]
			tf := tfComponent(float64(p.Freq), float64(doc.WordCount), idx.AvgDocLen, params)
			scores[p.DocID] += idf * tf
		}
	}
	return scores
}

// idfOf is BM25's smoothed inverse document frequency. Smoothed — rather
// than the classic log(N/df) — so it never goes negative even for a term
// appearing in more than half the corpus, which the unsmoothed form would
// turn into a penalty instead of just "not very informative."
func idfOf(n, df int) float64 {
	return math.Log((float64(n)-float64(df)+0.5)/(float64(df)+0.5) + 1)
}

// tfComponent is the term-frequency-saturation-and-length-normalization
// half of the formula, isolated from idfOf so each half can be tested
// independently.
func tfComponent(freq, docLen, avgDocLen float64, params Params) float64 {
	numerator := freq * (params.K1 + 1)
	denominator := freq + params.K1*(1-params.B+params.B*docLen/avgDocLen)
	return numerator / denominator
}
