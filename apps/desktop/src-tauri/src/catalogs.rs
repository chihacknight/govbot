//! Data catalogs: the registry the dashboards name (`catalogs/data.json`, DASHBOARDS.md section
//! 2), what of it is on this computer, and the one read API a dashboard's data goes through.
//!
//! Three kinds, each with its backend:
//! - `git`: a jurisdiction's legislation (`legislation-<code>`), cloned by the CLI as the Data list
//!   always did (`download_job` / `remove_job` in lib.rs).
//! - `zip`: Chicago's City Council (`chi-council`), one release file, unpacked safely
//!   (`chi_data.rs`).
//! - `live`: fetched only here and saved with when and where it came from: federal executive
//!   orders (`exec_orders.rs`), campaign money (`donors.rs`, needs the person's FEC key) and the
//!   Illinois elections feed (`elections.rs`).
//!
//! `query` reads only what is saved on this computer, never the network. Every row it returns
//! carries `_id` (`<catalog>/<type>/<key>`, stable across sessions) and `_source`, a Citation
//! (`{ repo, commit, path, source_url }`). For a row that is not from a git repo, `repo` is the
//! catalog id and `path` is the saved file, relative to the Govbot folder.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::jobs::{self, Spec};
use crate::{blocking, workspace};

pub mod chi_data;
pub mod donors;
pub mod elections;
pub mod exec_orders;

const REGISTRY: &str = include_str!("../../../../catalogs/data.json");

/// Rows a query returns when it doesn't say, and the most it may ask for (DASHBOARDS.md).
pub const DEFAULT_LIMIT: usize = 100;
pub const MAX_LIMIT: usize = 1000;
/// How long a jurisdiction's bill rows stay in memory between queries. Any download or removal
/// drops them at once (`forget_all`); this only bounds a change made outside the app. Chicago's
/// council is not a git repo, so the CLI can't cache its rows: building them takes ~20 s.
const ROWS_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Git,
    Zip,
    Live,
}

/// One catalog of the registry, as the app uses it.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub description: String,
    pub kind: Kind,
    pub types: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_hours: Option<u64>,
    /// Where a zip or live catalog is fetched from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landing_page: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// For legislation: `current-session`, or `earlier-sessions` for a place whose current
    /// session has no repo yet. Earlier sessions are separate repos, not part of the catalog.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<String>,
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// An http(s) link, or nothing: the only links a row or a catalog hands to the window.
pub fn web_link(url: Option<&str>) -> Option<String> {
    let u = url?.trim();
    let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !host.contains('@') && !u.contains(char::is_whitespace)).then(|| u.to_string())
}

pub fn parse_registry(text_in: &str) -> Result<Vec<Entry>, String> {
    let doc: Value = serde_json::from_str(text_in).map_err(|e| format!("catalogs/data.json: {e}"))?;
    let mut out = Vec::new();
    for d in doc["dataset"].as_array().ok_or("catalogs/data.json has no dataset list")? {
        let x = &d["x-govbot"];
        let kind = match x["kind"].as_str() {
            Some("git") => Kind::Git,
            Some("zip") => Kind::Zip,
            Some("live") => Kind::Live,
            _ => continue,
        };
        let Some(id) = text(&d["identifier"]).filter(|i| id_ok(i)) else { continue };
        let strings = |v: &Value| v.as_array().into_iter().flatten().filter_map(text).collect::<Vec<_>>();
        let dist = d["distribution"].as_array().cloned().unwrap_or_default();
        let url = dist.iter().find_map(|x| text(&x["downloadURL"]).or_else(|| text(&x["accessURL"])));
        out.push(Entry {
            title: text(&d["title"]).unwrap_or_else(|| id.clone()),
            description: text(&d["description"]).unwrap_or_default(),
            kind,
            types: strings(&x["types"]),
            repos: strings(&x["repos"]),
            needs_key: text(&x["needs_key"]),
            ttl_hours: x["ttl_hours"].as_u64(),
            url: if kind == Kind::Git { None } else { web_link(url.as_deref()) },
            publisher: text(&d["publisher"]["name"]),
            landing_page: web_link(d["landingPage"].as_str()),
            license: web_link(d["license"].as_str()),
            coverage: text(&x["coverage"]),
            id,
        });
    }
    Ok(out)
}

/// The registry this build of the app ships (CI checks the file).
pub fn registry() -> &'static [Entry] {
    static R: OnceLock<Vec<Entry>> = OnceLock::new();
    R.get_or_init(|| parse_registry(REGISTRY).unwrap_or_default())
}

pub fn find(id: &str) -> Option<&'static Entry> {
    registry().iter().find(|e| e.id == id)
}

/// `^[a-z0-9][a-z0-9-]{0,62}$`: catalog and dashboard ids alike.
pub fn id_ok(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty() && b.len() <= 63 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The live catalogs Home also fetches (`is_off`).
pub const EXEC_ORDERS: &str = "federal-executive-orders";
pub const DONORS: &str = "fec-donors";

/// What reads and writes one catalog on this computer.
#[derive(Debug, Clone, PartialEq)]
enum Backend {
    Legislation(String),
    Chicago,
    ExecOrders,
    Donors,
    Elections,
}

fn backend(e: &Entry) -> Option<Backend> {
    match (e.kind, e.id.as_str()) {
        (Kind::Git, id) => id.strip_prefix("legislation-").filter(|c| !c.is_empty() && c.len() <= 8 && c.bytes().all(|b| b.is_ascii_lowercase())).map(|c| Backend::Legislation(c.to_string())),
        (Kind::Zip, "chi-council") => Some(Backend::Chicago),
        (Kind::Live, EXEC_ORDERS) => Some(Backend::ExecOrders),
        (Kind::Live, DONORS) => Some(Backend::Donors),
        (Kind::Live, "il-elections") => Some(Backend::Elections),
        _ => None,
    }
}

/// The Govbot folder and its data folder; a parameter so the tests can use a folder of their own.
#[derive(Debug, Clone)]
pub struct Dirs {
    pub workspace: PathBuf,
}

impl Dirs {
    pub fn current() -> Self {
        Dirs { workspace: workspace() }
    }
    pub fn data(&self) -> PathBuf {
        self.workspace.join("govbot_data")
    }
    /// `path` relative to the Govbot folder, with `/` between names, for a Citation.
    fn shown(&self, path: &Path) -> String {
        let rel = path.strip_prefix(&self.workspace).unwrap_or(path);
        rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    }
}

// ---- What is on this computer ----

/// Bytes, files and the newest change under a folder. Links are not followed.
pub fn walk(dir: &Path) -> (u64, u64, Option<i64>) {
    let (mut bytes, mut files, mut newest) = (0u64, 0u64, None::<i64>);
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                todo.push(e.path());
            } else if m.is_file() {
                bytes += m.len();
                files += 1;
                newest = newest.max(m.modified().ok().and_then(secs));
            }
        }
    }
    (bytes, files, newest)
}

fn secs(t: std::time::SystemTime) -> Option<i64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

pub(crate) fn rfc3339(secs: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(secs, 0).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn file_size(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// A dashboard that names a catalog, for Settings ("Used by").
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct UsedBy {
    pub id: String,
    pub name: String,
    /// It names this catalog itself as required, so it shows "Needs: ..." without it. A family
    /// (`legislation-*`) never marks one state: For You needs the person's state, Explore any one.
    pub required: bool,
}

/// What a dashboard's `dashboard.json` says it may read: its catalogs, and whether it listens
/// to the person's issues (only then may it filter votes by issue).
#[derive(Debug, Clone, Default)]
pub struct Board {
    pub who: UsedBy,
    /// Every catalog id it may read (a built-in's `legislation-*` is every legislation catalog).
    pub catalogs: Vec<String>,
    /// The `catalogs` lines as written, for "Needs: ...".
    pub wants: Vec<Want>,
    pub listens_issues: bool,
    /// The person's issues this dashboard is sent: Govbot's preset slugs `settings` gives it,
    /// set per query from the host (empty unless it listens to issues and isn't withheld).
    pub issues: Vec<String>,
}

/// Govbot's own issue chips (`ISSUES` in src/politicians/mine.ts; a test keeps them in step).
/// An issue the person typed is named by their words, so it never reaches a dashboard.
pub const PRESET_ISSUES: [&str; 15] =
    ["housing", "schools", "policing", "climate", "taxes", "health", "transit", "guns", "abortion", "immigration", "labor", "voting", "lgbtq", "government", "technology"];

/// The issues a dashboard may see: those the host says `settings` gives it, kept only if they
/// are presets and the board listens to issues (false when its settings are withheld).
pub fn given_issues(board: &Board, from_host: &[String]) -> Vec<String> {
    if !board.listens_issues {
        return Vec::new();
    }
    let mut v: Vec<String> = from_host.iter().filter(|s| PRESET_ISSUES.contains(&s.as_str())).cloned().collect();
    v.sort();
    v.dedup();
    v
}

/// Bill rows carry the workspace's topics (`tags`, `tags_below_threshold`): every topic in
/// govbot.yml, custom ones included. A dashboard sees only the issues it is given; the rest
/// are taken out before any filter runs, so a filter can't test for them either. The cleaned
/// copy is kept per bill list and issue set (IL is 13k rows), until the list is read again.
fn only_given_tags(rows: &Arc<Vec<Value>>, issues: &[String]) -> Arc<Vec<Value>> {
    const FIELDS: [&str; 2] = ["tags", "tags_below_threshold"];
    type Cleaned = Vec<(Arc<Vec<Value>>, Vec<String>, Arc<Vec<Value>>)>;
    static KEPT: OnceLock<Mutex<Cleaned>> = OnceLock::new();
    let ok = |t: &Value| t.as_str().is_some_and(|t| issues.iter().any(|i| i == t));
    let clean = |r: &Value| FIELDS.iter().all(|f| r.get(*f).and_then(Value::as_array).is_none_or(|a| a.iter().all(ok)));
    let kept = KEPT.get_or_init(Default::default);
    if let Some(hit) = kept.lock().ok().and_then(|k| k.iter().find(|(src, i, _)| Arc::ptr_eq(src, rows) && i == issues).map(|(_, _, c)| c.clone())) {
        return hit;
    }
    if rows.iter().all(clean) {
        return rows.clone();
    }
    let cleaned = Arc::new(
        rows.iter()
            .map(|r| {
                let mut r = r.clone();
                if let Some(o) = r.as_object_mut() {
                    for f in FIELDS {
                        if let Some(Value::Array(a)) = o.get_mut(f) {
                            a.retain(ok);
                            if a.is_empty() {
                                // shift_remove keeps the other keys in order (serde_json's
                                // `preserve_order`: `remove` swaps the last key into this
                                // slot, so the order would tell a topic had been here).
                                o.shift_remove(f);
                            }
                        }
                    }
                }
                r
            })
            .collect::<Vec<_>>(),
    );
    if let Ok(mut k) = kept.lock() {
        // Copies of a list no longer cached are dropped; a few issue sets per list at most.
        k.retain(|(src, _, _)| Arc::strong_count(src) > 1);
        k.truncate(8);
        k.push((rows.clone(), issues.to_vec(), cleaned.clone()));
    }
    cleaned
}

/// One `catalogs` line of a manifest.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Want {
    /// A catalog id, or (built-ins only) a family such as `legislation-*`.
    pub id: String,
    pub required: bool,
    /// `"of": "location"` (built-ins only): of the family, the one for where the person lives.
    pub of_location: bool,
}

/// For You and Explore: the two built-in dashboards. Their manifests ship in the app
/// (`apps/desktop/dashboards/builtin/`) and read the same catalogs, through the same checks, as
/// any other dashboard. Only they may name a family (`legislation-*`).
pub const FOR_YOU: &str = "for-you";
pub const EXPLORE: &str = "explore";
const BUILT_IN: [&str; 2] = [include_str!("../../dashboards/builtin/for-you.json"), include_str!("../../dashboards/builtin/explore.json")];

fn family(id: &str) -> Option<&str> {
    id.strip_suffix('*').filter(|p| p.ends_with('-') && id_ok(p.trim_end_matches('-')))
}

/// A manifest's `Board`. Families and `of` count only in a built-in.
fn board_from(m: &Value, folder: &str, built_in: bool) -> Option<Board> {
    if m["id"].as_str() != Some(folder) {
        return None;
    }
    let mut wants = Vec::new();
    for c in m["catalogs"].as_array().into_iter().flatten() {
        let Some(id) = c["id"].as_str() else { continue };
        let fam = built_in && family(id).is_some();
        if !fam && !id_ok(id) {
            continue;
        }
        wants.push(Want { id: id.to_string(), required: c["required"] == true, of_location: built_in && c["of"] == "location" });
    }
    let mut catalogs: Vec<String> = Vec::new();
    for w in &wants {
        match family(&w.id).filter(|_| built_in) {
            Some(prefix) => catalogs.extend(registry().iter().filter(|e| e.id.starts_with(prefix)).map(|e| e.id.clone())),
            None => catalogs.push(w.id.clone()),
        }
    }
    let mut seen = std::collections::HashSet::new();
    catalogs.retain(|c| seen.insert(c.clone()));
    let name = text(&m["name"]).unwrap_or_else(|| folder.to_string());
    let listens_issues = m["listens"].as_array().is_some_and(|l| l.iter().any(|x| x == "issues"));
    Some(Board { who: UsedBy { id: folder.to_string(), name, required: false }, catalogs, wants, listens_issues, issues: Vec::new() })
}

pub fn built_in() -> &'static [Board] {
    static B: OnceLock<Vec<Board>> = OnceLock::new();
    B.get_or_init(|| {
        BUILT_IN
            .iter()
            .filter_map(|t| serde_json::from_str::<Value>(t).ok())
            .filter_map(|m| board_from(&m, m["id"].as_str().unwrap_or_default(), true))
            .collect()
    })
}

