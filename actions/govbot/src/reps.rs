//! `govbot reps`: who represents one place, from the downloaded rosters.
//!
//! Input is district numbers (nothing leaves the computer), a point resolved against
//! district boundaries on disk, or an address the person agreed to send to the Census
//! geocoder. Output matches `schemas/govbot.reps.schema.json`. A missing roster or
//! district is reported, never guessed.

use crate::roster::{self, Person, Roster};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Location {
    pub method: &'static str,
    pub lower: Option<String>,
    pub upper: Option<String>,
    pub congressional: Option<String>,
    pub point: Option<Point>,
    /// Chicago ward number, when the point fell in a ward of the boundaries on this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ward: Option<String>,
    /// True when the point is within about 50 m of the ward's boundary: say so, the ward may be next door.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ward_near_line: bool,
    pub sent_to_census: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Politician {
    pub id: String,
    pub name: String,
    pub party: String,
    pub office: &'static str,
    pub office_label: &'static str,
    pub chamber: String,
    pub district: Option<String>,
    pub state: String,
    pub start: String,
    /// The term's last day, when the roster gives it (Chicago); left out otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub end: String,
    pub bioguide: Option<String>,
    pub photo_url: Option<String>,
    /// An alderperson whose ward the City of Chicago's own list gives to someone else (the council
    /// data lags; `govbot roster --check-city`). Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city_list: Option<CityList>,
}

/// What the city's list says about a ward, as of `checked_at`, and where it says it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CityList {
    /// The city's name for the ward's alderperson, as it writes it ("Ward, Wanda"); "" if it lists no one.
    pub name: String,
    pub checked_at: String,
    pub source_name: String,
    pub source_url: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Missing {
    pub office: &'static str,
    pub district: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reps {
    pub schema: u32,
    pub state: String,
    pub location: Location,
    pub politicians: Vec<Politician>,
    pub missing: Vec<Missing>,
    pub notes: Vec<String>,
}

/// Compare district names the way people write them: "12", "012" and "12 " are one seat,
/// "62A" is not "62".
fn same_district(roster_value: &str, wanted: &str) -> bool {
    let a = roster_value.trim().to_lowercase();
    let b = wanted.trim().to_lowercase();
    if a == b {
        return true;
    }
    match (a.trim_start_matches('0'), b.trim_start_matches('0')) {
        (x, y) if !x.is_empty() && x == y => true,
        _ => false,
    }
}

fn politician(p: &Person, office: &'static str, label: &'static str, state: &str) -> Politician {
    let senator = office == "us_senate";
    Politician {
        id: p.ocd_person.clone(),
        name: p.name.clone(),
        party: p.party.clone(),
        office,
        office_label: label,
        chamber: p.chamber.clone(),
        district: if senator { None } else { p.district.clone() },
        state: state.to_string(),
        start: p.start.clone(),
        end: p.end.clone(),
        bioguide: p.bioguide.clone(),
        photo_url: p
            .bioguide
            .as_ref()
            .map(|b| format!("https://unitedstates.github.io/images/congress/225x275/{b}.jpg")),
        city_list: None,
    }
}

/// Everyone who holds a seat in one chamber, for ranking people against their peers:
/// `lower` / `upper` (the state's own houses), `us_house` / `us_senate` (the whole national
/// chamber, every state). `state` is the state asked about; it names the state roster.
pub fn chamber(data_dir: &Path, state: &str, which: &str) -> anyhow::Result<Reps> {
    roster::check_code(state)?;
    let mut out = Reps {
        schema: 1,
        state: state.to_string(),
        location: Location { method: "districts", lower: None, upper: None, congressional: None, point: None, ward: None, ward_near_line: false, sent_to_census: false },
        politicians: vec![],
        missing: vec![],
        notes: vec![],
    };
    let (code, chamber, office, label): (&str, &str, &'static str, &'static str) = match which {
        "lower" => (state, "lower", "state_house", "State House"),
        "upper" => (state, "upper", "state_senate", "State Senate"),
        "us_house" => ("us", "lower", "us_house", "U.S. House"),
        "us_senate" => ("us", "upper", "us_senate", "U.S. Senate"),
        other => anyhow::bail!("unknown chamber {other:?}: use lower, upper, us_house or us_senate"),
    };
    let r = roster::load_roster(data_dir, code)?;
    for p in r.people.iter().filter(|p| p.chamber == chamber) {
        let st = p.state.clone().unwrap_or_else(|| state.to_string());
        out.politicians.push(politician(p, office, label, &st));
    }
    if out.politicians.is_empty() {
        out.missing.push(Missing { office, district: None, reason: format!("The {code} roster has no members of that chamber.") });
    }
    Ok(out)
}

/// Resolve a location (already reduced to district numbers) against the rosters in
/// `data_dir`. `state` is the lowercase two-letter code.
pub fn lookup(data_dir: &Path, state: &str, location: Location) -> anyhow::Result<Reps> {
    roster::check_code(state)?;
    let mut out = Reps {
        schema: 1,
        state: state.to_string(),
        location: location.clone(),
        politicians: vec![],
        missing: vec![],
        notes: vec![],
    };
    let state_roster = roster::load_roster(data_dir, state);
    let us_roster = roster::load_roster(data_dir, "us");

    for (office, label, chamber, wanted) in [
        ("state_house", "State House", "lower", location.lower.as_deref()),
        ("state_senate", "State Senate", "upper", location.upper.as_deref()),
    ] {
        let Some(wanted) = wanted else {
            out.missing.push(Missing { office, district: None, reason: "No district given.".into() });
            continue;
        };
        match &state_roster {
            Err(_) => {
                out.missing.push(Missing {
                    office,
                    district: Some(wanted.into()),
                    reason: format!("The {} roster is not downloaded yet.", state.to_uppercase()),
                });
            }
            Ok(r) => {
                let found: Vec<&Person> = r
                    .people
                    .iter()
                    .filter(|p| p.chamber == chamber && p.district.as_deref().is_some_and(|d| same_district(d, wanted)))
                    .collect();
                if found.is_empty() {
                    out.missing.push(Missing {
                        office,
                        district: Some(wanted.into()),
                        reason: format!("The roster has no {label} member for district {wanted}."),
                    });
                }
                // A multi-member seat lists everyone who holds it.
                for p in found {
                    out.politicians.push(politician(p, office, label, state));
                }
            }
        }
    }

    match &us_roster {
        Err(_) => {
            out.missing.push(Missing { office: "us_house", district: location.congressional.clone(), reason: "The U.S. roster is not downloaded yet.".into() });
            out.missing.push(Missing { office: "us_senate", district: None, reason: "The U.S. roster is not downloaded yet.".into() });
        }
        Ok(r) => federal(r, state, &location, &mut out),
    }
    if state_roster.is_err() {
        out.notes.push(format!("The {} roster is missing, so state legislators are not listed.", state.to_uppercase()));
    }
    // Chicago: the ward (from a point) names an alderperson in the council's own roster
    // (`roster/chi.json`, chamber "legislature", the seat is the ward number).
    if let (Some(ward), "il") = (location.ward.as_deref(), state) {
        match roster::load_roster(data_dir, crate::layout::CHICAGO) {
            Err(_) => out.missing.push(Missing { office: "alderperson", district: Some(ward.into()), reason: "The Chicago City Council roster is not downloaded yet.".into() }),
            Ok(r) => {
                let found: Vec<&Person> = r.people.iter().filter(|p| p.district.as_deref().is_some_and(|d| same_district(d, ward))).collect();
                if found.is_empty() {
                    out.missing.push(Missing { office: "alderperson", district: Some(ward.into()), reason: format!("The council roster has no alderperson for ward {ward}.") });
                }
                // The last check against the city's list, for a ward it gives to someone else. Only
                // while the roster still has the person it flagged: a newer roster may have caught up.
                let check = crate::city_check::load(data_dir);
                for p in found {
                    let mut pol = politician(p, "alderperson", "Alderperson", state);
                    pol.city_list = check.as_ref().and_then(|c| {
                        let d = c.differences.iter().find(|d| same_district(&d.ward, ward) && d.roster_name == p.name)?;
                        Some(CityList { name: d.city_name.clone(), checked_at: c.fetched_at.clone(), source_name: c.source_name.clone(), source_url: c.source_page.clone() })
                    });
                    out.politicians.push(pol);
                }
            }
        }
    }
    Ok(out)
}

fn federal(r: &Roster, state: &str, location: &Location, out: &mut Reps) {
    let mine: Vec<&Person> = r.people.iter().filter(|p| p.state.as_deref() == Some(state)).collect();
    match location.congressional.as_deref() {
        None => out.missing.push(Missing {
            office: "us_house",
            district: None,
            reason: "No U.S. House district given (use --cd, --point, or --address).".into(),
        }),
        Some(want) => {
            let found: Vec<&&Person> = mine
                .iter()
                .filter(|p| p.chamber == "lower" && p.district.as_deref().is_some_and(|d| same_district(d, want)))
                .collect();
            if found.is_empty() {
                out.missing.push(Missing { office: "us_house", district: Some(want.into()), reason: format!("The roster has no U.S. House member for district {want}.") });
            }
            for p in found {
                out.politicians.push(politician(p, "us_house", "U.S. House", state));
            }
        }
    }
    let senators: Vec<&&Person> = mine.iter().filter(|p| p.chamber == "upper").collect();
    if senators.is_empty() {
        out.missing.push(Missing { office: "us_senate", district: None, reason: format!("The roster has no U.S. senators for {}.", state.to_uppercase()) });
    }
    for p in senators {
        out.politicians.push(politician(p, "us_senate", "U.S. Senate", state));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, chamber: &str, district: Option<&str>, state: Option<&str>) -> Person {
        Person {
            ocd_person: format!("ocd-person/{name}"),
            name: name.into(),
            given: name.into(),
            family: name.into(),
            other_names: vec![],
            party: "Democratic".into(),
            chamber: chamber.into(),
            district: district.map(String::from),
            state: state.map(String::from),
            start: "2025-01-01".into(),
            end: String::new(),
            bioguide: state.map(|_| "X000001".into()),
        }
    }

    fn write(dir: &Path, code: &str, people: Vec<Person>) {
        std::fs::create_dir_all(dir.join("roster")).unwrap();
        let r = Roster { schema: 1, state: code.into(), generated_at: "x".into(), people };
        std::fs::write(dir.join("roster").join(format!("{code}.json")), serde_json::to_string(&r).unwrap()).unwrap();
    }

    #[test]
    fn a_terms_end_from_the_roster_reaches_the_politician_and_is_left_out_when_unknown() {
        // As roster/chi.json writes it: read into Person, carried to what reps and audit print.
        let text = r#"{"ocd_person":"ocd-person/a","name":"Ann Alder","given":"Ann","family":"Alder","chamber":"legislature","district":"42","start":"","end":"2027-05-16"}"#;
        let p: Person = serde_json::from_str(text).unwrap();
        assert_eq!(p.end, "2027-05-16");
        let shown = serde_json::to_value(politician(&p, "alderperson", "Alderperson", "il")).unwrap();
        assert_eq!(shown["end"], "2027-05-16");
        let none = serde_json::to_value(politician(&person("Bo", "lower", Some("1"), None), "state_lower", "State House", "il")).unwrap();
        assert!(none.get("end").is_none(), "no end in the roster: none in the output");
    }

    fn loc(lower: &str, upper: &str, cd: Option<&str>) -> Location {
        Location { method: "districts", lower: Some(lower.into()), upper: Some(upper.into()), congressional: cd.map(String::from), point: None, ward: None, ward_near_line: false, sent_to_census: false }
    }

    #[test]
    fn finds_all_five_offices() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "il", vec![person("Hou", "lower", Some("12"), None), person("Sen", "upper", Some("6"), None), person("Other", "lower", Some("120"), None)]);
        write(d.path(), "us", vec![person("Rep", "lower", Some("7"), Some("il")), person("S1", "upper", None, Some("il")), person("S2", "upper", None, Some("il")), person("Elsewhere", "upper", None, Some("wi"))]);
        let r = lookup(d.path(), "il", loc("12", "6", Some("7"))).unwrap();
        let names: Vec<_> = r.politicians.iter().map(|p| (p.office, p.name.as_str())).collect();
        assert_eq!(names, vec![("state_house", "Hou"), ("state_senate", "Sen"), ("us_house", "Rep"), ("us_senate", "S1"), ("us_senate", "S2")]);
        assert!(r.missing.is_empty());
        assert_eq!(r.politicians[3].district, None);
    }

    #[test]
    fn leading_zeros_match_but_12_is_not_120_or_12a() {
        assert!(same_district("012", "12"));
        assert!(!same_district("120", "12"));
        assert!(!same_district("12A", "12"));
        assert!(same_district("62A", "62a"));
    }

    #[test]
    fn a_missing_roster_is_reported_not_treated_as_nobody() {
        let d = tempfile::tempdir().unwrap();
        let r = lookup(d.path(), "il", loc("12", "6", Some("7"))).unwrap();
        assert!(r.politicians.is_empty());
        assert_eq!(r.missing.len(), 4);
        assert!(r.missing[0].reason.contains("roster is not downloaded"));
    }

    #[test]
    fn an_unknown_district_is_reported() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "il", vec![person("Hou", "lower", Some("12"), None)]);
        write(d.path(), "us", vec![]);
        let r = lookup(d.path(), "il", loc("999", "6", None)).unwrap();
        assert!(r.missing.iter().any(|m| m.office == "state_house" && m.reason.contains("999")));
        assert!(r.missing.iter().any(|m| m.office == "us_house"));
    }

    #[test]
    fn a_bad_state_code_is_refused() {
        let d = tempfile::tempdir().unwrap();
        assert!(lookup(d.path(), "../x", loc("1", "1", None)).is_err());
    }
}

/// District numbers out of a `govbot locate` result (`sldl:12`, `sldu:6`, `cd:7`).
pub fn location_from_home(home: &crate::locate::Home) -> Location {
    let pick = |kind: &str| {
        home.divisions
            .iter()
            .find(|d| d.kind == kind)
            .and_then(|d| d.ocd.rsplit(':').next().map(String::from))
    };
    Location {
        method: "address",
        lower: pick("sldl"),
        upper: pick("sldu"),
        congressional: pick("cd"),
        point: None,
        ward: None,
        ward_near_line: false,
        sent_to_census: true,
    }
}
