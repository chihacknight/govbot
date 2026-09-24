package eval

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/search"
)

func fakeSearch(byQuery map[string][]search.Result) Searcher {
	return func(q string) ([]search.Result, error) { return byQuery[q], nil }
}

func r(j, s, id, title string) search.Result {
	return search.Result{Jurisdiction: j, Session: s, BillID: id, Title: title, Snippet: "snippet\nfor " + id}
}

func TestLoadQuestions(t *testing.T) {
	p := filepath.Join(t.TempDir(), "q.tsv")
	os.WriteFile(p, []byte("# comment\n\nq1\ttopic\trent control\tlandlord tenant|rent increase\nq2\toffTopic\tx\n"), 0o644)
	if _, err := LoadQuestions(p); err == nil || !strings.Contains(err.Error(), "unknown category") {
		t.Fatalf("err = %v, want unknown category (categories are case-sensitive)", err)
	}
	os.WriteFile(p, []byte("q1\ttopic\trent control\tlandlord tenant| rent increase |\nq2\tofftopic\tbest pizza\n"), 0o644)
	qs, err := LoadQuestions(p)
	if err != nil {
		t.Fatal(err)
	}
	if len(qs) != 2 || len(qs[0].PoolQueries) != 2 || qs[0].PoolQueries[1] != "rent increase" {
		t.Errorf("unexpected questions: %+v", qs)
	}
}

func TestLoadQuestions_Rejects(t *testing.T) {
	for name, body := range map[string]string{
		"duplicate id":  "q1\ttopic\ta\nq1\ttopic\tb\n",
		"too few cols":  "q1\ttopic\n",
		"missing text":  "q1\ttopic\t \n",
		"too many cols": "q1\ttopic\ta\tb\tc\n",
	} {
		p := filepath.Join(t.TempDir(), "q.tsv")
		os.WriteFile(p, []byte(body), 0o644)
		if _, err := LoadQuestions(p); err == nil {
			t.Errorf("%s: expected an error", name)
		}
	}
}

func TestPoolCandidates_UnionsDedupesAndCaps(t *testing.T) {
	s := fakeSearch(map[string][]search.Result{
		"main": {r("il", "104th", "A", "a"), r("il", "104th", "A", "a"), r("il", "104th", "B", "b"), r("il", "104th", "C", "c")},
		"alt":  {r("il", "104th", "B", "b"), r("il", "104th", "D", "d"), r("il", "104th", "E", "e")},
	})
	q := Question{ID: "q", Category: CategoryTopic, Text: "main", PoolQueries: []string{"alt"}}

	got, _ := PoolCandidates(s, q, 2, 1, 10)
	keys := map[string]bool{}
	for _, c := range got {
		keys[c.Ref.BillID] = true
	}
	// main contributes its top 2 distinct bills (A, B); alt contributes 1 NEW bill (B is already
	// taken, so D), never E.
	if len(got) != 3 || !keys["A"] || !keys["B"] || !keys["D"] {
		t.Fatalf("got %v, want exactly A, B, D", keys)
	}

	if capped, _ := PoolCandidates(s, q, 3, 3, 2); len(capped) != 2 {
		t.Errorf("maxTotal not enforced: got %d", len(capped))
	}
}

func TestPoolCandidates_OrderIsStableAndNotScoreOrder(t *testing.T) {
	var many []search.Result
	for _, id := range strings.Split("A B C D E F G H", " ") {
		many = append(many, r("il", "1", id, id))
	}
	q := Question{ID: "q", Text: "main"}
	one, _ := PoolCandidates(fakeSearch(map[string][]search.Result{"main": many}), q, 8, 0, 8)
	two, _ := PoolCandidates(fakeSearch(map[string][]search.Result{"main": many}), q, 8, 0, 8)
	same, inRankOrder := true, true
	for i := range one {
		if one[i].Ref != two[i].Ref {
			same = false
		}
		if one[i].Ref.BillID != string(rune('A'+i)) {
			inRankOrder = false
		}
	}
	if !same {
		t.Error("candidate order must be identical across runs")
	}
	if inRankOrder {
		t.Error("candidates came back in rank order; they must be shuffled so ranking can't anchor the reviewer")
	}
}

