//! `govbot roster --check-city`: compare Chicago's alderperson roster with the city's own list.
//!
//! The roster (`<govbot_data>/roster/chi.json`) comes from DataMade's database, in the chi-data zip.
//! It can lag behind the council: after an appointment, or when a new council is seated (May 2027).
//! The City of Chicago keeps its own list current: the Data Portal's "Ward Offices" dataset
//! (htai-wnw4), one row per ward with its alderperson as "Family, Given".
//!
//! This reads that list (the whole list, never one ward, so the request says nothing about where the
//! person lives), compares it ward by ward with the roster, and saves the result with when and where it
//! came from in `<govbot_data>/roster/chi-city-check.json`. It never edits the roster. `govbot reps` and
//! `govbot audit` add the city's name to an alderperson whose ward differs (`Politician::city_list`).
//!
//! Only this CLI reads the city's list (never a web view), so Govbot Desktop's dashboard sandbox
//! needs no exception for data.cityofchicago.org.
//!
//! Two names agree when the family name and the first letter of the given name do, ignoring case,
//! accents, apostrophes, punctuation and Jr./Sr./II/III/IV: the rule of `scripts/check_chi_alders.py`
//! (the nightly's check), and both are tested on `tests/fixtures/chi-name-cases.json`.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::roster::{self, Roster};

/// The city's list: ward and alderperson only, every row (there are 50).
pub const CITY_URL: &str = "https://data.cityofchicago.org/resource/htai-wnw4.json?$select=ward,alderman&$limit=100";
/// The dataset's page, for people to see the source.
pub const CITY_PAGE: &str = "https://data.cityofchicago.org/d/htai-wnw4";
pub const SOURCE_NAME: &str = "City of Chicago Data Portal, Ward Offices";
pub const FILE: &str = "chi-city-check.json";

const SUFFIXES: &[&str] = &["jr", "sr", "ii", "iii", "iv"];
/// The most the city's answer may be (the list is about 5 KB): anything bigger is refused unread.
const MAX_BYTES: u64 = 1 << 20;
/// The longest name kept from the city's list; a real one is under 40 characters.
const MAX_NAME: usize = 100;

/// A name from the city's list as it is saved and shown: no control or direction-changing
/// characters (they could hide or reorder text on a screen), trimmed, at most [`MAX_NAME`] characters.
pub fn clean_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .collect();
    kept.trim().chars().take(MAX_NAME).collect()
}

/// One ward the roster and the city disagree on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Difference {
    pub ward: String,
    /// The roster's name, or "" when the roster has no one for the ward.
    pub roster_name: String,
    /// The city's name as it writes it ("Ward, Wanda"), or "" when it lists no one.
    pub city_name: String,
}

/// `chi-city-check.json`: one comparison, with where and when its list came from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CityCheck {
    pub schema: u32,
    /// When the city's list was read (UTC, RFC 3339).
    pub fetched_at: String,
    pub source_name: String,
    /// The address the list was read from.
    pub source_url: String,
    /// The dataset's page, for a person to open.
    pub source_page: String,
    /// The roster compared (its `generated_at`).
    pub roster_generated_at: String,
    pub wards_checked: usize,
    pub differences: Vec<Difference>,
}

/// One row of the city's list.
#[derive(Debug, Clone, Deserialize)]
pub struct CityRow {
    #[serde(default)]
    pub ward: String,
    #[serde(default)]
    pub alderman: String,
}

fn words(text: &str) -> Vec<String> {
    let folded = crate::query::names::fold_accents(&text.to_lowercase()).replace(['\'', '\u{2019}', '`'], "");
    folded
        .split(|c: char| !c.is_ascii_lowercase())
        .filter(|w| !w.is_empty() && !SUFFIXES.contains(w))
        .map(String::from)
        .collect()
}

/// (family name, first letter of the given name), folded.
pub fn key(family: &str, given: &str) -> (String, String) {
    let g = words(given);
    (words(family).join(" "), g.first().and_then(|w| w.chars().next()).map(String::from).unwrap_or_default())
}

/// The city writes "Family, Given" ("Cardona, Jr., Felix", "Rodriguez Sanchez, Rossana").
pub fn city_key(written: &str) -> (String, String) {
    let (family, given) = written.split_once(',').unwrap_or((written, ""));
    key(family, given)
}

