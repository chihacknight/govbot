package corpus

import (
	"regexp"
	"strings"
)

// CleaningReport records what Clean removed from a bill's raw extracted
// body, so cleaning is auditable rather than a silent transformation —
// CLAUDE.md's "is this tested by snapshots?" applies here as much as to
// any other output that shapes what a person (or a model) ends up reading.
type CleaningReport struct {
	// NumberedLines is true when this document used the per-line-numbering
	// convention common to PDF-typeset bill text: every line of the
	// printed page prefixed with its line number, resetting each page.
	// Verified on Wyoming's HB0002 (application/pdf source). Detected
	// generically from the text itself — what fraction of lines match the
	// pattern — not from jurisdiction or media type, so it also covers any
	// other state using the same drafting convention without a per-state
	// rule. Illinois (text/html) and Congress (text/xml) were verified
	// NOT to trigger this: both are extracted as already-flowing text.
	NumberedLines bool

	// LineNumberMarkersRemoved counts line-number prefixes stripped,
	// including bare page-blank-line markers (a lone "14" on its own line,
	// meaning the original PDF had a blank line there).
	LineNumberMarkersRemoved int

	// FurnitureLines maps each distinct line identified as repeated page
	// furniture (a running header/footer) to how many times it occurred.
	// A real sentence inside one bill's text is not expected to repeat
	// verbatim three or more times; a page header or a "<page> <bill id>"
	// footer is.
	FurnitureLines map[string]int
}

// lineNumberRe matches a PDF-typeset line-number prefix: 1-3 digits —
// bounded specifically to exclude 4-digit years like "2026", which would
// otherwise be indistinguishable from a very long page's line count — at
// the start of a line, either alone (the printed line was blank) or
// followed by the line's real content.
var lineNumberRe = regexp.MustCompile(`^(\d{1,3})(?:\s+(.*))?$`)

// bareDigitsRe matches a line that is *only* 1-3 digits and nothing else.
// Checked unconditionally, independent of the pervasive-numbering
// detection below — verified on real data: Wyoming's Enrolled HB0002
// numbers only its page footers ("1", "2", "3", one bare digit per page),
// not every content line, so the document never crosses the 60% threshold
// that would enable prefix-stripping. Left unhandled, each footer digit —
// a different value per page, so it never repeats verbatim and can't be
// caught by furniture detection either — glues onto the end of whatever
// sentence happened to sit at the bottom of that page ("...the
// International Residential Code. 1"). A line that is nothing but a bare
// page-range number is never real bill content on its own, in either the
// numbered or the un-numbered convention, so this check applies to both.
var bareDigitsRe = regexp.MustCompile(`^\d{1,3}$`)

const (
	numberedLineThreshold  = 0.6 // fraction of non-blank lines that must match to call a doc "numbered"
	furnitureMinOccurrence = 3
	furnitureMaxLineLength = 100 // runes; a repeated 100+ char line is content, not furniture

	// templateFurnitureMinDigitDensity gates template-based furniture
	// matching (see digitDensity) to lines dense enough with digits to be
	// plausibly a footer or internal drafting code, not ordinary prose
	// with one embedded number. Verified on real text: Illinois's HB2 has
	// a footer "HB0002- 2 -LRB104 03384 SPS 13406 b" at density 0.62,
	// while an ordinary numbered-clause sentence like "Section 1 of this
	// Act" sits at 0.06 — a wide, safe margin between the two.
	templateFurnitureMinDigitDensity = 0.3
)

// digitRunRe matches a maximal run of digits, for normalizeDigits.
var digitRunRe = regexp.MustCompile(`\d+`)

// normalizeDigits replaces every run of digits in s with a single '#', so
// two lines that differ only in an embedded number (a page counter, say)
// compare equal.
func normalizeDigits(s string) string {
	return digitRunRe.ReplaceAllString(s, "#")
}

// digitDensity reports what fraction of s's non-space characters are
// digits.
func digitDensity(s string) float64 {
	var digits, total int
	for _, r := range s {
		if r == ' ' || r == '\t' {
			continue
		}
		total++
		if r >= '0' && r <= '9' {
			digits++
		}
	}
	if total == 0 {
		return 0
	}
	return float64(digits) / float64(total)
}

