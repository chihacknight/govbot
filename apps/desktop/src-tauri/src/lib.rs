//! Govbot Desktop: the window's backend.
//!
//! The app is a thin shell around two programs it ships with (Tauri sidecars, next to
//! the app's own executable):
//!
//! - `govbot`: the Rust CLI (actions/govbot). The Library screen runs it to list,
//!   download and delete data.
//! - `govbot-mcp`: the MCP server (actions/mcp), compiled by Bun into one file, so
//!   Claude Code and Claude Desktop can run it without Node.
//!
//! First run copies both to `~/.govbot/bin/`. That is where install-nightly.sh puts the
//! CLI and where the MCP server already looks for it (actions/mcp/src/govbot.ts), so a
//! person who installed govbot the old way keeps one copy. Data lives in the folder the
//! person chose (see `folder.rs`), `~/govbot-workspace` until they do: the MCP server's
//! default workspace.
//!
//! Every outside program is run with arguments, never through a shell string, so a
//! path with spaces or quotes can't change the command.

use serde::Serialize;
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use crate::host::Host;
use tauri::Manager;

mod audit_cache;
mod catalogs;
#[cfg(test)]
mod cli_contract;
mod connect;
mod csv_export;
mod dash_registry;
mod dashboards;
/// Public for `tests/dash_ipc.rs`, the frame IPC regression test.
pub mod dash_frame;
mod improve_tagging;
mod improve_run;
mod folder;
mod index_job;
mod jobs;
mod overview;
mod politicians;
mod people;
mod query_bill;
mod host;
mod web;

/// The jurisdiction directory shipped in the repo root. Names and repos come from here;
/// whether a jurisdiction is downloaded comes from the CLI.
const CATALOG: &str = include_str!("../../../../catalog.json");

const SERVER_NAME: &str = "govbot";

/// The person's home folder: `HOME` (Mac, Linux, and tests everywhere), else Windows'
/// `USERPROFILE`.
fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// JSON text without a leading byte-order mark: Notepad on older Windows saves UTF-8 with one,
/// and serde_json refuses it.
pub(crate) fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{FEFF}').unwrap_or(text)
}

/// A program's file name on this OS: `govbot` on Mac and Linux, `govbot.exe` on Windows.
fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn bin_dir() -> PathBuf {
    home().join(".govbot").join("bin")
}

/// The folder the app is pointed at. Read on every call, so a change applies at once.
fn workspace() -> PathBuf {
    folder::workspace()
}

/// What `--govbot-dir` gets. The CLI appends `/repos`, exactly as for the MCP server.
fn data_dir() -> PathBuf {
    workspace().join("govbot_data")
}

fn installed_cli() -> PathBuf {
    bin_dir().join(exe("govbot"))
}

fn installed_mcp() -> PathBuf {
    bin_dir().join(exe("govbot-mcp"))
}

/// %LOCALAPPDATA% on Windows (also set by the tests).
pub(crate) fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("AppData").join("Local"))
}

/// The Microsoft Store (MSIX) build of Claude Desktop, if installed: its package folder in
/// `<local>\Packages` (`Claude_<publisher id>`). Windows gives such an app its own copy of
/// AppData, so its settings live in `LocalCache\Roaming\Claude` there, not in %APPDATA%,
/// and Govbot reported it "Not installed".
pub(crate) fn claude_store_package(local: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(local.join("Packages"))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().starts_with("claude_"))
        .map(|e| e.path())
        .collect();
    found.sort();
    found.pop()
}

/// The Store build's settings folder. Current builds (seen Dec 2026, 19.x) keep them in
/// `<local>\Claude-Data\<package folder, lowercased>` (`claude_pzs8sxrjxfjjc`), whose README
/// says it holds "your settings"; older ones in the package's own AppData copy,
/// `LocalCache\Roaming\Claude`. A config written to the old folder once the new one exists is
/// never read, and Govbot reported "Connected" while Claude never started it.
fn store_desktop_dir(local: &Path, pkg: &Path) -> PathBuf {
    let name = pkg.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let current = local.join("Claude-Data").join(name);
    if current.is_dir() {
        current
    } else {
        pkg.join("LocalCache").join("Roaming").join("Claude")
    }
}

/// Claude Desktop's settings folder on Windows: %APPDATA%\Claude for the older installer's
/// build, the Store build's own folder ([`store_desktop_dir`]). With both installed, the one
/// whose claude_desktop_config.json was saved last (a folder alone means little: opening the
/// Store build once makes it); with neither file, the older build's.
fn windows_desktop_dir(local: &Path, roaming: &Path) -> PathBuf {
    let classic = roaming.join("Claude");
    let Some(pkg) = claude_store_package(local) else { return classic };
    let store = store_desktop_dir(local, &pkg);
    let saved = |d: &Path| std::fs::metadata(d.join("claude_desktop_config.json")).and_then(|m| m.modified()).ok();
    let classic_installed = local.join("AnthropicClaude").exists();
    match (saved(&store), saved(&classic)) {
        (Some(s), Some(c)) if c > s => classic,
        (Some(_), _) => store,
        (None, _) if classic_installed => classic,
        (None, _) => store,
    }
}

/// Claude Desktop's settings folder: where it keeps `claude_desktop_config.json` and its
/// extensions. Mac and Windows are Anthropic's builds; there is no official Linux build,
/// and the community ones use `~/.config/Claude`.
fn claude_desktop_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support").join("Claude")
    } else if cfg!(windows) {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join("AppData").join("Roaming"));
        windows_desktop_dir(&local_app_data(), &roaming)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"))
            .join("Claude")
    }
}

fn claude_desktop_config() -> PathBuf {
    claude_desktop_dir().join("claude_desktop_config.json")
}

/// The folders to look for programs in, as a PATH string.
///
/// Mac and Linux: a program launched from the Dock or a desktop menu doesn't get the PATH
/// the person's shell builds (Homebrew, ~/.local/bin, nvm…). `claude` installed through
/// npm is a Node script, so it needs that PATH to find `node`. Ask the login shell once.
/// Windows: apps get the real PATH; add the places Claude Code's installers use.
fn login_path() -> &'static std::ffi::OsStr {
    static PATH: OnceLock<std::ffi::OsString> = OnceLock::new();
    PATH.get_or_init(|| {
        let from_shell = if cfg!(unix) {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            // A profile that waits for input or hangs must not freeze the app: give up after
            // 5 seconds and use the app's own PATH.
            let mut c = Command::new(shell);
            c.args(["-lc", "printf %s \"$PATH\""]).stdin(Stdio::null());
            connect::output_within(c, std::time::Duration::from_secs(5))
                .ok()
                .flatten()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|p| !p.is_empty())
                .map(std::ffi::OsString::from)
        } else {
            None
        };
        let base = from_shell.or_else(|| std::env::var_os("PATH")).unwrap_or_default();
        let h = home();
        let mut extra = vec![h.join(".local").join("bin"), h.join(".claude").join("local")];
        if cfg!(windows) {
            if let Some(appdata) = std::env::var_os("APPDATA") {
                extra.push(PathBuf::from(appdata).join("npm"));
            }
        } else {
            extra.push(PathBuf::from("/opt/homebrew/bin"));
            extra.push(PathBuf::from("/usr/local/bin"));
        }
        let mut parts: Vec<PathBuf> = std::env::split_paths(&base).collect();
        for e in extra {
            if !parts.contains(&e) {
                parts.push(e);
            }
        }
        std::env::join_paths(parts).unwrap_or(base)
    })
}

fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    c.env("PATH", login_path()).stdin(Stdio::null());
    #[cfg(windows)]
    {
        // Don't flash a console window for every program the app runs.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

/// The `claude` CLI (Claude Code), wherever it was installed.
/// On Windows npm installs it as `claude.cmd`, the native installer as `claude.exe`.
fn find_claude() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    std::env::split_paths(login_path())
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| is_executable(p))
}

/// A sidecar ships next to the app's executable (Contents/MacOS in the .app, or
/// target/<profile> in development).
fn bundled(name: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let p = exe
        .parent()
        .ok_or("the app's folder could not be found")?
        .join(name);
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("{name} is missing from the app ({})", p.display()))
    }
}

fn files_differ(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x != y,
        _ => true,
    }
}

/// The version a govbot program reports (`govbot 0.2.19 (abc1234, 2026-12-05)` gives
/// `0.2.19`; a nightly gives `0.2.19-nightly...`), or None when it can't be run or read.
fn cli_version(path: &Path) -> Option<String> {
    // A deadline (a hung program must not freeze the window) and no console flash on Windows.
    let mut c = command(path);
    c.arg("--version");
    let out = connect::output_within(c, std::time::Duration::from_secs(5)).ok()??;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let word = text.split_whitespace().nth(1)?;
    core_version(word).map(|_| word.to_string())
}

/// major.minor.patch of a version word; anything after (`-nightly.X`, `+dev`) is ignored.
fn core_version(word: &str) -> Option<(u64, u64, u64)> {
    let core = word.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let v = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(v)
}

