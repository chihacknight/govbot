//! Making downloaded bills searchable: the app runs `govbot index bills` in the background.
//!
//! The index job is the CLI's (actions/govbot/src/index/): it builds each downloaded repo's
//! keyword index (minutes), then its meaning index (about an hour for a big state), skips what
//! is already built, holds a lock so only one build runs per folder, and can be killed at any
//! moment: the next run carries on. This file only decides when it runs:
//!
//! - **When:** at launch (the window asks once setup is done) and after every download, unless
//!   the person pressed Stop. Stop is remembered (`index_paused` in desktop-settings.json)
//!   until they press Resume. A download that lands while a build runs asks for one more run
//!   when it ends, since the running build listed the repos when it started.
//! - **How:** its own process, never inside a download (a failure here never fails one), at
//!   low priority from its first instruction: started through `nice -n 10` on Mac and Linux,
//!   so every thread it starts inherits it; a below-normal priority class on Windows. The model uses every core, but only what other programs leave.
//! - **Stopping:** Stop, quitting the app, or picking another folder kills it. That is safe
//!   (the CLI writes whole files and marks vectors done only once they are on disk).
//!
//! What the window shows comes from `govbot index status` (each repo's index, and the last
//! run read back from the CLI's event log) plus what only the app knows: whether it is
//! running the job, whether the person paused it, and the job's latest progress line.

use crate::{app_cli, command, connect, data_dir, folder};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const PAUSED: &str = "index_paused";

#[derive(Default)]
struct State {
    /// The job this app started, while it runs.
    child: Option<Child>,
    /// Run once more when the current job ends (a download landed meanwhile).
    again: bool,
    /// The job's latest progress line ("il-legislation vectors: 1200 of 314275 (0%), …").
    line: String,
    /// The last lines of a job that failed, until the next one starts.
    failed: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State { child: None, again: false, line: String::new(), failed: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the person pressed Stop (and not Resume since).
pub fn paused() -> bool {
    folder::setting(PAUSED) == Some(json!(true))
}

/// Anything downloaded in the current folder: no repos, nothing to index.
fn anything_downloaded() -> bool {
    std::fs::read_dir(data_dir().join("repos"))
        .map(|mut d| d.any(|e| e.is_ok_and(|e| e.path().is_dir())))
        .unwrap_or(false)
}

/// Start indexing the current folder, unless the person paused it or nothing is downloaded.
/// If this app's job is already running, it runs once more when it ends.
pub fn start(app: &AppHandle) {
    if paused() || !anything_downloaded() {
        return;
    }
    let mut s = state();
    if s.child.is_some() {
        s.again = true;
        return;
    }
    spawn(app, &mut s);
}

fn spawn(app: &AppHandle, s: &mut State) {
    // Low priority from the start, through `nice` (Mac, Linux): it sets the priority and then
    // becomes govbot, so every thread govbot starts inherits it and the pid is govbot's. Setting
    // it afterwards (renice) reached only the main thread on Linux, where priority is per thread.
    #[cfg(unix)]
    let mut c = {
        let mut c = command("nice");
        c.args(["-n", "10"]).arg(app_cli());
        c
    };
    #[cfg(not(unix))]
    let mut c = command(app_cli());
    c.args(["index", "bills", "--govbot-dir"])
        .arg(data_dir())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        c.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => {
            s.failed = Some(format!("govbot didn't start: {e}"));
            connect::log("app", "index_failed", json!({ "error": e.to_string() }));
            return;
        }
    };
    let pid = child.id();
    connect::log("app", "index_started", json!({ "pid": pid, "folder": data_dir().display().to_string() }));
    let stderr = child.stderr.take();
    s.child = Some(child);
    s.again = false;
    s.failed = None;
    s.line = "Starting…".into();

    // Progress lines, for the window and for a failure's message.
    let lines = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let tail = lines.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let Some(err) = stderr else { return };
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            let line = line.trim().to_string();
            if line.is_empty() {
                continue;
            }
            state().line = line.clone();
            let _ = app2.emit("index-progress", json!({ "line": line }));
            let mut t = tail.lock().unwrap_or_else(|e| e.into_inner());
            t.push(line);
            if t.len() > 5 {
                t.remove(0);
            }
        }
    });

    // Wait for it to end without holding the lock, so Stop can kill it meanwhile.
    let app3 = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let mut s = state();
        let Some(child) = s.child.as_mut().filter(|c| c.id() == pid) else { return }; // stopped
        let Ok(Some(status)) = child.try_wait() else { continue };
        s.child = None;
        s.line.clear();
        if status.success() {
            connect::log("app", "index_finished", json!({ "pid": pid }));
        } else {
            std::thread::sleep(Duration::from_millis(100)); // let the reader take the last lines
            let last = lines.lock().unwrap_or_else(|e| e.into_inner()).join("\n");
            connect::log("app", "index_failed", json!({ "pid": pid, "status": status.to_string(), "last": last }));
            s.failed = Some(if last.is_empty() { format!("govbot index bills stopped ({status})") } else { last });
        }
        let _ = app3.emit("index-finished", json!({ "ok": status.success() }));
        if s.again && !paused() && anything_downloaded() {
            spawn(&app3, &mut s);
        }
        return;
    });
}

