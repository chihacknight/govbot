package chunk

import (
	"os"
	"strings"
	"testing"
)

func TestSectionLabel(t *testing.T) {
	cases := []struct {
		para      string
		wantLabel string
		wantOK    bool
	}{
		{"Section 1. W.S. 16-13-101 is created to read:", "Section 1", true},
		{"Section 2. This act shall apply to...", "Section 2", true},
		{"16-13-101. Permitting timeline for residential building permits.", "§16-13-101", true},
		{`(a) As used in this section:`, "", false},
		{`(i) "Application" means a residential building permit application`, "", false},
		// A statute citation appearing mid-sentence (not opening the
		// paragraph as its own definition) must not be mistaken for a new
		// section heading.
		{"As required by 16-13-101, the entity shall comply.", "", false},
	}
	for _, c := range cases {
		label, ok := sectionLabel(c.para)
		if ok != c.wantOK || label != c.wantLabel {
			t.Errorf("sectionLabel(%q) = (%q, %v), want (%q, %v)", c.para, label, ok, c.wantLabel, c.wantOK)
		}
	}
}

func TestIdentity_Header(t *testing.T) {
	id := Identity{BillID: "HB0002", Title: "Fast Track Permits Act.", Jurisdiction: "wy", Session: "2026"}
	got := id.Header("§16-13-101")
	want := "HB0002 · Fast Track Permits Act. · WY 2026 · §16-13-101"
	if got != want {
		t.Errorf("header = %q, want %q", got, want)
	}

	// A chunk taken before any section heading still gets a usable header.
	gotNoSection := id.Header("")
	wantNoSection := "HB0002 · Fast Track Permits Act. · WY 2026"
	if gotNoSection != wantNoSection {
		t.Errorf("header(\"\") = %q, want %q", gotNoSection, wantNoSection)
	}
}

func TestSplit_NeverSpansTwoSections(t *testing.T) {
	text := strings.Join([]string{
		"Section 1. W.S. 16-13-101 is created to read:",
		"16-13-101. Permitting timeline for residential building permits.",
		"(a) As used in this section: some short filler text here.",
		"Section 2. This act shall apply to building permit applications.",
		"Section 3. This act is effective July 1, 2026.",
	}, "\n\n")

	chunks := Split(text, Identity{BillID: "HB0002"}, Options{TargetWords: 100, OverlapWords: 10})

	sawSection2Start := false
	for _, c := range chunks {
		if strings.Contains(c.Body, "Section 2.") {
			sawSection2Start = true
		}
		if sawSection2Start && strings.Contains(c.Body, "16-13-101. Permitting") {
			t.Errorf("chunk mixes content from two different sections: %q", c.Body)
		}
	}
	// Section 1, Section 2, and Section 3 should each start a fresh chunk.
	sectionsSeen := map[string]bool{}
	for _, c := range chunks {
		if c.Section != "" {
			sectionsSeen[c.Section] = true
		}
	}
	for _, want := range []string{"Section 1", "Section 2", "Section 3"} {
		if !sectionsSeen[want] {
			t.Errorf("expected a chunk labeled %q, got sections: %v", want, sectionsSeen)
		}
	}
}

// TestSplit_HeadingMidParagraph_Illinois reproduces the exact shape found
// in real Illinois bill HB3433: a heading buried mid-line inside one large
// paragraph, rather than at any paragraph start — Illinois/Congress
// extraction (HTML/XML) doesn't produce PDF-page-shaped paragraph breaks
// the way Wyoming's does, so the whole bill body can land in one blob.
// Before this fix, "Section 5." here was invisible to the chunker.
func TestSplit_HeadingMidParagraph_Illinois(t *testing.T) {
	text := "the People of the State of Illinois, represented in the General Assembly: " +
		"Section 5. The Department of Natural Resources shall establish a program " +
		"to restore habitat along the river corridor by no later than one year " +
		"after the effective date of this amendatory Act."

	chunks := Split(text, Identity{BillID: "HB3433"}, Options{})

	var sawBefore, sawSection5 bool
	for _, c := range chunks {
		if strings.Contains(c.Body, "represented in the General Assembly") {
			sawBefore = true
			if c.Section == "Section 5" {
				t.Error("text before the heading must not be labeled with the section it precedes")
			}
		}
		if strings.HasPrefix(c.Body, "Section 5.") {
			sawSection5 = true
			if c.Section != "Section 5" {
				t.Errorf("chunk starting with the heading should be labeled Section 5, got %q", c.Section)
			}
			if strings.Contains(c.Body, "represented in the General Assembly") {
				t.Error("content from before the heading leaked into the chunk after it")
			}
		}
	}
	if !sawBefore || !sawSection5 {
		t.Fatalf("expected chunks both before and from Section 5; chunks: %+v", chunks)
	}
}

