//! Money for members of Congress: who gives to their campaign this cycle, from the FEC's
//! OpenFEC API (api.open.fec.gov). Pass 1 of the "Audit your Politicians" donors plan: live
//! data, fetched on request and saved in the workspace as `donors/<bioguide>.json` with the
//! fetch time and FEC links, so the window can show its work and a second look costs nothing.
//!
//! Aggregates only. FEC law bars using individual contributors' names and addresses, so this
//! keeps totals, PAC and party committee receipts (committees, not people) and the FEC's own
//! sums by employer. No person's name or address is read or saved.
//!
//! - The bioguide id is turned into FEC candidate ids with the public-domain
//!   unitedstates/congress-legislators file, saved as `donors/fec-ids.json` for a week.
//! - One member costs 3 or 4 API calls, all of them the FEC's own aggregates: totals for every
//!   cycle (one call), the candidate's committees (once; saved after that), the sums by employer
//!   and the sums by giving committee. The shared DEMO_KEY may allow only 10 calls before
//!   a wait of hours, so a fetch can stop part way and finish later. A person can save their own free api.data.gov key
//!   (`fec_key_set`, kept in `~/.govbot/fec-key`, never shown back or logged: it goes in the
//!   `X-Api-Key` header, not the URL). A saved answer is reused for a week.
//! - Home fetches a person's members once, in the background (`donors_all`, one `fec` job).
//!   On a 429 it stops, keeps what it has, and notes the time it may try again in
//!   `donors/limit.json` (the FEC's Retry-After: on the shared demo key this VM saw 10 calls
//!   and then a six-hour wait), so nothing calls the FEC before then.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{blocking, connect, home, workspace};
use crate::jobs::{self, Spec};
use crate::host::Host;

const API: &str = "https://api.open.fec.gov/v1";
const LEGISLATORS: &str = "https://unitedstates.github.io/congress-legislators/legislators-current.json";
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// PAC gifts and employer names read per member, largest first (one page each; 100 is the
/// FEC's page limit). The rest are counted in `pacs_read` and `employers_read`.
const PAC_ROWS: usize = 100;
/// Pages of PAC gifts read with a key of one's own: all of them, up to 1,000 gifts. A committee
/// that gave the maximum in small gifts (4 x $2,500) is only counted right when all are read:
/// Durbin's 2020 list has 38 committees at $10,000, but 15 in the first 100 gifts and 23 in
/// 300. The shared DEMO_KEY reads one page, to stay at 3 calls a member, and the card says
/// "at least" (`pacs_read` says how many were read).
const PAC_PAGES: usize = 10;
const EMPLOYER_ROWS: usize = 40;
const TOP: usize = 5;
/// What the row says when the FEC's hourly limit is used up.
const LIMIT: &str = "FEC limit reached; try again later.";
/// Home's answer once the person removed the `fec-donors` catalog: nothing is fetched.
const OFF: &str = "Campaign money is off: it was removed in Settings > Data. Add it there to see it here.";
/// The shape of `donors/<bioguide>.json` this code writes. An older shape is still shown, but
/// is fetched again at the next chance.
const SHAPE: u64 = 3;

/// The saved answers' folder in a Govbot folder.
pub fn dir_in(workspace: &Path) -> PathBuf {
    workspace.join("donors")
}

fn donors_dir() -> PathBuf {
    dir_in(&workspace())
}

/// The file that says the person turned the `fec-donors` catalog on before anything was fetched.
const TURNED_ON: &str = "catalog.json";

pub fn turned_on(workspace: &Path) -> bool {
    dir_in(workspace).join(TURNED_ON).is_file()
}

/// Installing the catalog fetches nothing by itself: there is no member to ask about yet. Home
/// fetches the person's members (`donors_all`) and Update refetches every saved one.
pub fn turn_on(workspace: &Path) -> Result<(), String> {
    save(&dir_in(workspace).join(TURNED_ON), &json!({ "schema": 1, "turned_on": now_secs() }))
}

/// The saved members' answers in a donors folder.
pub struct Saved {
    /// `(bioguide, answer, file)`, by bioguide.
    pub members: Vec<(String, Value, PathBuf)>,
    pub bytes: u64,
    /// The newest fetch (Unix seconds).
    pub newest: Option<i64>,
    /// The oldest fetch: how fresh the catalog is as a whole.
    pub oldest: Option<i64>,
}

/// A saved answer's file name: a bioguide id and `.json`.
fn member_file(name: &str) -> Option<&str> {
    name.strip_suffix(".json").filter(|id| bioguide_ok(id).is_ok())
}

/// Every saved member answer (links checked again on read, as `read_saved` does). An answer
/// without a candidate id (an "unavailable" one) is not counted.
pub fn saved_in(dir: &Path) -> Saved {
    let mut out = Saved { members: Vec::new(), bytes: 0, newest: None, oldest: None };
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(id) = member_file(&name) else { continue };
        let Some(v) = read_saved(&e.path(), true).filter(|v| v["fec_candidate_id"].is_string()) else { continue };
        out.bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        let at = v["fetched_at"].as_i64();
        out.newest = out.newest.max(at);
        out.oldest = match (out.oldest, at) {
            (Some(o), Some(a)) => Some(o.min(a)),
            (o, a) => o.or(a),
        };
        out.members.push((id.to_string(), v, e.path()));
    }
    out.members.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// What Remove deletes: the saved answers, the id map and the turned-on file. Never the key,
/// which lives in `~/.govbot`, not here, and never the note of the FEC's limit, so a removal
/// doesn't let the next fetch hit a limited key again at once.
pub fn saved_files(workspace: &Path) -> Vec<PathBuf> {
    let dir = dir_in(workspace);
    let mut files: Vec<PathBuf> = saved_in(&dir).members.into_iter().map(|(_, _, f)| f).collect();
    files.extend(["fec-ids.json", TURNED_ON].map(|f| dir.join(f)));
    files
}

/// An FEC page built from an id the FEC gave (nine letters and digits), when a saved link is
/// missing or was dropped as unknown.
fn fec_page(kind: &str, id: &Value) -> Option<String> {
    let id = id.as_str().filter(|i| i.len() == 9 && i.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))?;
    Some(format!("https://www.fec.gov/data/{kind}/{id}/"))
}

