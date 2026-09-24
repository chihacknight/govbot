package eval

import (
	"fmt"
	"sort"
	"strings"

	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
)

// SeedIdentifierQueries builds a self-labeling gold set: for each of up to
// max distinct identifiers (deterministically sampled, evenly spaced so one
// jurisdiction near the start of the list can't dominate), a query asking
// for that bill by id. No human judgment is needed — the correct answers are
// exactly the bills bearing that identifier.
//
// That is every such bill, not one: identifiers are not unique across
// jurisdictions. Measured on il+usa+wy+ca, about 13% of a sample of ids name
// bills in more than one place ("HR1019" is both an Illinois resolution and
// federal "HR 1019"). Search matches ids ignoring case and whitespace
// (search.normalizeIdentifier), so an answer key naming only one of them would
// count a correct result as a miss whenever the other came back first.
//
// Only bills with an authoritative version are included: one with no
// indexable text can never be found by anything, so a query for it would
// only ever measure whether it was skipped, not whether identifier search
// works.
func SeedIdentifierQueries(bills []corpus.Bill, max int) []Query {
	var order []string // normalized ids, in first-seen order
	groups := map[string][]corpus.Bill{}
	for _, b := range bills {
		if _, ok := b.Authoritative(); !ok {
			continue
		}
		key := normalizeBillID(b.Identifier)
		if _, seen := groups[key]; !seen {
			order = append(order, key)
		}
		groups[key] = append(groups[key], b)
	}

	sample := evenSample(order, max)
	queries := make([]Query, 0, len(sample))
	for i, key := range sample {
		group := groups[key]
		rel := make([]BillRef, 0, len(group))
		for _, b := range group {
			rel = append(rel, BillRef{Jurisdiction: b.Jurisdiction, Session: b.LegislativeSession, BillID: b.Identifier})
		}
		queries = append(queries, Query{
			ID:       fmt.Sprintf("seed-id-%d", i),
			Category: CategoryIdentifier,
			Text:     fmt.Sprintf("show me %s", group[0].Identifier),
			Relevant: rel,
		})
	}
	return queries
}

// normalizeBillID lowercases and removes all whitespace, matching how search
// compares identifiers.
func normalizeBillID(id string) string {
	return strings.ToLower(strings.Join(strings.Fields(id), ""))
}

// SeedTitleQueries builds a self-labeling gold set from bill titles: a
// query is included only if its title is unique across every bill in
// bills (case-insensitive, whitespace-trimmed). A shared title like
// "Budget Act" has more than one correct answer, and searching for it
// would measure something other than what this set exists to check —
// whether a bill's own stated title finds it.
func SeedTitleQueries(bills []corpus.Bill, max int) []Query {
	titleKey := func(title string) string { return strings.ToLower(strings.TrimSpace(title)) }

	count := map[string]int{}
	for _, b := range bills {
		if b.Title == "" {
			continue
		}
		count[titleKey(b.Title)]++
	}

	var eligible []corpus.Bill
	for _, b := range bills {
		if b.Title == "" {
			continue
		}
		if _, ok := b.Authoritative(); !ok {
			continue
		}
		if count[titleKey(b.Title)] != 1 {
			continue
		}
		eligible = append(eligible, b)
	}

	sample := evenSample(eligible, max)
	queries := make([]Query, 0, len(sample))
	for i, b := range sample {
		queries = append(queries, Query{
			ID:       fmt.Sprintf("seed-title-%d", i),
			Category: CategoryTopic,
			Text:     b.Title,
			Relevant: []BillRef{{Jurisdiction: b.Jurisdiction, Session: b.LegislativeSession, BillID: b.Identifier}},
		})
	}
	return queries
}

