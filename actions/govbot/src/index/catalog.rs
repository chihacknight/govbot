//! The bill catalog behind `govbot query catalog`: one compact row per bill, cached per repo.
//!
//! Reading every `metadata.json` takes seconds on a large state (Illinois has ~12,800 bills),
//! which is fine once and too slow for a search box. So the rows are built once per repo and
//! saved to `<govbot_data>/index/<repo-folder>/bills/catalog.json`, next to the change
//! manifest in [`super::store`]. The response shape is `schemas/govbot.query.catalog.schema.json`.
//!
//! A saved catalog is reused only while its key still matches. The key covers everything a
//! row is built from:
//!
//! - the repo's HEAD commit, in full (`govbot clone`/`update` move it),
//! - the content of every `govbot tag` file for the repo's sessions (tag files live in the
//!   workspace, outside the repo, and change without HEAD moving),
//! - which of the repo's sessions are read from a session-pair repo instead (cloning a
//!   pair changes which bills this repo contributes), and
//! - [`CATALOG_SCHEMA`], so a CLI that builds rows differently rebuilds the cache.
//!
//! "Latest action" is [`scan::newest_action`] (the same choice `query bills` makes) capped
//! at today, so a future-dated action (an effective date) becomes the latest one when its
//! day comes. The catalog records the earliest such date as `valid_until` and is rebuilt
//! from that day on.
//!
//! Topics come from `govbot tag` through the reader `query bills --tag` uses
//! ([`TagScores`]). `govbot tag` often scores only part of a session, so a row says which
//! topics apply (`tags`) and which were checked and do not (`tags_below_threshold`); a topic
//! in neither was not checked for that bill. `jurisdictions[].topics` counts, per session,
//! how many bills were scored, and a caveat names every session scored only in part.
//!
//! A repo that is not a git checkout (no HEAD to read) is never cached: there is nothing
//! cheap that says whether it changed.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::query::scan::{self, BillRecord, ControlFlow};
use crate::query::{truncate, Jurisdiction, TagScores};

use super::store::{kind_dir, IndexKind};

/// Bump when [`CatalogRow`], [`TopicCoverage`] or how they are built changes.
pub const CATALOG_SCHEMA: u32 = 3;
const CATALOG_FILE: &str = "catalog.json";

/// Longest title and latest-action text kept in a row, as on the website.
const MAX_TITLE: usize = 300;
const MAX_ACTION_DESC: usize = 200;

/// One bill, as the Explorer's table and search need it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogRow {
    /// Locale code (`il`).
    pub state: String,
    pub session: String,
    /// The bill's identifier as published (`HB 1`).
    pub id: String,
    /// The bill's folder name (`HB1`): with `state` and `session`, the key for `query bill`.
    pub bill: String,
    pub title: String,
    /// `lower`, `upper`, `legislature`, ... from `from_organization`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chamber: Option<String>,
    /// Date of the earliest action (YYYY-MM-DD).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub introduced: Option<String>,
    /// Date of the newest action on or before the build date (YYYY-MM-DD).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_action_desc: Option<String>,
    /// That action's Open States classifications (`passage`, `became-law`, ...), as published.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub latest_action_class: Vec<String>,
    /// Every sponsor's name, primary sponsors first.
    pub sponsors: Vec<String>,
    /// Topics from `govbot tag` whose score clears the topic's threshold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Topics this bill was scored for and does not clear. A topic in neither list was not
    /// checked for this bill: unknown, not "not this topic".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags_below_threshold: Vec<String>,
    /// The legislature's page for the bill (http or https only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `metadata.json`, relative to the repo folder.
    pub path: String,
}

/// How much of one session `govbot tag` scored for one topic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct TopicCoverage {
    topic: String,
    session: String,
    /// Bills in the session.
    bills: usize,
    /// Bills scored for the topic; `None` when the tag file predates `scored_bills`.
    scored: Option<usize>,
}

/// What one repo contributed, and whether its rows came from the cache.
#[derive(Debug, Clone, Serialize)]
struct RepoReport {
    repo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    /// `hit` (read from the cache), `built` (scanned and saved), or `off` (scanned, not
    /// cacheable: not a git checkout, or the cache could not be written).
    cache: &'static str,
    bills: usize,
}

