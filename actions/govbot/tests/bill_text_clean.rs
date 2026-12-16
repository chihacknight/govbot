//! The bill-text cleaner on the real Wyoming HB0002 (2026), both versions, against golden files.
//! A difference is a change in what gets indexed: fix the code, or, when the change is on
//! purpose, rewrite the goldens with `UPDATE_GOLDENS=1 cargo test --test bill_text_clean` and
//! read their diff.

use std::path::{Path, PathBuf};

use govbot::index::bills::{clean, extracted_text};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bill_text").join(name)
}

/// Compares `cleaned` with the golden file `name`, or rewrites it under `UPDATE_GOLDENS`.
fn check_golden(name: &str, cleaned: &str) {
    let got = cleaned.trim_end_matches('\n');
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::write(fixture(name), format!("{got}\n")).unwrap();
        return;
    }
    let want = std::fs::read_to_string(fixture(name)).unwrap();
    assert!(got == want.trim_end_matches('\n'), "differs from {name}:\n{got}");
}

/// Introduced version: every line numbered, a header and a bill-id footer on each page.
#[test]
fn wy_hb0002_introduced() {
    let et = extracted_text::read(&fixture("wy_hb0002_extracted.txt")).unwrap();
    assert_eq!(et.source_note, "Introduced");
    assert_eq!(et.media_type, "application/pdf");

    let (cleaned, report) = clean(&et.body);
    assert!(report.numbered_lines);
    assert!(report.furniture_lines.get("2026 STATE OF WYOMING 26LSO-0191").copied().unwrap_or(0) > 0);
    check_golden("wy_hb0002_cleaned.golden.txt", &cleaned);
}

/// Enrolled version: only the page footers are numbered (bare digits), a multi-line
/// letterhead repeats, and extraction flagged redline formatting.
#[test]
fn wy_hb0002_enrolled() {
    let et = extracted_text::read(&fixture("wy_hb0002_enrolled_extracted.txt")).unwrap();
    assert!(et.visual_markup);

    let (cleaned, report) = clean(&et.body);
    assert!(!report.numbered_lines);
    assert!(report.furniture_lines.get("ORIGINAL HOUSE").copied().unwrap_or(0) > 0);
    assert!(!cleaned.contains("Code. 1"), "a bare footer digit leaked onto a sentence");
    check_golden("wy_hb0002_enrolled_cleaned.golden.txt", &cleaned);
}

/// Illinois (HTML): one long line with page codes, markers and line numbers melted into it.
#[test]
fn il_sb3270_introduced() {
    let et = extracted_text::read(&fixture("il_sb3270_extracted.txt")).unwrap();
    assert_eq!(et.media_type, "text/html");

    let (cleaned, report) = clean(&et.body);
    assert_eq!(report.page_codes_removed, 8);
    assert!(!cleaned.contains("LRB104"), "a page code is left");
    assert!(cleaned.contains("won or purchased by a player"), "a line number is stuck to a word");
    assert!(cleaned.contains("\n\nSec. 5. Definitions."), "paragraphs were not restored");
    check_golden("il_sb3270_cleaned.golden.txt", &cleaned);
}
