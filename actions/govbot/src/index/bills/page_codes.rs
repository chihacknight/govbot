//! Text that arrives as one long line with its print layout melted into it, as Illinois's
//! does (HTML from ilga.gov): each page ends with a marker ending in a drafting code,
//! `SB3270- 2 -LRB104 18649 LNS 32092 b`, and each printed line's number is stuck to the line
//! before or after it:
//!
//! ```text
//! ...Board-authorized digital wallet.14    "Distributor" means ... a player for wagering
//! purposes or awarded to a 11player as winnings ... in the conduct of   SB3270- 2 -LRB104
//! 18649 LNS 32092 b1gaming on a video gaming terminal.
//! ```
//!
//! Left in, every printed line makes a word that isn't one ("11player"), which a search for
//! "player" never matches. Line numbers restart at 1 right after each code, so they are read
//! as a count: 1, 2, 3... in order, each where a printed line (about 65 characters) would
//! end. A number only counts when it is the one expected and shaped like a line number (stuck
//! to the next word, or followed by an indent, never by one space or punctuation such as a
//! period, a comma or a hyphen).
//! When none is, it may be stuck to digits of the text ("within 245 days" is line 2 then "45
//! days", "HOUSE BILL 27712" is "2771" then line 2); such a number is taken only when no
//! clean line number comes first, and never after a letter, a period, a comma or a hyphen
//! ("P.A. 102-244", "Sec. 8.49", "2,500").
//!
//! A line number followed by an indent starts a paragraph, so the paragraphs come back too.
//!
//! Measured on all 17,489 texts of Illinois's 104th General Assembly (Dec 2026): 3.57 million
//! line numbers removed, number-glued words down from 1.33 million to 12 thousand (most of
//! the rest real: "1st", "10th"). Budget bills carry `OMB104` codes instead of `LRB104`.

use std::sync::LazyLock;

use regex::Regex;

/// The page code, with the page marker before it when there is one: `SB3270- 2 -` (a bill id,
/// maybe an amendment suffix like `ham003`, maybe "Engrossed"/"Enrolled", then the page number
/// between hyphens) and `LRB104 18649 LNS 32092 b`.
static PAGE_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:[ \x{a0}]*[A-Z]{1,4}[0-9]{1,5}(?:[a-z]{2,4}[0-9]{1,4})?[ \x{a0}]*(?:Engrossed|Enrolled)?",
        r"[ \x{a0}]*-[ \x{a0}]*[0-9]{1,3}[ \x{a0}]*-[ \x{a0}]*)?",
        r"[A-Z]{3}[0-9]{3} [0-9]{5} [A-Z]{2,4} [0-9]{5} [a-z](?:[ \x{a0}]?\([A-Za-z0-9_]+\))?",
    ))
    .unwrap()
});

/// The web page's own title, before the bill: `Full Text of SB3270 Illinois General Assembly
/// ILGA.GOV SB3270 - 104th General Assembly`. It opened every bill's first passage, so its
/// words ranked every bill alike. What follows it ("104TH GENERAL ASSEMBLY State of Illinois
/// ... Introduced 2/3/2026, by Sen. ...") is the bill's own cover, and is kept.
static PAGE_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \x{a0}]*Full Text of (\S+) [^\n]{0,80}?ILGA\.GOV \S+ - [0-9]+(?:st|nd|rd|th) General Assembly[ \x{a0}]*")
        .unwrap()
});

/// How far ahead the next line number is looked for, in characters: a printed line is about
/// 65, so this allows one long line and a little.
const WINDOW: usize = 150;
/// A number stuck to digits is taken only this far past the last line number: a printed line
/// is never this short except as a paragraph's last, where a clean number usually follows.
const GLUED_MIN: usize = 20;
/// Where a full printed line ends, for picking between numbers stuck to digits.
const LINE_LENGTH: usize = 65;
/// Line numbers looked for at once when checking that the numbering hasn't been passed.
const MAX_LINE: usize = 30;
/// Missing numbers in a row before the rest of a page is left as it is.
const MAX_MISSES: usize = 3;

/// What [`strip`] removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub page_codes: usize,
    pub line_numbers: usize,
}

