//! `govbot query bill`: one bill in full, with its roll calls, for the Desktop Explorer's bill
//! panel.
//!
//! It reads one bill folder, so it costs the same on any state. The bill is found by folder
//! name (the identifier with its spaces removed, as the data repos name folders); only if
//! that finds nothing are the sessions scanned for a bill whose identifier matches.

use std::path::{Component, Path};

use anyhow::Result;
use serde_json::{json, Map, Value};

use super::scan::{self, BillRecord, ControlFlow, VoteEventRecord};
use super::Jurisdiction;

/// The bill `identifier` in `jurisdiction` (optionally in `session`), as one JSON object.
///
/// Not found is an error naming what was searched; the same number in several sessions is
/// an error listing them, so the caller can add `--session` instead of getting the wrong bill.
pub fn run(
    repos_dir: &Path,
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    session: Option<&str>,
    identifier: &str,
) -> Result<Value> {
    let folder: String = identifier.chars().filter(|c| !c.is_whitespace()).collect();
    // Only a plain name is joined onto a path (see `is_plain_name`). Anything else goes
    // straight to comparing identifiers, which never builds a path.
    let mut found = if is_plain_name(&folder) {
        scan::find_bill_folder(repos_dir, jurisdiction, session, &folder)
    } else {
        Vec::new()
    };
    if found.is_empty() {
        found = scan_for_identifier(repos_dir, jurisdiction, session, &folder)?;
    }

    let bill = match found.len() {
        0 => anyhow::bail!(
            "No bill {identifier:?} in {}{}. Check the identifier, or run `govbot clone {}` if it is newer than your copy.",
            jurisdiction.locale,
            session.map(|s| format!(" session {s}")).unwrap_or_default(),
            jurisdiction.locale
        ),
        1 => found.remove(0),
        _ => {
            let sessions: Vec<&str> = found.iter().map(|bill| bill.session_id.as_str()).collect();
            anyhow::bail!(
                "{identifier:?} is in more than one {} session ({}). Add `--session` to pick one.",
                jurisdiction.locale,
                sessions.join(", ")
            )
        }
    };

    let mut query = json!({
        "type": "bill",
        "jurisdiction": jurisdiction.ocd_jurisdiction_id(),
        "identifier": identifier,
    });
    if let Some(session) = session {
        query["session"] = json!(session);
    }
    let mut events = scan::vote_events(&bill, repos_dir);
    events.sort_by(|a, b| a.start_date.cmp(&b.start_date));
    let votes: Vec<Value> = events.iter().map(vote_json).collect();
    let mut answer = json!({
        "query": query,
        "bill": bill_json(&bill),
        "votes": votes,
    });
    // A summary written by `govbot summarize`, if there is one. A damaged summaries file
    // must not hide the bill, so it is reported and the bill still comes back.
    match crate::summary::load(tags_dir, jurisdiction, &bill.session_id) {
        Ok(file) => {
            if let Some(summary) = crate::summary::view_of(file.as_ref(), &bill.bill_id) {
                answer["summary"] = summary;
            }
        }
        Err(error) => answer["summary_error"] = json!(error.to_string()),
    }
    Ok(answer)
}

/// True only for a single plain file name: exactly one `Component::Normal` and nothing else.
/// An allow-list, because a blacklist of `..` and separators misses Windows forms: `C:x` and
/// `C:..` (a drive prefix with no root makes `join` replace the base), `\\server\share`, and
/// NTFS aliases like `HB1.`. Checked on every platform, so Linux tests cover the Windows strings.
fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    let single_normal = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    single_normal
        && !name.ends_with('.')
        && !name.chars().any(|c| c.is_control() || ":*?\"<>|/\\".contains(c))
}

/// Keys that hold a link: `src`, or any key ending in `url`, `uri`, `href` or `link`, case
/// ignored, so `url`, `pdf_url`, `pdfUrl`, `downloadURL` and `href` all count. (`links`, a
/// list of link records, does not: its entries are checked one by one.)
fn is_link_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key == "src" || ["url", "uri", "href", "link"].iter().any(|end| key.ends_with(end))
}

/// Keys that only describe a link. A record left with nothing but these after its link was
/// dropped has nothing to show, so it goes too.
const LINK_METADATA: [&str; 3] = ["note", "media_type", "mime_type"];

