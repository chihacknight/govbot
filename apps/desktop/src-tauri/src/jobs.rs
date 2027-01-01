//! One central runner for long work. Every long command (download, tag, audit, chamber audit)
//! runs as a job here: it gets an id, says what step it is on and how far along, can be
//! cancelled or retried, and a second request for the same work attaches to the one already
//! running instead of starting another.
//!
//! The window hears about it through one event, `job`, which always carries the whole job
//! (never a patch). `jobs_list` gives the running jobs and the last hour's, so a window opened
//! or reloaded later sees them. The shape is written up in
//! `reports/audit-tab/cli-desktop/jobs-shape.md`.

use std::collections::HashMap;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use crate::host::Host;

/// A child process one job can kill.
pub type Held = Arc<Mutex<Child>>;

pub fn hold(c: Child) -> Held {
    Arc::new(Mutex::new(c))
}

/// Waits without keeping the child locked, so a cancel can kill it meanwhile.
pub fn wait_held(h: &Held) -> std::io::Result<ExitStatus> {
    loop {
        if let Some(status) = h.lock().unwrap_or_else(|e| e.into_inner()).try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Counts {
    pub done: u64,
    /// None when the CLI says how many it has read but not how many there are.
    pub total: Option<u64>,
    pub unit: String,
}

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Bytes {
    pub done: u64,
    pub total: Option<u64>,
}

/// What the window sees. Field names are the event's.
#[derive(Clone, Serialize, Debug)]
pub struct Job {
    pub id: String,
    pub key: String,
    pub kind: String,
    pub title: String,
    pub tab: String,
    pub journey_id: Option<String>,
    pub state: String,
    pub steps: Vec<String>,
    pub step: usize,
    pub line: Option<String>,
    pub counts: Option<Counts>,
    /// Downloads: how much has come in (from git's "1.2 MiB" on its progress lines).
    pub bytes: Option<Bytes>,
    pub started: u64,
    pub ended: Option<u64>,
    pub eta_seconds: Option<u64>,
    pub error: Option<String>,
    pub retryable: bool,
    /// False for work that must not be cut off halfway (removing a download); job_cancel ignores it.
    pub cancellable: bool,
}

/// What a retry runs again: the arguments of the command that made the job.
#[derive(Clone, Debug)]
pub enum Retry {
    Download { code: String, part: String },
    Remove { code: String, part: String },
    Tag { code: String, tags: Vec<String>, own: HashMap<String, String> },
}

/// What a caller says about the work it asks for.
pub struct Spec {
    pub kind: &'static str,
    pub key: String,
    pub title: String,
    pub tab: &'static str,
    pub journey_id: Option<String>,
    pub steps: Vec<&'static str>,
    pub retry: Option<Retry>,
}

/// The running side of a job: its progress, its cancel flag, and the children to kill.
pub struct Ctx {
    id: String,
    app: Option<Host>,
    cancelled: AtomicBool,
    children: Mutex<Vec<Held>>,
    /// When the current step began (the estimate is measured from here).
    phase: Mutex<Instant>,
    last_emit: Mutex<Instant>,
    counter: Mutex<Counter>,
}

/// Keeps a step's counts from going backwards. A CLI that counts in parts with the same words
/// ("Counting roll calls: 13252/13252", then "Counting roll calls: 1/20757" for Congress) would
/// look like the work starting over; its parts are added up instead (1/20757 there shows as
/// 13253/34009).
#[derive(Default)]
struct Counter {
    step: usize,
    label: String,
    /// The parts already finished: their counts and totals, added up.
    base: (u64, u64),
    /// The last raw count of this part.
    last: (u64, u64),
}

impl Counter {
    /// The counts to show for a raw "done/total" read from a line of the step `step`.
    fn add(&mut self, step: usize, line: &str, done: u64, total: u64) -> (u64, u64) {
        // The words of the line, without its numbers: the same words are the same counter.
        let label = line.chars().filter(|c| c.is_alphabetic() || c.is_whitespace()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        if step != self.step || label != self.label {
            *self = Counter { step, label, ..Counter::default() };
        } else if done < self.last.0 {
            // The same counter from the start again: the next part.
            self.base.0 += self.last.1.max(self.last.0);
            self.base.1 += self.last.1;
        }
        self.last = (done, total);
        (self.base.0 + done, self.base.1 + total)
    }
}

struct Rec {
    job: Job,
    ctx: Arc<Ctx>,
    result: Option<Result<String, String>>,
    retry: Option<Retry>,
}

struct Reg {
    jobs: Vec<Rec>,
    next: u64,
}

static REG: Mutex<Reg> = Mutex::new(Reg { jobs: Vec::new(), next: 1 });
static DONE: Condvar = Condvar::new();

thread_local! {
    /// Set by `job_retry` on the thread that re-runs the work: the id of the job that work becomes (or
    /// attaches to) is sent here.
    static ANNOUNCE: std::cell::RefCell<Option<std::sync::mpsc::Sender<String>>> = const { std::cell::RefCell::new(None) };
}

fn reg() -> std::sync::MutexGuard<'static, Reg> {
    REG.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn emit(app: Option<&Host>, job: &Job) {
    if let Some(app) = app {
        let _ = app.emit("job", job);
    }
}

impl Ctx {
    pub fn app(&self) -> Option<&Host> {
        self.app.as_ref()
    }

    /// Whether the person (or a Forget me) asked for this job to stop.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// A child this job must kill if it is cancelled. Killed at once if the cancel came first.
    pub fn adopt(&self, h: &Held) {
        self.children.lock().unwrap_or_else(|e| e.into_inner()).push(h.clone());
        if self.cancelled() {
            let _ = h.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }

    pub fn release(&self, h: &Held) {
        self.children.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !Arc::ptr_eq(x, h));
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        for h in self.children.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            let _ = h.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }

    /// Move to a step of the job's list (by index), clearing the counts of the one before.
    pub fn step(&self, step: usize) {
        self.change(true, |j| {
            if j.step != step {
                j.step = step;
                j.counts = None;
                j.eta_seconds = None;
            }
        });
    }

    /// "done of total unit" for the step now running (files unpacked, dashboards read).
    pub fn counts(&self, done: u64, total: u64, unit: &str) {
        let unit = unit.to_string();
        self.change(false, move |j| j.counts = Some(Counts { done, total: Some(total), unit }));
    }

    /// A raw progress line from the CLI: kept, and read for "N/M" counts and a step label.
    pub fn line(&self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let line = line.to_string();
        self.change(false, move |j| {
            j.line = Some(line.chars().take(300).collect());
            if let Some(i) = j.steps.iter().position(|s| line.to_lowercase().contains(&s.to_lowercase())).filter(|&i| i != j.step) {
                j.step = i;
                j.counts = None;
            }
            if let Some((done, total)) = counts_in(&line) {
                let (done, total) = self.counter.lock().unwrap_or_else(|e| e.into_inner()).add(j.step, &line, done, total);
                j.counts = Some(Counts { done, total: Some(total), unit: unit_in(&line) });
            }
            if let Some(done) = bytes_in(&line) {
                // "Downloading 12.3 MiB of 40.1 MiB" (the Chicago zip) also says the total.
                j.bytes = Some(Bytes { done, total: bytes_total_in(&line) });
            }
        });
    }

    /// Applies a change and tells the window. Plain progress is sent at most ten times a second;
    /// a step or state change always.
    fn change(&self, always: bool, f: impl FnOnce(&mut Job)) {
        let snapshot = {
            let mut r = reg();
            let Some(rec) = r.jobs.iter_mut().find(|r| r.job.id == self.id) else { return };
            let before = (rec.job.step, rec.job.state.clone());
            f(&mut rec.job);
            let changed = before != (rec.job.step, rec.job.state.clone());
            let mut phase = self.phase.lock().unwrap_or_else(|e| e.into_inner());
            if rec.job.step != before.0 {
                *phase = Instant::now();
            }
            // An estimate from this step's own pace: once it has run 5 s and is 5% through.
            rec.job.eta_seconds = match &rec.job.counts {
                Some(Counts { done, total: Some(total), .. }) if *done > 0 && done < total && done * 20 >= *total && phase.elapsed() >= Duration::from_secs(5) => {
                    Some((phase.elapsed().as_secs_f64() * (*total - *done) as f64 / *done as f64) as u64)
                }
                _ => None,
            };
            drop(phase);
            let mut last = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
            if !(always || changed || last.elapsed() >= Duration::from_millis(100)) {
                return;
            }
            *last = Instant::now();
            rec.job.clone()
        };
        emit(self.app.as_ref(), &snapshot);
    }
}

/// "340/1200" inside a line: the last pair of numbers around a "/", with an optional "(48/400)".
pub fn counts_in(line: &str) -> Option<(u64, u64)> {
    let b = line.as_bytes();
    let mut found = None;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            let mut s = i;
            while s > 0 && (b[s - 1].is_ascii_digit() || b[s - 1] == b',') {
                s -= 1;
            }
            let mut e = i + 1;
            while e < b.len() && (b[e].is_ascii_digit() || b[e] == b',') {
                e += 1;
            }
            let num = |t: &str| t.replace(',', "").parse::<u64>().ok();
            if let Some((d, t)) = num(&line[s..i]).zip(num(&line[i + 1..e])).filter(|(d, t)| *t > 0 && d <= t) {
                found = Some((d, t));
            }
            i = e;
        } else {
            i += 1;
        }
    }
    found
}

/// The word after the counts ("340/1200 bills" gives "bills"), else "items".
/// "1.2 MiB" / "340 KiB" / "1.5 GiB" / "900 bytes" in a git progress line, as bytes.
pub fn bytes_in(line: &str) -> Option<u64> {
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || c == ',' || c == '|').filter(|w| !w.is_empty()).collect();
    for w in words.windows(2) {
        let Ok(n) = w[0].parse::<f64>() else { continue };
        let mul = match w[1] {
            "bytes" | "B" => 1.0,
            "KiB" => 1024.0,
            "MiB" => 1_048_576.0,
            "GiB" => 1_073_741_824.0,
            _ => continue,
        };
        return Some((n * mul) as u64);
    }
    None
}

