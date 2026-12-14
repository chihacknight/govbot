//! Reads one `*_extracted.txt` file: the header block govbot's extraction step writes, then the
//! bill body.
//!
//! Every extracted file seen (Wyoming/PDF, Illinois/HTML, Congress/XML) starts with the same
//! header before a `====` rule:
//!
//! ```text
//! Title: Full Text of SB0575
//! Official Title:
//! Source: versions - Introduced
//! Media Type: text/html
//! ================================================================================
//! <body text>
//! ```
//!
//! `Source` is the field that matters: it carries the same version note `metadata.json` uses,
//! whatever the jurisdiction named the file, so one reader classifies versions everywhere.

use std::path::Path;

/// One `*_extracted.txt` file, split into its header fields and its body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractedText {
    pub title: String,
    pub official_title: String,
    /// The part after `Source: versions - `.
    pub source_note: String,
    pub media_type: String,
    /// Extraction found redline (strikethrough/underline) formatting in the source PDF
    /// (seen on Wyoming's Enrolled HB0002). Plain text can't show it, so such a version is a
    /// weaker source for "what does this amendment change".
    pub visual_markup: bool,
    pub body: String,
}

const RULE: &str = "====";

/// What ilga.gov serves instead of a bill too long for its page ("The full text of the file you
/// requested is too large for display in this window. You may either view the PDF version
/// linked above..."); its extraction is this one sentence. 440 of Illinois's 17,489 texts in
/// the 104th General Assembly, the longest bills (budgets among them), Dec 2026.
const TOO_LARGE_PLACEHOLDER: &str = "full text of the file you requested is too large for display";

