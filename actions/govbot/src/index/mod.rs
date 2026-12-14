//! `govbot index`: shared storage for derived indexes (bill vectors, politician facts).
//!
//! This module only knows *what changed* since an index was last built (see [`store`]).
//! The builders that turn changed bills into index entries land in follow-up PRs.

pub mod catalog;
pub mod votes;
pub mod store;

use std::path::Path;

/// The commit a cache built from a clone's files may be keyed on: its HEAD, when the files on
/// disk are HEAD's. Where govbot writes a clone's files itself (Windows: a bare repo in `.git`,
/// `checkout`), a pull moves HEAD first and `.git/govbot-written` last, so the files are HEAD's
/// only when that marker names HEAD. While a write is under way, or after one stopped partway,
/// they are a mix of two commits: a cache made from them would keep a short read as the whole,
/// for as long as HEAD stays. `None` then (and with no HEAD): read the files, save nothing.
/// Callers check again after reading, so a write that starts meanwhile isn't saved either.
pub fn files_commit(repo_dir: &Path) -> Option<String> {
    // Any platform: a pull or clone is writing the files, or was stopped while it did.
    if repo_dir.join(".git").join(crate::checkout::WRITING).exists() {
        return None;
    }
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
        assert_eq!(files_commit(dir.path()), Some(head.clone()));
        // A pull or clone writing the files, or stopped while it did (`checkout::WRITING`).
        let writing = dir.path().join(".git").join(crate::checkout::WRITING);
        std::fs::write(&writing, "1").unwrap();
        assert_eq!(files_commit(dir.path()), None);
        std::fs::remove_file(&writing).unwrap();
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