func TestReview_RoundTrip(t *testing.T) {
	pooled := []Pooled{
		{Question: Question{ID: "q1", Category: CategoryTopic, Text: "rent control"},
			Candidates: []Candidate{
				{Ref: BillRef{"il", "104th", "HB1"}, Title: "Rent Act", Snippet: "x"},
				{Ref: BillRef{"ca", "20252026 Special Session 1", "AB 2"}, Title: "", Snippet: "y"}, // empty title, key with spaces
			}},
		{Question: Question{ID: "q2", Category: CategoryIdentifier, Text: "show me HR 1"}, AutoLabeled: true,
			Candidates: []Candidate{{Ref: BillRef{"usa", "119", "HR 1"}, Title: "Big Bill", Snippet: "z"}}},
		{Question: Question{ID: "q3", Category: CategoryOffTopic, Text: "best pizza"},
			Candidates: []Candidate{{Ref: BillRef{"il", "104th", "HB9"}, Title: "Food", Snippet: "w"}}},
	}
	text := RenderReview(pooled)

	// Mark the empty-title candidate, add a miss by hand.
	text = strings.Replace(text, "[ ] ca/20252026 Special Session 1/AB 2 —", "[x] ca/20252026 Special Session 1/AB 2 —", 1)
	text = strings.Replace(text, "## q3", "+ il/104th/HB1\n## q3", 1) // the '+' lands inside q2's section

	qs, problems := ParseReview(text, nil)
	if len(problems) != 0 {
		t.Fatalf("problems: %v", problems)
	}
	if len(qs) != 3 {
		t.Fatalf("got %d queries, want 3", len(qs))
	}
	if got := qs[0].Relevant; len(got) != 1 || got[0].BillID != "AB 2" || got[0].Session != "20252026 Special Session 1" {
		t.Errorf("q1 relevant = %+v, want only the marked AB 2 with its spaced session", got)
	}
	if got := qs[1].Relevant; len(got) != 2 || got[0].BillID != "HR 1" || got[1].BillID != "HB1" {
		t.Errorf("q2 relevant = %+v, want pre-marked HR 1 plus the added HB1", got)
	}
	if len(qs[2].Relevant) != 0 {
		t.Errorf("q3 (offtopic, nothing marked) relevant = %+v, want none", qs[2].Relevant)
	}
}

func TestParseReview_ReportsEveryProblem(t *testing.T) {
	text := "## q1 | topic | a\n[ ] il/1/A — t\n" +
		"## q2 | topic | b\n+ il/1/GHOST\n+ nonsense\n" // typo'd bill, malformed key
	exists := func(b BillRef) bool { return b.BillID != "GHOST" }
	_, problems := ParseReview(text, exists)
	joined := strings.Join(problems, "\n")
	for _, want := range []string{"GHOST", "not jurisdiction/session/bill_id"} {
		if !strings.Contains(joined, want) {
			t.Errorf("problems missing %q:\n%s", want, joined)
		}
	}
}

func TestParseReview_MarkedTwiceCountsOnce(t *testing.T) {
	text := "## q1 | topic | a\n[x] il/1/A — t\n+ il/1/A\n"
	qs, problems := ParseReview(text, nil)
	if len(problems) != 0 || len(qs[0].Relevant) != 1 {
		t.Fatalf("relevant = %+v problems = %v, want one entry", qs[0].Relevant, problems)
	}
}

func TestUnlabeled_OnlyNonOfftopicQuestionsWithNoMarks(t *testing.T) {
	text := "## q1 | topic | a\n[ ] il/1/A — t\n" + // unmarked: needs a label
		"## q2 | paraphrase | b\n[x] il/1/B — t\n" + // labeled
		"## q3 | offtopic | c\n[ ] il/1/C — t\n" + // unmarked but correct as is
		"## q4 | identifier | d\n[ ] il/1/D — t\n" // unmarked identifier: still needs a label
	qs, problems := ParseReview(text, nil)
	if len(problems) != 0 {
		t.Fatal(problems)
	}
	if got := strings.Join(Unlabeled(qs), ","); got != "q1,q4" {
		t.Errorf("Unlabeled = %q, want q1,q4", got)
	}
	kept := WithoutUnlabeled(qs)
	if len(kept) != 2 || kept[0].ID != "q2" || kept[1].ID != "q3" {
		t.Errorf("WithoutUnlabeled kept %+v, want q2 then q3 in order", kept)
	}
}

func TestPoolCandidates_SearchErrorIsReturned(t *testing.T) {
	failing := func(string) ([]search.Result, error) { return nil, errors.New("server down") }
	_, err := PoolCandidates(failing, Question{ID: "q", Text: "x"}, 5, 5, 10)
	if err == nil || !strings.Contains(err.Error(), "server down") {
		t.Fatalf("err = %v, want the searcher's error", err)
	}
}
