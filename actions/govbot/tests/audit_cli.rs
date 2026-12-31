//! `govbot audit` end to end on a tiny made-up Illinois: sponsorships, a floor vote that
//! writes only a surname, a missed vote, an untagged bill that must not count, a tag with
//! no definition, and a Congress that is not downloaded.

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn person(id: &str, name: &str, family: &str, chamber: &str, district: &str) -> Value {
    serde_json::json!({"ocd_person": id, "name": name, "given": name.split(' ').next().unwrap(), "family": family,
        "other_names": [], "party": "Democratic", "chamber": chamber, "district": district, "start": "2021-01-13"})
}

/// A path as this computer names it on disk (`country:us` is `country_us` on Windows).
fn d(path: &str) -> String {
    govbot::layout::on_disk(path)
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn vote_line(identifier: &str, date: &str, rows: &[(&str, &str)]) -> String {
    vote_line_in(identifier, date, "lower", rows)
}

fn vote_line_in(identifier: &str, date: &str, chamber: &str, rows: &[(&str, &str)]) -> String {
    let votes: Vec<Value> = rows.iter().map(|(n, o)| serde_json::json!({"option": o, "voter_name": n, "note": ""})).collect();
    serde_json::json!({"id": format!("{date}.vote_event.pass.{chamber}"), "chamber": chamber, "vote_event": {
        "motion_text": "Third Reading", "start_date": date, "result": "pass", "organization": format!("~{{\"classification\": \"{chamber}\"}}"),
        "bill_identifier": identifier, "counts": [{"option": "yes", "value": 1}, {"option": "not voting", "value": 1}], "votes": votes}})
    .to_string()
        + "\n"
}

fn bill(root: &Path, id: &str, sponsors: &[(&str, bool)]) {
    let sp: Vec<Value> = sponsors.iter().map(|(n, p)| serde_json::json!({"name": n, "classification": if *p {"primary"} else {"cosponsor"}, "entity_type": "person", "primary": p})).collect();
    let m = serde_json::json!({"legislative_session": "104th", "identifier": id, "title": format!("{id} TITLE"),
        "from_organization": "~{\"classification\": \"lower\"}", "classification": ["bill"], "sponsorships": sp,
        "actions": [{"description": "Filed", "date": "2026-02-12", "classification": ["filing"]}]});
    write(&root.join(d(&format!("il-104th/country:us/state:il/sessions/104th/bills/{id}/metadata.json"))), &m.to_string());
}

#[test]
fn audit_lists_cited_sponsorships_and_votes_and_says_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let repos = data.join("repos");
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": [
        person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12"),
        person("ocd-person/s", "Sara Feigenholtz", "Feigenholtz", "upper", "6"),
        person("ocd-person/o", "Omar Other", "Other", "lower", "99")]}).to_string());
    bill(&repos, "HB1", &[("Margaret Croke", true), ("Omar Other", false)]);
    bill(&repos, "HB2", &[("Margaret Croke", true)]);
    let b1 = repos.join(d("il-104th/country:us/state:il/sessions/104th/bills/HB1"));
    write(&b1.join("vote_event_logs.jsonl"), &vote_line("HB1", "2026-05-29", &[("Croke", "yes"), ("Other", "not voting")]));
    let b2 = repos.join(d("il-104th/country:us/state:il/sessions/104th/bills/HB2"));
    write(&b2.join("vote_event_logs.jsonl"), &vote_line("HB2", "2026-05-30", &[("Croke", "not voting")]));
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    // HB1 is on the topic; HB2 was scored and is not.
    write(&ws.join(d("country:us/state:il/sessions/104th/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HB1":{"score":{"final_score":0.9}},"HB2":{"score":{"final_score":0.1}}},"scored_bills":["HB1","HB2"]}"#);

    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .current_dir(&ws)
        .args(["audit", "--state", "il", "--lower", "12", "--upper", "6", "--tags", "housing,renter-protections", "--govbot-dir"])
        .arg(&data)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let a: Value = serde_json::from_slice(&out.stdout).unwrap();

    let croke = &a["politicians"][0];
    assert_eq!(croke["politician"]["name"], "Margaret Croke");
    assert_eq!(croke["sponsored"].as_array().unwrap().len(), 1, "HB2 is not on the topic");
    assert_eq!(croke["sponsored"][0]["bill"]["identifier"], "HB1");
    assert_eq!(croke["sponsored"][0]["citation"]["repo"], "il-104th");
    assert_eq!(croke["votes"].as_array().unwrap().len(), 1);
    assert_eq!(croke["votes"][0]["vote"], "yes");
    assert_eq!(croke["votes"][0]["label"], "Voted yes");
    assert_eq!(croke["votes"][0]["match"]["as_written"], "Croke");
    assert_eq!(croke["votes"][0]["match"]["confidence"], "high", "one Croke seated in the House");
    assert_eq!(croke["votes"][0]["match"]["method"], "unique_surname_in_chamber");
    assert!(croke["votes"][0]["citation"]["path"].as_str().unwrap().contains("HB1"));
    assert_eq!(croke["missed"]["roll_calls"], 1);
    assert_eq!(croke["by_tag"]["housing"]["sponsored"], 1);
    assert_eq!(a["feed"][0]["kind"], "voted", "newest first");

    // The senator has nothing on this topic; that is stated as zero, not invented.
    assert_eq!(a["politicians"][1]["votes"].as_array().unwrap().len(), 0);

    let notes = a["coverage"]["notes"].to_string();
    assert!(notes.contains("renter-protections"), "{notes}");
    assert_eq!(a["tags"], serde_json::json!(["housing"]));
    assert!(notes.contains("The U.S. roster is not downloaded yet"), "{notes}");
}