/// The city's rows by ward number ("7", not "07"), refusing a list without exactly wards 1-50.
pub fn city_wards(rows: &[CityRow]) -> Result<std::collections::BTreeMap<u32, String>> {
    let mut out = std::collections::BTreeMap::new();
    for r in rows {
        let Ok(w) = r.ward.trim().parse::<u32>() else { continue };
        out.insert(w, clean_name(&r.alderman));
    }
    if out.keys().copied().ne(1..=50) {
        bail!("the city's Ward Offices list has {} wards, not wards 1-50", out.len());
    }
    Ok(out)
}

/// Ward by ward, where the roster and the city's list name different people.
pub fn compare(roster: &Roster, city: &std::collections::BTreeMap<u32, String>) -> Vec<Difference> {
    let ours: std::collections::BTreeMap<u32, &roster::Person> =
        roster.people.iter().filter_map(|p| p.district.as_deref()?.trim().parse::<u32>().ok().map(|w| (w, p))).collect();
    let mut wards: Vec<u32> = ours.keys().chain(city.keys()).copied().collect();
    wards.sort_unstable();
    wards.dedup();
    wards
        .into_iter()
        .filter_map(|w| {
            let p = ours.get(&w);
            let c = city.get(&w);
            let same = matches!((p, c), (Some(p), Some(c)) if key(&p.family, &p.given) == city_key(c));
            (!same).then(|| Difference {
                ward: w.to_string(),
                roster_name: p.map(|p| p.name.clone()).unwrap_or_default(),
                city_name: c.cloned().unwrap_or_default(),
            })
        })
        .collect()
}

pub fn check_path(govbot_data: &Path) -> PathBuf {
    govbot_data.join("roster").join(FILE)
}

/// The last check saved, if any.
pub fn load(govbot_data: &Path) -> Option<CityCheck> {
    let text = std::fs::read_to_string(check_path(govbot_data)).ok()?;
    serde_json::from_str::<CityCheck>(&text).ok().filter(|c| c.schema == 1)
}

/// Compares `roster/chi.json` with `rows` (read from `source_url` at `fetched_at`) and saves the result.
pub fn record(govbot_data: &Path, rows: &[CityRow], source_url: &str, fetched_at: &str) -> Result<CityCheck> {
    let roster = roster::load_roster(govbot_data, crate::layout::CHICAGO).context("no Chicago roster to compare; download the Chicago council data first")?;
    let city = city_wards(rows)?;
    let check = CityCheck {
        schema: 1,
        fetched_at: fetched_at.to_string(),
        source_name: SOURCE_NAME.to_string(),
        source_url: source_url.to_string(),
        source_page: CITY_PAGE.to_string(),
        roster_generated_at: roster.generated_at.clone(),
        wards_checked: city.len(),
        differences: compare(&roster, &city),
    };
    let path = check_path(govbot_data);
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&check)? + "\n")?;
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(check)
}

/// Reads the city's list from `url` and records the comparison. Blocking: call it from a plain thread
/// inside an async context. On any failure nothing is saved, so the last check stays with its date.
pub fn check(govbot_data: &Path, url: &str) -> Result<CityCheck> {
    use std::io::Read;
    let parsed = reqwest::Url::parse(url).with_context(|| format!("not an address: {url}"))?;
    // https only (redirects too); plain http only to this computer, for the tests' stand-in server.
    let host = parsed.host_str().unwrap_or("").trim_matches(['[', ']']);
    let loopback = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if parsed.scheme() != "https" && !loopback {
        bail!("the city's list is read over https only, not from {url}");
    }
    let client = reqwest::blocking::Client::builder()
        .user_agent("govbot")
        .timeout(std::time::Duration::from_secs(30))
        .https_only(!loopback)
        // reqwest counts the first request: at most two requests, so one redirect is followed.
        .redirect(reqwest::redirect::Policy::limited(2))
        .build()?;
    let resp = client.get(parsed).send().with_context(|| format!("could not reach {url}"))?;
    if !resp.status().is_success() {
        bail!("{url}: HTTP {}", resp.status().as_u16());
    }
    let too_big = || anyhow::anyhow!("{url}: the answer is over 1 MiB, so it is not the Ward Offices list");
    if resp.content_length().is_some_and(|n| n > MAX_BYTES) {
        return Err(too_big());
    }
    let mut body = Vec::new();
    resp.take(MAX_BYTES + 1).read_to_end(&mut body).with_context(|| format!("reading {url}"))?;
    if body.len() as u64 > MAX_BYTES {
        return Err(too_big());
    }
    let rows: Vec<CityRow> = serde_json::from_slice(&body).with_context(|| format!("{url}: not the Ward Offices list"))?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    record(govbot_data, &rows, url, &now)
}

