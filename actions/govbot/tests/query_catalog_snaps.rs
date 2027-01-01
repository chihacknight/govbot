//! `govbot query catalog`: the compact bill list behind the Desktop Explorer, and its cache.
//!
//! The snapshot pins the row shape over the wy/gu mocks. The cache tests run on a temp copy
//! of the mocks made into a git repo, because the cache is keyed by HEAD: they pin that a
//! second run is served from the cache, and that a new commit, a new tag file, an edited tag
//! file, or a catalog written by another schema each rebuild it.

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

/// Runs `govbot query catalog <args>`; returns (stdout JSON or Null, stderr, exit code).
fn catalog(govbot_dir: &Path, tags_dir: &Path, args: &[&str]) -> (Value, String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["query", "catalog"])
        .args(args)
        .arg("--govbot-dir")
        .arg(govbot_dir)
        .arg("--tags-dir")
        .arg(tags_dir)
        .output()
        .expect("failed to run govbot");
    let stdout = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    (
        stdout,
        String::from_utf8_lossy(&output.stderr).to_string(),
        output.status.code().unwrap_or(-1),
    )
}

fn ok(govbot_dir: &Path, tags_dir: &Path, args: &[&str]) -> Value {
    let (out, stderr, code) = catalog(govbot_dir, tags_dir, args);
    assert_eq!(code, 0, "{stderr}");
    out
}

#[test]
fn catalog_of_the_mocks() {
    let tags = tempfile::tempdir().unwrap();
    let mocks = manifest_dir().join("mocks/govbot_data");
    // The mocks are not git checkouts, so nothing is cached and no index folder appears.
    let out = ok(&mocks, tags.path(), &["--jurisdiction", "wy,gu"]);
    insta::assert_json_snapshot!("mocks", out);
    assert!(!mocks.join("index").exists());
}

#[test]
fn session_filter_and_missing_jurisdiction() {
    let tags = tempfile::tempdir().unwrap();
    let mocks = manifest_dir().join("mocks/govbot_data");
    let out = ok(
        &mocks,
        tags.path(),
        &["--jurisdiction", "wy,il", "--session", "2026"],
    );
    let sessions: Vec<&str> = out["bills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["session"].as_str().unwrap())
        .collect();
    assert!(!sessions.is_empty());
    assert!(sessions.iter().all(|s| *s == "2026"), "{sessions:?}");
    assert_eq!(out["total"], sessions.len());
    // il was asked for and is not cloned: said so, not an empty list.
    assert!(
        out["caveats"][0]
            .as_str()
            .unwrap()
            .contains("Not cloned yet"),
        "{out}"
    );
}

#[test]
fn filters_meant_for_bills_are_refused() {
    let tags = tempfile::tempdir().unwrap();
    let (_, stderr, code) = catalog(
        &manifest_dir().join("mocks/govbot_data"),
        tags.path(),
        &["--jurisdiction", "wy", "--text", "budget"],
    );
    assert_ne!(code, 0);
    assert!(
        stderr.contains("`--text` does not apply to `query catalog`"),
        "{stderr}"
    );
}

/// A temp govbot_data holding the wy mock as a one-commit git repo.
fn git_workspace() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("repos/wy-legislation");
    copy_dir(
        &manifest_dir().join("mocks/govbot_data/repos/wy-legislation"),
        &repo_dir,
    );
    git2::Repository::init(&repo_dir).unwrap();
    commit_all(&repo_dir, "mock data");
    (tmp, repo_dir)
}

fn commit_all(repo_dir: &Path, message: &str) {
    let repo = git2::Repository::open(repo_dir).unwrap();
    let mut index = repo.index().unwrap();
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let signature = git2::Signature::now("test", "test@example.com").unwrap();
    let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        message,
        &tree,
        &parents,
    )
    .unwrap();
}

fn cache_state(out: &Value) -> String {
    out["jurisdictions"][0]["repos"][0]["cache"]
        .as_str()
        .unwrap()
        .to_string()
}

fn row<'a>(out: &'a Value, session: &str, bill: &str) -> &'a Value {
    out["bills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["session"] == session && row["bill"] == bill)
        .unwrap()
}

