//! `govbot locate`: street address in, district ids out.
//!
//! # Privacy contract
//!
//! The address is the one thing this module must never keep. It
//!
//! * is read from **stdin** only (never argv, where `ps` and shell history would see it),
//! * is sent once, over HTTPS, to the free U.S. Census Geocoder,
//! * is never written to a file, printed, logged, or put in an error message, and
//! * is dropped from memory-of-record the moment the request returns: of the response
//!   we keep district ids and nothing else. `matchedAddress`, `coordinates`,
//!   `tigerLine`, `addressComponents`, and every non-legislative layer (blocks, tracts,
//!   counties, ZIP codes) are discarded unread.
//!
//! Error messages are built from fixed strings and status codes. In particular a
//! `reqwest::Error` is never displayed as is: its `Display` includes the request URL,
//! and the URL carries the address in its query string.

use std::collections::BTreeMap;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::query::ocd::{parse_district, DistrictKind};

/// Exit code when the geocoder found no match for the address.
pub const EXIT_NO_MATCH: i32 = 3;
/// Exit code when the geocoder could not be reached or answered badly.
pub const EXIT_NETWORK: i32 = 4;
/// Exit code for bad arguments or input.
pub const EXIT_USAGE: i32 = 2;

const CENSUS_URL: &str = "https://geocoding.geo.census.gov/geocoder/geographies/onelineaddress";
const BENCHMARK: &str = "Public_AR_Current";
const TIMEOUT: Duration = Duration::from_secs(20);

/// The 120th Congress is seated on this day. Until then the Census's
/// `ACS2025_Current` vintage (119th Congress, 2024 state districts) is the one that
/// matches who is in office; from then on `Current_Current`.
pub const VINTAGE_SWITCH: (i32, u32, u32) = (2027, 1, 3);
const VINTAGE_BEFORE: &str = "ACS2025_Current";
const VINTAGE_AFTER: &str = "Current_Current";

/// Layer-name suffixes. The Census prefixes layer names with the vintage's year or
/// Congress ("2024 State Legislative Districts - Upper", "119th Congressional
/// Districts"), and that prefix changes, so only the suffix is matched.
const LAYER_CD: &str = "Congressional Districts";
const LAYER_UPPER: &str = "State Legislative Districts - Upper";
const LAYER_LOWER: &str = "State Legislative Districts - Lower";

// ----- what we keep -----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Division {
    pub ocd: String,
    /// `sldu`, `sldl` or `cd`.
    pub kind: String,
    /// The Census vintage asked for, or `manual`.
    pub vintage: String,
    /// The Census layer the district came from, or `manual`.
    pub layer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Home {
    /// Lowercase postal code: `mn`.
    pub state: String,
    pub divisions: Vec<Division>,
    /// RFC 3339, UTC.
    pub resolved_at: String,
    /// Where the geocoder put the address. Never serialized with the home and never written
    /// to govbot.yml: `--dry-run` prints it once (see `run`) so an app can look up a Chicago
    /// ward on the person's own computer, and nothing keeps it.
    #[serde(skip)]
    pub point: Option<crate::reps::Point>,
}

/// A failure, with the exit code the CLI reports it under.
#[derive(Debug)]
pub struct LocateError {
    pub code: i32,
    pub message: String,
}

impl LocateError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

// ----- vintage ----------------------------------------------------------------------

/// Resolve `--vintage`: `auto` picks by `today`, anything else is passed through.
pub fn resolve_vintage(requested: &str, today: NaiveDate) -> String {
    if requested != "auto" {
        return requested.to_string();
    }
    let (y, m, d) = VINTAGE_SWITCH;
    let switch = NaiveDate::from_ymd_opt(y, m, d).expect("valid constant date");
    if today < switch {
        VINTAGE_BEFORE.to_string()
    } else {
        VINTAGE_AFTER.to_string()
    }
}

// ----- state codes ------------------------------------------------------------------

