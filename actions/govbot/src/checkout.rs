//! Writing a data repo's files ourselves, on Windows (see `layout`).
//!
//! The data repos are full of `:` in file names (`country:us/state:wy/...`), which Windows
//! can't hold, so git can't check them out there. Instead the clone is bare, in
//! `<folder>/.git`, and govbot writes HEAD's files into `<folder>` itself, every name through
//! `layout::on_disk`. A pull writes only what changed. Symlinks (the old layout's
//! `sessions/<s>/logs`, which readers skip anyway) and submodules are left out. Files are
//! written byte for byte: no line-ending conversion.

use crate::error::{Error, Result};
use crate::layout::on_disk;
use git2::{FileMode, Oid, Repository, Tree, TreeWalkMode, TreeWalkResult};
use std::path::{Path, PathBuf};

/// The folder the files go in: the one holding `.git`.
fn workdir(repo: &Repository) -> Result<PathBuf> {
    repo.path()
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| Error::Path(format!("no folder around {}", repo.path().display())))
}

/// Where a path inside the repo goes on disk.
fn disk_path(workdir: &Path, repo_path: &Path) -> PathBuf {
    let mut out = workdir.to_path_buf();
    for part in repo_path.iter() {
        out.push(on_disk(&part.to_string_lossy()));
    }
    out
}

fn write_blob(repo: &Repository, workdir: &Path, repo_path: &Path, id: Oid) -> Result<()> {
    let path = disk_path(workdir, repo_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, repo.find_blob(id)?.content())
        .map_err(|e| Error::Path(format!("could not write {}: {e}", path.display())))
}

/// Remove a file, then any folders it leaves empty (up to the repo folder).
fn remove(workdir: &Path, repo_path: &Path) -> Result<()> {
    let path = disk_path(workdir, repo_path);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == workdir || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
    Ok(())
}

/// Only regular files are written: not symlinks, submodules or folders.
fn is_file(mode: FileMode) -> bool {
    matches!(mode, FileMode::Blob | FileMode::BlobExecutable)
}

/// Write every file of `tree`.
fn write_all(repo: &Repository, workdir: &Path, tree: &Tree) -> Result<()> {
    let mut failed = None;
    tree.walk(TreeWalkMode::PreOrder, |dir, entry| {
        let mode = entry.filemode();
        if mode == i32::from(FileMode::Blob) || mode == i32::from(FileMode::BlobExecutable) {
            let path = Path::new(dir).join(entry.name().unwrap_or_default());
            if let Err(e) = write_blob(repo, workdir, &path, entry.id()) {
                failed = Some(e);
                return TreeWalkResult::Abort;
            }
        }
        TreeWalkResult::Ok
    })?;
    failed.map_or(Ok(()), Err)
}

