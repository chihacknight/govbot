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
//! A repo in the two_branch layout (`.windycivi/layout`; every new session repo) keeps no
//! `files/` on `main`: each bill's text is in its `substance.jsonl`, one `state_text` or
//! `pdf_text` line per version, and the original document sits in `refs/govbot/files` at the
//! line's `original.path`. A bill folder with a `substance.jsonl` is read from it
//! ([`substance_versions`]); one without, from `files/`.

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
    /// The `_extracted.txt` file; from `substance.jsonl`, where the original document is in the
    /// repo (not on disk: it is in `refs/govbot/files`), which passages cite.
    pub text_path: PathBuf,
    /// The words, when they came from `substance.jsonl` (already without govbot's file header).
    pub text: Option<String>,
    /// The original marked deleted and added words that plain text loses (`substance.jsonl`'s
    /// `deleted_words_unmarked` caveat; for a file, its header says so, see `extracted_text`).
    pub redline: bool,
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
        authoritative(&self.versions)
    }

    /// Every amendment with text, for a caller that chooses to index them.
    pub fn amendments(&self) -> impl Iterator<Item = &Version> {
        self.versions.iter().filter(|v| v.is_amendment)
    }
}

/// The best-ranked version that isn't an amendment; of a tie, the first listed.
pub fn authoritative(versions: &[Version]) -> Option<&Version> {
    let mut best: Option<&Version> = None;
    for v in versions.iter().filter(|v| !v.is_amendment) {
        if best.is_none_or(|b| v.rank < b.rank) {
            best = Some(v);
        }
    }
    best
}

/// The note names an amendment. Illinois puts "Introduced" and "House Amendment 001" side by
/// side with no other marker; Wyoming says so in the file name but its header carries the same
/// note, so the note is the one rule for both.
pub fn is_amendment_note(note: &str) -> bool {
    note.to_lowercase().contains("amendment")
}

/// Orders version notes from most authoritative (0) to least, by the lifecycle common to the
/// states: introduced, maybe substituted or reported by a committee, passed by a chamber,
/// enrolled or signed when both agree. Each state words them its own way (Illinois "Enrolled",
/// DC "Enrollment" and "Signed Act", Wisconsin "Text as Enrolled" and "Bill Text", Michigan and
/// Ohio "As Passed by the House", Congress "Public Law"). An unknown note ranks after the known
/// stages but is kept; a missing note ranks last. Amendments are told apart before this.
pub fn version_rank(note: &str) -> u32 {
    let n = note.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["enroll", "signed", "chaptered", "public law", "private law"]) {
        0
    } else if has(&["engross", "passed", "adopted", "agreed to"]) {
        1
    } else if has(&["substitute", "reported"]) {
        2
    } else if has(&["introduc", "bill text", "resolution text", "as offered"]) {
        3
    } else if n.is_empty() {
        1000
    } else {
        999
    }
}

/// Every `files/*_extracted.txt` in a bill folder, classified, and the ones that couldn't be
/// read (not fatal). A missing `files/` (a bill whose text was never scraped) gives none. A
/// site's "too large to show" notice ([`extracted_text::ExtractedText::is_placeholder`]) is not
/// a version, so the bill's next-best version stands in for it. (In `substance.jsonl` the
/// builder marks those `tried_failed`, with no text, so [`substance_versions`] skips them too.)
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
            Ok(text) if text.is_placeholder() => {}
            Ok(text) => {
                let note = text.source_note;
                let redline = text.visual_markup;
                versions.push(Version { is_amendment: is_amendment_note(&note), rank: version_rank(&note), note, text_path: path, text: None, redline });
            }
            Err(e) => unreadable.push((path, e.to_string())),
        }
    }
    (versions, unreadable)
}

/// One line of `substance.jsonl`, the parts the index reads (schemas/govbot.substance.schema.json).
#[derive(serde::Deserialize)]
struct SubstanceLine {
    source: String,
    status: String,
    version: Option<String>,
    label: Option<String>,
    date: Option<String>,
    text: Option<String>,
    original: Option<Original>,
    #[serde(default)]
    caveats: Vec<serde_json::Value>,
}

