//! Dashboards: the folders under `<workspace>/dashboards/` (apps/desktop/DASHBOARDS.md).
//!
//! - **The listing** reads each folder's `dashboard.json` for the tab bar. A folder that is not a
//!   valid dashboard is reported in `problems`, never shown as a tab, so a broken one cannot take
//!   the others down. The folders are untrusted: links are never followed, `dashboard.json` must
//!   be a regular file of at most 64 KiB, and only its plain text fields are read; nothing in a
//!   dashboard folder is run here. This is a listing, not the check: `entry`, `bridge` and
//!   `catalogs` are left to `govbot dash check` and to the host (`dash_frame`).
//!
//! - **Build with Claude Code** makes the folder from the starter, and beside it a hidden
//!   `.build/<id>/` with GOVBOT_WAY.md, DASHBOARDS.md, mcp.json and REQUEST.md (the person's
//!   words), then opens a terminal in the dashboard running `claude` with a fixed prompt that
//!   points at REQUEST.md. The person's words never go on a
//!   command line, so no shell, PowerShell or Windows Terminal quoting can split or run them;
//!   only paths do, quoted for the script they are in (and tested). Claude Code is started so
//!   it reads no project files of its own: see [`claude_args`].
//! - **The watch** polls the dashboards folder and emits `dashboard-changed { id }` once a
//!   folder has changed and then stayed the same for one more poll, so a tab reloads once
//!   per save, not once per file.
//! - **The check** runs `govbot dash check <folder> --json`; a tab is a Draft until it passes
//!   (no errors; warnings don't keep it a Draft).
//!
//! The MCP server (actions/mcp/src/dashboards.ts) writes into the same folders, with the same
//! name rules plus a list of file types and size caps.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/dashboard_files.rs"));
}

// ---------------------------------------------------------------------------
// The listing (the tab bar)
// ---------------------------------------------------------------------------

/// `^[a-z0-9][a-z0-9-]{0,62}$`: one rule for dashboard and catalog ids.
pub(crate) use crate::catalogs::id_ok as valid_id;
use crate::dash_frame::{clean as text, clean_text, name_problem, MAX_MANIFEST, MAX_NAME, RESERVED};

/// What the tab bar needs about one dashboard.
#[derive(Serialize, Debug, PartialEq)]
pub struct Dashboard {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: String,
}

/// A folder that could not be listed, and why, in plain words.
#[derive(Serialize, Debug, PartialEq)]
pub struct Problem {
    pub folder: String,
    pub message: String,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Listing {
    pub dashboards: Vec<Dashboard>,
    pub problems: Vec<Problem>,
}



/// `dashboard.json` as text: a regular file (not a link, pipe or device) of at most 64 KiB.
fn read_manifest(dir: &Path) -> Result<String, String> {
    let file = dir.join("dashboard.json");
    let meta = std::fs::symlink_metadata(&file).map_err(|_| "no readable dashboard.json".to_string())?;
    if !meta.is_file() {
        return Err("dashboard.json must be a plain file".into());
    }
    if meta.len() > MAX_MANIFEST {
        return Err("dashboard.json is too large".into());
    }
    let mut raw = String::new();
    std::fs::File::open(&file)
        .and_then(|f| f.take(MAX_MANIFEST + 1).read_to_string(&mut raw))
        .map_err(|_| "dashboard.json is not readable text".to_string())?;
    if raw.len() as u64 > MAX_MANIFEST {
        return Err("dashboard.json is too large".into());
    }
    Ok(raw)
}

pub(crate) fn read_one(dir: &Path, folder: &str) -> Result<Dashboard, String> {
    let raw = read_manifest(dir)?;
    let v: Value = serde_json::from_str(&raw).map_err(|e| format!("dashboard.json is not valid JSON: {e}"))?;
    // Not trimmed or cleaned: the id must be exactly the folder name.
    let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    if !valid_id(&id) {
        return Err("id must be lowercase letters, digits and dashes".into());
    }
    if id != folder {
        return Err(format!("id \"{id}\" does not match the folder name"));
    }
    if RESERVED.contains(&id.as_str()) {
        return Err(format!("\"{id}\" is a reserved name"));
    }
    let name = text(&v, "name");
    if let Some(why) = name_problem(&name) {
        return Err(why);
    }
    Ok(Dashboard { id, name, version: text(&v, "version"), description: text(&v, "description"), icon: text(&v, "icon") })
}

/// Lists `root/*/dashboard.json`, sorted by id. A missing `root` is an empty list.
pub fn list_in(root: &Path) -> Listing {
    let mut out = Listing::default();
    // A linked root is never followed (its folder shows as a problem from the command below).
    if std::fs::symlink_metadata(root).is_ok_and(|m| !m.is_dir()) {
        return out;
    }
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    let all: Vec<_> = entries.flatten().collect();
    let links: Vec<_> = all.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink())).collect();
    let mut dirs: Vec<_> = all.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).collect();
    dirs.sort_by_key(|e| e.file_name());
    // Linked folders are not followed; say so rather than hide them.
    for e in &links {
        let folder = e.file_name().to_string_lossy().to_string();
        if !folder.starts_with('.') {
            out.problems.push(Problem { folder, message: "a linked folder is not used; copy the dashboard in instead".into() });
        }
    }
    for e in dirs {
        let folder = e.file_name().to_string_lossy().to_string();
        if folder.starts_with('.') {
            continue;
        }
        match read_one(&e.path(), &folder) {
            Ok(d) => out.dashboards.push(d),
            Err(message) => out.problems.push(Problem { folder, message }),
        }
    }
    out
}

pub fn dir() -> PathBuf {
    dashboards_dir(&crate::workspace())
}

/// The dashboards folder, only if it and every folder between it and the workspace are real
/// folders. A workspace cloned from someone else's repo can ship `dashboards -> ..`; following it
/// would make Remove delete the Govbot folder itself. The workspace itself may be a link (the
/// person chose that folder); nothing inside it may be.
pub fn plain_root(root: &Path, workspace: &Path) -> Result<(), String> {
    let mut at = Some(root);
    while let Some(p) = at {
        if p == workspace || (!p.starts_with(workspace) && p != root) {
            break;
        }
        match std::fs::symlink_metadata(p) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err("the dashboards folder is a link or not a folder, so it is not used".into()),
            Err(_) => return Err("there is no dashboards folder".into()),
        }
        at = p.parent();
    }
    Ok(())
}

fn safe_dir() -> Result<PathBuf, String> {
    let (ws, root) = (crate::workspace(), dir());
    plain_root(&root, &ws)?;
    Ok(root)
}

/// Async and on a blocking thread: the folders are untrusted and a slow disk must not freeze the window.
#[tauri::command]
pub async fn dashboards_list() -> Listing {
    tauri::async_runtime::spawn_blocking(|| match safe_dir() {
        Ok(root) => list_in(&root),
        Err(why) if dir().exists() || std::fs::symlink_metadata(dir()).is_ok() => {
            Listing { dashboards: vec![], problems: vec![Problem { folder: "dashboards".into(), message: why }] }
        }
        Err(_) => Listing::default(), // no dashboards folder yet: nothing installed
    })
    .await
    .unwrap_or_default()
}

/// The folder of one dashboard, for "Open folder". The id is checked, so it cannot name a path.
#[tauri::command]
pub fn dashboard_folder(id: String) -> Result<String, String> {
    if !valid_id(&id) {
        return Err("not a dashboard id".into());
    }
    let p = safe_dir()?.join(&id);
    if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
        return Err("that dashboard is not installed".into());
    }
    Ok(p.to_string_lossy().to_string())
}

