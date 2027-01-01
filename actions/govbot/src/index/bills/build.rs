//! Builds one repo's keyword index from its bill text (stage 1 of `govbot index bills`).
//!
//! For each bill: pick the version to index ([`corpus`]), clean it, cut it into passages, and
//! add the bill's identity line and each passage to a [`bm25::Writer`]. Bills stream through
//! one at a time; memory stays near the writer's budget however big the repo is.
//!
//! **When an index is current.** An index records a key: the format, the passage settings, the
//! repo's HEAD commit and the sessions it read. The same key means nothing it was built from
//! has changed, so the build is skipped. A new commit (new text), a session moved to a newer
//! repo, or a format change gives a new key and a rebuild. A repo without a commit (the mocks)
//! is always rebuilt.
//!
//! **Swapping in a new index without a broken moment.** Each build writes a new folder
//! `bm25-<key>/`. Only when it is complete does `bm25.current` (one line: that folder's name)
//! get replaced, in one rename; then the old folder is removed. A search reads `bm25.current`
//! first, so it sees the old index or the new one, never half of one. A build stopped part way
//! leaves only an unused folder, removed by the next build.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::bm25::{self, BillEntry, Bm25Index, DocEntry, DocKind, Meta, Writer};
use super::chunk::{split, Identity, Options};
use super::corpus::for_each_bill_text;
use super::{load_cleaned_text, tokenize};
use crate::query::ocd::Jurisdiction;
use crate::query::scan::{self, ControlFlow};

const CURRENT: &str = "bm25.current";

/// What happened to one repo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BuildReport {
    /// `built`, `current` (nothing changed) or `no_bills`.
    pub status: &'static str,
    pub bills: u32,
    /// Bills with no text to index (none extracted yet, or only amendments).
    pub bills_without_text: u32,
    /// Bills whose text file couldn't be read (see `Meta::unreadable`).
    pub bills_unreadable: u32,
    pub passages: u32,
    pub terms: u32,
    pub seconds: f64,
}

/// The folder of the live index in `kind_dir` (`<data>/index/<repo>/bills`), if there is one.
pub fn current_dir(kind_dir: &Path) -> Option<PathBuf> {
    let name = std::fs::read_to_string(kind_dir.join(CURRENT)).ok()?;
    let dir = kind_dir.join(name.trim());
    dir.is_dir().then_some(dir)
}

/// Opens the live index of one repo, if it has one.
pub fn open_current(kind_dir: &Path) -> Result<Option<Bm25Index>> {
    current_dir(kind_dir).map(|dir| Bm25Index::open(&dir)).transpose()
}

/// What a search, or `govbot index status`, can do with one repo's index.
pub enum IndexState {
    /// Built from the commit the repo is on (or the repo isn't a git checkout).
    Ready(Bm25Index),
    /// Built from an older commit: still searchable, but the newest text may be missing.
    Outdated(Bm25Index),
    /// Never built.
    Missing,
    /// Made by another govbot version, or damaged; the message says which.
    Unreadable(String),
}

impl IndexState {
    /// The word `query passages` and `index status` report.
    pub fn as_str(&self) -> &'static str {
        match self {
            IndexState::Ready(_) => "ready",
            IndexState::Outdated(_) => "outdated",
            IndexState::Missing => "missing",
            IndexState::Unreadable(_) => "unreadable",
        }
    }
}

impl IndexState {
    /// One repo's line in `query passages`' coverage and in `govbot index status`.
    pub fn row(&self, repo: &str) -> serde_json::Value {
        let mut row = serde_json::json!({ "repo": repo, "index": self.as_str() });
        match self {
            IndexState::Ready(index) | IndexState::Outdated(index) => {
                let m = &index.meta;
                row["commit"] = serde_json::json!(m.commit.as_deref().map(scan::short_sha));
                row["bills"] = serde_json::json!(m.bills);
                row["bills_without_text"] = serde_json::json!(m.bills_without_text);
                row["bills_unreadable"] = serde_json::json!(m.unreadable);
                row["passages"] = serde_json::json!(m.docs - m.bills);
                row["built_at"] = serde_json::json!(m.built_at);
                row["vectors"] = match current_vectors(index) {
                    Some(v) => serde_json::json!({ "model": v.model, "done": v.done, "docs": v.docs, "truncated": v.truncated }),
                    None => serde_json::Value::Null,
                };
            }
            IndexState::Unreadable(e) => row["error"] = serde_json::json!(e),
            IndexState::Missing => {}
        }
        row
    }
}

