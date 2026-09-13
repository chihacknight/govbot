package corpus

import (
	"os"
	"path/filepath"
	"testing"
)

func TestHeadCommit_LooseRef(t *testing.T) {
	root := t.TempDir()
	gitDir := filepath.Join(root, ".git")
	mustWriteFile(t, filepath.Join(gitDir, "HEAD"), "ref: refs/heads/main\n")
	mustWriteFile(t, filepath.Join(gitDir, "refs", "heads", "main"), "607c8489002d77175a744893f8b9a936ea2068ca\n")

	got, err := HeadCommit(root)
	if err != nil {
		t.Fatal(err)
	}
	want := "607c8489002d77175a744893f8b9a936ea2068ca"
	if got != want {
		t.Errorf("HeadCommit = %q, want %q", got, want)
	}
}

func TestHeadCommit_PackedRefsFallback(t *testing.T) {
	root := t.TempDir()
	gitDir := filepath.Join(root, ".git")
	mustWriteFile(t, filepath.Join(gitDir, "HEAD"), "ref: refs/heads/main\n")
	// Deliberately no loose refs/heads/main file — only packed-refs, as
	// happens after git gc packs loose refs away.
	mustWriteFile(t, filepath.Join(gitDir, "packed-refs"), "# pack-refs with: peeled fully-peeled sorted\n"+
		"abc123def456abc123def456abc123def456abcd refs/heads/main\n"+
		"^deadbeefdeadbeefdeadbeefdeadbeefdeadbeef\n")

	got, err := HeadCommit(root)
	if err != nil {
		t.Fatal(err)
	}
	want := "abc123def456abc123def456abc123def456abcd"
	if got != want {
		t.Errorf("HeadCommit = %q, want %q", got, want)
	}
}

func TestHeadCommit_DetachedHead(t *testing.T) {
	root := t.TempDir()
	mustWriteFile(t, filepath.Join(root, ".git", "HEAD"), "607c8489002d77175a744893f8b9a936ea2068ca\n")

	got, err := HeadCommit(root)
	if err != nil {
		t.Fatal(err)
	}
	want := "607c8489002d77175a744893f8b9a936ea2068ca"
	if got != want {
		t.Errorf("HeadCommit = %q, want %q", got, want)
	}
}

func TestHeadCommit_RefNotFoundAnywhere(t *testing.T) {
	root := t.TempDir()
	mustWriteFile(t, filepath.Join(root, ".git", "HEAD"), "ref: refs/heads/main\n")
	// No loose ref, no packed-refs at all.
	if _, err := HeadCommit(root); err == nil {
		t.Fatal("expected an error when the ref can't be resolved anywhere")
	}
}

func mustWriteFile(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
}
