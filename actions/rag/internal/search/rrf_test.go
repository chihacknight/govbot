package search

import (
	"math"
	"math/rand"
	"strings"
	"testing"
)

func keys(f []Fused) string {
	var s []string
	for _, x := range f {
		s = append(s, x.Key)
	}
	return strings.Join(s, "")
}

func near(a, b float64) bool { return math.Abs(a-b) < 1e-9 }

// Worked out by hand. Lists [a b c] and [c a d], k=1:
//
//	a: rank 1 in list 1, rank 2 in list 2 -> 1/(1+1) + 1/(1+2) = 0.5 + 0.3333 = 0.8333
//	c: rank 3, rank 1                     -> 1/(1+3) + 1/(1+1) = 0.25 + 0.5   = 0.75
//	b: rank 2, absent                     -> 1/(1+2)                          = 0.3333
//	d: absent, rank 3                     -> 1/(1+3)                          = 0.25
func TestFuseRRF_HandComputed(t *testing.T) {
	got, err := FuseRRF([][]string{{"a", "b", "c"}, {"c", "a", "d"}}, 1)
	if err != nil {
		t.Fatal(err)
	}
	if keys(got) != "acbd" {
		t.Fatalf("order = %s, want acbd", keys(got))
	}
	want := []float64{5.0 / 6, 0.75, 1.0 / 3, 0.25}
	for i, w := range want {
		if !near(got[i].Score, w) {
			t.Errorf("%s score = %v, want %v", got[i].Key, got[i].Score, w)
		}
	}
	// Ranks are recorded per list, 0 meaning absent.
	if r := got[0].Ranks; r[0] != 1 || r[1] != 2 {
		t.Errorf("a ranks = %v, want [1 2]", r)
	}
	if r := got[2].Ranks; r[0] != 2 || r[1] != 0 {
		t.Errorf("b ranks = %v, want [2 0]", r)
	}
}

// At the usual k=60, an item both lists rank 2nd (2/62 = 0.03226) beats an item
// one list ranks 1st and the other does not have (1/61 = 0.01639). Agreement
// beats a single method's favorite; that is what fusion is for.
func TestFuseRRF_AgreementBeatsASingleFavorite(t *testing.T) {
	got, _ := FuseRRF([][]string{{"x", "shared"}, {"y", "shared"}}, DefaultRRFK)
	if got[0].Key != "shared" || !near(got[0].Score, 2.0/62) {
		t.Errorf("top = %+v, want shared at 2/62", got[0])
	}
	if !near(got[1].Score, 1.0/61) {
		t.Errorf("runner-up score = %v, want 1/61", got[1].Score)
	}
}

// The reason the identifier shortcut exists (see hybrid): at k=60 a bill at
// BM25 rank 3 and dense rank 5 (1/63 + 1/65 = 0.0312) outranks BM25's own
// rank-1 bill (1/61 = 0.0164) that dense does not list at all.
func TestFuseRRF_PlainFusionCanDemoteAnExactMatch(t *testing.T) {
	bm25 := []string{"exact", "p", "both"}
	dense := []string{"q", "r", "s", "t", "both"}
	got, _ := FuseRRF([][]string{bm25, dense}, DefaultRRFK)
	if got[0].Key != "both" {
		t.Fatalf("top = %s, want both: fusion alone does not protect an exact match", got[0].Key)
	}
}

func TestFuseRRF_TiesFavorTheFirstList(t *testing.T) {
	got, _ := FuseRRF([][]string{{"a"}, {"b"}}, DefaultRRFK)
	if keys(got) != "ab" || !near(got[0].Score, got[1].Score) {
		t.Errorf("order = %s scores %v %v, want a before b at equal scores", keys(got), got[0].Score, got[1].Score)
	}
	got, _ = FuseRRF([][]string{{"b"}, {"a"}}, DefaultRRFK)
	if keys(got) != "ba" {
		t.Errorf("swapping the lists must swap the tie-break, got %s", keys(got))
	}
	// Equal scores from swapped ranks: the earlier list's better rank decides. (Two
	// different items never share a rank in every list, so the final tie-break on
	// key in fusedBefore is only a safety net and cannot be reached by input.)
	got, _ = FuseRRF([][]string{{}, {"m", "n"}, {"n", "m"}}, DefaultRRFK)
	if keys(got) != "mn" {
		t.Errorf("equal scores and ranks tie-broken by earlier list: got %s", keys(got))
	}
}

