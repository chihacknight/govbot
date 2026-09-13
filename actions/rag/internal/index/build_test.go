package index

import (
	"os"
	"path/filepath"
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
	if idx.N != stats.ChunksIndexed {
		t.Errorf("idx.N = %d, want %d (one Doc per chunk)", idx.N, stats.ChunksIndexed)
	}

	doc := idx.Docs[0]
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
