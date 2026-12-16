//! The Connect section's state machine: every situation Govbot can find a Claude client in,
//! detected from the outside, and a log of each one.
//!
//! Each client is always in exactly one [`ClientState`]. The window turns every state into
//! a status, a note and the actions that make sense (README, "Connect states"). Things that
//! aren't a state of their own but that the person should know about (a second copy of
//! govbot somewhere, a health check we couldn't read) ride along as `warnings`.
//!
//! Everything found, and every connect / disconnect, is appended to
//! `~/.govbot/logs/desktop.log` (one JSON object per line), so a situation the app doesn't
//! handle yet is at least on record. A state is logged when it changes; warnings and
//! errors are logged every time they're seen.
//!
//! Known gaps, logged but not acted on:
//! - Claude Code project-scope registrations live in each project's `.mcp.json`, which the
//!   app can't see. Local-scope ones (in `~/.claude.json` under `projects`) are reported.
//! - Whether Claude Desktop actually loaded the server is only inferred (restart check).

use crate::{
    claude_desktop_config, command, folder, find_claude, home, installed_mcp, is_executable,
    read_desktop_config, SERVER_NAME,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Where a Claude client stands with govbot.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ClientState {
    /// The client isn't on this computer.
    NotInstalled,
    /// Installed; govbot isn't set up in it.
    NotConnected,
    /// Set up by this app, and (Claude Code) its health check passed.
    Connected,
    /// Claude Desktop already has govbot through its extension (.mcpb), turned on.
    ConnectedViaExtension,
    /// Claude Desktop: set up after Claude was opened, so it won't load until a restart.
    NeedsRestart,
    /// Set up by this app and working, but it reads a different folder than the one the
    /// app is pointed at (the person changed folders since). `folder` is where Claude
    /// is looking, with `~` for home.
    OtherFolder { folder: String },
    /// Set up by this app but not working: the program is missing, or Claude Code's
    /// health check failed.
    Failing { issue: String },
    /// A "govbot" entry exists that this app didn't write (an older manual setup, a
    /// development copy…). Connecting replaces it.
    OtherSetup { command: String },
    /// The state couldn't be read (a config that isn't JSON, `claude` crashing…).
    Error { message: String },
}

#[derive(Serialize, Clone, Debug)]
pub struct Client {
    #[serde(flatten)]
    pub state: ClientState,
    pub warnings: Vec<String>,
}

impl Client {
    fn new(state: ClientState) -> Self {
        Client { state, warnings: Vec::new() }
    }
}

// ---------------------------------------------------------------------------
// Log
// ---------------------------------------------------------------------------

fn log_path() -> PathBuf {
    home().join(".govbot").join("logs").join("desktop.log")
}

/// Append one event to the log. Never fails the caller: a log we can't write is skipped.
pub fn log(client: &str, event: &str, detail: Value) {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = json!({ "ts": ts, "client": client, "event": event, "detail": detail });
    let path = log_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

static LAST: Mutex<Option<HashMap<String, ClientState>>> = Mutex::new(None);

/// Log a detected state when it differs from the last one seen, plus any warnings and errors.
fn record(client: &str, found: &Client) {
    let changed = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let map = last.get_or_insert_with(HashMap::new);
        map.insert(client.to_string(), found.state.clone()).as_ref() != Some(&found.state)
    };
    if changed || matches!(found.state, ClientState::Error { .. }) {
        log(client, "state", serde_json::to_value(&found.state).unwrap_or(Value::Null));
    }
    for w in &found.warnings {
        log(client, "warning", json!(w));
    }
}

// ---------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------

pub fn claude_code_config() -> Result<Value, String> {
    let path = home().join(".claude.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(crate::without_bom(&text))
            .map_err(|e| format!("{} couldn't be read: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn entry_command(entry: &Value) -> String {
    let mut parts = vec![entry["command"].as_str().unwrap_or("").to_string()];
    parts.extend(
        entry["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).map(String::from),
    );
    parts.join(" ").trim().to_string()
}

/// Claude Code has this app's Govbot set up (user scope), from its config alone: no health
/// check, so it answers at once.
pub fn claude_code_has_ours() -> bool {
    claude_code_config().is_ok_and(|c| is_ours(&c["mcpServers"][SERVER_NAME]))
}

fn is_ours(entry: &Value) -> bool {
    entry["command"].as_str() == Some(installed_mcp().to_string_lossy().as_ref())
}

/// The folder one of our entries reads: its `GOVBOT_WORKSPACE`, else the MCP server's
/// own default (`~/govbot-workspace`), which is what an entry without one gets.
fn entry_folder(entry: &Value, default: &Path) -> PathBuf {
    match entry["env"]["GOVBOT_WORKSPACE"].as_str() {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => default.to_path_buf(),
    }
}

/// `Some(where Claude is looking)` when one of our entries reads a folder other than `chosen`.
fn other_folder(entry: &Value, chosen: &Path) -> Option<String> {
    other_folder_in(entry, chosen, &folder::default_workspace())
}

fn other_folder_in(entry: &Value, chosen: &Path, default: &Path) -> Option<String> {
    let theirs = entry_folder(entry, default);
    (!folder::same_folder(&theirs, chosen)).then(|| folder::shown(&theirs))
}

/// Run a command with a deadline; `None` on timeout (the process is killed).
pub fn output_within(mut c: std::process::Command, limit: Duration) -> std::io::Result<Option<std::process::Output>> {
    use std::process::Stdio;
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            return child.wait_with_output().map(Some);
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Read Claude Code's own health check for govbot: `Status: ✔ Connected` or
/// `Status: ✘ Failed to connect` with an `Issue:` line. Anything else is unknown.
pub fn parse_health(text: &str) -> Result<(), String> {
    let line = |key: &str| {
        text.lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
    };
    match line("Status:") {
        Some(s) if s.contains("Connected") && !s.contains("Failed") => Ok(()),
        Some(s) if s.contains("Failed") => Err(line("Issue:").unwrap_or(s)),
        Some(s) => Err(format!("unknown status: {s}")),
        None => Err("unknown status: no Status line".into()),
    }
}

pub fn claude_code() -> Client {
    let found = detect_claude_code();
    record("claude_code", &found);
    found
}

fn detect_claude_code() -> Client {
    let Some(claude) = find_claude() else {
        return Client::new(ClientState::NotInstalled);
    };
    let config = match claude_code_config() {
        Ok(c) => c,
        Err(message) => return Client::new(ClientState::Error { message }),
    };
    let mut warnings = Vec::new();
    // A local-scope copy wins over ours inside that project.
    for (project, p) in config["projects"].as_object().into_iter().flatten() {
        if p["mcpServers"][SERVER_NAME].is_object() {
            warnings.push(format!(
                "Govbot is also set up separately for the project {project}; Claude Code uses that copy there."
            ));
        }
    }
    let entry = &config["mcpServers"][SERVER_NAME];
    let state = if !entry.is_object() {
        ClientState::NotConnected
    } else if !is_ours(entry) {
        ClientState::OtherSetup { command: entry_command(entry) }
    } else if !is_executable(&installed_mcp()) {
        ClientState::Failing { issue: format!("{} is missing", installed_mcp().display()) }
    } else if let Some(folder) = other_folder(entry, &folder::workspace()) {
        ClientState::OtherFolder { folder }
    } else {
        // Claude Code starts the server to check it, so give it a moment.
        let mut c = command(&claude);
        c.args(["mcp", "get", SERVER_NAME]).current_dir(home());
        match output_within(c, Duration::from_secs(30)) {
            Err(e) => ClientState::Error { message: format!("Couldn't run claude: {e}") },
            Ok(None) => {
                warnings.push("Claude Code's health check didn't finish in 30 seconds.".into());
                ClientState::Connected
            }
            Ok(Some(out)) => match parse_health(&String::from_utf8_lossy(&out.stdout)) {
                Ok(()) => ClientState::Connected,
                Err(issue) if issue.starts_with("unknown status") => {
                    warnings.push(format!("Claude Code's health check said something new ({issue})."));
                    ClientState::Connected
                }
                Err(issue) => ClientState::Failing { issue },
            },
        }
    };
    Client { state, warnings }
}

// ---------------------------------------------------------------------------
// Claude Desktop
// ---------------------------------------------------------------------------

fn desktop_dir() -> PathBuf {
    claude_desktop_config().parent().map(Path::to_path_buf).unwrap_or_default()
}

/// The govbot extension (.mcpb) Claude Desktop installed, if any: `Some(true)` when it's
/// turned on.
fn extension_enabled() -> Option<bool> {
    let entries = std::fs::read_dir(desktop_dir().join("Claude Extensions")).ok()?;
    let id = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .find(|n| n.ends_with(".govbot"))?;
    let settings = desktop_dir().join("Claude Extensions Settings").join(format!("{id}.json"));
    let on = std::fs::read_to_string(settings)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| v["isEnabled"] != json!(false))
        .unwrap_or(true);
    Some(on)
}

/// Touched whenever this app adds govbot to Claude Desktop's config, so "set up after
/// Claude was opened" compares against our write, not Claude's own config edits.
pub fn desktop_marker() -> PathBuf {
    home().join(".govbot").join(".claude-desktop-connected")
}

/// `[[dd-]hh:]mm:ss`, as `ps -o etime` prints it, in seconds.
#[cfg(any(target_os = "macos", test))]
pub fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = match s.trim().split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s.trim()),
    };
    let mut secs = 0;
    for part in rest.split(':') {
        secs = secs * 60 + part.parse::<u64>().ok()?;
    }
    Some(days * 86400 + secs)
}

/// When the running Claude Desktop started, if it's running. Mac only: on Windows and
/// Linux this returns None, so a fresh connect shows as `connected` and the card's note
/// asks for a restart instead (a known gap, see the README).
#[cfg(not(target_os = "macos"))]
fn desktop_started() -> Option<SystemTime> {
    None
}

#[cfg(target_os = "macos")]
fn desktop_started() -> Option<SystemTime> {
    let out = command("pgrep").args(["-x", "Claude"]).output().ok()?;
    let pid = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    let out = command("ps").args(["-o", "etime=", "-p", &pid]).output().ok()?;
    let elapsed = parse_etime(&String::from_utf8_lossy(&out.stdout))?;
    SystemTime::now().checked_sub(Duration::from_secs(elapsed))
}

/// Whether Claude Desktop is on this computer. Mac: the app. Windows: the installer's
/// folder in %LOCALAPPDATA%, or the Microsoft Store build's package. Either, and Linux
/// (official beta, no fixed install path): its settings folder.
pub fn desktop_installed() -> bool {
    let app = if cfg!(target_os = "macos") {
        Path::new("/Applications/Claude.app").exists()
            || home().join("Applications/Claude.app").exists()
    } else if cfg!(windows) {
        let local = crate::local_app_data();
        local.join("AnthropicClaude").exists() || crate::claude_store_package(&local).is_some()
    } else {
        false
    };
    app || (!cfg!(target_os = "macos") && desktop_dir().is_dir())
}

pub fn claude_desktop() -> Client {
    let found = detect_claude_desktop();
    record("claude_desktop", &found);
    found
}

fn detect_claude_desktop() -> Client {
    if !desktop_installed() {
        return Client::new(ClientState::NotInstalled);
    }
    let config = match read_desktop_config() {
        Ok(c) => c,
        Err(message) => return Client::new(ClientState::Error { message }),
    };
    let entry = config.get("mcpServers").and_then(|s| s.get(SERVER_NAME)).cloned();
    let extension = extension_enabled();
    let mut warnings = Vec::new();
    let state = match entry {
        None => match extension {
            Some(true) => ClientState::ConnectedViaExtension,
            Some(false) => {
                warnings.push(
                    "The Govbot extension is installed in Claude Desktop but turned off.".into(),
                );
                ClientState::NotConnected
            }
            None => ClientState::NotConnected,
        },
        Some(entry) => {
            if extension == Some(true) {
                warnings.push(
                    "Govbot is also installed as a Claude Desktop extension, so its tools show up twice. Remove one of them.".into(),
                );
            }
            if !is_ours(&entry) {
                ClientState::OtherSetup { command: entry_command(&entry) }
            } else if !is_executable(&installed_mcp()) {
                ClientState::Failing { issue: format!("{} is missing", installed_mcp().display()) }
            } else if let Some(folder) = other_folder(&entry, &folder::workspace()) {
                ClientState::OtherFolder { folder }
            } else {
                let wrote = desktop_marker().metadata().and_then(|m| m.modified()).ok();
                match (wrote, desktop_started()) {
                    (Some(w), Some(s)) if w > s => ClientState::NeedsRestart,
                    _ => ClientState::Connected,
                }
            }
        }
    };
    Client { state, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_lines() {
        assert_eq!(parse_health("govbot:\n  Status: ✔ Connected\n"), Ok(()));
        assert_eq!(
            parse_health("  Status: ✘ Failed to connect\n  Issue: ENOENT: no such file\n"),
            Err("ENOENT: no such file".into())
        );
        assert!(parse_health("  Status: ⏳ Pending\n").unwrap_err().starts_with("unknown status"));
        assert!(parse_health("nothing").unwrap_err().starts_with("unknown status"));
    }

    #[test]
    fn which_folder_claude_reads() {
        // Explicit folders, not the environment: the other test changes HOME.
        let base = std::env::temp_dir();
        let (chosen, default) = (base.join("chosen"), base.join("default"));
        let in_ = |entry: &Value, c: &Path| other_folder_in(entry, c, &default);
        let with = |env: Value| json!({ "command": "x", "env": env });
        // Same folder, however it's spelled.
        let respelled = base.join("chosen").join("");
        assert_eq!(in_(&with(json!({ "GOVBOT_WORKSPACE": respelled })), &chosen), None);
        // Another folder: reported.
        assert!(in_(&with(json!({ "GOVBOT_WORKSPACE": base.join("else") })), &chosen).is_some());
        // No env, or an empty one, means the MCP server's default folder.
        for entry in [json!({ "command": "x" }), with(json!({})), with(json!({ "GOVBOT_WORKSPACE": "" }))] {
            assert_eq!(in_(&entry, &default), None, "{entry}");
            assert!(in_(&entry, &chosen).is_some(), "{entry}");
        }
        // The state serializes the way the window's `view()` expects.
        let v = serde_json::to_value(Client::new(ClientState::OtherFolder { folder: "~/x".into() })).unwrap();
        assert_eq!(v["state"], "other_folder");
        assert_eq!(v["folder"], "~/x");
    }

    #[test]
    fn elapsed_times() {
        assert_eq!(parse_etime("05:07"), Some(307));
        assert_eq!(parse_etime(" 01:00:00\n"), Some(3600));
        assert_eq!(parse_etime("2-00:00:10"), Some(2 * 86400 + 10));
        assert_eq!(parse_etime("x"), None);
    }
}
