package eval

import (
	"fmt"
	"strings"

	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
)

// SeedIdentifierQueries builds a self-labeling gold set: for each of up to
// max bills (deterministically sampled, evenly spaced across bills so one
// jurisdiction near the start of the list can't dominate), a query asking
// for that bill by id, with exactly that bill as the correct answer. No
// human judgment is needed — a bill's own id has exactly one correct
// match, by construction, unlike a topical or paraphrase question.
//
// Only bills with an authoritative version are included: one with no
// indexable text can never be found by anything, so a query for it would
// only ever measure whether it was skipped, not whether identifier search
// works.
func SeedIdentifierQueries(bills []corpus.Bill, max int) []Query {
	var eligible []corpus.Bill
	for _, b := range bills {
		if _, ok := b.Authoritative(); ok {
			eligible = append(eligible, b)
		}
	}

	sample := evenSample(eligible, max)
	queries := make([]Query, 0, len(sample))
	for i, b := range sample {
		queries = append(queries, Query{
			ID:       fmt.Sprintf("seed-id-%d", i),
			Category: CategoryIdentifier,
			Text:     fmt.Sprintf("show me %s", b.Identifier),
			Relevant: []BillRef{{Jurisdiction: b.Jurisdiction, Session: b.LegislativeSession, BillID: b.Identifier}},
		})
	}
	return queries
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
func evenSample(items []corpus.Bill, max int) []corpus.Bill {
	if max <= 0 || len(items) <= max {
		return items
	}
	out := make([]corpus.Bill, 0, max)
	step := float64(len(items)) / float64(max)
	for i := 0; i < max; i++ {
		out = append(out, items[int(float64(i)*step)])
	}
	return out
}
