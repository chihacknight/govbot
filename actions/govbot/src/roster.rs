//! Per-district legislator roster (`govbot roster`).
//!
//! The roster is built from the CC0 Open States people repo by
//! `scripts/build_people_roster.py --by-district` and published on GitHub Pages as
//! `<url-base><state>.json` (`us.json` for Congress). This module downloads it into
//! `<govbot_data>/roster/` (with ETag caching) and reads it back for the politician
//! index. It stores facts about who holds which seat — no scores, no contact details.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_URL_BASE: &str = "https://getgovbot.org/roster/";
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Roster {
    pub schema: u32,
    /// Lowercase jurisdiction code ("wy", "us").
    pub state: String,
    pub generated_at: String,
    pub people: Vec<Person>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Person {
    pub ocd_person: String,
    pub name: String,
    pub given: String,
    pub family: String,
    #[serde(default)]
    pub other_names: Vec<String>,
    #[serde(default)]
    pub party: String,
    /// "upper" or "lower".
    pub chamber: String,
    /// The seat exactly as Open States writes it ("62A"). Congress: the House
    /// district number, "at-large", or `None` for a senator.
    #[serde(default)]
    pub district: Option<String>,
    /// Congress only: the member's two-letter state code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default)]
    pub start: String,
    /// The last day of the term, when the roster gives it (Chicago's does: past today when the
    /// source hasn't recorded the next term yet and the build kept the last one).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bioguide: Option<String>,
}

impl Roster {
    /// Parse and validate a roster document (schema version and non-empty state).
    pub fn parse(text: &str) -> Result<Roster> {
        let roster: Roster = serde_json::from_str(text).context("not a valid roster file")?;
        if roster.schema != SCHEMA {
            bail!(
                "unsupported roster schema {} (this govbot reads schema {}); update govbot",
                roster.schema,
                SCHEMA
            );
        }
        check_code(&roster.state)?;
        Ok(roster)
    }
}

/// Only two-letter lowercase codes are accepted, so a code can never be a path.
pub fn check_code(code: &str) -> Result<()> {
    if (code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase())) || code == crate::layout::CHICAGO {
        Ok(())
    } else {
        bail!(
            "invalid jurisdiction code {:?}: use a two-letter code like \"wy\" or \"us\"",
            code
        )
    }
}

pub fn roster_dir(govbot_data: &Path) -> PathBuf {
    govbot_data.join("roster")
}

pub fn roster_path(govbot_data: &Path, state: &str) -> PathBuf {
    roster_dir(govbot_data).join(format!("{state}.json"))
}

fn etag_path(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".etag");
    file.with_file_name(name)
}

