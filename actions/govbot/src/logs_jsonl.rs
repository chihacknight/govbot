//! Reading a bill's activity logs, in either layout.
//!
//! Current layout (written by `actions/format/utils/log_jsonl.py`):
//!
//! ```text
//! sessions/{session}/bills/{bill_id}/action_logs.jsonl      # one action per line, append-only; a
//!                                                           #   rewording repeats the action's id
//! sessions/{session}/bills/{bill_id}/vote_event_logs.jsonl  # one roll call per line; a correction
//!                                                           #   repeats the vote's id later on
//! ```
//!
//! Readers show the last line per id (the current wording or version); earlier lines
//! are the history. An action keeps its first line's `first_seen`, a vote takes the
//! correction's. A vote is also the same vote as an earlier line with another id when
//! [`vote_identity`] says so: a correction the writer once failed to match (IL's
//! 2026-12-05 re-scrape renamed committee motions, so 7,082 roll calls got a second id;
//! Congress moved a Senate vote from 09:40 to 21:40). The writer
//! (`actions/format/utils/log_jsonl.py`, `_find_vote`) uses the same rule.
//!
//! Each line is `{"id", "first_seen", "chamber", "action" | "vote_event", "bill_id"}`.
//!
//! Old layout, still in repos not yet converted: one file per entry in
//! `bills/{bill_id}/logs/`, named `{YYYYMMDDTHHMMSSZ}_{slug}.json`,
//! `{ts}.classification.{c}.{chamber}.json`, `{ts}.vote_event.pass.{chamber}.json` or
//! `{ts}_vote_event_{result}.json`, plus symlinks to them under `sessions/{session}/logs/`.
//!
//! Every reader gets the same [`LogRecord`] whichever layout a bill is in, carrying the
//! entry in the shape the old files held (`{"action": …, "bill_id": …}` for an action,
//! the bare vote event for a vote), so what `govbot logs` prints doesn't depend on the
//! layout.

use serde_json::Value;
use std::path::{Path, PathBuf};

pub const ACTION_LOG_FILE: &str = "action_logs.jsonl";
pub const VOTE_EVENT_LOG_FILE: &str = "vote_event_logs.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Action,
    VoteEvent,
}

#[derive(Debug, Clone)]
pub struct LogRecord {
    pub kind: LogKind,
    /// The entry as the old per-entry files held it.
    pub value: Value,
    /// The file the entry was read from.
    pub file: PathBuf,
    /// The bill folder (`…/bills/{bill_id}`), where `metadata.json` lives.
    pub bill_dir: PathBuf,
    /// For a `.jsonl` line, the line's `id`; appended to the file path as `#{id}` it
    /// names this entry stably (an RSS guid, a reference someone can grep for).
    pub anchor: Option<String>,
    /// 1-based line number in the `.jsonl` file (citations use `#L{n}`).
    pub line: Option<usize>,
    /// The government's date for the entry as `YYYYMMDDTHHMMSSZ`, in the source's own
    /// clock time like the old filenames.
    pub timestamp: Option<String>,
    /// When Govbot first recorded it (only in the current layout).
    pub first_seen: Option<String>,
}

/// `2025-01-29T02:27:03+00:00` or `2025-03-27` -> `20250129T022703Z` / `20250327T000000Z`.
///
/// Mirrors `format_timestamp` in actions/format: the wall-clock time as written, no
/// conversion to UTC, so both layouts produce the same value for the same entry.
pub fn timestamp_of(date: &str) -> Option<String> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime};
    let naive = DateTime::parse_from_rfc3339(date)
        .map(|dt| dt.naive_local())
        .or_else(|_| NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%M:%S"))
        .or_else(|_| NaiveDate::parse_from_str(date, "%Y-%m-%d").map(|d| d.and_hms_opt(0, 0, 0).unwrap()))
        .ok()?;
    Some(naive.format("%Y%m%dT%H%M%SZ").to_string())
}

