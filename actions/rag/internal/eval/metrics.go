// Package eval measures how good a ranking is against hand-checked answers.
//
// Every metric here takes the same two inputs: ranked, the bills a search
// returned best-first, and relevant, the set of bills a person decided are
// correct answers. Both use bill keys (see BillKey), not chunks — one bill
// can own many chunks, and relevance is a fact about the bill.
//
// ranked must not contain the same bill twice; collapsing chunk results
// into bills is Run's job (run.go), done before any metric is computed.
package eval

import "math"

// RecallAtK is the fraction of all relevant bills that appear in the top k
// results: "of the bills that should have come back, how many did?"
// Returns 0 when relevant is empty, since the ratio is undefined.
func RecallAtK(ranked []string, relevant map[string]bool, k int) float64 {
	if len(relevant) == 0 {
		return 0
	}
	hits := 0
	for i, key := range ranked {
		if i >= k {
			break
		}
		if relevant[key] {
			hits++
		}
	}
	return float64(hits) / float64(len(relevant))
}

// ReciprocalRank is 1/r, where r is the 1-based rank of the first relevant
// bill in ranked; 0 if none appears. Averaged over queries this is MRR: it
// rewards putting one right answer at the very top.
func ReciprocalRank(ranked []string, relevant map[string]bool) float64 {
	for i, key := range ranked {
		if relevant[key] {
			return 1 / float64(i+1)
		}
	}
	return 0
}

// NDCGAtK is normalized discounted cumulative gain over the top k, with
// binary relevance. Each relevant bill at 1-based rank i earns 1/log2(i+1),
// so a hit at rank 1 is worth 1, at rank 3 is worth 0.5, and lower ranks
// are worth progressively less. That sum (DCG) is divided by the best
// possible sum (IDCG): all relevant bills packed into the top ranks. The
// result is 1.0 for a perfect ordering and 0 when nothing relevant is in
// the top k. Returns 0 when relevant is empty.
func NDCGAtK(ranked []string, relevant map[string]bool, k int) float64 {
	if len(relevant) == 0 {
		return 0
	}
	dcg := 0.0
	for i, key := range ranked {
		if i >= k {
			break
		}
		if relevant[key] {
			dcg += 1 / math.Log2(float64(i+2)) // rank i+1, so log2(rank+1) = log2(i+2)
		}
	}
	// The ideal ranking can only place min(k, |relevant|) hits in the top k.
	ideal := 0.0
	for i := 0; i < len(relevant) && i < k; i++ {
		ideal += 1 / math.Log2(float64(i+2))
	}
	return dcg / ideal
}