/// Read a cached roster. Errors (with a hint to run `govbot roster`) when the file is
/// missing or unreadable, so callers never silently treat "no roster" as "no people".
pub fn load_roster(govbot_data: &Path, state: &str) -> Result<Roster> {
    check_code(state)?;
    let path = roster_path(govbot_data, state);
    let text = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "no roster at {} — run `govbot roster --state {}` first",
            path.display(),
            state
        )
    })?;
    Roster::parse(&text).with_context(|| format!("reading {}", path.display()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    Updated,
    NotModified,
    /// Nothing is published at that address yet (HTTP 404), for a file that may not exist.
    NotPublished,
}

/// Apply one HTTP response to the cache: 200 validates, then writes the file and its
/// ETag; 304 leaves everything alone. Anything else is an error and changes nothing.
pub fn apply_response(
    dest: &Path,
    status: u16,
    etag: Option<&str>,
    body: &[u8],
) -> Result<Fetched> {
    apply_checked(dest, status, etag, body, |t| Roster::parse(t).map(|_| ()))
}

fn apply_checked(
    dest: &Path,
    status: u16,
    etag: Option<&str>,
    body: &[u8],
    validate: fn(&str) -> Result<()>,
) -> Result<Fetched> {
    match status {
        304 => Ok(Fetched::NotModified),
        200 => {
            let text = std::str::from_utf8(body).context("roster is not UTF-8")?;
            validate(text)?;
            if let Some(dir) = dest.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // Write via a temp file so an interrupted run never leaves a half roster. The name is
            // this process's own, so two `govbot roster` runs fetching `us` at once never rename
            // each other's file away.
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let tmp = dest.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
            std::fs::write(&tmp, body)?;
            if let Err(e) = std::fs::rename(&tmp, dest) {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
            let etag_file = etag_path(dest);
            match etag {
                Some(e) => std::fs::write(&etag_file, e)?,
                None => {
                    let _ = std::fs::remove_file(&etag_file);
                }
            }
            Ok(Fetched::Updated)
        }
        404 => bail!("no roster is published at that address (HTTP 404)"),
        other => bail!("unexpected HTTP status {}", other),
    }
}

/// Download `<url_base><state>.json` into `<govbot_data>/roster/`, sending the stored
/// ETag as `If-None-Match` so an unchanged roster costs one tiny request. Blocking:
/// call it from a plain thread when inside an async context.
pub fn fetch_roster(govbot_data: &Path, state: &str, url_base: &str) -> Result<Fetched> {
    check_code(state)?;
    let url = format!("{}{state}.json", with_slash(url_base));
    fetch_into(&url, &roster_path(govbot_data, state), |t| Roster::parse(t).map(|_| ()), false)
}

fn with_slash(url_base: &str) -> String {
    if url_base.ends_with('/') {
        url_base.to_string()
    } else {
        format!("{url_base}/")
    }
}

fn fetch_into(url: &str, dest: &Path, validate: fn(&str) -> Result<()>, missing_ok: bool) -> Result<Fetched> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("govbot")
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let mut req = client.get(url);
    // Only trust an ETag if the file it describes is still there.
    if dest.exists() {
        if let Ok(etag) = std::fs::read_to_string(etag_path(dest)) {
            let etag = etag.trim();
            if !etag.is_empty() {
                req = req.header(reqwest::header::IF_NONE_MATCH, etag);
            }
        }
    }
    let resp = req
        .send()
        .with_context(|| format!("could not reach {url}"))?;
    let status = resp.status().as_u16();
    let etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if status == 404 && missing_ok {
        return Ok(Fetched::NotPublished);
    }
    let body = resp.bytes()?;
    apply_checked(dest, status, etag.as_deref(), &body, validate).with_context(|| url.to_string())
}

/// Install a roster file built elsewhere (for example by
/// `scripts/build_people_roster.py --by-district`) so `govbot roster` works fully
/// offline. The jurisdiction comes from the file itself.
pub fn install_from_file(govbot_data: &Path, file: &Path) -> Result<Roster> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let roster = Roster::parse(&text)?;
    let dest = roster_path(govbot_data, &roster.state);
    std::fs::create_dir_all(roster_dir(govbot_data))?;
    std::fs::write(&dest, text)?;
    // A hand-installed file has no server ETag; drop any stale one.
    let _ = std::fs::remove_file(etag_path(&dest));
    Ok(roster)
}

/// Who holds each elected executive office (President, Governor, Mayor, ...), built by
/// `scripts/build_executive_roster.py` from congress-legislators, Open States and the
/// checked-in `scripts/executive_extra.yml`, and published at `<url-base>executive/<code>.json`.
/// Every official carries the link it came from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExecutiveRoster {
    pub schema: u32,
    /// "us" (President and Vice President) or a state code; a state's file also holds its
    /// cities' officials (`place` "chi").
    pub state: String,
    pub generated_at: String,
    pub officials: Vec<Official>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Official {
    /// president, vice_president, governor, lt_governor, attorney_general, secretary_of_state,
    /// comptroller, treasurer, mayor, city_clerk, city_treasurer.
    pub office: String,
    pub label: String,
    /// federal, state or city.
    pub level: String,
    /// us, the state code, or the city's code (chi).
    pub place: String,
    pub name: String,
    #[serde(default)]
    pub given: String,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub party: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocd_person: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bioguide: Option<String>,
    #[serde(default)]
    pub start: String,
    /// The last day of the term, as the source writes it.
    #[serde(default)]
    pub end: String,
    pub source_url: String,
    pub source_note: String,
    /// For an entry checked by hand against the office's own page: the day it was checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<String>,
}

