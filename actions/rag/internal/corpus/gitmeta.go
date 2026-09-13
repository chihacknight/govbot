package corpus

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// HeadCommit resolves the commit hash HEAD points to in the git repository
// rooted at repoRoot, reading .git's own files directly rather than
// depending on a git library — the same fallback chain PR #122's Rust code
// uses (head_commit_from_files) for the same reason: govbot clone produces
// shallow clones (a .git/shallow file is present, verified on a real
// cloned repo), and higher-level git libraries have been known to refuse
// to open a repository in that state.
//
// Citations depend on this resolving correctly — a citation with no commit
// is a citation nobody can check, per PR #122's own rule.
func HeadCommit(repoRoot string) (string, error) {
	headPath := filepath.Join(repoRoot, ".git", "HEAD")
	raw, err := os.ReadFile(headPath)
	if err != nil {
		return "", fmt.Errorf("reading %s: %w", headPath, err)
	}
	head := strings.TrimSpace(string(raw))

	// A detached HEAD names the commit directly, no ref to resolve.
	if !strings.HasPrefix(head, "ref: ") {
		return head, nil
	}
	ref := strings.TrimPrefix(head, "ref: ")

	// Try the loose ref file first — verified this is what a fresh govbot
	// clone actually has: .git/refs/heads/main containing the commit hash
	// directly, with no packed-refs file present at all.
	loosePath := filepath.Join(repoRoot, ".git", filepath.FromSlash(ref))
	if raw, err := os.ReadFile(loosePath); err == nil {
		return strings.TrimSpace(string(raw)), nil
	}

	// Fall back to packed-refs — git packs loose refs there after
	// housekeeping (gc), one "<hash> <ref>" pair per line.
	packedPath := filepath.Join(repoRoot, ".git", "packed-refs")
	f, err := os.Open(packedPath)
	if err != nil {
		return "", fmt.Errorf("resolving ref %s: no loose ref file, and %s: %w", ref, packedPath, err)
	}
	defer f.Close()

	sc := bufio.NewScanner(f)
	for sc.Scan() {
		line := sc.Text()
		if line == "" || line[0] == '#' || line[0] == '^' {
			continue // comment line, or a peeled-tag annotation line
		}
		parts := strings.Fields(line)
		if len(parts) == 2 && parts[1] == ref {
			return parts[0], nil
		}
	}
	if err := sc.Err(); err != nil {
		return "", err
	}
	return "", fmt.Errorf("ref %s not found in loose refs or packed-refs under %s", ref, repoRoot)
}
