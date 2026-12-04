//! The Explorer's bill panel and cross-state search: two Tauri commands over the CLI.
//!
//! - `explorer_bill` runs `govbot query bill` (one bill in full, with its roll calls) and
//!   adds where the bill's folder is on this computer, for "Show in folder".
//! - `explorer_search` runs `govbot query catalog` for the downloaded jurisdictions (the CLI
//!   caches each repo's rows, so this is a file read after the first time), keeps them in
//!   memory for a short while, and answers a search box with the site's rules: every word
//!   must appear in the id, title, sponsors, topics or state.
//!
//! Both run the app's own copy of the CLI with an argument list, never a shell string, and
//! pass what the person typed as `--flag=value` so a value can't be read as an option.

use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{app_cli, blocking, command, data_dir, run_checked};

/// How many matches one search returns (the site shows 60 per section).
const SEARCH_LIMIT: usize = 60;
/// How long loaded catalogs are reused before the CLI is asked again (it answers from its
/// own per-repo cache, so asking is cheap; this only spares the megabytes of JSON).
const CACHE_FOR: Duration = Duration::from_secs(30);

/// A language-neutral code like `il`, `us`, `dc`: what the catalog and the CLI use.
fn is_code(s: &str) -> bool {
    !s.is_empty() && s.len() <= 24 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

// ---- one bill ------------------------------------------------------------------------

/// A bill folder inside `repos_dir`: `<repo>/<path to metadata.json, without the file>`.
/// None if either part tries to leave the repos folder (a data repo is not trusted).
/// Components are checked one by one, so `..`, a drive prefix or a leading slash are refused
/// on every platform.
fn bill_folder_on_disk(repos_dir: &Path, repo: &str, path: &str) -> Option<PathBuf> {
    let mut out = repos_dir.to_path_buf();
    let mut any = false;
    for part in std::iter::once(repo).chain(path.split('/')) {
        if part.is_empty() || part.ends_with('.') || part.chars().any(|c| c.is_control() || "\\*?\"<>|".contains(c)) {
            return None;
        }
        // A part may hold a ':' (`country:us`), which Path would read as a drive on Windows,
        // so it is joined as text after checking the rest of the part is a normal name.
        if !matches!(Path::new(part).components().next(), Some(Component::Normal(_)) | None)
            && !part.contains(':')
        {
            return None;
        }
        if part == ".." || part == "." {
            return None;
        }
        out.push(part);
        any = true;
    }
    any.then_some(out)
}

/// The panel's data: the CLI's `bill` and `votes`, plus `folder`, the bill's folder on disk.
fn bill_inner(state: &str, session: &str, id: &str) -> Result<Value, String> {
    if !is_code(state) {
        return Err(format!("{state:?} is not a jurisdiction code"));
    }
    let mut c = command(app_cli());
    c.args(["query", "bill"])
        .arg(format!("--jurisdiction={state}"))
        .arg(format!("--identifier={id}"))
        .arg(format!("--govbot-dir={}", data_dir().display()));
    if !session.is_empty() {
        c.arg(format!("--session={session}"));
    }
    let text = run_checked(c, "govbot query bill")?;
    let mut out: Value = serde_json::from_str(&text).map_err(|e| format!("reading govbot's answer: {e}"))?;
    let repos_dir = data_dir().join("repos");
    let cite = &out["bill"]["citation"];
    let repo = cite["repo"].as_str().unwrap_or_default();
    let path = cite["path"].as_str().unwrap_or_default();
    // The citation names metadata.json; the folder is its parent.
    let folder = path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or(path);
    let on_disk = bill_folder_on_disk(&repos_dir, repo, folder).filter(|p| p.is_dir());
    out["folder"] = json!(on_disk.map(|p| p.display().to_string()));
    Ok(out)
}

#[tauri::command]
pub async fn explorer_bill(state: String, session: String, id: String) -> Result<Value, String> {
    blocking(move || bill_inner(&state, &session, &id)).await
}

// ---- search --------------------------------------------------------------------------

struct Row {
    /// The catalog row as the CLI printed it.
    raw: Value,
    /// What the search looks in, lower case: id, title, sponsors, topics, state.
    haystack: String,
    /// The same without spaces, so `sb813` finds `SB 813`.
    packed: String,
    latest: String,
}

impl Row {
    fn new(raw: Value) -> Row {
        let text = |k: &str| raw[k].as_str().unwrap_or_default().to_string();
        let list = |k: &str| {
            raw[k]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let haystack = [text("id"), text("title"), list("sponsors"), list("tags"), text("state")]
            .join(" ")
            .to_lowercase();
        let packed = haystack.split_whitespace().collect::<String>();
        let latest = text("latest_action");
        Row { raw, haystack, packed, latest }
    }
}

/// The words of a search, lower case. Empty when there is nothing to search for.
fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

fn matches(row: &Row, words: &[String]) -> bool {
    !words.is_empty() && words.iter().all(|w| row.haystack.contains(w.as_str()) || row.packed.contains(w.as_str()))
}

/// Matching rows, newest last action first (ties keep catalog order), cut to `limit`, with
/// how many matched in all and per state.
fn search(rows: &[Row], query: &str, limit: usize) -> Value {
    let words = words(query);
    let mut hits: Vec<&Row> = rows.iter().filter(|r| matches(r, &words)).collect();
    hits.sort_by(|a, b| b.latest.cmp(&a.latest));
    let mut by_state = serde_json::Map::new();
    for r in &hits {
        let s = r.raw["state"].as_str().unwrap_or_default().to_string();
        let n = by_state.get(&s).and_then(Value::as_u64).unwrap_or(0);
        by_state.insert(s, json!(n + 1));
    }
    json!({
        "total": hits.len(),
        "by_state": by_state,
        "bills": hits.iter().take(limit).map(|r| &r.raw).collect::<Vec<_>>(),
    })
}

struct Loaded {
    at: Instant,
    data_dir: PathBuf,
    rows: Vec<Row>,
}

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);

/// Codes of the jurisdictions with something downloaded in this folder.
fn downloaded_codes() -> Result<Vec<String>, String> {
    let mut c = command(app_cli());
    c.args(["clone", "--list", "--json"]).arg(format!("--govbot-dir={}", data_dir().display()));
    let listed: Value = serde_json::from_str(&run_checked(c, "govbot clone --list")?)
        .map_err(|e| format!("reading govbot's list: {e}"))?;
    Ok(listed["locales"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["cloned"] == true)
        .filter_map(|l| l["code"].as_str())
        .filter(|c| is_code(c))
        .map(String::from)
        .collect())
}

fn load_rows() -> Result<Vec<Row>, String> {
    let codes = downloaded_codes()?;
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let mut c = command(app_cli());
    c.args(["query", "catalog"])
        .arg(format!("--jurisdiction={}", codes.join(",")))
        .arg(format!("--govbot-dir={}", data_dir().display()));
    let out: Value = serde_json::from_str(&run_checked(c, "govbot query catalog")?)
        .map_err(|e| format!("reading govbot's answer: {e}"))?;
    Ok(out["bills"].as_array().into_iter().flatten().cloned().map(Row::new).collect())
}

fn search_inner(query: &str, fresh: bool) -> Result<Value, String> {
    let mut slot = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let current = data_dir();
    let stale = match slot.as_ref() {
        Some(l) => fresh || l.data_dir != current || l.at.elapsed() > CACHE_FOR,
        None => true,
    };
    if stale {
        *slot = Some(Loaded { at: Instant::now(), data_dir: current, rows: load_rows()? });
    }
    let loaded = slot.as_ref().expect("just filled");
    Ok(search(&loaded.rows, query, SEARCH_LIMIT))
}

/// `fresh`: ignore the in-memory rows (after a download or a change of folder).
#[tauri::command]
pub async fn explorer_search(query: String, fresh: Option<bool>) -> Result<Value, String> {
    blocking(move || search_inner(&query, fresh.unwrap_or(false))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Row> {
        [
            json!({"state":"il","id":"SB 813","title":"Rent control","sponsors":["Jane Doe"],"tags":["housing"],"latest_action":"2026-03-01"}),
            json!({"state":"il","id":"HB 1","title":"Budget","sponsors":["Rae Roe"],"tags":[],"latest_action":"2026-05-01"}),
            json!({"state":"wy","id":"HB0001","title":"Rent stabilisation study","sponsors":["Appropriations"],"tags":["housing"],"latest_action":"2026-04-01"}),
        ]
        .into_iter()
        .map(Row::new)
        .collect()
    }

    fn ids(v: &Value) -> Vec<String> {
        v["bills"].as_array().unwrap().iter().map(|b| format!("{}:{}", b["state"], b["id"]).replace('"', "")).collect()
    }

    #[test]
    fn every_word_must_match_and_the_newest_comes_first() {
        let r = rows();
        assert_eq!(ids(&search(&r, "rent", 10)), ["wy:HB0001", "il:SB 813"]);
        assert_eq!(ids(&search(&r, "rent doe", 10)), ["il:SB 813"], "all words");
        assert_eq!(ids(&search(&r, "HOUSING DOE", 10)), ["il:SB 813"], "topic and sponsor, any case");
        assert_eq!(search(&r, "rent", 10)["total"], 2);
        assert_eq!(search(&r, "rent", 10)["by_state"], json!({"wy": 1, "il": 1}));
    }

    #[test]
    fn an_id_matches_with_or_without_the_space() {
        let r = rows();
        assert_eq!(ids(&search(&r, "sb813", 10)), ["il:SB 813"]);
        assert_eq!(ids(&search(&r, "sb 813", 10)), ["il:SB 813"]);
        assert_eq!(ids(&search(&r, "hb1", 10)), ["il:HB 1"], "HB 1 but not HB0001");
    }

    #[test]
    fn nothing_typed_or_nothing_found_is_empty_not_everything() {
        let r = rows();
        assert_eq!(search(&r, "   ", 10)["total"], 0);
        assert_eq!(search(&r, "zebra", 10)["total"], 0);
    }

    #[test]
    fn the_limit_cuts_the_list_but_not_the_count() {
        let r = rows();
        let out = search(&r, "rent", 1);
        assert_eq!(out["total"], 2);
        assert_eq!(out["bills"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_bill_folder_stays_inside_the_repos_folder() {
        let base = Path::new("/data/repos");
        let ok = bill_folder_on_disk(base, "wy-legislation", "country:us/state:wy/sessions/2025/bills/HB0001").unwrap();
        assert!(ok.starts_with(base) && ok.ends_with("HB0001"));
        for (repo, path) in [
            ("..", "a/b"),
            ("wy-legislation", "../../etc"),
            ("wy-legislation", "a/../../b"),
            ("wy-legislation", "/etc/passwd"),
            ("/abs", "a"),
            ("wy-legislation", "a\\b"),
            ("wy-legislation", "C:/x/.."),
            ("", "a"),
        ] {
            assert!(bill_folder_on_disk(base, repo, path).is_none(), "{repo} {path}");
        }
    }

    #[test]
    fn codes_are_plain() {
        assert!(is_code("il") && is_code("us") && is_code("ny-city"));
        assert!(!is_code("") && !is_code("il,wy") && !is_code("../x") && !is_code("il wy"));
    }
}