/// Census state FIPS to lowercase postal code (50 states, DC, and the territories).
const FIPS: &[(&str, &str)] = &[
    ("01", "al"),
    ("02", "ak"),
    ("04", "az"),
    ("05", "ar"),
    ("06", "ca"),
    ("08", "co"),
    ("09", "ct"),
    ("10", "de"),
    ("11", "dc"),
    ("12", "fl"),
    ("13", "ga"),
    ("15", "hi"),
    ("16", "id"),
    ("17", "il"),
    ("18", "in"),
    ("19", "ia"),
    ("20", "ks"),
    ("21", "ky"),
    ("22", "la"),
    ("23", "me"),
    ("24", "md"),
    ("25", "ma"),
    ("26", "mi"),
    ("27", "mn"),
    ("28", "ms"),
    ("29", "mo"),
    ("30", "mt"),
    ("31", "ne"),
    ("32", "nv"),
    ("33", "nh"),
    ("34", "nj"),
    ("35", "nm"),
    ("36", "ny"),
    ("37", "nc"),
    ("38", "nd"),
    ("39", "oh"),
    ("40", "ok"),
    ("41", "or"),
    ("42", "pa"),
    ("44", "ri"),
    ("45", "sc"),
    ("46", "sd"),
    ("47", "tn"),
    ("48", "tx"),
    ("49", "ut"),
    ("50", "vt"),
    ("51", "va"),
    ("53", "wa"),
    ("54", "wv"),
    ("55", "wi"),
    ("56", "wy"),
    ("60", "as"),
    ("66", "gu"),
    ("69", "mp"),
    ("72", "pr"),
    ("78", "vi"),
];

fn postal_from_fips(fips: &str) -> Option<&'static str> {
    FIPS.iter().find(|(f, _)| *f == fips).map(|(_, p)| *p)
}

fn is_known_state(code: &str) -> bool {
    FIPS.iter().any(|(_, p)| *p == code)
}

// ----- district ids -----------------------------------------------------------------

/// Turn a Census `BASENAME` into the district segment of an OCD id.
///
/// * Numeric districts are unpadded: `065` is `65`; letters stay (`65B` is `65b`).
/// * At-large congressional seats arrive as `00`, `98` (a delegate), or text such as
///   "Congressional District (at Large)" / "Delegate District (at Large)", and all
///   become `at-large`.
/// * Named districts (Massachusetts "14th Suffolk", New Hampshire "Hillsborough 7",
///   Vermont "Washington-4") are passed through as a lowercase slug (`14th_suffolk`).
///   The Open States roster may spell these differently, so the roster join (A2)
///   may need a crosswalk for MA, NH and VT.
fn district_segment(kind: DistrictKind, basename: &str) -> Option<String> {
    let lowered = basename.trim().to_lowercase();
    if lowered.is_empty() {
        return None;
    }
    if kind == DistrictKind::Congressional {
        let numeric_zero = lowered.chars().all(|c| c.is_ascii_digit())
            && matches!(lowered.trim_start_matches('0'), "" | "98");
        if numeric_zero || lowered.contains("at large") || lowered.contains("at-large") {
            return Some("at-large".to_string());
        }
    }
    // Strip zero padding from a leading run of digits, keeping at least one digit.
    let digits = lowered.chars().take_while(|c| c.is_ascii_digit()).count();
    let unpadded = if digits > 0 {
        let (num, rest) = lowered.split_at(digits);
        let trimmed = num.trim_start_matches('0');
        format!("{}{}", if trimmed.is_empty() { "0" } else { trimmed }, rest)
    } else {
        lowered
    };
    // OCD segments cannot hold `/`, `:` or whitespace.
    let slug: String = unpadded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if slug.is_empty() {
        None
    } else {
        Some(slug)
    }
}

fn kind_label(kind: DistrictKind) -> &'static str {
    kind.as_ocd_prefix()
}

fn build_division(
    state: &str,
    kind: DistrictKind,
    basename: &str,
    vintage: &str,
    layer: &str,
) -> Result<Division, String> {
    let segment = district_segment(kind, basename).ok_or_else(|| {
        format!(
            "the geocoder returned an unusable {} district",
            kind_label(kind)
        )
    })?;
    let ocd = format!(
        "ocd-division/country:us/state:{}/{}:{}",
        state,
        kind_label(kind),
        segment
    );
    // Round-trip through the shared parser so an id we write is one `query` can read.
    match parse_district(&ocd) {
        Some(d) if d.kind == kind && d.number == segment && d.jurisdiction.locale == state => {}
        _ => {
            return Err(format!(
                "could not form a valid district id for {}",
                kind_label(kind)
            ))
        }
    }
    Ok(Division {
        ocd,
        kind: kind_label(kind).to_string(),
        vintage: vintage.to_string(),
        layer: layer.to_string(),
    })
}

