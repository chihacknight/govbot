//! `govbot contribute`: P2P scraping on a volunteer's machine, and the publisher's land check.
//!
//! Flow (design: the "P2P:" PRs, #418 onwards):
//!
//! 1. The publisher signs a work list (`work` role): jobs = state, session, scrapers, the pinned
//!    image digest, limits, the legislature hosts a spot check may fetch, and the volunteer keys
//!    delegated to each job (TUF-style delegation: the publisher vouches for who may scrape what,
//!    so no voting is needed).
//! 2. `contribute run --once` (volunteer): verify the work list, pick a job, run the OpenStates
//!    image in Docker with CPU, memory, disk and time limits and a read-only root, package the
//!    plain files of `_data/<st>/` as a deterministic tarball, sign a result manifest with the
//!    worker key, keep both in the run folder, and send them to the intake (a local folder, or
//!    the Cloudflare Worker in actions/p2p-intake; later Iroh to seed nodes). A scrape that did
//!    not finish is never sent.
//! 3. `contribute land` (publisher): verify the result against the work list's delegation, check
//!    the scrape finished and is newer than our data, the tarball (hash, safe paths, bounded
//!    sizes), every file's shape, no bills lost and few edited against the data we have, and
//!    spot-check a random sample of bills on their legislature's own pages, then write a
//!    ready-to-commit `_data/<st>/` tree plus a land report. Nothing here pushes anywhere.
//!
//! The container can reach the volunteer's network (LAN included) until there is an egress
//! policy; it gets no host folder but its own work dir.

use crate::signing::{self, Envelope, Freshness, Keyring, TYPE_RESULT, TYPE_WORK};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ---------- the signed messages ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkList {
    pub version: u32,
    #[serde(flatten)]
    pub freshness: Freshness,
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    /// e.g. "ar-2027"
    pub id: String,
    pub state: String,
    pub session: String,
    #[serde(default = "default_scrapers")]
    pub scrapers: Vec<String>,
    /// Pinned by digest: `openstates/scrapers@sha256:...` (only that image is allowed)
    pub image: String,
    #[serde(default = "default_platform")]
    pub platform: String,
    pub timeout_minutes: u64,
    pub cpus: f32,
    pub memory_mb: u64,
    /// The job is stopped if its work dir grows past this.
    pub max_disk_mb: u64,
    /// Requests per minute to the legislature's site (OpenStates `--rpm`; no `--fastmode`).
    pub rpm: u32,
    /// Volunteer public keys (`ed25519:...`) delegated to this job. Only their results land.
    #[serde(default)]
    pub delegates: Vec<String>,
    /// The legislature's hosts (e.g. www.arkleg.state.ar.us): the only places land's spot check
    /// fetches, whatever URLs a result names.
    #[serde(default)]
    pub source_hosts: Vec<String>,
}

fn default_scrapers() -> Vec<String> {
    vec!["bills".into()]
}
fn default_platform() -> String {
    "linux/amd64".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResultManifest {
    pub version: u32,
    pub job_id: String,
    pub work_sequence: u64,
    pub worker_key: String,
    pub state: String,
    pub session: String,
    pub scrapers: Vec<String>,
    pub image: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub exit_code: i32,
    /// Why the worker stopped the scrape, if it did (timeout, disk limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    pub files: u64,
    pub tarball_sha256: String,
    pub tarball_bytes: u64,
    pub peak_disk_bytes: u64,
    /// From `docker stats`, sampled while running: a lower bound.
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
}

fn validate_safe_name(what: &str, s: &str) -> Result<()> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) || s.starts_with('.') {
        bail!("{what} {s:?} may only contain letters, digits, '.', '_' and '-'");
    }
    Ok(())
}

/// The only image volunteers run: OpenStates' own, pinned by digest.
fn image_allowed(image: &str) -> bool {
    regex::Regex::new(r"^(docker\.io/)?openstates/scrapers@sha256:[0-9a-f]{64}$").unwrap().is_match(image)
}

fn host_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && h.contains('.') && h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

impl Job {
    fn validate(&self) -> Result<()> {
        validate_safe_name("job id", &self.id)?;
        validate_safe_name("session", &self.session)?;
        if !(2..=4).contains(&self.state.len()) || !self.state.bytes().all(|b| b.is_ascii_lowercase()) {
            bail!("state {:?} must be 2-4 lowercase letters", self.state);
        }
        for s in &self.scrapers {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                bail!("scraper {s:?} must be a lowercase name");
            }
        }
        if !image_allowed(&self.image) {
            bail!("image must be openstates/scrapers pinned by digest, got {:?}", self.image);
        }
        if !["linux/amd64", "linux/arm64"].contains(&self.platform.as_str()) {
            bail!("platform {:?} must be linux/amd64 or linux/arm64", self.platform);
        }
        if !(self.cpus > 0.0 && self.cpus <= 64.0)
            || !(256..=65536).contains(&self.memory_mb)
            || !(1..=1_000_000).contains(&self.max_disk_mb)
            || !(1..=2880).contains(&self.timeout_minutes)
        {
            bail!("job {} has no usable limits", self.id);
        }
        for h in &self.source_hosts {
            if !host_ok(h) {
                bail!("source host {h:?} must be a lowercase host name");
            }
        }
        Ok(())
    }

    /// The OpenStates command line: `<st> bills session=<id> --scrape --rpm N`.
    pub fn scraper_args(&self) -> Vec<String> {
        let mut a = vec![self.state.clone()];
        for s in &self.scrapers {
            a.push(s.clone());
            a.push(format!("session={}", self.session));
        }
        a.push("--scrape".into());
        a.push("--rpm".into());
        a.push(self.rpm.max(1).to_string());
        a
    }
}

fn read_work_envelope(path: &Path, keyring: &Keyring) -> Result<(WorkList, Vec<u8>)> {
    let env: Envelope = serde_json::from_slice(&fs::read(path).with_context(|| format!("reading {}", path.display()))?)?;
    if env.payload_type != TYPE_WORK {
        bail!("{} is not a work list", path.display());
    }
    let v = signing::verify(&env, keyring)?;
    let work: WorkList = serde_json::from_slice(&v.payload).context("work list payload")?;
    for j in &work.jobs {
        j.validate()?;
    }
    Ok((work, v.payload))
}

/// Volunteer side: verify a signed work list, with rollback, equivocation and expiry protection
/// against what this worker has seen before (`seen_file`).
pub fn load_work(path: &Path, keyring: &Keyring, seen_file: &Path) -> Result<WorkList> {
    let (work, payload) = read_work_envelope(path, keyring)?;
    signing::check_freshness(&work.freshness, "work", TYPE_WORK, &payload, seen_file, Utc::now())?;
    Ok(work)
}

/// Publisher side: the same, minus the stored state (land re-reads its own list; a re-signed
/// list with the same sequence is fine there).
pub fn load_work_for_land(path: &Path, keyring: &Keyring) -> Result<WorkList> {
    let (work, _) = read_work_envelope(path, keyring)?;
    if work.freshness.subject != "work" {
        bail!("not a work list (subject {:?})", work.freshness.subject);
    }
    signing::check_times(&work.freshness, TYPE_WORK, Utc::now())?;
    Ok(work)
}

/// Pick the job this worker should do today: only jobs it is delegated, ranked by
/// sha256(worker key id, job id, date) so different workers spread over different jobs.
pub fn pick_job<'a>(work: &'a WorkList, worker_public: &str, worker_keyid: &str, date: &str) -> Option<&'a Job> {
    work.jobs
        .iter()
        .filter(|j| j.delegates.iter().any(|d| d == worker_public))
        .min_by_key(|j| signing::hex(&Sha256::digest(format!("{worker_keyid}|{}|{date}", j.id))))
}

// ---------- running the scrape ----------

fn dir_size(path: &Path) -> u64 {
    jwalk::WalkDir::new(path)
        .skip_hidden(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// "1.2MB / 340kB" (docker stats NetIO) to bytes.
fn parse_docker_bytes(s: &str) -> u64 {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let n: f64 = s[..split].trim().parse().unwrap_or(0.0);
    let mult = match s[split..].trim() {
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "KiB" => 1024.0,
        "MiB" => 1048576.0,
        "GiB" => 1073741824.0,
        _ => 1.0,
    };
    (n * mult) as u64
}

fn docker_net_io(name: &str) -> Option<(u64, u64)> {
    let out = Command::new("docker")
        .args(["stats", "--no-stream", "--format", "{{.NetIO}}", name])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (rx, tx) = text.trim().split_once('/')?;
    Some((parse_docker_bytes(rx), parse_docker_bytes(tx)))
}

pub struct RunOutcome {
    pub exit_code: i32,
    pub stopped: Option<String>,
    pub peak_disk_bytes: u64,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
}

/// Run as the volunteer's own user (the owner of the work dir), never root: with every
/// capability dropped root could not write the mount anyway, and the files it leaves belong to
/// the volunteer. If the owner can't be read, the job does not start.
#[cfg(unix)]
fn user_args(dir: &Path) -> Result<Vec<String>> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(dir).with_context(|| format!("reading the owner of {}", dir.display()))?;
    Ok(vec!["--user".into(), format!("{}:{}", m.uid(), m.gid()), "-e".into(), "HOME=/tmp".into()])
}

/// Docker Desktop (Windows) shows a mounted Windows folder as owned by root, mode 777, so any user
/// can write it: run as an ordinary user rather than the image's default (root).
#[cfg(not(unix))]
fn user_args(_dir: &Path) -> Result<Vec<String>> {
    Ok(vec!["--user".into(), "1000:1000".into(), "-e".into(), "HOME=/tmp".into()])
}

/// An absolute host path Docker accepts in `-v`: on Windows `canonicalize` gives `\\?\C:\...`,
/// which `docker run` refuses, so the verbatim prefix is dropped for drive paths.
fn host_path(p: &Path) -> Result<String> {
    let s = fs::canonicalize(p)?.display().to_string();
    Ok(match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => rest.to_string(),
        _ => s,
    })
}

/// Run the job's container with limits; stop it on timeout or disk limit. The root filesystem
/// is read-only and `/tmp` is a small tmpfs, so the scraper can only write its two work folders
/// (which the disk limit watches) and memory (which the memory limit caps).
/// A scrape whose output passes this is stopped (scrape.log sits outside the disk-limited work dir).
const MAX_LOG_BYTES: u64 = 50_000_000;

