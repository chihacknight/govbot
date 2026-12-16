//! The Illinois and Chicago elections feed (`il-elections`, a live catalog): the races on
//! upcoming ballots and the candidates running, as Govbot's scrape-elections action publishes
//! them (`schemas/govbot.elections.schema.json`). Fetched only here, from the registry's
//! address, and saved as `govbot_data/catalogs/il-elections.json` with the fetch time and the
//! address, so dashboards read the saved copy and say how old it is.
//!
//! News-sourced "potential candidates" are left out of the rows: the catalog lists only
//! candidates the official lists name.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::jobs::{self, Spec};

/// The feed is about 0.6 MB; anything past this is not the feed.
const MAX_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub fetched_at: String,
    pub source_url: String,
    pub data: Value,
}

pub fn saved_file(data: &Path) -> PathBuf {
    data.join("catalogs").join("il-elections.json")
}

/// The saved copy, if it is one this app can read.
pub fn read_saved(file: &Path) -> Option<Saved> {
    let s: Saved = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    check(&s.data).ok()?;
    Some(s)
}

/// Is this the feed? A `races` list with at least one race that has an id.
pub fn check(data: &Value) -> Result<(), String> {
    let races = data["races"].as_array().ok_or("the elections feed has no races list")?;
    if !races.iter().any(|r| r["id"].is_string()) {
        return Err("the elections feed has no races".into());
    }
    Ok(())
}

/// Catalog rows: `races` (each race without its candidates, plus how many there are) or
/// `candidates` (each named candidate, with its race). A race's source is its official list,
/// else the feed's own address.
pub fn rows(s: &Saved, kind: &str, catalog: &str, path: &str) -> Vec<super::Row> {
    let mut out = Vec::new();
    for r in s.data["races"].as_array().into_iter().flatten() {
        let Some(id) = r["id"].as_str() else { continue };
        // The race's official list, else the feed it came in.
        let official = r["official_list_url"].as_str().and_then(|u| super::web_link(Some(u))).or_else(|| super::web_link(Some(&s.source_url)));
        let named = r["candidates"].as_array().cloned().unwrap_or_default();
        match kind {
            "races" => {
                let mut f = r.clone();
                if let Some(o) = f.as_object_mut() {
                    o.shift_remove("candidates");
                    o.shift_remove("potential_candidates");
                    o.insert("candidate_count".into(), json!(named.len()));
                }
                out.push(super::Row { key: id.to_string(), fields: f, source: super::saved_source(catalog, path, official.clone()) });
            }
            "candidates" => {
                for (i, c) in named.iter().enumerate() {
                    let mut f = c.clone();
                    if let Some(o) = f.as_object_mut() {
                        o.insert("race_id".into(), json!(id));
                        o.entry("office").or_insert_with(|| r["office"].clone());
                        o.insert("jurisdiction".into(), r["jurisdiction"].clone());
                        o.insert("ballot_date".into(), r["ballot_date"].clone());
                    }
                    let name = c["name"].as_str().map(String::from).unwrap_or_else(|| format!("{i}"));
                    out.push(super::Row { key: format!("{id}/{name}"), fields: f, source: super::saved_source(catalog, path, official.clone()) });
                }
            }
            _ => {}
        }
    }
    out
}

fn fetch(url: &str) -> Result<Value, String> {
    // reqwest is built without a TLS provider of its own; an error just means one is installed.
    let _ = rustls::crypto::ring::default_provider().install_default();
    tauri::async_runtime::block_on(async {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .user_agent(concat!("govbot-desktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        let mut r = client.get(url).send().await.map_err(|e| format!("Couldn't reach the elections feed: {}", e.without_url()))?;
        if !r.status().is_success() {
            return Err(format!("The elections feed answered {}", r.status()));
        }
        let too_big = || "The elections feed is far larger than expected".to_string();
        if r.content_length().is_some_and(|n| n > MAX_BYTES) {
            return Err(too_big());
        }
        let mut body = Vec::new();
        while let Some(chunk) = r.chunk().await.map_err(|e| format!("The download stopped: {}", e.without_url()))? {
            body.extend_from_slice(&chunk);
            if body.len() as u64 > MAX_BYTES {
                return Err(too_big());
            }
        }
        serde_json::from_slice(&body).map_err(|e| format!("The elections feed isn't JSON: {e}"))
    })
}

/// Save a copy next to the old one, then swap it in, so a failed write leaves the old copy.
pub fn save(file: &Path, s: &Saved) -> Result<(), String> {
    let dir = file.parent().ok_or("no folder for the elections copy")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".il-elections.json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(s).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", file.display())
    })
}

