package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
)

// buildFixtureIndex writes a tiny, deterministic index to dir and returns its
// path. No vectors: the server under test runs BM25-only, so this test needs
// neither a real corpus nor a running Ollama.
var updateSnapshot = flag.Bool("update", false, "update the committed MCP tool-surface snapshot")

func buildFixtureIndex(t *testing.T, dir string) string {
	t.Helper()
	idx := index.New()
	add := func(kind index.Kind, bill, section, body string) {
		idx.AddDoc(index.Doc{
			Kind: kind, BillID: bill, Jurisdiction: "wy", Session: "2026", Title: "Fast Track Permits Act",
			Section: section, Repository: "wy-legislation", Commit: "607c8489002d1234567890", Path: "/x/HB0002.txt",
			Body: body, WordCount: len(tokenize.Tokenize(body)),
		}, tokenize.Tokenize(body))
	}
	add(index.KindIdentity, "HB0002", "", "HB0002 · Fast Track Permits Act · WY 2026")
	add(index.KindPassage, "HB0002", "Section 1", "this act restricts rent increases for residential leases")
	idx.Finalize()

	path := filepath.Join(dir, "fixture-index.gob")
	if err := idx.Save(path); err != nil {
		t.Fatal(err)
	}
	return path
}

// session drives a built govbot-rag-mcp binary over real stdio pipes with a
// scripted sequence of JSON-RPC requests, exactly as a real client would.
type session struct {
	t       *testing.T
	cmd     *exec.Cmd
	stdin   *bufio.Writer
	scanner *bufio.Scanner
	stderr  *bytes.Buffer
}

func startSession(t *testing.T, binPath, indexPath string) *session {
	t.Helper()
	cmd := exec.Command(binPath, "--index", indexPath)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		cmd.Process.Kill()
		cmd.Wait()
	})
	return &session{t: t, cmd: cmd, stdin: bufio.NewWriter(stdin), scanner: bufio.NewScanner(stdout), stderr: &stderr}
}

// send writes one JSON-RPC message and, if it has an id, reads and returns
// the matching response line, parsed. Every line read is checked for valid
// JSON first — the stdout-purity property this test exists to enforce: a
// stray print anywhere between here and the transport would show up as a
// line that fails to parse, not as a silently dropped message.
func (s *session) send(msg map[string]any) map[string]any {
	s.t.Helper()
	raw, err := json.Marshal(msg)
	if err != nil {
		s.t.Fatal(err)
	}
	if _, err := s.stdin.Write(append(raw, '\n')); err != nil {
		s.t.Fatal(err)
	}
	if err := s.stdin.Flush(); err != nil {
		s.t.Fatal(err)
	}
	if _, hasID := msg["id"]; !hasID {
		return nil // a notification: no response expected
	}
	if !s.scanner.Scan() {
		s.t.Fatalf("no response to %v; stderr so far:\n%s", msg["method"], s.stderr.String())
	}
	line := s.scanner.Bytes()
	var resp map[string]any
	if err := json.Unmarshal(line, &resp); err != nil {
		s.t.Fatalf("stdout line is not valid JSON (a stray print corrupted the transport): %q\nerror: %v", line, err)
	}
	return resp
}

