//! Federal executive orders on the person's issues (Home, "Executive orders").
//!
//! `exec_orders` reads recent executive orders from the Federal Register API (public domain, no
//! key: <https://www.federalregister.gov/developers/documentation/api/v1>), keeps them in the
//! workspace (`govbot_data/exec_orders/federal.json`, with the time they were fetched and the
//! exact query), and tags each one to the person's issues with the same keyword rules
//! `govbot tag` uses for bills: the issues' definitions in use (`govbot issues --show`, so the person's own issues count too), an order counts
//! for an issue when one of its keywords is in the order's title or abstract and none of its
//! exclude words is in its title (tag, too, checks excludes on the title alone). The Federal Register leaves most abstracts empty, so in practice this is
//! the title. Every order carries its Federal Register page and PDF, so the window can show
//! where each one came from.
//!
//! The cache is refreshed when it is older than `MAX_AGE_HOURS` (or on request). If the
//! Federal Register can't be reached, or answers with no orders, the last copy is used and the
//! answer says so. A copy that can't be saved is still shown (the answer says that too).

use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{app_cli, blocking, command, data_dir, run_output, workspace};
use crate::jobs::{self, Spec};

/// How many of the newest executive orders to read (about a year and a half of them).
pub const FETCH: usize = 200;
/// Refetch when the copy on this computer is older than this.
pub const MAX_AGE_HOURS: i64 = 6;

const FIELDS: &[&str] = &[
    "document_number", "executive_order_number", "title", "abstract", "signing_date",
    "publication_date", "html_url", "pdf_url", "president",
];

/// The Federal Register query: newest executive orders, only the fields shown.
pub fn query_url() -> String {
    let mut u = format!(
        "https://www.federalregister.gov/api/v1/documents.json?conditions%5Btype%5D%5B%5D=PRESDOCU\
         &conditions%5Bpresidential_document_type%5D=executive_order&order=newest&per_page={FETCH}"
    );
    for f in FIELDS {
        u.push_str(&format!("&fields%5B%5D={f}"));
    }
    u
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Order {
    pub document_number: String,
    #[serde(default)]
    pub number: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#abstract: Option<String>,
    #[serde(default)]
    pub signed: Option<String>,
    #[serde(default)]
    pub published: Option<String>,
    #[serde(default)]
    pub president: Option<String>,
    /// The order's Federal Register page.
    #[serde(default)]
    pub html_url: Option<String>,
    /// The printed Federal Register page (govinfo.gov).
    #[serde(default)]
    pub pdf_url: Option<String>,
}

/// The copy kept in the workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Cache {
    pub fetched_at: String,
    pub source_url: String,
    pub total_on_record: Option<u64>,
    pub orders: Vec<Order>,
}

/// Only an https link on the Federal Register's own hosts is passed to the window, which opens it.
fn official(url: Option<&str>) -> Option<String> {
    let u = url?;
    let host = u.strip_prefix("https://")?.split('/').next()?;
    matches!(host, "www.federalregister.gov" | "federalregister.gov" | "www.govinfo.gov" | "govinfo.gov").then(|| u.to_string())
}

/// The API's answer into orders (anything without a document number or title is skipped). An
/// answer with no orders is an error, so it never replaces a good copy.
pub fn parse_api(body: &Value) -> Result<Vec<Order>, String> {
    let orders = parse_rows(body);
    if orders.is_empty() {
        return Err("the Federal Register answered with no executive orders".into());
    }
    Ok(orders)
}