pub fn run_container(job: &Job, work_dir: &Path, name: &str, log: &Path) -> Result<RunOutcome> {
    let data = work_dir.join("_data");
    let cache = work_dir.join("_cache");
    fs::create_dir_all(&data)?;
    fs::create_dir_all(&cache)?;
    let logf = fs::File::create(log)?;
    let mut cmd = Command::new("docker");
    cmd.args(["run", "--rm", "--name", name, "--platform", &job.platform])
        .args(["--cpus", &job.cpus.to_string(), "--memory", &format!("{}m", job.memory_mb)])
        .args(["--pids-limit", "512", "--security-opt", "no-new-privileges", "--cap-drop", "ALL"])
        .args(["--read-only", "--tmpfs", "/tmp:rw,size=256m"])
        // Output comes back over the attached stream into scrape.log; Docker keeps no log file
        // of its own (its default json-file log has no size limit).
        .args(["--log-driver", "none"])
        .args(user_args(&data)?)
        .args(["-v", &format!("{}:/opt/openstates/openstates/_data", host_path(&data)?)])
        .args(["-v", &format!("{}:/opt/openstates/openstates/_cache", host_path(&cache)?)])
        .arg(&job.image)
        .args(job.scraper_args())
        .stdin(Stdio::null())
        .stdout(logf.try_clone()?)
        .stderr(logf);
    let mut child = cmd.spawn().context("starting docker (is Docker installed and running?)")?;
    let start = Instant::now();
    let limit_bytes = job.max_disk_mb.saturating_mul(1_000_000);
    let timeout = Duration::from_secs(job.timeout_minutes.saturating_mul(60));
    let mut out = RunOutcome { exit_code: -1, stopped: None, peak_disk_bytes: 0, net_rx_bytes: 0, net_tx_bytes: 0 };
    let mut last_stats = Instant::now() - Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait()? {
            out.exit_code = status.code().unwrap_or(-1);
            break;
        }
        let size = dir_size(work_dir);
        out.peak_disk_bytes = out.peak_disk_bytes.max(size);
        let log_bytes = fs::metadata(log).map(|m| m.len()).unwrap_or(0);
        if out.stopped.is_none() {
            if size > limit_bytes {
                out.stopped = Some(format!("disk limit {} MB", job.max_disk_mb));
            } else if log_bytes > MAX_LOG_BYTES {
                out.stopped = Some(format!("log over {} MB", MAX_LOG_BYTES / 1_000_000));
            } else if start.elapsed() > timeout {
                out.stopped = Some(format!("timeout {} min", job.timeout_minutes));
            }
        }
        // Kill again on every pass until it is gone: one failed `docker kill` must not leave it running.
        if out.stopped.is_some() {
            let _ = Command::new("docker").args(["kill", name]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        if last_stats.elapsed() > Duration::from_secs(5) {
            if let Some((rx, tx)) = docker_net_io(name) {
                out.net_rx_bytes = out.net_rx_bytes.max(rx);
                out.net_tx_bytes = out.net_tx_bytes.max(tx);
            }
            last_stats = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(1000));
    }
    out.peak_disk_bytes = out.peak_disk_bytes.max(dir_size(work_dir));
    Ok(out)
}

/// A scraped file's real name. On Windows, Docker Desktop's mounts (WSL) store characters NTFS
/// can't hold, such as the ':' in `jurisdiction_ocd-jurisdiction-country:us-state:ar-government.json`,
/// as U+F000 plus the character; this maps them back so the tarball has the name the scraper wrote.
fn name_from_disk(name: &str, windows: bool) -> String {
    if !windows {
        return name.to_string();
    }
    name.chars()
        .map(|c| match c as u32 {
            n @ 0xF001..=0xF07F => char::from_u32(n - 0xF000).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// The file names a result may hold (and land accepts): `<kind>_<id>.json`.
fn result_file_name_ok(name: &str) -> bool {
    !name.starts_with('.') && name.ends_with(".json") && name.len() <= 200
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
}

/// A deterministic .tgz of `<data>/<state>/` (sorted names, zero mtimes and owners), so the
/// same files always give the same hash. Paths inside are `<state>/<file>`.
///
/// The container wrote that folder, so nothing in it is trusted: the folder must be a real
/// folder inside `data_dir` (not a link out of it), and every entry a plain file with one link
/// and a plain name. Anything else (a symlink, a hard link, a subfolder, a device) refuses the
/// whole package rather than skipping it. The container has exited by now, so nothing can swap
/// a file between the check and the read.
pub fn package(data_dir: &Path, state: &str, out: &Path) -> Result<u64> {
    let src = data_dir.join(state);
    // (name in the tarball, name on disk)
    let mut names: Vec<(String, String)> = vec![];
    match fs::symlink_metadata(&src) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(m) => {
            if !m.file_type().is_dir() {
                bail!("{} is not a plain folder (a link?); not packaging it", src.display());
            }
            if !fs::canonicalize(&src)?.starts_with(fs::canonicalize(data_dir)?) {
                bail!("{} resolves outside the work dir; not packaging it", src.display());
            }
            for e in fs::read_dir(&src)? {
                let e = e?;
                let on_disk = e.file_name().to_string_lossy().into_owned();
                let name = name_from_disk(&on_disk, cfg!(windows));
                let m = fs::symlink_metadata(e.path())?;
                if !m.file_type().is_file() {
                    bail!("{name:?} in the scrape output is not a plain file; not packaging it");
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if m.nlink() != 1 {
                        bail!("{name:?} in the scrape output is a hard link; not packaging it");
                    }
                }
                // No link count on Windows in stable Rust. Not the boundary anyway: the container sees
                // only this job's _data and _cache (its image is another device), so a hard link it
                // makes can only point at another file of the same job.
                if !result_file_name_ok(&name) {
                    bail!("{name:?} in the scrape output has an unexpected name");
                }
                names.push((name, on_disk));
            }
        }
    }
    names.sort();
    if names.windows(2).any(|w| w[0].0 == w[1].0) {
        bail!("two files in the scrape output have the same name; not packaging it");
    }
    let gz = flate2::write::GzEncoder::new(fs::File::create(out)?, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (n, on_disk) in &names {
        let bytes = fs::read(src.join(on_disk))?;
        let mut h = tar::Header::new_gnu();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_uid(0);
        h.set_gid(0);
        h.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut h, format!("{state}/{n}"), bytes.as_slice())?;
    }
    tar.into_inner()?.finish()?;
    Ok(names.len() as u64)
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(signing::hex(&h.finalize()))
}

/// The local stand-in for the intake, in the Worker's layout: `blobs/<sha256>.tgz`
/// (content-addressed) and `results/<job>/<keyid>/<sha256>.json` (one per signer, never
/// overwritten, so two volunteers' identical results both stay).
pub fn submit_local(intake: &Path, job_id: &str, keyid: &str, tarball: &Path, sha: &str, env: &Envelope) -> Result<PathBuf> {
    let dir = intake.join("results").join(job_id).join(keyid);
    fs::create_dir_all(intake.join("blobs"))?;
    fs::create_dir_all(&dir)?;
    let blob = intake.join("blobs").join(format!("{sha}.tgz"));
    if !blob.exists() {
        fs::copy(tarball, &blob)?;
    }
    let p = dir.join(format!("{sha}.json"));
    if !p.exists() {
        fs::write(&p, serde_json::to_string_pretty(env)?)?;
    }
    Ok(p)
}

fn is_url(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// An intake or work-list URL: https, or plain http only to this machine (local testing).
fn check_service_url(s: &str) -> Result<reqwest::Url> {
    let u = reqwest::Url::parse(s).with_context(|| format!("{s:?} is not a URL"))?;
    let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if u.scheme() != "https" && !(u.scheme() == "http" && local) {
        bail!("{s:?}: use https (plain http only to localhost)");
    }
    Ok(u)
}

/// Submit to the intake service (actions/p2p-intake): POST the signed result, then PUT the
/// tarball where it says. The service stores a blob only for a result a delegated key signed.
pub fn submit_http(base: &str, tarball: &Path, env: &Envelope) -> Result<String> {
    check_service_url(base)?;
    let base = base.trim_end_matches('/');
    let c = reqwest::blocking::Client::builder().timeout(Duration::from_secs(600)).build()?;
    let r = c
        .post(format!("{base}/v1/results"))
        .header("content-type", "application/json")
        .body(serde_json::to_vec(env)?)
        .send()?;
    let status = r.status();
    let body: serde_json::Value = serde_json::from_slice(&r.bytes().unwrap_or_default()).unwrap_or_default();
    if !status.is_success() {
        bail!("intake refused the result ({status}): {:?}", body["error"].as_str().unwrap_or_default());
    }
    let upload = body["upload"].as_str().unwrap_or_default();
    // Only ever a blob path on the same intake: never let the answer change the host.
    if !regex::Regex::new(r"^/v1/blobs/[0-9a-f]{64}$").unwrap().is_match(upload) {
        bail!("intake gave an unexpected upload path {upload:?}");
    }
    let bytes = fs::read(tarball)?;
    let r = c.put(format!("{base}{upload}")).body(bytes).send()?;
    if !r.status().is_success() {
        bail!("intake refused the tarball ({})", r.status());
    }
    // Shown to the volunteer by `status`: only a plain path, never text that could hold escapes.
    let stored = body["stored"].as_str().unwrap_or_default();
    if !regex::Regex::new(r"^[A-Za-z0-9/._:-]{1,200}$").unwrap().is_match(stored) {
        bail!("intake gave an unexpected stored path {stored:?}");
    }
    Ok(stored.to_string())
}

/// Replace a file whole (write a temp file next to it, then rename), so a reader or a crash never
/// sees half of it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().ok_or_else(|| anyhow!("{} has no file name", path.display()))?;
    let tmp = path.with_file_name(format!(".{}.tmp", name.to_string_lossy()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// The work list from a file, or from the intake's `GET /v1/work` (saved into `home`).
fn fetch_work(work: &str, home: &Path) -> Result<PathBuf> {
    if !is_url(work) {
        return Ok(PathBuf::from(work));
    }
    check_service_url(work)?;
    let url = if work.ends_with("/v1/work") { work.to_string() } else { format!("{}/v1/work", work.trim_end_matches('/')) };
    let r = reqwest::blocking::Client::builder().timeout(Duration::from_secs(60)).build()?.get(&url).send()?;
    if !r.status().is_success() {
        bail!("fetching the work list from {url}: {}", r.status());
    }
    let p = home.join("work.signed.json");
    write_atomic(&p, &r.bytes()?)?;
    Ok(p)
}

// ---------- land: the publisher's checks ----------

#[derive(Debug, Default, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
pub struct SpotCheck {
    pub identifier: String,
    pub url: String,
    /// pass (page names the bill and its title), mismatch (it does not), unreachable (error,
    /// blocked, or a URL the check may not fetch)
    pub outcome: String,
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
pub struct LandReport {
    /// land, hold (a person looks) or reject
    pub verdict: String,
    pub result: Option<ResultManifest>,
    pub worker_keyid: String,
    pub checks: Vec<Check>,
    /// The random seed that chose the spot-checked bills (drawn at land time, not by the volunteer).
    pub spot_seed: String,
    pub spot_checks: Vec<SpotCheck>,
    pub bills: usize,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub edited: Vec<String>,
    pub out_dir: Option<PathBuf>,
}

impl LandReport {
    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) -> bool {
        self.checks.push(Check { name: name.into(), ok, detail: detail.into() });
        ok
    }
}

const MAX_FILE_BYTES: u64 = 20_000_000;
/// All files of one result, unpacked (held in memory by land).
const MAX_TOTAL_BYTES: u64 = 1_500_000_000;
const MAX_ENTRIES: usize = 200_000;
/// A result older than this is not landed (an old scrape replayed).
const MAX_RESULT_AGE_HOURS: i64 = 72;

/// Read and check every entry of a result tarball: regular files only, at `<state>/<name>.json`,
/// size- and count-capped. The decompressed stream itself is capped, so tar headers and
/// long-name or PAX records can't claim unbounded memory either. Returns (name, bytes).
fn read_tarball(path: &Path, state: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let stream = flate2::read::GzDecoder::new(fs::File::open(path)?).take(MAX_TOTAL_BYTES + 64 * 1024 * 1024);
    let mut ar = tar::Archive::new(stream);
    let mut out = vec![];
    let mut total = 0u64;
    for e in ar.entries()? {
        let mut e = e?;
        if out.len() >= MAX_ENTRIES {
            bail!("tarball has more than {MAX_ENTRIES} files");
        }
        if e.header().entry_type() != tar::EntryType::Regular {
            bail!("tarball holds a non-regular entry");
        }
        let p = e.path()?.to_string_lossy().into_owned();
        let name = p
            .strip_prefix(&format!("{state}/"))
            .ok_or_else(|| anyhow!("entry {p:?} is outside {state}/"))?
            .to_string();
        if name.contains('/') || !result_file_name_ok(&name) {
            bail!("unexpected file name {p:?}");
        }
        let size = e.header().size()?;
        total += size;
        if size > MAX_FILE_BYTES || total > MAX_TOTAL_BYTES {
            bail!("tarball too large at {p:?}");
        }
        let mut b = Vec::with_capacity(size as usize);
        (&mut e).take(size).read_to_end(&mut b)?;
        out.push((name, b));
    }
    Ok(out)
}

/// A source URL as OpenStates writes them: http(s), or ftp for states that publish files there.
fn is_source_url(v: &serde_json::Value) -> bool {
    v.as_str().map(|s| ["https://", "http://", "ftp://"].iter().any(|p| s.starts_with(p))).unwrap_or(false)
}

/// Bill identifiers as OpenStates writes them ("HB 1", "SJR 2", "HB 1001-A"): printed in
/// reports and logs, so nothing else gets through.
fn identifier_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b" .-".contains(&b))
}

/// The shape OpenStates writes for each kind of file (the parts later stages rely on). Full JSON
/// Schema validation against actions/scrape/schemas/ is a follow-up.
fn check_shape(name: &str, v: &serde_json::Value, job: &Job, hosts: &BTreeSet<String>) -> std::result::Result<(), String> {
    let juris = format!("ocd-jurisdiction/country:us/state:{}/government", job.state);
    let obj = v.as_object().ok_or("not a JSON object")?;
    let s = |k: &str| obj.get(k).and_then(|x| x.as_str());
    let arr = |k: &str| obj.get(k).map(|x| x.is_array()).unwrap_or(false);
    let sources_ok = obj.get("sources").and_then(|x| x.as_array()).map(|a| !a.is_empty() && a.iter().all(|s| is_source_url(&s["url"]))).unwrap_or(false);
    if name.starts_with("bill_") {
        if !s("identifier").is_some_and(identifier_ok) || s("title").is_none() {
            return Err("bill without a plain identifier, or without a title".into());
        }
        if s("legislative_session") != Some(job.session.as_str()) {
            return Err(format!("bill session {:?}, job session {:?}", s("legislative_session"), job.session));
        }
        if obj.get("jurisdiction").and_then(|j| j.get("id")).and_then(|x| x.as_str()) != Some(juris.as_str()) {
            return Err("bill from another jurisdiction".into());
        }
        if !arr("actions") || !arr("sponsorships") || !sources_ok {
            return Err("bill without actions, sponsorships or http(s)/ftp sources".into());
        }
        // Every bill, sampled or not, must have a source the spot check could fetch: https, on
        // the job's signed source_hosts, naming the bill. A bill that points elsewhere can't be
        // checked, so it can't land.
        if let Err(e) = verifiable_source(v, s("identifier").unwrap_or_default(), hosts) {
            return Err(format!("no checkable source ({e})"));
        }
    } else if name.starts_with("vote_event_") {
        if s("legislative_session") != Some(job.session.as_str()) || !arr("votes") || !arr("counts") {
            return Err("vote event without session, votes or counts".into());
        }
    } else if name.starts_with("organization_") {
        if s("name").is_none() || s("classification").is_none() {
            return Err("organization without name or classification".into());
        }
    } else if name.starts_with("jurisdiction_") {
        if s("id") != Some(juris.as_str()) {
            return Err("jurisdiction file for another state".into());
        }
    } else {
        return Err("unknown kind of file".into());
    }
    Ok(())
}

/// What land compares a bill on: its title, and the actions and sponsors it has. A new scrape
/// may add actions and sponsors (a session moves on) but not drop or rewrite one.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct BillFacts {
    pub title: String,
    pub actions: BTreeSet<String>,
    pub sponsors: BTreeSet<String>,
}

impl BillFacts {
    pub fn of(v: &serde_json::Value) -> Self {
        let key = |x: &serde_json::Value, fields: &[&str]| fields.iter().map(|f| x[*f].to_string()).collect::<Vec<_>>().join("|");
        BillFacts {
            title: v["title"].as_str().unwrap_or_default().to_string(),
            actions: v["actions"].as_array().into_iter().flatten().map(|a| key(a, &["date", "description", "organization_id", "classification"])).collect(),
            sponsors: v["sponsorships"].as_array().into_iter().flatten().map(|a| key(a, &["name", "classification", "primary"])).collect(),
        }
    }

    /// Is `new` an edit of `self` (title changed, or an action or sponsor gone or rewritten)?
    pub fn edited_by(&self, new: &BillFacts) -> bool {
        self.title != new.title || !self.actions.is_subset(&new.actions) || !self.sponsors.is_subset(&new.sponsors)
    }
}

/// What land needs from the data we already have: each bill's facts by identifier, and the
/// newest `scraped_at`.
#[derive(Default)]
struct Existing {
    bills: BTreeMap<String, BillFacts>,
    newest: Option<DateTime<Utc>>,
}

fn read_existing(dir: &Path) -> Result<Existing> {
    let mut ex = Existing::default();
    for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?.filter_map(|e| e.ok()) {
        let n = e.file_name().to_string_lossy().into_owned();
        if !(n.starts_with("bill_") && n.ends_with(".json")) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&fs::read(e.path())?) else { continue };
        if let Some(id) = v["identifier"].as_str() {
            ex.bills.insert(id.to_string(), BillFacts::of(&v));
        }
        if let Some(t) = v["scraped_at"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()) {
            let t = t.with_timezone(&Utc);
            ex.newest = Some(ex.newest.map_or(t, |n| n.max(t)));
        }
    }
    Ok(ex)
}

/// A regex that finds a bill identifier on its source page in the usual spellings:
/// "SF0001", "SF 1", "S.F. 1" all match identifier "SF0001" or "SF 1".
pub fn identifier_pattern(identifier: &str) -> Option<regex::Regex> {
    let up = identifier.to_uppercase();
    let letters: String = up.chars().take_while(|c| !c.is_ascii_digit()).filter(|c| c.is_ascii_alphabetic()).collect();
    let digits: String = up.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    let num = digits.trim_start_matches('0');
    if letters.is_empty() || num.is_empty() {
        return None;
    }
    let spaced: Vec<String> = letters.chars().map(|c| regex::escape(&c.to_string())).collect();
    regex::Regex::new(&format!(r"(?i)(^|[^A-Z]){}[\s.]*0*{}($|\D)", spaced.join(r"[\s.]*"), num)).ok()
}

/// Words (4+ letters or digits) of a text, upper-cased.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).map(|w| w.to_uppercase()).collect()
}

/// The share of the title's words that appear on the page: a made-up or edited title fails even
/// when the bill number is real. A title with fewer than 3 such words counts as 1.0.
pub fn title_share(title: &str, page: &str) -> f64 {
    let tw = words(title);
    if tw.len() < 3 {
        return 1.0;
    }
    let pw: BTreeSet<String> = words(page).into_iter().collect();
    tw.iter().filter(|w| pw.contains(*w)).count() as f64 / tw.len() as f64
}

/// May the spot check fetch this URL for this bill? Only https, only an allowed legislature
/// host, and the URL itself must name the bill (so a volunteer can't point one bill at a page
/// about another, such as a list of every bill).
pub fn spot_url_ok(url: &str, identifier: &str, hosts: &BTreeSet<String>) -> std::result::Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url).map_err(|_| "not a URL".to_string())?;
    if u.scheme() != "https" {
        return Err("not https".into());
    }
    let host = u.host_str().unwrap_or_default().to_lowercase();
    if !hosts.contains(&host) {
        return Err(format!("host {host:?} is not one of the state's legislature hosts"));
    }
    if u.port().is_some() || !u.username().is_empty() || u.password().is_some() {
        return Err("URL with a port or user name".into());
    }
    let pat = identifier_pattern(identifier).ok_or("identifier has no letters+number form")?;
    // The path or query must name the bill ("/Bills/SF0001", "?Bill=HB1"); a fragment is never
    // sent to the server, so "/AllBills#SF0001" doesn't count.
    let asked = format!("{}?{}", u.path(), u.query().unwrap_or_default()).replace("%20", " ").replace('+', " ");
    if !pat.is_match(&asked) {
        return Err("the URL does not name the bill".into());
    }
    Ok(u)
}