/// The total in "12.3 MiB of 40.1 MiB": the size after "of", when there is one.
pub fn bytes_total_in(line: &str) -> Option<u64> {
    let (_, after) = line.split_once(" of ")?;
    bytes_in(after)
}

fn unit_in(line: &str) -> String {
    let lower = line.to_lowercase();
    for u in ["bills", "objects", "files", "roll calls", "orders", "members"] {
        if lower.contains(u) {
            return u.to_string();
        }
    }
    "items".to_string()
}

fn announce(id: &str) {
    ANNOUNCE.with(|a| {
        if let Some(tx) = a.borrow_mut().take() {
            let _ = tx.send(id.to_string());
        }
    });
}

/// A job with no window, for tests of work that runs as one.
#[cfg(test)]
pub(crate) fn run_headless<F>(spec: Spec, work: F) -> Result<String, String>
where
    F: FnOnce(&Arc<Ctx>) -> Result<String, String>,
{
    run_with(None, spec, work)
}

/// Run `work` as a job, on this (background) thread, and answer with its result. If a job for
/// the same `key` is already queued or running, wait for that one and answer with its result.
pub fn run<F>(app: &Host, spec: Spec, work: F) -> Result<String, String>
where
    F: FnOnce(&Arc<Ctx>) -> Result<String, String>,
{
    run_with(Some(app), spec, work)
}