// ----- response parsing -------------------------------------------------------------

/// Reduce a Census response to a [`Home`]. Pure: no network, no clock.
///
/// Everything not named in the layer constants above is ignored, so the address,
/// the matched address, coordinates and the rest of the response never reach the result.
pub fn home_from_response(
    body: &Value,
    vintage: &str,
    now: DateTime<Utc>,
) -> Result<Home, LocateError> {
    let matches = body
        .pointer("/result/addressMatches")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            LocateError::new(
                EXIT_NETWORK,
                "the Census geocoder sent an unexpected response",
            )
        })?;
    let first = matches.first().ok_or_else(|| {
        LocateError::new(
            EXIT_NO_MATCH,
            "the Census geocoder found no match for that address",
        )
    })?;
    let geographies = first
        .get("geographies")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            LocateError::new(
                EXIT_NETWORK,
                "the Census geocoder sent an unexpected response",
            )
        })?;

    // First feature of the layer whose name ends with `suffix`.
    let layer_for = |suffix: &str| -> Option<(&String, &Value)> {
        geographies
            .iter()
            .find(|(name, _)| name.ends_with(suffix))
            .and_then(|(name, feats)| feats.as_array()?.first().map(|f| (name, f)))
    };
    let upper = layer_for(LAYER_UPPER);
    let lower = layer_for(LAYER_LOWER);
    let cd = layer_for(LAYER_CD);
    let states = layer_for("States");

    // State: the States layer, else any district feature's STATE.
    let fips = [states, upper, lower, cd]
        .into_iter()
        .flatten()
        .find_map(|(_, f)| f.get("STATE").and_then(Value::as_str));
    let state = fips.and_then(postal_from_fips).ok_or_else(|| {
        LocateError::new(
            EXIT_NETWORK,
            "the Census geocoder did not say which state that is",
        )
    })?;

    let mut divisions = Vec::new();
    for (kind, found) in [
        (DistrictKind::StateUpper, upper),
        (DistrictKind::StateLower, lower),
        (DistrictKind::Congressional, cd),
    ] {
        // A missing layer is normal: Nebraska has no lower house, DC none either.
        let Some((layer, feature)) = found else {
            continue;
        };
        let basename = feature
            .get("BASENAME")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let division = build_division(state, kind, basename, vintage, layer)
            .map_err(|m| LocateError::new(EXIT_NETWORK, m))?;
        divisions.push(division);
    }

    // The geocoder's coordinates: x is longitude, y is latitude.
    let coord = |k: &str| first.pointer(&format!("/coordinates/{k}")).and_then(Value::as_f64);
    let point = match (coord("y"), coord("x")) {
        (Some(lat), Some(lon)) if lat.abs() <= 90.0 && lon.abs() <= 180.0 => {
            // About a metre: enough for a ward boundary, no more than that.
            let r = |v: f64| (v * 1e5).round() / 1e5;
            Some(crate::reps::Point { lat: r(lat), lon: r(lon) })
        }
        _ => None,
    };

    Ok(Home {
        state: state.to_string(),
        divisions,
        resolved_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        point,
    })
}

// ----- manual -----------------------------------------------------------------------

/// Build a [`Home`] from `--manual <state> [sldu:X] [sldl:Y] [cd:Z]`, no network.
pub fn home_from_manual(args: &[String], now: DateTime<Utc>) -> Result<Home, LocateError> {
    let usage = |m: String| LocateError::new(EXIT_USAGE, m);
    let (state_arg, rest) = args.split_first().ok_or_else(|| {
        usage("--manual needs a state, for example: --manual mn sldu:65 sldl:65b cd:4".into())
    })?;
    let state = state_arg.trim().to_lowercase();
    if !is_known_state(&state) {
        return Err(usage(format!(
            "'{}' is not a U.S. state or territory code",
            state_arg
        )));
    }
    if rest.is_empty() {
        return Err(usage(
            "--manual needs at least one of sldu:N, sldl:N, cd:N".into(),
        ));
    }
    let mut seen: BTreeMap<&'static str, ()> = BTreeMap::new();
    let mut divisions = Vec::new();
    for item in rest {
        let (prefix, number) = item.split_once(':').ok_or_else(|| {
            usage(format!(
                "'{}' should look like sldu:65, sldl:65b or cd:4",
                item
            ))
        })?;
        let kind = match prefix.to_lowercase().as_str() {
            "sldu" => DistrictKind::StateUpper,
            "sldl" => DistrictKind::StateLower,
            "cd" => DistrictKind::Congressional,
            _ => {
                return Err(usage(format!(
                    "unknown district kind '{}' (use sldu, sldl or cd)",
                    prefix
                )))
            }
        };
        if kind == DistrictKind::StateLower && matches!(state.as_str(), "ne" | "dc") {
            return Err(usage(format!(
                "{} has no state lower chamber; leave out sldl",
                state.to_uppercase()
            )));
        }
        if seen.insert(kind_label(kind), ()).is_some() {
            return Err(usage(format!("{} given twice", kind_label(kind))));
        }
        divisions.push(build_division(&state, kind, number, "manual", "manual").map_err(usage)?);
    }
    Ok(Home {
        state,
        divisions,
        resolved_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        point: None,
    })
}

