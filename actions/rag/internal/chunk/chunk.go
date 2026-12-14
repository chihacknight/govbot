// Package chunk splits a bill's cleaned text into overlapping, indexable
// windows small enough for the embedding model's input limit, each
// prefixed with enough identity that it makes sense when retrieved alone.
package chunk

import (
	"regexp"
	"sort"
	"strings"
	"unicode"
)

// Identity is the per-bill context prepended to every chunk before
// embedding — the citation-level facts a chunk needs to carry on its own,
// since a retriever returns chunks, not whole bills, and a person or a
// model reading one in isolation still needs to know what it's looking at.
type Identity struct {
	BillID       string
	Title        string
	Jurisdiction string // locale code, e.g. "wy"
	Session      string
}

// Header renders "HB0002 · Fast Track Permits Act · WY 2026 · §16-13-101",
// omitting any part that's empty (a bill with no title, or a chunk taken
// before the first section heading, still gets a usable header). Exported
// so internal/index/build.go can build a bill's identity document from the
// same text a chunk's own header uses — one definition of "what identifies
// a bill", not two that could drift apart.
func (id Identity) Header(section string) string {
	parts := make([]string, 0, 4)
	if id.BillID != "" {
		parts = append(parts, id.BillID)
	}
	if id.Title != "" {
		parts = append(parts, id.Title)
	}
	loc := strings.ToUpper(id.Jurisdiction)
	if id.Session != "" {
		loc = strings.TrimSpace(loc + " " + id.Session)
	}
	if loc != "" {
		parts = append(parts, loc)
	}
	if section != "" {
		parts = append(parts, section)
	}
	return strings.Join(parts, " · ")
}

// Chunk is one indexable window of a bill's text.
type Chunk struct {
	// Text is what gets embedded and stored: the identity header followed
	// by the body. Retrieved alone, it still says what bill and section it
	// came from.
	Text string
	// Body is the window's text without the identity header, for display
	// and for BM25 tokenization (which should score the bill's actual
	// words, not repeat the identity header's terms into every chunk).
	Body string
	// Section is the most recent section/statute heading seen before this
	// chunk, e.g. "§16-13-101" or "Section 2". Empty for text that
	// precedes any recognized heading (a bill's title/sponsor block).
	Section string
	// Index is this chunk's 0-based position among the bill's chunks.
	Index int
	// WordCount is this chunk's body size, in words — see Options for why
	// this package measures windows in words rather than real tokens.
	WordCount int
}

// Options controls window size. Measured in words, not tokens: this
// package runs before Phase 5 wires in the real tokenizer (internal/embed),
// so word count stands in as an approximation. English legal text tends to
// tokenize denser than prose — defined terms in quotes, cross-references,
// enumerated punctuation — so DefaultTargetWords is set well under a naive
// words-per-token conversion of the model's 256-token limit, and is meant
// to be recalibrated against real token counts once Phase 5 lands.
type Options struct {
	TargetWords  int
	OverlapWords int
}

const (
	// DefaultTargetWords is sized to the embedding model, not guessed. The
	// first value was 180, on an assumed ~1.3 tokens per word. Measured with
	// all-MiniLM-L6-v2 (Ollama "all-minilm", 256-token input limit) on 400 real
	// chunks from il+usa+wy+ca, header included: at 180 words, 21% of chunks
	// exceeded the limit (legal text runs well above 1.3 tokens/word: numbers,
	// citations, glued line numbers), at 140 words 2.6%, at 110 words 1.4%.
	// Anything over the limit would have its tail silently dropped from the
	// vector. BM25 quality was measured across 180/110 and did not change, so
	// the smaller size costs nothing there; it costs ~41% more chunks.
	DefaultTargetWords = 110
	// DefaultOverlapWords is 20% of DefaultTargetWords, so a sentence split
	// across a chunk boundary still appears whole in a neighboring chunk.
	// Note it only takes effect through DefaultOptions; see that function.
	DefaultOverlapWords = 22
)

