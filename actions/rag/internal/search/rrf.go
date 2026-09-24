package search

import (
	"fmt"
	"sort"
)

// DefaultRRFK is the usual smoothing constant for Reciprocal Rank Fusion, from
// the paper that introduced it (Cormack, Clarke and Buettcher, 2009). It is a
// starting point; Phase 6 measures it against the eval instead of trusting it.
const DefaultRRFK = 60

// Fused is one item after fusion.
type Fused struct {
	Key   string
	Score float64

	// Ranks[i] is the item's 1-based position in input list i, or 0 if list i
	// did not contain it.
	Ranks []int
}

// FuseRRF combines several best-first rankings into one by Reciprocal Rank
// Fusion. Each list gives an item 1/(k+rank), where rank is its 1-based
// position, and an item's score is the sum over the lists that contain it:
//
//	score(d) = Σ 1 / (k + rank_i(d))
//
// Only positions are used, never the scores that produced them. That is the
// point: BM25 scores are unbounded and change with the query, while cosine
// similarities sit in a narrow band, so adding or averaging them would let one
// method drown the other. Ranks are comparable across methods.
//
// k softens the top: with k=0 rank 1 is worth twice rank 2; with k=60 it is worth
// only 1.6% more, so an item that both methods rank reasonably beats one that a
// single method ranks first.
//
// An item repeated within a list counts once, at its first position, and the
// repeat does not use up a rank. Ties are broken deterministically: by the
// better rank in the first list, then the second, and so on (an absent item
// loses to any present one), then by key. That makes list order meaningful; put
// the list to prefer on ties first.
func FuseRRF(lists [][]string, k int) ([]Fused, error) {
	return FuseRRFWeighted(lists, nil, k)
}

// FuseRRFWeighted is FuseRRF with a weight per list: list i contributes
// weights[i]/(k+rank) instead of 1/(k+rank). A weight of 2 makes that list's
// opinion count twice as much. nil weights mean every list counts once.
//
// Plain RRF trusts its lists equally, which is right when they are equally
// reliable and wrong when one is much better for the query at hand; a weight
// is the blunt tool for that. It is not a free lunch: a weight tuned on one
// kind of question can hurt another, so it needs measuring on more than one.
func FuseRRFWeighted(lists [][]string, weights []float64, k int) ([]Fused, error) {
	if k < 0 {
		return nil, fmt.Errorf("rrf: k must not be negative, got %d", k)
	}
	if weights != nil && len(weights) != len(lists) {
		return nil, fmt.Errorf("rrf: %d weights for %d lists", len(weights), len(lists))
	}
	weight := func(li int) float64 {
		if weights == nil {
			return 1
		}
		return weights[li]
	}
	for li := range lists {
		if w := weight(li); w < 0 || w != w {
			return nil, fmt.Errorf("rrf: weight %d is %v; weights must be zero or more", li, w)
		}
	}

	byKey := map[string]*Fused{}
	var order []string
	for li, list := range lists {
		rank := 0
		for _, key := range list {
			f, seen := byKey[key]
			if !seen {
				f = &Fused{Key: key, Ranks: make([]int, len(lists))}
				byKey[key] = f
				order = append(order, key)
			}
			if f.Ranks[li] != 0 {
				continue // a repeat within this list: the first position stands
			}
			rank++
			f.Ranks[li] = rank
			f.Score += weight(li) / float64(k+rank)
		}
	}

	out := make([]Fused, 0, len(order))
	for _, key := range order {
		out = append(out, *byKey[key])
	}
	sort.Slice(out, func(i, j int) bool { return fusedBefore(out[i], out[j]) })
	return out, nil
}

// fusedBefore orders by score, then by better rank list by list, then by key.
func fusedBefore(a, b Fused) bool {
	if a.Score != b.Score {
		return a.Score > b.Score
	}
	for i := range a.Ranks {
		ra, rb := a.Ranks[i], b.Ranks[i]
		if ra == rb {
			continue
		}
		if ra == 0 {
			return false
		}
		if rb == 0 {
			return true
		}
		return ra < rb
	}
	return a.Key < b.Key
}