impl ExecutiveRoster {
    pub fn parse(text: &str) -> Result<ExecutiveRoster> {
        let r: ExecutiveRoster = serde_json::from_str(text).context("not a valid executive roster file")?;
        if r.schema != SCHEMA {
            bail!("unsupported executive roster schema {} (this govbot reads schema {}); update govbot", r.schema, SCHEMA);
        }
        check_code(&r.state)?;
        let is_day = |d: &str| d.is_empty() || chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok();
        for o in &r.officials {
            if !o.source_url.starts_with("https://") {
                bail!("executive roster entry {} has no https source link", o.name);
            }
            // Terms are compared as YYYY-MM-DD text: "2027" would sort before "2027-01-04".
            if !is_day(&o.start) || !is_day(&o.end) {
                bail!("executive roster entry {} has a term date that isn't YYYY-MM-DD ({:?} to {:?})", o.name, o.start, o.end);
            }
        }
        Ok(r)
    }
}

impl Official {
    /// In office on `today` (YYYY-MM-DD): started, and the term's last day not passed.
    pub fn in_office(&self, today: &str) -> bool {
        (self.start.is_empty() || self.start.as_str() <= today) && (self.end.is_empty() || self.end.as_str() >= today)
    }
}

pub fn executive_path(govbot_data: &Path, code: &str) -> PathBuf {
    roster_dir(govbot_data).join("executive").join(format!("{code}.json"))
}

/// Read a cached executive roster; an error names the command that fetches it.
pub fn load_executive(govbot_data: &Path, code: &str) -> Result<ExecutiveRoster> {
    check_code(code)?;
    let path = executive_path(govbot_data, code);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("no executive roster at {}; run `govbot roster --state {code}` first", path.display()))?;
    ExecutiveRoster::parse(&text).with_context(|| format!("reading {}", path.display()))
}

/// Download `<url_base>executive/<code>.json`, with ETag caching like the legislator roster.
/// A jurisdiction with none published yet is `NotPublished`, not an error.
pub fn fetch_executive(govbot_data: &Path, code: &str, url_base: &str) -> Result<Fetched> {
    check_code(code)?;
    let url = format!("{}executive/{code}.json", with_slash(url_base));
    fetch_into(&url, &executive_path(govbot_data, code), |t| ExecutiveRoster::parse(t).map(|_| ()), true)
}

/// Install an executive roster built offline (`scripts/build_executive_roster.py`).
pub fn install_executive_from_text(govbot_data: &Path, text: &str) -> Result<ExecutiveRoster> {
    let r = ExecutiveRoster::parse(text)?;
    let dest = executive_path(govbot_data, &r.state);
    std::fs::create_dir_all(dest.parent().unwrap_or(govbot_data))?;
    std::fs::write(&dest, text)?;
    let _ = std::fs::remove_file(etag_path(&dest));
    Ok(r)
}

pub fn executive_summary(r: &ExecutiveRoster) -> String {
    // UTC, like `govbot audit`'s day.
    executive_summary_on(r, &chrono::Utc::now().format("%Y-%m-%d").to_string())
}

/// Who is in office on `today`; the next terms the roster carries ahead of a handover are
/// counted apart, so an office isn't listed twice.
fn executive_summary_on(r: &ExecutiveRoster, today: &str) -> String {
    let now: Vec<&str> = r.officials.iter().filter(|o| o.in_office(today)).map(|o| o.label.as_str()).collect();
    let next = r.officials.iter().filter(|o| o.start.as_str() > today).count();
    let later = if next > 0 { format!(", and {next} next term{} starting later", if next == 1 { "" } else { "s" }) } else { String::new() };
    format!("{} executive: {} officials ({}){later}", r.state, now.len(), now.join(", "))
}

