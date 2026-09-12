package corpus

import (
	"os"
	"strings"
	"testing"
)

func TestDetectNumbered(t *testing.T) {
	numbered := []string{
		"1 AN ACT relating to city, county, state and local powers;",
		"2 requiring local government entities to comply with",
		"3 deadlines for reviewing specified residential building",
		"4 permits;",
	}
	if !detectNumbered(numbered) {
		t.Error("expected pervasively-numbered lines to be detected as numbered")
	}

	flowing := []string{
		"Full Text of SB0575 Illinois General Assembly ILGA.GOV SB0575 - 104th General Assembly",
		"104TH GENERAL ASSEMBLY State of Illinois 2025 and 2026",
		"SYNOPSIS AS INTRODUCED: 5 ILCS 470/1 Amends the Official United States Flag Act.",
	}
	if detectNumbered(flowing) {
		t.Error("already-flowing text (no per-line numbering) must not be detected as numbered")
	}

	// A single list item that happens to start with a digit ("1. Findings")
	// is ordinary bill text, not the pervasive PDF convention — the
	// threshold must not fire on an isolated match.
	mostlyFlowing := []string{
		"This bill makes the following findings:",
		"1. The current process is too slow.",
		"The legislature intends to correct this by amending the relevant statute",
		"to require faster review, effective immediately upon passage of this act.",
		"Further provisions follow in subsequent sections of this act as enacted.",
	}
	if detectNumbered(mostlyFlowing) {
		t.Error("one incidental leading-digit line among flowing prose must not trip the numbered detector")
	}
}

func TestDetectNumbered_YearNotMistakenForLineNumber(t *testing.T) {
	// "2026 STATE OF WYOMING 26LSO-0191" must not itself look numbered —
	// 4-digit years are deliberately excluded from lineNumberRe.
	if lineNumberRe.MatchString("2026 STATE OF WYOMING 26LSO-0191") {
		t.Error("a 4-digit year prefix must not match the line-number pattern")
	}
	if !lineNumberRe.MatchString("14 CHAPTER 13") {
		t.Error("a 1-3 digit line-number prefix must match")
	}
}

func TestClean_PageBoundaryDoesNotSplitASentence(t *testing.T) {
	// Reproduces the exact shape found in real Wyoming output: a sentence
	// whose footer/blank/header page-transition lands mid-sentence. Before
	// the fix, this produced two paragraphs instead of one.
	body := strings.Join([]string{
		`22 (v) "Local government entity" means a governing`,
		`23 body of a city, town, county or other political subdivision`,
		`3 HB0002`,
		``,
		`2026 STATE OF WYOMING 26LSO-0191`,
		`1 of the state, including a planning commission or a planning`,
		`2 and zoning commission;`,
		// Repeat the furniture lines elsewhere so they clear the
		// furnitureMinOccurrence threshold, matching a real multi-page bill.
		`4 HB0002`,
		``,
		`2026 STATE OF WYOMING 26LSO-0191`,
		`1 filler line one`,
		`5 HB0002`,
		``,
		`2026 STATE OF WYOMING 26LSO-0191`,
		`1 filler line two`,
	}, "\n")

	cleaned, report := Clean(body)
	if !report.NumberedLines {
		t.Fatal("expected this fixture to be detected as numbered")
	}
	want := `"Local government entity" means a governing body of a city, town, county or other political subdivision of the state, including a planning commission or a planning and zoning commission;`
	if !strings.Contains(cleaned, want) {
		t.Errorf("expected the sentence to flow across the page boundary as one paragraph.\ngot:\n%s\nwant substring:\n%s", cleaned, want)
	}
	if strings.Contains(cleaned, "HB0002") {
		t.Error("footer furniture (\"N HB0002\") must be fully removed")
	}
	if strings.Contains(cleaned, "STATE OF WYOMING") {
		t.Error("header furniture must be fully removed")
	}
}

// TestClean_BareFooterDigitOnAnUnnumberedDocument reproduces the exact
// shape found in Wyoming's real Enrolled HB0002: a document that does NOT
// use pervasive per-line numbering (so report.NumberedLines is false), but
// whose page footers are still bare digits — a different value per page,
// so they never repeat verbatim and can't be caught by furniture
// detection either. Before this was fixed, the footer glued onto the end
// of whatever sentence sat at the bottom of that page.
func TestClean_BareFooterDigitOnAnUnnumberedDocument(t *testing.T) {
	body := strings.Join([]string{
		"AN ACT relating to city, county, state and local powers;",
		"requiring local government entities to comply with",
		"deadlines for reviewing specified residential building",
		"permits.",
		"1",
		"Be It Enacted by the Legislature of the State of Wyoming:",
	}, "\n")

	cleaned, report := Clean(body)
	if report.NumberedLines {
		t.Fatal("this fixture must NOT trip the pervasive-numbering detector (only the footer has a bare digit)")
	}
	if strings.Contains(cleaned, "permits. 1") || strings.HasSuffix(strings.TrimSpace(cleaned), "1") {
		t.Errorf("bare footer digit leaked into cleaned text: %q", cleaned)
	}
	if !strings.Contains(cleaned, "permits.") {
		t.Error("expected the real sentence to survive cleaning")
	}
}

