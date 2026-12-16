//! `govbot audit`: what a place's politicians did on the issues a person cares about.
//!
//! One pass over each jurisdiction's bills. Every bill is used to learn names (so a
//! surname can be told unique from ambiguous); bills carrying one of the asked tags are
//! kept, and each politician is then matched by the same rules `query` uses, never by
//! guess. Output matches `schemas/govbot.audit.schema.json`; every item carries the
//! citation of the bill or roll-call file it came from.

use super::names::{self, Confidence, NameIndex, NameMatch};
use super::ocd::Jurisdiction;
use super::scan::{self, Citation, VoteEventRecord};
use super::{defined_topics, normalize_chamber, vote_scope, TagScores};
use crate::reps::{self, Location, Politician};
use crate::roster;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub struct AuditRequest {
    /// `<govbot_data>`, which holds `repos/` and `roster/`.
    pub data_dir: PathBuf,
    pub tags_dir: PathBuf,
    pub state: String,
    pub location: Location,
    /// Audit every seated member of one chamber (`lower`, `upper`, `us_house`, `us_senate`)
    /// instead of the people at `location`.
    pub chamber: Option<String>,
    pub tags: Vec<String>,
    /// `90d` or `YYYY-MM-DD`.
    pub since: Option<String>,
}

/// Turn `90d` or `2026-01-01` into a `YYYY-MM-DD` cutoff.
pub fn parse_since(text: &str, today: chrono::NaiveDate) -> Result<String> {
    let text = text.trim();
    if let Some(days) = text.strip_suffix('d') {
        let n: i64 = days.parse().map_err(|_| anyhow::anyhow!("--since: use a number of days like 90d, or a date like 2026-01-01"))?;
        return Ok((today - chrono::Duration::days(n)).format("%Y-%m-%d").to_string());
    }
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map(|d| d.format("%Y-%m-%d").to_string())
        .map_err(|_| anyhow::anyhow!("--since: use a number of days like 90d, or a date like 2026-01-01"))
}

struct KeptBill {
    jurisdiction: String,
    session: String,
    identifier: String,
    title: String,
    tags: Vec<(String, f64)>,
    latest: Option<(String, String)>,
    introduced: Option<String>,
    signed: Option<(String, String)>,
    sponsorships: Vec<scan::Sponsorship>,
    by_id: Vec<(String, scan::Sponsorship)>,
    events: Vec<(VoteEventRecord, Option<String>)>,
    /// Chicago's own flag for housekeeping items (permits, appointments): a roll call on one
    /// counts toward attendance, not toward involvement.
    routine: bool,
    /// (person id, primary, name as written) for data that names its sponsors by id (Chicago).
    person_sponsors: Vec<(String, bool, String)>,
    /// The executive's own actions on it (date, as written, signed/vetoed/line_item_veto),
    /// by the action's classification: what a President or Governor did with it.
    exec_actions: Vec<(String, String, &'static str)>,
    citation: Citation,
}

/// Progress on stderr for a long loop, for people and for the Desktop app (which shows it as
/// the step's counts): "Reading bills on your issues: 120/1703 (7%)", at most about once a
/// second and once at the end. On a terminal one line is rewritten in place.
struct Progress {
    what: &'static str,
    unit: &'static str,
    done: usize,
    total: usize,
    last: Option<std::time::Instant>,
    tty: bool,
}

impl Progress {
    fn new(what: &'static str, unit: &'static str, total: usize) -> Self {
        use std::io::IsTerminal;
        Progress { what, unit, done: 0, total, last: None, tty: std::io::stderr().is_terminal() }
    }
    /// Moves the count forward to `done` (never back), saying so like a tick.
    fn advance_to(&mut self, done: usize) {
        if done > self.done {
            self.done = done - 1;
            self.tick();
        }
    }
    fn tick(&mut self) {
        self.done += 1;
        let end = self.done >= self.total;
        if !end && self.last.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(1000)) {
            return;
        }
        self.last = Some(std::time::Instant::now());
        let total = self.total.max(self.done);
        let pct = (self.done * 100).checked_div(total).unwrap_or(100);
        let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
        if self.tty {
            eprint!("\r{}: {}/{}{} ({}%){}", self.what, self.done, total, unit, pct, if end { "\n" } else { "" });
        } else {
            eprintln!("{}: {}/{}{} ({}%)", self.what, self.done, total, unit, pct);
        }
    }
}

fn cit(c: &Citation) -> Value {
    json!({"repo": c.repo, "commit": c.commit, "path": c.path, "source_url": c.source_url})
}

fn bill_ref(b: &KeptBill) -> Value {
    json!({
        "jurisdiction": b.jurisdiction, "session": b.session, "identifier": b.identifier, "title": b.title,
        "deep_link": format!("govbot://bill/{}/{}/{}", b.jurisdiction, b.session, b.identifier.split_whitespace().collect::<String>()),
        "tags": b.tags.iter().map(|(t, s)| json!({"tag": t, "score": s})).collect::<Vec<_>>(),
        "latest_action": b.latest.as_ref().map(|l| l.1.clone()),
        "latest_action_date": b.latest.as_ref().map(|l| l.0.clone()),
    })
}

fn vote_kind(option: &str) -> &'static str {
    match option.trim().to_lowercase().as_str() {
        "yes" | "yea" | "aye" => "yes",
        "no" | "nay" => "no",
        "not voting" | "not_voting" | "absent" | "nv" | "did not vote" => "not_voting",
        _ => "other",
    }
}

