package index

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
)

// buildFixture lays out a minimal govbot_data tree, including a .git
// directory, mirroring real structure closely enough to exercise the full
// walk -> clean -> chunk -> index pipeline in one test, the way it will
// actually run.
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

	repoRoot := filepath.Join(root, "repos", "il-legislation")
	write(filepath.Join(repoRoot, ".git", "HEAD"), "ref: refs/heads/main\n")
	write(filepath.Join(repoRoot, ".git", "refs", "heads", "main"), "abc123def456abc123def456abc123def456abcd\n")

	billBase := filepath.Join(repoRoot, "country:us", "state:il", "sessions", "104th", "bills")
	write(filepath.Join(billBase, "HB0001", "metadata.json"), `{
		"identifier": "HB0001", "title": "Test Rent Bill", "legislative_session": "104th",
		"jurisdiction": {"id": "ocd-jurisdiction/country:us/state:il/government", "name": "Illinois"}
	}`)
	write(filepath.Join(billBase, "HB0001", "files", "bill_content_Introduced_extracted.txt"),
		"Title: \nSource: versions - Introduced\nMedia Type: text/html\n====\n\n"+
			"Section 1. This Act restricts rent increases for residential leases within the state.")

	return root
}

func TestBuild_EndToEnd(t *testing.T) {
	root := buildFixture(t)
	idx, stats, err := Build(BuildOptions{GovbotDir: root})
	if err != nil {
		t.Fatal(err)
	}

	if stats.BillsIndexed != 1 {
		t.Fatalf("BillsIndexed = %d, want 1", stats.BillsIndexed)
	}
	if stats.ChunksIndexed == 0 {
		t.Fatal("expected at least one chunk indexed")
	}
	// One identity doc per bill, plus one Doc per chunk.
	if want := stats.ChunksIndexed + stats.BillsIndexed; idx.N != want {
		t.Errorf("idx.N = %d, want %d (one identity doc per bill + one Doc per chunk)", idx.N, want)
	}

	// Docs[0] is the bill's identity doc: AddDoc is called for it first,
	// before any of the bill's chunks (see build.go).
	identityDoc := idx.Docs[0]
	if identityDoc.Kind != KindIdentity {
		t.Errorf("Docs[0].Kind = %q, want %q", identityDoc.Kind, KindIdentity)
	}
	if identityDoc.Body != "HB0001 · Test Rent Bill · IL 104th" {
		t.Errorf("identity doc Body = %q, want the identity header text", identityDoc.Body)
	}
	if len(idx.Postings["hb0001"]) == 0 {
		t.Error(`expected "hb0001" in postings, from the identity doc — this is what makes bill-id search work`)
	}

	doc := idx.Docs[1]
	if doc.Kind != KindPassage {
		t.Errorf("Docs[1].Kind = %q, want %q", doc.Kind, KindPassage)
	}
	if doc.BillID != "HB0001" {
		t.Errorf("BillID = %q, want HB0001", doc.BillID)
	}
	if doc.Jurisdiction != "il" {
		t.Errorf("Jurisdiction = %q, want il", doc.Jurisdiction)
	}
	if doc.Repository != "il-legislation" {
		t.Errorf("Repository = %q, want il-legislation", doc.Repository)
	}
	if doc.Commit != "abc123def456abc123def456abc123def456abcd" {
		t.Errorf("Commit = %q, want the resolved HEAD commit", doc.Commit)
	}
	if doc.Section != "Section 1" {
		t.Errorf("Section = %q, want %q", doc.Section, "Section 1")
	}

	// The term "rent" must actually be in the postings, tokenized from the
	// real bill text, not the identity header.
	if len(idx.Postings["rent"]) == 0 {
		t.Error(`expected "rent" in postings, tokenized from the chunk body`)
	}
}

func TestBuild_JurisdictionFilter(t *testing.T) {
	root := buildFixture(t)
	idx, stats, err := Build(BuildOptions{GovbotDir: root, Jurisdictions: []string{"wy"}})
	if err != nil {
		t.Fatal(err)
	}
	if stats.BillsIndexed != 0 || idx.N != 0 {
		t.Fatalf("filtering to a jurisdiction with no cloned repo should index nothing, got BillsIndexed=%d N=%d", stats.BillsIndexed, idx.N)
	}
}

func TestBuild_ChunkOptionsPassThrough(t *testing.T) {
	root := buildFixture(t)
	// A tiny target word count should force more than one chunk from the
	// same bill text that TestBuild_EndToEnd indexes as one or two.
	idx, _, err := Build(BuildOptions{GovbotDir: root, ChunkOptions: chunk.Options{TargetWords: 3, OverlapWords: 0}})
	if err != nil {
		t.Fatal(err)
	}
	if idx.N < 2 {
		t.Fatalf("expected ChunkOptions to be honored and produce multiple small chunks, got N=%d", idx.N)
	}
}

// Unset ChunkOptions must mean the documented defaults, overlap included. A
// bill long enough for several chunks must show neighbors sharing text.
func TestBuild_UnsetChunkOptionsUseDefaultOverlap(t *testing.T) {
	root := t.TempDir()
	repo := filepath.Join(root, "repos", "il-legislation")
	os.MkdirAll(filepath.Join(repo, ".git"), 0o755)
	os.WriteFile(filepath.Join(repo, ".git", "HEAD"), []byte("ref: refs/heads/main\n"), 0o644)
	bill := filepath.Join(repo, "country:us", "state:il", "sessions", "104th", "bills", "HB1")
	os.MkdirAll(filepath.Join(bill, "files"), 0o755)
	os.WriteFile(filepath.Join(bill, "metadata.json"), []byte(`{"identifier":"HB1","title":"T","legislative_session":"104th","jurisdiction":{"id":"ocd-jurisdiction/country:us/state:il/government"}}`), 0o644)

	// Twelve 25-word paragraphs: six per default 180-word window, so several chunks.
	para := strings.TrimSpace(strings.Repeat("alpha beta gamma delta epsilon ", 5))
	var paras []string
	for i := 0; i < 12; i++ {
		paras = append(paras, fmt.Sprintf("p%d %s", i, para))
	}
	os.WriteFile(filepath.Join(bill, "files", "b_extracted.txt"),
		[]byte("Title: \nSource: versions - Introduced\nMedia Type: text/html\n====\n\n"+strings.Join(paras, "\n\n")), 0o644)

	idx, _, err := Build(BuildOptions{GovbotDir: root})
	if err != nil {
		t.Fatal(err)
	}
	var passages []Doc
	for _, d := range idx.Docs {
		if d.Kind == KindPassage {
			passages = append(passages, d)
		}
	}
	if len(passages) < 2 {
		t.Fatalf("got %d passages, want several", len(passages))
	}
	// With overlap, the end of one chunk opens the next: its last 22 words, since each
	// 26-word paragraph is longer than the overlap (chunk.tailOverlap).
	words := strings.Fields(passages[0].Body)
	tail := strings.Join(words[len(words)-chunk.DefaultOverlapWords:], " ")
	if !strings.HasPrefix(passages[1].Body, tail) {
		t.Errorf("second chunk does not open with the first chunk's last %d words; overlap is not applied", chunk.DefaultOverlapWords)
	}
}