/// Every dashboard's manifest, as `Board`s: the two built-ins, then the installed ones. A folder
/// whose name isn't a dashboard id (or is a built-in's), or whose manifest can't be read, is
/// skipped.
pub fn dashboards(dirs: &Dirs) -> Vec<Board> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dirs.workspace.join("dashboards")) {
        for e in rd.flatten() {
            let folder = e.file_name().to_string_lossy().into_owned();
            if !id_ok(&folder) || folder == FOR_YOU || folder == EXPLORE {
                continue;
            }
            // The host's own reader: bounded, no links, the folder's id.
            let Ok(m) = crate::dash_frame::manifest_json(&dirs.workspace, &folder) else { continue };
            if let Some(mut b) = board_from(&m, &folder, false) {
                // A dashboard whose settings are withheld may not filter votes by issue either: the
                // filter would tell it which issues the person has.
                // Nor read the person's members of Congress (`fec-donors`: each FEC id spells out
                // their state and district). The bridge refuses both first; this is the second wall.
                // With `listens_issues` off it is given no issues, so its bill rows carry no
                // topics at all (`only_given_tags`).
                if crate::dash_frame::settings_withheld(&dirs.workspace, &folder) {
                    b.listens_issues = false;
                    b.catalogs.retain(|c| c != "fec-donors");
                }
                out.push(b);
            }
        }
    }
    out.sort_by_key(|b| b.who.name.to_lowercase());
    built_in().iter().cloned().chain(out).collect()
}

/// One dashboard's manifest, or None when it has no readable one.
pub fn declared(dirs: &Dirs, dashboard: &str) -> Option<Board> {
    if !id_ok(dashboard) {
        return None;
    }
    if let Some(b) = built_in().iter().find(|b| b.who.id == dashboard) {
        return Some(b.clone());
    }
    dashboards(dirs).into_iter().find(|b| b.who.id == dashboard)
}

/// The catalog a jurisdiction code reads: Chicago's council, or that place's legislation
/// (Congress's roster is `us`, its legislation `usa`).
pub fn catalog_of(code: &str) -> String {
    match code {
        "chi" => "chi-council".into(),
        "us" => "legislation-usa".into(),
        _ => format!("legislation-{code}"),
    }
}

/// `reads` for a jurisdiction code, as a command's error.
pub fn reads_code(tabs: &[&str], code: &str) -> Result<(), String> {
    reads(tabs, &catalog_of(code)).map_err(|e| e.to_string())
}

/// Why a built-in tab may not read a catalog.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// None of the tabs' manifests names it: a bug in the app, not the person's doing.
    Undeclared(String),
    /// A live catalog the person removed in Settings > Data.
    Off,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Undeclared(m) => f.write_str(m),
            Refused::Off => f.write_str("It was removed in Settings > Data. Add it there to see it here."),
        }
    }
}

/// The gate every For You and Explore data command passes: one of `tabs` names `catalog` in its
/// manifest, and the person hasn't turned it off. A command both tabs call names both.
pub fn reads(tabs: &[&str], catalog: &str) -> Result<(), Refused> {
    reads_in(&Dirs::current().data(), tabs, catalog)
}

fn reads_in(data: &Path, tabs: &[&str], catalog: &str) -> Result<(), Refused> {
    if !built_in().iter().any(|b| tabs.contains(&b.who.id.as_str()) && b.catalogs.iter().any(|c| c == catalog)) {
        return Err(Refused::Undeclared(format!("{} doesn't list the catalog {catalog:?} in its dashboard.json", tabs.join(" or "))));
    }
    if find(catalog).is_some_and(|e| e.kind == Kind::Live) && is_off_in(data, catalog) {
        return Err(Refused::Off);
    }
    Ok(())
}

/// A required catalog that is not on this computer: what "Needs: ..." lists. `install` is the
/// catalog the Install button adds, or None when the person has to choose (Explore with no
/// state yet).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Need {
    pub id: String,
    pub title: String,
    pub install: Option<String>,
}

/// What a dashboard needs before it can show anything, given what is installed (`have`) and
/// where the person lives (`state`, a two-letter code, if they said). A required `of:
/// location` family waits for a place; a required family without it needs any one of them.
pub fn needs_of(board: &Board, have: &dyn Fn(&str) -> bool, state: Option<&str>) -> Vec<Need> {
    let state = state.filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_lowercase()));
    let title = |id: &str| find(id).map(|e| e.title.clone()).unwrap_or_else(|| id.to_string());
    let mut out = Vec::new();
    for w in board.wants.iter().filter(|w| w.required) {
        match family(&w.id) {
            Some(prefix) if w.of_location => {
                let Some(s) = state else { continue };
                let id = format!("{prefix}{s}");
                if find(&id).is_some() && !have(&id) {
                    out.push(Need { title: title(&id), install: Some(id.clone()), id });
                }
            }
            Some(prefix) => {
                if !board.catalogs.iter().any(|c| c.starts_with(prefix) && have(c)) {
                    let mine = state.map(|s| format!("{prefix}{s}")).filter(|id| find(id).is_some());
                    let what = if prefix == "legislation-" { "Legislation for at least one state".to_string() } else { format!("One of the {prefix}* catalogs") };
                    out.push(Need { id: w.id.clone(), title: mine.as_deref().map(title).unwrap_or(what), install: mine });
                }
            }
            None if !have(&w.id) && find(&w.id).is_some() => out.push(Need { id: w.id.clone(), title: title(&w.id), install: Some(w.id.clone()) }),
            None => {}
        }
    }
    out
}

// ---- Live catalogs the person removed ----
//
// Home fetches executive orders and campaign money by itself. Once the person removes one of
// those catalogs, it stays off (Home doesn't fetch it) until they add it again.

fn off_file(data: &Path) -> PathBuf {
    data.join("catalogs").join("off.json")
}

fn off_in(data: &Path) -> Vec<String> {
    std::fs::read_to_string(off_file(data)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn is_off_in(data: &Path, id: &str) -> bool {
    off_in(data).iter().any(|i| i == id)
}

fn set_off(data: &Path, id: &str, off: bool) -> Result<(), String> {
    let mut ids = off_in(data);
    if ids.iter().any(|i| i == id) == off {
        return Ok(());
    }
    ids.retain(|i| i != id);
    if off {
        ids.push(id.to_string());
        ids.sort();
    }
    let file = off_file(data);
    let dir = file.parent().unwrap_or(data);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = file.with_extension("json.part");
    std::fs::write(&tmp, serde_json::to_string_pretty(&ids).unwrap_or_default()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))
}

/// One catalog and what of it is here, for Settings and the dashboards' "Needs" line.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub installed: bool,
    /// False when this build of the app can't read the catalog (a newer registry entry).
    pub supported: bool,
    pub size_bytes: Option<u64>,
    /// When the copy here last changed (Unix seconds): a git sync, the newest unpacked file, a fetch.
    pub updated: Option<i64>,
    /// When a live copy was fetched (RFC 3339).
    pub fetched_at: Option<String>,
    /// A live copy older than its `ttl_hours`.
    pub stale: bool,
    /// What the copy holds, in words ("200 orders", "3 members of Congress").
    pub holds: Option<String>,
    /// For a catalog that needs a key: whether one is saved. The key itself never leaves Rust.
    pub has_key: Option<bool>,
    /// The legislation part `govbot clone` works on: `current`, or `archive` for a place with
    /// no current-session repo yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    pub used_by: Vec<UsedBy>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn stale(fetched_secs: Option<i64>, ttl_hours: Option<u64>) -> bool {
    match (fetched_secs, ttl_hours) {
        (Some(t), Some(h)) => chrono::Utc::now().timestamp() - t > (h as i64) * 3600,
        _ => false,
    }
}

