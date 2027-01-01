//! `govbot index bills` against a temp copy of the mocks: first run reports every bill
//! as added; after `--commit-manifest` the next run reports nothing.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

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

fn index(dir: &Path, extra: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["index", "bills", "--govbot-dir"])
        .arg(dir)
        .args(extra)
        .output()
        .expect("failed to run govbot");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("stdout is JSON")
}

#[test]
fn index_bills_reports_diff_then_nothing_after_commit() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("mocks/govbot_data"),
        tmp.path(),
    );

    insta::assert_json_snapshot!("counts", index(tmp.path(), &["--dry-run"]));
    let first = index(tmp.path(), &["--commit-manifest", "--ids"]);
    insta::assert_json_snapshot!("ids", first);

    let second = index(tmp.path(), &[]);
    for row in second["repos"].as_array().unwrap() {
        for key in ["added", "changed", "removed"] {
            assert_eq!(row[key], 0, "{row}");
        }
    }
    assert!(tmp
        .path()
        .join("index/wy-legislation/bills/manifest.json")
        .is_file());
}
