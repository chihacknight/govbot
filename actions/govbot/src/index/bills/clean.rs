//! Cleans a bill's extracted body: strips PDF line numbers and repeated page headers/footers,
//! then rejoins hard-wrapped lines into paragraphs.
//!
//! Checked byte for byte against golden files of real Wyoming text (`tests/bill_text_clean.rs`).
//!
//! Detection is generic (it reads the text, not the state or media type). Verified on Wyoming
//! (PDF: every line numbered, numbering restarts each page), Illinois (HTML: one long line with
//! the page layout melted into it, see [`super::page_codes`]) and Congress (XML, flowing text).

use std::collections::{BTreeMap, HashMap};

/// What [`clean`] removed, so cleaning can be audited instead of trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleaningReport {
    /// The document uses per-line numbering (each printed line prefixed with its number,
    /// restarting each page), judged from the share of lines that look numbered.
    pub numbered_lines: bool,
    /// Line-number prefixes stripped, counting bare markers (a lone "14": the printed line
    /// was blank).
    pub line_number_markers_removed: usize,
    /// Each distinct line removed as page furniture (a running header or footer) and how
    /// often it occurred.
    pub furniture_lines: BTreeMap<String, usize>,
    /// Page codes removed from text laid out as one long line ([`super::page_codes`]), with
    /// their page markers; their line numbers count in `line_number_markers_removed`.
    pub page_codes_removed: usize,
}

/// Share of non-blank lines that must look numbered to call the document numbered.
const NUMBERED_LINE_THRESHOLD: f64 = 0.6;
/// A line repeated this many times is furniture; a real sentence doesn't repeat verbatim 3+ times.
const FURNITURE_MIN_OCCURRENCE: usize = 3;
/// Characters; a repeated line longer than this is content, not furniture.
const FURNITURE_MAX_LINE_LENGTH: usize = 100;
/// Digit share a line needs before its digit-blind template counts as furniture. Illinois's
/// footer "HB0002- 2 -LRB104 03384 SPS 13406 b" is 0.62; "Section 1 of this Act" is 0.06.
const TEMPLATE_FURNITURE_MIN_DIGIT_DENSITY: f64 = 0.3;

/// Cleans one body. See the module docs; the step-by-step reasons are on each helper.
pub fn clean(body: &str) -> (String, CleaningReport) {
    let mut report = CleaningReport::default();
    let unmelted = super::page_codes::strip(body).map(|(text, removed)| {
        report.page_codes_removed = removed.page_codes;
        report.line_number_markers_removed = removed.line_numbers;
        text
    });
    let body = unmelted.as_deref().unwrap_or(body);
    let raw_lines: Vec<&str> = body.split('\n').collect();

    report.numbered_lines = detect_numbered(&raw_lines);

    let mut tagged = Vec::with_capacity(raw_lines.len());
    for l in &raw_lines {
        let trimmed = l.trim_end_matches([' ', '\t', '\r']);
        let t = trimmed.trim();
        if t.is_empty() {
            tagged.push(Tagged { text: "", blank: Blank::Literal });
        } else if is_bare_digits(t) {
            // A page number or blank-line marker on its own: always furniture, numbered
            // document or not. Wyoming's Enrolled HB0002 numbers only its page footers ("1",
            // "2", ...), different on every page, so neither the numbering test nor the
            // repetition test would catch them, and each glued onto the sentence at the
            // bottom of its page.
            report.line_number_markers_removed += 1;
            tagged.push(Tagged { text: "", blank: Blank::Number });
        } else if report.numbered_lines {
            // Strip a leading "N " only in a numbered document: in flowing text a leading
            // number ("5 ILCS 470/1 Amends...") is real content.
            match line_number_prefix(t) {
                Some(rest) => {
                    report.line_number_markers_removed += 1;
                    tagged.push(Tagged { text: rest, blank: Blank::No });
                }
                None => tagged.push(Tagged { text: trimmed, blank: Blank::No }),
            }
        } else {
            tagged.push(Tagged { text: trimmed, blank: Blank::No });
        }
    }

    // Text whose page codes came out has no page furniture left, and its repeated short lines are
    // real: three amended sections' headings "(230 ILCS 40/5)", "(230 ILCS 40/20)"... share one
    // digit-blind template and would all be removed.
    let text = remove_furniture_and_join(&tagged, unmelted.is_none(), &mut report.furniture_lines);
    (text, report)
}

