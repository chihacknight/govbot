package index

import (
	"path/filepath"
	"testing"
)

func TestAddDoc_AssignsIDByPosition(t *testing.T) {
	idx := New()
	idx.AddDoc(Doc{BillID: "HB0001"}, []string{"a", "b"})
	idx.AddDoc(Doc{BillID: "HB0002", ID: 99}, []string{"a", "c"}) // caller-set ID must be ignored

	if idx.Docs[0].ID != 0 || idx.Docs[1].ID != 1 {
		t.Fatalf("expected IDs 0,1 by position, got %d,%d", idx.Docs[0].ID, idx.Docs[1].ID)
	}
}

func TestAddDoc_PostingsRecordTermFrequency(t *testing.T) {
	idx := New()
	idx.AddDoc(Doc{BillID: "HB0001"}, []string{"rent", "rent", "control"})

	postings := idx.Postings["rent"]
	if len(postings) != 1 || postings[0].DocID != 0 || postings[0].Freq != 2 {
		t.Fatalf("Postings[\"rent\"] = %+v, want one posting {DocID:0 Freq:2}", postings)
	}
	postings = idx.Postings["control"]
	if len(postings) != 1 || postings[0].Freq != 1 {
		t.Fatalf("Postings[\"control\"] = %+v, want one posting with Freq 1", postings)
	}
}

func TestFinalize_ComputesAvgDocLen(t *testing.T) {
	idx := New()
	idx.AddDoc(Doc{WordCount: 10}, []string{"a"})
	idx.AddDoc(Doc{WordCount: 20}, []string{"b"})
	idx.Finalize()

	if idx.N != 2 {
		t.Errorf("N = %d, want 2", idx.N)
	}
	if idx.AvgDocLen != 15 {
		t.Errorf("AvgDocLen = %v, want 15", idx.AvgDocLen)
	}
}

func TestFinalize_EmptyIndex(t *testing.T) {
	idx := New()
	idx.Finalize()
	if idx.N != 0 || idx.AvgDocLen != 0 {
		t.Errorf("empty index: N=%d AvgDocLen=%v, want 0,0", idx.N, idx.AvgDocLen)
	}
}

func TestSaveLoad_RoundTrip(t *testing.T) {
	idx := New()
	idx.AddDoc(Doc{
		BillID: "HB0002", Jurisdiction: "wy", Title: "Fast Track Permits Act.",
		Section: "§16-13-102", Repository: "wy-legislation", Commit: "607c848",
		Path: "/x/HB0002_Enrolled_extracted.txt", Body: "permitting timeline", WordCount: 2,
	}, []string{"permitting", "timeline"})
	idx.Finalize()

	path := filepath.Join(t.TempDir(), "index.gob")
	if err := idx.Save(path); err != nil {
		t.Fatal(err)
	}

	loaded, err := Load(path)
	if err != nil {
		t.Fatal(err)
	}
	if loaded.N != 1 || loaded.AvgDocLen != 2 {
		t.Errorf("loaded stats N=%d AvgDocLen=%v, want 1,2", loaded.N, loaded.AvgDocLen)
	}
	if len(loaded.Docs) != 1 || loaded.Docs[0].BillID != "HB0002" {
		t.Fatalf("loaded.Docs = %+v", loaded.Docs)
	}
	if len(loaded.Postings["permitting"]) != 1 {
		t.Fatalf("loaded postings for %q = %+v", "permitting", loaded.Postings["permitting"])
	}
}