/// Make the files on disk match HEAD. `from` is the commit they match now: only the
/// difference is written. `None` writes everything (a fresh clone).
pub fn write_head(repo: &Repository, from: Option<Oid>) -> Result<()> {
    let workdir = workdir(repo)?;
    let new = repo.head()?.peel_to_tree()?;
    let Some(from) = from else {
        return write_all(repo, &workdir, &new);
    };
    let old = repo.find_commit(from)?.tree()?;
    let diff = repo.diff_tree_to_tree(Some(&old), Some(&new), None)?;
    for delta in diff.deltas() {
        let (before, after) = (delta.old_file(), delta.new_file());
        let rewritten = before.path() == after.path() && is_file(after.mode());
        if let (Some(path), false) = (before.path(), rewritten) {
            if is_file(before.mode()) {
                remove(&workdir, path)?;
            }
        }
        if let Some(path) = after.path() {
            if is_file(after.mode()) {
                write_blob(repo, &workdir, path, after.id())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare repo in `<tmp>/repo/.git`, like a Windows-layout clone.
    fn bare() -> (tempfile::TempDir, Repository) {
        let tmp = tempfile::tempdir().unwrap();
        // libgit2 makes only the last folder on Windows.
        std::fs::create_dir_all(tmp.path().join("repo")).unwrap();
        let repo = Repository::init_bare(tmp.path().join("repo").join(".git")).unwrap();
        (tmp, repo)
    }

    /// Commit these files (path, contents) on top of HEAD, replacing its tree.
    fn commit(repo: &Repository, files: &[(&str, &str)], links: &[(&str, &str)]) -> Oid {
        let mut index = git2::Index::new().unwrap();
        let mut add = |path: &str, data: &str, mode: u32| {
            let id = repo.blob(data.as_bytes()).unwrap();
            let entry = git2::IndexEntry {
                ctime: git2::IndexTime::new(0, 0),
                mtime: git2::IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode,
                uid: 0,
                gid: 0,
                file_size: data.len() as u32,
                id,
                flags: path.len() as u16,
                flags_extended: 0,
                path: path.as_bytes().to_vec(),
            };
            index.add(&entry).unwrap();
        };
        for (path, data) in files {
            add(path, data, 0o100644);
        }
        for (path, target) in links {
            add(path, target, 0o120000);
        }
        let tree = repo.find_tree(index.write_tree_to(repo).unwrap()).unwrap();
        let sig = git2::Signature::now("t", "t@example.org").unwrap();
        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, "c", &tree, &parents).unwrap()
    }

    fn read(tmp: &tempfile::TempDir, path: &str) -> Option<String> {
        let path = on_disk(path);
        std::fs::read_to_string(tmp.path().join("repo").join(path)).ok()
    }

    #[test]
    fn a_clone_writes_every_file_and_skips_symlinks() {
        let (tmp, repo) = bare();
        commit(
            &repo,
            &[
                ("README.md", "hi\r\n"),
                ("country:us/state:wy/sessions/2025/bills/HB1/metadata.json", "{}"),
            ],
            &[("country:us/state:wy/sessions/2025/logs/HB1-a.json", "../bills/HB1/logs/a.json")],
        );
        write_head(&repo, None).unwrap();
        assert_eq!(read(&tmp, "README.md").as_deref(), Some("hi\r\n"), "bytes as they are");
        assert_eq!(read(&tmp, "country:us/state:wy/sessions/2025/bills/HB1/metadata.json").as_deref(), Some("{}"));
        assert!(!tmp
            .path()
            .join("repo")
            .join(crate::layout::state_dir("wy"))
            .join("sessions/2025/logs")
            .exists());
    }

    #[test]
    fn a_pull_writes_only_the_difference() {
        let (tmp, repo) = bare();
        let first = commit(
            &repo,
            &[
                ("country:us/state:wy/a.json", "1"),
                ("country:us/state:wy/gone/b.json", "2"),
                ("country:us/state:wy/same.json", "3"),
            ],
            &[],
        );
        write_head(&repo, None).unwrap();
        // A file govbot didn't write and git doesn't know: a pull leaves it alone.
        let own = tmp.path().join("repo").join(crate::layout::state_dir("wy")).join("mine.txt");
        std::fs::write(&own, "x").unwrap();

        commit(
            &repo,
            &[
                ("country:us/state:wy/a.json", "1 changed"),
                ("country:us/state:wy/same.json", "3"),
                ("country:us/state:wy/new/c.json", "4"),
            ],
            &[],
        );
        write_head(&repo, Some(first)).unwrap();
        assert_eq!(read(&tmp, "country:us/state:wy/a.json").as_deref(), Some("1 changed"));
        assert_eq!(read(&tmp, "country:us/state:wy/same.json").as_deref(), Some("3"));
        assert_eq!(read(&tmp, "country:us/state:wy/new/c.json").as_deref(), Some("4"));
        assert_eq!(read(&tmp, "country:us/state:wy/gone/b.json"), None);
        let gone = tmp.path().join("repo").join(crate::layout::state_dir("wy")).join("gone");
        assert!(!gone.exists(), "an emptied folder goes too");
        assert!(own.exists());
    }
}
