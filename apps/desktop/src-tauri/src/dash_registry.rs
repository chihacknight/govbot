//! The + tab's Browse list and Add: the ready-made dashboards in the repo's `dashboards/` folder.
//!
//! `dashboards/registry.json` (built by `scripts/build_dash_registry.py`, contract in
//! `apps/desktop/DASHBOARDS.md` section 1b) lists each dashboard with every file's size and
//! SHA-256. Add downloads exactly those files, one by one, refuses any that differ, puts them in a
//! hidden staging folder, checks the manifest, and only then swaps the folder in, so a failed or
//! cancelled Add leaves the old copy alone. Then it downloads the catalogs the dashboard
//! requires that are not on this computer yet, each as its own job.
//!
//! The download address is built into the app (`GOVBOT_DASHBOARDS_URL` overrides it for tests),
//! never read from the registry. Nothing here runs a dashboard: the dashboard host does that, and
//! `govbot dash check` runs in the repo's CI over every folder listed.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::catalogs::{self, Action};
use crate::dashboards;
use crate::jobs::{self, Ctx, Spec};

const BASE: &str = "https://raw.githubusercontent.com/chihacknight/govbot/main/dashboards";
/// The most files, bytes per file and bytes per dashboard Add will take; the check script holds
/// the repo to the same numbers.
pub const MAX_FILES: usize = 200;
pub const MAX_FILE: u64 = 2 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 10 * 1024 * 1024;
/// The list itself (a few KB for one dashboard).
const MAX_REGISTRY: u64 = 4 * 1024 * 1024;
use crate::dash_frame::MAX_NAME;
const EXTENSIONS: [&str; 12] = ["html", "css", "js", "json", "svg", "png", "jpg", "jpeg", "webp", "gif", "txt", "md"];

fn base() -> String {
    std::env::var("GOVBOT_DASHBOARDS_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| BASE.to_string()).trim_end_matches('/').to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Need {
    pub id: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub catalogs: Vec<Need>,
    pub files: Vec<File>,
    pub size: u64,
}

/// A file's path as the registry may give it: `a/b.css`, no dot-names, no `..`, no backslash or
/// `:`, only letters, digits, `_`, `-` and `.`, and an allowed extension.
pub fn path_ok(p: &str) -> bool {
    if p.is_empty() || p.len() > 120 {
        return false;
    }
    let segments_ok = p.split('/').all(|s| {
        !s.is_empty() && !s.starts_with('.') && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    });
    let ext = p.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    segments_ok && p.contains('.') && EXTENSIONS.contains(&ext.as_str())
}

fn text_of(v: &Value, key: &str, max: usize) -> Option<String> {
    let t = v.get(key)?.as_str()?;
    (t.chars().count() <= max && !t.chars().any(|c| c.is_control())).then(|| t.trim().to_string())
}

/// One registry entry, or why it can't be used. Everything is checked again here: the file is
/// read from the internet, so it is data, never trusted.
fn entry_of(v: &Value) -> Result<Entry, String> {
    let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    if !dashboards::valid_id(&id) || ["for-you", "explore"].contains(&id.as_str()) {
        return Err("not a dashboard id".into());
    }
    let name = text_of(v, "name", MAX_NAME).filter(|n| !n.is_empty()).ok_or("name is missing or too long")?;
    let files = v.get("files").and_then(Value::as_array).ok_or("no files")?;
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(format!("{} files is not between 1 and {MAX_FILES}", files.len()));
    }
    let mut out = Vec::new();
    let (mut seen, mut total) = (HashSet::new(), 0u64);
    for f in files {
        let path = f.get("path").and_then(Value::as_str).unwrap_or("");
        let size = f.get("size").and_then(Value::as_u64).ok_or("a file has no size")?;
        let sha = f.get("sha256").and_then(Value::as_str).unwrap_or("");
        if !path_ok(path) {
            return Err(format!("{path:?} is not a usable file name"));
        }
        if !seen.insert(path.to_ascii_lowercase()) {
            return Err(format!("{path:?} is listed twice"));
        }
        if size > MAX_FILE {
            return Err(format!("{path} is over {MAX_FILE} bytes"));
        }
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
            return Err(format!("{path} has no usable SHA-256"));
        }
        total += size;
        out.push(File { path: path.to_string(), size, sha256: sha.to_string() });
    }
    if total > MAX_TOTAL {
        return Err(format!("{total} bytes is over {MAX_TOTAL}"));
    }
    if !out.iter().any(|f| f.path == "dashboard.json") {
        return Err("no dashboard.json".into());
    }
    let catalogs = v
        .get("catalogs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| Some(Need { id: c.get("id")?.as_str()?.to_string(), required: c.get("required").and_then(Value::as_bool).unwrap_or(false) }))
        .filter(|c| catalogs::id_ok(&c.id))
        .collect();
    Ok(Entry {
        id,
        name,
        version: text_of(v, "version", 40).unwrap_or_default(),
        author: text_of(v, "author", 80).unwrap_or_default(),
        description: text_of(v, "description", 300).unwrap_or_default(),
        catalogs,
        files: out,
        size: total,
    })
}

