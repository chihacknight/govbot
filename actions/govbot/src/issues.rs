//! The built-in issue chips ("housing", "schools", ...) as built-in topic definitions.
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
/// comments included, as written. The new entries use the indentation the file's own topics use.
/// Returns None when the text has no plain `tags:` block to put them in (flow style).
fn splice_tags(text: &str, entries: &[(String, Mapping)]) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let tags_at = lines.iter().position(|l| {
        let t = l.trim_end();
        t == "tags:" || (t.starts_with("tags:") && t[5..].trim_start().starts_with('#'))
    });
    let mut out = String::new();
    match tags_at {
        None if lines.iter().any(|l| l.starts_with("tags:")) => return None,
        None => {
            out.push_str(text);
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("tags:\n");
            out.push_str(&block(entries, 2));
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
            // Use the indentation of the topics already there.
            let indent = lines[i + 1..end]
                .iter()
                .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                .map(|l| l.len() - l.trim_start().len())
                .filter(|n| *n > 0 && !lines[i + 1..end].iter().any(|l| l.starts_with('\t')))
                .unwrap_or(2);
            while end > i + 1 && lines[end - 1].trim().is_empty() {
                end -= 1;
            }
            for l in &lines[..end] {
                out.push_str(l);
                out.push('\n');
            }
            out.push_str(&block(entries, indent));
            for l in &lines[end..] {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    Some(out)
}

fn block(entries: &[(String, Mapping)], indent: usize) -> String {
    let pad = " ".repeat(indent);
    let mut block = String::new();
    for (name, def) in entries {
        block.push_str(&format!("{pad}{name}:\n"));
        for line in serde_yaml::to_string(def).unwrap_or_default().lines() {
            block.push_str(&format!("{pad}  {line}\n"));
        }
    }
    block
}

/// Rewrite through the YAML value (comments are lost): drop `remove`, then set `entries`.
fn rewrite_tags(text: &str, entries: &[(String, Mapping)], remove: &[String]) -> Result<String> {
    let mut doc: Value = if text.trim().is_empty() { Value::Mapping(Mapping::new()) } else { serde_yaml::from_str(text)? };
    let Value::Mapping(root) = &mut doc else { bail!("govbot.yml is not a YAML mapping") };
    let tags = root.entry("tags".into()).or_insert(Value::Mapping(Mapping::new()));
    if tags.is_null() {
        *tags = Value::Mapping(Mapping::new());
    }
    let Value::Mapping(tags) = tags else { bail!("`tags:` must map each topic to its definition") };
    for r in remove {
        tags.remove(r.as_str());
    }
    for (name, def) in entries {
        tags.insert(name.as_str().into(), Value::Mapping(def.clone()));
    }
    Ok(serde_yaml::to_string(&doc)?)
}

fn topic_names(text: &str) -> Option<Vec<String>> {
    let doc: Value = serde_yaml::from_str(text).ok()?;
    match doc.get("tags") {
        None | Some(Value::Null) => Some(vec![]),
        Some(Value::Mapping(m)) => Some(m.keys().filter_map(|k| k.as_str().map(String::from)).collect()),
        _ => None,
    }
}

/// Edit `text` so `remove` topics are gone and `entries` are in, keeping comments when the
/// edit can be made in place and the result checks out; otherwise through the YAML value.
pub(crate) fn edit_tags(text: &str, entries: &[(String, Mapping)], remove: &[String]) -> Result<String> {
    let mut edited = text.to_string();
    for r in remove {
        edited = remove_topic(&edited, r);
    }
    if let Some(spliced) = splice_tags(&edited, entries) {
        // Trust it only if it still parses and has exactly the topics it should: the old ones, minus
        // the removed, plus the new.
        let mut want: Vec<String> = topic_names(text).unwrap_or_default().into_iter().filter(|n| !remove.contains(n)).collect();
        want.extend(entries.iter().map(|(n, _)| n.clone()));
        want.sort();
        let got = topic_names(&spliced).map(|mut g| {
            g.sort();
            g
        });
        let whole = serde_yaml::from_str::<Value>(&spliced).ok();
        let before = serde_yaml::from_str::<Value>(text).ok();
        let others_kept = match (&before, &whole) {
            (Some(Value::Mapping(b)), Some(Value::Mapping(w))) => b.iter().all(|(k, v)| k.as_str() == Some("tags") || w.get(k) == Some(v)),
            (None, Some(_)) => true,
            (Some(Value::Null), Some(_)) => true,
            _ => false,
        };
        if got.as_ref() == Some(&want) && others_kept {
            return Ok(spliced);
        }
    }
    rewrite_tags(text, entries, remove)
}

pub(crate) fn write_atomic(yml: &Path, text: &str) -> Result<()> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = yml.with_extension(format!("yml.{}.{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, yml).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// The file's text and its topic names. A missing file is empty; any other read error stops the
/// command, so a file that cannot be read is never replaced by a fresh one.
pub(crate) fn existing_topics(yml: &Path) -> Result<(String, Vec<String>)> {
    let text = match std::fs::read_to_string(yml) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("could not read {}", yml.display())),
    };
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
/// Chicago City Council honorary items ("Congratulations extended to ... on retirement from Chicago Police Department", "Recognition of ... School", "Tribute to ...", honorary street names) name a topic word but are not votes on that topic. So are the routine street items (traffic signs, parking meters and permit zones, tow zones, alley driveway exemptions) and the budget lines (transfers within a committee or a ward expense account, multi-department fund lists), which are titled with the committee's name ("Committee on Police and Fire").
const EXCLUDE_EVERY_TOPIC: &[&str] = &["providing for consideration of", "congratulations extended", "congratulations to", "tribute to", "honorary street designation", "funds within committee", "within fund no", "wage allowance", "aldermanic expense", "permit parking", "traffic sign(s)", "parking meter", "tow zone", "physical barrier requirement"];

/// Foreign aid and overseas programs are not these issues, even when a word fits ("Bicycles for Rural
/// African Transport"). Topics where the world is the point (immigration, climate, health, taxes and
/// tariffs) do not get them.
const EXCLUDE_ABROAD: &[&str] = &["africa*", "foreign assistance", "foreign aid", "developing countr*", "international development", "foreign operations"];
const DOMESTIC: &[&str] = &["housing", "schools", "policing", "transit", "guns", "labor", "voting"];

/// "Recognition of X School / Police Officer / Hospital" is an honor, not a vote on the issue. Topics
/// where such a resolution is itself a statement on the issue (LGBTQ, immigration, voting, ...) keep it.
const HONORS_ARE_NOT_VOTES: &[&str] = &["housing", "schools", "policing", "transit", "health", "labor", "taxes"];
const EXCLUDE_HONORS: &[&str] = &["recognition of"];

fn excludes(p: &Preset) -> Vec<&'static str> {
    let abroad = if DOMESTIC.contains(&p.slug) { EXCLUDE_ABROAD } else { &[] };
    let honors = if HONORS_ARE_NOT_VOTES.contains(&p.slug) { EXCLUDE_HONORS } else { &[] };
    p.exclude.iter().copied().chain(abroad.iter().copied()).chain(honors.iter().copied()).chain(EXCLUDE_EVERY_TOPIC.iter().copied()).collect()
}

/// Fingerprints of every earlier built-in definition (slug, first 16 hex of the sha256 of its
/// sorted compact JSON; see `fingerprint`). A topic in `govbot.yml` that equals one of these in every
/// field was never edited, so `--add` may replace it. Anything else, tuned keywords included, is the
/// person's and is left alone.
const OLDER_BUILTINS: &[(&str, &str)] = &[
    ("housing", "a8074c8fc1dc1c5d"), // fc44a11
    ("schools", "cbdd3e5fea30fdce"), // fc44a11
    ("policing", "c766e11b4da8ba06"), // fc44a11
    ("transit", "8d6b15a8c2429a4e"), // fc44a11
    ("guns", "6ee312dccd169c00"), // fc44a11
    ("labor", "128bbe626d4932d9"), // fc44a11
    ("voting", "aedabf43da17df2f"), // fc44a11
    ("housing", "fdb4eb8a65f326ed"), // 31825b5
    ("schools", "b3294c932d41f75c"), // 31825b5
    ("transit", "3dd0613141a837a7"), // 31825b5
    ("housing", "6c2cc362c381ac8c"), // 91f1dbc
    ("schools", "6fe85e55606ce9ed"), // 91f1dbc
    ("policing", "ece8e0b27b203b9d"), // 91f1dbc
    ("climate", "12e15e613cfbf15e"), // 91f1dbc
    ("taxes", "af0800c9dc795053"), // 91f1dbc
    ("health", "2f9a6843dbd2c3bc"), // 91f1dbc
    ("transit", "309858f5a51fbb30"), // 91f1dbc
    ("guns", "0cc2de6187cc710d"), // 91f1dbc
    ("abortion", "ff44a5fa1b42dc57"), // 91f1dbc
    ("immigration", "0011011a0763caca"), // 91f1dbc
    ("labor", "ead69341610151f8"), // 91f1dbc
    ("voting", "fe75b0ee7cf7acad"), // 91f1dbc
    ("housing", "6c2cc362c381ac8c"), // ec12ba9
    ("schools", "2411e76793761dfb"), // ec12ba9
    ("policing", "a01e3defeb703a74"), // ec12ba9
    ("climate", "12e15e613cfbf15e"), // ec12ba9
    ("taxes", "af0800c9dc795053"), // ec12ba9
    ("health", "2f9a6843dbd2c3bc"), // ec12ba9
    ("transit", "d327f6910b6aa7c1"), // ec12ba9
    ("guns", "0cc2de6187cc710d"), // ec12ba9
    ("abortion", "ff44a5fa1b42dc57"), // ec12ba9
    ("immigration", "a74a0c251879830e"), // ec12ba9
    ("labor", "2e38b75b9a1b95e2"), // ec12ba9
    ("voting", "fe75b0ee7cf7acad"), // ec12ba9
    ("housing", "14bca5e60c412fe9"), // a91bf9d
    ("schools", "1ee09e7f2a2499a2"), // a91bf9d
    ("policing", "c766e11b4da8ba06"), // a91bf9d
    ("climate", "56ea1487a4ae605c"), // a91bf9d
    ("taxes", "49c79db6e1478dea"), // a91bf9d
    ("health", "196906ea9fd187ad"), // a91bf9d
    ("transit", "f3267624e6793b82"), // a91bf9d
    ("guns", "6ee312dccd169c00"), // a91bf9d
    ("abortion", "e7dc853b8fdd187e"), // a91bf9d
    ("immigration", "d48e663f0be33bf2"), // a91bf9d
    ("labor", "3bc2ac8f6c66063b"), // a91bf9d
    ("voting", "aedabf43da17df2f"), // a91bf9d
    ("housing", "699e1234d18ff2e8"), // 2d01814
    ("schools", "be67f36f1a424ff3"), // 2d01814
    ("policing", "bc8fae988529a2be"), // 2d01814
    ("climate", "10cb5977a4020ff0"), // 2d01814
    ("taxes", "0c6b55f37708f547"), // 2d01814
    ("health", "f627be010500605e"), // 2d01814
    ("transit", "857559f98af85488"), // 2d01814
    ("guns", "e1dd1009408015db"), // 2d01814
    ("abortion", "dbecbf4d674180de"), // 2d01814
    ("immigration", "8ad42784a2044576"), // 2d01814
    ("labor", "18f67ec602f8ae2b"), // 2d01814
    ("voting", "9b587e88dd9e5cd4"), // 2d01814
    ("technology", "10c030521852344a"), // label "Technology and AI"
    ("housing", "41b34c743a53a985"), // tag-sources head ee469931
    ("schools", "495bc3a0c054f79b"), // tag-sources head ee469931
    ("policing", "1f6686ae3ba3d477"), // tag-sources head ee469931
    ("climate", "14f40db4c24d8887"), // tag-sources head ee469931
    ("taxes", "850aa0c64181ad06"), // tag-sources head ee469931
    ("health", "2e5ef8bc90e46e78"), // tag-sources head ee469931
    ("transit", "5514593cf40d623c"), // tag-sources head ee469931
    ("guns", "5328ea4bd82128a6"), // tag-sources head ee469931
    ("abortion", "514d0a7d67812cfc"), // tag-sources head ee469931
    ("immigration", "76897d45b78544c6"), // tag-sources head ee469931
    ("labor", "dd6637fddd2fd485"), // tag-sources head ee469931
    ("voting", "957712bbae11aaa4"), // tag-sources head ee469931
    ("lgbtq", "020ce6a913da3960"), // tag-sources head ee469931
    ("government", "1d8dda46b9fc2386"), // tag-sources head ee469931
    ("technology", "891a25c13cfaa196"), // tag-sources head ee469931
    ("housing", "464c4a3dd6a4da1f"), // before chicago tuning
    ("schools", "4d4f7cd524b9beea"), // before chicago tuning
    ("policing", "62a784c14794c539"), // before chicago tuning
    ("climate", "1a0ac343d91f3ec4"), // before chicago tuning
    ("taxes", "49c79db6e1478dea"), // before chicago tuning
    ("health", "196906ea9fd187ad"), // before chicago tuning
    ("transit", "e3b40008d354f26c"), // before chicago tuning
    ("guns", "9e9d768f3247247f"), // before chicago tuning
    ("abortion", "23310e61936e2ba4"), // before chicago tuning
    ("immigration", "a688cbe5059bedcf"), // before chicago tuning
    ("labor", "02c0db777a185a04"), // before chicago tuning
    ("voting", "155944b778ecbe4f"), // before chicago tuning
    ("lgbtq", "bf3acf5ea396daa7"), // before chicago tuning
    ("government", "7546a3efc383d91a"), // before chicago tuning
    ("technology", "a4ac9c13d46e9878"), // before chicago tuning
];

/// Fingerprint of a whole topic definition: its fields in sorted order as compact JSON.
pub(crate) fn fingerprint(def: &Value) -> String {
    use sha2::{Digest, Sha256};
    fn sorted(v: &Value) -> serde_json::Value {
        match v {
            Value::Mapping(m) => {
                let mut pairs: Vec<(String, serde_json::Value)> = m.iter().map(|(k, v)| (k.as_str().unwrap_or("").to_string(), sorted(v))).collect();
                pairs.sort_by(|a, b| a.0.cmp(&b.0));
                serde_json::Value::Object(pairs.into_iter().collect())
            }
            Value::Sequence(s) => serde_json::Value::Array(s.iter().map(sorted).collect()),
            other => serde_yaml::from_value(other.clone()).unwrap_or(serde_json::Value::Null),
        }
    }
    let text = serde_json::to_string(&sorted(def)).unwrap_or_default();
    Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A short fingerprint of the built-in definitions. It changes whenever any of them does, so an app can
/// keep it with the scores it computed and re-tag when it differs.
pub fn presets_version() -> String {
    use sha2::{Digest, Sha256};
    let text = serde_yaml::to_string(&list_json()).unwrap_or_default();
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

pub const PRESETS: &[Preset] = &[
    Preset { slug: "housing", label: "Housing", description: "Housing: rent and rental housing, tenants and landlords, eviction, buying a home and mortgages, zoning and homelessness.", example: "A bill about landlords, tenants and rental housing", keywords: &["rent", "rent control", "rental housing", "rental property", "rental unit", "rental assistance", "tenant", "landlord", "eviction", "affordable housing", "mortgage", "homeless*", "housing", "residential zoning", "zoning reform", "security deposit", "homeowner", "multi-family", "multifamily", "apartment*", "single-room occupancy", "short-term rental", "inclusionary", "accessory dwelling", "chiblockbuilder"], exclude: &["tenants in common", "rental vehicle", "rental car", "car rental", "vehicle rental"] },
    Preset { slug: "schools", label: "Schools", description: "Schools: public and charter K-12 schools, school districts and boards, teachers, students, curriculum and school funding.", example: "A bill about public school districts and teachers", keywords: &["school", "k-12", "teacher", "student", "school district", "school board", "kindergarten", "classroom", "curriculum", "school code", "sch cd"], exclude: &["continuing education", "fire marshal", "veterinary", "cosmetology", "school of the americas", "higher ed", "college", "university", "student loan", "student loans", "driver school", "driving school", "cdl", "medical school", "nonimmigrant", "exchange visitor", "academic student", "degree program", "professional degree", "student degree", "worthless degree", "graduate degree", "associate degree", "bachelor", "loan forgiveness", "coll student", "foreign medical", "open space impact fee", "zoning reclassification", "speed limitation", "closed to traffic", "w school st"] },
    Preset { slug: "policing", label: "Policing", description: "Policing and criminal justice: police and sheriffs, use of force, sentencing, jails and prisons, bail.", example: "A bill about police, sentencing or prisons", keywords: &["police", "law enforcement", "sentencing", "prison", "correctional", "body camera", "bail", "use of force", "sheriff", "criminal justice", "jail", "public safety and accountability", "police accountability", "consent decree", "shotspotter"], exclude: &["pension", "pen cd"] },
    Preset { slug: "climate", label: "Climate", description: "Climate and energy: climate change, emissions, renewable and nuclear energy, natural gas and pipelines, energy costs, pollution.", example: "A bill about emissions, power plants or energy sources", keywords: &["climate change", "climate action", "climate goal", "climate plan", "climate resilience", "climate crisis", "renewable", "emission", "clean energy", "solar", "pollution", "greenhouse", "carbon emission", "carbon dioxide", "carbon capture", "carbon tax", "carbon neutral", "energy efficiency", "nuclear", "natural gas", "gas pipeline", "oil pipeline", "carbon pipeline", "pipeline safety", "energy cost", "electric vehicle", "environmental protection", "air quality", "extreme weather", "electrification"], exclude: &[] },
    Preset { slug: "taxes", label: "Taxes", description: "Taxes: income, sales and property taxes, tax credits and exemptions, tariffs.", example: "A bill that changes a tax or a tax credit", keywords: &["tax", "income tax", "property tax", "sales tax", "tax credit", "tax exemption", "tariff"], exclude: &["securitization", "revenue bond"] },
    Preset { slug: "health", label: "Health", description: "Health care: hospitals and clinics, health insurance, Medicaid and Medicare, mental health, prescription drugs, public health.", example: "A bill about hospitals, insurance coverage or prescription drugs", keywords: &["health care", "healthcare", "health insurance", "health plan", "medicaid", "medicare", "hospital", "mental health", "prescription", "public health", "nursing home", "patient", "behavioral health", "overdose", "opioid*", "vaccin*"], exclude: &[] },
    Preset { slug: "transit", label: "Transit", description: "Transit and transportation: buses, trains and rail, roads and highways, bike and pedestrian safety, transportation funding.", example: "A bill about buses, trains, roads or transit funding", keywords: &["transit", "bus", "passenger train", "commuter train", "rail", "railroad", "highway funding", "highway safety", "highway construction", "highway improvement", "highway program", "public transportation", "transportation funding", "bicycle lane", "bicycle safety", "bicycle path", "bike lane", "bike path", "bike share", "pedestrian", "road", "work zone", "motor fuel tax", "bicycle", "bike", "e-bike", "state highway", "interstate highway", "cta", "metra", "divvy", "speed limit", "speed limitation", "speed camera"], exclude: &["school bus", "sch bus", "sm bus", "memorial highway", "off-highway", "non-highway", "post office", "designating the", "designates the", "highway naming", "road to housing", "commend*"] },
    Preset { slug: "guns", label: "Guns", description: "Firearms: gun ownership and carrying, gun violence, firearm licensing and sales, ammunition, weapons.", example: "A bill about firearm ownership, carrying or sales", keywords: &["firearm", "gun", "assault weapon", "concealed carry", "ammunition", "second amendment", "gun owner", "foid", "weapon"], exclude: &["nuclear weapon", "weapons of mass destruction", "weapon of mass", "autonomous weapon", "weapons-capable", "chemical weapon", "biological weapon"] },
    Preset { slug: "abortion", label: "Abortion", description: "Abortion and reproductive policy: abortion access and limits, contraception, pregnancy centers, fetal and parental-notice laws.", example: "A bill about abortion, contraception or pregnancy centers", keywords: &["abortion", "reproductive health", "reproductive rights", "contraception", "birth control", "pregnancy center", "unborn", "fetal heartbeat", "fetal tissue", "fetal pain", "heartbeat", "parental notice of abortion", "parental notification of abortion"], exclude: &[] },
    Preset { slug: "immigration", label: "Immigration", description: "Immigration: immigrants and refugees, visas, asylum, citizenship, the border, deportation, sanctuary policies, E-Verify.", example: "A bill about immigrants, visas, asylum or the border", keywords: &["immigra*", "refugee", "visa", "citizenship", "deportation", "asylum", "illegal alien", "alien registration", "border security", "southern border", "border wall", "sanctuary city", "sanctuary cities", "sanctuary state", "e-verify", "naturalization", "welcoming city", "migrant*", "department of homeland security"], exclude: &[] },
    Preset { slug: "labor", label: "Labor", description: "Labor and work: wages and minimum wage, unions and collective bargaining, overtime, paid leave, unemployment, workplace safety.", example: "A bill about wages, unions or workplace rules", keywords: &["minimum wage", "wage", "labor union", "trade union", "union organizing", "union membership", "collective bargaining", "overtime", "paid leave", "unemployment insurance", "workplace safety", "workers compensation", "workers' compensation", "workers rights", "workers' rights", "worker protect", "warehouse worker", "gig worker", "paid sick"], exclude: &["credit union", "social worker"] },
    Preset { slug: "voting", label: "Voting", description: "Elections and voting: voter registration and ID, ballots and vote by mail, polling places, redistricting, campaign finance.", example: "A bill about elections, voters or ballots", keywords: &["election", "voter", "ballot", "voting", "redistrict*", "campaign finance", "polling place", "vote by mail"], exclude: &["non-voting member", "nonvoting member", "non-voting delegate"] },
    Preset { slug: "lgbtq", label: "LGBTQ", description: "LGBTQ rights: transgender and nonbinary people, gender identity and sexual orientation, gender-affirming care, same-sex couples and marriage.", example: "A bill about transgender people, gender identity or same-sex couples", keywords: &["lgbt*", "transgender", "gender identity", "sexual orientation", "gender-affirming", "same-sex", "nonbinary", "gender expression", "conversion therapy"], exclude: &[] },
    Preset { slug: "government", label: "Government operations", description: "Government operations: permitting and licensing, state agencies and their rules, public records and open meetings, procurement and contracting, ethics and lobbying.", example: "A bill about permits, public records or how an agency works", keywords: &["permit", "permitting", "license", "licensing", "state agency", "agency rules", "administrative rules", "public records", "open meetings", "freedom of information", "procurement", "ethics", "lobbyist", "inspector general"], exclude: &["driver's license", "drivers license", "driver license", "license plate", "concealed carry", "fishing license", "hunting license", "liquor license", "building permit", "parking permit", "tag day", "signboard", "package goods", "liquor"] },
    Preset { slug: "technology", label: "Technology & AI", description: "Technology & AI: artificial intelligence, deepfakes, data centers, cryptocurrency and blockchain, data privacy, cybersecurity, broadband.", example: "A bill about artificial intelligence, data privacy or broadband", keywords: &["artificial intelligence", "machine learning", "automated decision", "deepfake", "data center", "cryptocurrency", "crypto", "blockchain", "digital asset", "bitcoin", "data privacy", "cybersecurity", "broadband"], exclude: &[] },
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

pub(crate) fn definition(p: &Preset) -> Value {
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
    /// Not a built-in topic; define these yourself.
    pub unknown: Vec<String>,
}

/// Add the named presets to the `tags:` of `yml` (created if missing). Other keys and
/// every topic already defined are kept.
pub fn add(yml: &Path, slugs: &[String]) -> Result<Added> {
    let (text, names) = existing_topics(yml)?;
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
        // Replace a topic only when it is, in every field, an older built-in one: nobody edited it.
        let have = doc.get("tags").and_then(|t| t.get(slug.as_str()));
        let unedited_older = have.is_some_and(|h| {
            let f = fingerprint(h);
            f != fingerprint(&Value::Mapping(def.clone())) && OLDER_BUILTINS.iter().any(|(s, fp)| *s == slug && *fp == f)
        });
        if unedited_older {
            replace.push(slug.clone());
            entries.push((slug.clone(), def));
            out.updated.push(slug);
        } else {
            out.existing.push(slug);
        }
    }
    if !entries.is_empty() {
        write_atomic(yml, &edit_tags(&text, &entries, &replace)?)?;
    }
    Ok(out)
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Removed {
    /// Topics taken out of `tags:`.
    pub removed: Vec<String>,
    /// Names that were not in `tags:`.
    pub missing: Vec<String>,
}

/// Take the named topics (built-in or the person's own) out of `tags:` in `yml`. Comments and every
/// other key stay; a file with nothing to remove is not written. Tag files already made are not touched.
pub fn remove(yml: &Path, slugs: &[String]) -> Result<Removed> {
    let (text, names) = existing_topics(yml)?;
    let mut out = Removed { removed: vec![], missing: vec![] };
    for raw in slugs {
        let slug = raw.trim().to_lowercase();
        if slug.is_empty() || out.removed.contains(&slug) || out.missing.contains(&slug) {
            continue;
        }
        if names.contains(&slug) { out.removed.push(slug) } else { out.missing.push(slug) }
    }
    if !out.removed.is_empty() {
        write_atomic(yml, &edit_tags(&text, &[], &out.removed)?)?;
    }
    Ok(out)
}

/// Put `def` in place of topic `slug`'s block, where it was, keeping every other line. None when the
/// block can't be found or the result doesn't check out (the caller then edits through `edit_tags`).
pub(crate) fn replace_in_place(text: &str, slug: &str, def: &Mapping) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let i = lines.iter().position(|l| {
        let t = l.trim_start();
        indent(l) > 0 && (t.trim_end() == format!("{slug}:") || t.starts_with(&format!("{slug}: #")))
    })?;
    let at = indent(lines[i]);
    let mut end = i + 1;
    while end < lines.len() && (lines[end].trim().is_empty() || indent(lines[end]) > at) {
        end += 1;
    }
    while end > i + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut out: String = lines[..i].iter().map(|l| format!("{l}\n")).collect();
    out.push_str(&block(&[(slug.to_string(), def.clone())], at));
    out.extend(lines[end..].iter().map(|l| format!("{l}\n")));
    // Trust it only if the topic now reads as `def` and everything else is as it was.
    let before: Value = serde_yaml::from_str(text).ok()?;
    let after: Value = serde_yaml::from_str(&out).ok()?;
    let (Value::Mapping(b), Value::Mapping(a)) = (&before, &after) else { return None };
    let same_rest = b.len() == a.len() && b.iter().all(|(k, v)| k.as_str() == Some("tags") || a.get(k) == Some(v));
    let (Some(Value::Mapping(bt)), Some(Value::Mapping(at_))) = (b.get("tags"), a.get("tags")) else { return None };
    let same_topics = bt.len() == at_.len() && bt.iter().all(|(k, v)| if k.as_str() == Some(slug) { at_.get(k) == Some(&Value::Mapping(def.clone())) } else { at_.get(k) == Some(v) });
    (same_rest && same_topics).then_some(out)
}

/// Delete one topic's block (its `name:` line and everything indented deeper) from `text`,
/// whatever the file indents topics by. Left as it was when no such line is there.
fn remove_topic(text: &str, slug: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let Some(i) = lines.iter().position(|l| {
        let t = l.trim_start();
        indent(l) > 0 && (t.trim_end() == format!("{slug}:") || t.starts_with(&format!("{slug}: #")))
    }) else {
        return text.to_string();
    };
    let at = indent(lines[i]);
    let mut end = i + 1;
    while end < lines.len() && (lines[end].trim().is_empty() || indent(lines[end]) > at) {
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

/// Words that describe a policy in general, not an issue: bill titles are full of them ("Protecting ...
/// Act", "Affordable ... Improvement"), so as keywords they would tag unrelated bills.
const GENERIC: &[&str] = &[
    "about", "access", "accountability", "affordable", "again", "against", "american", "americans", "areas", "better", "bills", "caps", "change", "changes", "community", "control", "controls",
    "cover", "covers", "create", "creating", "current", "ending", "ensure", "ensuring", "equal", "expand", "expanding", "federal", "funding", "funds", "general", "improve", "improving", "include",
    "including", "increase", "increasing", "issues", "keep", "keeping", "lower", "higher", "price", "prices", "cost", "costs", "laws", "limit", "limits", "making", "money", "national", "need", "needs", "neighborhood", "neighborhoods", "other", "people",
    "plans", "policies", "policy", "prevent", "preventing", "prevention", "program", "programs", "protect", "protected", "protecting", "protection", "protections", "protects", "provide", "providing",
    "public", "reduce", "reducing", "reform", "reforms", "regarding", "related", "require", "requirements", "requiring", "right", "rights", "rules", "safety", "security", "services", "should", "state",
    "small", "states", "strengthen", "strengthening", "stuff", "support", "supporting", "system", "systems", "their", "there", "these", "things", "those", "under", "where", "which", "while", "would", "young",
];

/// Short nouns that are specific enough to keep although they are under five letters.
const SHORT_NOUNS: &[&str] = &["gun", "rent", "tax", "bus", "rail", "jail", "bail", "wage", "bike", "drug", "debt"];

/// Word pairs that mean something together and not apart ("control" and "care" alone tag everything),
/// with the other ways bill titles say it. Matched when the words follow each other in the description.
const PHRASES: &[(&str, &[&str])] = &[
    ("rent control", &["rent stabilization"]),
    ("child care", &["childcare", "day care"]),
    ("day care", &["childcare", "child care"]),
    ("affordable housing", &[]),
    ("fair housing", &[]),
    ("public housing", &[]),
    ("gun violence", &["firearm", "gun"]),
    ("gun control", &["firearm", "gun"]),
    ("gun safety", &["firearm", "gun"]),
    ("climate change", &[]),
    ("health care", &["healthcare"]),
    ("mental health", &[]),
    ("public transit", &["transit"]),
    ("public transportation", &["transit"]),
    ("mass transit", &["transit"]),
    ("police accountability", &["police"]),
    ("police reform", &["police"]),
    ("police violence", &["police"]),
    ("minimum wage", &[]),
    ("living wage", &["minimum wage"]),
    ("paid leave", &["sick leave"]),
    ("sick leave", &["paid leave"]),
    ("property tax", &[]),
    ("income tax", &[]),
    ("sales tax", &[]),
    ("criminal justice", &[]),
    ("domestic violence", &[]),
    ("public safety", &[]),
    ("student debt", &["student loan"]),
    ("medical debt", &[]),
    ("prescription drug", &["drug price", "prescription"]),
    ("clean energy", &["renewable"]),
    ("clean water", &["drinking water"]),
    ("clean air", &["air quality"]),
    ("voter id", &[]),
];

/// The singular of a plural noun: "taxes" gives "tax", "businesses" "business", "buses" "bus", "guns"
/// "gun", "schools" "school"; a word ending in "ss" ("class") is left as it is.
fn singular(w: &str) -> String {
    let n = w.len();
    if n < 4 || !w.ends_with('s') || w.ends_with("ss") {
        return w.to_string();
    }
    // "communities" -> "community", "families" -> "family" (not "species", "series", "movies").
    if w == "species" || w == "series" {
        return w.to_string();
    }
    if n > 4 && w.ends_with("ies") && !["movies", "cookies", "rookies"].contains(&w) {
        return format!("{}y", &w[..n - 3]);
    }
    let es = n > 4 && w.ends_with("es");
    let stem_es = if es { &w[..n - 2] } else { "" };
    if es && (stem_es.ends_with(['x', 'z']) || stem_es.ends_with("ch") || stem_es.ends_with("sh") || stem_es.ends_with("ss") || SHORT_NOUNS.contains(&stem_es)) {
        return stem_es.to_string();
    }
    let plain = &w[..n - 1];
    if n > 4 || SHORT_NOUNS.contains(&plain) { plain.to_string() } else { w.to_string() }
}

/// Lowercase words of `text`, each plural cut back to its singular (a plural is matched by its singular).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            singular(&w.to_lowercase())
        })
        .collect()
}

/// Keywords from a description when none are given: its specific nouns and the phrases that belong
/// together, because a topic with no keywords matches almost nothing and a generic word ("protecting",
/// "control", "affordable") tags every bill whose title uses it.
fn keywords_from(description: &str) -> Vec<String> {
    let ws = words(description);
    let mut used = vec![false; ws.len()];
    let mut out: Vec<String> = Vec::new();
    let push = |k: &str, out: &mut Vec<String>| {
        if !out.iter().any(|o| o == k) {
            out.push(k.to_string());
        }
    };
    for (phrase, extras) in PHRASES {
        let p = words(phrase);
        if let Some(at) = ws.windows(p.len()).position(|w| w == p.as_slice()) {
            for u in &mut used[at..at + p.len()] {
                *u = true;
            }
            push(phrase, &mut out);
            for e in *extras {
                push(e, &mut out);
            }
        }
    }
    for (w, taken) in ws.iter().zip(&used) {
        let keep = if w.len() >= 5 { !GENERIC.contains(&w.as_str()) } else { SHORT_NOUNS.contains(&w.as_str()) };
        // GENERIC lists plurals as written; the singular is what `words` gives, so test it as well.
        if !taken && keep && !GENERIC.contains(&format!("{w}s").as_str()) {
            push(w, &mut out);
        }
    }
    out.truncate(10);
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
    write_atomic(yml, &edit_tags(&text, &[(slug.to_string(), m)], &[])?)?;
    Ok(Defined { slug: slug.into(), added: true, include_keywords: kw, derived })
}

#[cfg(test)]
mod tests {
    #[test]
    fn remove_takes_out_named_topics_and_keeps_comments_and_other_keys() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        std::fs::write(&f, "# mine\nrepos: [il]\ntags:\n    mine:\n        description: x\n        include_keywords: [x]\n        threshold: 0.72\n    # about housing\n    housing:\n        description: y\n        threshold: 0.72\npublish:\n  a: 1\n").unwrap();
        let r = remove(&f, &["housing".into(), "nope".into(), "Housing".into()]).unwrap();
        assert_eq!((r.removed, r.missing), (vec!["housing".to_string()], vec!["nope".to_string()]));
        let after = std::fs::read_to_string(&f).unwrap();
        let doc: Value = serde_yaml::from_str(&after).unwrap();
        assert!(doc["tags"].get("mine").is_some() && doc["tags"].get("housing").is_none() && doc.get("publish").is_some() && doc.get("repos").is_some(), "{after}");
        assert!(after.contains("# mine"), "{after}");
        // Nothing left to remove: the file is not rewritten.
        let again = remove(&f, &["housing".into()]).unwrap();
        assert!(again.removed.is_empty());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), after);
        // Taking out the last topic leaves a file that still loads.
        remove(&f, &["mine".into()]).unwrap();
        assert!(serde_yaml::from_str::<Value>(&std::fs::read_to_string(&f).unwrap()).is_ok());
    }

    fn kws(d: &str) -> Vec<String> {
        keywords_from(d)
    }

    #[test]
    fn define_drops_title_boilerplate_and_keeps_specific_nouns() {
        assert_eq!(kws("protecting renters from eviction"), vec!["renter", "eviction"]);
        assert_eq!(kws("Protections for tenants"), vec!["tenant"]);
        assert_eq!(kws("improving public transit funding"), vec!["public transit", "transit"]);
        assert_eq!(kws("immigrant rights"), vec!["immigrant"]);
    }

    #[test]
    fn define_reads_plurals_back_to_the_noun() {
        assert_eq!(kws("property taxes"), vec!["property tax"]);
        assert_eq!(kws("taxes"), vec!["tax"]);
        assert_eq!(kws("buses"), vec!["bus"]);
        assert_eq!(kws("guns in schools"), vec!["gun", "school"]);
        // "small" describes any business or bill: not a keyword on its own.
        assert_eq!(kws("taxes on small businesses"), vec!["tax", "business"]);
        // -ies reads back to -y, so "communities" is the generic "community" and "families" is "family".
        assert_eq!(kws("communities"), Vec::<String>::new());
        assert_eq!(kws("families and communities"), vec!["family"]);
        assert_eq!(kws("species and series"), vec!["species", "series"]);
        assert_eq!(super::singular("movies"), "movie");
        assert_eq!(kws("houses and churches"), vec!["house", "church"]);
        assert_eq!(kws("glass classes"), vec!["glass", "class"]);
    }

    #[test]
    fn define_keeps_phrases_whose_words_belong_together() {
        assert_eq!(kws("rent control for tenants"), vec!["rent control", "rent stabilization", "tenant"]);
        assert_eq!(kws("affordable child care"), vec!["child care", "childcare", "day care"]);
        assert_eq!(kws("gun violence in my neighborhood"), vec!["gun violence", "firearm", "gun"]);
        assert_eq!(kws("Police accountability"), vec!["police accountability", "police"]);
        assert_eq!(kws("climate change"), vec!["climate change"]);
        assert_eq!(kws("affordable housing near me"), vec!["affordable housing"]);
        assert_eq!(kws("lower prescription drug prices"), vec!["prescription drug", "drug price", "prescription"]);
        // "control" alone is not a keyword.
        assert!(kws("pest control").is_empty());
    }

    #[test]
    fn define_skips_general_words_in_their_plural_and_singular_form() {
        let kw = keywords_from("Voting rights and ballot access changes");
        assert_eq!(kw, vec!["voting".to_string(), "ballot".to_string()]);
    }

    /// Changing a preset must fail here until the old definition's fingerprint is added to
    /// OLDER_BUILTINS (so `--add` can still refresh unedited copies) and the new one is pinned below.
    #[test]
    fn current_presets_are_pinned() {
        let got: Vec<String> = PRESETS.iter().map(|p| format!("{}:{}", p.slug, fingerprint(&definition(p)))).collect();
        assert_eq!(got.join(" "), PINNED, "pin the new fingerprints, and list the old ones in OLDER_BUILTINS");
    }
    const PINNED: &str = "housing:5fbebdc3739895c3 schools:2d3a1f4de5c8b49f policing:1a7ee6361bde7421 climate:7c119314a27b4ddd taxes:7469442635835758 health:8e85dd83754db220 transit:3c59f28146524cad guns:020019d0ed05e9aa abortion:114bc28f4a2754cb immigration:89eed2b37036439c labor:1dd4c6f81e75a1d5 voting:8001e71c09bbdaf8 lgbtq:bb4f58ec3a6e8762 government:26389cb0e3282815 technology:53b9d792b3c46bd2";

    use super::*;

    #[test]
    fn every_preset_has_keywords_and_the_working_threshold() {
        assert_eq!(PRESETS.len(), 15);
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
            ("housing", "Tenants and landlords"), ("housing", "RENTAL HOUSING LICENSE"), ("schools", "SCH CD-STUDENT DISCIPLINE"), ("labor", "LABOR UNION ELECTIONS"), ("climate", "CARBON EMISSIONS REPORT"), ("transit", "BIKE LANE SAFETY"), ("immigration", "ILLEGAL ALIEN TRANSPORT"), ("housing", "RENT-SECURITY DEPOSIT"), ("housing", "Rental assistance"),
            ("schools", "Teachers retirement"), ("schools", "SCH CD-ATTENDANCE"), ("schools", "Students and school districts"),
            ("policing", "Prisons and jails"), ("policing", "POLICE TRAINING"),
            ("climate", "Emissions standards"), ("climate", "Greenhouse gas emission"), ("climate", "Solar panels"),
            ("taxes", "Property taxes"), ("taxes", "INCOME TAX-CREDIT"),
            ("health", "Hospitals and insurance: health insurance"), ("health", "Prescription drug prices"),
            ("transit", "Passenger train service"), ("transit", "Bus fares"), ("transit", "Pedestrian safety"), ("transit", "WORK ZONE SAFETY"), ("transit", "MOTOR FUEL TAX-ROADS"), ("transit", "E-BIKE REGULATION"), ("immigration", "Africa refugee resettlement"), ("transit", "Designates a bus rapid transit corridor"), ("schools", "SCH CD-SCH PSYCHOLOGIST-DEGREE"),
            ("guns", "Firearms and guns"), ("guns", "FIREARM-OWNERS"),
            ("abortion", "Abortions and contraception"), ("abortion", "Fetal heartbeat"),
            ("immigration", "Immigration reform"), ("immigration", "Immigrants and refugees"), ("immigration", "Alien registration"),
            ("labor", "Unions and workers rights"), ("labor", "Minimum wage increase"),
            ("voting", "Voters and ballots"), ("voting", "Redistricting commission"), ("voting", "ELECTION CODE"),
            ("lgbtq", "Protecting transgender students"), ("lgbtq", "Gender-affirming care for minors"), ("lgbtq", "Same-sex marriage"), ("lgbtq", "LGBTQ youth services"), ("lgbtq", "Banning conversion therapy"),
            ("government", "Public records requests"), ("government", "STATE AGENCY PROCUREMENT"), ("government", "Ethics and lobbyists"), ("government", "Permitting reform"), ("government", "PROF REG-LICENSING"),
            ("technology", "Artificial intelligence in hiring"), ("technology", "DATA CENTER TAX INCENTIVES"), ("technology", "Cryptocurrency kiosks"), ("technology", "Consumer data privacy"), ("technology", "Rural broadband expansion"), ("technology", "Deepfakes in elections"),
        ] {
            assert!(tagged(slug, title), "{slug} should tag {title:?}");
        }
        for (slug, title) in [
            ("schools", "OSFM-CONTINUING EDUCATION"), ("transit", "Bicycles for Rural African Transport Act"), ("housing", "Foreign assistance for housing abroad"), ("schools", "Protecting Students from Worthless Degrees Act"), ("schools", "Professional Student Degree Act"), ("housing", "INS-RENTAL VEHICLE COVERAGE"), ("housing", "CIV PRO-TENANTS IN COMMON"), ("housing", "LOC GOVT-UTILITY ZONING"), ("transit", "US MARINE CORPS HIGHWAY HJR19"), ("transit", "HIGHWAY SIGNAGE NAMING"), ("transit", "Designating the Northwest Highway post office"), ("transit", "A bill designating the Joe Smith Memorial Highway"), ("schools", "STUDENT LOAN SERVICING RIGHTS"), ("schools", "COLL STUDENT IMMUNIZATION"), ("schools", "VEH CD-CDL DRIVER SCHOOL"), ("climate", "SCHOOL-TO-PRISON PIPELINE"), ("labor", "CITY UNION STATION PARKING"), ("immigration", "ALIEN SPECIES SANCTUARY"), ("schools", "Recognizing the significance of equal pay"),
            ("labor", "Credit union act"), ("voting", "Non-voting member of the board"),
            ("government", "DRIVER'S LICENSE RENEWAL"), ("government", "VEH CD-LICENSE PLATE DESIGN"), ("government", "Concealed carry license fees"), ("government", "Fishing license fees"), ("government", "A ceremonial resolution honoring a teacher"),
            ("technology", "Education funding formula"), ("technology", "Highway signage"), ("lgbtq", "Sexual assault evidence kits"), ("lgbtq", "Marriage license fees"),
            ("transit", "School bus safety"), ("transit", "SCH BUS-SEAT SAFETY BELTS"), ("transit", "SM BUS FINANCING TRANSPARENCY"), ("health", "Abortion Provider Appreciation Day"), ("transit", "J. CLAUSSEN MEMORIAL HIGHWAY"), ("policing", "PEN CD-POLICE AND FIRE"),
            ("schools", "HIGHER ED-MAP-STUDENT VOTER"), ("schools", "Providing for consideration of the bill (H.R. 4312) to amend the Education Act"), ("labor", "VOLUNTEER EMERGENCY WORKER"), ("immigration", "TRIBAL LAW ENFORCEMENT BORDERS"),
        ] {
            assert!(!tagged(slug, title), "{slug} should not tag {title:?}");
        }
    }

    #[test]
    fn chicago_council_titles_are_tagged_where_they_matter_and_routine_items_are_not() {
        for (slug, title) in [
            ("housing", "Sale of City-owned property at 2929 W Washington Blvd to 2929 W Washington LLC under ChiBlockBuilder platform"),
            ("housing", "Issuance of multi-family program funds to 3301 W Palmer LLC for acquisition and preservation of Palmer Place Apartments"),
            ("housing", "Amendment of Municipal Code Chapter 5-12 regarding Residential Landlord and Tenant Ordinance"),
            ("policing", "Appointment of Remel Terry as commissioner of Community Commission for Public Safety and Accountability"),
            ("policing", "Inspector General's Report on Chicago Police Department 911 response time data collection and reporting"),
            ("transit", "Speed limitation at N Kedzie Ave from W Diversey Ave to W Addison St - 20 mph"),
            ("transit", "Call on Chicago Transit Authority to evaluate feasibility of installing Next Gen Fare Gates"),
            ("taxes", "Scope of services, budget, tax levy, and service provider agreement for Special Service Area No. 62 (Sauganash)"),
            ("labor", "Collective bargaining agreement with Chicago Fire Fighters Union, Local 2"),
            ("immigration", "Amendment of Municipal Code Chapter 2-173 entitled \"Welcoming City Ordinance\" by repealing it in its entirety"),
            ("climate", "Call for hearing(s) on proposed Environmental Protection Agency action on air quality in Chicago"),
            ("health", "Call for hearing(s) on expansion of access to mental health services"),
            ("guns", "Ban on assault weapons and ghost guns"),
            ("transit", "Traffic signal timing for bus lanes on Western Ave"),
            ("policing", "Police body camera policy"),
            ("policing", "Authorizing police to contribute to the community"),
            ("lgbtq", "Recognition of November 20 as Transgender Day of Remembrance"),
        ] {
            assert!(tagged(slug, title), "{slug} should tag {title:?}");
        }
        for (slug, title) in [
            ("government", "Handicapped Parking Permit No. 131212"),
            ("government", "Residential permit parking at 2951-2986 S Bonaparte St - Zone No. 2459 - amend"),
            ("government", "Amendment of Municipal Code Section 4-60-023 (8.41(a)) to disallow additional package goods licenses"),
            ("labor", "Transfer funds within 48th Ward Wage Allowance Account for Year 2024"),
            ("policing", "Congratulations extended to Sergeant Joel Holler on retirement from Chicago Police Department"),
            ("policing", "Congratulations to Officer Bob Oldenburger on retirement from Chicago Police Department"),
            ("schools", "Recognition of Frank Lucas for dedicated service as music teacher at Lloyd Elementary School"),
            ("schools", "Expenditure of Open Space Impact Fee funds for improvements to Kilmer Elementary School"),
            ("schools", "Traffic sign(s)/signal(s) at 1200 W Adams St - Official School Personnel Parking"),
            ("policing", "Transfer of Funds within Committee on Police and Fire for Year 2024"),
            ("guns", "A bill to prohibit funds for nuclear weapons testing"),
            ("guns", "Weapons of Mass Destruction Prevention Act"),
            ("health", "Annual Appropriation Ordinance Year 2025 amendment within Fund No. 925 for Department of Public Health, Department of Police"),
            ("taxes", "Notification of sale of Sales Tax Securitization Bonds, Refunding Series 2025A"),
            ("transit", "Honorary street designation as \"Mamie and E. L. Till Road\""),
        ] {
            assert!(!tagged(slug, title), "{slug} should not tag {title:?}");
        }
    }

    #[test]
    fn the_new_presets_are_the_sites_tuned_tags_in_the_same_style() {
        // scripts/dashboard_tags.json (the site's tuned tags) names lgbtq, government operations and
        // technology & AI; each preset keeps every phrase of its include list that isn't a bare general word.
        for (slug, label, must) in [
            ("lgbtq", "LGBTQ", &["transgender", "gender identity", "sexual orientation", "gender-affirming", "same-sex", "nonbinary"][..]),
            ("government", "Government operations", &["permit", "license", "public records", "procurement", "ethics"][..]),
            ("technology", "Technology & AI", &["artificial intelligence", "machine learning", "deepfake", "data center", "blockchain", "data privacy", "cybersecurity", "broadband"][..]),
        ] {
            let p = PRESETS.iter().find(|p| p.slug == slug).unwrap();
            assert_eq!(p.label, label);
            assert!(!p.description.is_empty() && !p.example.is_empty());
            for k in must {
                assert!(p.keywords.contains(k), "{slug} lacks {k}");
            }
            check_slug(slug).unwrap();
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

    const OLD_HOUSING: &str = "description: Housing, rent, tenants, landlords, eviction, affordable housing, mortgages, homelessness.\nexamples:\n- Limits security deposits and rent increases for tenants\ninclude_keywords:\n- rent\n- tenant\n- landlord\n- eviction\n- affordable housing\n- mortgage\n- homeless\n- housing\nthreshold: 0.72\n";

    fn indented(body: &str, n: usize) -> String {
        body.lines().map(|l| format!("{}{l}\n", " ".repeat(n))).collect()
    }

    #[test]
    fn an_unedited_older_builtin_is_refreshed_and_an_edited_one_is_not() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        let old = format!("# keep\ntags:\n  housing:\n{}  schools:\n    description: my own idea of schools\n    include_keywords: [school]\n    threshold: 0.72\npublish:\n  x: 1\n", indented(OLD_HOUSING, 4));
        std::fs::write(&f, old).unwrap();
        let r = add(&f, &["housing".into(), "schools".into()]).unwrap();
        assert_eq!(r.updated, vec!["housing".to_string()]);
        assert_eq!(r.existing, vec!["schools".to_string()]);
        let after = std::fs::read_to_string(&f).unwrap();
        assert!(after.contains("# keep") && after.contains("my own idea of schools") && after.contains("publish:"), "{after}");
        assert!(after.contains("rental housing") && after.contains("security deposit"), "{after}");
        assert!(!after.contains("homelessness.\n"), "{after}");
        // A second run changes nothing: the topic now equals the current built-in.
        let again = add(&f, &["housing".into()]).unwrap();
        assert!(again.updated.is_empty() && again.existing == vec!["housing".to_string()]);
        assert_eq!(crate::embeddings::load_tags_config(&f).unwrap().len(), 2);
    }

    #[test]
    fn a_built_in_with_a_tuned_field_is_the_persons_and_stays() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        // The current wording with a threshold the person changed, and an old one with one more keyword.
        let tuned = OLD_HOUSING.replace("threshold: 0.72", "threshold: 0.8");
        let extra = OLD_HOUSING.replace("- housing\n", "- housing\n- eminent domain\n");
        std::fs::write(&f, format!("tags:\n  housing:\n{}  schools:\n{}", indented(&tuned, 4), indented(&extra.replace("Housing, rent", "Public schools, K-12 education, teachers, school funding, school meals, students.\nx: Housing, rent"), 4))).unwrap();
        let before = std::fs::read_to_string(&f).unwrap();
        let r = add(&f, &["housing".into(), "schools".into()]).unwrap();
        assert!(r.updated.is_empty(), "{r:?}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), before);
    }

    #[test]
    fn topics_indented_four_spaces_stay_valid_and_a_refresh_leaves_no_duplicate() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        std::fs::write(&f, format!("repos: [il]\ntags:\n    mine:\n        description: x\n        include_keywords: [x]\n        threshold: 0.72\n    housing:\n{}", indented(OLD_HOUSING, 8))).unwrap();
        add(&f, &["voting".into(), "housing".into()]).unwrap();
        let after = std::fs::read_to_string(&f).unwrap();
        let doc: Value = serde_yaml::from_str(&after).unwrap_or_else(|e| panic!("{e}\n{after}"));
        let mut names: Vec<String> = doc["tags"].as_mapping().unwrap().keys().map(|k| k.as_str().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, vec!["housing", "mine", "voting"]);
        assert!(doc.get("repos").is_some());
        assert!(after.contains("rental housing"));
    }

    #[test]
    fn an_unreadable_file_is_never_replaced() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        let bytes = b"repos: [il]\nhome: \xff\xfe\n".to_vec();
        std::fs::write(&f, &bytes).unwrap();
        assert!(add(&f, &["voting".into()]).is_err());
        assert_eq!(std::fs::read(&f).unwrap(), bytes);
    }

    #[test]
    fn a_missing_file_is_created() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("govbot.yml");
        add(&f, &["voting".into()]).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("voting:"));
    }
}
