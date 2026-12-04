//! The bill catalog behind `govbot query catalog`: one compact row per bill, cached per repo.
//!
//! Reading every `metadata.json` takes seconds on a large state (Illinois has ~12,800 bills),
//! which is fine once and too slow for a search box. So the rows are built once per repo and
//! saved to `<govbot_data>/index/<repo-folder>/bills/catalog.json`, next to the change
//! manifest in [`super::store`].
//!
//! A saved catalog is reused only while its key still matches. The key covers everything a
//! row is built from:
//!
//! - the repo's HEAD commit (`govbot clone`/`update` move it),
//! - the content of every `govbot tag` file for the repo's sessions (tag files live in the
//!   workspace, outside the repo, and change without HEAD moving),
//! - which of the repo's sessions are read from a session-pair repo instead (cloning a
//!   pair changes which bills this repo contributes), and
//! - [`CATALOG_SCHEMA`], so a CLI that builds rows differently rebuilds the cache.
//!
//! "Latest action" means the newest action on or before today, as on the website, so a
//! future-dated action (an effective date) becomes the latest one when its day comes. The
//! catalog records the earliest such date as `valid_until` and is rebuilt from that day on.
//!
//! A repo that is not a git checkout (no HEAD to read) is never cached: there is nothing
//! cheap that says whether it changed.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::query::scan::{self, BillRecord, ControlFlow};
use crate::query::{truncate, Jurisdiction};

use super::store::{kind_dir, IndexKind};

/// Bump when [`CatalogRow`] or how it is built changes.
pub const CATALOG_SCHEMA: u32 = 1;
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
    /// Every sponsor's name, primary sponsors first.
    pub sponsors: Vec<String>,
    /// Topics from `govbot tag` whose score clears the topic's threshold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The legislature's page for the bill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `metadata.json`, relative to the repo folder.
    pub path: String,
}

