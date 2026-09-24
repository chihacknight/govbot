package eval

import (
	"fmt"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
)

// billWithText returns a corpus.Bill with one authoritative version, so
// Authoritative() succeeds — the minimum needed for it to be seed-eligible.
func billWithText(jurisdiction, session, id, title string) corpus.Bill {
	return corpus.Bill{
		Identifier:         id,
		Title:              title,
		LegislativeSession: session,
		Jurisdiction:       jurisdiction,
		Versions:           []corpus.Version{{Note: "Enrolled", Rank: 0, TextPath: "/x/" + id}},
	}
}

func billWithNoText(jurisdiction, session, id, title string) corpus.Bill {
	return corpus.Bill{
		Identifier: id, Title: title, LegislativeSession: session, Jurisdiction: jurisdiction,
		// No Versions at all: Authoritative() must report false.
	}
}

func TestSeedIdentifierQueries_OneCorrectAnswerPerBill(t *testing.T) {
	bills := []corpus.Bill{
		billWithText("wy", "2026", "HB0002", "Fast Track Permits Act"),
		billWithText("il", "104th", "HB3262", "Test Bill"),
	}
	qs := SeedIdentifierQueries(bills, 10)
	if len(qs) != 2 {
		t.Fatalf("got %d queries, want 2", len(qs))
	}
	for i, q := range qs {
		if q.Category != CategoryIdentifier {
			t.Errorf("query %d: Category = %q, want %q", i, q.Category, CategoryIdentifier)
		}
		if len(q.Relevant) != 1 {
			t.Errorf("query %d: %d relevant bills, want exactly 1", i, len(q.Relevant))
		}
	}
	if qs[0].Relevant[0] != (BillRef{Jurisdiction: "wy", Session: "2026", BillID: "HB0002"}) {
		t.Errorf("query 0 relevant = %+v, want WY HB0002", qs[0].Relevant[0])
	}
}

func TestSeedIdentifierQueries_SkipsBillsWithNoAuthoritativeText(t *testing.T) {
	bills := []corpus.Bill{
		billWithText("wy", "2026", "HB0002", "Has Text"),
		billWithNoText("wy", "2026", "HB0003", "No Text Yet"),
	}
	qs := SeedIdentifierQueries(bills, 10)
	if len(qs) != 1 {
		t.Fatalf("got %d queries, want 1 (the bill with no authoritative text must be skipped)", len(qs))
	}
}

func TestSeedTitleQueries_SkipsDuplicateTitles(t *testing.T) {
	bills := []corpus.Bill{
		billWithText("il", "104th", "HB1", "Budget Act"),
		billWithText("il", "104th", "HB2", "Budget Act"), // duplicate title: both must be excluded
		billWithText("wy", "2026", "HB0002", "Fast Track Permits Act"),
	}
	qs := SeedTitleQueries(bills, 10)
	if len(qs) != 1 {
		t.Fatalf("got %d queries, want 1 (only the unique title)", len(qs))
	}
	if qs[0].Text != "Fast Track Permits Act" {
		t.Errorf("Text = %q, want the unique title", qs[0].Text)
	}
	if qs[0].Relevant[0].BillID != "HB0002" {
		t.Errorf("Relevant = %+v, want HB0002", qs[0].Relevant)
	}
}

func TestSeedTitleQueries_CaseAndWhitespaceInsensitiveDuplicateCheck(t *testing.T) {
	bills := []corpus.Bill{
		billWithText("il", "104th", "HB1", "Budget Act"),
		billWithText("il", "104th", "HB2", "  budget act  "),
	}
	qs := SeedTitleQueries(bills, 10)
	if len(qs) != 0 {
		t.Fatalf("got %d queries, want 0 (titles differ only by case/whitespace, still a duplicate)", len(qs))
	}
}

func TestEvenSample_CapsAndSpreadsAcrossTheWholeSlice(t *testing.T) {
	var items []corpus.Bill
	for i := 0; i < 100; i++ {
		items = append(items, billWithText("x", "1", fmt.Sprintf("B%d", i), "t"))
	}

	sample := evenSample(items, 100)
	if len(sample) != 100 {
		t.Errorf("no cap needed: got %d, want all 100", len(sample))
	}

	sample = evenSample(items, 10)
	if len(sample) != 10 {
		t.Fatalf("got %d, want 10", len(sample))
	}
	// Spread, not just the first 10: the last sampled bill must come from
	// well past the start of the 100-item slice.
	last := sample[len(sample)-1].Identifier
	if last == "B9" {
		t.Errorf("last sampled bill = %q, want one spread near the end of the slice, not the first 10", last)
	}

	// Deterministic: re-running produces the identical sample.
	again := evenSample(items, 10)
	for i := range sample {
		if sample[i].Identifier != again[i].Identifier {
			t.Fatal("evenSample is not deterministic across identical calls")
		}
	}
}

func withSubjects(b corpus.Bill, subjects ...string) corpus.Bill {
	b.Subjects = subjects
	return b
}