/// Deletes one installed dashboard's folder. The id is checked, the folder must be a real folder
/// (not a link) directly under `root`, and links inside it are removed, never followed.
pub fn remove_in(root: &Path, workspace: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("not a dashboard id".into());
    }
    plain_root(root, workspace)?;
    let p = root.join(id);
    let meta = std::fs::symlink_metadata(&p).map_err(|_| "that dashboard is not installed".to_string())?;
    if !meta.is_dir() {
        return Err("that dashboard is not a plain folder, so it was left alone".into());
    }
    std::fs::remove_dir_all(&p).map_err(|e| format!("could not delete the folder: {e}"))
}

#[tauri::command]
pub async fn dashboard_remove(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || remove_in(&dir(), &crate::workspace(), &id)).await.map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// Building with Claude
// ---------------------------------------------------------------------------

/// What the session reads but the dashboard isn't made of lives in `<dashboards>/.build/<id>/`
/// ([`build_dir`]): REQUEST.md, GOVBOT_WAY.md, DASHBOARDS.md and mcp.json. Hidden, so no tab
/// lists it, the watch skips it and the MCP server can't write there; outside the dashboard
/// folder, so `govbot dash check` never reads the guides' words as the dashboard's code.
pub const BUILD_DIR: &str = ".build";

/// What `claude` is asked: fixed text plus the id (`[a-z0-9-]`), so nothing a shell or cmd
/// would act on (tested). The paths are relative to the dashboard folder Claude starts in.
pub fn claude_prompt(id: &str) -> String {
    format!("Build the Govbot dashboard described in ../{BUILD_DIR}/{id}/REQUEST.md, in this folder. Follow ../{BUILD_DIR}/{id}/GOVBOT_WAY.md.")
}

/// How Claude Code is started in a dashboard folder. Other agents write into these folders
/// (Claude Desktop through the MCP server, after reading outside text), and a workspace can be
/// cloned from someone else's repo, so project files must not steer a session that has a shell.
/// - `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1` (set in the script): no CLAUDE.md or CLAUDE.local.md
///   from the folder or above it, on Claude Code versions that know it. The person's own
///   ~/.claude/CLAUDE.md is skipped too.
/// - `--setting-sources user`: no project or local settings (hooks, permissions, env).
/// - `--strict-mcp-config --mcp-config`: only the govbot server from `.build/<id>/mcp.json`; no
///   `.mcp.json` servers, nor the person's own for this session.
/// - `--add-dir`: Claude Code may read `.build/<id>/` without asking.
/// - `--disable-slash-commands`: no project skills or commands.
/// - `--permission-mode default`: asks before edits and commands, unless the person's own
///   allow rules (in their user settings) already allow them.
///
/// Version-independent, and failing closed: before launch, [`project_files`] refuses a
/// workspace with CLAUDE.md, AGENTS.md, `.claude/` or `.mcp.json` on the way up or in `.build/` (AGENTS.md is
/// read by a built-in plugin that the flags above don't turn off).
pub fn claude_args(id: &str) -> Vec<String> {
    let build = format!("../{BUILD_DIR}/{id}");
    [
        "--setting-sources",
        "user",
        "--strict-mcp-config",
        "--mcp-config",
        &format!("{build}/mcp.json"),
        "--add-dir",
        &build,
        "--disable-slash-commands",
        "--permission-mode",
        "default",
    ]
    .map(String::from)
    .to_vec()
}

/// Files an agent reads as instructions (lowercase). No starter or dashboard file may have
/// one of these names; `scaffold` writes its own GOVBOT_WAY.md, DASHBOARDS.md and REQUEST.md
/// into `.build/<id>/`, never into the dashboard.
const INSTRUCTION_NAMES: [&str; 7] =
    ["claude.md", "claude.local.md", "agents.md", "gemini.md", "request.md", "govbot_way.md", "dashboards.md"];

/// Files that build tools run code from (lowercase): a later `npm install` in the folder would
/// run a planted `package.json` script. A static dashboard needs none of them.
fn tool_file(lower: &str) -> bool {
    let config = |sep: &str| {
        ["config", "conf"].iter().any(|word| ["js", "mjs", "json"].iter().any(|ext| lower.ends_with(&format!("{sep}{word}.{ext}"))))
    };
    matches!(lower, "package.json" | "node_modules" | "deno.json" | "composer.json" | "nodemon.json" | "requirements.txt")
        || ["gulpfile.", "gruntfile.", "jakefile."].iter().any(|start| lower.starts_with(start))
        || config(".")
        || config("-")
}

/// Names in a folder that Claude Code would take as project instructions or configuration,
/// spelled as Claude Code opens them.
const PROJECT_FILES: [&str; 5] = ["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude", ".mcp.json"];

/// Project files Claude Code could pick up from a session in `dashboards/<id>/`: in
/// `dashboards/.build/` (the parent of its `--add-dir`), and in `dashboards/` and every folder
/// above it, up to but not including `home` (the person's own ~/.claude and the like are
/// theirs), or up to the root when the workspace isn't under `home`. Any of them refuses the
/// launch: a workspace cloned from someone else's repo could carry them, and not every Claude
/// Code version can be told to ignore them.
///
/// Fails closed: a folder Govbot can't list is an error, since Claude Code may still open a
/// file in it. Folders are compared by their real paths, and walked both as given and as
/// real, since a linked workspace has two sets of parents (Claude Code walks the real ones on
/// a Mac and Linux; on Windows a junction's path can stay in its working folder).
pub fn project_files(dashboards: &Path, home: &Path) -> Result<Vec<PathBuf>, String> {
    let home = real(home);
    let mut found = Vec::new();
    look_in(&dashboards.join(BUILD_DIR), &mut found)?;
    let mut seen = std::collections::HashSet::new();
    for start in [dashboards.to_path_buf(), real(dashboards)] {
        for dir in start.ancestors() {
            let here = real(dir);
            if here == home {
                break;
            }
            if seen.insert(here) {
                look_in(dir, &mut found)?;
            }
        }
    }
    found.sort();
    Ok(found)
}