#[test]
fn audit_without_a_roster_says_so_instead_of_returning_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .current_dir(dir.path())
        .args(["audit", "--state", "il", "--lower", "12", "--tags", "housing", "--govbot-dir"])
        .arg(dir.path().join("govbot_data"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let a: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(a["politicians"].as_array().unwrap().is_empty());
    assert!(a["coverage"]["notes"].to_string().contains("roster"));
}

/// Runs audit in a fresh workspace and returns the JSON.
fn run_audit(dir: &Path, args: &[&str]) -> Value {
    let ws = dir.join("ws");
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .current_dir(&ws)
        .args(["audit"])
        .args(args)
        .arg("--govbot-dir")
        .arg(dir.join("govbot_data"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn il_workspace(dir: &Path, roster: Vec<Value>, vote_chamber: &str, vote_date: &str, rows: &[(&str, &str)]) {
    let data = dir.join("govbot_data");
    let repos = data.join("repos");
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": roster}).to_string());
    bill(&repos, "HB1", &[("Margaret Croke", true)]);
    let b1 = repos.join(d("il-104th/country:us/state:il/sessions/104th/bills/HB1"));
    write(&b1.join("vote_event_logs.jsonl"), &vote_line_in("HB1", vote_date, vote_chamber, rows));
    let ws = dir.join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    write(&ws.join(d("country:us/state:il/sessions/104th/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HB1":{"score":{"final_score":0.9}}},"scored_bills":["HB1"]}"#);
}

#[test]
fn two_seated_members_with_one_surname_are_never_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12"), person("ocd-person/h2", "Zoe Croke", "Croke", "lower", "40")],
        "lower", "2026-05-29", &[("Croke", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    assert_eq!(a["politicians"][0]["votes"].as_array().unwrap().len(), 0, "{a}");
}

#[test]
fn a_bare_surname_before_the_member_was_seated_is_not_theirs() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2020-05-29", &[("Croke", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    assert_eq!(a["politicians"][0]["votes"].as_array().unwrap().len(), 0, "start is 2021-01-13: {a}");
}

#[test]
fn a_vote_in_the_other_chamber_is_not_counted() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "upper", "2026-05-29", &[("Croke", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    assert_eq!(a["politicians"][0]["votes"].as_array().unwrap().len(), 0);
}

#[test]
fn a_congress_sponsorship_needs_the_bioguide_not_just_a_surname() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let mut kelly = person("ocd-person/k", "Robin Kelly", "Kelly", "lower", "2");
    kelly["state"] = "il".into();
    kelly["bioguide"] = "K000385".into();
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": []}).to_string());
    write(&data.join("roster/us.json"), &serde_json::json!({"schema": 1, "state": "us", "generated_at": "x", "people": [kelly]}).to_string());
    // Mark Kelly's bill: sponsor "Mark Kelly", with his id, not Robin's.
    let m = serde_json::json!({"legislative_session": "119", "identifier": "S1", "title": "S1 TITLE", "classification": ["bill"],
        "sponsorships": [{"name": "Mark Kelly", "classification": "primary", "entity_type": "person", "primary": true}],
        "extras": {"sponsor_bioguides": ["K000377"]}, "actions": [{"description": "Introduced", "date": "2026-02-12", "classification": []}]});
    write(&data.join(d("repos/usa-legislation/country:us/state:usa/sessions/119/bills/S1/metadata.json")), &m.to_string());
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    write(&ws.join(d("country:us/state:usa/sessions/119/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"S1":{"score":{"final_score":0.9}}},"scored_bills":["S1"]}"#);
    let a = run_audit(dir.path(), &["--state", "il", "--cd", "2", "--tags", "housing"]);
    let robin = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == "Robin Kelly").expect("Robin is listed");
    assert_eq!(robin["sponsored"].as_array().unwrap().len(), 0, "Mark Kelly's bill is not Robin's: {a}");
}

#[test]
fn a_bill_named_twice_in_a_tag_file_is_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2026-05-29", &[("Croke", "yes")]);
    // The same bill under two spellings of its number.
    let ws = dir.path().join("ws");
    write(&ws.join(d("country:us/state:il/sessions/104th/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HB1":{"score":{"final_score":0.9}},"HB 1":{"score":{"final_score":0.9}}},"scored_bills":["HB1","HB 1"]}"#);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    assert_eq!(a["politicians"][0]["votes"].as_array().unwrap().len(), 1, "{a}");
    assert_eq!(a["politicians"][0]["missed"]["roll_calls"], 1);
    assert_eq!(a["feed"].as_array().unwrap().iter().filter(|f| f["kind"] == "voted").count(), 1);
}

#[test]
fn an_unreadable_tag_file_is_a_note_not_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2026-05-29", &[("Croke", "yes")]);
    write(&dir.path().join(d("ws/country:us/state:il/sessions/104th/tags/housing.tag.json")), "{\"tag_config\": {\"thr");
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    assert!(a["coverage"]["notes"].to_string().contains("could not be read"), "{a}");
    assert_eq!(a["politicians"][0]["votes"].as_array().unwrap().len(), 0);
}

#[test]
fn attendance_counts_every_roll_call_and_a_chamber_can_be_audited_whole() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12"), person("ocd-person/h2", "Zoe Other", "Other", "lower", "40")],
        "lower", "2026-05-29", &[("Croke", "yes"), ("Other", "yes")]);
    // A bill no issue names: it must count toward attendance, not toward the issue.
    let repos = dir.path().join("govbot_data/repos");
    bill(&repos, "HB2", &[]);
    let b2 = repos.join(d("il-104th/country:us/state:il/sessions/104th/bills/HB2"));
    write(&b2.join("vote_event_logs.jsonl"), &vote_line("HB2", "2026-05-30", &[("Croke", "not voting"), ("Other", "yes")]));

    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    let people = a["politicians"].as_array().unwrap();
    assert_eq!(people.len(), 2, "the whole chamber: {a}");
    let croke = people.iter().find(|p| p["politician"]["name"] == "Margaret Croke").unwrap();
    // On the issue: one roll call (HB1). Attendance: both.
    assert_eq!(croke["missed"]["roll_calls"], 1, "{croke}");
    let att = &croke["attendance"];
    assert_eq!(att["roll_calls"], 2, "{croke}");
    assert_eq!(att["not_voting"], 1);
    assert_eq!(att["missed_votes"][0]["bill"]["identifier"], "HB2");
    assert!(att["missed_votes"][0]["citation"]["path"].as_str().unwrap().contains("HB2"), "{att}");
    assert_eq!(att["sessions"][0], "il/104th");
    let other = people.iter().find(|p| p["politician"]["name"] == "Zoe Other").unwrap();
    assert_eq!(other["attendance"]["not_voting"], 0);
}

#[test]
fn an_alderperson_is_read_by_voter_id_and_routine_items_count_for_attendance_only() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let ald = serde_json::json!({"ocd_person": "ocd-person/a42", "name": "Ann Alder", "given": "Ann", "family": "Alder", "other_names": ["Alder, Ann"],
        "party": "", "chamber": "legislature", "district": "42", "start": "2019-05-20"});
    write(&data.join("roster/chi.json"), &serde_json::json!({"schema": 1, "state": "chi", "generated_at": "x", "people": [ald]}).to_string());
    let sessions = "chi-legislation/country:us/state:il/place:chicago/sessions/2023-2027";
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    let mut scored = serde_json::Map::new();
    // O1 is real business on housing; O2 is flagged routine by the council's own data.
    for (id, routine) in [("O1", false), ("O2", true)] {
        let m = serde_json::json!({"legislative_session": "2023-2027", "identifier": id, "title": format!("{id} housing"), "classification": ["ordinance"],
            "from_organization": "~{\"classification\": \"legislature\"}", "extras": {"routine": routine},
            "sponsorships": [{"name": "Alder, Ann", "person_id": "ocd-person/a42", "primary": true, "entity_type": "person", "classification": "primary"}],
            "actions": [{"description": "Introduced", "date": "2025-02-01", "classification": ["introduction"]}]});
        let b = data.join("repos").join(d(&format!("{sessions}/bills/{id}")));
        write(&b.join("metadata.json"), &m.to_string());
        // The council writes a surname-and-first-name that no index would link; the id is what matters.
        let vote = serde_json::json!({"id": "v", "chamber": "legislature", "vote_event": {"motion_text": "Passed", "start_date": "2025-03-01", "result": "pass",
            "organization": "~{\"classification\": \"legislature\"}", "bill_identifier": id, "counts": [],
            "votes": [{"option": "not voting", "voter_name": "Someone Else Entirely", "voter_id": "ocd-person/a42", "note": ""}]}});
        write(&b.join("vote_event_logs.jsonl"), &(vote.to_string() + "\n"));
        scored.insert(id.into(), serde_json::json!({"score": {"final_score": 0.9}}));
    }
    write(&ws.join(d("country:us/state:il/place:chicago/sessions/2023-2027/tags/housing.tag.json")),
        &serde_json::json!({"tag_config": {"threshold": 0.5}, "bills": scored, "scored_bills": ["O1", "O2"]}).to_string());

    let a = run_audit(dir.path(), &["--state", "il", "--ward", "42", "--tags", "housing"]);
    let p = &a["politicians"][0];
    assert_eq!(p["politician"]["office"], "alderperson", "{a}");
    assert_eq!(p["sponsored"].as_array().unwrap().len(), 1, "the routine bill is not involvement: {p}");
    assert_eq!(p["votes"].as_array().unwrap().len(), 1, "only O1 is an involvement vote: {p}");
    assert_eq!(p["missed"]["roll_calls"], 2, "attendance still sees the routine roll call: {p}");
    assert_eq!(p["missed"]["not_voting"], 2);
    assert_eq!(p["by_tag"]["housing"]["not_voting"], 1, "{p}");
    assert_eq!(p["votes"][0]["match"]["method"], "voter_id");
}

#[test]
fn a_ward_with_no_council_roster_says_why_and_chamber_refuses_a_location() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("ws")).unwrap();
    let a = run_audit(dir.path(), &["--state", "il", "--ward", "7", "--tags", "housing"]);
    assert!(a["coverage"]["notes"].to_string().contains("Chicago City Council roster is not downloaded"), "{a}");
    assert!(!a["coverage"]["notes"].to_string().contains("U.S. roster"), "state and federal gaps stay out of a ward-only audit: {a}");
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .current_dir(dir.path().join("ws"))
        .args(["audit", "--state", "il", "--chamber", "lower", "--ward", "7", "--tags", "housing", "--govbot-dir"])
        .arg(dir.path().join("govbot_data"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("can't be combined"), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_member_the_records_spell_with_a_middle_initial_still_gets_every_roll_call() {
    let dir = tempfile::tempdir().unwrap();
    // The bill names "Margaret Croke"; one roll call says "Croke, Margaret A", the next just "Croke".
    let mut croke = person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12");
    croke["other_names"] = serde_json::json!(["Croke, Margaret A"]);
    il_workspace(dir.path(), vec![croke], "lower", "2026-05-29", &[("Croke, Margaret A", "yes")]);
    let repos = dir.path().join("govbot_data/repos");
    bill(&repos, "HB2", &[]);
    let b2 = repos.join(d("il-104th/country:us/state:il/sessions/104th/bills/HB2"));
    write(&b2.join("vote_event_logs.jsonl"), &vote_line("HB2", "2026-05-30", &[("Croke", "not voting")]));
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    let att = &a["politicians"][0]["attendance"];
    assert_eq!(att["roll_calls"], 2, "both spellings are one person: {a}");
    assert_eq!(att["not_voting"], 1);
}

#[test]
fn a_member_with_no_roll_calls_gets_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let mut late = person("ocd-person/l", "Late Joiner", "Joiner", "lower", "40");
    late["start"] = serde_json::json!("2026-09-01");
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12"), late], "lower", "2026-05-29", &[("Croke", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    let people = a["politicians"].as_array().unwrap();
    let croke = people.iter().find(|p| p["politician"]["name"] == "Margaret Croke").unwrap();
    assert!(croke["attendance"]["reason"].is_null(), "{croke}");
    let late = people.iter().find(|p| p["politician"]["name"] == "Late Joiner").unwrap();
    let r = &late["attendance"]["reason"];
    assert_eq!(r["code"], "joined_after_latest_votes", "{late}");
    assert_eq!(r["started"], "2026-09-01");
    assert_eq!(r["latest_roll_call"], "2026-05-29");
}

#[test]
fn every_spelling_keeps_its_own_method_and_confidence() {
    let dir = tempfile::tempdir().unwrap();
    // "Margaret Croke" (bill line), an exact roster alias, an initial-only alias, and a bare surname.
    let mut croke = person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12");
    croke["other_names"] = serde_json::json!(["Croke, Margaret A", "Croke, M"]);
    il_workspace(dir.path(), vec![croke], "lower", "2026-05-29", &[("Croke, Margaret A", "yes")]);
    let repos = dir.path().join("govbot_data/repos");
    for (id, who) in [("HB2", "Croke, M"), ("HB3", "Croke")] {
        bill(&repos, id, &[("Margaret Croke", false)]);
        let b = repos.join(d(&format!("il-104th/country:us/state:il/sessions/104th/bills/{id}")));
        write(&b.join("vote_event_logs.jsonl"), &vote_line(id, "2026-05-30", &[(who, "yes")]));
    }
    let ws = dir.path().join("ws");
    write(&ws.join(d("country:us/state:il/sessions/104th/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HB1":{"score":{"final_score":0.9}},"HB2":{"score":{"final_score":0.9}},"HB3":{"score":{"final_score":0.9}}},"scored_bills":["HB1","HB2","HB3"]}"#);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    let votes = a["politicians"][0]["votes"].as_array().unwrap();
    let by = |id: &str| votes.iter().find(|v| v["bill"]["identifier"] == id).unwrap_or_else(|| panic!("{id} missing: {a}"))["match"].clone();
    let full = by("HB1");
    let initial = by("HB2");
    let bare = by("HB3");
    eprintln!("full {full}\ninitial {initial}\nbare {bare}");
    assert_ne!(full["confidence"], "medium", "{full}");
    assert_eq!(bare["method"], "unique_surname_in_chamber");
    assert_eq!(bare["confidence"], "high");
    // The initial-only alias must not borrow the full name's confidence.
    let rank = |c: &serde_json::Value| ["medium", "high", "exact"].iter().position(|x| c == x).unwrap();
    assert!(rank(&initial["confidence"]) <= rank(&full["confidence"]), "{initial} vs {full}");
}

#[test]
fn a_roster_alias_with_someone_elses_surname_is_not_merged_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut croke = person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12");
    croke["other_names"] = serde_json::json!(["Zoe Other"]);
    il_workspace(dir.path(), vec![croke, person("ocd-person/h2", "Zoe Other", "Other", "lower", "40")], "lower", "2026-05-29", &[("Margaret Croke", "yes"), ("Zoe Other", "no")]);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    let croke = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == "Margaret Croke").unwrap();
    assert_eq!(croke["attendance"]["roll_calls"], 1, "Zoe's vote is not Margaret's: {croke}");
}

#[test]
fn only_the_one_unaccounted_for_member_can_be_called_the_speaker() {
    // Four seats; floor votes list three names. Croke, Other and Third are listed. Speaker (the fourth) is not.
    let make = |dir: &std::path::Path, extra_zero: bool| {
        let mut roster = vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12"), person("ocd-person/h2", "Zoe Other", "Other", "lower", "40"),
            person("ocd-person/h3", "Tom Third", "Third", "lower", "41"), person("ocd-person/h4", "Sam Speaker", "Speaker", "lower", "7")];
        if extra_zero { roster.push(person("ocd-person/h5", "Una Unlisted", "Unlisted", "lower", "8")); }
        // With a second member missing, a name the roster doesn't know keeps the count at seats - 1.
        let rows: Vec<(&str, &str)> = if extra_zero { vec![("Croke", "yes"), ("Other", "yes"), ("Third", "yes"), ("Ghost", "yes")] } else { vec![("Croke", "yes"), ("Other", "yes"), ("Third", "yes")] };
        il_workspace(dir, roster, "lower", "2026-05-29", &rows);
        let repos = dir.join("govbot_data/repos");
        for k in 0..10 {
            let id = format!("HB{}", 10 + k);
            bill(&repos, &id, &[]);
            let b = repos.join(d(&format!("il-104th/country:us/state:il/sessions/104th/bills/{id}")));
            write(&b.join("vote_event_logs.jsonl"), &vote_line(&id, "2026-05-30", &rows));
        }
        run_audit(dir, &["--state", "il", "--chamber", "lower", "--tags", "housing"])
    };
    let code = |a: &Value, name: &str| a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == name).unwrap()["attendance"]["reason"]["code"].clone();
    let dir = tempfile::tempdir().unwrap();
    let a = make(dir.path(), false);
    assert_eq!(code(&a, "Sam Speaker"), "speaker_not_listed", "{a}");
    // A second member with no rows: nobody can be told they are the Speaker.
    let dir2 = tempfile::tempdir().unwrap();
    let b = make(dir2.path(), true);
    assert_eq!(code(&b, "Sam Speaker"), "none_found", "{b}");
    assert_eq!(code(&b, "Una Unlisted"), "none_found", "{b}");
}