/// True when the bundled program's number is strictly above the installed one's. Either
/// one unreadable means no: the app never replaces what it cannot place.
fn bundled_is_newer(bundled: &Path, installed: &Path) -> bool {
    let (Some(new), Some(old)) = (cli_version(bundled), cli_version(installed)) else {
        return false;
    };
    newer_release(&new, &old)
}

/// Is release `new` higher than `old`? Numbers only, except that an installed `+dev` build
/// (someone's own build from the repo) counts as the newest code of its major.minor: it is
/// kept unless the bundled release is a higher major.minor.
fn newer_release(new: &str, old: &str) -> bool {
    let (Some(n), Some(o)) = (core_version(new), core_version(old)) else {
        return false;
    };
    if old.contains("+dev") {
        return (n.0, n.1) > (o.0, o.1);
    }
    n > o
}

/// The CLI the app runs for its own Data commands: the copy inside the app, so they work
/// even when ~/.govbot/bin holds someone's own (maybe older) install. Tests, which have no
/// app bundle, fall back to ~/.govbot/bin.
fn app_cli() -> PathBuf {
    bundled(&exe("govbot")).unwrap_or_else(|_| installed_cli())
}

/// Identifies a file's contents (not a security check: it only tells our copy from another).
fn fingerprint(p: &Path) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let bytes = std::fs::read(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    Some(format!("{:016x}", h.finish()))
}

/// What this app last put in ~/.govbot/bin, by program name.
fn install_record() -> PathBuf {
    bin_dir().join(".govbot-desktop-installed.json")
}

/// Copy a bundled program into ~/.govbot/bin, replacing an older copy atomically. A copy
/// this app didn't put there (install-nightly.sh, a developer build) is left alone and
/// logged, so the app never downgrades someone's own install; the one exception is the CLI
/// when the bundled release number is higher than the installed one's.
fn install_one(name: &str) -> Result<bool, String> {
    let name = exe(name);
    install_file(&bundled(&name)?, &name)
}

