//! `govbot index`: shared storage for derived indexes (bill text search, politician facts).
//!
//! [`store`] knows *what changed* since an index was last built. The bills builder
//! ([`bills::build`]) writes each repo's keyword index of bill text; people have no builder yet.

pub mod bills;
pub mod catalog;
pub mod job;
pub mod store;
pub mod votes;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// The commit a cache built from a clone's files may be keyed on: its HEAD, when the files on
/// disk are HEAD's. Where govbot writes a clone's files itself (Windows: a bare repo in `.git`,
/// `checkout`), a pull moves HEAD first and `.git/govbot-written` last, so the files are HEAD's
/// only when that marker names HEAD. While a write is under way, or after one stopped partway,
/// they are a mix of two commits: a cache made from them would keep a short read as the whole,
/// for as long as HEAD stays. `None` then (and with no HEAD): read the files, save nothing.
/// Callers check again after reading, so a write that starts meanwhile isn't saved either.
pub fn files_commit(repo_dir: &Path) -> Option<String> {
    let head = crate::query::scan::head_commit_id(repo_dir)?;
    match std::fs::read_to_string(repo_dir.join(".git").join(crate::checkout::MARKER)) {
        Ok(written) => (written.trim() == head).then_some(head),
        // Govbot's layout with no marker yet: its first write never finished.
        Err(_) if git2::Repository::open(repo_dir).is_ok_and(|r| r.is_bare()) => None,
        Err(_) => Some(head),
    }
}

use anyhow::Result;
use serde_json::{json, Value};

use store::{Diff, IndexKind, Manifest};

/// Which kinds a `govbot index <kind>` argument selects.
pub fn kinds_for(arg: &str) -> Vec<IndexKind> {
    match arg {
        "bills" => vec![IndexKind::Bills],
        "people" => vec![IndexKind::People],
        _ => vec![IndexKind::Bills, IndexKind::People],
    }
}

/// What `govbot index` does besides reporting the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Report only; write nothing (`--dry-run`).
    DryRun,
    /// Record the current inputs as built without building (`--commit-manifest`).
    CommitManifest,
    /// Build the bills index of every repo that needs it, then record the manifest.
    Build,
}

/// Report (and in [`Mode::Build`] build) every cloned repo under `repos_dir`, `jobs` repos at
/// a time (see [`job`] for the lock, the event log and stopping). Then, if `vectors` is
/// `Some(threads)`, fill in each built repo's vectors (stage 2), one repo after another, the
/// model on `threads` threads (`None`: every core); each bills row gains `vectors` (see
/// [`bills::vectors::VectorReport`]) or `vectors: {status: "failed", error}`.
///
/// `index_root` is `<govbot_data>/index`. Returns `{repos:[{repo, kind, added, changed,
/// removed}]}`, in repo order; when bills are built each bills row also has `bm25` (see
/// [`bills::build::BuildReport`]), or `bm25: {status: "failed", error}` for a repo that could
/// not be built: the others still are, and [`failed_repos`] counts them. Progress goes to stderr.
pub fn run(
    repos_dir: &Path,
    index_root: &Path,
    kinds: &[IndexKind],
    mode: Mode,
    ids: bool,
    jobs: usize,
    vectors: Option<Option<usize>>,
) -> Result<Value> {
    let repos = store::repo_folders_present(repos_dir);
    let _lock = if mode == Mode::DryRun { None } else { Some(job::take_lock(index_root)?) };
    let started = Instant::now();
    if mode == Mode::Build {
        job::event(index_root, "start", json!({ "pid": std::process::id(), "jobs": jobs, "repos": repos.len() }));
    }

    // Workers take the next repo until none are left; each result lands in its repo's slot.
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<Vec<Value>>>>> = repos.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, repos.len().max(1)) {
            let worker = || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(repo) = repos.get(i) else { break };
                let rows = index_repo(repos_dir, index_root, repo, kinds, mode, ids);
                *slots[i].lock().expect("a worker panicked") = Some(rows);
            };
            // The builder's regexes and git reads want more than a spawned thread's default stack.
            std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, worker).expect("starting a worker");
        }
    });

    let mut rows = Vec::new();
    let mut counts = BTreeMap::<String, u64>::new();
    for slot in slots {
        for row in slot.into_inner().expect("a worker panicked").expect("every repo was taken")? {
            if let Some(status) = row["bm25"]["status"].as_str() {
                *counts.entry(status.to_string()).or_default() += 1;
            }
            rows.push(row);
        }
    }
    if let (Mode::Build, Some(threads)) = (mode, vectors) {
        fill_vectors(repos_dir, index_root, &mut rows, threads);
        for row in &rows {
            if let Some(status) = row["vectors"]["status"].as_str() {
                *counts.entry(format!("vectors {status}")).or_default() += 1;
            }
        }
    }
    if mode == Mode::Build {
        job::event(index_root, "finish", json!({ "seconds": started.elapsed().as_secs_f64(), "repos": counts }));
    }
    Ok(json!({ "repos": rows }))
}