#[test]
fn accents_and_hyphenated_surnames_still_match_a_bare_surname_on_a_roll_call() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(),
        vec![person("ocd-person/b", "Nanette Barragán", "Barragán", "lower", "12"), person("ocd-person/s", "Mike Simmons-Gessesse", "Simmons-Gessesse", "lower", "40"),
             person("ocd-person/k", "Sydney Kamlager", "Kamlager-Dove", "lower", "41")],
        "lower", "2026-05-29", &[("Barragan", "yes"), ("Simmons", "yes"), ("Kamlager-Dove", "no")]);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    for n in ["Nanette Barragán", "Mike Simmons-Gessesse", "Sydney Kamlager"] {
        let e = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == n).unwrap();
        assert_eq!(e["attendance"]["roll_calls"], 1, "{n}: {e}");
    }
}

#[test]
fn a_bare_hyphen_part_shared_by_two_members_is_not_guessed() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(),
        vec![person("ocd-person/s", "Mike Simmons-Gessesse", "Simmons-Gessesse", "lower", "40"), person("ocd-person/t", "Tina Simmons", "Simmons", "lower", "41")],
        "lower", "2026-05-29", &[("Simmons", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    let mike = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == "Mike Simmons-Gessesse").unwrap();
    assert_eq!(mike["attendance"]["roll_calls"], 0, "two members could be 'Simmons': {mike}");
    let tina = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == "Tina Simmons").unwrap();
    assert_eq!(tina["attendance"]["roll_calls"], 0, "a bare 'Simmons' is not Tina's either, with a Simmons-Gessesse in the chamber: {tina}");
}