/// Text from a bill or roll call is data: put it in quotes, on one line, with no quote of its own,
/// so it cannot read as a second claim inside a line of ours.
fn q(text: &str) -> String {
    let one: String = text.chars().map(|c| if c.is_control() || c == '"' { if c == '"' { '\'' } else { ' ' } } else { c }).collect();
    format!("\"{}\"", one.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn label(kind: &str, option: &str) -> String {
    match kind {
        "yes" => "Voted yes".into(),
        "no" => "Voted no".into(),
        "not_voting" => "Didn't vote".into(),
        _ if option.trim().eq_ignore_ascii_case("excused") => "Excused".into(),
        _ => format!("Voted {}", option.trim().to_lowercase()),
    }
}

fn method_name(m: &NameMatch) -> String {
    serde_json::to_value(m.method).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

fn conf_name(c: Confidence) -> &'static str {
    match c {
        Confidence::Exact => "exact",
        Confidence::High => "high",
        _ => "medium",
    }
}

fn earliest(metadata: &Value) -> Option<String> {
    metadata.get("actions")?.as_array()?.iter().filter_map(|a| a.get("date")?.as_str()).min().map(|d| d[..d.len().min(10)].to_string())
}

fn exec_actions(metadata: &Value) -> Vec<(String, String, &'static str)> {
    let mut out = Vec::new();
    for a in metadata.get("actions").and_then(Value::as_array).into_iter().flatten() {
        let kinds = a.get("classification").and_then(Value::as_array);
        let kind = kinds.into_iter().flatten().find_map(|c| match c.as_str() {
            Some("executive-signature") => Some("signed"),
            Some("executive-veto") => Some("vetoed"),
            Some("executive-veto-line-item") => Some("line_item_veto"),
            _ => None,
        });
        if let (Some(kind), Some(date), Some(text)) = (kind, a.get("date").and_then(Value::as_str), a.get("description").and_then(Value::as_str)) {
            out.push((date.chars().take(10).collect(), clean_action(text), kind));
        }
    }
    out
}

fn signed(metadata: &Value) -> Option<(String, String)> {
    metadata.get("actions")?.as_array()?.iter().filter(|a| {
        a.get("classification").and_then(Value::as_array).is_some_and(|c| c.iter().any(|x| matches!(x.as_str(), Some("executive-signature") | Some("became-law"))))
    }).filter_map(|a| Some((a.get("date")?.as_str()?.chars().take(10).collect::<String>(), a.get("description")?.as_str()?.to_string()))).max()
}

pub fn run(req: &AuditRequest, today: chrono::NaiveDate) -> Result<Value> {
    let repos_dir = req.data_dir.join("repos");
    let reps = match &req.chamber {
        Some(c) => reps::chamber(&req.data_dir, &req.state, c)?,
        None => reps::lookup(&req.data_dir, &req.state, req.location.clone())?,
    };
    let mut notes: Vec<String> = reps.notes.clone();
    for m in &reps.missing {
        notes.push(m.reason.clone());
    }
    // A ward alone (no state or U.S. districts asked for) is a council-only audit: the state
    // and federal gaps are not news then, but anything about the council or the ward is.
    let loc = &req.location;
    let ward_only = loc.ward.is_some() && loc.lower.is_none() && loc.upper.is_none() && loc.congressional.is_none();
    if ward_only {
        notes = reps.notes.iter().filter(|n| n.contains("Chicago")).cloned().collect();
        notes.extend(reps.missing.iter().filter(|m| m.office == "alderperson").map(|m| m.reason.clone()));
    }
    let since = match &req.since {
        Some(s) => Some(parse_since(s, today)?),
        None => None,
    };

    // Free-text tags are fine; one with no definition is skipped and said so.
    let defined = defined_topics(&req.tags_dir)?;
    let mut tags: Vec<String> = Vec::new();
    for t in &req.tags {
        let t = t.trim().to_string();
        if t.is_empty() || tags.contains(&t) {
            continue;
        }
        match &defined {
            Some(d) if !d.contains(&t) => notes.push(format!("No definition for the issue \"{t}\" in govbot.yml yet, so it was not scored or counted.")),
            _ => tags.push(t),
        }
    }

    // Other spellings from the roster help a name find its rows.
    let mut aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // Seated state members sharing a surname within a chamber: a bare surname in a floor vote
    // is only a safe read of one person when the count is 1.
    let mut families: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut family_of: BTreeMap<String, String> = BTreeMap::new();
    let mut congress_spellings: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for code in [req.state.as_str(), "us"] {
        if let Ok(r) = roster::load_roster(&req.data_dir, code) {
            for p in r.people {
                let fam = fold(&p.family);
                if code != "us" {
                    count_family(&mut families, &p.chamber, &fam);
                    family_of.insert(p.ocd_person.clone(), fam);
                } else if let Some(st) = &p.state {
                    // Congress's floor votes also write a bare surname when it is the only one in the chamber.
                    let office = if p.chamber == "upper" { "us_senate" } else { "us_house" };
                    count_family(&mut families, office, &fam);
                    family_of.insert(p.ocd_person.clone(), fam);
                    // Congress's roll calls write `Davis (IL)` (House) or `Durbin (D-IL)` (Senate).
                    congress_spellings.insert(p.ocd_person.clone(), vec![format!("{} ({})", p.family, st.to_uppercase()), format!("{} ({}-{})", p.family, p.party.chars().next().unwrap_or('?'), st.to_uppercase())]);
                }
                aliases.insert(p.ocd_person, p.other_names);
            }
        }
    }

    let mut kept: Vec<KeptBill> = Vec::new();
    // A bill can be named twice in a tag file (`SJRES 196` and `SJRES196`); count it once.
    let mut seen_bills: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut indexes: BTreeMap<String, NameIndex> = BTreeMap::new();
    let mut sessions_seen: Vec<String> = Vec::new();
    let mut unscored: Vec<Value> = Vec::new();
    let mut checked: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // Per issue: bills scored for it, and bills there were, over every session read.
    let mut per_tag: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let (mut scanned, mut tagged_n) = (0usize, 0usize);
    // (jurisdiction, session, tag, tag file relative to tags_dir, bills scored, bills in the session)
    let mut read: Vec<(String, String, String, String, usize, usize)> = Vec::new();
    let (officials, exec_notes) = if req.chamber.is_some() { (Vec::new(), Vec::new()) } else { executives_at(req, ward_only, today) };
    let need_federal = reps.politicians.iter().any(|p| p.office.starts_with("us_")) || officials.iter().any(|o| o.level == "federal");
    let national = req.chamber.as_deref().is_some_and(|c| c.starts_with("us_"));
    let mut jurisdictions = if ward_only || national { Vec::new() } else { vec![Jurisdiction::new(&req.state)] };
    if need_federal {
        jurisdictions.push(Jurisdiction::new("usa"));
    }
    // An alderperson's votes are in the council's own data (`chi`), read by voter id.
    if reps.politicians.iter().any(|p| p.office == "alderperson") || officials.iter().any(|o| o.level == "city") {
        jurisdictions.push(Jurisdiction::new(crate::layout::CHICAGO));
    }
    for jurisdiction in &jurisdictions {
        let sessions = scan::sessions(&repos_dir, jurisdiction);
        if sessions.is_empty() {
            notes.push(format!("No {} bills are downloaded yet, so nothing from there is counted.", place(jurisdiction)));
            continue;
        }
        let mut index = NameIndex::new();
        let state_people = if jurisdiction.is_federal() || jurisdiction.locale == crate::layout::CHICAGO { None } else { roster::load_roster(&req.data_dir, &req.state).ok() };
        for session in &sessions {
            // The seated members' names (and the spellings records use for them), per chamber,
            // are what lets a floor vote that prints only `Croke` be read as Margaret Croke:
            // linked only while exactly one member of that chamber has the surname.
            for p in state_people.iter().flat_map(|r| r.people.iter()) {
                if let Some(scope) = vote_scope(jurisdiction, &p.chamber, session) {
                    index.insert_in_scope(&p.name, &scope);
                }
            }
            let mut scores: Vec<(String, TagScores)> = Vec::new();
            for t in &tags {
                // A tag file that cannot be read right now (for example one being rewritten by a
                // tagging run) is treated as not scored yet, with a note, instead of failing the audit.
                let (loaded, unreadable) = match TagScores::load_topic(&req.tags_dir, jurisdiction, session, t) {
                    Ok(v) => (v, false),
                    Err(error) => {
                        // One note, with the reason (it says what to fix); not also "not scored yet".
                        notes.push(format!("The scores for \"{t}\" in {} {session} could not be read, so nothing there is counted for it. {error}", place(jurisdiction)));
                        (None, true)
                    }
                };
                match loaded {
                    Some(s) => scores.push((t.clone(), s)),
                    None => {
                        unscored.push(json!({"tag": t, "session": format!("{}/{}", jurisdiction.locale, session)}));
                        if unreadable {
                            continue;
                        }
                        notes.push(format!("\"{t}\" has not been scored for {} {session} yet, so nothing there is counted for it.", place(jurisdiction)));
                    }
                }
            }
            if scores.is_empty() {
                continue;
            }
            sessions_seen.push(format!("{}/{}", jurisdiction.locale, session));
            checked.insert(jurisdiction.locale.clone());
            // Only bills a tag file names can matter, so only those are opened.
            let mut ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            
            for (_, s) in &scores {
                ids.extend(s.by_bill.keys().cloned());
            }
            let total_bills = std::fs::read_dir(
                scan::jurisdiction_root(&repos_dir, jurisdiction).map(|r| r.join(session).join("bills")).unwrap_or_default(),
            )
            .map(|d| d.count())
            .unwrap_or(0);
            scanned += total_bills;
            for (t, s) in &scores {
                let mut mine: std::collections::HashSet<&String> = s.by_bill.keys().collect();
                if let Some(set) = &s.scored {
                    mine.extend(set.iter());
                }
                let e = per_tag.entry(t.clone()).or_default();
                e.0 += mine.len().min(total_bills);
                e.1 += total_bills;
                // What the coverage line counts, file by file, for its (sources).
                let file = TagScores::session_dir(&req.tags_dir, jurisdiction, session).join(format!("{t}.tag.json"));
                let file = file.strip_prefix(&req.tags_dir).unwrap_or(&file).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
                read.push((jurisdiction.locale.clone(), session.clone(), t.clone(), file, mine.len().min(total_bills), total_bills));
            }
            let mut progress = Progress::new("Reading bills on your issues", "", ids.len());
            for id in ids {
                progress.tick();
                let folder: String = id.chars().filter(|c| !c.is_whitespace()).collect();
                for bill in scan::find_bill_folder(&repos_dir, jurisdiction, Some(session), &folder) {
                    if !seen_bills.insert(format!("{}|{}", bill.citation.repo, bill.citation.path)) {
                        continue;
                    }
                    let mut mine: Vec<(String, f64)> = Vec::new();
                    for (t, s) in &scores {
                        if s.applies_to(&bill) == Some(true) {
                            let score = s.score_for(&bill).and_then(|v| v.get("final_score")).and_then(Value::as_f64).unwrap_or(0.0);
                            mine.push((t.clone(), score));
                        }
                    }
                    if mine.is_empty() {
                        continue;
                    }
                    for sp in bill.sponsorships() {
                        if sp.is_person() {
                            index.insert(&sp.name);
                        }
                    }
                    for (bid, sp) in bill.sponsorships_by_id() {
                        index.insert_identifier(&bid, &sp.name);
                    }
                    let events = scan::vote_events(&bill, &repos_dir);
                    for e in &events {
                        let scope = vote_scope(jurisdiction, &e.chamber, session);
                        for v in &e.votes {
                            index.insert_vote(&v.voter_name, scope.as_deref(), &v.note);
                        }
                    }
                    tagged_n += 1;
                    kept.push(KeptBill {
                        jurisdiction: jurisdiction.locale.clone(),
                        session: session.clone(),
                        identifier: bill.identifier.clone(),
                        title: bill.title().to_string(),
                        tags: mine,
                        latest: bill.latest_action().map(|(d, a)| (d, clean_action(&a))),
                        introduced: earliest(&bill.metadata),
                        signed: signed(&bill.metadata).map(|(d, a)| (d, clean_action(&a))),
                        sponsorships: bill.sponsorships(),
                        by_id: bill.sponsorships_by_id(),
                        events: events.into_iter().map(|e| { let sc = vote_scope(jurisdiction, &e.chamber, session); (e, sc) }).collect(),
                        routine: bill.metadata.pointer("/extras/routine").and_then(Value::as_bool).unwrap_or(false),
                        person_sponsors: bill.metadata.get("sponsorships").and_then(Value::as_array).into_iter().flatten().filter_map(|s| {
                            Some((s.get("person_id")?.as_str()?.to_string(), s.get("primary").and_then(Value::as_bool).unwrap_or(false), s.get("name").and_then(Value::as_str).unwrap_or_default().to_string()))
                        }).collect(),
                        exec_actions: exec_actions(&bill.metadata),
                        citation: bill.citation.clone(),
                    });
                }
            }
        }
        indexes.insert(jurisdiction.locale.clone(), index);
    }

    let in_range = |d: &str| since.as_ref().map_or(true, |s| d.get(..10).unwrap_or(d) >= s.as_str());
    let mut audited = Vec::new();
    let mut feed: Vec<(String, Value)> = Vec::new();

    let mut resolutions: Vec<Option<NameMatch>> = Vec::new();
    for pol in &reps.politicians {
        if pol.office == "alderperson" {
            audited.push(audit_alder(pol, &kept, checked.contains(crate::layout::CHICAGO), &in_range, &mut feed));
            resolutions.push(None);
            continue;
        }
        let loc = if pol.office.starts_with("us_") { "usa" } else { req.state.as_str() };
        let (resolved, unmatched_note) = if !checked.contains(loc) {
            let who = if loc == "usa" { "Congress".to_string() } else { req.state.to_uppercase() };
            (None, Some(format!("{who} hasn't been checked against your issues yet, so nothing is shown for {}.", pol.name)))
        } else {
            resolve(pol, indexes.get(loc), congress_spellings.get(&pol.id).into_iter().chain(aliases.get(&pol.id)).flatten().cloned().collect::<Vec<String>>().as_slice(), family_of.get(&pol.id).map(String::as_str).unwrap_or_else(|| pol.name.rsplit(' ').next().unwrap_or("")))
        };
        // Congress: a roll call carries the member's own id, so a name that can't be told apart (two
        // Scotts, two Grahams) or can't be found is no obstacle: the id alone is enough.
        let (resolved, unmatched_note) = match (resolved, pol.office.starts_with("us_") && pol.bioguide.is_some() && checked.contains(loc)) {
            (None, true) => {
                let mut m = NameMatch::unmatched();
                m.method = names::MatchMethod::Bioguide;
                m.confidence = Confidence::High;
                (Some(m), Some(format!("{} was found by member id only (the name alone was ambiguous or not found): roll calls are matched by id, and bills count only where their sponsors list ids.", pol.name)))
            }
            (r, _) => (r, unmatched_note),
        };
        resolutions.push(resolved.clone());
        let mut entry_notes: Vec<String> = Vec::new();
        let mut unmatched: Vec<Value> = Vec::new();
        if let Some(n) = unmatched_note {
            entry_notes.push(n);
        }
        let mut sponsored = Vec::new();
        let mut votes = Vec::new();
        let mut by_tag: BTreeMap<String, Value> = BTreeMap::new();
        for t in &tags {
            by_tag.insert(t.clone(), json!({"sponsored":0,"cosponsored":0,"yes":0,"no":0,"not_voting":0}));
        }
        let bump = |m: &mut BTreeMap<String, Value>, b: &KeptBill, key: &str| {
            for (t, _) in &b.tags {
                if let Some(v) = m.get_mut(t) {
                    v[key] = json!(v[key].as_u64().unwrap_or(0) + 1);
                }
            }
        };
        let (mut rolls, mut not_voting) = (0u64, 0u64);
        if let Some(r) = &resolved {
            let chamber = pol.chamber.as_str();
            let jur = if pol.office.starts_with("us_") { "usa" } else { req.state.as_str() };
            for b in kept.iter().filter(|b| b.jurisdiction == jur) {
                // Sponsorship: for Congress a bioguide id decides (a surname alone could be another
                // member's); for a state seat, the matched spellings.
                let found = if pol.office.starts_with("us_") {
                    pol.bioguide.as_ref().and_then(|g| b.by_id.iter().find(|(id, _)| id.eq_ignore_ascii_case(g)).map(|(_, s)| (s.clone(), "bioguide".to_string(), "exact")))
                } else {
                    b.sponsorships.iter().find(|s| s.is_person() && r.knows(&s.name)).map(|s| { let m = r.for_spelling(&s.name); (s.clone(), method_name(&m), conf_name(m.confidence)) })
                };
                if let Some((s, method, conf)) = found {
                    let date = b.introduced.clone();
                    let who = format!("{} ({})", pol.name, pol.office_label);
                    let m = json!({"confidence": conf, "method": method, "as_written": s.name});
                    // No date, no way to say it fell inside a window.
                    if date.as_deref().map_or(since.is_none(), in_range) {
                        let role = if s.primary { "primary" } else { "cosponsor" };
                        bump(&mut by_tag, b, if s.primary { "sponsored" } else { "cosponsored" });
                        sponsored.push(json!({"bill": bill_ref(b), "role": role, "date": date, "match": m, "citation": cit(&b.citation)}));
                        if let Some(d) = &date {
                            let text = if s.primary { format!("{who} introduced {} {}", b.identifier, q(&b.title)) } else { format!("{who} co-sponsored {} {}", b.identifier, q(&b.title)) };
                            feed.push((d.clone(), json!({"date": d, "kind": if s.primary {"introduced"} else {"sponsored"}, "politician_id": pol.id, "text": text, "bill": bill_ref(b), "match": m, "citation": cit(&b.citation)})));
                        }
                    }
                    // A bill signed inside the window counts even if it was filed before it.
                    if let Some((d, desc)) = &b.signed {
                        if in_range(d) {
                            let by = if s.primary { "sponsored" } else { "co-sponsored" };
                            feed.push((d.clone(), json!({"date": d, "kind": "signed", "politician_id": pol.id,
                                "text": format!("{} {}, {by} by {who}, became law: {}", b.identifier, q(&b.title), q(desc)),
                                "bill": bill_ref(b), "match": m, "citation": cit(&b.citation)})));
                        }
                    }
                }
                for (e, scope) in &b.events {
                    if normalize_chamber(&e.chamber) != chamber || !in_range(&e.start_date) {
                        continue;
                    }
                    // Seated by the vote date, by the roster's own start date. Today's roster says nothing
                    // about who held the seat earlier, so before that date only an exact full name counts.
                    let seated = !pol.start.is_empty() && pol.start.as_str() <= e.start_date.as_str();
                    let unique_seated = |row: &names::RawVoteRow| -> bool {
                        seated
                            && family_of.get(&pol.id).is_some_and(|f| bare_is_mine(&families, &fam_chamber(pol), f, &row.voter_name))
                    };
                    let usable = |row: &names::RawVoteRow| -> bool {
                        if by_bioguide(pol, row) || by_surname_state(pol, row, &e.start_date) {
                            return true;
                        }
                        let by_index = r.confidence_for_row(row, scope.as_deref()).is_some_and(|c| c > Confidence::None);
                        // A spelling linked only by surname must also be a member seated by then.
                        let exact = r.knows(&row.voter_name);
                        // A bare surname the name index linked is still no one's when another member answers to it too.
                        let bare_ok = exact || family_of.get(&pol.id).is_none_or(|f| bare_is_mine(&families, &fam_chamber(pol), f, &row.voter_name));
                        (by_index && bare_ok && (exact || seated)) || unique_seated(row)
                    };
                    let Some(row) = e.votes.iter().find(|row| usable(row)) else { continue };
                    let mut c = r.confidence_for_row(row, scope.as_deref()).unwrap_or(Confidence::Medium);
                    let mut method = method_name(&r.for_spelling(&row.voter_name));
                    if by_bioguide(pol, row) {
                        c = Confidence::High;
                        method = "bioguide".to_string();
                    } else if by_surname_state(pol, row, &e.start_date) {
                        c = Confidence::High;
                        method = "surname_state".to_string();
                    }
                    // A bare surname is a high-confidence read when the roster shows exactly one
                    // member of this chamber with it and they were seated by the vote date.
                    if (method == "surname_only_spelling" || r.confidence_for_row(row, scope.as_deref()).is_none()) && unique_seated(row) {
                        c = Confidence::High;
                        method = "unique_surname_in_chamber".to_string();
                    }
                    let kind = vote_kind(&row.option);
                    rolls += 1;
                    if kind == "not_voting" {
                        not_voting += 1;
                    }
                    if kind != "other" {
                        bump(&mut by_tag, b, kind);
                    }
                    let count = |k: &str| -> i64 { e.counts.iter().filter(|(o, _)| vote_kind(o) == k && k != "other").map(|(_, n)| *n).sum() };
                    let outcome = match e.result.as_str() { "pass" => "pass", "fail" => "fail", _ => "unknown" };
                    let who = format!("{} ({})", pol.name, pol.office_label);
                    let text = format!("{who} {} on {} {}, {}", label(kind, &row.option).to_lowercase(), b.identifier, q(&b.title), q(&e.motion_text.to_lowercase()));
                    let item_match = json!({"confidence": conf_name(c), "method": method, "as_written": row.voter_name});
                    feed.push((e.start_date.clone(), json!({"date": &e.start_date, "kind": "voted", "politician_id": pol.id, "text": text,
                        "bill": bill_ref(b), "vote": kind, "match": item_match.clone(), "citation": cit(&e.citation)})));
                    votes.push(json!({"bill": bill_ref(b), "vote": kind, "label": label(kind, &row.option), "date": e.start_date, "motion": e.motion_text,
                        "chamber": chamber, "outcome": outcome,
                        "counts": {"yes": count("yes"), "no": count("no"), "not_voting": count("not_voting"), "other": e.counts.iter().filter(|(o, _)| vote_kind(o) == "other").map(|(_, n)| *n).sum::<i64>()},
                        "match": item_match, "citation": cit(&e.citation)}));
                }
                // A bare surname we could not link is left out; say so.
                if !r.unlinked_surname_only_spellings.is_empty() {
                    for s in &r.unlinked_surname_only_spellings {
                        if family_of.get(&pol.id).is_some_and(|f| bare_is_mine(&families, &fam_chamber(pol), f, s)) {
                            continue;
                        }
                        if !unmatched.iter().any(|u: &Value| u["as_written"] == json!(s)) {
                            unmatched.push(json!({"as_written": s, "reason": "Some roll calls wrote only this surname and more than one member could match, so they were not counted."}));
                        }
                    }
                }
            }
        }
        // Say "none recorded" only when the data has none for this chamber. Roll calls that exist but
        // were not counted for this person (a surname that fits two members, a vote before they took
        // the seat, outside --since) are not "none".
        let chamber_has_rolls = kept.iter().filter(|b| b.jurisdiction == loc).any(|b| b.events.iter().any(|(e, _)| normalize_chamber(&e.chamber) == pol.chamber.as_str()));
        if resolved.is_some() && rolls == 0 && kept.iter().any(|b| b.jurisdiction == loc) && !chamber_has_rolls {
            entry_notes.push("No roll calls from this chamber are recorded for the bills on your issues, so this is no record, not a missed vote.".to_string());
        }
        votes.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
        sponsored.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
        let mut entry = json!({
            "politician": pol, "sponsored": sponsored, "votes": votes,
            "missed": {"roll_calls": rolls, "not_voting": not_voting, "share": if rolls == 0 { Value::Null } else { json!(not_voting as f64 / rolls as f64) }},
            "by_tag": by_tag, "notes": entry_notes,
        });
        if !unmatched.is_empty() {
            entry["unmatched"] = json!(unmatched);
        }
        audited.push(entry);
    }

    // Attendance: every roll call of the current session, not only those on the issues.
    let mut counted: Vec<Attendance> = reps.politicians.iter().map(|_| Attendance::default()).collect();
    // Each place's current session, who in it is counted, and its bill count: worked out first,
    // so one "Counting roll calls" counter runs over all of them (the state, then Congress, then
    // Chicago) instead of starting again from 0 for each, which looked like the audit restarting.
    let mut plan: Vec<(&Jurisdiction, String, Vec<usize>, usize)> = Vec::new();
    for jurisdiction in &jurisdictions {
        // The current session: the one holding the newest action on the bills read, else the
        // last by name.
        let all_sessions = scan::sessions(&repos_dir, jurisdiction);
        let newest = kept.iter().filter(|b| b.jurisdiction == jurisdiction.locale && all_sessions.contains(&b.session))
            .filter_map(|b| b.latest.as_ref().map(|l| (l.0.clone(), b.session.clone()))).max().map(|(_, s)| s);
        let Some(session) = newest.or_else(|| all_sessions.last().cloned()) else { continue };
        let jur = jurisdiction.locale.as_str();
        let wants = |pol: &Politician| -> bool {
            let mine = if pol.office == "alderperson" { crate::layout::CHICAGO } else if pol.office.starts_with("us_") { "usa" } else { req.state.as_str() };
            mine == jur
        };
        let who: Vec<usize> = (0..reps.politicians.len()).filter(|&i| wants(&reps.politicians[i]) && (reps.politicians[i].office == "alderperson" || resolutions[i].is_some())).collect();
        if who.is_empty() {
            continue;
        }
        let bills_here = std::fs::read_dir(scan::jurisdiction_root(&repos_dir, jurisdiction).map(|r| r.join(&session).join("bills")).unwrap_or_default())
            .map(|d| d.count())
            .unwrap_or(0);
        plan.push((jurisdiction, session, who, bills_here));
    }
    let mut progress = Progress::new("Counting roll calls", "bills", plan.iter().map(|p| p.3).sum());
    for (jurisdiction, session, who, bills_here) in &plan {
        let (jurisdiction, session, who, bills_here) = (*jurisdiction, session.clone(), who.clone(), *bills_here);
        let jur = jurisdiction.locale.clone();
        let base = progress.done;
        for &i in &who {
            counted[i].sessions.push(format!("{jur}/{session}"));
        }
        // What the roll calls of each chamber look like, to explain a member with none.
        let mut shape: BTreeMap<String, (String, BTreeMap<usize, u64>)> = BTreeMap::new();
        let _ = scan::for_each_bill(&repos_dir, jurisdiction, Some(&session), |bill| {
            progress.tick();
            for e in scan::vote_events(&bill, &repos_dir) {
                if !in_range(&e.start_date) || !e.has_member_votes() {
                    continue;
                }
                let sh = shape.entry(normalize_chamber(&e.chamber).to_string()).or_default();
                if e.start_date > sh.0 {
                    sh.0 = e.start_date.clone();
                }
                *sh.1.entry(e.votes.len()).or_default() += 1;
                let scope = vote_scope(jurisdiction, &e.chamber, &session);
                for &i in &who {
                    let pol = &reps.politicians[i];
                    if normalize_chamber(&e.chamber) != pol.chamber.as_str() {
                        continue;
                    }
                    let row = if pol.office == "alderperson" {
                        e.votes.iter().find(|r| r.voter_id == pol.id)
                    } else {
                        resolutions[i].as_ref().and_then(|r| member_row(pol, r, &e, scope.as_deref(), &families, &family_of))
                    };
                    let Some(row) = row else { continue };
                    let a = &mut counted[i];
                    a.rolls += 1;
                    if vote_kind(&row.option) == "not_voting" {
                        a.not_voting += 1;
                        a.missed.push(json!({
                            "bill": {"jurisdiction": jur, "session": session, "identifier": bill.identifier, "title": bill.title(),
                                "deep_link": format!("govbot://bill/{}/{}/{}", jur, session, bill.identifier.split_whitespace().collect::<String>())},
                            "date": e.start_date, "motion": e.motion_text, "citation": cit(&e.citation)}));
                    }
                }
            }
            Ok(scan::ControlFlow::Continue)
        });
        // A folder that isn't a bill isn't visited: the counter still ends this place at its share.
        progress.advance_to(base + bills_here);
        for &i in &who {
            let pol = &reps.politicians[i];
            let Some((newest, sizes)) = shape.get(pol.chamber.as_str()) else { continue };
            counted[i].newest_roll_call = Some(newest.clone());
            counted[i].start = pol.start.clone();
            // The chamber's floor votes list one name fewer than it has members: the presiding officer.
            let seats: usize = families.iter().filter(|((c, k), _)| c == &fam_chamber(pol) && k.starts_with("f:")).map(|(_, n)| *n).sum();
            // Floor votes are the biggest roll calls (committees are small): the largest size seen at least 10 times.
            let modal = sizes.iter().filter(|(_, n)| **n >= 10).map(|(k, _)| *k).max();
            counted[i].presiding_omitted = !pol.office.starts_with("us_") && seats > 1 && modal == Some(seats - 1);
        }
        // Only with positive evidence: the whole chamber is in this audit, and exactly one member who
        // was seated by the newest roll call has none. Anyone else with none is just unmatched.
        let mut groups: BTreeMap<String, (usize, Vec<usize>)> = BTreeMap::new();
        for &i in &who {
            let pol = &reps.politicians[i];
            let g = groups.entry(fam_chamber(pol)).or_default();
            g.0 += 1;
            let seated = counted[i].newest_roll_call.as_deref().is_some_and(|n| !pol.start.is_empty() && pol.start.as_str() <= n);
            if counted[i].rolls == 0 && seated {
                g.1.push(i);
            }
        }
        for (chamber, (members, zero)) in &groups {
            let seats: usize = families.iter().filter(|((c, k), _)| c == chamber && k.starts_with("f:")).map(|(_, n)| *n).sum();
            let sole = *members == seats && zero.len() == 1;
            for &i in &who {
                if &fam_chamber(&reps.politicians[i]) == chamber && !(sole && zero[0] == i) {
                    counted[i].presiding_omitted = false;
                }
            }
        }
    }
    for (entry, a) in audited.iter_mut().zip(counted) {
        let mut missed = a.missed;
        missed.sort_by(|x, y| y["date"].as_str().cmp(&x["date"].as_str()));
        // Why there are none, when there are none.
        let reason = if a.rolls > 0 || a.sessions.is_empty() {
            Value::Null
        } else {
            let start = a.start.clone();
            match &a.newest_roll_call {
                Some(newest) if !start.is_empty() && start.as_str() > newest.as_str() => json!({"code": "joined_after_latest_votes", "started": start, "latest_roll_call": newest}),
                Some(newest) if a.presiding_omitted => json!({"code": "speaker_not_listed", "latest_roll_call": newest}),
                Some(newest) => json!({"code": "none_found", "latest_roll_call": newest}),
                None => json!({"code": "none_found"}),
            }
        };
        entry["attendance"] = json!({"roll_calls": a.rolls, "not_voting": a.not_voting, "reason": reason,
            "share": if a.rolls == 0 { Value::Null } else { json!(a.not_voting as f64 / a.rolls as f64) },
            "sessions": a.sessions, "missed_votes": missed});
    }

    // The least-scored issue decides: one fully scored issue must not make the rest look done.
    let tagged_fraction = if tags.is_empty() || !unscored.is_empty() || tags.iter().any(|t| per_tag.get(t).map_or(true, |e| e.1 == 0)) {
        Value::Null
    } else {
        json!(tags.iter().map(|t| { let e = per_tag[t]; e.0 as f64 / e.1 as f64 }).fold(1.0f64, f64::min))
    };
    // Bills with no roll call at all say nothing about how anyone voted.
    for (loc, label_) in [(req.state.as_str(), req.state.to_uppercase()), ("usa", "Congress".to_string())] {
        let on_topic = kept.iter().filter(|b| b.jurisdiction == loc).count();
        let with_votes = kept.iter().filter(|b| b.jurisdiction == loc && b.events.iter().any(|(e, _)| e.has_member_votes())).count();
        if on_topic > 0 && with_votes == 0 {
            notes.push(format!("No roll-call votes by member are recorded for the {on_topic} {label_} bills on your issues, so \"no votes\" there means no record, not that anyone skipped a vote."));
        }
    }
    let executives: Vec<Value> = officials.iter().map(|o| {
        let jur = match o.level.as_str() { "federal" => "usa", "city" => o.place.as_str(), _ => req.state.as_str() };
        audit_official(o, jur, &kept, checked.contains(jur), &in_range)
    }).collect();
    feed.sort_by(|a, b| b.0.cmp(&a.0));
    notes.dedup();
    Ok(json!({
        "schema": 1, "generated_at": chrono::Utc::now().to_rfc3339(), "state": req.state, "tags": tags, "since": since,
        "politicians": audited, "executives": {"officials": executives, "notes": exec_notes}, "feed": feed.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "coverage": {"sessions": sessions_seen, "unscored": unscored, "bills_scanned": scanned, "bills_tagged": tagged_n,
            "read": read.iter().map(|(j, sess, t, file, scored, bills)| json!({"session": format!("{j}/{sess}"), "tag": t, "file": file, "scored": scored, "bills": bills,
                "on_issue": kept.iter().filter(|b| &b.jurisdiction == j && &b.session == sess && b.tags.iter().any(|(x, _)| x == t)).count()})).collect::<Vec<_>>(),
            "tagged_fraction": tagged_fraction,
            "notes": notes},
    }))
}

/// One alderperson's record, from the council's own ids: sponsorships by `person_id` and
/// roll-call rows by `voter_id` (no name guessing). Housekeeping items Chicago flags as
/// routine add to the missed-vote count (attendance) but not to sponsorships, votes or the
/// per-issue counts (involvement).
fn audit_alder(pol: &Politician, kept: &[KeptBill], checked: bool, in_range: &dyn Fn(&str) -> bool, feed: &mut Vec<(String, Value)>) -> Value {
    let mut notes: Vec<String> = Vec::new();
    if !checked {
        notes.push(format!("The Chicago City Council hasn't been checked against your issues yet, so nothing is shown for {}.", pol.name));
    }
    let mut by_tag: BTreeMap<String, Value> = BTreeMap::new();
    let (mut sponsored, mut votes) = (Vec::new(), Vec::new());
    let (mut rolls, mut not_voting) = (0u64, 0u64);
    let who = format!("{} ({})", pol.name, pol.office_label);
    for b in kept.iter().filter(|b| b.jurisdiction == crate::layout::CHICAGO) {
        let bump = |key: &str, by_tag: &mut BTreeMap<String, Value>| {
            for (t, _) in &b.tags {
                let v = by_tag.entry(t.clone()).or_insert_with(|| json!({"sponsored":0,"cosponsored":0,"yes":0,"no":0,"not_voting":0}));
                v[key] = json!(v[key].as_u64().unwrap_or(0) + 1);
            }
        };
        if !b.routine {
            if let Some((_, primary, written)) = b.person_sponsors.iter().find(|(id, _, _)| *id == pol.id) {
                let date = b.introduced.clone();
                if date.as_deref().map_or(true, |d| in_range(d)) {
                    let m = json!({"confidence": "exact", "method": "person_id", "as_written": written});
                    bump(if *primary { "sponsored" } else { "cosponsored" }, &mut by_tag);
                    sponsored.push(json!({"bill": bill_ref(b), "role": if *primary {"primary"} else {"cosponsor"}, "date": date, "match": m, "citation": cit(&b.citation)}));
                    if let Some(d) = &date {
                        let text = if *primary { format!("{who} introduced {} {}", b.identifier, q(&b.title)) } else { format!("{who} co-sponsored {} {}", b.identifier, q(&b.title)) };
                        feed.push((d.clone(), json!({"date": d, "kind": if *primary {"introduced"} else {"sponsored"}, "politician_id": pol.id, "text": text, "bill": bill_ref(b), "match": m, "citation": cit(&b.citation)})));
                    }
                }
            }
        }
        for (e, _) in &b.events {
            if !in_range(&e.start_date) {
                continue;
            }
            let Some(row) = e.votes.iter().find(|r| r.voter_id == pol.id) else { continue };
            let kind = vote_kind(&row.option);
            rolls += 1;
            if kind == "not_voting" {
                not_voting += 1;
            }
            if b.routine || kind == "other" {
                continue;
            }
            bump(kind, &mut by_tag);
            let count = |k: &str| -> i64 { e.counts.iter().filter(|(o, _)| vote_kind(o) == k && k != "other").map(|(_, n)| *n).sum() };
            let outcome = match e.result.as_str() { "pass" => "pass", "fail" => "fail", _ => "unknown" };
            let text = format!("{who} {} on {} {}, {}", label(kind, &row.option).to_lowercase(), b.identifier, q(&b.title), q(&e.motion_text.to_lowercase()));
            let item_match = json!({"confidence": "exact", "method": "voter_id", "as_written": row.voter_name});
            feed.push((e.start_date.clone(), json!({"date": &e.start_date, "kind": "voted", "politician_id": pol.id, "text": text,
                "bill": bill_ref(b), "vote": kind, "match": item_match.clone(), "citation": cit(&e.citation)})));
            votes.push(json!({"bill": bill_ref(b), "vote": kind, "label": label(kind, &row.option), "date": e.start_date, "motion": e.motion_text,
                "chamber": pol.chamber, "outcome": outcome,
                "counts": {"yes": count("yes"), "no": count("no"), "not_voting": count("not_voting"), "other": e.counts.iter().filter(|(o, _)| vote_kind(o) == "other").map(|(_, n)| *n).sum::<i64>()},
                "match": item_match, "citation": cit(&e.citation)}));
        }
    }
    votes.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
    sponsored.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
    json!({
        "politician": pol, "sponsored": sponsored, "votes": votes,
        "missed": {"roll_calls": rolls, "not_voting": not_voting, "share": if rolls == 0 { Value::Null } else { json!(not_voting as f64 / rolls as f64) }},
        "by_tag": by_tag, "notes": notes,
    })
}

/// The elected executives who govern the place asked about, from the executive rosters:
/// the President and Vice President and the state's officials (unless the audit is of a ward
/// alone), and the city's when a Chicago ward is given. Anyone whose term in the roster has
/// ended is left out with a note, never shown as still in office.
fn executives_at(req: &AuditRequest, ward_only: bool, today: chrono::NaiveDate) -> (Vec<roster::Official>, Vec<String>) {
    let today = today.format("%Y-%m-%d").to_string();
    let chicago = req.location.ward.is_some() && req.state == "il";
    let mut codes: Vec<&str> = Vec::new();
    if !ward_only {
        codes.push("us");
    }
    if (!ward_only || chicago) && req.state != "us" {
        codes.push(req.state.as_str());
    }
    let (mut officials, mut notes) = (Vec::new(), Vec::new());
    for code in codes {
        let r = match roster::load_executive(&req.data_dir, code) {
            Ok(r) => r,
            Err(_) => {
                let whose = if code == "us" { "the President and Vice President".to_string() } else { format!("the {} executive offices", code.to_uppercase()) };
                notes.push(format!("Who holds {whose} isn't downloaded yet, so they aren't listed. Downloading the data again fetches it."));
                continue;
            }
        };
        // Each office's terms, to tell a term that ended with its successor already here (the
        // handover went as planned) from one that ended with nothing after it (a stale roster).
        let terms: Vec<(String, String, String)> = r.officials.iter().map(|o| (o.place.clone(), o.office.clone(), o.start.clone())).collect();
        for o in r.officials {
            let city = o.level == "city";
            if (city && !(chicago && o.place == crate::layout::CHICAGO)) || (!city && ward_only) {
                continue;
            }
            if !o.in_office(&today) {
                // A term that hasn't started (the roster carries the next one ahead of a
                // handover) is simply not shown yet; one that ended means the roster is stale.
                if o.start.as_str() > today.as_str() {
                    continue;
                }
                // Ended, and the next term is in the roster: nothing is stale.
                if terms.iter().any(|(place, office, start)| *place == o.place && *office == o.office && start.as_str() > o.end.as_str()) {
                    continue;
                }
                notes.push(format!("{} ({}) is in the downloaded roster with a term that ended {}, so they are left out until the roster is refreshed.", o.name, o.label, o.end));
                continue;
            }
            // On a handover day both terms count (ends and starts are inclusive): the one who
            // started later holds the office.
            if let Some(i) = officials.iter().position(|x: &roster::Official| x.place == o.place && x.office == o.office) {
                if officials[i].start < o.start {
                    officials[i] = o;
                }
                continue;
            }
            officials.push(o);
        }
    }
    (officials, notes)
}

/// Sponsor names as the council writes them ("Johnson, Brandon", "Valencia, Anna M."): the
/// official's family name, a comma, then their first given name, nothing guessed past that.
fn written_as(written: &str, o: &roster::Official) -> bool {
    let first = o.given.split_whitespace().next().unwrap_or("");
    if o.family.is_empty() || first.is_empty() {
        return false;
    }
    let w = fold(written);
    let want = format!("{}, {}", fold(&o.family), fold(first));
    w == want || w.starts_with(&format!("{want} "))
}

/// What one executive did on the asked issues, each item with its citation. Only what the
/// records can show for the office: a President's or Governor's signatures and vetoes (the
/// bill's own executive actions), a tied Senate vote that passed (which takes the Vice
/// President's vote), and the council matters a Mayor or City Clerk introduced. Any other
/// office is `covered: false`: nothing in the downloaded data records its work.
fn audit_official(o: &roster::Official, jur: &str, kept: &[KeptBill], checked: bool, in_range: &dyn Fn(&str) -> bool) -> Value {
    let in_term = |d: &str| {
        let d = d.get(..10).unwrap_or(d);
        (o.start.is_empty() || d >= o.start.as_str()) && (o.end.is_empty() || d <= o.end.as_str()) && in_range(d)
    };
    let covered = matches!(o.office.as_str(), "president" | "governor" | "vice_president" | "mayor" | "city_clerk");
    let mut notes: Vec<String> = Vec::new();
    let mut did: Vec<Value> = Vec::new();
    let mut by_tag: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut add = |b: &KeptBill, kind: &str, item: Value, did: &mut Vec<Value>| {
        for (t, _) in &b.tags {
            *by_tag.entry(t.clone()).or_default().entry(kind.to_string()).or_default() += 1;
        }
        did.push(item);
    };
    if covered && !checked {
        let place = match jur { "usa" => "Congress".to_string(), c if c == crate::layout::CHICAGO => "The Chicago City Council".to_string(), c => c.to_uppercase() };
        notes.push(format!("{place} hasn't been checked against your issues yet, so nothing is shown for {}.", o.name));
    }
    for b in kept.iter().filter(|b| b.jurisdiction == jur) {
        match o.office.as_str() {
            "president" | "governor" => {
                for (date, written, kind) in b.exec_actions.iter().filter(|(d, _, _)| in_term(d)) {
                    let verb = match *kind { "signed" => "signed", "vetoed" => "vetoed", _ => "used a line-item veto on" };
                    add(b, kind, json!({"kind": kind, "date": date, "text": format!("{} {verb} {} {}", o.name, b.identifier, q(&b.title)),
                        "action": written, "bill": bill_ref(b), "match": {"method": "executive_action", "as_written": written}, "citation": cit(&b.citation)}), &mut did);
                }
            }
            "vice_president" => {
                for (e, _) in &b.events {
                    let count = |k: &str| -> i64 {
                        if e.counts.is_empty() { e.votes.iter().filter(|r| vote_kind(&r.option) == k).count() as i64 } else { e.counts.iter().filter(|(c, _)| vote_kind(c) == k).map(|(_, n)| *n).sum() }
                    };
                    let (yes, no) = (count("yes"), count("no"));
                    if e.chamber != "upper" || e.result != "pass" || yes == 0 || yes != no || !in_term(&e.start_date) {
                        continue;
                    }
                    add(b, "tie_break", json!({"kind": "tie_break", "date": e.start_date.get(..10).unwrap_or(&e.start_date), "motion": e.motion_text,
                        "text": format!("The Senate passed {} {} on a {yes} to {no} tie ({}); a tie passes only with the Vice President's vote", b.identifier, q(&b.title), e.motion_text.to_lowercase()),
                        "counts": {"yes": yes, "no": no}, "bill": bill_ref(b), "match": {"method": "tied_senate_vote"}, "citation": cit(&e.citation)}), &mut did);
                }
            }
            "mayor" | "city_clerk" if !b.routine => {
                if let Some((_, primary, written)) = b.person_sponsors.iter().find(|(_, _, w)| written_as(w, o)) {
                    let Some(date) = b.introduced.clone().filter(|d| in_term(d)) else { continue };
                    let kind = if *primary { "introduced" } else { "cosponsored" };
                    let verb = if *primary { "introduced" } else { "co-sponsored" };
                    add(b, kind, json!({"kind": kind, "date": date, "text": format!("{} {verb} {} {}", o.name, b.identifier, q(&b.title)),
                        "bill": bill_ref(b), "match": {"method": "sponsor_name", "as_written": written}, "citation": cit(&b.citation)}), &mut did);
                }
            }
            _ => {}
        }
    }
    did.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
    json!({"official": o, "covered": covered, "did": did, "by_tag": by_tag, "notes": notes})
}

#[derive(Default)]
struct Attendance {
    rolls: u64,
    not_voting: u64,
    sessions: Vec<String>,
    missed: Vec<Value>,
    newest_roll_call: Option<String>,
    start: String,
    presiding_omitted: bool,
}

/// The row of a roll call that is this member's, by the same rules as the per-issue counts:
/// the name index must link the spelling (an exact spelling, or one for a member seated by
/// the vote date), or the bare surname must be one seated member's in that chamber.
/// "Graham (R-SC)" (Senate) or "Davis (IL)" (House): this member's surname, state and, when the row
/// gives one, party, and they were seated on the vote date. Two members with one surname in a state
/// are told apart by who held the seat then.
fn by_surname_state(pol: &Politician, row: &names::RawVoteRow, vote_date: &str) -> bool {
    if !pol.office.starts_with("us_") || pol.start.is_empty() || pol.start.as_str() > vote_date {
        return false;
    }
    // Another member's own bioguide id on the row settles it: not this member.
    if let Some(id) = names::member_id(&row.note) {
        if id.len() == 7 && !pol.bioguide.as_ref().is_some_and(|g| g.eq_ignore_ascii_case(&id)) {
            return false;
        }
    }
    let name = row.voter_name.trim();
    let (Some(open), true) = (name.rfind('('), name.ends_with(')')) else { return false };
    let (surname, tag) = (fold(name[..open].trim()), name[open + 1..name.len() - 1].trim().to_uppercase());
    let (party, state) = match tag.split_once('-') {
        Some((p, st)) => (Some(p.trim()), st.trim()),
        None => (None, tag.as_str()),
    };
    let family = fold(&pol.name.rsplit(' ').next().unwrap_or_default().to_string());
    surname == family
        && state.eq_ignore_ascii_case(&pol.state)
        && party.is_none_or(|p| pol.party.to_uppercase().starts_with(p))
}

/// Whether a roll-call row carries this member's own id (Congress writes the bioguide id in `note`).
fn by_bioguide(pol: &Politician, row: &names::RawVoteRow) -> bool {
    pol.bioguide.as_ref().is_some_and(|g| names::member_id(&row.note).is_some_and(|id| id.eq_ignore_ascii_case(g)))
}

/// A name without accents or case: "Barragán" and "barragan" are one.
pub(crate) fn fold(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => out.push('a'),
            'ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' | 'ē' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' => out.push('n'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

/// The part of a hyphenated surname before the hyphen ("kamlager-dove" gives "kamlager").
fn first_part(folded: &str) -> &str {
    folded.split('-').next().unwrap_or(folded)
}

/// Counts a surname, whole (`f:`) and, for a hyphenated one, by its first part (`p:`): rolls call
/// "Simmons" for Simmons-Gessesse and "Kamlager-Dove" for Kamlager.
fn count_family(families: &mut BTreeMap<(String, String), usize>, chamber: &str, folded: &str) {
    *families.entry((chamber.to_string(), format!("f:{folded}"))).or_default() += 1;
    *families.entry((chamber.to_string(), format!("p:{}", first_part(folded)))).or_default() += 1;
}

/// Whether a bare surname on a roll call is this member's: their surname (accents ignored) or its first
/// part, and nobody else in the chamber has it.
fn bare_is_mine(families: &BTreeMap<(String, String), usize>, chamber: &str, family: &str, row_name: &str) -> bool {
    let row = fold(row_name);
    // A whole-surname row is no safer than a part: "Simmons" is nobody's when another member is Simmons-Gessesse.
    if row == family && families.get(&(chamber.to_string(), format!("p:{}", first_part(&row)))) != Some(&1) {
        return false;
    }
    let key = if row == family {
        format!("f:{row}")
    } else if row == first_part(family) {
        format!("p:{row}")
    } else {
        return false;
    };
    families.get(&(chamber.to_string(), key)) == Some(&1)
}

/// The key a member's surname is counted under: a state chamber is `lower`/`upper`, Congress's `us_house`/`us_senate`.
fn fam_chamber(pol: &Politician) -> String {
    if pol.office.starts_with("us_") { pol.office.to_string() } else { pol.chamber.clone() }
}

fn member_row<'a>(
    pol: &Politician,
    r: &NameMatch,
    e: &'a VoteEventRecord,
    scope: Option<&str>,
    families: &BTreeMap<(String, String), usize>,
    family_of: &BTreeMap<String, String>,
) -> Option<&'a names::RawVoteRow> {
    let seated = !pol.start.is_empty() && pol.start.as_str() <= e.start_date.as_str();
    let unique_seated = |row: &names::RawVoteRow| -> bool {
        seated
            && family_of.get(&pol.id).is_some_and(|f| bare_is_mine(families, &fam_chamber(pol), f, &row.voter_name))
    };
    e.votes.iter().find(|row| {
        if by_bioguide(pol, row) || by_surname_state(pol, row, &e.start_date) {
            return true;
        }
        let by_index = r.confidence_for_row(row, scope).is_some_and(|c| c > Confidence::None);
        let exact = r.knows(&row.voter_name);
        let bare_ok = exact || family_of.get(&pol.id).is_none_or(|f| bare_is_mine(families, &fam_chamber(pol), f, &row.voter_name));
        (by_index && bare_ok && (exact || seated)) || unique_seated(row)
    })
}

fn resolve(pol: &Politician, index: Option<&NameIndex>, aliases: &[String], family: &str) -> (Option<NameMatch>, Option<String>) {
    let Some(index) = index else { return (None, Some("No bill data for this office is downloaded.".into())) };
    // Congress's own spellings first: they carry the state, so they are what its roll calls say.
    let mut names: Vec<String> = aliases.iter().filter(|a| a.contains('(')).cloned().collect();
    names.push(pol.name.clone());
    names.extend(aliases.iter().filter(|a| !a.contains('(')).cloned());
    let (found, ambiguous) = resolve_spellings(index, &names, family);
    if let Some(m) = found {
        return (Some(m), None);
    }
    let why = if ambiguous {
        format!("{} could be more than one person in the records, so nothing was attributed.", pol.name)
    } else {
        format!("{} does not appear by name in the downloaded bills or roll calls.", pol.name)
    };
    (None, Some(why))
}

/// One person known by several spellings (a roster's name and `other_names`): the first spelling
/// that matches at medium confidence or better, with each later one that matches and carries the
/// person's surname (`family`, or its part before a hyphen) added as an extra spelling, keeping its
/// own method and confidence. `ambiguous`: some spelling matched more than one person.
pub(crate) fn resolve_spellings(index: &NameIndex, names: &[String], family: &str) -> (Option<NameMatch>, bool) {
    let mut ambiguous = false;
    let mut found: Option<NameMatch> = None;
    for n in names {
        let m = index.resolve(n);
        if m.is_attributable(Confidence::Medium) {
            match &mut found {
                None => found = Some(m),
                // The roster's other spellings of the same person ("Harper, Sonya M" for "Sonya Harper"):
                // the records spell one person several ways, and the first hit alone would miss the rest.
                Some(f) => {
                    // Each spelling keeps its own method and confidence. A roster alias is only the
                    // same person if it has this person's surname.
                    let family = fold(family);
                    let family_ok = |c: &str| {
                        let c = fold(c);
                        c.contains(&family) || c.contains(first_part(&family))
                    };
                    for c in m.candidates {
                        if !f.candidates.contains(&c) && family_ok(&c) {
                            f.extra_spellings.insert(c, (m.method, m.confidence));
                        }
                    }
                }
            }
        } else if m.candidates.len() > 1 {
            ambiguous = true;
        }
    }
    (found, ambiguous)
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_counter_runs_over_every_place_and_never_goes_back() {
        // The state's 8 of its 10 bill folders were bills; Congress then counts on from 10.
        let mut p = super::Progress::new("Counting roll calls", "bills", 30);
        for _ in 0..8 {
            p.tick();
        }
        p.advance_to(10);
        assert_eq!(p.done, 10);
        p.advance_to(4);
        assert_eq!(p.done, 10, "never back");
        for _ in 0..20 {
            p.tick();
        }
        p.advance_to(30);
        assert_eq!((p.done, p.total), (30, 30));
    }

    #[test]
    fn the_comptroller_hands_over_on_the_second_monday_of_january_2027() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let roster = |officials: serde_json::Value| {
            let path = roster::executive_path(dir.path(), "il");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, serde_json::json!({"schema": 1, "state": "il", "generated_at": "x", "officials": officials}).to_string()).unwrap();
        };
        let term = |name: &str, start: &str, end: &str| {
            let (given, family) = name.split_once(' ').unwrap();
            serde_json::json!({"office": "comptroller", "label": "Comptroller", "level": "state", "place": "il", "name": name,
                "given": given, "family": family, "party": "Democratic", "start": start, "end": end,
                "source_url": "https://www.elections.il.gov/", "source_note": "test"})
        };
        // As scripts/executive_extra.yml has them: Ill. Const. art. V s. 2.
        let mendoza = term("Susana Mendoza", "", "2027-01-10");
        let croke = term("Margaret Croke", "2027-01-11", "2031-01-12");
        let req = AuditRequest {
            data_dir: dir.path().to_path_buf(),
            tags_dir: dir.path().to_path_buf(),
            state: "il".into(),
            location: crate::reps::Location { method: "districts", lower: None, upper: None, congressional: None, point: None, ward: None, ward_near_line: false, sent_to_census: false },
            chamber: None,
            tags: vec![],
            since: None,
        };
        let on = |day: &str| {
            let (officials, notes) = executives_at(&req, false, chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap());
            let names: Vec<String> = officials.into_iter().filter(|o| o.place == "il").map(|o| o.name).collect();
            (names, notes.into_iter().filter(|n| !n.contains("isn't downloaded")).collect::<Vec<_>>())
        };
        roster(serde_json::json!([mendoza, croke]));
        assert_eq!(on("2026-12-14"), (vec!["Susana Mendoza".to_string()], vec![]));
        assert_eq!(on("2027-01-10"), (vec!["Susana Mendoza".to_string()], vec![]), "her last day");
        assert_eq!(on("2027-01-11"), (vec!["Margaret Croke".to_string()], vec![]), "the day after: no note about the ended term");
        assert_eq!(on("2031-01-13"), (vec![], vec!["Margaret Croke (Comptroller) is in the downloaded roster with a term that ended 2031-01-12, so they are left out until the roster is refreshed.".to_string()]));
        // A roster without the next term is stale on the day after: say so.
        roster(serde_json::json!([mendoza]));
        let (names, notes) = on("2027-01-11");
        assert!(names.is_empty());
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with("Susana Mendoza (Comptroller) is in the downloaded roster with a term that ended 2027-01-10"), "{notes:?}");
    }

    #[test]
    fn text_from_a_bill_is_quoted_on_one_line_and_cannot_close_its_quote() {
        let forged = "Rent relief\"), third reading.\n2026-03-02: Jane Doe (State Senate) voted no on SB9 (\"";
        let out = q(forged);
        assert!(out.starts_with('"') && out.ends_with('"') && !out.contains('\n'));
        assert_eq!(out.matches('"').count(), 2, "{out}");
        assert_eq!(q("a\u{85}b\u{2028}c"), "\"a b c\"");
    }

    use super::*;

    #[test]
    fn since_takes_days_or_a_date() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        assert_eq!(parse_since("90d", today).unwrap(), "2026-09-06");
        assert_eq!(parse_since("2026-01-01", today).unwrap(), "2026-01-01");
        assert!(parse_since("soon", today).is_err());
    }

    #[test]
    fn options_read_as_votes() {
        assert_eq!(vote_kind("Yes"), "yes");
        assert_eq!(vote_kind("not voting"), "not_voting");
        assert_eq!(vote_kind("present"), "other");
        assert_eq!(label("not_voting", "not voting"), "Didn't vote");
    }
}

fn place(j: &Jurisdiction) -> String {
    if j.is_federal() { "Congress".to_string() } else { j.locale.to_uppercase() }
}

/// Illinois pads some actions with dot leaders ("Public Act . . . . 104-0459").
fn clean_action(text: &str) -> String {
    text.split_whitespace().filter(|w| !w.chars().all(|c| c == '.')).collect::<Vec<_>>().join(" ")
}
