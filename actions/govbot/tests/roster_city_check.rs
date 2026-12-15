//! `govbot roster --check-city`: the Chicago roster against the city's own Ward Offices list, read
//! from a local stand-in for data.cityofchicago.org (no external network).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

fn govbot(data: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(args)
        .arg(format!("--govbot-dir={}", data.display()))
        .output()
        .unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into(), String::from_utf8_lossy(&out.stderr).into())
}

/// Answers one request per (status, body), returning the request lines it was sent.
fn serve(answers: Vec<(u16, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    serve_with(answers.into_iter().map(|(s, b)| (s, String::new(), b)).collect())
}

/// The same, each answer with extra header lines ("Location: ...\r\n").
fn serve_with(answers: Vec<(u16, String, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/resource/htai-wnw4.json?$select=ward,alderman&$limit=100", listener.local_addr().unwrap().port());
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, headers, body) in answers {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap();
            seen.push(String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string());
            let reason = if status == 200 { "OK" } else { "Error" };
            let _ = write!(s, "HTTP/1.1 {status} {reason}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
        seen
    });
    (url, server)
}

fn city_list(ward_42: &str) -> String {
    let rows: Vec<serde_json::Value> = (1..=50)
        .map(|w| serde_json::json!({"ward": format!("{w}"), "alderman": if w == 42 { ward_42.to_string() } else { format!("Alder{w}, Ann") }}))
        .collect();
    serde_json::to_string(&rows).unwrap()
}

fn roster(ward_42: (&str, &str)) -> String {
    let people: Vec<serde_json::Value> = (1..=50)
        .map(|w| {
            let (given, family) = if w == 42 { (ward_42.0.to_string(), ward_42.1.to_string()) } else { ("Ann".to_string(), format!("Alder{w}")) };
            serde_json::json!({"ocd_person": format!("ocd-person/{w}"), "name": format!("{given} {family}"), "given": given, "family": family,
                "other_names": [], "party": "", "chamber": "legislature", "district": w.to_string(), "start": "", "end": "2027-05-16"})
        })
        .collect();
    serde_json::json!({"schema": 1, "state": "chi", "generated_at": "2026-12-14T00:00:00Z", "people": people}).to_string()
}

const WARDS: &str = r#"{"type":"FeatureCollection","features":[
 {"type":"Feature","properties":{"ward":"42"},"geometry":{"type":"Polygon","coordinates":[[[-87.7,41.8],[-87.6,41.8],[-87.6,41.9],[-87.7,41.9],[-87.7,41.8]]]}}]}"#;