// DefaultOptions returns the documented chunking defaults: DefaultTargetWords
// with DefaultOverlapWords of overlap.
//
// This exists because the zero value Options{} does NOT mean "the defaults":
// withDefaults fills in a missing target but leaves an overlap of 0 as "no
// overlap", since tests and callers legitimately ask for none. That mismatch
// went unnoticed for a long time: index.Build passed Options{}, so every index
// was built with no overlap at all while the design doc and the comment on
// DefaultOverlapWords described ~20%. Callers that want the defaults should
// say so with this function.
func DefaultOptions() Options {
	return Options{TargetWords: DefaultTargetWords, OverlapWords: DefaultOverlapWords}
}

func (o Options) withDefaults() Options {
	if o.TargetWords <= 0 {
		o.TargetWords = DefaultTargetWords
	}
	if o.OverlapWords < 0 {
		o.OverlapWords = 0
	}
	return o
}

// sectionRe matches "Section 1.", "Section 2", etc. — the enacting
// structure most state bills use to organize amendments. Not anchored to
// the start of a string — see sectionLabel and findInlineHeading, which
// apply that constraint explicitly by checking match position, because the
// same pattern is used both "does this paragraph open with a heading" and
// "does a heading occur anywhere inside this paragraph" (see Split's doc
// comment for why the second case matters).
//
// The optional `(?:-\d+)?` handles Illinois's own citation format —
// verified on real HB3433 text: "Section 805-575. Flood Risk Reduction
// Pilot Project." Without it, the label truncated to "Section 805",
// dropping the part that actually identifies the provision (chunk
// boundaries were still correct either way; only the display label lost
// precision).
var sectionRe = regexp.MustCompile(`(?i)Section\s+(\d+(?:-\d+)?[A-Za-z]?)\b`)

// statuteRe matches a statute citation opening its own definition, e.g.
// "16-13-101. Permitting timeline for residential building permits." —
// verified against real Wyoming text. Requires the citation to be followed
// by ". " (a real sentence start), not just any digit-dash-digit sequence,
// so an inline cross-reference like "as provided in 16-13-101" mid-sentence
// isn't mistaken for a new section opening.
var statuteRe = regexp.MustCompile(`(\d+[A-Za-z]?-\d+[A-Za-z]?-\d+(?:\.\d+)?[A-Za-z]?)\.\s`)

// secRe matches Congress's own section-heading convention, which does not
// use the word "Section" at all — verified on real bill text (HR1, Public
// Law text): "SEC. 10101. REPEAL OF..." and "SEC. 17. LEASING OF OIL AND
// GAS PARCELS." The word immediately after the number must be entirely
// uppercase, not just capitalized — the real disambiguator, since a normal
// sentence following an inline cross-reference ("...as required by SEC. 5.
// This section applies broadly.") capitalizes only its first letter
// ("This"), while a genuine federal heading's title is fully uppercase
// ("LEASING", "REPEAL"). \b after [A-Z]+ enforces "entirely" — "This"
// fails because the run of uppercase letters ends mid-word, before a word
// boundary, not at one.
var secRe = regexp.MustCompile(`SEC\.\s+(\d+[A-Za-z]?)\.\s+[A-Z]+\b`)

// sectionLabel reports the section/statute heading a paragraph opens, if
// any — i.e., whether one of the three patterns above matches starting at
// position 0. Only called on whole paragraphs (see Split).
func sectionLabel(paragraph string) (string, bool) {
	if loc := sectionRe.FindStringSubmatchIndex(paragraph); loc != nil && loc[0] == 0 {
		return "Section " + paragraph[loc[2]:loc[3]], true
	}
	if loc := statuteRe.FindStringSubmatchIndex(paragraph); loc != nil && loc[0] == 0 {
		return "§" + paragraph[loc[2]:loc[3]], true
	}
	if loc := secRe.FindStringSubmatchIndex(paragraph); loc != nil && loc[0] == 0 {
		return "Section " + paragraph[loc[2]:loc[3]], true
	}
	return "", false
}