#[test]
fn congress_rolls_match_by_the_members_own_id_even_when_the_name_is_ambiguous() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let mk = |id: &str, name: &str, given: &str, family: &str, st: &str, bio: &str| {
        let mut p = person(id, name, family, "lower", "1");
        p["given"] = given.into();
        p["state"] = st.into();
        p["bioguide"] = bio.into();
        p["chamber"] = "lower".into();
        p
    };
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": []}).to_string());
    write(&data.join("roster/us.json"), &serde_json::json!({"schema": 1, "state": "us", "generated_at": "x", "people": [
        mk("ocd-person/a", "Austin Scott", "Austin", "Scott", "ga", "S001189"), mk("ocd-person/f", "Scott Franklin", "Scott", "Franklin", "fl", "F000472"),
        mk("ocd-person/l", "Lois Frankel", "Lois", "Frankel", "fl", "F000462")]}).to_string());
    let m = serde_json::json!({"legislative_session": "119", "identifier": "HR1", "title": "HR1 TITLE", "classification": ["bill"], "sponsorships": [],
        "actions": [{"description": "Introduced", "date": "2026-02-12", "classification": []}]});
    let b = data.join(d("repos/usa-legislation/country:us/state:usa/sessions/119/bills/HR1"));
    write(&b.join("metadata.json"), &m.to_string());
    let rows = serde_json::json!([
        {"option": "yes", "voter_name": "Scott, Austin", "voter_id": "", "note": "S001189"},
        {"option": "no", "voter_name": "Franklin, Scott", "voter_id": "", "note": "F000472"},
        {"option": "yes", "voter_name": "Frankel, Lois", "voter_id": "", "note": "F000462"}]);
    let ev = serde_json::json!({"id": "x", "chamber": "lower", "vote_event": {"motion_text": "Passage", "start_date": "2026-05-29", "result": "pass", "bill_identifier": "HR1",
        "organization": "~{\"classification\": \"lower\"}", "counts": [{"option": "yes", "value": 2}], "votes": rows}});
    write(&b.join("vote_event_logs.jsonl"), &(ev.to_string() + "\n"));
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    write(&ws.join(d("country:us/state:usa/sessions/119/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HR1":{"score":{"final_score":0.9}}},"scored_bills":["HR1"]}"#);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "us_house", "--tags", "housing"]);
    for (n, vote) in [("Austin Scott", "yes"), ("Scott Franklin", "no"), ("Lois Frankel", "yes")] {
        let e = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["name"] == n).unwrap_or_else(|| panic!("{n} missing: {a}"));
        assert_eq!(e["attendance"]["roll_calls"], 1, "{n}: {e}");
        assert_eq!(e["votes"][0]["vote"], vote, "{n}: {e}");
        assert_eq!(e["votes"][0]["match"]["method"], "bioguide");
    }
}