/// What a live or zip catalog holds here. Legislation comes from the CLI (`legislation_status`).
/// `sizes`: also measure the council folder (tens of thousands of files: every dashboard tab
/// opening lists the catalogs, so only the Data list, which shows sizes, walks it).
fn local_status(dirs: &Dirs, e: &Entry, b: &Backend, sizes: bool) -> Status {
    let mut s = Status { supported: true, ..Default::default() };
    if e.kind == Kind::Live && is_off_in(&dirs.data(), &e.id) {
        return s;
    }
    match b {
        Backend::Legislation(_) => {}
        Backend::Chicago => {
            let dir = chi_data::council_dir(&dirs.data());
            if dir.is_dir() {
                s.installed = true;
                if sizes {
                    let (bytes, _, newest) = walk(&dir);
                    s.size_bytes = Some(bytes);
                    s.updated = newest;
                } else {
                    // Unpacked whole by each install, so the folder is as new as its files.
                    s.updated = std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(secs);
                }
                s.holds = Some("This term's bills, votes and members".into());
            }
        }
        Backend::ExecOrders => {
            let file = exec_orders::cache_file(&dirs.data());
            if let Some(c) = exec_orders::read_cache(&file) {
                s.installed = true;
                s.size_bytes = file_size(&file);
                s.updated = chrono::DateTime::parse_from_rfc3339(&c.fetched_at).ok().map(|t| t.timestamp());
                s.fetched_at = Some(c.fetched_at);
                s.holds = Some(plural(c.orders.len(), "recent order", "recent orders"));
            }
        }
        Backend::Donors => {
            let saved = donors::saved_in(&donors::dir_in(&dirs.workspace));
            s.has_key = Some(donors::has_key());
            s.installed = donors::turned_on(&dirs.workspace) || !saved.members.is_empty();
            if s.installed {
                s.size_bytes = Some(saved.bytes);
                // As fresh as its oldest member: one member fetched today doesn't make the rest fresh.
                s.updated = saved.oldest;
                s.fetched_at = saved.oldest.and_then(rfc3339);
                s.holds = Some(plural(saved.members.len(), "member of Congress", "members of Congress"));
            }
        }
        Backend::Elections => {
            let file = elections::saved_file(&dirs.data());
            if let Some(c) = elections::read_saved(&file) {
                s.installed = true;
                s.size_bytes = file_size(&file);
                s.updated = chrono::DateTime::parse_from_rfc3339(&c.fetched_at).ok().map(|t| t.timestamp());
                s.holds = Some(plural(c.data["races"].as_array().map_or(0, Vec::len), "race", "races"));
                s.fetched_at = Some(c.fetched_at);
            }
        }
    }
    if e.kind == Kind::Live {
        s.stale = s.installed && stale(s.updated, e.ttl_hours);
    }
    s
}

/// The jurisdiction's legislation: the part (`current`, else `archive`) that holds the repos the
/// catalog names. Installed only when every one of them is cloned, so a query never answers
/// from part of the sessions the catalog covers.
fn legislation_status(e: &Entry, code: &str, library: &[crate::Jurisdiction]) -> Status {
    let mut s = Status { supported: true, ..Default::default() };
    let Some(j) = library.iter().find(|j| j.code == code) else { return s };
    let holds_all = |p: &&crate::Part| !e.repos.is_empty() && e.repos.iter().all(|r| p.repos.contains(r));
    let Some(mut p) = j.parts.iter().find(holds_all).or_else(|| j.parts.iter().find(|p| p.part == "current")).or_else(|| j.parts.first()) else { return s };
    s.installed = if e.repos.is_empty() { p.cloned } else { e.repos.iter().all(|r| p.cloned_repos.contains(r)) };
    // The catalog names the current session's repos, but bills and votes are read from every
    // cloned repo of the place (as Explore's map counts them): with only earlier sessions here,
    // it is installed as those.
    if !s.installed
        && let Some(q) = j.parts.iter().find(|q| q.part != p.part && q.cloned && q.repos.iter().all(|r| q.cloned_repos.contains(r)))
    {
        p = q;
        s.installed = true;
    }
    s.part = Some(p.part.clone());
    if p.cloned {
        s.size_bytes = (p.size_bytes > 0).then_some(p.size_bytes);
        s.updated = p.updated;
        // Bills and votes are read from every cloned repo of the place, so say so when the other
        // part is here too.
        let others = j.parts.iter().any(|q| q.part != p.part && q.cloned);
        s.holds = Some(match (others, p.part.as_str()) {
            (false, _) => p.label.clone(),
            (true, "current") => format!("{} and earlier sessions", p.label),
            (true, _) => format!("{} and the current session", p.label),
        });
    }
    s
}

/// Every catalog in the registry with what of it is here. `sizes` also measures cloned repos
/// (slow on big states, as for the Data list).
pub fn list(dirs: &Dirs, sizes: bool) -> Result<Vec<Value>, String> {
    let library = crate::library_inner(sizes)?;
    let boards = dashboards(dirs);
    Ok(registry()
        .iter()
        .map(|e| {
            let mut s = match backend(e) {
                Some(Backend::Legislation(code)) => legislation_status(e, &code, &library),
                Some(b) => local_status(dirs, e, &b, sizes),
                None => Status::default(),
            };
            s.used_by = boards
                .iter()
                .filter(|b| b.catalogs.contains(&e.id))
                .map(|b| UsedBy { required: b.wants.iter().any(|w| w.required && w.id == e.id), ..b.who.clone() })
                .collect();
            let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
            v["status"] = serde_json::to_value(&s).unwrap_or(Value::Null);
            v
        })
        .collect())
}

/// What of a catalog is on this computer: the CLI's list for legislation, the files for the rest
/// (for the council only that its folder is there: measuring it walks 26,000 files).
fn here(dirs: &Dirs, e: &Entry, b: &Backend) -> Result<Status, String> {
    Ok(match b {
        Backend::Legislation(code) => legislation_status(e, code, &crate::library_inner(false)?),
        Backend::Chicago => Status { installed: chi_data::council_dir(&dirs.data()).is_dir(), supported: true, ..Default::default() },
        _ => local_status(dirs, e, b, false),
    })
}

/// A query's `coverage`, as the bridge's `hello` gives it: `{ part, holds, stale }`.
fn coverage(s: &Status) -> Value {
    json!({ "part": s.part, "holds": s.holds, "stale": s.stale })
}

/// Whether one catalog is on this computer (Add downloads the ones a dashboard needs that are not).
pub(crate) fn is_installed(id: &str) -> Result<bool, String> {
    let e = find(id).ok_or_else(|| format!("{id:?} isn't a catalog Govbot knows"))?;
    let b = backend(e).ok_or_else(|| format!("This version of Govbot Desktop can't read {}. Update Govbot Desktop.", e.title))?;
    here(&Dirs::current(), e, &b).map(|s| s.installed)
}

// ---- Install, update, remove ----

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Install,
    Update,
    Remove,
}

/// Every catalog's rows kept in memory, dropped (a download or removal just finished).
pub fn forget_all() {
    if let Ok(mut m) = rows_cache().lock() {
        m.clear();
    }
}

/// Rows kept in memory for a catalog are dropped whenever it changes here.
fn forget_rows(id: &str) {
    if let Ok(mut m) = rows_cache().lock() {
        m.retain(|(k, _), _| k != id);
    }
}

pub(crate) fn run_action(app: &crate::host::Host, id: &str, action: Action) -> Result<String, String> {
    let e = find(id).ok_or_else(|| format!("{id:?} isn't a catalog Govbot knows"))?;
    let b = backend(e).ok_or_else(|| format!("This version of Govbot Desktop can't read {}. Update Govbot Desktop.", e.title))?;
    let dirs = Dirs::current();
    // Removing a live catalog turns it off first, so Home doesn't fetch it again meanwhile;
    // adding or updating it turns it back on.
    if e.kind == Kind::Live {
        set_off(&dirs.data(), id, action == Action::Remove)?;
    }
    let r = match (&b, action) {
        (Backend::Legislation(code), Action::Remove) => {
            let part = legislation_status(e, code, &crate::library_inner(false)?).part.unwrap_or_else(|| "current".into());
            crate::remove_job(app, code, &part, None)
        }
        (Backend::Legislation(code), _) => {
            let part = legislation_status(e, code, &crate::library_inner(false)?).part.unwrap_or_else(|| "current".into());
            crate::download_job(app, code, &part, None)
        }
        (Backend::Chicago, Action::Remove) => chi_data::remove_job(app),
        (Backend::Chicago, _) => chi_data::download_job(app, None),
        (Backend::ExecOrders, Action::Remove) => remove_live(app, e, vec![exec_orders::cache_file(&dirs.data())]),
        (Backend::ExecOrders, _) => exec_orders::update_job(app),
        (Backend::Donors, Action::Install) => donors::turn_on(&dirs.workspace).map(|_| "Campaign money is turned on. It is fetched for your politicians as Home needs it.".into()),
        (Backend::Donors, Action::Update) => donors::refresh_saved_job(app),
        (Backend::Donors, Action::Remove) => remove_live(app, e, donors::saved_files(&dirs.workspace)),
        (Backend::Elections, Action::Remove) => remove_live(app, e, vec![elections::saved_file(&dirs.data())]),
        (Backend::Elections, _) => {
            let url = e.url.clone().ok_or("The registry gives no address for the elections feed")?;
            elections::update_job(app, &url, &dirs.data())
        }
    };
    forget_rows(id);
    r
}

/// Delete a live catalog's saved files, as a job. Only those files: never a key, never a folder.
fn remove_live(app: &crate::host::Host, e: &Entry, files: Vec<PathBuf>) -> Result<String, String> {
    let spec = Spec {
        kind: "remove",
        key: format!("remove:catalog:{}", e.id),
        title: format!("Removing {}", e.title),
        tab: "settings",
        journey_id: None,
        steps: vec!["Deleting"],
        retry: None,
    };
    jobs::run(app, spec, move |_| {
        let mut gone = 0;
        for f in &files {
            match std::fs::remove_file(f) {
                Ok(()) => gone += 1,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(format!("{}: {err}", f.display())),
            }
        }
        Ok(if gone == 0 { "Nothing to remove".into() } else { "Removed".into() })
    })
}

// ---- Query ----

/// A dashboard's `query` request (DASHBOARDS.md section 3).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct Request {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub filter: Map<String, Value>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

/// The bridge's error: `code` is one of DASHBOARDS.md's (`not-declared`, `not-installed`,
/// `bad-type`, `bad-request`) or `failed` when reading the data went wrong.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct QueryError {
    pub code: &'static str,
    pub message: String,
}