fn run_with<F>(app: Option<&Host>, spec: Spec, work: F) -> Result<String, String>
where
    F: FnOnce(&Arc<Ctx>) -> Result<String, String>,
{
    let (ctx, snapshot) = {
        let mut r = reg();
        // A job that was cancelled but is still winding down is not the work being asked for now.
        if let Some(i) = r.jobs.iter().position(|j| j.job.key == spec.key && (j.job.state == "running" || j.job.state == "queued") && !j.ctx.cancelled()) {
            // Attach: the same work, so the same answer.
            let id = r.jobs[i].job.id.clone();
            announce(&id);
            loop {
                match r.jobs.iter().find(|j| j.job.id == id) {
                    Some(rec) => {
                        if let Some(res) = &rec.result {
                            return res.clone();
                        }
                    }
                    None => return Err("cancelled".into()),
                }
                r = DONE.wait(r).unwrap_or_else(|e| e.into_inner());
            }
        }
        // Forget what ended over an hour ago.
        let cutoff = now_ms().saturating_sub(3_600_000);
        r.jobs.retain(|j| j.job.ended.is_none_or(|e| e >= cutoff));
        let id = format!("j{}", r.next);
        r.next += 1;
        let ctx = Arc::new(Ctx {
            id: id.clone(),
            app: app.cloned(),
            cancelled: AtomicBool::new(false),
            children: Mutex::new(Vec::new()),
            phase: Mutex::new(Instant::now()),
            last_emit: Mutex::new(Instant::now()),
            counter: Mutex::new(Counter::default()),
        });
        let job = Job {
            id,
            key: spec.key.clone(),
            kind: spec.kind.to_string(),
            title: spec.title.clone(),
            tab: spec.tab.to_string(),
            journey_id: spec.journey_id.clone(),
            state: "running".into(),
            steps: spec.steps.iter().map(|s| s.to_string()).collect(),
            step: 0,
            line: None,
            counts: None,
            bytes: None,
            started: now_ms(),
            ended: None,
            eta_seconds: None,
            error: None,
            retryable: false,
            cancellable: spec.kind != "remove",
        };
        announce(&job.id);
        r.jobs.push(Rec { job: job.clone(), ctx: ctx.clone(), result: None, retry: spec.retry.clone() });
        (ctx, job)
    };
    emit(app, &snapshot);

    let result = work(&ctx);

    let final_job = {
        let mut r = reg();
        let rec = r.jobs.iter_mut().find(|j| j.job.id == ctx.id).expect("a running job stays in the registry");
        let cancelled = ctx.cancelled();
        rec.job.state = if cancelled {
            "cancelled"
        } else if result.is_err() {
            "failed"
        } else {
            "done"
        }
        .into();
        rec.job.ended = Some(now_ms());
        rec.job.eta_seconds = None;
        if rec.job.state == "done" {
            rec.job.step = rec.job.steps.len();
        }
        rec.job.error = match (&result, cancelled) {
            (Err(e), false) => Some(e.clone()),
            _ => None,
        };
        rec.job.retryable = rec.job.state != "done" && rec.retry.is_some();
        rec.result = Some(if cancelled { Err("cancelled".into()) } else { result.clone() });
        rec.job.clone()
    };
    DONE.notify_all();
    emit(app, &final_job);
    if ctx.cancelled() { Err("cancelled".into()) } else { result }
}

