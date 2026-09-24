package eval

import (
	"fmt"
	"hash/fnv"
	"os"
	"regexp"
	"sort"
	"strings"
)

// Question is a hand-written gold-set question before it has been labeled.
// PoolQueries are alternative wordings used only to surface more candidate
// bills for a person to judge (see PoolCandidates); they are never scored.
type Question struct {
	ID          string
	Category    string
	Text        string
	PoolQueries []string
}

// Candidate is one bill shown to a person for a relevance judgment.
type Candidate struct {
	Ref     BillRef
	Title   string
	Snippet string
}

// Pooled is a question together with the candidates to judge for it.
type Pooled struct {
	Question
	Candidates []Candidate
	// AutoLabeled means the candidates are pre-marked relevant because the
	// answer is self-evident (an identifier lookup), so a person only skims.
	AutoLabeled bool
}

// LoadQuestions reads a TSV of "id<TAB>category<TAB>text[<TAB>pool1|pool2]".
// Blank lines and lines starting with '#' are ignored. Fails on a duplicate
// id, an unknown category, or a malformed line, naming the line.
func LoadQuestions(path string) ([]Question, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var out []Question
	seen := map[string]bool{}
	for i, line := range strings.Split(string(raw), "\n") {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		cols := strings.Split(line, "\t")
		if len(cols) < 3 || len(cols) > 4 {
			return nil, fmt.Errorf("%s:%d: want id<TAB>category<TAB>text[<TAB>pool queries], got %d columns", path, i+1, len(cols))
		}
		q := Question{ID: strings.TrimSpace(cols[0]), Category: strings.TrimSpace(cols[1]), Text: strings.TrimSpace(cols[2])}
		if len(cols) == 4 {
			for _, p := range strings.Split(cols[3], "|") {
				if p = strings.TrimSpace(p); p != "" {
					q.PoolQueries = append(q.PoolQueries, p)
				}
			}
		}
		if q.ID == "" || q.Text == "" {
			return nil, fmt.Errorf("%s:%d: id and text are required", path, i+1)
		}
		if !validCategories[q.Category] {
			return nil, fmt.Errorf("%s:%d: unknown category %q", path, i+1, q.Category)
		}
		if seen[q.ID] {
			return nil, fmt.Errorf("%s:%d: duplicate id %q", path, i+1, q.ID)
		}
		seen[q.ID] = true
		out = append(out, q)
	}
	return out, nil
}

// PoolCandidates gathers bills for a person to judge: the top perQuery
// distinct bills for the question itself, then up to perPool new ones for
// each alternative wording, capped at maxTotal.
//
// Pooling from BM25 alone would only ever show bills BM25 already likes, so
// a bill that only a meaning-based search would find could never be labeled
// relevant. The alternative wordings are the mitigation available before
// dense retrieval exists; Phase 5 should re-pool from dense results too.
//
// Candidates are ordered by a stable hash, not by score, so the search's own
// ranking doesn't anchor the person's judgment.
func PoolCandidates(search Searcher, q Question, perQuery, perPool, maxTotal int) ([]Candidate, error) {
	var cands []Candidate
	seen := map[string]bool{}

	take := func(text string, limit int) error {
		results, err := search(text)
		if err != nil {
			return fmt.Errorf("searching %q: %w", text, err)
		}
		added := 0
		for _, r := range results {
			if added >= limit {
				return nil
			}
			key := BillKey(r.Jurisdiction, r.Session, r.BillID)
			if seen[key] {
				continue
			}
			seen[key] = true
			added++
			cands = append(cands, Candidate{
				Ref:     BillRef{Jurisdiction: r.Jurisdiction, Session: r.Session, BillID: r.BillID},
				Title:   r.Title,
				Snippet: oneLine(r.Snippet),
			})
		}
		return nil
	}

	if err := take(q.Text, perQuery); err != nil {
		return nil, err
	}
	for _, p := range q.PoolQueries {
		if err := take(p, perPool); err != nil {
			return nil, err
		}
	}
	if len(cands) > maxTotal {
		cands = cands[:maxTotal]
	}

	sort.SliceStable(cands, func(i, j int) bool {
		return stableHash(q.ID, cands[i].Ref.Key()) < stableHash(q.ID, cands[j].Ref.Key())
	})
	return cands, nil
}

func stableHash(id, key string) uint32 {
	h := fnv.New32a()
	h.Write([]byte(id + "\x00" + key))
	return h.Sum32()
}

func oneLine(s string) string { return strings.Join(strings.Fields(s), " ") }