/// The text without its page codes, markers and line numbers, paragraphs separated by a blank
/// line; `None` when it has no page code (it isn't laid out this way).
pub fn strip(body: &str) -> Option<(String, Removed)> {
    let codes: Vec<_> = PAGE_CODE.find_iter(body).collect();
    if codes.is_empty() {
        return None;
    }
    let mut removed = Removed { page_codes: codes.len(), line_numbers: 0 };
    let mut out = String::with_capacity(body.len());
    let head = &body[..codes[0].start()];
    out.push_str(PAGE_TITLE.find(head).map_or(head, |title| &head[title.end()..]));
    for (i, code) in codes.iter().enumerate() {
        let end = codes.get(i + 1).map_or(body.len(), |next| next.start());
        let page: Vec<char> = body[code.end()..end].chars().collect();
        out.push(' ');
        removed.line_numbers += strip_page(&page, &mut out);
    }
    Some((tidy(&out), removed))
}

fn is_space(c: char) -> bool {
    c == ' ' || c == '\u{a0}'
}

/// Two spaces (ordinary or non-breaking) at `at`: an indent, which in this layout opens a
/// paragraph.
fn indent_at(page: &[char], at: usize) -> bool {
    at + 1 < page.len() && is_space(page[at]) && is_space(page[at + 1])
}

/// One page's text after its code: line numbers 1, 2, 3... removed, each replaced by a space,
/// or a paragraph break where the line opens with an indent. Returns how many were removed. A
/// page that doesn't open with 1 (the cover page's "A BILL FOR SB3270") is copied as it is.
fn strip_page(page: &[char], out: &mut String) -> usize {
    let mut pos = page.iter().take_while(|c| is_space(**c)).count();
    if page.get(pos) != Some(&'1') {
        out.extend(page);
        return 0;
    }
    // Line 1 opens the page, even when stuck to digits ("12022 with added ...").
    pos += 1;
    out.push_str(separator(page, pos));
    let (mut n, mut found, mut misses) = (2, 1, 0);
    while misses < MAX_MISSES && pos < page.len() {
        // Only the number expected right after the last one found may be stuck to digits: once
        // one is missing, `n` is a guess, and a guess stuck to digits would cut a real number
        // ("due within 60 days" read as line 6 and "0 days").
        let hit = match find(page, pos, n, misses == 0) {
            Some(hit) => Some(hit),
            // A missing number (a line with no number left in the text): look for the next one,
            // but only a clean one, so a guess never builds on a guess.
            None => find(page, pos, n + 1, false).inspect(|_| n += 1),
        };
        let Some((start, end)) = hit else {
            misses += 1;
            n += 1;
            continue;
        };
        out.extend(&page[pos..start]);
        out.push_str(separator(page, end));
        pos = end;
        n += 1;
        found += 1;
        misses = 0;
    }
    out.extend(&page[pos..]);
    found
}

fn separator(page: &[char], at: usize) -> &'static str {
    if indent_at(page, at) {
        "\n\n"
    } else {
        " "
    }
}

/// Where line number `n` is, looking from `pos`: a clean match first, else (when `glued`) one
/// stuck to digits of the text.
fn find(page: &[char], pos: usize, n: usize, glued: bool) -> Option<(usize, usize)> {
    if let Some(hit) = placed(page, pos, n) {
        return Some(hit);
    }
    if !glued {
        return None;
    }
    // Never past a clean line number of any value: the numbering would have been passed.
    let limit = (1..=MAX_LINE).filter_map(|m| exact(page, pos, m)).map(|(start, _)| start).min();
    stuck(page, pos, n)
        .filter(|&(_, end)| limit.is_none_or(|l| end <= l))
        .min_by_key(|&(start, end)| (!indent_at(page, end), (start - pos).abs_diff(LINE_LENGTH)))
}

/// The clean `n` that sits where a printed line starts: before the next clean `n + 1`, after
/// an indent if one is, else nearest a full line on. The first one may be a number in the
/// text: "Section 2(a) of this Act applies 2to every licensee".
fn placed(page: &[char], pos: usize, n: usize) -> Option<(usize, usize)> {
    let next = exact(page, pos, n + 1).map(|(start, _)| start);
    clean_runs(page, pos, n)
        .filter(|&(start, _)| next.is_none_or(|l| start < l))
        .min_by_key(|&(start, end)| (!indent_at(page, end), (start - pos).abs_diff(LINE_LENGTH)))
}

/// The digit runs starting within `WINDOW` characters of `pos`, with their full extent.
fn runs(page: &[char], pos: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let last = (pos + WINDOW).min(page.len());
    (pos..last).filter_map(move |a| {
        let starts = page[a].is_ascii_digit() && (a == 0 || !page[a - 1].is_ascii_digit());
        starts.then(|| (a, a + page[a..].iter().take_while(|c| c.is_ascii_digit()).count()))
    })
}

fn digits_equal(page: &[char], start: usize, end: usize, n: &str) -> bool {
    end - start == n.len() && page[start..end].iter().copied().eq(n.chars())
}

