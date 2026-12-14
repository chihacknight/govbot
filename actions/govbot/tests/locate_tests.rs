//! `govbot locate` end to end, against recorded Census responses. No test here
//! touches the real network: responses come from `--fixture` or a loopback server.
//!
//! The privacy tests are the point. After a run, neither govbot.yml, stdout nor
//! stderr may contain the address that went in, the address the geocoder matched, or
//! any coordinate.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;

use serde_json::Value;

const ADDRESS: &str = "345 Kellogg Blvd W, Saint Paul, MN 55102";

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/census")
        .join(format!("{name}.json"))
}

struct Run {
    stdout: String,
    stderr: String,
    code: i32,
}

fn locate(dir: &std::path::Path, args: &[&str], stdin: Option<&str>) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .arg("locate")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(text) = stdin {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code().unwrap_or(-1),
    }
}

fn read_home(dir: &std::path::Path) -> Value {
    let text = std::fs::read_to_string(dir.join("govbot.yml")).unwrap();
    let v: Value = serde_yaml::from_str(&text).unwrap();
    v["home"].clone()
}

/// Everything in the matched response that identifies the address or its location.
const FORBIDDEN: &[&str] = &[
    "Kellogg",
    "KELLOGG",
    "345",
    "55102",
    "SAINT PAUL",
    "Saint Paul",
    "93.1021",
    "44.9443",
    "tigerLine",
    "638320725",
    "addressComponents",
    "matchedAddress",
    "Census Tracts",
];

fn assert_clean(label: &str, text: &str) {
    for needle in FORBIDDEN {
        assert!(
            !text.contains(needle),
            "{label} contains {needle:?}:\n{text}"
        );
    }
}

#[test]
fn fixture_run_writes_only_district_ids() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("govbot.yml"),
        "# keep me\nrepos:\n  - mn # inline\nunknown_key: {a: 1}\n",
    )
    .unwrap();
    let f = fixture("mn_acs2025");
    let run = locate(dir.path(), &["--fixture", f.to_str().unwrap()], None);
    assert_eq!(run.code, 0, "{}", run.stderr);

    let yml = std::fs::read_to_string(dir.path().join("govbot.yml")).unwrap();
    assert!(yml.starts_with("# keep me\nrepos:\n  - mn # inline\nunknown_key: {a: 1}\n"));
    for (label, text) in [
        ("govbot.yml", &yml),
        ("stdout", &run.stdout),
        ("stderr", &run.stderr),
    ] {
        assert_clean(label, text);
    }

    let home = read_home(dir.path());
    assert_eq!(home["state"], "mn");
    assert_eq!(home["divisions"].as_array().unwrap().len(), 3);
    assert_eq!(
        home["divisions"][1]["ocd"],
        "ocd-division/country:us/state:mn/sldl:65b"
    );
    // stdout is the same object that was saved.
    let printed: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(printed, home);
}

#[test]
fn dry_run_leaves_govbot_yml_alone() {
    let dir = tempfile::tempdir().unwrap();
    let f = fixture("ne");
    let run = locate(
        dir.path(),
        &["--fixture", f.to_str().unwrap(), "--dry-run"],
        None,
    );
    assert_eq!(run.code, 0);
    assert!(!dir.path().join("govbot.yml").exists());
    let printed: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(printed["state"], "ne");
}

#[test]
fn no_match_exits_3_with_a_hint() {
    let dir = tempfile::tempdir().unwrap();
    let f = fixture("no_match");
    let run = locate(dir.path(), &["--fixture", f.to_str().unwrap()], None);
    assert_eq!(run.code, 3);
    assert!(run.stderr.contains("--manual"));
    assert!(!dir.path().join("govbot.yml").exists());
}

