//! The votes index behind `govbot query votes` and its name matching: every roll call of one
//! session of one repo, with the few bill fields the votes query reads, cached per repo HEAD.
//!
//! A votes query reads every bill's vote logs (Illinois' 104th: 13,252 bills, 31,233 log files,
//! 621 MB), and with `--person` it reads them twice, once to learn every voter's name. That took
//! 25 to 45 s per query on Illinois, so a dashboard asking per legislator and issue timed out.
//! The parsed roll calls are saved once per session to
//! `<govbot_data>/index/<repo-folder>/votes/<session>.json` and read from there while the key
//! still matches: the repo's HEAD commit in full (`govbot clone`/`update` move it), the session,
//! and [`VOTES_SCHEMA`]. Topic scores are not in it: they are read from the tag files at query
//! time, as before.
//!
//! The coverage report every query starts with (`coverage_for`: bills, roll calls, voter
//! names) reads it too, so a `query people` or `query bills` no longer reads every vote log.
//!
//! What is kept per bill is what those use: id, identifier, title, subjects, the jurisdiction's
//! name, the bill's citation and its roll calls as [`VoteEventRecord`]s (after the split-row repair).
//! A query that searches bill text (`--text`) needs the whole `metadata.json` and reads the repo
//! as before; so does a repo that is not a git checkout (no HEAD, nothing cheap says it changed).
//! Anything wrong with a saved file (unreadable, another schema, key or session, a source link
//! that is not http(s)) means "rebuild": it is only a cache.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::query::ocd::Jurisdiction;
use crate::query::scan::{self, BillRecord, Citation, ControlFlow, VoteEventRecord};

/// Bump when what is saved changes, so an older file is rebuilt.
pub const VOTES_SCHEMA: u32 = 2;

#[derive(Serialize, Deserialize)]
struct SessionVotes {
    schema: u32,
    key: String,
    session: String,
    bills: Vec<SlimBill>,
}

#[derive(Serialize, Deserialize)]
struct SlimBill {
    bill_id: String,
    identifier: String,
    title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    subject: Vec<String>,
    /// `metadata.jurisdiction.name` ("Illinois"), for the coverage report's wording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    jurisdiction_name: Option<String>,
    citation: Citation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    events: Vec<VoteEventRecord>,
}

impl SlimBill {
    fn of(bill: &BillRecord, events: Vec<VoteEventRecord>) -> Self {
        SlimBill {
            bill_id: bill.bill_id.clone(),
            identifier: bill.identifier.clone(),
            title: bill.title().to_string(),
            subject: bill.subjects(),
            jurisdiction_name: bill.jurisdiction_name(),
            citation: bill.citation.clone(),
            events,
        }
    }

    /// The bill as the votes query sees it: `metadata` holds only the fields kept.
    fn record(&self, repos_dir: &Path, jurisdiction: &Jurisdiction, session_id: &str) -> (BillRecord, Vec<VoteEventRecord>) {
        let file = repos_dir.join(&self.citation.repo).join(&self.citation.path);
        let bill = BillRecord {
            jurisdiction: jurisdiction.clone(),
            session_id: session_id.to_string(),
            metadata: json!({
                "identifier": self.identifier,
                "title": self.title,
                "subject": self.subject,
                "jurisdiction": { "name": self.jurisdiction_name },
            }),
            dir: file.parent().map(Path::to_path_buf).unwrap_or_default(),
            bill_id: self.bill_id.clone(),
            identifier: self.identifier.clone(),
            citation: self.citation.clone(),
        };
        (bill, self.events.clone())
    }
}

