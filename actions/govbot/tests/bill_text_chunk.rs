//! The Rust chunker must make exactly the passages the Go reference makes
//! (`actions/rag/internal/chunk`). The goldens are Go's `chunk.Split` output, default options,
//! for the two Wyoming HB0002 versions after cleaning; they were written once by a throwaway
//! Go test that called `corpus.LoadCleanedText` then `chunk.Split` and saved the result as JSON.
//! A difference here means the two have drifted: fix the code, don't regenerate the golden
//! unless the Go chunker changed on purpose.

use std::path::{Path, PathBuf};

use govbot::index::bills::{load_cleaned_text, split, Identity, Options};
use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bill_text").join(name)
}

fn check(version: &str) {
    let (text, _) = load_cleaned_text(&fixture(&format!("{version}_extracted.txt"))).unwrap();
    let id = Identity {
        bill_id: "HB0002".into(),
        title: "Fast Track Permits Act.".into(),
        jurisdiction: "wy".into(),
        session: "2026".into(),
    };
    let got = split(&text, &id, Options::default());

    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture(&format!("{version}_chunks.golden.json"))).unwrap()).unwrap();
    let want = golden.as_array().unwrap();
    assert_eq!(got.len(), want.len(), "{version}: number of chunks");
    for (g, w) in got.iter().zip(want) {
        let i = g.index;
        assert_eq!(w["Index"], i, "{version} chunk {i}: index");
        assert_eq!(w["Section"], g.section.as_str(), "{version} chunk {i}: section");
        assert_eq!(w["WordCount"], g.word_count, "{version} chunk {i}: word count");
        assert_eq!(w["Body"], g.body.as_str(), "{version} chunk {i}: body");
        assert_eq!(w["Text"], g.text.as_str(), "{version} chunk {i}: text");
    }
}

#[test]
fn wy_hb0002_introduced_matches_go() {
    check("wy_hb0002");
}

#[test]
fn wy_hb0002_enrolled_matches_go() {
    check("wy_hb0002_enrolled");
}
