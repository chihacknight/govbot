//! `govbot dash check`: fixture dashboards (one clean, one with uncited numbers, one that uses
//! the network, one that names a catalog that does not exist) plus the manifest and SDK rules.
//! Each fixture holds only dashboard.json and index.html; the test adds the shipped govbot.js.

use govbot::dash_check::{check, registry_ids, Level, Report, SHIPPED_SDK};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dashboards")
}

fn registry() -> Result<BTreeSet<String>, String> {
    registry_ids(&fixtures().join("catalogs.json"))
}

/// Copy a fixture to a temp folder named like it, with the shipped govbot.js and govbot.css next to it.
fn stage(name: &str) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join(name);
    fs::create_dir_all(&dest).unwrap();
    for f in ["dashboard.json", "index.html"] {
        fs::copy(fixtures().join(name).join(f), dest.join(f)).unwrap();
    }
    fs::write(dest.join("govbot.js"), SHIPPED_SDK).unwrap();
    fs::write(dest.join("govbot.css"), "body{}").unwrap();
    (tmp, dest)
}

fn run(name: &str) -> Report {
    let (_tmp, dest) = stage(name);
    check(&dest, &registry())
}

fn rules(r: &Report, level: Level) -> Vec<&'static str> {
    let mut v: Vec<_> = r.findings.iter().filter(|f| f.level == level).map(|f| f.rule).collect();
    v.dedup();
    v
}

fn has(r: &Report, rule: &str) -> bool {
    r.findings.iter().any(|f| f.rule == rule)
}

#[test]
fn a_clean_dashboard_passes_with_nothing_to_say() {
    let r = run("clean");
    assert!(r.ok, "{}", r.render());
    assert!(r.findings.is_empty(), "{}", r.render());
    assert_eq!(r.id.as_deref(), Some("clean"));
}

#[test]
fn the_starter_passes_too() {
    let starter = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/dashboards/starter");
    let r = check(&starter, &registry());
    assert!(r.findings.is_empty(), "{}", r.render());
}

#[test]
fn uncited_numbers_are_errors_with_their_line() {
    let r = run("uncited");
    assert!(!r.ok);
    let lines: Vec<_> = r.findings.iter().filter(|f| f.rule == "uncited-number").map(|f| (f.file.clone().unwrap_or_default(), f.line)).collect();
    // <b>41</b>, <span>41</span>, textContent = r.rows.length, and no govbot.show at all
    assert!(lines.contains(&("index.html".into(), Some(6))), "{lines:?}");
    assert!(lines.contains(&("index.html".into(), Some(7))), "{lines:?}");
    assert!(lines.contains(&("index.html".into(), Some(12))), "{lines:?}");
    assert!(lines.iter().any(|(f, l)| f.is_empty() && l.is_none()), "{lines:?}");
}

#[test]
fn network_use_and_hand_written_messages_are_errors() {
    let r = run("uses-fetch");
    assert!(!r.ok);
    let e = rules(&r, Level::Error);
    for want in ["uses-fetch", "uses-network", "remote-url", "raw-bridge"] {
        assert!(e.contains(&want), "{want} missing from {e:?}\n{}", r.render());
    }
    assert!(r.findings.iter().any(|f| f.rule == "remote-url" && f.message.contains("cdn.example.org")));
}

#[test]
fn a_catalog_that_is_not_in_the_registry_is_an_error_that_names_the_known_ones() {
    let r = run("bad-catalog");
    assert!(!r.ok);
    let f = r.findings.iter().find(|f| f.rule == "unknown-catalog").unwrap_or_else(|| panic!("{}", r.render()));
    assert!(f.message.contains("no-such-catalog") && f.message.contains("legislation-il"), "{}", f.message);
    // and querying one the manifest never declared is caught from the page
    assert!(r.findings.iter().any(|f| f.rule == "undeclared-catalog" && f.message.contains("other-undeclared")), "{}", r.render());
}

#[test]
fn a_missing_registry_is_an_error_not_a_pass() {
    let (_tmp, dest) = stage("clean");
    let r = check(&dest, &registry_ids(Path::new("/nonexistent/data.json")));
    assert!(!r.ok);
    assert!(has(&r, "no-registry"));
}