fn write_tag_file(tags_dir: &Path, topic: &str, contents: Value) {
    let dir = tags_dir.join(govbot::layout::state_dir("wy")).join("sessions/2025/tags");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{topic}.tag.json")), contents.to_string()).unwrap();
}

#[test]
fn cache_is_reused_until_head_or_tags_change() {
    let (tmp, repo_dir) = git_workspace();
    let tags = tempfile::tempdir().unwrap();
    let data = tmp.path();

    let first = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(cache_state(&first), "built");
    assert!(data
        .join("index/wy-legislation/bills/catalog.json")
        .is_file());

    let second = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(cache_state(&second), "hit");
    assert_eq!(first["bills"], second["bills"]);

    // A new commit (what `govbot clone`/`update` bring) rebuilds, and the rows show it.
    let metadata = repo_dir.join(govbot::layout::state_dir("wy")).join("sessions/2025/bills/HB0001/metadata.json");
    let mut bill: Value =
        serde_json::from_str(&std::fs::read_to_string(&metadata).unwrap()).unwrap();
    bill["title"] = json!("A retitled bill");
    std::fs::write(&metadata, bill.to_string()).unwrap();
    commit_all(&repo_dir, "retitle");
    let after_commit = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(cache_state(&after_commit), "built");
    assert_eq!(
        row(&after_commit, "2025", "HB0001")["title"],
        "A retitled bill"
    );
    assert_eq!(
        cache_state(&ok(data, tags.path(), &["--jurisdiction", "wy"])),
        "hit"
    );

    // A tag file appearing (HEAD unchanged) rebuilds; only scores over the threshold count.
    write_tag_file(
        tags.path(),
        "public budgets",
        json!({
            "tag_config": { "threshold": 0.5 },
            "bills": {
                "HB0001": { "score": { "final_score": 0.9 } },
                "HB0002": { "score": { "final_score": 0.2 } },
            },
        }),
    );
    let tagged = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(cache_state(&tagged), "built");
    assert_eq!(
        row(&tagged, "2025", "HB0001")["tags"],
        json!(["public budgets"])
    );
    assert!(row(&tagged, "2025", "HB0002").get("tags").is_none());
    assert_eq!(
        cache_state(&ok(data, tags.path(), &["--jurisdiction", "wy"])),
        "hit"
    );

    // Editing that tag file rebuilds too.
    write_tag_file(
        tags.path(),
        "public budgets",
        json!({
            "tag_config": { "threshold": 0.5 },
            "bills": { "HB0002": { "score": { "final_score": 0.7 } } },
        }),
    );
    let retagged = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(cache_state(&retagged), "built");
    assert!(row(&retagged, "2025", "HB0001").get("tags").is_none());
    assert_eq!(
        row(&retagged, "2025", "HB0002")["tags"],
        json!(["public budgets"])
    );
}

#[test]
fn a_catalog_from_another_schema_or_a_broken_file_is_rebuilt() {
    let (tmp, _repo_dir) = git_workspace();
    let tags = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let cache = data.join("index/wy-legislation/bills/catalog.json");

    ok(data, tags.path(), &["--jurisdiction", "wy"]);
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&cache).unwrap()).unwrap();
    saved["schema"] = json!(saved["schema"].as_u64().unwrap() + 1);
    std::fs::write(&cache, saved.to_string()).unwrap();
    assert_eq!(
        cache_state(&ok(data, tags.path(), &["--jurisdiction", "wy"])),
        "built"
    );

    std::fs::write(&cache, "{ not json").unwrap();
    assert_eq!(
        cache_state(&ok(data, tags.path(), &["--jurisdiction", "wy"])),
        "built"
    );
    assert_eq!(
        cache_state(&ok(data, tags.path(), &["--jurisdiction", "wy"])),
        "hit"
    );
}