/// Stage 2 for each bills row whose keyword index is in place (see [`run`]).
fn fill_vectors(repos_dir: &Path, index_root: &Path, rows: &mut [Value], threads: Option<usize>) {
    let data_dir = repos_dir.parent().unwrap_or(repos_dir);
    let mut embedder: Option<Box<dyn bills::vectors::Embedder>> = None;
    for row in rows.iter_mut() {
        let repo = row["repo"].as_str().unwrap_or("").to_string();
        let ready = matches!(row["bm25"]["status"].as_str(), Some("built" | "current"));
        if row["kind"] != "bills" || !ready || row["bm25"]["bills"] == 0 {
            continue;
        }
        let Some(dir) = bills::build::current_dir(&store::kind_dir(index_root, &repo, IndexKind::Bills)) else { continue };
        if embedder.is_none() {
            match bills::vectors::embedder_for_build(data_dir, threads) {
                Ok(e) => embedder = Some(e),
                Err(e) => {
                    let error = format!("the embedding model could not be loaded: {e:#}");
                    eprintln!("Vectors: {error}. The keyword indexes are built and searchable.");
                    for r in rows.iter_mut().filter(|r| r["kind"] == "bills" && r["bm25"]["bills"].as_u64().unwrap_or(0) > 0) {
                        r["vectors"] = json!({ "status": "failed", "error": error });
                    }
                    job::event(index_root, "vectors-failed", json!({ "error": error }));
                    return;
                }
            }
        }
        let embedder = embedder.as_mut().expect("loaded above");
        job::event(index_root, "vectors-start", json!({ "repo": repo }));
        let started = Instant::now();
        let mut last_note = Instant::now();
        let mut first: Option<u32> = None;
        let mut progress = |done: u32, docs: u32| {
            let from = *first.get_or_insert(done);
            if last_note.elapsed().as_secs() >= 30 || done == docs {
                let rate = (done - from) as f64 / started.elapsed().as_secs_f64().max(0.001);
                let left = if rate > 0.0 { (docs - done) as f64 / rate / 60.0 } else { 0.0 };
                eprintln!("  {repo} vectors: {done} of {docs} ({:.0}%), {rate:.0}/s, about {left:.0} min left", 100.0 * done as f64 / docs.max(1) as f64);
                last_note = Instant::now();
            }
        };
        match bills::vectors::fill(&dir, embedder.as_mut(), None, &mut progress) {
            Ok(report) => {
                eprintln!("  {repo}: vectors {} ({} new, {:.0} s)", report.status, report.embedded, report.seconds);
                let report = serde_json::to_value(&report).unwrap_or_default();
                let mut fields = report.clone();
                fields["repo"] = json!(repo);
                job::event(index_root, "vectors-done", fields);
                row["vectors"] = report;
            }
            Err(e) => {
                let error = format!("{e:#}");
                eprintln!("  {repo}: vectors failed ({error})");
                job::event(index_root, "vectors-failed", json!({ "repo": repo, "error": error }));
                row["vectors"] = json!({ "status": "failed", "error": error });
            }
        }
    }
}