#[test]
fn two_senators_named_graham_are_told_apart_by_state_party_and_who_held_the_seat() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let mut darline = person("ocd-person/d", "Darline Graham", "Graham", "upper", "SC");
    darline["state"] = "sc".into();
    darline["party"] = "Republican".into();
    darline["bioguide"] = "G000608".into();
    darline["start"] = "2026-07-14".into();
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": []}).to_string());
    write(&data.join("roster/us.json"), &serde_json::json!({"schema": 1, "state": "us", "generated_at": "x", "people": [darline]}).to_string());
    let b = data.join(d("repos/usa-legislation/country:us/state:usa/sessions/119/bills/S1"));
    write(&b.join("metadata.json"), &serde_json::json!({"legislative_session": "119", "identifier": "S1", "title": "S1 TITLE", "classification": ["bill"], "sponsorships": [],
        "actions": [{"description": "Introduced", "date": "2026-02-12", "classification": []}]}).to_string());
    let ev = |date: &str, note: &str| {
        serde_json::json!({"id": date, "chamber": "upper", "vote_event": {"motion_text": "Passage", "start_date": date, "result": "pass", "bill_identifier": "S1",
            "organization": "~{\"classification\": \"upper\"}", "counts": [{"option": "yes", "value": 1}],
            "votes": [{"option": "yes", "voter_name": "Graham (R-SC)", "voter_id": "", "note": note}]}}).to_string() + "\n"
    };
    // Lindsey's rows (S293) before Darline took the seat, Darline's (S441) after.
    write(&b.join("vote_event_logs.jsonl"), &(ev("2026-06-24", "S293") + &ev("2026-08-01", "S441")));
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    write(&ws.join(d("country:us/state:usa/sessions/119/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"S1":{"score":{"final_score":0.9}}},"scored_bills":["S1"]}"#);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "us_senate", "--tags", "housing"]);
    let e = &a["politicians"][0];
    assert_eq!(e["attendance"]["roll_calls"], 1, "only the vote after she took the seat: {e}");
    assert_eq!(e["votes"][0]["match"]["method"], "surname_state", "{e}");
    assert_eq!(e["votes"][0]["date"], "2026-08-01");
}

#[test]
fn a_member_found_only_by_id_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let mk = |id: &str, st: &str, bio: &str| {
        let mut p = person(id, "Pat Lee", "Lee", "lower", "1");
        p["state"] = st.into();
        p["bioguide"] = bio.into();
        p
    };
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": []}).to_string());
    write(&data.join("roster/us.json"), &serde_json::json!({"schema": 1, "state": "us", "generated_at": "x", "people": [mk("ocd-person/a", "ga", "L000001"), mk("ocd-person/b", "fl", "L000002")]}).to_string());
    let b = data.join(d("repos/usa-legislation/country:us/state:usa/sessions/119/bills/HR1"));
    write(&b.join("metadata.json"), &serde_json::json!({"legislative_session": "119", "identifier": "HR1", "title": "HR1 TITLE", "classification": ["bill"], "sponsorships": [],
        "actions": [{"description": "Introduced", "date": "2026-02-12", "classification": []}]}).to_string());
    let ev = serde_json::json!({"id": "x", "chamber": "lower", "vote_event": {"motion_text": "Passage", "start_date": "2026-05-29", "result": "pass", "bill_identifier": "HR1",
        "organization": "~{\"classification\": \"lower\"}", "counts": [{"option": "yes", "value": 1}],
        "votes": [{"option": "yes", "voter_name": "Lee", "voter_id": "", "note": "L000001"}, {"option": "no", "voter_name": "Lee", "voter_id": "", "note": "L000002"}]}});
    write(&b.join("vote_event_logs.jsonl"), &(ev.to_string() + "\n"));
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    write(&ws.join(d("country:us/state:usa/sessions/119/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HR1":{"score":{"final_score":0.9}}},"scored_bills":["HR1"]}"#);
    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "us_house", "--tags", "housing"]);
    for (id, vote) in [("ocd-person/a", "yes"), ("ocd-person/b", "no")] {
        let e = a["politicians"].as_array().unwrap().iter().find(|p| p["politician"]["id"] == id).unwrap();
        assert_eq!(e["votes"][0]["vote"], vote, "{e}");
        assert!(e["notes"].to_string().contains("by member id only"), "{e}");
    }
}

