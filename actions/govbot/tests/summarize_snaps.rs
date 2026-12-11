//! `govbot summarize` with the fake backend (no model), on a temp copy of the wy mock.
//! The mock bills carry no text, so each test writes `bill_content_*_extracted.txt` first.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn mocks() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("mocks/govbot_data")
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

struct Setup {
    data: tempfile::TempDir,
    workspace: tempfile::TempDir,
}

impl Setup {
    fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        copy_dir(&mocks(), data.path());
        Setup { data, workspace: tempfile::tempdir().unwrap() }
    }

    fn bill_dir(&self, bill: &str) -> PathBuf {
        self.data
            .path()
            .join("repos/wy-legislation")
            .join(govbot::layout::state_dir("wy"))
            .join("sessions/2025/bills")
            .join(bill)
    }

    fn text(&self, bill: &str, text: &str) {
        std::fs::write(self.bill_dir(bill).join("bill_content_1_extracted.txt"), text).unwrap();
    }

    fn summaries(&self) -> Option<Value> {
        let path = govbot::summary::file_path(
            self.workspace.path(),
            &govbot::query::Jurisdiction::new("wy"),
            "2025",
        );
        std::fs::read(path).ok().map(|bytes| serde_json::from_slice(&bytes).unwrap())
    }

    /// Runs `govbot summarize --backend fake ...`; returns (totals, progress lines, exit code, stderr).
    fn summarize(&self, args: &[&str]) -> (Value, Vec<Value>, i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_govbot"))
            .args(["summarize", "--backend", "fake", "--jurisdiction", "wy", "--session", "2025", "--govbot-dir"])
            .arg(self.data.path())
            .arg("--tags-dir")
            .arg(self.workspace.path())
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let lines = stderr.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect();
        (
            serde_json::from_slice(&output.stdout).unwrap_or(Value::Null),
            lines,
            output.status.code().unwrap_or(-1),
            stderr,
        )
    }

    fn query_bill(&self, bill: &str) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_govbot"))
            .args(["query", "bill", "--jurisdiction", "wy", "--session", "2025", "--identifier", bill, "--govbot-dir"])
            .arg(self.data.path())
            .arg("--tags-dir")
            .arg(self.workspace.path())
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

const TEXT: &str = "Counties must report their budgets every year. The report is due on 1 March.";

