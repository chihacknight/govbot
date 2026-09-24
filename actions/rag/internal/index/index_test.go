package index

import (
	"path/filepath"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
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

func TestFingerprint_ChangesWithTheDocumentsNotWithWhereTheyCameFrom(t *testing.T) {
	mk := func(mod func(*Doc)) string {
		idx := New()
		d := Doc{Kind: KindPassage, BillID: "HB1", Jurisdiction: "il", Session: "104th", Section: "Section 1", Title: "T", Body: "alpha beta", Path: "/a", Commit: "c1", Repository: "r"}
		mod(&d)
		idx.AddDoc(d, []string{"alpha"})
		idx.AddDoc(Doc{Kind: KindPassage, BillID: "HB2", Body: "gamma"}, []string{"gamma"})
		return idx.Fingerprint()
	}
	base := mk(func(*Doc) {})
	if again := mk(func(*Doc) {}); again != base {
		t.Error("the same documents must give the same fingerprint")
	}
	for name, mod := range map[string]func(*Doc){
		"text":    func(d *Doc) { d.Body = "alpha beta!" },
		"section": func(d *Doc) { d.Section = "Section 2" },
		"title":   func(d *Doc) { d.Title = "U" },
		"bill":    func(d *Doc) { d.BillID = "HB9" },
		"kind":    func(d *Doc) { d.Kind = KindIdentity },
	} {
		if mk(mod) == base {
			t.Errorf("changing the %s must change the fingerprint", name)
		}
	}
	for name, mod := range map[string]func(*Doc){
		"path":       func(d *Doc) { d.Path = "/elsewhere" },
		"commit":     func(d *Doc) { d.Commit = "c2" },
		"repository": func(d *Doc) { d.Repository = "other" },
	} {
		if mk(mod) != base {
			t.Errorf("changing the %s must NOT change the fingerprint (same text, cloned elsewhere)", name)
		}
	}
}

func TestFingerprint_FieldBoundariesAndOrderMatter(t *testing.T) {
	a, b := New(), New()
	a.AddDoc(Doc{BillID: "ab", Section: "c"}, nil)
	b.AddDoc(Doc{BillID: "a", Section: "bc"}, nil)
	if a.Fingerprint() == b.Fingerprint() {
		t.Error(`("ab","c") and ("a","bc") must not collide`)
	}
	x, y := New(), New()
	x.AddDoc(Doc{BillID: "1"}, nil)
	x.AddDoc(Doc{BillID: "2"}, nil)
	y.AddDoc(Doc{BillID: "2"}, nil)
	y.AddDoc(Doc{BillID: "1"}, nil)
	if x.Fingerprint() == y.Fingerprint() {
		t.Error("document order matters: vectors are keyed by position")
	}
}

// EmbedText must be exactly what chunk.Split calls a chunk's Text, since that
// is what the embedding stage was designed around, and an identity document
// must embed as just its header.
func TestEmbedText_MatchesChunkTextAndIdentityHeader(t *testing.T) {
	id := chunk.Identity{BillID: "HB0002", Title: "Fast Track Permits Act.", Jurisdiction: "wy", Session: "2026"}
	chunks := chunk.Split("Section 1. W.S. 16-13-101 is created to read.\n\n16-13-101. Applicability. This chapter applies to all.", id, chunk.DefaultOptions())
	if len(chunks) == 0 {
		t.Fatal("no chunks")
	}
	for _, c := range chunks {
		d := Doc{Kind: KindPassage, BillID: id.BillID, Title: id.Title, Jurisdiction: id.Jurisdiction, Session: id.Session, Section: c.Section, Body: c.Body}
		if got := d.EmbedText(); got != c.Text {
			t.Errorf("EmbedText = %q, want chunk.Text %q", got, c.Text)
		}
	}
	ident := Doc{Kind: KindIdentity, Body: id.Header("")}
	if ident.EmbedText() != "HB0002 · Fast Track Permits Act. · WY 2026" {
		t.Errorf("identity EmbedText = %q", ident.EmbedText())
	}
}