func TestServer_StdioHandshakeAndToolCalls(t *testing.T) {
	if testing.Short() {
		t.Skip("builds and spawns a real binary; skipped in -short mode")
	}
	bin := filepath.Join(t.TempDir(), "govbot-rag-mcp")
	build := exec.Command("go", "build", "-o", bin, ".")
	build.Dir = "."
	if out, err := build.CombinedOutput(); err != nil {
		t.Fatalf("build failed: %v\n%s", err, out)
	}
	indexPath := buildFixtureIndex(t, t.TempDir())
	s := startSession(t, bin, indexPath)

	init := s.send(map[string]any{"jsonrpc": "2.0", "id": 1, "method": "initialize",
		"params": map[string]any{"protocolVersion": "2025-06-18", "capabilities": map[string]any{}, "clientInfo": map[string]any{"name": "test", "version": "0"}}})
	if _, ok := init["result"]; !ok {
		t.Fatalf("initialize failed: %v", init)
	}
	s.send(map[string]any{"jsonrpc": "2.0", "method": "notifications/initialized"})

	list := s.send(map[string]any{"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
	result, _ := list["result"].(map[string]any)
	tools, _ := result["tools"].([]any)
	var names []string
	for _, tl := range tools {
		names = append(names, tl.(map[string]any)["name"].(string))
	}
	sort.Strings(names)
	if fmt.Sprint(names) != "[get_bill search_legislation]" {
		t.Fatalf("tools/list returned %v, want exactly get_bill and search_legislation", names)
	}
	assertSurfaceSnapshot(t, tools)

	search := s.send(map[string]any{"jsonrpc": "2.0", "id": 3, "method": "tools/call",
		"params": map[string]any{"name": "search_legislation", "arguments": map[string]any{"query": "rent increase"}}})
	searchResult := mustToolResult(t, search)
	if searchResult["isError"] == true {
		t.Fatalf("search_legislation returned an error: %v", searchResult)
	}
	text := firstText(t, searchResult)
	if !strings.Contains(text, "HB0002") {
		t.Errorf("search result text = %q, want it to mention HB0002", text)
	}

	bill := s.send(map[string]any{"jsonrpc": "2.0", "id": 4, "method": "tools/call",
		"params": map[string]any{"name": "get_bill", "arguments": map[string]any{"jurisdiction": "wy", "session": "2026", "bill_id": "HB0002"}}})
	billResult := mustToolResult(t, bill)
	if billResult["isError"] == true {
		t.Fatalf("get_bill returned an error for a bill that exists: %v", billResult)
	}

	miss := s.send(map[string]any{"jsonrpc": "2.0", "id": 5, "method": "tools/call",
		"params": map[string]any{"name": "get_bill", "arguments": map[string]any{"jurisdiction": "ca", "session": "x", "bill_id": "NOPE"}}})
	missResult := mustToolResult(t, miss)
	if missResult["isError"] != true {
		t.Fatalf("get_bill for a nonexistent bill should be a tool error (isError:true), got %v", missResult)
	}

	s.cmd.Process.Kill()
	s.cmd.Wait()
	if stderr := s.stderr.String(); !strings.Contains(stderr, "level=INFO") {
		t.Errorf("expected startup logging on stderr, got: %q", stderr)
	}
}

func mustToolResult(t *testing.T, resp map[string]any) map[string]any {
	t.Helper()
	result, ok := resp["result"].(map[string]any)
	if !ok {
		t.Fatalf("tools/call did not return a result: %v", resp)
	}
	return result
}

func firstText(t *testing.T, result map[string]any) string {
	t.Helper()
	content, _ := result["content"].([]any)
	if len(content) == 0 {
		t.Fatalf("no content blocks in %v", result)
	}
	block := content[0].(map[string]any)
	text, _ := block["text"].(string)
	return text
}

// assertSurfaceSnapshot compares the tool surface (names, descriptions, input
// and output schemas — the contract Claude Desktop's permission dialog shows
// and relies on) against a committed snapshot, so a reworded description or a
// changed schema shows up as a reviewable diff, not a silent change.
//
// Update the snapshot deliberately: go test ./cmd/govbot-rag-mcp -run StdioHandshake -update
func assertSurfaceSnapshot(t *testing.T, tools []any) {
	t.Helper()
	sort.Slice(tools, func(i, j int) bool {
		return tools[i].(map[string]any)["name"].(string) < tools[j].(map[string]any)["name"].(string)
	})
	got, err := json.MarshalIndent(tools, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	got = append(got, '\n')

	path := filepath.Join("..", "..", "__snapshots__", "mcp-surface.json")
	if *updateSnapshot {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, got, 0o644); err != nil {
			t.Fatal(err)
		}
		t.Logf("wrote %s", path)
		return
	}
	want, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("reading %s: %v (run with -update to create it)", path, err)
	}
	if string(got) != string(want) {
		t.Errorf("tool surface changed from the committed snapshot %s.\nRe-run with -update if this is deliberate.\n--- got ---\n%s", path, got)
	}
}
