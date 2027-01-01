//! The Explorer's people list and party chips: who holds which seat, from the roster file
//! `govbot roster` saves in `<data folder>/roster/<code>.json`.
//!
//! Reading is local. Getting the file takes the network once per jurisdiction (`govbot roster
//! --state xx`, which uses the CLI's own roster URL and caches by ETag), so:
//!
//! - `people_roster` only reads: the file's text, or null when it was never downloaded;
//! - `fetch_roster` downloads it (the people list's "Try again");
//! - `fetch_quietly` is what a data download calls after it succeeds: a failure there is
//!   logged and ignored, so a flaky connection never fails the download itself.

use crate::catalogs::{reads_code, EXPLORE, FOR_YOU};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use super::{app_cli, blocking, command, connect, data_dir, run_checked};

/// Roster files are named by the CLI's two-letter code (`wy`, `us`); anything else could be a path.
fn roster_code(code: &str) -> Result<(), String> {
    if code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()) {
        Ok(())
    } else {
        Err(format!("{code:?} isn't a two-letter jurisdiction code"))
    }
}

fn roster_file(data: &Path, code: &str) -> Result<PathBuf, String> {
    roster_code(code)?;
    Ok(data.join("roster").join(format!("{code}.json")))
}

/// The roster's text. None when there is no file; an error when there is one the window
/// can't use (not JSON, or a schema this app doesn't read: schema 1).
fn read_roster(file: &Path) -> Result<Option<String>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} couldn't be read: {e}", file.display())),
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{} isn't valid JSON: {e}", file.display()))?;
    if v["schema"] != 1 || !v["people"].is_array() {
        return Err(format!("{} is a roster this version of Govbot can't read. Try downloading it again.", file.display()));
    }
    Ok(Some(text))
}

#[tauri::command]
pub async fn people_roster(code: String) -> Result<Option<String>, String> {
    blocking(move || {
        reads_code(&[FOR_YOU, EXPLORE], &code)?;
        read_roster(&roster_file(&data_dir(), &code)?)
    })
    .await
}

fn fetch_inner(code: &str) -> Result<(), String> {
    roster_code(code)?;
    let mut c = command(app_cli());
    c.args(["roster", &format!("--state={code}")]).arg(format!("--govbot-dir={}", data_dir().display()));
    let r = run_checked(c, "govbot roster").map(|_| ());
    if let Err(e) = &r {
        connect::log("app", "roster_failed", json!({ "code": code, "error": e }));
    }
    r
}

/// The roster file for a downloaded jurisdiction: its own code, and `us` for Congress
/// (`usa`); None for anything else.
fn roster_for(code: &str) -> Option<&str> {
    let c = if code == "usa" { "us" } else { code };
    roster_code(c).ok().map(|_| c)
}

/// Download the roster for one jurisdiction (and the federal one, which the CLI always adds).
#[tauri::command]
pub async fn fetch_roster(code: String) -> Result<(), String> {
    blocking(move || reads_code(&[FOR_YOU, EXPLORE], &code).and_then(|()| fetch_inner(&code))).await
}

/// After a successful data download: get that jurisdiction's roster, and never fail.
/// The failure is logged by `fetch_inner`.
pub fn fetch_quietly(code: &str) {
    if let Some(c) = roster_for(code) {
        let _ = fetch_inner(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-people-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("roster")).unwrap();
        d
    }

    #[test]
    fn a_code_is_two_lowercase_letters() {
        for ok in ["wy", "us", "il"] {
            assert!(roster_code(ok).is_ok(), "{ok}");
        }
        for bad in ["", "w", "wyo", "WY", "w1", "../", "a b", "--help"] {
            assert!(roster_code(bad).is_err(), "{bad}");
        }
        assert!(roster_file(Path::new("/d"), "../x").is_err());
        assert_eq!(roster_file(Path::new("/d"), "wy").unwrap(), Path::new("/d/roster/wy.json"));
    }

    #[test]
    fn a_missing_file_is_none_and_a_bad_one_is_an_error() {
        let d = scratch("read");
        let f = d.join("roster/wy.json");
        assert_eq!(read_roster(&f), Ok(None), "never downloaded");
        std::fs::write(&f, r#"{"schema":1,"state":"wy","people":[]}"#).unwrap();
        assert!(read_roster(&f).unwrap().unwrap().contains("\"wy\""));
        for bad in ["{ nope", r#"{"schema":2,"people":[]}"#, r#"{"schema":1}"#, r#"{"schema":1,"people":{}}"#, ""] {
            std::fs::write(&f, bad).unwrap();
            assert!(read_roster(&f).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn congress_reads_the_us_roster_and_odd_codes_none() {
        assert_eq!(roster_for("usa"), Some("us"));
        assert_eq!(roster_for("il"), Some("il"));
        for bad in ["", "ocd", "../x", "IL", "--state"] {
            assert_eq!(roster_for(bad), None, "{bad}");
        }
        // An odd code never reaches the CLI (so this test runs nothing).
        fetch_quietly("../x");
    }
}
