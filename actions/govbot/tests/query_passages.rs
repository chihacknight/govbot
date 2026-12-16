//! `govbot query passages` over the index `govbot index bills` builds, on a temp copy of the
//! mocks with HB0002's real text (see tests/common).

mod common;

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn govbot(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_govbot")).env("GOVBOT_EMBEDDER", "fake").args(args).arg("--govbot-dir").arg(dir).output().expect("failed to run govbot")
}

fn passages(dir: &Path, args: &[&str]) -> Value {
    let out = govbot(dir, &[&["query", "passages"], args].concat());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("stdout is JSON")
}

/// The data folder with its keyword index built (no vectors: these answers are BM25 alone).
fn indexed() -> tempfile::TempDir {
    let data = common::data_folder();
    assert!(govbot(data.path(), &["index", "bills", "--stage", "bm25"]).status.success());
    data
}

/// The data folder with its keyword index and (fake, see `GOVBOT_EMBEDDER`) vectors built.
fn indexed_with_vectors() -> tempfile::TempDir {
    let data = common::data_folder();
    let out = govbot(data.path(), &["index", "bills"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
    let wy = rows["repos"].as_array().unwrap().iter().find(|r| r["repo"] == "wy-legislation").unwrap();
    assert_eq!(wy["vectors"]["status"], "done", "{wy}");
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
    assert_eq!(ids(&passages(data.path(), &[&text[..], &["--session", "2026", "--limit", "1"]].concat())), ["HB0002 passage"], "the bill's best passage, not its title line");
    let out = passages(data.path(), &[&text[..], &["--session", "2025"]].concat());
    assert_eq!(out["truncation"]["total_matching"], 0, "HB0002's 2025 namesake has no text");
}

#[test]
fn says_when_there_is_no_index() {
    let data = common::data_folder();
    let out = govbot(data.path(), &["query", "passages", "--jurisdiction", "wy", "--text", "permits"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("govbot index bills"));
    // A state that isn't downloaded at all needs a clone, not an index.
    let out = govbot(data.path(), &["query", "passages", "--jurisdiction", "il", "--text", "permits"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("Nothing is downloaded for il yet. Run `govbot clone il` first."), "{}", String::from_utf8_lossy(&out.stderr));

    // One repo indexed, one not: an answer, with the gap named.
    assert!(govbot(data.path(), &["index", "bills", "--stage", "bm25"]).status.success());
    std::fs::remove_dir_all(data.path().join("index/gu-legislation")).unwrap();
    let out = passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "permits"]);
    assert_eq!(out["coverage"][1]["repos"][0]["index"], "missing");
    assert!(out["caveats"][0].as_str().unwrap().contains("gu-legislation has no search index yet"), "{}", out["caveats"]);

    // An index this govbot can't read (another version's, or damaged) is skipped the same way.
    assert!(govbot(data.path(), &["index", "bills", "--stage", "bm25"]).status.success());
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

#[test]
fn fuses_words_and_meaning_one_passage_per_bill() {
    let data = indexed_with_vectors();
    let out = passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "residential building permit timeline", "--limit", "50"]);
    assert_eq!(out["query"]["mode"], "hybrid");
    let results = out["results"].as_array().unwrap();
    assert!(!results.is_empty());
    let bills: std::collections::HashSet<_> = results.iter().map(|r| (r["state"].as_str(), r["bill"].as_str())).collect();
    assert_eq!(bills.len(), results.len(), "each bill once");
    assert_eq!(results[0]["id"], "HB0002", "{}", results[0]);
    let rrf: Vec<f64> = results.iter().map(|r| r["scores"]["rrf"].as_f64().unwrap()).collect();
    assert!(rrf.windows(2).all(|w| w[0] >= w[1]), "best first: {rrf:?}");
    // The top bill is near the top of both lists, so it has both scores.
    assert!(results[0]["scores"]["bm25"].is_f64() && results[0]["scores"]["dense"].is_f64(), "{}", results[0]);
    assert!(out["caveats"].to_string().contains("Reciprocal Rank Fusion"), "{}", out["caveats"]);
    let wy = &out["coverage"][0]["repos"][0];
    assert_eq!(wy["vectors"]["done"], wy["vectors"]["docs"], "{wy}");

    // A bill found by a word of its title ("Fast Track Permits Act") shows a passage of its text,
    // not its identity line (which holds no text); its rank is the same either way.
    let out = passages(data.path(), &["--jurisdiction", "wy", "--text", "permits"]);
    let hb2 = out["results"].as_array().unwrap().iter().find(|r| r["id"] == "HB0002").expect("HB0002 found");
    assert_eq!(hb2["kind"], "passage", "{hb2}");
    // Its enrolled text says the PDF marked changes in redline, which plain text loses.
    assert_eq!(hb2["redline"], true, "{hb2}");
    assert!(out["caveats"].to_string().contains("strikethrough"), "{}", out["caveats"]);

    // A bill number still answers by number.
    assert_eq!(passages(data.path(), &["--jurisdiction", "wy", "--text", "HB0002"])["query"]["mode"], "identifier");
    // A session limits the meaning ranking too.
    let out = passages(data.path(), &["--jurisdiction", "wy", "--text", "permits", "--session", "2025"]);
    assert!(out["results"].as_array().unwrap().iter().all(|r| r["session"] == "2025"), "{}", out["results"]);
}

#[test]
fn says_when_vectors_are_partial_or_missing() {
    let data = indexed_with_vectors();
    let wy = govbot::index::bills::build::current_dir(&data.path().join("index/wy-legislation/bills")).unwrap();

    // Half done, as after a stop: keywords alone until all are made (only the passages with a
    // vector would earn the meaning share, pushing the rest down), and the caveat says why.
    let mut done = std::fs::read(wy.join("vectors.done")).unwrap();
    done[8..].iter_mut().for_each(|b| *b = 0);
    std::fs::write(wy.join("vectors.done"), &done).unwrap();
    let mut meta: Value = serde_json::from_slice(&std::fs::read(wy.join("vectors.json")).unwrap()).unwrap();
    meta["done"] = 8.into();
    std::fs::write(wy.join("vectors.json"), meta.to_string()).unwrap();
    let out = passages(data.path(), &["--jurisdiction", "wy", "--text", "permits", "--limit", "50"]);
    assert_eq!(out["query"]["mode"], "bm25");
    assert!(out["caveats"].to_string().contains("these don't yet: wy-legislation (8 of 16)."), "{}", out["caveats"]);
    let ranked_by_meaning = |r: &Value| r["scores"]["dense"].is_f64();
    assert!(!out["results"].as_array().unwrap().iter().any(ranked_by_meaning));

    // None: keywords alone, saying so.
    std::fs::remove_file(wy.join("vectors.json")).unwrap();
    let out = passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "permits"]);
    assert_eq!(out["query"]["mode"], "bm25");
    assert!(out["caveats"].to_string().contains("these don't yet: wy-legislation (none yet)."), "{}", out["caveats"]);

    // The next `index bills` fills them in. (The mocks have no commit, so their keyword index
    // is rebuilt every time; with nothing to carry over, every passage is embedded.)
    let out = govbot(data.path(), &["index", "bills"]);
    let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
    let wy_row = rows["repos"].as_array().unwrap().iter().find(|r| r["repo"] == "wy-legislation").unwrap();
    assert_eq!((wy_row["vectors"]["already"].as_u64(), wy_row["vectors"]["embedded"].as_u64()), (Some(0), Some(16)), "{wy_row}");
    assert_eq!(passages(data.path(), &["--jurisdiction", "wy,gu", "--text", "permits"])["query"]["mode"], "hybrid");
}