/// Every bill of `jurisdiction` in `session_id`, with its roll calls, repo by repo, in the
/// order [`scan::for_each_bill`] gives them. Reads the saved index where it is current and
/// saves it where it is not.
pub fn for_each_bill_with_votes<F>(repos_dir: &Path, jurisdiction: &Jurisdiction, session_id: &str, mut visit: F) -> Result<()>
where
    F: FnMut(BillRecord, Vec<VoteEventRecord>) -> Result<ControlFlow>,
{
    let shadowed = crate::git::shadowed_session_dirs(repos_dir);
    let index_root = repos_dir.parent().unwrap_or(repos_dir).join("index");
    for (repo, root) in scan::cloned_roots(repos_dir, jurisdiction) {
        let repo_dir = repos_dir.join(&repo);
        let commit = scan::head_commit(&repo_dir);
        // Not cached unless the files are all HEAD's (`files_commit`).
        let Some(commit_id) = super::files_commit(&repo_dir) else {
            let mut direct = |bill: BillRecord| {
                let events = scan::vote_events(&bill, repos_dir);
                visit(bill, events)
            };
            if scan::for_each_bill_in(repos_dir, jurisdiction, &repo, &commit, &root, Some(session_id), &shadowed, &mut direct)? == ControlFlow::Stop {
                return Ok(());
            }
            continue;
        };
        // A session pair holds this session: it is read there (as for_each_bill_in skips it).
        if shadowed.contains(&root.join(session_id)) {
            continue;
        }
        let path = file_for(&index_root, &repo, session_id);
        let key = key(&commit_id, &repo, session_id);
        let bills = match memo_get(&key) {
            Some(bills) => bills,
            None => match read(&path, &key, session_id) {
                Some(saved) => memo_put(&key, file_bytes(&path), saved.bills),
                None => {
                    let mut bills = Vec::new();
                    scan::for_each_bill_in(repos_dir, jurisdiction, &repo, &commit, &root, Some(session_id), &shadowed, &mut |bill: BillRecord| {
                        let events = scan::vote_events(&bill, repos_dir);
                        bills.push(SlimBill::of(&bill, events));
                        Ok(ControlFlow::Continue)
                    })?;
                    let saved = SessionVotes { schema: VOTES_SCHEMA, key, session: session_id.to_string(), bills };
                    // Not saved if a pull began while these files were read.
                    if super::files_commit(&repo_dir).as_deref() == Some(commit_id.as_str()) {
                        if let Err(error) = write(&path, &saved) {
                            eprintln!("Could not save the votes index to {}: {error}", path.display());
                        }
                    }
                    memo_put(&saved.key, file_bytes(&path), saved.bills)
                }
            },
        };
        for bill in bills.iter() {
            let (bill, events) = bill.record(repos_dir, jurisdiction, session_id);
            if visit(bill, events)? == ControlFlow::Stop {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `<index>/<repo>/votes/<session>.json`, the session made safe as a file name (the file also
/// records the session, and a file for another one is not used).
fn file_for(index_root: &Path, repo: &str, session_id: &str) -> PathBuf {
    let safe: String = session_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    index_root.join(repo).join("votes").join(format!("{safe}.json"))
}

fn key(commit_id: &str, repo: &str, session_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("schema {VOTES_SCHEMA}\ncommit {commit_id}\nrepo {repo}\nsession {session_id}\n"));
    format!("{:x}", hasher.finalize())
}

/// Sessions this process has read, least recently used first, each with its index file's size.
/// A query reads a session up to three times (the coverage report, the `--person` name pass,
/// the votes themselves): kept, the file is parsed once. Up to [`MEMO_BYTES`] of files (the
/// parsed copy is a few times that); past it the least recently used is let go, so a query over
/// every archived session reads some twice rather than holding them all.
/// One session in [`MEMO`]: its key, its index file's size, its bills.
type Memoized = (String, u64, Arc<Vec<SlimBill>>);
static MEMO: Mutex<Vec<Memoized>> = Mutex::new(Vec::new());
const MEMO_BYTES: u64 = 256 * 1024 * 1024;

fn memo_get(key: &str) -> Option<Arc<Vec<SlimBill>>> {
    let mut memo = MEMO.lock().ok()?;
    let at = memo.iter().position(|(k, _, _)| k == key)?;
    let entry = memo.remove(at);
    let bills = entry.2.clone();
    memo.push(entry);
    Some(bills)
}

fn memo_put(key: &str, bytes: u64, bills: Vec<SlimBill>) -> Arc<Vec<SlimBill>> {
    // Not saved (a write failed, or a pull is under way): about what its file would take.
    let bytes = if bytes == 0 { bills.len() as u64 * 4096 } else { bytes };
    let bills = Arc::new(bills);
    if let Ok(mut memo) = MEMO.lock() {
        memo.retain(|(k, _, _)| k != key);
        memo.push((key.to_string(), bytes, bills.clone()));
        while memo.len() > 1 && memo.iter().map(|(_, b, _)| b).sum::<u64>() > MEMO_BYTES {
            memo.remove(0);
        }
    }
    bills
}

/// How much a session takes, for [`MEMO`]: its index file's size (0 when it wasn't saved).
fn file_bytes(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn read(path: &Path, key: &str, session_id: &str) -> Option<SessionVotes> {
    // Parsed from the file as it is read, so its text (tens of MB) is never held whole too.
    let file = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path).ok()?);
    let saved: SessionVotes = serde_json::from_reader(file).ok()?;
    if saved.schema != VOTES_SCHEMA || saved.key != key || saved.session != session_id {
        return None;
    }
    let link_ok = |c: &Citation| c.source_url.as_deref().is_none_or(scan::is_web_url);
    let bad_link = saved.bills.iter().any(|b| !link_ok(&b.citation) || b.events.iter().any(|e| !link_ok(&e.citation)));
    if bad_link {
        return None;
    }
    Some(saved)
}

/// Removes `.votes.tmp-<pid>` files a write that crashed left in `dir`: those an hour old or
/// more (a write in progress elsewhere is far newer).
fn clear_stale_temporaries(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for e in entries.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < hour_ago);
        if old && e.file_name().to_string_lossy().starts_with(".votes.tmp-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn write(path: &Path, saved: &SessionVotes) -> Result<()> {
    let dir = path.parent().expect("votes index path has a parent");
    std::fs::create_dir_all(dir)?;
    clear_stale_temporaries(dir);
    let tmp = dir.join(format!(".votes.tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(saved)?)?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod memo_tests {
    use super::*;

    #[test]
    fn a_session_is_parsed_once_and_the_least_recently_used_goes_past_the_budget() {
        let kept = memo_put("memo-test-a", 10, Vec::new());
        assert!(Arc::ptr_eq(&kept, &memo_get("memo-test-a").unwrap()), "the same parse, not a new one");
        memo_put("memo-test-b", 10, Vec::new());
        memo_get("memo-test-a"); // a is now the most recently used
        memo_put("memo-test-c", MEMO_BYTES, Vec::new());
        assert!(memo_get("memo-test-b").is_none(), "least recently used: let go");
        assert!(memo_get("memo-test-c").is_some(), "the newest stays, even alone past the budget");
    }
}