// blankKind distinguishes two things that both look like an empty line
// after line-number stripping, but mean opposite things for paragraph
// joining — see removeFurnitureAndJoin's doc comment for the real example
// that made this distinction necessary.
type blankKind int

const (
	notBlank blankKind = iota
	// literalBlank is a line that was already empty in the raw extracted
	// text — most commonly, in the numbered PDF format, the single blank
	// line a page-to-text conversion leaves between one page's footer and
	// the next page's header. Purely a page-transition artifact.
	literalBlank
	// numberBlank is a bare line-number marker ("14" on its own line)
	// meaning the *printed page itself* had a blank line there — a real
	// typesetting choice by whoever drafted the bill (spacing before a
	// heading, between clauses), not an artifact of extraction.
	numberBlank
)

type taggedLine struct {
	text  string
	blank blankKind
}

// LoadCleanedText reads one version's *_extracted.txt file and returns its
// cleaned body — parseExtractedText to strip govbot's own header block,
// then Clean to strip PDF artifacts. The one entry point callers outside
// this package need for "give me this version's text, ready to chunk".
func LoadCleanedText(path string) (string, CleaningReport, error) {
	et, err := parseExtractedText(path)
	if err != nil {
		return "", CleaningReport{}, err
	}
	text, report := Clean(et.Body)
	return text, report, nil
}

// Clean strips PDF line-numbering artifacts and repeated page furniture
// (headers/footers) from a bill's raw extracted body, then rejoins the
// resulting hard-wrapped lines into flowing paragraphs — a numbered PDF
// line is one printed line, not one sentence, so leaving it unjoined
// fragments every sentence that happened to wrap.
//
// Verified against real data from all three extraction sources currently
// in the corpus: Wyoming (application/pdf, heavily line-numbered and
// paginated — every content line prefixed 1-N, resetting each page),
// Illinois (text/html, already flowing text) and Congress (text/xml,
// already flowing text). Detection is generic rather than keyed to
// jurisdiction or media type, so it applies unmodified to any other state
// using either convention.
func Clean(body string) (string, CleaningReport) {
	report := CleaningReport{FurnitureLines: map[string]int{}}
	rawLines := strings.Split(body, "\n")

	report.NumberedLines = detectNumbered(rawLines)

	tagged := make([]taggedLine, 0, len(rawLines))
	for _, l := range rawLines {
		trimmed := strings.TrimRight(l, " \t\r")
		t := strings.TrimSpace(trimmed)

		switch {
		case t == "":
			tagged = append(tagged, taggedLine{blank: literalBlank})
		case bareDigitsRe.MatchString(t):
			// A page number or blank-line marker on its own — always
			// furniture, whether or not this document uses pervasive
			// per-line numbering. See bareDigitsRe's doc comment.
			report.LineNumberMarkersRemoved++
			tagged = append(tagged, taggedLine{blank: numberBlank})
		case report.NumberedLines:
			// Only strip a leading "N " prefix when the document as a
			// whole uses the pervasive convention — an isolated leading
			// digit on an otherwise-flowing document (a statute citation
			// like "5 ILCS 470/1 Amends...") is real content, not a line
			// number, and must be left alone.
			if m := lineNumberRe.FindStringSubmatch(t); m != nil {
				report.LineNumberMarkersRemoved++
				tagged = append(tagged, taggedLine{text: m[2], blank: notBlank})
			} else {
				tagged = append(tagged, taggedLine{text: trimmed, blank: notBlank})
			}
		default:
			tagged = append(tagged, taggedLine{text: trimmed, blank: notBlank})
		}
	}

	return removeFurnitureAndJoin(tagged, report.FurnitureLines), report
}

// detectNumbered reports whether at least numberedLineThreshold of this
// document's non-blank lines match the PDF line-number convention. A
// per-document fraction, not a per-line guess, because an isolated line
// that happens to start with a small number ("(1) family dwelling" does
// not, but a genuine list item introduced as e.g. "1. Findings" would) is
// completely ordinary bill text; it is only the pervasive, page-wide
// pattern that marks this as the numbered PDF convention.
func detectNumbered(lines []string) bool {
	var nonBlank, matching int
	for _, l := range lines {
		t := strings.TrimSpace(l)
		if t == "" {
			continue
		}
		nonBlank++
		if lineNumberRe.MatchString(t) {
			matching++
		}
	}
	if nonBlank == 0 {
		return false
	}
	return float64(matching)/float64(nonBlank) >= numberedLineThreshold
}

