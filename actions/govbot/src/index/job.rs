//! The `govbot index` job: one at a time, several repos at once, safe to stop, and reported.
//!
//! Building is its own job, apart from `govbot clone`: Desktop starts it after a download, a
//! person runs `govbot index bills`, and either can stop it at any moment.
//!
//! - **One at a time.** A build (or `--commit-manifest`) holds `<data>/index/index.lock`, so a
//!   second one stops at once with a message instead of racing the first.
//! - **Safe to stop.** Kill it whenever: a repo's new index goes live only when complete (see
//!   `bills::build`), and its manifest is recorded only after that. A stopped run leaves at most
//!   an unused folder, removed by the next build. **Resuming** is running it again: repos already
//!   current are skipped in a moment.
//! - **Reported.** Each build appends to `<data>/index/events.jsonl` (`start`, `repo-start`,
//!   `repo-done`, `repo-failed`, `finish`). `govbot index status` reads it with the indexes
//!   themselves: whether a build is running, how far the last one got, whether it finished or was
//!   stopped, and each repo's index.
//! - **Sized to the machine.** `--jobs N` (or `GOVBOT_JOBS`) repos are built at once, each in
//!   about [`JOB_BYTES`] of memory. The default is one per core, as many as half the free memory
//!   allows, at most [`MAX_DEFAULT_JOBS`]: a Raspberry Pi gets one or two, a workstation four.
//!   To keep a machine responsive, start the job at low priority (`nice govbot index bills`;
//!   Desktop starts it that way).

use std::fs::{self, File};
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use super::bills::build::index_state;
use super::store::{self, IndexKind};
use crate::contribute_daemon::append_event;

const LOCK: &str = "index.lock";
/// About the most memory one repo's build uses (measured Dec 2026: ~104 MB for one job, ~55 MB
/// more per extra job).
pub const JOB_BYTES: u64 = 128 << 20;
/// More repos at once than this gains little: a big state's build is one long repo, and the
/// rest wait on the disk.
pub const MAX_DEFAULT_JOBS: usize = 4;

/// Holds the index lock for `index_root`; fails if another build holds it. Tried a few times,
/// because `status` holds it for an instant to see whether it is free.
pub fn take_lock(index_root: &Path) -> Result<File> {
    fs::create_dir_all(index_root)?;
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(index_root.join(LOCK))?;
    for attempt in 0..4 {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(fs::TryLockError::WouldBlock) if attempt < 3 => std::thread::sleep(Duration::from_millis(500)),
            Err(fs::TryLockError::WouldBlock) => bail!(
                "another `govbot index` is already running for {}. Wait for it, or stop it; `govbot index status` shows its progress.",
                index_root.display()
            ),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    unreachable!("the last attempt returns")
}

/// Whether a build holds the lock right now.
pub fn running(index_root: &Path) -> bool {
    match fs::OpenOptions::new().write(true).open(index_root.join(LOCK)) {
        Ok(f) => matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

/// Appends one line to `<index_root>/events.jsonl` (best effort, like every event).
pub fn event(index_root: &Path, kind: &str, fields: Value) {
    let _ = fs::create_dir_all(index_root);
    append_event(index_root, kind, fields);
}

/// How many repos to build at once: `flag`, else `GOVBOT_JOBS`, else [`default_jobs`].
pub fn jobs(flag: Option<usize>) -> Result<usize> {
    let n = match (flag, std::env::var("GOVBOT_JOBS")) {
        (Some(n), _) => n,
        (None, Ok(v)) => v.trim().parse().with_context(|| format!("GOVBOT_JOBS must be a number, not {v:?}"))?,
        (None, Err(_)) => return Ok(default_jobs()),
    };
    if n == 0 {
        bail!("--jobs (or GOVBOT_JOBS) must be at least 1");
    }
    Ok(n)
}

/// See the module docs.
pub fn default_jobs() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let by_memory = available_memory().map_or(usize::MAX, |bytes| (bytes / 2 / JOB_BYTES).max(1) as usize);
    cores.min(by_memory).clamp(1, MAX_DEFAULT_JOBS)
}

/// Memory the system can give without swapping, where that is cheap to know (Linux, which a
/// Raspberry Pi runs). Elsewhere `None`: Macs and Windows desktops have room for the default.
fn available_memory() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb * 1024)
}

/// `govbot index status`: the build in progress or the last one, and each repo's bills index.
pub fn status(repos_dir: &Path, index_root: &Path) -> Value {
    let repos: Vec<Value> = store::repo_folders_present(repos_dir)
        .into_iter()
        .map(|repo| {
            let state = index_state(&repos_dir.join(&repo), &store::kind_dir(index_root, &repo, IndexKind::Bills));
            // The locale code (`il` for il-104th), so a reader can group repos by jurisdiction.
            let jurisdiction = crate::locale_generated::locale_for_folder(&repo);
            json!({ "repo": repo, "jurisdiction": jurisdiction, "bills": state.row(&repo) })
        })
        .collect();
    json!({
        "running": running(index_root),
        "last_run": last_run(index_root),
        "repos": repos,
        "events": index_root.join("events.jsonl"),
    })
}

