//! The twelve issue chips ("housing", "schools", ...) as built-in topic definitions.
//!
//! One place for Govbot Desktop's chips and the MCP's `save_my_values`: a definition
//! needs `include_keywords` and a 0.72 threshold, or it matches no bills (bill titles are too
//! terse for the embedding alone). `govbot issues --add housing,schools` writes them into
//! `govbot.yml`; a topic the person already defined is left alone.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_yaml::{Mapping, Value};
use std::path::Path;

pub struct Preset {
    pub slug: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub example: &'static str,
    pub keywords: &'static [&'static str],
}

pub const THRESHOLD: f64 = 0.72;

pub const PRESETS: &[Preset] = &[
    Preset { slug: "housing", label: "Housing", description: "Housing, rent, tenants, landlords, eviction, affordable housing, mortgages, homelessness.", example: "Limits security deposits and rent increases for tenants", keywords: &["rent", "tenant", "landlord", "eviction", "affordable housing", "mortgage", "homeless", "housing"] },
    Preset { slug: "schools", label: "Schools", description: "Public schools, K-12 education, teachers, school funding, school meals, students.", example: "Funds free school meals for public school students", keywords: &["school", "teacher", "student", "education", "school district", "classroom"] },
    Preset { slug: "policing", label: "Policing", description: "Police, public safety, criminal justice, sentencing, prisons, surveillance.", example: "Requires body cameras and limits use of force by police", keywords: &["police", "law enforcement", "sentencing", "prison", "corrections", "body camera", "bail"] },
    Preset { slug: "climate", label: "Climate", description: "Climate change, clean energy, renewable energy, emissions, environment, pollution.", example: "Sets targets for clean energy and cuts greenhouse gas emissions", keywords: &["climate", "renewable", "emission", "clean energy", "solar", "pollution", "greenhouse"] },
    Preset { slug: "taxes", label: "Taxes", description: "Taxes, tax rates, property tax, income tax, tax credits, revenue.", example: "Creates a property tax credit for homeowners", keywords: &["tax", "taxes", "tax credit", "property tax", "income tax", "revenue"] },
    Preset { slug: "health", label: "Health", description: "Health care, hospitals, insurance, Medicaid, mental health, public health, prescription drugs.", example: "Caps insulin copays and regulates health insurance networks", keywords: &["health", "medicaid", "hospital", "insurance", "mental health", "prescription", "medical"] },
    Preset { slug: "transit", label: "Transit", description: "Public transit, buses, trains, roads, transportation funding, bike and pedestrian safety.", example: "Funds regional public transit and bus service", keywords: &["transit", "bus", "train", "rail", "transportation", "pedestrian", "bicycle"] },
    Preset { slug: "guns", label: "Guns", description: "Firearms, gun violence, gun safety, background checks, weapons.", example: "Requires background checks for firearm purchases", keywords: &["firearm", "gun", "weapon", "ammunition", "background check", "concealed carry"] },
    Preset { slug: "abortion", label: "Abortion", description: "Abortion, reproductive health, contraception, pregnancy, reproductive rights.", example: "Protects access to reproductive health care and contraception", keywords: &["abortion", "reproductive", "contraception", "pregnancy", "birth control"] },
    Preset { slug: "immigration", label: "Immigration", description: "Immigration, immigrants, refugees, visas, border, citizenship, deportation.", example: "Limits cooperation with federal immigration enforcement", keywords: &["immigra", "refugee", "visa", "citizenship", "deportation", "asylum"] },
    Preset { slug: "labor", label: "Labor", description: "Workers, wages, minimum wage, unions, labor rights, workplace safety, employment.", example: "Raises the minimum wage and protects workers organizing unions", keywords: &["wage", "union", "worker", "labor", "employee", "employer", "workplace"] },
    Preset { slug: "voting", label: "Voting", description: "Elections, voting rights, ballots, voter registration, redistricting, campaign finance.", example: "Expands vote by mail and automatic voter registration", keywords: &["election", "voter", "ballot", "voting", "redistrict", "campaign finance"] },
];

