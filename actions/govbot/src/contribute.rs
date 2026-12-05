//! `govbot contribute`: P2P scraping on a volunteer's machine, and the publisher's land check.
//!
//! Flow (design: `/mnt/ops/reports/p2p/design.md` on the team VM):
//!
//! 1. The publisher signs a work list (`work` role): jobs = state, session, scrapers, the pinned
//!    image digest, limits, and the volunteer keys delegated to each job (TUF-style delegation:
//!    the publisher vouches for who may scrape what, so no voting is needed).
//! 2. `contribute run --once` (volunteer): verify the work list, pick a job, run the OpenStates
//!    image in Docker with CPU, memory, disk and time limits, package `_data/<st>/` as a
//!    deterministic tarball, sign a result manifest with the worker key, and put both in the
//!    intake (a local folder for now; later the Cloudflare Worker + R2, then Iroh to seed nodes).
//! 3. `contribute land` (publisher): verify the result against the work list's delegation, check
//!    the tarball (hash, safe paths, sizes), check every file's shape, refuse a shrink against
//!    the data we have, spot-check a few bills' source URLs, then write a ready-to-commit
//!    `_data/<st>/` tree plus a land report. Nothing here pushes anywhere.

use crate::signing::{self, Envelope, Freshness, Keyring, TYPE_RESULT, TYPE_WORK};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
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
    /// Pinned by digest: `openstates/scrapers@sha256:...`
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
        bail!("{what} '{s}' may only contain letters, digits, '.', '_' and '-'");
    }
    Ok(())
}