/// The last build, read back from the event log; `null` if there never was one.
fn last_run(index_root: &Path) -> Value {
    let text = ["events.jsonl.1", "events.jsonl"]
        .iter()
        .filter_map(|n| fs::read_to_string(index_root.join(n)).ok())
        .collect::<Vec<_>>()
        .join("\n");
    let events: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let Some(start) = events.iter().rposition(|e| e["event"] == "start") else { return Value::Null };
    let run = &events[start..];

    // Repos part way through a stage: (repo, "keywords" or "vectors").
    let mut in_progress: Vec<(&str, &str)> = Vec::new();
    let (mut done, mut failed) = (0u64, Vec::new());
    let mut finish = None;
    for e in run {
        let repo = e["repo"].as_str().unwrap_or("");
        let stage = if e["event"].as_str().is_some_and(|k| k.starts_with("vectors")) { "vectors" } else { "keywords" };
        match e["event"].as_str() {
            Some("repo-start" | "vectors-start") => in_progress.push((repo, stage)),
            Some("repo-done") => {
                done += 1;
                in_progress.retain(|p| *p != (repo, stage));
            }
            Some("vectors-done") => in_progress.retain(|p| *p != (repo, stage)),
            Some("repo-failed" | "vectors-failed") => {
                failed.push(json!({ "repo": repo, "stage": stage, "error": e["error"] }));
                in_progress.retain(|p| *p != (repo, stage));
            }
            Some("finish") => finish = Some(e),
            _ => {}
        }
    }
    let in_progress: Vec<Value> = in_progress.iter().map(|(repo, stage)| json!({ "repo": repo, "stage": stage })).collect();
    let state = match finish {
        Some(_) => "finished",
        None if running(index_root) => "running",
        None => "stopped",
    };
    let started_at = run[0]["at"].as_str().and_then(|s| s.parse::<DateTime<Utc>>().ok());
    json!({
        "state": state,
        "started_at": started_at,
        "finished_at": finish.map(|f| &f["at"]),
        "pid": run[0]["pid"],
        "jobs": run[0]["jobs"],
        "repos_total": run[0]["repos"],
        "repos_done": done,
        // A stopped run's unfinished repos are rebuilt by the next one.
        "in_progress": if state == "running" { json!(in_progress) } else { json!([]) },
        "interrupted": if state == "stopped" { json!(in_progress) } else { json!([]) },
        "failed": failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_build_at_a_time() {
        let d = tempfile::tempdir().unwrap();
        assert!(!running(d.path()));
        let held = take_lock(d.path()).unwrap();
        assert!(running(d.path()));
        let err = take_lock(d.path()).unwrap_err().to_string();
        assert!(err.contains("already running"), "{err}");
        drop(held);
        assert!(!running(d.path()));
        take_lock(d.path()).unwrap();
    }

    #[test]
    fn reads_the_last_run_back() {
        let d = tempfile::tempdir().unwrap();
        assert!(last_run(d.path()).is_null());

        // An older finished run, then one stopped part way through its second repo.
        event(d.path(), "start", json!({ "pid": 1, "jobs": 2, "repos": 1 }));
        event(d.path(), "finish", json!({}));
        event(d.path(), "start", json!({ "pid": 7, "jobs": 2, "repos": 3 }));
        event(d.path(), "repo-start", json!({ "repo": "il-104th" }));
        event(d.path(), "repo-start", json!({ "repo": "wy-2026" }));
        event(d.path(), "repo-done", json!({ "repo": "wy-2026", "status": "built" }));
        event(d.path(), "repo-start", json!({ "repo": "usa-legislation" }));
        event(d.path(), "repo-failed", json!({ "repo": "usa-legislation", "error": "disk full" }));
        let run = last_run(d.path());
        assert_eq!(run["state"], "stopped");
        assert_eq!((run["pid"].as_u64(), run["repos_total"].as_u64(), run["repos_done"].as_u64()), (Some(7), Some(3), Some(1)));
        assert_eq!(run["interrupted"], json!([{ "repo": "il-104th", "stage": "keywords" }]));
        assert_eq!(run["failed"], json!([{ "repo": "usa-legislation", "stage": "keywords", "error": "disk full" }]));

        // While a build holds the lock, the same events read as running.
        let _held = take_lock(d.path()).unwrap();
        let run = last_run(d.path());
        assert_eq!(run["state"], "running");
        assert_eq!(run["in_progress"], json!([{ "repo": "il-104th", "stage": "keywords" }]));

        // A repo then in its vector stage.
        drop(_held);
        event(d.path(), "repo-done", json!({ "repo": "il-104th" }));
        event(d.path(), "vectors-start", json!({ "repo": "il-104th" }));
        assert_eq!(last_run(d.path())["interrupted"], json!([{ "repo": "il-104th", "stage": "vectors" }]));
    }

    #[test]
    fn jobs_come_from_the_flag_then_the_environment() {
        assert_eq!(jobs(Some(3)).unwrap(), 3);
        assert!(jobs(Some(0)).is_err());
        let d = default_jobs();
        assert!((1..=MAX_DEFAULT_JOBS).contains(&d), "{d}");
    }
}