func TestClean_NonNumberedTextIsPreservedAsIs(t *testing.T) {
	// Illinois/Congress-shaped input: already flowing, nothing repeats.
	// Clean should not alter it beyond normalizing paragraph joins.
	body := "Full Text of SB0575 Illinois General Assembly ILGA.GOV SB0575 - 104th General Assembly " +
		"104TH GENERAL ASSEMBLY State of Illinois 2025 and 2026SB0575 Introduced 1/24/2025, by Sen. Don Harmon " +
		"SYNOPSIS AS INTRODUCED: 5 ILCS 470/1    Amends the Official United States Flag Act."

	cleaned, report := Clean(body)
	if report.NumberedLines {
		t.Error("single-line flowing text must not be detected as numbered")
	}
	if len(report.FurnitureLines) != 0 {
		t.Errorf("nothing should be identified as furniture in non-repeating text, got %v", report.FurnitureLines)
	}
	if cleaned != body {
		t.Errorf("non-numbered single-paragraph text should pass through unchanged.\ngot:  %q\nwant: %q", cleaned, body)
	}
}

// TestClean_WY_HB0002_Golden compares Clean()'s output against a committed
// golden fixture, generated from and verified against the real bill
// (govbot-data/wy-legislation HB0002, 2026 session, Introduced version).
// Following this repo's snapshots-as-tests convention: a change to
// cleaning behavior shows up here as a diff to review, not a silent
// behavior change.
func TestClean_WY_HB0002_Golden(t *testing.T) {
	et, err := parseExtractedText("../../testdata/wy_hb0002_extracted.txt")
	if err != nil {
		t.Fatal(err)
	}
	cleaned, report := Clean(et.Body)

	if !report.NumberedLines {
		t.Error("HB0002 uses Wyoming's per-line-numbered PDF format and must be detected as numbered")
	}
	if report.FurnitureLines["2026 STATE OF WYOMING 26LSO-0191"] == 0 {
		t.Error("expected the repeated page header to be identified as furniture")
	}

	golden, err := os.ReadFile("../../testdata/wy_hb0002_cleaned.golden.txt")
	if err != nil {
		t.Fatal(err)
	}
	want := strings.TrimRight(string(golden), "\n")
	got := strings.TrimRight(cleaned, "\n")
	if got != want {
		t.Errorf("cleaned output does not match testdata/wy_hb0002_cleaned.golden.txt.\n\ngot:\n%s\n\nwant:\n%s", got, want)
	}
}

// TestClean_WY_HB0002_Enrolled_Golden covers the Enrolled version of the
// same bill — deliberately a different real-world shape than the
// Introduced golden above: bare-digit page footers with NO leading "N "
// content prefix anywhere (so report.NumberedLines is false, exercising
// the bareDigitsRe path rather than the pervasive-numbering path), a
// five-line header including "Visual Markup Detected:", and different
// furniture text entirely (no bill-id footer, a multi-line letterhead
// instead).
func TestClean_WY_HB0002_Enrolled_Golden(t *testing.T) {
	et, err := parseExtractedText("../../testdata/wy_hb0002_enrolled_extracted.txt")
	if err != nil {
		t.Fatal(err)
	}
	if !et.VisualMarkup {
		t.Error("expected VisualMarkup = true for the Enrolled version")
	}
	cleaned, report := Clean(et.Body)

	if report.NumberedLines {
		t.Error("the Enrolled version numbers only its footers, not body lines, and must NOT trip pervasive-numbering detection")
	}
	if report.FurnitureLines["ORIGINAL HOUSE"] == 0 {
		t.Error("expected the letterhead to be identified as furniture")
	}
	if strings.Contains(cleaned, "Code. 1") {
		t.Error("a bare footer digit leaked onto the end of a sentence")
	}

	golden, err := os.ReadFile("../../testdata/wy_hb0002_enrolled_cleaned.golden.txt")
	if err != nil {
		t.Fatal(err)
	}
	want := strings.TrimRight(string(golden), "\n")
	got := strings.TrimRight(cleaned, "\n")
	if got != want {
		t.Errorf("cleaned output does not match testdata/wy_hb0002_enrolled_cleaned.golden.txt.\n\ngot:\n%s\n\nwant:\n%s", got, want)
	}
}
