package main

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
)

// fakeRanker lets a test control exactly what "search" returns, without a
// real index or Ollama.
type fakeRanker struct {
	resp search.Response
	err  error
	// depth records the limit each call was asked for, so a test can check
	// that jurisdiction filtering over-fetches rather than filtering a
	// limit-sized list down to nothing.
	depth int
}

func (f *fakeRanker) Query(_ context.Context, _ string, limit int) (search.Response, error) {
	f.depth = limit
	return f.resp, f.err
}

func res(jur, bill string) search.Result {
	return search.Result{Jurisdiction: jur, BillID: bill, Title: "T", Snippet: "s", Repository: "r", Commit: "c", Path: "p"}
}

func TestSearchHandler_RejectsEmptyQuery(t *testing.T) {
	h := searchHandler(&fakeRanker{})
	_, _, err := h(context.Background(), nil, SearchInput{Query: "  "})
	if err == nil {
		t.Fatal("expected an error for an empty query")
	}
}

func TestSearchHandler_DefaultAndCappedLimit(t *testing.T) {
	r := &fakeRanker{resp: search.Response{Results: []search.Result{res("il", "A")}}}
	h := searchHandler(r)

	if _, _, err := h(context.Background(), nil, SearchInput{Query: "x"}); err != nil {
		t.Fatal(err)
	}
	if r.depth != defaultSearchLimit {
		t.Errorf("no limit given: asked ranker for %d, want default %d", r.depth, defaultSearchLimit)
	}

	if _, _, err := h(context.Background(), nil, SearchInput{Query: "x", Limit: 9999}); err != nil {
		t.Fatal(err)
	}
	if r.depth != maxSearchLimit {
		t.Errorf("huge limit given: asked ranker for %d, want capped at %d", r.depth, maxSearchLimit)
	}
}

func TestSearchHandler_TruncatesToLimitWhenUnscoped(t *testing.T) {
	r := &fakeRanker{resp: search.Response{Results: []search.Result{res("il", "A"), res("il", "B"), res("il", "C")}}}
	_, out, err := searchHandler(r)(context.Background(), nil, SearchInput{Query: "x", Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(out.Results) != 2 || out.Truncation.Returned != 2 {
		t.Fatalf("got %d results, Returned=%d, want 2", len(out.Results), out.Truncation.Returned)
	}
}

// The reason jurisdictionOverfetch exists: a naive implementation would ask
// the ranker for only `limit` results, then filter, and could come back with
// nothing even though relevant results of the right jurisdiction existed
// further down the real ranking.
func TestSearchHandler_JurisdictionFilterOverfetchesThenFilters(t *testing.T) {
	var results []search.Result
	for i := 0; i < 20; i++ {
		results = append(results, res("il", "ILBILL"))
	}
	results = append(results, res("ca", "CABILL")) // the one relevant result, ranked last
	r := &fakeRanker{resp: search.Response{Results: results}}

	_, out, err := searchHandler(r)(context.Background(), nil, SearchInput{Query: "x", Jurisdiction: "ca", Limit: 5})
	if err != nil {
		t.Fatal(err)
	}
	if r.depth <= defaultSearchLimit {
		t.Errorf("depth asked for = %d, want more than the plain limit when a jurisdiction filter is set", r.depth)
	}
	if len(out.Results) != 1 || out.Results[0].BillID != "CABILL" {
		t.Fatalf("got %+v, want exactly CABILL found despite ranking last", out.Results)
	}
	if out.Truncation.TotalMatching != 1 {
		t.Errorf("TotalMatching = %d, want 1", out.Truncation.TotalMatching)
	}
	joined := strings.Join(out.Caveats, " ")
	if !strings.Contains(joined, `"ca"`) {
		t.Errorf("caveats = %q, want the filtered jurisdiction named", joined)
	}
}

func TestSearchHandler_JurisdictionFilterRespectsLimit(t *testing.T) {
	r := &fakeRanker{resp: search.Response{Results: []search.Result{res("ca", "A"), res("ca", "B"), res("ca", "C")}}}
	_, out, err := searchHandler(r)(context.Background(), nil, SearchInput{Query: "x", Jurisdiction: "ca", Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(out.Results) != 2 || out.Truncation.Returned != 2 || out.Truncation.TotalMatching != 3 {
		t.Fatalf("truncation = %+v, want 2 returned of 3 matching", out.Truncation)
	}
}

// A dead embedding server (or any ranker failure) must become a tool error
// the model can see, not a swallowed empty result.
func TestSearchHandler_RankerFailurePropagates(t *testing.T) {
	r := &fakeRanker{err: errors.New("ollama is down")}
	_, _, err := searchHandler(r)(context.Background(), nil, SearchInput{Query: "x"})
	if err == nil || !strings.Contains(err.Error(), "ollama is down") {
		t.Fatalf("err = %v, want the ranker's failure to surface", err)
	}
}

func buildTestIndex() *index.Index {
	idx := index.New()
	add := func(kind index.Kind, bill, jur, sess, body string) {
		idx.AddDoc(index.Doc{Kind: kind, BillID: bill, Jurisdiction: jur, Session: sess, Body: body,
			WordCount: len(tokenize.Tokenize(body))}, tokenize.Tokenize(body))
	}
	add(index.KindPassage, "HB1", "il", "104th", "illinois text")
	add(index.KindPassage, "HB1", "ca", "20252026", "california text")
	idx.Finalize()
	return idx
}

func TestGetBillHandler_RequiresAllThreeFields(t *testing.T) {
	h := getBillHandler(buildTestIndex())
	for name, in := range map[string]GetBillInput{
		"missing jurisdiction": {Session: "104th", BillID: "HB1"},
		"missing session":      {Jurisdiction: "il", BillID: "HB1"},
		"missing bill_id":      {Jurisdiction: "il", Session: "104th"},
	} {
		if _, _, err := h(context.Background(), nil, in); err == nil {
			t.Errorf("%s: expected an error", name)
		}
	}
}

// The exact reason get_bill exists rather than reusing identifier matching
// alone: the same id in two jurisdictions must not be ambiguous.
func TestGetBillHandler_DisambiguatesByAllThreeKeys(t *testing.T) {
	h := getBillHandler(buildTestIndex())
	_, out, err := h(context.Background(), nil, GetBillInput{Jurisdiction: "ca", Session: "20252026", BillID: "HB1"})
	if err != nil {
		t.Fatal(err)
	}
	if len(out.Results) != 1 || out.Results[0].Jurisdiction != "ca" || out.Results[0].Snippet != "california text" {
		t.Fatalf("got %+v, want exactly the California HB1", out.Results)
	}
}

func TestGetBillHandler_NotFoundIsATopLevelError(t *testing.T) {
	_, _, err := getBillHandler(buildTestIndex())(context.Background(), nil, GetBillInput{Jurisdiction: "wy", Session: "2026", BillID: "NOPE"})
	if err == nil {
		t.Fatal("expected an error for a bill that does not exist")
	}
}

func TestSummarize_EmptyResultsSaysSo(t *testing.T) {
	if got := summarize(search.Response{}); !strings.Contains(got, "No results") {
		t.Errorf("summarize of empty response = %q, want it to say so plainly", got)
	}
}

func TestShortCommit(t *testing.T) {
	if got := shortCommit("abc"); got != "abc" {
		t.Errorf("short commit unchanged: got %q", got)
	}
	if got := shortCommit("607c8489002d1234567890"); got != "607c8489002d" {
		t.Errorf("long commit = %q, want truncated to 12 chars", got)
	}
}