#[test]
fn a_comment_that_mentions_fetch_is_not_code() {
    // the clean fixture has "no fetch, no XMLHttpRequest" in a comment and the SVG namespace address
    let r = run("clean");
    assert!(!has(&r, "uses-fetch") && !has(&r, "uses-network") && !has(&r, "remote-url"));
}

fn edit(name: &str, file: &str, f: impl Fn(String) -> String) -> (tempfile::TempDir, PathBuf) {
    let (tmp, dest) = stage(name);
    let p = dest.join(file);
    fs::write(&p, f(fs::read_to_string(&p).unwrap())).unwrap();
    (tmp, dest)
}

#[test]
fn manifest_rules() {
    let bad = |from: &str, to: &str| {
        let (_t, d) = edit("clean", "dashboard.json", |s| s.replace(from, to));
        check(&d, &registry())
    };
    assert!(has(&bad("\"id\": \"clean\"", "\"id\": \"other\""), "manifest-invalid"), "id must equal the folder name");
    assert!(has(&bad("\"id\": \"clean\"", "\"id\": \"for-you\""), "manifest-invalid"), "reserved id");
    assert!(has(&bad("\"id\": \"clean\"", "\"id\": \"Clean_1\""), "manifest-invalid"), "id pattern");
    assert!(has(&bad("\"entry\": \"index.html\"", "\"entry\": \"../index.html\""), "entry-unsafe"));
    assert!(has(&bad("\"entry\": \"index.html\"", "\"entry\": \"a\\\\b.html\""), "entry-unsafe"));
    assert!(has(&bad("\"entry\": \"index.html\"", "\"entry\": \"/etc/passwd\""), "entry-unsafe"));
    assert!(has(&bad("\"entry\": \"index.html\"", "\"entry\": \"nope.html\""), "entry-missing"));
    assert!(has(&bad("\"bridge\": 1", "\"bridge\": 2"), "manifest-invalid"));
    assert!(has(&bad("\"listens\": [\"issues\"]", "\"listens\": [\"address\"]"), "manifest-invalid"));
    assert!(has(&bad("\"version\": \"0.1.0\"", "\"version\": \"1\""), "manifest-invalid"));
    assert!(has(&bad("\"bridge\": 1,", "\"bridge\": 1, \"homepage\": \"x\","), "manifest-invalid"), "unknown field");
    assert!(has(&bad("\"required\": false", "\"required\": \"no\""), "manifest-invalid"));
    assert!(has(&bad("{ \"id\": \"fec-donors\", \"required\": false }", "{ \"id\": \"legislation-il\", \"required\": false }"), "manifest-invalid"), "listed twice");
    let (_t, d) = edit("clean", "dashboard.json", |_| "{ not json".into());
    assert!(has(&check(&d, &registry()), "manifest-invalid"));
    let (_t, d) = stage("clean");
    fs::remove_file(d.join("dashboard.json")).unwrap();
    assert!(has(&check(&d, &registry()), "manifest-missing"));
}

#[test]
fn govbot_js_must_be_the_shipped_one() {
    let (_t, d) = edit("clean", "govbot.js", |s| s.replace("var BRIDGE = 1;", "var BRIDGE = 1; /* mine */"));
    assert!(has(&check(&d, &registry()), "sdk-changed"));
    let (_t, d) = stage("clean");
    fs::remove_file(d.join("govbot.js")).unwrap();
    assert!(has(&check(&d, &registry()), "sdk-missing"));
    // Windows line endings are the same file
    let (_t, d) = edit("clean", "govbot.js", |s| s.replace('\n', "\r\n"));
    assert!(check(&d, &registry()).ok);
    // not loading it is as bad as not having it
    let (_t, d) = edit("clean", "index.html", |s| s.replace("<script src=\"govbot.js\"></script>", ""));
    assert!(has(&check(&d, &registry()), "sdk-not-loaded"));
}