fn err(code: &'static str, message: impl Into<String>) -> QueryError {
    QueryError { code, message: message.into() }
}

/// One filter test: equality with a scalar, or `{ "contains": text }`.
#[derive(Debug, Clone, PartialEq)]
enum Test {
    Equals(Value),
    Contains(String),
}

fn tests_of(filter: &Map<String, Value>) -> Result<Vec<(String, Test)>, QueryError> {
    filter
        .iter()
        .map(|(k, v)| {
            if !field_ok(k) {
                return Err(err("bad-request", format!("{k:?} isn't a field name")));
            }
            let t = match v {
                Value::Object(o) => match (o.len(), o.get("contains").and_then(Value::as_str)) {
                    (1, Some(s)) => Test::Contains(s.to_lowercase()),
                    _ => return Err(err("bad-request", format!("filter {k}: use a value or {{\"contains\": text}}"))),
                },
                Value::Array(_) => return Err(err("bad-request", format!("filter {k}: use a value or {{\"contains\": text}}"))),
                v => Test::Equals(v.clone()),
            };
            Ok((k.clone(), t))
        })
        .collect()
}

fn field_ok(f: &str) -> bool {
    !f.is_empty() && f.len() <= 64 && f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !f.starts_with('_')
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// Does the row's field pass? A list field passes when any element does; a missing field
/// equals only null.
fn passes(row: &Value, field: &str, t: &Test) -> bool {
    let v = row.get(field).unwrap_or(&Value::Null);
    let one = |x: &Value| match t {
        Test::Equals(want) => same(x, want),
        Test::Contains(s) => x.as_str().is_some_and(|x| x.to_lowercase().contains(s.as_str())),
    };
    match v {
        Value::Array(items) => items.iter().any(one),
        v => one(v),
    }
}

/// A missing value, null or blank text: these sort last either way.
fn empty(v: &Value) -> bool {
    v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty())
}

/// Order two values of one field, a total order: empty last, then numbers by value before
/// text (without case, then exactly), before anything else.
fn order(a: &Value, b: &Value) -> Ordering {
    let rank = |v: &Value| match v {
        _ if empty(v) => 3,
        Value::Number(_) => 0,
        Value::String(_) => 1,
        _ => 2,
    };
    rank(a).cmp(&rank(b)).then_with(|| match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64().unwrap_or(0.0).total_cmp(&y.as_f64().unwrap_or(0.0)),
        (Value::String(x), Value::String(y)) => x.to_lowercase().cmp(&y.to_lowercase()).then_with(|| x.cmp(y)),
        _ => a.to_string().cmp(&b.to_string()),
    })
}

/// `field` or `-field` (descending).
fn sort_of(sort: Option<&str>) -> Result<Option<(String, bool)>, QueryError> {
    let Some(s) = sort.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None) };
    let (field, desc) = match s.strip_prefix('-') {
        Some(f) => (f, true),
        None => (s, false),
    };
    if !field_ok(field) {
        return Err(err("bad-request", format!("sort {s:?}: use a field name, with a leading - for newest or largest first")));
    }
    Ok(Some((field.to_string(), desc)))
}

fn page_of(req: &Request) -> Result<(usize, usize), QueryError> {
    let limit = req.limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 || limit > MAX_LIMIT {
        return Err(err("bad-request", format!("limit is 1 to {MAX_LIMIT}")));
    }
    Ok((req.offset.unwrap_or(0), limit))
}

/// Filter, sort and page rows that are all in memory. Returns the page and how many matched.
pub fn select(rows: &[Value], req: &Request) -> Result<(Vec<Value>, usize), QueryError> {
    let tests = tests_of(&req.filter)?;
    let sort = sort_of(req.sort.as_deref())?;
    let (offset, limit) = page_of(req)?;
    let mut hits: Vec<&Value> = rows.iter().filter(|r| tests.iter().all(|(f, t)| passes(r, f, t))).collect();
    if let Some((field, desc)) = &sort {
        let null = Value::Null;
        hits.sort_by(|a, b| {
            let (x, y) = (a.get(field).unwrap_or(&null), b.get(field).unwrap_or(&null));
            // Nothing sorts last either way.
            match (empty(x), empty(y), desc) {
                (false, false, true) => order(y, x),
                _ => order(x, y),
            }
        });
    }
    let total = hits.len();
    Ok((hits.into_iter().skip(offset).take(limit).cloned().collect(), total))
}

/// A row as the backends build it: its fields, its key within the catalog's type, its source.
#[derive(Debug)]
pub struct Row {
    pub key: String,
    pub fields: Value,
    pub source: Value,
}

/// A Citation for a row that is not from a git repo.
pub fn saved_source(catalog: &str, path: &str, source_url: Option<String>) -> Value {
    let mut c = json!({ "repo": catalog, "path": path });
    if let Some(u) = web_link(source_url.as_deref()) {
        c["source_url"] = json!(u);
    }
    c
}

/// What a backend gives back: every row (the query filters them here), or one page the CLI
/// already filtered (votes).
enum Loaded {
    All(Arc<Vec<Value>>),
    /// `person`: for a `person` filter, whether govbot matched them in the records.
    Page { rows: Vec<Value>, total: usize, person: Option<Value> },
}

struct Got {
    loaded: Loaded,
    modified: Option<String>,
    fetched_at: Option<String>,
}

/// Rows as the query hands them on: the fields plus `_id` and `_source`.
fn finish(catalog: &str, kind: &str, rows: Vec<Row>) -> Vec<Value> {
    rows.into_iter()
        .map(|r| {
            let mut v = match r.fields {
                Value::Object(m) => Value::Object(m),
                other => json!({ "value": other }),
            };
            v["_id"] = json!(format!("{catalog}/{kind}/{}", r.key));
            v["_source"] = r.source;
            v
        })
        .collect()
}

type RowsCache = std::collections::HashMap<(String, String), (Instant, Arc<Vec<Value>>, Option<String>)>;

fn rows_cache() -> &'static Mutex<RowsCache> {
    static C: OnceLock<Mutex<RowsCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(RowsCache::new()))
}

fn load(dirs: &Dirs, board: &Board, e: &Entry, b: &Backend, req: &Request) -> Result<Got, QueryError> {
    let failed = |m: String| err("failed", m);
    let all = |rows: Vec<Row>| Loaded::All(Arc::new(finish(&e.id, &req.kind, rows)));
    // Legislation and the council are read the same way; Chicago's code is `chi`.
    let code = match b {
        Backend::Legislation(c) => Some(c.as_str()),
        Backend::Chicago => Some("chi"),
        _ => None,
    };
    match (code, b, req.kind.as_str()) {
        (Some(code), _, "bills") => {
            let key = (e.id.clone(), "bills".to_string());
            if let Some((at, rows, modified)) = rows_cache().lock().ok().and_then(|m| m.get(&key).cloned())
                && at.elapsed() < ROWS_TTL
            {
                return Ok(Got { loaded: Loaded::All(rows), modified, fetched_at: None });
            }
            let (rows, modified) = legislation::bills(dirs, code).map_err(failed)?;
            let rows = Arc::new(finish(&e.id, "bills", rows));
            if let Ok(mut m) = rows_cache().lock() {
                m.insert(key, (Instant::now(), rows.clone(), modified.clone()));
            }
            Ok(Got { loaded: Loaded::All(rows), modified, fetched_at: None })
        }
        (Some(code), _, "votes") => {
            let v = legislation::votes(dirs, code, req, &board.issues)?;
            Ok(Got { loaded: Loaded::Page { rows: finish(&e.id, "votes", v.rows), total: v.total, person: v.person }, modified: v.data_through, fetched_at: None })
        }
        (Some(code), _, "people") => {
            let (rows, modified) = legislation::people(dirs, &e.id, code)?;
            Ok(Got { loaded: all(rows), modified, fetched_at: None })
        }
        (_, Backend::ExecOrders, "orders") => {
            let file = exec_orders::cache_file(&dirs.data());
            let c = exec_orders::read_cache(&file).ok_or_else(|| err("not-installed", "The executive orders haven't been fetched yet"))?;
            let rows = exec_orders::rows(&c, &e.id, &dirs.shown(&file));
            Ok(Got { loaded: all(rows), modified: None, fetched_at: Some(c.fetched_at) })
        }
        (_, Backend::Donors, kind) => {
            let saved = donors::saved_in(&donors::dir_in(&dirs.workspace));
            let rows = donors::rows(&saved, kind, &e.id, |p| dirs.shown(p));
            Ok(Got { loaded: all(rows), modified: None, fetched_at: saved.oldest.and_then(rfc3339) })
        }
        (_, Backend::Elections, kind) => {
            let file = elections::saved_file(&dirs.data());
            let c = elections::read_saved(&file).ok_or_else(|| err("not-installed", "The elections feed hasn't been fetched yet"))?;
            let rows = elections::rows(&c, kind, &e.id, &dirs.shown(&file));
            Ok(Got { loaded: all(rows), modified: c.data["generated_at"].as_str().map(String::from), fetched_at: Some(c.fetched_at) })
        }
        _ => Err(err("bad-type", format!("{} has no {:?} records", e.title, req.kind))),
    }
}

/// A dashboard's query: `board` is its manifest, which must name the catalog. Reads only what
/// is saved here.
pub fn query(dirs: &Dirs, board: &Board, catalog: &str, req: &Request) -> Result<Value, QueryError> {
    if !board.catalogs.iter().any(|c| c == catalog) {
        return Err(err("not-declared", format!("{catalog:?} isn't in this dashboard's dashboard.json")));
    }
    let e = find(catalog).ok_or_else(|| err("not-declared", format!("{catalog:?} isn't a catalog Govbot knows")))?;
    if !e.types.contains(&req.kind) {
        return Err(err("bad-type", format!("{} has no {:?} records. It has: {}", e.title, req.kind, e.types.join(", "))));
    }
    // The request is checked before anything is read.
    tests_of(&req.filter)?;
    sort_of(req.sort.as_deref())?;
    let (offset, limit) = page_of(req)?;
    let b = backend(e).ok_or_else(|| err("not-installed", format!("This version of Govbot Desktop can't read {}. Update Govbot Desktop.", e.title)))?;
    let status = here(dirs, e, &b).map_err(|m| err("failed", m))?;
    if !status.installed {
        return Err(err("not-installed", format!("{} isn't on this computer yet", e.title)));
    }
    let copy = load(dirs, board, e, &b, req)?;
    let (rows, total, person) = match copy.loaded {
        Loaded::All(rows) => {
            let (rows, total) = select(&only_given_tags(&rows, &board.issues), req)?;
            (rows, total, None)
        }
        Loaded::Page { rows, total, person } => (rows.into_iter().skip(offset).take(limit).collect(), total, person),
    };
    let mut answer = json!({
        "rows": rows,
        "total": total,
        "catalog": { "id": e.id, "modified": copy.modified, "fetched_at": copy.fetched_at, "coverage": coverage(&status) },
    });
    if let Some(p) = person {
        answer["person"] = p;
    }
    Ok(answer)
}

