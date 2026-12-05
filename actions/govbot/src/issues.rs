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

/// Put `entries` (topic name, definition) under `tags:` in `text`, leaving every other line,
/// comments included, as written. Falls back to rewriting the whole file only when `tags:` is
/// written in flow style (`tags: {}`).
fn splice_tags(text: &str, entries: &[(String, Mapping)]) -> Result<String> {
    let mut block = String::new();
    for (name, def) in entries {
        block.push_str(&format!("  {name}:\n"));
        for line in serde_yaml::to_string(def)?.lines() {
            block.push_str(&format!("    {line}\n"));
        }
    }
    let lines: Vec<&str> = text.lines().collect();
    let tags_at = lines.iter().position(|l| {
        let t = l.trim_end();
        t == "tags:" || (t.starts_with("tags:") && t[5..].trim_start().starts_with('#'))
    });
    let mut out = String::new();
    match tags_at {
        None if lines.iter().any(|l| l.starts_with("tags:")) => {
            // Flow style, or a value on the same line: rewrite through the YAML value instead.
            let mut doc: Value = serde_yaml::from_str(text)?;
            let Value::Mapping(root) = &mut doc else { bail!("govbot.yml is not a YAML mapping") };
            let tags = root.entry("tags".into()).or_insert(Value::Mapping(Mapping::new()));
            if tags.is_null() {
                *tags = Value::Mapping(Mapping::new());
            }
            let Value::Mapping(tags) = tags else { bail!("`tags:` must map each topic to its definition") };
            for (name, def) in entries {
                tags.insert(name.as_str().into(), Value::Mapping(def.clone()));
            }
            return Ok(serde_yaml::to_string(&doc)?);
        }
        None => {
            out.push_str(text);
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("tags:\n");
            out.push_str(&block);
        }
        Some(i) => {
            // The block runs until the next line that starts at column 0 and is not a comment.
            let mut end = lines.len();
            for (j, l) in lines.iter().enumerate().skip(i + 1) {
                if !l.is_empty() && !l.starts_with(' ') && !l.starts_with('\t') && !l.starts_with('#') {
                    end = j;
                    break;
                }
            }
            while end > i + 1 && lines[end - 1].trim().is_empty() {
                end -= 1;
            }
            for l in &lines[..end] {
                out.push_str(l);
                out.push('\n');
            }
            out.push_str(&block);
            for l in &lines[end..] {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    Ok(out)
}

fn write_atomic(yml: &Path, text: &str) -> Result<()> {
    let tmp = yml.with_extension("yml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, yml)?;
    Ok(())
}

fn existing_topics(yml: &Path) -> Result<(String, Vec<String>)> {
    let text = std::fs::read_to_string(yml).unwrap_or_default();
    if text.trim().is_empty() {
        return Ok((text, vec![]));
    }
    let doc: Value = serde_yaml::from_str(&text).with_context(|| format!("{} is not valid YAML", yml.display()))?;
    let names = match doc.get("tags") {
        None | Some(Value::Null) => vec![],
        Some(Value::Mapping(m)) => m.keys().filter_map(|k| k.as_str().map(String::from)).collect(),
        Some(_) => bail!("`tags:` in {} must map each topic to its definition", yml.display()),
    };
    Ok((text, names))
}

pub struct Preset {
    pub slug: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub example: &'static str,
    pub keywords: &'static [&'static str],
    pub exclude: &'static [&'static str],
}

pub const THRESHOLD: f64 = 0.72;

/// Procedural House rules are titled with the bills they schedule ("Providing for consideration of the bill ... to amend the Education ..."), so they would carry every topic of those bills.
const EXCLUDE_EVERY_TOPIC: &[&str] = &["providing for consideration of"];

fn excludes(p: &Preset) -> Vec<&'static str> {
    p.exclude.iter().copied().chain(EXCLUDE_EVERY_TOPIC.iter().copied()).collect()
}

/// The descriptions of the first built-in definitions (before the keyword rework). A topic whose
/// description is still one of these was never edited, so `--add` may replace it.
const LEGACY_DESCRIPTIONS: &[(&str, &str)] = &[
    ("housing", "Housing, rent, tenants, landlords, eviction, affordable housing, mortgages, homelessness."),
    ("schools", "Public schools, K-12 education, teachers, school funding, school meals, students."),
    ("policing", "Police, public safety, criminal justice, sentencing, prisons, surveillance."),
    ("climate", "Climate change, clean energy, renewable energy, emissions, environment, pollution."),
    ("taxes", "Taxes, tax rates, property tax, income tax, tax credits, revenue."),
    ("health", "Health care, hospitals, insurance, Medicaid, mental health, public health, prescription drugs."),
    ("transit", "Public transit, buses, trains, roads, transportation funding, bike and pedestrian safety."),
    ("guns", "Firearms, gun violence, gun safety, background checks, weapons."),
    ("abortion", "Abortion, reproductive health, contraception, pregnancy, reproductive rights."),
    ("immigration", "Immigration, immigrants, refugees, visas, border, citizenship, deportation."),
    ("labor", "Workers, wages, minimum wage, unions, labor rights, workplace safety, employment."),
    ("voting", "Elections, voting rights, ballots, voter registration, redistricting, campaign finance."),
];

/// A short fingerprint of the built-in definitions. It changes whenever any of them does, so an app can
/// keep it with the scores it computed and re-tag when it differs.
pub fn presets_version() -> String {
    use sha2::{Digest, Sha256};
    let text = serde_yaml::to_string(&list_json()).unwrap_or_default();
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

pub const PRESETS: &[Preset] = &[
    Preset { slug: "housing", label: "Housing", description: "Housing: rent and rental housing, tenants and landlords, eviction, buying a home and mortgages, zoning and homelessness.", example: "A bill about landlords, tenants and rental housing", keywords: &["rent", "rental", "tenant", "landlord", "eviction", "affordable housing", "mortgage", "homeless*", "housing", "zoning", "security deposit", "homeowner"], exclude: &[] },
    Preset { slug: "schools", label: "Schools", description: "Schools: public and charter K-12 schools, school districts and boards, teachers, students, curriculum and school funding.", example: "A bill about public school districts and teachers", keywords: &["school", "k-12", "teacher", "student", "school district", "school board", "kindergarten", "classroom", "curriculum", "school code", "sch cd", "tuition"], exclude: &["continuing education", "fire marshal", "veterinary", "cosmetology", "school of the americas", "higher ed", "college", "university"] },
    Preset { slug: "policing", label: "Policing", description: "Policing and criminal justice: police and sheriffs, use of force, sentencing, jails and prisons, bail.", example: "A bill about police, sentencing or prisons", keywords: &["police", "law enforcement", "sentencing", "prison", "correctional", "body camera", "bail", "use of force", "sheriff", "criminal justice", "jail"], exclude: &["pension", "pen cd"] },
    Preset { slug: "climate", label: "Climate", description: "Climate and energy: climate change, emissions, renewable and nuclear energy, natural gas and pipelines, energy costs, pollution.", example: "A bill about emissions, power plants or energy sources", keywords: &["climate", "renewable", "emission", "clean energy", "solar", "pollution", "greenhouse", "carbon", "energy efficiency", "nuclear", "natural gas", "pipeline", "energy cost", "electric vehicle"], exclude: &[] },
    Preset { slug: "taxes", label: "Taxes", description: "Taxes: income, sales and property taxes, tax credits and exemptions, tariffs.", example: "A bill that changes a tax or a tax credit", keywords: &["tax", "income tax", "property tax", "sales tax", "tax credit", "tax exemption", "tariff"], exclude: &[] },
    Preset { slug: "health", label: "Health", description: "Health care: hospitals and clinics, health insurance, Medicaid and Medicare, mental health, prescription drugs, public health.", example: "A bill about hospitals, insurance coverage or prescription drugs", keywords: &["health care", "healthcare", "health insurance", "health plan", "medicaid", "medicare", "hospital", "mental health", "prescription", "public health", "nursing home", "patient"], exclude: &[] },
    Preset { slug: "transit", label: "Transit", description: "Transit and transportation: buses, trains and rail, roads and highways, bike and pedestrian safety, transportation funding.", example: "A bill about buses, trains, roads or transit funding", keywords: &["transit", "bus", "passenger train", "commuter train", "rail", "railroad", "highway", "public transportation", "transportation funding", "bicycle", "bike", "pedestrian"], exclude: &["school bus", "memorial highway", "off-highway", "non-highway", "commend"] },
    Preset { slug: "guns", label: "Guns", description: "Firearms: gun ownership and carrying, gun violence, firearm licensing and sales, ammunition, weapons.", example: "A bill about firearm ownership, carrying or sales", keywords: &["firearm", "gun", "assault weapon", "concealed carry", "ammunition", "second amendment", "gun owner", "foid"], exclude: &[] },
    Preset { slug: "abortion", label: "Abortion", description: "Abortion and reproductive policy: abortion access and limits, contraception, pregnancy centers, fetal and parental-notice laws.", example: "A bill about abortion, contraception or pregnancy centers", keywords: &["abortion", "reproductive health", "reproductive rights", "contraception", "birth control", "pregnancy center", "unborn", "fetal", "heartbeat", "parental notification"], exclude: &[] },
    Preset { slug: "immigration", label: "Immigration", description: "Immigration: immigrants and refugees, visas, asylum, citizenship, the border, deportation, sanctuary policies, E-Verify.", example: "A bill about immigrants, visas, asylum or the border", keywords: &["immigra*", "refugee", "visa", "citizenship", "deportation", "asylum", "alien", "border security", "southern border", "border wall", "sanctuary", "e-verify", "naturalization"], exclude: &[] },
    Preset { slug: "labor", label: "Labor", description: "Labor and work: wages and minimum wage, unions and collective bargaining, overtime, paid leave, unemployment, workplace safety.", example: "A bill about wages, unions or workplace rules", keywords: &["minimum wage", "wage", "union", "collective bargaining", "overtime", "paid leave", "unemployment insurance", "workplace safety", "workers compensation", "workers' compensation", "workers rights", "workers' rights", "worker protect", "warehouse worker", "gig worker", "employer"], exclude: &["credit union", "social worker"] },
    Preset { slug: "voting", label: "Voting", description: "Elections and voting: voter registration and ID, ballots and vote by mail, polling places, redistricting, campaign finance.", example: "A bill about elections, voters or ballots", keywords: &["election", "voter", "ballot", "voting", "redistrict*", "campaign finance", "polling place", "vote by mail"], exclude: &["non-voting member", "nonvoting member", "non-voting delegate"] },
];

#[derive(Serialize)]
struct Listed {
    slug: &'static str,
    label: &'static str,
    description: &'static str,
    examples: Vec<&'static str>,
    include_keywords: &'static [&'static str],
    exclude_keywords: Vec<&'static str>,
    threshold: f64,
}

/// The presets as JSON, for apps that want to show them.
pub fn list_json() -> Value {
    let rows: Vec<Listed> = PRESETS
        .iter()
        .map(|p| Listed { slug: p.slug, label: p.label, description: p.description, examples: vec![p.example], include_keywords: p.keywords, exclude_keywords: excludes(p), threshold: THRESHOLD })
        .collect();
    serde_yaml::to_value(rows).unwrap_or(Value::Null)
}

fn definition(p: &Preset) -> Value {
    let mut m = Mapping::new();
    m.insert("description".into(), p.description.into());
    m.insert("examples".into(), Value::Sequence(vec![p.example.into()]));
    m.insert("include_keywords".into(), Value::Sequence(p.keywords.iter().map(|k| Value::from(*k)).collect()));
    m.insert("exclude_keywords".into(), Value::Sequence(excludes(p).iter().map(|k| Value::from(*k)).collect()));
    m.insert("threshold".into(), Value::from(THRESHOLD));
    Value::Mapping(m)
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Added {
    pub added: Vec<String>,
    /// Built-in topics that still had an older built-in definition (never edited) and now have the
    /// current one. Scores made with the old definition are stale: tag again with `--overwrite`.
    pub updated: Vec<String>,
    /// Fingerprint of the built-in definitions (see `presets_version`).
    pub presets: String,
    /// Already defined in govbot.yml, left as the person wrote them.
    pub existing: Vec<String>,
    /// Not one of the twelve; define these yourself.
    pub unknown: Vec<String>,
}

/// Add the named presets to the `tags:` of `yml` (created if missing). Other keys and
/// every topic already defined are kept.
pub fn add(yml: &Path, slugs: &[String]) -> Result<Added> {
    let (mut text, names) = existing_topics(yml)?;
    let doc: Value = serde_yaml::from_str(&text).unwrap_or(Value::Null);
    let mut out = Added { added: vec![], updated: vec![], presets: presets_version(), existing: vec![], unknown: vec![] };
    let mut entries: Vec<(String, Mapping)> = Vec::new();
    let mut replace: Vec<String> = Vec::new();
    for raw in slugs {
        let slug = raw.trim().to_lowercase();
        if slug.is_empty() || [&out.added, &out.updated, &out.existing, &out.unknown].iter().any(|l| l.contains(&slug)) {
            continue;
        }
        let Some(p) = PRESETS.iter().find(|p| p.slug == slug) else {
            out.unknown.push(slug);
            continue;
        };
        let Value::Mapping(def) = definition(p) else { continue };
        if !names.contains(&slug) {
            entries.push((slug.clone(), def));
            out.added.push(slug);
            continue;
        }
        // Replace only a topic nobody edited: its description is still an older built-in one, or it is
        // the current one with the current definition's other fields out of date.
        let have = doc.get("tags").and_then(|t| t.get(slug.as_str()));
        let desc = have.and_then(|h| h.get("description")).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let legacy = LEGACY_DESCRIPTIONS.iter().any(|(s, d)| *s == slug && *d == desc);
        let current_but_stale = desc == p.description && have.map(|h| *h != Value::Mapping(def.clone())).unwrap_or(false);
        if legacy || current_but_stale {
            replace.push(slug.clone());
            entries.push((slug.clone(), def));
            out.updated.push(slug);
        } else {
            out.existing.push(slug);
        }
    }
    for slug in &replace {
        text = remove_topic(&text, slug);
    }
    if !entries.is_empty() {
        write_atomic(yml, &splice_tags(&text, &entries)?)?;
    }
    Ok(out)
}

/// Delete one topic's block (its `  name:` line and everything indented under it) from `text`.
fn remove_topic(text: &str, slug: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(i) = lines.iter().position(|l| {
        let t = l.trim_end();
        t == format!("  {slug}:") || t.starts_with(&format!("  {slug}: #"))
    }) else {
        return text.to_string();
    };
    let mut end = i + 1;
    while end < lines.len() && (lines[end].trim().is_empty() || lines[end].starts_with("   ")) {
        end += 1;
    }
    while end > i + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut out: Vec<&str> = lines[..i].to_vec();
    out.extend(&lines[end..]);
    let mut s = out.join("\n");
    s.push('\n');
    s
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Defined {
    pub slug: String,
    /// False when `govbot.yml` already had a topic of that name; it is left as written.
    pub added: bool,
    pub include_keywords: Vec<String>,
    /// True when the keywords were taken from the description, not given. They decide what is
    /// tagged, so a person should read them.
    pub derived: bool,
}

/// A slug is what appears in tag file names and `--tags`: lowercase letters, digits, hyphens.
pub fn check_slug(slug: &str) -> Result<()> {
    let ok = !slug.is_empty() && slug.len() <= 40 && !slug.starts_with('-') && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok { Ok(()) } else { bail!("a topic name is lowercase letters, digits and hyphens, up to 40 characters (like renter-protections)") }
}

/// Keywords from a description when none are given: its distinctive words, because a topic with no
/// keywords matches almost nothing.
fn keywords_from(description: &str) -> Vec<String> {
    // Words that describe a policy in general, not an issue: they would tag unrelated bills.
    const SKIP: &[&str] = &[
        "about", "bills", "caps", "changes", "cover", "covers", "federal", "issues", "laws", "limit", "limits", "policies", "policy", "program", "programs",
        "protect", "protection", "protections", "public", "regarding", "related", "requirements", "rights", "rules", "security", "state", "stuff", "things",
        "their", "these", "those", "which", "would", "should", "where", "other", "include", "including",
    ];
    let mut out: Vec<String> = Vec::new();
    for w in description.split(|c: char| !c.is_alphanumeric()) {
        let mut w = w.to_lowercase();
        // A plural is matched by its singular, so keep the singular.
        if w.len() > 5 && w.ends_with('s') && !w.ends_with("ss") {
            w.pop();
        }
        if w.len() >= 5 && !SKIP.contains(&w.as_str()) && !out.contains(&w) {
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
    let derived = kw.is_empty();
    if derived {
        kw = keywords_from(description);
    }
    if kw.is_empty() {
        bail!("could not find any keywords in the description; give some with --keywords a,b");
    }
    let (text, names) = existing_topics(yml)?;
    if names.iter().any(|n| n == slug) {
        return Ok(Defined { slug: slug.into(), added: false, include_keywords: vec![], derived: false });
    }
    let mut m = Mapping::new();
    m.insert("description".into(), description.into());
    m.insert("include_keywords".into(), Value::Sequence(kw.iter().map(|k| Value::from(k.as_str())).collect()));
    m.insert("threshold".into(), Value::from(THRESHOLD));
    write_atomic(yml, &splice_tags(&text, &[(slug.to_string(), m)])?)?;
    Ok(Defined { slug: slug.into(), added: true, include_keywords: kw, derived })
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

    fn tagged(slug: &str, title: &str) -> bool {
        let p = PRESETS.iter().find(|p| p.slug == slug).unwrap();
        let kw: Vec<String> = p.keywords.iter().map(|k| k.to_string()).collect();
        let ex: Vec<String> = excludes(p).iter().map(|k| k.to_string()).collect();
        crate::embeddings::find_matching_keywords(title, &ex).is_empty() && !crate::embeddings::find_matching_keywords(title, &kw).is_empty()
    }

    #[test]
    fn each_topic_finds_singular_and_plural_titles_and_skips_the_known_false_hits() {
        for (slug, title) in [
            ("housing", "Tenants and landlords"), ("housing", "RENT-SECURITY DEPOSIT"), ("housing", "Rental assistance"),
            ("schools", "Teachers retirement"), ("schools", "SCH CD-ATTENDANCE"), ("schools", "Students and school districts"),
            ("policing", "Prisons and jails"), ("policing", "POLICE TRAINING"),
            ("climate", "Emissions standards"), ("climate", "Greenhouse gas emission"), ("climate", "Solar panels"),
            ("taxes", "Property taxes"), ("taxes", "INCOME TAX-CREDIT"),
            ("health", "Hospitals and insurance: health insurance"), ("health", "Prescription drug prices"),
            ("transit", "Passenger train service"), ("transit", "Bus fares"), ("transit", "Pedestrian safety"),
            ("guns", "Firearms and guns"), ("guns", "FIREARM-OWNERS"),
            ("abortion", "Abortions and contraception"), ("abortion", "Fetal heartbeat"),
            ("immigration", "Immigration reform"), ("immigration", "Immigrants and refugees"), ("immigration", "Alien registration"),
            ("labor", "Unions and workers rights"), ("labor", "Minimum wage increase"),
            ("voting", "Voters and ballots"), ("voting", "Redistricting commission"), ("voting", "ELECTION CODE"),
        ] {
            assert!(tagged(slug, title), "{slug} should tag {title:?}");
        }
        for (slug, title) in [
            ("schools", "OSFM-CONTINUING EDUCATION"), ("schools", "Recognizing the significance of equal pay"),
            ("labor", "Credit union act"), ("voting", "Non-voting member of the board"),
            ("transit", "School bus safety"), ("health", "Abortion Provider Appreciation Day"), ("transit", "J. CLAUSSEN MEMORIAL HIGHWAY"), ("policing", "PEN CD-POLICE AND FIRE"),
            ("schools", "HIGHER ED-MAP-STUDENT VOTER"), ("schools", "Providing for consideration of the bill (H.R. 4312) to amend the Education Act"), ("labor", "VOLUNTEER EMERGENCY WORKER"), ("immigration", "TRIBAL LAW ENFORCEMENT BORDERS"),
        ] {
            assert!(!tagged(slug, title), "{slug} should not tag {title:?}");
        }
    }

    #[test]
    fn add_keeps_what_is_there_and_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        std::fs::write(&f, "repos: [il]\ntags:\n  housing:\n    description: mine\n").unwrap();
        let r = add(&f, &["housing".into(), "Schools".into(), "zoning".into(), "schools".into()]).unwrap();
        assert_eq!((r.added, r.existing, r.unknown, r.updated), (vec!["schools".to_string()], vec!["housing".to_string()], vec!["zoning".to_string()], Vec::<String>::new()));
        assert_eq!(r.presets.len(), 12);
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
        assert!(r.added && r.derived && r.include_keywords.contains(&"eviction".to_string()) && r.include_keywords.contains(&"renter".to_string()));
        assert!(!r.include_keywords.iter().any(|k| k == "security" || k == "limits" || k == "protections"), "{:?}", r.include_keywords);
        let t = crate::embeddings::load_tags_config(&f).unwrap();
        assert!(t.iter().any(|t| t.name == "renter-protections" && t.threshold > 0.7 && !t.include_keywords.is_empty()));
        assert!(!define(&f, "renter-protections", "different words entirely", &[]).unwrap().added, "never overwritten");
        assert!(define(&f, "Bad Name", "d", &[]).is_err());
    }

    #[test]
    fn comments_and_other_keys_survive_an_add() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        let before = "# my workspace\nrepos: [il]  # just Illinois\n\ntags:\n  # my own topic\n  zoning:\n    description: x\n    include_keywords: [zoning]\n\npublish:\n  base_url: \"https://x\"\n";
        std::fs::write(&f, before).unwrap();
        add(&f, &["housing".into()]).unwrap();
        let after = std::fs::read_to_string(&f).unwrap();
        for kept in ["# my workspace", "# just Illinois", "# my own topic", "publish:", "base_url"] {
            assert!(after.contains(kept), "{kept} lost:\n{after}");
        }
        assert!(after.find("housing:").unwrap() < after.find("publish:").unwrap(), "added inside tags:\n{after}");
        assert!(crate::embeddings::load_tags_config(&f).unwrap().len() == 2);
    }

    #[test]
    fn an_unedited_older_builtin_is_refreshed_and_an_edited_one_is_not() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        let old = "# keep\ntags:\n  housing:\n    description: Housing, rent, tenants, landlords, eviction, affordable housing, mortgages, homelessness.\n    include_keywords: [rent]\n    threshold: 0.72\n  schools:\n    description: my own idea of schools\n    include_keywords: [school]\n    threshold: 0.72\npublish:\n  x: 1\n";
        std::fs::write(&f, old).unwrap();
        let r = add(&f, &["housing".into(), "schools".into()]).unwrap();
        assert_eq!(r.updated, vec!["housing".to_string()]);
        assert_eq!(r.existing, vec!["schools".to_string()]);
        let after = std::fs::read_to_string(&f).unwrap();
        assert!(after.contains("# keep") && after.contains("my own idea of schools") && after.contains("publish:"), "{after}");
        assert!(after.contains("affordable housing") && after.contains("security deposit"), "{after}");
        assert!(!after.contains("homelessness.\n    include_keywords: [rent]"), "{after}");
        // A second run changes nothing: the topic now equals the current built-in.
        let again = add(&f, &["housing".into()]).unwrap();
        assert!(again.updated.is_empty() && again.existing == vec!["housing".to_string()]);
        assert_eq!(crate::embeddings::load_tags_config(&f).unwrap().len(), 2);
    }

    #[test]
    fn a_missing_file_is_created() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        add(&f, &["voting".into()]).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("voting:"));
    }
}