// ----- network ----------------------------------------------------------------------

/// Only a loopback address may replace the Census URL (used by tests to serve
/// canned responses and an HTTP 500). A real address is never sent anywhere else.
fn endpoint_allowed(url: &str) -> bool {
    url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")
}

/// Send the address to the geocoder. Errors carry no URL and no address.
fn geocode(address: &str, vintage: &str, endpoint: Option<&str>) -> Result<Value, LocateError> {
    let url = match endpoint {
        Some(u) if endpoint_allowed(u) => u,
        Some(_) => {
            return Err(LocateError::new(
                EXIT_USAGE,
                "--base-url only accepts a localhost address",
            ))
        }
        None => CENSUS_URL,
    };
    let net_err =
        |m: &str| LocateError::new(EXIT_NETWORK, format!("{m}; try again, or use --manual"));
    // The address is in the query string: never follow a redirect with it, and outside tests
    // (a localhost `--base-url`) only ever speak HTTPS.
    let client = reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .user_agent("govbot-locate")
        .redirect(reqwest::redirect::Policy::none())
        .https_only(endpoint.is_none())
        .build()
        .map_err(|_| net_err("could not start an HTTPS client"))?;
    let response = client
        .get(url)
        .query(&[
            ("address", address),
            ("benchmark", BENCHMARK),
            ("vintage", vintage),
            ("layers", "all"),
            ("format", "json"),
        ])
        .send()
        .map_err(|e| {
            // Never `{e}`: reqwest's Display prints the URL, which holds the address.
            if e.is_timeout() {
                net_err("the Census geocoder did not answer in time")
            } else {
                net_err("could not reach the Census geocoder")
            }
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(net_err(&format!(
            "the Census geocoder answered HTTP {}",
            status.as_u16()
        )));
    }
    response
        .text()
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .ok_or_else(|| net_err("the Census geocoder sent a response govbot could not read"))
}

// ----- govbot.yml -------------------------------------------------------------------

/// Insert or replace the top-level `home:` block, leaving every other line (comments,
/// unknown keys, ordering) exactly as it was.
pub fn splice_home(existing: &str, home: &Home) -> Result<String, String> {
    #[derive(Serialize)]
    struct Wrap<'a> {
        home: &'a Home,
    }
    // The point is never written.
    let home = &Home { point: None, ..home.clone() };
    let block = serde_yaml::to_string(&Wrap { home }).map_err(|e| e.to_string())?;

    let lines: Vec<&str> = existing.lines().collect();
    let start = lines.iter().position(|l| {
        l.strip_prefix("home:")
            .map(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '#']))
            .unwrap_or(false)
    });
    let mut out = String::new();
    match start {
        Some(s) => {
            // The block runs to the next column-0 line that is not blank.
            let mut end = lines.len();
            for (i, l) in lines.iter().enumerate().skip(s + 1) {
                if !l.is_empty() && !l.starts_with([' ', '\t']) {
                    end = i;
                    break;
                }
            }
            // Keep blank lines that separated this block from what follows.
            let mut keep_from = end;
            while keep_from > s + 1 && lines[keep_from - 1].trim().is_empty() {
                keep_from -= 1;
            }
            for l in &lines[..s] {
                out.push_str(l);
                out.push('\n');
            }
            out.push_str(&block);
            for l in &lines[keep_from..] {
                out.push_str(l);
                out.push('\n');
            }
        }
        None => {
            out.push_str(existing);
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&block);
        }
    }
    // The result must still be YAML, and its home must be what we meant to write.
    let parsed: Value = serde_yaml::from_str(&out).map_err(|e| e.to_string())?;
    let written: Home = serde_json::from_value(parsed.get("home").cloned().unwrap_or(Value::Null))
        .map_err(|e| e.to_string())?;
    if &written != home {
        return Err("govbot.yml would not read back correctly; left unchanged".into());
    }
    Ok(out)
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("yml.tmp");
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)
}