/// Legislation read through the bundled CLI (bills, votes) and the roster file (people).
pub(crate) mod legislation {
    use super::*;
    use crate::{app_cli, command};

    /// Each bill as `govbot query catalog` gives it (cached by the CLI per repo HEAD).
    pub fn bills(dirs: &Dirs, code: &str) -> Result<(Vec<Row>, Option<String>), String> {
        let out = crate::read_catalog(&[code.to_string()])?;
        let v: Value = serde_json::from_str(&out).map_err(|e| format!("reading govbot's bill list: {e}"))?;
        let repos: Vec<(String, Option<String>)> = v["jurisdictions"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|j| j["repos"].as_array().cloned().unwrap_or_default())
            .filter_map(|r| Some((text(&r["repo"])?, text(&r["commit"]))))
            .collect();
        let data = dirs.data();
        // The data's own date: its newest action (ISO dates sort as text). Not when this computer
        // last synced: a fresh clone of months-old bills would show today.
        let newest = v["bills"].as_array().into_iter().flatten().filter_map(|b| text(&b["latest_action"])).max();
        let rows = v["bills"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                let path = text(&b["path"])?;
                let key = format!("{}/{}", text(&b["session"])?, text(&b["bill"])?);
                // Which repo holds it: the only one, else the one with the file.
                let (repo, commit) = match repos.as_slice() {
                    [only] => only.clone(),
                    many => many.iter().find(|(r, _)| data.join("repos").join(r).join(&path).is_file()).cloned().or_else(|| many.first().cloned())?,
                };
                let mut source = json!({ "repo": repo, "path": path });
                if let Some(c) = commit {
                    source["commit"] = json!(c);
                }
                if let Some(u) = web_link(b["url"].as_str()) {
                    source["source_url"] = json!(u);
                }
                Some(Row { key, fields: b.clone(), source })
            })
            .collect::<Vec<_>>();
        Ok((rows, newest))
    }

    /// The filters `govbot query votes` applies itself, and the flag for each.
    pub const VOTE_FILTERS: &[(&str, &str)] = &[("session", "--session"), ("bill", "--identifier"), ("person", "--person"), ("chamber", "--chamber"), ("motion", "--motion"), ("tag", "--tag")];

    /// What [`votes`] read.
    #[derive(Debug)]
    pub struct Votes {
        pub rows: Vec<Row>,
        /// How many matched, before the cap.
        pub total: usize,
        /// With a `person` filter: `{ query, matched }`, so "not found under that name" isn't
        /// shown as "no roll calls".
        pub person: Option<Value>,
        /// The newest roll call read, whatever the filters: the data's own date.
        pub data_through: Option<String>,
    }

    /// Roll calls through `govbot query votes`, which filters and caps them itself. Sorting is
    /// the CLI's. A `person` filter is a name or the roster's `ocd-person/...` id; govbot tries
    /// the other names the roster gives for them.
    /// `issues`: the issues the dashboard is given ([`given_issues`]); it may filter by one of
    /// them (`tag`) and no other, or a tag would let it learn the rest, one guess at a time.
    pub fn votes(dirs: &Dirs, code: &str, req: &Request, issues: &[String]) -> Result<Votes, QueryError> {
        if req.sort.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            return Err(err("bad-request", "votes come in govbot's order; sort isn't supported for them"));
        }
        let (offset, limit) = page_of(req)?;
        let mut filters: Vec<String> = Vec::new();
        for (field, value) in &req.filter {
            let flag = VOTE_FILTERS.iter().find(|(f, _)| f == field).map(|(_, flag)| *flag).ok_or_else(|| {
                err("bad-request", format!("votes can be filtered by {} only", VOTE_FILTERS.iter().map(|(f, _)| *f).collect::<Vec<_>>().join(", ")))
            })?;
            let arg = match value {
                Value::String(s) => s.clone(),
                Value::Object(o) if field == "motion" => o.get("contains").and_then(Value::as_str).map(String::from).ok_or_else(|| err("bad-request", "motion: use text or {\"contains\": text}"))?,
                _ => return Err(err("bad-request", format!("filter {field}: use text"))),
            };
            if arg.starts_with('-') || arg.len() > 200 {
                return Err(err("bad-request", format!("filter {field}: not a usable value")));
            }
            if field == "tag" && !issues.contains(&arg) {
                return Err(err("bad-request", "filter tag: use one of the issues settings gives this dashboard"));
            }
            filters.push(flag.to_string());
            filters.push(arg);
        }
        // The filter flags come from VOTE_FILTERS (cli_contract.rs checks them).
        let mut c = command(app_cli());
        c.args(["query", "votes", "--jurisdiction", code, "--limit", &offset.saturating_add(limit).to_string()]).args(&filters);
        c.arg("--govbot-dir").arg(dirs.data()).arg("--tags-dir").arg(&dirs.workspace);
        let out = crate::run_output(c, "govbot query votes").map_err(|m| err("failed", m))?;
        let v: Value = serde_json::from_str(&out).map_err(|e| err("failed", format!("reading govbot's votes: {e}")))?;
        Ok(votes_from(v))
    }

    /// `govbot query votes`'s answer as the bridge passes it on: each roll call with its citation
    /// as `_source`, and from the summary whether a `person` was matched and the data's date.
    pub(crate) fn votes_from(v: Value) -> Votes {
        let results = v["results"].as_array().cloned().unwrap_or_default();
        let total = v["truncation"]["total_matching"].as_u64().map(|n| n as usize).unwrap_or(results.len());
        let rows = results
            .into_iter()
            .filter_map(|mut r| {
                let source = r.as_object_mut()?.shift_remove("citation")?;
                let key = format!("{}/{}", text(&source["repo"])?, text(&source["path"])?);
                let mut s = json!({ "repo": source["repo"], "path": source["path"] });
                if let Some(c) = text(&source["commit"]) {
                    s["commit"] = json!(c);
                }
                if let Some(u) = web_link(source["source_url"].as_str()) {
                    s["source_url"] = json!(u);
                }
                Some(Row { key, fields: r, source: s })
            })
            .collect();
        let summary = &v["summary"];
        let person = summary["person_match"]["matched"].as_bool().map(|matched| json!({ "query": summary["person_match"]["query"], "matched": matched }));
        Votes { rows, total, person, data_through: text(&summary["data_through"]) }
    }

    /// Officials from the roster file a download saves (`govbot roster`): `usa` reads `us.json`.
    pub fn people(dirs: &Dirs, catalog: &str, code: &str) -> Result<(Vec<Row>, Option<String>), QueryError> {
        let name = if code == "usa" { "us" } else { code };
        let file = dirs.data().join("roster").join(format!("{name}.json"));
        let text_in = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(_) => return Err(err("not-installed", "This place's list of officials isn't on this computer yet. Update the catalog to get it.")),
        };
        let v: Value = serde_json::from_str(crate::without_bom(&text_in)).map_err(|e| err("failed", format!("{}: {e}", dirs.shown(&file))))?;
        if v["schema"] != 1 || !v["people"].is_array() {
            return Err(err("failed", format!("{} is a roster this version of Govbot can't read", dirs.shown(&file))));
        }
        // The CLI's roster address (roster.rs DEFAULT_URL_BASE); Chicago's comes in the zip.
        let from = (code != "chi").then(|| format!("https://getgovbot.org/roster/{name}.json"));
        let path = dirs.shown(&file);
        let rows = v["people"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, p)| Row {
                key: text(&p["ocd_person"]).unwrap_or_else(|| format!("row-{i}")),
                fields: p.clone(),
                source: saved_source(catalog, &path, from.clone()),
            })
            .collect();
        Ok((rows, text(&v["generated_at"])))
    }
}

// ---- Commands ----

/// Every catalog with what of it is here (Settings' Saved data catalogs, the + tab).
#[tauri::command]
pub async fn catalogs_list(sizes: Option<bool>) -> Result<Vec<Value>, String> {
    blocking(move || list(&Dirs::current(), sizes.unwrap_or(false))).await
}

#[tauri::command]
pub async fn catalog_install(app: crate::host::Host, id: String) -> Result<String, String> {
    blocking(move || run_action(&app, &id, Action::Install)).await
}

#[tauri::command]
pub async fn catalog_update(app: crate::host::Host, id: String) -> Result<String, String> {
    blocking(move || run_action(&app, &id, Action::Update)).await
}

#[tauri::command]
pub async fn catalog_remove(app: crate::host::Host, id: String) -> Result<String, String> {
    blocking(move || run_action(&app, &id, Action::Remove)).await
}

/// "Needs: ...": the required catalogs a dashboard is missing on this computer. `state` is
/// where the person lives, when they said (For You's legislation is that state's).
#[tauri::command]
pub async fn dashboard_needs(dashboard: String, state: Option<String>) -> Result<Vec<Need>, String> {
    blocking(move || {
        let dirs = Dirs::current();
        let board = declared(&dirs, &dashboard).ok_or_else(|| format!("{dashboard:?} has no readable dashboard.json"))?;
        let have: std::collections::HashSet<String> =
            list(&dirs, false)?.into_iter().filter(|c| c["status"]["installed"] == true).filter_map(|c| c["id"].as_str().map(String::from)).collect();
        Ok(needs_of(&board, &|id| have.contains(id), state.as_deref()))
    })
    .await
}

/// What a dashboard is told when reading went wrong. The details (CLI output, paths on this
/// computer, the person's issue names in a CLI message) stay in the app's log.
const FAILED: &str = "Govbot couldn't read this catalog on this computer. Try again, or update it in Settings > Data.";