/// The first of a bill's sources that the spot check may fetch, or why none is.
pub fn verifiable_source(v: &serde_json::Value, identifier: &str, hosts: &BTreeSet<String>) -> std::result::Result<reqwest::Url, String> {
    let mut first_err = "no sources".to_string();
    for (i, src) in v["sources"].as_array().into_iter().flatten().enumerate() {
        match spot_url_ok(src["url"].as_str().unwrap_or_default(), identifier, hosts) {
            Ok(u) => return Ok(u),
            Err(e) if i == 0 => first_err = e,
            Err(_) => {}
        }
    }
    Err(first_err)
}

/// Is this an address on the public internet? Refuses private, loopback, link-local, CGNAT,
/// 0.0.0.0/8, multicast, unique-local, and IPv4 written as IPv6.
pub fn ip_is_public(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_broadcast() || ip.is_multicast() || o[0] == 0 || (o[0] == 100 && (64..128).contains(&o[1])))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => ip_is_public(IpAddr::V4(v4)),
            None => !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80),
        },
    }
}

/// Resolve a host once and return its addresses if every one is public. The fetch is then pinned
/// to these (so a second DNS answer can't point it inward).
fn public_addrs(host: &str) -> std::result::Result<Vec<std::net::SocketAddr>, String> {
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = (host, 443).to_socket_addrs().map_err(|e| format!("does not resolve: {e}"))?.collect();
    if addrs.is_empty() || !addrs.iter().all(|a| ip_is_public(a.ip())) {
        return Err("host does not resolve to a public address".into());
    }
    Ok(addrs)
}

