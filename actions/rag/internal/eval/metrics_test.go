package eval

import (
	"math"
	"testing"
)

func set(keys ...string) map[string]bool {
	m := map[string]bool{}
	for _, k := range keys {
		m[k] = true
	}
	return m
}

func near(got, want float64) bool { return math.Abs(got-want) < 1e-4 }

// Expected values below are worked out by hand from the definitions, with
// the logs written as decimals (log2(3) = 1.58496, so 1/log2(3) = 0.63093),
// not computed by calling the code under test.

// relevant {a,b}; ranked [a, x, b], k=3.
//
//	recall = 2/2 = 1
//	RR     = 1/1 = 1
//	DCG    = 1/log2(2) + 1/log2(4) = 1 + 0.5     = 1.5
//	IDCG   = 1/log2(2) + 1/log2(3) = 1 + 0.63093 = 1.63093
//	nDCG   = 1.5 / 1.63093 = 0.91972
func TestMetrics_HitsAtRanksOneAndThree(t *testing.T) {
	ranked := []string{"a", "x", "b"}
	rel := set("a", "b")
	if got := RecallAtK(ranked, rel, 3); !near(got, 1.0) {
		t.Errorf("recall = %v, want 1", got)
	}
	if got := ReciprocalRank(ranked, rel); !near(got, 1.0) {
		t.Errorf("RR = %v, want 1", got)
	}
	if got := NDCGAtK(ranked, rel, 3); !near(got, 0.91972) {
		t.Errorf("nDCG = %v, want 0.91972", got)
	}
}

// relevant {a,b,c}; ranked [x, a, y, b], k=2 — the cutoff hides b.
//
//	recall@2 = 1/3 = 0.33333
//	RR       = 1/2 (first hit is rank 2)
//	DCG@2    = 0 + 1/log2(3)                 = 0.63093
//	IDCG@2   = 1/log2(2) + 1/log2(3) = 1 + 0.63093 = 1.63093 (3 relevant, only 2 slots)
//	nDCG@2   = 0.63093 / 1.63093 = 0.38685
func TestMetrics_CutoffHidesLaterHits(t *testing.T) {
	ranked := []string{"x", "a", "y", "b"}
	rel := set("a", "b", "c")
	if got := RecallAtK(ranked, rel, 2); !near(got, 1.0/3.0) {
		t.Errorf("recall@2 = %v, want 0.33333", got)
	}
	if got := ReciprocalRank(ranked, rel); !near(got, 0.5) {
		t.Errorf("RR = %v, want 0.5", got)
	}
	if got := NDCGAtK(ranked, rel, 2); !near(got, 0.38685) {
		t.Errorf("nDCG@2 = %v, want 0.38685", got)
	}
}

func TestMetrics_NothingRelevantReturned(t *testing.T) {
	ranked := []string{"x", "y", "z"}
	rel := set("a")
	if got := RecallAtK(ranked, rel, 3); got != 0 {
		t.Errorf("recall = %v, want 0", got)
	}
	if got := ReciprocalRank(ranked, rel); got != 0 {
		t.Errorf("RR = %v, want 0", got)
	}
	if got := NDCGAtK(ranked, rel, 3); got != 0 {
		t.Errorf("nDCG = %v, want 0", got)
	}
}

// Sanity ceiling: ranking exactly the relevant set first scores 1.0 on
// every metric, however many relevant bills there are.
func TestMetrics_PerfectRankingScoresOne(t *testing.T) {
	ranked := []string{"a", "b", "c", "x", "y"}
	rel := set("a", "b", "c")
	if got := RecallAtK(ranked, rel, 5); got != 1 {
		t.Errorf("recall = %v, want 1", got)
	}
	if got := ReciprocalRank(ranked, rel); got != 1 {
		t.Errorf("RR = %v, want 1", got)
	}
	if got := NDCGAtK(ranked, rel, 5); !near(got, 1.0) {
		t.Errorf("nDCG = %v, want 1", got)
	}
}

// With more relevant bills than slots, filling every slot is still perfect:
// IDCG only counts min(k, |relevant|) positions.
func TestMetrics_NDCGPerfectWhenRelevantExceedsK(t *testing.T) {
	ranked := []string{"a", "b"}
	rel := set("a", "b", "c", "d")
	if got := NDCGAtK(ranked, rel, 2); !near(got, 1.0) {
		t.Errorf("nDCG@2 = %v, want 1", got)
	}
}

func TestMetrics_EmptyRelevantIsZeroNotNaN(t *testing.T) {
	ranked := []string{"a"}
	if got := RecallAtK(ranked, set(), 5); got != 0 {
		t.Errorf("recall = %v, want 0", got)
	}
	if got := NDCGAtK(ranked, set(), 5); got != 0 || math.IsNaN(got) {
		t.Errorf("nDCG = %v, want 0", got)
	}
}