// ----- CLI entry --------------------------------------------------------------------

pub struct Options {
    pub vintage: String,
    pub manual: Vec<String>,
    pub fixture: Option<String>,
    pub dry_run: bool,
    pub base_url: Option<String>,
}

fn read_address() -> Result<String, LocateError> {
    let mut stdin = std::io::stdin();
    let mut raw = String::new();
    if stdin.is_terminal() {
        eprintln!("Type your address and press Enter. It is sent to the U.S. Census Bureau and not saved.");
        std::io::stdin()
            .read_line(&mut raw)
            .map_err(|_| LocateError::new(EXIT_USAGE, "could not read the address from stdin"))?;
    } else {
        stdin
            .read_to_string(&mut raw)
            .map_err(|_| LocateError::new(EXIT_USAGE, "could not read the address from stdin"))?;
    }
    let address = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if address.is_empty() {
        return Err(LocateError::new(
            EXIT_USAGE,
            "no address on stdin; run: echo \"<address>\" | govbot locate  (or use --manual)",
        ));
    }
    Ok(address)
}

/// Resolve a [`Home`] the way the CLI does, with the clock passed in.
pub fn resolve(opts: &Options, now: DateTime<Utc>) -> Result<Home, LocateError> {
    if !opts.manual.is_empty() {
        return home_from_manual(&opts.manual, now);
    }
    let vintage = resolve_vintage(&opts.vintage, now.date_naive());
    let body: Value = if let Some(path) = &opts.fixture {
        let text = fs::read_to_string(path)
            .map_err(|_| LocateError::new(EXIT_USAGE, format!("could not read fixture {path}")))?;
        serde_json::from_str(&text)
            .map_err(|_| LocateError::new(EXIT_USAGE, format!("fixture {path} is not JSON")))?
    } else {
        let address = read_address()?;
        geocode(&address, &vintage, opts.base_url.as_deref())?
    };
    home_from_response(&body, &vintage, now)
}

