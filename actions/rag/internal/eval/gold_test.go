package eval

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func writeGold(t *testing.T, name, content string) string {
	t.Helper()
	p := filepath.Join(t.TempDir(), name)
	if err := os.WriteFile(p, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	return p
}

func TestLoadGold_ValidFile(t *testing.T) {
	p := writeGold(t, "g.jsonl", `{"id":"q1","category":"topic","text":"rent control","relevant":[{"jurisdiction":"il","session":"104th","bill_id":"HB3262"}]}

{"id":"q2","category":"offtopic","text":"best pizza in chicago","relevant":[]}
`)
	qs, err := LoadGold(p)
	if err != nil {
		t.Fatal(err)
	}
	if len(qs) != 2 {
		t.Fatalf("got %d queries, want 2 (blank lines are skipped)", len(qs))
	}
	if got := qs[0].Relevant[0].Key(); got != "il/104th/HB3262" {
		t.Errorf("Key() = %q, want il/104th/HB3262", got)
	}
	if !qs[0].RelevantSet()["il/104th/HB3262"] {
		t.Error("RelevantSet missing il/104th/HB3262")
	}
}

func TestLoadGold_Rejects(t *testing.T) {
	rel := `[{"jurisdiction":"il","session":"104th","bill_id":"HB1"}]`
	cases := []struct {
		name, line, wantErr string
	}{
		{"unknown category", `{"id":"q","category":"vibes","text":"x","relevant":` + rel + `}`, "unknown category"},
		{"missing text", `{"id":"q","category":"topic","text":" ","relevant":` + rel + `}`, "missing text"},
		{"missing id", `{"id":"","category":"topic","text":"x","relevant":` + rel + `}`, "missing id"},
		{"topic without answers", `{"id":"q","category":"topic","text":"x","relevant":[]}`, "at least one relevant"},
		{"offtopic with answers", `{"id":"q","category":"offtopic","text":"x","relevant":` + rel + `}`, "no relevant"},
		{"typo'd field", `{"id":"q","category":"topic","text":"x","relevent":` + rel + `}`, "unknown field"},
		{"incomplete bill ref", `{"id":"q","category":"topic","text":"x","relevant":[{"jurisdiction":"il","bill_id":"HB1"}]}`, "must set jurisdiction, session, and bill_id"},
		{"not json", `not json`, "invalid character"},
		{"scope hides its own answer", `{"id":"q","category":"topic","text":"x","jurisdiction":"ca","relevant":[{"jurisdiction":"il","session":"104th","bill_id":"HB1"}]}`, "which the scope would hide"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			_, err := LoadGold(writeGold(t, "g.jsonl", c.line+"\n"))
			if err == nil {
				t.Fatal("expected an error, got nil")
			}
			if !strings.Contains(err.Error(), c.wantErr) {
				t.Errorf("error = %q, want it to contain %q", err, c.wantErr)
			}
			if !strings.Contains(err.Error(), "g.jsonl:1") {
				t.Errorf("error = %q, want it to name file and line g.jsonl:1", err)
			}
		})
	}
}

func TestLoadGold_DuplicateIDAcrossFiles(t *testing.T) {
	line := `{"id":"dup","category":"topic","text":"x","relevant":[{"jurisdiction":"il","session":"104th","bill_id":"HB1"}]}` + "\n"
	a := writeGold(t, "a.jsonl", line)
	b := writeGold(t, "b.jsonl", line)
	_, err := LoadGold(a, b)
	if err == nil || !strings.Contains(err.Error(), "duplicate id") {
		t.Fatalf("err = %v, want a duplicate id error", err)
	}
}

func TestLoadGold_MissingFile(t *testing.T) {
	if _, err := LoadGold(filepath.Join(t.TempDir(), "nope.jsonl")); err == nil {
		t.Fatal("expected an error for a missing file")
	}
}
