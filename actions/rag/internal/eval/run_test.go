package eval

import (
	"errors"
	"fmt"
	"math/rand"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
)

// plain adapts a searcher that cannot fail, so tests that don't care about
// errors stay short.
func plain(f func(string) []search.Result) Searcher {
	return func(q string) ([]search.Result, error) { return f(q), nil }
}

func mustRun(t *testing.T, gold []Query, s Searcher, k int) Report {
	t.Helper()
	rep, err := Run(gold, s, k)
	if err != nil {
		t.Fatal(err)
	}
	return rep
}

func res(jurisdiction, session, billID string, bm25 float64) search.Result {
	return search.Result{
		Jurisdiction: jurisdiction,
		Session:      session,
		BillID:       billID,
		Scores:       search.Scores{BM25: bm25},
	}
}

func ref(billID string) BillRef {
	return BillRef{Jurisdiction: "il", Session: "104th", BillID: billID}
}

func TestCollapseToBills_KeepsBestChunkPosition(t *testing.T) {
	results := []search.Result{
		res("il", "104th", "A", 9), res("il", "104th", "A", 8), res("il", "104th", "A", 7),
		res("il", "104th", "B", 6),
		res("il", "104th", "A", 5), // late chunk of A: must not move A or repeat it
	}
	got := CollapseToBills(results)
	want := []string{"il/104th/A", "il/104th/B"}
	if len(got) != len(want) || got[0] != want[0] || got[1] != want[1] {
		t.Fatalf("got %v, want %v", got, want)
	}
}

// The failure this collapse exists to prevent: bill A's chunks fill the top
// slots, so at k=2 the *chunk* list never reaches B. Judged per bill, B is
// the second bill and is found.
func TestRun_ManyChunksOfOneBillDoNotCrowdOutOthers(t *testing.T) {
	var chunks []search.Result
	for i := 0; i < 12; i++ {
		chunks = append(chunks, res("il", "104th", "A", float64(20-i)))
	}
	chunks = append(chunks, res("il", "104th", "B", 1))

	gold := []Query{{ID: "q", Category: CategoryTopic, Text: "x", Relevant: []BillRef{ref("B")}}}
	rep := mustRun(t, gold, plain(func(string) []search.Result { return chunks }), 2)

	if rep.Overall.Recall != 1 {
		t.Errorf("recall = %v, want 1", rep.Overall.Recall)
	}
	if rep.Overall.MRR != 0.5 {
		t.Errorf("MRR = %v, want 0.5 (B is the second distinct bill)", rep.Overall.MRR)
	}
}

// Sanity ceiling: a "ranking" made of exactly the gold answers scores 1.0.
func TestRun_OracleScoresPerfect(t *testing.T) {
	gold := []Query{
		{ID: "q1", Category: CategoryTopic, Text: "a", Relevant: []BillRef{ref("A1"), ref("A2")}},
		{ID: "q2", Category: CategoryParaphrase, Text: "b", Relevant: []BillRef{ref("B1")}},
	}
	byText := map[string][]search.Result{}
	for _, q := range gold {
		for _, r := range q.Relevant {
			byText[q.Text] = append(byText[q.Text], res(r.Jurisdiction, r.Session, r.BillID, 1))
		}
	}
	rep := mustRun(t, gold, plain(func(text string) []search.Result { return byText[text] }), 10)

	if rep.Overall.Recall != 1 || rep.Overall.MRR != 1 || rep.Overall.NDCG != 1 {
		t.Errorf("oracle overall = %+v, want recall/MRR/nDCG all 1", rep.Overall)
	}
}

// Sanity floor: a ranker that shuffles a large pool of bills, ignoring the
// query, should land near zero. If it scored high, the harness or the gold
// labels would be broken. Seeded, so the test is deterministic.
func TestRun_RandomRankerScoresNearZero(t *testing.T) {
	const pool = 400
	var gold []Query
	for i := 0; i < 50; i++ {
		gold = append(gold, Query{
			ID:       fmt.Sprintf("q%d", i),
			Category: CategoryTopic,
			Text:     fmt.Sprintf("q%d", i),
			Relevant: []BillRef{ref(fmt.Sprintf("B%d", i)), ref(fmt.Sprintf("B%d", i+50))},
		})
	}
	rng := rand.New(rand.NewSource(1))
	random := func(string) []search.Result {
		order := rng.Perm(pool)
		out := make([]search.Result, 0, pool)
		for _, n := range order {
			out = append(out, res("il", "104th", fmt.Sprintf("B%d", n), 0))
		}
		return out
	}
	rep := mustRun(t, gold, plain(random), 10)

	// Expected recall@10 is about 10/400 = 0.025; 0.15 leaves wide margin.
	if rep.Overall.Recall > 0.15 || rep.Overall.NDCG > 0.15 {
		t.Errorf("random ranker overall = %+v, want near 0", rep.Overall)
	}
}

func TestRun_OffTopicExcludedFromOverallButScoresRecorded(t *testing.T) {
	gold := []Query{
		{ID: "q1", Category: CategoryTopic, Text: "on", Relevant: []BillRef{ref("A")}},
		{ID: "q2", Category: CategoryOffTopic, Text: "off"},
	}
	searcher := func(text string) []search.Result {
		if text == "on" {
			return []search.Result{res("il", "104th", "A", 12)}
		}
		return []search.Result{res("il", "104th", "Z", 3.5)}
	}
	rep := mustRun(t, gold, plain(searcher), 10)

	if rep.Overall.Queries != 1 || rep.Overall.Recall != 1 {
		t.Errorf("overall = %+v, want 1 query with recall 1 (offtopic excluded)", rep.Overall)
	}
	off := rep.ByCategory[CategoryOffTopic]
	if off.Queries != 1 || off.TopScoreMean != 3.5 || off.Recall != 0 {
		t.Errorf("offtopic = %+v, want 1 query, top score 3.5, no metrics", off)
	}
}