/// Added and edited bills spot-checked before the random sample, at most this many.
pub const MAX_PRIORITY_CHECKS: usize = 30;

/// The bills to fetch: every bill in `first` (added or edited, against our data) up to
/// MAX_PRIORITY_CHECKS, then a random `n` of the rest. Random by `seed`, chosen at land time.
fn spot_sample<'a>(bills: &'a [(String, serde_json::Value)], n: usize, seed: &str, first: &BTreeSet<String>) -> Vec<&'a (String, serde_json::Value)> {
    let mut ranked: Vec<&(String, serde_json::Value)> = bills.iter().collect();
    ranked.sort_by_key(|(id, _)| signing::hex(&Sha256::digest(format!("{seed}|{id}"))));
    let (mut pick, rest): (Vec<_>, Vec<_>) = ranked.into_iter().partition(|(id, _)| first.contains(id));
    pick.truncate(MAX_PRIORITY_CHECKS);
    pick.extend(rest.into_iter().take(n));
    pick
}

/// Fetch each sampled bill's page. `added` are bills we don't have yet: for them a 404 or 410 on
/// the state's own site is a mismatch (the bill may not exist), not an unreachable page.
fn spot_check(sample: &[&(String, serde_json::Value)], added: &BTreeSet<String>, hosts: &BTreeSet<String>) -> Vec<SpotCheck> {
    let mut out = vec![];
    for (id, v) in sample.iter().map(|b| (&b.0, &b.1)) {
        let mut sc = SpotCheck { identifier: id.clone(), ..Default::default() };
        // A source the policy refuses counts against the result: a bill we can't check is not
        // neutral. (check_shape already requires one, so this is a second line.)
        let u = match verifiable_source(v, id, hosts) {
            Ok(u) => u,
            Err(e) => {
                sc.url = v["sources"][0]["url"].as_str().unwrap_or_default().to_string();
                sc.outcome = "mismatch".into();
                sc.detail = format!("no checkable source: {e}");
                out.push(sc);
                continue;
            }
        };
        sc.url = u.to_string();
        let host = u.host_str().unwrap_or_default().to_string();
        let addrs = match public_addrs(&host) {
            Ok(a) => a,
            Err(e) => {
                sc.outcome = "unreachable".into();
                sc.detail = e;
                out.push(sc);
                continue;
            }
        };
        // Pinned to the addresses just checked; redirects only within the same host (so the pin
        // covers them), https, at most 3.
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("govbot-land/", env!("CARGO_PKG_VERSION")))
            .resolve_to_addrs(&host, &addrs)
            .redirect(reqwest::redirect::Policy::custom(|a| {
                let same = a.previous().first().and_then(|u| u.host_str()) == a.url().host_str();
                if a.previous().len() > 3 || !same || a.url().scheme() != "https" || a.url().port().is_some() { a.stop() } else { a.follow() }
            }))
            .build();
        let pat = identifier_pattern(id).expect("checked by spot_url_ok");
        match client.map_err(|e| anyhow!("{e}")).and_then(|c| Ok(c.get(u).send()?)) {
            Ok(r) if r.status().is_success() => {
                let mut body = String::new();
                let _ = r.take(5_000_000).read_to_string(&mut body);
                let title = v["title"].as_str().unwrap_or_default();
                let share = title_share(title, &body);
                if !pat.is_match(&body) {
                    sc.outcome = "mismatch".into();
                    sc.detail = format!("page ({} bytes) does not name the bill", body.len());
                } else if share < 0.7 {
                    sc.outcome = "mismatch".into();
                    sc.detail = format!("only {:.0}% of the title's words are on the page", share * 100.0);
                } else {
                    sc.outcome = "pass".into();
                    sc.detail = format!("title {:.0}% on page", share * 100.0);
                }
            }
            Ok(r) if added.contains(id) && matches!(r.status().as_u16(), 404 | 410) => {
                sc.outcome = "mismatch".into();
                sc.detail = format!("HTTP {} for a bill we don't have yet", r.status());
            }
            Ok(r) => {
                sc.outcome = "unreachable".into();
                sc.detail = format!("HTTP {}", r.status());
            }
            Err(e) => {
                sc.outcome = "unreachable".into();
                sc.detail = e.to_string();
            }
        }
        out.push(sc);
    }
    out
}

pub struct LandOptions<'a> {
    pub result_env: &'a Path,
    pub intake: &'a Path,
    pub work: &'a WorkList,
    /// The scraper repo's current `_data/<st>/`. None only for a session's first scrape.
    pub existing: Option<&'a Path>,
    pub out: &'a Path,
    pub spot_checks: usize,
}

/// More edited bills than this (and more than 10% of the bills) holds a result for a person.
const MAX_EDITED: usize = 3;