impl ExtractedText {
    /// The body is a site's "too large to show" notice, not the bill: it says nothing about
    /// what the bill does, so it is not the bill's text. Only a short body counts, so a bill
    /// that quotes the sentence is still text.
    pub fn is_placeholder(&self) -> bool {
        self.body.len() < 1000 && self.body.contains(TOO_LARGE_PLACEHOLDER)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    None,
    Title,
    OfficialTitle,
    Source,
    MediaType,
    /// Only its continuation lines are tracked; the value itself isn't kept in full.
    VisualMarkup,
}

/// Reads and parses one file. Invalid UTF-8 is replaced with U+FFFD (extracted files are UTF-8,
/// so in practice nothing is replaced).
pub fn read(path: &Path) -> std::io::Result<ExtractedText> {
    let raw = std::fs::read(path)?;
    Ok(parse(&String::from_utf8_lossy(&raw)))
}

/// Splits the header from the body. A file with no recognizable header (an older or unknown
/// shape) comes back with empty header fields and the whole file as the body, never an error:
/// a bill with unparsed metadata is still worth indexing, a bill silently dropped is not.
///
/// A header value can wrap onto following lines (Congress's HJRES100 has an Official Title
/// long enough to wrap before `Source:`). So an unrecognized non-blank line continues whichever
/// field is open, instead of ending the header and losing `Source` into the body.
pub fn parse(raw: &str) -> ExtractedText {
    let mut title = String::new();
    let mut official_title = String::new();
    let mut source = String::new();
    let mut media_type = String::new();
    let mut visual_markup = false;
    let mut body = String::new();

    let mut current = Field::None;
    let mut saw_rule = false;
    let mut saw_any_field = false;
    let mut in_header = true;

    let append = |current: Field,
                  s: &str,
                  title: &mut String,
                  official_title: &mut String,
                  source: &mut String,
                  media_type: &mut String| {
        let target = match current {
            Field::Title => title,
            Field::OfficialTitle => official_title,
            Field::Source => source,
            Field::MediaType => media_type,
            Field::None | Field::VisualMarkup => return,
        };
        if !target.is_empty() && !s.is_empty() {
            target.push(' ');
        }
        target.push_str(s);
    };

    for line in scan_lines(raw) {
        if in_header {
            if let Some(rest) = line.strip_prefix("Title: ") {
                (current, saw_any_field) = (Field::Title, true);
                append(current, rest.trim(), &mut title, &mut official_title, &mut source, &mut media_type);
                continue;
            } else if line == "Title:" {
                (current, saw_any_field) = (Field::Title, true);
                continue;
            } else if let Some(rest) = line.strip_prefix("Official Title: ") {
                (current, saw_any_field) = (Field::OfficialTitle, true);
                append(current, rest.trim(), &mut title, &mut official_title, &mut source, &mut media_type);
                continue;
            } else if line == "Official Title:" {
                (current, saw_any_field) = (Field::OfficialTitle, true);
                continue;
            } else if let Some(rest) = line.strip_prefix("Source: versions - ") {
                (current, saw_any_field) = (Field::Source, true);
                append(current, rest.trim(), &mut title, &mut official_title, &mut source, &mut media_type);
                continue;
            } else if let Some(rest) = line.strip_prefix("Media Type: ") {
                (current, saw_any_field) = (Field::MediaType, true);
                append(current, rest.trim(), &mut title, &mut official_title, &mut source, &mut media_type);
                continue;
            } else if let Some(rest) = line.strip_prefix("Visual Markup Detected: ") {
                (current, saw_any_field) = (Field::VisualMarkup, true);
                visual_markup = rest.trim().starts_with("true");
                continue;
            } else if line.starts_with(RULE) {
                saw_rule = true;
                in_header = false;
                current = Field::None;
                continue;
            } else if line.is_empty() {
                continue; // blank lines between (or before) header fields
            } else if saw_any_field {
                append(current, line.trim(), &mut title, &mut official_title, &mut source, &mut media_type);
                continue;
            } else {
                in_header = false; // no field has started: this was never a header
            }
        }
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(line);
    }

    if !saw_rule {
        // No header at all: the body is the whole file, exactly as read.
        return ExtractedText { body: raw.to_string(), ..Default::default() };
    }
    ExtractedText {
        title,
        official_title,
        source_note: source,
        media_type,
        visual_markup,
        body: body.trim_start_matches('\n').to_string(),
    }
}

/// Lines: split on `\n`, one trailing `\r` dropped from
/// each, and no empty last line after a final `\n`. (Rust's `str::lines` differs on a last line
/// ending in a lone `\r`, so it isn't used.)
fn scan_lines(raw: &str) -> impl Iterator<Item = &str> {
    let raw = raw.strip_suffix('\n').unwrap_or(raw);
    let empty = raw.is_empty();
    raw.split('\n')
        .filter(move |_| !empty)
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_header_and_body() {
        let et = parse(
            "Title: Full Text of SB0575\nOfficial Title:\nSource: versions - Introduced\nMedia Type: text/html\n====\n\nBody line one\nBody line two\n",
        );
        assert_eq!(et.title, "Full Text of SB0575");
        assert_eq!(et.official_title, "");
        assert_eq!(et.source_note, "Introduced");
        assert_eq!(et.media_type, "text/html");
        assert!(!et.visual_markup);
        assert_eq!(et.body, "Body line one\nBody line two");
    }

    #[test]
    fn wrapped_header_value_does_not_end_the_header() {
        // Congress's HJRES100 shape: the Official Title wraps before Source appears.
        let et = parse(
            "Title: HJRES100\nOfficial Title: Proposing an amendment to the Constitution\nof the United States relative to something long.\nSource: versions - Introduced in House\nMedia Type: text/xml\n====\nbody",
        );
        assert_eq!(
            et.official_title,
            "Proposing an amendment to the Constitution of the United States relative to something long."
        );
        assert_eq!(et.source_note, "Introduced in House");
        assert_eq!(et.body, "body");
    }

    #[test]
    fn no_header_keeps_the_whole_file() {
        let raw = "Just some text\nwith no header\n";
        assert_eq!(parse(raw), ExtractedText { body: raw.to_string(), ..Default::default() });
    }

    #[test]
    fn crlf_lines_lose_their_cr() {
        let et = parse("Title: X\r\nMedia Type: text/html\r\n====\r\nline\r\nnext\r\n");
        assert_eq!(et.title, "X");
        assert_eq!(et.body, "line\nnext");
    }

    #[test]
    fn visual_markup_flag() {
        let et = parse("Title: X\nVisual Markup Detected: true (strikethrough)\n====\nb");
        assert!(et.visual_markup);
    }
}