#[test]
fn a_future_action_is_not_the_latest_and_expires_the_cache_on_its_day() {
    let (tmp, repo_dir) = git_workspace();
    let tags = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let cache = data.join("index/wy-legislation/bills/catalog.json");

    // An effective date far ahead: not the latest action, and the cache says when it lapses.
    let metadata = repo_dir.join(govbot::layout::state_dir("wy")).join("sessions/2025/bills/HB0001/metadata.json");
    let mut bill: Value =
        serde_json::from_str(&std::fs::read_to_string(&metadata).unwrap()).unwrap();
    let before = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    let latest_before = row(&before, "2025", "HB0001")["latest_action"].clone();
    bill["actions"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "description": "Effective Date", "date": "2999-07-01" }));
    std::fs::write(&metadata, bill.to_string()).unwrap();
    commit_all(&repo_dir, "effective date");

    let out = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(row(&out, "2025", "HB0001")["latest_action"], latest_before);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&cache).unwrap()).unwrap();
    assert_eq!(saved["valid_until"], "2999-07-01");

    // Once that day is past, the saved catalog is stale.
    let mut expired = saved.clone();
    expired["valid_until"] = json!("2000-01-01");
    std::fs::write(&cache, expired.to_string()).unwrap();
    assert_eq!(
        cache_state(&ok(data, tags.path(), &["--jurisdiction", "wy"])),
        "built"
    );
}

/// Review #367: several actions on the last day. The row takes the same one `query bills`
/// does (the newest timestamp, the last listed on a tie), whatever order the source lists.
#[test]
fn the_latest_action_on_a_busy_day_matches_query_bills() {
    let (tmp, repo_dir) = git_workspace();
    let tags = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let metadata = repo_dir.join(govbot::layout::state_dir("wy")).join("sessions/2025/bills/HB0001/metadata.json");
    let mut bill: Value =
        serde_json::from_str(&std::fs::read_to_string(&metadata).unwrap()).unwrap();
    // Oldest first, as most states list them; two share a timestamp.
    bill["actions"] = json!([
        { "description": "Filed", "date": "2025-04-01" },
        { "description": "First Reading", "date": "2025-04-01" },
        { "description": "Referred to Rules", "date": "2025-04-01" },
        { "description": "Earlier", "date": "2025-03-01" },
    ]);
    std::fs::write(&metadata, bill.to_string()).unwrap();
    commit_all(&repo_dir, "busy day");

    let out = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    let row = row(&out, "2025", "HB0001");
    assert_eq!(row["latest_action"], "2025-04-01");
    assert_eq!(row["latest_action_desc"], "Referred to Rules");
    assert_eq!(row["introduced"], "2025-03-01");

    let bills = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args([
            "query",
            "bills",
            "--jurisdiction",
            "wy",
            "--session",
            "2025",
            "--identifier",
            "HB0001",
            "--govbot-dir",
        ])
        .arg(data)
        .output()
        .unwrap();
    let bills: Value = serde_json::from_slice(&bills.stdout).unwrap();
    assert_eq!(
        bills["results"][0]["latest_action"]["description"],
        row["latest_action_desc"]
    );
}