// findInlineHeading reports the position of the earliest heading match
// occurring *after* the start of paragraph — i.e., strictly excluding a
// match at position 0, which sectionLabel already handles. Exposed for
// tests; explodeHeadings (below) is what Split actually uses, for
// performance reasons documented there.
func findInlineHeading(paragraph string) (idx int, found bool) {
	positions := allHeadingPositions(paragraph)
	if len(positions) == 0 {
		return 0, false
	}
	return positions[0], true
}

// allHeadingPositions returns every position (strictly after 0) where one
// of the three heading patterns matches in text, sorted and deduplicated.
func allHeadingPositions(text string) []int {
	seen := make(map[int]bool)
	for _, re := range [...]*regexp.Regexp{sectionRe, statuteRe, secRe} {
		for _, loc := range re.FindAllStringIndex(text, -1) {
			if loc[0] > 0 {
				seen[loc[0]] = true
			}
		}
	}
	positions := make([]int, 0, len(seen))
	for p := range seen {
		positions = append(positions, p)
	}
	sort.Ints(positions)
	return positions
}

// explodeHeadings splits every paragraph at every heading position found
// anywhere within it — not just at paragraph starts — needed because
// Illinois/Congress extraction doesn't produce PDF-page-shaped paragraph
// breaks the way Wyoming's does: a real Illinois bill (HB3433) has its
// entire body in one ~7-line blob with "Section 5." sitting mid-line, and a
// real large bill can carry dozens of headings inside one such blob.
//
// This runs as a single upfront pass over each *original* paragraph,
// deliberately not as a loop that repeatedly rescans a shrinking tail one
// heading at a time. That first approach was tried and measured: rescanning
// the remaining tail on every match turns a bill with k headings spread
// across n characters into roughly O(k·n) work, because each iteration
// rescans nearly all of what's left. On the full IL+USA+WY corpus that
// measured out to 4m37s, a ~17x regression from the ~16s baseline before
// this fix — bad enough to matter for the on-first-use build time an actual
// end user would experience (see the plan's build-time-vs-query-time
// discussion). Finding every position in one pass per original paragraph
// costs three linear regex scans total, however many headings are inside.
func explodeHeadings(paragraphs []string) []string {
	out := make([]string, 0, len(paragraphs))
	for _, p := range paragraphs {
		positions := allHeadingPositions(p)
		if len(positions) == 0 {
			out = append(out, p)
			continue
		}
		start := 0
		for _, pos := range positions {
			out = append(out, p[start:pos])
			start = pos
		}
		out = append(out, p[start:])
	}
	return out
}

