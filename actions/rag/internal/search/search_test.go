package search

import (
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
)

func addDoc(idx *index.Index, doc index.Doc) {
	idx.AddDoc(doc, tokenize.Tokenize(doc.Body))
}

// TestQuery_RentDoesNotMatchTrenton reproduces PR #122's own documented
// false positive end to end, through the real Query entry point rather
// than just the tokenizer in isolation: a bill mentioning "Trenton" (a
// proper noun) must not be returned by a search for "rent".
func TestQuery_RentDoesNotMatchTrenton(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "APPT1", WordCount: 3, Body: "APPOINT-Trenton TABER to the board"})
	addDoc(idx, index.Doc{BillID: "RENT1", WordCount: 5, Body: "This act restricts rent increases for tenants"})
	idx.Finalize()

	resp := Query(idx, "rent", 10)

	for _, r := range resp.Results {
		if r.BillID == "APPT1" {
			t.Fatalf("search for %q incorrectly matched %q (the exact false positive PR #122 documented)", "rent", "APPOINT-Trenton TABER")
		}
	}
	if len(resp.Results) != 1 || resp.Results[0].BillID != "RENT1" {
		t.Fatalf("expected exactly RENT1 to match, got %+v", resp.Results)
	}
}

// TestQuery_IdentifierMatch_BeatsCoincidentalBodyTextCollision reproduces
// the exact real scenario found while testing this end to end: Wyoming's
// bill is genuinely "HB0002", but Illinois's HB2 happens to contain the
// literal string "HB0002" in its own document header (that jurisdiction's
// zero-padding convention). A search for "HB0002" must return Wyoming's
// bill by identifier, not Illinois's by a coincidental body-text hit.
func TestQuery_IdentifierMatch_BeatsCoincidentalBodyTextCollision(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{
		BillID: "HB2", Jurisdiction: "il",
		Body: "Full Text of HB0002 Illinois General Assembly ILGA.GOV", // real collision text
	})
	addDoc(idx, index.Doc{
		BillID: "HB0002", Jurisdiction: "wy",
		Body: "AN ACT relating to city, county, state and local powers", // WY's HB0002, no self-reference left after cleaning
	})
	idx.Finalize()

	resp := Query(idx, "HB0002", 10)

	if resp.Query.Mode != "identifier" {
		t.Fatalf("Mode = %q, want %q", resp.Query.Mode, "identifier")
	}
	if len(resp.Results) != 1 || resp.Results[0].BillID != "HB0002" || resp.Results[0].Jurisdiction != "wy" {
		t.Fatalf("expected exactly Wyoming's HB0002, got %+v", resp.Results)
	}
}

func TestQuery_IdentifierMatch_CaseAndWhitespaceInsensitive(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "HR 1", Jurisdiction: "usa", Body: "some federal bill text"})
	idx.Finalize()

	for _, q := range []string{"HR 1", "hr1", "Hr 1", "  hr1  "} {
		resp := Query(idx, q, 10)
		if len(resp.Results) != 1 || resp.Results[0].BillID != "HR 1" {
			t.Errorf("query %q: expected a match for \"HR 1\", got %+v", q, resp.Results)
		}
	}
}

func TestQuery_IdentifierMatch_ReturnsEveryChunkOfTheBill(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "HB0002", Section: "", Body: "preamble text"})
	addDoc(idx, index.Doc{BillID: "HB0002", Section: "Section 1", Body: "first section text"})
	addDoc(idx, index.Doc{BillID: "HB0002", Section: "Section 2", Body: "second section text"})
	addDoc(idx, index.Doc{BillID: "OTHER", Body: "unrelated bill"})
	idx.Finalize()

	resp := Query(idx, "HB0002", 10)
	if len(resp.Results) != 3 {
		t.Fatalf("expected all 3 chunks of HB0002, got %d: %+v", len(resp.Results), resp.Results)
	}
	// Must come back in original document order, not scrambled.
	if resp.Results[0].Section != "" || resp.Results[1].Section != "Section 1" || resp.Results[2].Section != "Section 2" {
		t.Errorf("expected chunks in document order, got sections: %q, %q, %q",
			resp.Results[0].Section, resp.Results[1].Section, resp.Results[2].Section)
	}
}