/// What one repo contributed, and whether its rows came from the cache.
#[derive(Debug, Clone, Serialize)]
pub struct RepoReport {
    pub repo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// `hit` (read from the cache), `built` (scanned and saved), or `off` (scanned, not
    /// cacheable: not a git checkout, or the cache could not be written).
    pub cache: &'static str,
    pub bills: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedCatalog {
    schema: u32,
    key: String,
    built_at: String,
    /// The first day a future-dated action becomes the latest action of its bill.
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_until: Option<String>,
    bills: Vec<CatalogRow>,
}

/// Every bill of `jurisdiction`, repo by repo, using and refreshing the cache.
///
/// `index_root` is `<govbot_data>/index`; `tags_dir` is where `govbot tag` wrote (the
/// workspace root). `today` is YYYY-MM-DD.
pub fn jurisdiction_rows(
    repos_dir: &Path,
    index_root: &Path,
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    today: &str,
) -> Result<(Vec<CatalogRow>, Vec<RepoReport>)> {
    let shadowed = crate::git::shadowed_session_dirs(repos_dir);
    let mut rows = Vec::new();
    let mut reports = Vec::new();
    for (repo, root) in scan::cloned_roots(repos_dir, jurisdiction) {
        let commit = scan::head_commit(&repos_dir.join(&repo));
        let sessions: Vec<String> = scan::session_ids(&root)
            .into_iter()
            .filter(|session| !shadowed.contains(&root.join(session)))
            .collect();
        let cache_path = kind_dir(index_root, &repo, IndexKind::Bills).join(CATALOG_FILE);
        let key = match &commit {
            Some(commit) => Some(cache_key(commit, tags_dir, jurisdiction, &sessions)?),
            None => None,
        };

        if let Some(key) = &key {
            if let Some(cached) = read_cache(&cache_path, key, today) {
                reports.push(RepoReport {
                    repo,
                    commit,
                    cache: "hit",
                    bills: cached.bills.len(),
                });
                rows.extend(cached.bills);
                continue;
            }
        }

        let scope = RepoScope {
            repos_dir,
            tags_dir,
            jurisdiction,
            repo: &repo,
            commit: &commit,
            root: &root,
        };
        let (built, valid_until) = build_repo(&scope, &shadowed, today)?;
        let cache = match &key {
            Some(key) => {
                let cached = CachedCatalog {
                    schema: CATALOG_SCHEMA,
                    key: key.clone(),
                    built_at: chrono::Utc::now().to_rfc3339(),
                    valid_until,
                    bills: built,
                };
                let saved = write_cache(&cache_path, &cached);
                if let Err(error) = &saved {
                    eprintln!(
                        "Could not save the bill catalog to {}: {error}",
                        cache_path.display()
                    );
                }
                let state = if saved.is_ok() { "built" } else { "off" };
                rows.extend(cached.bills.iter().cloned());
                reports.push(RepoReport {
                    repo,
                    commit,
                    cache: state,
                    bills: cached.bills.len(),
                });
                continue;
            }
            None => "off",
        };
        reports.push(RepoReport {
            repo,
            commit,
            cache,
            bills: built.len(),
        });
        rows.extend(built);
    }
    Ok((rows, reports))
}

/// sha256 over everything a repo's rows are built from (see the module docs).
fn cache_key(
    commit: &str,
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    sessions: &[String],
) -> Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(format!("schema {CATALOG_SCHEMA}\ncommit {commit}\n"));
    for session in sessions {
        hasher.update(format!("session {session}\n"));
        for (name, path) in tag_files(tags_dir, jurisdiction, session) {
            let bytes = std::fs::read(&path).map_err(|error| {
                anyhow::anyhow!("Could not read tag file {}: {error}", path.display())
            })?;
            hasher.update(format!("tag {name} {}\n", bytes.len()));
            hasher.update(&bytes);
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// `<tags_dir>/country:us/state:<x>/sessions/<session>/tags/<topic>.tag.json`, by topic name.
fn tag_files(
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    session: &str,
) -> Vec<(String, PathBuf)> {
    let dir = tags_dir
        .join("country:us")
        .join(format!("state:{}", jurisdiction.path_segment()))
        .join("sessions")
        .join(session)
        .join("tags");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let topic = name.strip_suffix(".tag.json")?.to_string();
            Some((topic, entry.path()))
        })
        .collect();
    files.sort();
    files
}

/// Topics per bill for one session: bill id or identifier -> topics, sorted.
///
/// A tag file that cannot be read or parsed is an error naming it, as in `query --tag`:
/// skipping it would show its bills as having no topic.
fn session_tags(
    tags_dir: &Path,
    jurisdiction: &Jurisdiction,
    session: &str,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut by_bill: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (topic, path) in tag_files(tags_dir, jurisdiction, session) {
        let raw = std::fs::read_to_string(&path).map_err(|error| {
            anyhow::anyhow!("Could not read tag file {}: {error}", path.display())
        })?;
        let value: serde_json::Value = serde_json::from_str(&raw).map_err(|error| {
            anyhow::anyhow!(
                "Tag file {} is not valid JSON: {error}. Fix or delete it, then run `govbot tag` again.",
                path.display()
            )
        })?;
        let threshold = value
            .pointer("/tag_config/threshold")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.5);
        let Some(bills) = value.get("bills").and_then(serde_json::Value::as_object) else {
            continue;
        };
        for (bill, entry) in bills {
            let score = entry
                .pointer("/score/final_score")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            if score >= threshold {
                by_bill.entry(bill.clone()).or_default().push(topic.clone());
            }
        }
    }
    Ok(by_bill)
}

/// One cloned repo of a jurisdiction, as [`build_repo`] reads it.
struct RepoScope<'a> {
    repos_dir: &'a Path,
    tags_dir: &'a Path,
    jurisdiction: &'a Jurisdiction,
    repo: &'a str,
    commit: &'a Option<String>,
    /// The repo's `.../state:<x>/sessions` folder.
    root: &'a Path,
}

fn build_repo(
    scope: &RepoScope,
    shadowed: &HashSet<PathBuf>,
    today: &str,
) -> Result<(Vec<CatalogRow>, Option<String>)> {
    let RepoScope {
        repos_dir,
        tags_dir,
        jurisdiction,
        repo,
        commit,
        root,
    } = *scope;
    eprintln!("Building the bill catalog for {repo}...");
    let mut rows = Vec::new();
    let mut valid_until: Option<String> = None;
    let mut tags_by_session: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    scan::for_each_bill_in(
        repos_dir,
        jurisdiction,
        repo,
        commit,
        root,
        None,
        shadowed,
        &mut |bill: BillRecord| {
            if !tags_by_session.contains_key(&bill.session_id) {
                let tags = session_tags(tags_dir, jurisdiction, &bill.session_id)?;
                tags_by_session.insert(bill.session_id.clone(), tags);
            }
            let tags = &tags_by_session[&bill.session_id];
            let (row, next_action) = row_for(&bill, tags, today);
            if let Some(next) = next_action {
                if valid_until.as_ref().is_none_or(|current| next < *current) {
                    valid_until = Some(next);
                }
            }
            rows.push(row);
            Ok(ControlFlow::Continue)
        },
    )?;
    Ok((rows, valid_until))
}