fn parse_rows(body: &Value) -> Vec<Order> {
    let s = |v: &Value| v.as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    body["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| {
                    Some(Order {
                        document_number: s(&r["document_number"])?,
                        number: s(&r["executive_order_number"]).or_else(|| r["executive_order_number"].as_u64().map(|n| n.to_string())),
                        title: s(&r["title"])?,
                        r#abstract: s(&r["abstract"]),
                        signed: s(&r["signing_date"]),
                        published: s(&r["publication_date"]),
                        president: s(&r["president"]["name"]),
                        html_url: official(r["html_url"].as_str()),
                        pdf_url: official(r["pdf_url"].as_str()),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The saved copy in a data folder.
pub fn cache_file(data: &Path) -> PathBuf {
    data.join("exec_orders").join("federal.json")
}

fn cache_path() -> PathBuf {
    cache_file(&data_dir())
}

/// The saved copy, with every link checked again (the file could have been edited).
pub fn read_cache(p: &Path) -> Option<Cache> {
    let mut c: Cache = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    for o in &mut c.orders {
        o.html_url = official(o.html_url.as_deref());
        o.pdf_url = official(o.pdf_url.as_deref());
    }
    Some(c)
}

/// The saved orders as catalog rows (`federal-executive-orders`, type `orders`), keyed by
/// document number. An order's source is its Federal Register page, else its PDF, else the query.
pub fn rows(c: &Cache, catalog: &str, path: &str) -> Vec<super::Row> {
    c.orders
        .iter()
        .map(|o| super::Row {
            key: o.document_number.clone(),
            fields: serde_json::to_value(o).unwrap_or(Value::Null),
            source: super::saved_source(catalog, path, o.html_url.clone().or_else(|| o.pdf_url.clone()).or_else(|| Some(c.source_url.clone()))),
        })
        .collect()
}

pub fn write_cache(p: &Path, c: &Cache) -> Result<(), String> {
    let dir = p.parent().ok_or("no folder for the cache")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // A temp name of its own per write, so two loads at once can't trip over each other.
    let tmp = dir.join(format!(".federal.json.{}.{}.tmp", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    std::fs::write(&tmp, serde_json::to_vec_pretty(c).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, p).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", p.display())
    })
}

fn fresh(c: &Cache, now: chrono::DateTime<chrono::Utc>) -> bool {
    chrono::DateTime::parse_from_rfc3339(&c.fetched_at)
        .map(|t| {
            let age = now - t.with_timezone(&chrono::Utc);
            age >= chrono::Duration::zero() && age < chrono::Duration::hours(MAX_AGE_HOURS)
        })
        .unwrap_or(false)
}

async fn fetch() -> Result<Cache, String> {
    // reqwest is built without a TLS provider of its own; an error just means one is installed.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let url = query_url();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent(concat!("govbot-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let r = client.get(&url).send().await.map_err(|e| format!("Federal Register: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Federal Register answered {}", r.status()));
    }
    let body: Value = r.json().await.map_err(|e| format!("Federal Register: {e}"))?;
    Ok(Cache {
        fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        source_url: url,
        total_on_record: body["count"].as_u64(),
        orders: parse_api(&body)?,
    })
}

/// One issue's keyword rules, from `govbot issues --list`.
#[derive(Debug, Clone, Deserialize)]
pub struct Preset {
    pub slug: String,
    pub label: String,
    #[serde(default)]
    pub include_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
}

/// One keyword, ready to match by `govbot tag`'s rules (actions/govbot/src/embeddings.rs
/// `find_matching_keywords`): a phrase with a space is a plain substring; `word*` matches words
/// starting with `word`; a single word matches as a whole word, also with an `s` or `es` ending.
pub struct Keyword {
    pub word: String,
    rule: Rule,
}

enum Rule {
    Phrase(String),
    Pattern(Regex),
}

impl Keyword {
    pub fn new(word: &str) -> Self {
        let k = word.to_lowercase();
        // As tag: a regex that can't be built falls back to a plain substring of what it stood for.
        let rule = if k.contains(' ') {
            Rule::Phrase(k)
        } else if let Some(stem) = k.strip_suffix('*') {
            Regex::new(&format!(r"\b{}", regex::escape(stem))).map(Rule::Pattern).unwrap_or_else(|_| Rule::Phrase(stem.to_string()))
        } else {
            Regex::new(&format!(r"\b{}(?:e?s)?(?:\+|\b)", regex::escape(&k))).map(Rule::Pattern).unwrap_or(Rule::Phrase(k))
        };
        Keyword { word: word.to_string(), rule }
    }

    /// Does it match `text` (already lower case)?
    pub fn is_in(&self, text: &str) -> bool {
        match &self.rule {
            Rule::Phrase(p) => text.contains(p.as_str()),
            Rule::Pattern(re) => re.is_match(text),
        }
    }
}

/// The keywords of `keywords` found in `text`.
pub fn matching_keywords(text: &str, keywords: &[Keyword]) -> Vec<String> {
    let text = text.to_lowercase();
    keywords.iter().filter(|k| k.is_in(&text)).map(|k| k.word.clone()).collect()
}

/// A chosen issue's keywords, compiled once per load.
pub struct Compiled<'a> {
    pub preset: &'a Preset,
    include: Vec<Keyword>,
    exclude: Vec<Keyword>,
}

pub fn compile<'a>(presets: &'a [Preset], issues: &[String]) -> Vec<Compiled<'a>> {
    presets
        .iter()
        .filter(|p| issues.contains(&p.slug))
        .map(|p| Compiled {
            preset: p,
            include: p.include_keywords.iter().map(|k| Keyword::new(k)).collect(),
            exclude: p.exclude_keywords.iter().map(|k| Keyword::new(k)).collect(),
        })
        .collect()
}