/// Review #367: `govbot tag` scores part of a session. A row tells "applies", "checked and
/// does not" and "not checked" apart, and the response counts what was scored.
#[test]
fn topics_say_what_was_scored() {
    let (tmp, _repo_dir) = git_workspace();
    let tags = tempfile::tempdir().unwrap();
    let data = tmp.path();
    write_tag_file(
        tags.path(),
        "public budgets",
        json!({
            // Where the tagging computer kept its model: never shown.
            "metadata": { "model": "/home/someone/govbot_data/model.onnx", "last_run": "2026-12-13T07:47:42Z" },
            "tag_config": { "threshold": 0.5 },
            "bills": {
                "HB0001": { "score": { "final_score": 0.9 } },
                "HB0002": { "score": { "final_score": 0.2 } },
            },
            // HB0003 was scored and has no score entry; HB0004 and HB0005 were not scored.
            "scored_bills": ["HB0001", "HB0002", "HB0003"],
        }),
    );
    let out = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(
        row(&out, "2025", "HB0001")["tags"],
        json!(["public budgets"])
    );
    for bill in ["HB0002", "HB0003"] {
        let row = row(&out, "2025", bill);
        assert!(row.get("tags").is_none(), "{bill}");
        assert_eq!(
            row["tags_below_threshold"],
            json!(["public budgets"]),
            "{bill}"
        );
    }
    let unscored = row(&out, "2025", "HB0004");
    assert!(unscored.get("tags").is_none() && unscored.get("tags_below_threshold").is_none());

    // 2025 is scored in part, from its tag file; 2026 has no tag file at all. The file is
    // named relative to the tags folder: nothing of this computer's paths.
    insta::assert_json_snapshot!("topics_coverage", out["jurisdictions"][0]["topics"]);
    assert_eq!(
        out["jurisdictions"][0]["topics"],
        json!([{ "topic": "public budgets", "sessions": [
            { "session": "2025", "bills": 5, "scored": 3, "file": "country:us/state:wy/sessions/2025/tags/public budgets.tag.json" },
            { "session": "2026", "bills": 5, "scored": 0 },
        ]}])
    );
    let tags_path = tags.path().to_string_lossy().replace('\\', "/");
    assert!(!out.to_string().replace("\\\\", "/").contains(&tags_path), "no absolute path");
    assert!(!out.to_string().contains("model.onnx"), "the tagger's model path never appears");
    // Named as the repos name it on every system; on disk here (Windows: `country_us/state_wy`).
    let file = out["jurisdictions"][0]["topics"][0]["sessions"][0]["file"].as_str().unwrap();
    assert!(tags.path().join(govbot::layout::on_disk(file)).is_file(), "the file named is the one read");
    let caveats = out["caveats"].as_array().unwrap();
    assert!(
        caveats[0]
            .as_str()
            .unwrap()
            .starts_with("wy 2025: 3 of 5 bills were scored for 'public budgets'"),
        "{caveats:?}"
    );
    assert!(
        caveats[1]
            .as_str()
            .unwrap()
            .starts_with("wy 2026: 0 of 5 bills"),
        "{caveats:?}"
    );

    // A tag file written before `scored_bills`: coverage unknown, and said so.
    write_tag_file(
        tags.path(),
        "public budgets",
        json!({ "tag_config": { "threshold": 0.5 }, "bills": { "HB0001": { "score": { "final_score": 0.9 } } } }),
    );
    let old = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(
        old["jurisdictions"][0]["topics"][0]["sessions"][0]["scored"],
        Value::Null
    );
    assert!(old["caveats"][0]
        .as_str()
        .unwrap()
        .contains("before govbot recorded which bills it scored"));
}

#[test]
fn limit_is_refused() {
    let tags = tempfile::tempdir().unwrap();
    let (_, stderr, code) = catalog(
        &manifest_dir().join("mocks/govbot_data"),
        tags.path(),
        &["--jurisdiction", "wy", "--limit", "1"],
    );
    assert_ne!(code, 0);
    assert!(
        stderr.contains("`--limit` does not apply to `query catalog`"),
        "{stderr}"
    );
}

/// Review #367: the cache records the full commit, and a cached link that is not http(s)
/// (an edited file) is not trusted.
#[test]
fn the_cache_records_the_full_commit_and_rejects_a_non_web_link() {
    let (tmp, repo_dir) = git_workspace();
    let tags = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let cache = data.join("index/wy-legislation/bills/catalog.json");
    ok(data, tags.path(), &["--jurisdiction", "wy"]);

    let head = git2::Repository::open(&repo_dir)
        .unwrap()
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .id()
        .to_string();
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&cache).unwrap()).unwrap();
    assert_eq!(saved["commit"], head);
    assert_eq!(head.len(), 40);

    saved["bills"][0]["url"] = json!("javascript:alert(1)");
    std::fs::write(&cache, saved.to_string()).unwrap();
    let out = ok(data, tags.path(), &["--jurisdiction", "wy"]);
    assert_eq!(cache_state(&out), "built");
    assert!(out["bills"].as_array().unwrap().iter().all(|row| row["url"]
        .as_str()
        .is_none_or(|url| url.starts_with("http"))));
}