#[test]
fn the_coverage_counts_name_each_tag_file_they_came_from() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2026-05-29", &[("Croke", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    let read = &a["coverage"]["read"];
    assert_eq!(read.as_array().unwrap().len(), 1, "{a}");
    assert_eq!(read[0]["session"], "il/104th");
    assert_eq!(read[0]["tag"], "housing");
    assert_eq!(read[0]["file"], d("country:us/state:il/sessions/104th/tags/housing.tag.json"));
    assert_eq!((read[0]["bills"].as_u64(), read[0]["scored"].as_u64(), read[0]["on_issue"].as_u64()), (Some(1), Some(1), Some(1)));
    assert_eq!(a["coverage"]["bills_tagged"], 1);
}

fn chrono_today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

/// An executive roster entry; `name` is "Given Family".
fn official(office: &str, level: &str, place: &str, name: &str, start: &str, end: &str) -> Value {
    let (given, family) = name.split_once(' ').unwrap();
    serde_json::json!({"office": office, "label": office, "level": level, "place": place, "name": name, "given": given, "family": family,
        "party": "", "start": start, "end": end, "source_url": "https://example.org/roster", "source_note": "test"})
}

fn tagged(ws: &Path, path: &str, ids: &[&str]) {
    let bills: serde_json::Map<String, Value> = ids.iter().map(|i| (i.to_string(), serde_json::json!({"score": {"final_score": 0.9}}))).collect();
    write(&ws.join(d(path)), &serde_json::json!({"tag_config": {"threshold": 0.5}, "bills": bills, "scored_bills": ids}).to_string());
}