/// One line for the terminal.
pub fn summary(c: &CityCheck) -> String {
    if c.differences.is_empty() {
        return format!("chi: all {} wards match the city's list ({}, read {})", c.wards_checked, c.source_name, c.fetched_at);
    }
    let each: Vec<String> = c
        .differences
        .iter()
        .map(|d| {
            let ours = if d.roster_name.is_empty() { "no one".to_string() } else { d.roster_name.clone() };
            let city = if d.city_name.is_empty() { "no one".to_string() } else { d.city_name.clone() };
            format!("Ward {}: the roster has {ours}; the city lists {city}", d.ward)
        })
        .collect();
    format!("chi: {} ward(s) differ from the city's list ({}, read {}): {}", c.differences.len(), c.source_name, c.fetched_at, each.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Case {
        roster_given: String,
        roster_family: String,
        city: String,
        same: bool,
        why: String,
    }

    #[test]
    fn the_shared_name_cases_hold() {
        let cases: Vec<Case> = serde_json::from_str(include_str!("../tests/fixtures/chi-name-cases.json")).unwrap();
        assert!(cases.len() >= 8);
        for c in cases {
            assert_eq!(key(&c.roster_family, &c.roster_given) == city_key(&c.city), c.same, "{}", c.why);
        }
    }

    fn person(ward: u32, given: &str, family: &str) -> roster::Person {
        serde_json::from_value(serde_json::json!({"ocd_person": format!("ocd-person/{ward}"), "name": format!("{given} {family}"),
            "given": given, "family": family, "chamber": "legislature", "district": ward.to_string()}))
        .unwrap()
    }

    fn rows(names: &[(u32, &str)]) -> Vec<CityRow> {
        names.iter().map(|(w, n)| CityRow { ward: w.to_string(), alderman: n.to_string() }).collect()
    }

    #[test]
    fn a_name_from_the_city_is_saved_without_control_or_direction_characters_and_capped() {
        assert_eq!(clean_name("  Ward,\u{0007} Wanda\r\n"), "Ward, Wanda");
        assert_eq!(clean_name("Ward, \u{202e}adnaW\u{2066}"), "Ward, adnaW");
        assert_eq!(clean_name(&"x".repeat(500)).chars().count(), MAX_NAME);
        assert_eq!(clean_name("Rodr\u{ed}guez S\u{e1}nchez, Rossana"), "Rodr\u{ed}guez S\u{e1}nchez, Rossana", "accents stay");
    }

    #[test]
    fn a_list_without_all_fifty_wards_is_refused() {
        let all: Vec<(u32, String)> = (1..=50).map(|w| (w, format!("Alder{w}, Ann"))).collect();
        let full: Vec<CityRow> = all.iter().map(|(w, n)| CityRow { ward: format!("{w:02}"), alderman: n.clone() }).collect();
        assert_eq!(city_wards(&full).unwrap().len(), 50, "\"07\" is ward 7");
        assert!(city_wards(&full[..49]).is_err());
        assert!(city_wards(&[]).is_err());
    }

    #[test]
    fn differences_are_by_ward_and_name() {
        let r = Roster { schema: 1, state: "chi".into(), generated_at: "g".into(), people: vec![person(1, "Ann", "Alder"), person(42, "Brendan", "Reilly")] };
        let city: std::collections::BTreeMap<u32, String> = rows(&[(1, "Alder, Ann"), (42, "Ward, Wanda"), (50, "Silverstein, Debra L.")])
            .into_iter()
            .map(|r| (r.ward.parse().unwrap(), r.alderman))
            .collect();
        assert_eq!(
            compare(&r, &city),
            vec![
                Difference { ward: "42".into(), roster_name: "Brendan Reilly".into(), city_name: "Ward, Wanda".into() },
                Difference { ward: "50".into(), roster_name: "".into(), city_name: "Silverstein, Debra L.".into() },
            ]
        );
    }
}
