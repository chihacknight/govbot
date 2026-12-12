//! The Rust bill-text cleaner must give exactly what the Go reference gives
//! (`actions/rag/internal/corpus/clean_test.go`). The golden files were made by the Go code
//! from the real Wyoming HB0002 (2026), copied from `actions/rag/testdata/`. A difference here
//! means the two have drifted: fix the code, don't regenerate the golden.

use std::path::{Path, PathBuf};

use govbot::index::bills::{clean, extracted_text};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bill_text").join(name)
}

fn golden(name: &str) -> String {
    std::fs::read_to_string(fixture(name)).unwrap().trim_end_matches('\n').to_string()
}

/// Introduced version: every line numbered, a header and a bill-id footer on each page.
#[test]
fn wy_hb0002_introduced_matches_go() {
    let et = extracted_text::read(&fixture("wy_hb0002_extracted.txt")).unwrap();
    assert_eq!(et.source_note, "Introduced");
    assert_eq!(et.media_type, "application/pdf");

    let (cleaned, report) = clean(&et.body);
    assert!(report.numbered_lines);
    assert!(report.furniture_lines.get("2026 STATE OF WYOMING 26LSO-0191").copied().unwrap_or(0) > 0);
    assert!(
        cleaned.trim_end_matches('\n') == golden("wy_hb0002_cleaned.golden.txt"),
        "differs from wy_hb0002_cleaned.golden.txt:\n{cleaned}"
    );
}

/// Enrolled version: only the page footers are numbered (bare digits), a multi-line
/// letterhead repeats, and extraction flagged redline formatting.
#[test]
fn wy_hb0002_enrolled_matches_go() {
    let et = extracted_text::read(&fixture("wy_hb0002_enrolled_extracted.txt")).unwrap();
    assert!(et.visual_markup);

    let (cleaned, report) = clean(&et.body);
    assert!(!report.numbered_lines);
    assert!(report.furniture_lines.get("ORIGINAL HOUSE").copied().unwrap_or(0) > 0);
    assert!(!cleaned.contains("Code. 1"), "a bare footer digit leaked onto a sentence");
    assert!(
        cleaned.trim_end_matches('\n') == golden("wy_hb0002_enrolled_cleaned.golden.txt"),
        "differs from wy_hb0002_enrolled_cleaned.golden.txt:\n{cleaned}"
    );
}