/// Runs `work` as a job on a thread of its own and answers at once with the job's id (or, when
/// the same work is already running, that job's id). For work the window follows by events
/// rather than by waiting for an answer (an Improve run takes many minutes).
pub fn spawn<F>(app: Host, spec: Spec, work: F) -> Result<String, String>
where
    F: FnOnce(&Arc<Ctx>) -> Result<String, String> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        ANNOUNCE.with(|a| *a.borrow_mut() = Some(tx));
        let _ = run(&app, spec, work);
    });
    rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the job didn't start".to_string())
}

/// Whether work with this key is queued or running now (a request for it would attach).
pub fn is_running(key: &str) -> bool {
    reg().jobs.iter().any(|j| j.job.key == key && (j.job.state == "running" || j.job.state == "queued") && !j.ctx.cancelled())
}

#[tauri::command]
pub fn jobs_list() -> Vec<Job> {
    let cutoff = now_ms().saturating_sub(3_600_000);
    let mut v: Vec<Job> = reg().jobs.iter().map(|r| r.job.clone()).filter(|j| j.ended.is_none_or(|e| e >= cutoff)).collect();
    v.sort_by_key(|j| std::cmp::Reverse(j.started));
    v
}

#[tauri::command]
pub fn job_cancel(id: String) {
    let ctx = reg().jobs.iter().find(|r| r.job.id == id && r.job.state == "running" && r.job.cancellable).map(|r| r.ctx.clone());
    if let Some(ctx) = ctx {
        ctx.cancel();
    }
}

