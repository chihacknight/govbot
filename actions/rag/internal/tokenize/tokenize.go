// Package tokenize defines the single boundary between "text" and "terms"
// for the whole lexical pipeline. It has no dependencies of its own so
// both internal/index (build time) and internal/search (query time) can
// import it without an import cycle — index needs Tokenize to build
// postings lists, search needs it to tokenize incoming queries and also
// needs index.Index itself, so tokenize can't live in either of those
// packages without one of them importing the other right back.
package tokenize

import "strings"

// Tokenize splits text into lowercase terms on runs of non-alphanumeric
// characters, dropping anything empty. This is the single definition of
// "what counts as a word" for the whole lexical pipeline — internal/index
// calls it while building the postings lists, and internal/search calls it
// on every incoming query, so the two sides can never drift apart.
//
// That single definition is also what makes BM25 term matching exact
// rather than substring: verified against the real bug PR #122 documented
// — searching Illinois for "rent" with substring matching returned
// "APPOINT-Trenton TABER", because "rent" is a substring of "Trenton".
// Tokenizing splits "APPOINT-Trenton" into the terms "appoint" and
// "trenton" — neither equals the term "rent" — so an exact-term index
// built on this function cannot reproduce that false positive by
// construction, not by a filter bolted on afterward.
func Tokenize(text string) []string {
	var tokens []string
	var current strings.Builder

	flush := func() {
		if current.Len() > 0 {
			tokens = append(tokens, current.String())
			current.Reset()
		}
	}

	for _, r := range text {
		switch {
		case r >= 'a' && r <= 'z':
			current.WriteRune(r)
		case r >= 'A' && r <= 'Z':
			current.WriteRune(r - 'A' + 'a') // fold to lowercase without allocating strings.ToLower per rune
		case r >= '0' && r <= '9':
			current.WriteRune(r)
		default:
			flush()
		}
	}
	flush()

	return tokens
}