#[derive(serde::Deserialize)]
struct Original {
    path: String,
}

/// `rel` (a repo-relative path, `:` names) joined onto `repo_root`, only if it stays inside:
/// relative, plain folder and file names (no `..`, no root), and no symbolic link on the way.
/// For paths that come from file content, which a data repo controls.
pub fn confined_in_repo(repo_root: &Path, rel: &str) -> Option<PathBuf> {
    use std::path::Component;
    let rel = PathBuf::from(crate::layout::on_disk(rel));
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let mut at = repo_root.to_path_buf();
    for part in rel.components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
    }
    Some(at)
}

/// The original document a `substance.jsonl` line names, if it is a file under that bill's own
/// `files/` folder (see [`confined_in_repo`]); `None` for anything else, such as another bill's
/// document or a path out of the repo.
pub fn original_in_bill(repo_root: &Path, bill_dir: &Path, raw: &str) -> Option<PathBuf> {
    let full = confined_in_repo(repo_root, raw)?;
    let files = repo_root.join(bill_dir.strip_prefix(repo_root).ok()?).join("files");
    (full.starts_with(&files) && full != files).then_some(full)
}

/// A bill's text versions from its `substance.jsonl`: every `state_text` and `pdf_text` line we
/// have the words of, and `amendment_text` lines as amendments. Newest first (by the line's date,
/// then its place in the file), the state's own HTML before a PDF of the same version, so the
/// first of the best rank is the latest text ([`BillText::authoritative`] keeps the first of a
/// tie). A file or line that can't be read is reported, not fatal.
pub fn substance_versions(bill_dir: &Path, repo_root: &Path) -> (Vec<Version>, Vec<(PathBuf, String)>) {
    let path = bill_dir.join("substance.jsonl");
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(e) => return (Vec::new(), vec![(path, e.to_string())]),
    };
    let mut found: Vec<(Option<String>, bool, usize, Version)> = Vec::new();
    let mut unreadable = Vec::new();
    for (i, line) in raw.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let l: SubstanceLine = match serde_json::from_str(line) {
            Ok(l) => l,
            Err(e) => {
                unreadable.push((path.clone(), format!("line {}: {e}", i + 1)));
                continue;
            }
        };
        let (true, Some(text)) = (matches!(l.source.as_str(), "state_text" | "pdf_text" | "amendment_text") && l.status == "have", l.text)
        else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let note = l.version.or(l.label).unwrap_or_default();
        // The citation: the original document, else this file (a line with no original).
        let text_path = match &l.original {
            // The path is data from a cloned repo: only a file under this bill's own `files/`
            // counts, else the citation is this file.
            Some(o) => original_in_bill(repo_root, bill_dir, &o.path).unwrap_or_else(|| path.clone()),
            None => path.clone(),
        };
        let redline = l.caveats.iter().any(|c| c.get("code").and_then(|c| c.as_str()) == Some("deleted_words_unmarked"));
        let version = Version {
            is_amendment: l.source == "amendment_text" || is_amendment_note(&note),
            rank: version_rank(&note),
            note,
            text_path,
            text: Some(text),
            redline,
        };
        found.push((l.date, l.source == "pdf_text", i, version));
    }
    // Newest date first (a dated line before an undated one), HTML before PDF, later line first.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(b.2.cmp(&a.2)));
    (found.into_iter().map(|(.., v)| v).collect(), unreadable)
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
    let repo_root = repos_dir.join(repo);
    let commit = scan::head_commit(&repo_root);
    scan::for_each_bill_in(repos_dir, jurisdiction, repo, &commit, root, None, shadowed, &mut |record: BillRecord| {
        // A real file only, as for `files/` (never a symbolic link out of the repo).
        let substance = std::fs::symlink_metadata(record.dir.join("substance.jsonl")).is_ok_and(|m| m.is_file());
        let (versions, unreadable) =
            if substance { substance_versions(&record.dir, &repo_root) } else { versions_in(&record.dir) };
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

    /// Two versions of one stage: the newer one; one version as HTML and PDF: the HTML.
    #[test]
    fn substance_ties_go_to_the_newest_then_html() {
        let tmp = tempfile::tempdir().unwrap();
        let line = |source: &str, version: &str, date: &str, text: &str| {
            serde_json::json!({ "source": source, "status": "have", "version": version, "label": version, "date": date, "text": text, "original": null, "caveats": [] }).to_string()
        };
        let lines = [
            line("state_text", "As Passed by the House", "2025-03-01", "house"),
            line("pdf_text", "As Passed by the Senate", "2025-05-01", "senate pdf"),
            line("state_text", "As Passed by the Senate", "2025-05-01", "senate html"),
            line("state_text", "As Introduced", "2025-01-01", "introduced"),
            "not json".to_string(),
        ];
        std::fs::write(tmp.path().join("substance.jsonl"), lines.join("\n")).unwrap();
        let (versions, unreadable) = substance_versions(tmp.path(), tmp.path());
        assert_eq!(versions.len(), 4);
        assert_eq!(unreadable.len(), 1, "the bad line is reported");
        assert_eq!(authoritative(&versions).unwrap().text.as_deref(), Some("senate html"));
    }

    /// Each state's words for the same stages, from the two_branch repos (Dec 2026) and Congress.
    #[test]
    fn rank_reads_each_states_words() {
        for (notes, want) in [
            (&["Enrollment", "Signed Act", "Text as Enrolled", "Enrolled Joint Resolution", "Public Law", "Re-Enrolled"][..], 0),
            (&["Engrossment", "As Passed by the House", "As Adopted by the Senate", "House Adopted Resolution", "Agreed to Senate"][..], 1),
            (&["Reported in House", "As Reported by the Senate Finance Committee"][..], 2),
            (&["Introduction", "Bill Text", "Joint Resolution Text", "House Introduced Bill", "As Introduced"][..], 3),
        ] {
            for note in notes {
                assert_eq!(version_rank(note), want, "{note}");
            }
        }
    }

    /// A path from the data repo's own file can't point outside the bill's `files/` folder.
    #[test]
    fn substance_original_stays_in_the_bill() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let bill = repo.join(crate::layout::on_disk("country:us/state:wy/sessions/2025/bills/HB0001"));
        std::fs::create_dir_all(bill.join("files")).unwrap();
        let rel = |name: &str| format!("country:us/state:wy/sessions/2025/bills/{name}");
        let good = rel("HB0001/files/a.html");
        assert_eq!(original_in_bill(repo, &bill, &good), Some(repo.join(crate::layout::on_disk(&good))));
        for bad in [
            rel("HB0001/files/../../HB0002/files/a.html"),
            rel("HB0002/files/a.html"),
            rel("HB0001/files"),
            rel("HB0001/substance.jsonl"),
            "/etc/passwd".to_string(),
            "../outside".to_string(),
            String::new(),
        ] {
            assert_eq!(original_in_bill(repo, &bill, &bad), None, "{bad}");
        }
        // A symbolic link in the way (a folder or the file) is refused.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hostname", bill.join("files/link.html")).unwrap();
            assert_eq!(original_in_bill(repo, &bill, &rel("HB0001/files/link.html")), None);
        }
        // The citation falls back to the file itself.
        let line = serde_json::json!({ "source": "state_text", "status": "have", "version": "Introduced", "text": "words", "original": { "path": "/etc/passwd" }, "caveats": [] });
        std::fs::write(bill.join("substance.jsonl"), line.to_string()).unwrap();
        let (versions, _) = substance_versions(&bill, repo);
        assert_eq!(versions[0].text_path, bill.join("substance.jsonl"));
    }
}
