//! The `govbot index` job: status, the lock, a repo that fails, a stopped build, and `--jobs`,
//! on a temp copy of the mocks with HB0002's real text (see tests/common).

mod common;

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn govbot(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_govbot")).env("GOVBOT_EMBEDDER", "fake")
        .args(args)
        .arg("--govbot-dir")
        .arg(dir)
        .env_remove("GOVBOT_JOBS")
        .output()
        .expect("failed to run govbot")
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("stdout is not JSON; stderr: {}", String::from_utf8_lossy(&out.stderr)))
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn status(dir: &Path) -> Value {
    let out = govbot(dir, &["index", "status"]);
    assert!(out.status.success(), "{}", stderr(&out));
    json(&out)
}

fn bills_dir(data: &Path, repo: &str) -> std::path::PathBuf {
    data.join("index").join(repo).join("bills")
}

#[test]
fn status_before_and_after_a_build() {
    let data = common::data_folder();
    let before = status(data.path());
    assert_eq!(before["running"], false);
    assert!(before["last_run"].is_null());
    assert_eq!(before["repos"][1]["bills"]["index"], "missing");

    assert!(govbot(data.path(), &["index", "bills", "--jobs", "2"]).status.success());
    let after = status(data.path());
    let run = &after["last_run"];
    assert_eq!(run["state"], "finished");
    assert_eq!((run["jobs"].as_u64(), run["repos_total"].as_u64(), run["repos_done"].as_u64()), (Some(2), Some(2), Some(2)));
    assert!(run["finished_at"].is_string());
    let wy = &after["repos"][1];
    assert_eq!(wy["repo"], "wy-legislation");
    assert_eq!(wy["bills"]["index"], "ready");
    assert_eq!((wy["bills"]["bills"].as_u64(), wy["bills"]["passages"].as_u64()), (Some(1), Some(15)));

    let out = govbot(data.path(), &["index", "status", "--jobs", "2"]);
    assert!(stderr(&out).contains("takes only --govbot-dir"));
}

#[test]
fn one_build_at_a_time() {
    let data = common::data_folder();
    let _held = govbot::index::job::take_lock(&data.path().join("index")).unwrap();
    let out = govbot(data.path(), &["index", "bills"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("already running"), "{}", stderr(&out));
    assert_eq!(status(data.path())["running"], true);
    // A dry run writes nothing, so it needs no lock.
    assert!(govbot(data.path(), &["index", "bills", "--dry-run"]).status.success());
}

#[test]
fn a_repo_that_fails_does_not_stop_the_others() {
    let data = common::data_folder();
    // Something in the way of switching wy's index live: its build fails at the last step.
    std::fs::create_dir_all(bills_dir(data.path(), "wy-legislation").join("bm25.current.tmp")).unwrap();
    let out = govbot(data.path(), &["index", "bills"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("1 repo(s) could not be indexed: wy-legislation"), "{}", stderr(&out));
    let rows = json(&out);
    assert_eq!(rows["repos"][0]["bm25"]["status"], "built", "gu was built");
    assert_eq!(rows["repos"][1]["bm25"]["status"], "failed");
    assert!(!bills_dir(data.path(), "wy-legislation").join("manifest.json").exists(), "a failed repo isn't recorded");

    let run = &status(data.path())["last_run"];
    assert_eq!(run["state"], "finished");
    assert_eq!(run["failed"][0]["repo"], "wy-legislation");

    // Out of the way, the next run builds it.
    std::fs::remove_dir(bills_dir(data.path(), "wy-legislation").join("bm25.current.tmp")).unwrap();
    assert!(govbot(data.path(), &["index", "bills"]).status.success());
    assert_eq!(status(data.path())["repos"][1]["bills"]["index"], "ready");
}

#[test]
fn a_stopped_build_is_cleaned_up_and_resumed() {
    let data = common::data_folder();
    let index_root = data.path().join("index");
    // What a build killed part way leaves: a start with no finish, and a half-written folder.
    govbot::index::job::event(&index_root, "start", serde_json::json!({ "pid": 1, "jobs": 1, "repos": 2 }));
    govbot::index::job::event(&index_root, "repo-start", serde_json::json!({ "repo": "wy-legislation" }));
    let leftover = bills_dir(data.path(), "wy-legislation").join("bm25-0123456789abcdef");
    std::fs::create_dir_all(&leftover).unwrap();
    std::fs::write(leftover.join("segment-0.tmp"), b"half").unwrap();

    let run = &status(data.path())["last_run"];
    assert_eq!(run["state"], "stopped");
    assert_eq!(run["interrupted"], serde_json::json!([{ "repo": "wy-legislation", "stage": "keywords" }]));

    assert!(govbot(data.path(), &["index", "bills"]).status.success());
    assert!(!leftover.exists(), "the next build removes it");
    assert_eq!(status(data.path())["last_run"]["state"], "finished");
}

#[test]
fn jobs_change_nothing_but_the_time() {
    let without_seconds = |mut v: Value| {
        for r in v["repos"].as_array_mut().unwrap() {
            r["bm25"]["seconds"] = Value::Null;
            if r["vectors"].is_object() {
                r["vectors"]["seconds"] = Value::Null;
            }
        }
        v
    };
    let one = common::data_folder();
    let four = common::data_folder();
    let a = govbot(one.path(), &["index", "bills", "--jobs", "1"]);
    let b = govbot(four.path(), &["index", "bills", "--jobs", "4"]);
    assert_eq!(without_seconds(json(&a)), without_seconds(json(&b)));

    let out = Command::new(env!("CARGO_BIN_EXE_govbot")).env("GOVBOT_EMBEDDER", "fake")
        .args(["index", "bills", "--govbot-dir"])
        .arg(one.path())
        .env("GOVBOT_JOBS", "many")
        .output()
        .unwrap();
    assert!(stderr(&out).contains("GOVBOT_JOBS must be a number"), "{}", stderr(&out));
    assert!(stderr(&govbot(one.path(), &["index", "bills", "--jobs", "0"])).contains("at least 1"));
}
