package corpus

import (
	"os"
	"path/filepath"
	"testing"
)

// writeTemp writes content to a new file under t.TempDir() and returns its path.
func writeTemp(t *testing.T, name, content string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), name)
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

// realWyomingSample is byte-for-byte the header format observed in
// govbot-data/wy-legislation HB0002_Introduced_extracted.txt.
const realWyomingSample = `Title:
Official Title:
Source: versions - Introduced
Media Type: application/pdf

================================================================================

2026 STATE OF WYOMING 26LSO-0191
HOUSE BILL NO. HB0002
Fast Track Permits Act.
`

// realIllinoisSample mirrors il-legislation SB575's header (HTML source).
const realIllinoisSample = `Title: Full Text of SB0575
Official Title:
Source: versions - Introduced
Media Type: text/html

================================================================================

Full Text of SB0575 Illinois General Assembly ILGA.GOV
`

// realCongressSample mirrors usa-legislation HR8303's header (XML source).
const realCongressSample = `Title:
Official Title: To authorize the Secretary of Education to award grants to revitalize schoolyards.
Source: versions - Introduced in House
Media Type: text/xml

================================================================================

119 HR 8303 IH: Revitalizing America's Schoolyards Act of 2026
`

func TestParseExtractedText_RealSamples(t *testing.T) {
	cases := []struct {
		name       string
		content    string
		wantNote   string
		wantMedia  string
		bodyPrefix string
	}{
		{"wyoming-pdf", realWyomingSample, "Introduced", "application/pdf", "2026 STATE OF WYOMING"},
		{"illinois-html", realIllinoisSample, "Introduced", "text/html", "Full Text of SB0575"},
		{"congress-xml", realCongressSample, "Introduced in House", "text/xml", "119 HR 8303 IH"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			path := writeTemp(t, c.name+"_extracted.txt", c.content)
			et, err := parseExtractedText(path)
			if err != nil {
				t.Fatal(err)
			}
			if et.SourceNote != c.wantNote {
				t.Errorf("SourceNote = %q, want %q", et.SourceNote, c.wantNote)
			}
			if et.MediaType != c.wantMedia {
				t.Errorf("MediaType = %q, want %q", et.MediaType, c.wantMedia)
			}
			if len(et.Body) < len(c.bodyPrefix) || et.Body[:len(c.bodyPrefix)] != c.bodyPrefix {
				t.Errorf("Body = %q..., want prefix %q", firstN(et.Body, 40), c.bodyPrefix)
			}
		})
	}
}

// realHJRES100Sample reproduces, byte-for-byte in shape, the header of
// usa-legislation HJRES100: an Official Title long enough to wrap onto a
// second raw line before "Source:" appears. A parser that treats every
// non-matching line as "end of header" loses the real Source line into the
// body here — this is the regression this test guards.
const realHJRES100Sample = `Title:
Official Title: Providing for congressional disapproval under chapter 8 of title
5, United States Code, of the rule submitted by the Federal Trade Commission relating to
Source: versions - Introduced in House
Media Type: text/xml

================================================================================

119TH CONGRESS
`

func TestParseExtractedText_WrappedOfficialTitle(t *testing.T) {
	path := writeTemp(t, "hjres100_extracted.txt", realHJRES100Sample)
	et, err := parseExtractedText(path)
	if err != nil {
		t.Fatal(err)
	}
	if et.SourceNote != "Introduced in House" {
		t.Errorf("SourceNote = %q, want %q (wrapped Official Title must not swallow the Source line)",
			et.SourceNote, "Introduced in House")
	}
	wantTitle := "Providing for congressional disapproval under chapter 8 of title " +
		"5, United States Code, of the rule submitted by the Federal Trade Commission relating to"
	if et.OfficialTitle != wantTitle {
		t.Errorf("OfficialTitle = %q, want %q", et.OfficialTitle, wantTitle)
	}
	if et.MediaType != "text/xml" {
		t.Errorf("MediaType = %q, want %q", et.MediaType, "text/xml")
	}
}

// realVisualMarkupSample reproduces the header shape of Wyoming's Enrolled
// HB0002: a fifth header field, "Visual Markup Detected:", between Media
// Type and the rule. Verified present on 581 files across the IL+USA+WY
// corpus. Before this field was recognized, its explanation sentence was
// silently appended onto MediaType instead of being parsed as its own
// field — this test guards that it's now handled properly.
const realVisualMarkupSample = `Title:
Official Title:
Source: versions - Enrolled
Media Type: application/pdf
Visual Markup Detected: true -- this document likely contains redline (strikethrough/underline) formatting; plain text extraction may not faithfully represent what the bill changes. See the saved original file.

================================================================================

ORIGINAL HOUSE
`

func TestParseExtractedText_VisualMarkupField(t *testing.T) {
	path := writeTemp(t, "hb0002_enrolled_extracted.txt", realVisualMarkupSample)
	et, err := parseExtractedText(path)
	if err != nil {
		t.Fatal(err)
	}
	if !et.VisualMarkup {
		t.Error("expected VisualMarkup = true")
	}
	if et.MediaType != "application/pdf" {
		t.Errorf("MediaType = %q, want %q (must not be polluted by the Visual Markup line)", et.MediaType, "application/pdf")
	}
	if et.SourceNote != "Enrolled" {
		t.Errorf("SourceNote = %q, want %q", et.SourceNote, "Enrolled")
	}
	if et.Body != "ORIGINAL HOUSE" {
		t.Errorf("Body = %q, want %q", et.Body, "ORIGINAL HOUSE")
	}
}

func TestParseExtractedText_NoHeader(t *testing.T) {
	// A file with no recognizable header should still parse — the whole
	// thing becomes Body rather than an error, per the "recover
	// gracefully" contract in the doc comment.
	path := writeTemp(t, "plain.txt", "just some bill text with no header at all\nsecond line\n")
	et, err := parseExtractedText(path)
	if err != nil {
		t.Fatal(err)
	}
	if et.SourceNote != "" {
		t.Errorf("expected no SourceNote, got %q", et.SourceNote)
	}
	if et.Body == "" {
		t.Error("expected non-empty Body for a headerless file")
	}
}

func firstN(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n]
}
