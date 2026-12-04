//! `govbot update --check` says what an update would do, against a local stand-in for GitHub.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;

/// Serves `latest_location` as the `/releases/latest` redirect (None: a 404) and
/// `nightly_json` as govbot-mcp-version.json, for as many requests as come.
fn fake_github(latest_location: Option<&'static str>, nightly_json: Option<&'static str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let reply = if request.contains("/releases/latest") {
                match latest_location {
                    Some(l) => format!("HTTP/1.1 302 Found\r\nLocation: {l}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                }
            } else if request.contains("govbot-mcp-version.json") {
                match nightly_json {
                    Some(j) => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{j}", j.len()),
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                }
            } else {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
            };
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    base
}

fn check(base: &str, nightly: bool) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_govbot"));
    c.arg("update").arg("--check").env("GOVBOT_UPDATE_BASE", base).env_remove("GOVBOT_NIGHTLY_URL");
    if nightly {
        c.arg("--nightly");
    }
    let out = c.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn a_newer_release_is_named_and_an_older_one_is_left_alone() {
    // This build says its Cargo version (0.2.x+dev), so a far newer release updates...
    let said = check(&fake_github(Some("https://github.com/x/govbot/releases/tag/v9.0.0"), None), false);
    assert!(said.contains("Updating") && said.contains("to 9.0.0"), "{said}");
    // ...and a much older one is never installed over it.
    let said = check(&fake_github(Some("https://github.com/x/govbot/releases/tag/v0.0.1"), None), false);
    assert!(said.contains("newer than the latest release (0.0.1); nothing to do"), "{said}");
}

#[test]
fn without_a_cli_release_the_default_falls_back_to_the_nightly_and_says_so() {
    let base = fake_github(Some("https://github.com/x/govbot/releases/tag/desktop-v0.1.21"), Some(r#"{"mcp":"9.0.0-nightly.202612051200"}"#));
    let said = check(&base, false);
    assert!(said.contains("no release with the command-line tool yet"), "{said}");
    assert!(said.contains("to 9.0.0-nightly.202612051200"), "{said}");
}

#[test]
fn nightly_flag_reads_the_nightly_and_offline_still_installs() {
    let said = check(&fake_github(None, Some(r#"{"mcp":"0.0.1-nightly.202612051200"}"#)), true);
    assert!(said.contains("nothing to do"), "{said}");
    let said = check(&fake_github(None, None), true);
    assert!(said.contains("Could not find out the latest version"), "{said}");
}