// RenderReview writes the markdown file a person edits: one section per
// question, one checkbox line per candidate. Change "[ ]" to "[x]" to mark a
// bill relevant; add a line "+ jurisdiction/session/bill_id" for a relevant
// bill that wasn't listed.
func RenderReview(pooled []Pooled) string {
	var b strings.Builder
	b.WriteString(reviewHeader)
	for _, p := range pooled {
		fmt.Fprintf(&b, "\n## %s | %s | %s\n", p.ID, p.Category, p.Text)
		if p.AutoLabeled {
			b.WriteString("(pre-marked: the answer is the bill named in the question. Just check it looks right.)\n")
		}
		if len(p.Candidates) == 0 {
			b.WriteString("(no candidates found)\n")
		}
		mark := " "
		if p.AutoLabeled {
			mark = "x"
		}
		for _, c := range p.Candidates {
			fmt.Fprintf(&b, "[%s] %s — %s\n", mark, c.Ref.Key(), c.Title)
			fmt.Fprintf(&b, "      %s\n", c.Snippet)
		}
	}
	return b.String()
}

const reviewHeader = `# Gold B review

For each question, mark every bill that a person asking it would want in the results.

- Mark a bill relevant: change "[ ]" to "[x]".
- Relevant means the bill is about what the question asks, not just that it mentions a word.
- A bill you can't judge from the title and snippet: open its file (the key is jurisdiction/session/bill_id).
- Missing a relevant bill? Add a line at column 0:  + jurisdiction/session/bill_id
- Off-topic questions should end with nothing marked.
- Every other question needs at least one bill marked, or "gold-collect" will refuse.
- You may edit a question's text or category in its "## id | category | text" line.
`

var (
	headerRe    = regexp.MustCompile(`^## (\S+) \| (\S+) \| (.+)$`)
	candidateRe = regexp.MustCompile(`^\[( |x|X)\] (.+?) —(?: .*)?$`)
	addedRe     = regexp.MustCompile(`^\+ (\S.*)$`)
)

// ParseReview reads an edited review file back into gold queries. exists,
// if non-nil, is asked whether a bill is in the index, so a typo'd "+" line
// is reported instead of silently becoming an unfindable answer.
//
// It returns every structural problem it finds (a malformed or unknown bill)
// rather than stopping at the first, since fixing a file one error at a time
// is tedious. If problems is non-empty the returned queries must not be used.
//
// Whether every question has been labeled is deliberately a separate check,
// Unlabeled, so a caller can choose to enforce it or to set unlabeled
// questions aside.
func ParseReview(text string, exists func(BillRef) bool) (queries []Query, problems []string) {
	var cur *Query
	flush := func() {
		if cur == nil {
			return
		}
		queries = append(queries, *cur)
		cur = nil
	}
	dedupe := map[string]bool{}

	addRef := func(key string) {
		parts := strings.SplitN(key, "/", 3)
		if len(parts) != 3 {
			problems = append(problems, fmt.Sprintf("%s: %q is not jurisdiction/session/bill_id", cur.ID, key))
			return
		}
		ref := BillRef{Jurisdiction: parts[0], Session: parts[1], BillID: parts[2]}
		if exists != nil && !exists(ref) {
			problems = append(problems, fmt.Sprintf("%s: %q is not a bill in the index (typo?)", cur.ID, key))
			return
		}
		if dedupe[cur.ID+"|"+ref.Key()] {
			return
		}
		dedupe[cur.ID+"|"+ref.Key()] = true
		cur.Relevant = append(cur.Relevant, ref)
	}

	for _, line := range strings.Split(text, "\n") {
		line = strings.TrimRight(line, " \t\r")
		if m := headerRe.FindStringSubmatch(line); m != nil {
			flush()
			cur = &Query{ID: m[1], Category: m[2], Text: strings.TrimSpace(m[3])}
			continue
		}
		if cur == nil {
			continue
		}
		if m := candidateRe.FindStringSubmatch(line); m != nil {
			if m[1] != " " {
				addRef(m[2])
			}
			continue
		}
		if m := addedRe.FindStringSubmatch(line); m != nil {
			addRef(strings.TrimSpace(m[1]))
		}
	}
	flush()
	return queries, problems
}

// Unlabeled returns the ids of queries that still need a relevant bill but
// have none: every category except offtopic, whose correct label is "nothing".
func Unlabeled(queries []Query) []string {
	var ids []string
	for _, q := range queries {
		if q.Category != CategoryOffTopic && len(q.Relevant) == 0 {
			ids = append(ids, q.ID)
		}
	}
	return ids
}

// WithoutUnlabeled returns queries minus the ones Unlabeled reports, in the
// original order.
func WithoutUnlabeled(queries []Query) []Query {
	skip := map[string]bool{}
	for _, id := range Unlabeled(queries) {
		skip[id] = true
	}
	kept := make([]Query, 0, len(queries))
	for _, q := range queries {
		if !skip[q.ID] {
			kept = append(kept, q)
		}
	}
	return kept
}