#[test]
fn a_bill_with_text_is_summarized_and_query_bill_shows_it_labelled() {
    let s = Setup::new();
    s.text("HB0001", TEXT);
    let (totals, lines, code, stderr) = s.summarize(&["--bill", "HB 0001"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(totals["written"], 1, "{totals}");
    assert_eq!(lines[0]["status"], "written");

    let file = s.summaries().unwrap();
    let entry = &file["summaries"]["HB0001"];
    assert_eq!(entry["summary"], "Counties must report their budgets every year.");
    assert_eq!(entry["source"], "text");
    assert_eq!(entry["model"], "fake");
    assert_eq!(entry["prompt_version"], 1);
    assert_eq!(entry["truncated"], false);

    let shown = s.query_bill("HB0001");
    assert_eq!(shown["summary"]["label"], "AI summary");
    assert_eq!(shown["summary"]["based_on"], "the bill text");
}

#[test]
fn a_second_run_does_nothing_until_the_text_the_model_or_force_changes_it() {
    let s = Setup::new();
    s.text("HB0001", TEXT);
    assert_eq!(s.summarize(&["--bill", "HB0001"]).0["written"], 1);

    let (again, lines, _, _) = s.summarize(&["--bill", "HB0001"]);
    assert_eq!((again["written"].as_i64(), again["fresh"].as_i64()), (Some(0), Some(1)));
    assert_eq!(lines[0]["status"], "fresh");

    let (forced, _, _, _) = s.summarize(&["--bill", "HB0001", "--force"]);
    assert_eq!(forced["written"], 1);

    s.text("HB0001", "A different text. It changes the budget rules.");
    let (changed, _, _, _) = s.summarize(&["--bill", "HB0001"]);
    assert_eq!(changed["written"], 1, "new text means a new summary");
    assert_eq!(s.summaries().unwrap()["summaries"]["HB0001"]["summary"], "A different text.");

    // A summary from another prompt version or model is stale too.
    let mut file = s.summaries().unwrap();
    file["summaries"]["HB0001"]["prompt_version"] = json!(0);
    let path = govbot::summary::file_path(s.workspace.path(), &govbot::query::Jurisdiction::new("wy"), "2025");
    std::fs::write(&path, file.to_string()).unwrap();
    assert_eq!(s.summarize(&["--bill", "HB0001"]).0["written"], 1, "old prompt version");
    file["summaries"]["HB0001"]["model"] = json!("another-model");
    std::fs::write(&path, file.to_string()).unwrap();
    assert_eq!(s.summarize(&["--bill", "HB0001"]).0["written"], 1, "another model");
}

#[test]
fn a_bill_with_no_text_records_that_and_shows_no_summary() {
    let s = Setup::new();
    // HB0003 has no text file and, in the mocks, no abstract.
    let (totals, lines, code, stderr) = s.summarize(&["--bill", "HB0003"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!((totals["no_text"].as_i64(), totals["written"].as_i64()), (Some(1), Some(0)));
    assert_eq!(lines[0]["status"], "no_text");
    let entry = &s.summaries().unwrap()["summaries"]["HB0003"];
    assert_eq!(entry["reason"], "no_text");
    assert!(entry.get("summary").is_none());
    assert!(s.query_bill("HB0003").get("summary").is_none());
    // Remembered: the next run doesn't try again.
    assert_eq!(s.summarize(&["--bill", "HB0003"]).0["fresh"], 1);
}

#[test]
fn the_abstract_is_used_when_there_is_no_text_and_is_labelled_as_its_source() {
    let s = Setup::new();
    let meta = s.bill_dir("HB0003").join("metadata.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    value["abstracts"] = json!([{ "abstract": "Lets a town close a road for a parade.", "note": "" }]);
    std::fs::write(&meta, value.to_string()).unwrap();
    let (totals, _, code, stderr) = s.summarize(&["--bill", "HB0003"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(totals["written"], 1, "{totals}");
    assert_eq!(s.summaries().unwrap()["summaries"]["HB0003"]["source"], "abstract");
    assert_eq!(s.query_bill("HB0003")["summary"]["based_on"], "the official abstract");
}

#[test]
fn dry_run_writes_nothing_and_a_whole_state_has_to_be_asked_for() {
    let s = Setup::new();
    s.text("HB0001", TEXT);
    let (totals, lines, code, _) = s.summarize(&["--bill", "HB0001", "--dry-run"]);
    assert_eq!(code, 0);
    assert_eq!(totals["would_run"], 1);
    assert_eq!(lines[0]["status"], "would_run");
    assert!(s.summaries().is_none(), "a dry run writes no file");

    let (_, _, code, stderr) = s.summarize(&[]);
    assert_ne!(code, 0);
    assert!(stderr.contains("Say which bills"), "{stderr}");
    assert!(s.summaries().is_none());
}

#[test]
fn limit_stops_after_n_bills_and_a_long_text_is_cut_to_the_budget() {
    let s = Setup::new();
    let (totals, _, code, stderr) = s.summarize(&["--limit", "2"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(totals["no_text"], 2, "two bills looked at, none has text: {totals}");

    let s = Setup::new();
    s.text("HB0001", &format!("{} End.", "Counties report budgets. ".repeat(2000)));
    s.summarize(&["--bill", "HB0001", "--max-chars", "3000"]);
    let entry = &s.summaries().unwrap()["summaries"]["HB0001"];
    assert_eq!(entry["truncated"], true);
    let read = entry["chars_read"].as_u64().unwrap();
    assert!((1_500..=3_000).contains(&read), "the bill got what the 3,000 budget left, at least 1,500: {read}");
}

#[test]
fn real_backends_are_not_built_yet_and_say_so() {
    let s = Setup::new();
    let output = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["summarize", "--backend", "ollama", "--bill", "HB1", "--govbot-dir"])
        .arg(s.data.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not built yet"));
}