/// The `YYYYMMDDTHHMMSSZ` prefix of an old log filename, in either naming form.
fn timestamp_prefix(file_name: &str) -> Option<String> {
    let prefix = file_name.get(..16)?;
    let bytes = prefix.as_bytes();
    let ok = bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'T'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'Z';
    ok.then(|| prefix.to_string())
}

fn is_named(path: &Path, name: &str) -> bool {
    path.file_name().and_then(|n| n.to_str()) == Some(name)
}

/// Whether `path` sits directly in a bill folder (`…/bills/{bill_id}/{file}`).
fn in_bill_folder(path: &Path) -> bool {
    path.parent()
        .and_then(Path::parent)
        .is_some_and(|bills| is_named(bills, "bills"))
}

/// Whether an old-layout filename is a vote event, in either naming form.
pub fn is_legacy_vote_file(file_name: &str) -> bool {
    file_name.contains(".vote_event.") || file_name.contains("_vote_event_")
}

/// Every log entry in the file at `path`, or `None` if `path` isn't a bill log file.
///
/// Only real files directly under a bill count: the old `sessions/{s}/logs/` folder
/// only held symlinks to them, and reading it too doubled every entry. Callers should
/// skip symlinks (`std::fs::symlink_metadata`, or jwalk's `file_type()`, which does not
/// follow them); this function refuses the session-level folder by its position.
pub fn read_log_records(path: &Path) -> Option<Vec<LogRecord>> {
    if is_named(path, ACTION_LOG_FILE) && in_bill_folder(path) {
        return Some(read_jsonl(path, LogKind::Action));
    }
    if is_named(path, VOTE_EVENT_LOG_FILE) && in_bill_folder(path) {
        return Some(read_jsonl(path, LogKind::VoteEvent));
    }
    // Old layout: …/bills/{bill_id}/logs/{file}.json
    let logs_dir = path.parent()?;
    let is_legacy = path.extension().and_then(|e| e.to_str()) == Some("json")
        && is_named(logs_dir, "logs")
        && in_bill_folder(logs_dir);
    if !is_legacy {
        return None;
    }
    Some(read_legacy(path).into_iter().collect())
}

fn read_legacy(path: &Path) -> Option<LogRecord> {
    let file_name = path.file_name()?.to_str()?;
    let contents = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading {}: {}", path.display(), e);
            return None;
        }
    };
    let value: Value = match serde_json::from_str(&contents) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("Error parsing JSON from {}: {}", path.display(), e);
            return None;
        }
    };
    let kind = if value.get("action").is_some() || !is_legacy_vote_file(file_name) {
        LogKind::Action
    } else {
        LogKind::VoteEvent
    };
    Some(LogRecord {
        kind,
        value,
        file: path.to_path_buf(),
        bill_dir: path.parent()?.parent()?.to_path_buf(),
        anchor: None,
        line: None,
        timestamp: timestamp_prefix(file_name),
        first_seen: None,
    })
}