fn alder_in_ward_42(data: &Path) -> serde_json::Value {
    let wards = data.join("w.geojson");
    std::fs::write(&wards, WARDS).unwrap();
    let (code, out, err) = govbot(data, &["reps", "--state=il", "--lower=12", "--upper=6", "--cd=7", "--point=41.85,-87.65", &format!("--wards={}", wards.display())]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    v["politicians"].as_array().unwrap().iter().find(|p| p["office"] == "alderperson").cloned().unwrap()
}

#[test]
fn a_ward_the_city_gives_to_someone_else_is_saved_with_its_source_and_shown_by_reps() {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("govbot_data");
    std::fs::create_dir_all(data.join("roster")).unwrap();
    let roster_file = data.join("roster/chi.json");
    std::fs::write(&roster_file, roster(("Brendan", "Reilly"))).unwrap();
    let before = std::fs::read(&roster_file).unwrap();

    let (url, server) = serve(vec![(200, city_list("Ward, Wanda")), (500, "{}".into())]);
    let (code, out, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("1 ward(s) differ") && out.contains("Ward 42: the roster has Brendan Reilly; the city lists Ward, Wanda"), "{out}");

    let check: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(data.join("roster/chi-city-check.json")).unwrap()).unwrap();
    assert_eq!(check["schema"], 1);
    assert_eq!(check["source_url"], url.as_str());
    assert_eq!(check["source_page"], "https://data.cityofchicago.org/d/htai-wnw4");
    assert_eq!(check["source_name"], "City of Chicago Data Portal, Ward Offices");
    assert_eq!(check["roster_generated_at"], "2026-12-14T00:00:00Z");
    assert_eq!(check["wards_checked"], 50);
    assert!(check["fetched_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(check["differences"], serde_json::json!([{"ward": "42", "roster_name": "Brendan Reilly", "city_name": "Ward, Wanda"}]));
    assert_eq!(std::fs::read(&roster_file).unwrap(), before, "the roster is never edited");

    // reps (and so audit) names the city's alderperson next to the roster's.
    let alder = alder_in_ward_42(&data);
    assert_eq!(alder["name"], "Brendan Reilly");
    assert_eq!(alder["end"], "2027-05-16");
    assert_eq!(alder["city_list"]["name"], "Ward, Wanda");
    assert_eq!(alder["city_list"]["checked_at"], check["fetched_at"]);
    assert_eq!(alder["city_list"]["source_url"], "https://data.cityofchicago.org/d/htai-wnw4");

    // The city's site down: an error, and the last check stays as it was.
    let saved = std::fs::read(data.join("roster/chi-city-check.json")).unwrap();
    let (code, _, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_ne!(code, 0);
    assert!(err.contains("HTTP 500"), "{err}");
    assert_eq!(std::fs::read(data.join("roster/chi-city-check.json")).unwrap(), saved);

    // The whole list was asked for both times, never one ward.
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 2);
    for line in seen {
        assert!(line.starts_with("GET /resource/htai-wnw4.json?$select=ward,alderman&$limit=100 "), "{line}");
        assert!(!line.contains("ward=") && !line.contains("$where"), "{line}");
    }

    // A newer roster that has caught up: the old check no longer applies to the person shown.
    std::fs::write(&roster_file, roster(("Wanda", "Ward"))).unwrap();
    let alder = alder_in_ward_42(&data);
    assert_eq!(alder["name"], "Wanda Ward");
    assert!(alder.get("city_list").is_none(), "{alder}");
}

#[test]
fn the_check_needs_a_chicago_roster_and_a_whole_list() {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("govbot_data");
    std::fs::create_dir_all(data.join("roster")).unwrap();
    let (url, server) = serve(vec![(200, city_list("Reilly, Brendan"))]);
    let (code, _, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_ne!(code, 0);
    assert!(err.contains("no Chicago roster"), "{err}");
    server.join().unwrap();

    std::fs::write(data.join("roster/chi.json"), roster(("Brendan", "Reilly"))).unwrap();
    let short: Vec<serde_json::Value> = serde_json::from_str::<Vec<serde_json::Value>>(&city_list("Reilly, Brendan")).unwrap().into_iter().take(49).collect();
    let (url, server) = serve(vec![(200, serde_json::to_string(&short).unwrap()), (200, city_list("Reilly, Brendan"))]);
    let (code, _, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_ne!(code, 0);
    assert!(err.contains("not wards 1-50"), "{err}");
    assert!(!data.join("roster/chi-city-check.json").exists(), "nothing saved from a short list");
    let (code, out, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("all 50 wards match"), "{out}");
    server.join().unwrap();

    // It goes alone: no other roster is downloaded with it.
    let (code, _, err) = govbot(&data, &["roster", "--check-city", "--state", "il"]);
    assert_ne!(code, 0);
    assert!(err.contains("cannot be used with"), "{err}");
}

#[test]
fn only_https_a_short_answer_and_one_redirect_are_accepted() {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("govbot_data");
    std::fs::create_dir_all(data.join("roster")).unwrap();
    std::fs::write(data.join("roster/chi.json"), roster(("Brendan", "Reilly"))).unwrap();
    let saved = data.join("roster/chi-city-check.json");

    // Plain http anywhere but this computer is refused before anything is sent.
    let (code, _, err) = govbot(&data, &["roster", "--check-city", "--city-url=http://data.cityofchicago.org/resource/htai-wnw4.json"]);
    assert_ne!(code, 0);
    assert!(err.contains("https only"), "{err}");

    // An answer over 1 MiB is refused (said by its length, or found while reading).
    let (url, server) = serve(vec![(200, "x".repeat(2 << 20))]);
    let (code, _, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_ne!(code, 0);
    assert!(err.contains("over 1 MiB"), "{err}");
    server.join().unwrap();

    // Redirects that go on are given up (the stand-in answers whatever comes, so it isn't waited for).
    let (url, _server) = serve_with((0..3).map(|_| (302, "Location: /again\r\n".to_string(), String::new())).collect());
    let (code, _, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_ne!(code, 0, "{err}");
    assert!(err.to_lowercase().contains("redirect"), "{err}");
    assert!(!saved.exists(), "nothing saved from any of these");

    // One redirect (as a moved address would add) is followed.
    let list = city_list("Reilly, Brendan");
    let (url, server) = serve_with(vec![(302, "Location: /moved\r\n".into(), String::new()), (200, String::new(), list)]);
    let (code, out, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("all 50 wards match"), "{out}");
    server.join().unwrap();
    std::fs::remove_file(&saved).unwrap();

    // A name with control and direction characters is saved without them.
    let (url, server) = serve(vec![(200, city_list("Ward,\u{202e} Wanda\u{0007}"))]);
    let (code, _, err) = govbot(&data, &["roster", "--check-city", &format!("--city-url={url}")]);
    assert_eq!(code, 0, "{err}");
    let check: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&saved).unwrap()).unwrap();
    assert_eq!(check["differences"][0]["city_name"], "Ward, Wanda");
    server.join().unwrap();
}