// TestSplit_HeadingMidParagraph_Congress reproduces Congress's own
// section-heading convention, which doesn't use the word "Section" at
// all — verified on real bill text (HR1, Public Law): "SEC. 10101. REPEAL
// OF..." Proves secRe fires both at a paragraph start and mid-paragraph,
// and that an inline cross-reference to a section number is NOT mistaken
// for a heading (the all-caps-title requirement is the disambiguator).
func TestSplit_HeadingMidParagraph_Congress(t *testing.T) {
	text := "This Act may be cited as the Test Act. " +
		"SEC. 101. SHORT TITLE. This Act establishes new requirements for leasing " +
		"of Federal land as described in the following subsections of this title."

	chunks := Split(text, Identity{BillID: "HR1"}, Options{})

	var sawSection101 bool
	for _, c := range chunks {
		if strings.HasPrefix(c.Body, "SEC. 101.") {
			sawSection101 = true
			if c.Section != "Section 101" {
				t.Errorf("chunk starting with SEC. 101. should be labeled Section 101, got %q", c.Section)
			}
		}
	}
	if !sawSection101 {
		t.Fatalf("expected a chunk starting at SEC. 101.; chunks: %+v", chunks)
	}
}

// TestSectionLabel_IllinoisHyphenatedCitation reproduces real HB3433 text:
// Illinois's own citation format uses one hyphen ("805-575"), unlike
// Wyoming's three-part statute citations ("16-13-101"). Without capturing
// the hyphenated suffix, the label truncated to "Section 805", dropping
// the part that actually identifies the provision.
func TestSectionLabel_IllinoisHyphenatedCitation(t *testing.T) {
	label, ok := sectionLabel("Section 805-575 as follows: (20 ILCS 805/805-575 new)")
	if !ok {
		t.Fatal("expected a match")
	}
	if label != "Section 805-575" {
		t.Errorf("label = %q, want %q", label, "Section 805-575")
	}
}

func TestFindInlineHeading_IgnoresCrossReferenceNotAllCaps(t *testing.T) {
	// A cross-reference to a section number, followed by an ordinary
	// (not all-caps) sentence, must not be mistaken for a new federal
	// heading — this is exactly the false-positive risk secRe's
	// disambiguator exists to avoid.
	text := "as required by SEC. 5. This requirement applies broadly to all filings."
	if _, ok := findInlineHeading(text); ok {
		t.Error("a cross-reference followed by a normal (non-all-caps) sentence must not be treated as a heading")
	}
}

func TestFindInlineHeading_MultipleHeadingsInOneParagraph(t *testing.T) {
	// A single paragraph opening with one heading and containing a second
	// further in — the second must still be found, even though the first
	// match (at position 0) is not what findInlineHeading looks for.
	text := "Section 1. First provision text here. Section 2. Second provision text here."
	idx, ok := findInlineHeading(text)
	if !ok {
		t.Fatal("expected to find the second heading")
	}
	if !strings.HasPrefix(text[idx:], "Section 2.") {
		t.Errorf("found heading at wrong position: %q", text[idx:idx+15])
	}
}

func TestSplit_OversizedParagraphIsWindowed(t *testing.T) {
	// One paragraph far larger than the target must still get split, with
	// overlap between the resulting windows.
	words := make([]string, 500)
	for i := range words {
		words[i] = "word"
	}
	huge := strings.Join(words, " ")

	chunks := Split(huge, Identity{BillID: "TEST"}, Options{TargetWords: 100, OverlapWords: 20})
	if len(chunks) < 5 {
		t.Fatalf("expected a 500-word paragraph windowed at 100 words to produce >= 5 chunks, got %d", len(chunks))
	}
	for _, c := range chunks {
		if c.WordCount > 100 {
			t.Errorf("chunk exceeds target size: %d words", c.WordCount)
		}
	}
}

func TestSplit_OverlapCarriesWithinASection(t *testing.T) {
	// Build one section with enough short paragraphs to force >1 chunk,
	// and confirm the tail of chunk N reappears at the head of chunk N+1.
	var paras []string
	paras = append(paras, "Section 1. Test section.")
	for i := 0; i < 20; i++ {
		paras = append(paras, "This is filler paragraph number for testing overlap behavior here today.")
	}
	text := strings.Join(paras, "\n\n")

	chunks := Split(text, Identity{BillID: "HB0001"}, Options{TargetWords: 60, OverlapWords: 20})
	if len(chunks) < 2 {
		t.Fatalf("expected multiple chunks, got %d", len(chunks))
	}
	// Every chunk after the first (within the same section) should share
	// some trailing text with its predecessor.
	for i := 1; i < len(chunks); i++ {
		if chunks[i].Section != chunks[i-1].Section {
			continue // section boundary: overlap intentionally does not apply
		}
		prevTail := lastNWords(chunks[i-1].Body, 5)
		if !strings.Contains(chunks[i].Body, prevTail) {
			t.Errorf("chunk %d does not contain overlap from chunk %d's tail (%q) in body:\n%s",
				i, i-1, prevTail, chunks[i].Body)
		}
	}
}