#[derive(Serialize)]
struct Listed {
    slug: &'static str,
    label: &'static str,
    description: &'static str,
    examples: Vec<&'static str>,
    include_keywords: &'static [&'static str],
    threshold: f64,
}

/// The presets as JSON, for apps that want to show them.
pub fn list_json() -> Value {
    let rows: Vec<Listed> = PRESETS
        .iter()
        .map(|p| Listed { slug: p.slug, label: p.label, description: p.description, examples: vec![p.example], include_keywords: p.keywords, threshold: THRESHOLD })
        .collect();
    serde_yaml::to_value(rows).unwrap_or(Value::Null)
}

fn definition(p: &Preset) -> Value {
    let mut m = Mapping::new();
    m.insert("description".into(), p.description.into());
    m.insert("examples".into(), Value::Sequence(vec![p.example.into()]));
    m.insert("include_keywords".into(), Value::Sequence(p.keywords.iter().map(|k| Value::from(*k)).collect()));
    m.insert("threshold".into(), Value::from(THRESHOLD));
    Value::Mapping(m)
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Added {
    pub added: Vec<String>,
    /// Already defined in govbot.yml, left as the person wrote them.
    pub existing: Vec<String>,
    /// Not one of the twelve; define these yourself.
    pub unknown: Vec<String>,
}

/// Add the named presets to the `tags:` of `yml` (created if missing). Other keys and
/// every topic already defined are kept.
pub fn add(yml: &Path, slugs: &[String]) -> Result<Added> {
    let mut doc: Value = match std::fs::read_to_string(yml) {
        Ok(text) if !text.trim().is_empty() => serde_yaml::from_str(&text).with_context(|| format!("{} is not valid YAML", yml.display()))?,
        _ => Value::Mapping(Mapping::new()),
    };
    let Value::Mapping(root) = &mut doc else { bail!("{} is not a YAML mapping", yml.display()) };
    let tags = root.entry("tags".into()).or_insert(Value::Mapping(Mapping::new()));
    if tags.is_null() {
        *tags = Value::Mapping(Mapping::new());
    }
    let Value::Mapping(tags) = tags else { bail!("`tags:` in {} must map each topic to its definition", yml.display()) };
    let mut out = Added { added: vec![], existing: vec![], unknown: vec![] };
    for raw in slugs {
        let slug = raw.trim().to_lowercase();
        if slug.is_empty() || out.added.contains(&slug) || out.existing.contains(&slug) {
            continue;
        }
        let Some(p) = PRESETS.iter().find(|p| p.slug == slug) else {
            out.unknown.push(slug);
            continue;
        };
        if tags.contains_key(p.slug) {
            out.existing.push(slug);
        } else {
            tags.insert(p.slug.into(), definition(p));
            out.added.push(slug);
        }
    }
    if !out.added.is_empty() {
        let tmp = yml.with_extension("yml.tmp");
        std::fs::write(&tmp, serde_yaml::to_string(&doc)?)?;
        std::fs::rename(&tmp, yml)?;
    }
    Ok(out)
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Defined {
    pub slug: String,
    /// False when `govbot.yml` already had a topic of that name; it is left as written.
    pub added: bool,
    pub include_keywords: Vec<String>,
}

/// A slug is what appears in tag file names and `--tags`: lowercase letters, digits, hyphens.
pub fn check_slug(slug: &str) -> Result<()> {
    let ok = !slug.is_empty() && slug.len() <= 40 && !slug.starts_with('-') && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok { Ok(()) } else { bail!("a topic name is lowercase letters, digits and hyphens, up to 40 characters (like renter-protections)") }
}

/// Keywords from a description when none are given: its distinctive words, because a topic with no
/// keywords matches almost nothing.
fn keywords_from(description: &str) -> Vec<String> {
    const SKIP: &[&str] = &["that", "this", "with", "from", "have", "about", "their", "they", "them", "would", "should", "which", "what", "when", "where", "bills", "bill", "laws", "related", "regarding", "issues", "stuff", "things"];
    let mut out: Vec<String> = Vec::new();
    for w in description.split(|c: char| !c.is_alphanumeric()) {
        let w = w.to_lowercase();
        if w.len() >= 4 && !SKIP.contains(&w.as_str()) && !out.contains(&w) {
            out.push(w);
        }
        if out.len() == 8 {
            break;
        }
    }
    out
}

/// Add one topic of the person's own (threshold 0.72) to `yml`, written the same way as the presets.
pub fn define(yml: &Path, slug: &str, description: &str, keywords: &[String]) -> Result<Defined> {
    check_slug(slug)?;
    let description = description.trim();
    if description.is_empty() {
        bail!("give a --description: a sentence about what the topic covers");
    }
    let mut kw: Vec<String> = keywords.iter().map(|k| k.trim().to_lowercase()).filter(|k| !k.is_empty()).collect();
    if kw.is_empty() {
        kw = keywords_from(description);
    }
    if kw.is_empty() {
        bail!("could not find any keywords in the description; give some with --keywords a,b");
    }
    let mut doc: Value = match std::fs::read_to_string(yml) {
        Ok(text) if !text.trim().is_empty() => serde_yaml::from_str(&text).with_context(|| format!("{} is not valid YAML", yml.display()))?,
        _ => Value::Mapping(Mapping::new()),
    };
    let Value::Mapping(root) = &mut doc else { bail!("{} is not a YAML mapping", yml.display()) };
    let tags = root.entry("tags".into()).or_insert(Value::Mapping(Mapping::new()));
    if tags.is_null() {
        *tags = Value::Mapping(Mapping::new());
    }
    let Value::Mapping(tags) = tags else { bail!("`tags:` in {} must map each topic to its definition", yml.display()) };
    if tags.contains_key(slug) {
        return Ok(Defined { slug: slug.into(), added: false, include_keywords: vec![] });
    }
    let mut m = Mapping::new();
    m.insert("description".into(), description.into());
    m.insert("include_keywords".into(), Value::Sequence(kw.iter().map(|k| Value::from(k.as_str())).collect()));
    m.insert("threshold".into(), Value::from(THRESHOLD));
    tags.insert(slug.into(), Value::Mapping(m));
    let tmp = yml.with_extension("yml.tmp");
    std::fs::write(&tmp, serde_yaml::to_string(&doc)?)?;
    std::fs::rename(&tmp, yml)?;
    Ok(Defined { slug: slug.into(), added: true, include_keywords: kw })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_has_keywords_and_the_working_threshold() {
        assert_eq!(PRESETS.len(), 12);
        for p in PRESETS {
            assert!(p.keywords.len() >= 5, "{}", p.slug);
        }
    }

    #[test]
    fn add_keeps_what_is_there_and_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        std::fs::write(&f, "repos: [il]\ntags:\n  housing:\n    description: mine\n").unwrap();
        let r = add(&f, &["housing".into(), "Schools".into(), "zoning".into(), "schools".into()]).unwrap();
        assert_eq!(r, Added { added: vec!["schools".into()], existing: vec!["housing".into()], unknown: vec!["zoning".into()] });
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("repos:") && text.contains("description: mine") && text.contains("threshold: 0.72"));
        // The file loads as topic definitions govbot tag can read.
        assert!(crate::embeddings::load_tags_config(&f).unwrap().iter().any(|t| t.name == "schools" && t.threshold > 0.7));
    }

    #[test]
    fn a_free_text_topic_gets_keywords_and_the_working_threshold() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        let r = define(&f, "renter-protections", "Protections for renters: eviction limits, rent caps, security deposits", &[]).unwrap();
        assert!(r.added && r.include_keywords.contains(&"eviction".to_string()));
        let t = crate::embeddings::load_tags_config(&f).unwrap();
        assert!(t.iter().any(|t| t.name == "renter-protections" && t.threshold > 0.7 && !t.include_keywords.is_empty()));
        assert!(!define(&f, "renter-protections", "different words entirely", &[]).unwrap().added, "never overwritten");
        assert!(define(&f, "Bad Name", "d", &[]).is_err());
    }

    #[test]
    fn a_missing_file_is_created() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        add(&f, &["voting".into()]).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("voting:"));
    }
}
