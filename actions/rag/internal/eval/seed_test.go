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