/// Kill this app's job, if it runs (Stop, quitting, another folder). Safe at any moment.
pub fn kill() {
    let mut s = state();
    s.again = false;
    s.line.clear();
    if let Some(mut child) = s.child.take() {
        let _ = child.kill();
        let _ = child.wait();
        connect::log("app", "index_stopped", json!({ "pid": child.id() }));
    }
}

/// The folder changed: stop the old folder's job and index the new one.
pub fn restart(app: &AppHandle) {
    kill();
    start(app);
}

#[derive(Serialize)]
pub struct IndexStatus {
    /// `govbot index status`: `{running, last_run, repos: [{repo, jurisdiction, bills}]}`,
    /// or null when it couldn't be read (`error` says why).
    cli: Value,
    /// This app is running the job now.
    app_running: bool,
    /// The person pressed Stop.
    paused: bool,
    /// The job's latest progress line, while this app runs it.
    line: String,
    /// The end of the last job's output, when it failed.
    failed: Option<String>,
    error: Option<String>,
}

fn status_now() -> IndexStatus {
    let mut c = command(app_cli());
    c.args(["index", "status", "--govbot-dir"]).arg(data_dir());
    let (cli, error) = match crate::run_output(c, "govbot index status") {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(v) => (v, None),
            Err(e) => (Value::Null, Some(format!("reading govbot index status: {e}"))),
        },
        Err(e) => (Value::Null, Some(e)),
    };
    let s = state();
    IndexStatus { cli, app_running: s.child.is_some(), paused: paused(), line: s.line.clone(), failed: s.failed.clone(), error }
}

/// What the Data section shows about search.
#[tauri::command]
pub async fn index_status() -> IndexStatus {
    crate::blocking(status_now).await
}

/// Index whatever isn't yet, unless paused: the window calls it once setup is done.
#[tauri::command]
pub async fn index_start(app: AppHandle) {
    crate::blocking(move || start(&app)).await
}

/// Stop, and stay stopped (also across launches) until Resume.
#[tauri::command]
pub async fn index_stop() -> Result<(), String> {
    crate::blocking(|| {
        folder::set_setting(PAUSED, Some(json!(true)))?;
        kill();
        Ok(())
    })
    .await
}

/// Resume: forget Stop and carry on where it stopped.
#[tauri::command]
pub async fn index_resume(app: AppHandle) -> Result<(), String> {
    crate::blocking(move || {
        folder::set_setting(PAUSED, None)?;
        state().failed = None;
        start(&app);
        Ok(())
    })
    .await
}