/// Run every land check on one result. `<out>/_data/<st>/` is cleared first and written only
/// when the verdict is land, so it never shows an older result.
pub fn land(o: &LandOptions) -> Result<LandReport> {
    let mut r = LandReport { verdict: "reject".into(), ..Default::default() };
    // Whatever happens below, --out never shows an earlier result's tree.
    let old = o.out.join("_data");
    if old.exists() {
        fs::remove_dir_all(&old)?;
    }
    let env: Envelope = serde_json::from_slice(&fs::read(o.result_env)?)?;
    if env.payload_type != TYPE_RESULT {
        r.check("signature", false, "not a result envelope");
        return Ok(r);
    }
    // The payload is untrusted until verified; read the job id only to find the delegation.
    let claimed: ResultManifest = match signing::decode_payload(&env).and_then(|b| Ok(serde_json::from_slice(&b)?)) {
        Ok(m) => m,
        Err(e) => {
            r.check("manifest", false, e.to_string());
            return Ok(r);
        }
    };
    let Some(job) = o.work.jobs.iter().find(|j| j.id == claimed.job_id) else {
        r.check("job", false, format!("job {:?} is not in the work list", claimed.job_id));
        return Ok(r);
    };
    let dest = o.out.join("_data").join(&job.state);
    // Delegation: the keys the publisher-signed work list names for this job, role result.
    let mut ring = Keyring::default();
    for d in &job.delegates {
        ring.add(&signing::parse_public_key(d)?, &["result"], None);
    }
    let m = match signing::verify(&env, &ring) {
        Ok(v) => {
            r.worker_keyid = v.keyid.clone();
            r.check("signature", true, format!("delegated key {}", signing::short_id(&v.keyid)));
            serde_json::from_slice::<ResultManifest>(&v.payload)?
        }
        Err(e) => {
            r.check("signature", false, e.to_string());
            return Ok(r);
        }
    };
    r.result = Some(m.clone());
    let named_key = signing::parse_public_key(&m.worker_key).map(|k| signing::key_id(&k)).unwrap_or_default();
    let matches = m.job_id == job.id && m.state == job.state && m.session == job.session && m.image == job.image
        && m.scrapers == job.scrapers && named_key == r.worker_keyid;
    if !r.check("job match", matches, "job, state, session, scrapers, image and signer are the job's") {
        return Ok(r);
    }
    if !r.check("hash format", m.tarball_sha256.len() == 64 && m.tarball_sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "a lowercase sha256") {
        return Ok(r);
    }

    // From here a failure is something a person should look at, not proof of tampering.
    r.verdict = "hold".into();
    if !r.check("finished", m.exit_code == 0 && m.stopped.is_none(), format!("exit {}, stopped {:?}", m.exit_code, m.stopped)) {
        return Ok(r);
    }
    let now = Utc::now();
    let age_ok = m.started_at <= m.finished_at
        && m.finished_at <= now + chrono::Duration::minutes(5)
        && now - m.started_at <= chrono::Duration::hours(MAX_RESULT_AGE_HOURS)
        && m.work_sequence <= o.work.freshness.sequence;
    if !r.check("recent", age_ok, format!("started {}, work list {} (current {})", m.started_at, m.work_sequence, o.work.freshness.sequence)) {
        return Ok(r);
    }
    let blob = o.intake.join("blobs").join(format!("{}.tgz", m.tarball_sha256));
    if !blob.exists() {
        r.check("tarball", false, "not uploaded yet");
        return Ok(r);
    }
    r.verdict = "reject".into();
    let actual = sha256_file(&blob)?;
    if !r.check("tarball hash", actual == m.tarball_sha256, format!("blobs/{}.tgz", signing::short_id(&m.tarball_sha256))) {
        return Ok(r);
    }
    let files = match read_tarball(&blob, &job.state) {
        Ok(f) => f,
        Err(e) => {
            r.check("tarball contents", false, e.to_string());
            return Ok(r);
        }
    };
    if !r.check("tarball contents", files.len() as u64 == m.files, format!("{} files ({} declared), safe names and sizes", files.len(), m.files)) {
        return Ok(r);
    }

    // Only the signed work list says which hosts are the legislature's; never the result, and
    // never data that earlier volunteers landed.
    let hosts: BTreeSet<String> = job.source_hosts.iter().cloned().collect();
    if hosts.is_empty() {
        r.verdict = "hold".into();
        r.check("source hosts", false, "the job lists no source_hosts, so nothing can be checked");
        return Ok(r);
    }
    let mut bad = vec![];
    let mut bills = vec![];
    let mut seen_ids = BTreeSet::new();
    for (name, bytes) in &files {
        match serde_json::from_slice::<serde_json::Value>(bytes) {
            Ok(v) => match check_shape(name, &v, job, &hosts) {
                Ok(()) => {
                    if name.starts_with("bill_") {
                        let id = v["identifier"].as_str().unwrap_or_default().to_string();
                        if !seen_ids.insert(id.clone()) {
                            bad.push(format!("{name}: a second bill {id:?}"));
                        }
                        bills.push((id, v));
                    }
                }
                Err(e) => bad.push(format!("{name}: {e}")),
            },
            Err(e) => bad.push(format!("{name}: {e}")),
        }
    }
    r.bills = bills.len();
    let shape_ok = bad.is_empty() && !bills.is_empty();
    let detail = if bills.is_empty() { "no bills".to_string() } else if bad.is_empty() { format!("{} bills, all files well formed", bills.len()) } else { format!("{} bad: {}", bad.len(), bad.iter().take(3).cloned().collect::<Vec<_>>().join("; ")) };
    if !r.check("shape", shape_ok, detail) {
        return Ok(r);
    }

    // Against the data we have: no bill may disappear, few titles may change, and the scrape
    // must be newer than what we hold (an old scrape replayed would roll actions back).
    r.verdict = "hold".into();
    match o.existing {
        Some(dir) => {
            let ex = read_existing(dir)?;
            let fresh: BTreeMap<&str, BillFacts> = bills.iter().map(|(id, v)| (id.as_str(), BillFacts::of(v))).collect();
            r.added = fresh.keys().filter(|id| !ex.bills.contains_key(**id)).map(|s| s.to_string()).collect();
            r.removed = ex.bills.keys().filter(|id| !fresh.contains_key(id.as_str())).cloned().collect();
            r.edited = ex.bills.iter().filter(|(id, old)| fresh.get(id.as_str()).is_some_and(|new| old.edited_by(new))).map(|(id, _)| id.clone()).collect();
            let edit_limit = MAX_EDITED.max(bills.len() / 10);
            let ok = r.removed.is_empty() && r.edited.len() <= edit_limit;
            if !r.check("against our data", ok, format!("{} bills now, {} before: +{} -{}, {} edited: title changed or an action or sponsor dropped (limit {edit_limit})", fresh.len(), ex.bills.len(), r.added.len(), r.removed.len(), r.edited.len())) {
                return Ok(r);
            }
            if let Some(newest) = ex.newest {
                if !r.check("newer than our data", m.started_at > newest, format!("started {}, our newest scrape {newest}", m.started_at)) {
                    return Ok(r);
                }
            }
        }
        None => {
            r.check("against our data", true, "first scrape of this session (--first-scrape): nothing to compare, an even sample only; a person reviews it");
        }
    }

    let mut seed = [0u8; 16];
    getrandom::getrandom(&mut seed).map_err(|e| anyhow!("no OS randomness: {e}"))?;
    r.spot_seed = signing::hex(&seed);
    // Under --existing, every added and edited bill is checked first (up to a cap), then the
    // usual random sample: invented bills can't hide among real ones.
    let added: BTreeSet<String> = r.added.iter().cloned().collect();
    let first: BTreeSet<String> = added.iter().chain(r.edited.iter()).cloned().collect();
    r.spot_checks = if o.spot_checks == 0 { vec![] } else { spot_check(&spot_sample(&bills, o.spot_checks, &r.spot_seed, &first), &added, &hosts) };
    let pass = r.spot_checks.iter().filter(|s| s.outcome == "pass").count();
    let mismatch = r.spot_checks.iter().filter(|s| s.outcome == "mismatch").count();
    // No mismatch, and at least half the sample confirmed: unreachable pages are not a pass.
    let sampled = r.spot_checks.len();
    let spot_ok = o.spot_checks == 0 || (mismatch == 0 && pass > 0 && pass * 2 >= sampled);
    r.check("spot check", spot_ok, format!("{pass} pass, {mismatch} mismatch, {} unreachable of {sampled} (need half to pass); hosts {hosts:?}", sampled - pass - mismatch));
    if !spot_ok {
        return Ok(r);
    }

    // Land: write the ready-to-commit tree (replaces the state's folder, as scrape.sh does).
    fs::create_dir_all(&dest)?;
    for (name, bytes) in &files {
        fs::write(dest.join(name), bytes)?;
    }
    r.out_dir = Some(dest);
    r.verdict = "land".into();
    Ok(r)
}

// ---------- one job, start to finish (used by run --once, and by the daemon later) ----------

/// Where a worker keeps its key and runs, and where it gets work and sends results.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub home: PathBuf,
    /// A signed work list file, or the intake's URL
    pub work: String,
    pub keyring: PathBuf,
    /// The intake's URL, or a local folder
    pub intake: String,
}

/// The worker's key and a verified, fresh work list.
pub struct Loaded {
    pub key: ed25519_dalek::SigningKey,
    pub public: String,
    pub keyid: String,
    pub work: WorkList,
}

impl WorkerConfig {
    pub fn load(&self) -> Result<Loaded> {
        let key = worker_key(&self.home)?;
        let public = signing::public_key_string(&key.verifying_key());
        let keyid = signing::key_id(&key.verifying_key());
        let file = fetch_work(&self.work, &self.home)?;
        let work = load_work(&file, &Keyring::load(&self.keyring)?, &self.home.join("seen.json"))?;
        Ok(Loaded { key, public, keyid, work })
    }
}

/// Send a run's signed result (`result.json` + `result.tgz` in its run folder) to the intake.
pub fn submit_run(run_dir: &Path, intake: &str) -> Result<String> {
    let env: Envelope = serde_json::from_slice(&fs::read(run_dir.join("result.json")).context("no result.json in the run folder")?)?;
    let m: ResultManifest = serde_json::from_slice(&signing::decode_payload(&env)?)?;
    let tgz = run_dir.join("result.tgz");
    if is_url(intake) {
        Ok(format!("{intake} {}", submit_http(intake, &tgz, &env)?))
    } else {
        let keyid = signing::key_id(&signing::parse_public_key(&m.worker_key)?);
        Ok(submit_local(Path::new(intake), &m.job_id, &keyid, &tgz, &m.tarball_sha256, &env)?.display().to_string())
    }
}

/// The name prefix of this home's containers (`govbot-contrib-<8 hex of the home's path>-`), so a
/// daemon cleaning up after a crash never touches another home's running scrape.
pub fn container_prefix(home: &Path) -> String {
    let path = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let h = signing::hex(&Sha256::digest(path.to_string_lossy().as_bytes()));
    format!("govbot-contrib-{}-", &h[..8])
}

/// Scrape one job, package, sign, submit. The work dir (scraped files and HTTP cache) is always
/// deleted, whatever happened, and before anything is sent. The run folder keeps `scrape.log`,
/// and for a finished scrape `result.tgz` and the signed `result.json`, so a failed send can be
/// retried with `contribute submit` without scraping again. Returns the summary.
pub fn run_job(cfg: &WorkerConfig, w: &Loaded, job: &Job) -> Result<serde_json::Value> {
    let run_id = format!("{}-{}", job.id, Utc::now().format("%Y%m%dT%H%M%SZ"));
    let dir = cfg.home.join("runs").join(&run_id);
    fs::create_dir_all(&dir)?;
    eprintln!("contribute: job {} ({} {} {}), image {}", job.id, job.state, job.session, job.scrapers.join(" "), job.image);
    let started_at = Utc::now();
    let t0 = Instant::now();
    let scraped = run_container(job, &dir.join("work"), &format!("{}{run_id}", container_prefix(&cfg.home)).to_lowercase(), &dir.join("scrape.log"))
        .and_then(|outcome| {
            let finished = outcome.exit_code == 0 && outcome.stopped.is_none();
            let files = if finished { package(&dir.join("work").join("_data"), &job.state, &dir.join("result.tgz"))? } else { 0 };
            Ok((outcome, finished, files))
        });
    let _ = fs::remove_dir_all(dir.join("work"));
    let (outcome, finished, files) = scraped?;
    let finished_at = Utc::now();
    let mut summary = serde_json::json!({
        "job": job.id, "started_at": started_at, "finished_at": finished_at,
        "exit_code": outcome.exit_code, "stopped": outcome.stopped, "files": files,
        "peak_disk_bytes": outcome.peak_disk_bytes, "net_rx_bytes": outcome.net_rx_bytes, "net_tx_bytes": outcome.net_tx_bytes,
        "wall_seconds": t0.elapsed().as_secs(), "log": dir.join("scrape.log"),
    });
    // A scrape that did not finish, or found nothing, is never sent: there is nothing to land.
    let sent = if !finished {
        Err(format!("not sent: the scrape did not finish (exit {}, stopped {:?})", outcome.exit_code, outcome.stopped))
    } else if files == 0 {
        Err("not sent: no files".to_string())
    } else {
        let tgz = dir.join("result.tgz");
        let sha = sha256_file(&tgz)?;
        let m = ResultManifest {
            version: 1,
            job_id: job.id.clone(),
            work_sequence: w.work.freshness.sequence,
            worker_key: w.public.clone(),
            state: job.state.clone(),
            session: job.session.clone(),
            scrapers: job.scrapers.clone(),
            image: job.image.clone(),
            started_at,
            finished_at,
            exit_code: outcome.exit_code,
            stopped: outcome.stopped.clone(),
            files,
            tarball_sha256: sha,
            tarball_bytes: fs::metadata(&tgz)?.len(),
            peak_disk_bytes: outcome.peak_disk_bytes,
            net_rx_bytes: outcome.net_rx_bytes,
            net_tx_bytes: outcome.net_tx_bytes,
        };
        summary["tarball_bytes"] = m.tarball_bytes.into();
        let env = signing::sign(TYPE_RESULT, &serde_json::to_vec_pretty(&m)?, &w.key);
        fs::write(dir.join("result.json"), serde_json::to_vec_pretty(&env)?)?;
        submit_run(&dir, &cfg.intake).map_err(|e| format!("not sent: {e:#}; retry with `govbot contribute submit {} --intake ...`", dir.display()))
    };
    summary["sent"] = sent.is_ok().into();
    summary["submitted"] = match sent {
        Ok(s) => s.into(),
        Err(e) => e.into(),
    };
    write_atomic(&dir.join("summary.json"), &serde_json::to_vec_pretty(&summary)?)?;
    Ok(summary)
}