func TestFuseRRF_RepeatsCountOnceAndDoNotUseARank(t *testing.T) {
	got, _ := FuseRRF([][]string{{"a", "a", "b"}}, 0)
	if got[1].Key != "b" || got[1].Ranks[0] != 2 || !near(got[1].Score, 0.5) {
		t.Errorf("b = %+v, want rank 2 (the repeated a used no rank)", got[1])
	}
}

func TestFuseRRF_EdgeCases(t *testing.T) {
	if got, err := FuseRRF(nil, 60); err != nil || len(got) != 0 {
		t.Errorf("no lists: %v %v", got, err)
	}
	if got, _ := FuseRRF([][]string{{}, {}}, 60); len(got) != 0 {
		t.Errorf("empty lists gave %d items", len(got))
	}
	if _, err := FuseRRF([][]string{{"a"}}, -1); err == nil {
		t.Error("a negative k must be an error")
	}
	if got, _ := FuseRRF([][]string{{"a", "b"}}, 0); !near(got[0].Score, 1) || !near(got[1].Score, 0.5) {
		t.Errorf("k=0 scores = %v %v, want 1 and 0.5", got[0].Score, got[1].Score)
	}
}

// A property that must hold for any input: if x is ranked at least as high as
// y in every list and strictly higher in one, and both appear in all lists,
// then x scores higher.
func TestFuseRRF_BetterRanksInEveryListMeanAHigherScore(t *testing.T) {
	rng := rand.New(rand.NewSource(3))
	names := []string{"a", "b", "c", "d", "e", "f", "g", "h"}
	for trial := 0; trial < 200; trial++ {
		lists := make([][]string, 3)
		for i := range lists {
			lists[i] = append([]string(nil), names...)
			rng.Shuffle(len(names), func(a, b int) { lists[i][a], lists[i][b] = lists[i][b], lists[i][a] })
		}
		got, _ := FuseRRF(lists, 1+rng.Intn(100))
		for _, x := range got {
			for _, y := range got {
				dominates, strictly := true, false
				for i := range lists {
					if x.Ranks[i] > y.Ranks[i] {
						dominates = false
					}
					if x.Ranks[i] < y.Ranks[i] {
						strictly = true
					}
				}
				if dominates && strictly && !(x.Score > y.Score) {
					t.Fatalf("%s ranks %v should beat %s ranks %v", x.Key, x.Ranks, y.Key, y.Ranks)
				}
			}
		}
	}
}

// By hand, k=0, lists [a b] and [b a], weights 1 and 3:
//
//	a: 1*(1/1) + 3*(1/2) = 2.5
//	b: 1*(1/2) + 3*(1/1) = 3.5
//
// so the heavier second list decides: b first. With equal weights it is a tie
// resolved by the first list, a first.
func TestFuseRRFWeighted_HandComputed(t *testing.T) {
	lists := [][]string{{"a", "b"}, {"b", "a"}}
	got, err := FuseRRFWeighted(lists, []float64{1, 3}, 0)
	if err != nil {
		t.Fatal(err)
	}
	if keys(got) != "ba" || !near(got[0].Score, 3.5) || !near(got[1].Score, 2.5) {
		t.Fatalf("got %s %v %v, want ba with 3.5 and 2.5", keys(got), got[0].Score, got[1].Score)
	}
	even, _ := FuseRRFWeighted(lists, []float64{1, 1}, 0)
	if keys(even) != "ab" {
		t.Errorf("equal weights: %s, want ab (a wins the tie by the first list)", keys(even))
	}
	plain, _ := FuseRRF(lists, 0)
	for i := range plain {
		if plain[i].Key != even[i].Key || !near(plain[i].Score, even[i].Score) {
			t.Error("nil weights and all-ones weights must agree with FuseRRF")
		}
	}
}

func TestFuseRRFWeighted_RejectsBadWeights(t *testing.T) {
	lists := [][]string{{"a"}, {"b"}}
	for name, w := range map[string][]float64{"wrong length": {1}, "negative": {1, -1}, "not a number": {1, math.NaN()}} {
		if _, err := FuseRRFWeighted(lists, w, 60); err == nil {
			t.Errorf("%s: expected an error", name)
		}
	}
	// A weight of zero switches a list off without dropping its items from the output.
	got, err := FuseRRFWeighted(lists, []float64{1, 0}, 60)
	if err != nil || keys(got) != "ab" || got[1].Score != 0 {
		t.Errorf("zero weight: %s %v %v", keys(got), got, err)
	}
}
