//! Finding each bill's text and picking its version, on a small data folder laid out like the
//! real repos, including a session held by both `il-legislation` and the session pair
//! `il-104th`, which is read once, from the pair.

use std::path::Path;

use govbot::index::bills::corpus::{for_each_bill_text, BillText};
use govbot::query::ocd::Jurisdiction;
use govbot::query::scan::{cloned_roots, ControlFlow};

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn extracted(note: &str, body: &str) -> String {
    format!("Title: \nSource: versions - {note}\nMedia Type: text/html\n====\n\n{body}\n")
}

fn metadata(id: &str, title: &str, subjects: &str) -> String {
    format!(
        r#"{{"identifier": "{id}", "title": "{title}", "legislative_session": "104th", "subject": [{subjects}],
            "jurisdiction": {{"id": "ocd-jurisdiction/country:us/state:il/government", "name": "Illinois"}}}}"#
    )
}

fn bills_dir(repos: &Path, repo: &str) -> std::path::PathBuf {
    // `country:us/state:il` as this computer's disk spells it (`country_us/state_il` on Windows).
    repos.join(repo).join(govbot::layout::state_dir("il")).join("sessions/104th/bills")
}

/// HB3262: Introduced, an amendment and Engrossed (Engrossed should win). HB9999: only an
/// amendment (no authoritative version). HB0001: no `files/` at all. HB0007: its Enrolled
/// text is ilga.gov's "too large to show" notice, so Introduced stands in.
fn build(repos: &Path, repo: &str) {
    let base = bills_dir(repos, repo);
    write(&base.join("HB3262/metadata.json"), &metadata("HB3262", "Test Bill", r#""Planningandzoninglaw", "Airpollution""#));
    write(&base.join("HB3262/files/bill_content_Introduced_extracted.txt"), &extracted("Introduced", "introduced body"));
    write(
        &base.join("HB3262/files/bill_content_House_Amendment_001_extracted.txt"),
        &extracted("House Amendment 001", "amendment body"),
    );
    write(&base.join("HB3262/files/bill_content_Engrossed_extracted.txt"), &extracted("Engrossed", "engrossed body"));

    write(&base.join("HB9999/metadata.json"), &metadata("HB9999", "Amendment Only", ""));
    write(
        &base.join("HB9999/files/bill_content_Amendment_001_extracted.txt"),
        &extracted("Amendment 001", "amendment only"),
    );

    write(&base.join("HB0001/metadata.json"), &metadata("HB0001", "No Text Yet", r#""Budgetact""#));

    write(&base.join("HB0007/metadata.json"), &metadata("HB0007", "A Long Budget", ""));
    write(&base.join("HB0007/files/bill_content_Introduced_extracted.txt"), &extracted("Introduced", "introduced body"));
    write(
        &base.join("HB0007/files/bill_content_Enrolled_extracted.txt"),
        &extracted(
            "Enrolled",
            "Full Text of HB0007 Illinois General Assembly ILGA.GOV HB0007 - 104th General Assembly The full text of the file you requested is too large for display in this window. You may either view the PDF version linked above or click here to view the file in another window.",
        ),
    );
}

fn read_all(repos: &Path) -> Vec<(String, BillText)> {
    let il = Jurisdiction::new("il");
    let shadowed = govbot::git::shadowed_session_dirs(repos);
    let mut out = Vec::new();
    for (repo, root) in cloned_roots(repos, &il) {
        for_each_bill_text(repos, &il, &repo, &root, &shadowed, |bill| {
            out.push((repo.clone(), bill));
            Ok(ControlFlow::Continue)
        })
        .unwrap();
    }
    out
}

#[test]
fn picks_the_most_authoritative_version() {
    let tmp = tempfile::tempdir().unwrap();
    build(tmp.path(), "il-legislation");
    let bills = read_all(tmp.path());

    let ids: Vec<&str> = bills.iter().map(|(_, b)| b.record.identifier.as_str()).collect();
    assert_eq!(ids, ["HB0001", "HB0007", "HB3262", "HB9999"]);
    let get = |id: &str| &bills.iter().find(|(_, b)| b.record.identifier == id).unwrap().1;

    let hb3262 = get("HB3262");
    assert_eq!(hb3262.versions.len(), 3);
    assert_eq!(hb3262.authoritative().unwrap().note, "Engrossed");
    assert_eq!(hb3262.amendments().count(), 1);
    assert_eq!(hb3262.record.subjects(), ["Planningandzoninglaw", "Airpollution"]);
    assert_eq!(hb3262.session(), "104th");
    assert_eq!(hb3262.record.jurisdiction.locale, "il");

    // Only an amendment: never promoted to the bill's text.
    assert!(get("HB9999").authoritative().is_none());
    assert_eq!(get("HB9999").amendments().count(), 1);

    let hb0001 = get("HB0001");
    assert!(hb0001.versions.is_empty() && hb0001.authoritative().is_none());
    assert_eq!(hb0001.record.subjects(), ["Budgetact"]);

    // The placeholder is not a version: the bill's text is its Introduced one.
    let hb0007 = get("HB0007");
    assert_eq!(hb0007.versions.len(), 1);
    assert_eq!(hb0007.authoritative().unwrap().note, "Introduced");
}

#[test]
fn a_session_in_two_repos_is_read_once_from_the_pair() {
    let tmp = tempfile::tempdir().unwrap();
    build(tmp.path(), "il-legislation");
    build(tmp.path(), "il-104th");
    let bills = read_all(tmp.path());

    assert_eq!(bills.len(), 4, "each bill once, not twice");
    assert!(bills.iter().all(|(repo, _)| repo == "il-104th"), "read from the session pair");
}

#[test]
fn nothing_cloned_reads_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    build(tmp.path(), "il-legislation");
    let wy = Jurisdiction::new("wy");
    assert!(cloned_roots(tmp.path(), &wy).is_empty());
}

/// A symbolic link named like a text file is never read: a data repo could otherwise point one
/// at a private file on the computer and have it indexed and shown as bill text.
#[cfg(unix)]
#[test]
fn a_symbolic_link_is_not_a_version() {
    let tmp = tempfile::tempdir().unwrap();
    build(tmp.path(), "il-legislation");
    let secret = tmp.path().join("secret.txt");
    std::fs::write(&secret, "PRIVATE KEY").unwrap();
    let files = bills_dir(tmp.path(), "il-legislation").join("HB0001/files");
    std::fs::create_dir_all(&files).unwrap();
    std::os::unix::fs::symlink(&secret, files.join("bill_content_Introduced_extracted.txt")).unwrap();

    let bills = read_all(tmp.path());
    let hb0001 = &bills.iter().find(|(_, b)| b.record.identifier == "HB0001").unwrap().1;
    assert!(hb0001.versions.is_empty(), "{:?}", hb0001.versions);
}