/// One repo's rows, as built or as saved in `catalog.json`.
#[derive(Debug, Serialize, Deserialize)]
struct Catalog {
    schema: u32,
    key: String,
    /// The full HEAD commit the rows were built from (also in `key`).
    commit: String,
    built_at: String,
    /// The first day a future-dated action becomes the latest action of its bill.
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_until: Option<String>,
    topics: Vec<TopicCoverage>,
    bills: Vec<CatalogRow>,
}

/// Every bill of `jurisdiction`, repo by repo, using and refreshing the cache.
///
/// `index_root` is `<govbot_data>/index`; `tags_dir` is where `govbot tag` wrote (the
/// workspace root). `today` is YYYY-MM-DD.
fn jurisdiction_rows(
    repos_dir: &Path,
    index_root: &Path,
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    today: &str,
) -> Result<(Vec<CatalogRow>, Vec<TopicCoverage>, Vec<RepoReport>)> {
    let shadowed = crate::git::shadowed_session_dirs(repos_dir);
    let mut rows = Vec::new();
    let mut topics = Vec::new();
    let mut reports = Vec::new();
    for (repo, root) in scan::cloned_roots(repos_dir, jurisdiction) {
        let repo_dir = repos_dir.join(&repo);
        // Not cached unless the files are all HEAD's (`files_commit`).
        let commit_id = super::files_commit(&repo_dir);
        let sessions: Vec<String> = scan::session_ids(&root)
            .into_iter()
            .filter(|session| !shadowed.contains(&root.join(session)))
            .collect();
        let cache_path = kind_dir(index_root, &repo, IndexKind::Bills).join(CATALOG_FILE);
        let key = match &commit_id {
            Some(id) => Some(cache_key(id, tags_dir, jurisdiction, &sessions)?),
            None => None,
        };

        let cached = key
            .as_deref()
            .and_then(|key| read_cache(&cache_path, key, today));
        let (catalog, cache) = match cached {
            Some(catalog) => (catalog, "hit"),
            None => {
                let scope = RepoScope {
                    repos_dir,
                    tags_dir,
                    jurisdiction,
                    repo: &repo,
                    root: &root,
                };
                let mut catalog = build_repo(&scope, &shadowed, today)?;
                // A pull that began while these files were read: not saved.
                let unchanged = commit_id.is_some() && super::files_commit(&repo_dir) == commit_id;
                let cache = match (key, &commit_id) {
                    (Some(key), Some(id)) if unchanged => {
                        catalog.key = key;
                        catalog.commit = id.clone();
                        match write_cache(&cache_path, &catalog) {
                            Ok(()) => "built",
                            Err(error) => {
                                eprintln!(
                                    "Could not save the bill catalog to {}: {error}",
                                    cache_path.display()
                                );
                                "off"
                            }
                        }
                    }
                    _ => "off",
                };
                (catalog, cache)
            }
        };
        reports.push(RepoReport {
            repo,
            commit: scan::head_commit(&repo_dir),
            cache,
            bills: catalog.bills.len(),
        });
        rows.extend(catalog.bills);
        topics.extend(catalog.topics);
    }
    Ok((rows, topics, reports))
}