fn read_jsonl(path: &Path, kind: LogKind) -> Vec<LogRecord> {
    let contents = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading {}: {}", path.display(), e);
            return Vec::new();
        }
    };
    let Some(bill_dir) = path.parent().map(Path::to_path_buf) else {
        return Vec::new();
    };

    let mut records: Vec<LogRecord> = Vec::new();
    let mut index_of: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    // Votes only: each record's identity, and where each identity sits.
    let mut identities: Vec<Option<VoteIdentity>> = Vec::new();
    let mut identity_of: std::collections::HashMap<VoteIdentity, usize> = std::collections::HashMap::new();
    for (index, raw) in contents.lines().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        let line: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("Error parsing JSON from {} line {}: {}", path.display(), index + 1, e);
                continue;
            }
        };
        let id = line.get("id").and_then(Value::as_str).map(str::to_string);
        let first_seen = line.get("first_seen").and_then(Value::as_str).map(str::to_string);
        let (value, date) = match kind {
            LogKind::Action => {
                let action = line.get("action").cloned().unwrap_or(Value::Null);
                let date = action.get("occurred_at").and_then(Value::as_str).map(str::to_string);
                let mut legacy = serde_json::Map::new();
                legacy.insert("action".into(), action);
                legacy.insert("bill_id".into(), line.get("bill_id").cloned().unwrap_or(Value::Null));
                (Value::Object(legacy), date)
            }
            LogKind::VoteEvent => {
                let vote = line.get("vote_event").cloned().unwrap_or(Value::Null);
                let date = vote.get("start_date").and_then(Value::as_str).map(str::to_string);
                (vote, date)
            }
        };
        let record = LogRecord {
            kind,
            value,
            file: path.to_path_buf(),
            bill_dir: bill_dir.clone(),
            anchor: id.clone(),
            line: Some(index + 1),
            timestamp: date.as_deref().and_then(timestamp_of),
            first_seen,
        };
        // A correction repeats the id of the entry it corrects: keep only the newest
        // version of each entry, in the position the entry first appeared.
        // - A vote correction (result, counts, member votes) is news, so it carries
        //   its own first_seen.
        // - An action correction is the scraper rewording an action it already
        //   published (MT "(H) First Reading" -> "(H) 1st Reading"); that isn't news,
        //   so it keeps the first line's first_seen.
        // A vote is also matched by its identity (see vote_identity). Two different keys of
        // one form under one id are two votes (IL HB 4340: two committee roll call PDFs, one
        // day, equal counts); a key that changed form is the scraper renaming its keys, and
        // the id decides (NC moved from `[H]-285` to the roll call transcript's URL).
        let identity = if kind == LogKind::VoteEvent { vote_identity(&record.value) } else { None };
        let by_id = id.as_ref().and_then(|id| index_of.get(id)).copied().filter(|&at| {
            !matches!((&identities[at], &identity), (Some(VoteIdentity::Document(a)), Some(VoteIdentity::Document(b))) if a != b && key_form(a) == key_form(b))
        });
        if let Some(at) = by_id.or_else(|| identity.as_ref().and_then(|i| identity_of.get(i)).copied()) {
            let first_seen = records[at].first_seen.clone();
            records[at] = record;
            if kind == LogKind::Action {
                records[at].first_seen = first_seen;
            }
            if let Some(id) = id {
                index_of.insert(id, at);
            }
            if let Some(identity) = identity {
                identity_of.insert(identity.clone(), at);
                identities[at] = Some(identity);
            }
            continue;
        }
        if let Some(id) = id {
            index_of.insert(id, records.len());
        }
        if let Some(identity) = &identity {
            identity_of.insert(identity.clone(), records.len());
        }
        identities.push(identity);
        records.push(record);
    }
    records
}

/// What makes two logged votes the same roll call, whatever their ids.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum VoteIdentity {
    /// The scraper's `dedupe_key`: Open States' own identity for a roll call (IL, CA: the
    /// roll call's own document). Two votes that both have one are the same exactly when
    /// it matches.
    Document(String),
    /// The roll-call identifier with the day (not the time: Congress corrected 09:40 to
    /// 21:40) and the motion (spaces squashed): some scrapers reuse one identifier across
    /// different votes (VA's document number, MT's committee and floor votes).
    Identifier(String, String, String),
}

/// `dedupe_key`s that are a vote's place in a list, not an identity: CA's is the bill's
/// vote page plus `#0`, `#1`... (0 to 13 in 2025-26), and the numbers move when a vote is
/// added or dropped (AB 1685 `#6` was "Set For Hearing" on 06-30, later "Placed on suspense
/// file" on 08-03). The writer skips the same keys (`POSITIONAL_DEDUPE_KEYS` in
/// `actions/format/utils/log_jsonl.py`).
const POSITIONAL_DEDUPE_KEYS: &[&str] = &["leginfo.legislature.ca.gov/faces/billVotesClient.xhtml"];

/// A `dedupe_key`'s form: its website for a URL, else "" (NC's `[H]-285`).
fn key_form(key: &str) -> String {
    key.split_once("://").map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase()).unwrap_or_default()
}