/// What `vectors.json` beside an open index says, if there is one.
fn current_vectors(index: &Bm25Index) -> Option<super::vectors::VectorMeta> {
    serde_json::from_slice(&std::fs::read(index.dir().join("vectors.json")).ok()?).ok()
}

/// The state of `repo_dir`'s bills index in `kind_dir`.
pub fn index_state(repo_dir: &Path, kind_dir: &Path) -> IndexState {
    match open_current(kind_dir) {
        Err(e) => IndexState::Unreadable(format!("{e:#}")),
        Ok(None) => IndexState::Missing,
        Ok(Some(index)) => {
            let head = scan::head_commit_id(repo_dir);
            // A new commit, or passages cut by an older chunker: rebuilding would change it.
            let new_commit = index.meta.commit.is_some() && index.meta.commit != head;
            if new_commit || index.meta.chunker != super::chunk::CHUNKER_VERSION {
                IndexState::Outdated(index)
            } else {
                IndexState::Ready(index)
            }
        }
    }
}

/// See the module docs. `None` for a repo without a commit.
fn index_key(commit: Option<&str>, sessions: &[String], opts: Options) -> Option<String> {
    let commit = commit?;
    let mut h = Sha256::new();
    h.update(format!(
        "format {}\nchunk {} {} v{}\ncommit {commit}\n",
        bm25::FORMAT,
        opts.target_words,
        opts.overlap_words,
        super::chunk::CHUNKER_VERSION
    ));
    for s in sessions {
        h.update(format!("session {s}\n"));
    }
    Some(format!("{:x}", h.finalize()))
}

