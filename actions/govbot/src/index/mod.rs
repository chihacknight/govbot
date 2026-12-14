//! `govbot index`: shared storage for derived indexes (bill vectors, politician facts).
//!
//! This module only knows *what changed* since an index was last built (see [`store`]).
//! The builders that turn changed bills into index entries land in follow-up PRs.

pub mod catalog;
pub mod votes;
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

/// Compute (and optionally commit) the diff for every cloned repo under `repos_dir`.
///
/// `index_root` is `<govbot_data>/index`. Returns `{repos:[{repo, kind, added, changed, removed}]}`.
pub fn run(
    repos_dir: &Path,
    index_root: &Path,
    kinds: &[IndexKind],
    commit_manifest: bool,
    ids: bool,
) -> Result<Value> {
    let mut rows = Vec::new();
    for repo in store::repo_folders_present(repos_dir) {
        let repo_dir = repos_dir.join(&repo);
        let current = store::current_inputs(&repo_dir, repos_dir)?;
        for &kind in kinds {
            let kind_dir = store::kind_dir(index_root, &repo, kind);
            let old = Manifest::load(&kind_dir)?;
            let diff = Diff::between(old.as_ref(), &current);
            if commit_manifest && (old.is_none() || !diff.is_empty()) {
                Manifest::new(kind, current.clone()).save(&kind_dir)?;
            }
            rows.push(json!({
                "repo": repo,
                "kind": kind.dir_name(),
                "added": if ids { json!(diff.added) } else { json!(diff.added.len()) },
                "changed": if ids { json!(diff.changed) } else { json!(diff.changed.len()) },
                "removed": if ids { json!(diff.removed) } else { json!(diff.removed.len()) },
            }));
        }
    }
    Ok(json!({ "repos": rows }))
}
