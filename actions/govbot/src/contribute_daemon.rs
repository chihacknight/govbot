//! `govbot contribute run --daemon` and `govbot contribute status`.
//!
//! The daemon is a plain loop, so systemd, launchd or Desktop can own the process: fetch and
//! verify the work list, run the next delegated job that is due (each at most once every
//! `--every-hours`), sleep `--poll-minutes`, repeat. A failure never ends the loop; a failed job
//! is retried after an hour. Everything it does goes to `<home>/events.jsonl`, which `status`
//! reads, so a volunteer can see what ran on their machine.
//!
//! Files in `<home>`: `daemon.lock` (held by the daemon and by `run --once`, so only one of them
//! runs per home), `daemon-state.json` (last run and last attempt per job, replaced atomically;
//! a damaged one is moved aside and the daemon starts fresh), `events.jsonl`,
//! `runs/<job>-<time>/` (the last `KEEP_RUNS` per job: `scrape.log`, `result.tgz`, `summary.json`;
//! a result still waiting to be sent is never pruned).
//!
//! Stopping: SIGTERM ends the process at once. That is safe: the state file is only ever
//! replaced whole, a half-finished run is just not recorded, and the next start removes a
//! leftover `govbot-contrib-<home>-*` container and any `runs/*/work/` scrape folder.

use crate::contribute::{pick_job, run_job, submit_run, WorkerConfig};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Run folders kept per job (each holds a log and a small result tarball).
pub const KEEP_RUNS: usize = 5;
/// How long to wait before trying a job again after it failed.
pub fn retry_after() -> ChronoDuration {
    ChronoDuration::hours(1)
}

pub struct Schedule {
    pub every: ChronoDuration,
    pub poll: Duration,
    pub max_runs: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct JobState {
    /// The last run that produced a result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok: Option<DateTime<Utc>>,
    /// The last time it was tried, whatever happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DaemonState {
    pub jobs: BTreeMap<String, JobState>,
}

impl DaemonState {
    fn path(home: &Path) -> std::path::PathBuf {
        home.join("daemon-state.json")
    }

