//! `govbot contribute run --daemon` and `govbot contribute status`.
//!
//! The daemon is a plain loop, so systemd, launchd or Desktop can own the process: fetch and
//! verify the work list, run the next delegated job that is due (each at most once every
//! `--every-hours`), sleep `--poll-minutes`, repeat. A failure never ends the loop; a failed job
//! is retried after an hour. Everything it does goes to `<home>/events.jsonl`, which `status`
//! reads, so a volunteer can see what ran on their machine.
//!
//! Files in `<home>`: `daemon.lock` (one daemon per home), `daemon-state.json` (last run and
//! last attempt per job, replaced atomically), `events.jsonl`, `runs/<job>-<time>/` (the last
//! `KEEP_RUNS` per job: `scrape.log`, `result.tgz`, `summary.json`).
//!
//! Stopping: SIGTERM ends the process at once. That is safe: the state file is only ever
//! replaced whole, a half-finished run is just not recorded, and the next start removes a
//! leftover `govbot-contrib-<home>-*` container.

use crate::contribute::{pick_job, run_job, submit_run, WorkerConfig};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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

    pub fn save(&self, home: &Path) -> Result<()> {
        let tmp = home.join(".daemon-state.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(&tmp, Self::path(home))?;
        Ok(())
    }
}

/// Is this job due? Never run: yes. Last attempt failed: after `retry_after`. Else after `every`.
pub fn is_due(s: Option<&JobState>, every: ChronoDuration, now: DateTime<Utc>) -> bool {
    let Some(s) = s else { return true };
    let ok_due = s.last_ok.map(|t| now - t >= every).unwrap_or(true);
    let retry_due = s.last_attempt.map(|t| now - t >= retry_after()).unwrap_or(true);
    // A job that ran fine recently is not due; one that failed waits out the retry delay.
    ok_due && (s.last_attempt <= s.last_ok || retry_due)
}