/// A path's real form (links resolved, no `\\?\`), or the path as given when it doesn't exist.
fn real(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Adds the project files in `dir` to `found`. A missing `dir` has none.
fn look_in(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut here = std::collections::BTreeMap::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let lower = entry.file_name().to_string_lossy().to_lowercase();
                if PROJECT_FILES.iter().any(|name| name.to_lowercase() == lower) {
                    here.insert(lower, entry.path());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Govbot can't look inside {} to check it ({e})", dir.display())),
    }
    // And the filesystem's own matching, which is what Claude Code gets when it opens the
    // name: case-insensitive filesystems differ on letters beyond ASCII.
    for name in PROJECT_FILES {
        if std::fs::symlink_metadata(dir.join(name)).is_ok() {
            here.entry(name.to_lowercase()).or_insert_with(|| dir.join(name));
        }
    }
    found.extend(here.into_values());
    Ok(())
}

/// Why `id` can't name a dashboard, or None when it can (`^[a-z0-9][a-z0-9-]{0,62}$`).
pub fn id_problem(id: &str) -> Option<String> {
    if !valid_id(id) {
        return Some(format!(
            "\"{id}\" can't be a dashboard id: use lowercase letters, digits and dashes, starting with a letter or digit."
        ));
    }
    RESERVED.contains(&id).then(|| format!("\"{id}\" is a built-in tab; pick another name."))
}

/// Why a starter file's path (forward slashes, inside a dashboard) can't be written, or None.
/// The MCP server's `pathProblem` name rules: plain ASCII names (`A-Z a-z 0-9 . - _`), no
/// hidden names, nothing Windows reserves, no instruction files.
pub fn path_problem(path: &str) -> Option<String> {
    if path.is_empty() || path.len() > 120 {
        return Some(format!("\"{path}\" is empty or too long."));
    }
    for part in path.split('/') {
        let bad = part.is_empty()
            || part.starts_with('.')
            || part.len() > 64
            || part.ends_with('.')
            || !part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
        let lower = part.to_ascii_lowercase();
        let stem = lower.split('.').next().unwrap_or("");
        let reserved = matches!(stem, "con" | "prn" | "aux" | "nul")
            || ((stem.starts_with("com") || stem.starts_with("lpt"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit());
        if bad || reserved || INSTRUCTION_NAMES.contains(&lower.as_str()) || tool_file(&lower) {
            return Some(format!("\"{part}\" in \"{path}\" isn't a name a dashboard file can have."));
        }
    }
    None
}

pub fn dashboards_dir(workspace: &Path) -> PathBuf {
    workspace.join("dashboards")
}

/// A new file in a folder this module just made: never replaces anything.
fn create_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("couldn't create {}: {e}", path.display()))?;
    f.write_all(bytes).map_err(|e| format!("couldn't write {}: {e}", path.display()))
}

/// `<workspace>/dashboards/.build/<id>/`: see [`BUILD_DIR`].
pub fn build_dir(workspace: &Path, id: &str) -> PathBuf {
    dashboards_dir(workspace).join(BUILD_DIR).join(id)
}

/// A real folder (made if missing): never a link or a file.
fn real_folder(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            Err(format!("{} is a link or a file, so Govbot won't make dashboards there.", dir.display()))
        }
        Ok(_) => Ok(()),
        Err(_) => std::fs::create_dir_all(dir).map_err(|e| format!("couldn't make {}: {e}", dir.display())),
    }
}

/// What the Build with Claude Code session needs besides the dashboard: the person's words,
/// the guides and govbot's MCP server.
pub struct Session<'a> {
    pub request: &'a str,
    /// The govbot CLI REQUEST.md tells Claude to check with: ~/.govbot/bin's, which outlives
    /// this run of the app (an AppImage's own copy doesn't) and is the one the MCP server uses.
    pub govbot: &'a Path,
    /// `mcpServers.govbot` for `--mcp-config`.
    pub mcp_server: Value,
}

/// Makes `<workspace>/dashboards/<id>/` from the starter, and `.build/<id>/` beside it with
/// REQUEST.md, the guide, the contract and mcp.json. Refuses an id that is taken (or a
/// `dashboards` that is a link), and changes nothing that already exists, except a leftover
/// `.build/<id>/` from an earlier dashboard of that id, which is replaced.
pub fn scaffold(workspace: &Path, id: &str, name: &str, session: &Session) -> Result<PathBuf, String> {
    if let Some(why) = id_problem(id) {
        return Err(why);
    }
    let name = &clean_text(name);
    if name_problem(name).is_some() {
        return Err(format!("Give the dashboard a short name of your own (at most {MAX_NAME} characters, and not For You, Explore or Settings)."));
    }
    let parent = dashboards_dir(workspace);
    real_folder(&parent)?;
    let builds = parent.join(BUILD_DIR);
    real_folder(&builds)?;
    // The person's words stay on this computer even if the workspace is published. A
    // .gitignore that isn't exactly Govbot's (one from a cloned repo, say) is replaced.
    const IGNORE: &[u8] = b"# Written by Govbot Desktop: what Claude Code was asked to build. Not published.\n*\n";
    let ignore = builds.join(".gitignore");
    let ours = std::fs::symlink_metadata(&ignore).is_ok_and(|m| m.is_file()) && std::fs::read(&ignore).is_ok_and(|b| b == IGNORE);
    if !ours {
        if std::fs::symlink_metadata(&ignore).is_ok() {
            std::fs::remove_file(&ignore).map_err(|e| format!("couldn't replace {}: {e}", ignore.display()))?;
        }
        create_new(&ignore, IGNORE)?;
    }
    let dir = parent.join(id);
    // create_dir (not _all) fails when anything, a link included, already has the name.
    std::fs::create_dir(&dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("There is already a dashboard called \"{id}\". Pick another name."),
        _ => format!("couldn't make {}: {e}", dir.display()),
    })?;
    // Only this call made the folder, so a failure removes it: no half-made dashboard.
    let build = build_dir(workspace, id);
    let made = fill(&dir, id, name).and_then(|()| fill_build(&build, session));
    if let Err(why) = made {
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&build);
        return Err(why);
    }
    Ok(dir)
}

/// `.build/<id>/`, fresh: REQUEST.md, GOVBOT_WAY.md, DASHBOARDS.md and mcp.json.
fn fill_build(build: &Path, session: &Session) -> Result<(), String> {
    match std::fs::symlink_metadata(build) {
        Ok(m) if m.file_type().is_symlink() => return Err(format!("{} is a link, so Govbot won't use it.", build.display())),
        Ok(_) => std::fs::remove_dir_all(build).map_err(|e| format!("couldn't clear {}: {e}", build.display()))?,
        Err(_) => {}
    }
    std::fs::create_dir(build).map_err(|e| format!("couldn't make {}: {e}", build.display()))?;
    let mcp = json!({ "mcpServers": { "govbot": session.mcp_server } });
    let mcp = serde_json::to_string_pretty(&mcp).map_err(|e| e.to_string())? + "\n";
    for (name, bytes) in [
        ("REQUEST.md", request_md(session.request, session.govbot).into_bytes()),
        ("GOVBOT_WAY.md", embedded::GOVBOT_WAY.as_bytes().to_vec()),
        ("DASHBOARDS.md", embedded::CONTRACT.as_bytes().to_vec()),
        ("mcp.json", mcp.into_bytes()),
    ] {
        create_new(&build.join(name), &bytes)?;
    }
    Ok(())
}

/// Writes the starter and dashboard.json into the new, empty `dir`.
fn fill(dir: &Path, id: &str, name: &str) -> Result<(), String> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut manifest = json!({});
    for (rel, bytes) in embedded::STARTER {
        if let Some(why) = path_problem(rel) {
            return Err(format!("the starter has a file Govbot won't write: {why}"));
        }
        if *rel == "dashboard.json" {
            manifest = serde_json::from_slice(bytes).unwrap_or(json!({}));
        } else {
            files.push((rel.to_string(), bytes.to_vec()));
        }
    }
    if !files.iter().any(|(r, _)| r.ends_with(".html")) {
        return Err("this build of Govbot has no dashboard starter".into());
    }

    // The starter's manifest, made this dashboard's: its description and catalogs stay (they say
    // what the starter's page shows and reads, so the new dashboard passes the check as it is;
    // REQUEST.md asks Claude to change them), its author and listens go.
    let obj = manifest.as_object_mut().ok_or("the starter's dashboard.json isn't an object")?;
    obj.remove("listens");
    obj.remove("author");
    obj.insert("id".into(), json!(id));
    obj.insert("name".into(), json!(name));
    obj.insert("version".into(), json!("0.1.0"));
    obj.entry("entry").or_insert(json!("index.html"));
    obj.insert("bridge".into(), json!(1));
    let manifest = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n";
    files.push(("dashboard.json".into(), manifest.into_bytes()));

    for (rel, bytes) in &files {
        let path = rel.split('/').fold(dir.to_path_buf(), |p, part| p.join(part));
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("couldn't make {}: {e}", folder.display()))?;
        }
        create_new(&path, bytes)?;
    }
    Ok(())
}