#[test]
fn a_page_in_a_subfolder_loads_the_sdk_from_the_root() {
    let (_t, d) = stage("clean");
    fs::create_dir(d.join("pages")).unwrap();
    let html = fs::read_to_string(d.join("index.html")).unwrap().replace("href=\"govbot.css\"", "href=\"../govbot.css\"").replace("src=\"govbot.js\"", "src=\"../govbot.js\"");
    fs::write(d.join("pages/home.html"), html).unwrap();
    fs::remove_file(d.join("index.html")).unwrap();
    let m = fs::read_to_string(d.join("dashboard.json")).unwrap().replace("index.html", "pages/home.html");
    fs::write(d.join("dashboard.json"), m).unwrap();
    let r = check(&d, &registry());
    assert!(r.ok && r.findings.is_empty(), "{}", r.render());
}

#[test]
fn warnings_do_not_fail_a_dashboard() {
    let (_t, d) = edit("clean", "index.html", |s| s.replace("<h1>Housing bills</h1>", "").replace("link rel=\"stylesheet\" href=\"govbot.css\"", "meta name=\"x\"").replace("Bills with housing", "The 12 bills with housing"));
    let r = check(&d, &registry());
    assert!(r.ok, "{}", r.render());
    let w = rules(&r, Level::Warning);
    for want in ["no-heading", "css-not-loaded", "number-in-text"] {
        assert!(w.contains(&want), "{want} missing from {w:?}");
    }
}

#[test]
fn settings_without_listens_is_a_warning() {
    let (_t, d) = edit("clean", "dashboard.json", |s| s.replace(",\n  \"listens\": [\"issues\"]", ""));
    let r = check(&d, &registry());
    assert!(r.ok && has(&r, "settings-not-listened"), "{}", r.render());
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folder_is_an_error() {
    let (_t, d) = stage("clean");
    std::os::unix::fs::symlink("/etc/passwd", d.join("data.txt")).unwrap();
    assert!(has(&check(&d, &registry()), "symlink"));
}

// ----- the command itself: exit code and --json -----

fn govbot(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_govbot")).args(args).output().unwrap()
}

#[test]
fn the_command_exits_0_for_clean_and_1_for_errors_and_2_for_no_folder() {
    let cat = fixtures().join("catalogs.json");
    let cat = cat.to_str().unwrap();
    let (_t, clean) = stage("clean");
    let o = govbot(&["dash", "check", clean.to_str().unwrap(), "--catalogs", cat]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(String::from_utf8_lossy(&o.stdout).contains("clean: passes"));

    let (_t, bad) = stage("uses-fetch");
    let o = govbot(&["dash", "check", bad.to_str().unwrap(), "--catalogs", cat]);
    assert_eq!(o.status.code(), Some(1));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("error") && out.contains("index.html:9") && out.contains("[uses-fetch]"), "{out}");

    let o = govbot(&["dash", "check", "/nonexistent/folder", "--catalogs", cat]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn json_output_has_the_findings_and_the_same_exit_code() {
    let cat = fixtures().join("catalogs.json");
    let (_t, d) = stage("bad-catalog");
    let o = govbot(&["dash", "check", d.to_str().unwrap(), "--catalogs", cat.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["id"], "bad-catalog");
    assert!(v["errors"].as_u64().unwrap() >= 2);
    assert!(v["findings"].as_array().unwrap().iter().any(|f| f["rule"] == "unknown-catalog" && f["level"] == "error" && f["file"] == "dashboard.json"));
}

#[test]
fn the_schema_and_the_checker_agree_on_the_id_pattern_and_required_fields() {
    let schema: serde_json::Value = serde_json::from_str(&fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/govbot.dashboard.schema.json")).unwrap()).unwrap();
    assert_eq!(schema["properties"]["id"]["pattern"], "^[a-z0-9][a-z0-9-]{0,62}$");
    let mut req: Vec<_> = schema["required"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    req.sort();
    assert_eq!(req, ["bridge", "catalogs", "description", "entry", "id", "name", "version"]);
    let mut props: Vec<_> = schema["properties"].as_object().unwrap().keys().map(String::as_str).collect();
    props.sort();
    assert_eq!(props, ["author", "bridge", "catalogs", "description", "entry", "icon", "id", "listens", "name", "version"]);
}