func TestRun_PerCategoryBreakdown(t *testing.T) {
	gold := []Query{
		{ID: "t", Category: CategoryTopic, Text: "t", Relevant: []BillRef{ref("A")}},
		{ID: "i", Category: CategoryIdentifier, Text: "i", Relevant: []BillRef{ref("B")}},
	}
	searcher := func(text string) []search.Result {
		if text == "t" {
			return []search.Result{res("il", "104th", "A", 5)} // hit
		}
		return []search.Result{res("il", "104th", "X", 5)} // miss
	}
	rep := mustRun(t, gold, plain(searcher), 10)

	if got := rep.ByCategory[CategoryTopic].Recall; got != 1 {
		t.Errorf("topic recall = %v, want 1", got)
	}
	if got := rep.ByCategory[CategoryIdentifier].Recall; got != 0 {
		t.Errorf("identifier recall = %v, want 0", got)
	}
	if got := rep.Overall.Recall; got != 0.5 {
		t.Errorf("overall recall = %v, want 0.5", got)
	}
}

// End to end through a real (tiny) BM25 index: two chunks of bill A, one of
// bill B. Searching a term only in B must return B first, and searching a
// term in both of A's chunks must collapse them to one bill.
func TestBM25Searcher_ThroughRealIndex(t *testing.T) {
	idx := index.New()
	add := func(billID, body string) {
		idx.AddDoc(index.Doc{
			BillID: billID, Jurisdiction: "il", Session: "104th",
			Body: body, WordCount: len(tokenize.Tokenize(body)),
		}, tokenize.Tokenize(body))
	}
	add("A", "landlord tenant deposit")
	add("A", "landlord tenant eviction notice")
	add("B", "pizza oven permit")
	idx.Finalize()

	gold := []Query{
		{ID: "q1", Category: CategoryTopic, Text: "landlord", Relevant: []BillRef{ref("A")}},
		{ID: "q2", Category: CategoryTopic, Text: "pizza", Relevant: []BillRef{ref("B")}},
	}
	rep := mustRun(t, gold, BM25Searcher(idx, DefaultChunkDepth), 10)

	if rep.Overall.MRR != 1 || rep.Overall.Recall != 1 {
		t.Errorf("overall = %+v, want MRR and recall 1", rep.Overall)
	}
	if got := rep.PerQuery[0].Retrieved; len(got) != 1 || got[0] != "il/104th/A" {
		t.Errorf("q1 retrieved = %v, want [il/104th/A] (two chunks collapsed to one bill)", got)
	}
	if rep.PerQuery[0].TopScore <= 0 {
		t.Errorf("q1 top score = %v, want > 0", rep.PerQuery[0].TopScore)
	}
}

// A failing ranker must stop the run, naming the query, not score as "no results".
func TestRun_SearcherErrorStopsTheRunLoudly(t *testing.T) {
	gold := []Query{
		{ID: "q1", Category: CategoryTopic, Text: "fine", Relevant: []BillRef{ref("A")}},
		{ID: "q2", Category: CategoryTopic, Text: "breaks", Relevant: []BillRef{ref("B")}},
	}
	s := func(text string) ([]search.Result, error) {
		if text == "breaks" {
			return nil, errors.New("embedding server is down")
		}
		return []search.Result{res("il", "104th", "A", 1)}, nil
	}
	rep, err := Run(gold, s, 10)
	if err == nil || !strings.Contains(err.Error(), "q2") || !strings.Contains(err.Error(), "embedding server is down") {
		t.Fatalf("err = %v, want it to name q2 and the cause", err)
	}
	if len(rep.PerQuery) != 0 {
		t.Error("a failed run must not return a partial report that could be mistaken for a result")
	}
}

func TestRun_DenseScoreIsTheTopScore(t *testing.T) {
	d := 0.83
	gold := []Query{{ID: "q", Category: CategoryOffTopic, Text: "x"}}
	s := plain(func(string) []search.Result {
		r := res("il", "104th", "A", 0)
		r.Scores.Dense = &d
		return []search.Result{r}
	})
	rep := mustRun(t, gold, s, 10)
	if got := rep.ByCategory[CategoryOffTopic].TopScoreMean; got != 0.83 {
		t.Errorf("top score = %v, want the dense cosine 0.83", got)
	}
}

// Scoping drops other jurisdictions' results before scoring, so a search that
// finds on-topic bills elsewhere is not penalized for labels that only cover one place.
func TestRun_ScopedQueryIgnoresOtherJurisdictions(t *testing.T) {
	results := []search.Result{
		res("usa", "119", "HR 1", 9), res("usa", "119", "HR 2", 8), res("usa", "119", "HR 3", 7),
		res("ca", "20252026", "AB1", 6),
	}
	answer := []BillRef{{Jurisdiction: "ca", Session: "20252026", BillID: "AB1"}}
	s := plain(func(string) []search.Result { return results })

	unscoped := mustRun(t, []Query{{ID: "q", Category: CategoryTopic, Text: "x", Relevant: answer}}, s, 2)
	scoped := mustRun(t, []Query{{ID: "q", Category: CategoryTopic, Text: "x", Jurisdiction: "ca", Relevant: answer}}, s, 2)
	if unscoped.Overall.Recall != 0 {
		t.Errorf("unscoped recall = %v, want 0 (three federal bills fill the top 2)", unscoped.Overall.Recall)
	}
	if scoped.Overall.Recall != 1 || scoped.Overall.MRR != 1 {
		t.Errorf("scoped = %+v, want the California bill found first", scoped.Overall)
	}
}