/// Append one event line to `<home>/events.jsonl` and echo it to stderr.
pub fn event(home: &Path, kind: &str, fields: serde_json::Value) {
    let mut v = serde_json::json!({ "at": Utc::now(), "event": kind });
    if let (Some(o), Some(f)) = (v.as_object_mut(), fields.as_object()) {
        o.extend(f.clone());
    }
    let line = v.to_string();
    // On a terminal, show it; as a service, events.jsonl is the record (the journal or launchd
    // log then holds only real errors, and doesn't grow with every poll).
    if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        eprintln!("{line}");
    }
    let path = home.join("events.jsonl");
    if fs::metadata(&path).is_ok_and(|m| m.len() > EVENTS_MAX_BYTES) {
        let _ = fs::rename(&path, home.join("events.jsonl.1"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

/// events.jsonl moves to events.jsonl.1 (replacing the older one) past this size.
pub const EVENTS_MAX_BYTES: u64 = 5_000_000;

/// Remove run folders beyond the newest `keep` for each job. Folder names are `<job>-<UTC time>`,
/// so name order is time order within a job.
pub fn prune_runs(runs: &Path, keep: usize) -> Result<usize> {
    let mut by_job: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Ok(rd) = fs::read_dir(runs) else { return Ok(0) };
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some((job, _time)) = name.rsplit_once('-') {
            by_job.entry(job.to_string()).or_default().push(name);
        }
    }
    let mut removed = 0;
    for names in by_job.values_mut() {
        names.sort();
        let extra = names.len().saturating_sub(keep);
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
pub fn unsent_runs(runs: &Path, now: DateTime<Utc>) -> Vec<std::path::PathBuf> {
    let Ok(rd) = fs::read_dir(runs) else { return vec![] };
    let mut out: Vec<_> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|d| d.join("result.json").is_file())
        .filter(|d| {
            let Ok(b) = fs::read(d.join("summary.json")) else { return false };
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) else { return false };
            let recent = v["finished_at"].as_str().and_then(|t| t.parse::<DateTime<Utc>>().ok()).is_some_and(|t| now - t < ChronoDuration::hours(RESEND_HOURS));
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
                    let _ = fs::write(&path, serde_json::to_vec_pretty(&v).unwrap_or_default());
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

/// Hold `<home>/daemon.lock` for the life of the daemon; fails if another daemon holds it.
fn take_lock(home: &Path) -> Result<fs::File> {
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(home.join("daemon.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(fs::TryLockError::WouldBlock) => bail!("a contribute daemon is already running for {}", home.display()),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

pub fn run_daemon(cfg: &WorkerConfig, sched: &Schedule) -> Result<()> {
    fs::create_dir_all(&cfg.home)?;
    let _lock = take_lock(&cfg.home)?;
    crate::contribute::worker_key(&cfg.home)?; // fail at once, not every poll, if there is no key
    event(&cfg.home, "start", serde_json::json!({
        "pid": std::process::id(), "work": cfg.work, "intake": cfg.intake,
        "every_hours": sched.every.num_hours(), "poll_minutes": sched.poll.as_secs() / 60,
    }));
    clean_leftover_containers(&cfg.home);
    let mut runs = 0u64;
    loop {
        let now = Utc::now();
        resend_unsent(cfg, now);
        match cfg.load() {
            Err(e) => event(&cfg.home, "error", serde_json::json!({ "stage": "work list", "error": format!("{e:#}") })),
            Ok(w) => {
                let mut state = DaemonState::load(&cfg.home)?;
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
                        state.save(&cfg.home)?;
                        match run_job(cfg, &w, job) {
                            Ok(summary) => {
                                // Finished and signed counts as done even if the send failed: the
                                // result is resent on the next polls, not scraped again.
                                let ok = summary["exit_code"] == 0 && summary["stopped"].is_null() && summary["files"].as_u64().unwrap_or(0) > 0;
                                if ok {
                                    state.jobs.entry(job.id.clone()).or_default().last_ok = Some(now);
                                    state.save(&cfg.home)?;
                                }
                                let kind = match (ok, summary["sent"] == true) {
                                    (true, true) => "run",
                                    (true, false) => "run-unsent",
                                    _ => "run-failed",
                                };
                                event(&cfg.home, kind, summary);
                            }
                            Err(e) => event(&cfg.home, "error", serde_json::json!({ "stage": "run", "job": job.id, "error": format!("{e:#}") })),
                        }
                        runs += 1;
                        if let Ok(n) = prune_runs(&cfg.home.join("runs"), KEEP_RUNS) {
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
    jwalk::WalkDir::new(p).into_iter().filter_map(|e| e.ok()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

/// Is a daemon running for this home? (Its lock is held.)
pub fn daemon_running(home: &Path) -> bool {
    match fs::OpenOptions::new().write(true).open(home.join("daemon.lock")) {
        Ok(f) => matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

pub fn status(home: &Path) -> Result<serde_json::Value> {
    let state = DaemonState::load(home)?;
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
                Some("run") | Some("run-unsent") => runs += 1,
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
    if let Some(jobs) = s["jobs"].as_object() {
        for (id, j) in jobs {
            let r = &j["last_run"];
            println!(
                "  {id}: last ok {}, last tried {}; last run {} files, {} s, sent: {}",
                j["last_ok"].as_str().unwrap_or("never"),
                j["last_attempt"].as_str().unwrap_or("never"),
                r["files"], r["wall_seconds"], r["submitted"].as_str().unwrap_or("-"),
            );
        }
    }
    if !s["last_event"].is_null() {
        println!("Last event: {}", s["last_event"]);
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
        for n in ["ar-2027-20261201T000000Z", "ar-2027-20261202T000000Z", "ar-2027-20261203T000000Z", "mt-2027-20261201T000000Z"] {
            fs::create_dir_all(d.path().join(n)).unwrap();
        }
        assert_eq!(prune_runs(d.path(), 2).unwrap(), 1);
        assert!(!d.path().join("ar-2027-20261201T000000Z").exists());
        assert!(d.path().join("ar-2027-20261203T000000Z").exists());
        assert!(d.path().join("mt-2027-20261201T000000Z").exists());
    }

    #[test]
    fn only_recent_finished_unsent_runs_are_resent() {
        let d = tempfile::tempdir().unwrap();
        let now = Utc::now();
        let run = |name: &str, sent: bool, signed: bool, age_h: i64| {
            let p = d.path().join(name);
            fs::create_dir_all(&p).unwrap();
            let v = serde_json::json!({ "sent": sent, "finished_at": now - ChronoDuration::hours(age_h) });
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
