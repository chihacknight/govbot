//! Finds each bill's text and picks the one version to index.
//!
//! Bills are found with govbot's own scanner ([`scan::for_each_bill_in`]), not a walk of every
//! `metadata.json`: it skips a session another repo also holds (the current-session repos
//! `il-104th`, `ca-20252026` ... repeat sessions of `<state>-legislation`, and a walk would index
//! those bills twice), reads the Windows folder names, and finds the commit for citations even
//! in partial clones.
//!
//! A bill folder holds every version the state published, amendments mixed in, named however
//! that state's scraper names files:
//!
//! ```text
//! .../sessions/104th/bills/HB3262/
//!   metadata.json
//!   files/
//!     bill_content_Introduced_extracted.txt
//!     bill_content_House_Amendment_001_extracted.txt
//! ```
//!
//! Each `*_extracted.txt` names its own version in its header (`Source: versions - <note>`), in
//! every state, so versions are classified by that note, never by file name.
//!
//! When the repos move to the lean layout (`substance.jsonl`, originals on a `files` branch),
//! a second reader of bill text goes here.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::extracted_text;
use crate::query::ocd::Jurisdiction;
use crate::query::scan::{self, BillRecord, ControlFlow};

/// One text published for a bill: a draft, an engrossed or enrolled version, or an amendment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The state's own label, from the file's `Source:` header: "Introduced", "Enrolled",
    /// "House Amendment 001".
    pub note: String,
    /// The note names an amendment, not a version of the bill's own text.
    pub is_amendment: bool,
    /// How authoritative it is, lower first (see [`version_rank`]).
    pub rank: u32,
    pub text_path: PathBuf,
}

/// A bill and every version of its text found on disk.
#[derive(Debug, Clone)]
pub struct BillText {
    pub record: BillRecord,
    /// Sorted by path, so the pick is the same on every run and every system.
    pub versions: Vec<Version>,
    /// Text files that are there but couldn't be read, with why: left out of `versions`, and
    /// reported, so a damaged file never passes for a bill with no text.
    pub unreadable: Vec<(PathBuf, String)>,
}

impl BillText {
    /// The session as `metadata.json` names it, else the folder's name (they agree in every repo
    /// checked, Dec 2026).
    pub fn session(&self) -> String {
        self.record
            .metadata
            .get("legislative_session")
            .and_then(|v| v.as_str())
            .unwrap_or(&self.record.session_id)
            .to_string()
    }

    /// The version that represents the bill: the best-ranked one that isn't an amendment.
    /// `None` when there is none (no text yet, or only amendments), never an amendment instead.
    /// Ranked by lifecycle stage, since folders don't record which version came last.
    pub fn authoritative(&self) -> Option<&Version> {
        let mut best: Option<&Version> = None;
        for v in self.versions.iter().filter(|v| !v.is_amendment) {
            if best.is_none_or(|b| v.rank < b.rank) {
                best = Some(v);
            }
        }
        best
    }

    /// Every amendment with text, for a caller that chooses to index them.
    pub fn amendments(&self) -> impl Iterator<Item = &Version> {
        self.versions.iter().filter(|v| v.is_amendment)
    }
}

/// The note names an amendment. Illinois puts "Introduced" and "House Amendment 001" side by
/// side with no other marker; Wyoming says so in the file name but its header carries the same
/// note, so the note is the one rule for both.
pub fn is_amendment_note(note: &str) -> bool {
    note.to_lowercase().contains("amendment")
}

/// Orders version notes from most authoritative (0) to least, by the lifecycle common to the
/// states: introduced, maybe substituted, engrossed by a chamber, enrolled when both agree.
/// Enrolled is the ceiling: nothing here says a bill became law. An unknown note ranks after
/// the known stages but is kept; a missing note ranks last.
pub fn version_rank(note: &str) -> u32 {
    let n = note.to_lowercase();
    if n.contains("enrolled") {
        0
    } else if n.contains("engrossed") {
        1
    } else if n.contains("substitute") {
        2
    } else if n.contains("introduced") {
        3
    } else if n.is_empty() {
        1000
    } else {
        999
    }
}

/// Every `files/*_extracted.txt` in a bill folder, classified, and the ones that couldn't be
/// read (not fatal). A missing `files/` (a bill whose text was never scraped) gives none.
pub fn versions_in(bill_dir: &Path) -> (Vec<Version>, Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(bill_dir.join("files")) else {
        return (Vec::new(), Vec::new());
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        // Real files only. `file_type` doesn't follow links, so a symbolic link committed to a
        // data repo (`a_extracted.txt -> ~/.ssh/id_ed25519`) is never read into the index.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.ends_with("_extracted.txt")))
        .map(|e| e.path())
        .collect();
    paths.sort();
    let (mut versions, mut unreadable) = (Vec::new(), Vec::new());
    for path in paths {
        match extracted_text::read(&path) {
            Ok(text) => {
                let note = text.source_note;
                versions.push(Version { is_amendment: is_amendment_note(&note), rank: version_rank(&note), note, text_path: path });
            }
            Err(e) => unreadable.push((path, e.to_string())),
        }
    }
    (versions, unreadable)
}

/// Calls `visit` with each bill of one repo folder and its versions, in a fixed order.
/// `root` is the repo's `.../state:<x>/sessions` folder (see [`scan::cloned_roots`]).
pub fn for_each_bill_text<F>(
    repos_dir: &Path,
    jurisdiction: &Jurisdiction,
    repo: &str,
    root: &Path,
    shadowed: &HashSet<PathBuf>,
    mut visit: F,
) -> Result<()>
where
    F: FnMut(BillText) -> Result<ControlFlow>,
{
    let commit = scan::head_commit(&repos_dir.join(repo));
    scan::for_each_bill_in(repos_dir, jurisdiction, repo, &commit, root, None, shadowed, &mut |record: BillRecord| {
        let (versions, unreadable) = versions_in(&record.dir);
        visit(BillText { record, versions, unreadable })
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amendment_notes() {
        for (note, want) in [
            ("Introduced", false),
            ("Enrolled", false),
            ("Engrossed in House", false),
            ("House Amendment 001", true),
            ("Senate Amendment 1", true),
            ("amendment", true),
            ("", false),
        ] {
            assert_eq!(is_amendment_note(note), want, "{note:?}");
        }
    }

    #[test]
    fn rank_prefers_enrolled_over_introduced() {
        let order = ["Enrolled", "Engrossed in House", "Introduced", "Some Weird Future Note", ""];
        let ranks: Vec<u32> = order.iter().map(|n| version_rank(n)).collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "{ranks:?}");
        assert_eq!(version_rank("ENROLLED"), version_rank("enrolled"));
    }
}