/// sha256 over everything a repo's rows are built from (see the module docs).
fn cache_key(
    commit_id: &str,
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    sessions: &[String],
) -> Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(format!("schema {CATALOG_SCHEMA}\ncommit {commit_id}\n"));
    for session in sessions {
        hasher.update(format!("session {session}\n"));
        let dir = TagScores::session_dir(tags_dir, jurisdiction, session);
        for topic in TagScores::topics(tags_dir, jurisdiction, session) {
            let path = dir.join(format!("{topic}.tag.json"));
            let bytes = std::fs::read(&path).map_err(|error| {
                anyhow::anyhow!("Could not read tag file {}: {error}", path.display())
            })?;
            hasher.update(format!("tag {topic} {}\n", bytes.len()));
            hasher.update(&bytes);
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// One cloned repo of a jurisdiction, as [`build_repo`] reads it.
struct RepoScope<'a> {
    repos_dir: &'a Path,
    tags_dir: &'a Path,
    jurisdiction: &'a Jurisdiction,
    repo: &'a str,
    /// The repo's `.../state:<x>/sessions` folder.
    root: &'a Path,
}

/// A session's tag files, loaded once while a repo is scanned.
struct SessionTopics {
    scores: Vec<(String, TagScores)>,
    bills: usize,
    /// Bills scored, per entry of `scores`.
    scored: Vec<usize>,
}

/// Scan one repo. The result's `key` and `commit` are left empty for the caller.
fn build_repo(scope: &RepoScope, shadowed: &HashSet<PathBuf>, today: &str) -> Result<Catalog> {
    let RepoScope {
        repos_dir,
        tags_dir,
        jurisdiction,
        repo,
        root,
    } = *scope;
    eprintln!("Building the bill catalog for {repo}...");
    let commit = scan::head_commit(&repos_dir.join(repo));
    let mut rows = Vec::new();
    let mut valid_until: Option<String> = None;
    let mut sessions: BTreeMap<String, SessionTopics> = BTreeMap::new();
    scan::for_each_bill_in(
        repos_dir,
        jurisdiction,
        repo,
        &commit,
        root,
        None,
        shadowed,
        &mut |bill: BillRecord| {
            if !sessions.contains_key(&bill.session_id) {
                let mut scores = Vec::new();
                for topic in TagScores::topics(tags_dir, jurisdiction, &bill.session_id) {
                    // A file that cannot be read or parsed is an error naming it, as in
                    // `query --tag`: skipping it would show its bills as unscored.
                    if let Some(loaded) =
                        TagScores::load_topic(tags_dir, jurisdiction, &bill.session_id, &topic)?
                    {
                        scores.push((topic, loaded));
                    }
                }
                let scored = vec![0; scores.len()];
                sessions.insert(
                    bill.session_id.clone(),
                    SessionTopics {
                        scores,
                        bills: 0,
                        scored,
                    },
                );
            }
            let session = sessions.get_mut(&bill.session_id).expect("inserted above");
            session.bills += 1;
            let mut tags = Vec::new();
            let mut below = Vec::new();
            for (i, (topic, scores)) in session.scores.iter().enumerate() {
                match scores.applies_to(&bill) {
                    Some(true) => tags.push(topic.clone()),
                    Some(false) => below.push(topic.clone()),
                    None => continue,
                }
                session.scored[i] += 1;
            }
            let (row, next_action) = row_for(&bill, tags, below, today);
            if let Some(next) = next_action {
                if valid_until.as_ref().is_none_or(|current| next < *current) {
                    valid_until = Some(next);
                }
            }
            rows.push(row);
            Ok(ControlFlow::Continue)
        },
    )?;

    let mut topics = Vec::new();
    for (session, found) in sessions {
        for ((topic, scores), scored) in found.scores.into_iter().zip(found.scored) {
            topics.push(TopicCoverage {
                topic,
                session: session.clone(),
                bills: found.bills,
                scored: scores.tracks_coverage().then_some(scored),
            });
        }
    }
    Ok(Catalog {
        schema: CATALOG_SCHEMA,
        key: String::new(),
        commit: String::new(),
        built_at: chrono::Utc::now().to_rfc3339(),
        valid_until,
        topics,
        bills: rows,
    })
}

/// The row for one bill, and the date of its earliest action after `today`, if any.
fn row_for(
    bill: &BillRecord,
    tags: Vec<String>,
    below: Vec<String>,
    today: &str,
) -> (CatalogRow, Option<String>) {
    let mut introduced: Option<&str> = None;
    let mut next_action: Option<&str> = None;
    let dates = bill
        .metadata
        .get("actions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|action| action.get("date").and_then(Value::as_str));
    for date in dates {
        let Some(day) = date.get(..10) else {
            continue;
        };
        if introduced.is_none_or(|first| day < first) {
            introduced = Some(day);
        }
        if day > today && next_action.is_none_or(|next| day < next) {
            next_action = Some(day);
        }
    }

    let latest = scan::newest_action(&bill.metadata, Some(today));
    let latest_action = latest
        .as_ref()
        .map(|(date, _)| date.get(..10).unwrap_or(date).to_string());
    let latest_action_desc = latest
        .as_ref()
        .filter(|(_, description)| !description.is_empty())
        .map(|(_, description)| truncate(description, MAX_ACTION_DESC));

    let latest_action_class: Vec<String> = scan::newest_action_value(&bill.metadata, Some(today))
        .and_then(|action| action.get("classification"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_string))
        .collect();

    let mut sponsorships = bill.sponsorships();
    sponsorships.sort_by_key(|sponsorship| !sponsorship.primary);
    let chamber = scan::pseudo_json_field(bill.metadata.get("from_organization"), "classification");
    let row = CatalogRow {
        state: bill.jurisdiction.locale.clone(),
        session: bill.session_id.clone(),
        id: bill.identifier.clone(),
        bill: bill.bill_id.clone(),
        title: truncate(bill.title(), MAX_TITLE),
        chamber: (!chamber.is_empty()).then_some(chamber),
        introduced: introduced.map(str::to_string),
        latest_action,
        latest_action_desc,
        latest_action_class,
        sponsors: sponsorships
            .into_iter()
            .map(|sponsorship| sponsorship.name)
            .collect(),
        tags,
        tags_below_threshold: below,
        url: bill.citation.source_url.clone(),
        path: bill.citation.path.clone(),
    };
    (row, next_action.map(str::to_string))
}

/// The cached catalog if it is current. Anything wrong with the file (missing, unreadable,
/// another schema or key, past `valid_until`, a link that is not http(s)) just means
/// "rebuild": it is only a cache, and a file someone edited is not trusted.
fn read_cache(path: &Path, key: &str, today: &str) -> Option<Catalog> {
    let raw = std::fs::read(path).ok()?;
    let cached: Catalog = serde_json::from_slice(&raw).ok()?;
    if cached.schema != CATALOG_SCHEMA || cached.key != key {
        return None;
    }
    if cached
        .valid_until
        .as_deref()
        .is_some_and(|until| today >= until)
    {
        return None;
    }
    let bad_link = cached
        .bills
        .iter()
        .any(|row| row.url.as_deref().is_some_and(|url| !scan::is_web_url(url)));
    if bad_link {
        return None;
    }
    Some(cached)
}

/// Write through a temp file, so a reader never sees half a catalog.
fn write_cache(path: &Path, catalog: &Catalog) -> Result<()> {
    let dir = path.parent().expect("catalog path has a parent");
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{CATALOG_FILE}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(catalog)?)?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.into());
    }
    Ok(())
}