#[test]
fn executives_show_only_what_the_records_show_for_their_office() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("govbot_data");
    let repos = data.join("repos");
    let ws = dir.path().join("ws");
    write(&ws.join("govbot.yml"), "tags:\n  housing:\n    description: rent\n");
    write(&data.join("roster/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "people": []}).to_string());
    write(&data.join("roster/us.json"), &serde_json::json!({"schema": 1, "state": "us", "generated_at": "x", "people": []}).to_string());
    // Terms end far ahead (the audit reads today's date), except the Treasurer's, which has ended.
    write(&data.join("roster/executive/us.json"), &serde_json::json!({"schema": 1, "state": "us", "generated_at": "x", "officials": [
        official("president", "federal", "us", "Pat President", "2025-01-20", "2099-01-20"),
        official("vice_president", "federal", "us", "Vic Veep", "2025-01-20", "2099-01-20"),
        // Handover day: the outgoing President's term ends the day the new one's starts.
        official("president", "federal", "us", "Old President", "2017-01-20", &chrono_today())]}).to_string());
    write(&data.join("roster/executive/il.json"), &serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "officials": [
        official("governor", "state", "il", "Gus Governor", "2019-01-14", "2099-01-04"),
        official("comptroller", "state", "il", "Cara Comptroller", "", "2099-01-10"),
        // The next term, published ahead of the handover.
        official("comptroller", "state", "il", "Nell Next", "2099-01-11", "2103-01-12"),
        official("treasurer", "state", "il", "Old Treasurer", "", "2026-01-01"),
        official("mayor", "city", "chi", "Max Mayor", "2023-05-15", "2099-05-16")]}).to_string());

    // Illinois: HB1 signed, HB2 vetoed, HB3 only sent to the Governor (no executive action yet).
    for (id, action, class) in [("HB1", "Governor Approved", "executive-signature"), ("HB2", "Governor Vetoed", "executive-veto"), ("HB3", "Sent to the Governor", "executive-receipt")] {
        let m = serde_json::json!({"legislative_session": "104th", "identifier": id, "title": format!("{id} TITLE"), "classification": ["bill"], "sponsorships": [],
            "actions": [{"description": "Filed", "date": "2025-02-01", "classification": ["filing"]}, {"description": action, "date": "2025-08-01", "classification": [class]}]});
        write(&repos.join(d(&format!("il-104th/country:us/state:il/sessions/104th/bills/{id}/metadata.json"))), &m.to_string());
    }
    tagged(&ws, "country:us/state:il/sessions/104th/tags/housing.tag.json", &["HB1", "HB2", "HB3"]);

    // Congress: HR1 signed, and passed the Senate on a 50 to 50 tie; S2 tied but failed (no one to credit).
    let senate = |id: &str, result: &str| {
        let rows: Vec<Value> = (0..100).map(|i| serde_json::json!({"option": if i < 50 {"yes"} else {"no"}, "voter_name": format!("S{i}"), "note": ""})).collect();
        serde_json::json!({"id": "v", "chamber": "upper", "vote_event": {"motion_text": "On Passage of the Bill", "start_date": "2025-07-01T12:00:00+00:00", "result": result,
            "organization": "~{\"classification\": \"upper\"}", "bill_identifier": id, "counts": [], "votes": rows}}).to_string() + "\n"
    };
    for (id, result, signed) in [("HR1", "pass", true), ("S2", "fail", false)] {
        let mut actions = vec![serde_json::json!({"description": "Introduced", "date": "2025-05-01", "classification": []})];
        if signed {
            actions.push(serde_json::json!({"description": "Signed by President.", "date": "2025-07-04", "classification": ["executive-signature"]}));
        }
        let m = serde_json::json!({"legislative_session": "119", "identifier": id, "title": format!("{id} TITLE"), "classification": ["bill"], "sponsorships": [], "actions": actions});
        let b = repos.join(d(&format!("usa-legislation/country:us/state:usa/sessions/119/bills/{id}")));
        write(&b.join("metadata.json"), &m.to_string());
        write(&b.join("vote_event_logs.jsonl"), &senate(id, result));
    }
    tagged(&ws, "country:us/state:usa/sessions/119/tags/housing.tag.json", &["HR1", "S2"]);

    // Chicago: the Mayor introduced O1 (written "Mayor, Max"); O2 is someone else's.
    for (id, who) in [("O1", "Mayor, Max"), ("O2", "Maxwell, Mayor")] {
        let m = serde_json::json!({"legislative_session": "2023-2027", "identifier": id, "title": format!("{id} housing"), "classification": ["ordinance"],
            "from_organization": "~{\"classification\": \"legislature\"}", "extras": {"routine": false},
            "sponsorships": [{"name": who, "person_id": "ocd-person/elsewhere", "primary": true, "entity_type": "person", "classification": "primary"}],
            "actions": [{"description": "Introduced", "date": "2025-02-01", "classification": ["introduction"]}]});
        write(&repos.join(d(&format!("chi-legislation/country:us/state:il/place:chicago/sessions/2023-2027/bills/{id}/metadata.json"))), &m.to_string());
    }
    tagged(&ws, "country:us/state:il/place:chicago/sessions/2023-2027/tags/housing.tag.json", &["O1", "O2"]);

    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--ward", "42", "--tags", "housing"]);
    let ex = &a["executives"];
    let by = |office: &str| ex["officials"].as_array().unwrap().iter().find(|o| o["official"]["office"] == office).cloned().unwrap_or(Value::Null);
    let kinds = |v: &Value| v["did"].as_array().unwrap().iter().map(|i| format!("{} {}", i["kind"].as_str().unwrap(), i["bill"]["identifier"].as_str().unwrap())).collect::<Vec<_>>();

    let gov = by("governor");
    let mut g = kinds(&gov);
    g.sort();
    assert_eq!(g, ["signed HB1", "vetoed HB2"], "{gov}");
    assert_eq!(gov["did"][0]["action"].as_str().unwrap().starts_with("Governor"), true);
    assert!(gov["did"][0]["citation"]["path"].as_str().unwrap().contains("metadata.json"), "{gov}");
    assert_eq!(gov["by_tag"]["housing"]["signed"], 1);

    assert_eq!(kinds(&by("president")), ["signed HR1"], "{ex}");
    assert_eq!(by("president")["official"]["name"], "Pat President", "one President on a handover day: {ex}");
    assert_eq!(ex["officials"].as_array().unwrap().iter().filter(|o| o["official"]["office"] == "president").count(), 1);
    let vp = by("vice_president");
    assert_eq!(kinds(&vp), ["tie_break HR1"], "a tied vote that failed credits no one: {vp}");
    assert_eq!(vp["did"][0]["counts"]["yes"], 50);

    let mayor = by("mayor");
    assert_eq!(kinds(&mayor), ["introduced O1"], "{mayor}");
    assert_eq!(mayor["did"][0]["match"]["as_written"], "Mayor, Max");

    let comp = by("comptroller");
    assert_eq!(comp["covered"], false, "{comp}");
    assert_eq!(comp["did"].as_array().unwrap().len(), 0);
    assert_eq!(comp["official"]["name"], "Cara Comptroller", "a term that hasn't started isn't shown: {ex}");
    assert!(!ex["notes"].to_string().contains("Nell Next"), "nor noted as stale: {ex}");
    assert!(by("treasurer").is_null(), "an ended term is not shown as in office: {ex}");
    assert!(ex["notes"].to_string().contains("Old Treasurer"), "{ex}");
}