/// Runs `f`, which starts other jobs (a dashboard's Add installs its catalogs as jobs of their own).
/// If `parent` is cancelled meanwhile, the cancellable `download` jobs that started after `f` began
/// are cancelled too, so the cancel does not leave a clone running that the person thinks is
/// stopped. The jobs already running when `f` began are left alone.
pub fn cancel_children_with<T>(parent: &Arc<Ctx>, f: impl FnOnce() -> T) -> T {
    let before: Vec<String> = reg().jobs.iter().map(|r| r.job.id.clone()).collect();
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if parent.cancelled() {
                    let ctxs: Vec<Arc<Ctx>> = reg().jobs.iter().filter(|r| r.job.state == "running" && r.job.cancellable && r.job.kind == "download" && !before.contains(&r.job.id)).map(|r| r.ctx.clone()).collect();
                    for c in ctxs {
                        c.cancel();
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let out = f();
        done.store(true, Ordering::SeqCst);
        out
    })
}

/// Stops every running job of these kinds (Change and Forget me stop the scoring and audits).
pub fn cancel_kinds(kinds: &[&str]) {
    let ctxs: Vec<Arc<Ctx>> = reg().jobs.iter().filter(|r| r.job.state == "running" && r.job.cancellable && kinds.contains(&r.job.kind.as_str())).map(|r| r.ctx.clone()).collect();
    for c in ctxs {
        c.cancel();
    }
}

