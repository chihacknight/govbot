//! `govbot query bill`: one bill in full, with its roll calls, for the Desktop Explorer.
//!
//! The mocks carry no roll calls, so the snapshot runs on a temp copy of the wy mock with
//! one `vote_event_logs.jsonl` added (votes are listed by date, whatever the file order).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap().flatten() {
        let to = dst.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).unwrap();
        }
    }
}

/// Runs `govbot query bill <args>`; returns (stdout JSON or Null, stderr, exit code).
fn bill(govbot_dir: &Path, args: &[&str]) -> (Value, String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["query", "bill"])
        .args(args)
        .arg("--govbot-dir")
        .arg(govbot_dir)
        .output()
        .expect("failed to run govbot");
    (
        serde_json::from_slice(&output.stdout).unwrap_or(Value::Null),
        String::from_utf8_lossy(&output.stderr).to_string(),
        output.status.code().unwrap_or(-1),
    )
}

fn mocks() -> PathBuf {
    manifest_dir().join("mocks/govbot_data")
}

fn vote_line(id: &str, date: &str, motion: &str, result: &str) -> String {
    let event = json!({
        "start_date": date, "motion_text": motion, "result": result,
        "organization": "~{\"classification\": \"lower\"}", "bill_identifier": "HB0001",
        "votes": [
            { "option": "yes", "voter_name": "Smith", "voter_id": "~{\"name\": \"Smith\"}", "note": "" },
            { "option": "no", "voter_name": "Jones", "voter_id": "~{\"name\": \"Jones\"}", "note": "" },
        ],
        "counts": [{ "option": "yes", "value": 1 }, { "option": "no", "value": 1 }],
        "sources": [{ "url": "https://wyoleg.gov/votes/1" }],
    });
    format!(
        "{}\n",
        json!({ "id": id, "first_seen": null, "chamber": "lower", "vote_event": event, "bill_id": "HB0001" })
    )
}

#[test]
fn one_bill_with_its_votes() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&mocks(), tmp.path());
    let bill_dir = tmp
        .path()
        .join("repos/wy-legislation")
        .join(govbot::layout::state_dir("wy"))
        .join("sessions/2025/bills/HB0001");
    // Newest first in the file; the output lists them oldest first.
    let lines = vote_line("v2", "2025-02-20", "Third Reading", "pass")
        + &vote_line("v1", "2025-02-05", "Committee", "pass");
    std::fs::write(bill_dir.join("vote_event_logs.jsonl"), lines).unwrap();

    let (out, stderr, code) = bill(
        tmp.path(),
        &["--jurisdiction", "wy", "--identifier", "HB0001"],
    );
    assert_eq!(code, 0, "{stderr}");
    insta::assert_json_snapshot!("wy_hb0001_with_votes", out);
}

#[test]
fn a_spaced_or_lowercase_identifier_finds_the_folder() {
    for identifier in ["HB 0003", "hb0003"] {
        let (out, stderr, code) = bill(
            &mocks(),
            &[
                "--jurisdiction",
                "wy",
                "--session",
                "2025",
                "--identifier",
                identifier,
            ],
        );
        assert_eq!(code, 0, "{identifier}: {stderr}");
        assert_eq!(out["bill"]["bill"], "HB0003", "{identifier}");
        assert_eq!(
            out["bill"]["folder"],
            "country:us/state:wy/sessions/2025/bills/HB0003"
        );
        assert_eq!(out["votes"], json!([]));
    }
}

#[test]
fn the_same_number_in_two_sessions_asks_for_a_session() {
    let (_, stderr, code) = bill(
        &mocks(),
        &["--jurisdiction", "wy", "--identifier", "HB0002"],
    );
    assert_ne!(code, 0);
    assert!(
        stderr.contains("is in more than one wy session (2025, 2026). Add `--session`"),
        "{stderr}"
    );

    let (out, stderr, code) = bill(
        &mocks(),
        &[
            "--jurisdiction",
            "wy",
            "--session",
            "2026",
            "--identifier",
            "HB0002",
        ],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(out["bill"]["session"], "2026");
}

#[test]
fn errors_say_what_is_missing() {
    let (_, stderr, code) = bill(
        &mocks(),
        &["--jurisdiction", "wy", "--identifier", "HB9999"],
    );
    assert_ne!(code, 0);
    assert!(stderr.contains("No bill \"HB9999\" in wy"), "{stderr}");

    let (_, stderr, code) = bill(&mocks(), &["--jurisdiction", "wy"]);
    assert_ne!(code, 0);
    assert!(
        stderr.contains("needs one --jurisdiction and an --identifier"),
        "{stderr}"
    );

    let (_, stderr, code) = bill(
        &mocks(),
        &["--jurisdiction", "wy,gu", "--identifier", "HB0001"],
    );
    assert_ne!(code, 0);
    assert!(stderr.contains("needs one --jurisdiction"), "{stderr}");

    let (_, stderr, code) = bill(
        &mocks(),
        &[
            "--jurisdiction",
            "wy",
            "--identifier",
            "HB0001",
            "--text",
            "x",
        ],
    );
    assert_ne!(code, 0);
    assert!(
        stderr.contains("`--text` does not apply to `query bill`"),
        "{stderr}"
    );
}

#[test]
fn an_identifier_that_is_a_path_never_leaves_the_bills_folder() {
    // A real metadata.json two levels up from a bill folder would be read if `../..` were joined on.
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&mocks(), tmp.path());
    let sessions = tmp
        .path()
        .join("repos/wy-legislation")
        .join(govbot::layout::state_dir("wy"))
        .join("sessions/2025");
    std::fs::copy(
        sessions.join("bills/HB0001/metadata.json"),
        sessions.join("metadata.json"),
    )
    .unwrap();
    for identifier in ["..", "../", "../../2025", "C:x", "C:..", "...", "HB0001/../HB0002"] {
        let (_, stderr, code) = bill(
            tmp.path(),
            &[
                "--jurisdiction",
                "wy",
                "--session",
                "2025",
                "--identifier",
                identifier,
            ],
        );
        assert_ne!(code, 0, "{identifier}");
        assert!(stderr.contains("No bill"), "{identifier}: {stderr}");
    }
}

