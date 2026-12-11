package search

import (
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
)

// The exact scenario LookupBill exists for: the same id in two jurisdictions.
// Measured on the real corpus (Phase 5/6): 1,447 bill ids are shared this way.
func TestLookupBill_DisambiguatesSharedID(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "SB105", Jurisdiction: "ca", Session: "20252026", Section: "Section 1", Body: "california text"})
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "SB105", Jurisdiction: "il", Session: "104th", Section: "Section 1", Body: "illinois text"})
	idx.Finalize()

	resp, ok := LookupBill(idx, "il", "104th", "SB105")
	if !ok {
		t.Fatal("expected a match")
	}
	if len(resp.Results) != 1 || resp.Results[0].Jurisdiction != "il" || resp.Results[0].Snippet != "illinois text" {
		t.Fatalf("got %+v, want exactly the Illinois bill", resp.Results)
	}
}

func TestLookupBill_ReturnsEveryChunkInDocumentOrder(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "HB0002", Jurisdiction: "wy", Session: "2026", Section: "", Body: "preamble"})
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "HB0002", Jurisdiction: "wy", Session: "2026", Section: "Section 1", Body: "first"})
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "HB0002", Jurisdiction: "wy", Session: "2026", Section: "Section 2", Body: "second"})
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "OTHER", Jurisdiction: "wy", Session: "2026", Body: "unrelated"})
	idx.Finalize()

	resp, ok := LookupBill(idx, "wy", "2026", "HB0002")
	if !ok || len(resp.Results) != 3 {
		t.Fatalf("got ok=%v, %d results, want 3", ok, len(resp.Results))
	}
	if resp.Results[0].Section != "" || resp.Results[1].Section != "Section 1" || resp.Results[2].Section != "Section 2" {
		t.Errorf("not in document order: sections %q, %q, %q", resp.Results[0].Section, resp.Results[1].Section, resp.Results[2].Section)
	}
	if resp.Query.Mode != "lookup" {
		t.Errorf("Mode = %q, want %q", resp.Query.Mode, "lookup")
	}
}

// The bill's own identity doc must not come back as one of its "chunks" — same
// reasoning as matchByIdentifier's exclusion (TestQuery_IdentifierMatch_ExcludesTheBillsOwnIdentityDoc).
func TestLookupBill_ExcludesTheBillsOwnIdentityDoc(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{Kind: index.KindIdentity, BillID: "HB1", Jurisdiction: "il", Session: "104th", Body: "HB1 · Title · IL 104th"})
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "HB1", Jurisdiction: "il", Session: "104th", Body: "the act provides"})
	idx.Finalize()

	resp, ok := LookupBill(idx, "il", "104th", "HB1")
	if !ok || len(resp.Results) != 1 || resp.Results[0].Kind != index.KindPassage {
		t.Fatalf("got ok=%v results=%+v, want only the passage doc", ok, resp.Results)
	}
}

func TestLookupBill_NoMatch(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{Kind: index.KindPassage, BillID: "HB1", Jurisdiction: "il", Session: "104th", Body: "x"})
	idx.Finalize()

	if _, ok := LookupBill(idx, "il", "105th", "HB1"); ok {
		t.Error("a different session must not match")
	}
	if _, ok := LookupBill(idx, "ca", "104th", "HB1"); ok {
		t.Error("a different jurisdiction must not match")
	}
}
