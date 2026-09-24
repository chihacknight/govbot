package eval

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"strings"
)

// Query categories. The split matters because Phase 5's argument is that
// dense retrieval loses to BM25 on identifiers and wins on paraphrases;
// reporting per category is what lets the eval show that.
const (
	CategoryTopic      = "topic"      // plain topical question, shares words with the answer
	CategoryParaphrase = "paraphrase" // asks for the same thing in different words
	CategoryIdentifier = "identifier" // a bill id like "HB0002"
	CategoryOffTopic   = "offtopic"   // nothing in the corpus should answer it
)

var validCategories = map[string]bool{
	CategoryTopic:      true,
	CategoryParaphrase: true,
	CategoryIdentifier: true,
	CategoryOffTopic:   true,
}

// BillRef names one bill the way search results do. Jurisdiction and
// Session are part of the key because a bare bill id is not unique: IL's
// "HB2" and WY's "HB0002" are different bills, and "HB1" exists in many
// states and sessions.
type BillRef struct {
	Jurisdiction string `json:"jurisdiction"`
	Session      string `json:"session"`
	BillID       string `json:"bill_id"`
}

// BillKey is the string form of a bill's identity, used as the map key for
// relevance sets and as the item in ranked lists. Values are copied
// verbatim from search results, never normalized, so a gold label and a
// result for the same bill always produce the same key.
func BillKey(jurisdiction, session, billID string) string {
	return jurisdiction + "/" + session + "/" + billID
}

// Key returns the BillKey for this reference.
func (r BillRef) Key() string { return BillKey(r.Jurisdiction, r.Session, r.BillID) }

// Query is one line of a gold file: a question and the bills a person
// decided are correct answers to it.
type Query struct {
	ID       string `json:"id"`
	Category string `json:"category"`
	Text     string `json:"text"`

	// Jurisdiction, if set, says the question is about that jurisdiction only:
	// results from any other are set aside before scoring. It exists because
	// some labels only cover one place. Gold A's answers are California bills,
	// and a meaning-based search naturally returns on-topic federal bills too;
	// scoring those as misses would measure the labels' reach, not the search.
	Jurisdiction string `json:"jurisdiction,omitempty"`

	Relevant []BillRef `json:"relevant"`
}

// RelevantSet returns the query's relevant bills as a set of BillKeys.
func (q Query) RelevantSet() map[string]bool {
	m := make(map[string]bool, len(q.Relevant))
	for _, r := range q.Relevant {
		m[r.Key()] = true
	}
	return m
}

// maxGoldLine bounds one JSONL line. A subject-based query can list every
// bill carrying that subject, which runs to hundreds of entries.
const maxGoldLine = 16 << 20

// LoadGold reads one or more JSONL gold files and returns their queries in
// file order. It fails on the first problem, naming the file and line,
// rather than skipping bad rows: a silently dropped or mislabeled query
// shifts every metric without any visible sign.
//
// Checked: valid JSON with no unknown fields (a typo like "relevent" would
// otherwise read as an empty list), a known category, non-empty id and
// text, ids unique across all files, and relevance consistent with the
// category — every non-offtopic query needs at least one relevant bill, and
// an offtopic query must have none.
func LoadGold(paths ...string) ([]Query, error) {
	var queries []Query
	seen := map[string]string{} // id -> "file:line" where first seen

	for _, path := range paths {
		f, err := os.Open(path)
		if err != nil {
			return nil, fmt.Errorf("opening gold file: %w", err)
		}

		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 0, 64<<10), maxGoldLine)
		lineNo := 0
		for sc.Scan() {
			lineNo++
			line := bytes.TrimSpace(sc.Bytes())
			if len(line) == 0 {
				continue
			}
			where := fmt.Sprintf("%s:%d", path, lineNo)

			var q Query
			dec := json.NewDecoder(bytes.NewReader(line))
			dec.DisallowUnknownFields()
			if err := dec.Decode(&q); err != nil {
				f.Close()
				return nil, fmt.Errorf("%s: %w", where, err)
			}
			if err := validateQuery(q); err != nil {
				f.Close()
				return nil, fmt.Errorf("%s: %w", where, err)
			}
			if first, dup := seen[q.ID]; dup {
				f.Close()
				return nil, fmt.Errorf("%s: duplicate id %q (first seen at %s)", where, q.ID, first)
			}
			seen[q.ID] = where
			queries = append(queries, q)
		}
		err = sc.Err()
		f.Close()
		if err != nil {
			return nil, fmt.Errorf("reading %s: %w", path, err)
		}
	}
	return queries, nil
}

func validateQuery(q Query) error {
	if strings.TrimSpace(q.ID) == "" {
		return fmt.Errorf("missing id")
	}
	if strings.TrimSpace(q.Text) == "" {
		return fmt.Errorf("query %q: missing text", q.ID)
	}
	if !validCategories[q.Category] {
		return fmt.Errorf("query %q: unknown category %q (want topic, paraphrase, identifier, or offtopic)", q.ID, q.Category)
	}
	if q.Category == CategoryOffTopic && len(q.Relevant) > 0 {
		return fmt.Errorf("query %q: offtopic queries must have no relevant bills", q.ID)
	}
	if q.Category != CategoryOffTopic && len(q.Relevant) == 0 {
		return fmt.Errorf("query %q: category %q needs at least one relevant bill", q.ID, q.Category)
	}
	for i, r := range q.Relevant {
		if r.Jurisdiction == "" || r.Session == "" || r.BillID == "" {
			return fmt.Errorf("query %q: relevant[%d] must set jurisdiction, session, and bill_id", q.ID, i)
		}
		if q.Jurisdiction != "" && r.Jurisdiction != q.Jurisdiction {
			return fmt.Errorf("query %q is scoped to %q but relevant[%d] is from %q, which the scope would hide", q.ID, q.Jurisdiction, i, r.Jurisdiction)
		}
	}
	return nil
}