func TestQuery_IdentifierMatch_DoesNotCollapseZeroPadding(t *testing.T) {
	// "HB2" and "HB0002" must stay distinct: they are genuinely different
	// bills from different states, not the same bill formatted two ways.
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "HB2", Jurisdiction: "il", Body: "illinois bill text"})
	idx.Finalize()

	resp := Query(idx, "HB0002", 10)
	if resp.Query.Mode == "identifier" {
		t.Errorf("\"HB0002\" must not identifier-match \"HB2\" — got results %+v", resp.Results)
	}
}

// TestQuery_IdentifierEmbeddedInSentence is the exact deferred case from
// Phase 3: a bill's own id, appearing inside an ordinary sentence, must
// still resolve deterministically — not fall through to BM25 and risk a
// coincidental body-text collision like Illinois's HB2 (see
// TestQuery_IdentifierMatch_BeatsCoincidentalBodyTextCollision).
func TestQuery_IdentifierEmbeddedInSentence(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{
		BillID: "HB2", Jurisdiction: "il",
		Body: "Full Text of HB0002 Illinois General Assembly ILGA.GOV",
	})
	addDoc(idx, index.Doc{
		BillID: "HB0002", Jurisdiction: "wy",
		Body: "AN ACT relating to city, county, state and local powers",
	})
	idx.Finalize()

	resp := Query(idx, "show me HB0002", 10)

	if resp.Query.Mode != "identifier" {
		t.Fatalf("Mode = %q, want %q", resp.Query.Mode, "identifier")
	}
	if len(resp.Results) != 1 || resp.Results[0].BillID != "HB0002" || resp.Results[0].Jurisdiction != "wy" {
		t.Fatalf("expected exactly Wyoming's HB0002, got %+v", resp.Results)
	}
}

// TestQuery_OrdinaryWordsWithANumberAreNotHijacked: "chapter 13" has the
// shape of an identifier, so it IS extracted as a candidate — the protection
// is that no bill is actually identified "CHAPTER13", so the query must fall
// through to BM25 rather than become an empty identifier response.
func TestQuery_OrdinaryWordsWithANumberAreNotHijacked(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "SB100", Body: "chapter 13 bankruptcy exemptions for residents"})
	idx.Finalize()

	resp := Query(idx, "chapter 13 bankruptcy", 10)

	if resp.Query.Mode != "bm25" {
		t.Fatalf("Mode = %q, want %q (no bill is identified \"CHAPTER13\")", resp.Query.Mode, "bm25")
	}
	if len(resp.Results) != 1 || resp.Results[0].BillID != "SB100" {
		t.Fatalf("expected the BM25 match on SB100, got %+v", resp.Results)
	}
}

// TestQuery_IdentifierShapeWithoutAMatchFallsToBM25 checks the second
// guard: a candidate that does look like an id (short letters + digits)
// but doesn't match any bill actually in the index must not hijack the
// query into an empty identifier response — it should still fall through
// to ordinary BM25 search.
func TestQuery_IdentifierShapeWithoutAMatchFallsToBM25(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "SB100", Body: "zoning rules for HB50 corridor overlay districts"})
	idx.Finalize()

	resp := Query(idx, "is HB50 related to zoning", 10)

	if resp.Query.Mode != "bm25" {
		t.Fatalf("Mode = %q, want %q (no bill is actually identified \"HB50\")", resp.Query.Mode, "bm25")
	}
	if len(resp.Results) != 1 || resp.Results[0].BillID != "SB100" {
		t.Fatalf("expected the BM25 match on SB100, got %+v", resp.Results)
	}
}

