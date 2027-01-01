//! `govbot index bills` building the keyword index, on a temp copy of the mocks with real bill
//! text added: the mock WY 2026 HB0002 is the real Fast Track Permits Act, so it gets both real
//! versions from tests/fixtures/bill_text (the shared mocks have no text and stay untouched).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{data_folder, hb0002_files};

use govbot::index::bills::bm25::DocKind;
use govbot::index::bills::build::{current_dir, open_current};
use serde_json::Value;

fn index(dir: &Path, extra: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot")).env("GOVBOT_EMBEDDER", "fake")
        .args(["index", "bills", "--govbot-dir"])
        .arg(dir)
        .args(extra)
        .output()
        .expect("failed to run govbot");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("stdout is JSON")
}

fn row<'a>(out: &'a Value, repo: &str) -> &'a Value {
    out["repos"].as_array().unwrap().iter().find(|r| r["repo"] == repo).unwrap()
}

fn kind_dir(data: &Path) -> PathBuf {
    data.join("index/wy-legislation/bills")
}

/// Turns the temp wy-legislation folder into a git repo with one commit (the mocks have none),
/// so the index can tell when it is current.
fn commit_all(repo: &Path, message: &str) {
    let r = git2::Repository::open(repo).or_else(|_| git2::Repository::init(repo)).unwrap();
    let mut index = r.index().unwrap();
    index.add_all(["*"], git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = r.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::now("test", "test@example.com").unwrap();
    let parents: Vec<git2::Commit> = r.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
    let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
    r.commit(Some("HEAD"), &sig, &sig, message, &tree, &parent_refs).unwrap();
}

#[test]
fn builds_a_keyword_index_of_bill_text() {
    let data = data_folder();
    let out = index(data.path(), &[]);

    let wy = row(&out, "wy-legislation");
    assert_eq!(wy["bm25"]["status"], "built");
    assert_eq!(wy["bm25"]["bills"], 1, "only HB0002 has text");
    assert_eq!(wy["bm25"]["bills_without_text"], 9);
    // The Enrolled version is indexed: its 15 passages, as in the chunker's golden file.
    assert_eq!(wy["bm25"]["passages"], 15);
    assert_eq!(row(&out, "gu-legislation")["bm25"]["bills"], 0);

    let idx = open_current(&kind_dir(data.path())).unwrap().expect("an index");
    assert_eq!((idx.meta.bills, idx.meta.docs), (1, 16));
    assert_eq!(idx.meta.jurisdiction, "wy");
    let bill = idx.bill(0);
    assert_eq!((bill.identifier.as_str(), bill.session.as_str()), ("HB0002", "2026"));
    assert_eq!(bill.path, "country:us/state:wy/sessions/2026/bills/HB0002/files/HB0002_Enrolled_extracted.txt");

    // Document 0 is the bill's identity line; the rest are passages.
    let ident = idx.doc(0).unwrap();
    assert_eq!(ident.kind, DocKind::Identity);
    assert_eq!(ident.body, "HB0002 · Fast Track Permits Act. · WY 2026");
    assert_eq!(idx.postings("fast").unwrap()[0].0, 0, "a title word finds the identity line");

    // "permits" is in the title and in two passages.
    let permits = idx.postings("permits").unwrap();
    assert_eq!(permits.iter().map(|p| p.0).collect::<Vec<_>>(), [0, 1, 4]);
    let first = idx.doc(permits[1].0).unwrap();
    assert_eq!(first.kind, DocKind::Passage);
    assert!(first.body.to_lowercase().contains("permits"), "{}", first.body);
    assert!(idx.postings("trenton").unwrap().is_empty());

    // The build records the manifest, so the change report is now empty.
    let after = index(data.path(), &["--dry-run"]);
    assert_eq!(row(&after, "wy-legislation")["added"], 0);
}

#[test]
fn dry_run_writes_nothing() {
    let data = data_folder();
    let out = index(data.path(), &["--dry-run"]);
    assert!(row(&out, "wy-legislation").get("bm25").is_none());
    assert!(!data.path().join("index").exists());
}

#[test]
fn skips_a_current_index_and_rebuilds_after_a_new_commit() {
    let data = data_folder();
    let repo = data.path().join("repos/wy-legislation");
    commit_all(&repo, "first");

    assert_eq!(row(&index(data.path(), &[]), "wy-legislation")["bm25"]["status"], "built");
    let first = current_dir(&kind_dir(data.path())).unwrap();
    let again = index(data.path(), &[]);
    assert_eq!(row(&again, "wy-legislation")["bm25"]["status"], "current");
    assert_eq!(row(&again, "wy-legislation")["bm25"]["passages"], 15);
    assert_eq!(current_dir(&kind_dir(data.path())).unwrap(), first);

    // New text in a new commit: rebuilt, and the old index folder is gone.
    std::fs::remove_file(hb0002_files(data.path()).join("HB0002_Enrolled_extracted.txt")).unwrap();
    commit_all(&repo, "drop the enrolled text");
    let out = index(data.path(), &[]);
    assert_eq!(row(&out, "wy-legislation")["bm25"]["status"], "built");
    assert_eq!(row(&out, "wy-legislation")["bm25"]["passages"], 16, "now the Introduced version");
    let second = current_dir(&kind_dir(data.path())).unwrap();
    assert_ne!(second, first);
    assert!(!first.exists());
    let left: Vec<_> = std::fs::read_dir(kind_dir(data.path()))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("bm25-"))
        .collect();
    assert_eq!(left.len(), 1, "only the live index folder remains");
}

/// A text file that is there but can't be opened is counted apart from bills with no text and
/// named on stderr, so a damaged download doesn't pass for "titles and summaries only".
#[cfg(unix)]
#[test]
fn an_unreadable_text_file_is_counted_apart() {
    use std::os::unix::fs::PermissionsExt;
    let data = data_folder();
    let files = hb0002_files(data.path());
    let versions = [files.join("HB0002_Introduced_extracted.txt"), files.join("HB0002_Enrolled_extracted.txt")];
    let set = |mode| versions.iter().for_each(|v| std::fs::set_permissions(v, std::fs::Permissions::from_mode(mode)).unwrap());
    set(0o000);
    if std::fs::read(&versions[0]).is_ok() {
        return; // running as root, which can read it anyway
    }
    let out = Command::new(env!("CARGO_BIN_EXE_govbot")).env("GOVBOT_EMBEDDER", "fake")
        .args(["index", "bills", "--stage", "bm25", "--govbot-dir"])
        .arg(data.path())
        .output()
        .unwrap();
    set(0o644);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("HB0002_Enrolled_extracted.txt"), "{stderr}");
    let out: Value = serde_json::from_slice(&out.stdout).unwrap();
    let wy = &row(&out, "wy-legislation")["bm25"];
    assert_eq!((wy["bills"].as_u64(), wy["bills_without_text"].as_u64(), wy["bills_unreadable"].as_u64()), (Some(0), Some(9), Some(1)));
}
