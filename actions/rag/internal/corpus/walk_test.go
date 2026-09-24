package corpus

import (
	"os"
	"path/filepath"
	"testing"
)

// buildFixture lays out a minimal govbot_data tree on disk mirroring real
// structure, so Walk is tested against the actual directory shape rather
// than a mocked interface. One bill has an amendment plus two real
// versions (mirrors IL's HB3262); one bill has only an amendment (must be
// reported as having no authoritative text); one bill has no files/ at all.
func buildFixture(t *testing.T) string {
	t.Helper()
	root := t.TempDir()

	write := func(path, content string) {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	billBase := filepath.Join(root, "repos", "il-legislation", "country:us", "state:il",
		"sessions", "104th", "bills")

	// Bill HB3262: Introduced + House Amendment 001 + Engrossed.
	// Engrossed should win as authoritative (rank 1 < Introduced's rank 3).
	write(filepath.Join(billBase, "HB3262", "metadata.json"), `{
		"identifier": "HB3262", "title": "Test Bill", "legislative_session": "104th",
			"subject": ["Planningandzoninglaw", "Airpollution"],
		"jurisdiction": {"id": "ocd-jurisdiction/country:us/state:il/government", "name": "Illinois"}
	}`)
	write(filepath.Join(billBase, "HB3262", "files", "bill_content_Introduced_extracted.txt"),
		"Title: \nSource: versions - Introduced\nMedia Type: text/html\n====\n\nintroduced body\n")
	write(filepath.Join(billBase, "HB3262", "files", "bill_content_House_Amendment_001_extracted.txt"),
		"Title: \nSource: versions - House Amendment 001\nMedia Type: text/html\n====\n\namendment body\n")
	write(filepath.Join(billBase, "HB3262", "files", "bill_content_Engrossed_extracted.txt"),
		"Title: \nSource: versions - Engrossed\nMedia Type: text/html\n====\n\nengrossed body\n")

	// Bill HB9999: only an amendment ever got extracted text. Must NOT be
	// silently promoted to authoritative — a bill with no non-amendment
	// text has no authoritative version at all.
	write(filepath.Join(billBase, "HB9999", "metadata.json"), `{
		"identifier": "HB9999", "title": "Amendment Only", "legislative_session": "104th",
		"jurisdiction": {"id": "ocd-jurisdiction/country:us/state:il/government", "name": "Illinois"}
	}`)
	write(filepath.Join(billBase, "HB9999", "files", "bill_content_Amendment_001_extracted.txt"),
		"Title: \nSource: versions - Amendment 001\nMedia Type: text/html\n====\n\namendment only\n")

	// Bill HB0001: metadata.json but no files/ directory at all (never scraped).
	write(filepath.Join(billBase, "HB0001", "metadata.json"), `{
		"identifier": "HB0001", "title": "No Text Yet", "legislative_session": "104th",
			"subject": ["Budgetact"],
		"jurisdiction": {"id": "ocd-jurisdiction/country:us/state:il/government", "name": "Illinois"}
	}`)

	return root
}

func TestWalk_SelectsMostAuthoritativeVersion(t *testing.T) {
	root := buildFixture(t)
	bills, stats, err := Walk(WalkOptions{GovbotDir: root})
	if err != nil {
		t.Fatal(err)
	}
	if stats.BillsFound != 3 {
		t.Fatalf("BillsFound = %d, want 3", stats.BillsFound)
	}
	if stats.AmendmentsFound != 2 {
		t.Fatalf("AmendmentsFound = %d, want 2", stats.AmendmentsFound)
	}

	var hb3262, hb9999 *Bill
	for i := range bills {
		switch bills[i].Identifier {
		case "HB3262":
			hb3262 = &bills[i]
		case "HB9999":
			hb9999 = &bills[i]
		}
	}
	if hb3262 == nil {
		t.Fatal("HB3262 not found")
	}
	auth, ok := hb3262.Authoritative()
	if !ok {
		t.Fatal("expected an authoritative version for HB3262")
	}
	if auth.Note != "Engrossed" {
		t.Errorf("authoritative version = %q, want %q (Engrossed should outrank Introduced)", auth.Note, "Engrossed")
	}
	if len(hb3262.Amendments()) != 1 {
		t.Errorf("Amendments() = %d, want 1", len(hb3262.Amendments()))
	}

	if hb9999 == nil {
		t.Fatal("HB9999 not found")
	}
	if _, ok := hb9999.Authoritative(); ok {
		t.Error("HB9999 has only an amendment; Authoritative() must report false, not promote the amendment")
	}
}

func TestWalk_JurisdictionFilter(t *testing.T) {
	root := buildFixture(t)
	bills, _, err := Walk(WalkOptions{GovbotDir: root, Jurisdictions: []string{"wy"}})
	if err != nil {
		t.Fatal(err)
	}
	if len(bills) != 0 {
		t.Fatalf("filtering to a jurisdiction with no cloned repo should return 0 bills, got %d", len(bills))
	}
}

// Subjects must survive both loadBill return paths: a bill with a files/
// directory (HB3262), one without (HB0001), and stay empty when the
// metadata has none (HB9999, as with IL and USA in the real corpus).
func TestWalk_CarriesSubjects(t *testing.T) {
	root := buildFixture(t)
	bills, _, err := Walk(WalkOptions{GovbotDir: root})
	if err != nil {
		t.Fatal(err)
	}
	want := map[string][]string{
		"HB3262": {"Planningandzoninglaw", "Airpollution"},
		"HB0001": {"Budgetact"},
		"HB9999": nil,
	}
	for _, b := range bills {
		w := want[b.Identifier]
		if len(b.Subjects) != len(w) {
			t.Errorf("%s: Subjects = %v, want %v", b.Identifier, b.Subjects, w)
			continue
		}
		for i := range w {
			if b.Subjects[i] != w[i] {
				t.Errorf("%s: Subjects[%d] = %q, want %q", b.Identifier, i, b.Subjects[i], w[i])
			}
		}
	}
}

func TestWalk_LocaleDerivedFromJurisdictionID(t *testing.T) {
	root := buildFixture(t)
	bills, _, err := Walk(WalkOptions{GovbotDir: root})
	if err != nil {
		t.Fatal(err)
	}
	for _, b := range bills {
		if b.Jurisdiction != "il" {
			t.Errorf("bill %s: Jurisdiction = %q, want %q", b.Identifier, b.Jurisdiction, "il")
		}
	}
}