/// A `summaries.json` for the wy mock's 2025 session, in the workspace (`--tags-dir`).
fn write_summaries(workspace: &Path, body: Value) {
    let dir = workspace.join(govbot::layout::state_dir("wy")).join("sessions/2025/summaries");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("summaries.json"), body.to_string()).unwrap();
}

fn summary_entry(summary: Value, source: &str) -> Value {
    json!({
        "headline": "Sets a rule", "summary": summary, "source": source, "model": "fake",
        "prompt_version": 1, "text_hash": "h", "chars_read": 12, "truncated": false,
        "generated_at": "2026-12-05T00:00:00Z"
    })
}

#[test]
fn a_summary_comes_back_labelled_and_only_for_its_bill() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    copy_dir(&mocks(), tmp.path());
    write_summaries(ws.path(), json!({ "format": 1, "summaries": { "HB0001": summary_entry(json!("It sets a rule."), "text") } }));
    let tags = ws.path().to_str().unwrap();

    let (out, stderr, code) = bill(tmp.path(), &["--jurisdiction", "wy", "--session", "2025", "--identifier", "HB0001", "--tags-dir", tags]);
    assert_eq!(code, 0, "{stderr}");
    insta::assert_json_snapshot!("wy_hb0001_summary", out["summary"]);
    assert!(out.get("summary_error").is_none());

    let (other, _, code) = bill(tmp.path(), &["--jurisdiction", "wy", "--session", "2025", "--identifier", "HB0003", "--tags-dir", tags]);
    assert_eq!(code, 0);
    assert!(other.get("summary").is_none(), "HB0003 has no summary");
}

#[test]
fn an_entry_with_no_summary_shows_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    copy_dir(&mocks(), tmp.path());
    let mut none = summary_entry(json!(null), "text");
    none["reason"] = json!("no_text");
    write_summaries(ws.path(), json!({ "format": 1, "summaries": { "HB0001": none } }));
    let (out, _, code) = bill(tmp.path(), &["--jurisdiction", "wy", "--session", "2025", "--identifier", "HB0001", "--tags-dir", ws.path().to_str().unwrap()]);
    assert_eq!(code, 0);
    assert!(out.get("summary").is_none());
}

#[test]
fn a_damaged_or_newer_summaries_file_is_reported_and_the_bill_still_comes_back() {
    for body in [json!("{ not json"), json!({ "format": 99, "summaries": {} })] {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        copy_dir(&mocks(), tmp.path());
        let dir = ws.path().join(govbot::layout::state_dir("wy")).join("sessions/2025/summaries");
        std::fs::create_dir_all(&dir).unwrap();
        let text = if body.is_string() { body.as_str().unwrap().to_string() } else { body.to_string() };
        std::fs::write(dir.join("summaries.json"), text).unwrap();
        let (out, _, code) = bill(tmp.path(), &["--jurisdiction", "wy", "--session", "2025", "--identifier", "HB0001", "--tags-dir", ws.path().to_str().unwrap()]);
        assert_eq!(code, 0);
        assert_eq!(out["bill"]["bill"], "HB0001");
        assert!(out["summary_error"].as_str().unwrap().contains("summaries.json"), "{out}");
        assert!(out.get("summary").is_none());
    }
}

#[test]
fn query_bills_rows_carry_the_same_labelled_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    copy_dir(&mocks(), tmp.path());
    write_summaries(ws.path(), json!({ "format": 1, "summaries": { "HB0001": summary_entry(json!("It sets a rule."), "abstract") } }));
    let output = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["query", "bills", "--jurisdiction", "wy", "--session", "2025", "--govbot-dir"])
        .arg(tmp.path())
        .arg("--tags-dir")
        .arg(ws.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let out: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = out["results"].as_array().or_else(|| out["bills"].as_array()).expect("rows");
    let with: Vec<&Value> = rows.iter().filter(|r| r.get("ai_summary").is_some()).collect();
    assert_eq!(with.len(), 1, "{out}");
    assert_eq!(with[0]["identifier"], "HB0001");
    assert_eq!(with[0]["ai_summary"]["label"], "AI summary");
    assert_eq!(with[0]["ai_summary"]["based_on"], "the official abstract");
}