/// Copy of `value` where every link is http(s) or gone, like `source_url` is filtered. A link
/// is whatever sits under a link key (see `is_link_key`): it is kept, trimmed, only when it
/// is a string that passes `scan::is_web_url`; a list, object, number or any other string is
/// a dropped link. A data repo is untrusted: a `javascript:` or `file:` link, or a list that
/// a page would turn into one, must never reach a webview.
///
/// Only the bad key is dropped. A record is dropped whole only when it lost a link and is
/// left with nothing but link metadata (`LINK_METADATA`); a list left empty by that goes too.
fn web_links_only(value: &Value) -> Option<Value> {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            let (mut dropped, mut kept) = (false, false);
            for (key, v) in map {
                if is_link_key(key) {
                    match v.as_str().filter(|text| scan::is_web_url(text)) {
                        Some(text) => {
                            out.insert(key.clone(), json!(text.trim()));
                            kept = true;
                        }
                        None => dropped = true,
                    }
                } else if let Some(clean) = web_links_only(v) {
                    out.insert(key.clone(), clean);
                }
            }
            let only_metadata_left = out.keys().all(|key| LINK_METADATA.contains(&key.as_str()));
            if dropped && !kept && only_metadata_left {
                None
            } else {
                Some(Value::Object(out))
            }
        }
        Value::Array(items) => {
            let clean: Vec<Value> = items.iter().filter_map(web_links_only).collect();
            if clean.is_empty() && !items.is_empty() {
                None
            } else {
                Some(Value::Array(clean))
            }
        }
        other => Some(other.clone()),
    }
}

/// The slow path, for a folder named differently from its identifier: compare identifiers
/// with spaces removed and case ignored.
fn scan_for_identifier(
    repos_dir: &Path,
    jurisdiction: &Jurisdiction,
    session: Option<&str>,
    folder: &str,
) -> Result<Vec<BillRecord>> {
    let wanted = folder.to_lowercase();
    let mut found = Vec::new();
    scan::for_each_bill(repos_dir, jurisdiction, session, |bill| {
        let identifier: String = bill
            .identifier
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if identifier.to_lowercase() == wanted {
            found.push(bill);
        }
        Ok(ControlFlow::Continue)
    })?;
    Ok(found)
}