/// The row for one bill, and the date of its earliest action after `today`, if any.
fn row_for(
    bill: &BillRecord,
    tags: &BTreeMap<String, Vec<String>>,
    today: &str,
) -> (CatalogRow, Option<String>) {
    let mut introduced: Option<String> = None;
    let mut latest: Option<(String, String)> = None;
    let mut next_action: Option<String> = None;
    let actions = bill
        .metadata
        .get("actions")
        .and_then(serde_json::Value::as_array);
    for action in actions.into_iter().flatten() {
        let Some(date) = action.get("date").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(day) = date.get(..10).filter(|day| day.len() == 10) else {
            continue;
        };
        let day = day.to_string();
        if introduced.as_ref().is_none_or(|first| day < *first) {
            introduced = Some(day.clone());
        }
        if day.as_str() > today {
            if next_action.as_ref().is_none_or(|next| day < *next) {
                next_action = Some(day);
            }
            continue;
        }
        // Ties keep the first action listed on that day, as `max` over dates does on the site.
        if latest.as_ref().is_none_or(|(newest, _)| day > *newest) {
            let description = action
                .get("description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            latest = Some((day, description));
        }
    }

    let mut sponsorships = bill.sponsorships();
    sponsorships.sort_by_key(|sponsorship| !sponsorship.primary);
    let mut topics = tags
        .get(&bill.identifier)
        .or_else(|| tags.get(&bill.bill_id))
        .cloned()
        .unwrap_or_default();
    topics.sort();
    topics.dedup();

    let chamber = scan::pseudo_json_field(bill.metadata.get("from_organization"), "classification");
    let (latest_action, latest_action_desc) = match latest {
        Some((day, description)) if !description.is_empty() => {
            (Some(day), Some(truncate(&description, MAX_ACTION_DESC)))
        }
        Some((day, _)) => (Some(day), None),
        None => (None, None),
    };
    let row = CatalogRow {
        state: bill.jurisdiction.locale.clone(),
        session: bill.session_id.clone(),
        id: bill.identifier.clone(),
        bill: bill.bill_id.clone(),
        title: truncate(bill.title(), MAX_TITLE),
        chamber: (!chamber.is_empty()).then_some(chamber),
        introduced,
        latest_action,
        latest_action_desc,
        sponsors: sponsorships
            .into_iter()
            .map(|sponsorship| sponsorship.name)
            .collect(),
        tags: topics,
        url: bill.citation.source_url.clone(),
        path: bill.citation.path.clone(),
    };
    (row, next_action)
}

/// The cached catalog if it is current. Anything wrong with the file (missing, unreadable,
/// another schema or key, past `valid_until`) just means "rebuild": it is only a cache.
fn read_cache(path: &Path, key: &str, today: &str) -> Option<CachedCatalog> {
    let raw = std::fs::read(path).ok()?;
    let cached: CachedCatalog = serde_json::from_slice(&raw).ok()?;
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
    Some(cached)
}

/// Write through a temp file, so a reader never sees half a catalog.
fn write_cache(path: &Path, cached: &CachedCatalog) -> Result<()> {
    let dir = path.parent().expect("catalog path has a parent");
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{CATALOG_FILE}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(cached)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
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
) -> Result<serde_json::Value> {
    let index_root = repos_dir.parent().unwrap_or(repos_dir).join("index");
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let mut bills = Vec::new();
    let mut summaries = Vec::new();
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
        let (rows, repos) =
            jurisdiction_rows(repos_dir, &index_root, tags_dir, jurisdiction, &today)?;
        let mut sessions: Vec<&str> = rows.iter().map(|row| row.session.as_str()).collect();
        sessions.sort_unstable();
        sessions.dedup();
        summaries.push(serde_json::json!({
            "locale": jurisdiction.locale,
            "id": jurisdiction.ocd_jurisdiction_id(),
            "sessions": sessions,
            "repos": repos,
        }));
        bills.extend(
            rows.into_iter()
                .filter(|row| session.is_none_or(|wanted| row.session == wanted)),
        );
    }

    let mut query = serde_json::json!({
        "type": "catalog",
        "jurisdictions": jurisdictions.iter().map(Jurisdiction::ocd_jurisdiction_id).collect::<Vec<_>>(),
    });
    if let Some(session) = session {
        query["session"] = serde_json::json!(session);
    }
    let mut response = serde_json::json!({
        "query": query,
        "jurisdictions": summaries,
        "total": bills.len(),
        "bills": bills,
    });
    if !missing.is_empty() {
        response["caveats"] = serde_json::json!([format!(
            "Not cloned yet, so nothing here reflects them: {}. Run `govbot clone {}` first. \
             This is missing data, not an empty record.",
            missing.join(", "),
            missing.join(" ")
        )]);
    }
    Ok(response)
}
