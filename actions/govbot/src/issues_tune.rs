//! Tuning one issue's definition, for "Improve tagging quality".
//!
//! - `show`: the definition in `govbot.yml`, whether it is a built-in one changed on this computer,
//!   and its history.
//! - `score_stream`: score bills against the current definition and a proposed one, writing nothing.
//!   Every bill gets a fixed `train` or `heldout` split, so a proposal is judged on bills that were
//!   not used to write it.
//! - `replace` and `undo`: change the definition and keep a changelog beside the data
//!   (`govbot_data/issues/changelog.jsonl`), so every change can be read and taken back.
//!
//! An issue is about a topic, not a stance: these only change which bills count as about it.

use crate::embeddings::{find_matching_keywords, ScoreBreakdown, TagDefinition};
use crate::issues::{definition, edit_tags, existing_topics, fingerprint, write_atomic, PRESETS};
use crate::selectors::{exclude_text, keyword_text};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value as Json};
use serde_yaml::{Mapping, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// The fields a definition may have, as `govbot tag` reads them.
const FIELDS: &[&str] = &["description", "examples", "include_keywords", "exclude_keywords", "negative_examples", "threshold"];
/// The changelog keeps evidence up to this size; more is cut, so one change can't fill the disk.
const MAX_EVIDENCE: usize = 64 * 1024;

fn changelog(yml: &Path) -> PathBuf {
    let dir = yml.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    dir.join("govbot_data").join("issues").join("changelog.jsonl")
}

/// The topic's definition as written in `govbot.yml`.
fn current(yml: &Path, slug: &str) -> Result<Mapping> {
    let (text, names) = existing_topics(yml)?;
    if !names.iter().any(|n| n == slug) {
        bail!("there is no topic named '{slug}' in {}", yml.display());
    }
    let doc: Value = serde_yaml::from_str(&text)?;
    match doc.get("tags").and_then(|t| t.get(slug)) {
        Some(Value::Mapping(m)) => Ok(m.clone()),
        _ => bail!("'{slug}' in {} is not a definition (it needs a description and keywords)", yml.display()),
    }
}

fn builtin(slug: &str) -> Option<Mapping> {
    let p = PRESETS.iter().find(|p| p.slug == slug)?;
    match definition(p) {
        Value::Mapping(m) => Some(m),
        _ => None,
    }
}

fn fp(m: &Mapping) -> String {
    fingerprint(&Value::Mapping(m.clone()))
}

fn strings(m: &Mapping, key: &str, max: usize, keyword: bool) -> Result<Option<Vec<String>>> {
    let Some(v) = m.get(key) else { return Ok(None) };
    let Value::Sequence(items) = v else { bail!("{key} must be a list") };
    if items.len() > max {
        bail!("{key} has {} entries; the most is {max}", items.len());
    }
    let mut out: Vec<String> = Vec::new();
    for it in items {
        let Some(s) = it.as_str() else { bail!("every entry of {key} must be text") };
        let s = if keyword { s.trim().to_lowercase() } else { s.trim().to_string() };
        if s.is_empty() || s.len() > 200 {
            bail!("an entry of {key} is empty or longer than 200 characters");
        }
        if keyword && s.trim_end_matches('*').chars().filter(|c| c.is_alphanumeric()).count() < 3 {
            bail!("the keyword '{s}' is too short: it would match almost every bill");
        }
        if !out.contains(&s) {
            out.push(s);
        }
    }
    Ok(Some(out))
}

/// Check a proposed definition and write it the way `govbot tag` reads it: keywords trimmed,
/// lowercased and without repeats. Unknown fields are refused rather than kept, so a typo
/// ("include_keyword") can't silently leave a topic with no keywords.
pub fn check_definition(m: &Mapping) -> Result<Mapping> {
    let unknown: Vec<String> = m.keys().filter_map(|k| k.as_str()).filter(|k| !FIELDS.contains(k)).map(String::from).collect();
    if !unknown.is_empty() {
        bail!("unknown field(s) {}; a definition has {}", unknown.join(", "), FIELDS.join(", "));
    }
    let description = m.get("description").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if description.is_empty() || description.len() > 1000 {
        bail!("a definition needs a description of what the topic covers (up to 1000 characters)");
    }
    let include = strings(m, "include_keywords", 200, true)?.unwrap_or_default();
    if include.is_empty() {
        bail!("a definition needs include_keywords: without them bill titles are too short to match");
    }
    let threshold = match m.get("threshold") {
        None => crate::issues::THRESHOLD,
        Some(v) => v.as_f64().context("threshold must be a number")?,
    };
    if !(0.5..=0.95).contains(&threshold) {
        bail!("threshold must be between 0.5 and 0.95 (the built-in topics use {})", crate::issues::THRESHOLD);
    }
    let list = |v: Vec<String>| Value::Sequence(v.into_iter().map(Value::from).collect());
    let mut out = Mapping::new();
    out.insert("description".into(), description.into());
    if let Some(e) = strings(m, "examples", 20, false)? {
        out.insert("examples".into(), list(e));
    }
    out.insert("include_keywords".into(), list(include));
    if let Some(e) = strings(m, "exclude_keywords", 200, true)? {
        out.insert("exclude_keywords".into(), list(e));
    }
    if let Some(e) = strings(m, "negative_examples", 20, false)? {
        out.insert("negative_examples".into(), list(e));
    }
    out.insert("threshold".into(), Value::from(threshold));
    Ok(out)
}

/// Read a definition file (YAML or JSON), or the word `builtin` for the built-in definition.
pub fn read_definition(slug: &str, with: &str) -> Result<Mapping> {
    if with == "builtin" {
        return builtin(slug).with_context(|| format!("'{slug}' is not a built-in topic"));
    }
    let text = std::fs::read_to_string(with).with_context(|| format!("could not read {with}"))?;
    match serde_yaml::from_str::<Value>(&text).with_context(|| format!("{with} is not YAML or JSON"))? {
        Value::Mapping(m) => check_definition(&m),
        _ => bail!("{with} must hold one definition: description, include_keywords, exclude_keywords, threshold"),
    }
}

/// The fields in the order `govbot issues` writes them (the changelog's JSON sorts them), then any
/// others as they come.
fn in_field_order(m: &Mapping) -> Mapping {
    let mut out = Mapping::new();
    for f in FIELDS {
        if let Some(v) = m.get(*f) {
            out.insert((*f).into(), v.clone());
        }
    }
    for (k, v) in m {
        if !out.contains_key(k) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn to_tag(name: &str, m: &Mapping) -> TagDefinition {
    let list = |k: &str| -> Vec<String> {
        m.get(k).and_then(Value::as_sequence).map(|s| s.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
    };
    TagDefinition {
        name: name.into(),
        description: m.get("description").and_then(Value::as_str).unwrap_or("").into(),
        examples: list("examples"),
        include_keywords: list("include_keywords"),
        exclude_keywords: list("exclude_keywords"),
        negative_examples: list("negative_examples"),
        threshold: m.get("threshold").and_then(Value::as_f64).unwrap_or(crate::issues::THRESHOLD) as f32,
    }
}

/// The current definition (named `current`) and, if given, the proposed one (`proposed`), for a scorer.
pub fn tags_for_scoring(yml: &Path, slug: &str, with: Option<&str>) -> Result<Vec<TagDefinition>> {
    let mut tags = vec![to_tag("current", &current(yml, slug)?)];
    if let Some(w) = with {
        tags.push(to_tag("proposed", &read_definition(slug, w)?));
    }
    Ok(tags)
}

fn yaml_to_json(m: &Mapping) -> Json {
    serde_json::to_value(Value::Mapping(m.clone())).unwrap_or(Json::Null)
}

fn read_log(yml: &Path) -> Result<Vec<Json>> {
    let text = match std::fs::read_to_string(changelog(yml)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e).context("could not read the issues changelog"),
    };
    // A line cut short by a crash is skipped, not fatal: the rest of the history still counts.
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

fn append_log(yml: &Path, entry: &Json) -> Result<()> {
    let path = changelog(yml);
    std::fs::create_dir_all(path.parent().unwrap()).context("could not make govbot_data/issues")?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).with_context(|| format!("could not open {}", path.display()))?;
    writeln!(f, "{entry}")?;
    Ok(())
}

/// What `--show` prints.
pub fn show(yml: &Path, slug: &str) -> Result<Json> {
    let def = current(yml, slug)?;
    let built = builtin(slug);
    let history: Vec<Json> = read_log(yml)?.into_iter().filter(|e| e["slug"] == slug).collect();
    Ok(json!({
        "slug": slug,
        "definition": yaml_to_json(&def),
        "fingerprint": fp(&def),
        "builtin": built.as_ref().map(|b| json!({"definition": yaml_to_json(b), "fingerprint": fp(b)})),
        "tuned": built.as_ref().is_some_and(|b| fp(b) != fp(&def)),
        "history": history,
    }))
}

#[derive(Debug, Serialize)]
pub struct Replaced {
    pub slug: String,
    /// False when the new definition equals the current one; nothing was written.
    pub changed: bool,
    pub old_fingerprint: String,
    pub new_fingerprint: String,
    /// The changelog entry's number, for `--undo`.
    pub entry: Option<u64>,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn write_definition(yml: &Path, slug: &str, def: &Mapping) -> Result<()> {
    let (text, _) = existing_topics(yml)?;
    let edited = match crate::issues::replace_in_place(&text, slug, def) {
        Some(t) => t,
        None => edit_tags(&text, &[(slug.to_string(), def.clone())], &[slug.to_string()])?,
    };
    write_atomic(yml, &edited)
}

/// Replace a topic's definition and record the change. The topic must exist: a new one is made
/// with `--define` or `--add`.
pub fn replace(yml: &Path, slug: &str, new: &Mapping, evidence: Option<Json>) -> Result<Replaced> {
    let old = current(yml, slug)?;
    let new = check_definition(new)?;
    let (old_fp, new_fp) = (fp(&old), fp(&new));
    if old_fp == new_fp {
        return Ok(Replaced { slug: slug.into(), changed: false, old_fingerprint: old_fp, new_fingerprint: new_fp, entry: None });
    }
    let evidence = evidence.map(|e| {
        let s = e.to_string();
        if s.len() > MAX_EVIDENCE { json!({"cut": true, "start": s.chars().take(MAX_EVIDENCE).collect::<String>()}) } else { e }
    });
    let n = read_log(yml)?.iter().filter_map(|e| e["n"].as_u64()).max().unwrap_or(0) + 1;
    // The log line goes first: a change on disk with no record could not be undone.
    append_log(yml, &json!({"n": n, "at": now(), "slug": slug, "action": "replace", "old": yaml_to_json(&old), "new": yaml_to_json(&new), "old_fingerprint": old_fp, "new_fingerprint": new_fp, "evidence": evidence}))?;
    write_definition(yml, slug, &new)?;
    Ok(Replaced { slug: slug.into(), changed: true, old_fingerprint: old_fp, new_fingerprint: new_fp, entry: Some(n) })
}

/// Put back the definition from before the latest change that is still in effect. Refused when the
/// topic was edited by hand since, so an undo never throws away a change it has no record of.
pub fn undo(yml: &Path, slug: &str) -> Result<Replaced> {
    let now_def = current(yml, slug)?;
    let now_fp = fp(&now_def);
    let log = read_log(yml)?;
    let undone: Vec<u64> = log.iter().filter(|e| e["action"] == "undo").filter_map(|e| e["undoes"].as_u64()).collect();
    let Some(last) = log.iter().rev().find(|e| e["slug"] == slug && e["action"] == "replace" && !e["n"].as_u64().is_some_and(|n| undone.contains(&n))) else {
        bail!("'{slug}' has no change to undo");
    };
    if last["new_fingerprint"] != now_fp.as_str() {
        bail!("'{slug}' was edited after the last recorded change, so undo would lose that edit; edit govbot.yml by hand instead");
    }
    let Value::Mapping(old) = serde_yaml::to_value(&last["old"])? else { bail!("the changelog entry for '{slug}' has no old definition") };
    let old = in_field_order(&old);
    let old_fp = fp(&old);
    let n = log.iter().filter_map(|e| e["n"].as_u64()).max().unwrap_or(0) + 1;
    append_log(yml, &json!({"n": n, "at": now(), "slug": slug, "action": "undo", "undoes": last["n"], "old": yaml_to_json(&now_def), "new": last["old"], "old_fingerprint": now_fp, "new_fingerprint": old_fp}))?;
    write_definition(yml, slug, &old)?;
    Ok(Replaced { slug: slug.into(), changed: true, old_fingerprint: now_fp, new_fingerprint: old_fp, entry: Some(n) })
}

/// A bill's fixed split: about half are `train` (shown to whoever writes a proposal) and half
/// `heldout` (only used to measure it). Fixed by the bill id, so every run agrees.
pub fn split(bill_id: &str) -> &'static str {
    use sha2::{Digest, Sha256};
    if Sha256::digest(bill_id.as_bytes())[0] % 2 == 0 { "train" } else { "heldout" }
}

fn verdict(tag: &TagDefinition, s: &ScoreBreakdown, ex_text: &str) -> Json {
    let excluded = if tag.exclude_keywords.is_empty() { vec![] } else { find_matching_keywords(ex_text, &tag.exclude_keywords) };
    json!({
        "score": (s.final_score * 1000.0).round() / 1000.0,
        "match": s.final_score >= tag.threshold as f64,
        "keywords": s.keyword_match,
        "excluded_by": excluded,
    })
}

/// Score without the model: a keyword match counts as the threshold, as `govbot tag` does when the
/// model can't load.
pub fn keyword_scores(value: &Json, tags: &[TagDefinition]) -> Vec<(String, ScoreBreakdown)> {
    let (kw, ex) = (keyword_text(value), exclude_text(value));
    tags.iter()
        .map(|t| {
            let blocked = !t.exclude_keywords.is_empty() && !find_matching_keywords(&ex, &t.exclude_keywords).is_empty();
            let hits = if blocked { vec![] } else { find_matching_keywords(&kw, &t.include_keywords) };
            let score = if hits.is_empty() { 0.0 } else { t.threshold as f64 };
            (t.name.clone(), ScoreBreakdown { final_score: score, base_embedding: None, example_similarity: None, keyword_match: hits, negative_penalty: 0.0 })
        })
        .collect()
}

/// A `govbot query catalog` row (`{id, bill, title, url, state, session, ...}`) as the bill entry
/// `govbot tag` sees: the title under `bill`. Anything else is taken as a `govbot logs` line.
fn as_entry(v: Json) -> Json {
    if v.get("bill").is_some_and(Json::is_string) && v.get("title").is_some() {
        return json!({
            "id": v["id"], "bill": {"title": v["title"], "identifier": v["bill"]},
            "url": v["url"], "state": v["state"], "session": v["session"],
        });
    }
    v
}

/// The bills on stdin, one JSON value each: `govbot logs --join bill` lines, rows of `govbot query
/// catalog` one per line, or `govbot query catalog`'s own output as it prints it (`{"bills": [...]}`),
/// so it can be piped straight in with no jq or script in between. A stream of lines is read as it
/// comes; only a whole catalog document is read in full.
fn bills_in<'a>(mut input: impl BufRead + 'a) -> Result<Box<dyn Iterator<Item = Result<Json>> + 'a>> {
    let mut first = String::new();
    loop {
        first.clear();
        if input.read_line(&mut first)? == 0 {
            return Ok(Box::new(std::iter::empty()));
        }
        if !first.trim().is_empty() {
            break;
        }
    }
    let whole = |text: &str| -> Option<Vec<Json>> {
        match serde_json::from_str::<Json>(text).ok()? {
            Json::Object(mut o) => match o.remove("bills") {
                Some(Json::Array(bills)) => Some(bills),
                _ => None,
            },
            Json::Array(bills) => Some(bills),
            _ => None,
        }
    };
    let line_parses = serde_json::from_str::<Json>(first.trim()).is_ok();
    if line_parses {
        if let Some(bills) = whole(first.trim()) {
            return Ok(Box::new(bills.into_iter().map(Ok)));
        }
        // A line that isn't JSON is skipped, as before.
        let lines = std::iter::once(Ok(first)).chain(input.lines());
        return Ok(Box::new(lines.filter_map(|l| match l {
            Ok(l) => serde_json::from_str::<Json>(l.trim()).ok().map(Ok),
            Err(e) => Some(Err(e.into())),
        })));
    }
    // A pretty-printed document (its first line is only "{"): read the rest and take its bills.
    let mut text = first;
    input.read_to_string(&mut text)?;
    let bills = whole(&text).context("stdin is neither JSON lines nor a `govbot query catalog` document")?;
    Ok(Box::new(bills.into_iter().map(Ok)))
}

/// Read bills (see `bills_in`) and write one JSON line per bill with its score under each
/// definition. A bill appears once however many log entries it has. Returns how many were written.
pub fn score_stream(
    input: impl BufRead,
    mut out: impl Write,
    tags: &[TagDefinition],
    mut scorer: impl FnMut(&Json) -> Result<Vec<(String, ScoreBreakdown)>>,
) -> Result<usize> {
    let mut seen = std::collections::HashSet::new();
    for v in bills_in(input)? {
        let v = as_entry(v?);
        let Some(id) = v.get("id").and_then(Json::as_str) else { continue };
        if !seen.insert(id.to_string()) {
            continue;
        }
        let bill = v.get("bill").unwrap_or(&Json::Null);
        let session = v.pointer("/sources/log").and_then(Json::as_str).and_then(crate::layout::path_info);
        let scores = scorer(&v)?;
        let ex = exclude_text(&v);
        let url = [v.get("url"), bill.pointer("/sources/0/url"), v.pointer("/log/action/sources/0/url")].into_iter().flatten().find(|u| u.is_string());
        let mut row = json!({
            "id": id,
            "title": bill.get("title").and_then(Json::as_str).unwrap_or(""),
            "identifier": bill.get("identifier"),
            "state": session.as_ref().map(|s| Json::from(s.1.clone())).unwrap_or_else(|| v["state"].clone()),
            "session": session.as_ref().map(|s| Json::from(s.2.clone())).unwrap_or_else(|| v["session"].clone()),
            "url": url,
            "split": split(id),
        });
        for t in tags {
            if let Some((_, s)) = scores.iter().find(|(n, _)| *n == t.name) {
                row[t.name.as_str()] = verdict(t, s, &ex);
            }
        }
        writeln!(out, "{row}")?;
    }
    Ok(seen.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(def: &str) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let yml = d.path().join("govbot.yml");
        std::fs::write(&yml, format!("# mine\nrepos: [il]\ntags:\n  housing:\n{def}\n  # keep me\n  schools:\n    description: s\n    include_keywords: [school]\n    threshold: 0.72\n")).unwrap();
        (d, yml)
    }
    const HOUSING: &str = "    description: Housing\n    include_keywords: [housing, tenant]\n    threshold: 0.72";

    fn def(y: &str) -> Mapping {
        serde_yaml::from_str(y).unwrap()
    }

    #[test]
    fn a_definition_is_checked_and_normalised() {
        let m = check_definition(&def("description: ' Rent '\ninclude_keywords: [' Tenant', tenant, evict*]\nexclude_keywords: [commend*]")).unwrap();
        assert_eq!(m.get("include_keywords").unwrap(), &Value::Sequence(vec!["tenant".into(), "evict*".into()]));
        assert_eq!(m.get("threshold").unwrap().as_f64(), Some(0.72));
        for bad in [
            "description: x\ninclude_keyword: [a]",
            "description: ''\ninclude_keywords: [rent]",
            "description: x\ninclude_keywords: []",
            "description: x\ninclude_keywords: [ab*]",
            "description: x\ninclude_keywords: [rent]\nthreshold: 0.2",
        ] {
            assert!(check_definition(&def(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn replace_writes_the_topic_keeps_the_rest_and_logs_the_change() {
        let (_d, yml) = workspace(HOUSING);
        let r = replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing, tenant, eviction]\nexclude_keywords: [housing authority bonds]"), Some(json!({"precision": [0.5, 0.9]}))).unwrap();
        assert!(r.changed && r.entry == Some(1));
        let text = std::fs::read_to_string(&yml).unwrap();
        assert!(text.contains("eviction") && text.contains("# keep me") && text.contains("repos: [il]") && text.contains("school"), "{text}");
        let s = show(&yml, "housing").unwrap();
        assert_eq!(s["history"][0]["old"]["include_keywords"], json!(["housing", "tenant"]));
        assert_eq!(s["history"][0]["evidence"]["precision"], json!([0.5, 0.9]));
        assert_eq!(s["fingerprint"], json!(r.new_fingerprint));
        // The same definition again changes nothing and logs nothing.
        let again = replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing, tenant, eviction]\nexclude_keywords: [housing authority bonds]"), None).unwrap();
        assert!(!again.changed);
        assert_eq!(read_log(&yml).unwrap().len(), 1);
        assert!(replace(&yml, "nope", &def("description: x\ninclude_keywords: [rent]"), None).is_err());
    }

    #[test]
    fn undo_steps_back_one_change_at_a_time_and_refuses_after_a_hand_edit() {
        let (_d, yml) = workspace(HOUSING);
        let first = fp(&current(&yml, "housing").unwrap());
        let a = replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing, rent]"), None).unwrap();
        replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing, rent, eviction]"), None).unwrap();
        assert_eq!(undo(&yml, "housing").unwrap().new_fingerprint, a.new_fingerprint);
        assert_eq!(undo(&yml, "housing").unwrap().new_fingerprint, first);
        let text = std::fs::read_to_string(&yml).unwrap();
        assert!(text.starts_with("# mine\nrepos: [il]\ntags:\n  housing:\n") && text.contains("  # keep me\n  schools:"), "in place, comments kept: {text}");
        assert!(undo(&yml, "housing").is_err(), "nothing left to undo");
        replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing, rent]"), None).unwrap();
        let text = std::fs::read_to_string(&yml).unwrap().replace("- rent", "- renters");
        std::fs::write(&yml, text).unwrap();
        assert!(undo(&yml, "housing").unwrap_err().to_string().contains("edited after"));
    }

    #[test]
    fn a_built_in_topic_changed_here_shows_as_tuned_and_can_go_back() {
        let d = tempfile::tempdir().unwrap();
        let yml = d.path().join("govbot.yml");
        crate::issues::add(&yml, &["housing".into()]).unwrap();
        assert_eq!(show(&yml, "housing").unwrap()["tuned"], json!(false));
        replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing]"), None).unwrap();
        assert_eq!(show(&yml, "housing").unwrap()["tuned"], json!(true));
        // `--add` leaves a tuned topic alone.
        assert_eq!(crate::issues::add(&yml, &["housing".into()]).unwrap().existing, vec!["housing".to_string()]);
        replace(&yml, "housing", &read_definition("housing", "builtin").unwrap(), None).unwrap();
        assert_eq!(show(&yml, "housing").unwrap()["tuned"], json!(false));
        // Undo after a change to a built-in topic gives back the very same file.
        let before = std::fs::read_to_string(&yml).unwrap();
        replace(&yml, "housing", &def("description: Housing\ninclude_keywords: [housing]"), None).unwrap();
        undo(&yml, "housing").unwrap();
        assert_eq!(std::fs::read_to_string(&yml).unwrap(), before);
    }

    #[test]
    fn scoring_gives_each_bill_once_with_both_definitions_and_a_fixed_split() {
        let (_d, yml) = workspace(HOUSING);
        let p = yml.with_file_name("prop.yml");
        std::fs::write(&p, "description: Housing\ninclude_keywords: [housing, tenant, eviction]\nexclude_keywords: [commend*]\n").unwrap();
        let tags = tags_for_scoring(&yml, "housing", Some(p.to_str().unwrap())).unwrap();
        let bill = |id: &str, title: &str| json!({"id": id, "bill": {"title": title, "identifier": id}, "sources": {"log": "country:us/state:il/sessions/104th/logs/x.json"}}).to_string();
        let catalog_row = json!({"bill": "HB3", "id": "b3", "title": "Highway funding", "url": "https://ilga.gov/x", "state": "il", "session": "104th", "sponsors": ["A"]}).to_string();
        let input = [bill("b1", "Eviction notice periods"), bill("b1", "Eviction notice periods"), bill("b2", "Commending tenant organizers"), catalog_row].join("\n");
        let mut out = Vec::new();
        let n = score_stream(input.as_bytes(), &mut out, &tags, |v| Ok(keyword_scores(v, &tags))).unwrap();
        assert_eq!(n, 3);
        let rows: Vec<Json> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0]["current"]["match"].clone(), rows[0]["proposed"]["match"].clone()), (json!(false), json!(true)));
        assert_eq!(rows[0]["proposed"]["keywords"], json!(["eviction"]));
        assert_eq!((rows[1]["current"]["match"].clone(), rows[1]["proposed"]["match"].clone()), (json!(true), json!(false)));
        assert_eq!(rows[1]["proposed"]["excluded_by"], json!(["commend*"]));
        assert_eq!(rows[1]["state"], json!("il"));
        assert_eq!((rows[2]["title"].clone(), rows[2]["identifier"].clone(), rows[2]["url"].clone(), rows[2]["session"].clone()), (json!("Highway funding"), json!("HB3"), json!("https://ilga.gov/x"), json!("104th")));
        for r in &rows {
            assert_eq!(r["split"], json!(split(r["id"].as_str().unwrap())));
        }
        // `govbot query catalog`'s own output pipes straight in, compact or pretty-printed: no jq.
        let catalog = json!({"bills": [{"bill": "HB4", "id": "b4", "title": "Tenant screening fees", "url": "u", "state": "il", "session": "104th"}, {"bill": "HB5", "id": "b5", "title": "Highway funding", "url": "u", "state": "il", "session": "104th"}]});
        for text in [catalog.to_string(), serde_json::to_string_pretty(&catalog).unwrap()] {
            let mut out = Vec::new();
            assert_eq!(score_stream(text.as_bytes(), &mut out, &tags, |v| Ok(keyword_scores(v, &tags))).unwrap(), 2);
            let rows: Vec<Json> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            assert_eq!((rows[0]["id"].clone(), rows[0]["proposed"]["keywords"].clone()), (json!("b4"), json!(["tenant"])));
        }
        assert!(score_stream("{\n  \"not\": \"bills\"\n}\n".as_bytes(), Vec::new(), &tags, |v| Ok(keyword_scores(v, &tags))).is_err());
        assert_eq!(score_stream("\n\n".as_bytes(), Vec::new(), &tags, |v| Ok(keyword_scores(v, &tags))).unwrap(), 0);
        let train = (0..200).filter(|i| split(&format!("ocd-bill/{i}")) == "train").count();
        assert!((70..130).contains(&train), "about half train: {train}");
    }
}
