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
}

/// Apply one HTTP response to the cache: 200 validates, then writes the file and its
/// ETag; 304 leaves everything alone. Anything else is an error and changes nothing.
pub fn apply_response(
    dest: &Path,
    status: u16,
    etag: Option<&str>,
    body: &[u8],
) -> Result<Fetched> {
    match status {
        304 => Ok(Fetched::NotModified),
        200 => {
            let text = std::str::from_utf8(body).context("roster is not UTF-8")?;
            Roster::parse(text)?;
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
    let base = if url_base.ends_with('/') {
        url_base.to_string()
    } else {
        format!("{url_base}/")
    };
    let url = format!("{base}{state}.json");
    let dest = roster_path(govbot_data, state);
    let client = reqwest::blocking::Client::builder()
        .user_agent("govbot")
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let mut req = client.get(&url);
    // Only trust an ETag if the file it describes is still there.
    if dest.exists() {
        if let Ok(etag) = std::fs::read_to_string(etag_path(&dest)) {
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
    let body = resp.bytes()?;
    apply_response(&dest, status, etag.as_deref(), &body).with_context(|| url)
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
}