/// A bill in the two_branch layout (every new session repo): no `files/` on `main`, its text in
/// `substance.jsonl`, the originals in `refs/govbot/files`. The most final version is indexed,
/// passages cite the original document, and the redline caveat and official page still show.
#[test]
fn reads_bill_text_from_substance_jsonl() {
    let data = common::data_folder();
    let bill = data.path().join("repos/wy-legislation").join(govbot::layout::state_dir("wy")).join("sessions/2025/bills/HB0001");
    let original = |name: &str| format!("country:us/state:wy/sessions/2025/bills/HB0001/files/{name}");
    let line = |source: &str, version: &str, date: &str, text: Option<&str>, file: &str, redline: bool| {
        serde_json::json!({
            "bill": "wy~2025~HB0001", "id": format!("{source}:sha256:{file}"), "source": source,
            "status": if text.is_some() { "have" } else { "tried_failed" },
            "label": version, "version": version, "date": date, "text": text,
            "original": { "branch": "files", "path": original(file), "sha256": "0" },
            "caveats": if redline { serde_json::json!([{ "code": "deleted_words_unmarked", "says": "..." }]) } else { serde_json::json!([]) },
        })
        .to_string()
    };
    let lines = [
        r#"{"bill":"wy~2025~HB0001","id":"state_title:title","source":"state_title","status":"have","label":"title","version":null,"date":null,"text":"General government appropriations","original":null,"caveats":[]}"#.to_string(),
        line("state_text", "Introduced", "2025-01-10", Some("Section 1. The groundwater pumping fee is ten dollars."), "HB0001_Introduced.html", false),
        line("state_text", "Enrolled", "2025-03-01", Some("Section 1. The groundwater pumping fee is twelve dollars and the canal levy is repealed."), "HB0001_Enrolled.html", true),
        line("amendment_text", "House Amendment 001", "2025-02-01", Some("Strike the canal levy and the aquifer surcharge."), "HB0001_HA001.html", false),
        line("pdf_text", "Engrossed", "2025-02-15", None, "HB0001_Engrossed.pdf", false),
    ];
    std::fs::write(bill.join("substance.jsonl"), lines.join("\n") + "\n").unwrap();
    assert!(govbot(data.path(), &["index", "bills", "--stage", "bm25"]).status.success());

    let out = passages(data.path(), &["--jurisdiction", "wy", "--session", "2025", "--text", "groundwater pumping fee canal levy"]);
    let results = out["results"].as_array().unwrap();
    assert_eq!(results.len(), 1, "{out}");
    let r = &results[0];
    assert_eq!(r["id"], "HB0001");
    assert!(r["text"].as_str().unwrap().contains("twelve dollars"), "the Enrolled version: {}", r["text"]);
    assert_eq!(r["citation"]["path"], original("HB0001_Enrolled.html"), "cites the original in refs/govbot/files");
    assert_eq!(r["citation"]["source_url"], "https://wyoleg.gov/Legislation/2025/HB0001");
    assert_eq!(r["redline"], true, "from the line's deleted_words_unmarked caveat");

    // The amendment's own words are not the bill's.
    let out = passages(data.path(), &["--jurisdiction", "wy", "--session", "2025", "--text", "aquifer surcharge"]);
    assert_eq!(out["truncation"]["total_matching"], 0, "{out}");
}