// removeFurnitureAndJoin removes repeated page furniture and rejoins the
// remaining hard-wrapped lines into flowing paragraphs, in one pass.
//
// It has to be one pass, not "strip furniture, then join on blank lines",
// because of a real failure mode found by inspecting Wyoming's actual
// output: a sentence that happens to span a page break has the page's
// footer, a genuine blank line, and the next page's header sitting right
// in the middle of it —
//
//	...political subdivision
//	3 HB0002
//	<literal blank: the page-to-text gap itself>
//	2026 STATE OF WYOMING 26LSO-0191
//	1 of the state, including a planning commission...
//
// Removing only the footer and header leaves that blank line behind, and a
// naive "blank line = paragraph break" join then splits one sentence into
// two. The fix: a *literal* blank line directly adjacent to removed
// furniture is a page-transition artifact and gets absorbed.
//
// That alone over-absorbs, though — found by chunking real output and
// seeing two genuinely different sections merged into one paragraph:
//
//	14 CHAPTER 13
//	15 BUILDING PERMIT TIMELINES
//	1 HB0002
//	<literal blank>
//	2026 STATE OF WYOMING 26LSO-0191
//	1                                  <- bare marker: page 2's own line 1 was blank
//	2 16-13-101. Permitting timeline...
//
// Here the line *right after* the header is a bare line-number marker
// ("1"), not a literal blank — meaning page 2's own typesetting put a
// blank line before its heading, same as page 1 did before "CHAPTER 13".
// That is real content structure, not page-transition noise, and merging
// through it wrongly welds two different headings into one paragraph. So
// only a literalBlank is ever absorbed; a numberBlank always ends the
// current paragraph, whether or not furniture was just removed.
//
// Exact-text repetition alone misses a real case, found by running the
// real search index built on top of this and seeing Illinois's HB2 leak
// "HB0002- 2 -LRB104 03384 SPS 13406 b" into a chunk body: the same class
// of per-page footer as Wyoming's, but with the page number embedded in
// the middle of otherwise-fixed text rather than standing alone, so no two
// occurrences are byte-identical and exact matching never sees the
// repetition. isFurnitureLine additionally checks whether a line's
// *template* — its text with every digit run replaced by '#' — repeats,
// gated by digitDensity so this doesn't also swallow a legitimately
// repeated numbered-clause phrasing like "Section 1 of this Act", "Section
// 2 of this Act", ... (low digit density; a footer/code is digit-dense).
func removeFurnitureAndJoin(tagged []taggedLine, removed map[string]int) string {
	counts := map[string]int{}
	templateCounts := map[string]int{}
	for _, tl := range tagged {
		if tl.blank != notBlank || len([]rune(tl.text)) > furnitureMaxLineLength {
			continue
		}
		counts[tl.text]++
		if digitDensity(tl.text) >= templateFurnitureMinDigitDensity {
			templateCounts[normalizeDigits(tl.text)]++
		}
	}
	isFurniture := func(text string) bool {
		if counts[text] >= furnitureMinOccurrence {
			return true
		}
		return digitDensity(text) >= templateFurnitureMinDigitDensity &&
			templateCounts[normalizeDigits(text)] >= furnitureMinOccurrence
	}

	var paragraphs []string
	var current []string
	flush := func() {
		if len(current) > 0 {
			paragraphs = append(paragraphs, strings.Join(current, " "))
			current = nil
		}
	}

	justRemovedFurniture := false
	for _, tl := range tagged {
		switch {
		case tl.blank == notBlank && isFurniture(tl.text):
			removed[tl.text]++
			justRemovedFurniture = true
		case tl.blank == literalBlank:
			if justRemovedFurniture {
				continue // page-transition gap, not a paragraph break
			}
			flush()
		case tl.blank == numberBlank:
			flush() // always genuine content structure — see doc comment
			justRemovedFurniture = false
		default: // real content
			current = append(current, tl.text)
			justRemovedFurniture = false
		}
	}
	flush()
	return strings.Join(paragraphs, "\n\n")
}
