//! `govbot query passages` over the index `govbot index bills` builds, on a temp copy of the
//! mocks with HB0002's real text (see tests/common).

mod common;

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn govbot(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_govbot")).args(args).arg("--govbot-dir").arg(dir).output().expect("failed to run govbot")
}

fn passages(dir: &Path, args: &[&str]) -> Value {
    let out = govbot(dir, &[&["query", "passages"], args].concat());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("stdout is JSON")
}

/// The data folder with its bills index built.
fn indexed() -> tempfile::TempDir {
    let data = common::data_folder();
    assert!(govbot(data.path(), &["index", "bills"]).status.success());
    data
}

fn ids(out: &Value) -> Vec<String> {
    out["results"].as_array().unwrap().iter().map(|r| format!("{} {}", r["id"].as_str().unwrap(), r["kind"].as_str().unwrap())).collect()
}

#[test]
fn ranks_passages_by_their_words() {
    let data = indexed();
    let mut out = passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "residential building permit timeline", "--limit", "2"]);
    for c in out["coverage"].as_array_mut().unwrap() {
        for r in c["repos"].as_array_mut().unwrap() {
            assert!(r["built_at"].is_string());
            r["built_at"] = "[built_at]".into(); // a time, different every run
        }
    }
    insta::assert_json_snapshot!("permit_timeline", out);
}

#[test]
fn a_bill_number_returns_that_bill_in_order() {
    let data = indexed();
    let out = passages(data.path(), &["--jurisdiction", "wy", "--text", "what does hb 0002 do"]);
    assert_eq!(out["query"]["mode"], "identifier");
    assert_eq!(out["truncation"]["total_matching"], 15, "every passage of the enrolled text");
    let results = out["results"].as_array().unwrap();
    assert_eq!(results.len(), 10, "the default limit");
    assert!(results.iter().all(|r| r["id"] == "HB0002" && r["kind"] == "passage" && r["scores"]["bm25"].is_null()));
    assert!(results[0]["text"].as_str().unwrap().starts_with("AN ACT relating to"), "{}", results[0]["text"]);

    // Zeros count: HB2 is not HB0002, so this falls back to words.
    let out = passages(data.path(), &["--jurisdiction", "wy", "--text", "HB2"]);
    assert_eq!(out["query"]["mode"], "bm25");
    assert_eq!(out["truncation"]["total_matching"], 0);
}

#[test]
fn filters_by_session() {
    let data = indexed();
    let text = ["--jurisdiction", "wy", "--text", "permits"];
    assert_eq!(ids(&passages(data.path(), &[&text[..], &["--session", "2026", "--limit", "1"]].concat())), ["HB0002 identity"]);
    let out = passages(data.path(), &[&text[..], &["--session", "2025"]].concat());
    assert_eq!(out["truncation"]["total_matching"], 0, "HB0002's 2025 namesake has no text");
}

#[test]
fn says_when_there_is_no_index() {
    let data = common::data_folder();
    let out = govbot(data.path(), &["query", "passages", "--jurisdiction", "wy", "--text", "permits"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("govbot index bills"));

    // One repo indexed, one not: an answer, with the gap named.
    assert!(govbot(data.path(), &["index", "bills"]).status.success());
    std::fs::remove_dir_all(data.path().join("index/gu-legislation")).unwrap();
    let out = passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "permits"]);
    assert_eq!(out["coverage"][1]["repos"][0]["index"], "missing");
    assert!(out["caveats"][0].as_str().unwrap().contains("gu-legislation has no search index yet"), "{}", out["caveats"]);

    // An index this govbot can't read (another version's, or damaged) is skipped the same way.
    assert!(govbot(data.path(), &["index", "bills"]).status.success());
    let live = govbot::index::bills::build::current_dir(&data.path().join("index/wy-legislation/bills")).unwrap();
    std::fs::write(live.join("terms.bin"), b"\xff").unwrap();
    let out = passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "permits"]);
    assert_eq!(out["coverage"][0]["repos"][0]["index"], "unreadable");
    assert!(out["caveats"][0].as_str().unwrap().contains("wy-legislation's search index can't be read"), "{}", out["caveats"]);
}

#[test]
fn refuses_flags_it_does_not_use() {
    let data = indexed();
    let out = govbot(data.path(), &["query", "passages", "--jurisdiction", "wy", "--text", "x", "--person", "Smith"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("`--person` does not apply to `query passages`"));
    let out = govbot(data.path(), &["query", "passages", "--jurisdiction", "wy", "--text", "x", "--limit", "5001"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--limit must be between 1 and 5000"));
    let out = govbot(data.path(), &["query", "passages", "--jurisdiction", "wy"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs --text"));
}