// TestQuery_IdentifierMatch_ExcludesTheBillsOwnIdentityDoc: once a bill is
// found by id, matchByIdentifier must return its real content, not the
// synthetic per-bill identity document build.go also indexes (see
// index.KindIdentity) — that doc's Body is just the header text already
// reported in every result's Title/Jurisdiction/Session fields, so mixing
// it into "every chunk of the bill" would be noise, not an answer.
func TestQuery_IdentifierMatch_ExcludesTheBillsOwnIdentityDoc(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "HB0002", Kind: index.KindIdentity, Body: "HB0002 · Fast Track Permits Act · WY 2026"})
	addDoc(idx, index.Doc{BillID: "HB0002", Kind: index.KindPassage, Body: "an act relating to permits"})
	idx.Finalize()

	resp := Query(idx, "HB0002", 10)
	if len(resp.Results) != 1 {
		t.Fatalf("expected only the passage doc, got %d results: %+v", len(resp.Results), resp.Results)
	}
	if resp.Results[0].Kind != index.KindPassage {
		t.Errorf("Kind = %q, want %q (the identity doc must be excluded)", resp.Results[0].Kind, index.KindPassage)
	}
}

// TestQuery_ResultAlwaysCarriesTheSourceDocsKind checks both response
// paths tag every result with the source Doc's Kind — a caller (a future
// MCP server) needs this to tell a bill's own identity marker apart from
// its actual text.
func TestQuery_ResultAlwaysCarriesTheSourceDocsKind(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "HB1", Kind: index.KindIdentity, Body: "HB1 Title Act"})
	addDoc(idx, index.Doc{BillID: "HB1", Kind: index.KindPassage, Body: "the act provides zoning relief"})
	idx.Finalize()

	// BM25 path: a topical query can surface either kind.
	bm25Resp := Query(idx, "zoning", 10)
	if len(bm25Resp.Results) != 1 || bm25Resp.Results[0].Kind != index.KindPassage {
		t.Fatalf("BM25 path: expected the passage doc tagged %q, got %+v", index.KindPassage, bm25Resp.Results)
	}

	// Identifier path: already covered by the exclusion test above, but
	// confirm the surviving result is explicitly tagged, not a zero value.
	idResp := Query(idx, "HB1", 10)
	if len(idResp.Results) != 1 || idResp.Results[0].Kind != index.KindPassage {
		t.Fatalf("identifier path: expected the passage doc tagged %q, got %+v", index.KindPassage, idResp.Results)
	}
}

func TestQuery_ResultsRankedDescending(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "LOW", WordCount: 10, Body: "rent is mentioned once here among other words"})
	addDoc(idx, index.Doc{BillID: "HIGH", WordCount: 4, Body: "rent rent rent rent"})
	idx.Finalize()

	resp := Query(idx, "rent", 10)
	if len(resp.Results) != 2 {
		t.Fatalf("expected 2 results, got %d", len(resp.Results))
	}
	if resp.Results[0].BillID != "HIGH" {
		t.Errorf("expected HIGH (denser match) ranked first, got %q first", resp.Results[0].BillID)
	}
	if resp.Results[0].Scores.BM25 < resp.Results[1].Scores.BM25 {
		t.Error("results must be sorted by descending BM25 score")
	}
}

func TestQuery_TruncationReportsWhatWasCut(t *testing.T) {
	idx := index.New()
	for i := 0; i < 5; i++ {
		addDoc(idx, index.Doc{BillID: "X", WordCount: 1, Body: "rent"})
	}
	idx.Finalize()

	resp := Query(idx, "rent", 2)
	if resp.Truncation.Returned != 2 {
		t.Errorf("Returned = %d, want 2", resp.Truncation.Returned)
	}
	if resp.Truncation.TotalMatching != 5 {
		t.Errorf("TotalMatching = %d, want 5", resp.Truncation.TotalMatching)
	}
	if len(resp.Results) != 2 {
		t.Errorf("len(Results) = %d, want 2", len(resp.Results))
	}
}

func TestQuery_NoMatches(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "X", WordCount: 1, Body: "housing"})
	idx.Finalize()

	resp := Query(idx, "zoning", 10)
	if len(resp.Results) != 0 || resp.Truncation.TotalMatching != 0 {
		t.Errorf("expected zero results for a term absent from the corpus, got %+v", resp)
	}
}

