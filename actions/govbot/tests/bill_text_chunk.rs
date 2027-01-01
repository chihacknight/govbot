//! The chunker on the real Wyoming HB0002 (2026), both versions, cleaned, default options,
//! against golden files. A difference is a change in what gets indexed: fix the code, or, when
//! the change is on purpose, rewrite the goldens with
//! `UPDATE_GOLDENS=1 cargo test --test bill_text_chunk`, read their diff, and bump
//! `chunk::CHUNKER_VERSION` so built indexes are rebuilt.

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
    let path = fixture(&format!("{version}_chunks.golden.json"));
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        let rows: Vec<Value> = got
            .iter()
            .map(|c| serde_json::json!({"Text": c.text, "Body": c.body, "Section": c.section, "Index": c.index, "WordCount": c.word_count}))
            .collect();
        std::fs::write(&path, serde_json::to_string_pretty(&rows).unwrap() + "\n").unwrap();
        return;
    }

    let golden: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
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
fn wy_hb0002_introduced() {
    check("wy_hb0002");
}

#[test]
fn wy_hb0002_enrolled() {
    check("wy_hb0002_enrolled");
}
