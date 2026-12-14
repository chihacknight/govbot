//! Writing a data repo's files ourselves, on Windows (see `layout`).
//!
//! The data repos are full of `:` in file names (`country:us/state:wy/...`), which Windows
//! can't hold, so git can't check them out there. Instead the clone is bare, in
//! `<folder>/.git`, and govbot writes HEAD's files into `<folder>` itself, every name through
//! `layout::on_disk`. Symlinks (the old layout's `sessions/<s>/logs`, which readers skip
//! anyway) and submodules are left out. Files are written byte for byte: no line-ending
//! conversion.
//!
//! git's own checkout refuses names that reach outside the folder or into `.git`; so does
//! this, part by part (`check_part`), and also device names: any of those fails the write.
//! A name Windows merely can't hold (`?`, a trailing dot) and a second file that would be
//! the same file there (`HCONRES14` / `HConRes14`) are left out, with one warning, and listed
//! in `.git/govbot-skipped` (`skipped`). `.git/govbot-written` records the commit the files
//! match, so a pull writes only the difference and a write that stopped partway is redone.

use crate::error::{Error, Result};
use crate::layout::on_disk;
use git2::{FileMode, Oid, Repository, Tree, TreeWalkMode, TreeWalkResult};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// In `.git`: the commit the files on disk match, written after they all are.
pub(crate) const MARKER: &str = "govbot-written";

/// In `.git`, on every platform: a write of the files has begun and not finished. Made before a
/// pull or clone moves HEAD or writes a file, removed once the checkout is done; left behind by
/// one that was stopped, until the next `govbot clone`/`update` writes the files again. Readers
/// that cache what they read (`index::files_commit`) don't, while it is there.
pub(crate) const WRITING: &str = "govbot-writing";

/// Marks a write of `repo`'s files as begun (see [`WRITING`]).
pub fn begin_write(repo: &Repository) -> Result<()> {
    std::fs::write(repo.path().join(WRITING), format!("{}\n", std::process::id()))?;
    Ok(())
}

/// Marks it finished.
pub fn end_write(repo: &Repository) -> Result<()> {
    match std::fs::remove_file(repo.path().join(WRITING)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Whether a write of `repo`'s files began and never finished.
pub fn write_unfinished(repo: &Repository) -> bool {
    repo.path().join(WRITING).exists()
}

/// The folder the files go in: the one holding `.git`.
fn workdir(repo: &Repository) -> Result<PathBuf> {
    repo.path()
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| Error::Path(format!("no folder around {}", repo.path().display())))
}

/// The commit whose files govbot last wrote in full, if any.
pub fn written(repo: &Repository) -> Option<Oid> {
    let text = std::fs::read_to_string(repo.path().join(MARKER)).ok()?;
    Oid::from_str(text.trim()).ok()
}

/// Whether this clone is govbot's Windows layout: bare, with files govbot wrote.
pub fn is_windows_layout(repo: &Repository) -> bool {
    repo.is_bare() && written(repo).is_some()
}

/// Why a path in the repo isn't written.
enum Refusal {
    /// Could reach outside the folder, into `.git`, or a device: the whole write fails.
    Unsafe(String),
    /// A name Windows can't hold: the file is skipped, and listed in `.git/govbot-skipped`.
    Skip(String),
}

/// Whether one part of a path in the repo can be a file or folder name here.
fn check_part(part: &str) -> std::result::Result<(), Refusal> {
    let unsafe_ = |why: &str| Err(Refusal::Unsafe(why.to_string()));
    if part.is_empty() || part == "." || part == ".." {
        return unsafe_("has an empty, . or .. part");
    }
    if part.contains(['/', '\\']) {
        return unsafe_("has a \\ in a name");
    }
    let lower = part.to_ascii_lowercase();
    if lower.trim_end_matches(['.', ' ']) == ".git" || lower.starts_with("git~") {
        return unsafe_("names git's own folder");
    }
    let name = on_disk(part);
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if device {
        return unsafe_("has a name Windows keeps for devices (CON, NUL, COM1, ...)");
    }
    let mut parts = Path::new(&name).components();
    if !matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) {
        return unsafe_("has a name that isn't a plain file name");
    }
    if part.ends_with(['.', ' ']) {
        return Err(Refusal::Skip("a name ending in a dot or space, which Windows drops".into()));
    }
    if name.chars().any(|c| c.is_control() || "<>\"|?*".contains(c)) {
        return Err(Refusal::Skip("a character Windows doesn't allow in file names".into()));
    }
    Ok(())
}