/// The bill's own fields, plus where it is on disk. Fields are copied from `metadata.json`
/// (only those present, links limited to http(s)), so nothing here is inferred.
fn bill_json(bill: &BillRecord) -> Value {
    let mut out = Map::new();
    out.insert("state".into(), json!(bill.jurisdiction.locale));
    out.insert("session".into(), json!(bill.session_id));
    out.insert("id".into(), json!(bill.identifier));
    out.insert("bill".into(), json!(bill.bill_id));
    out.insert("title".into(), json!(bill.title()));
    if let Some(name) = bill.jurisdiction_name() {
        out.insert("jurisdiction_name".into(), json!(name));
    }
    let chamber = scan::pseudo_json_field(bill.metadata.get("from_organization"), "classification");
    if !chamber.is_empty() {
        out.insert("chamber".into(), json!(chamber));
    }
    for key in [
        "classification",
        "subject",
        "abstracts",
        "other_titles",
        "other_identifiers",
        "versions",
        "documents",
        "sources",
        "related_bills",
    ] {
        if let Some(value) = bill
            .metadata
            .get(key)
            .filter(|v| !is_empty(v))
            .and_then(web_links_only)
        {
            out.insert(key.into(), value);
        }
    }
    let sponsorships = bill.sponsorships();
    if !sponsorships.is_empty() {
        out.insert("sponsorships".into(), json!(sponsorships));
    }
    // Oldest first, whatever order the source used (Wyoming lists newest first). The sort
    // is stable, so actions on the same day keep the source's order.
    let mut actions: Vec<Value> = bill
        .metadata
        .get("actions")
        .and_then(Value::as_array)
        .map(|actions| actions.iter().map(action_json).collect())
        .unwrap_or_default();
    actions.sort_by(|a, b| {
        let day = |action: &Value| {
            action
                .get("date")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        day(a).cmp(&day(b))
    });
    if !actions.is_empty() {
        out.insert("actions".into(), json!(actions));
    }
    out.insert("citation".into(), json!(bill.citation));
    out.insert(
        "folder".into(),
        json!(bill.citation.path.trim_end_matches("/metadata.json")),
    );
    Value::Object(out)
}

/// An action without the scraper's bookkeeping (`_processing`, related-entity blobs), with
/// its chamber read out of the pseudo-JSON `organization_id`.
fn action_json(action: &Value) -> Value {
    let mut out = Map::new();
    for key in ["date", "description", "classification"] {
        if let Some(value) = action.get(key).filter(|v| !is_empty(v)) {
            out.insert(key.into(), value.clone());
        }
    }
    let chamber = scan::pseudo_json_field(action.get("organization_id"), "classification");
    if !chamber.is_empty() {
        out.insert("chamber".into(), json!(chamber));
    }
    Value::Object(out)
}

fn vote_json(event: &VoteEventRecord) -> Value {
    let mut out = Map::new();
    out.insert("start_date".into(), json!(event.start_date));
    out.insert("motion_text".into(), json!(event.motion_text));
    out.insert("result".into(), json!(event.result));
    if !event.chamber.is_empty() {
        out.insert("chamber".into(), json!(event.chamber));
    }
    out.insert("counts".into(), json!(event.counts));
    let votes: Vec<Value> = event
        .votes
        .iter()
        .map(|row| {
            let mut vote = json!({ "voter_name": row.voter_name, "option": row.option });
            if !row.note.is_empty() {
                vote["note"] = json!(row.note);
            }
            vote
        })
        .collect();
    out.insert("votes".into(), json!(votes));
    if event.repaired_rows > 0 {
        out.insert("split_rows_repaired".into(), json!(event.repaired_rows));
    }
    out.insert("citation".into(), json!(event.citation));
    Value::Object(out)
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_plain_name_is_joined_onto_a_path() {
        for ok in ["HB0001", "SB12", "hb1", "H.R.1234", "2025-HB1"] {
            assert!(is_plain_name(ok), "{ok}");
        }
        for bad in [
            "", ".", "..", "...", "HB1.", "../x", "a/b", "a\\b", "/abs", "C:x", "C:..", "C:\\x", "\\\\server\\share",
            "HB1::$INDEX_ALLOCATION", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\nb", "a\u{0}b",
        ] {
            assert!(!is_plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn links_that_are_not_http_are_dropped_everywhere() {
        let input = json!({
            "versions": [{ "note": "Enrolled", "links": [
                { "url": "  https://x.gov/a.pdf ", "media_type": "application/pdf" },
                { "url": "javascript:alert(1)" },
                { "url": "data:text/html,x", "note": "gone with its link" },
                { "href": "file:///etc/passwd" },
                { "source_url": "vbscript:x" },
            ] }],
            "documents": [{ "note": "only bad", "links": [{ "url": "javascript:x" }] }],
            "sources": [{ "url": "HTTP://x.gov/b", "note": "page" }, { "url": "ftp://x.gov/c" }],
            "related_bills": [{ "identifier": "HB2", "link": "https://x.gov/hb2", "note": "kept" }],
        });
        let out = web_links_only(&input).unwrap();
        assert_eq!(
            out,
            json!({
                "versions": [{ "note": "Enrolled", "links": [
                    { "url": "https://x.gov/a.pdf", "media_type": "application/pdf" },
                ] }],
                "documents": [{ "note": "only bad" }],
                "sources": [{ "url": "HTTP://x.gov/b", "note": "page" }],
                "related_bills": [{ "identifier": "HB2", "link": "https://x.gov/hb2", "note": "kept" }],
            })
        );
        // A list that is nothing but bad links goes away entirely.
        assert_eq!(web_links_only(&json!([{ "url": "javascript:x" }])), None);
    }

    #[test]
    fn a_link_key_holding_a_list_or_object_is_a_dropped_link() {
        // A page that does `a.href = link.url` turns a one-item array into the string itself.
        assert_eq!(web_links_only(&json!({ "url": ["javascript:x"] })), None);
        assert_eq!(web_links_only(&json!({ "href": { "x": "file:///etc/passwd" } })), None);
        assert_eq!(
            web_links_only(&json!({ "identifier": "HB2", "url": ["https://x.gov/ok"], "n": 1 })),
            Some(json!({ "identifier": "HB2", "n": 1 }))
        );
    }

    #[test]
    fn only_the_bad_link_is_dropped_not_the_record() {
        // Other fields survive; a relative or empty link is a bad link too.
        assert_eq!(
            web_links_only(&json!({ "identifier": "HB2", "url": "/relative", "note": "n" })),
            Some(json!({ "identifier": "HB2", "note": "n" }))
        );
        assert_eq!(
            web_links_only(&json!({ "extras": { "pdf_url": "", "sponsor": "Smith" } })),
            Some(json!({ "extras": { "sponsor": "Smith" } }))
        );
        // Nothing but link metadata left: the record goes.
        assert_eq!(web_links_only(&json!({ "url": "", "note": "n", "media_type": "x" })), None);
        // No link at all is not "dropped": an empty-ish record stays as it is.
        assert_eq!(web_links_only(&json!({ "note": "n" })), Some(json!({ "note": "n" })));
    }

    #[test]
    fn camel_case_and_other_suffix_link_keys_are_filtered() {
        for key in ["pdfUrl", "sourceUrl", "downloadURL", "pdf_url", "docUri", "fileHref", "hyperlink", "SRC", "src"] {
            let bad = json!({ "id": 1, key: "javascript:x" });
            assert_eq!(web_links_only(&bad), Some(json!({ "id": 1 })), "{key}");
            let good = json!({ "id": 1, key: "https://x.gov/a" });
            assert_eq!(web_links_only(&good), Some(good.clone()), "{key}");
        }
    }
}