// evenSample picks up to max items from items, spaced evenly by index.
// Deterministic — no randomness — so re-running seeding reproduces the
// same gold file byte-for-byte, and spread across the whole slice rather
// than just the first max, so a corpus ordered by jurisdiction
// (corpus.Walk's own doc comment) doesn't sample only its first
// jurisdiction.
func evenSample[T any](items []T, max int) []T {
	if max <= 0 || len(items) <= max {
		return items
	}
	out := make([]T, 0, max)
	step := float64(len(items)) / float64(max)
	for i := 0; i < max; i++ {
		out = append(out, items[int(float64(i)*step)])
	}
	return out
}

// SubjectStat is one jurisdiction-assigned subject tag and the indexable
// bills carrying it.
type SubjectStat struct {
	Subject string
	Bills   []corpus.Bill
}

// GroupBySubject groups bills by exact subject tag. Only bills with an
// authoritative version are counted: a bill with no indexable text can
// never be retrieved, so listing it as a relevant answer would cap recall
// below 1.0 for reasons that have nothing to do with search quality.
//
// Tags are matched exactly, not normalized. California's are space-stripped
// and inconsistent ("exemption" and "exemptions" are separate tags), which
// is why query wording is written by a person per subject rather than
// derived from the tag.
func GroupBySubject(bills []corpus.Bill) map[string][]corpus.Bill {
	groups := map[string][]corpus.Bill{}
	for _, b := range bills {
		if _, ok := b.Authoritative(); !ok {
			continue
		}
		seen := map[string]bool{} // a bill listing the same tag twice counts once
		for _, s := range b.Subjects {
			if s == "" || seen[s] {
				continue
			}
			seen[s] = true
			groups[s] = append(groups[s], b)
		}
	}
	return groups
}

// ListSubjects returns subjects whose bill count is within [min, max], most
// bills first, ties broken by name so output is deterministic. The upper
// bound matters for the metric: recall@k can never exceed k/|relevant|, so
// a subject with 60 bills caps recall@10 at 0.17 however good search is.
func ListSubjects(bills []corpus.Bill, min, max int) []SubjectStat {
	var out []SubjectStat
	for s, bs := range GroupBySubject(bills) {
		if len(bs) >= min && len(bs) <= max {
			out = append(out, SubjectStat{Subject: s, Bills: bs})
		}
	}
	sort.Slice(out, func(i, j int) bool {
		if len(out[i].Bills) != len(out[j].Bills) {
			return len(out[i].Bills) > len(out[j].Bills)
		}
		return out[i].Subject < out[j].Subject
	})
	return out
}

// SubjectPhrasing is a person's natural-language query for one subject tag.
type SubjectPhrasing struct {
	Subject  string
	Category string // CategoryTopic or CategoryParaphrase
	Text     string
}

// SeedSubjectQueries builds gold queries from human-written phrasings: the
// query text is the person's, the relevant set is every indexable bill
// carrying that subject tag. It fails on a subject no bill carries — a
// typo there would otherwise silently drop a query from the set.
func SeedSubjectQueries(bills []corpus.Bill, phrasings []SubjectPhrasing) ([]Query, error) {
	groups := GroupBySubject(bills)
	queries := make([]Query, 0, len(phrasings))
	for _, p := range phrasings {
		bs := groups[p.Subject]
		if len(bs) == 0 {
			return nil, fmt.Errorf("subject %q: no indexable bill carries this tag", p.Subject)
		}
		rel := make([]BillRef, 0, len(bs))
		scope := bs[0].Jurisdiction
		for _, b := range bs {
			rel = append(rel, BillRef{Jurisdiction: b.Jurisdiction, Session: b.LegislativeSession, BillID: b.Identifier})
			if b.Jurisdiction != scope {
				scope = "" // answers span jurisdictions, so no single scope applies
			}
		}
		queries = append(queries, Query{
			ID:           "subject-" + p.Subject,
			Category:     p.Category,
			Text:         p.Text,
			Jurisdiction: scope,
			Relevant:     rel,
		})
	}
	return queries, nil
}