/// `jurisdictions[].topics`: per topic, every session's coverage. A session with no tag
/// file for a topic that another session has is listed with `scored: 0` and no `file`.
/// `file` is the tag file relative to the tags folder, as the repos name paths (`repo_path`:
/// `/` between parts and `country:us/state:wy` on every system, though Windows keeps those
/// folders as `country_us/state_wy`), so a screen can name where a topic count came from
/// without any path of this computer, and every system names it the same.
fn topics_json(jurisdiction: &Jurisdiction, rows: &[CatalogRow], coverage: &[TopicCoverage]) -> Vec<Value> {
    let state: Vec<String> = crate::layout::state_dir(jurisdiction.path_segment())
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    let file = |session: &str, topic: &str| {
        crate::layout::repo_path(&format!("{}/sessions/{session}/tags/{topic}.tag.json", state.join("/")))
    };
    let mut bills_per_session: BTreeMap<&str, usize> = BTreeMap::new();
    for row in rows {
        *bills_per_session.entry(row.session.as_str()).or_default() += 1;
    }
    let mut by_topic: BTreeMap<&str, BTreeMap<&str, Option<usize>>> = BTreeMap::new();
    for entry in coverage {
        by_topic
            .entry(entry.topic.as_str())
            .or_default()
            .insert(entry.session.as_str(), entry.scored);
    }
    by_topic
        .into_iter()
        .map(|(topic, scored_by_session)| {
            let sessions: Vec<Value> = bills_per_session
                .iter()
                .map(|(session, bills)| match scored_by_session.get(session) {
                    Some(scored) => json!({ "session": session, "bills": bills, "scored": scored, "file": file(session, topic) }),
                    None => json!({ "session": session, "bills": bills, "scored": 0 }),
                })
                .collect();
            json!({ "topic": topic, "sessions": sessions })
        })
        .collect()
}