#[test]
fn manual_skips_the_network_and_validates() {
    let dir = tempfile::tempdir().unwrap();
    let run = locate(
        dir.path(),
        &["--manual", "mn", "sldu:65", "sldl:65b", "cd:4"],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(read_home(dir.path())["divisions"][0]["vintage"], "manual");

    let bad = locate(dir.path(), &["--manual", "zz", "cd:1"], None);
    assert_eq!(bad.code, 2);
}

/// One-shot loopback HTTP server. Returns (base url, thread yielding the request line).
fn serve_once(status_line: &'static str, body: String) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/geocoder", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 8192];
        let n = sock.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..n]).into_owned();
        let reply = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(reply.as_bytes()).unwrap();
        request.lines().next().unwrap_or_default().to_string()
    });
    (url, handle)
}

#[test]
fn stdin_address_reaches_only_the_geocoder_and_is_never_kept() {
    let dir = tempfile::tempdir().unwrap();
    let body = std::fs::read_to_string(fixture("mn_acs2025")).unwrap();
    let (url, server) = serve_once("200 OK", body);
    let run = locate(
        dir.path(),
        &["--vintage", "ACS2025_Current", "--base-url", &url],
        Some(ADDRESS),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);

    // The request carried the address, URL-encoded, plus the vintage and layers.
    let request_line = server.join().unwrap();
    assert!(
        request_line.contains("address=345+Kellogg")
            || request_line.contains("address=345%20Kellogg"),
        "{request_line}"
    );
    assert!(request_line.contains("vintage=ACS2025_Current"));
    assert!(request_line.contains("layers=all"));

    // Nothing the person typed (or the geocoder echoed) was kept or shown.
    let yml = std::fs::read_to_string(dir.path().join("govbot.yml")).unwrap();
    for (label, text) in [
        ("govbot.yml", &yml),
        ("stdout", &run.stdout),
        ("stderr", &run.stderr),
    ] {
        assert_clean(label, text);
    }
    // And nothing else in the working directory holds it either.
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert_clean("workspace file", &text);
    }
}

#[test]
fn http_500_exits_4_and_error_has_no_address() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = serve_once("500 Internal Server Error", "boom".into());
    let run = locate(dir.path(), &["--base-url", &url], Some(ADDRESS));
    server.join().unwrap();
    assert_eq!(run.code, 4);
    assert!(run.stderr.contains("HTTP 500"));
    assert!(run.stderr.contains("--manual"));
    assert_clean("stderr", &run.stderr);
    assert!(!dir.path().join("govbot.yml").exists());
}

#[test]
fn unreachable_service_exits_4_without_leaking_the_url() {
    let dir = tempfile::tempdir().unwrap();
    // A port nothing listens on: bind then drop to learn a free one.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}/geocoder");
    let run = locate(dir.path(), &["--base-url", &url], Some(ADDRESS));
    assert_eq!(run.code, 4);
    assert_clean("stderr", &run.stderr);
    assert!(!run.stderr.contains("address="));
}

#[test]
fn base_url_refuses_remote_hosts() {
    let dir = tempfile::tempdir().unwrap();
    let run = locate(
        dir.path(),
        &["--base-url", "https://example.com/x"],
        Some(ADDRESS),
    );
    assert_eq!(run.code, 2);
}

#[test]
fn empty_stdin_is_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let run = locate(dir.path(), &[], Some("  \n"));
    assert_eq!(run.code, 2);
}

#[test]
fn only_a_dry_run_prints_the_point_and_nothing_saves_it() {
    let f = fixture("mn_acs2025");
    let dir = tempfile::tempdir().unwrap();
    let dry = locate(dir.path(), &["--fixture", f.to_str().unwrap(), "--dry-run"], None);
    let printed: Value = serde_json::from_str(&dry.stdout).unwrap();
    assert!(printed["point"]["lat"].as_f64().unwrap() > 44.0, "{}", dry.stdout);
    assert!(printed["point"]["lon"].as_f64().unwrap() < -93.0);

    let wet = locate(dir.path(), &["--fixture", f.to_str().unwrap()], None);
    assert!(!wet.stdout.contains("point"), "{}", wet.stdout);
    let yml = std::fs::read_to_string(dir.path().join("govbot.yml")).unwrap();
    assert!(!yml.contains("point") && !yml.contains("44.9"), "{yml}");
}