/// Two things that both look empty after line numbers are stripped, but mean opposite things
/// for paragraph joining (see [`remove_furniture_and_join`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blank {
    No,
    /// Empty in the extracted text: usually the gap between one page's footer and the next
    /// page's header. An artifact of extraction.
    Literal,
    /// A bare line-number marker: the printed page itself had a blank line here, a choice
    /// the drafter made (space before a heading). Real structure.
    Number,
}

struct Tagged<'a> {
    text: &'a str,
    blank: Blank,
}

/// The line is 1 to 3 ASCII digits and nothing else. Three, not four, so a year like "2026"
/// never reads as a line number.
fn is_bare_digits(s: &str) -> bool {
    (1..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// `^(\d{1,3})(?:\s+(.*))?$` on a trimmed line, ASCII only: 1 to 3 ASCII digits, then either the
/// end or ASCII whitespace and the rest. Returns the rest ("" for a bare number), or `None` when
/// the line doesn't match. Hand-written because Rust's `\d` and `\s` are Unicode.
fn line_number_prefix(s: &str) -> Option<&str> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let rest = &s[digits..];
    if rest.is_empty() {
        return Some("");
    }
    let after = rest.trim_start_matches(is_re2_space);
    (after.len() < rest.len()).then_some(after)
}

/// RE2's `\s`: `[\t\n\f\r ]` (no vertical tab).
fn is_re2_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' ')
}

/// The document is numbered when at least [`NUMBERED_LINE_THRESHOLD`] of its non-blank lines
/// look numbered. A share across the whole document, not a per-line guess, because one list
/// item like "1. Findings" is ordinary bill text.
fn detect_numbered(lines: &[&str]) -> bool {
    let (mut non_blank, mut matching) = (0usize, 0usize);
    for l in lines {
        let t = l.trim();
        if t.is_empty() {
            continue;
        }
        non_blank += 1;
        if line_number_prefix(t).is_some() {
            matching += 1;
        }
    }
    non_blank > 0 && matching as f64 / non_blank as f64 >= NUMBERED_LINE_THRESHOLD
}

/// Replaces every run of ASCII digits with one `#`, so lines that differ only in a page
/// number compare equal.
fn normalize_digits(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_digits = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('#');
            }
            in_digits = true;
        } else {
            out.push(c);
            in_digits = false;
        }
    }
    out
}

