package corpus

import (
	"bufio"
	"os"
	"strings"
)

// ExtractedText is one *_extracted.txt file, split into the header block
// govbot's extraction step writes and the bill body that follows it.
//
// Every extracted file observed (Wyoming/PDF, Illinois/HTML, Congress/XML)
// shares the same four-line header before a "====" rule:
//
//	Title: Full Text of SB0575
//	Official Title:
//	Source: versions - Introduced
//	Media Type: text/html
//	================================================================================
//	<body text>
//
// Source is the field that matters here: it carries the same version note
// metadata.json uses, regardless of what the jurisdiction named the file on
// disk. Parsing it from here — rather than the filename — is what lets one
// piece of code classify versions for every jurisdiction.
type ExtractedText struct {
	Title         string
	OfficialTitle string
	SourceNote    string // the part after "Source: versions - "
	MediaType     string
	// VisualMarkup is set when govbot's extraction detected redline
	// (strikethrough/underline) formatting in the source PDF — verified on
	// Wyoming's Enrolled HB0002. Plain-text extraction can't represent
	// strikethrough/underline, so a chunk from a document with this set is
	// a weaker source for "what does this amendment actually change" than
	// one without it, even though the surrounding prose extracts fine.
	VisualMarkup bool
	Body         string
}

const extractedTextRule = "===="

// headerField identifies which field is currently accumulating text, so a
// value that wraps onto a following raw line (see below) is appended to the
// right place instead of ending header parsing early.
type headerField int

const (
	fieldNone headerField = iota
	fieldTitle
	fieldOfficialTitle
	fieldSource
	fieldMediaType
	fieldVisualMarkup // value not retained in full (see VisualMarkup), only its continuation is tracked
)

// parseExtractedText reads one *_extracted.txt file and splits its header
// from its body. A file with no recognizable header (unexpected upstream
// format) is returned with an empty header and the whole file as Body,
// rather than an error — a bill with unparsed metadata is still worth
// indexing; a bill silently dropped is not (CLAUDE.md: "fail loudly,
// recover gracefully" — this is the "recover gracefully" half, since a
// missing header is not a validation failure, just an older/unknown shape).
//
// Header field values can themselves wrap across more than one raw line —
// verified on real data: Congress's HJRES100 has an Official Title long
// enough that the extractor line-wrapped it before "Source:" ever appears.
// A naive one-line-per-field reader treats that wrap as "not a header
// line" and bails into body mode right there, silently losing the real
// Source line (and therefore the version note) into the bill body. This
// parser tracks which field is currently open and appends any
// unrecognized, non-blank line to it, rather than ending the header on the
// first line that isn't a field's first line.
func parseExtractedText(path string) (ExtractedText, error) {
	f, err := os.Open(path)
	if err != nil {
		return ExtractedText{}, err
	}
	defer f.Close()

	var title, officialTitle, source, mediaType strings.Builder
	var body strings.Builder
	var visualMarkup bool
	current := fieldNone
	sawRule := false
	sawAnyField := false

	appendCurrent := func(s string) {
		var b *strings.Builder
		switch current {
		case fieldTitle:
			b = &title
		case fieldOfficialTitle:
			b = &officialTitle
		case fieldSource:
			b = &source
		case fieldMediaType:
			b = &mediaType
		default:
			return
		}
		if b.Len() > 0 && s != "" {
			b.WriteByte(' ')
		}
		b.WriteString(s)
	}

	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 64*1024), 8*1024*1024) // bill text can run long lines when unwrapped

	inHeader := true
	for sc.Scan() {
		line := sc.Text()
		if inHeader {
			switch {
			case strings.HasPrefix(line, "Title: "):
				current, sawAnyField = fieldTitle, true
				appendCurrent(strings.TrimSpace(strings.TrimPrefix(line, "Title: ")))
				continue
			case line == "Title:":
				current, sawAnyField = fieldTitle, true
				continue
			case strings.HasPrefix(line, "Official Title: "):
				current, sawAnyField = fieldOfficialTitle, true
				appendCurrent(strings.TrimSpace(strings.TrimPrefix(line, "Official Title: ")))
				continue
			case line == "Official Title:":
				current, sawAnyField = fieldOfficialTitle, true
				continue
			case strings.HasPrefix(line, "Source: versions - "):
				current, sawAnyField = fieldSource, true
				appendCurrent(strings.TrimSpace(strings.TrimPrefix(line, "Source: versions - ")))
				continue
			case strings.HasPrefix(line, "Media Type: "):
				current, sawAnyField = fieldMediaType, true
				appendCurrent(strings.TrimSpace(strings.TrimPrefix(line, "Media Type: ")))
				continue
			case strings.HasPrefix(line, "Visual Markup Detected: "):
				current, sawAnyField = fieldVisualMarkup, true
				value := strings.TrimSpace(strings.TrimPrefix(line, "Visual Markup Detected: "))
				visualMarkup = strings.HasPrefix(value, "true")
				continue
			case strings.HasPrefix(line, extractedTextRule):
				sawRule = true
				inHeader = false
				current = fieldNone
				continue
			case line == "":
				continue // blank lines between (or before) header fields
			case sawAnyField:
				// Continuation of whichever field is currently open — see
				// the HJRES100 case in the doc comment.
				appendCurrent(strings.TrimSpace(line))
				continue
			default:
				// No field has started yet: this was never a header.
				inHeader = false
			}
		}
		if !inHeader {
			if body.Len() > 0 {
				body.WriteByte('\n')
			}
			body.WriteString(line)
		}
	}
	if err := sc.Err(); err != nil {
		return ExtractedText{}, err
	}
	if !sawRule {
		// No header at all: what we collected as "body" only starts from
		// the first line, since nothing before it triggered body mode.
		raw, err := os.ReadFile(path)
		if err != nil {
			return ExtractedText{}, err
		}
		return ExtractedText{Body: string(raw)}, nil
	}
	return ExtractedText{
		Title:         title.String(),
		OfficialTitle: officialTitle.String(),
		SourceNote:    source.String(),
		MediaType:     mediaType.String(),
		VisualMarkup:  visualMarkup,
		Body:          strings.TrimLeft(body.String(), "\n"),
	}, nil
}