/// The usable entries of a registry file. An entry that can't be used is left out (and logged),
/// so one mistake doesn't hide the rest. A file that isn't a registry at all is an error.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let v: Value = serde_json::from_str(crate::without_bom(text)).map_err(|e| format!("The list of dashboards isn't readable: {e}"))?;
    if v.get("schema") != Some(&Value::from(1)) {
        return Err("This list of dashboards is newer than this version of Govbot Desktop. Update Govbot Desktop.".into());
    }
    let list = v.get("dashboards").and_then(Value::as_array).ok_or("The list of dashboards has no dashboards")?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in list {
        match entry_of(item) {
            Ok(e) if seen.insert(e.id.clone()) => out.push(e),
            Ok(e) => eprintln!("dash registry: {} is listed twice", e.id),
            Err(why) => eprintln!("dash registry: skipped an entry: {why}"),
        }
    }
    Ok(out)
}

/// Whether `bytes` are the file the registry lists: its size and its SHA-256.
pub fn matches(f: &File, bytes: &[u8]) -> bool {
    bytes.len() as u64 == f.size && hex(bytes) == f.sha256
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Put every file of `entry` under `dest`, each fetched by `get(path)` and held to the registry's
/// size and hash. Nothing outside `dest` is written. `after(done, total)` says how far it is
/// and returns false to stop.
pub fn stage(entry: &Entry, dest: &Path, mut get: impl FnMut(&File) -> Result<Vec<u8>, String>, mut after: impl FnMut(usize, usize) -> bool) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    for (i, f) in entry.files.iter().enumerate() {
        let bytes = get(f)?;
        if !matches(f, &bytes) {
            return Err(format!("{} is not the file the list promised, so nothing was added.", f.path));
        }
        let mut to = dest.to_path_buf();
        to.extend(f.path.split('/'));
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&to, &bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        if !after(i + 1, entry.files.len()) {
            return Err("Cancelled".into());
        }
    }
    Ok(())
}

/// The staged folder must be the dashboard it says it is: a manifest the tab bar accepts, with the
/// name, version and catalogs the list gave, and its entry page.
pub fn check_staged(entry: &Entry, dir: &Path) -> Result<(), String> {
    let shown = dashboards::read_one(dir, &entry.id).map_err(|why| format!("{} can't be used: {why}.", entry.name))?;
    if shown.name != entry.name || (!entry.version.is_empty() && shown.version != entry.version) {
        return Err(format!("{} does not match its entry in the list, so nothing was added.", entry.name));
    }
    let raw = std::fs::read_to_string(dir.join("dashboard.json")).map_err(|e| e.to_string())?;
    let m: Value = serde_json::from_str(crate::without_bom(&raw)).map_err(|e| e.to_string())?;
    let mut named: Vec<(String, bool)> = m["catalogs"].as_array().into_iter().flatten().filter_map(|c| Some((c["id"].as_str()?.to_string(), c["required"].as_bool().unwrap_or(false)))).collect();
    let mut listed: Vec<(String, bool)> = entry.catalogs.iter().map(|c| (c.id.clone(), c.required)).collect();
    named.sort();
    listed.sort();
    if named != listed {
        return Err(format!("{}'s catalogs do not match its entry in the list, so nothing was added.", entry.name));
    }
    let page = m["entry"].as_str().unwrap_or("index.html");
    if !entry.files.iter().any(|f| f.path == page) {
        return Err(format!("{} has no {page}.", entry.name));
    }
    Ok(())
}

