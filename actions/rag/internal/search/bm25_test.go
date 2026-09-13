package search

import (
	"math"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
)

const epsilon = 1e-9

func almostEqual(a, b float64) bool { return math.Abs(a-b) < epsilon }

// TestIDF_HandComputed checks idfOf against the smoothed IDF formula
// written out independently here, not by re-deriving it from the
// implementation — if idfOf had a transposed +0.5 or a missing +1, this
// would catch it, since the expected value comes from the formula itself.
func TestIDF_HandComputed(t *testing.T) {
	// N=10, df=3: ln((10-3+0.5)/(3+0.5)+1) = ln(7.5/3.5+1) = ln(3.142857...)
	want := math.Log(7.5/3.5 + 1)
	got := idfOf(10, 3)
	if !almostEqual(got, want) {
		t.Errorf("idfOf(10,3) = %.12f, want %.12f", got, want)
	}
}

func TestIDF_NeverNegative_TermInMostDocuments(t *testing.T) {
	// A term appearing in 9 of 10 documents would be negative under the
	// classic unsmoothed log(N/df) — that's exactly the case the smoothed
	// form exists to fix.
	if got := idfOf(10, 9); got < 0 {
		t.Errorf("idfOf(10,9) = %v, want non-negative (smoothed IDF must never penalize a common term)", got)
	}
}

func TestTFComponent_HandComputed(t *testing.T) {
	// freq=2, docLen=2, avgdl=4/3, k1=1.2, b=0.75:
	// denom = 2 + 1.2*(1-0.75+0.75*2/(4/3)) = 2 + 1.2*(0.25+1.125) = 2+1.65 = 3.65
	// numer = 2*(1.2+1) = 4.4
	// tf = 4.4/3.65
	want := 4.4 / 3.65
	got := tfComponent(2, 2, 4.0/3.0, DefaultParams)
	if !almostEqual(got, want) {
		t.Errorf("tfComponent(2,2,4/3) = %.12f, want %.12f", got, want)
	}
}

func TestTFComponent_MonotonicInFrequency(t *testing.T) {
	// Saturating, not linear: doubling frequency must increase the score,
	// but not double it — that's the entire point of k1.
	low := tfComponent(1, 10, 10, DefaultParams)
	high := tfComponent(2, 10, 10, DefaultParams)
	if !(high > low) {
		t.Fatalf("tfComponent must increase with frequency: tf(1)=%v tf(2)=%v", low, high)
	}
	if high >= 2*low {
		t.Errorf("tfComponent must saturate (sublinear), got tf(2)=%v >= 2*tf(1)=%v", high, 2*low)
	}
}

// TestScore_HandComputedToyCorpus builds a 3-document toy corpus directly
// (bypassing Tokenize entirely, so this test is purely about the BM25
// arithmetic) and checks Score's output against the formula spelled out
// independently, term by term, exactly as a person would compute it by
// hand.
func TestScore_HandComputedToyCorpus(t *testing.T) {
	idx := index.New()
	idx.AddDoc(index.Doc{WordCount: 1}, []string{"rent"})       // Doc 0
	idx.AddDoc(index.Doc{WordCount: 2}, []string{"rent", "rent"}) // Doc 1
	idx.AddDoc(index.Doc{WordCount: 1}, []string{"other"})       // Doc 2
	idx.Finalize()

	if idx.N != 3 {
		t.Fatalf("N = %d, want 3", idx.N)
	}
	wantAvgdl := 4.0 / 3.0
	if !almostEqual(idx.AvgDocLen, wantAvgdl) {
		t.Fatalf("AvgDocLen = %v, want %v", idx.AvgDocLen, wantAvgdl)
	}

	scores := Score(idx, []string{"rent"}, DefaultParams)

	// df("rent") = 2 (docs 0 and 1); IDF = ln((3-2+0.5)/(2+0.5)+1) = ln(1.6)
	idf := math.Log(1.5/2.5 + 1)

	wantDoc0 := idf * tfComponent(1, 1, wantAvgdl, DefaultParams)
	wantDoc1 := idf * tfComponent(2, 2, wantAvgdl, DefaultParams)

	if !almostEqual(scores[0], wantDoc0) {
		t.Errorf("scores[0] = %.12f, want %.12f", scores[0], wantDoc0)
	}
	if !almostEqual(scores[1], wantDoc1) {
		t.Errorf("scores[1] = %.12f, want %.12f", scores[1], wantDoc1)
	}
	// Doc 2 never contains "rent" and must not appear at all.
	if _, ok := scores[2]; ok {
		t.Errorf("Doc 2 (no query term at all) must be absent from scores, got %v", scores[2])
	}
	// Doc 1 says "rent" twice; it must outscore Doc 0, which says it once.
	if !(scores[1] > scores[0]) {
		t.Errorf("expected Doc 1 (freq=2) to outscore Doc 0 (freq=1): scores[0]=%v scores[1]=%v", scores[0], scores[1])
	}
}

func TestScore_QueryTermNotInCorpusAtAll(t *testing.T) {
	idx := index.New()
	idx.AddDoc(index.Doc{WordCount: 1}, []string{"housing"})
	idx.Finalize()

	scores := Score(idx, []string{"nonexistentterm"}, DefaultParams)
	if len(scores) != 0 {
		t.Errorf("expected no scores for a term absent from the whole corpus, got %v", scores)
	}
}

func TestScore_RepeatedQueryTermCountsIDFOnce(t *testing.T) {
	// "rent rent" as a query must score the same as "rent" alone — IDF is
	// a property of the corpus, not of how many times the user typed the
	// word. If the implementation summed per-occurrence instead of
	// deduping, this would double the score.
	idx := index.New()
	idx.AddDoc(index.Doc{WordCount: 1}, []string{"rent"})
	idx.AddDoc(index.Doc{WordCount: 1}, []string{"other"})
	idx.Finalize()

	once := Score(idx, []string{"rent"}, DefaultParams)
	twice := Score(idx, []string{"rent", "rent"}, DefaultParams)

	if !almostEqual(once[0], twice[0]) {
		t.Errorf("repeated query term changed the score: once=%v twice=%v", once[0], twice[0])
	}
}