/// Share of the non-space characters (spaces and tabs skipped) that are ASCII digits.
fn digit_density(s: &str) -> f64 {
    let (mut digits, mut total) = (0usize, 0usize);
    for c in s.chars() {
        if c == ' ' || c == '\t' {
            continue;
        }
        total += 1;
        if c.is_ascii_digit() {
            digits += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        digits as f64 / total as f64
    }
}

/// Removes repeated page furniture and rejoins the remaining lines into paragraphs, in one
/// pass. It has to be one pass because of what real Wyoming output looks like.
///
/// A sentence that spans a page break has the footer, a literal blank and the next header in
/// its middle:
///
/// ```text
/// ...political subdivision
/// 3 HB0002
/// <literal blank: the page-to-text gap>
/// 2026 STATE OF WYOMING 26LSO-0191
/// 1 of the state, including a planning commission...
/// ```
///
/// Removing only the footer and header leaves the blank, and "blank line = new paragraph"
/// splits the sentence. So a literal blank right after removed furniture is absorbed.
///
/// But a bare line-number marker after the header means the new page itself started with a
/// blank line (before a heading), which is real structure; absorbing it welded two headings
/// into one paragraph. So only a literal blank is ever absorbed; a number blank always ends
/// the paragraph.
///
/// Exact repetition also misses footers whose page number sits mid-line (Illinois's
/// "HB0002- 2 -LRB104 03384 SPS 13406 b"), so a line also counts as furniture when its
/// digit-blind template repeats, but only for digit-dense lines, so "Section 1 of this Act",
/// "Section 2 of this Act" ... survive.
fn remove_furniture_and_join(tagged: &[Tagged], furniture: bool, removed: &mut BTreeMap<String, usize>) -> String {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut template_counts: HashMap<String, usize> = HashMap::new();
    for tl in tagged {
        if tl.blank != Blank::No || tl.text.chars().count() > FURNITURE_MAX_LINE_LENGTH {
            continue;
        }
        *counts.entry(tl.text).or_default() += 1;
        if digit_density(tl.text) >= TEMPLATE_FURNITURE_MIN_DIGIT_DENSITY {
            *template_counts.entry(normalize_digits(tl.text)).or_default() += 1;
        }
    }
    let is_furniture = |text: &str| {
        if !furniture {
            return false;
        }
        if counts.get(text).copied().unwrap_or(0) >= FURNITURE_MIN_OCCURRENCE {
            return true;
        }
        digit_density(text) >= TEMPLATE_FURNITURE_MIN_DIGIT_DENSITY
            && template_counts.get(&normalize_digits(text)).copied().unwrap_or(0) >= FURNITURE_MIN_OCCURRENCE
    };

    let mut paragraphs: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let flush = |current: &mut Vec<&str>, paragraphs: &mut Vec<String>| {
        if !current.is_empty() {
            paragraphs.push(current.join(" "));
            current.clear();
        }
    };

    let mut just_removed_furniture = false;
    for tl in tagged {
        match tl.blank {
            Blank::No if is_furniture(tl.text) => {
                *removed.entry(tl.text.to_string()).or_default() += 1;
                just_removed_furniture = true;
            }
            Blank::Literal => {
                if !just_removed_furniture {
                    flush(&mut current, &mut paragraphs);
                }
                // else: a page-transition gap, not a paragraph break
            }
            Blank::Number => {
                flush(&mut current, &mut paragraphs);
                just_removed_furniture = false;
            }
            Blank::No => {
                current.push(tl.text);
                just_removed_furniture = false;
            }
        }
    }
    flush(&mut current, &mut paragraphs);
    paragraphs.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_numbered_documents() {
        let numbered = [
            "1 AN ACT relating to city, county, state and local powers;",
            "2 requiring local government entities to comply with",
            "3 deadlines for reviewing specified residential building",
            "4 permits;",
        ];
        assert!(detect_numbered(&numbered));

        let flowing = [
            "Full Text of SB0575 Illinois General Assembly ILGA.GOV SB0575 - 104th General Assembly",
            "104TH GENERAL ASSEMBLY State of Illinois 2025 and 2026",
            "SYNOPSIS AS INTRODUCED: 5 ILCS 470/1 Amends the Official United States Flag Act.",
        ];
        assert!(!detect_numbered(&flowing));

        // One list item starting with a digit is ordinary text.
        let mostly_flowing = [
            "This bill makes the following findings:",
            "1. The current process is too slow.",
            "The legislature intends to correct this by amending the relevant statute",
            "to require faster review, effective immediately upon passage of this act.",
            "Further provisions follow in subsequent sections of this act as enacted.",
        ];
        assert!(!detect_numbered(&mostly_flowing));
    }

    #[test]
    fn year_is_not_a_line_number() {
        assert_eq!(line_number_prefix("2026 STATE OF WYOMING 26LSO-0191"), None);
        assert_eq!(line_number_prefix("14 CHAPTER 13"), Some("CHAPTER 13"));
        assert_eq!(line_number_prefix("14"), Some(""));
        assert_eq!(line_number_prefix("14CHAPTER"), None);
        // A non-ASCII space after the number is not RE2's \s.
        assert_eq!(line_number_prefix("14\u{a0}CHAPTER"), None);
    }

    #[test]
    fn page_boundary_does_not_split_a_sentence() {
        let body = [
            r#"22 (v) "Local government entity" means a governing"#,
            "23 body of a city, town, county or other political subdivision",
            "3 HB0002",
            "",
            "2026 STATE OF WYOMING 26LSO-0191",
            "1 of the state, including a planning commission or a planning",
            "2 and zoning commission;",
            // The furniture repeats elsewhere, as in a real multi-page bill.
            "4 HB0002",
            "",
            "2026 STATE OF WYOMING 26LSO-0191",
            "1 filler line one",
            "5 HB0002",
            "",
            "2026 STATE OF WYOMING 26LSO-0191",
            "1 filler line two",
        ]
        .join("\n");
        let (cleaned, report) = clean(&body);
        assert!(report.numbered_lines);
        assert!(cleaned.contains(r#""Local government entity" means a governing body of a city, town, county or other political subdivision of the state, including a planning commission or a planning and zoning commission;"#), "{cleaned}");
        assert!(!cleaned.contains("HB0002"));
        assert!(!cleaned.contains("STATE OF WYOMING"));
    }

    #[test]
    fn bare_footer_digit_on_an_unnumbered_document() {
        let body = [
            "AN ACT relating to city, county, state and local powers;",
            "requiring local government entities to comply with",
            "deadlines for reviewing specified residential building",
            "permits.",
            "1",
            "Be It Enacted by the Legislature of the State of Wyoming:",
        ]
        .join("\n");
        let (cleaned, report) = clean(&body);
        assert!(!report.numbered_lines);
        assert!(!cleaned.contains("permits. 1"), "{cleaned}");
        assert!(!cleaned.trim().ends_with('1'));
        assert!(cleaned.contains("permits."));
    }

    #[test]
    fn template_furniture_with_varying_page_number() {
        let body = [
            "Section 3-5 of this Act.",
            "Page 2 - 03384 13406",
            "Before any such change may take effect,",
            "the county board shall hold a hearing on the matter.",
            "Page 4 - 03384 13406",
            "After the hearing concludes, the board shall issue findings.",
            "Page 6 - 03384 13406",
        ]
        .join("\n");
        let (cleaned, report) = clean(&body);
        assert!(!cleaned.contains("03384"), "{cleaned}");
        assert!(!report.furniture_lines.is_empty());
        assert!(cleaned.contains("Section 3-5 of this Act."));
    }

    /// Illinois's page footers on lines of their own go too, with their page codes.
    #[test]
    fn illinois_page_footers_on_their_own_lines() {
        let body = [
            "Section 3-5 of this Act.",
            "HB0002- 2 -LRB104 03384 SPS 13406 b",
            "Before any such change may take effect,",
            "HB0002- 4 -LRB104 03384 SPS 13406 b",
        ]
        .join("\n");
        let (cleaned, report) = clean(&body);
        assert!(!cleaned.contains("LRB104") && !cleaned.contains("HB0002"), "{cleaned}");
        assert_eq!(report.page_codes_removed, 2);
        assert!(cleaned.contains("Section 3-5 of this Act."));
    }

    #[test]
    fn statute_headings_in_unmelted_text_are_not_furniture() {
        let body = "LRB104 00001 ABC 00001 b1    (230 ILCS 40/5)2    Sec. 5. Definitions. Text of five here and more words 3here.4    (230 ILCS 40/20)5    Sec. 20. Direct dispensing. Text of twenty and 6more.7    (230 ILCS 40/25)8    Sec. 25. Restriction. Text of twenty five and 9more words.";
        let (text, report) = clean(body);
        assert!(report.furniture_lines.is_empty(), "{:?}", report.furniture_lines);
        for h in ["(230 ILCS 40/5)", "(230 ILCS 40/20)", "(230 ILCS 40/25)"] {
            assert!(text.contains(h), "{h} missing: {text}");
        }
    }

    #[test]
    fn template_furniture_does_not_swallow_numbered_clauses() {
        let body = [
            "Section 1 of this Act shall take effect immediately upon passage into law today.",
            "",
            "Section 2 of this Act shall take effect immediately upon passage into law today.",
            "",
            "Section 3 of this Act shall take effect immediately upon passage into law today.",
        ]
        .join("\n");
        let (cleaned, report) = clean(&body);
        assert!(report.furniture_lines.is_empty(), "{:?}", report.furniture_lines);
        for want in ["Section 1 of this Act", "Section 2 of this Act", "Section 3 of this Act"] {
            assert!(cleaned.contains(want), "{cleaned}");
        }
    }

    #[test]
    fn flowing_text_passes_through_unchanged() {
        let body = "Full Text of SB0575 Illinois General Assembly ILGA.GOV SB0575 - 104th General Assembly \
            104TH GENERAL ASSEMBLY State of Illinois 2025 and 2026SB0575 Introduced 1/24/2025, by Sen. Don Harmon \
            SYNOPSIS AS INTRODUCED: 5 ILCS 470/1    Amends the Official United States Flag Act.";
        let (cleaned, report) = clean(body);
        assert!(!report.numbered_lines);
        assert!(report.furniture_lines.is_empty());
        assert_eq!(cleaned, body);
    }

    #[test]
    fn normalize_and_density() {
        assert_eq!(normalize_digits("HB0002- 2 -LRB104"), "HB#- # -LRB#");
        assert_eq!(digit_density(""), 0.0);
        assert_eq!(digit_density("a1 b2"), 0.5);
    }
}