/// Which of the person's issues an order counts for, and the words that made it count. Keywords
/// are looked for in the title and abstract, exclude words in the title alone, as `govbot tag`
/// does for bills (selectors.rs `keyword_text` / `exclude_text`).
pub fn tag(order: &Order, issues: &[Compiled]) -> Vec<Value> {
    let text = format!("{} {}", order.title, order.r#abstract.as_deref().unwrap_or(""));
    issues
        .iter()
        .filter(|c| matching_keywords(&order.title, &c.exclude).is_empty())
        .filter_map(|c| {
            let hit = matching_keywords(&text, &c.include);
            (!hit.is_empty()).then(|| json!({ "issue": c.preset.slug, "label": c.preset.label, "keywords": hit }))
        })
        .collect()
}

/// The answer for the window: the orders that count for at least one issue, newest first.
pub fn answer(c: &Cache, presets: &[Preset], issues: &[String], stale: Option<String>, unsaved: Option<String>) -> Value {
    let compiled = compile(presets, issues);
    let orders: Vec<Value> = c
        .orders
        .iter()
        .filter_map(|o| {
            let m = tag(o, &compiled);
            (!m.is_empty()).then(|| {
                let mut v = serde_json::to_value(o).unwrap_or(Value::Null);
                v["matches"] = Value::Array(m);
                v
            })
        })
        .collect();
    let known: Vec<&str> = presets.iter().map(|p| p.slug.as_str()).collect();
    let dates: Vec<&str> = c.orders.iter().filter_map(|o| o.signed.as_deref()).collect();
    json!({
        "source": {
            "name": "Federal Register API",
            "query_url": c.source_url,
            "fetched_at": c.fetched_at,
            "read": c.orders.len(),
            "total_on_record": c.total_on_record,
            "signed_from": dates.iter().min(),
            "signed_to": dates.iter().max(),
            "rule": "An order counts for an issue when one of the issue's keywords (its definition in govbot.yml: the built-in keywords, or the person's own words and tuning, the same ones govbot tag uses for bills) is in its title or abstract and none of its exclude words is in its title, as govbot tag does.",
        },
        "stale": stale.is_some(),
        "error": stale,
        "unsaved": unsaved,
        "checked": issues.iter().filter(|i| known.contains(&i.as_str())).collect::<Vec<_>>(),
        "not_matched": issues.iter().filter(|i| !known.contains(&i.as_str())).collect::<Vec<_>>(),
        "orders": orders,
    })
}

/// The built-in issues (`govbot issues --list`): their labels, and the keywords of any not yet in govbot.yml.
fn builtin_presets() -> Result<Vec<Preset>, String> {
    let mut c = command(app_cli());
    c.args(["issues", "--list"]).current_dir(workspace());
    let out = run_output(c, "govbot issues --list")?;
    serde_json::from_str(&out).map_err(|e| format!("govbot issues --list: {e}"))
}

/// "my-bikes" as "My bikes", for an issue of the person's own.
fn label_of(slug: &str) -> String {
    let words = slug.replace('-', " ");
    let mut cs = words.chars();
    cs.next().map(|f| f.to_uppercase().collect::<String>() + cs.as_str()).unwrap_or_default()
}

/// One issue's rules from `govbot issues --show <slug>`: the definition in use (own words,
/// a tuned built-in, or the built-in as it is), which is what `govbot tag` scores bills with.
pub fn preset_from_show(slug: &str, label: &str, show: &Value) -> Option<Preset> {
    let d = show.get("definition")?;
    let words = |k: &str| -> Vec<String> { d.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default() };
    Some(Preset { slug: slug.into(), label: label.into(), include_keywords: words("include_keywords"), exclude_keywords: words("exclude_keywords") })
}

/// The rules of each of these issues as they are in use. A built-in not yet in govbot.yml falls
/// back to the built-in list; an issue that is neither isn't matched (the answer says so).
fn presets(issues: &[String]) -> Result<Vec<Preset>, String> {
    let builtin = builtin_presets()?;
    let mut out = Vec::new();
    for slug in issues.iter().filter(|s| crate::politicians::valid_tag(s).is_ok()) {
        let label = builtin.iter().find(|p| &p.slug == slug).map(|p| p.label.clone()).unwrap_or_else(|| label_of(slug));
        let mut c = command(app_cli());
        c.args(["issues", "--show", slug]).current_dir(workspace()); // govbot-contract: issues
        let shown = run_output(c, "govbot issues --show").ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| preset_from_show(slug, &label, &v));
        if let Some(p) = shown.or_else(|| builtin.iter().find(|p| &p.slug == slug).cloned()) {
            out.push(p);
        }
    }
    Ok(out)
}