// Split turns a bill's Clean()-ed text into chunks.
//
// Chunking happens in two passes, matching how the text is actually
// structured: paragraphs (Clean's output is already one paragraph per
// blank-line-separated block) are grouped into windows up to
// Options.TargetWords, but a chunk never spans two different sections —
// hitting a new "Section N." or statute-citation paragraph always starts a
// fresh window, with no overlap carried across that boundary, because
// overlap exists to keep one section's sentences intact, not to blend two
// sections together. Within a section, consecutive windows do carry
// overlap. A single paragraph too large to fit in one window on its own
// (rare — a dense, unbroken block of statutory text) is split at the word
// level using the same target/overlap.
//
// Paragraphs are exploded at every embedded heading position before the
// main loop runs (explodeHeadings) — not detected mid-loop — because a
// heading can occur mid-paragraph rather than only at its start, verified
// on real Illinois/Congress text where extraction doesn't produce
// PDF-page-shaped paragraph breaks the way Wyoming's does. Once exploded,
// every piece either starts exactly at a heading (position 0) or contains
// none at all, so the ordinary sectionLabel/flushSection logic below
// handles every piece exactly as it already did for Wyoming, with no
// special casing in the loop itself.
func Split(cleanedText string, id Identity, opts Options) []Chunk {
	opts = opts.withDefaults()
	pieces := explodeHeadings(splitParagraphs(cleanedText))

	var chunks []Chunk
	var pending []string
	pendingWords := 0
	currentSection := ""

	appendChunk := func(body string) {
		chunks = append(chunks, Chunk{
			Text:      id.Header(currentSection) + "\n\n" + body,
			Body:      body,
			Section:   currentSection,
			Index:     len(chunks),
			WordCount: len(strings.Fields(body)),
		})
	}

	// flushSize closes the current window because it hit the size target;
	// overlap carries into the next window, since both windows belong to
	// the same section.
	flushSize := func() {
		if len(pending) == 0 {
			return
		}
		appendChunk(strings.Join(pending, "\n\n"))
		pending, pendingWords = tailOverlap(pending, opts.OverlapWords)
	}

	// flushSection closes the current window because a new section is
	// starting; no overlap carries across a section boundary.
	flushSection := func() {
		if len(pending) == 0 {
			return
		}
		appendChunk(strings.Join(pending, "\n\n"))
		pending, pendingWords = nil, 0
	}

	for _, p := range pieces {
		if label, ok := sectionLabel(p); ok {
			flushSection()
			currentSection = label
		}

		words := len(strings.Fields(p))
		if words > opts.TargetWords {
			flushSection() // start clean before windowing an oversized paragraph
			for _, sub := range windowWords(p, opts.TargetWords, opts.OverlapWords) {
				appendChunk(sub)
			}
			continue
		}

		if pendingWords > 0 && pendingWords+words > opts.TargetWords {
			flushSize()
		}
		pending = append(pending, p)
		pendingWords += words
	}
	flushSize()

	return chunks
}

func splitParagraphs(text string) []string {
	raw := strings.Split(text, "\n\n")
	out := make([]string, 0, len(raw))
	for _, p := range raw {
		p = strings.TrimSpace(p)
		if p != "" {
			out = append(out, p)
		}
	}
	return out
}

// tailOverlap returns what seeds the next window: the trailing whole paragraphs of
// pending that fit in overlapWords, so the overlap starts at a paragraph and keeps
// sentences whole. When even the last paragraph is longer than that, it carries the
// paragraph's last overlapWords words instead. Never more than overlapWords: carrying a
// whole long paragraph made windows of up to twice the target, past the embedding
// model's 256-token limit (design.md §4.3).
func tailOverlap(pending []string, overlapWords int) ([]string, int) {
	if overlapWords <= 0 || len(pending) == 0 {
		return nil, 0
	}
	start, total := len(pending), 0
	for i := len(pending) - 1; i >= 0; i-- {
		w := len(strings.Fields(pending[i]))
		if total+w > overlapWords {
			break
		}
		start, total = i, total+w
	}
	if start == len(pending) {
		return []string{lastWords(pending[len(pending)-1], overlapWords)}, overlapWords
	}
	return append([]string(nil), pending[start:]...), total
}

// lastWords is p from the start of its n-th word from the end, spacing kept as it is.
func lastWords(p string, n int) string {
	skip := len(strings.Fields(p)) - n
	if skip <= 0 {
		return p
	}
	seen, inWord := 0, false
	for i, r := range p {
		if unicode.IsSpace(r) {
			inWord = false
			continue
		}
		if !inWord {
			if seen == skip {
				return p[i:]
			}
			seen++
			inWord = true
		}
	}
	return p
}

// windowWords splits one oversized paragraph into overlapping word windows.
func windowWords(p string, target, overlap int) []string {
	words := strings.Fields(p)
	if len(words) <= target {
		return []string{p}
	}
	step := target - overlap
	if step <= 0 {
		step = target // misconfigured overlap >= target: fall back to no overlap rather than loop forever
	}
	var out []string
	for start := 0; start < len(words); start += step {
		end := start + target
		if end > len(words) {
			end = len(words)
		}
		out = append(out, strings.Join(words[start:end], " "))
		if end == len(words) {
			break
		}
	}
	return out
}