/// `n` on its own, after `pos`, followed by text the way a printed line starts.
fn exact(page: &[char], pos: usize, n: usize) -> Option<(usize, usize)> {
    clean_runs(page, pos, n).next()
}

/// Every `n` on its own after `pos` that a printed line could start with, in order.
fn clean_runs(page: &[char], pos: usize, n: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let n = n.to_string();
    runs(page, pos).filter(move |&(start, end)| start > pos && digits_equal(page, start, end, &n) && line_starts(page, end))
}

/// What follows a line number: a word stuck to it, or an indent; never one space (a real
/// number: "25 cents"), never punctuation that ends or continues a number ("Section 5.",
/// "2-year", "1/2"), and never an ordinal's ending ("the 15th day"; "15the"
/// is line 15 then "the").
fn line_starts(page: &[char], at: usize) -> bool {
    match page.get(at) {
        None => false,
        Some(&c) if is_space(c) => indent_at(page, at),
        Some('.' | ',' | ';' | ':' | '%' | ')' | '-' | '/') => false,
        Some(_) => !ordinal_at(page, at),
    }
}

/// "st", "nd", "rd" or "th" at `at`, not followed by a letter.
fn ordinal_at(page: &[char], at: usize) -> bool {
    let two: String = page[at..].iter().take(2).collect();
    matches!(two.as_str(), "st" | "nd" | "rd" | "th") && !page.get(at + 2).is_some_and(|c| c.is_alphabetic())
}

/// `n` at either end of a longer digit run, at least [`GLUED_MIN`] characters on, and not
/// continuing a word or a number ("HB4200", "8.49", "2,500", "102-244") or after a dollar
/// sign: a printed line never starts inside "$250,000".
fn stuck(page: &[char], pos: usize, n: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let n = n.to_string();
    let len = n.len();
    runs(page, pos)
        .filter(move |&(start, end)| start >= pos + GLUED_MIN && end - start > len)
        .filter(move |&(start, _)| !page[start - 1].is_alphabetic() && !matches!(page[start - 1], '.' | ',' | '-' | '$'))
        .flat_map(move |(start, end)| {
            let prefix = digits_equal(page, start, start + len, &n).then_some((start, start + len));
            // At the end of a run only when the next printed line clearly follows.
            let opens_line = page.get(end).is_some_and(|c| c.is_uppercase()) || indent_at(page, end);
            let suffix = (opens_line && digits_equal(page, end - len, end, &n)).then_some((end - len, end));
            prefix.into_iter().chain(suffix)
        })
}