fn install_file(src: &Path, name: &str) -> Result<bool, String> {
    let name = &name.to_string();
    let dest = bin_dir().join(name);
    if !files_differ(src, &dest) {
        return Ok(false);
    }
    let record: Map<String, Value> = std::fs::read_to_string(install_record())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if dest.exists() && record.get(name).and_then(Value::as_str) != fingerprint(&dest).as_deref() {
        // Not our copy. The CLI is the exception when ours is a newer release: the app, the
        // CLI and the Claude extension are one version, so an older copy is replaced, and
        // a newer or equal one (or one that won't say) is left alone.
        if *name == exe("govbot") && bundled_is_newer(src, &dest) {
            connect::log("app", "replaced_older_cli", json!(dest.display().to_string()));
        } else {
            connect::log("app", "kept_existing", json!(dest.display().to_string()));
            return Ok(false);
        }
    }
    std::fs::create_dir_all(bin_dir()).map_err(|e| e.to_string())?;
    let tmp = bin_dir().join(format!(".{name}.installing"));
    std::fs::copy(src, &tmp).map_err(|e| format!("copying {name}: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        // Windows won't replace a program that's running (Claude keeps govbot-mcp open).
        // The old copy keeps working; the next launch tries again.
        if cfg!(windows) && dest.is_file() {
            connect::log("app", "install_deferred", json!(format!("{name}: {e}")));
            return Ok(false);
        }
        return Err(format!("installing {name}: {e}"));
    }
    let mut record = record;
    if let Some(fp) = fingerprint(&dest) {
        record.insert(name.clone(), Value::String(fp));
        let _ = std::fs::write(install_record(), Value::Object(record).to_string());
    }
    Ok(true)
}

/// The Visual C++ runtime DLLs the Windows installer puts next to the app (Microsoft's
/// redistributable files, app-local: tauri.windows.conf.json, scripts/windows-vc-runtime.sh).
/// The programs copied to ~/.govbot/bin need them beside them there too.
const VC_RUNTIME: [&str; 4] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll"];

/// Copy the runtime DLLs next to the app into ~/.govbot/bin, like the programs. A build
/// without them (development) skips them.
fn install_vc_runtime() -> Result<Vec<String>, String> {
    let mut installed = Vec::new();
    for name in VC_RUNTIME {
        let Ok(src) = bundled(name) else { continue };
        if install_file(&src, name)? {
            installed.push(name.to_string());
        }
    }
    Ok(installed)
}

/// The lines the Home page shows under About: what version each part is.
#[derive(Serialize)]
struct Versions {
    app: String,
    /// The CLI inside the app.
    bundled_cli: Option<String>,
    /// What `~/.govbot/bin/govbot` says, if it is there and runs.
    installed_cli: Option<String>,
    /// The file is there, whether or not it would say its version.
    installed_exists: bool,
    installed_path: String,
    /// The installed CLI is the app's own copy (not someone else's).
    installed_is_ours: bool,
}

#[tauri::command]
async fn versions(app: Host) -> Versions {
    // Runs the programs with --version: off the main thread.
    let version = app.version();
    blocking(move || versions_now(version)).await
}

fn versions_now(app: String) -> Versions {
    let installed = installed_cli();
    let record: Map<String, Value> = std::fs::read_to_string(install_record())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    Versions {
        app,
        bundled_cli: bundled(&exe("govbot")).ok().and_then(|p| cli_version(&p)),
        installed_cli: cli_version(&installed),
        installed_exists: installed.exists(),
        installed_path: installed.display().to_string(),
        installed_is_ours: record.get(&exe("govbot")).and_then(Value::as_str) == fingerprint(&installed).as_deref()
            && installed.exists(),
    }
}

#[derive(Serialize)]
struct Setup {
    installed: Vec<String>,
    bin_dir: String,
    workspace: String,
}

/// First-run (and every-launch) setup: put the CLI and MCP server where Claude will
/// run them, and make the workspace folder. Idempotent.
#[tauri::command]
async fn setup() -> Result<Setup, String> {
    // It runs programs with --version (up to 5 s each): never on the main thread.
    blocking(setup_now).await
}

fn setup_now() -> Result<Setup, String> {
    let mut installed = Vec::new();
    // First, so the programs can start as soon as they land in ~/.govbot/bin.
    if cfg!(windows) {
        installed.extend(install_vc_runtime()?);
    }
    for name in ["govbot", "govbot-mcp"] {
        if install_one(name)? {
            installed.push(name.to_string());
        }
    }
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    Ok(Setup {
        installed,
        bin_dir: bin_dir().display().to_string(),
        workspace: workspace().display().to_string(),
    })
}

fn read_desktop_config() -> Result<Map<String, Value>, String> {
    let path = claude_desktop_config();
    match std::fs::read_to_string(&path) {
        Ok(text) if text.trim().is_empty() => Ok(Map::new()),
        Ok(text) => match serde_json::from_str::<Value>(without_bom(&text)) {
            Ok(Value::Object(m)) => Ok(m),
            // Never overwrite a config we can't read: the person may have hand-edited it.
            _ => Err(format!(
                "{} isn't valid JSON, so it was left alone. Fix or remove it, then try again.",
                path.display()
            )),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Serialize)]
struct Status {
    cli_installed: bool,
    mcp_installed: bool,
    bin_dir: String,
    claude_code: connect::Client,
    claude_desktop: connect::Client,
}

/// The folder the app is pointed at, for the window's folder bar.
#[derive(Serialize)]
struct Folder {
    /// The full path, what Show in folder opens.
    path: String,
    /// The same with `~` for home, what the bar displays.
    shown: String,
    is_default: bool,
    /// Why the saved folder isn't being used, when it isn't.
    warning: Option<String>,
}

fn folder_info() -> Folder {
    let (path, warning) = folder::current();
    Folder {
        shown: folder::shown(&path),
        is_default: folder::same_folder(&path, &folder::default_workspace()),
        path: path.display().to_string(),
        warning: warning.map(|w| format!("{w}. Using the default folder instead.")),
    }
}

#[tauri::command]
fn workspace_info() -> Folder {
    folder_info()
}

/// Point the app at a folder (`None`: back to the default). Nothing in the old folder is
/// moved or copied. Claude's connection is only reported on afterwards, not rewritten.
#[tauri::command]
async fn set_workspace(app: Host, path: Option<String>) -> Result<Folder, String> {
    blocking(move || {
        if folder::is_fixed() {
            return Err("This server's folder is set by GOVBOT_WORKSPACE; restart it with another to change it.".into());
        }
        let chosen = match path {
            Some(raw) => Some(folder::prepare(&raw)?),
            None => None,
        };
        folder::save(chosen.as_deref())?;
        let now = workspace();
        std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
        connect::log("app", "workspace_changed", json!({ "path": now.display().to_string() }));
        // The search index job belongs to a folder: the old one's stops, the new one's starts.
        index_job::restart(&app);
        Ok(folder_info())
    })
    .await
}

#[tauri::command]
async fn status() -> Status {
    blocking(|| Status {
        cli_installed: is_executable(&installed_cli()),
        mcp_installed: is_executable(&installed_mcp()),
        bin_dir: bin_dir().display().to_string(),
        claude_code: connect::claude_code(),
        claude_desktop: connect::claude_desktop(),
    })
    .await
}

/// Run slow work (other programs, clones, Claude's 30 s health check) on a blocking
/// thread, so it can't hold up the async workers the updater and the window's calls use.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(f).await.expect("background task panicked")
}

/// Log the result of a connect / disconnect, and pass it through.
fn logged(client: &str, action: &str, result: Result<String, String>) -> Result<String, String> {
    match &result {
        Ok(out) => connect::log(client, action, json!({ "ok": true, "output": out })),
        Err(e) => connect::log(client, action, json!({ "ok": false, "error": e })),
    }
    result
}

/// The window reports a state it has no screen for (a newer backend, a bug), so it's on
/// record in the log.
#[tauri::command]
fn log_unhandled(client: String, detail: Value) {
    connect::log(&client, "unhandled_in_ui", detail);
}

/// The updater's steps (found, downloaded, installed, failed), in the same log.
#[tauri::command]
fn log_app_event(event: String, detail: Value) {
    connect::log("app", &event, detail);
}

/// `mcpServers.govbot`: Claude Desktop's config entry, and Build with Claude Code's
/// `--mcp-config` (dashboards.rs).
fn mcp_server_entry() -> Value {
    let env: Map<String, Value> = server_env().into_iter().map(|(k, v)| (k, Value::String(v))).collect();
    json!({ "command": installed_mcp(), "args": [], "env": env })
}

fn server_env() -> [(String, String); 2] {
    [
        ("GOVBOT_WORKSPACE".into(), workspace().display().to_string()),
        ("GOVBOT_BIN".into(), installed_cli().display().to_string()),
    ]
}

fn run_checked(mut c: Command, what: &str) -> Result<String, String> {
    let out = c.output().map_err(|e| format!("{what}: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text.trim().to_string())
    } else {
        let plain = explain_cli_error(text.trim());
        // An old-CLI message already says what to do; any other keeps the command's name.
        if plain != text.trim() { Err(plain) } else { Err(format!("{what} failed: {plain}")) }
    }
}

/// Register govbot with Claude Code for every project (user scope). Also how a failing
/// setup is repaired and someone else's "govbot" entry is replaced.
#[tauri::command]
async fn connect_claude_code() -> Result<String, String> {
    logged("claude_code", "connect", blocking(connect_claude_code_inner).await)
}

fn connect_claude_code_inner() -> Result<String, String> {
    setup_now()?;
    let claude = find_claude().ok_or("Claude Code isn't installed on this computer.")?;
    // Re-adding an existing name fails, so replace any earlier registration, keeping a
    // copy to put back if the add fails.
    let previous = connect::claude_code_config()
        .ok()
        .map(|c| c["mcpServers"][SERVER_NAME].clone())
        .filter(Value::is_object);
    let _ = command(&claude)
        .args(["mcp", "remove", "--scope", "user", SERVER_NAME])
        .output();
    // The name goes first: `-e` takes any number of values, so a name after it would
    // be read as one more KEY=value and the add fails.
    let mut c = command(&claude);
    c.args(["mcp", "add", SERVER_NAME, "--scope", "user"]);
    for (k, v) in server_env() {
        c.arg("-e").arg(format!("{k}={v}"));
    }
    c.arg("--").arg(installed_mcp());
    let result = run_checked(c, "claude mcp add");
    if let (Err(_), Some(prev)) = (&result, previous) {
        let restored = command(&claude)
            .args(["mcp", "add-json", SERVER_NAME, &prev.to_string(), "--scope", "user"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        connect::log("claude_code", "restored_previous", json!(restored));
    }
    result
}

#[tauri::command]
async fn disconnect_claude_code() -> Result<String, String> {
    logged("claude_code", "disconnect", blocking(disconnect_claude_code_inner).await)
}

fn disconnect_claude_code_inner() -> Result<String, String> {
    let claude = find_claude().ok_or("Claude Code isn't installed on this computer.")?;
    let mut c = command(&claude);
    c.args(["mcp", "remove", "--scope", "user", SERVER_NAME]);
    run_checked(c, "claude mcp remove")
}

/// Rewrite Claude Desktop's config with govbot added or removed, after saving a dated
/// copy of the old file next to it. Other servers and settings are kept as they were.
fn edit_desktop_config(add: bool) -> Result<String, String> {
    let path = claude_desktop_config();
    let mut config = read_desktop_config()?;
    if path.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup = path.with_file_name(format!("claude_desktop_config.govbot-backup-{stamp}.json"));
        std::fs::copy(&path, &backup).map_err(|e| format!("backing up the config: {e}"))?;
        prune_backups(&path, 5);
    }
    let servers = config
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(servers) = servers else {
        return Err("Claude Desktop's mcpServers setting isn't an object, so it was left alone.".into());
    };
    if add {
        servers.insert(SERVER_NAME.into(), mcp_server_entry());
    } else {
        servers.remove(SERVER_NAME);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Keys keep their order (serde_json's preserve_order), so only govbot's entry changes.
    let text = serde_json::to_string_pretty(&Value::Object(config)).map_err(|e| e.to_string())?;
    // Write through a symlink (dotfile managers) instead of replacing it with a file.
    let target = path.canonicalize().unwrap_or_else(|_| path.clone());
    let tmp = target.with_extension("json.govbot-tmp");
    std::fs::write(&tmp, text + "\n").map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

/// Keep only the newest `keep` backups this app made of a config.
fn prune_backups(config: &Path, keep: usize) {
    let (Some(dir), Some(stem)) = (config.parent(), config.file_stem()) else { return };
    let prefix = format!("{}.govbot-backup-", stem.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut backups: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let stamp = name.strip_prefix(&prefix)?.strip_suffix(".json")?.parse().ok()?;
            Some((stamp, e.path()))
        })
        .collect();
    backups.sort();
    let extra = backups.len().saturating_sub(keep);
    for (_, p) in backups.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
}

#[tauri::command]
async fn connect_claude_desktop() -> Result<String, String> {
    let result = blocking(|| setup_now().and_then(|_| edit_desktop_config(true))).await;
    if result.is_ok() {
        // Claude Desktop only loads servers when it starts: remember when we wrote this.
        let marker = connect::desktop_marker();
        let _ = std::fs::write(&marker, "");
    }
    logged("claude_desktop", "connect", result)
}

#[tauri::command]
async fn disconnect_claude_desktop() -> Result<String, String> {
    logged("claude_desktop", "disconnect", edit_desktop_config(false))
}

/// One downloadable part of a jurisdiction's data.
///
/// - `current`: what the scrapers still update: the current session's own repo
///   (govbot-data/il-104th) or, for a live one-repo jurisdiction like D.C., its whole repo.
/// - `archive`: the read-only records of earlier sessions: the jurisdiction's govbot-history
///   repo and each finished session's govbot-archive repo. Often large.
#[derive(Serialize)]
struct Part {
    part: String,
    /// What it holds, in words: "104th", "2027", "All sessions, kept up to date",
    /// "Earlier sessions".
    label: String,
    repos: Vec<String>,
    /// Some of its repos are cloned.
    cloned: bool,
    /// Which of them (a catalog is installed only with all it names: catalogs.rs).
    #[serde(skip)]
    cloned_repos: Vec<String>,
    size_bytes: u64,
    /// When it was last synced (Unix seconds), if downloaded.
    updated: Option<i64>,
}

#[cfg(test)]
impl Part {
    fn for_test(part: &str, repos: &[&str], cloned: &[&str]) -> Self {
        let own = |l: &[&str]| l.iter().map(|r| r.to_string()).collect::<Vec<_>>();
        Part { part: part.into(), label: part.into(), repos: own(repos), cloned: !cloned.is_empty(), cloned_repos: own(cloned), size_bytes: 0, updated: None }
    }
}

#[cfg(test)]
impl Jurisdiction {
    fn for_test(code: &str, parts: Vec<Part>) -> Self {
        Jurisdiction { code: code.into(), name: code.into(), kind: "state".into(), parts }
    }
}

#[derive(Serialize)]
struct Jurisdiction {
    code: String,
    name: String,
    kind: String,
    /// The current part first, then the archive. A jurisdiction whose current session
    /// has no repo yet has only the archive.
    parts: Vec<Part>,
}

/// When a cloned repo was last synced: the newest modification time of the .git files
/// (FETCH_HEAD / ORIG_HEAD / HEAD) that a clone or pull writes.
fn last_synced(repo: &Path) -> Option<i64> {
    ["FETCH_HEAD", "ORIG_HEAD", "HEAD"]
        .iter()
        .filter_map(|f| repo.join(".git").join(f).metadata().ok())
        .filter_map(|m| m.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .max()
}

fn part_label(part: &str, catalog_repos: &[&Value]) -> String {
    if part == "archive" {
        return "Earlier sessions".into();
    }
    if catalog_repos.iter().any(|r| r["status"] == "live") {
        return "All sessions, kept up to date".into();
    }
    let sessions: Vec<&str> = catalog_repos
        .iter()
        .filter_map(|r| r["sessions"].as_array())
        .flatten()
        .filter_map(|s| s.as_str())
        .collect();
    match sessions.as_slice() {
        [] => "Current session".into(),
        many => many.join(", "),
    }
}

/// Every jurisdiction in the catalog, split into its current and archive parts, with
/// what's on this computer.
#[tauri::command]
async fn library() -> Result<Vec<Jurisdiction>, String> {
    blocking(|| library_inner(false)).await
}

/// The same list with every folder's size. Measuring walks every file of every cloned repo
/// (30 s or more for big states on a slow disk), so `library` leaves sizes at 0 and the
/// window asks for them here afterwards.
#[tauri::command]
async fn library_sizes() -> Result<Vec<Jurisdiction>, String> {
    blocking(|| library_inner(true)).await
}

fn library_inner(sizes: bool) -> Result<Vec<Jurisdiction>, String> {
    let catalog: Value = serde_json::from_str(CATALOG).map_err(|e| e.to_string())?;
    let mut c = command(app_cli());
    c.args(["clone", "--list", "--json"]);
    if !sizes {
        c.arg("--no-sizes");
    }
    c.arg("--govbot-dir").arg(data_dir());
    let listed: Value = serde_json::from_str(&run_checked(c, "govbot clone --list")?)
        .map_err(|e| format!("reading govbot's list: {e}"))?;
    let repos_dir = PathBuf::from(listed["repos_dir"].as_str().unwrap_or_default());
    // Local state per repo, keyed by owner/name.
    let local: Vec<&Value> = listed["locales"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["repos"].as_array())
        .flatten()
        .collect();

    let mut out = Vec::new();
    for j in catalog["jurisdictions"].as_array().into_iter().flatten() {
        let code = j["code"].as_str().unwrap_or_default().to_string();
        let catalog_repos: Vec<&Value> = j["repos"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        let mut parts = Vec::new();
        for part in ["current", "archive"] {
            let mine: Vec<&Value> = catalog_repos
                .iter()
                .copied()
                .filter(|r| (r["status"] == "history" || r["status"] == "archive") == (part == "archive"))
                .collect();
            if mine.is_empty() {
                continue;
            }
            let repos: Vec<String> = mine.iter().filter_map(|r| r["repo"].as_str()).map(String::from).collect();
            let here: Vec<&&Value> = local
                .iter()
                .filter(|l| repos.iter().any(|r| l["repo"] == r.as_str()) && l["cloned"] == true)
                .collect();
            parts.push(Part {
                part: part.into(),
                label: part_label(part, &mine),
                cloned: !here.is_empty(),
                cloned_repos: here.iter().filter_map(|l| l["repo"].as_str()).map(String::from).collect(),
                size_bytes: here.iter().filter_map(|l| l["size_bytes"].as_u64()).sum(),
                updated: here
                    .iter()
                    .filter_map(|l| l["folder"].as_str())
                    .filter_map(|f| last_synced(&repos_dir.join(f)))
                    .max(),
                repos,
            });
        }
        out.push(Jurisdiction {
            name: j["name"].as_str().unwrap_or(&code).to_string(),
            kind: j["type"].as_str().unwrap_or("state").to_string(),
            parts,
            code,
        });
    }
    Ok(out)
}

#[derive(Clone, Serialize)]
struct Progress {
    code: String,
    line: String,
}

/// Run a govbot data command for one part of a jurisdiction (`spec`, e.g. `il:current`),
/// streaming its output lines to the window as `govbot-progress` events tagged `code`.
fn run_with_progress(app: &Host, args: &[&str], spec: &str, code: &str, job: Option<&Arc<jobs::Ctx>>) -> Result<String, String> {
    let mut c = command(app_cli()); // govbot-contract: callers
    c.args(args)
        .arg(spec)
        .arg("--govbot-dir")
        .arg(data_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("govbot: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    // A job can kill it; the loop below then ends at once.
    let held = jobs::hold(child);
    if let Some(j) = job {
        j.adopt(&held);
    }
    let app2 = app.clone();
    let code2 = code.to_string();
    let out_thread = std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(s) = stdout {
            for line in BufReader::new(s).lines().map_while(Result::ok) {
                let _ = app2.emit("govbot-progress", Progress { code: code2.clone(), line: line.clone() });
                all.push(line);
            }
        }
        all
    });
    let mut lines = Vec::new();
    if let Some(s) = stderr {
        // git's "Receiving objects: 12/400 (  3%)" redraws one line with `\r`, so read up to
        // either line end: split on `\n` alone, the window saw nothing until the download ended.
        let mut last_pct = None;
        for piece in progress_pieces(BufReader::new(s)) {
            let pct = git_percent(&piece);
            if pct.is_some() {
                if pct == last_pct {
                    continue; // thousands of redraws; pass on each new percentage only
                }
                last_pct = pct;
            }
            let _ = app.emit("govbot-progress", Progress { code: code.to_string(), line: piece.clone() });
            if let Some(j) = job {
                j.line(&piece);
            }
            if pct.is_none() {
                lines.push(piece);
            }
        }
    }
    lines.extend(out_thread.join().unwrap_or_default());
    let status = jobs::wait_held(&held).map_err(|e| e.to_string());
    if let Some(j) = job {
        j.release(&held);
        if j.cancelled() {
            return Err("cancelled".into());
        }
    }
    let status = status?;
    let text = lines.join("\n");
    // `govbot clone` exits 0 even when a repo fails, and says so in its summary.
    if !status.success() || text.contains("❌") {
        Err(explain_cli_error(&text))
    } else {
        Ok(text)
    }
}

/// The pieces of a stream split at `\n` or `\r`, empty ones dropped.
pub(crate) fn progress_pieces<R: BufRead>(mut r: R) -> impl Iterator<Item = String> {
    std::iter::from_fn(move || loop {
        let mut buf = Vec::new();
        let mut ended = false;
        loop {
            let avail = match r.fill_buf() {
                Ok(a) if !a.is_empty() => a,
                _ => {
                    ended = true;
                    break;
                }
            };
            if let Some(i) = avail.iter().position(|&b| b == b'\n' || b == b'\r') {
                buf.extend_from_slice(&avail[..i]);
                r.consume(i + 1);
                break;
            }
            let n = avail.len();
            buf.extend_from_slice(avail);
            r.consume(n);
        }
        let piece = String::from_utf8_lossy(&buf).trim().to_string();
        if !piece.is_empty() {
            return Some(piece);
        }
        if ended {
            return None;
        }
    })
}

/// The percentage in a git progress line ("Receiving objects: 12/400 (  3%)").
fn git_percent(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("Receiving objects:")?;
    let open = rest.find('(')?;
    rest[open + 1..].split('%').next()?.trim().parse().ok()
}

fn valid_code(code: &str) -> Result<(), String> {
    if !code.is_empty() && code.len() <= 8 && code.chars().all(|c| c.is_ascii_lowercase()) {
        Ok(())
    } else {
        Err(format!("{code:?} isn't a jurisdiction code"))
    }
}

/// `il:current` / `il:archive`: the CLI's way of naming one part of a jurisdiction.
fn spec(code: &str, part: &str) -> Result<String, String> {
    valid_code(code)?;
    match part {
        "current" | "archive" => Ok(format!("{code}:{part}")),
        _ => Err(format!("{part:?} isn't current or archive")),
    }
}

/// The Explorer's bill list for downloaded jurisdictions: `govbot query catalog`'s JSON,
/// passed through as text (megabytes for a big state; the window parses it once). The first
/// read of a state builds the CLI's index, which takes a few seconds; later reads are fast.
#[tauri::command]
async fn explorer_catalog(codes: Vec<String>) -> Result<String, String> {
    blocking(move || {
        for c in &codes {
            catalogs::reads_code(&[catalogs::EXPLORE], c)?;
        }
        read_catalog(&codes)
    })
    .await
}

/// `govbot query catalog` for these jurisdictions, as text. Shared by the bill list and the
/// map's overview (overview.rs).
fn read_catalog(codes: &[String]) -> Result<String, String> {
    if codes.is_empty() {
        return Err("no jurisdiction was asked for".into());
    }
    for code in codes {
        valid_code(code)?;
    }
    let mut c = command(app_cli());
    c.args(["query", "catalog", "--jurisdiction"])
        .arg(codes.join(","))
        .arg("--govbot-dir")
        .arg(data_dir())
        .arg("--tags-dir")
        .arg(workspace());
    let out = c.output().map_err(|e| format!("govbot: {e}"))?;
    if out.status.success() {
        String::from_utf8(out.stdout).map_err(|e| format!("reading govbot's bill list: {e}"))
    } else {
        Err(explain_cli_error(String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The words a person sees when govbot's own answer says it doesn't know the command or
/// flag the app just used: the govbot that came with this app is older than the app's page
/// (a release built from a commit before the command existed). Raw clap output ("error:
/// unrecognized subcommand 'issues' Usage: ...") means nothing to them. Anything else is
/// passed through as it was.
pub(crate) fn explain_cli_error(stderr: &str) -> String {
    if stderr.contains("unrecognized subcommand") || stderr.contains("unexpected argument") {
        "The govbot that came with this version of Govbot Desktop is too old for this. Update Govbot Desktop to the latest version and try again.".to_string()
    } else {
        stderr.to_string()
    }
}

/// A CLI command's stdout when it succeeds, its stderr when it doesn't (for JSON answers,
/// where run_checked's mixing of the two would spoil the JSON).
fn run_output(mut c: Command, what: &str) -> Result<String, String> {
    let out = c.output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        String::from_utf8(out.stdout).map_err(|e| format!("{what}: {e}"))
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let plain = explain_cli_error(err.trim());
        // An unrecognized command is explained whole; any other failure keeps its "what failed".
        if plain == err.trim() { Err(format!("{what} failed: {plain}")) } else { Err(plain) }
    }
}

/// Download one part of a jurisdiction, or update it if it's already here. A job: asking again
/// while it runs attaches to the same download.
#[tauri::command]
async fn download(app: Host, code: String, part: String, journey_id: Option<String>) -> Result<String, String> {
    blocking(move || download_job(&app, &code, &part, journey_id)).await
}

pub(crate) fn download_job(app: &Host, code: &str, part: &str, journey: Option<String>) -> Result<String, String> {
    // Chicago's council is one release file, not a git repo (catalogs/chi_data.rs).
    if code == "chi" && part == "current" {
        return catalogs::chi_data::download_job(app, journey);
    }
    let spec = spec(code, part)?;
    let name = catalog_name(code);
    let job = jobs::Spec {
        kind: "download",
        key: format!("download:{spec}"),
        title: format!("Downloading {name}"),
        tab: "settings",
        journey_id: journey,
        steps: vec!["Downloading", "Preparing the bill list", "Getting the list of officials"],
        retry: Some(jobs::Retry::Download { code: code.into(), part: part.into() }),
    };
    jobs::run(app, job, |ctx| {
        let done = run_with_progress(app, &["clone"], &spec, &spec, Some(ctx));
        if done.is_ok() {
            ctx.step(1);
            warm_catalog(app, code, &spec);
            ctx.step(2);
            // The people list needs the roster; a failure here must not fail the download.
            people::fetch_quietly(code);
            // Make its text searchable, in the background (see index_job.rs).
            index_job::start(app);
        }
        catalogs::forget_all();
        done
    })
}

/// A jurisdiction's name for a job title: the catalog's, else its code.
pub(crate) fn catalog_name(code: &str) -> String {
    serde_json::from_str::<Value>(CATALOG)
        .ok()
        .and_then(|c| c["jurisdictions"].as_array().and_then(|a| a.iter().find(|j| j["code"] == code).and_then(|j| j["name"].as_str().map(String::from))))
        .unwrap_or_else(|| code.to_uppercase())
}

/// Builds the CLI's bill list for a state right after it was downloaded, so the first time
/// the Explorer opens it the answer is already saved (a big state takes about 15 s to build
/// and under half a second to read back). Same arguments the Explorer uses, so it fills the
/// same cache. Best effort: a failure here must not fail the download, and the Explorer
/// would simply build it itself. It runs after any download (Update too); when the cache
/// key still matches it is cheap. `spec` (`il:current`) tags the progress line the way the
/// page's own progress lines are tagged, so the page shows it.
fn warm_catalog(app: &Host, code: &str, spec: &str) {
    let _ = app.emit(
        "govbot-progress",
        Progress { code: spec.to_string(), line: "Preparing the bill list for the Explorer…".into() },
    );
    let mut c = command(app_cli());
    c.args(["query", "catalog", "--jurisdiction"])
        .arg(code)
        .arg("--govbot-dir")
        .arg(data_dir())
        .arg("--tags-dir")
        .arg(workspace())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let failed = match c.output() {
        Ok(out) if out.status.success() => return,
        Ok(out) => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        Err(e) => e.to_string(),
    };
    connect::log("app", "catalog_warm_failed", json!({ "code": code, "error": failed }));
}

#[tauri::command]
async fn remove(app: Host, code: String, part: String, journey_id: Option<String>) -> Result<String, String> {
    blocking(move || remove_job(&app, &code, &part, journey_id)).await
}

pub(crate) fn remove_job(app: &Host, code: &str, part: &str, journey: Option<String>) -> Result<String, String> {
    let spec = spec(code, part)?;
    let job = jobs::Spec {
        kind: "remove",
        key: format!("remove:{spec}"),
        title: format!("Removing {}", catalog_name(code)),
        tab: "settings",
        journey_id: journey,
        steps: vec!["Deleting"],
        retry: Some(jobs::Retry::Remove { code: code.into(), part: part.into() }),
    };
    // `govbot delete` removes the state's search index too. A running index job may be reading
    // that state, and would write its index back: stop it for the delete (safe, see index_job.rs)
    // and start it again after, when it carries on with the others.
    index_job::kill();
    let done = jobs::run(app, job, |ctx| {
        let done = run_with_progress(app, &["delete"], &spec, &spec, Some(ctx));
        catalogs::forget_all();
        done
    });
    index_job::start(app);
    done
}

/// Makes govbot:// links open this copy of the app. The installers (.deb, .rpm, the Windows
/// installer, the macOS bundle) already declare the scheme from tauri.conf.json; this covers
/// the cases that have no installer: an AppImage, and a development build that sets
/// `GOVBOT_REGISTER_LINKS` (a debug build must not take over links by itself: the
/// registration points at that binary and nothing removes it).
fn register_link_scheme(app: &tauri::App) {
    #[cfg(any(target_os = "linux", windows))]
    {
        use tauri_plugin_deep_link::DeepLinkExt;
        let wanted = std::env::var_os("APPIMAGE").is_some() || std::env::var_os("GOVBOT_REGISTER_LINKS").is_some();
        if wanted && let Err(e) = app.deep_link().register_all() {
            eprintln!("couldn't register the govbot:// link scheme: {e}");
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = app;
}

/// Every command the window can call, listed once. Tauri's invoke handler and the web view's
/// dispatch (`web.rs`, the same UI in a browser) are both made from this list, so the two can't
/// drift: a command added here is reachable from both, unless it is put under `desktop_only`
/// (it needs the native window, e.g. a save dialog). Each web entry says whether the function is
/// `async` or `sync` and whether it takes the `Host` first (`host`) or not (`plain`); the
/// argument names are the function's own (the browser sends them in camelCase, as `invoke` does).
macro_rules! commands {
    (
        web: [ $( $kind:ident $takes:ident $($seg:ident)::+ ( $($arg:ident : $ty:ty),* ) ),* $(,)? ],
        desktop_only: [ $( $($dseg:ident)::+ ),* $(,)? ] $(,)?
    ) => {
        fn invoke_handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
            tauri::generate_handler![ $( $($seg)::+ , )* $( $($dseg)::+ ),* ]
        }

        /// Commands the browser can call.
        #[allow(dead_code)]
        pub(crate) const WEB_COMMANDS: &[&str] = &[ $( web::last_segment(stringify!($($seg)::+)) ),* ];
        /// Commands only the desktop window can call: the web view answers 403 for them.
        pub(crate) const DESKTOP_ONLY: &[&str] = &[ $( web::last_segment(stringify!($($dseg)::+)) ),* ];

        /// Run a web-callable command by name with the JSON arguments the window would send.
        /// `None`: no such web command.
        pub(crate) async fn dispatch(host: Host, cmd: &str, args: Value) -> Option<Result<Value, Value>> {
            $(
                if cmd == web::last_segment(stringify!($($seg)::+)) {
                    #[derive(serde::Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    #[allow(non_snake_case, dead_code)]
                    struct Args { $($arg: $ty),* }
                    let a: Args = match serde_json::from_value(args) {
                        Ok(a) => a,
                        Err(e) => return Some(Err(Value::String(format!("bad arguments for {cmd}: {e}")))),
                    };
                    let _ = &a;
                    return Some(commands!(@call $kind $takes ($($seg)::+) host a [$($arg),*]));
                }
            )*
            let _ = host;
            None
        }
    };
    (@call async host ($($p:tt)*) $h:ident $a:ident [$($arg:ident),*]) => {
        web::Reply::reply($($p)*($h.clone(), $($a.$arg),*).await)
    };
    (@call async plain ($($p:tt)*) $h:ident $a:ident [$($arg:ident),*]) => {
        web::Reply::reply($($p)*($($a.$arg),*).await)
    };
    // Sync commands run on a blocking thread, as Tauri runs them off the async workers.
    (@call sync host ($($p:tt)*) $h:ident $a:ident [$($arg:ident),*]) => {{
        let h = $h.clone();
        tauri::async_runtime::spawn_blocking(move || web::Reply::reply($($p)*(h, $($a.$arg),*)))
            .await
            .unwrap_or_else(|_| Err(Value::String("the command panicked".into())))
    }};
    (@call sync plain ($($p:tt)*) $h:ident $a:ident [$($arg:ident),*]) => {{
        tauri::async_runtime::spawn_blocking(move || web::Reply::reply($($p)*($($a.$arg),*)))
            .await
            .unwrap_or_else(|_| Err(Value::String("the command panicked".into())))
    }};
}

commands! {
    web: [
        async plain setup(),
        async host versions(),
        sync plain jobs::jobs_list(),
        sync plain jobs::job_cancel(id: String),
        sync host jobs::job_retry(id: String),
        async plain status(),
        sync plain workspace_info(),
        async host set_workspace(path: Option<String>),
        async plain connect_claude_code(),
        async plain disconnect_claude_code(),
        async plain connect_claude_desktop(),
        async plain disconnect_claude_desktop(),
        sync plain log_unhandled(client: String, detail: Value),
        sync plain log_app_event(event: String, detail: Value),
        async plain library(),
        async plain library_sizes(),
        async host download(code: String, part: String, journey_id: Option<String>),
        async host remove(code: String, part: String, journey_id: Option<String>),
        async plain explorer_catalog(codes: Vec<String>),
        async plain overview::explorer_overview(codes: Vec<String>),
        async plain query_bill::query_bill(state: String, session: String, bill: String),
        async plain people::people_roster(code: String),
        async plain people::fetch_roster(code: String),
        async plain politicians::locate_address(address: String),
        async plain politicians::locate_ward(state: String, lower: String, upper: String, cd: String, lat: f64, lon: f64),
        async host politicians::my_audit(state: String, lower: String, upper: String, cd: String, ward: Option<String>, tags: Vec<String>, journey_id: Option<String>, kept_only: Option<bool>),
        async host politicians::my_chamber_audit(state: String, chamber: String, tags: Vec<String>, journey_id: Option<String>, kept_only: Option<bool>),
        sync plain politicians::my_chamber_cancel(),
        async host politicians::my_tag(code: String, tags: Vec<String>, own: std::collections::HashMap<String, String>, journey_id: Option<String>),
        async plain politicians::my_issues(tags: Vec<String>, own: std::collections::HashMap<String, String>),
        async plain politicians::my_definitions(tags: Vec<String>),
        sync plain politicians::my_cancel(),
        async plain politicians::my_forget(saved: Vec<String>),
        async host catalogs::exec_orders::exec_orders(issues: Vec<String>, refresh: bool),
        async plain catalogs::catalogs_list(sizes: Option<bool>),
        async host catalogs::catalog_install(id: String),
        async host catalogs::catalog_update(id: String),
        async host catalogs::catalog_remove(id: String),
        async plain catalogs::catalog_query(dashboard: String, catalog: String, request: Value, issues: Option<Vec<String>>),
        async plain catalogs::dashboard_needs(dashboard: String, state: Option<String>),
        async plain dash_registry::dash_browse(),
        async host dash_registry::dash_add(id: String),
        async plain dashboards::dashboards_list(),
        sync plain dash_frame::dashboard_manifest(id: String),
        sync plain dashboards::dashboard_folder(id: String),
        async plain dashboards::dashboard_remove(id: String),
        async plain dashboards::dashboard_check(id: String),
        async plain improve_tagging::issue_presets(),
        async plain improve_tagging::issue_show(slug: String),
        sync plain improve_run::improve_available(),
        sync plain improve_run::improve_runs(),
        sync host improve_run::improve_start(slug: String, state: String, label: String),
        sync plain improve_run::improve_cancel(id: String),
        async host improve_run::improve_apply(slug: String, state: String),
        sync host improve_run::improve_discard(slug: String, state: String),
        async host catalogs::donors::donors(bioguide: String, chamber: String, state: String, refresh: bool, saved_only: Option<bool>),
        async host catalogs::donors::donors_all(members: Vec<catalogs::donors::Member>),
        async plain catalogs::donors::fec_key_status(),
        async plain catalogs::donors::fec_key_set(key: String),
        async plain index_job::index_status(),
        async host index_job::index_start(),
        async plain index_job::index_stop(),
        async host index_job::index_resume(),
    ],
    desktop_only: [
        // Opens the native save dialog on the computer running the app; the browser saves the
        // file itself (ExportButton.svelte).
        csv_export::export_csv,
        // The web view's own switch: only the person at the window turns it on or off.
        web::web_view_status,
        web::web_view_set,
        // A dashboard's page loads from the govbot-dash:// scheme into a sandboxed frame, which
        // only the window serves (dash_frame.rs); the browser shows the tab without its frame.
        dash_frame::dashboard_frame_url,
        // Opens a terminal running Claude Code on the computer running the app.
        dashboards::dashboard_build_with_claude_code,
    ],
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let launch = web::Launch::from_process();
    let mut context = tauri::generate_context!();
    // The web view serves the same embedded frontend the window loads: share it.
    let assets = web::share_assets(&mut context);
    if launch.headless {
        // No window, no GTK main loop: only the web view (a container's shape).
        web::run_headless(launch, context.package_info().version.to_string(), assets);
        return;
    }
    tauri::Builder::default()
        // First, so a second launch (Linux and Windows start one for every govbot:// link)
        // hands its link to this window and exits.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            // `govbot-desktop --serve` while the app is open: serve from this copy.
            web::second_launch(app, &args);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // Installed dashboards' files, for their sandboxed frames (dash_frame.rs). Off the main
        // thread: a read must never stall the window. Desktop only: the web view doesn't serve
        // this scheme, so a browser shows dashboard tabs without their frames (see web.rs).
        .plugin(dash_frame::navigation_guard())
        .plugin(dash_frame::frame_guard())
        .plugin(dash_frame::engine_guard(dash_frame::DEAD_PROXY.to_string(), tauri::is_dev()))
        .register_asynchronous_uri_scheme_protocol(dash_frame::SCHEME, |_ctx, req, responder| {
            std::thread::spawn(move || responder.respond(dash_frame::respond_when_switched(&workspace(), &req, cfg!(windows))));
        })
        .invoke_handler(invoke_handler())
        .setup(move |app| {
            dash_frame::engine_switches(app);
            register_link_scheme(app);
            fit_to_screen(app);
            dashboards::watch(Host::App(app.handle().clone()));
            web::at_launch(app.handle(), assets, &launch);
            Ok(())
        })
        .build(context)
        .expect("error while building Govbot Desktop")
        .run(|_app, event| {
            // Quitting stops the search index job (the next launch carries on, index_job.rs) and
            // any Improve run Claude Code is doing (improve_run.rs).
            if let tauri::RunEvent::Exit = event {
                index_job::kill();
                improve_run::stop_all();
            }
        });
}

/// The window's size and smallest size from tauri.conf.json, in logical pixels.
const WINDOW: (f64, f64) = (1040.0, 760.0);
const WINDOW_MIN: (f64, f64) = (760.0, 560.0);

/// Size and smallest size that fit a screen's usable area (logical pixels, the taskbar or
/// Dock left out). Windows opens a window at its set size even when that's taller than the
/// screen: on a 1920x1080 laptop at 150% the usable height is ~690, so Govbot's bottom edge
/// (and its resize handle) started off-screen. `None` when the window already fits.
fn fitted(work: (f64, f64)) -> Option<((f64, f64), (f64, f64))> {
    if WINDOW.0 <= work.0 && WINDOW.1 <= work.1 {
        return None;
    }
    let size = (WINDOW.0.min(work.0), WINDOW.1.min(work.1));
    let min = (WINDOW_MIN.0.min(size.0), WINDOW_MIN.1.min(size.1));
    Some((size, min))
}

/// Shrink the main window to its screen when it doesn't fit, and center it there.
fn fit_to_screen(app: &tauri::App) {
    use tauri::{LogicalSize, Manager};
    let Some(win) = app.get_webview_window("main") else { return };
    let Ok(Some(monitor)) = win.current_monitor() else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area().size;
    // set_size sizes the content; the title bar and borders come on top of it.
    let frame = match (win.outer_size(), win.inner_size()) {
        (Ok(o), Ok(i)) => (o.width.saturating_sub(i.width) as f64 / scale, o.height.saturating_sub(i.height) as f64 / scale),
        _ => (0.0, 0.0),
    };
    let Some((size, min)) = fitted((area.width as f64 / scale - frame.0, area.height as f64 / scale - frame.1)) else { return };
    let _ = win.set_min_size(Some(LogicalSize::new(min.0, min.1)));
    let _ = win.set_size(LogicalSize::new(size.0, size.1));
    let _ = win.center();
    connect::log("app", "window_fitted", json!({ "width": size.0, "height": size.1, "frame": [frame.0, frame.1] }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_too_big_for_the_screen_is_shrunk_to_fit_it() {
        assert_eq!(super::fitted((1920.0, 1040.0)), None, "a big screen keeps the set size");
        // 1920x1080 at 150%: 1280 x ~690 usable. Height shrinks, width stays.
        assert_eq!(super::fitted((1280.0, 690.0)), Some(((1040.0, 690.0), (760.0, 560.0))));
        // 1366x768 at 150%: ~910 x 480 usable. The smallest size shrinks too, or the
        // window couldn't be made to fit at all.
        assert_eq!(super::fitted((910.0, 480.0)), Some(((910.0, 480.0), (760.0, 480.0))));
    }

    #[test]
    fn the_fit_uses_the_window_size_set_in_tauri_conf() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let w = &conf["app"]["windows"][0];
        let n = |k: &str| w[k].as_f64().unwrap();
        assert_eq!(super::WINDOW, (n("width"), n("height")));
        assert_eq!(super::WINDOW_MIN, (n("minWidth"), n("minHeight")));
    }

    #[test]
    fn the_microsoft_store_claude_desktop_is_found_and_its_own_settings_folder_used() {
        let t = std::env::temp_dir().join(format!("govbot-msix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (local, roaming) = (t.join("Local"), t.join("Roaming"));
        std::fs::create_dir_all(&local).unwrap();
        assert_eq!(super::claude_store_package(&local), None);
        assert_eq!(super::windows_desktop_dir(&local, &roaming), roaming.join("Claude"), "the classic install");
        let pkg = local.join("Packages").join("Claude_pzs8sxrjxfjjc");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::create_dir_all(local.join("Packages").join("Microsoft.WindowsCalculator_8wekyb3d8bbwe")).unwrap();
        assert_eq!(super::claude_store_package(&local), Some(pkg.clone()));
        let store_dir = pkg.join("LocalCache").join("Roaming").join("Claude");
        assert_eq!(super::windows_desktop_dir(&local, &roaming), store_dir, "Store build only");
        // Both installed: the older installer's folder wins until the Store build has a config,
        // even once the Store build has made its folder.
        std::fs::create_dir_all(local.join("AnthropicClaude")).unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), roaming.join("Claude"));
        std::fs::create_dir_all(&store_dir).unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), roaming.join("Claude"), "an empty Store folder");
        let classic_cfg = roaming.join("Claude").join("claude_desktop_config.json");
        std::fs::create_dir_all(roaming.join("Claude")).unwrap();
        std::fs::write(&classic_cfg, "{}").unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), roaming.join("Claude"));
        // Both have a config: the one saved last.
        let store_cfg = store_dir.join("claude_desktop_config.json");
        std::fs::write(&store_cfg, "{}").unwrap();
        let at = |f: &std::path::Path, secs: u64| {
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options().write(true).open(f).unwrap().set_modified(t).unwrap();
        };
        at(&classic_cfg, 2_000_000_000);
        at(&store_cfg, 1_900_000_000);
        assert_eq!(super::windows_desktop_dir(&local, &roaming), roaming.join("Claude"), "classic saved last");
        at(&store_cfg, 2_100_000_000);
        assert_eq!(super::windows_desktop_dir(&local, &roaming), store_dir, "Store saved last");
        // Only the Store build has a config: it wins.
        std::fs::remove_file(&classic_cfg).unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), store_dir);
        let _ = std::fs::remove_dir_all(&t);
    }

    /// Current Store builds keep their settings in Claude-Data, named after the package in
    /// lower case; the old folder, even with a config Govbot wrote there, is no longer read.
    #[test]
    fn a_current_store_build_keeps_its_settings_in_claude_data() {
        let t = std::env::temp_dir().join(format!("govbot-claude-data-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (local, roaming) = (t.join("Local"), t.join("Roaming"));
        let pkg = local.join("Packages").join("Claude_pzs8sxrjxfjjc");
        let old = pkg.join("LocalCache").join("Roaming").join("Claude");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("claude_desktop_config.json"), "{}").unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), old, "an older Store build");
        let current = local.join("Claude-Data").join("claude_pzs8sxrjxfjjc");
        std::fs::create_dir_all(&current).unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), current, "before Claude has saved a config there");
        std::fs::write(current.join("claude_desktop_config.json"), "{}").unwrap();
        assert_eq!(super::windows_desktop_dir(&local, &roaming), current);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn download_progress_is_read_as_git_redraws_it() {
        let raw = "🔁 Syncing 1 repos\n\nReceiving objects: 1/400 (  0%)\rReceiving objects: 12/400 (  3%)\r\
                   Receiving objects: 400/400 (100%)... done.                    \n✅ il cloned\n";
        let pieces: Vec<String> = super::progress_pieces(raw.as_bytes()).collect();
        assert_eq!(pieces.len(), 5, "{pieces:?}");
        assert_eq!(pieces[2], "Receiving objects: 12/400 (  3%)");
        assert_eq!(super::git_percent(&pieces[2]), Some(3));
        assert_eq!(super::git_percent(&pieces[3]), Some(100));
        assert_eq!(super::git_percent("Receiving objects: 57..."), None, "no total yet");
        assert_eq!(super::git_percent("✅ il cloned"), None);
    }

    #[test]
    fn json_saved_with_a_byte_order_mark_is_read() {
        assert_eq!(super::without_bom("\u{FEFF}{}"), "{}");
        assert_eq!(super::without_bom("{}"), "{}");
    }

    #[test]
    fn an_old_govbot_is_explained_in_plain_words() {
        let clap = "error: unrecognized subcommand 'issues'\n\nUsage: govbot [COMMAND]";
        let plain = super::explain_cli_error(clap);
        assert!(plain.contains("Update Govbot Desktop") && !plain.contains("Usage"), "{plain}");
        assert!(super::explain_cli_error("error: unexpected argument '--define' found").contains("Update Govbot Desktop"));
        assert_eq!(super::explain_cli_error("No such repo"), "No such repo");
    }

    #[test]
    fn an_own_dev_build_is_not_replaced_by_an_older_release() {
        assert!(!super::newer_release("0.2.19", "0.2.0+dev"), "same major.minor: the dev build is newer code");
        assert!(super::newer_release("0.3.0", "0.2.0+dev"), "a higher major.minor replaces it");
        assert!(super::newer_release("0.2.19", "0.2.17"));
        assert!(super::newer_release("0.2.19", "0.2.17-nightly.202612051200.abc1234"));
        assert!(!super::newer_release("0.2.19", "0.2.19"));
        assert!(!super::newer_release("0.2.19", "junk"));
    }

    #[test]
    fn version_words_compare_on_their_numbers_only() {
        assert_eq!(super::core_version("0.2.19"), Some((0, 2, 19)));
        assert_eq!(super::core_version("0.2.19-nightly.202612051200.abc1234"), Some((0, 2, 19)));
        assert_eq!(super::core_version("0.1.0+dev"), Some((0, 1, 0)));
        assert_eq!(super::core_version("0.1"), None);
        assert_eq!(super::core_version("hello"), None);
        assert!(super::core_version("0.2.10") > super::core_version("0.2.9"), "numbers, not text");
    }

    use super::*;

    /// One test, because HOME is process-wide and the helpers read it on every call.
    #[test]
    fn desktop_config_and_install_in_a_fake_home() {
        let home = std::env::temp_dir().join(format!("govbot-desktop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: the only test in this binary, so nothing else reads the environment.
        unsafe {
            std::env::set_var("HOME", &home);
            // Windows keeps Claude Desktop's settings under these, not HOME.
            std::env::set_var("APPDATA", home.join("AppData").join("Roaming"));
            std::env::set_var("LOCALAPPDATA", home.join("AppData").join("Local"));
            std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
        }

        // A config the person already has: another server and an unrelated setting.
        let cfg = claude_desktop_config();
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(
            &cfg,
            r#"{"mcpServers":{"other":{"command":"x"}},"preferences":{"a":1}}"#,
        )
        .unwrap();

        edit_desktop_config(true).unwrap();
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(after["mcpServers"]["other"]["command"], "x", "other servers kept");
        assert_eq!(after["preferences"]["a"], 1, "other settings kept");
        assert_eq!(
            after["mcpServers"]["govbot"]["command"],
            installed_mcp().display().to_string()
        );
        assert_eq!(
            after["mcpServers"]["govbot"]["env"]["GOVBOT_BIN"],
            installed_cli().display().to_string()
        );
        let backups = std::fs::read_dir(cfg.parent().unwrap())
            .unwrap()
            .filter(|e| {
                e.as_ref().unwrap().file_name().to_string_lossy().contains("govbot-backup")
            })
            .count();
        assert!(backups >= 1, "a backup was written");
        assert!(read_desktop_config().unwrap()["mcpServers"]["govbot"].is_object());

        edit_desktop_config(false).unwrap();
        let removed: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(removed["mcpServers"].get("govbot").is_none());
        assert_eq!(removed["mcpServers"]["other"]["command"], "x");

        // ~/.govbot/bin: our own older copy is replaced; someone else's install is kept.
        let v1 = home.join("v1");
        let v2 = home.join("v2");
        std::fs::write(&v1, "one").unwrap();
        std::fs::write(&v2, "two").unwrap();
        assert!(install_file(&v1, "tool").unwrap(), "fresh install");
        assert!(install_file(&v2, "tool").unwrap(), "our older copy is updated");
        assert_eq!(std::fs::read_to_string(bin_dir().join("tool")).unwrap(), "two");
        std::fs::write(bin_dir().join("tool"), "nightly").unwrap();
        assert!(!install_file(&v1, "tool").unwrap(), "someone else's copy is kept");
        assert_eq!(std::fs::read_to_string(bin_dir().join("tool")).unwrap(), "nightly");

        // The CLI is replaced by a higher bundled release number even when it is not ours.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = |name: &str, said: &str| {
                let p = home.join(name);
                std::fs::write(&p, format!("#!/bin/sh\necho '{said}'\n")).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                p
            };
            let new = script("govbot-new", "govbot 0.2.5 (abc1234, 2026-12-05)");
            let same = script("govbot-same", "govbot 0.2.4+dev");
            let junk = script("govbot-junk", "hello");
            let dest = bin_dir().join("govbot");
            std::fs::write(&dest, "#!/bin/sh\necho 'govbot 0.2.4-nightly.202612041200.abc1234 (abc1234, 2026-12-04)'\n").unwrap();
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(!install_file(&same, "govbot").unwrap(), "an equal release number is kept (nightly and +dev ignored)");
            assert!(!install_file(&junk, "govbot").unwrap(), "a bundled copy that won't say its version never replaces");
            assert!(install_file(&new, "govbot").unwrap(), "a higher release replaces someone else's older CLI");
        }

        // The person's key order survives an edit; only our entry changes.
        std::fs::write(&cfg, r#"{"zeta":1,"mcpServers":{"other":{"command":"x"}},"alpha":2}"#).unwrap();
        edit_desktop_config(true).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        let (z, m, a) = (text.find("zeta").unwrap(), text.find("mcpServers").unwrap(), text.find("alpha").unwrap());
        assert!(z < m && m < a, "key order changed: {text}");
        edit_desktop_config(false).unwrap(); // leave govbot disconnected for the checks below

        // Only the newest five backups are kept.
        let dir = cfg.parent().unwrap();
        for stamp in 1..=8 {
            std::fs::write(dir.join(format!("claude_desktop_config.govbot-backup-{stamp}.json")), "{}").unwrap();
        }
        prune_backups(&cfg, 5);
        let left: Vec<String> = std::fs::read_dir(dir).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("govbot-backup-")).collect();
        assert_eq!(left.len(), 5, "{left:?}");
        assert!(!left.iter().any(|n| n.ends_with("-1.json")), "{left:?}");

        // The Connect state machine, for Claude Desktop (on a Mac, pretend the app is installed).
        if cfg!(target_os = "macos") {
            std::fs::create_dir_all(home.join("Applications/Claude.app")).unwrap();
        }
        if connect::desktop_installed() {
            use connect::ClientState as S;
            let ext = cfg.parent().unwrap().join("Claude Extensions/local.mcpb.chi-hack-night.govbot");
            let ext_settings = cfg.parent().unwrap().join("Claude Extensions Settings");
            std::fs::create_dir_all(&ext_settings).unwrap();
            let set_ext = |on: bool| {
                std::fs::create_dir_all(&ext).unwrap();
                std::fs::write(
                    ext_settings.join("local.mcpb.chi-hack-night.govbot.json"),
                    format!(r#"{{"isEnabled":{on}}}"#),
                )
                .unwrap();
            };
            assert_eq!(connect::claude_desktop().state, S::NotConnected);
            set_ext(true);
            assert_eq!(connect::claude_desktop().state, S::ConnectedViaExtension);
            set_ext(false);
            let off = connect::claude_desktop();
            assert_eq!(off.state, S::NotConnected);
            assert_eq!(off.warnings.len(), 1, "extension turned off is reported");
            // Our entry, but the program isn't installed in this fake home.
            edit_desktop_config(true).unwrap();
            assert!(matches!(connect::claude_desktop().state, S::Failing { .. }));
            // With the program there, the entry is fine while the app and the entry agree on a
            // folder; once the person picks another one, the card says Claude reads the old one.
            std::fs::create_dir_all(bin_dir()).unwrap();
            std::fs::write(installed_mcp(), "#!/bin/sh\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(installed_mcp(), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            if is_executable(&installed_mcp()) {
                let before = connect::claude_desktop().state;
                assert!(matches!(before, S::Connected | S::NeedsRestart), "{before:?}");
                let picked = folder::prepare(&home.join("elsewhere").display().to_string()).unwrap();
                folder::save(Some(&picked)).unwrap();
                assert_eq!(workspace(), picked, "the choice is what the app uses now");
                assert_eq!(data_dir(), picked.join("govbot_data"));
                assert_eq!(
                    connect::claude_desktop().state,
                    S::OtherFolder { folder: folder::shown(&folder::default_workspace()) }
                );
                // "Use this folder" rewrites the entry, and the card agrees again.
                edit_desktop_config(true).unwrap();
                let rewritten: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
                assert_eq!(rewritten["mcpServers"]["govbot"]["env"]["GOVBOT_WORKSPACE"], picked.display().to_string());
                assert!(matches!(connect::claude_desktop().state, S::Connected | S::NeedsRestart));
                // A broken settings file falls back to the default instead of failing.
                std::fs::write(home.join(".govbot/desktop-settings.json"), "{ not json").unwrap();
                assert_eq!(workspace(), folder::default_workspace());
                assert!(folder_info().warning.is_some());
                folder::save(None).unwrap();
                assert!(folder_info().is_default && folder_info().warning.is_none());
                let log = std::fs::read_to_string(home.join(".govbot/logs/desktop.log")).unwrap();
                assert!(log.contains("other_folder") && log.contains("workspace_setting_ignored"));
            }
            let _ = std::fs::remove_file(installed_mcp()); // the checks below want it missing
            // Someone else's "govbot", with the extension on too: replaceable, and a warning.
            set_ext(true);
            std::fs::write(&cfg, r#"{"mcpServers":{"govbot":{"command":"node","args":["/x/index.js"]}}}"#).unwrap();
            let other = connect::claude_desktop();
            assert_eq!(other.state, S::OtherSetup { command: "node /x/index.js".into() });
            assert_eq!(other.warnings.len(), 1, "two copies of govbot are reported");
            std::fs::remove_dir_all(&ext).unwrap();
            // Every state and warning was logged.
            let log = std::fs::read_to_string(home.join(".govbot/logs/desktop.log")).unwrap();
            for word in ["connected_via_extension", "not_connected", "failing", "other_setup", "warning"] {
                assert!(log.contains(word), "log mentions {word}");
            }
        }

        // The Connect state machine, for Claude Code (only where `claude` is installed).
        if find_claude().is_some() {
            use connect::ClientState as S;
            let cc = home.join(".claude.json");
            std::fs::write(&cc, "{}").unwrap();
            assert_eq!(connect::claude_code().state, S::NotConnected);
            std::fs::write(
                &cc,
                r#"{"mcpServers":{"govbot":{"command":"node","args":["dist/index.js"]}},
                   "projects":{"/work/x":{"mcpServers":{"govbot":{"command":"y"}}}}}"#,
            )
            .unwrap();
            let other = connect::claude_code();
            assert_eq!(other.state, S::OtherSetup { command: "node dist/index.js".into() });
            assert_eq!(other.warnings.len(), 1, "a project's own copy is reported");
            std::fs::write(&cc, format!(r#"{{"mcpServers":{{"govbot":{{"command":{:?}}}}}}}"#, installed_mcp().display().to_string())).unwrap();
            assert!(matches!(connect::claude_code().state, S::Failing { .. }), "our entry, program missing");
            std::fs::write(&cc, "{ not json").unwrap();
            assert!(matches!(connect::claude_code().state, S::Error { .. }));
        }

        // A config that isn't JSON is never overwritten.
        std::fs::write(&cfg, "{ not json").unwrap();
        assert!(edit_desktop_config(true).is_err());
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "{ not json");

        // Codes and parts are checked before they reach the CLI.
        assert_eq!(spec("il", "current").unwrap(), "il:current");
        assert_eq!(spec("il", "archive").unwrap(), "il:archive");
        assert!(spec("il", "all").is_err());
        assert!(spec("--govbot-dir", "current").is_err());
        assert!(spec("", "archive").is_err());

        // The Data section, run against the real CLI when it has been built.
        let cli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../actions/govbot/target/release/govbot");
        if cli.is_file() {
            std::fs::create_dir_all(bin_dir()).unwrap();
            std::fs::copy(&cli, installed_cli()).unwrap();
            let lib = tauri::async_runtime::block_on(library()).unwrap();
            let find = |c: &str| lib.iter().find(|j| j.code == c).unwrap();
            let parts = |c: &str| find(c).parts.iter().map(|p| p.part.clone()).collect::<Vec<_>>();
            assert_eq!(parts("il"), ["current", "archive"]);
            // DC became a session pair (#495): its current session, and the history copy it moved from.
            assert_eq!(parts("dc"), ["current", "archive"]);
            // A state between sessions (only finished ones published).
            assert_eq!(parts("de"), ["archive"]);
            assert_eq!(find("dc").parts[0].label, "26");
            assert_eq!(find("il").parts[1].label, "Earlier sessions");
            assert!(lib.iter().all(|j| j.parts.iter().all(|p| !p.cloned)));
        }

        let _ = std::fs::remove_dir_all(&home);
    }
}