/// The Federal Register fetch as a job (one at a time: a second ask, from Home or Settings,
/// waits for the first and gets its answer). The answer is the cache, as JSON text, whoever asked.
fn fetch_as_job(app: &tauri::AppHandle, tab: &'static str) -> Result<Cache, String> {
    let spec = Spec {
        kind: "exec_orders",
        key: "exec_orders".into(),
        title: "Reading recent executive orders".into(),
        tab,
        journey_id: None,
        steps: vec!["Asking the Federal Register"],
        retry: None,
    };
    let text = jobs::run(app, spec, |ctx| {
        let c = tauri::async_runtime::block_on(fetch())?;
        if ctx.cancelled() {
            return Err("cancelled".into());
        }
        serde_json::to_string(&c).map_err(|e| e.to_string())
    })?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

async fn fetch_job(app: tauri::AppHandle) -> Result<Cache, String> {
    blocking(move || fetch_as_job(&app, "home")).await
}

/// Fetch the newest orders and save them, as the catalog's install or update.
pub(crate) fn update_job(app: &tauri::AppHandle) -> Result<String, String> {
    let c = fetch_as_job(app, "settings")?;
    write_cache(&cache_path(), &c)?;
    Ok(format!("{} recent executive orders", c.orders.len()))
}

/// Recent federal executive orders that count for these issues (issue slugs, as in `my_audit`).
/// `refresh` refetches even when the copy on this computer is recent.
#[tauri::command]
pub async fn exec_orders(app: tauri::AppHandle, issues: Vec<String>, refresh: bool) -> Result<Value, String> {
    match blocking(|| super::reads(&[super::FOR_YOU], super::EXEC_ORDERS)).await {
        Err(super::Refused::Off) => return Err("Executive orders are off: they were removed in Settings > Data. Add them there to see them here.".into()),
        Err(e) => return Err(e.to_string()),
        Ok(()) => {}
    }
    let wanted = issues.clone();
    let presets = blocking(move || presets(&wanted)).await?;
    let path = cache_path();
    let cached = read_cache(&path);
    let mut unsaved = None;
    let (cache, stale) = match cached {
        Some(c) if !refresh && fresh(&c, chrono::Utc::now()) => (c, None),
        old => match fetch_job(app).await {
            Ok(c) => {
                // A copy that can't be saved (a read-only folder, say) is still a good answer.
                if let Err(e) = write_cache(&path, &c) {
                    eprintln!("exec_orders: couldn't save {}: {e}", path.display());
                    unsaved = Some(format!("Couldn't save a copy on this computer ({e}); it will be fetched again next time."));
                }
                (c, None)
            }
            Err(e) => match old {
                Some(c) => {
                    let msg = format!("Couldn't reach the Federal Register ({e}); showing the copy fetched {}", c.fetched_at);
                    (c, Some(msg))
                }
                None => return Err(format!("Couldn't reach the Federal Register: {e}")),
            },
        },
    };
    // Matching runs a regex per keyword and order: off the async thread.
    Ok(blocking(move || answer(&cache, &presets, &issues, stale, unsaved)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(slug: &str, inc: &[&str], exc: &[&str]) -> Preset {
        Preset { slug: slug.into(), label: slug.into(), include_keywords: inc.iter().map(|s| s.to_string()).collect(), exclude_keywords: exc.iter().map(|s| s.to_string()).collect() }
    }

    fn order(title: &str) -> Order {
        Order { document_number: "2026-1".into(), number: Some("1".into()), title: title.into(), r#abstract: None, signed: Some("2026-12-01".into()), published: None, president: None, html_url: None, pdf_url: None }
    }

    /// The same cases as govbot tag's matcher (embeddings.rs `find_matching_keywords`), so a change
    /// on either side shows up here.
    #[test]
    fn keywords_match_like_govbot_tag() {
        let m = |text: &str, ks: &[&str]| matching_keywords(text, &ks.iter().map(|k| Keyword::new(k)).collect::<Vec<_>>());
        assert_eq!(m("Decreasing Housing Costs", &["housing"]), ["housing"]);
        assert_eq!(m("Ending Cashless Bail", &["cashless bail"]), ["cashless bail"]);
        assert_eq!(m("Fair Redistricting Now", &["redistrict*"]), ["redistrict*"]);
        assert!(m("Predistricting", &["redistrict*"]).is_empty(), "a stem starts a word");
        assert_eq!(m("New taxes on fuel", &["tax"]), ["tax"]);
        assert_eq!(m("Two new buses", &["bus"]), ["bus"], "es ending");
        assert_eq!(m("Protecting LGBTQ+ Americans", &["lgbtq"]), ["lgbtq"], "the + after a word");
        assert_eq!(m("Protecting LGBTQ Americans", &["lgbtq"]), ["lgbtq"]);
        assert!(m("Taxonomy of Federal Records", &["tax"]).is_empty());
        assert!(m("Housingstock", &["housing"]).is_empty());
    }

    #[test]
    fn an_order_counts_only_for_chosen_issues_and_not_when_excluded() {
        let p = vec![preset("labor", &["union"], &["credit union"]), preset("housing", &["housing"], &[])];
        let both = order("Housing and Union Workers");
        let issues = vec!["housing".to_string()];
        let m = tag(&both, &compile(&p, &issues));
        assert_eq!(m.len(), 1);
        assert_eq!(m[0]["issue"], "housing");
        let all = vec!["housing".to_string(), "labor".to_string()];
        assert_eq!(tag(&both, &compile(&p, &all)).len(), 2);
        assert!(tag(&order("Supervising Credit Union Lending"), &compile(&p, &all)).is_empty());
    }

    #[test]
    fn exclude_words_count_only_in_the_title_as_in_govbot_tag() {
        let p = vec![preset("labor", &["union"], &["credit union"])];
        let issues = vec!["labor".to_string()];
        let mut o = order("Protecting Union Organizing");
        o.r#abstract = Some("Also mentions a credit union in passing.".into());
        assert_eq!(tag(&o, &compile(&p, &issues)).len(), 1, "an exclude word in the abstract doesn't drop it");
        let mut o = order("Rules for Credit Union Boards");
        o.r#abstract = Some("Union members".into());
        assert!(tag(&o, &compile(&p, &issues)).is_empty());
        // Keywords are still looked for in the abstract.
        let mut o = order("A Plain Title");
        o.r#abstract = Some("about union workers".into());
        assert_eq!(tag(&o, &compile(&p, &issues)).len(), 1);
    }

    #[test]
    fn api_rows_become_orders_and_only_official_links_are_kept() {
        let body = json!({ "count": 1577, "results": [
            { "document_number": "2026-25444", "executive_order_number": "14441", "title": "Providing an Order of Succession",
              "abstract": null, "signing_date": "2026-12-09", "publication_date": "2026-12-14",
              "html_url": "https://www.federalregister.gov/documents/2026/12/14/2026-25444/x",
              "pdf_url": "https://evil.example/x.pdf", "president": { "name": "Donald Trump" } },
            { "document_number": "", "title": "no number" },
        ]});
        let o = parse_api(&body).unwrap();
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].number.as_deref(), Some("14441"));
        assert_eq!(o[0].president.as_deref(), Some("Donald Trump"));
        assert!(o[0].html_url.is_some());
        assert_eq!(o[0].pdf_url, None);
        for bad in ["http://www.federalregister.gov/x", "https://www.federalregister.gov.evil.example/x", "https://user@evil.example/x", "https://evil.example/www.federalregister.gov/x", "javascript:alert(1)"] {
            assert_eq!(official(Some(bad)), None, "{bad}");
        }
    }

    #[test]
    fn an_empty_answer_never_replaces_a_good_copy() {
        assert!(parse_api(&json!({ "count": 0, "results": [] })).is_err());
        assert!(parse_api(&json!({ "errors": ["x"] })).is_err());
    }

    #[test]
    fn a_saved_copy_has_its_links_checked_again() {
        let d = std::env::temp_dir().join(format!("eo-cache-{}", std::process::id()));
        let p = d.join("federal.json");
        let mut o = order("x");
        o.html_url = Some("https://evil.example/x".into());
        o.pdf_url = Some("https://www.govinfo.gov/x.pdf".into());
        write_cache(&p, &Cache { fetched_at: "2026-12-12T19:00:00Z".into(), source_url: String::new(), total_on_record: None, orders: vec![o] }).unwrap();
        let c = read_cache(&p).unwrap();
        assert_eq!(c.orders[0].html_url, None);
        assert!(c.orders[0].pdf_url.is_some());
        let leftovers = std::fs::read_dir(&d).unwrap().count();
        assert_eq!(leftovers, 1, "no temp file left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_answer_lists_matches_newest_first_and_names_unknown_issues() {
        let c = Cache {
            fetched_at: "2026-12-12T19:00:00Z".into(),
            source_url: query_url(),
            total_on_record: Some(3),
            orders: vec![order("Decreasing Housing Costs"), order("Renaming a Mountain"), order("Promoting Housing Supply")],
        };
        let a = answer(&c, &[preset("housing", &["housing"], &[])], &["housing".into(), "my-own".into()], None, None);
        assert_eq!(a["orders"].as_array().unwrap().len(), 2);
        assert_eq!(a["orders"][0]["title"], "Decreasing Housing Costs");
        assert_eq!(a["not_matched"], json!(["my-own"]));
        assert_eq!(a["checked"], json!(["housing"]));
        assert_eq!(a["source"]["read"], 3);
        assert_eq!(a["stale"], false);
    }

    #[test]
    fn a_copy_is_fresh_for_a_few_hours_and_a_future_time_is_not_fresh() {
        let now = chrono::Utc::now();
        let at = |h: i64| Cache { fetched_at: (now - chrono::Duration::hours(h)).to_rfc3339(), source_url: String::new(), total_on_record: None, orders: vec![] };
        assert!(fresh(&at(1), now));
        assert!(!fresh(&at(MAX_AGE_HOURS + 1), now));
        assert!(!fresh(&at(-5), now));
    }

    /// Live: the Federal Register answers this query with executive orders. Run with
    /// `cargo test -- --ignored live_federal_register`.
    #[test]
    #[ignore]
    fn live_federal_register() {
        let c = tauri::async_runtime::block_on(fetch()).unwrap();
        assert!(c.orders.len() > 50, "{}", c.orders.len());
        assert!(c.orders.iter().all(|o| o.html_url.is_some()));
        // The scalar presidential_document_type filter is honoured: every row is a numbered EO.
        assert!(c.orders.iter().all(|o| o.number.is_some()), "a row without an executive order number");
    }

    #[test]
    fn an_issue_in_the_persons_own_words_counts_from_its_definition_in_use() {
        // `govbot issues --show`: the definition in use, built-in or the person's own.
        let own = json!({"slug": "my-bikes", "builtin": null, "tuned": false, "definition": {"description": "Bike lanes", "include_keywords": ["bike lane", "cyclist"], "threshold": 0.72}});
        let p = preset_from_show("my-bikes", &label_of("my-bikes"), &own).unwrap();
        assert_eq!((p.label.as_str(), p.include_keywords.len(), p.exclude_keywords.len()), ("My bikes", 2, 0));
        // A tuned built-in: the tuned keywords, not the built-in ones.
        let tuned = json!({"tuned": true, "builtin": {"definition": {"include_keywords": ["rent"]}}, "definition": {"include_keywords": ["rent", "eviction"], "exclude_keywords": ["rental car"]}});
        let h = preset_from_show("housing", "Housing", &tuned).unwrap();
        assert_eq!((h.include_keywords, h.exclude_keywords), (vec!["rent".to_string(), "eviction".to_string()], vec!["rental car".to_string()]));
        assert!(preset_from_show("x", "X", &json!({"error": "no topic"})).is_none());
        // An order about bike lanes counts for the custom issue, with its words, and `answer` says it was checked.
        let c = Cache { fetched_at: "2026-12-15T00:00:00Z".into(), source_url: "u".into(), total_on_record: None, orders: vec![order("Protecting cyclists with a new bike lane program"), order("Something else")] };
        let a = answer(&c, &[p], &["my-bikes".to_string(), "unknown".to_string()], None, None);
        assert_eq!(a["checked"], json!(["my-bikes"]));
        assert_eq!(a["not_matched"], json!(["unknown"]));
        assert_eq!(a["orders"].as_array().unwrap().len(), 1);
        assert_eq!(a["orders"][0]["matches"][0]["issue"], "my-bikes");
    }
}