/// A bill whose original is on disk next to its `substance.jsonl` (older layouts have both):
/// the line's redline caveat still counts, though the original has no "Visual Markup" header.
#[test]
fn redline_comes_from_the_line_when_the_original_is_on_disk() {
    let data = common::data_folder();
    let bill = data.path().join("repos/wy-legislation").join(govbot::layout::state_dir("wy")).join("sessions/2025/bills/HB0001");
    let original = "country:us/state:wy/sessions/2025/bills/HB0001/files/HB0001_Enrolled.html";
    std::fs::create_dir_all(bill.join("files")).unwrap();
    std::fs::write(bill.join("files/HB0001_Enrolled.html"), "<html>plain, no header</html>").unwrap();
    let line = serde_json::json!({
        "bill": "wy~2025~HB0001", "id": "state_text:sha256:x", "source": "state_text", "status": "have",
        "label": "Enrolled", "version": "Enrolled", "date": "2025-03-01",
        "text": "Section 1. The groundwater pumping fee is twelve dollars.",
        "original": { "branch": "files", "path": original, "sha256": "0" },
        "caveats": [{ "code": "deleted_words_unmarked", "says": "..." }],
    });
    std::fs::write(bill.join("substance.jsonl"), line.to_string() + "\n").unwrap();
    assert!(govbot(data.path(), &["index", "bills", "--stage", "bm25"]).status.success());
    let out = passages(data.path(), &["--jurisdiction", "wy", "--session", "2025", "--text", "groundwater pumping fee"]);
    let r = &out["results"][0];
    assert_eq!(r["citation"]["path"], original, "{out}");
    assert_eq!(r["redline"], true, "{out}");
}

/// An `original.path` that leaves the bill's `files/` folder (from a data repo, so untrusted)
/// is not cited and not opened: the passage cites `substance.jsonl` itself.
#[test]
fn an_original_path_out_of_the_bill_is_not_followed() {
    let data = common::data_folder();
    let bill = data.path().join("repos/wy-legislation").join(govbot::layout::state_dir("wy")).join("sessions/2025/bills/HB0001");
    let lines: Vec<String> = ["/etc/hostname", "country:us/state:wy/sessions/2025/bills/HB0002/files/other.html"]
        .iter()
        .enumerate()
        .map(|(i, path)| {
            serde_json::json!({
                "bill": "wy~2025~HB0001", "id": format!("state_text:{i}"), "source": "state_text", "status": "have",
                "label": "Enrolled", "version": "Enrolled", "date": format!("2025-03-0{}", i + 1),
                "text": "Section 1. The groundwater pumping fee is twelve dollars.",
                "original": { "branch": "files", "path": path, "sha256": "0" }, "caveats": [],
            })
            .to_string()
        })
        .collect();
    std::fs::write(bill.join("substance.jsonl"), lines.join("\n") + "\n").unwrap();
    assert!(govbot(data.path(), &["index", "bills", "--stage", "bm25"]).status.success());
    let out = passages(data.path(), &["--jurisdiction", "wy", "--session", "2025", "--text", "groundwater pumping fee"]);
    let path = out["results"][0]["citation"]["path"].as_str().unwrap();
    assert!(path.ends_with("HB0001/substance.jsonl"), "{out}");
}
