use std::fs;
use std::process::Command;

/// `govbot logs` walks session and bill folders in one fixed order on every machine, set by
/// `--sort` (DESC by default: newest first), with numbers in names compared as numbers. The walk
/// used to follow filesystem order (differs between macOS and Linux), so a limited tagging run
/// scored different bills per machine. Folders are created in a scrambled order, and there are
/// enough of them that an accidental pass is unlikely.
fn run(extra: &[&str]) -> Vec<(String, String)> {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repos").join("xx-legislation");
    for session in ["104th", "99th", "2025", "100th"] {
        for bill in ["HB10", "HB2", "HB1", "HB100"] {
            let logs = repo
                .join(govbot::layout::state_dir("xx"))
                .join("sessions")
                .join(session)
                .join("bills")
                .join(bill)
                .join("logs");
            fs::create_dir_all(&logs).unwrap();
            fs::write(
                logs.join("20250101T000000Z_action.json"),
                format!(r#"{{"bill_id":"{bill}","session":"{session}"}}"#),
            )
            .unwrap();
        }
    }
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["logs", "--repos", "xx"])
        .args(extra)
        .arg("--govbot-dir")
        .arg(dir.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let got: Vec<(String, String)> = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .map(|v| {
            let src = v["sources"]["log"].as_str().unwrap();
            let session = src.split("/sessions/").nth(1).unwrap().split('/').next().unwrap();
            (session.to_string(), v["log"]["bill_id"].as_str().unwrap().to_string())
        })
        .collect();
    assert!(!got.is_empty(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    got
}

fn expected(sessions: &[&str], bills: &[&str]) -> Vec<(String, String)> {
    sessions
        .iter()
        .flat_map(|s| bills.iter().map(move |b| (s.to_string(), b.to_string())))
        .collect()
}

#[test]
fn logs_are_in_natural_order_and_follow_sort() {
    let ascending = expected(&["99th", "100th", "104th", "2025"], &["HB1", "HB2", "HB10", "HB100"]);
    assert_eq!(run(&["--limit", "none", "--sort", "ASC"]), ascending);

    let descending = expected(&["2025", "104th", "100th", "99th"], &["HB100", "HB10", "HB2", "HB1"]);
    assert_eq!(run(&["--limit", "none"]), descending, "DESC is the default");
    assert_eq!(run(&["--limit", "none", "--sort", "DESC"]), descending);
}

#[test]
fn a_limited_run_takes_the_first_records_in_that_order() {
    // Default (DESC): the newest session, not the oldest.
    assert_eq!(run(&["--limit", "2"]), expected(&["2025"], &["HB100", "HB10"]));
    assert_eq!(run(&["--limit", "2", "--sort", "ASC"]), expected(&["99th"], &["HB1", "HB2"]));
}