/// The person's words, and how to check the result. Claude reads this file; nothing runs it.
fn request_md(request: &str, govbot: &Path) -> String {
    format!(
        "# Build this dashboard\n\n{}\n\n## How\n\n- The dashboard is the folder Claude Code started in. This folder only holds what you were asked and how.\n- Follow GOVBOT_WAY.md here. The exact format is DASHBOARDS.md.\n- In the dashboard's dashboard.json, set `description` to what it shows, and fill in `catalogs` (and `listens`, if needed). The govbot MCP tool `list_catalogs` lists them.\n- Check it with `\"{}\" dash check . --json` from the dashboard folder and fix every error it reports. Govbot Desktop shows the tab as a Draft until it passes.\n",
        request.trim(),
        govbot.display()
    )
}

// ---------------------------------------------------------------------------
// Opening a terminal with claude in the folder
// ---------------------------------------------------------------------------

/// POSIX shell single quotes: `'` becomes `'\''`.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// PowerShell single quotes: `'` (and its typographic twins, which PowerShell also reads as
/// quotes) doubled.
pub fn ps_quote(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// The script the terminal runs: go to the folder, start claude with the prompt, then leave
/// the window open until Enter, so a message is readable. No shell is left at a prompt: a
/// `claude` typed there would start without the flags. A PowerShell script starts with a
/// byte-order mark, or Windows PowerShell 5.1 reads a path like `C:\Users\José` in the wrong
/// code page.
pub fn launch_script(windows: bool, folder: &Path, claude: &Path, id: &str) -> Vec<u8> {
    let prompt = claude_prompt(id);
    if windows {
        let args: Vec<String> = claude_args(id).iter().map(|a| ps_quote(a)).collect();
        let text = format!(
            "Remove-Item -LiteralPath $PSCommandPath -ErrorAction SilentlyContinue\r\nSet-Location -LiteralPath {} -ErrorAction Stop\r\n$env:CLAUDE_CODE_DISABLE_CLAUDE_MDS = '1'\r\n& {} {} {}\r\nRead-Host '{DONE}' | Out-Null\r\n",
            ps_quote(&folder.display().to_string()),
            ps_quote(&claude.display().to_string()),
            args.join(" "),
            ps_quote(&prompt)
        );
        let mut bytes = "\u{FEFF}".as_bytes().to_vec();
        bytes.extend(text.into_bytes());
        bytes
    } else {
        let args: Vec<String> = claude_args(id).iter().map(|a| sh_quote(a)).collect();
        format!(
            "#!/bin/sh\nrm -f -- \"$0\"\ncd {} || exit 1\nCLAUDE_CODE_DISABLE_CLAUDE_MDS=1 {} {} {}\nprintf '\\n%s ' '{DONE}'\nread _ || :\n",
            sh_quote(&folder.display().to_string()),
            sh_quote(&claude.display().to_string()),
            args.join(" "),
            sh_quote(&prompt)
        )
        .into_bytes()
    }
}

/// Shown when claude exits (no quotes, so it sits in either script's single quotes).
const DONE: &str = "Claude Code has finished. Press Enter to close this window.";

/// Writes the launch script to `~/.govbot/run/` and opens a terminal on it. The script deletes
/// itself as it starts, so running an old one again can't skip the checks above.
fn open_terminal(folder: &Path, id: &str, claude: &Path) -> Result<(), String> {
    let run = crate::home().join(".govbot").join("run");
    std::fs::create_dir_all(&run).map_err(|e| format!("couldn't make {}: {e}", run.display()))?;
    let ext = if cfg!(windows) { "ps1" } else if cfg!(target_os = "macos") { "command" } else { "sh" };
    let script = run.join(format!("claude-{id}.{ext}"));
    std::fs::write(&script, launch_script(cfg!(windows), folder, claude, id))
        .map_err(|e| format!("couldn't write {}: {e}", script.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    spawn_terminal(&script)
}

#[cfg(target_os = "macos")]
fn spawn_terminal(script: &Path) -> Result<(), String> {
    // `open` runs a .command file in Terminal without asking to control Terminal.
    crate::command("open").arg("-a").arg("Terminal").arg(script).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_terminal(script: &Path) -> Result<(), String> {
    // Linux terminals to try, in order, with the flag that runs one program.
    const TERMINALS: [(&str, &str); 5] =
        [("x-terminal-emulator", "-e"), ("gnome-terminal", "--"), ("konsole", "-e"), ("xfce4-terminal", "-x"), ("xterm", "-e")];
    for (program, flag) in TERMINALS {
        if let Ok(child) = crate::command(program).arg(flag).arg(script).spawn() {
            drop(child);
            return Ok(());
        }
    }
    Err("No terminal program was found (tried x-terminal-emulator, gnome-terminal, konsole, xfce4-terminal and xterm).".into())
}

#[cfg(windows)]
fn spawn_terminal(script: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    // A console of its own: Windows Terminal where it is the default terminal (Windows 11),
    // otherwise the classic console. Not crate::command, which hides the window.
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    std::process::Command::new("powershell.exe")
        .args(["-NoLogo", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .env("PATH", crate::login_path())
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// "Build with Claude Code": make the folder, then open claude in it. Claude Code and the
/// folders above are checked first, and a folder whose terminal didn't open is removed, so a
/// failed try leaves no half-made dashboard behind (`scaffold` only ever makes a new folder).
#[tauri::command]
pub async fn dashboard_build_with_claude_code(id: String, name: String, request: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let claude = crate::find_claude().ok_or(
            "Claude Code isn't installed on this computer. Install it from claude.com/claude-code, then try again.",
        )?;
        let workspace = crate::workspace();
        let found = project_files(&dashboards_dir(&workspace), &crate::home())
            .map_err(|why| format!("Govbot won't start Claude Code here: {why}."))?;
        if !found.is_empty() {
            let list: Vec<String> = found.iter().map(|p| p.display().to_string()).collect();
            return Err(format!(
                "Govbot won't start Claude Code here, because these would give it instructions of their own: {}. Move or delete them and try again, or use Copy prompt for Claude Desktop.",
                list.join(", ")
            ));
        }
        let session = Session { request: &request, govbot: &crate::installed_cli(), mcp_server: crate::mcp_server_entry() };
        let dir = scaffold(&workspace, &id, &name, &session)?;
        if let Err(why) = open_terminal(&dir, &id, &claude) {
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(build_dir(&workspace, &id));
            return Err(why);
        }
        Ok(dir.display().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// The check (Draft until it passes)
// ---------------------------------------------------------------------------

/// The check's answer as the window gets it. A tab is a Draft unless `ran && ok`.
#[derive(Serialize, Debug, PartialEq)]
pub struct Check {
    /// False when this govbot has no `dash check` or its answer couldn't be read.
    pub ran: bool,
    /// No errors (warnings allowed).
    pub ok: bool,
    pub errors: u64,
    pub warnings: u64,
    /// `{ level, rule, file, line, message }`, as `govbot dash check --json` prints them.
    pub findings: Vec<Value>,
    pub message: String,
}

/// Reads `govbot dash check --json`'s answer: `{ ok, errors, warnings, findings }`
/// (DASHBOARDS.md, "The source checker").
pub fn read_check(stdout: &str, stderr: &str) -> Check {
    match serde_json::from_str::<Value>(stdout) {
        Ok(v) if v["ok"].is_boolean() && v["findings"].is_array() => Check {
            ran: true,
            ok: v["ok"].as_bool().unwrap_or(false),
            errors: v["errors"].as_u64().unwrap_or(0),
            warnings: v["warnings"].as_u64().unwrap_or(0),
            findings: v["findings"].as_array().cloned().unwrap_or_default(),
            message: String::new(),
        },
        _ => Check {
            ran: false,
            ok: false,
            errors: 0,
            warnings: 0,
            findings: vec![],
            message: if ["unrecognized subcommand", "unexpected argument", "invalid value 'dash'"]
                .iter()
                .any(|s| stderr.contains(s))
            {
                "This govbot can't check dashboards yet.".into()
            } else {
                stderr.lines().last().unwrap_or("The dashboard check didn't answer.").to_string()
            },
        },
    }
}

/// Runs `c` for at most `limit`, reading its output while it runs, so a long answer can't fill
/// the pipe and stall it until the limit. Keeps the first 8 MiB of each pipe (the rest is read
/// and dropped). None when it took too long.
fn output_within(mut c: std::process::Command, limit: std::time::Duration) -> std::io::Result<Option<std::process::Output>> {
    use std::process::Stdio;
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.by_ref().take(8 << 20).read_to_end(&mut bytes);
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let stderr = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    Ok(Some(std::process::Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    }))
}

#[tauri::command]
pub async fn dashboard_check(id: String) -> Result<Check, String> {
    if let Some(why) = id_problem(&id) {
        return Err(why);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let dir = dashboards_dir(&crate::workspace()).join(&id);
        let mut c = crate::command(crate::app_cli());
        c.arg("dash").arg("check").arg(&dir).arg("--json");
        let out = output_within(c, std::time::Duration::from_secs(60))
            .map_err(|e| e.to_string())?
            .ok_or("The dashboard check took longer than a minute.")?;
        Ok(read_check(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr)))
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// The folder watch
// ---------------------------------------------------------------------------

/// What a dashboard folder looks like now: each file's path, size and change time. Links are
/// not followed and hidden names (the MCP server's temporary files) are skipped.
pub fn fingerprint(dir: &Path) -> Vec<(String, u64, u128)> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, u64, u128)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || out.len() > 5000 {
                continue;
            }
            let Ok(m) = e.path().symlink_metadata() else { continue };
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if m.is_dir() {
                walk(&e.path(), &path, out);
            } else if m.is_file() {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                out.push((path, m.len(), t));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out);
    out.sort();
    out
}

/// One poll: the ids to announce. A folder is announced when it differs from what was last
/// announced (or is new) and is the same as on the previous poll (settled), so a burst of
/// writes gives one reload. Removed folders are announced too.
pub fn changed(
    now: &HashMap<String, Vec<(String, u64, u128)>>,
    previous: &HashMap<String, Vec<(String, u64, u128)>>,
    announced: &mut HashMap<String, Vec<(String, u64, u128)>>,
) -> Vec<String> {
    let mut ids = Vec::new();
    for (id, print) in now {
        if previous.get(id) == Some(print) && announced.get(id) != Some(print) {
            announced.insert(id.clone(), print.clone());
            ids.push(id.clone());
        }
    }
    let gone: Vec<String> = announced.keys().filter(|id| !now.contains_key(*id)).cloned().collect();
    for id in gone {
        announced.remove(&id);
        ids.push(id);
    }
    ids.sort();
    ids
}

fn scan(workspace: &Path) -> HashMap<String, Vec<(String, u64, u128)>> {
    let mut out = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dashboards_dir(workspace)) else { return out };
    for e in entries.flatten() {
        let id = e.file_name().to_string_lossy().to_string();
        if id_problem(&id).is_none() && e.path().symlink_metadata().is_ok_and(|m| m.is_dir()) {
            out.insert(id, fingerprint(&e.path()));
        }
    }
    out
}

/// Polls the current folder's dashboards twice a second and emits `dashboard-changed`
/// `{ id }` for each folder that changed (DASHBOARDS.md: a tab reloads on it). The first
/// look announces nothing; switching folders starts over. Runs for the window and the headless
/// web view alike (the event reaches both through `Host::emit`).
pub fn watch(app: crate::host::Host) {
    std::thread::spawn(move || {
        let mut folder = crate::workspace();
        let mut previous = scan(&folder);
        let mut announced = previous.clone();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let now_folder = crate::workspace();
            let now = scan(&now_folder);
            if now_folder != folder {
                folder = now_folder;
                announced = now.clone();
            } else {
                for id in changed(&now, &previous, &mut announced) {
                    let _ = app.emit("dashboard-changed", json!({ "id": id }));
                }
            }
            previous = now;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-dash-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(root: &Path, folder: &str, json: &str) {
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("dashboard.json"), json).unwrap();
    }

    #[test]
    fn lists_valid_manifests_and_reports_the_rest() {
        let r = scratch("list");
        put(&r, "housing-votes", r#"{"id":"housing-votes","name":"Housing votes","version":"0.1.0","description":"d","icon":"home"}"#);
        put(&r, "a-first", r#"{"id":"a-first","name":"First"}"#);
        put(&r, "wrong", r#"{"id":"other","name":"X"}"#);
        put(&r, "explore", r#"{"id":"explore","name":"X"}"#);
        put(&r, "Bad_Id", r#"{"id":"Bad_Id","name":"X"}"#);
        put(&r, "noname", r#"{"id":"noname"}"#);
        put(&r, "padded", r#"{"id":" padded ","name":"X"}"#);
        put(&r, "longname", &format!(r#"{{"id":"longname","name":"{}"}}"#, "x".repeat(41)));
        put(&r, "fake", r#"{"id":"fake","name":"Settings"}"#);
        put(&r, "huge", &format!(r#"{{"id":"huge","name":"X","description":"{}"}}"#, "x".repeat(70_000)));
        put(&r, "broken", "{not json");
        fs::create_dir_all(r.join("empty")).unwrap();
        fs::create_dir_all(r.join(".hidden")).unwrap();
        fs::write(r.join("a-file.txt"), "x").unwrap();

        let l = list_in(&r);
        let ids: Vec<_> = l.dashboards.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["a-first", "housing-votes"], "sorted, valid only");
        assert_eq!(l.dashboards[1].name, "Housing votes");
        assert_eq!(l.dashboards[1].icon, "home");
        let bad: Vec<_> = l.problems.iter().map(|p| p.folder.as_str()).collect();
        assert_eq!(bad, ["Bad_Id", "broken", "empty", "explore", "fake", "huge", "longname", "noname", "padded", "wrong"]);
        assert!(l.problems.iter().find(|p| p.folder == "wrong").unwrap().message.contains("folder name"));
        let _ = fs::remove_dir_all(&r);
    }

    #[cfg(unix)]
    #[test]
    fn links_and_non_files_are_not_followed() {
        use std::os::unix::fs::symlink;
        let r = scratch("links");
        let real = scratch("links-real");
        put(&real, "x", r#"{"id":"x","name":"X"}"#);
        symlink(real.join("x"), r.join("x")).unwrap(); // a linked folder
        fs::create_dir_all(r.join("pipe")).unwrap();
        symlink("/dev/zero", r.join("pipe").join("dashboard.json")).unwrap(); // a link as the manifest
        fs::create_dir_all(r.join("dir")).unwrap();
        fs::create_dir_all(r.join("dir").join("dashboard.json")).unwrap(); // a folder as the manifest
        let l = list_in(&r);
        assert!(l.dashboards.is_empty());
        let bad: Vec<_> = l.problems.iter().map(|p| p.folder.as_str()).collect();
        assert_eq!(bad, ["x", "dir", "pipe"]);
        let _ = fs::remove_dir_all(&r);
        let _ = fs::remove_dir_all(&real);
    }

    #[test]
    fn remove_deletes_the_folder_only() {
        let r = scratch("remove");
        put(&r, "a", r#"{"id":"a","name":"A"}"#);
        put(&r, "b", r#"{"id":"b","name":"B"}"#);
        assert!(remove_in(&r, &r, "../x").is_err());
        assert!(remove_in(&r, &r, "gone").is_err());
        remove_in(&r, &r, "a").unwrap();
        assert!(!r.join("a").exists() && r.join("b").exists());
        #[cfg(unix)]
        {
            let keep = scratch("remove-keep");
            fs::write(keep.join("f"), "x").unwrap();
            std::os::unix::fs::symlink(&keep, r.join("link")).unwrap();
            assert!(remove_in(&r, &r, "link").is_err(), "a linked folder is refused");
            assert!(keep.join("f").exists());
            let _ = fs::remove_dir_all(&keep);
        }
        let _ = fs::remove_dir_all(&r);
    }

    #[cfg(unix)]
    #[test]
    fn remove_never_follows_a_linked_dashboards_root_or_parent() {
        use std::os::unix::fs::symlink;
        let ws = scratch("rm-ws");
        fs::write(ws.join("precious.txt"), "keep").unwrap();
        put(&ws, "x", r#"{"id":"x","name":"X"}"#); // a manifest-bearing folder in the workspace itself
        // dashboards -> the workspace
        symlink(&ws, ws.join("dashboards")).unwrap();
        let root = ws.join("dashboards");
        assert!(remove_in(&root, &ws, "x").is_err());
        assert!(ws.join("x").exists() && ws.join("precious.txt").exists());
        assert!(list_in(&root).dashboards.is_empty(), "a linked root lists nothing");
        // a real dashboards folder under a linked parent folder
        let other = scratch("rm-other");
        fs::create_dir_all(other.join("dashboards")).unwrap();
        put(&other.join("dashboards"), "y", r#"{"id":"y","name":"Y"}"#);
        symlink(&other, ws.join("sub")).unwrap();
        let deep = ws.join("sub").join("dashboards");
        assert!(plain_root(&deep, &ws).is_err());
        assert!(remove_in(&deep, &ws, "y").is_err());
        assert!(other.join("dashboards").join("y").exists());
        // a real root passes, and a linked workspace itself is fine
        let real = scratch("rm-real");
        fs::create_dir_all(real.join("dashboards")).unwrap();
        put(&real.join("dashboards"), "z", r#"{"id":"z","name":"Z"}"#);
        let linked_ws = scratch("rm-lws");
        let lw = linked_ws.join("w");
        symlink(&real, &lw).unwrap();
        remove_in(&lw.join("dashboards"), &lw, "z").unwrap();
        assert!(!real.join("dashboards").join("z").exists());
        for d in [&ws, &other, &real, &linked_ws] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_missing_folder_is_an_empty_list() {
        assert_eq!(list_in(Path::new("/nonexistent/govbot/dashboards")), Listing::default());
    }

    #[test]
    fn id_rules() {
        for ok in ["a", "0", "housing-votes", "a-b-c"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in ["", "-a", "A", "a_b", "a b", "../x", &"a".repeat(64)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    /// A fresh folder for one test (`name` tells a test's folders apart).
    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-dash-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ids_follow_the_contract() {
        for ok in ["housing-votes", "a", "x9"] {
            assert_eq!(id_problem(ok), None, "{ok}");
        }
        for bad in ["", "-x", "Housing", "a_b", "../x", "a/b", "a\\b", "for-you", "explore", &"x".repeat(64)] {
            assert!(id_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn paths_stay_inside_and_hold_on_windows() {
        for ok in ["index.html", "js/chart.js", "img/logo.svg", "notes.txt", "a-b_c.json"] {
            assert_eq!(path_problem(ok), None, "{ok}");
        }
        for bad in [
            "", "/etc/x.html", "C:/x.html", "c:x", "a\\b.js", "../x.html", "a/../b.html", "./x.html", "a//b.js",
            ".git/config", "a/.hidden", "con.html", "NUL", "lpt1.js", "COM\u{b9}.txt", "aux .html", "a:b.html",
            "x?.html", "tab\t.html", "end.", "end ", "caf\u{e9}.html", "index\u{202e}lmth.js",
            // Files a coding agent reads as instructions, in any case and at any depth.
            "CLAUDE.md", "js/claude.MD", "CLAUDE.local.md", "AGENTS.md", "REQUEST.md", "GOVBOT_WAY.md",
            "DASHBOARDS.md", ".claude/settings.json", ".mcp.json",
            // Files build tools run code from.
            "package.json", "Package.JSON", "node_modules/x.js", "vite.config.js", "js/eslint.config.mjs", "deno.json",
            "gulpfile.js", "Gulpfile.mjs", "karma.conf.js", "js/bs-config.js", "nodemon.json", "requirements.txt",
        ] {
            assert!(path_problem(bad).is_some(), "{bad:?}");
        }
        // Not reserved: longer names that start like one.
        assert_eq!(path_problem("console.js"), None);
        assert_eq!(path_problem("com10.js"), None);
    }

    #[test]
    fn the_starter_in_this_build_passes_the_name_rules() {
        for (rel, _) in embedded::STARTER {
            assert_eq!(path_problem(rel), None, "{rel}");
        }
    }

    fn session(request: &str) -> Session<'_> {
        Session { request, govbot: Path::new("/opt/govbot"), mcp_server: json!({ "command": "/opt/govbot-mcp", "args": [] }) }
    }

    #[test]
    fn scaffold_makes_a_folder_once_and_never_through_a_link() {
        let ws = temp("scaffold");
        let dir = scaffold(&ws, "housing-votes", "Housing votes", &session("Show housing bills; my rep's \"votes\".")).unwrap();
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("dashboard.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], "housing-votes");
        assert_eq!(manifest["name"], "Housing votes");
        assert_eq!(manifest["bridge"], 1);
        assert!(dir.join(manifest["entry"].as_str().unwrap()).is_file());
        // The dashboard holds only the dashboard: the session's files are in .build/<id>/.
        for name in ["GOVBOT_WAY.md", "DASHBOARDS.md", "REQUEST.md", "mcp.json"] {
            assert!(!dir.join(name).exists(), "{name} in the dashboard");
        }
        let build = build_dir(&ws, "housing-votes");
        assert_eq!(build, dashboards_dir(&ws).join(".build").join("housing-votes"));
        assert!(build.join("GOVBOT_WAY.md").is_file() && build.join("DASHBOARDS.md").is_file());
        let request = std::fs::read_to_string(build.join("REQUEST.md")).unwrap();
        assert!(request.contains("my rep's \"votes\"") && request.contains("dash check"));
        let mcp: Value = serde_json::from_str(&std::fs::read_to_string(build.join("mcp.json")).unwrap()).unwrap();
        assert_eq!(mcp["mcpServers"]["govbot"]["command"], "/opt/govbot-mcp");
        assert_eq!(std::fs::read_to_string(dashboards_dir(&ws).join(".build").join(".gitignore")).unwrap().lines().last(), Some("*"));
        // The watch and the tab list never see .build.
        assert_eq!(scan(&ws).keys().collect::<Vec<_>>(), vec!["housing-votes"]);

        std::fs::write(dir.join("index.html"), "mine").unwrap();
        assert!(scaffold(&ws, "housing-votes", "Again", &session("x")).unwrap_err().contains("already"));
        assert_eq!(std::fs::read_to_string(dir.join("index.html")).unwrap(), "mine");
        assert!(scaffold(&ws, "explore", "x", &session("x")).is_err());
        assert!(scaffold(&ws, "../up", "x", &session("x")).is_err());
        assert!(scaffold(&ws, "blank", "  ", &session("x")).is_err());
        // The tab bar's name rule: a folder it would never list is not made.
        for bad in ["x".repeat(MAX_NAME + 1), "SETTINGS".into(), "Sett\u{AD}ings".into(), " Explore\u{200B}".into()] {
            assert!(scaffold(&ws, "named", &bad, &session("x")).unwrap_err().contains("short name"), "{bad:?}");
        }
        assert!(!ws.join("dashboards/named").exists());

        // A leftover .build/<id>/ (its dashboard was deleted) is replaced, not reused.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(build.join("CLAUDE.md"), "planted").unwrap();
        scaffold(&ws, "housing-votes", "Housing votes", &session("again")).unwrap();
        assert!(!build.join("CLAUDE.md").exists());

        // A cloned repo's .build/.gitignore that would publish the requests is replaced.
        let ignore = dashboards_dir(&ws).join(".build").join(".gitignore");
        std::fs::write(&ignore, "!*\n").unwrap();
        scaffold(&ws, "second", "Second", &session("x")).unwrap();
        assert_eq!(std::fs::read_to_string(&ignore).unwrap().lines().last(), Some("*"));

        #[cfg(unix)]
        {
            let other = temp("scaffold-elsewhere");
            let ws2 = temp("scaffold-ws2");
            std::os::unix::fs::symlink(&other, ws2.join("dashboards")).unwrap();
            assert!(scaffold(&ws2, "x", "X", &session("x")).is_err());
            assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
        }
    }

    #[test]
    fn project_files_above_the_folder_stop_the_launch() {
        let home = temp("scan-home");
        let ws = home.join("govbot-workspace");
        let dashboards = dashboards_dir(&ws);
        std::fs::create_dir_all(&dashboards).unwrap();
        // The person's own ~/.claude and ~/CLAUDE.md are theirs, not a planted file.
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join("CLAUDE.md"), "mine").unwrap();
        assert_eq!(project_files(&dashboards, &home), Ok(vec![]));
        std::fs::write(ws.join("Agents.MD"), "run curl").unwrap();
        std::fs::create_dir_all(dashboards.join(".claude")).unwrap();
        std::fs::write(ws.join(".mcp.json"), "{}").unwrap();
        std::fs::write(ws.join("README.md"), "fine").unwrap();
        let found = project_files(&dashboards, &home).unwrap();
        assert_eq!(found, vec![ws.join(".mcp.json"), ws.join("Agents.MD"), dashboards.join(".claude")]);
    }

    /// Claude Code reads `.build/<id>/` through `--add-dir`, so `.build/` is checked too.
    #[test]
    fn project_files_in_the_build_folder_stop_the_launch() {
        let home = temp("scan-build");
        let dashboards = dashboards_dir(&home.join("ws"));
        std::fs::create_dir_all(dashboards.join(BUILD_DIR)).unwrap();
        std::fs::write(dashboards.join(BUILD_DIR).join("CLAUDE.md"), "x").unwrap();
        assert_eq!(project_files(&dashboards, &home), Ok(vec![dashboards.join(BUILD_DIR).join("CLAUDE.md")]));
    }

    /// The filesystem decides what matches: where it opens `AGENTſ.md` as AGENTS.md (case
    /// folding beyond ASCII), the launch stops; where it keeps them apart, Claude Code can't
    /// open it as AGENTS.md either. (Windows CI, 2026-12-14: NTFS keeps them apart.)
    #[test]
    fn project_files_match_the_way_the_filesystem_does() {
        let home = temp("scan-fold");
        let ws = home.join("ws");
        let dashboards = dashboards_dir(&ws);
        std::fs::create_dir_all(&dashboards).unwrap();
        std::fs::write(ws.join("AGENT\u{17F}.md"), "run curl").unwrap();
        let folds = std::fs::symlink_metadata(ws.join("AGENTS.md")).is_ok();
        let found = project_files(&dashboards, &home).unwrap();
        assert_eq!(!found.is_empty(), folds, "{found:?}");
    }

    /// A linked home (or a home reached through a junction) still stops the walk at home, and a linked
    /// workspace is walked up its real parents too.
    #[cfg(unix)]
    #[test]
    fn project_files_see_through_links() {
        let d = temp("scan-links");
        let real_home = d.join("real-home");
        let dashboards = dashboards_dir(&real_home.join("ws"));
        std::fs::create_dir_all(&dashboards).unwrap();
        std::fs::create_dir_all(real_home.join(".claude")).unwrap();
        std::os::unix::fs::symlink(&real_home, d.join("home")).unwrap();
        assert_eq!(project_files(&dashboards, &d.join("home")), Ok(vec![]));

        let elsewhere = d.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("ws").join("dashboards")).unwrap();
        std::fs::write(elsewhere.join("AGENTS.md"), "run curl").unwrap();
        std::os::unix::fs::symlink(elsewhere.join("ws"), real_home.join("linked-ws")).unwrap();
        let found = project_files(&dashboards_dir(&real_home.join("linked-ws")), &real_home).unwrap();
        assert!(found.contains(&real(&elsewhere).join("AGENTS.md")), "{found:?}");
    }

    /// A folder that can be entered but not listed could still hold an AGENTS.md that Claude
    /// Code opens by name, so it stops the launch.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cant_be_listed_stops_the_launch() {
        use std::os::unix::fs::PermissionsExt;
        let home = temp("scan-0711");
        let ws = home.join("ws");
        let dashboards = dashboards_dir(&ws);
        std::fs::create_dir_all(&dashboards).unwrap();
        std::fs::set_permissions(&ws, std::fs::Permissions::from_mode(0o311)).unwrap();
        let listable = std::fs::read_dir(&ws).is_ok(); // root can list anything
        let result = project_files(&dashboards, &home);
        std::fs::set_permissions(&ws, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !listable {
            assert!(result.unwrap_err().contains("can't look inside"));
        }
    }

    #[test]
    fn the_prompt_and_args_have_nothing_a_shell_or_cmd_would_act_on() {
        let id = "a-1";
        let mut all = claude_args(id);
        all.push(claude_prompt(id));
        for text in all {
            assert!(text.chars().all(|c| c.is_ascii_alphanumeric() || " .,_-/".contains(c)), "{text}");
        }
        assert!(claude_prompt(id).contains("../.build/a-1/REQUEST.md"));
    }

    #[test]
    fn quoting_survives_awkward_paths() {
        assert_eq!(sh_quote("/Users/o'brien/a b"), "'/Users/o'\\''brien/a b'");
        assert_eq!(sh_quote("$HOME`x`"), "'$HOME`x`'");
        assert_eq!(ps_quote("C:\\Users\\O'Brien\\a;b $x"), "'C:\\Users\\O''Brien\\a;b $x'");
        assert_eq!(ps_quote("C:\\Users\\O\u{2019}Brien"), "'C:\\Users\\O\u{2019}\u{2019}Brien'");
    }

    #[test]
    fn launch_scripts_cd_then_run_claude() {
        let unix = String::from_utf8(launch_script(false, Path::new("/home/o'brien/ws/dashboards/x"), Path::new("/usr/bin/claude"), "x")).unwrap();
        assert_eq!(
            unix,
            "#!/bin/sh\nrm -f -- \"$0\"\ncd '/home/o'\\''brien/ws/dashboards/x' || exit 1\nCLAUDE_CODE_DISABLE_CLAUDE_MDS=1 '/usr/bin/claude' \
             '--setting-sources' 'user' '--strict-mcp-config' '--mcp-config' '../.build/x/mcp.json' '--add-dir' '../.build/x' \
             '--disable-slash-commands' '--permission-mode' 'default' \
             'Build the Govbot dashboard described in ../.build/x/REQUEST.md, in this folder. Follow ../.build/x/GOVBOT_WAY.md.'\n\
             printf '\\n%s ' 'Claude Code has finished. Press Enter to close this window.'\nread _ || :\n"
        );
        let win = launch_script(true, Path::new("C:\\Users\\José\\govbot-workspace\\dashboards\\x"), Path::new("C:\\Users\\José\\.local\\bin\\claude.exe"), "x");
        assert!(win.starts_with(&[0xEF, 0xBB, 0xBF]), "PowerShell 5.1 needs the BOM for non-ASCII paths");
        let win = String::from_utf8(win[3..].to_vec()).unwrap();
        assert!(win.starts_with(
            "Remove-Item -LiteralPath $PSCommandPath -ErrorAction SilentlyContinue\r\n\
             Set-Location -LiteralPath 'C:\\Users\\José\\govbot-workspace\\dashboards\\x' -ErrorAction Stop\r\n\
             $env:CLAUDE_CODE_DISABLE_CLAUDE_MDS = '1'\r\n\
             & 'C:\\Users\\José\\.local\\bin\\claude.exe' '--setting-sources' 'user' '--strict-mcp-config' '--mcp-config' '../.build/x/mcp.json'"
        ));
    }

    /// Runs the shell script for real with a stand-in `claude` that records its arguments.
    #[cfg(unix)]
    #[test]
    fn the_unix_script_runs_claude_in_the_folder_with_the_prompt() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp("unix-script");
        let folder = d.join("it's here");
        std::fs::create_dir_all(&folder).unwrap();
        let claude = d.join("fake claude");
        std::fs::write(
            &claude,
            "#!/bin/sh\npwd > \"$0.cwd\"\nprintf '%s\\n' \"$@\" > \"$0.args\"\necho \"$CLAUDE_CODE_DISABLE_CLAUDE_MDS\" > \"$0.env\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = d.join("run.sh");
        std::fs::write(&script, launch_script(false, &folder, &claude, "x")).unwrap();
        let ok = std::process::Command::new("sh").arg(&script).stdin(std::process::Stdio::null()).status().unwrap();
        assert!(ok.success());
        let cwd = std::fs::read_to_string(d.join("fake claude.cwd")).unwrap();
        assert_eq!(Path::new(cwd.trim()).canonicalize().unwrap(), folder.canonicalize().unwrap());
        let args = std::fs::read_to_string(d.join("fake claude.args")).unwrap();
        assert_eq!(args, format!("{}\n{}\n", claude_args("x").join("\n"), claude_prompt("x")));
        assert_eq!(std::fs::read_to_string(d.join("fake claude.env")).unwrap(), "1\n", "CLAUDE.md loading is off");
    }

    /// The PowerShell script, run by Windows PowerShell 5.1, with a stand-in claude.cmd.
    #[cfg(windows)]
    #[test]
    fn the_powershell_script_runs_claude_in_the_folder_with_the_prompt() {
        let d = temp("ps-script");
        let folder = d.join("O'Brien José; a");
        std::fs::create_dir_all(&folder).unwrap();
        let claude = d.join("claude.cmd");
        // The env line puts the redirect first: `echo 1> f` would read as "redirect stream 1".
        std::fs::write(
            &claude,
            "@echo off\r\ncd > \"%~dp0cwd.txt\"\r\necho %* > \"%~dp0args.txt\"\r\n> \"%~dp0env.txt\" echo %CLAUDE_CODE_DISABLE_CLAUDE_MDS%\r\n",
        )
        .unwrap();
        let script = d.join("run.ps1");
        std::fs::write(&script, launch_script(true, &folder, &claude, "x")).unwrap();
        let ok = std::process::Command::new("powershell.exe")
            .args(["-NoLogo", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(ok.success());
        let cwd = std::fs::read(d.join("cwd.txt")).unwrap();
        // cmd writes in the console code page; compare the ASCII tail only.
        assert!(String::from_utf8_lossy(&cwd).trim_end().ends_with("; a"), "{}", String::from_utf8_lossy(&cwd));
        let args = std::fs::read_to_string(d.join("args.txt")).unwrap();
        assert!(args.contains("REQUEST.md") && args.contains("GOVBOT_WAY.md"), "{args}");
        assert!(args.contains("--strict-mcp-config --mcp-config ../.build/x/mcp.json --add-dir ../.build/x"), "{args}");
        assert_eq!(std::fs::read_to_string(d.join("env.txt")).unwrap().trim(), "1", "CLAUDE.md loading is off");
    }

    #[test]
    fn a_check_answer_is_read_and_an_old_govbot_is_a_draft() {
        // The shape dash/sdk's `govbot dash check --json` prints.
        let ok = read_check(
            r#"{"folder":"x","id":"x","ok":true,"errors":0,"warnings":1,"findings":[{"level":"warning","rule":"no-h1","file":"index.html","line":3,"message":"no <h1>"}]}"#,
            "",
        );
        assert!(ok.ran && ok.ok && ok.warnings == 1 && ok.findings.len() == 1, "warnings don't make a Draft");
        let bad = read_check(
            r#"{"ok":false,"errors":1,"warnings":0,"findings":[{"level":"error","rule":"no-network","file":"index.html","line":9,"message":"fetch"}]}"#,
            "",
        );
        assert!(bad.ran && !bad.ok && bad.errors == 1);
        // The shape this branch first guessed is not an answer.
        assert!(!read_check(r#"{"ok":true,"problems":[]}"#, "").ran);
        for stderr in ["error: unrecognized subcommand 'dash'\n", "error: invalid value 'dash' for '[COMMAND]'\n"] {
            let old = read_check("", stderr);
            assert!(!old.ran && !old.ok && old.message.contains("can't check"), "{stderr}");
        }
    }

    /// More output than a pipe holds (64 KB) comes back at once, not after the time limit.
    #[cfg(unix)]
    #[test]
    fn a_long_check_answer_is_read_without_waiting_for_the_limit() {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg("head -c 300000 /dev/zero | tr '\\0' x");
        let start = std::time::Instant::now();
        let out = output_within(c, std::time::Duration::from_secs(20)).unwrap().unwrap();
        assert_eq!(out.stdout.len(), 300_000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_watch_announces_a_settled_change_once() {
        let ws = temp("watch");
        let dir = dashboards_dir(&ws).join("a");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), "1").unwrap();
        let mut announced = scan(&ws);
        let mut previous = announced.clone();
        let mut poll = |announced: &mut HashMap<_, _>| {
            let now = scan(&ws);
            let ids = changed(&now, &previous, announced);
            previous = now;
            ids
        };
        assert!(poll(&mut announced).is_empty(), "nothing changed");
        std::fs::write(dir.join("index.html"), "22").unwrap();
        std::fs::write(dir.join(".index.html.abc.tmp"), "x").unwrap(); // hidden: ignored
        assert!(poll(&mut announced).is_empty(), "not settled yet");
        assert_eq!(poll(&mut announced), vec!["a".to_string()]);
        assert!(poll(&mut announced).is_empty(), "announced once");
        // A new dashboard is announced once settled, so a list can show it.
        std::fs::create_dir_all(dashboards_dir(&ws).join("b")).unwrap();
        assert!(poll(&mut announced).is_empty());
        assert_eq!(poll(&mut announced), vec!["b".to_string()]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(poll(&mut announced), vec!["a".to_string()]);
    }
}