/// Where a path in the repo (`/`-separated, as git stores it) goes on disk, or why it doesn't.
fn disk_path(workdir: &Path, repo_path: &str) -> std::result::Result<PathBuf, Refusal> {
    let mut out = workdir.to_path_buf();
    for part in repo_path.split('/') {
        check_part(part).map_err(|r| match r {
            Refusal::Unsafe(why) => Refusal::Unsafe(format!("can't write {repo_path:?}: it {why}")),
            skip => skip,
        })?;
        out.push(on_disk(part));
    }
    inside(workdir, &out).map_err(|e| Refusal::Unsafe(e.to_string()))?;
    Ok(out)
}

fn inside(workdir: &Path, path: &Path) -> Result<()> {
    if path.starts_with(workdir) && path != workdir {
        Ok(())
    } else {
        Err(Error::Path(format!("{} is outside {}", path.display(), workdir.display())))
    }
}

fn write_blob(repo: &Repository, workdir: &Path, path: &Path, id: Oid) -> Result<()> {
    inside(workdir, path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, repo.find_blob(id)?.content())
        .map_err(|e| Error::Path(format!("could not write {}: {e}", path.display())))
}

/// Remove a file, then any folders it leaves empty, up to (not including) the repo folder.
fn remove(workdir: &Path, path: &Path) -> Result<()> {
    inside(workdir, path)?;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == workdir || !d.starts_with(workdir) || std::fs::remove_dir(d).is_err() {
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

/// What to write for a tree: every file, by its path in the repo, with where it goes on
/// disk; and the files left out, with why. Fails on an unsafe name. A name Windows can't hold
/// is left out, and so is a file that would be the same file on disk as one already kept
/// (Windows names ignore case, and `:` is `_`).
struct Plan {
    files: HashMap<String, (PathBuf, Oid)>,
    skipped: Vec<(String, String)>,
}

fn plan(workdir: &Path, tree: &Tree) -> Result<Plan> {
    let mut files = HashMap::new();
    let mut skipped = Vec::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut failed = None;
    tree.walk(TreeWalkMode::PreOrder, |dir, entry| {
        let file = entry.filemode() == i32::from(FileMode::Blob)
            || entry.filemode() == i32::from(FileMode::BlobExecutable);
        if !file {
            return TreeWalkResult::Ok;
        }
        let repo_path = format!("{dir}{}", String::from_utf8_lossy(entry.name_bytes()));
        let disk = match disk_path(workdir, &repo_path) {
            Ok(disk) => disk,
            Err(Refusal::Unsafe(why)) => {
                failed = Some(Error::Path(why));
                return TreeWalkResult::Abort;
            }
            Err(Refusal::Skip(why)) => {
                skipped.push((repo_path, why));
                return TreeWalkResult::Ok;
            }
        };
        let key = disk.to_string_lossy().to_lowercase();
        if let Some(other) = seen.get(&key) {
            skipped.push((repo_path, format!("the same file on Windows as {other}")));
            return TreeWalkResult::Ok;
        }
        seen.insert(key, repo_path.clone());
        files.insert(repo_path, (disk, entry.id()));
        TreeWalkResult::Ok
    })?;
    match failed {
        Some(e) => Err(e),
        None => Ok(Plan { files, skipped }),
    }
}

/// In `.git`: the files of HEAD that aren't on disk on Windows, one `path<TAB>why` per line.
const SKIPPED: &str = "govbot-skipped";

fn skipped_in(repo: &Repository) -> Vec<String> {
    repo.path().parent().map(skipped).unwrap_or_default()
}

/// The files of a clone's HEAD that govbot left off the disk (names Windows can't hold, or
/// two names that are one file there), as paths in the repo. Empty off Windows.
pub fn skipped(repo_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(repo_dir.join(".git").join(SKIPPED))
        .map(|text| text.lines().filter_map(|l| l.split('\t').next()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Tell the user, once per run and repo, that some of a clone's files aren't on disk (Windows
/// only; elsewhere the list never exists). `query` and `logs` call it for each repo they read,
/// so a count that looks short says why.
pub fn note_skipped(repo_dir: &Path) {
    use std::sync::{Mutex, OnceLock};
    static NOTED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let first = NOTED.get_or_init(Default::default).lock().is_ok_and(|mut n| n.insert(repo_dir.to_path_buf()));
    if !first {
        return;
    }
    let n = skipped(repo_dir).len();
    if n > 0 {
        let name = repo_dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        eprintln!(
            "note: {n} file(s) of {name} aren't on disk on Windows (names it can't hold); \
             they are listed in {:?}",
            repo_dir.join(".git").join(SKIPPED)
        );
    }
}

fn record_skipped(repo: &Repository, skipped: &[(String, String)]) -> Result<()> {
    let path = repo.path().join(SKIPPED);
    if skipped.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => return Ok(()),
        }
    }
    let mut text = String::new();
    for (p, why) in skipped {
        text.push_str(&format!("{p}\t{why}\n"));
    }
    std::fs::write(&path, text)?;
    let folder = repo.path().parent().map(|p| p.display().to_string()).unwrap_or_default();
    // Bill attachments (`bills/<id>/files/...`) are only read by the pipeline's text
    // extraction, so leaving them out costs a Windows user nothing; anything else might.
    let (attachments, other): (Vec<_>, Vec<_>) = skipped.iter().partition(|(p, _)| p.contains("/files/"));
    if let Some((example, _)) = attachments.first() {
        eprintln!(
            "⚠️  {} bill attachment(s) in {folder:?} have names Windows can't hold, so they aren't on disk (e.g. {example:?}). Nothing in govbot reads them, and the bills' links to the source documents still work. The list is in .git/{SKIPPED}.",
            attachments.len()
        );
    }
    if let Some((example, why)) = other.first() {
        eprintln!(
            "⚠️  {} file(s) in {folder:?} aren't on disk on Windows, e.g. {example:?} ({why}). The list is in .git/{SKIPPED}.",
            other.len()
        );
    }
    Ok(())
}

/// Remove everything in the repo folder but `.git`, before writing a tree in full.
fn clear(workdir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(workdir)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Make the files on disk match HEAD. If they matched an earlier commit (the marker), only
/// the difference is written: every removal first, then every write, so a file renamed to
/// one Windows sees as the same (`hb1` to `HB1`) survives. Otherwise the folder is cleared
/// and every file written. The marker moves to HEAD once all of it is done.
pub fn write_head(repo: &Repository) -> Result<()> {
    let workdir = workdir(repo)?;
    let head = repo.head()?.peel_to_commit()?;
    let from = written(repo);
    if from == Some(head.id()) {
        return Ok(());
    }
    let new = head.tree()?;
    let Plan { files, skipped } = plan(&workdir, &new)?;
    // Disk paths the new tree writes: a removal must not take one of these with it (a file
    // left out for a clash shares its disk path with the one kept).
    let kept: HashSet<String> = files.values().map(|(d, _)| d.to_string_lossy().to_lowercase()).collect();
    let old = from.and_then(|id| repo.find_commit(id).ok()).and_then(|c| c.tree().ok());

    match old {
        Some(old) => {
            let diff = repo.diff_tree_to_tree(Some(&old), Some(&new), None)?;
            let mut removals = Vec::new();
            // Files left out last time that this tree can hold (the other half of a clash
            // went away or changed) are written even if the diff doesn't touch them.
            let mut writes: HashSet<String> = skipped_in(repo).into_iter().filter(|p| files.contains_key(p)).collect();
            for delta in diff.deltas() {
                let (before, after) = (delta.old_file(), delta.new_file());
                let path = |f: &git2::DiffFile| f.path_bytes().map(|b| String::from_utf8_lossy(b).into_owned());
                let (before_path, after_path) = (path(&before), path(&after));
                if let Some(p) = &after_path {
                    if is_file(after.mode()) {
                        writes.insert(p.clone());
                    }
                }
                let rewritten = before_path == after_path && is_file(after.mode());
                if let (Some(p), false) = (before_path, rewritten) {
                    // A name that can't be written never was, so there is nothing to remove.
                    if is_file(before.mode()) {
                        if let Ok(disk) = disk_path(&workdir, &p) {
                            if !kept.contains(&disk.to_string_lossy().to_lowercase()) {
                                removals.push(disk);
                            }
                        }
                    }
                }
            }
            for disk in &removals {
                remove(&workdir, disk)?;
            }
            for p in &writes {
                // A file left out isn't in `files`.
                if let Some((disk, id)) = files.get(p) {
                    write_blob(repo, &workdir, disk, *id)?;
                }
            }
        }
        None => {
            let _ = std::fs::remove_file(repo.path().join(MARKER));
            clear(&workdir)?;
            for (disk, id) in files.values() {
                write_blob(repo, &workdir, disk, *id)?;
            }
        }
    }
    record_skipped(repo, &skipped)?;
    std::fs::write(repo.path().join(MARKER), head.id().to_string())?;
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
        write_head(&repo).unwrap();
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
        commit(
            &repo,
            &[
                ("country:us/state:wy/a.json", "1"),
                ("country:us/state:wy/gone/b.json", "2"),
                ("country:us/state:wy/same.json", "3"),
            ],
            &[],
        );
        write_head(&repo).unwrap();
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
        write_head(&repo).unwrap();
        assert_eq!(read(&tmp, "country:us/state:wy/a.json").as_deref(), Some("1 changed"));
        assert_eq!(read(&tmp, "country:us/state:wy/same.json").as_deref(), Some("3"));
        assert_eq!(read(&tmp, "country:us/state:wy/new/c.json").as_deref(), Some("4"));
        assert_eq!(read(&tmp, "country:us/state:wy/gone/b.json"), None);
        let gone = tmp.path().join("repo").join(crate::layout::state_dir("wy")).join("gone");
        assert!(!gone.exists(), "an emptied folder goes too");
        assert!(own.exists());
    }

    fn blob(repo: &Repository, data: &str) -> Oid {
        repo.blob(data.as_bytes()).unwrap()
    }

    /// A tree written as raw bytes, so it can hold names git's own tools refuse but a pushed
    /// repo can still contain. Entries must be in git's order.
    fn raw_tree(repo: &Repository, entries: &[(&str, &[u8], Oid)]) -> Oid {
        let mut bytes = Vec::new();
        for (mode, name, id) in entries {
            bytes.extend_from_slice(mode.as_bytes());
            bytes.push(b' ');
            bytes.extend_from_slice(name);
            bytes.push(0);
            bytes.extend_from_slice(id.as_bytes());
        }
        repo.odb().unwrap().write(git2::ObjectType::Tree, &bytes).unwrap()
    }

    fn commit_tree(repo: &Repository, tree: Oid) -> Oid {
        let tree = repo.find_tree(tree).unwrap();
        let sig = git2::Signature::now("t", "t@example.org").unwrap();
        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, "c", &tree, &parents).unwrap()
    }

    fn refused(repo: &Repository) -> String {
        let err = write_head(repo).expect_err("the tree should be refused").to_string();
        assert!(written(repo).is_none(), "nothing is marked written");
        err
    }

    #[test]
    fn refuses_names_that_leave_the_folder() {
        for name in [&b"..\\x"[..], b"\\x", b".."] {
            let (tmp, repo) = bare();
            let file = blob(&repo, "evil");
            commit_tree(&repo, raw_tree(&repo, &[("100644", name, file)]));
            let err = refused(&repo);
            assert!(err.contains("can't write"), "{err}");
            assert!(!tmp.path().join("x").exists(), "{name:?} wrote outside the repo folder");
        }
    }

    #[test]
    fn refuses_names_that_reach_into_git() {
        for dir in [&b".GIT"[..], b"git~1", b".git.", b".Git "] {
            let (_tmp, repo) = bare();
            let config = std::fs::read(repo.path().join("config")).unwrap();
            let inner = raw_tree(&repo, &[("100644", b"config", blob(&repo, "evil"))]);
            commit_tree(&repo, raw_tree(&repo, &[("40000", dir, inner)]));
            let err = refused(&repo);
            assert!(err.contains("git's own folder") || err.contains("dot or space"), "{err}");
            assert_eq!(std::fs::read(repo.path().join("config")).unwrap(), config, "{dir:?}");
        }
    }

    #[test]
    fn a_pull_never_removes_outside_the_folder() {
        let (tmp, repo) = bare();
        let victim = tmp.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        // As if this tree had been written once: the next write removes what it had.
        let bad = commit_tree(&repo, raw_tree(&repo, &[("100644", b"..\\victim", blob(&repo, "x"))]));
        std::fs::write(repo.path().join(MARKER), bad.to_string()).unwrap();
        commit(&repo, &[("a.json", "1")], &[]);
        write_head(&repo).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert_eq!(read(&tmp, "a.json").as_deref(), Some("1"));
    }

    #[test]
    fn refuses_device_names_and_says_which_bill() {
        for name in [&b"CON.json"[..], b"nul", b"COM1", b"lpt9.txt"] {
            let (_tmp, repo) = bare();
            let bill = raw_tree(&repo, &[("100644", name, blob(&repo, "{}"))]);
            commit_tree(&repo, raw_tree(&repo, &[("40000", b"HB1", bill)]));
            let err = refused(&repo);
            let shown = format!("HB1/{}", String::from_utf8_lossy(name));
            assert!(err.contains(&shown), "{err} should name {shown}");
        }
        // Names that only look close are fine.
        let (tmp, repo) = bare();
        commit(&repo, &[("CONSOLE.json", "1"), ("com10.txt", "2"), ("nullable", "3")], &[]);
        write_head(&repo).unwrap();
        assert_eq!(read(&tmp, "com10.txt").as_deref(), Some("2"));
    }

    #[test]
    fn leaves_out_names_windows_cant_hold_and_lists_them() {
        let (tmp, repo) = bare();
        // Michigan's attachments look like this.
        let files = raw_tree(
            &repo,
            &[
                ("100644", b"GetObject?objectName=HB4001.pdf", blob(&repo, "pdf")),
                ("100644", b"a<b", blob(&repo, "x")),
                ("100644", b"metadata.json", blob(&repo, "{}")),
                ("100644", b"x ", blob(&repo, "x")),
                ("100644", b"x.", blob(&repo, "x")),
            ],
        );
        let bill = raw_tree(&repo, &[("40000", b"files", files)]);
        let head = commit_tree(&repo, raw_tree(&repo, &[("40000", b"HB4001", bill)]));
        write_head(&repo).unwrap();
        assert_eq!(written(&repo), Some(head), "the marker is written, so the next run doesn't reclone");
        assert_eq!(read(&tmp, "HB4001/files/metadata.json").as_deref(), Some("{}"));
        let mut left_out = skipped(&tmp.path().join("repo"));
        left_out.sort();
        assert_eq!(
            left_out,
            ["HB4001/files/GetObject?objectName=HB4001.pdf", "HB4001/files/a<b", "HB4001/files/x ", "HB4001/files/x."]
        );

        // Once the tree has none, the list goes.
        commit(&repo, &[("HB4001/files/metadata.json", "{}")], &[]);
        write_head(&repo).unwrap();
        assert!(skipped(&tmp.path().join("repo")).is_empty());
    }

    #[test]
    fn keeps_one_of_two_files_that_are_one_on_windows() {
        // Congress has bills like HCONRES14 and HConRes14.
        let (tmp, repo) = bare();
        let upper = raw_tree(&repo, &[("100644", b"a.json", blob(&repo, "upper"))]);
        let mixed = raw_tree(&repo, &[("100644", b"a.json", blob(&repo, "mixed"))]);
        let head = commit_tree(&repo, raw_tree(&repo, &[("40000", b"HCONRES14", upper), ("40000", b"HConRes14", mixed)]));
        write_head(&repo).unwrap();
        assert_eq!(written(&repo), Some(head));
        assert_eq!(read(&tmp, "HCONRES14/a.json").as_deref(), Some("upper"));
        assert_eq!(skipped(&tmp.path().join("repo")), ["HConRes14/a.json"]);

        // The kept half goes upstream: the other one, unchanged, is written now.
        commit_tree(&repo, raw_tree(&repo, &[("40000", b"HConRes14", mixed)]));
        write_head(&repo).unwrap();
        assert_eq!(read(&tmp, "HConRes14/a.json").as_deref(), Some("mixed"));
        assert!(skipped(&tmp.path().join("repo")).is_empty());

        // Back to both, then a pull that drops the one left out must not remove the kept
        // file (same disk path on Windows).
        commit_tree(&repo, raw_tree(&repo, &[("40000", b"HCONRES14", upper), ("40000", b"HConRes14", mixed)]));
        write_head(&repo).unwrap();
        commit_tree(&repo, raw_tree(&repo, &[("40000", b"HCONRES14", upper)]));
        write_head(&repo).unwrap();
        assert_eq!(read(&tmp, "HCONRES14/a.json").as_deref(), Some("upper"));
        assert!(skipped(&tmp.path().join("repo")).is_empty());
    }

    #[test]
    fn a_rename_windows_sees_as_the_same_name_keeps_the_file() {
        let (tmp, repo) = bare();
        commit(&repo, &[("bills/hb1/a.json", "1")], &[]);
        write_head(&repo).unwrap();
        commit(&repo, &[("bills/HB1/a.json", "1")], &[]);
        write_head(&repo).unwrap();
        assert_eq!(read(&tmp, "bills/HB1/a.json").as_deref(), Some("1"));
    }

    #[test]
    fn the_marker_follows_head_and_a_missing_one_rewrites_everything() {
        let (tmp, repo) = bare();
        let first = commit(&repo, &[("a.json", "1"), ("b.json", "2")], &[]);
        write_head(&repo).unwrap();
        assert_eq!(written(&repo), Some(first));
        assert!(is_windows_layout(&repo));

        // A write that stopped partway: no marker, a file missing, a stray one.
        std::fs::remove_file(repo.path().join(MARKER)).unwrap();
        std::fs::remove_file(tmp.path().join("repo/b.json")).unwrap();
        std::fs::write(tmp.path().join("repo/stray.json"), "x").unwrap();
        assert!(!is_windows_layout(&repo));
        write_head(&repo).unwrap();
        assert_eq!(read(&tmp, "b.json").as_deref(), Some("2"));
        assert_eq!(read(&tmp, "stray.json"), None);
        assert_eq!(written(&repo), Some(first));
        assert!(repo.path().join("config").exists(), ".git is kept");
    }
}