/// Repos whose bills index, or its vectors, failed to build in a [`run`] result.
pub fn failed_repos(result: &Value) -> Vec<String> {
    result["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["bm25"]["status"] == "failed" || r["vectors"]["status"] == "failed")
        .filter_map(|r| r["repo"].as_str().map(str::to_string))
        .collect()
}

/// One repo's rows. In [`Mode::Build`] a failure to build its bills index is a row, not an
/// error, so one bad repo doesn't stop the rest; other modes return the error.
fn index_repo(repos_dir: &Path, index_root: &Path, repo: &str, kinds: &[IndexKind], mode: Mode, ids: bool) -> Result<Vec<Value>> {
    let current = match store::current_inputs(&repos_dir.join(repo), repos_dir) {
        Ok(current) => current,
        Err(e) if mode == Mode::Build && kinds.contains(&IndexKind::Bills) => {
            return Ok(vec![failed_row(index_root, repo, &e)]);
        }
        Err(e) => return Err(e),
    };
    let mut rows = Vec::new();
    for &kind in kinds {
        let kind_dir = store::kind_dir(index_root, repo, kind);
        let old = Manifest::load(&kind_dir)?;
        let diff = Diff::between(old.as_ref(), &current);
        let mut row = json!({
            "repo": repo,
            "kind": kind.dir_name(),
            "added": if ids { json!(diff.added) } else { json!(diff.added.len()) },
            "changed": if ids { json!(diff.changed) } else { json!(diff.changed.len()) },
            "removed": if ids { json!(diff.removed) } else { json!(diff.removed.len()) },
        });
        let record = match (mode, kind) {
            (Mode::DryRun, _) => false,
            (Mode::CommitManifest, _) => true,
            (Mode::Build, IndexKind::Bills) => {
                eprintln!("Indexing bill text in {repo}...");
                job::event(index_root, "repo-start", json!({ "repo": repo }));
                match bills::build::build_repo(repos_dir, &kind_dir, repo, bills::bm25::DEFAULT_MEMORY_BUDGET) {
                    Ok(report) => {
                        eprintln!(
                            "  {repo}: {} ({} bills, {} passages, {:.1} s)",
                            report.status, report.bills, report.passages, report.seconds
                        );
                        let report = serde_json::to_value(&report)?;
                        let mut fields = report.clone();
                        fields["repo"] = json!(repo);
                        job::event(index_root, "repo-done", fields);
                        row["bm25"] = report;
                        true
                    }
                    Err(e) => {
                        row["bm25"] = failed_row(index_root, repo, &e)["bm25"].take();
                        false // not built, so not recorded: the next run tries again
                    }
                }
            }
            (Mode::Build, IndexKind::People) => false, // no builder yet
        };
        if record && (old.is_none() || !diff.is_empty()) {
            Manifest::new(kind, current.clone()).save(&kind_dir)?;
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Logs a repo whose bills index could not be built, and returns its row.
fn failed_row(index_root: &Path, repo: &str, e: &anyhow::Error) -> Value {
    let error = format!("{e:#}");
    eprintln!("  {repo}: failed ({error})");
    job::event(index_root, "repo-failed", json!({ "repo": repo, "error": error }));
    json!({ "repo": repo, "kind": "bills", "bm25": { "status": "failed", "error": error } })
}
#[cfg(test)]
mod files_commit_tests {
    use super::files_commit;

    fn commit(repo: &git2::Repository) -> String {
        let tree = repo.find_tree(repo.treebuilder(None).unwrap().write().unwrap()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "x", &tree, &[]).unwrap().to_string()
    }

    #[test]
    fn a_checkout_is_its_head() {
        let dir = tempfile::tempdir().unwrap();
        let head = commit(&git2::Repository::init(dir.path()).unwrap());
        assert_eq!(files_commit(dir.path()), Some(head));
    }

    #[test]
    fn govbots_own_layout_is_its_head_only_once_the_marker_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let head = commit(&git2::Repository::init_bare(dir.path().join(".git")).unwrap());
        assert_eq!(files_commit(dir.path()), None, "the first write never finished");
        let marker = dir.path().join(".git").join(crate::checkout::MARKER);
        std::fs::write(&marker, "0000000000000000000000000000000000000001").unwrap();
        assert_eq!(files_commit(dir.path()), None, "a write under way, or one that stopped");
        std::fs::write(&marker, format!("{head}\n")).unwrap();
        assert_eq!(files_commit(dir.path()), Some(head));
    }
}