/// Catalog rows from the saved answers: `totals` (one per member), `pacs` (the committees that
/// gave, the top five each) and `employers` (the FEC's sums by employer, the top five each).
pub fn rows(saved: &Saved, kind: &str, catalog: &str, shown: impl Fn(&Path) -> String) -> Vec<super::Row> {
    let mut out = Vec::new();
    for (id, v, file) in &saved.members {
        let path = shown(file);
        let link = |k: &str| v["links"][k].as_str().map(String::from);
        // Where the member's numbers can be checked when a saved link is missing.
        let member_page = || link("fec_candidate").or_else(|| v["committee"]["fec_url"].as_str().map(String::from)).or_else(|| fec_page("candidate", &v["fec_candidate_id"]));
        let fetched_at = v["fetched_at"].as_i64().and_then(super::rfc3339);
        match kind {
            "totals" => {
                let t = &v["totals"];
                out.push(super::Row {
                    key: id.clone(),
                    fields: json!({
                        "bioguide": id, "fec_candidate_id": v["fec_candidate_id"], "cycle": v["cycle"], "cycle_reason": v["cycle_reason"],
                        "committee_id": v["committee"]["id"], "committee_name": v["committee"]["name"],
                        "receipts": t["receipts"], "individuals": t["individuals"], "pacs": t["pacs"], "parties": t["parties"], "candidate": t["candidate"],
                        "coverage_start": t["coverage_start"], "coverage_end": t["coverage_end"], "last_report": t["last_report"], "fetched": v["fetched"],
                        "fetched_at": fetched_at,
                    }),
                    source: super::saved_source(catalog, &path, member_page()),
                });
            }
            "pacs" => {
                for g in v["top_pacs"].as_array().into_iter().flatten() {
                    let Some(cid) = g["committee_id"].as_str() else { continue };
                    let url = g["filings"][0].as_str().or(g["fec_url"].as_str()).map(String::from).or_else(|| fec_page("committee", &g["committee_id"])).or_else(member_page);
                    out.push(super::Row {
                        key: format!("{id}/{cid}"),
                        fields: json!({ "bioguide": id, "cycle": v["cycle"], "name": g["name"], "committee_id": cid, "total": g["total"], "count": g["count"], "pacs_at_top": v["pacs_at_top"], "pacs_read": v["pacs_read"], "fetched_at": fetched_at }),
                        source: super::saved_source(catalog, &path, url),
                    });
                }
            }
            "employers" => {
                for g in v["top_employers"].as_array().into_iter().flatten() {
                    let Some(name) = g["name"].as_str() else { continue };
                    out.push(super::Row {
                        key: format!("{id}/{name}"),
                        fields: json!({ "bioguide": id, "cycle": v["cycle"], "name": name, "total": g["total"], "count": g["count"], "no_employer": g["no_employer"], "employers_read": v["employers_read"], "fetched_at": fetched_at }),
                        source: super::saved_source(catalog, &path, link("fec_employers").or_else(member_page)),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether a key of one's own is saved. The key itself never leaves this file.
pub fn has_key() -> bool {
    saved_key(&key_file()).is_some()
}

/// A bioguide id is one capital letter and six digits; anything else could be a path.
fn bioguide_ok(id: &str) -> Result<(), String> {
    let b = id.as_bytes();
    if b.len() == 7 && b[0].is_ascii_uppercase() && b[1..].iter().all(u8::is_ascii_digit) {
        Ok(())
    } else {
        Err(format!("{id:?} isn't a bioguide id"))
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `YYYY-MM-DD` for a Unix time (days to civil date, proleptic Gregorian).
fn date_of(secs: u64) -> String {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The FEC's two-year cycle a date falls in: named by its even year.
fn cycle_of(date: &str) -> u32 {
    let y: u32 = date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(2026);
    y + y % 2
}

/// The candidate id for the seat held now: `H` for the House, `S` for the Senate, in the
/// member's state. The file lists every id a person ever ran under (Durbin has a House one,
/// Krishnamoorthi a Senate one too); the last matching one is the newest.
fn pick_fec_id<'a>(ids: &'a [String], chamber: &str, state: &str) -> Option<&'a str> {
    let office = if chamber == "upper" || chamber == "us_senate" { 'S' } else { 'H' };
    let st = state.to_ascii_uppercase();
    ids.iter()
        .map(String::as_str)
        .rfind(|id| id.starts_with(office) && id.get(2..4) == Some(st.as_str()) && id.len() == 9 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// `{bioguide: {fec: [..], opensecrets, elected}}` from congress-legislators' file: `elected`
/// is the cycle of the election that began the term held now (terms start on January 3 after).
fn id_map(legislators: &Value) -> Value {
    let mut out = Map::new();
    for p in legislators.as_array().into_iter().flatten() {
        let id = &p["id"];
        if let Some(b) = id["bioguide"].as_str() {
            let term = p["terms"].as_array().and_then(|t| t.last()).cloned().unwrap_or(Value::Null);
            let elected = term["start"].as_str().and_then(|d| d.get(..4)).and_then(|y| y.parse::<u32>().ok()).map(|y| y - 1);
            out.insert(b.into(), json!({ "fec": id["fec"], "opensecrets": id["opensecrets"], "elected": elected }));
        }
    }
    Value::Object(out)
}

/// Which of the candidate's per-cycle totals to show, and why. The current cycle, unless the
/// member has raised little in it, under a tenth of their last race: then the cycle of their
/// last election (Durbin, retiring: $84K in 2026, millions for 2020). Term dates can't tell a
/// retiring member from one running, so the money decides. A new cycle with no reports yet
/// shows the one before.
fn pick_cycle(rows: &[Value], current: u32, elected: Option<u32>) -> Option<(usize, &'static str)> {
    let at = |c: u32| rows.iter().position(|r| r["cycle"].as_u64() == Some(c.into()));
    let raised = |i: usize| rows[i]["receipts"].as_f64().unwrap_or(0.0);
    let now = at(current).filter(|&i| raised(i) > 0.0);
    if let Some(e) = elected.filter(|&e| e < current)
        && let Some(i) = at(e).filter(|&i| raised(i) > 0.0)
        && now.is_none_or(|n| raised(n) < raised(i) / 10.0)
    {
        return Some((i, "last_election"));
    }
    if let Some(n) = now {
        return Some((n, "current"));
    }
    let before = at(current - 2).or_else(|| rows.iter().enumerate().filter(|(_, r)| r["cycle"].as_u64().is_some_and(|c| c < u64::from(current))).max_by_key(|(_, r)| r["cycle"].as_u64()).map(|(i, _)| i))?;
    Some((before, "previous"))
}

/// A committee id: `C` and eight digits.
fn committee_ok(id: &str) -> bool {
    id.len() == 9 && id.starts_with('C') && id[1..].bytes().all(|b| b.is_ascii_digit())
}

/// What an employer name says. Some say nothing (left out); some say the donor has no
/// employer (one folded line); the rest are firms.
#[derive(PartialEq, Debug)]
enum Says {
    Unknown,
    NoEmployer,
    Firm,
}

fn employer_kind(name: &str) -> Says {
    const UNKNOWN: &[&str] = &["", "NULL", "N/A", "NA", "INFORMATION REQUESTED", "INFORMATION REQUESTED PER BEST EFFORTS", "REQUESTED", "NOT PROVIDED", "UNKNOWN"];
    const NONE: &[&str] = &["NONE", "NOT EMPLOYED", "UNEMPLOYED", "SELF", "SELF EMPLOYED", "SELF-EMPLOYED", "RETIRED", "HOMEMAKER", "STUDENT", "DISABLED"];
    if UNKNOWN.contains(&name) {
        Says::Unknown
    } else if NONE.contains(&name) {
        Says::NoEmployer
    } else {
        Says::Firm
    }
}

/// The line that stands for every donor without an employer.
const NO_EMPLOYER: &str = "Retired, self-employed or not employed";

/// One firm under one name: "KIRKLAND & ELLIS LLP" and "KIRKLAND & ELLIS" add up.
fn employer_key(name: &str) -> String {
    let mut n = name.trim().to_ascii_uppercase().replace('.', "").replace(',', " ");
    for end in [" LLP", " LLC", " INC", " CORP", " CORPORATION", " CO", " LTD", " PC", " PLLC"] {
        let t = n.trim_end().to_string();
        n = t.strip_suffix(end).map(str::to_string).unwrap_or(t);
    }
    n.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The top employers from `schedule_a/by_employer` rows: names that say nothing left out,
/// retired / self-employed / not employed folded into one line, one firm's spellings added up.
fn top_employers(rows: &[Value]) -> Vec<Value> {
    let mut sums: Vec<(String, f64, u64)> = Vec::new();
    for r in rows {
        let key = employer_key(r["employer"].as_str().unwrap_or(""));
        let key = match employer_kind(&key) {
            Says::Unknown => continue,
            Says::NoEmployer => NO_EMPLOYER.to_string(),
            Says::Firm => key,
        };
        let (t, c) = (r["total"].as_f64().unwrap_or(0.0), r["count"].as_u64().unwrap_or(0));
        match sums.iter_mut().find(|s| s.0 == key) {
            Some(s) => (s.1, s.2) = (s.1 + t, s.2 + c),
            None => sums.push((key, t, c)),
        }
    }
    sums.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    sums.into_iter()
        .take(TOP)
        .map(|(name, total, count)| {
            let none = name == NO_EMPLOYER;
            json!({ "name": name, "total": total, "count": count, "no_employer": none })
        })
        .collect()
}

/// PACs that gave to the campaign: the principal committee's itemized receipts on FEC Form 3
/// line 11C ("other political committees"), the line its PAC total adds up, summed by giving
/// committee, largest first. Transfers from joint fundraisers (line 12) and conduits passing on
/// individuals' gifts (line 11A) are on other lines, so no names are matched. The candidate's
/// own committees are left out too, and memo lines (`memo_code` X), which only explain another
/// line. Also how many gave the largest sum: often many give the same legal maximum, and then
/// none is "the top".
fn top_pacs(rows: &[Value], own: &[String], com: &str, cycle: u32) -> (Vec<Value>, usize) {
    let mut givers: Vec<(&str, &str, f64, u64)> = Vec::new();
    for r in rows {
        let Some(id) = r["contributor_id"].as_str().filter(|c| committee_ok(c)) else { continue };
        if own.iter().any(|o| o == id) || r["memo_code"].as_str() == Some("X") {
            continue;
        }
        let amount = r["contribution_receipt_amount"].as_f64().unwrap_or(0.0);
        match givers.iter_mut().find(|g| g.0 == id) {
            Some(g) => (g.2, g.3) = (g.2 + amount, g.3 + 1),
            None => givers.push((id, r["contributor_name"].as_str().unwrap_or("").trim(), amount, 1)),
        }
    }
    givers.retain(|g| g.2 > 0.0);
    givers.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.1.cmp(b.1)));
    let at_top = givers.first().map_or(0, |top| givers.iter().filter(|g| g.2 == top.2).count());
    let list = givers
        .into_iter()
        .take(TOP)
        .map(|(id, name, total, count)| {
            json!({
                "name": name, "committee_id": id, "total": total, "count": count,
                "fec_url": format!("https://www.fec.gov/data/committee/{id}/"),
                "filings": [format!("https://www.fec.gov/data/receipts/?committee_id={com}&contributor_name={id}&two_year_transaction_period={cycle}")],
            })
        })
        .collect();
    (list, at_top)
}

/// The query for the page after `page` of a schedule A list sorted by amount (the FEC pages by
/// the last row's index and amount, not by page number), or None when every row is read. Both
/// values come back from the FEC as text and are checked before going in a URL.
fn next_page(page: &Value) -> Option<String> {
    let read = page["results"].as_array()?.len() as u64;
    let more = page["pagination"]["count"].as_u64().is_some_and(|n| read < n);
    let last = &page["pagination"]["last_indexes"];
    let index = last["last_index"].as_str().filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))?;
    let amount: f64 = last["last_contribution_receipt_amount"].as_str()?.parse().ok().filter(|a: &f64| a.is_finite())?;
    more.then(|| format!("&last_index={index}&last_contribution_receipt_amount={amount}"))
}

/// The saved answer, built from the API answers. Pure, so the tests cover it. `t` is the
/// chosen cycle's totals row; `why` says why that cycle (see `pick_cycle`).
#[allow(clippy::too_many_arguments)]
fn summary(bioguide: &str, cand: &str, opensecrets: Option<&str>, (cycle, why): (u32, &str), fetched: u64, t: &Value, committee: (&str, Option<&str>), own: &[String], employers: &Value, pacs: &Value) -> Value {
    let num = |k: &str| t[k].as_f64();
    let com_id = Some(committee.0).filter(|c| committee_ok(c)).unwrap_or("");
    let opensecrets = opensecrets.filter(|c| c.len() == 9 && c.starts_with('N') && c[1..].bytes().all(|b| b.is_ascii_digit()));
    let pac_rows = pacs["results"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let (pac_list, pacs_at_top) = top_pacs(pac_rows, own, com_id, cycle);
    let emp_rows = employers["results"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let fec = "https://www.fec.gov/data";
    let mut v = json!({
        "schema": 1,
        "shape": SHAPE,
        "bioguide": bioguide,
        "fec_candidate_id": cand,
        "committee": { "id": com_id, "name": committee.1, "fec_url": format!("{fec}/committee/{com_id}/?cycle={cycle}") },
        "own_committees": own,
        "cycle": cycle,
        "cycle_reason": why,
        "fetched_at": fetched,
        "fetched": date_of(fetched),
        "source": "OpenFEC API, api.open.fec.gov",
        "totals": {
            "receipts": num("receipts"),
            "individuals": num("individual_contributions"),
            "pacs": num("other_political_committee_contributions"),
            "parties": num("political_party_committee_contributions"),
            "candidate": num("candidate_contribution"),
            "coverage_start": t["coverage_start_date"].as_str().and_then(|d| d.get(..10)),
            "coverage_end": t["coverage_end_date"].as_str().and_then(|d| d.get(..10)),
            "last_report": t["last_report_type_full"],
        },
        "top_pacs": pac_list,
        "pacs_at_top": pacs_at_top,
        "pacs_read": { "rows": pac_rows.len(), "of": pacs["pagination"]["count"] },
        "top_employers": top_employers(emp_rows),
        "employers_read": { "rows": emp_rows.len(), "of": employers["pagination"]["count"] },
        "links": {
            "fec_candidate": format!("{fec}/candidate/{cand}/?cycle={cycle}&election_full=false"),
            "fec_pacs": format!("{fec}/receipts/?committee_id={com_id}&two_year_transaction_period={cycle}&line_number=F3-11C"),
            "fec_employers": format!("{fec}/receipts/individual-contributions/?committee_id={com_id}&two_year_transaction_period={cycle}"),
            "fec_individuals": format!("{fec}/receipts/individual-contributions/?committee_id={com_id}&two_year_transaction_period={cycle}"),
            "opensecrets": opensecrets.map(|c| format!("https://www.opensecrets.org/members-of-congress/summary?cid={c}")),
        },
    });
    keep_known_links(&mut v);
    v
}

/// A saved file younger than a week, or any saved file when `stale_ok`.
fn read_saved(file: &Path, stale_ok: bool) -> Option<Value> {
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let age = now_secs().saturating_sub(v["fetched_at"].as_u64()?);
    keep_known_links(&mut v);
    (v["schema"] == 1 && (stale_ok || (age < KEEP.as_secs() && v["shape"].as_u64().unwrap_or(1) >= SHAPE))).then_some(v)
}

/// Whether a link goes to the FEC or OpenSecrets over https: the only sites a Money row opens.
fn known_link(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next());
    matches!(host, Some("www.fec.gov" | "docquery.fec.gov" | "www.opensecrets.org"))
}

/// Every link in a saved answer that isn't `known_link` taken out (null, or dropped from a
/// list), on write and again on read, so an edited `donors/*.json` can't send a click elsewhere.
/// The link fields: `links.*`, `committee.fec_url`, and each giver's `fec_url` and `filings`.
fn keep_known_links(v: &mut Value) {
    let check = |x: &mut Value| {
        if x.as_str().is_some_and(|u| !known_link(u)) || !(x.is_string() || x.is_null()) {
            *x = Value::Null;
        }
    };
    if let Some(links) = v["links"].as_object_mut() {
        links.values_mut().for_each(check);
    }
    if v["committee"].is_object() {
        check(&mut v["committee"]["fec_url"]);
    }
    if let Some(givers) = v["top_pacs"].as_array_mut() {
        for g in givers.iter_mut().filter(|g| g.is_object()) {
            check(&mut g["fec_url"]);
            let kept: Vec<Value> = g["filings"].as_array().map(|f| f.iter().filter(|u| u.as_str().is_some_and(known_link)).cloned().collect()).unwrap_or_default();
            g["filings"] = json!(kept);
        }
    }
}

fn save(file: &Path, v: &Value) -> Result<(), String> {
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_extension(format!("json.{}-{n}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// `text` with the key taken out, for anything that is logged or shown.
fn redact(text: &str, key: &str) -> String {
    if key.is_empty() { text.to_string() } else { text.replace(key, "[key]") }
}

/// `text` with the saved FEC key taken out, if one is saved: everything the web view sends a
/// browser goes through this (web.rs), whatever command it came from.
pub(crate) fn redact_saved_key(text: &str) -> String {
    match saved_key(&key_file()) {
        Some(k) => redact(text, &k),
        None => text.to_string(),
    }
}

/// One OpenFEC call. The key goes in a header, so it is never part of a URL an error repeats;
/// errors are also given without their URL and with the key taken out.
async fn get(client: &reqwest::Client, url: &str, key: &str) -> Result<Value, String> {
    let r = client.get(url).header("X-Api-Key", key).send().await.map_err(|e| redact(&format!("couldn't reach the FEC: {}", e.without_url()), key))?;
    match r.status().as_u16() {
        200 => r.json().await.map_err(|e| redact(&format!("the FEC's answer wasn't JSON: {}", e.without_url()), key)),
        429 => {
            // How long the FEC asks us to wait (the shared demo key: often hours, not one).
            let secs = r.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
            RETRY_AFTER.store(secs.unwrap_or(3600), std::sync::atomic::Ordering::Relaxed);
            Err(LIMIT.into())
        }
        403 => Err("The FEC refused the API key saved in Settings.".into()),
        s => Err(format!("the FEC answered {s}")),
    }
}

fn client() -> Result<reqwest::Client, String> {
    // reqwest is built without a TLS provider of its own (as for the updater): use ring.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
        .user_agent("govbot-desktop")
        .timeout(Duration::from_secs(30))
        // The key rides in a header: a redirect must not carry it to another host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

async fn fec_ids(client: &reqwest::Client, dir: &Path) -> Result<Value, String> {
    let file = dir.join("fec-ids.json");
    if let Some(v) = read_saved(&file, false) {
        return Ok(v);
    }
    let fresh = async {
        let r = client.get(LEGISLATORS).send().await.map_err(|e| e.to_string())?;
        let list: Value = r.error_for_status().map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
        Ok::<_, String>(json!({ "schema": 1, "shape": SHAPE, "fetched_at": now_secs(), "source": LEGISLATORS, "ids": id_map(&list) }))
    };
    match fresh.await {
        Ok(v) => {
            save(&file, &v)?;
            Ok(v)
        }
        Err(e) => read_saved(&file, true).ok_or(format!("couldn't get the FEC ids of members of Congress: {e}")),
    }
}

/// One member's money, fetched and saved. 3 FEC calls, 4 the first time (the committees).
async fn fetch(bioguide: &str, chamber: &str, state: &str, key: &str) -> Result<Value, String> {
    let dir = donors_dir();
    let file = dir.join(format!("{bioguide}.json"));
    let client = client()?;
    let ids = fec_ids(&client, &dir).await?;
    let entry = &ids["ids"][bioguide];
    let list: Vec<String> = entry["fec"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let cand = pick_fec_id(&list, chamber, state).ok_or(format!("no FEC candidate id for {bioguide}"))?;
    let fetched = now_secs();
    let current = cycle_of(&date_of(fetched));
    let totals = get(&client, &format!("{API}/candidate/{cand}/totals/?election_full=false&sort=-cycle&per_page=20"), key).await?;
    let rows = totals["results"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let year = |k: &str| entry[k].as_u64().and_then(|y| u32::try_from(y).ok());
    let (i, why) = pick_cycle(rows, current, year("elected")).ok_or(format!("the FEC has no reports for {cand}"))?;
    let t = &rows[i];
    let cycle = t["cycle"].as_u64().and_then(|c| u32::try_from(c).ok()).unwrap_or(current);
    // The candidate's committees: saved from the last fetch, else one call.
    let before = read_saved(&file, true).filter(|v| v["fec_candidate_id"] == cand && v["own_committees"].as_array().is_some_and(|o| !o.is_empty()));
    let (saved_com, saved_name, own) = match before {
        Some(v) => (
            v["committee"]["id"].as_str().unwrap_or("").to_string(),
            v["committee"]["name"].as_str().map(String::from),
            v["own_committees"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect::<Vec<_>>(),
        ),
        None => {
            let coms = get(&client, &format!("{API}/candidate/{cand}/committees/?per_page=50"), key).await?;
            let all = coms["results"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let principal = all.iter().find(|c| c["designation"] == "P").cloned().unwrap_or(Value::Null);
            let own = all.iter().filter_map(|c| c["committee_id"].as_str().filter(|c| committee_ok(c)).map(String::from)).collect();
            (principal["committee_id"].as_str().unwrap_or("").to_string(), principal["name"].as_str().map(String::from), own)
        }
    };
    // The cycle's own totals name its principal committee; the list is the fallback.
    let (com, name) = match t["committee_id"].as_str().filter(|c| committee_ok(c)) {
        Some(c) => (c.to_string(), t["committee_name"].as_str().map(String::from).or(saved_name)),
        None => (saved_com, saved_name),
    };
    if !committee_ok(&com) {
        return Err(format!("the FEC lists no campaign committee for {cand}"));
    }
    let employers = get(&client, &format!("{API}/schedules/schedule_a/by_employer/?committee_id={com}&cycle={cycle}&sort=-total&per_page={EMPLOYER_ROWS}"), key).await?;
    let pacs_url = format!("{API}/schedules/schedule_a/?committee_id={com}&two_year_transaction_period={cycle}&line_number=F3-11C&sort=-contribution_receipt_amount&per_page={PAC_ROWS}");
    let mut pacs = get(&client, &pacs_url, key).await?;
    let pages = if key == "DEMO_KEY" { 1 } else { PAC_PAGES };
    for _ in 1..pages {
        let Some(more) = next_page(&pacs) else { break };
        // A later page that fails (the limit, mostly) leaves the gifts read so far: pacs_read says how many.
        let Ok(page) = get(&client, &format!("{pacs_url}{more}"), key).await else { break };
        let rows = page["results"].as_array().cloned().unwrap_or_default();
        if let Some(r) = pacs["results"].as_array_mut() {
            r.extend(rows);
        }
        pacs["pagination"]["last_indexes"] = page["pagination"]["last_indexes"].clone();
    }
    let mut v = summary(bioguide, cand, entry["opensecrets"].as_str(), (cycle, why), fetched, t, (&com, name.as_deref()), &own, &employers, &pacs);
    v["current_cycle"] = json!(current);
    v["current_receipts"] = json!(rows.iter().find(|r| r["cycle"].as_u64() == Some(current.into())).and_then(|r| r["receipts"].as_f64()));
    save(&file, &v)?;
    Ok(v)
}

fn limit_file() -> PathBuf {
    donors_dir().join("limit.json")
}

/// When the FEC may be asked again, if its hourly limit was hit within the hour.
fn limited_until(file: &Path) -> Option<u64> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    v["until"].as_u64().filter(|&u| u > now_secs())
}

/// The FEC's last `Retry-After`, in seconds (an hour when it gave none).
static RETRY_AFTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(3600);

/// The limit was hit: no FEC calls until the FEC said to try again (an hour if it didn't say).
fn hit_limit(file: &Path) -> u64 {
    let wait = RETRY_AFTER.load(std::sync::atomic::Ordering::Relaxed).clamp(60, 24 * 3600);
    let until = now_secs() + wait;
    let _ = save(file, &json!({ "until": until }));
    until
}

fn key_file() -> PathBuf {
    home().join(".govbot").join("fec-key")
}

/// An api.data.gov key is 40 letters and digits; allow a little room either way.
fn key_ok(key: &str) -> bool {
    (20..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn saved_key(file: &Path) -> Option<String> {
    let k = std::fs::read_to_string(file).ok()?.trim().to_string();
    key_ok(&k).then_some(k)
}

fn save_key(file: &Path, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if !key_ok(key) {
        return Err("That doesn't look like an api.data.gov key (40 letters and digits).".into());
    }
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(file).map_err(|e| e.to_string())?;
    // `mode` applies only when the file is new: a key file that was there already (copied in,
    // or made by hand) is closed to others too, before the key goes in.
    #[cfg(unix)]
    f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut f, key.as_bytes()).map_err(|e| e.to_string())
}

/// Whether a key of one's own is saved (the key itself never goes back to the window).
#[tauri::command]
pub async fn fec_key_status() -> bool {
    blocking(|| saved_key(&key_file()).is_some()).await
}

/// Save a key of one's own for the FEC; an empty one goes back to the demo key.
#[tauri::command]
pub async fn fec_key_set(key: String) -> Result<(), String> {
    blocking(move || {
        save_key(&key_file(), &key)?;
        // The limit was the old key's (or the shared demo key's): a new key may ask at once.
        let _ = std::fs::remove_file(limit_file());
        Ok(())
    })
    .await
}

/// The answer when there is no money to show: the reason in plain words, and the member's
/// OpenSecrets page when the id file knows it, so the row still has somewhere to send people.
fn unavailable(bioguide: &str, error: &str, ids: Option<Value>) -> Value {
    let limited = error == LIMIT;
    let crp = ids.as_ref().and_then(|v| v["ids"][bioguide]["opensecrets"].as_str().map(String::from));
    json!({
        "schema": 1,
        "bioguide": bioguide,
        "unavailable": if limited { LIMIT } else if error == OFF { OFF } else { "Couldn't get FEC data right now. Try again later." },
        "limited": limited,
        "retry_at": if limited { limited_until(&limit_file()) } else { None },
        "error": error,
        "links": { "opensecrets": crp.map(|c| format!("https://www.opensecrets.org/members-of-congress/summary?cid={c}")) },
    })
}

fn fec_job(key: String, title: &str) -> Spec {
    Spec { kind: "fec", key, title: title.into(), tab: "home", journey_id: None, steps: vec!["Reading FEC filings"], retry: None }
}

/// A member's money, as `donors/<bioguide>.json` holds it. A saved answer under a week old is
/// used as is unless `refresh`; when the FEC can't be reached (or its limit was hit), an older
/// saved answer is returned with `"stale"` set to the reason; with none saved, an
/// `"unavailable"` answer (never an error, so the row stays calm on a stage).
/// `saved_only` never calls the FEC: the saved answer of any age, else null.
#[tauri::command]
pub async fn donors(app: Host, bioguide: String, chamber: String, state: String, refresh: bool, saved_only: Option<bool>) -> Result<Value, String> {
    bioguide_ok(&bioguide)?;
    match blocking(|| super::reads(&[super::FOR_YOU], super::DONORS)).await {
        Err(super::Refused::Off) => return Ok(if saved_only == Some(true) { Value::Null } else { unavailable(&bioguide, OFF, None) }),
        Err(e) => return Err(e.to_string()),
        Ok(()) => {}
    }
    let file = donors_dir().join(format!("{bioguide}.json"));
    let saved = file.clone();
    if saved_only == Some(true) {
        return Ok(blocking(move || read_saved(&saved, true)).await.unwrap_or(Value::Null));
    }
    if !refresh && let Some(v) = blocking(move || read_saved(&saved, false)).await {
        return Ok(v);
    }
    let key = blocking(|| saved_key(&key_file())).await.unwrap_or_else(|| "DEMO_KEY".into());
    let (id, k) = (bioguide.clone(), key.clone());
    let got = if limited_until(&limit_file()).is_some() {
        Err(LIMIT.to_string())
    } else {
        blocking(move || {
            jobs::run(&app, fec_job(format!("fec:{id}"), "Campaign money from the FEC"), |_| {
                tauri::async_runtime::block_on(fetch(&id, &chamber, &state, &k)).map(|v| v.to_string()).map_err(|e| redact(&e, &k))
            })
        })
        .await
    };
    match got.and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())) {
        Ok(v) => Ok(v),
        Err(e) => {
            let e = redact(&e, &key);
            if e == LIMIT && limited_until(&limit_file()).is_none() {
                hit_limit(&limit_file());
            }
            connect::log("app", "donors_failed", json!({ "bioguide": bioguide, "error": e }));
            match read_saved(&file, true) {
                Some(mut v) => {
                    v["stale"] = json!(e);
                    Ok(v)
                }
                None => Ok(unavailable(&bioguide, &e, read_saved(&donors_dir().join("fec-ids.json"), true))),
            }
        }
    }
}

#[derive(serde::Deserialize)]
pub struct Member {
    bioguide: String,
    chamber: String,
    state: String,
}

/// Fetch every member here whose saved answer is missing, over a week old or of an older
/// shape, one after another as one `fec` job. Home calls it once the person's politicians are
/// known. On the FEC's limit it stops, keeps what it fetched, and answers with `limited_until`
/// (the next try is up to the window). Answers `{fetched, failed, limited_until}`.
#[tauri::command]
pub async fn donors_all(app: Host, members: Vec<Member>) -> Result<Value, String> {
    for m in &members {
        bioguide_ok(&m.bioguide)?;
    }
    match blocking(|| super::reads(&[super::FOR_YOU], super::DONORS)).await {
        Err(super::Refused::Off) => return Ok(json!({ "fetched": 0, "failed": [], "limited_until": null })),
        Err(e) => return Err(e.to_string()),
        Ok(()) => {}
    }
    let todo: Vec<Member> = members.into_iter().filter(|m| read_saved(&donors_dir().join(format!("{}.json", m.bioguide)), false).is_none()).collect();
    if todo.is_empty() {
        return Ok(json!({ "fetched": 0, "failed": [], "limited_until": null }));
    }
    if let Some(u) = limited_until(&limit_file()) {
        return Ok(json!({ "fetched": 0, "failed": [], "limited_until": u }));
    }
    let key = blocking(|| saved_key(&key_file())).await.unwrap_or_else(|| "DEMO_KEY".into());
    let text = blocking(move || members_job(&app, todo, key)).await?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// Every saved member fetched again, as the `fec-donors` catalog's Update: one `fec` job. The
/// member's seat comes from their saved candidate id (`H`/`S`, then the state).
pub(crate) fn refresh_saved_job(app: &Host) -> Result<String, String> {
    let members: Vec<Member> = saved_in(&donors_dir())
        .members
        .iter()
        .filter_map(|(id, v, _)| {
            let cand = v["fec_candidate_id"].as_str()?;
            let chamber = match cand.get(..1)? { "S" => "upper", "H" => "lower", _ => return None };
            Some(Member { bioguide: id.clone(), chamber: chamber.into(), state: cand.get(2..4)?.to_ascii_lowercase() })
        })
        .collect();
    if members.is_empty() {
        return Ok("Nothing saved to update yet. Home fetches your politicians' campaign money.".into());
    }
    if let Some(u) = limited_until(&limit_file()) {
        return Err(format!("{LIMIT} (after {})", date_of(u)));
    }
    let key = saved_key(&key_file()).unwrap_or_else(|| "DEMO_KEY".into());
    let text = members_job(app, members, key)?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    match v["limited_until"].as_u64() {
        Some(_) => Err(format!("Updated {} before the FEC's limit. {LIMIT}", v["fetched"])),
        None => Ok(format!("Updated {} {}", v["fetched"], if v["fetched"] == 1 { "member" } else { "members" })),
    }
}

/// Fetch these members one after another as one `fec` job. Errors are logged and kept, with the
/// key taken out; on the FEC's limit it stops. Answers `{fetched, failed, limited_until}` as text.
fn members_job(app: &Host, todo: Vec<Member>, key: String) -> Result<String, String> {
    let ids: Vec<String> = todo.iter().map(|m| m.bioguide.clone()).collect();
    jobs::run(app, fec_job(format!("fec:{}", ids.join(",")), "Campaign money from the FEC"), |ctx| {
            let (mut fetched, mut failed, mut limited) = (0, Vec::new(), None);
            for (i, m) in todo.iter().enumerate() {
                if ctx.cancelled() {
                    break;
                }
                ctx.line(&format!("Reading FEC filings: {}/{} members", i + 1, todo.len()));
                match tauri::async_runtime::block_on(fetch(&m.bioguide, &m.chamber, &m.state, &key)) {
                    Ok(_) => fetched += 1,
                    Err(e) if e == LIMIT => {
                        limited = Some(hit_limit(&limit_file()));
                        break;
                    }
                    Err(e) => {
                        let e = redact(&e, &key);
                        connect::log("app", "donors_failed", json!({ "bioguide": m.bioguide, "error": e }));
                        failed.push(json!({ "bioguide": m.bioguide, "error": e }));
                    }
                }
            }
            Ok(json!({ "fetched": fetched, "failed": failed, "limited_until": limited }).to_string())
        })
        .map_err(|e| redact(&e, &key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bioguide_id_is_a_letter_and_six_digits() {
        assert!(bioguide_ok("K000391").is_ok());
        for bad in ["", "k000391", "K00039", "K0003911", "../x", "K00039a", "KK00391"] {
            assert!(bioguide_ok(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn dates_and_cycles() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(1_765_584_000), "2025-12-13");
        assert_eq!(date_of(951_782_400), "2000-02-29");
        assert_eq!(cycle_of("2025-12-13"), 2026);
        assert_eq!(cycle_of("2026-12-12"), 2026);
        assert_eq!(cycle_of("2027-01-02"), 2028);
    }

    #[test]
    fn the_id_for_the_seat_held_now() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let raja = s(&["H6IL08147", "S6IL00482"]);
        assert_eq!(pick_fec_id(&raja, "lower", "il"), Some("H6IL08147"));
        assert_eq!(pick_fec_id(&raja, "upper", "IL"), Some("S6IL00482"));
        let durbin = s(&["S6IL00151", "H2IL20026"]);
        assert_eq!(pick_fec_id(&durbin, "us_senate", "il"), Some("S6IL00151"));
        assert_eq!(pick_fec_id(&s(&["H8CA01109", "H0IL05096"]), "lower", "il"), Some("H0IL05096"), "the member's own state");
        assert_eq!(pick_fec_id(&s(&["S6IL00151"]), "lower", "il"), None);
        assert_eq!(pick_fec_id(&[], "lower", "il"), None);
    }

    #[test]
    fn ids_by_bioguide() {
        let list = json!([
            {"id": {"bioguide": "K000391", "fec": ["H6IL08147"], "opensecrets": "N00033240"}, "terms": [{"start": "2023-01-03"}, {"start": "2025-01-03", "end": "2027-01-03"}]},
            {"id": {"bioguide": "X000001"}},
            {"name": "no id"}
        ]);
        let m = id_map(&list);
        assert_eq!(m["K000391"]["fec"][0], "H6IL08147");
        assert_eq!(m["K000391"]["opensecrets"], "N00033240");
        assert_eq!(m["K000391"]["elected"], 2024);
        assert!(m["X000001"]["elected"].is_null());
        assert!(m["X000001"]["fec"].is_null());
        assert_eq!(m.as_object().unwrap().len(), 2);
    }

    #[test]
    fn employers_drop_unknown_fold_no_employer_and_add_up_one_firm() {
        let rows: Vec<Value> = serde_json::from_value(json!([
            {"employer": "NOT EMPLOYED", "total": 677791.0, "count": 738},
            {"employer": "SELF EMPLOYED", "total": 386730.0, "count": 184},
            {"employer": "KIRKLAND & ELLIS", "total": 127500.0, "count": 42},
            {"employer": "RETIRED", "total": 65700.0, "count": 26},
            {"employer": "KIRKLAND & ELLIS LLP", "total": 43625.0, "count": 23},
            {"employer": "Northwestern University", "total": 15500.0, "count": 9},
            {"employer": "SIDLEY AUSTIN, L.L.P.", "total": 13200.0, "count": 4},
            {"employer": "ABBVIE", "total": 9000.0, "count": 3},
            {"employer": "BOEING", "total": 8000.0, "count": 2},
            {"employer": null, "total": 5.0, "count": 1},
            {"employer": "NULL", "total": 10070.0, "count": 9},
            {"employer": "INFORMATION REQUESTED", "total": 99999999.0, "count": 9}
        ]))
        .unwrap();
        let top = top_employers(&rows);
        assert_eq!(top.len(), 5, "{top:?}");
        assert_eq!(top[0], json!({"name": NO_EMPLOYER, "total": 1130221.0, "count": 948, "no_employer": true}));
        assert_eq!(top[1], json!({"name": "KIRKLAND & ELLIS", "total": 171125.0, "count": 65, "no_employer": false}));
        assert_eq!(top[2]["name"], "NORTHWESTERN UNIVERSITY");
        assert_eq!(top[3]["name"], "SIDLEY AUSTIN");
        let text = json!(top).to_string();
        assert!(!text.contains("NULL") && !text.contains("REQUESTED"), "names that say nothing are left out");
    }

    #[test]
    fn givers_are_committees_without_the_candidates_own() {
        let rows: Vec<Value> = serde_json::from_value(json!([
            {"contributor_id": "C00000059", "contributor_name": "HALLMARK CARDS PAC", "contribution_receipt_amount": 3000.0},
            {"contributor_id": "C00999999", "contributor_name": "DUCKWORTH VICTORY FUND", "contribution_receipt_amount": 900000.0},
            {"contributor_id": "C00030718", "contributor_name": "REALTORS PAC", "contribution_receipt_amount": 3500.0},
            {"contributor_id": "C00000059", "contributor_name": "HALLMARK CARDS PAC", "contribution_receipt_amount": 2000.0},
            {"contributor_id": "C00030718", "contributor_name": "REALTORS PAC", "contribution_receipt_amount": 3500.0, "memo_code": "X"},
            {"contributor_id": "../x", "contributor_name": "BAD", "contribution_receipt_amount": 1.0e9},
            {"contributor_id": null, "contributor_name": "NO ID", "contribution_receipt_amount": 1.0e6},
            {"contributor_id": "C00000001", "contributor_name": "NOTHING", "contribution_receipt_amount": 0.0}
        ]))
        .unwrap();
        let own = vec!["C00575092".to_string(), "C00999999".to_string()];
        let (top, at_top) = top_pacs(&rows, &own, "C00575092", 2026);
        assert_eq!(top.len(), 2, "{top:?}");
        assert_eq!(at_top, 1);
        assert_eq!(top[0]["name"], "HALLMARK CARDS PAC");
        assert_eq!((top[0]["total"].as_f64(), top[0]["count"].as_u64()), (Some(5000.0), Some(2)), "a committee's gifts add up");
        assert_eq!(top[1]["total"], 3500.0, "a memo line doesn't count twice");
        assert_eq!(top[0]["fec_url"], "https://www.fec.gov/data/committee/C00000059/");
        assert_eq!(top[0]["filings"][0], "https://www.fec.gov/data/receipts/?committee_id=C00575092&contributor_name=C00000059&two_year_transaction_period=2026");
        let tied: Vec<Value> = (0..12).map(|i| json!({"contributor_name": format!("PAC {i:02}"), "contributor_id": format!("C{i:08}"), "contribution_receipt_amount": 5000.0})).collect();
        let (list, at_top) = top_pacs(&tied, &[], "C00575092", 2026);
        assert_eq!((list.len(), at_top), (5, 12), "ties are counted past the five kept");
    }

    #[test]
    fn links_go_only_to_the_fec_and_opensecrets() {
        assert!(known_link("https://www.fec.gov/data/committee/C00574889/"));
        assert!(known_link("https://docquery.fec.gov/cgi-bin/x"));
        assert!(known_link("https://www.opensecrets.org/members-of-congress/summary?cid=N00004884"));
        for bad in ["http://www.fec.gov/", "https://www.fec.gov.evil.example/", "https://www.fec.gov@evil.example/", "https://evil.example/?www.fec.gov", "javascript:alert(1)", "https://www.fec.gov:8443/"] {
            assert!(!known_link(bad), "{bad}");
        }
        let dir = std::env::temp_dir().join(format!("govbot-donors-links-{}", std::process::id()));
        let file = dir.join("X000001.json");
        let edited = json!({"schema": 1, "shape": SHAPE, "fetched_at": now_secs(), "committee": {"fec_url": "https://evil.example/"},
            "links": {"fec_pacs": "https://www.fec.gov/data/receipts/", "opensecrets": "javascript:alert(1)"},
            "top_pacs": [{"name": "PAC", "fec_url": "https://www.fec.gov/data/committee/C00000059/", "filings": ["https://evil.example/f", "https://www.fec.gov/data/receipts/?x"]}]});
        save(&file, &edited).unwrap();
        let v = read_saved(&file, false).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(v["committee"]["fec_url"].is_null());
        assert!(v["links"]["opensecrets"].is_null());
        assert_eq!(v["links"]["fec_pacs"], "https://www.fec.gov/data/receipts/");
        assert_eq!(v["top_pacs"][0]["filings"], json!(["https://www.fec.gov/data/receipts/?x"]));
        assert_eq!(v["top_pacs"][0]["name"], "PAC", "text is kept");
    }

    #[test]
    fn pac_gifts_are_read_past_the_first_page() {
        let rows = |n: usize| (0..n).map(|_| json!({})).collect::<Vec<_>>();
        let page = |n: usize, count: u64, index: &str, amount: &str| json!({"results": rows(n), "pagination": {"count": count, "last_indexes": {"last_index": index, "last_contribution_receipt_amount": amount}}});
        // Duckworth: 102 gifts, 100 read.
        assert_eq!(next_page(&page(100, 102, "4092620251292399315", "500.00")).as_deref(), Some("&last_index=4092620251292399315&last_contribution_receipt_amount=500"));
        assert_eq!(next_page(&page(102, 102, "1", "500.00")), None, "all read");
        assert_eq!(next_page(&page(100, 102, "1&api_key=x", "500")), None, "only digits go in the URL");
        assert_eq!(next_page(&page(100, 102, "1", "NaN")), None);
        assert_eq!(next_page(&json!({"results": rows(100), "pagination": {"count": 102}})), None, "no index, no next page");
    }

    #[test]
    fn the_cycle_is_the_last_race_when_this_one_is_quiet() {
        let rows = |v: &[(u64, f64)]| v.iter().map(|(c, r)| json!({"cycle": c, "receipts": r})).collect::<Vec<_>>();
        // Durbin: elected 2020, retiring: 2026 holds $84K.
        let durbin = rows(&[(2026, 84_000.0), (2024, 300_000.0), (2022, 500_000.0), (2020, 11_000_000.0)]);
        assert_eq!(pick_cycle(&durbin, 2026, Some(2020)), Some((3, "last_election")));
        assert_eq!(pick_cycle(&durbin, 2026, None), Some((0, "current")), "no term dates: this cycle");
        // Duckworth: elected 2022, raising: this cycle.
        let duck = rows(&[(2026, 6_100_000.0), (2024, 3_000_000.0), (2022, 20_000_000.0)]);
        assert_eq!(pick_cycle(&duck, 2026, Some(2022)), Some((0, "current")));
        // A House member elected last cycle is in their race now.
        assert_eq!(pick_cycle(&rows(&[(2026, 900_000.0), (2024, 2_000_000.0)]), 2026, Some(2024)), Some((0, "current")));
        // A new cycle with nothing filed yet: the one before.
        let early = rows(&[(2028, 0.0), (2026, 6_100_000.0)]);
        assert_eq!(pick_cycle(&early, 2028, None), Some((1, "previous")));
        assert_eq!(pick_cycle(&early, 2028, Some(2026)), Some((1, "last_election")), "2026 was their race");
        assert_eq!(pick_cycle(&[], 2026, None), None);
    }

    #[test]
    fn the_saved_answer_has_totals_links_and_no_people() {
        let t = json!({"cycle": 2026, "receipts": 3916222.12, "individual_contributions": 3163235.47, "other_political_committee_contributions": 366600.0, "political_party_committee_contributions": 0.0, "candidate_contribution": 0.0, "coverage_start_date": "2025-01-01T00:00:00", "coverage_end_date": "2026-09-30T00:00:00", "last_report_type_full": "OCTOBER QUARTERLY"});
        let employers = json!({"pagination": {"count": 102}, "results": [{"employer": "KIRKLAND & ELLIS", "total": 127500.0, "count": 42}]});
        let pacs = json!({"pagination": {"count": 121}, "results": [{"contributor_name": "HALLPAC", "contributor_id": "C00000059", "contribution_receipt_amount": 5000.0, "contributor_first_name": "JANE", "contributor_street_1": "1 MAIN ST", "contributor_zip": "60602", "contributor_occupation": "LAWYER"}]});
        let own = vec!["C00575092".to_string()];
        let v = summary("K000391", "H6IL08147", Some("N00033240"), (2026, "current"), 1_765_584_000, &t, ("C00575092", Some("FRIENDS OF RAJA FOR CONGRESS")), &own, &employers, &pacs);
        assert_eq!(v["fetched"], "2025-12-13");
        assert_eq!(v["shape"], SHAPE);
        assert_eq!(v["cycle_reason"], "current");
        assert_eq!(v["totals"]["pacs"], 366600.0);
        assert_eq!(v["totals"]["coverage_end"], "2026-09-30");
        assert_eq!(v["pacs_read"], json!({"rows": 1, "of": 121}));
        assert_eq!(v["employers_read"], json!({"rows": 1, "of": 102}));
        assert_eq!(v["pacs_at_top"], 1);
        assert_eq!(v["committee"]["fec_url"], "https://www.fec.gov/data/committee/C00575092/?cycle=2026");
        assert_eq!(v["links"]["opensecrets"], "https://www.opensecrets.org/members-of-congress/summary?cid=N00033240");
        assert!(v["links"]["fec_individuals"].as_str().unwrap().contains("committee_id=C00575092"));
        let text = v.to_string();
        for person in ["JANE", "MAIN ST", "60602", "LAWYER", "\"contributor_"] {
            assert!(!text.contains(person), "{person}");
        }
        let none = summary("K000391", "H6IL08147", None, (2026, "current"), 0, &json!({}), ("bad", None), &[], &json!({}), &json!({}));
        assert!(none["links"]["opensecrets"].is_null());
        assert_eq!(none["committee"]["id"], "");
        assert_eq!(none["top_pacs"], json!([]));
    }

    #[test]
    fn the_limit_holds_off_calls_for_an_hour() {
        let d = std::env::temp_dir().join(format!("govbot-fec-limit-{}", std::process::id()));
        let f = d.join("limit.json");
        assert_eq!(limited_until(&f), None);
        let until = hit_limit(&f);
        assert!(until >= now_secs() + 3599);
        assert_eq!(limited_until(&f), Some(until));
        save(&f, &json!({"until": now_secs() - 1})).unwrap();
        assert_eq!(limited_until(&f), None, "an hour later the FEC may be asked again");
        RETRY_AFTER.store(21_601, std::sync::atomic::Ordering::Relaxed);
        assert!(hit_limit(&f) >= now_secs() + 21_600, "the FEC's Retry-After (six hours on the demo key here)");
        RETRY_AFTER.store(3600, std::sync::atomic::Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Save members' money before a demo, in the app's workspace, so the stage needs no FEC
    /// calls (the shared demo key may allow only 10, 3 or 4 per member):
    /// `GOVBOT_DONORS="D000563:upper:il,D000096:lower:il" cargo test --lib prefetch -- --ignored`
    /// (uses the key saved in Settings, if any).
    #[test]
    #[ignore]
    fn prefetch() {
        let list = std::env::var("GOVBOT_DONORS").expect("GOVBOT_DONORS=bioguide:chamber:state,...");
        for m in list.split(',') {
            let [b, c, st] = m.split(':').collect::<Vec<_>>()[..] else { panic!("{m}: bioguide:chamber:state") };
            let key = saved_key(&key_file()).unwrap_or_else(|| "DEMO_KEY".into());
            let v = tauri::async_runtime::block_on(fetch(b, c, st, &key)).map_err(|e| redact(&e, &key)).unwrap();
            println!("{b}: {} raised, saved {}", v["totals"]["receipts"], v["fetched"]);
        }
    }

    #[test]
    fn the_key_is_never_in_a_url_or_an_error() {
        let key = "abcdEFGH1234abcdEFGH1234abcdEFGH1234abcd";
        let src = include_str!("donors.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        assert!(!code.contains(&format!("{}=", "api_key")), "the key goes in the X-Api-Key header");
        let e = format!("couldn't reach the FEC: error sending request for url (https://x/?api_key={key})");
        assert!(!redact(&e, key).contains(key));
        assert_eq!(redact("plain", ""), "plain");
    }

    #[test]
    fn a_saved_key_is_checked_and_can_be_removed() {
        let d = std::env::temp_dir().join(format!("govbot-fec-key-{}", std::process::id()));
        let f = d.join("fec-key");
        let key = "abcdEFGH1234abcdEFGH1234abcdEFGH1234abcd";
        assert_eq!(saved_key(&f), None);
        save_key(&f, &format!(" {key}\n")).unwrap();
        assert_eq!(saved_key(&f).as_deref(), Some(key));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
            save_key(&f, key).unwrap();
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600, "an existing file is closed too");
        }
        for bad in ["short", "has space in it 1234567890abcdefghij", "../../../../../etc/passwd/aaaaaaaa", &"a".repeat(65)] {
            assert!(save_key(&f, bad).is_err(), "{bad}");
        }
        assert_eq!(saved_key(&f).as_deref(), Some(key), "a bad key leaves the saved one");
        save_key(&f, "").unwrap();
        assert_eq!(saved_key(&f), None);
        save_key(&f, "").unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Even when the FEC's answer repeats the key (as an api_key in a link, say), the saved file
    /// and the catalog's rows never hold it: only chosen fields are kept.
    #[test]
    fn the_key_never_reaches_a_saved_file_or_a_catalog_row() {
        let key = "abcdEFGH1234abcdEFGH1234abcdEFGH1234abcd";
        let echo = format!("https://api.open.fec.gov/v1/x/?api_key={key}");
        let t = json!({"cycle": 2026, "receipts": 10.0, "committee_id": "C00575092", "api_key": key, "pdf_url": echo});
        let employers = json!({"api_version": "1.0", "pagination": {"count": 1, "url": echo}, "results": [{"employer": "ACME", "total": 5.0, "count": 1, "link": echo}]});
        let pacs = json!({"pagination": {"count": 1, "last_indexes": {"api_key": key}}, "results": [{"contributor_id": "C00000059", "contributor_name": "PAC", "contribution_receipt_amount": 5.0, "pdf_url": echo}]});
        let v = summary("K000391", "H6IL08147", None, (2026, "current"), now_secs(), &t, ("C00575092", Some("FRIENDS")), &[], &employers, &pacs);
        let ws = std::env::temp_dir().join(format!("govbot-donors-key-{}", std::process::id()));
        let file = dir_in(&ws).join("K000391.json");
        save(&file, &v).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains(key), "the saved file holds the key");
        let saved = saved_in(&dir_in(&ws));
        assert_eq!(saved.members.len(), 1);
        for kind in ["totals", "pacs", "employers"] {
            let rows = rows(&saved, kind, "fec-donors", |p| p.display().to_string());
            assert!(!rows.is_empty(), "{kind}");
            for r in rows {
                assert!(!r.fields.to_string().contains(key) && !r.source.to_string().contains(key), "{kind} row holds the key");
            }
        }
        // An error from a member's fetch is shown with the key taken out.
        assert!(!redact(&format!("couldn't reach the FEC: {echo}"), key).contains(key));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn saved_members_are_read_and_remove_leaves_the_key_alone() {
        let ws = std::env::temp_dir().join(format!("govbot-donors-saved-{}", std::process::id()));
        let dir = dir_in(&ws);
        assert!(!turned_on(&ws));
        turn_on(&ws).unwrap();
        assert!(turned_on(&ws));
        save(&dir.join("S000250.json"), &json!({"schema": 1, "shape": SHAPE, "fetched_at": 1000, "fec_candidate_id": "S6IL00151"})).unwrap();
        save(&dir.join("Q000001.json"), &json!({"schema": 1, "fetched_at": 2000, "unavailable": "x"})).unwrap();
        save(&dir.join("legislators.json"), &json!({"schema": 1, "fetched_at": 9})).unwrap();
        let s = saved_in(&dir);
        assert_eq!(s.members.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["S000250"], "an unavailable answer and other files aren't members");
        assert_eq!(s.newest, Some(1000));
        save(&dir.join("D000096.json"), &json!({"schema": 1, "shape": SHAPE, "fetched_at": 400, "fec_candidate_id": "H4IL07037", "top_pacs": [{"committee_id": "C00000935", "name": "X"}], "top_employers": [{"name": "Y"}]})).unwrap();
        let s = saved_in(&dir);
        assert_eq!((s.oldest, s.newest), (Some(400), Some(1000)), "the catalog is as fresh as its oldest member");
        // A missing link falls back to the FEC's own page for the id.
        let source = |kind: &str| rows(&s, kind, "fec-donors", |_| "x".into()).into_iter().find(|r| r.key.starts_with("D000096")).unwrap().source["source_url"].clone();
        assert_eq!(source("totals"), "https://www.fec.gov/data/candidate/H4IL07037/");
        assert_eq!(source("pacs"), "https://www.fec.gov/data/committee/C00000935/");
        assert_eq!(source("employers"), "https://www.fec.gov/data/candidate/H4IL07037/");
        assert_eq!(rows(&s, "totals", "fec-donors", |_| "x".into())[0].fields["fetched_at"], "1970-01-01T00:06:40Z");
        let files = saved_files(&ws);
        assert!(files.contains(&dir.join("S000250.json")) && files.contains(&dir.join(TURNED_ON)));
        assert!(!files.contains(&dir.join("limit.json")), "the FEC limit note outlives a removal");
        assert!(files.iter().all(|f| f.starts_with(&dir)), "only the donors folder; the key lives in ~/.govbot");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn no_data_is_a_calm_answer_with_opensecrets() {
        let ids = json!({"ids": {"D000096": {"fec": ["H4IL07037"], "opensecrets": "N00004884"}}});
        let v = unavailable("D000096", LIMIT, Some(ids.clone()));
        assert_eq!(v["unavailable"], LIMIT);
        assert_eq!(v["limited"], true);
        assert_eq!(v["links"]["opensecrets"], "https://www.opensecrets.org/members-of-congress/summary?cid=N00004884");
        let v = unavailable("D000096", "couldn't reach the FEC: dns", None);
        assert_eq!(v["limited"], false);
        assert_eq!(v["unavailable"], "Couldn't get FEC data right now. Try again later.");
        assert!(v["links"]["opensecrets"].is_null());
        assert!(unavailable("X000001", LIMIT, Some(ids))["links"]["opensecrets"].is_null());
    }

    #[test]
    fn a_saved_answer_is_kept_a_week_in_the_current_shape() {
        let d = std::env::temp_dir().join(format!("govbot-donors-{}", std::process::id()));
        let f = d.join("K000391.json");
        assert!(read_saved(&f, true).is_none(), "never fetched");
        save(&f, &json!({"schema": 1, "shape": SHAPE, "fetched_at": now_secs() - 3600})).unwrap();
        assert!(read_saved(&f, false).is_some());
        save(&f, &json!({"schema": 1, "fetched_at": now_secs() - 3600})).unwrap();
        assert!(read_saved(&f, false).is_none(), "an older shape is fetched again");
        assert!(read_saved(&f, true).is_some(), "but still shown until then");
        save(&f, &json!({"schema": 1, "shape": SHAPE, "fetched_at": now_secs() - 8 * 86_400})).unwrap();
        assert!(read_saved(&f, false).is_none(), "older than a week");
        assert!(read_saved(&f, true).is_some(), "but kept for when the FEC can't be reached");
        std::fs::write(&f, "{ nope").unwrap();
        assert!(read_saved(&f, true).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