func TestQuery_DenseAndRRFAreNilUntilLaterPhases(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "X", WordCount: 1, Body: "rent"})
	idx.Finalize()

	resp := Query(idx, "rent", 10)
	if resp.Results[0].Scores.Dense != nil {
		t.Error("Dense must be nil (JSON null) until Phase 5 wires in embeddings")
	}
	if resp.Results[0].Scores.RRF != nil {
		t.Error("RRF must be nil (JSON null) until Phase 6 wires in fusion")
	}
	if resp.Query.Mode != "bm25" {
		t.Errorf("Mode = %q, want %q", resp.Query.Mode, "bm25")
	}
}

func TestTruncateSnippet(t *testing.T) {
	short := "a short snippet"
	if got := truncateSnippet(short, 240); got != short {
		t.Errorf("short text should pass through unchanged, got %q", got)
	}

	long := strings.Repeat("word ", 100)
	got := truncateSnippet(long, 10)
	if r := []rune(got); len(r) != 11 || r[10] != '…' { // 10 runes + the ellipsis
		t.Errorf("truncateSnippet(_, 10) = %q, want 10 runes + ellipsis", got)
	}
}

// Federal resolution types are longer than any state prefix: an earlier
// 4-letter cap missed both of these on the real corpus.
func TestExtractIdentifierCandidates_LongFederalPrefixes(t *testing.T) {
	for query, want := range map[string]string{
		"show me HJRES 5":        "HJRES 5",
		"what does SCONRES 7 do": "SCONRES 7",
		"HCONRES12 and the rest": "HCONRES12",
	} {
		got := extractIdentifierCandidates(query)
		if len(got) == 0 || got[0] != want {
			t.Errorf("extractIdentifierCandidates(%q) = %v, want first %q", query, got, want)
		}
	}
}

func TestQuery_LongFederalIdentifierResolves(t *testing.T) {
	idx := index.New()
	addDoc(idx, index.Doc{BillID: "SCONRES 7", Jurisdiction: "usa", Kind: index.KindPassage, Body: "concurrent resolution text"})
	addDoc(idx, index.Doc{BillID: "SCONRES 1", Jurisdiction: "usa", Kind: index.KindPassage, Body: "another resolution"})
	idx.Finalize()

	resp := Query(idx, "show me SCONRES 7", 10)
	if resp.Query.Mode != "identifier" || len(resp.Results) != 1 || resp.Results[0].BillID != "SCONRES 7" {
		t.Fatalf("mode=%q results=%+v, want exactly SCONRES 7 via identifier mode", resp.Query.Mode, resp.Results)
	}
}

// The bug this exists for, measured on the real corpus: CA SB105 has 797
// chunks and IL SB105 has 33, so in document order any limit under 797 hid
// the Illinois bill entirely. Every matching bill must be visible in a small
// window, and each must still read in its own document order.
func TestQuery_IdentifierSharedByBillsInterleavesSoALimitShowsBoth(t *testing.T) {
	idx := index.New()
	for i := 0; i < 5; i++ {
		addDoc(idx, index.Doc{BillID: "SB105", Jurisdiction: "ca", Session: "s", Kind: index.KindPassage, Section: string(rune('a' + i)), Body: "big"})
	}
	for i := 0; i < 2; i++ {
		addDoc(idx, index.Doc{BillID: "SB105", Jurisdiction: "il", Session: "s", Kind: index.KindPassage, Section: string(rune('x' + i)), Body: "small"})
	}
	idx.Finalize()

	small := Query(idx, "SB105", 4)
	got := ""
	for _, r := range small.Results {
		got += r.Jurisdiction + ":" + r.Section + " "
	}
	if got != "ca:a il:x ca:b il:y " {
		t.Errorf("limit 4 = %q, want both bills alternating: ca:a il:x ca:b il:y", got)
	}
	if small.Truncation.TotalMatching != 7 {
		t.Errorf("TotalMatching = %d, want 7 (interleaving must not drop chunks)", small.Truncation.TotalMatching)
	}

	all := Query(idx, "SB105", 0)
	var ca []string
	for _, r := range all.Results {
		if r.Jurisdiction == "ca" {
			ca = append(ca, r.Section)
		}
	}
	if len(all.Results) != 7 || len(ca) != 5 || ca[0] != "a" || ca[4] != "e" {
		t.Errorf("full listing lost chunks or reordered a bill: %d results, ca sections %v", len(all.Results), ca)
	}
}