/// Fetch the feed and save it (the catalog's install and update), as a job.
pub(crate) fn update_job(app: &crate::host::Host, url: &str, data: &Path) -> Result<String, String> {
    let spec = Spec {
        kind: "download",
        key: "catalog:il-elections".into(),
        title: "Downloading Illinois and Chicago elections".into(),
        tab: "settings",
        journey_id: None,
        steps: vec!["Downloading"],
        retry: None,
    };
    let (url, file) = (url.to_string(), saved_file(data));
    jobs::run(app, spec, move |ctx| {
        let body = fetch(&url)?;
        check(&body)?;
        if ctx.cancelled() {
            return Err("Cancelled".into());
        }
        let races = body["races"].as_array().map_or(0, Vec::len);
        let fetched_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        save(&file, &Saved { fetched_at, source_url: url, data: body })?;
        Ok(format!("Illinois and Chicago elections: {races} races"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed() -> Value {
        json!({ "generated_at": "2026-12-14T03:53:33Z", "races": [
            { "id": "chicago-mayor", "jurisdiction": "chicago", "office": "Mayor", "ballot_date": "2027-02-23",
              "official_list_url": "https://chicagoelections.gov/", "candidates": [
                { "name": "Casey R. Sample", "office": "Mayor", "party": null, "source": "Chicago Board of Elections" } ],
              "potential_candidates": [ { "name": "Rumored Person" } ] },
            { "id": "ward-1", "jurisdiction": "chicago", "office": "Alderperson", "official_list_url": "javascript:alert(1)", "candidates": [] },
            { "office": "no id" }
        ]})
    }

    #[test]
    fn races_and_candidates_become_rows_with_their_official_list() {
        let s = Saved { fetched_at: "2026-12-14T09:00:00Z".into(), source_url: "https://getgovbot.org/dashboard/elections.json".into(), data: feed() };
        let races = rows(&s, "races", "il-elections", "govbot_data/catalogs/il-elections.json");
        assert_eq!(races.len(), 2, "a race without an id is skipped");
        assert_eq!(races[0].key, "chicago-mayor");
        assert_eq!(races[0].fields["candidate_count"], 1);
        assert!(races[0].fields.get("candidates").is_none() && races[0].fields.get("potential_candidates").is_none());
        assert_eq!(races[0].source["source_url"], "https://chicagoelections.gov/");
        assert_eq!(races[1].source["source_url"], "https://getgovbot.org/dashboard/elections.json", "not a web link: the feed it came in");
        let cands = rows(&s, "candidates", "il-elections", "p");
        assert_eq!(cands.len(), 1, "potential candidates are not listed");
        assert_eq!(cands[0].key, "chicago-mayor/Casey R. Sample");
        assert_eq!((cands[0].fields["race_id"].as_str(), cands[0].fields["ballot_date"].as_str()), (Some("chicago-mayor"), Some("2027-02-23")));
        assert!(rows(&s, "bills", "il-elections", "p").is_empty());
    }

    #[test]
    fn only_a_feed_with_races_is_saved_and_read() {
        assert!(check(&json!({ "races": [] })).is_err());
        assert!(check(&json!({ "error": "x" })).is_err());
        let d = std::env::temp_dir().join(format!("govbot-elections-{}", std::process::id()));
        let f = saved_file(&d);
        assert!(read_saved(&f).is_none());
        save(&f, &Saved { fetched_at: "t".into(), source_url: "u".into(), data: feed() }).unwrap();
        assert_eq!(read_saved(&f).unwrap().data["races"].as_array().unwrap().len(), 3);
        std::fs::write(&f, r#"{"fetched_at":"t","source_url":"u","data":{"races":[]}}"#).unwrap();
        assert!(read_saved(&f).is_none(), "an edited copy without races isn't used");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1, "no temp file left");
        let _ = std::fs::remove_dir_all(&d);
    }
}