// ---------- CLI ----------

#[derive(clap::Subcommand, Debug)]
pub enum ContributeCommand {
    /// Make this machine's worker key (in --home); prints the public key to send to govbot
    Init {
        #[arg(long, default_value = "govbot_data/contribute")]
        home: PathBuf,
    },
    /// Verify the work list, pick a job, scrape it in Docker with limits, sign and submit the result
    #[command(group(clap::ArgGroup::new("mode").required(true).args(["once", "daemon"])))]
    Run {
        /// Run one job and exit
        #[arg(long)]
        once: bool,
        /// Keep running: check for work every --poll-minutes, run each delegated job at most
        /// once every --every-hours, resend runs that failed to send. One daemon per --home.
        #[arg(long)]
        daemon: bool,
        #[arg(long, default_value_t = 24, requires = "daemon")]
        every_hours: u64,
        #[arg(long, default_value_t = 15, requires = "daemon")]
        poll_minutes: u64,
        /// Stop after this many jobs (for tests)
        #[arg(long, hide = true, requires = "daemon")]
        max_runs: Option<u64>,
        #[arg(long, default_value = "govbot_data/contribute")]
        home: PathBuf,
        /// The signed work list: a file, or the intake service's URL (GET /v1/work)
        #[arg(long)]
        work: String,
        /// Keyring with the publisher's key (role work)
        #[arg(long)]
        keyring: PathBuf,
        /// Where results go: the intake service's https:// URL, or a local folder (same layout)
        #[arg(long)]
        intake: String,
        /// Run this job instead of the one picked for this worker today
        #[arg(long, requires = "once")]
        job: Option<String>,
    },
    /// What this machine has done: daemon running or not, each job's last run, bytes used
    Status {
        #[arg(long, default_value = "govbot_data/contribute")]
        home: PathBuf,
        /// One JSON object instead of text
        #[arg(long)]
        json: bool,
    },
    /// Run the daemon as a background service (systemd user unit on Linux, launchd agent on macOS, scheduled task on Windows)
    Service {
        #[command(subcommand)]
        cmd: crate::contribute_service::ServiceCommand,
    },
    /// Send a finished run's signed result again (after a failed upload), without scraping again
    Submit {
        /// The run folder (<home>/runs/<job>-<time>)
        run: PathBuf,
        #[arg(long)]
        intake: String,
    },
    /// Publisher side: check a submitted result and, if it passes, write a ready-to-commit _data/<st>/.
    /// Exit 0 land, 2 hold (a person looks), 1 reject, 3 could not check (e.g. expired work list).
    #[command(group(clap::ArgGroup::new("baseline").required(true).args(["existing", "first_scrape"])))]
    Land {
        /// The result envelope (intake/results/<job>/<keyid>/<sha>.json)
        result: PathBuf,
        #[arg(long)]
        intake: PathBuf,
        #[arg(long)]
        work: PathBuf,
        #[arg(long)]
        keyring: PathBuf,
        /// The scraper repo's current _data/<st>/ (lost bills, edited titles, replays, source hosts)
        #[arg(long)]
        existing: Option<PathBuf>,
        /// There is no data for this session yet: skip the comparison with it
        #[arg(long)]
        first_scrape: bool,
        #[arg(long)]
        out: PathBuf,
        /// How many bills' source pages to fetch and check (chosen at random)
        #[arg(long, default_value_t = 5)]
        spot_checks: usize,
    },
}

pub fn worker_key(home: &Path) -> Result<ed25519_dalek::SigningKey> {
    signing::read_signing_key(&home.join("worker.key")).context("no worker key: run `govbot contribute init` first")
}