/// Runs of spaces become one space; paragraph breaks keep no space around them.
fn tidy(text: &str) -> String {
    text.split("\n\n")
        .map(|p| p.split(is_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NB: &str = "\u{a0}\u{a0}\u{a0}\u{a0}";

    fn cleaned(body: &str) -> String {
        strip(body).unwrap().0
    }

    #[test]
    fn the_web_page_title_goes_and_the_bills_cover_stays() {
        let body = "Full Text of SB3270 Illinois General Assembly ILGA.GOV SB3270 - 104th General Assembly 104TH GENERAL ASSEMBLY State of Illinois SB3270 Introduced 2/3/2026, by Sen. Bill Cunningham  SB3270- 2 -LRB104 18649 LNS 32092 b1gaming on a terminal.";
        let (text, _) = strip(body).unwrap();
        assert!(text.starts_with("104TH GENERAL ASSEMBLY State of Illinois SB3270 Introduced"), "{text}");
        // Only at the start: a bill that quotes the phrase keeps it.
        let quoted = "The page reads Full Text of SB1 Illinois General Assembly ILGA.GOV SB1 - 104th General Assembly. SB3270- 2 -LRB104 18649 LNS 32092 b1x";
        assert!(strip(quoted).unwrap().0.contains("Full Text of SB1"));
    }

    #[test]
    fn text_without_page_codes_is_left_alone() {
        assert_eq!(strip("Section 5. A 25 cent fee.\n14 more"), None);
    }

    #[test]
    fn removes_codes_markers_and_line_numbers_and_keeps_paragraphs() {
        let body = format!(
            "A BILL FOR SB3270LRB104 18649 LNS 32092 b1{NB}AN ACT concerning gaming. 2{NB}Be it enacted by the People, 3represented in the General Assembly: 4{NB}Section 5. The Act is amended by changing 5Sections 5 and 20 as follows: 6{NB}\"Credit\" means one, 5, 10, or 25 cents won or 7purchased by a player for{NB}SB3270- 2 -LRB104 18649 LNS 32092 b1wagering."
        );
        let (text, removed) = strip(&body).unwrap();
        assert_eq!(
            text,
            "A BILL FOR SB3270\n\nAN ACT concerning gaming.\n\nBe it enacted by the People, represented in the General Assembly:\n\nSection 5. The Act is amended by changing Sections 5 and 20 as follows:\n\n\"Credit\" means one, 5, 10, or 25 cents won or purchased by a player for wagering."
        );
        assert_eq!(removed, Removed { page_codes: 2, line_numbers: 8 });
    }

    #[test]
    fn a_number_stuck_to_digits_is_found_and_the_real_number_kept() {
        // Line 2 is "500,000 inhabitants": the "2" is the line number, as line 3 confirms.
        let body = format!(
            "LRB104 00001 ABC 00001 b1{NB}\"Board\" means, for a school district having less than 2500,000 inhabitants, the board of education of that 3district."
        );
        assert_eq!(
            cleaned(&body),
            "\"Board\" means, for a school district having less than 500,000 inhabitants, the board of education of that district."
        );
    }

    #[test]
    fn an_amount_or_a_number_after_a_missing_line_is_kept_whole() {
        // A printed line never starts after "$".
        let body = "LRB104 00001 ABC 00001 b1The Department shall pay to each county a grant equal to the sum of $250,000.";
        assert_eq!(cleaned(body), "The Department shall pay to each county a grant equal to the sum of $250,000.");
        // A 3-line page: after line 3 the numbers 4 and 5 are missing, so 6 is a guess, and a
        // guess never takes the "6" of "60".
        let body = "LRB104 00001 ABC 00001 b1The licensee must file the report with the Board within 2the first month of each quarter, and the payment is due 3each quarter, with interest paid within 60 days of the due date.";
        assert_eq!(
            cleaned(body),
            "The licensee must file the report with the Board within the first month of each quarter, and the payment is due each quarter, with interest paid within 60 days of the due date."
        );
    }

    #[test]
    fn a_subsection_or_an_ordinal_is_not_a_line_number() {
        let body = "LRB104 00001 ABC 00001 b1Notwithstanding any other provision of law, Section 2(a) of this Act applies 2to every licensee in the State.";
        assert_eq!(cleaned(body), "Notwithstanding any other provision of law, Section 2(a) of this Act applies to every licensee in the State.");
        let body = "LRB104 00001 ABC 00001 b1The report is due on the 2nd day of each month, and the Board shall 2then publish it.";
        assert_eq!(cleaned(body), "The report is due on the 2nd day of each month, and the Board shall then publish it.");
        // "2the" is still line 2 then "the".
        let body = "LRB104 00001 ABC 00001 b1The report is due on the first day of each month, and 2the Board shall publish it.";
        assert_eq!(cleaned(body), "The report is due on the first day of each month, and the Board shall publish it.");
    }

    #[test]
    fn never_takes_digits_after_a_hyphen_or_a_period() {
        // No line 2 here at all: "102-244" and "8.29" must survive.
        let body = "LRB104 00001 ABC 00001 b1(Source: P.A. 102-244, eff. 1-1-22.) See Section 8.29 of this Code for the rest of it.";
        assert_eq!(cleaned(body), "(Source: P.A. 102-244, eff. 1-1-22.) See Section 8.29 of this Code for the rest of it.");
    }

    #[test]
    fn a_stuck_number_never_comes_after_the_next_clean_line_number() {
        // "page 4, 3line 25": line 2 is missing, 3 is clean, so "25" is not line 2.
        let body = format!(
            "LRB104 00001 ABC 00001 b1{NB}Amend House Bill 5198 on page 4, 3line 25, by replacing \"2,500\" with \"3,000\"."
        );
        assert_eq!(cleaned(&body), "Amend House Bill 5198 on page 4, line 25, by replacing \"2,500\" with \"3,000\".");
    }

    #[test]
    fn a_number_followed_by_a_hyphen_is_text() {
        // Line 2 is "term that begins"; the 2 of "2-year" stays.
        let body = format!("LRB104 00001 ABC 00001 b1{NB}the member elected shall serve a 2-year 2term that begins in 2031.");
        assert_eq!(cleaned(&body), "the member elected shall serve a 2-year term that begins in 2031.");
    }

    #[test]
    fn a_page_that_does_not_open_with_line_one_is_copied() {
        let body = "Synopsis text.LRB104 18649 LNS 32092 b A BILL FOR SB3270 with 2 parts";
        assert_eq!(cleaned(body), "Synopsis text. A BILL FOR SB3270 with 2 parts");
    }
}
