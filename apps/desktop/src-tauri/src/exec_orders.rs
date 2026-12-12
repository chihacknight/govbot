//! Federal executive orders on the person's issues (Home, "Executive orders").
//!
//! `exec_orders` reads recent executive orders from the Federal Register API (public domain, no
//! key: <https://www.federalregister.gov/developers/documentation/api/v1>), keeps them in the
//! workspace (`govbot_data/exec_orders/federal.json`, with the time they were fetched and the
//! exact query), and tags each one to the person's issues with the same keyword rules
//! `govbot tag` uses for bills: the built-in presets from `govbot issues --list`, an order counts
//! for an issue when one of its keywords is in the order's title or abstract and none of its
//! exclude words are. The Federal Register leaves most abstracts empty, so in practice this is
//! the title. Every order carries its Federal Register page and PDF, so the window can show
//! where each one came from.
//!
//! The cache is refreshed when it is older than `MAX_AGE_HOURS` (or on request). If the
//! Federal Register can't be reached, the last copy is used and the answer says so.

use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{app_cli, blocking, command, data_dir, run_output, workspace};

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

/// The API's answer into orders (anything without a document number or title is skipped).
pub fn parse_api(body: &Value) -> Vec<Order> {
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

fn cache_path() -> PathBuf {
    data_dir().join("exec_orders").join("federal.json")
}

fn read_cache(p: &Path) -> Option<Cache> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

fn write_cache(p: &Path, c: &Cache) -> Result<(), String> {
    let dir = p.parent().ok_or("no folder for the cache")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(".federal.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(c).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, p).map_err(|e| format!("{}: {e}", p.display()))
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
        orders: parse_api(&body),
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

/// The keywords of `keywords` found in `text`, by `govbot tag`'s rules
/// (actions/govbot/src/embeddings.rs `find_matching_keywords`): a phrase with a space is a plain
/// substring; `word*` matches words starting with `word`; a single word matches as a whole word,
/// also with an `s` or `es` ending.
pub fn matching_keywords(text: &str, keywords: &[String]) -> Vec<String> {
    let text = text.to_lowercase();
    keywords
        .iter()
        .filter(|k| {
            let k = k.to_lowercase();
            if k.contains(' ') {
                text.contains(&k)
            } else if let Some(stem) = k.strip_suffix('*') {
                Regex::new(&format!(r"\b{}", regex::escape(stem))).map(|re| re.is_match(&text)).unwrap_or_else(|_| text.contains(stem))
            } else {
                Regex::new(&format!(r"\b{}(?:e?s)?(?:\+|\b)", regex::escape(&k))).map(|re| re.is_match(&text)).unwrap_or_else(|_| text.contains(&k))
            }
        })
        .cloned()
        .collect()
}

/// Which of the person's issues an order counts for, and the words that made it count.
pub fn tag(order: &Order, presets: &[Preset], issues: &[String]) -> Vec<Value> {
    let text = format!("{} {}", order.title, order.r#abstract.as_deref().unwrap_or(""));
    presets
        .iter()
        .filter(|p| issues.contains(&p.slug))
        .filter(|p| matching_keywords(&text, &p.exclude_keywords).is_empty())
        .filter_map(|p| {
            let hit = matching_keywords(&text, &p.include_keywords);
            (!hit.is_empty()).then(|| json!({ "issue": p.slug, "label": p.label, "keywords": hit }))
        })
        .collect()
}

/// The answer for the window: the orders that count for at least one issue, newest first.
pub fn answer(c: &Cache, presets: &[Preset], issues: &[String], stale: Option<String>) -> Value {
    let orders: Vec<Value> = c
        .orders
        .iter()
        .filter_map(|o| {
            let m = tag(o, presets, issues);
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
            "rule": "An order counts for an issue when one of the issue's keywords (govbot issues --list, the same ones govbot tag uses for bills) is in its title or abstract and none of its exclude words are.",
        },
        "stale": stale.is_some(),
        "error": stale,
        "not_matched": issues.iter().filter(|i| !known.contains(&i.as_str())).collect::<Vec<_>>(),
        "orders": orders,
    })
}

fn presets() -> Result<Vec<Preset>, String> {
    let mut c = command(app_cli());
    c.args(["issues", "--list"]).current_dir(workspace());
    let out = run_output(c, "govbot issues --list")?;
    serde_json::from_str(&out).map_err(|e| format!("govbot issues --list: {e}"))
}

/// Recent federal executive orders that count for these issues (issue slugs, as in `my_audit`).
/// `refresh` refetches even when the copy on this computer is recent.
#[tauri::command]
pub async fn exec_orders(issues: Vec<String>, refresh: bool) -> Result<Value, String> {
    let presets = blocking(presets).await?;
    let path = cache_path();
    let cached = read_cache(&path);
    let (cache, stale) = match cached {
        Some(c) if !refresh && fresh(&c, chrono::Utc::now()) => (c, None),
        old => match fetch().await {
            Ok(c) => {
                write_cache(&path, &c)?;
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
    Ok(answer(&cache, &presets, &issues, stale))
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

    #[test]
    fn keywords_match_like_govbot_tag() {
        let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(matching_keywords("Decreasing Housing Costs", &k(&["housing"])), ["housing"]);
        assert_eq!(matching_keywords("Ending Cashless Bail", &k(&["cashless bail"])), ["cashless bail"]);
        assert_eq!(matching_keywords("Fair Redistricting Now", &k(&["redistrict*"])), ["redistrict*"]);
        assert_eq!(matching_keywords("New taxes on fuel", &k(&["tax"])), ["tax"]);
        assert!(matching_keywords("Taxonomy of Federal Records", &k(&["tax"])).is_empty());
    }

    #[test]
    fn an_order_counts_only_for_chosen_issues_and_not_when_excluded() {
        let p = vec![preset("labor", &["union"], &["credit union"]), preset("housing", &["housing"], &[])];
        let both = order("Housing and Union Workers");
        let issues = vec!["housing".to_string()];
        let m = tag(&both, &p, &issues);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0]["issue"], "housing");
        let all = vec!["housing".to_string(), "labor".to_string()];
        assert_eq!(tag(&both, &p, &all).len(), 2);
        assert!(tag(&order("Supervising Credit Union Lending"), &p, &all).is_empty());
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
        let o = parse_api(&body);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].number.as_deref(), Some("14441"));
        assert_eq!(o[0].president.as_deref(), Some("Donald Trump"));
        assert!(o[0].html_url.is_some());
        assert_eq!(o[0].pdf_url, None);
    }

    #[test]
    fn the_answer_lists_matches_newest_first_and_names_unknown_issues() {
        let c = Cache {
            fetched_at: "2026-12-12T19:00:00Z".into(),
            source_url: query_url(),
            total_on_record: Some(3),
            orders: vec![order("Decreasing Housing Costs"), order("Renaming a Mountain"), order("Promoting Housing Supply")],
        };
        let a = answer(&c, &[preset("housing", &["housing"], &[])], &["housing".into(), "my-own".into()], None);
        assert_eq!(a["orders"].as_array().unwrap().len(), 2);
        assert_eq!(a["orders"][0]["title"], "Decreasing Housing Costs");
        assert_eq!(a["not_matched"], json!(["my-own"]));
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
    }
}