/// A vote's identity, if it has one; a vote with neither a `dedupe_key` nor an
/// identifier is matched by its id alone.
fn vote_identity(vote: &Value) -> Option<VoteIdentity> {
    let text = |k: &str| vote.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let document = text("dedupe_key").filter(|k| !POSITIONAL_DEDUPE_KEYS.iter().any(|p| k.contains(p)));
    if let Some(key) = document {
        return Some(VoteIdentity::Document(key.to_string()));
    }
    let identifier = text("identifier")?;
    let day = text("start_date")?.get(..10)?;
    let motion = text("motion_text").unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    Some(VoteIdentity::Identifier(identifier.to_string(), day.to_string(), motion))
}

/// Every log entry for one bill folder, in either layout: the `.jsonl` files if
/// present, else the old `logs/` files (real files only, sorted by name).
pub fn bill_log_records(bill_dir: &Path) -> Vec<LogRecord> {
    let mut out = Vec::new();
    let mut found_jsonl = false;
    for name in [ACTION_LOG_FILE, VOTE_EVENT_LOG_FILE] {
        let path = bill_dir.join(name);
        if path.is_file() {
            found_jsonl = true;
            out.extend(read_log_records(&path).unwrap_or_default());
        }
    }
    if found_jsonl {
        return out;
    }
    let Ok(entries) = std::fs::read_dir(bill_dir.join("logs")) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .collect();
    paths.sort();
    for path in paths {
        out.extend(read_log_records(&path).unwrap_or_default());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_match_the_old_filenames() {
        assert_eq!(timestamp_of("2025-01-29T02:27:03+00:00").as_deref(), Some("20250129T022703Z"));
        // Not converted to UTC: the old filenames kept the source's clock time.
        assert_eq!(timestamp_of("2026-03-18T04:00:00-05:00").as_deref(), Some("20260318T040000Z"));
        assert_eq!(timestamp_of("2025-03-27").as_deref(), Some("20250327T000000Z"));
        assert_eq!(timestamp_of("no_date"), None);
        assert_eq!(timestamp_prefix("20250131T030931Z.classification.introduction.lower.json").as_deref(), Some("20250131T030931Z"));
        assert_eq!(timestamp_prefix("20250129T022703Z_bill_number_assigned.json").as_deref(), Some("20250129T022703Z"));
        assert_eq!(timestamp_prefix("None_bill.json"), None);
    }

    fn bill(dir: &Path) -> PathBuf {
        let bill = dir.join(crate::layout::state_dir("wy")).join("sessions/2025/bills/SF0001");
        std::fs::create_dir_all(&bill).unwrap();
        bill
    }

    #[test]
    fn reads_jsonl_lines_and_keeps_the_newest_vote_version() {
        let tmp = tempfile::tempdir().unwrap();
        let bill = bill(tmp.path());
        std::fs::write(
            bill.join(ACTION_LOG_FILE),
            r#"{"id": "a1", "first_seen": "2026-09-29T10:33:32+00:00", "chamber": "upper", "action": {"description": "Introduced", "occurred_at": "2025-01-14T21:05:15+00:00"}, "bill_id": "SF0001"}
"#,
        )
        .unwrap();
        std::fs::write(
            bill.join(VOTE_EVENT_LOG_FILE),
            concat!(
                r#"{"id": "v1", "first_seen": null, "chamber": "upper", "vote_event": {"start_date": "2025-02-05T17:30:55+00:00", "result": "fail", "bill_identifier": "SF0001"}, "bill_id": "SF0001"}"#, "\n",
                r#"{"id": "v2", "first_seen": null, "chamber": "upper", "vote_event": {"start_date": "2025-02-06T10:00:00+00:00", "result": "pass", "bill_identifier": "SF0001"}, "bill_id": "SF0001"}"#, "\n",
                r#"{"id": "v1", "first_seen": "2026-09-29T10:33:32+00:00", "chamber": "upper", "vote_event": {"start_date": "2025-02-05T17:30:55+00:00", "result": "pass", "bill_identifier": "SF0001"}, "bill_id": "SF0001"}"#, "\n",
            ),
        )
        .unwrap();

        let records = bill_log_records(&bill);
        assert_eq!(records.len(), 3);
        let action = &records[0];
        assert_eq!(action.kind, LogKind::Action);
        assert_eq!(action.value["action"]["description"], "Introduced");
        assert_eq!(action.value["bill_id"], "SF0001");
        assert_eq!(action.timestamp.as_deref(), Some("20250114T210515Z"));
        assert_eq!(action.first_seen.as_deref(), Some("2026-09-29T10:33:32+00:00"));

        let votes: Vec<_> = records.iter().filter(|r| r.kind == LogKind::VoteEvent).collect();
        assert_eq!(votes.len(), 2);
        assert_eq!(votes[0].anchor.as_deref(), Some("v1"));
        assert_eq!(votes[0].value["result"], "pass", "the correction replaces the first version");
        assert_eq!(votes[0].line, Some(3));
        assert_eq!(votes[0].first_seen.as_deref(), Some("2026-09-29T10:33:32+00:00"), "a vote correction is news");
    }

    #[test]
    fn a_reworded_action_shows_once_in_its_new_wording_and_keeps_its_first_seen() {
        // MT 2026-08-10: "(H) First Reading" -> "(H) 1st Reading" on every past bill.
        let tmp = tempfile::tempdir().unwrap();
        let bill = bill(tmp.path());
        std::fs::write(
            bill.join(ACTION_LOG_FILE),
            concat!(
                r#"{"id": "a1", "first_seen": "2025-11-27T09:41:00+00:00", "chamber": "lower", "action": {"description": "(H) First Reading", "occurred_at": "2025-02-26T15:00:00+00:00"}, "bill_id": "HB794"}"#, "\n",
                r#"{"id": "a2", "first_seen": "2025-11-27T09:41:00+00:00", "chamber": "lower", "action": {"description": "(H) Referred to Committee", "occurred_at": "2025-02-27T15:00:00+00:00"}, "bill_id": "HB794"}"#, "\n",
                r#"{"id": "a1", "first_seen": "2026-08-10T07:00:00+00:00", "chamber": "lower", "action": {"description": "(H) 1st Reading", "occurred_at": "2025-02-26T15:00:00+00:00"}, "bill_id": "HB794"}"#, "\n",
            ),
        )
        .unwrap();
        let records = bill_log_records(&bill);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].value["action"]["description"], "(H) 1st Reading");
        assert_eq!(records[0].first_seen.as_deref(), Some("2025-11-27T09:41:00+00:00"), "a rewording isn't news");
        assert_eq!(records[0].line, Some(3));
        assert_eq!(records[1].anchor.as_deref(), Some("a2"));
    }

    #[test]
    fn reads_the_old_layout_and_ignores_the_session_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let bill = bill(tmp.path());
        std::fs::create_dir_all(bill.join("logs")).unwrap();
        let action = bill.join("logs/20250131T030931Z.classification.introduction.lower.json");
        std::fs::write(&action, r#"{"action": {"description": "Introduced"}, "bill_id": "SF0001"}"#).unwrap();
        std::fs::write(bill.join("logs/20250205T173055Z_vote_event_fail.json"), r#"{"result": "fail", "motion_text": "x"}"#).unwrap();
        let session_logs = tmp.path().join(crate::layout::state_dir("wy")).join("sessions/2025/logs");
        std::fs::create_dir_all(&session_logs).unwrap();
        let copy = session_logs.join("20250131T030931Z.classification.introduction.lower.json");
        std::fs::copy(&action, &copy).unwrap();

        let records = bill_log_records(&bill);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].timestamp.as_deref(), Some("20250131T030931Z"), "dotted names get a timestamp too");
        assert_eq!(records[1].kind, LogKind::VoteEvent);
        assert!(read_log_records(&copy).is_none(), "the session-level folder is not a bill log");
    }

    fn vote_line(id: &str, seen: &str, vote: Value) -> String {
        serde_json::json!({ "id": id, "first_seen": seen, "chamber": "lower", "vote_event": vote, "bill_id": "SF0001" }).to_string() + "\n"
    }

    fn votes_read(bill: &Path, lines: &[String]) -> Vec<Value> {
        std::fs::write(bill.join(VOTE_EVENT_LOG_FILE), lines.concat()).unwrap();
        bill_log_records(bill).into_iter().filter(|r| r.kind == LogKind::VoteEvent).map(|r| r.value).collect()
    }

    #[test]
    fn one_roll_call_logged_under_two_ids_is_read_once_as_its_newest_version() {
        let tmp = tempfile::tempdir().unwrap();
        let bill = bill(tmp.path());
        let pdf = "https://ilga.gov/Documents/legislation/votehistory/104/house/committeevotes/10400HB2146_42108.pdf";
        let other_pdf = "https://ilga.gov/Documents/legislation/votehistory/104/house/committeevotes/10400HB2146SFA1_42109.pdf";
        let il = |motion: &str, key: &str, yes: u64| serde_json::json!({ "identifier": "", "motion_text": motion, "start_date": "2025-03-12", "dedupe_key": key, "result": "pass", "counts": [{ "option": "yes", "value": yes }], "votes": [] });
        // IL: the re-scrape renamed the committee motion, so the writer logged the correction
        // under a new id. Read once, as the newest version, where it first appeared.
        let read = votes_read(&bill, &[
            vote_line("20250312T000000Z.vote_event.pass.lower", "2025-11-27T09:18:39+00:00", il("Executive", pdf, 11)),
            vote_line("20250313T000000Z.vote_event.pass.lower", "2025-11-27T09:18:39+00:00", serde_json::json!({ "identifier": "", "motion_text": "Third Reading", "start_date": "2025-03-13", "result": "pass", "votes": [] })),
            vote_line("20250312T000000Z.vote_event.pass.lower~77326a2d", "2026-12-05T18:35:20Z", il("Do Pass", pdf, 12)),
        ]);
        assert_eq!(read.len(), 2, "{read:?}");
        assert_eq!(read[0]["motion_text"], "Do Pass");
        assert_eq!(read[0]["counts"][0]["value"], 12);
        assert_eq!(read[1]["motion_text"], "Third Reading");

        // Two roll calls their own documents tell apart stay two, even under one id (IL HB4340:
        // two committee votes the same day, same motion and counts).
        let read = votes_read(&bill, &[
            vote_line("20260520T000000Z.vote_event.pass.upper", "2026-07-13T17:55:28-05:00", il("Executive", pdf, 11)),
            vote_line("20260520T000000Z.vote_event.pass.upper", "2026-07-13T17:55:28-05:00", il("Executive", other_pdf, 11)),
        ]);
        assert_eq!(read.len(), 2, "{read:?}");
        // NC renamed its keys (`[H]-285` became the transcript's URL) under the same ids,
        // with a correction (abstain became not voting): the same vote, read once.
        let nc = |key: &str, option: &str| serde_json::json!({ "identifier": "", "motion_text": "Second Reading", "start_date": "2025-03-11T16:22:00-04:00", "dedupe_key": key, "counts": [{ "option": "yes", "value": 115 }], "votes": [{ "option": option, "voter_name": "Cairns" }] });
        let read = votes_read(&bill, &[
            vote_line("20250311T162200Z.vote_event.pass.lower", "2025-11-27T09:18:39+00:00", nc("[H]-285", "abstain")),
            vote_line("20250311T162200Z.vote_event.pass.lower", "2026-11-28T09:00:00Z", nc("https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/H/285", "not voting")),
        ]);
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(read[0]["dedupe_key"], "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/H/285");
        // ...and a later correction of either still lands on it, by id or by document.
        let read = votes_read(&bill, &[
            vote_line("x", "2026-01-01T00:00:00Z", il("Do Pass", pdf, 9)),
            vote_line("x", "2026-01-01T00:00:00Z", il("Do Pass, Amendment 1", other_pdf, 9)),
            vote_line("y", "2026-02-01T00:00:00Z", il("Do Pass, Amendment 1", other_pdf, 10)),
        ]);
        assert_eq!(read.len(), 2, "{read:?}");
        assert_eq!(read[1]["counts"][0]["value"], 10);

        // CA's key is the vote's place on the bill's page, and places move: not one vote.
        let ca = "http://leginfo.legislature.ca.gov/faces/billVotesClient.xhtml?bill_id=202520260AB1685#6";
        let read = votes_read(&bill, &[
            vote_line("20260630T070000Z.vote_event.pass.lower", "2026-07-01T00:00:00Z", serde_json::json!({ "identifier": "", "motion_text": "Set For Hearing [06-30-2026]", "start_date": "2026-06-30T07:00:00+00:00", "dedupe_key": ca, "votes": [] })),
            vote_line("20260803T070000Z.vote_event.pass.lower", "2026-08-04T00:00:00Z", serde_json::json!({ "identifier": "", "motion_text": "Placed on suspense file", "start_date": "2026-08-03T07:00:00+00:00", "dedupe_key": ca, "votes": [] })),
        ]);
        assert_eq!(read.len(), 2, "{read:?}");
    }

    #[test]
    fn congress_corrects_a_votes_time_under_a_new_id_and_it_is_read_once() {
        let tmp = tempfile::tempdir().unwrap();
        let bill = bill(tmp.path());
        let senate = |at: &str, id: &str, motion: &str| serde_json::json!({ "identifier": id, "motion_text": motion, "start_date": at, "result": "pass", "votes": [] });
        let motion = "On the Motion (Motion to Concur in the House Amendment to the Senate Amendment to H.R. 6644 with an Amendment (SA 5823))";
        let read = votes_read(&bill, &[
            vote_line("20260622T094000Z.vote_event.pass.upper", "2026-07-13T22:40:54-05:00", senate("2026-06-22T09:40:00+00:00", "us-2026-upper-182", motion)),
            vote_line("20260622T214000Z.vote_event.pass.upper", "2026-11-27T21:19:19Z", senate("2026-06-22T21:40:00+00:00", "us-2026-upper-182", &format!("  {motion} "))),
        ]);
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(read[0]["start_date"], "2026-06-22T21:40:00+00:00");

        // Not the same vote: another identifier, another day, or another motion under one
        // reused identifier (VA's document number on every procedural entry of a day).
        let read = votes_read(&bill, &[
            vote_line("a", "2026-01-01T00:00:00Z", senate("2026-06-22T09:40:00+00:00", "us-2026-upper-182", motion)),
            vote_line("b", "2026-01-01T00:00:00Z", senate("2026-06-22T10:40:00+00:00", "us-2026-upper-183", motion)),
            vote_line("c", "2026-01-01T00:00:00Z", senate("2026-06-23T09:40:00+00:00", "us-2026-upper-182", motion)),
            vote_line("d", "2026-01-01T00:00:00Z", senate("2026-01-13", "26200060D", "Presented")),
            vote_line("e", "2026-01-01T00:00:00Z", senate("2026-01-13", "26200060D", "Laid on Clerk's Desk")),
        ]);
        assert_eq!(read.len(), 5, "{read:?}");

        // No document key and no identifier: matched by id alone, as before.
        let bare = |n: u64| serde_json::json!({ "motion_text": "Third Reading", "start_date": "2026-03-01", "counts": [{ "option": "yes", "value": n }], "votes": [] });
        let read = votes_read(&bill, &[vote_line("p", "2026-01-01T00:00:00Z", bare(1)), vote_line("q", "2026-01-02T00:00:00Z", bare(2)), vote_line("p", "2026-01-03T00:00:00Z", bare(3))]);
        assert_eq!(read.iter().map(|v| v["counts"][0]["value"].as_u64().unwrap()).collect::<Vec<_>>(), vec![3, 2]);
    }
}