impl Job {
    fn validate(&self) -> Result<()> {
        validate_safe_name("job id", &self.id)?;
        validate_safe_name("session", &self.session)?;
        if self.state.len() > 4 || !self.state.bytes().all(|b| b.is_ascii_lowercase()) {
            bail!("state '{}' must be a short lowercase code", self.state);
        }
        for s in &self.scrapers {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                bail!("scraper '{s}' must be a lowercase name");
            }
        }
        // Only a digest-pinned image runs: a tag could be moved under the volunteer.
        if !self.image.contains("@sha256:") || self.image.starts_with('-') {
            bail!("image must be pinned by digest (name@sha256:...), got {}", self.image);
        }
        if self.cpus <= 0.0 || self.memory_mb < 256 || self.max_disk_mb == 0 || self.timeout_minutes == 0 {
            bail!("job {} has no usable limits", self.id);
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

/// Verify a signed work list against the publisher keyring, with rollback/expiry protection.
pub fn load_work(path: &Path, keyring: &Keyring, seen_file: &Path) -> Result<WorkList> {
    let env: Envelope = serde_json::from_slice(&fs::read(path).with_context(|| format!("reading {}", path.display()))?)?;
    if env.payload_type != TYPE_WORK {
        bail!("{} is not a work list", path.display());
    }
    let v = signing::verify(&env, keyring)?;
    let work: WorkList = serde_json::from_slice(&v.payload).context("work list payload")?;
    signing::check_freshness(&work.freshness, "work", TYPE_WORK, &v.payload, seen_file, Utc::now())?;
    for j in &work.jobs {
        j.validate()?;
    }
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

/// Run as the volunteer's own user (the owner of the work dir), not root: with every capability
/// dropped root could not write the mount anyway, and the files it leaves belong to the volunteer.
#[cfg(unix)]
fn user_args(dir: &Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    match fs::metadata(dir) {
        Ok(m) => vec!["--user".into(), format!("{}:{}", m.uid(), m.gid()), "-e".into(), "HOME=/tmp".into()],
        Err(_) => vec![],
    }
}

#[cfg(not(unix))]
fn user_args(_dir: &Path) -> Vec<String> {
    vec![]
}

/// Run the job's container with limits; stop it on timeout or disk limit.
pub fn run_container(job: &Job, work_dir: &Path, name: &str, log: &Path) -> Result<RunOutcome> {
    let data = work_dir.join("_data");
    let cache = work_dir.join("_cache");
    fs::create_dir_all(&data)?;
    fs::create_dir_all(&cache)?;
    let mount = |host: &Path, inside: &str| -> Result<String> {
        Ok(format!("{}:{}", fs::canonicalize(host)?.display(), inside))
    };
    let logf = fs::File::create(log)?;
    let mut cmd = Command::new("docker");
    cmd.args(["run", "--rm", "--name", name, "--platform", &job.platform])
        .args(["--cpus", &job.cpus.to_string(), "--memory", &format!("{}m", job.memory_mb)])
        .args(["--pids-limit", "512", "--security-opt", "no-new-privileges", "--cap-drop", "ALL"])
        .args(user_args(&data))
        .args(["-v", &mount(&data, "/opt/openstates/openstates/_data")?])
        .args(["-v", &mount(&cache, "/opt/openstates/openstates/_cache")?])
        .arg(&job.image)
        .args(job.scraper_args())
        .stdin(Stdio::null())
        .stdout(logf.try_clone()?)
        .stderr(logf);
    let mut child = cmd.spawn().context("starting docker (is Docker installed and running?)")?;
    let start = Instant::now();
    let limit_bytes = job.max_disk_mb * 1_000_000;
    let mut out = RunOutcome { exit_code: -1, stopped: None, peak_disk_bytes: 0, net_rx_bytes: 0, net_tx_bytes: 0 };
    let mut last_stats = Instant::now() - Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait()? {
            out.exit_code = status.code().unwrap_or(-1);
            break;
        }
        let size = dir_size(work_dir);
        out.peak_disk_bytes = out.peak_disk_bytes.max(size);
        if out.stopped.is_none() {
            if size > limit_bytes {
                out.stopped = Some(format!("disk limit {} MB", job.max_disk_mb));
            } else if start.elapsed() > Duration::from_secs(job.timeout_minutes * 60) {
                out.stopped = Some(format!("timeout {} min", job.timeout_minutes));
            }
            if out.stopped.is_some() {
                let _ = Command::new("docker").args(["kill", name]).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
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

/// A deterministic .tgz of `<data>/<state>/` (sorted names, zero mtimes and owners), so the
/// same files always give the same hash. Paths inside are `<state>/<file>`.
pub fn package(data_dir: &Path, state: &str, out: &Path) -> Result<u64> {
    let src = data_dir.join(state);
    let mut names: Vec<String> = match fs::read_dir(&src) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => vec![],
    };
    names.sort();
    let gz = flate2::write::GzEncoder::new(fs::File::create(out)?, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for n in &names {
        let bytes = fs::read(src.join(n))?;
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

/// The local stand-in for the intake (later: Cloudflare Worker + R2, then Iroh to seed nodes).
/// Layout: `blobs/<sha256>.tgz` (content-addressed) and `results/<job>/<sha256>.json` (envelope).
pub fn submit_local(intake: &Path, job_id: &str, tarball: &Path, sha: &str, env: &Envelope) -> Result<PathBuf> {
    fs::create_dir_all(intake.join("blobs"))?;
    fs::create_dir_all(intake.join("results").join(job_id))?;
    fs::copy(tarball, intake.join("blobs").join(format!("{sha}.tgz")))?;
    let p = intake.join("results").join(job_id).join(format!("{sha}.json"));
    fs::write(&p, serde_json::to_string_pretty(env)?)?;
    Ok(p)
}

fn is_url(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// Submit to the intake service (actions/p2p-intake): POST the signed result, then PUT the
/// tarball where it says. The service stores a blob only for a result a delegated key signed.
pub fn submit_http(base: &str, tarball: &Path, env: &Envelope) -> Result<String> {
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
        bail!("intake refused the result ({status}): {}", body["error"]);
    }
    let upload = body["upload"].as_str().ok_or_else(|| anyhow!("intake gave no upload path"))?;
    let bytes = fs::read(tarball)?;
    let r = c.put(format!("{base}{upload}")).body(bytes).send()?;
    if !r.status().is_success() {
        bail!("intake refused the tarball ({}): {}", r.status(), r.text().unwrap_or_default());
    }
    Ok(body["stored"].as_str().unwrap_or_default().to_string())
}

/// The work list from a file, or from the intake's `GET /v1/work` (saved into `home`).
fn fetch_work(work: &str, home: &Path) -> Result<PathBuf> {
    if !is_url(work) {
        return Ok(PathBuf::from(work));
    }
    let url = if work.ends_with("/v1/work") { work.to_string() } else { format!("{}/v1/work", work.trim_end_matches('/')) };
    let r = reqwest::blocking::Client::builder().timeout(Duration::from_secs(60)).build()?.get(&url).send()?;
    if !r.status().is_success() {
        bail!("fetching the work list from {url}: {}", r.status());
    }
    let p = home.join("work.signed.json");
    fs::write(&p, r.bytes()?)?;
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
    /// pass (page names the bill), mismatch (page does not), unreachable (error or blocked)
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
    pub spot_checks: Vec<SpotCheck>,
    pub bills: usize,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub out_dir: Option<PathBuf>,
}

impl LandReport {
    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) -> bool {
        self.checks.push(Check { name: name.into(), ok, detail: detail.into() });
        ok
    }
}

const MAX_FILE_BYTES: u64 = 20_000_000;
const MAX_TOTAL_BYTES: u64 = 2_000_000_000;

/// Read and check every entry of a result tarball: regular files only, at `<state>/<name>.json`,
/// size-capped. Returns (name, bytes).
fn read_tarball(path: &Path, state: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(path)?));
    let mut out = vec![];
    let mut total = 0u64;
    for e in ar.entries()? {
        let mut e = e?;
        if e.header().entry_type() != tar::EntryType::Regular {
            bail!("tarball holds a non-regular entry");
        }
        let p = e.path()?.to_string_lossy().into_owned();
        let name = p
            .strip_prefix(&format!("{state}/"))
            .ok_or_else(|| anyhow!("entry {p} is outside {state}/"))?
            .to_string();
        if name.contains('/') || name.starts_with('.') || !name.ends_with(".json")
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
        {
            bail!("unexpected file name {p}");
        }
        let size = e.header().size()?;
        total += size;
        if size > MAX_FILE_BYTES || total > MAX_TOTAL_BYTES {
            bail!("tarball too large at {p}");
        }
        let mut b = Vec::with_capacity(size as usize);
        e.read_to_end(&mut b)?;
        out.push((name, b));
    }
    Ok(out)
}

fn is_http_url(v: &serde_json::Value) -> bool {
    v.as_str().map(|s| s.starts_with("https://") || s.starts_with("http://")).unwrap_or(false)
}

/// The shape OpenStates writes for each kind of file (the parts later stages rely on). Full JSON
/// Schema validation against actions/scrape/schemas/ is a follow-up.
fn check_shape(name: &str, v: &serde_json::Value, job: &Job) -> std::result::Result<(), String> {
    let juris = format!("ocd-jurisdiction/country:us/state:{}/government", job.state);
    let obj = v.as_object().ok_or("not a JSON object")?;
    let s = |k: &str| obj.get(k).and_then(|x| x.as_str());
    let arr = |k: &str| obj.get(k).map(|x| x.is_array()).unwrap_or(false);
    let sources_ok = obj.get("sources").and_then(|x| x.as_array()).map(|a| !a.is_empty() && a.iter().all(|s| is_http_url(&s["url"]))).unwrap_or(false);
    if name.starts_with("bill_") {
        if s("identifier").map(str::is_empty).unwrap_or(true) || s("title").is_none() {
            return Err("bill without identifier or title".into());
        }
        if s("legislative_session") != Some(job.session.as_str()) {
            return Err(format!("bill session {:?}, job session {}", s("legislative_session"), job.session));
        }
        if obj.get("jurisdiction").and_then(|j| j.get("id")).and_then(|x| x.as_str()) != Some(juris.as_str()) {
            return Err("bill from another jurisdiction".into());
        }
        if !arr("actions") || !arr("sponsorships") || !sources_ok {
            return Err("bill without actions, sponsorships or http(s) sources".into());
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

fn bill_identifiers_in_dir(dir: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("bill_") && n.ends_with(".json") {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&fs::read(e.path()).unwrap_or_default()) {
                    if let Some(id) = v["identifier"].as_str() {
                        ids.insert(id.to_string());
                    }
                }
            }
        }
    }
    ids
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

fn spot_check(bills: &[(String, serde_json::Value)], n: usize, seed: &str) -> Vec<SpotCheck> {
    let mut ranked: Vec<&(String, serde_json::Value)> = bills.iter().collect();
    ranked.sort_by_key(|(id, _)| signing::hex(&Sha256::digest(format!("{seed}|{id}"))));
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("govbot-land/", env!("CARGO_PKG_VERSION")))
        .build();
    let mut out = vec![];
    for (id, v) in ranked.into_iter().take(n) {
        let url = v["sources"][0]["url"].as_str().unwrap_or_default().to_string();
        let mut sc = SpotCheck { identifier: id.clone(), url: url.clone(), ..Default::default() };
        let Some(pat) = identifier_pattern(id) else {
            sc.outcome = "unreachable".into();
            sc.detail = "identifier has no letters+number form".into();
            out.push(sc);
            continue;
        };
        match client.as_ref().map_err(|e| anyhow!("{e}")).and_then(|c| Ok(c.get(&url).send()?)) {
            Ok(r) if r.status().is_success() => {
                let body = r.text().unwrap_or_default();
                let title = v["title"].as_str().unwrap_or_default();
                let share = title_share(title, &body);
                if !pat.is_match(&body) {
                    sc.outcome = "mismatch".into();
                    sc.detail = format!("page ({} bytes) does not name {id}", body.len());
                } else if share < 0.7 {
                    sc.outcome = "mismatch".into();
                    sc.detail = format!("only {:.0}% of the title's words are on the page", share * 100.0);
                } else {
                    sc.outcome = "pass".into();
                    sc.detail = format!("title {:.0}% on page", share * 100.0);
                }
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
    pub existing: Option<&'a Path>,
    pub out: &'a Path,
    pub spot_checks: usize,
}

/// Run every land check on one result. Writes `<out>/_data/<st>/` only when the verdict is land.
pub fn land(o: &LandOptions) -> Result<LandReport> {
    let mut r = LandReport { verdict: "reject".into(), ..Default::default() };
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
        r.check("job", false, format!("job {} is not in the work list", claimed.job_id));
        return Ok(r);
    };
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
    let matches = m.state == job.state && m.session == job.session && m.image == job.image && m.scrapers == job.scrapers;
    if !r.check("job match", matches, "state, session, scrapers and image are the job's") {
        return Ok(r);
    }
    if !r.check("hash format", m.tarball_sha256.len() == 64 && m.tarball_sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "a lowercase sha256") {
        return Ok(r);
    }
    let blob = o.intake.join("blobs").join(format!("{}.tgz", m.tarball_sha256));
    let actual = sha256_file(&blob).unwrap_or_default();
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
    r.check("tarball contents", files.len() as u64 == m.files, format!("{} files, safe names and sizes", files.len()));

    let mut bad = vec![];
    let mut bills = vec![];
    for (name, bytes) in &files {
        match serde_json::from_slice::<serde_json::Value>(bytes) {
            Ok(v) => match check_shape(name, &v, job) {
                Ok(()) => {
                    if name.starts_with("bill_") {
                        bills.push((v["identifier"].as_str().unwrap_or_default().to_string(), v));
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

    // Shrink guard (as scrape.sh): fewer distinct bills than the data we have = hold.
    let fresh: BTreeSet<String> = bills.iter().map(|(id, _)| id.clone()).collect();
    r.verdict = "hold".into();
    if let Some(existing) = o.existing {
        let old = bill_identifiers_in_dir(existing);
        r.added = fresh.difference(&old).cloned().collect();
        r.removed = old.difference(&fresh).cloned().collect();
        let ok = fresh.len() >= old.len();
        r.check("shrink guard", ok, format!("{} bills now, {} before, +{} -{}", fresh.len(), old.len(), r.added.len(), r.removed.len()));
        if !ok {
            return Ok(r);
        }
    } else {
        r.check("shrink guard", true, "no existing data given (first scrape)");
    }

    r.spot_checks = spot_check(&bills, o.spot_checks, &m.tarball_sha256);
    let pass = r.spot_checks.iter().filter(|s| s.outcome == "pass").count();
    let mismatch = r.spot_checks.iter().filter(|s| s.outcome == "mismatch").count();
    let spot_ok = o.spot_checks == 0 || (pass > 0 && mismatch == 0);
    r.check("spot check", spot_ok, format!("{pass} pass, {mismatch} mismatch, {} unreachable", r.spot_checks.len() - pass - mismatch));
    if !spot_ok {
        return Ok(r);
    }

    // Land: write the ready-to-commit tree (replaces the state's folder, as scrape.sh does).
    let dest = o.out.join("_data").join(&job.state);
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::create_dir_all(&dest)?;
    for (name, bytes) in &files {
        fs::write(dest.join(name), bytes)?;
    }
    r.out_dir = Some(dest);
    r.verdict = "land".into();
    Ok(r)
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
    Run {
        /// Run one job and exit (the only mode so far; --daemon comes later)
        #[arg(long, required = true)]
        once: bool,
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
        #[arg(long)]
        job: Option<String>,
    },
    /// Publisher side: check a submitted result and, if it passes, write a ready-to-commit _data/<st>/.
    /// Exit 0 land, 2 hold (a person looks), 1 reject.
    Land {
        /// The result envelope (intake/results/<job>/<sha>.json)
        result: PathBuf,
        #[arg(long)]
        intake: PathBuf,
        #[arg(long)]
        work: PathBuf,
        #[arg(long)]
        keyring: PathBuf,
        /// The scraper repo's current _data/<st>/ (for the shrink guard and diff)
        #[arg(long)]
        existing: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
        /// How many bills' source pages to fetch and check
        #[arg(long, default_value_t = 5)]
        spot_checks: usize,
    },
}

fn worker_key(home: &Path) -> Result<ed25519_dalek::SigningKey> {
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
        ContributeCommand::Run { once: _, home, work, keyring, intake, job } => {
            let key = worker_key(&home)?;
            let public = signing::public_key_string(&key.verifying_key());
            let keyid = signing::key_id(&key.verifying_key());
            let work = fetch_work(&work, &home)?;
            let w = load_work(&work, &Keyring::load(&keyring)?, &home.join("seen.json"))?;
            let today = Utc::now().format("%Y-%m-%d").to_string();
            let job = match job {
                Some(id) => w.jobs.iter().find(|j| j.id == id && j.delegates.contains(&public)).ok_or_else(|| anyhow!("job {id} is not delegated to this worker"))?,
                None => pick_job(&w, &public, &keyid, &today).ok_or_else(|| anyhow!("no job in the work list is delegated to this worker ({})", signing::short_id(&keyid)))?,
            };
            let run_id = format!("{}-{}", job.id, Utc::now().format("%Y%m%dT%H%M%SZ"));
            let dir = home.join("runs").join(&run_id);
            fs::create_dir_all(&dir)?;
            eprintln!("contribute: job {} ({} {} {}), image {}", job.id, job.state, job.session, job.scrapers.join(" "), job.image);
            let started_at = Utc::now();
            let t0 = Instant::now();
            let outcome = run_container(job, &dir.join("work"), &format!("govbot-contrib-{run_id}").to_lowercase(), &dir.join("scrape.log"))?;
            let finished_at = Utc::now();
            let tgz = dir.join("result.tgz");
            let files = package(&dir.join("work").join("_data"), &job.state, &tgz)?;
            let sha = sha256_file(&tgz)?;
            let m = ResultManifest {
                version: 1,
                job_id: job.id.clone(),
                work_sequence: w.freshness.sequence,
                worker_key: public,
                state: job.state.clone(),
                session: job.session.clone(),
                scrapers: job.scrapers.clone(),
                image: job.image.clone(),
                started_at,
                finished_at,
                exit_code: outcome.exit_code,
                stopped: outcome.stopped,
                files,
                tarball_sha256: sha.clone(),
                tarball_bytes: fs::metadata(&tgz)?.len(),
                peak_disk_bytes: outcome.peak_disk_bytes,
                net_rx_bytes: outcome.net_rx_bytes,
                net_tx_bytes: outcome.net_tx_bytes,
            };
            let payload = serde_json::to_vec_pretty(&m)?;
            let env = signing::sign(TYPE_RESULT, &payload, &key);
            let submitted = if is_url(&intake) {
                format!("{intake} {}", submit_http(&intake, &tgz, &env)?)
            } else {
                submit_local(Path::new(&intake), &job.id, &tgz, &sha, &env)?.display().to_string()
            };
            // The volunteer keeps the log and the result; the scrape's work dir and cache go.
            fs::remove_dir_all(dir.join("work"))?;
            println!("{}", serde_json::json!({
                "job": job.id, "exit_code": m.exit_code, "stopped": m.stopped, "files": m.files,
                "tarball_bytes": m.tarball_bytes, "peak_disk_bytes": m.peak_disk_bytes,
                "net_rx_bytes": m.net_rx_bytes, "net_tx_bytes": m.net_tx_bytes,
                "wall_seconds": t0.elapsed().as_secs(), "submitted": submitted, "log": dir.join("scrape.log"),
            }));
            Ok(if m.exit_code == 0 && files > 0 { 0 } else { 1 })
        }
        ContributeCommand::Land { result, intake, work, keyring, existing, out, spot_checks } => {
            // The publisher re-reads its own work list; no rollback state on this side.
            let w = load_work(&work, &Keyring::load(&keyring)?, &out.join(".land-seen.json"))?;
            let report = land(&LandOptions { result_env: &result, intake: &intake, work: &w, existing: existing.as_deref(), out: &out, spot_checks })?;
            fs::create_dir_all(&out)?;
            fs::write(out.join("land-report.json"), serde_json::to_string_pretty(&report)?)?;
            for c in &report.checks {
                eprintln!("{} {:<16} {}", if c.ok { "ok  " } else { "FAIL" }, c.name, c.detail);
            }
            for s in &report.spot_checks {
                eprintln!("     spot {:<11} {} {} {}", s.outcome, s.identifier, s.url, s.detail);
            }
            println!("{}", serde_json::json!({ "verdict": report.verdict, "bills": report.bills, "added": report.added.len(), "removed": report.removed.len(), "out": report.out_dir, "report": out.join("land-report.json") }));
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
            image: "openstates/scrapers@sha256:abc".into(), platform: "linux/amd64".into(), timeout_minutes: 60,
            cpus: 1.0, memory_mb: 2048, max_disk_mb: 1000, rpm: 30, delegates: vec![],
        }
    }

    fn bill(id: &str) -> serde_json::Value {
        serde_json::json!({
            "identifier": id, "title": "t", "legislative_session": "2027",
            "jurisdiction": {"id": "ocd-jurisdiction/country:us/state:wy/government"},
            "actions": [], "sponsorships": [], "sources": [{"url": "https://wyoleg.gov/x"}],
        })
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

    #[test]
    fn package_is_deterministic_and_land_checks_it() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        fs::create_dir_all(data.join("wy")).unwrap();
        fs::write(data.join("wy/bill_b.json"), serde_json::to_vec(&bill("HB 2")).unwrap()).unwrap();
        fs::write(data.join("wy/bill_a.json"), serde_json::to_vec(&bill("HB 1")).unwrap()).unwrap();
        let (t1, t2) = (d.path().join("1.tgz"), d.path().join("2.tgz"));
        assert_eq!(package(&data, "wy", &t1).unwrap(), 2);
        package(&data, "wy", &t2).unwrap();
        assert_eq!(sha256_file(&t1).unwrap(), sha256_file(&t2).unwrap());

        // A signed result from a delegated worker lands (no spot checks offline).
        let worker = signing::generate_key().unwrap();
        let mut j = job();
        j.delegates = vec![signing::public_key_string(&worker.verifying_key())];
        let sha = sha256_file(&t1).unwrap();
        let now = Utc::now();
        let m = ResultManifest {
            version: 1, job_id: j.id.clone(), work_sequence: 1, worker_key: j.delegates[0].clone(),
            state: "wy".into(), session: "2027".into(), scrapers: j.scrapers.clone(), image: j.image.clone(),
            started_at: now, finished_at: now, exit_code: 0, stopped: None, files: 2, tarball_sha256: sha.clone(),
            tarball_bytes: 0, peak_disk_bytes: 0, net_rx_bytes: 0, net_tx_bytes: 0,
        };
        let intake = d.path().join("intake");
        let env = signing::sign(TYPE_RESULT, &serde_json::to_vec(&m).unwrap(), &worker);
        let res = submit_local(&intake, &j.id, &t1, &sha, &env).unwrap();
        let work = WorkList { version: 1, freshness: Freshness { subject: "work".into(), sequence: 1, issued_at: now, expires_at: now }, jobs: vec![j.clone()] };
        let out = d.path().join("out");
        // Existing data had a third bill: the shrink guard holds.
        let existing = d.path().join("existing");
        fs::create_dir_all(&existing).unwrap();
        for (n, id) in [("bill_1.json", "HB 1"), ("bill_2.json", "HB 2"), ("bill_3.json", "HB 3")] {
            fs::write(existing.join(n), serde_json::to_vec(&bill(id)).unwrap()).unwrap();
        }
        fn o<'a>(res: &'a Path, intake: &'a Path, work: &'a WorkList, ex: Option<&'a Path>, out: &'a Path) -> LandOptions<'a> {
            LandOptions { result_env: res, intake, work, existing: ex, out, spot_checks: 0 }
        }
        let held = land(&o(&res, &intake, &work, Some(&existing), &out)).unwrap();
        assert_eq!(held.verdict, "hold");
        assert_eq!(held.removed, ["HB 3"]);
        let landed = land(&o(&res, &intake, &work, None, &out)).unwrap();
        assert_eq!(landed.verdict, "land", "{:?}", landed.checks);
        assert!(out.join("_data/wy/bill_a.json").exists());

        // A key that is not delegated is rejected, even with a valid signature.
        let stranger = signing::generate_key().unwrap();
        let env2 = signing::sign(TYPE_RESULT, &serde_json::to_vec(&m).unwrap(), &stranger);
        fs::write(&res, serde_json::to_vec(&env2).unwrap()).unwrap();
        assert_eq!(land(&o(&res, &intake, &work, None, &out)).unwrap().verdict, "reject");

        // A tampered tarball (hash no longer matches) is rejected.
        fs::write(&res, serde_json::to_vec(&env).unwrap()).unwrap();
        fs::write(intake.join("blobs").join(format!("{sha}.tgz")), b"not the same").unwrap();
        assert_eq!(land(&o(&res, &intake, &work, None, &out)).unwrap().verdict, "reject");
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
