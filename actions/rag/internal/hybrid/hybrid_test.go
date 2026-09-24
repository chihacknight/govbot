package hybrid

import (
	"context"
	"errors"
	"math"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/dense"
	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

// tableEmbedder gives every text a vector chosen by the test, so the dense
// ranking is exactly what the test says it is. A text containing a marker gets
// that marker's vector; a query is looked up by its whole text.
type tableEmbedder struct {
	markers map[string][]float32
	queries map[string][]float32
	fail    error

	mu    sync.Mutex
	calls map[string]int
}

func (t *tableEmbedder) Model() string { return "table" }
func (t *tableEmbedder) Dim() int      { return 3 }

func (t *tableEmbedder) Embed(_ context.Context, texts []string) (embed.Result, error) {
	if t.fail != nil {
		return embed.Result{}, t.fail
	}
	res := embed.Result{Vectors: make([][]float32, len(texts))}
	for i, text := range texts {
		t.mu.Lock()
		t.calls[text]++
		t.mu.Unlock()
		v := []float32{0, 0, 1}
		if q, ok := t.queries[text]; ok {
			v = q
		} else {
			for marker, mv := range t.markers {
				if strings.Contains(text, marker) {
					v = mv
				}
			}
		}
		res.Vectors[i] = append([]float32(nil), v...)
	}
	return res, nil
}

// scenario: query "alpha" (dense vector (1,0,0)).
//
//	doc  bill  body                       BM25 (by words)   dense (cosine to the query)
//	0    X     "alpha alpha alpha xone"   rank 1            rank 4  (0.00)
//	1    X     "beta beta xtwo"           absent            rank 1  (1.00)
//	2    Y     "alpha alpha yone"         rank 2            rank 2  (0.90)
//	3    Z     "gamma zone"               absent            rank 3  (0.50)
//	4    W     "delta"                    absent            rank 5  (0.00, ties doc 0; lower number first)
type env struct {
	idx *index.Index
	ds  *dense.Searcher
	emb *tableEmbedder
}

func newEnv(t *testing.T) *env {
	t.Helper()
	bodies := []struct{ bill, body string }{
		{"X", "alpha alpha alpha xone"}, {"X", "beta beta xtwo"}, {"Y", "alpha alpha yone"}, {"Z", "gamma zone"}, {"W", "delta"},
	}
	idx := index.New()
	for _, b := range bodies {
		idx.AddDoc(index.Doc{Kind: index.KindPassage, BillID: b.bill, Jurisdiction: "il", Session: "104th", Title: "T", Section: "Section 1",
			Body: b.body, WordCount: len(strings.Fields(b.body))}, tokenize.Tokenize(b.body))
	}
	idx.Finalize()

	emb := &tableEmbedder{
		markers: map[string][]float32{
			"xone": {0, 1, 0},
			"xtwo": {1, 0, 0},
			"yone": {0.9, float32(math.Sqrt(1 - 0.81)), 0},
			"zone": {0.5, float32(math.Sqrt(0.75)), 0},
		},
		queries: map[string][]float32{"alpha": {1, 0, 0}},
		calls:   map[string]int{},
	}
	out := filepath.Join(t.TempDir(), "v.bin")
	if _, err := dense.Build(context.Background(), idx, emb, dense.BuildOptions{OutPath: out}); err != nil {
		t.Fatal(err)
	}
	store, err := vector.Load(out)
	if err != nil {
		t.Fatal(err)
	}
	ds, err := dense.NewSearcher(idx, store, emb)
	if err != nil {
		t.Fatal(err)
	}

	// The scenario only means something if both rankings are what the table says.
	if bm := search.RankBM25(idx, "alpha"); len(bm) != 2 || bm[0].DocID != 0 || bm[1].DocID != 2 {
		t.Fatalf("test setup: BM25 order for 'alpha' = %+v, want docs 0 then 2", bm)
	}
	hits, _, _ := ds.Rank(context.Background(), "alpha", 5)
	want := []int{1, 2, 3, 0, 4}
	for i, h := range hits {
		if h.DocID != want[i] {
			t.Fatalf("test setup: dense order = %+v, want docs %v", hits, want)
		}
	}
	return &env{idx, ds, emb}
}

func docsOf(resp search.Response, idx *index.Index) []string {
	var out []string
	for _, r := range resp.Results {
		out = append(out, r.BillID)
	}
	return out
}

// By hand at k=60, doc level. BM25 list [0,2], dense list [1,2,3,0,4]:
//
//	doc 2: BM25 rank 2 + dense rank 2 = 1/62 + 1/62 = 0.032258
//	doc 0: BM25 rank 1 + dense rank 4 = 1/61 + 1/64 = 0.032018
//	doc 1: dense rank 1               = 1/61        = 0.016393
//	doc 3: dense rank 3               = 1/63        = 0.015873
//	doc 4: dense rank 5               = 1/65        = 0.015385
//
// so the order is 2, 0, 1, 3, 4: a document both methods rank second beats the
// one BM25 ranks first.
func TestQuery_DocLevelMatchesHandComputedFusion(t *testing.T) {
	e := newEnv(t)
	s := New(e.idx, e.ds, Options{})
	resp, err := s.Query(context.Background(), "alpha", 10)
	if err != nil {
		t.Fatal(err)
	}
	if resp.Query.Mode != "hybrid" || resp.Query.RRFK == nil || *resp.Query.RRFK != 60 {
		t.Fatalf("query echo = %+v", resp.Query)
	}
	wantOrder := []string{"Y", "X", "X", "Z", "W"} // docs 2, 0, 1, 3, 4
	if got := docsOf(resp, e.idx); strings.Join(got, "") != strings.Join(wantOrder, "") {
		t.Fatalf("bills = %v, want %v", got, wantOrder)
	}
	wantScores := []float64{2.0 / 62, 1.0/61 + 1.0/64, 1.0 / 61, 1.0 / 63, 1.0 / 65}
	for i, r := range resp.Results {
		if r.Scores.RRF == nil || math.Abs(*r.Scores.RRF-wantScores[i]) > 1e-9 {
			t.Errorf("result %d RRF = %v, want %v", i, r.Scores.RRF, wantScores[i])
		}
	}
	// Both scores are reported where the method ranked the document.
	top := resp.Results[0] // doc 2: in both lists
	if top.Scores.BM25 <= 0 || top.Scores.Dense == nil || math.Abs(*top.Scores.Dense-0.9) > 1e-4 {
		t.Errorf("doc 2 scores = %+v, want a BM25 score and dense 0.9", top.Scores)
	}
	third := resp.Results[2] // doc 1: dense only
	if third.Scores.BM25 != 0 || third.Scores.Dense == nil {
		t.Errorf("doc 1 scores = %+v, want no BM25 score and a dense score", third.Scores)
	}
}

// The reason to fuse bills: bill X is BM25's first and dense's first (through
// different chunks, docs 0 and 1), so both methods put X at the top. Fusing
// documents cannot see that; the document both rank second (bill Y's) wins.
//
//	bill level, k=60: X = 1/61 + 1/61 = 0.032787; Y = 1/62 + 1/62 = 0.032258; Z = 1/63; W = 1/64
func TestQuery_BillLevelCreditsTwoMethodsAgreeingOnABill(t *testing.T) {
	e := newEnv(t)
	doc, _ := New(e.idx, e.ds, Options{Granularity: DocLevel}).Query(context.Background(), "alpha", 10)
	bill, err := New(e.idx, e.ds, Options{Granularity: BillLevel}).Query(context.Background(), "alpha", 10)
	if err != nil {
		t.Fatal(err)
	}
	if doc.Results[0].BillID != "Y" {
		t.Fatalf("doc level put %q first, want Y", doc.Results[0].BillID)
	}
	if got := strings.Join(docsOf(bill, e.idx), ""); got != "XYZW" {
		t.Fatalf("bill level order = %s, want XYZW (one result per bill)", got)
	}
	wantScores := []float64{2.0 / 61, 2.0 / 62, 1.0 / 63, 1.0 / 64}
	for i, r := range bill.Results {
		if math.Abs(*r.Scores.RRF-wantScores[i]) > 1e-9 {
			t.Errorf("bill result %d RRF = %v, want %v", i, *r.Scores.RRF, wantScores[i])
		}
	}
	// X is shown by its best document: doc 0 (fused 0.032018) beats doc 1 (0.016393).
	if bill.Results[0].Section != "Section 1" || !strings.Contains(bill.Results[0].Snippet, "xone") {
		t.Errorf("bill X shown by %q, want its best-fused passage (doc 0, 'xone')", bill.Results[0].Snippet)
	}
	if bill.Truncation.TotalMatching != 4 {
		t.Errorf("TotalMatching = %d, want 4 bills", bill.Truncation.TotalMatching)
	}
}

func TestQuery_LimitAndTruncation(t *testing.T) {
	e := newEnv(t)
	resp, _ := New(e.idx, e.ds, Options{}).Query(context.Background(), "alpha", 2)
	if len(resp.Results) != 2 || resp.Truncation.Returned != 2 || resp.Truncation.TotalMatching != 5 || resp.Truncation.Limit != 2 {
		t.Errorf("results %d, truncation %+v, want 2 returned of 5", len(resp.Results), resp.Truncation)
	}
}

func TestQuery_IdentifierShortcutOnAndOff(t *testing.T) {
	// A bill with a real identifier, so search.IdentifierMatch applies.
	idx := index.New()
	for _, b := range []struct{ id, body string }{{"HB0002", "permits and zoning"}, {"HB9", "zoning zoning zoning"}} {
		idx.AddDoc(index.Doc{Kind: index.KindPassage, BillID: b.id, Jurisdiction: "wy", Session: "2026", Body: b.body, WordCount: len(strings.Fields(b.body))}, tokenize.Tokenize(b.body))
	}
	idx.Finalize()
	emb := &tableEmbedder{markers: map[string][]float32{}, queries: map[string][]float32{}, calls: map[string]int{}}
	out := filepath.Join(t.TempDir(), "v.bin")
	if _, err := dense.Build(context.Background(), idx, emb, dense.BuildOptions{OutPath: out}); err != nil {
		t.Fatal(err)
	}
	store, _ := vector.Load(out)
	ds, _ := dense.NewSearcher(idx, store, emb)

	on, err := New(idx, ds, Options{}).Query(context.Background(), "show me HB0002", 10)
	if err != nil || on.Query.Mode != "identifier" || len(on.Results) != 1 || on.Results[0].BillID != "HB0002" {
		t.Fatalf("shortcut on: %+v %v, want the identifier answer", on, err)
	}
	off, err := New(idx, ds, Options{NoIdentifierShortcut: true}).Query(context.Background(), "show me HB0002", 10)
	if err != nil || off.Query.Mode != "hybrid" {
		t.Fatalf("shortcut off: mode %q err %v, want hybrid", off.Query.Mode, err)
	}
}

// A dead embedding server must fail the query, not quietly return BM25 alone.
func TestQuery_DenseFailureIsAnErrorNotAFallback(t *testing.T) {
	e := newEnv(t)
	e.emb.fail = errors.New("ollama is down")
	_, err := New(e.idx, e.ds, Options{}).Query(context.Background(), "alpha", 5)
	if err == nil || !strings.Contains(err.Error(), "ollama is down") {
		t.Fatalf("err = %v, want the embedder's failure", err)
	}
}

// Trying several values of K over the same queries must embed each query once.
func TestWith_SharesRankingsSoASweepEmbedsEachQueryOnce(t *testing.T) {
	e := newEnv(t)
	base := New(e.idx, e.ds, Options{})
	before := e.emb.calls["alpha"]
	for _, k := range []int{1, 10, 60, 200} {
		resp, err := base.With(Options{K: k}).Query(context.Background(), "alpha", 5)
		if err != nil {
			t.Fatal(err)
		}
		if *resp.Query.RRFK != k {
			t.Errorf("RRFK = %d, want %d", *resp.Query.RRFK, k)
		}
	}
	if got := e.emb.calls["alpha"] - before; got != 1 {
		t.Errorf("the query was embedded %d times for 4 values of K, want 1", got)
	}
}

func TestQuery_EmptyQueryIsAnError(t *testing.T) {
	e := newEnv(t)
	if _, err := New(e.idx, e.ds, Options{}).Query(context.Background(), "  ", 5); err == nil {
		t.Error("an empty query must be an error")
	}
}

func TestQuery_CaveatsSayHowTheResultWasMade(t *testing.T) {
	e := newEnv(t)
	resp, _ := New(e.idx, e.ds, Options{K: 30, Granularity: BillLevel}).Query(context.Background(), "alpha", 5)
	joined := strings.Join(resp.Caveats, " ")
	if !strings.Contains(joined, "k=30") || !strings.Contains(joined, "bill level") {
		t.Errorf("caveats = %q, want the k and granularity stated", joined)
	}
}

// Weighting the dense list heavily makes the dense ranking decide. In the
// scenario dense's own order is docs 1, 2, 3, 0, 4, so a large weight must
// reproduce it; a tiny one must reproduce BM25's ([0, 2]) and then dense for the rest.
func TestQuery_DenseWeightShiftsWhoDecides(t *testing.T) {
	e := newEnv(t)
	heavy, err := New(e.idx, e.ds, Options{DenseWeight: 1000}).Query(context.Background(), "alpha", 10)
	if err != nil {
		t.Fatal(err)
	}
	if got := strings.Join(docsOf(heavy, e.idx), ""); got != "XYZXW" { // docs 1,2,3,0,4
		t.Errorf("heavy dense weight order = %s, want XYZXW (dense's own order)", got)
	}
	light, _ := New(e.idx, e.ds, Options{DenseWeight: 0.001}).Query(context.Background(), "alpha", 10)
	if got := light.Results[0].Section; got != "Section 1" || light.Results[0].Snippet != "alpha alpha alpha xone" {
		t.Errorf("light dense weight top = %q, want BM25's first document (doc 0)", light.Results[0].Snippet)
	}
	if !strings.Contains(strings.Join(heavy.Caveats, " "), "dense weight 1000") {
		t.Error("the weight used must be stated in the caveats")
	}
}
