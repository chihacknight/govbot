//! `govbot index`: shared storage for derived indexes (bill text search, politician facts).
//!
//! [`store`] knows *what changed* since an index was last built. The bills builder
//! ([`bills::build`]) writes each repo's keyword index of bill text; people have no builder yet.

pub mod bills;
pub mod catalog;
pub mod store;

use std::path::Path;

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

/// Report (and in [`Mode::Build`] build) every cloned repo under `repos_dir`.
///
/// `index_root` is `<govbot_data>/index`. Returns `{repos:[{repo, kind, added, changed,
/// removed}]}`; when bills are built each bills row also has `bm25` (see
/// [`bills::build::BuildReport`]). Progress goes to stderr.
pub fn run(repos_dir: &Path, index_root: &Path, kinds: &[IndexKind], mode: Mode, ids: bool) -> Result<Value> {
    let mut rows = Vec::new();
    for repo in store::repo_folders_present(repos_dir) {
        let repo_dir = repos_dir.join(&repo);
        let current = store::current_inputs(&repo_dir, repos_dir)?;
        for &kind in kinds {
            let kind_dir = store::kind_dir(index_root, &repo, kind);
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
                    let report = bills::build::build_repo(repos_dir, &kind_dir, &repo, bills::bm25::DEFAULT_MEMORY_BUDGET)?;
                    eprintln!(
                        "  {repo}: {} ({} bills, {} passages, {:.1} s)",
                        report.status, report.bills, report.passages, report.seconds
                    );
                    row["bm25"] = serde_json::to_value(&report)?;
                    true // reached only when the build succeeded
                }
                (Mode::Build, IndexKind::People) => false, // no builder yet
            };
            if record && (old.is_none() || !diff.is_empty()) {
                Manifest::new(kind, current.clone()).save(&kind_dir)?;
            }
            rows.push(row);
        }
    }
    Ok(json!({ "repos": rows }))
}