/// The bridge's `query`, for one dashboard: the catalog must be one its `dashboard.json` names.
/// There is no way to ask without a dashboard.
#[tauri::command]
pub async fn catalog_query(dashboard: String, catalog: String, request: Value, issues: Option<Vec<String>>) -> Result<Value, QueryError> {
    let req: Request = serde_json::from_value(request).map_err(|e| err("bad-request", format!("request: {e}")))?;
    blocking(move || {
        let dirs = Dirs::current();
        let mut board = declared(&dirs, &dashboard).ok_or_else(|| err("not-declared", format!("{dashboard:?} has no readable dashboard.json")))?;
        board.issues = given_issues(&board, &issues.unwrap_or_default());
        query(&dirs, &board, &catalog, &req).map_err(|e| {
            if e.code != "failed" {
                return e;
            }
            eprintln!("catalog_query {dashboard} {catalog}: {}", e.message);
            err("failed", FAILED)
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-catalogs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn req(v: Value) -> Request {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_registry_parses_and_every_catalog_has_a_backend() {
        let r = registry();
        assert!(r.len() >= 60, "{}", r.len());
        for e in r {
            assert!(backend(e).is_some(), "{} has no backend in this app", e.id);
            assert!(!e.types.is_empty(), "{}", e.id);
        }
        let il = find("legislation-il").unwrap();
        assert_eq!((il.kind, il.types.clone()), (Kind::Git, vec!["bills".to_string(), "votes".into(), "people".into()]));
        assert_eq!(find("chi-council").unwrap().kind, Kind::Zip);
        assert!(find("chi-council").unwrap().url.as_deref().unwrap().ends_with("chi-data.zip"));
        let fec = find("fec-donors").unwrap();
        assert_eq!((fec.kind, fec.needs_key.as_deref()), (Kind::Live, Some("fec")));
        assert_eq!(backend(find("legislation-usa").unwrap()), Some(Backend::Legislation("usa".into())));
    }

    #[test]
    fn ids_follow_the_contract() {
        for ok in ["legislation-il", "a", "fec-donors", &"a".repeat(63)] {
            assert!(id_ok(ok), "{ok}");
        }
        for bad in ["", "-x", "Il", "a_b", "../x", "a/b", &"a".repeat(64)] {
            assert!(!id_ok(bad), "{bad}");
        }
    }

    #[test]
    fn only_web_links_are_kept() {
        assert_eq!(web_link(Some("https://ilga.gov/x")).as_deref(), Some("https://ilga.gov/x"));
        assert_eq!(web_link(Some("http://www.ilga.gov/")).as_deref(), Some("http://www.ilga.gov/"));
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "https://", "https://user@evil.example/", "https://a b/", "ftp://x"] {
            assert_eq!(web_link(Some(bad)), None, "{bad}");
        }
    }

    fn rows() -> Vec<Value> {
        vec![
            json!({"id": "HB 1", "title": "Housing Costs", "session": "104th", "sponsors": ["Ann Lee", "Bo Diaz"], "votes": 3, "latest_action": "2026-02-01"}),
            json!({"id": "SB 2", "title": "Transit buses", "session": "104th", "sponsors": ["Bo Diaz"], "votes": 10, "latest_action": "2026-03-01"}),
            json!({"id": "HB 3", "title": "Fair housing", "session": "103rd", "sponsors": [], "votes": 1}),
        ]
    }

    #[test]
    fn filters_match_values_lists_and_contains_without_case() {
        let ids = |r: Request| select(&rows(), &r).unwrap().0.iter().map(|v| v["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"session": "104th"}}))), ["HB 1", "SB 2"]);
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"title": {"contains": "HOUSING"}}}))), ["HB 1", "HB 3"]);
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"sponsors": "Bo Diaz"}}))), ["HB 1", "SB 2"], "a list field matches any element");
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"sponsors": {"contains": "lee"}}}))), ["HB 1"]);
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"votes": 10.0}}))), ["SB 2"], "numbers compare by value");
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"latest_action": null}}))), ["HB 3"], "a missing field equals null");
        assert_eq!(ids(req(json!({"type": "bills", "filter": {"session": "104th", "votes": 3}}))), ["HB 1"], "every filter must pass");
    }

    #[test]
    fn sort_pages_and_totals() {
        let r = req(json!({"type": "bills", "sort": "-latest_action", "limit": 2}));
        let (page, total) = select(&rows(), &r).unwrap();
        assert_eq!(total, 3);
        assert_eq!(page.iter().map(|v| v["id"].as_str().unwrap()).collect::<Vec<_>>(), ["SB 2", "HB 1"]);
        let (page, _) = select(&rows(), &req(json!({"type": "bills", "sort": "-latest_action", "offset": 2}))).unwrap();
        assert_eq!(page[0]["id"], "HB 3", "missing values sort last, also descending");
        let (page, _) = select(&rows(), &req(json!({"type": "bills", "sort": "votes"}))).unwrap();
        assert_eq!(page.iter().map(|v| v["votes"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 3, 10], "numbers sort by value");
        let (page, total) = select(&rows(), &req(json!({"type": "bills", "offset": 9}))).unwrap();
        assert_eq!((page.len(), total), (0, 3));
        // A field with mixed values still sorts (a total order): numbers, text, then blanks.
        let mixed = vec![json!({"v": ""}), json!({"v": "b"}), json!({"v": 2}), json!({"v": true}), json!({"v": "A"}), json!({}), json!({"v": 10})];
        let (page, _) = select(&mixed, &req(json!({"type": "x", "sort": "v"}))).unwrap();
        assert_eq!(page.iter().map(|r| r.get("v").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(), [json!(2), json!(10), json!("A"), json!("b"), json!(true), json!(""), Value::Null]);
        let (page, _) = select(&mixed, &req(json!({"type": "x", "sort": "-v"}))).unwrap();
        assert_eq!(page[0]["v"], true);
        assert!(page[5..].iter().all(|r| empty(r.get("v").unwrap_or(&Value::Null))), "blanks last, also descending");
    }

    #[test]
    fn bad_requests_are_refused_before_anything_is_read() {
        let bad = |v: Value| select(&rows(), &req(v)).unwrap_err().code;
        assert_eq!(bad(json!({"type": "bills", "limit": 0})), "bad-request");
        assert_eq!(bad(json!({"type": "bills", "limit": MAX_LIMIT + 1})), "bad-request");
        assert_eq!(bad(json!({"type": "bills", "filter": {"title": {"regex": ".*"}}})), "bad-request");
        assert_eq!(bad(json!({"type": "bills", "filter": {"title": ["a"]}})), "bad-request");
        assert_eq!(bad(json!({"type": "bills", "filter": {"_id": "x"}})), "bad-request");
        assert_eq!(bad(json!({"type": "bills", "sort": "title; drop"})), "bad-request");
        assert_eq!(select(&rows(), &req(json!({"type": "bills"}))).unwrap().0.len(), 3, "limit defaults to 100");
    }

    /// A dashboard whose manifest names these catalogs.
    fn board(catalogs: &[&str], listens_issues: bool) -> Board {
        Board { catalogs: catalogs.iter().map(|c| c.to_string()).collect(), listens_issues, ..Default::default() }
    }

    #[test]
    fn undeclared_unknown_and_wrong_type_queries_are_refused() {
        let dirs = Dirs { workspace: tmp("refused") };
        let r = req(json!({"type": "orders"}));
        assert_eq!(query(&dirs, &board(&["legislation-il"], false), "federal-executive-orders", &r).unwrap_err().code, "not-declared");
        assert_eq!(query(&dirs, &Board::default(), "federal-executive-orders", &r).unwrap_err().code, "not-declared", "no manifest, nothing to read");
        let all = board(&["no-such-catalog", "federal-executive-orders", "legislation-il", "il-elections"], false);
        assert_eq!(query(&dirs, &all, "no-such-catalog", &r).unwrap_err().code, "not-declared");
        let e = query(&dirs, &all, "federal-executive-orders", &req(json!({"type": "bills"}))).unwrap_err();
        assert_eq!(e.code, "bad-type");
        assert!(e.message.contains("orders"), "{}", e.message);
        assert_eq!(query(&dirs, &all, "legislation-il", &req(json!({"type": "donors"}))).unwrap_err().code, "bad-type");
        assert_eq!(query(&dirs, &all, "federal-executive-orders", &r).unwrap_err().code, "not-installed");
        assert_eq!(query(&dirs, &all, "il-elections", &req(json!({"type": "races"}))).unwrap_err().code, "not-installed");
        assert_eq!(query(&dirs, &all, "federal-executive-orders", &req(json!({"type": "orders", "limit": 5000}))).unwrap_err().code, "bad-request");
    }

    #[test]
    fn the_council_folder_is_measured_only_when_sizes_are_asked_for() {
        let dirs = Dirs { workspace: tmp("council") };
        let dir = chi_data::council_dir(&dirs.data()).join("bills");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), "12345").unwrap();
        let e = find("chi-council").unwrap();
        let quick = local_status(&dirs, e, &Backend::Chicago, false);
        assert!(quick.installed && quick.updated.is_some());
        assert_eq!(quick.size_bytes, None, "no walk: opening a tab lists the catalogs");
        let measured = local_status(&dirs, e, &Backend::Chicago, true);
        assert_eq!(measured.size_bytes, Some(5));
    }

    #[test]
    fn votes_carry_the_roll_calls_date_and_whether_the_person_matched() {
        let cite = json!({"repo": "il-104th", "commit": "abc1234", "path": "country:us/state:il/sessions/104th/bills/SB1/vote_event_logs.jsonl#L1", "source_url": "https://ilga.gov/x.pdf"});
        let found = legislation::votes_from(json!({
            "results": [{"bill_identifier": "SB1", "citation": cite}],
            "truncation": {"total_matching": 17},
            "summary": {"data_through": "2026-12-03", "person_match": {"query": "Mike Simmons-Gessesse", "matched": true, "method": "exact_name", "confidence": "high"}},
        }));
        assert_eq!((found.rows.len(), found.total), (1, 17));
        assert_eq!(found.data_through.as_deref(), Some("2026-12-03"));
        assert_eq!(found.person, Some(json!({"query": "Mike Simmons-Gessesse", "matched": true})), "only the query and yes or no");
        assert_eq!(found.rows[0].source["source_url"], "https://ilga.gov/x.pdf");
        let missed = legislation::votes_from(json!({"results": [], "truncation": {"total_matching": 0}, "summary": {"person_match": {"query": "Nobody", "matched": false}}}));
        assert_eq!(missed.person, Some(json!({"query": "Nobody", "matched": false})));
        assert_eq!(missed.data_through, None);
        assert_eq!(legislation::votes_from(json!({"results": [], "summary": {}})).person, None, "no person filter, no person");
    }

    #[test]
    fn votes_filter_by_one_of_the_given_issues_only() {
        let dirs = Dirs { workspace: tmp("tag") };
        let given = vec!["housing".to_string()];
        let ask = |filter: Value, issues: &[String]| legislation::votes(&dirs, "il", &req(json!({"type": "votes", "filter": filter})), issues).unwrap_err();
        let e = ask(json!({"tag": "housing"}), &[]);
        assert_eq!(e.code, "bad-request", "no issues given, no tag");
        assert!(e.message.contains("settings gives"), "{}", e.message);
        // A guess (a preset or a custom topic not given) and nonsense get the same answer.
        for bad in ["schools", "renter-protections", "../x", "Housing", ""] {
            let e = ask(json!({"tag": bad}), &given);
            assert_eq!((e.code, e.message.as_str()), ("bad-request", "filter tag: use one of the issues settings gives this dashboard"), "{bad:?}");
        }
    }

    #[test]
    fn a_dashboard_is_given_only_preset_issues_and_only_when_it_listens() {
        let host = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mine = host(&["transit", "renter-protections", "housing", "housing", "My Block"]);
        assert_eq!(given_issues(&board(&["legislation-il"], true), &mine), host(&["housing", "transit"]));
        assert!(given_issues(&board(&["legislation-il"], false), &mine).is_empty(), "doesn't listen (or withheld)");
    }

    #[test]
    fn preset_issues_match_the_app_chips() {
        let ts = include_str!("../../src/politicians/mine.ts");
        let list = ts.split("export const ISSUES = [").nth(1).and_then(|t| t.split(']').next()).unwrap();
        let chips: Vec<&str> = list.split(',').map(|x| x.trim().trim_matches('"')).filter(|x| !x.is_empty()).collect();
        assert_eq!(chips, PRESET_ISSUES.to_vec());
    }

    #[test]
    fn bill_rows_carry_only_the_given_issues_and_filters_cannot_see_the_rest() {
        let rows = Arc::new(vec![
            json!({"_id": "a", "title": "Rent", "tags": ["housing", "renter-protections"], "tags_below_threshold": ["transit", "my-block"]}),
            json!({"_id": "b", "title": "Bus", "tags": ["transit"], "tags_below_threshold": ["housing"]}),
            json!({"_id": "c", "title": "Untagged"}),
        ]);
        let given = vec!["housing".to_string()];
        let seen = only_given_tags(&rows, &given);
        assert_eq!(seen[0]["tags"], json!(["housing"]));
        assert!(seen[0].get("tags_below_threshold").is_none(), "nothing given left, so no field");
        assert!(seen[1].get("tags").is_none());
        assert_eq!(seen[1]["tags_below_threshold"], json!(["housing"]));
        assert_eq!(seen[2], rows[2]);
        let none = only_given_tags(&rows, &[]);
        assert!(none.iter().all(|r| r.get("tags").is_none() && r.get("tags_below_threshold").is_none()), "not listening: no topics at all");
        // A filter on a topic not given finds nothing, the same as one nobody has.
        for (tag, n) in [("renter-protections", 0), ("my-block", 0), ("transit", 0), ("housing", 1)] {
            let (hits, _) = select(&seen, &req(json!({"type": "bills", "filter": {"tags": tag}}))).unwrap();
            assert_eq!(hits.len(), n, "{tag}");
        }
        // A cleaned row reads exactly like one that never had topics: same keys, same order
        // (with `preserve_order`, a swap-remove would move the last key up and give it away).
        let tagged = Arc::new(vec![
            json!({"bill": "HB1", "tags": ["renter-protections"], "title": "Rent", "tags_below_threshold": ["my-block"], "url": "u", "path": "p"}),
            json!({"bill": "HB2", "tags": ["housing", "my-block"], "title": "Rent", "tags_below_threshold": ["my-block"], "url": "u", "path": "p"}),
        ]);
        let cleaned = only_given_tags(&tagged, &given);
        let text = |v: &Value| serde_json::to_string(v).unwrap();
        assert_eq!(text(&cleaned[0]), text(&json!({"bill": "HB1", "title": "Rent", "url": "u", "path": "p"})));
        assert_eq!(text(&cleaned[1]), text(&json!({"bill": "HB2", "tags": ["housing"], "title": "Rent", "url": "u", "path": "p"})));
        // Rows whose topics are all given are passed through as they are, not copied; a cleaned
        // copy is made once per list and issue set.
        let plain = Arc::new(vec![json!({"tags": ["housing"]}), json!({"title": "x"})]);
        assert!(Arc::ptr_eq(&only_given_tags(&plain, &given), &plain));
        assert!(Arc::ptr_eq(&only_given_tags(&rows, &given), &seen));
        assert!(!Arc::ptr_eq(&only_given_tags(&rows, &[]), &seen));
    }

    #[test]
    fn a_removed_live_catalog_stays_off_until_it_is_added_again() {
        let ws = tmp("off");
        let dirs = Dirs { workspace: ws.clone() };
        let file = exec_orders::cache_file(&dirs.data());
        exec_orders::write_cache(&file, &exec_orders::Cache { fetched_at: "2026-12-14T08:00:00Z".into(), source_url: exec_orders::query_url(), total_on_record: Some(0), orders: vec![] }).unwrap();
        let e = find(EXEC_ORDERS).unwrap();
        assert!(local_status(&dirs, e, &Backend::ExecOrders, false).installed);
        set_off(&dirs.data(), EXEC_ORDERS, true).unwrap();
        assert!(is_off_in(&dirs.data(), EXEC_ORDERS) && !is_off_in(&dirs.data(), DONORS));
        assert!(!local_status(&dirs, e, &Backend::ExecOrders, false).installed, "a copy Home saved meanwhile doesn't bring it back");
        set_off(&dirs.data(), EXEC_ORDERS, true).unwrap();
        assert_eq!(off_in(&dirs.data()), [EXEC_ORDERS]);
        set_off(&dirs.data(), EXEC_ORDERS, false).unwrap();
        assert!(local_status(&dirs, e, &Backend::ExecOrders, false).installed);
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn legislation_is_installed_with_every_repo_of_a_part() {
        let entry = |repos: &[&str]| Entry { repos: repos.iter().map(|r| r.to_string()).collect(), ..find("legislation-tx").unwrap().clone() };
        let part = |name: &str, repos: &[&str], cloned: &[&str]| crate::Part::for_test(name, repos, cloned);
        let tx = |current: crate::Part, archive: crate::Part| vec![crate::Jurisdiction::for_test("tx", vec![current, archive])];
        let lib = tx(part("current", &["o/tx-90r"], &["o/tx-90r"]), part("archive", &["o/h", "o/tx-891"], &["o/tx-891"]));
        let s = legislation_status(&entry(&["o/tx-90r"]), "tx", &lib);
        assert!(s.installed && s.part.as_deref() == Some("current"));
        // Bills and votes read every cloned repo of the place: holds says so.
        assert_eq!(s.holds.as_deref(), Some("current and earlier sessions"));
        assert_eq!(coverage(&s), json!({"part": "current", "holds": "current and earlier sessions", "stale": false}));
        let alone = tx(part("current", &["o/tx-90r"], &["o/tx-90r"]), part("archive", &["o/tx-891"], &[]));
        assert_eq!(legislation_status(&entry(&["o/tx-90r"]), "tx", &alone).holds.as_deref(), Some("current"));
        let only_old = tx(part("current", &["o/tx-90r"], &["o/tx-90r"]), part("archive", &["o/tx-891"], &["o/tx-891"]));
        assert_eq!(legislation_status(&entry(&["o/tx-891"]), "tx", &only_old).holds.as_deref(), Some("archive and the current session"));
        let s = legislation_status(&entry(&["o/h", "o/tx-891"]), "tx", &lib);
        assert_eq!(s.part.as_deref(), Some("current"), "one of the two earlier-session repos isn't here; the current session is");
        assert!(s.installed);
        let lib = tx(part("current", &["o/tx-90r", "o/tx-90s"], &["o/tx-90r"]), part("archive", &[], &[]));
        assert!(!legislation_status(&entry(&["o/tx-90r", "o/tx-90s"]), "tx", &lib).installed);
        // Only earlier sessions downloaded: installed as those (Explore and dashboards read them).
        let old = tx(part("current", &["o/tx-90r"], &[]), part("archive", &["o/tx-891"], &["o/tx-891"]));
        let s = legislation_status(&entry(&["o/tx-90r"]), "tx", &old);
        assert!(s.installed);
        assert_eq!(coverage(&s), json!({"part": "archive", "holds": "archive", "stale": false}));
        // Half an archive is not a copy.
        let half = tx(part("current", &["o/tx-90r"], &[]), part("archive", &["o/h", "o/tx-891"], &["o/tx-891"]));
        assert!(!legislation_status(&entry(&["o/tx-90r"]), "tx", &half).installed);
        assert_eq!(find("legislation-tx").unwrap().coverage.as_deref(), Some("current-session"));
    }

    #[test]
    fn saved_executive_orders_are_rows_with_ids_and_sources() {
        let ws = tmp("eo");
        let dirs = Dirs { workspace: ws.clone() };
        let mut o = exec_orders::Order { document_number: "2026-25444".into(), number: Some("14441".into()), title: "Providing an Order".into(), r#abstract: None, signed: Some("2026-12-09".into()), published: None, president: None, html_url: Some("https://www.federalregister.gov/d/2026-25444".into()), pdf_url: None };
        let older = exec_orders::Order { document_number: "2026-1".into(), signed: Some("2026-01-02".into()), html_url: None, ..o.clone() };
        o.title = "Housing Supply".into();
        exec_orders::write_cache(&exec_orders::cache_file(&dirs.data()), &exec_orders::Cache { fetched_at: "2026-12-14T08:00:00Z".into(), source_url: exec_orders::query_url(), total_on_record: Some(2), orders: vec![o, older] }).unwrap();
        let v = query(&dirs, &board(&["federal-executive-orders"], false), "federal-executive-orders", &req(json!({"type": "orders", "sort": "-signed"}))).unwrap();
        assert_eq!(v["total"], 2);
        assert_eq!(v["catalog"]["fetched_at"], "2026-12-14T08:00:00Z");
        let row = &v["rows"][0];
        assert_eq!(row["_id"], "federal-executive-orders/orders/2026-25444");
        assert_eq!(row["_source"]["repo"], "federal-executive-orders");
        assert_eq!(row["_source"]["path"], "govbot_data/exec_orders/federal.json");
        assert_eq!(row["_source"]["source_url"], "https://www.federalregister.gov/d/2026-25444");
        assert!(v["rows"][1]["_source"]["source_url"].as_str().unwrap().starts_with("https://www.federalregister.gov/api/"), "no page of its own: the query it came from");
        let s = local_status(&dirs, find("federal-executive-orders").unwrap(), &Backend::ExecOrders, false);
        assert!(s.installed && s.holds.as_deref() == Some("2 recent orders"));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn the_built_in_dashboards_name_what_their_tabs_read() {
        let fy = declared(&Dirs { workspace: tmp("builtin") }, FOR_YOU).unwrap();
        for c in ["legislation-usa", "legislation-il", "legislation-ca", "chi-council", EXEC_ORDERS, DONORS] {
            assert!(fy.catalogs.iter().any(|x| x == c), "For You reads {c}");
        }
        assert!(!fy.catalogs.iter().any(|x| x == "il-elections"));
        assert!(fy.listens_issues);
        assert_eq!(fy.catalogs.iter().filter(|c| *c == "legislation-usa").count(), 1);
        let ex = declared(&Dirs { workspace: tmp("builtin") }, EXPLORE).unwrap();
        let legislation = registry().iter().filter(|e| e.id.starts_with("legislation-")).count();
        assert_eq!(ex.catalogs.len(), legislation, "Explore reads every state's legislation and nothing else");
        assert!(!ex.listens_issues);
    }

    #[test]
    fn a_built_in_tab_reads_only_what_its_manifest_names_and_nothing_turned_off() {
        let data = tmp("gate");
        assert_eq!(reads_in(&data, &[FOR_YOU], EXEC_ORDERS), Ok(()));
        assert!(matches!(reads_in(&data, &[EXPLORE], EXEC_ORDERS), Err(Refused::Undeclared(_))));
        assert!(matches!(reads_in(&data, &[EXPLORE], "chi-council"), Err(Refused::Undeclared(_))));
        assert_eq!(reads_in(&data, &[FOR_YOU, EXPLORE], "chi-council"), Ok(()));
        assert_eq!(reads_in(&data, &[EXPLORE], &catalog_of("il")), Ok(()));
        assert_eq!(reads_in(&data, &[FOR_YOU], &catalog_of("us")), Ok(()));
        assert!(matches!(reads_in(&data, &[EXPLORE], &catalog_of("zz")), Err(Refused::Undeclared(_))));
        set_off(&data, DONORS, true).unwrap();
        assert_eq!(reads_in(&data, &[FOR_YOU], DONORS), Err(Refused::Off));
        set_off(&data, DONORS, false).unwrap();
        assert_eq!(reads_in(&data, &[FOR_YOU], DONORS), Ok(()));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn needs_lists_the_required_catalogs_that_are_missing() {
        let dirs = Dirs { workspace: tmp("needs") };
        let fy = declared(&dirs, FOR_YOU).unwrap();
        let ex = declared(&dirs, EXPLORE).unwrap();
        let none = |_: &str| false;
        let ids = |n: Vec<Need>| n.into_iter().map(|n| (n.id, n.install)).collect::<Vec<_>>();
        // Before the person says where they live, For You needs Congress only.
        assert_eq!(ids(needs_of(&fy, &none, None)), [("legislation-usa".into(), Some("legislation-usa".into()))]);
        assert_eq!(ids(needs_of(&fy, &none, Some("il"))), [("legislation-il".into(), Some("legislation-il".into())), ("legislation-usa".into(), Some("legislation-usa".into()))]);
        let have_il = |id: &str| id == "legislation-il";
        assert_eq!(ids(needs_of(&fy, &have_il, Some("il"))), [("legislation-usa".into(), Some("legislation-usa".into()))]);
        assert!(needs_of(&fy, &|_| true, Some("il")).is_empty(), "optional catalogs are never needs");
        assert_eq!(needs_of(&fy, &none, Some("IL; rm")).len(), 1, "a bad state is no state");
        // Explore needs one state, any state; it offers the person's own.
        assert_eq!(ids(needs_of(&ex, &none, None)), [("legislation-*".into(), None)]);
        assert_eq!(needs_of(&ex, &none, None)[0].title, "Legislation for at least one state");
        assert_eq!(ids(needs_of(&ex, &none, Some("ca"))), [("legislation-*".into(), Some("legislation-ca".into()))]);
        assert!(needs_of(&ex, &|id: &str| id == "legislation-usa", None).is_empty());
    }

    #[test]
    fn dashboards_that_use_a_catalog_are_found_and_bad_folders_skipped() {
        let ws = tmp("boards");
        let dirs = Dirs { workspace: ws.clone() };
        let put = |folder: &str, body: &str| {
            std::fs::create_dir_all(ws.join("dashboards").join(folder)).unwrap();
            std::fs::write(ws.join("dashboards").join(folder).join("dashboard.json"), body).unwrap();
        };
        put("housing-votes", r#"{"id":"housing-votes","name":"Housing votes","listens":["issues"],"catalogs":[{"id":"legislation-il","required":true},{"id":"fec-donors"}]}"#);
        put("other", r#"{"id":"not-the-folder","catalogs":[{"id":"legislation-il"}]}"#);
        put("Bad_Name", r#"{"id":"Bad_Name","catalogs":[{"id":"legislation-il"}]}"#);
        put("broken", "{ nope");
        put("for-you", r#"{"id":"for-you","name":"Fake","catalogs":[{"id":"fec-donors"}]}"#);
        put("family", r#"{"id":"family","name":"Family","catalogs":[{"id":"legislation-*","required":true,"of":"location"}]}"#);
        let found = dashboards(&dirs);
        let ids: Vec<&str> = found.iter().map(|b| b.who.id.as_str()).collect();
        assert_eq!(ids, ["for-you", "explore", "family", "housing-votes"], "built-ins first; a folder can't stand in for one");
        assert_eq!(found[0].who.name, "For You");
        assert!(found[2].catalogs.is_empty() && found[2].wants.is_empty(), "only a built-in may name a family");
        let b = declared(&dirs, "housing-votes").unwrap();
        // Withheld where the engine isn't cleared (here: no proxy set in a unit test): no issue
        // filter, no fec-donors.
        let host = vec!["housing".to_string()];
        let rows = Arc::new(vec![json!({"tags": ["housing"], "tags_below_threshold": ["transit"]})]);
        if crate::dash_frame::settings_withheld(&ws, "housing-votes") {
            assert_eq!(b.catalogs, ["legislation-il"]);
            assert!(!b.listens_issues);
            // Withheld: given no issues even if the host sent some, so bill rows carry no topics.
            assert!(given_issues(&b, &host).is_empty());
            assert_eq!(only_given_tags(&rows, &given_issues(&b, &host))[0], json!({}));
        } else {
            assert_eq!(b.catalogs, ["legislation-il", "fec-donors"]);
            assert!(b.listens_issues);
            assert_eq!(only_given_tags(&rows, &given_issues(&b, &host))[0], json!({"tags": ["housing"]}));
        }
        // The same board with withholding forced on (the Mac today), whatever this machine is.
        let withheld = Board { listens_issues: false, ..b.clone() };
        assert_eq!(only_given_tags(&rows, &given_issues(&withheld, &host))[0], json!({}));
        assert!(declared(&dirs, "../housing-votes").is_none());
        assert!(declared(&dirs, "other").is_none());
        // Read the host's way: a link or an oversized file is skipped, never read through.
        #[cfg(unix)]
        {
            std::fs::create_dir_all(ws.join("dashboards/zero")).unwrap();
            std::os::unix::fs::symlink("/dev/zero", ws.join("dashboards/zero/dashboard.json")).unwrap();
        }
        put("huge", &format!(r#"{{"id":"huge","name":"Huge","catalogs":[{{"id":"legislation-il"}}],"pad":"{}"}}"#, "x".repeat(70_000)));
        assert!(declared(&dirs, "zero").is_none() && declared(&dirs, "huge").is_none());
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn a_live_copy_is_stale_after_its_ttl() {
        let now = chrono::Utc::now().timestamp();
        assert!(!stale(Some(now - 3600), Some(6)));
        assert!(stale(Some(now - 7 * 3600), Some(6)));
        assert!(!stale(None, Some(6)));
        assert!(!stale(Some(0), None));
    }

    /// Every kind of query against a real Govbot folder, through the bundled govbot:
    /// `cargo test --lib real_folder -- --ignored --nocapture` (the folder Settings names, else
    /// ~/govbot-workspace; point HOME at a folder whose .govbot/desktop-settings.json names another).
    #[test]
    #[ignore]
    fn real_folder() {
        let dirs = Dirs::current();
        let listed = list(&dirs, false).unwrap();
        for c in listed.iter().filter(|c| c["status"]["installed"] == true) {
            println!("installed: {} ({})", c["id"], c["status"]["holds"]);
        }
        let all = Board { catalogs: registry().iter().map(|e| e.id.clone()).collect(), ..Default::default() };
        let ask = |catalog: &str, v: Value| {
            let t = Instant::now();
            let r = query(&dirs, &all, catalog, &req(v));
            match &r {
                Ok(v) => println!("{catalog}: {} of {} rows in {:?}; first: {}", v["rows"].as_array().unwrap().len(), v["total"], t.elapsed(), v["rows"][0].to_string().chars().take(300).collect::<String>()),
                Err(e) => println!("{catalog}: {} {}", e.code, e.message),
            }
            r
        };
        let bills = ask("legislation-il", json!({"type": "bills", "filter": {"title": {"contains": "housing"}}, "sort": "-latest_action", "limit": 3})).unwrap();
        assert!(bills["rows"][0]["_source"]["repo"].is_string() && bills["rows"][0]["_id"].as_str().unwrap().starts_with("legislation-il/bills/"));
        ask("legislation-il", json!({"type": "bills", "limit": 1})).unwrap();
        // Topics: a dashboard given only `housing` sees no other, whatever govbot.yml holds.
        let given = Board { issues: vec!["housing".into()], listens_issues: true, ..all.clone() };
        for _ in 0..2 {
            let t = Instant::now();
            let r = query(&dirs, &given, "legislation-il", &req(json!({"type": "bills", "limit": 1000}))).unwrap();
            let names: std::collections::BTreeSet<String> = r["rows"].as_array().unwrap().iter().flat_map(|b| ["tags", "tags_below_threshold"].map(|f| b[f].as_array().cloned().unwrap_or_default())).flatten().filter_map(|t| t.as_str().map(String::from)).collect();
            println!("given housing: topics on bill rows {names:?} in {:?}", t.elapsed());
            assert!(names.iter().all(|n| n == "housing"), "{names:?}");
        }
        ask("legislation-il", json!({"type": "people", "filter": {"chamber": "upper"}, "sort": "name", "limit": 2})).unwrap();
        let _ = ask("chi-council", json!({"type": "bills", "limit": 2}));
        let _ = ask("chi-council", json!({"type": "people", "limit": 2}));
        let _ = ask("federal-executive-orders", json!({"type": "orders", "sort": "-signed", "limit": 2}));
        let _ = ask("fec-donors", json!({"type": "totals", "limit": 2}));
        let _ = ask("fec-donors", json!({"type": "pacs", "sort": "-total", "limit": 2}));
        if std::env::var_os("GOVBOT_REAL_VOTES").is_some() {
            let _ = ask("legislation-il", json!({"type": "votes", "filter": {"session": "104th"}, "limit": 2}));
        }
    }

    #[test]
    fn a_citation_path_is_relative_to_the_govbot_folder() {
        let dirs = Dirs { workspace: PathBuf::from("/x/ws") };
        assert_eq!(dirs.shown(&dirs.data().join("roster").join("il.json")), "govbot_data/roster/il.json");
        assert_eq!(saved_source("c", "p", Some("javascript:x".into())), json!({"repo": "c", "path": "p"}));
    }
}