/// Builds the keyword index of `repo` into `kind_dir`, unless it is current. `memory_budget` is
/// [`bm25::DEFAULT_MEMORY_BUDGET`] outside tests.
pub fn build_repo(repos_dir: &Path, kind_dir: &Path, repo: &str, memory_budget: usize) -> Result<BuildReport> {
    let start = Instant::now();
    let Some(locale) = crate::locale_generated::locale_for_folder(repo) else {
        return Ok(BuildReport { status: "no_bills", bills: 0, bills_without_text: 0, bills_unreadable: 0, passages: 0, terms: 0, seconds: 0.0 });
    };
    let jurisdiction = Jurisdiction::new(locale);
    let Some((_, root)) = scan::cloned_roots(repos_dir, &jurisdiction).into_iter().find(|(f, _)| f == repo) else {
        return Ok(BuildReport { status: "no_bills", bills: 0, bills_without_text: 0, bills_unreadable: 0, passages: 0, terms: 0, seconds: 0.0 });
    };
    let shadowed = crate::git::shadowed_session_dirs(repos_dir);
    let sessions: Vec<String> =
        scan::session_ids(&root).into_iter().filter(|s| !shadowed.contains(&root.join(s))).collect();
    let commit = scan::head_commit_id(&repos_dir.join(repo));
    let opts = Options::default();
    let key = index_key(commit.as_deref(), &sessions, opts);

    if let (Some(key), Ok(Some(live))) = (&key, open_current(kind_dir)) {
        if &live.meta.key == key {
            return Ok(BuildReport {
                status: "current",
                bills: live.meta.bills,
                bills_without_text: live.meta.bills_without_text,
                bills_unreadable: live.meta.unreadable,
                passages: live.meta.docs - live.meta.bills,
                terms: live.meta.terms,
                seconds: start.elapsed().as_secs_f64(),
            });
        }
    }

    std::fs::create_dir_all(kind_dir)?;
    remove_unused(kind_dir);
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.f").to_string();
    let name = format!("bm25-{}", key.as_deref().map_or(stamp.as_str(), |k| &k[..16]));
    let dir = kind_dir.join(&name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?; // left by a stopped build with the same key
    }

    let mut writer = Writer::create(&dir, memory_budget)?;
    let repo_root = repos_dir.join(repo);
    let (mut without_text, mut unreadable, mut passages) = (0u32, 0u32, 0u32);
    // A text file that can't be read is named (the first one) and counted, never fatal: one
    // damaged file mustn't stop a state's index, nor pass for a bill with no text.
    let can_not_read = |path: &Path, e: &dyn std::fmt::Display, first: bool| {
        if first {
            eprintln!("  {repo}: can't read {} ({e})", path.display());
        }
    };
    let mut named = false;
    for_each_bill_text(repos_dir, &jurisdiction, repo, &root, &shadowed, |bill| {
        for (path, e) in &bill.unreadable {
            can_not_read(path, e, !named);
            named = true;
        }
        let Some(version) = bill.authoritative() else {
            if bill.unreadable.is_empty() {
                without_text += 1;
            } else {
                unreadable += 1;
            }
            return Ok(ControlFlow::Continue);
        };
        let loaded = match &version.text {
            Some(words) => Ok(super::clean::clean(words)),
            None => load_cleaned_text(&version.text_path),
        };
        let text = match loaded {
            Ok((text, _)) => text,
            Err(e) => {
                can_not_read(&version.text_path, &e, !named);
                named = true;
                unreadable += 1;
                return Ok(ControlFlow::Continue);
            }
        };
        let session = bill.session();
        let id = Identity {
            bill_id: bill.record.identifier.clone(),
            title: bill.record.title().to_string(),
            jurisdiction: jurisdiction.locale.clone(),
            session: session.clone(),
        };
        let rel = version.text_path.strip_prefix(&repo_root).unwrap_or(&version.text_path);
        let b = writer.add_bill(&BillEntry {
            identifier: id.bill_id.clone(),
            session,
            title: id.title.clone(),
            path: crate::layout::repo_path(&rel.to_string_lossy().replace('\\', "/")),
            first_doc: 0, // set by the writer
        })?;

        let header = id.header("");
        let header_words = header.split_whitespace().count();
        let terms = tokenize(&header);
        writer.add_doc(&DocEntry { kind: DocKind::Identity, bill: b, section: String::new(), body: header }, header_words, &terms)?;

        for chunk in split(&text, &id, opts) {
            let terms = tokenize(&chunk.body);
            writer.add_doc(
                &DocEntry { kind: DocKind::Passage, bill: b, section: chunk.section, body: chunk.body },
                chunk.word_count,
                &terms,
            )?;
            passages += 1;
        }
        Ok(ControlFlow::Continue)
    })?;

    let meta = writer.finish(Meta {
        format: bm25::FORMAT,
        repo: repo.to_string(),
        jurisdiction: jurisdiction.locale.clone(),
        commit,
        key: key.unwrap_or_default(),
        bills: 0,
        bills_without_text: without_text,
        unreadable,
        docs: 0,
        total_words: 0,
        terms: 0,
        chunk_target_words: opts.target_words,
        chunk_overlap_words: opts.overlap_words,
        chunker: super::chunk::CHUNKER_VERSION,
        built_at: chrono::Utc::now().to_rfc3339(),
    })?;

    // Unchanged passages keep their vectors (see `vectors::carry_over`). Best effort: without
    // them the next vector stage embeds everything again, slower but correct.
    if let Some(old) = current_dir(kind_dir) {
        if let Err(e) = super::vectors::carry_over(&old, &dir) {
            eprintln!("  {repo}: could not reuse the previous vectors ({e:#}); they will be made again");
        }
    }

    // Make the new index the live one, then drop the old.
    let tmp = kind_dir.join(format!("{CURRENT}.tmp"));
    std::fs::write(&tmp, &name)?;
    std::fs::rename(&tmp, kind_dir.join(CURRENT)).context("switching to the new index")?;
    remove_unused(kind_dir);

    if unreadable > 1 {
        eprintln!("  {repo}: {unreadable} bills' text files couldn't be read and were left out");
    }
    Ok(BuildReport {
        status: if meta.bills == 0 && without_text == 0 && unreadable == 0 { "no_bills" } else { "built" },
        bills: meta.bills,
        bills_without_text: without_text,
        bills_unreadable: unreadable,
        passages,
        terms: meta.terms,
        seconds: start.elapsed().as_secs_f64(),
    })
}

/// Removes every `bm25-*` folder that isn't the live one (old indexes, stopped builds).
/// Best effort: on Windows a folder a search has open is left for next time.
fn remove_unused(kind_dir: &Path) {
    let live = current_dir(kind_dir);
    let Ok(entries) = std::fs::read_dir(kind_dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let is_index = e.file_name().to_str().is_some_and(|n| n.starts_with("bm25-"));
        if is_index && path.is_dir() && Some(&path) != live.as_ref() {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}