func TestGroupBySubject_ExcludesBillsWithNoIndexableText(t *testing.T) {
	bills := []corpus.Bill{
		withSubjects(billWithText("ca", "20252026", "AB1", "t"), "Airpollution"),
		withSubjects(billWithNoText("ca", "20252026", "AB2", "t"), "Airpollution"), // can never be retrieved
	}
	got := GroupBySubject(bills)["Airpollution"]
	if len(got) != 1 || got[0].Identifier != "AB1" {
		t.Fatalf("got %v, want only AB1 (AB2 has no authoritative text)", got)
	}
}

func TestGroupBySubject_DuplicateTagCountsOnceAndBlankIgnored(t *testing.T) {
	bills := []corpus.Bill{
		withSubjects(billWithText("ca", "20252026", "AB1", "t"), "Vehicles", "Vehicles", ""),
	}
	groups := GroupBySubject(bills)
	if len(groups["Vehicles"]) != 1 {
		t.Errorf("Vehicles has %d bills, want 1", len(groups["Vehicles"]))
	}
	if _, ok := groups[""]; ok {
		t.Error("blank subject must not form a group")
	}
}

func TestListSubjects_RangeAndOrder(t *testing.T) {
	var bills []corpus.Bill
	add := func(id string, subjects ...string) {
		bills = append(bills, withSubjects(billWithText("ca", "20252026", id, "t"), subjects...))
	}
	add("A", "Big", "Mid")
	add("B", "Big", "Mid")
	add("C", "Big", "Solo")
	add("D", "Big")

	got := ListSubjects(bills, 2, 3)
	if len(got) != 1 || got[0].Subject != "Mid" {
		t.Fatalf("got %+v, want only Mid (Big has 4 > max, Solo has 1 < min)", got)
	}

	all := ListSubjects(bills, 1, 10)
	want := []string{"Big", "Mid", "Solo"} // by count desc: 4, 2, 1
	for i, s := range all {
		if s.Subject != want[i] {
			t.Errorf("position %d = %q, want %q", i, s.Subject, want[i])
		}
	}
}

func TestSeedSubjectQueries_RelevantSetIsEveryTaggedBill(t *testing.T) {
	bills := []corpus.Bill{
		withSubjects(billWithText("ca", "20252026", "AB1", "t"), "Airpollution"),
		withSubjects(billWithText("ca", "20252026", "AB2", "t"), "Airpollution", "Energy"),
		withSubjects(billWithText("ca", "20252026", "AB3", "t"), "Energy"),
	}
	qs, err := SeedSubjectQueries(bills, []SubjectPhrasing{
		{Subject: "Airpollution", Category: CategoryTopic, Text: "air pollution rules"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(qs) != 1 || qs[0].Text != "air pollution rules" || qs[0].ID != "subject-Airpollution" {
		t.Fatalf("unexpected query: %+v", qs)
	}
	if qs[0].Jurisdiction != "ca" {
		t.Errorf("Jurisdiction = %q, want ca: every answer is a California bill", qs[0].Jurisdiction)
	}
	rel := qs[0].RelevantSet()
	if len(rel) != 2 || !rel["ca/20252026/AB1"] || !rel["ca/20252026/AB2"] {
		t.Errorf("relevant = %v, want exactly AB1 and AB2", rel)
	}
}

func TestSeedSubjectQueries_UnknownSubjectIsAnError(t *testing.T) {
	bills := []corpus.Bill{withSubjects(billWithText("ca", "20252026", "AB1", "t"), "Energy")}
	_, err := SeedSubjectQueries(bills, []SubjectPhrasing{{Subject: "Enrgy", Category: CategoryTopic, Text: "x"}})
	if err == nil {
		t.Fatal("expected an error for a subject no bill carries (a typo must not silently drop a query)")
	}
}

// The regression this exists for: an id shared by two jurisdictions is ONE
// query whose answer is BOTH bills, not two queries each naming one.
func TestSeedIdentifierQueries_SharedIdentifierListsEveryBill(t *testing.T) {
	bills := []corpus.Bill{
		billWithText("il", "104th", "HR1019", "State resolution"),
		billWithText("usa", "119", "HR 1019", "Federal bill"), // same id once whitespace is ignored
		billWithText("wy", "2026", "HB0002", "Other"),
		billWithNoText("ca", "20252026", "HR1019", "no text"), // can't be retrieved: not an answer
	}
	qs := SeedIdentifierQueries(bills, 10)
	if len(qs) != 2 {
		t.Fatalf("got %d queries, want 2 (HR1019 and HR 1019 are one identifier)", len(qs))
	}
	rel := qs[0].RelevantSet()
	if len(rel) != 2 || !rel["il/104th/HR1019"] || !rel["usa/119/HR 1019"] {
		t.Errorf("relevant = %v, want both the Illinois and the federal bill", rel)
	}
	if len(qs[1].Relevant) != 1 {
		t.Errorf("HB0002 relevant = %v, want just itself", qs[1].Relevant)
	}
}