/// A caveat for every session a topic covers only in part, or unknowably.
fn topic_caveats(jurisdiction: &Jurisdiction, topics: &[Value]) -> Vec<String> {
    let mut caveats = Vec::new();
    for topic in topics {
        let name = topic["topic"].as_str().unwrap_or_default();
        for session in topic["sessions"].as_array().into_iter().flatten() {
            let id = session["session"].as_str().unwrap_or_default();
            let bills = session["bills"].as_u64().unwrap_or(0);
            match session["scored"].as_u64() {
                Some(scored) if scored >= bills => {}
                Some(scored) => caveats.push(format!(
                    "{} {id}: {scored} of {bills} bills were scored for '{name}'. The other {} \
                     were not checked, so a missing '{name}' tag on them means unknown, not \
                     'not {name}'. Run `govbot tag` for {} to score them.",
                    jurisdiction.locale,
                    bills - scored,
                    jurisdiction.locale
                )),
                None => caveats.push(format!(
                    "{} {id} was tagged for '{name}' before govbot recorded which bills it \
                     scored, so which bills were checked is unknown. Run `govbot tag` for {} \
                     again to record it.",
                    jurisdiction.locale, jurisdiction.locale
                )),
            }
        }
    }
    caveats
}

/// `govbot query catalog`: every bill of the given jurisdictions, as compact rows.
///
/// Unlike the other query kinds this is not capped: it is the whole list, meant to be
/// loaded once and filtered by the caller (the Desktop Explorer). Rows are small, and each
/// carries its repo-relative `path`; `jurisdictions[].repos[]` gives repo and commit.
pub fn run(
    repos_dir: &Path,
    tags_dir: &Path,
    jurisdictions: &[Jurisdiction],
    session: Option<&str>,
) -> Result<Value> {
    let index_root = repos_dir.parent().unwrap_or(repos_dir).join("index");
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let mut bills = Vec::new();
    let mut summaries = Vec::new();
    let mut caveats = Vec::new();
    let mut missing = Vec::new();
    for jurisdiction in jurisdictions {
        // A cloned repo with no sessions yet (a session that has not started) is an
        // empty list, not missing data.
        let cloned = crate::git::repo_folders(&jurisdiction.locale)
            .iter()
            .chain(std::iter::once(&jurisdiction.repo_name()))
            .any(|folder| repos_dir.join(folder).is_dir());
        if !cloned {
            missing.push(jurisdiction.locale.clone());
            continue;
        }
        let (mut rows, coverage, repos) =
            jurisdiction_rows(repos_dir, &index_root, tags_dir, jurisdiction, &today)?;
        if let Some(wanted) = session {
            rows.retain(|row| row.session == wanted);
        }
        let mut sessions: Vec<&str> = rows.iter().map(|row| row.session.as_str()).collect();
        sessions.sort_unstable();
        sessions.dedup();
        let topics = topics_json(jurisdiction, &rows, &coverage);
        caveats.extend(topic_caveats(jurisdiction, &topics));
        summaries.push(json!({
            "locale": jurisdiction.locale,
            "id": jurisdiction.ocd_jurisdiction_id(),
            "sessions": sessions,
            "topics": topics,
            "repos": repos,
        }));
        bills.extend(rows);
    }
    if !missing.is_empty() {
        caveats.insert(
            0,
            format!(
                "Not cloned yet, so nothing here reflects them: {}. Run `govbot clone {}` \
                 first. This is missing data, not an empty record.",
                missing.join(", "),
                missing.join(" ")
            ),
        );
    }

    let mut query = json!({
        "type": "catalog",
        "jurisdictions": jurisdictions
            .iter()
            .map(Jurisdiction::ocd_jurisdiction_id)
            .collect::<Vec<_>>(),
    });
    if let Some(session) = session {
        query["session"] = json!(session);
    }
    let mut response = json!({
        "query": query,
        "jurisdictions": summaries,
        "total": bills.len(),
        "bills": bills,
    });
    if !caveats.is_empty() {
        response["caveats"] = json!(caveats);
    }
    Ok(response)
}