func lastNWords(s string, n int) string {
	w := strings.Fields(s)
	if len(w) <= n {
		return s
	}
	return strings.Join(w[len(w)-n:], " ")
}

// TestSplit_WY_HB0002_RealCleanedText chunks the actual cleaned Wyoming
// HB0002 golden fixture (produced by internal/corpus.Clean) and checks
// concrete, human-verifiable properties rather than a brittle full-text
// golden compare — chunk boundaries are expected to shift as Options are
// tuned against the eval harness later, and that tuning shouldn't require
// touching a golden file every time.
func TestSplit_WY_HB0002_RealCleanedText(t *testing.T) {
	raw, err := os.ReadFile("../../testdata/wy_hb0002_cleaned.golden.txt")
	if err != nil {
		t.Fatal(err)
	}
	id := Identity{BillID: "HB0002", Title: "Fast Track Permits Act.", Jurisdiction: "wy", Session: "2026"}
	chunks := Split(string(raw), id, Options{})

	if len(chunks) == 0 {
		t.Fatal("expected at least one chunk")
	}
	for _, c := range chunks {
		if c.WordCount > DefaultTargetWords {
			t.Errorf("chunk %d exceeds DefaultTargetWords: %d words", c.Index, c.WordCount)
		}
		if !strings.HasPrefix(c.Text, "HB0002 · Fast Track Permits Act. · WY 2026") {
			t.Errorf("chunk %d missing identity header prefix: %q", c.Index, c.Text[:min(60, len(c.Text))])
		}
	}

	// §16-13-101 is the bill's substantive section and should appear as a
	// section label on at least one chunk, and that chunk's body should
	// contain real content from it, not just the heading.
	found := false
	for _, c := range chunks {
		if c.Section == "§16-13-101" && strings.Contains(c.Body, "Permitting timeline") {
			found = true
		}
	}
	if !found {
		t.Error("expected a chunk labeled §16-13-101 containing the section's opening text")
	}
}

func min(a, b int) int {
	if a < b {
		return a
	}
	return b
}

// Regression: the zero value must not be mistaken for the defaults. For a long
// time index.Build passed Options{}, which meant NO overlap, while the docs
// promised ~20%. DefaultOptions is how a caller asks for the documented ones.
func TestDefaultOptions_HaveOverlapAndZeroValueDoesNot(t *testing.T) {
	d := DefaultOptions()
	if d.TargetWords != DefaultTargetWords || d.OverlapWords != DefaultOverlapWords || d.OverlapWords == 0 {
		t.Errorf("DefaultOptions() = %+v, want target %d and overlap %d", d, DefaultTargetWords, DefaultOverlapWords)
	}
	if got := (Options{}).withDefaults().OverlapWords; got != 0 {
		t.Errorf("zero Options overlap = %d, want 0 (explicit 'no overlap' must stay expressible)", got)
	}
}

func TestSplit_OverlapNeverOverfillsAWindow(t *testing.T) {
	// Paragraphs longer than the overlap but within the target: carrying a whole one over
	// used to make windows of nearly twice the target (design.md §4.3).
	para := strings.TrimSpace(strings.Repeat("word ", 90))
	text := "Section 1. Test.\n\n" + strings.Join([]string{para, para, para, para}, "\n\n")
	chunks := Split(text, Identity{BillID: "HB0001"}, Options{TargetWords: 110, OverlapWords: 22})
	if len(chunks) < 3 {
		t.Fatalf("expected several chunks, got %d", len(chunks))
	}
	for _, c := range chunks {
		if c.WordCount > 110+22 {
			t.Errorf("chunk %d has %d words, over target+overlap (132)", c.Index, c.WordCount)
		}
	}
	// The overlap still carries: chunk 2 starts with the last 22 words of chunk 1.
	if !strings.HasPrefix(chunks[2].Body, lastNWords(chunks[1].Body, 22)) {
		t.Errorf("chunk 2 does not start with chunk 1's last 22 words:\n%s", chunks[2].Body)
	}
}

func TestLastWords_KeepsSpacingAndCountsFromTheEnd(t *testing.T) {
	if got := lastWords("one two  three\nfour", 2); got != "three\nfour" {
		t.Errorf("lastWords = %q", got)
	}
	if got := lastWords("one two", 5); got != "one two" {
		t.Errorf("lastWords (fewer words than n) = %q", got)
	}
}