/// Runs a failed or cancelled job's work again, and answers with the new job's id.
#[tauri::command]
pub fn job_retry(app: Host, id: String) -> Result<String, String> {
    let (retry, journey) = {
        let r = reg();
        let rec = r.jobs.iter().find(|r| r.job.id == id).ok_or("that job is gone")?;
        if !rec.job.retryable {
            return Err("that job can't be run again".into());
        }
        (rec.retry.clone().ok_or("that job can't be run again")?, rec.job.journey_id.clone())
    };
    // The work runs on its own thread and says which job it became (or attached to).
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        ANNOUNCE.with(|a| *a.borrow_mut() = Some(tx));
        let _ = match retry {
            Retry::Download { code, part } => crate::download_job(&app, &code, &part, journey),
            Retry::Remove { code, part } => crate::remove_job(&app, &code, &part, journey),
            Retry::Tag { code, tags, own } => crate::politicians::tag_job(&app, &code, &tags, &own, journey),
        };
    });
    rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the job didn't start".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(key: &str) -> Spec {
        Spec { kind: "audit", key: key.into(), title: "t".into(), tab: "home", journey_id: Some("first-run".into()), steps: vec!["One", "Two"], retry: None }
    }

    #[test]
    fn a_counter_that_starts_again_for_its_next_part_adds_up_instead_of_going_back() {
        let mut c = Counter::default();
        assert_eq!(c.add(1, "Counting roll calls: 1/13252 bills (0%)", 1, 13252), (1, 13252));
        assert_eq!(c.add(1, "Counting roll calls: 13252/13252 bills (100%)", 13252, 13252), (13252, 13252));
        // Congress: the same words from 1 again.
        assert_eq!(c.add(1, "Counting roll calls: 1/20757 bills (0%)", 1, 20757), (13253, 34009));
        // A part that ended short of its total still moves the next one past all of it.
        assert_eq!(c.add(1, "Counting roll calls: 19790/20757 bills (95%)", 19790, 20757), (33042, 34009));
        assert_eq!(c.add(1, "Counting roll calls: 1/26244 bills (0%)", 1, 26244), (34010, 60253));
        // Other words, or another step: a new counter.
        assert_eq!(c.add(1, "Resolving deltas: 3/40", 3, 40), (3, 40));
        assert_eq!(c.add(2, "Resolving deltas: 1/40", 1, 40), (1, 40));
    }

    #[test]
    fn a_job_counting_in_parts_never_shows_a_smaller_count() {
        let mut seen = Vec::new();
        run_with(None, spec("test:parts"), |ctx| {
            for line in ["Two: 5/10", "Two: 10/10", "Two: 2/10", "Two: 9/10"] {
                ctx.line(line);
                seen.push(state_of("test:parts").counts.unwrap().done);
            }
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(seen, vec![5, 10, 12, 19]);
    }

    fn state_of(id_key: &str) -> Job {
        jobs_list().into_iter().find(|j| j.key == id_key).unwrap()
    }

    #[test]
    fn a_second_request_for_the_same_work_attaches_instead_of_running_twice() {
        use std::sync::atomic::AtomicUsize;
        static RAN: AtomicUsize = AtomicUsize::new(0);
        let first = std::thread::spawn(|| {
            run_with(None, spec("test:attach"), |_| {
                RAN.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(400));
                Ok("answer".into())
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        let second = run_with(None, spec("test:attach"), |_| {
            RAN.fetch_add(1, Ordering::SeqCst);
            Ok("other".into())
        });
        assert_eq!(second, Ok("answer".to_string()));
        assert_eq!(first.join().unwrap(), Ok("answer".to_string()));
        assert_eq!(RAN.load(Ordering::SeqCst), 1);
        let j = state_of("test:attach");
        assert_eq!((j.state.as_str(), j.step, j.journey_id.as_deref()), ("done", 2, Some("first-run")));
    }

    #[test]
    fn cancelling_a_job_cancels_the_downloads_it_started_but_not_others() {
        let other = std::thread::spawn(|| {
            let mut sp = spec("test:other-download");
            sp.kind = "download";
            run_with(None, sp, |ctx| {
                let t = Instant::now();
                while !ctx.cancelled() && t.elapsed() < Duration::from_millis(1500) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(if ctx.cancelled() { "was cancelled" } else { "ran on" }.into())
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        let parent = std::thread::spawn(|| {
            run_with(None, spec("test:parent"), |ctx| {
                cancel_children_with(ctx, || {
                    let mut sp = spec("test:child");
                    sp.kind = "download";
                    run_with(None, sp, |child| {
                        let t = Instant::now();
                        while !child.cancelled() && t.elapsed() < Duration::from_millis(3000) {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Ok(if child.cancelled() { "child cancelled" } else { "child ran on" }.into())
                    })
                })
            })
        });
        std::thread::sleep(Duration::from_millis(400));
        job_cancel(state_of("test:parent").id);
        assert_eq!(parent.join().unwrap(), Err("cancelled".to_string()));
        assert_eq!(state_of("test:child").state, "cancelled", "the child stopped with its parent");
        assert_eq!(other.join().unwrap(), Ok("ran on".to_string()), "a download that was already running is not touched");
    }

    #[test]
    fn a_remove_job_cannot_be_cancelled() {
        let t = std::thread::spawn(|| {
            let mut sp = spec("test:remove");
            sp.kind = "remove";
            run_with(None, sp, |ctx| {
                std::thread::sleep(Duration::from_millis(300));
                Ok(if ctx.cancelled() { "cut off" } else { "finished" }.into())
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        let j = state_of("test:remove");
        assert!(!j.cancellable);
        job_cancel(j.id);
        cancel_kinds(&["remove"]);
        assert_eq!(t.join().unwrap(), Ok("finished".to_string()));
    }

    #[test]
    fn a_cancelled_job_still_winding_down_is_not_attached_to() {
        let t = std::thread::spawn(|| {
            run_with(None, spec("test:wind"), |ctx| {
                while !ctx.cancelled() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::thread::sleep(Duration::from_millis(300)); // slow to stop
                Err("killed".into())
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        job_cancel(state_of("test:wind").id);
        // The same work asked for again: a new run, not the cancelled one's "cancelled".
        let again = run_with(None, spec("test:wind"), |_| Ok("fresh".into()));
        assert_eq!(again, Ok("fresh".to_string()));
        assert_eq!(t.join().unwrap(), Err("cancelled".to_string()));
    }

    #[test]
    fn a_failed_job_says_why_and_a_cancelled_one_answers_stopped() {
        let r = run_with(None, spec("test:fail"), |_| Err("no network".into()));
        assert_eq!(r, Err("no network".to_string()));
        let j = state_of("test:fail");
        assert_eq!((j.state.as_str(), j.error.as_deref()), ("failed", Some("no network")));

        let t = std::thread::spawn(|| {
            run_with(None, spec("test:cancel"), |ctx| {
                while !ctx.cancelled() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err("killed".into())
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        let id = state_of("test:cancel").id;
        job_cancel(id);
        assert_eq!(t.join().unwrap(), Err("cancelled".to_string()));
        let j = state_of("test:cancel");
        assert_eq!((j.state.as_str(), j.error.as_deref()), ("cancelled", None));
    }

    #[test]
    fn progress_lines_set_the_step_and_counts() {
        run_with(None, spec("test:lines"), |ctx| {
            ctx.line("Reading bills on your issues: 340/1200 (28%)");
            let j = state_of("test:lines");
            assert_eq!((j.step, j.counts.clone()), (0, Some(Counts { done: 340, total: Some(1200), unit: "bills".into() })));
            ctx.step(1);
            assert_eq!(state_of("test:lines").counts, None);
            Ok(String::new())
        })
        .unwrap();
    }

    #[test]
    fn counts_are_read_from_the_cli_lines() {
        assert_eq!(bytes_in("Receiving objects:  12% (48/400), 1.2 MiB | 3.0 MiB/s"), Some(1_258_291));
        assert_eq!(bytes_in("Receiving objects: 100% (400/400), 900 bytes, done."), Some(900));
        assert_eq!(bytes_in("Counting roll calls: 90/1200 bills"), None);
        assert_eq!(bytes_total_in("Downloading 12.0 MiB of 40.0 MiB"), Some(41_943_040));
        assert_eq!(bytes_total_in("Downloading 12.0 MiB"), None);
        assert_eq!(bytes_total_in("Receiving objects: 12% (48/400), 1.2 MiB | 3.0 MiB/s"), None);
        assert_eq!(counts_in("Reading bills on your issues: 340/1200 (28%)"), Some((340, 1200)));
        assert_eq!(counts_in("Counting roll calls: 90/1200 bills (7%)"), Some((90, 1200)));
        assert_eq!(counts_in("Receiving objects:  12% (48/400), 1.2 MiB"), Some((48, 400)));
        assert_eq!(counts_in("Tagging 1,200/12,000 bills"), Some((1200, 12000)));
        assert_eq!(counts_in("no numbers here"), None);
        assert_eq!(counts_in("a/b 5/0"), None);
        assert_eq!(counts_in("9/3"), None);
        assert_eq!(unit_in("90/1200 bills"), "bills");
        assert_eq!(unit_in("5/6"), "items");
    }
}