/// Run `govbot locate`; returns the process exit code.
pub fn run(opts: &Options) -> i32 {
    let home = match resolve(opts, Utc::now()) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("govbot locate: {}", e.message);
            if e.code == EXIT_NO_MATCH {
                eprintln!("Check the street and ZIP code, or skip the lookup: govbot locate --manual mn sldu:65 sldl:65b cd:4");
            }
            return e.code;
        }
    };
    if home.divisions.is_empty() {
        eprintln!(
            "govbot locate: the geocoder returned no legislative districts for that address."
        );
    }
    // A dry run is what an app calls: it also gets the point, once, on stdout.
    let mut shown = match serde_json::to_value(&home) {
        Ok(v) => v,
        Err(_) => return 1,
    };
    if let (true, Some(p), Some(o)) = (opts.dry_run, home.point, shown.as_object_mut()) {
        o.insert("point".into(), serde_json::json!({ "lat": p.lat, "lon": p.lon }));
    }
    match serde_json::to_string_pretty(&shown) {
        Ok(json) => println!("{json}"),
        Err(_) => return 1,
    }
    if opts.dry_run {
        return 0;
    }
    let path = Path::new("govbot.yml");
    let existing = fs::read_to_string(path).unwrap_or_default();
    let result = splice_home(&existing, &home)
        .and_then(|text| write_atomic(path, &text).map_err(|e| e.to_string()));
    match result {
        Ok(()) => {
            eprintln!("Saved your district numbers to govbot.yml (the address was not saved).");
            0
        }
        Err(m) => {
            eprintln!("govbot locate: could not update govbot.yml: {m}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn fixture(name: &str) -> Value {
        let p = format!(
            "{}/tests/fixtures/census/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap()
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 29, 12, 0, 0).unwrap()
    }

    fn ocds(h: &Home) -> Vec<&str> {
        h.divisions.iter().map(|d| d.ocd.as_str()).collect()
    }

    #[test]
    fn vintage_switches_on_seating_day() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        assert_eq!(resolve_vintage("auto", d(2026, 11, 29)), "ACS2025_Current");
        assert_eq!(resolve_vintage("auto", d(2027, 1, 2)), "ACS2025_Current");
        assert_eq!(resolve_vintage("auto", d(2027, 1, 3)), "Current_Current");
        assert_eq!(resolve_vintage("auto", d(2028, 6, 1)), "Current_Current");
        assert_eq!(
            resolve_vintage("ACS2026_Current", d(2026, 1, 1)),
            "ACS2026_Current"
        );
    }

    #[test]
    fn minnesota_both_vintages() {
        let a = home_from_response(&fixture("mn_acs2025"), "ACS2025_Current", now()).unwrap();
        let c = home_from_response(&fixture("mn_current"), "Current_Current", now()).unwrap();
        let want = vec![
            "ocd-division/country:us/state:mn/sldu:65",
            "ocd-division/country:us/state:mn/sldl:65b",
            "ocd-division/country:us/state:mn/cd:4",
        ];
        assert_eq!(ocds(&a), want);
        assert_eq!(ocds(&c), want);
        // Layer names differ by vintage; the suffix match found both.
        assert_eq!(
            a.divisions[0].layer,
            "2024 State Legislative Districts - Upper"
        );
        assert_eq!(
            c.divisions[0].layer,
            "2026 State Legislative Districts - Upper"
        );
        assert_eq!(a.divisions[2].layer, "119th Congressional Districts");
        assert_eq!(c.divisions[2].layer, "120th Congressional Districts");
    }

    #[test]
    fn nebraska_is_unicameral() {
        let h = home_from_response(&fixture("ne"), "ACS2025_Current", now()).unwrap();
        assert_eq!(h.state, "ne");
        assert!(h.divisions.iter().all(|d| d.kind != "sldl"));
        assert_eq!(h.divisions.len(), 2);
    }

    #[test]
    fn dc_records_only_the_layers_it_has() {
        let h = home_from_response(&fixture("dc"), "ACS2025_Current", now()).unwrap();
        assert_eq!(h.state, "dc");
        assert_eq!(
            ocds(&h),
            vec![
                "ocd-division/country:us/state:dc/sldu:2",
                "ocd-division/country:us/state:dc/cd:at-large"
            ]
        );
    }

    #[test]
    fn named_districts_pass_through_as_slugs() {
        let ma = home_from_response(&fixture("ma"), "ACS2025_Current", now()).unwrap();
        assert_eq!(
            ocds(&ma),
            vec![
                "ocd-division/country:us/state:ma/sldu:norfolk_and_suffolk",
                "ocd-division/country:us/state:ma/sldl:14th_suffolk",
                "ocd-division/country:us/state:ma/cd:7"
            ]
        );
        let vt = home_from_response(&fixture("vt"), "ACS2025_Current", now()).unwrap();
        assert_eq!(
            ocds(&vt),
            vec![
                "ocd-division/country:us/state:vt/sldu:washington",
                "ocd-division/country:us/state:vt/sldl:washington-4",
                "ocd-division/country:us/state:vt/cd:at-large"
            ]
        );
    }

    #[test]
    fn at_large_spellings() {
        let cd = DistrictKind::Congressional;
        for s in [
            "00",
            "0",
            "98",
            "At Large",
            "Congressional District (at Large)",
            "Delegate District (at Large)",
        ] {
            assert_eq!(district_segment(cd, s).unwrap(), "at-large", "{s}");
        }
        assert_eq!(district_segment(cd, "04").unwrap(), "4");
        assert_eq!(
            district_segment(DistrictKind::StateUpper, "065").unwrap(),
            "65"
        );
        assert_eq!(
            district_segment(DistrictKind::StateLower, "07B").unwrap(),
            "7b"
        );
        // A state legislative "00" is not an at-large seat.
        assert_eq!(
            district_segment(DistrictKind::StateLower, "00").unwrap(),
            "0"
        );
        assert!(district_segment(cd, "  ").is_none());
    }

    #[test]
    fn no_match_and_bad_shapes() {
        let e = home_from_response(&fixture("no_match"), "ACS2025_Current", now()).unwrap_err();
        assert_eq!(e.code, EXIT_NO_MATCH);
        let e = home_from_response(&serde_json::json!({"nope": 1}), "x", now()).unwrap_err();
        assert_eq!(e.code, EXIT_NETWORK);
    }

    #[test]
    fn response_extras_never_reach_the_result() {
        let h = home_from_response(&fixture("mn_acs2025"), "ACS2025_Current", now()).unwrap();
        let out = serde_json::to_string(&h).unwrap();
        for leak in [
            "KELLOGG",
            "Kellogg",
            "345",
            "55102",
            "93.10",
            "44.94",
            "tigerLine",
            "Counties",
            "27",
        ] {
            assert!(!out.contains(leak), "leaked {leak}: {out}");
        }
    }

    #[test]
    fn the_point_is_kept_for_the_caller_but_never_saved() {
        let h = home_from_response(&fixture("mn_acs2025"), "ACS2025_Current", now()).unwrap();
        let p = h.point.expect("the fixture has coordinates");
        assert!((p.lat - 44.94).abs() < 0.1 && (p.lon + 93.10).abs() < 0.1, "{p:?}");
        // Not in the JSON of the home, and not in what is written to govbot.yml.
        assert!(!serde_json::to_string(&h).unwrap().contains("point"));
        let yml = splice_home("", &h).unwrap();
        assert!(!yml.contains("point") && !yml.contains("44.9"), "{yml}");
    }

    #[test]
    fn manual_validates() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let h = home_from_manual(&args(&["MN", "sldu:65", "sldl:65B", "cd:4"]), now()).unwrap();
        assert_eq!(h.state, "mn");
        assert_eq!(
            h.divisions[1].ocd,
            "ocd-division/country:us/state:mn/sldl:65b"
        );
        assert_eq!(h.divisions[0].vintage, "manual");
        for bad in [
            args(&[]),
            args(&["zz", "cd:1"]),
            args(&["mn"]),
            args(&["mn", "65"]),
            args(&["mn", "house:4"]),
            args(&["mn", "cd:4", "cd:5"]),
            args(&["ne", "sldl:4"]),
            args(&["mn", "cd:"]),
        ] {
            assert_eq!(
                home_from_manual(&bad, now()).unwrap_err().code,
                EXIT_USAGE,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn base_url_is_loopback_only() {
        assert!(endpoint_allowed("http://127.0.0.1:8080/x"));
        assert!(!endpoint_allowed("http://example.com/x"));
        assert!(!endpoint_allowed("https://evil.test/x"));
    }

    fn home() -> Home {
        home_from_response(&fixture("mn_acs2025"), "ACS2025_Current", now()).unwrap()
    }

    #[test]
    fn splice_appends_and_keeps_comments() {
        let before = "# my config\nrepos:\n  - mn  # Minnesota\ncustom_key: 1\n";
        let after = splice_home(before, &home()).unwrap();
        assert!(after.starts_with(before));
        assert!(after.contains("\nhome:\n"));
        let again = splice_home(&after, &home()).unwrap();
        assert_eq!(again, after, "second run is idempotent");
    }

    #[test]
    fn splice_replaces_existing_block_only() {
        let before = "# top\nhome:\n  state: il\n  divisions: []\n  resolved_at: \"2020-01-01T00:00:00Z\"\n\n# tags below\ntags:\n  a: 1\n";
        let after = splice_home(before, &home()).unwrap();
        assert!(after.starts_with("# top\nhome:\n  state: mn\n"));
        assert!(after.contains("\n\n# tags below\ntags:\n  a: 1\n"));
        assert!(!after.contains("state: il"));
        assert_eq!(after.matches("home:").count(), 1);
    }

    #[test]
    fn splice_into_empty_file() {
        let after = splice_home("", &home()).unwrap();
        assert!(after.starts_with("home:\n"));
    }

    #[test]
    fn snapshots() {
        let mut all = BTreeMap::new();
        for (name, vintage) in [
            ("mn_acs2025", "ACS2025_Current"),
            ("mn_current", "Current_Current"),
            ("ne", "ACS2025_Current"),
            ("dc", "ACS2025_Current"),
            ("ma", "ACS2025_Current"),
            ("vt", "ACS2025_Current"),
            ("wy", "ACS2025_Current"),
        ] {
            all.insert(
                name,
                home_from_response(&fixture(name), vintage, now()).unwrap(),
            );
        }
        insta::assert_json_snapshot!(all);
    }
}