#[test]
fn executives_say_when_their_roster_is_missing_and_stay_out_of_a_chamber_audit() {
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2026-05-29", &[("Croke", "yes")]);
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    assert_eq!(a["executives"]["officials"].as_array().unwrap().len(), 0);
    let notes = a["executives"]["notes"].to_string();
    assert!(notes.contains("President and Vice President") && notes.contains("IL executive offices"), "{notes}");
    let c = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    assert_eq!(c["executives"]["notes"].as_array().unwrap().len(), 0, "{c}");
}

#[test]
fn a_roll_call_logged_twice_counts_once_on_the_scorecard() {
    // IL's 2026-12-05 re-scrape renamed committee motions, and the writer logged each
    // correction under a second id: Rep. Delgado's attendance read 2,391 roll calls, not 1,879.
    // Congress: the Senate's vote 182 moved from 09:40 to 21:40 under a new id.
    let dir = tempfile::tempdir().unwrap();
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2026-05-29", &[("Croke", "yes")]);
    let b1 = dir.path().join("govbot_data/repos").join(d("il-104th/country:us/state:il/sessions/104th/bills/HB1"));
    let line = |id: &str, motion: &str, date: &str, identifier: &str, dedupe_key: Option<&str>, option: &str| {
        let mut vote = serde_json::json!({"identifier": identifier, "motion_text": motion, "start_date": date, "result": "pass",
            "organization": "~{\"classification\": \"lower\"}", "bill_identifier": "HB1",
            "counts": [{"option": "yes", "value": 1}], "votes": [{"option": option, "voter_name": "Croke", "note": ""}]});
        if let Some(k) = dedupe_key {
            vote["dedupe_key"] = k.into();
        }
        serde_json::json!({"id": id, "chamber": "lower", "first_seen": "2026-12-05T18:35:20Z", "vote_event": vote}).to_string() + "\n"
    };
    let pdf = "https://ilga.gov/Documents/legislation/votehistory/104/house/committeevotes/10400HB0001_42108.pdf";
    write(&b1.join("vote_event_logs.jsonl"), &[
        line("20260312T000000Z.vote_event.pass.lower", "Executive", "2026-03-12", "", Some(pdf), "not voting"),
        line("20260312T000000Z.vote_event.pass.lower~77326a2d", "Do Pass", "2026-03-12", "", Some(pdf), "not voting"),
        line("20260622T094000Z.vote_event.pass.lower", "On Passage", "2026-06-22T09:40:00+00:00", "us-2026-lower-182", None, "yes"),
        line("20260622T214000Z.vote_event.pass.lower", "On Passage", "2026-06-22T21:40:00+00:00", "us-2026-lower-182", None, "yes"),
    ].concat());

    let a = run_audit(dir.path(), &["--state", "il", "--chamber", "lower", "--tags", "housing"]);
    let croke = &a["politicians"][0];
    assert_eq!(croke["attendance"]["roll_calls"], 2, "one committee roll call and one floor vote: {croke}");
    assert_eq!(croke["attendance"]["not_voting"], 1, "{croke}");
    assert_eq!(croke["missed"]["roll_calls"], 2, "{croke}");
    let votes = croke["votes"].as_array().unwrap();
    assert_eq!(votes.len(), 2, "each roll call once, the not-voting one too: {croke}");
    assert_eq!(votes.iter().filter(|v| v["vote"] == "yes").count(), 1, "the floor vote once: {croke}");
    let missed = croke["attendance"]["missed_votes"].as_array().unwrap();
    assert_eq!(missed.len(), 1, "the committee vote once, as corrected: {croke}");
}

#[test]
fn a_session_in_a_jurisdictions_second_repo_has_its_bills_counted() {
    let dir = tempfile::tempdir().unwrap();
    // il-legislation holds the 103rd and il-104th the 104th: two repos, one session each.
    // il_workspace gives the 104th its HB1, scored.
    il_workspace(dir.path(), vec![person("ocd-person/h", "Margaret Croke", "Croke", "lower", "12")], "lower", "2026-05-29", &[("Croke", "yes")]);
    let repos = dir.path().join("govbot_data").join("repos");
    bill(&repos, "HB2", &[("Margaret Croke", true)]);
    for id in ["HB7", "HB8"] {
        let m = serde_json::json!({"legislative_session": "103rd", "identifier": id, "title": "T", "classification": ["bill"], "sponsorships": [], "actions": []});
        write(&repos.join(d(&format!("il-legislation/country:us/state:il/sessions/103rd/bills/{id}/metadata.json"))), &m.to_string());
    }
    write(&dir.path().join("ws").join(d("country:us/state:il/sessions/103rd/tags/housing.tag.json")),
        r#"{"tag_config":{"threshold":0.5},"bills":{"HB7":{"score":{"final_score":0.9}}},"scored_bills":["HB7"]}"#);
    // The old repo also still holds a copy of the 104th, with a folder the live repo dropped.
    // It is shadowed by il-104th, so neither counted nor read. A stray file is not a bill.
    for id in ["HB1", "HCA14"] {
        let m = serde_json::json!({"legislative_session": "104th", "identifier": id, "title": "OLD", "classification": ["bill"], "sponsorships": [], "actions": []});
        write(&repos.join(d(&format!("il-legislation/country:us/state:il/sessions/104th/bills/{id}/metadata.json"))), &m.to_string());
    }
    write(&repos.join(d("il-104th/country:us/state:il/sessions/104th/bills/.DS_Store")), "x");
    let a = run_audit(dir.path(), &["--state", "il", "--lower", "12", "--tags", "housing"]);
    let coverage = &a["coverage"];
    let read: Vec<(&str, u64, u64)> = coverage["read"].as_array().unwrap().iter()
        .map(|r| (r["session"].as_str().unwrap(), r["scored"].as_u64().unwrap(), r["bills"].as_u64().unwrap()))
        .collect();
    assert_eq!(read, [("il/103rd", 1, 2), ("il/104th", 1, 2)], "{coverage}");
    assert_eq!(coverage["bills_scanned"], 4);
    assert_eq!(coverage["tagged_fraction"], 0.5);
}