    pub fn load(home: &Path) -> Result<Self> {
        match fs::read(Self::path(home)) {
            Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} is damaged", Self::path(home).display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// The daemon's load: a damaged file (say, emptied by a power loss) is moved aside to
    /// `daemon-state.json.damaged` and logged, and the daemon starts fresh. It is only scheduling
    /// state, so failing closed would protect nothing and the service would restart forever.
    pub fn load_or_reset(home: &Path) -> Self {
        match Self::load(home) {
            Ok(s) => s,
            Err(e) => {
                let aside = home.join("daemon-state.json.damaged");
                let moved = fs::rename(Self::path(home), &aside);
                event(home, "error", serde_json::json!({
                    "stage": "state", "error": format!("{e:#}"),
                    "moved_to": moved.is_ok().then(|| aside.display().to_string()),
                }));
                Self::default()
            }
        }
    }

    /// Replace the file whole: write, fsync, rename (and fsync the folder where that exists).
    pub fn save(&self, home: &Path) -> Result<()> {
        let tmp = home.join(".daemon-state.json.tmp");
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(self)?)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, Self::path(home))?;
        #[cfg(unix)]
        if let Ok(d) = fs::File::open(home) {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// Save, logging a failure (a full disk, say) as an event instead of ending the daemon.
    fn save_logged(&self, home: &Path) {
        if let Err(e) = self.save(home) {
            event(home, "error", serde_json::json!({ "stage": "save state", "error": format!("{e:#}") }));
        }
    }
}

/// Is this job due? Never run: yes. Last attempt failed: after `retry_after`. Else after `every`.
/// A time in the future (the clock was ahead when it was recorded: a restored VM snapshot, a bad
/// clock before NTP) counts as long ago, so a job is never stopped until real time catches up.
pub fn is_due(s: Option<&JobState>, every: ChronoDuration, now: DateTime<Utc>) -> bool {
    let Some(s) = s else { return true };
    let waited = |t: DateTime<Utc>, d: ChronoDuration| t > now || now - t >= d;
    let ok_due = s.last_ok.map(|t| waited(t, every)).unwrap_or(true);
    let retry_due = s.last_attempt.map(|t| waited(t, retry_after())).unwrap_or(true);
    // A job that ran fine recently is not due; one that failed waits out the retry delay.
    ok_due && (s.last_attempt <= s.last_ok || retry_due)
}

/// Append one event line to `<home>/events.jsonl` and echo it to stderr.
pub fn event(home: &Path, kind: &str, fields: serde_json::Value) {
    let line = append_event(home, kind, fields);
    // On a terminal, show it; as a service, events.jsonl is the record (the journal or launchd
    // log then holds only real errors, and doesn't grow with every poll).
    if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        eprintln!("{line}");
    }
}

/// Append `{"at", "event": kind, ...fields}` to `<dir>/events.jsonl` and return the line. Past
/// [`EVENTS_MAX_BYTES`] the file moves to `events.jsonl.1` first. Best effort: an event that
/// can't be written (a full disk) is dropped, never an error. Also used by `govbot index`.
pub fn append_event(dir: &Path, kind: &str, fields: serde_json::Value) -> String {
    let mut v = serde_json::json!({ "at": Utc::now(), "event": kind });
    if let (Some(o), Some(f)) = (v.as_object_mut(), fields.as_object()) {
        o.extend(f.clone());
    }
    let line = v.to_string();
    let path = dir.join("events.jsonl");
    if fs::metadata(&path).is_ok_and(|m| m.len() > EVENTS_MAX_BYTES) {
        let _ = fs::rename(&path, dir.join("events.jsonl.1"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        // One write per line: the index job's workers append at the same time, and two writes
        // (text, then newline) could interleave into one unreadable line.
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
    line
}

/// events.jsonl moves to events.jsonl.1 (replacing the older one) past this size.
pub const EVENTS_MAX_BYTES: u64 = 5_000_000;

/// Remove run folders beyond the newest `keep` for each job, and every folder of a job that is no
/// longer in the work list (`live`). A result still waiting to be sent (`unsent_runs`) is never
/// removed and does not count towards `keep`, so failed retries can't push it out before its
/// resend window ends. Folder names are `<job>-<UTC time>`, so name order is time order in a job.
pub fn prune_runs(runs: &Path, keep: usize, live: &BTreeSet<String>, now: DateTime<Utc>) -> Result<usize> {
    let unsent: BTreeSet<_> = unsent_runs(runs, now).into_iter().collect();
    let mut by_job: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Ok(rd) = fs::read_dir(runs) else { return Ok(0) };
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if unsent.contains(&runs.join(&name)) {
            continue;
        }
        if let Some((job, _time)) = name.rsplit_once('-') {
            by_job.entry(job.to_string()).or_default().push(name);
        }
    }
    let mut removed = 0;
    for (job, names) in by_job.iter_mut() {
        names.sort();
        let extra = if live.contains(job) { names.len().saturating_sub(keep) } else { names.len() };
        for n in names.iter().take(extra) {
            fs::remove_dir_all(runs.join(n))?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Results older than this are not resent: land holds anything older than 72 hours.
pub const RESEND_HOURS: i64 = 72;

/// Run folders holding a finished, signed result that never reached the intake, oldest first.
/// The window counts from `started_at`, as land does.
pub fn unsent_runs(runs: &Path, now: DateTime<Utc>) -> Vec<std::path::PathBuf> {
    let Ok(rd) = fs::read_dir(runs) else { return vec![] };
    let mut out: Vec<_> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|d| d.join("result.json").is_file())
        .filter(|d| {
            let Ok(b) = fs::read(d.join("summary.json")) else { return false };
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) else { return false };
            let recent = v["started_at"].as_str().and_then(|t| t.parse::<DateTime<Utc>>().ok()).is_some_and(|t| now - t < ChronoDuration::hours(RESEND_HOURS));
            v["sent"] == false && recent
        })
        .collect();
    out.sort();
    out
}

/// Try once more to send each unsent result; mark the ones that go through.
fn resend_unsent(cfg: &WorkerConfig, now: DateTime<Utc>) {
    for dir in unsent_runs(&cfg.home.join("runs"), now) {
        match submit_run(&dir, &cfg.intake) {
            Ok(to) => {
                let path = dir.join("summary.json");
                if let Ok(mut v) = fs::read(&path).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<serde_json::Value>(&b)?)) {
                    v["sent"] = true.into();
                    v["submitted"] = to.clone().into();
                    let _ = crate::contribute::write_atomic(&path, &serde_json::to_vec_pretty(&v).unwrap_or_default());
                }
                event(&cfg.home, "resent", serde_json::json!({ "run": dir.file_name().map(|n| n.to_string_lossy().into_owned()), "submitted": to }));
            }
            Err(e) => event(&cfg.home, "resend-failed", serde_json::json!({ "run": dir.file_name().map(|n| n.to_string_lossy().into_owned()), "error": format!("{e:#}") })),
        }
    }
}

/// Stop and remove containers a previous daemon left behind (it was killed mid-scrape).
fn clean_leftover_containers(home: &Path) {
    let Ok(out) = Command::new("docker")
        .args(["ps", "-aq", "--filter", &format!("name=^{}", crate::contribute::container_prefix(home))])
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    for id in String::from_utf8_lossy(&out.stdout).split_whitespace() {
        let _ = Command::new("docker").args(["rm", "-f", id]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        event(home, "cleanup", serde_json::json!({ "container": id }));
    }
}

/// Remove scrape folders (`runs/*/work/`) a killed run left behind. Only called with the lock
/// held, so no run of this home is using one.
fn clean_leftover_work(home: &Path) {
    let Ok(rd) = fs::read_dir(home.join("runs")) else { return };
    for e in rd.filter_map(|e| e.ok()) {
        let work = e.path().join("work");
        if fs::symlink_metadata(&work).is_ok() {
            let removed = fs::remove_dir_all(&work).or_else(|_| fs::remove_file(&work));
            event(home, "cleanup", serde_json::json!({ "work_dir": work, "removed": removed.is_ok() }));
        }
    }
}

/// Hold `<home>/daemon.lock` while a daemon or `run --once` works in this home; fails if one
/// already holds it. Containers and work folders are only cleaned up under it.
pub fn take_lock(home: &Path) -> Result<fs::File> {
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(home.join("daemon.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(fs::TryLockError::WouldBlock) => bail!("a contribute daemon or run is already running for {}", home.display()),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// `take_lock`, tried a few times: `status` holds the lock for an instant to see if it is free.
fn take_lock_patiently(home: &Path) -> Result<fs::File> {
    for _ in 0..4 {
        if let Ok(f) = take_lock(home) {
            return Ok(f);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    take_lock(home)
}

pub fn run_daemon(cfg: &WorkerConfig, sched: &Schedule) -> Result<()> {
    fs::create_dir_all(&cfg.home)?;
    let _lock = take_lock_patiently(&cfg.home)?;
    crate::contribute::worker_key(&cfg.home)?; // fail at once, not every poll, if there is no key
    event(&cfg.home, "start", serde_json::json!({
        "pid": std::process::id(), "work": cfg.work, "intake": cfg.intake,
        "every_hours": sched.every.num_hours(), "poll_minutes": sched.poll.as_secs() / 60,
    }));
    clean_leftover_containers(&cfg.home);
    clean_leftover_work(&cfg.home);
    let mut runs = 0u64;
    loop {
        let now = Utc::now();
        resend_unsent(cfg, now);
        match cfg.load() {
            Err(e) => event(&cfg.home, "error", serde_json::json!({ "stage": "work list", "error": format!("{e:#}") })),
            Ok(w) => {
                let mut state = DaemonState::load_or_reset(&cfg.home);
                // The delegated jobs, in this worker's own order for today; the first that is due runs.
                let today = now.format("%Y-%m-%d").to_string();
                let mut mine: Vec<_> = w.work.jobs.iter().filter(|j| j.delegates.contains(&w.public)).collect();
                let first = pick_job(&w.work, &w.public, &w.keyid, &today).map(|j| j.id.clone());
                mine.sort_by_key(|j| (Some(&j.id) != first.as_ref(), j.id.clone()));
                match mine.into_iter().find(|j| is_due(state.jobs.get(&j.id), sched.every, now)) {
                    None => event(&cfg.home, "idle", serde_json::json!({ "work_sequence": w.work.freshness.sequence })),
                    Some(job) => {
                        let entry = state.jobs.entry(job.id.clone()).or_default();
                        entry.last_attempt = Some(now);
                        state.save_logged(&cfg.home);
                        match run_job(cfg, &w, job) {
                            Ok(summary) => {
                                // Finished counts as done even if the send failed (the result is
                                // resent on the next polls, not scraped again) and even with no
                                // files (a session with no bills yet): rerunning it hourly would
                                // only load the state's site with the same empty scrape.
                                let ok = summary["exit_code"] == 0 && summary["stopped"].is_null();
                                let files = summary["files"].as_u64().unwrap_or(0);
                                if ok {
                                    state.jobs.entry(job.id.clone()).or_default().last_ok = Some(now);
                                    state.save_logged(&cfg.home);
                                }
                                let kind = match (ok, files > 0, summary["sent"] == true) {
                                    (true, false, _) => "run-empty",
                                    (true, true, true) => "run",
                                    (true, true, false) => "run-unsent",
                                    _ => "run-failed",
                                };
                                event(&cfg.home, kind, summary);
                            }
                            Err(e) => event(&cfg.home, "error", serde_json::json!({ "stage": "run", "job": job.id, "error": format!("{e:#}") })),
                        }
                        runs += 1;
                        let live: BTreeSet<String> = w.work.jobs.iter().map(|j| j.id.clone()).collect();
                        if let Ok(n) = prune_runs(&cfg.home.join("runs"), KEEP_RUNS, &live, Utc::now()) {
                            if n > 0 {
                                event(&cfg.home, "prune", serde_json::json!({ "removed_runs": n }));
                            }
                        }
                        if sched.max_runs.is_some_and(|m| runs >= m) {
                            event(&cfg.home, "stop", serde_json::json!({ "reason": "max runs" }));
                            return Ok(());
                        }
                        continue; // another job may be due: check again without sleeping
                    }
                }
            }
        }
        std::thread::sleep(sched.poll);
    }
}

// ---------- status ----------

fn dir_bytes(p: &Path) -> u64 {
    jwalk::WalkDir::new(p).skip_hidden(false).into_iter().filter_map(|e| e.ok()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

/// Is a daemon running for this home? (Its lock is held.)
pub fn daemon_running(home: &Path) -> bool {
    match fs::OpenOptions::new().write(true).open(home.join("daemon.lock")) {
        Ok(f) => matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

pub fn status(home: &Path) -> Result<serde_json::Value> {
    // A damaged state file is reported, not fatal: the daemon moves it aside on its next poll.
    let (state, state_error) = match DaemonState::load(home) {
        Ok(s) => (s, None),
        Err(e) => (DaemonState::default(), Some(format!("{e:#}"))),
    };
    let mut last_runs: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    if let Ok(rd) = fs::read_dir(home.join("runs")) {
        let mut names: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names {
            if let Ok(b) = fs::read(home.join("runs").join(&n).join("summary.json")) {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
                    if let Some(job) = v["job"].as_str() {
                        last_runs.insert(job.to_string(), v);
                    }
                }
            }
        }
    }
    // Totals over the last 7 days, from the event log.
    let since = Utc::now() - ChronoDuration::days(7);
    let (mut runs, mut failed, mut errors, mut bytes_in, mut bytes_out) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut last_event = serde_json::Value::Null;
    let text = ["events.jsonl.1", "events.jsonl"].iter().filter_map(|n| fs::read_to_string(home.join(n)).ok()).collect::<Vec<_>>().join("\n");
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let at = v["at"].as_str().and_then(|s| s.parse::<DateTime<Utc>>().ok());
        if at.is_some_and(|t| t >= since) {
            match v["event"].as_str() {
                Some("run") | Some("run-unsent") | Some("run-empty") => runs += 1,
                Some("run-failed") => failed += 1,
                Some("error") => errors += 1,
                _ => {}
            }
            bytes_in += v["net_rx_bytes"].as_u64().unwrap_or(0);
            bytes_out += v["net_tx_bytes"].as_u64().unwrap_or(0);
        }
        last_event = v;
    }
    Ok(serde_json::json!({
        "home": home,
        "daemon_running": daemon_running(home),
        "state_error": state_error,
        "jobs": state.jobs.iter().map(|(id, s)| (id.clone(), serde_json::json!({
            "last_ok": s.last_ok, "last_attempt": s.last_attempt, "last_run": last_runs.get(id),
        }))).collect::<serde_json::Map<_, _>>(),
        "unsent": unsent_runs(&home.join("runs"), Utc::now()).len(),
        "last_7_days": { "runs": runs, "failed_runs": failed, "errors": errors, "bytes_in": bytes_in, "bytes_out": bytes_out },
        "disk_bytes": dir_bytes(home),
        "last_event": last_event,
    }))
}

fn human_bytes(b: u64) -> String {
    match b {
        b if b >= 1_000_000_000 => format!("{:.1} GB", b as f64 / 1e9),
        b if b >= 1_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b if b >= 1_000 => format!("{:.0} KB", b as f64 / 1e3),
        b => format!("{b} B"),
    }
}

/// Text that came from files the daemon wrote, some of it from the intake's answers, made safe for
/// a terminal: control characters (escape sequences that could move the cursor, set the title or
/// write the clipboard) become `?`.
fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// A JSON value for a status line: a string as itself (made plain), null as `-`.
fn shown(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "-".into(),
        serde_json::Value::String(s) => plain(s),
        v => plain(&v.to_string()),
    }
}

pub fn print_status(home: &Path, json: bool) -> Result<()> {
    let s = status(home)?;
    if json {
        println!("{s}");
        return Ok(());
    }
    println!("Contribute: {}", if s["daemon_running"] == true { "running" } else { "not running" });
    println!("Folder: {} ({} on disk)", home.display(), human_bytes(s["disk_bytes"].as_u64().unwrap_or(0)));
    let w = &s["last_7_days"];
    println!(
        "Last 7 days: {} runs, {} failed, {} errors; downloaded {}, uploaded {}",
        w["runs"], w["failed_runs"], w["errors"],
        human_bytes(w["bytes_in"].as_u64().unwrap_or(0)), human_bytes(w["bytes_out"].as_u64().unwrap_or(0))
    );
    if s["unsent"].as_u64().unwrap_or(0) > 0 {
        println!("Waiting to send: {} result(s); the daemon retries each poll", s["unsent"]);
    }
    if let Some(e) = s["state_error"].as_str() {
        println!("Schedule file damaged ({}); the daemon starts it fresh", plain(e));
    }
    if let Some(jobs) = s["jobs"].as_object() {
        for (id, j) in jobs {
            let r = &j["last_run"];
            println!(
                "  {}: last ok {}, last tried {}; last run {} files, {} s, sent: {}",
                plain(id),
                j["last_ok"].as_str().map(plain).unwrap_or("never".into()),
                j["last_attempt"].as_str().map(plain).unwrap_or("never".into()),
                shown(&r["files"]), shown(&r["wall_seconds"]), shown(&r["submitted"]),
            );
        }
    }
    if !s["last_event"].is_null() {
        println!("Last event: {}", plain(&s["last_event"].to_string()));
    }
    println!("Everything it did: {}", home.join("events.jsonl").display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_rules() {
        let now = Utc::now();
        let h = ChronoDuration::hours;
        let every = h(24);
        assert!(is_due(None, every, now));
        // Ran fine 2 hours ago: not due until a day has passed.
        let ok = JobState { last_ok: Some(now - h(2)), last_attempt: Some(now - h(2)) };
        assert!(!is_due(Some(&ok), every, now));
        assert!(is_due(Some(&ok), every, now + h(23)));
        // Failed 30 minutes ago: wait the retry delay; then due.
        let failed = JobState { last_ok: Some(now - h(30)), last_attempt: Some(now - ChronoDuration::minutes(30)) };
        assert!(!is_due(Some(&failed), every, now));
        assert!(is_due(Some(&failed), every, now + h(1)));
        // Never succeeded, tried 2 hours ago: due again.
        let never = JobState { last_ok: None, last_attempt: Some(now - h(2)) };
        assert!(is_due(Some(&never), every, now));
    }

    #[test]
    fn a_time_in_the_future_never_stops_a_job() {
        let now = Utc::now();
        let ahead = JobState { last_ok: Some(now + ChronoDuration::days(90)), last_attempt: Some(now + ChronoDuration::days(90)) };
        assert!(is_due(Some(&ahead), ChronoDuration::hours(24), now));
        let failed_ahead = JobState { last_ok: None, last_attempt: Some(now + ChronoDuration::days(90)) };
        assert!(is_due(Some(&failed_ahead), ChronoDuration::hours(24), now));
    }

    #[test]
    fn a_damaged_state_file_is_moved_aside_and_logged() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("daemon-state.json"), b"").unwrap();
        assert!(status(d.path()).unwrap()["state_error"].is_string());
        assert_eq!(DaemonState::load_or_reset(d.path()), DaemonState::default());
        assert!(d.path().join("daemon-state.json.damaged").exists());
        assert!(!d.path().join("daemon-state.json").exists());
        assert!(fs::read_to_string(d.path().join("events.jsonl")).unwrap().contains("\"stage\":\"state\""));
        assert!(status(d.path()).unwrap()["state_error"].is_null());
    }

    #[test]
    fn leftover_work_folders_are_removed() {
        let d = tempfile::tempdir().unwrap();
        let run = d.path().join("runs/ar-2027-20261201T000000Z");
        fs::create_dir_all(run.join("work/_data/ar")).unwrap();
        fs::write(run.join("work/_data/ar/bill_x.json"), "{}").unwrap();
        fs::write(run.join("scrape.log"), "log").unwrap();
        clean_leftover_work(d.path());
        assert!(!run.join("work").exists());
        assert!(run.join("scrape.log").exists());
    }

    #[test]
    fn state_round_trips_and_a_damaged_file_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(DaemonState::load(d.path()).unwrap(), DaemonState::default());
        let mut s = DaemonState::default();
        s.jobs.insert("ar-2027".into(), JobState { last_ok: Some(Utc::now()), last_attempt: None });
        s.save(d.path()).unwrap();
        assert_eq!(DaemonState::load(d.path()).unwrap(), s);
        fs::write(d.path().join("daemon-state.json"), b"{").unwrap();
        assert!(DaemonState::load(d.path()).is_err());
    }

    #[test]
    fn prune_keeps_the_newest_runs_per_job() {
        let d = tempfile::tempdir().unwrap();
        for n in ["ar-2027-20261201T000000Z", "ar-2027-20261202T000000Z", "ar-2027-20261203T000000Z", "mt-2027-20261201T000000Z", "wy-2027-20261201T000000Z"] {
            fs::create_dir_all(d.path().join(n)).unwrap();
        }
        let live: BTreeSet<String> = ["ar-2027".to_string(), "mt-2027".to_string()].into();
        assert_eq!(prune_runs(d.path(), 2, &live, Utc::now()).unwrap(), 2);
        assert!(!d.path().join("ar-2027-20261201T000000Z").exists());
        assert!(d.path().join("ar-2027-20261203T000000Z").exists());
        assert!(d.path().join("mt-2027-20261201T000000Z").exists());
        assert!(!d.path().join("wy-2027-20261201T000000Z").exists(), "a job no longer in the list");
    }

    #[test]
    fn prune_never_removes_a_result_waiting_to_be_sent() {
        let d = tempfile::tempdir().unwrap();
        let now = Utc::now();
        // A good scrape the intake never got, then five failed retries.
        let unsent = d.path().join("ar-2027-20261201T000000Z");
        fs::create_dir_all(&unsent).unwrap();
        fs::write(unsent.join("result.json"), "{}").unwrap();
        fs::write(unsent.join("summary.json"), serde_json::json!({ "sent": false, "started_at": now - ChronoDuration::hours(30) }).to_string()).unwrap();
        for h in 2..=6 {
            fs::create_dir_all(d.path().join(format!("ar-2027-2026120{h}T000000Z"))).unwrap();
        }
        let live: BTreeSet<String> = ["ar-2027".to_string()].into();
        assert_eq!(prune_runs(d.path(), 5, &live, now).unwrap(), 0, "the unsent one does not count");
        fs::create_dir_all(d.path().join("ar-2027-20261207T000000Z")).unwrap();
        assert_eq!(prune_runs(d.path(), 5, &live, now).unwrap(), 1);
        assert!(unsent.exists());
        assert!(!d.path().join("ar-2027-20261202T000000Z").exists());
        // Gone from the list: still kept until it is sent or too old to land.
        assert_eq!(prune_runs(d.path(), 5, &BTreeSet::new(), now).unwrap(), 5);
        assert!(unsent.exists());
    }

    #[test]
    fn status_text_is_safe_for_a_terminal() {
        assert_eq!(plain("intake \u{1b}]52;c;aGk=\u{7}x"), "intake ?]52;c;aGk=?x");
        assert_eq!(shown(&serde_json::Value::Null), "-");
    }

    #[test]
    fn only_recent_finished_unsent_runs_are_resent() {
        let d = tempfile::tempdir().unwrap();
        let now = Utc::now();
        let run = |name: &str, sent: bool, signed: bool, age_h: i64| {
            let p = d.path().join(name);
            fs::create_dir_all(&p).unwrap();
            let v = serde_json::json!({ "sent": sent, "started_at": now - ChronoDuration::hours(age_h) });
            fs::write(p.join("summary.json"), v.to_string()).unwrap();
            if signed {
                fs::write(p.join("result.json"), "{}").unwrap();
            }
        };
        run("ar-2027-a", false, true, 1); // resend
        run("ar-2027-b", true, true, 1); // already sent
        run("ar-2027-c", false, false, 1); // unfinished: nothing signed
        run("ar-2027-d", false, true, RESEND_HOURS + 1); // too old for land
        let got: Vec<_> = unsent_runs(d.path(), now).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(got, ["ar-2027-a"]);
    }

    #[test]
    fn one_daemon_per_home() {
        let d = tempfile::tempdir().unwrap();
        let held = take_lock(d.path()).unwrap();
        assert!(daemon_running(d.path()));
        assert!(take_lock(d.path()).unwrap_err().to_string().contains("already running"));
        drop(held);
        assert!(!daemon_running(d.path()));
    }

    #[test]
    fn status_counts_the_event_log() {
        let d = tempfile::tempdir().unwrap();
        event(d.path(), "run", serde_json::json!({ "job": "ar-2027", "net_rx_bytes": 1000, "net_tx_bytes": 10 }));
        event(d.path(), "error", serde_json::json!({ "stage": "work list" }));
        let s = status(d.path()).unwrap();
        assert_eq!(s["last_7_days"]["runs"], 1);
        assert_eq!(s["last_7_days"]["errors"], 1);
        assert_eq!(s["last_7_days"]["bytes_in"], 1000);
        assert_eq!(s["daemon_running"], false);
    }

    #[test]
    fn the_event_log_rotates_and_status_reads_both_files() {
        let d = tempfile::tempdir().unwrap();
        event(d.path(), "run", serde_json::json!({ "job": "ar-2027" }));
        let pad = format!("{{\"event\":\"idle\",\"pad\":\"{}\"}}\n", "x".repeat(1000));
        fs::OpenOptions::new().append(true).open(d.path().join("events.jsonl")).unwrap().write_all(pad.repeat(5100).as_bytes()).unwrap();
        event(d.path(), "run", serde_json::json!({ "job": "ar-2027" }));
        assert!(d.path().join("events.jsonl.1").exists());
        assert!(fs::metadata(d.path().join("events.jsonl")).unwrap().len() < 1000);
        assert_eq!(status(d.path()).unwrap()["last_7_days"]["runs"], 2);
    }

    #[test]
    fn container_names_differ_per_home() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (pa, pb) = (crate::contribute::container_prefix(a.path()), crate::contribute::container_prefix(b.path()));
        assert_ne!(pa, pb);
        assert!(pa.starts_with("govbot-contrib-") && pa.len() == "govbot-contrib-".len() + 9);
    }
}