/// Swap the staged folder in for `live`. The old copy is put back if the swap fails. A linked
/// folder is never replaced or followed.
pub fn swap(staging: &Path, live: &Path, old: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(old);
    let had = match std::fs::symlink_metadata(live) {
        Ok(m) if m.file_type().is_symlink() => return Err("That dashboard's folder is a link, which Govbot does not replace. Remove the link first.".into()),
        Ok(_) => true,
        Err(_) => false,
    };
    if had {
        std::fs::rename(live, old).map_err(|e| format!("{}: {e}", live.display()))?;
    }
    if let Err(e) = std::fs::rename(staging, live) {
        if had {
            let _ = std::fs::rename(old, live);
        }
        return Err(format!("{}: {e}", live.display()));
    }
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

// ---- Network ----

fn client() -> Result<reqwest::Client, String> {
    // reqwest is built without a TLS provider of its own; an error just means one is installed.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .read_timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(3))
        .user_agent(concat!("govbot-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

/// At most `max` bytes of `url`; more, or a failure status, is an error.
async fn fetch(client: &reqwest::Client, url: &str, max: u64, ctx: Option<&Ctx>, what: &str) -> Result<Vec<u8>, String> {
    let mut r = client.get(url).send().await.map_err(|e| format!("Couldn't reach {what}: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("{what} answered {} ({url})", r.status()));
    }
    if r.content_length().is_some_and(|n| n > max) {
        return Err(format!("{what} is bigger than it should be, so it was not downloaded."));
    }
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("The download stopped: {e}"))? {
        if ctx.is_some_and(Ctx::cancelled) {
            return Err("Cancelled".into());
        }
        if out.len() as u64 + chunk.len() as u64 > max {
            return Err(format!("{what} is bigger than it should be, so it was not downloaded."));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn read_list() -> Result<Vec<Entry>, String> {
    let c = client()?;
    let url = format!("{}/registry.json", base());
    let body = tauri::async_runtime::block_on(fetch(&c, &url, MAX_REGISTRY, None, "the list of dashboards"))?;
    parse(&String::from_utf8_lossy(&body))
}

// ---- Browse ----

/// One dashboard as the + tab lists it.
#[derive(Debug, Serialize, PartialEq)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub size_bytes: u64,
    /// The version on this computer, if it is installed.
    pub installed: Option<String>,
    /// The catalogs it needs, with whether each is on this computer.
    pub catalogs: Vec<Have>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Have {
    pub id: String,
    pub title: String,
    pub required: bool,
    pub installed: bool,
}

fn items(list: &[Entry], here: &dashboards::Listing, have: impl Fn(&str) -> bool) -> Vec<Item> {
    list.iter()
        .map(|e| Item {
            id: e.id.clone(),
            name: e.name.clone(),
            version: e.version.clone(),
            author: e.author.clone(),
            description: e.description.clone(),
            size_bytes: e.size,
            installed: here.dashboards.iter().find(|d| d.id == e.id).map(|d| d.version.clone()),
            catalogs: e
                .catalogs
                .iter()
                .map(|c| Have { id: c.id.clone(), title: catalogs::find(&c.id).map(|x| x.title.clone()).unwrap_or_else(|| c.id.clone()), required: c.required, installed: have(&c.id) })
                .collect(),
        })
        .collect()
}

/// The ready-made dashboards, with what is already on this computer. Async and on a blocking
/// thread: it reads the network.
#[tauri::command]
pub async fn dash_browse() -> Result<Vec<Item>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let list = read_list()?;
        let here = dashboards::list_in(&dashboards::dir());
        Ok(items(&list, &here, |id| catalogs::is_installed(id).unwrap_or(false)))
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---- Add ----

fn add_work(ctx: &Arc<Ctx>, entry: &Entry) -> Result<String, String> {
    let app = ctx.app().cloned();
    add_to(
        ctx,
        entry,
        &dashboards::dir(),
        &base(),
        &|id| catalogs::is_installed(id).unwrap_or(false),
        &|id| catalogs::run_action(app.as_ref().ok_or("no window")?, id, Action::Install).map(|_| ()),
    )
}

/// The work of Add, with its folder, address and catalog calls passed in so a test can run it
/// against a folder and a local server of its own.
fn add_to(
    ctx: &Arc<Ctx>,
    entry: &Entry,
    root: &Path,
    base: &str,
    is_installed: &dyn Fn(&str) -> bool,
    install: &dyn Fn(&str) -> Result<(), String>,
) -> Result<String, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let staging = root.join(format!(".adding-{}", entry.id));
    let old = root.join(format!(".old-{}", entry.id));
    let _ = std::fs::remove_dir_all(&staging);
    let live = root.join(&entry.id);

    ctx.step(0);
    ctx.line(&format!("Downloading {}", entry.name));
    let c = client()?;
    let staged = stage(
        entry,
        &staging,
        |f| {
            let url = format!("{base}/{}/{}", entry.id, f.path);
            tauri::async_runtime::block_on(fetch(&c, &url, f.size.min(MAX_FILE), Some(ctx), &f.path))
        },
        |done, n| {
            ctx.counts(done as u64, n as u64, "files");
            !ctx.cancelled()
        },
    );
    let result = staged.and_then(|_| {
        ctx.step(1);
        ctx.line("Checking the files");
        check_staged(entry, &staging)?;
        swap(&staging, &live, &old)
    });
    let _ = std::fs::remove_dir_all(&staging);
    result?;

    // The dashboard is in place. Its catalogs come next, each as its own job (shown in the jobs
    // list); a failure leaves the tab showing "Needs: ..." with an Install button.
    let missing: Vec<&Need> = entry.catalogs.iter().filter(|c| c.required && !is_installed(&c.id)).collect();
    ctx.step(2);
    for (i, need) in missing.iter().enumerate() {
        if ctx.cancelled() {
            return Err("Cancelled".into());
        }
        let title = catalogs::find(&need.id).map(|c| c.title.clone()).unwrap_or_else(|| need.id.clone());
        ctx.line(&format!("Getting its catalogs: {title} ({} of {})", i + 1, missing.len()));
        install(&need.id).map_err(|why| format!("{} was added, but {title} could not be downloaded: {why} Open Settings, then Data, to try again.", entry.name))?;
    }
    Ok(format!("Added {}", entry.name))
}

/// Add (or update) one ready-made dashboard and the catalogs it needs, as a job. The id names an
/// entry of the list; everything else comes from the list, never from the window.
#[tauri::command]
pub async fn dash_add(app: tauri::AppHandle, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !dashboards::valid_id(&id) {
            return Err("not a dashboard id".into());
        }
        let entry = read_list()?.into_iter().find(|e| e.id == id).ok_or_else(|| "That dashboard is not in the list any more.".to_string())?;
        let spec = Spec {
            kind: "download",
            key: format!("dashboard:{}", entry.id),
            title: format!("Adding {}", entry.name),
            tab: "add",
            journey_id: None,
            steps: vec!["Downloading", "Checking", "Getting its catalogs"],
            retry: None,
        };
        jobs::run(&app, spec, |ctx| add_work(ctx, &entry))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-dashreg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn sha(b: &[u8]) -> String {
        hex(b)
    }

    const MANIFEST: &str = r#"{"id":"demo","name":"Demo","version":"1.0.0","entry":"index.html","catalogs":[{"id":"legislation-il","required":true}]}"#;
    const PAGE: &str = "<!doctype html><title>x</title>";

    fn registry(files: &[(&str, &str)]) -> Value {
        let list: Vec<Value> = files.iter().map(|(p, b)| json!({"path": p, "size": b.len(), "sha256": sha(b.as_bytes())})).collect();
        json!({"schema": 1, "dashboards": [{"id":"demo","name":"Demo","version":"1.0.0","author":"A","description":"d","catalogs":[{"id":"legislation-il","required":true}],"files":list}]})
    }

    fn entry(files: &[(&str, &str)]) -> Entry {
        parse(&registry(files).to_string()).unwrap().remove(0)
    }

    fn getter<'a>(files: &'a [(&'a str, &'a str)]) -> impl FnMut(&File) -> Result<Vec<u8>, String> + 'a {
        move |f| files.iter().find(|(p, _)| *p == f.path).map(|(_, b)| b.as_bytes().to_vec()).ok_or_else(|| "404".to_string())
    }

    #[test]
    fn file_names_are_checked() {
        for ok in ["index.html", "a/b.css", "govbot.js", "x_y-z.1.json"] {
            assert!(path_ok(ok), "{ok}");
        }
        for bad in ["", "../x.js", "/etc/x.js", "a/../b.js", "a\\b.js", ".hidden.js", "a/.b.js", "c:evil.js", "run.exe", "noext", "a//b.js", "sp ace.js", &format!("{}.js", "a".repeat(120))] {
            assert!(!path_ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_registry_is_read_and_bad_entries_are_left_out() {
        let mut r = registry(&[("dashboard.json", MANIFEST), ("index.html", PAGE)]);
        let good = r["dashboards"][0].clone();
        let mut bad_path = good.clone();
        bad_path["id"] = json!("evil");
        bad_path["files"][1]["path"] = json!("../x.js");
        let mut bad_hash = good.clone();
        bad_hash["id"] = json!("hashless");
        bad_hash["files"][0]["sha256"] = json!("nope");
        let mut reserved = good.clone();
        reserved["id"] = json!("explore");
        let mut long = good.clone();
        long["id"] = json!("long");
        long["name"] = json!("x".repeat(41));
        let mut huge = good.clone();
        huge["id"] = json!("huge");
        huge["files"][0]["size"] = json!(MAX_FILE + 1);
        let dupe = good.clone();
        r["dashboards"] = json!([good, bad_path, bad_hash, reserved, long, huge, dupe]);
        let list = parse(&r.to_string()).unwrap();
        assert_eq!(list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["demo"]);
        assert_eq!(list[0].catalogs, [Need { id: "legislation-il".into(), required: true }]);
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"schema":2,"dashboards":[]}"#).unwrap_err().contains("newer"));
    }

    #[test]
    fn too_many_files_or_bytes_are_left_out() {
        let mut r = registry(&[("dashboard.json", MANIFEST)]);
        let one = r["dashboards"][0]["files"][0].clone();
        r["dashboards"][0]["files"] = Value::Array((0..=MAX_FILES).map(|i| json!({"path": format!("f{i}.txt"), "size": 1, "sha256": one["sha256"]})).collect());
        assert!(parse(&r.to_string()).unwrap().is_empty());
        r["dashboards"][0]["files"] = Value::Array((0..6).map(|i| json!({"path": format!("f{i}.txt"), "size": MAX_FILE, "sha256": one["sha256"]})).chain([one.clone()]).collect());
        assert!(parse(&r.to_string()).unwrap().is_empty(), "over the total");
    }

    #[test]
    fn staging_writes_only_the_listed_files_and_holds_them_to_their_hash() {
        let d = scratch("stage");
        let files = [("dashboard.json", MANIFEST), ("index.html", PAGE), ("css/x.css", "body{}")];
        let e = entry(&files);
        let mut steps = Vec::new();
        stage(&e, &d.join("s"), getter(&files), |n, t| { steps.push((n, t)); true }).unwrap();
        assert_eq!(steps, [(1, 3), (2, 3), (3, 3)]);
        assert_eq!(fs::read_to_string(d.join("s/css/x.css")).unwrap(), "body{}");
        check_staged(&e, &d.join("s")).unwrap();

        // a changed file, a short file and a missing file all stop it
        let changed = [("dashboard.json", MANIFEST), ("index.html", "<script>evil()</script>"), ("css/x.css", "body{}")];
        let err = stage(&e, &d.join("t"), getter(&changed), |_, _| true).unwrap_err();
        assert!(err.contains("index.html") && err.contains("nothing was added"), "{err}");
        assert!(stage(&e, &d.join("u"), getter(&files[..2]), |_, _| true).is_err());
        // cancel
        assert_eq!(stage(&e, &d.join("v"), getter(&files), |_, _| false).unwrap_err(), "Cancelled");
    }

    #[test]
    fn a_staged_folder_must_match_its_entry() {
        let d = scratch("check");
        // the manifest's catalogs differ from the list's
        let other = r#"{"id":"demo","name":"Demo","version":"1.0.0","entry":"index.html","catalogs":[{"id":"fec-donors","required":true}]}"#;
        let files = [("dashboard.json", other), ("index.html", PAGE)];
        let e = entry(&files);
        let mut e2 = e.clone();
        e2.catalogs = vec![Need { id: "legislation-il".into(), required: true }];
        stage(&e, &d.join("a"), getter(&files), |_, _| true).unwrap();
        assert!(check_staged(&e2, &d.join("a")).unwrap_err().contains("catalogs do not match"));
        // a different name
        let mut e3 = e.clone();
        e3.name = "Other".into();
        assert!(check_staged(&e3, &d.join("a")).unwrap_err().contains("does not match"));
        // a manifest whose id is another folder's
        let wrong = r#"{"id":"other","name":"Demo","version":"1.0.0"}"#;
        let files = [("dashboard.json", wrong), ("index.html", PAGE)];
        let e = entry(&files);
        stage(&e, &d.join("b"), getter(&files), |_, _| true).unwrap();
        assert!(check_staged(&e, &d.join("b")).unwrap_err().contains("can't be used"));
        // no entry page
        let files = [("dashboard.json", MANIFEST)];
        let e = entry(&files);
        stage(&e, &d.join("c"), getter(&files), |_, _| true).unwrap();
        assert!(check_staged(&e, &d.join("c")).unwrap_err().contains("index.html"));
    }

    #[test]
    fn the_swap_replaces_a_copy_and_puts_it_back_on_failure() {
        let d = scratch("swap");
        fs::create_dir_all(d.join("new")).unwrap();
        fs::write(d.join("new/f.txt"), "new").unwrap();
        fs::create_dir_all(d.join("live")).unwrap();
        fs::write(d.join("live/f.txt"), "old").unwrap();
        swap(&d.join("new"), &d.join("live"), &d.join(".old")).unwrap();
        assert_eq!(fs::read_to_string(d.join("live/f.txt")).unwrap(), "new");
        assert!(!d.join(".old").exists() && !d.join("new").exists());
        // staging gone: the old copy stays
        assert!(swap(&d.join("missing"), &d.join("live"), &d.join(".old")).is_err());
        assert_eq!(fs::read_to_string(d.join("live/f.txt")).unwrap(), "new");
        // first install
        fs::create_dir_all(d.join("n2")).unwrap();
        swap(&d.join("n2"), &d.join("fresh"), &d.join(".old")).unwrap();
        assert!(d.join("fresh").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_is_not_replaced() {
        let d = scratch("link");
        fs::create_dir_all(d.join("real")).unwrap();
        fs::create_dir_all(d.join("new")).unwrap();
        std::os::unix::fs::symlink(d.join("real"), d.join("live")).unwrap();
        assert!(swap(&d.join("new"), &d.join("live"), &d.join(".old")).unwrap_err().contains("link"));
        assert!(d.join("real").is_dir() && d.join("new").is_dir());
    }

    #[test]
    fn browse_says_what_is_installed_and_what_is_missing() {
        let files = [("dashboard.json", MANIFEST), ("index.html", PAGE)];
        let list = vec![entry(&files)];
        let here = dashboards::Listing { dashboards: vec![dashboards::Dashboard { id: "demo".into(), name: "Demo".into(), version: "0.9.0".into(), description: String::new(), icon: String::new() }], problems: vec![] };
        let v = items(&list, &here, |_| false);
        assert_eq!(v[0].installed.as_deref(), Some("0.9.0"));
        assert_eq!(v[0].catalogs.len(), 1);
        assert_eq!((v[0].catalogs[0].id.as_str(), v[0].catalogs[0].required, v[0].catalogs[0].installed), ("legislation-il", true, false));
        assert!(!v[0].catalogs[0].title.is_empty());
        let none = items(&list, &dashboards::Listing::default(), |_| true);
        assert_eq!(none[0].installed, None);
        assert!(none[0].catalogs[0].installed);
    }

    #[test]
    fn the_real_registry_in_the_repo_is_usable() {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dashboards/registry.json")).unwrap();
        let list = parse(&text).unwrap();
        assert!(!list.is_empty());
        for e in &list {
            for f in &e.files {
                let bytes = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dashboards").join(&e.id).join(&f.path)).unwrap();
                assert!(matches(f, &bytes), "{}/{}", e.id, f.path);
            }
            // every catalog it names is one this build knows
            for c in &e.catalogs {
                assert!(catalogs::find(&c.id).is_some(), "{} names {}", e.id, c.id);
            }
        }
    }

    // ---- Add, end to end, against a local server and a folder of the test's own ----

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Serves `files` ("<id>/<path>" to body) over http on a free port until dropped.
    struct Server {
        base: String,
        stop: Arc<AtomicBool>,
    }
    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = std::net::TcpStream::connect(self.base.trim_start_matches("http://"));
        }
    }
    fn serve(files: Vec<(String, String)>) -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                if s2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut c) = conn else { continue };
                let mut buf = [0u8; 2048];
                let n = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
                let reply = match files.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()),
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                };
                let _ = c.write_all(reply.as_bytes());
            }
        });
        Server { base, stop }
    }

    fn headless(entry: &Entry, root: &Path, base: &str, installed: bool, install: &dyn Fn(&str) -> Result<(), String>) -> Result<String, String> {
        let spec = Spec { kind: "download", key: format!("dashboard:{}-test-{}", entry.id, root.display()), title: "t".into(), tab: "add", journey_id: None, steps: vec!["Downloading", "Checking", "Getting its catalogs"], retry: None };
        jobs::run_headless(spec, |ctx| add_to(ctx, entry, root, base, &|_| installed, install))
    }

    fn served(files: &[(&str, &str)]) -> Vec<(String, String)> {
        files.iter().map(|(p, b)| (format!("demo/{p}"), b.to_string())).collect()
    }

    #[test]
    fn add_downloads_checks_swaps_in_and_gets_the_missing_catalog() {
        let d = scratch("add");
        let files = [("dashboard.json", MANIFEST), ("index.html", PAGE), ("css/x.css", "body{}")];
        let e = entry(&files);
        let srv = serve(served(&files));
        let wanted = std::sync::Mutex::new(Vec::new());
        let r = headless(&e, &d, &srv.base, false, &|id| { wanted.lock().unwrap().push(id.to_string()); Ok(()) });
        assert_eq!(r.unwrap(), "Added Demo");
        assert_eq!(*wanted.lock().unwrap(), ["legislation-il"]);
        assert_eq!(fs::read_to_string(d.join("demo/css/x.css")).unwrap(), "body{}");
        assert!(!d.join(".adding-demo").exists() && !d.join(".old-demo").exists());
        // the tab bar accepts it
        assert_eq!(dashboards::list_in(&d).dashboards[0].id, "demo");
        // a catalog already here is not downloaded again
        wanted.lock().unwrap().clear();
        headless(&e, &d, &srv.base, true, &|id| { wanted.lock().unwrap().push(id.to_string()); Ok(()) }).unwrap();
        assert!(wanted.lock().unwrap().is_empty());
    }

    #[test]
    fn a_file_that_is_not_the_one_listed_adds_nothing_and_leaves_the_old_copy() {
        let d = scratch("tamper");
        let files = [("dashboard.json", MANIFEST), ("index.html", PAGE)];
        let e = entry(&files);
        fs::create_dir_all(d.join("demo")).unwrap();
        fs::write(d.join("demo/keep.txt"), "mine").unwrap();
        let srv = serve(served(&[("dashboard.json", MANIFEST), ("index.html", "<script>evil()</script>")]));
        let err = headless(&e, &d, &srv.base, true, &|_| Ok(())).unwrap_err();
        assert!(err.contains("index.html") && err.contains("nothing was added"), "{err}");
        assert_eq!(fs::read_to_string(d.join("demo/keep.txt")).unwrap(), "mine");
        assert!(!d.join(".adding-demo").exists());
        // a file the server doesn't have
        let srv = serve(served(&[("dashboard.json", MANIFEST)]));
        assert!(headless(&e, &d, &srv.base, true, &|_| Ok(())).unwrap_err().contains("404"));
        assert!(!d.join(".adding-demo").exists());
    }

    #[test]
    fn a_catalog_that_fails_keeps_the_dashboard_and_says_which_one() {
        let d = scratch("catfail");
        let files = [("dashboard.json", MANIFEST), ("index.html", PAGE)];
        let e = entry(&files);
        let srv = serve(served(&files));
        let err = headless(&e, &d, &srv.base, false, &|_| Err("no network.".into())).unwrap_err();
        assert!(err.contains("Demo was added") && err.contains("no network"), "{err}");
        assert!(d.join("demo/index.html").is_file(), "the dashboard stays; its tab says what it needs");
    }
}
