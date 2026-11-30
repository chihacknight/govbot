//! `govbot roster` against the committed mock roster. Offline: uses --from-file.

use std::path::PathBuf;
use std::process::Command;

fn mocks() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("mocks")
        .join("govbot_data")
}

#[test]
fn roster_from_file_output() {
    let tmp = tempfile::tempdir().unwrap();
    let mut out = String::new();
    for state in ["wy", "us"] {
        let file = mocks().join("roster").join(format!("{state}.json"));
        let run = Command::new(env!("CARGO_BIN_EXE_govbot"))
            .args(["roster", "--from-file"])
            .arg(&file)
            .arg("--govbot-dir")
            .arg(tmp.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        out.push_str(&String::from_utf8_lossy(&run.stdout));
        assert!(tmp
            .path()
            .join("roster")
            .join(format!("{state}.json"))
            .exists());
    }
    insta::assert_snapshot!("roster_from_file", out);
}

#[test]
fn roster_without_state_or_file_fails_clearly() {
    let tmp = tempfile::tempdir().unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["roster", "--govbot-dir"])
        .arg(tmp.path())
        .output()
        .unwrap();
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("--state"));
}

#[test]
fn mock_roster_covers_shared_surname_and_bioguide() {
    let wy = govbot::roster::load_roster(&mocks(), "wy").unwrap();
    let loves: Vec<_> = wy.people.iter().filter(|p| p.family == "Love").collect();
    assert_eq!(loves.len(), 2, "a surname shared by two legislators");
    let us = govbot::roster::load_roster(&mocks(), "us").unwrap();
    assert!(us
        .people
        .iter()
        .any(|p| p.bioguide.as_deref() == Some("X000001")));
}