/// One stable summary line per roster, used for command output.
pub fn summary(roster: &Roster) -> String {
    let upper = roster
        .people
        .iter()
        .filter(|p| p.chamber == "upper")
        .count();
    let lower = roster
        .people
        .iter()
        .filter(|p| p.chamber == "lower")
        .count();
    let bio = roster
        .people
        .iter()
        .filter(|p| p.bioguide.is_some())
        .count();
    let mut line = format!(
        "{}: {} current legislators (upper {}, lower {})",
        roster.state,
        roster.people.len(),
        upper,
        lower
    );
    if bio > 0 {
        line.push_str(&format!(", {} with a bioguide id", bio));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const ROSTER: &str = r#"{"schema":1,"state":"wy","generated_at":"2026-11-29T00:00:00Z","people":[
      {"ocd_person":"ocd-person/1","name":"Ann Love","given":"Ann","family":"Love","party":"Republican",
       "chamber":"lower","district":"62A","start":"2025-01-01"}]}"#;

    #[test]
    fn parses_and_rejects_bad_documents() {
        let r = Roster::parse(ROSTER).unwrap();
        assert_eq!(r.people[0].district.as_deref(), Some("62A"));
        assert!(r.people[0].other_names.is_empty());
        assert!(Roster::parse(&ROSTER.replace("\"schema\":1", "\"schema\":2")).is_err());
        assert!(Roster::parse(&ROSTER.replace("\"wy\"", "\"../x\"")).is_err());
        assert!(Roster::parse("{}").is_err());
    }

    #[test]
    fn congress_fields_round_trip() {
        let text = r#"{"schema":1,"state":"us","generated_at":"x","people":[
          {"ocd_person":"o","name":"Hal S","given":"Hal","family":"S","chamber":"upper",
           "district":null,"state":"in","bioguide":"S000002"}]}"#;
        let r = Roster::parse(text).unwrap();
        assert_eq!(r.people[0].district, None);
        assert_eq!(r.people[0].state.as_deref(), Some("in"));
        assert_eq!(r.people[0].bioguide.as_deref(), Some("S000002"));
    }

    #[test]
    fn two_fetches_of_one_roster_at_once_do_not_break_each_other() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("roster/wy.json");
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let dest = dest.clone();
                std::thread::spawn(move || {
                    for _ in 0..40 {
                        apply_response(&dest, 200, Some("\"e\""), ROSTER.as_bytes()).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(Roster::parse(&std::fs::read_to_string(&dest).unwrap()).unwrap().state, "wy");
    }

    #[test]
    fn apply_response_writes_etag_and_honours_304() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = roster_path(tmp.path(), "wy");
        assert_eq!(
            apply_response(&dest, 200, Some("\"abc\""), ROSTER.as_bytes()).unwrap(),
            Fetched::Updated
        );
        assert_eq!(
            std::fs::read_to_string(etag_path(&dest)).unwrap(),
            "\"abc\""
        );
        assert_eq!(load_roster(tmp.path(), "wy").unwrap().people.len(), 1);
        // 304 changes nothing, even with an empty body.
        assert_eq!(
            apply_response(&dest, 304, None, b"").unwrap(),
            Fetched::NotModified
        );
        assert_eq!(load_roster(tmp.path(), "wy").unwrap().people.len(), 1);
    }

    #[test]
    fn bad_body_or_status_keeps_the_cached_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = roster_path(tmp.path(), "wy");
        apply_response(&dest, 200, None, ROSTER.as_bytes()).unwrap();
        assert!(apply_response(&dest, 200, None, b"<html>captive portal</html>").is_err());
        assert!(apply_response(&dest, 404, None, b"").is_err());
        assert!(apply_response(&dest, 500, None, b"").is_err());
        assert_eq!(load_roster(tmp.path(), "wy").unwrap().people.len(), 1);
    }

    #[test]
    fn missing_roster_says_how_to_get_it() {
        let tmp = tempfile::tempdir().unwrap();
        let err = format!("{:#}", load_roster(tmp.path(), "wy").unwrap_err());
        assert!(err.contains("govbot roster --state wy"), "{err}");
        assert!(load_roster(tmp.path(), "../etc").is_err());
    }

    #[test]
    fn install_from_file_uses_the_files_own_state() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("in.json");
        std::fs::write(&src, ROSTER).unwrap();
        let data = tmp.path().join("data");
        let r = install_from_file(&data, &src).unwrap();
        assert_eq!(r.state, "wy");
        assert_eq!(load_roster(&data, "wy").unwrap(), r);
    }

    /// A one-shot local HTTP server: answers 200 + ETag the first time and 304 when
    /// the client sends the same ETag back in If-None-Match. No external network.
    #[test]
    fn fetch_sends_if_none_match_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let matched = req.contains("if-none-match: \"v1\"");
                seen.push(matched);
                let resp = if matched {
                    "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        ROSTER.len(),
                        ROSTER
                    )
                };
                s.write_all(resp.as_bytes()).unwrap();
            }
            seen
        });
        let tmp = tempfile::tempdir().unwrap();
        let base = format!("http://127.0.0.1:{port}/roster");
        assert_eq!(
            fetch_roster(tmp.path(), "wy", &base).unwrap(),
            Fetched::Updated
        );
        assert_eq!(
            fetch_roster(tmp.path(), "wy", &base).unwrap(),
            Fetched::NotModified
        );
        assert_eq!(server.join().unwrap(), vec![false, true]);
        assert_eq!(load_roster(tmp.path(), "wy").unwrap().people.len(), 1);
    }

    fn exec_doc(source: &str, end: &str) -> String {
        serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "officials": [{"office": "governor", "label": "Governor",
            "level": "state", "place": "il", "name": "Gus Governor", "start": "2019-01-14", "end": end, "source_url": source, "source_note": "test"}]})
        .to_string()
    }

    #[test]
    fn the_executive_summary_lists_who_is_in_office_and_counts_next_terms_apart() {
        let doc = serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "officials": [
            {"office": "comptroller", "label": "Comptroller", "level": "state", "place": "il", "name": "Cara Comptroller", "start": "", "end": "2027-01-10", "source_url": "https://example.gov/", "source_note": "t"},
            {"office": "comptroller", "label": "Comptroller", "level": "state", "place": "il", "name": "Nell Next", "start": "2027-01-11", "end": "2031-01-12", "source_url": "https://example.gov/", "source_note": "t"}]});
        let r = ExecutiveRoster::parse(&doc.to_string()).unwrap();
        assert_eq!(executive_summary_on(&r, "2026-12-14"), "il executive: 1 officials (Comptroller), and 1 next term starting later");
        assert_eq!(executive_summary_on(&r, "2027-01-11"), "il executive: 1 officials (Comptroller)");
    }

    #[test]
    fn an_executive_roster_needs_a_source_link_for_every_official_and_knows_who_is_in_office() {
        assert!(ExecutiveRoster::parse(&exec_doc("", "2027-01-04")).is_err(), "no source, no entry");
        assert!(ExecutiveRoster::parse(&exec_doc("javascript:alert(1)", "2027-01-04")).is_err());
        assert!(ExecutiveRoster::parse(&exec_doc("http://example.org/x", "2027-01-04")).is_err(), "https only");
        assert!(ExecutiveRoster::parse(&exec_doc("https://example.org/x", "2027")).is_err(), "a year alone would compare wrong");
        let r = ExecutiveRoster::parse(&exec_doc("https://example.org/x", "2027-01-04")).unwrap();
        let gov = &r.officials[0];
        assert!(gov.in_office("2027-01-04"), "the last day still counts");
        assert!(!gov.in_office("2027-01-05"));
        assert!(!gov.in_office("2019-01-13"));
        let tmp = tempfile::tempdir().unwrap();
        install_executive_from_text(tmp.path(), &exec_doc("https://example.org/x", "")).unwrap();
        assert_eq!(load_executive(tmp.path(), "il").unwrap().officials[0].name, "Gus Governor");
        assert!(load_executive(tmp.path(), "us").is_err());
        assert!(load_executive(tmp.path(), "../x").is_err(), "a code is never a path");
    }

    #[test]
    fn a_missing_executive_roster_is_not_published_not_an_error() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap();
            let asked = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string();
            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            asked
        });
        let tmp = tempfile::tempdir().unwrap();
        let got = fetch_executive(tmp.path(), "il", &format!("http://127.0.0.1:{port}/roster")).unwrap();
        assert_eq!(got, Fetched::NotPublished);
        assert!(server.join().unwrap().contains("GET /roster/executive/il.json"));
        assert!(!executive_path(tmp.path(), "il").exists());
    }
}