pub fn run_cli(cmd: ContributeCommand) -> Result<i32> {
    match cmd {
        ContributeCommand::Init { home } => {
            let key = signing::generate_key()?;
            signing::write_keypair(&home, "worker", &key)?;
            println!("{}", serde_json::json!({
                "key_id": signing::key_id(&key.verifying_key()),
                "public": signing::public_key_string(&key.verifying_key()),
                "next": "send the public key to govbot; once it is delegated a job, run `govbot contribute run --once`",
            }));
            Ok(0)
        }
        ContributeCommand::Run { once: _, daemon, home, work, keyring, intake, job, every_hours, poll_minutes, max_runs } => {
            let cfg = WorkerConfig { home, work, keyring, intake };
            if daemon {
                return crate::contribute_daemon::run_daemon(&cfg, &crate::contribute_daemon::Schedule {
                    every: chrono::Duration::hours(every_hours.clamp(1, 24 * 30) as i64),
                    poll: std::time::Duration::from_secs(poll_minutes.clamp(1, 24 * 60) * 60),
                    max_runs,
                })
                .map(|_| 0);
            }
            // The daemon's lock too: a daemon starting now would otherwise remove this run's
            // container as a leftover.
            fs::create_dir_all(&cfg.home)?;
            let _lock = crate::contribute_daemon::take_lock(&cfg.home)?;
            let w = cfg.load()?;
            let today = Utc::now().format("%Y-%m-%d").to_string();
            let job = match job {
                Some(id) => w.work.jobs.iter().find(|j| j.id == id && j.delegates.contains(&w.public)).ok_or_else(|| anyhow!("job {id:?} is not delegated to this worker"))?,
                None => pick_job(&w.work, &w.public, &w.keyid, &today).ok_or_else(|| anyhow!("no job in the work list is delegated to this worker ({})", signing::short_id(&w.keyid)))?,
            };
            let summary = run_job(&cfg, &w, job)?;
            println!("{summary}");
            Ok(if summary["sent"] == true { 0 } else { 1 })
        }
        ContributeCommand::Status { home, json } => crate::contribute_daemon::print_status(&home, json).map(|_| 0),
        ContributeCommand::Service { cmd } => crate::contribute_service::run(cmd).map(|_| 0),
        ContributeCommand::Submit { run, intake } => {
            println!("{}", serde_json::json!({ "submitted": submit_run(&run, &intake)? }));
            Ok(0)
        }
        ContributeCommand::Land { result, intake, work, keyring, existing, first_scrape: _, out, spot_checks } => {
            let checked = load_work_for_land(&work, &Keyring::load(&keyring)?).and_then(|w| {
                land(&LandOptions { result_env: &result, intake: &intake, work: &w, existing: existing.as_deref(), out: &out, spot_checks })
            });
            let report = match checked {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("could not check {:?}: {e:#}", result.display().to_string());
                    return Ok(3);
                }
            };
            fs::create_dir_all(&out)?;
            fs::write(out.join("land-report.json"), serde_json::to_string_pretty(&report)?)?;
            // Volunteer text is printed quoted ({:?}): no terminal escapes or workflow commands.
            for c in &report.checks {
                eprintln!("{} {:<20} {:?}", if c.ok { "ok  " } else { "FAIL" }, c.name, c.detail);
            }
            for s in &report.spot_checks {
                eprintln!("     spot {:<11} {:?} {:?} {:?}", s.outcome, s.identifier, s.url, s.detail);
            }
            println!("{}", serde_json::json!({ "verdict": report.verdict, "bills": report.bills, "added": report.added.len(), "removed": report.removed.len(), "edited": report.edited.len(), "out": report.out_dir, "report": out.join("land-report.json") }));
            Ok(match report.verdict.as_str() { "land" => 0, "hold" => 2, _ => 1 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            id: "wy-2027".into(), state: "wy".into(), session: "2027".into(), scrapers: vec!["bills".into()],
            image: "openstates/scrapers@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(), platform: "linux/amd64".into(), timeout_minutes: 60,
            cpus: 1.0, memory_mb: 2048, max_disk_mb: 1000, rpm: 30, delegates: vec![],
            source_hosts: vec!["wyoleg.gov".into()],
        }
    }

    fn bill(id: &str) -> serde_json::Value {
        serde_json::json!({
            "identifier": id, "title": "t", "legislative_session": "2027",
            "jurisdiction": {"id": "ocd-jurisdiction/country:us/state:wy/government"},
            "actions": [], "sponsorships": [], "sources": [{"url": format!("https://wyoleg.gov/Legislation/2027/{}", id.replace(' ', ""))}],
        })
    }

    #[test]
    fn windows_names_map_back_to_the_scrapers() {
        let disk = "jurisdiction_ocd-jurisdiction-country\u{f03a}us-state\u{f03a}ar-government.json";
        assert_eq!(name_from_disk(disk, true), "jurisdiction_ocd-jurisdiction-country:us-state:ar-government.json");
        assert_eq!(name_from_disk(disk, false), disk);
        assert!(!result_file_name_ok(&name_from_disk(disk, false)));
        assert_eq!(name_from_disk("bill_\u{f02a}.json", true), "bill_*.json"); // then refused by the name check
    }

    #[test]
    fn scraper_args_are_throttled_not_fastmode() {
        let a = job().scraper_args();
        assert_eq!(a, ["wy", "bills", "session=2027", "--scrape", "--rpm", "30"]);
    }

    #[test]
    fn job_validation_rejects_unpinned_image_and_bad_names() {
        let mut j = job();
        j.image = "openstates/scrapers:latest".into();
        assert!(j.validate().is_err());
        let mut j = job();
        j.image = format!("ghcr.io/evil/scrapers@sha256:{}", "b".repeat(64));
        assert!(j.validate().is_err());
        let mut j = job();
        j.state = "".into();
        assert!(j.validate().is_err());
        let mut j = job();
        j.platform = "linux/s390x".into();
        assert!(j.validate().is_err());
        let mut j = job();
        j.max_disk_mb = u64::MAX;
        assert!(j.validate().is_err());
        let mut j = job();
        j.source_hosts = vec!["Evil Host".into()];
        assert!(j.validate().is_err());
        let mut j = job();
        j.session = "2027; rm -rf /".into();
        assert!(j.validate().is_err());
        let mut j = job();
        j.state = "WY".into();
        assert!(j.validate().is_err());
        assert!(job().validate().is_ok());
    }

    #[test]
    fn shape_checks_catch_wrong_session_state_and_sources() {
        let j = job();
        let hosts: BTreeSet<String> = j.source_hosts.iter().cloned().collect();
        let check_shape = |n: &str, v: &serde_json::Value, j: &Job| check_shape(n, v, j, &hosts);
        assert!(check_shape("bill_1.json", &bill("HB 1"), &j).is_ok());
        let mut b = bill("HB 1");
        b["legislative_session"] = "2025".into();
        assert!(check_shape("bill_1.json", &b, &j).is_err());
        let mut b = bill("HB 1");
        b["jurisdiction"]["id"] = "ocd-jurisdiction/country:us/state:mt/government".into();
        assert!(check_shape("bill_1.json", &b, &j).is_err());
        let mut b = bill("HB 1");
        b["sources"] = serde_json::json!([{"url": "file:///etc/passwd"}]);
        assert!(check_shape("bill_1.json", &b, &j).is_err());
        assert!(check_shape("evil.json", &bill("HB 1"), &j).is_err());
        // Every bill needs a source the spot check could fetch, sampled or not.
        for url in ["https://example.com/HB1", "https://wyoleg.gov/AllBills#HB1", "http://wyoleg.gov/HB1", "https://wyoleg.gov:8443/HB1"] {
            let mut b = bill("HB 1");
            b["sources"] = serde_json::json!([{"url": url}]);
            assert!(check_shape("bill_1.json", &b, &j).unwrap_err().contains("no checkable source"), "{url}");
        }
        // Any source will do, not just the first (TX lists an ftp:// file first).
        let mut b = bill("HB 1");
        b["sources"] = serde_json::json!([{"url": "ftp://ftp.legis.example/HB1.xml"}, {"url": "https://wyoleg.gov/History.aspx?Bill=HB1"}]);
        assert!(check_shape("bill_1.json", &b, &j).is_ok());
    }

    #[test]
    fn identifier_pattern_matches_common_spellings() {
        let p = identifier_pattern("SF0001").unwrap();
        for ok in ["SF0001", "SF 1", "S.F. 1", "sf1 is", "(SF 0001)"] {
            assert!(p.is_match(ok), "{ok}");
        }
        for no in ["SF 10", "SF0011", "HSF 1", "SF 12"] {
            assert!(!p.is_match(no), "{no}");
        }
        assert!(identifier_pattern("HB 304").unwrap().is_match("House Bill HB304"));
    }

    /// A delegated worker's signed result for two bills, in a local intake.
    type Tamper = Box<dyn Fn(&mut Fixture)>;

    struct Fixture {
        _d: tempfile::TempDir,
        root: PathBuf,
        worker: ed25519_dalek::SigningKey,
        work: WorkList,
        m: ResultManifest,
        intake: PathBuf,
        res: PathBuf,
        out: PathBuf,
        existing: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            Self::with_bills(|_| {})
        }

        /// A fixture whose two scraped bills (HB 1, HB 2) first pass through `edit`.
        fn with_bills(edit: impl Fn(&mut serde_json::Value)) -> Self {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().to_path_buf();
            let data = root.join("data");
            fs::create_dir_all(data.join("wy")).unwrap();
            for (n, id) in [("bill_b.json", "HB 2"), ("bill_a.json", "HB 1")] {
                let mut b = bill(id);
                edit(&mut b);
                fs::write(data.join("wy").join(n), serde_json::to_vec(&b).unwrap()).unwrap();
            }
            let tgz = root.join("1.tgz");
            assert_eq!(package(&data, "wy", &tgz).unwrap(), 2);
            let worker = signing::generate_key().unwrap();
            let mut j = job();
            j.delegates = vec![signing::public_key_string(&worker.verifying_key())];
            let now = Utc::now();
            let m = ResultManifest {
                version: 1, job_id: j.id.clone(), work_sequence: 1, worker_key: j.delegates[0].clone(),
                state: "wy".into(), session: "2027".into(), scrapers: j.scrapers.clone(), image: j.image.clone(),
                started_at: now, finished_at: now, exit_code: 0, stopped: None, files: 2, tarball_sha256: sha256_file(&tgz).unwrap(),
                tarball_bytes: 0, peak_disk_bytes: 0, net_rx_bytes: 0, net_tx_bytes: 0,
            };
            let intake = root.join("intake");
            fs::create_dir_all(intake.join("blobs")).unwrap();
            fs::copy(&tgz, intake.join("blobs").join(format!("{}.tgz", m.tarball_sha256))).unwrap();
            let work = WorkList { version: 1, freshness: Freshness { subject: "work".into(), sequence: 1, issued_at: now, expires_at: now }, jobs: vec![j] };
            let existing = root.join("existing");
            fs::create_dir_all(&existing).unwrap();
            for (n, id) in [("bill_1.json", "HB 1"), ("bill_2.json", "HB 2")] {
                fs::write(existing.join(n), serde_json::to_vec(&bill(id)).unwrap()).unwrap();
            }
            let mut f = Fixture { res: root.join("res.json"), out: root.join("out"), _d: d, root, worker, work, m, intake, existing };
            f.sign();
            f
        }

        /// (Re-)sign the manifest with the worker key.
        fn sign(&mut self) {
            let env = signing::sign(TYPE_RESULT, &serde_json::to_vec(&self.m).unwrap(), &self.worker);
            fs::write(&self.res, serde_json::to_vec(&env).unwrap()).unwrap();
        }

        fn land(&self, existing: bool) -> LandReport {
            land(&LandOptions {
                result_env: &self.res, intake: &self.intake, work: &self.work,
                existing: existing.then_some(self.existing.as_path()), out: &self.out, spot_checks: 0,
            })
            .unwrap()
        }
    }

    #[test]
    fn package_is_deterministic() {
        let f = Fixture::new();
        let data = f.root.join("data");
        let t2 = f.root.join("2.tgz");
        package(&data, "wy", &t2).unwrap();
        assert_eq!(sha256_file(&t2).unwrap(), f.m.tarball_sha256);
    }

    #[cfg(unix)]
    #[test]
    fn package_refuses_links_out_of_the_work_dir() {
        let d = tempfile::tempdir().unwrap();
        let secret = d.path().join("home-ssh");
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("id_ed25519.json"), b"SECRET").unwrap();
        let data = d.path().join("data");
        fs::create_dir_all(&data).unwrap();
        // The folder itself a link to a host folder.
        std::os::unix::fs::symlink(&secret, data.join("ar")).unwrap();
        let e = package(&data, "ar", &d.path().join("x.tgz")).unwrap_err().to_string();
        assert!(e.contains("not a plain folder"), "{e}");
        // A file link, and a hard link, inside a real folder.
        fs::create_dir_all(data.join("wy")).unwrap();
        std::os::unix::fs::symlink(secret.join("id_ed25519.json"), data.join("wy/bill_x.json")).unwrap();
        assert!(package(&data, "wy", &d.path().join("x.tgz")).unwrap_err().to_string().contains("not a plain file"));
        fs::remove_file(data.join("wy/bill_x.json")).unwrap();
        fs::hard_link(secret.join("id_ed25519.json"), data.join("wy/bill_x.json")).unwrap();
        assert!(package(&data, "wy", &d.path().join("x.tgz")).unwrap_err().to_string().contains("hard link"));
        fs::remove_file(data.join("wy/bill_x.json")).unwrap();
        fs::create_dir_all(data.join("wy/sub")).unwrap();
        assert!(package(&data, "wy", &d.path().join("x.tgz")).unwrap_err().to_string().contains("not a plain file"));
    }

    #[test]
    fn a_delegated_finished_result_lands() {
        let f = Fixture::new();
        let r = f.land(true);
        assert_eq!(r.verdict, "land", "{:?}", r.checks);
        assert!(f.out.join("_data/wy/bill_a.json").exists());
        let first = f.land(false);
        assert_eq!(first.verdict, "land", "{:?}", first.checks);
    }

    #[test]
    fn unfinished_old_or_unuploaded_results_are_held() {
        let cases: Vec<(&str, Tamper)> = vec![
            ("finished", Box::new(|f| f.m.exit_code = 1)),
            ("finished", Box::new(|f| f.m.stopped = Some("timeout 60 min".into()))),
            ("recent", Box::new(|f| f.m.started_at = Utc::now() - chrono::Duration::hours(100))),
            ("recent", Box::new(|f| f.m.work_sequence = 2)),
            ("tarball", Box::new(|f| fs::remove_file(f.intake.join("blobs").join(format!("{}.tgz", f.m.tarball_sha256))).unwrap())),
        ];
        for (check, change) in cases {
            let mut f = Fixture::new();
            change(&mut f);
            f.sign();
            let r = f.land(true);
            assert_eq!(r.verdict, "hold", "{check}: {:?}", r.checks);
            assert_eq!(r.checks.last().unwrap().name, check);
            assert!(!f.out.join("_data/wy").exists(), "a held result leaves no tree");
        }
    }

    #[test]
    fn lost_bills_many_edits_and_replays_are_held() {
        // A bill we have is missing from the result.
        let f = Fixture::new();
        fs::write(f.existing.join("bill_3.json"), serde_json::to_vec(&bill("HB 3")).unwrap()).unwrap();
        let r = f.land(true);
        assert_eq!((r.verdict.as_str(), r.removed.clone()), ("hold", vec!["HB 3".to_string()]));
        // Titles rewritten: within the limit is fine; past it holds.
        let f = Fixture::new();
        for (i, n) in ["bill_1.json", "bill_2.json"].iter().enumerate() {
            let mut b = bill(&format!("HB {}", i + 1));
            b["title"] = "old title".into();
            fs::write(f.existing.join(n), serde_json::to_vec(&b).unwrap()).unwrap();
        }
        assert_eq!(f.land(true).verdict, "land"); // 2 edits <= 3
        for i in 3..=6 {
            let mut b = bill(&format!("HB {i}"));
            b["title"] = "x".into();
            fs::write(f.existing.join(format!("bill_{i}.json")), serde_json::to_vec(&b).unwrap()).unwrap();
        }
        assert_eq!(f.land(true).verdict, "hold");
        // Our data is newer than the result: an old scrape replayed.
        let f = Fixture::new();
        let mut b = bill("HB 1");
        b["scraped_at"] = (Utc::now() + chrono::Duration::minutes(1)).to_rfc3339().into();
        fs::write(f.existing.join("bill_1.json"), serde_json::to_vec(&b).unwrap()).unwrap();
        let r = f.land(true);
        assert_eq!((r.verdict.as_str(), r.checks.last().unwrap().name.as_str()), ("hold", "newer than our data"));
    }

    #[test]
    fn wrong_signer_tampering_and_miscounts_are_rejected() {
        // A key that is not delegated, even with a valid signature.
        let mut f = Fixture::new();
        f.worker = signing::generate_key().unwrap();
        f.sign();
        assert_eq!(f.land(true).verdict, "reject");
        // A delegate naming another key as the worker.
        let mut f = Fixture::new();
        f.m.worker_key = signing::public_key_string(&signing::generate_key().unwrap().verifying_key());
        f.sign();
        assert_eq!(f.land(true).verdict, "reject");
        // A declared file count that doesn't match.
        let mut f = Fixture::new();
        f.m.files = 3;
        f.sign();
        assert_eq!(f.land(true).verdict, "reject");
        // A tarball that no longer matches its hash.
        let f = Fixture::new();
        fs::write(f.intake.join("blobs").join(format!("{}.tgz", f.m.tarball_sha256)), b"not the same").unwrap();
        assert_eq!(f.land(true).verdict, "reject");
    }

    #[test]
    fn local_intake_keeps_one_result_per_signer() {
        let f = Fixture::new();
        let env: Envelope = serde_json::from_slice(&fs::read(&f.res).unwrap()).unwrap();
        let tgz = f.intake.join("blobs").join(format!("{}.tgz", f.m.tarball_sha256));
        let a = submit_local(&f.intake, "wy-2027", "aaaa", &tgz, &f.m.tarball_sha256, &env).unwrap();
        let b = submit_local(&f.intake, "wy-2027", "bbbb", &tgz, &f.m.tarball_sha256, &env).unwrap();
        assert_ne!(a, b);
        assert!(a.exists() && b.exists());
    }

    #[test]
    fn spot_check_only_fetches_allowed_hosts_and_urls_that_name_the_bill() {
        let hosts: BTreeSet<String> = ["wyoleg.gov".to_string()].into();
        assert!(spot_url_ok("https://wyoleg.gov/Legislation/2027/SF0001", "SF0001", &hosts).is_ok());
        assert!(spot_url_ok("https://wyoleg.gov/Legislation/2027/SF0001", "SF 1", &hosts).is_ok());
        let bad = [
            ("https://evil.example/SF0001", "not one of"),
            ("http://wyoleg.gov/Legislation/2027/SF0001", "not https"),
            ("https://169.254.169.254/latest/meta-data/SF0001", "not one of"),
            ("https://wyoleg.gov/Legislation/2027/AllBills", "does not name"),
            ("https://wyoleg.gov/Legislation/2027/SF0011", "does not name"),
            ("https://wyoleg.gov@evil.example/SF0001", "not one of"),
        ];
        for (url, why) in bad {
            let e = spot_url_ok(url, "SF0001", &hosts).unwrap_err();
            assert!(e.contains(why), "{url}: {e}");
        }
        assert!(public_addrs("localhost").is_err());
        for ip in ["127.0.0.1", "10.0.0.1", "169.254.169.254", "0.1.2.3", "100.64.0.1", "::1", "fd00::1", "fe80::1", "::ffff:169.254.169.254", "::ffff:10.0.0.1", "224.0.0.1"] {
            assert!(!ip_is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(ip_is_public("93.184.216.34".parse().unwrap()));
        // A sampled bill with no checkable source is a mismatch, never neutral (no fetch made).
        let mut b = bill("HB 1");
        b["sources"] = serde_json::json!([{"url": "https://example.com/HB1"}]);
        let bills = [("HB 1".to_string(), b)];
        let sc = spot_check(&spot_sample(&bills, 5, "seed", &BTreeSet::new()), &BTreeSet::new(), &hosts);
        assert_eq!(sc[0].outcome, "mismatch");
    }

    #[test]
    fn fake_sources_duplicates_and_missing_hosts_do_not_land() {
        // One real-looking bill, one pointing off the allowlist: rejected at shape, sampled or not.
        let f = Fixture::with_bills(|b| {
            if b["identifier"] == "HB 2" {
                b["sources"] = serde_json::json!([{"url": "https://example.com/HB2"}]);
            }
        });
        let r = f.land(false);
        assert_eq!((r.verdict.as_str(), r.checks.last().unwrap().name.as_str()), ("reject", "shape"));
        // Two bills with the same identifier.
        let f = Fixture::with_bills(|b| {
            b["identifier"] = "HB 1".into();
            b["sources"] = serde_json::json!([{"url": "https://wyoleg.gov/Legislation/2027/HB1"}]);
        });
        let r = f.land(false);
        assert_eq!(r.verdict, "reject");
        assert!(r.checks.last().unwrap().detail.contains("a second bill"), "{:?}", r.checks);
        // A job without source_hosts: nothing can be checked, so a person looks.
        let mut f = Fixture::new();
        f.work.jobs[0].source_hosts.clear();
        assert_eq!(f.land(false).verdict, "hold");
    }

    #[test]
    fn added_and_edited_bills_are_sampled_first() {
        let bills: Vec<(String, serde_json::Value)> = (1..=200).map(|i| (format!("HB {i}"), bill(&format!("HB {i}")))).collect();
        let first: BTreeSet<String> = (190..=200).map(|i| format!("HB {i}")).collect();
        let s = spot_sample(&bills, 5, "seed", &first);
        assert_eq!(s.len(), 16);
        assert!(s[..11].iter().all(|(id, _)| first.contains(id)));
        assert!(s[11..].iter().all(|(id, _)| !first.contains(id)));
        // Past the cap: the cap, then the random 5.
        let many: BTreeSet<String> = (1..=100).map(|i| format!("HB {i}")).collect();
        assert_eq!(spot_sample(&bills, 5, "seed", &many).len(), MAX_PRIORITY_CHECKS + 5);
    }

    #[test]
    fn dropped_actions_or_sponsors_count_as_edits_added_ones_do_not() {
        let mut old = bill("HB 1");
        old["actions"] = serde_json::json!([{"date": "2027-01-10", "description": "Filed"}]);
        old["sponsorships"] = serde_json::json!([{"name": "A. Person", "primary": true}]);
        let base = BillFacts::of(&old);
        let mut grown = old.clone();
        grown["actions"].as_array_mut().unwrap().push(serde_json::json!({"date": "2027-01-20", "description": "Passed"}));
        assert!(!base.edited_by(&BillFacts::of(&grown)));
        let mut rewritten = old.clone();
        rewritten["actions"][0]["description"] = "Withdrawn".into();
        assert!(base.edited_by(&BillFacts::of(&rewritten)));
        let mut responsored = old.clone();
        responsored["sponsorships"][0]["name"] = "B. Other".into();
        assert!(base.edited_by(&BillFacts::of(&responsored)));
    }

    #[test]
    fn service_urls_need_https_except_localhost() {
        assert!(check_service_url("https://intake.getgovbot.org").is_ok());
        assert!(check_service_url("http://127.0.0.1:8787").is_ok());
        assert!(check_service_url("http://intake.getgovbot.org").is_err());
    }

    #[test]
    fn identifiers_are_plain() {
        for ok in ["HB 1", "SJR 2", "HB 1001-A", "SF0001"] {
            assert!(identifier_ok(ok), "{ok}");
        }
        for bad in ["HB 1\n::add-mask::x", "HB\u{1b}[31m1", "", "HB/1"] {
            assert!(!identifier_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn picks_only_delegated_jobs() {
        let now = Utc::now();
        let mut a = job();
        a.delegates = vec!["ed25519:me".into()];
        let mut b = job();
        b.id = "mt-2027".into();
        let w = WorkList { version: 1, freshness: Freshness { subject: "work".into(), sequence: 1, issued_at: now, expires_at: now }, jobs: vec![a, b] };
        assert_eq!(pick_job(&w, "ed25519:me", "id", "2026-12-05").unwrap().id, "wy-2027");
        assert!(pick_job(&w, "ed25519:other", "id", "2026-12-05").is_none());
    }

    #[test]
    fn title_share_catches_an_edited_title() {
        let page = "<td>SB 8</td><td>TO PROVIDE THAT BOARDS CHARGED WITH THE MANAGEMENT OF PENAL OR CORRECTIONAL INSTITUTIONS</td>";
        assert!(title_share("To provide that boards charged with the management of penal or correctional institutions", page) > 0.99);
        assert!(title_share("To abolish the state income tax and repeal all property taxes", page) < 0.3);
        assert_eq!(title_share("Budget", page), 1.0);
    }

    #[test]
    fn docker_bytes_parse() {
        assert_eq!(parse_docker_bytes("1.5MB"), 1_500_000);
        assert_eq!(parse_docker_bytes("340kB"), 340_000);
        assert_eq!(parse_docker_bytes("12B"), 12);
    }
}
