//! The Explorer map's overview: how many bills each downloaded jurisdiction has. It reads the
//! same `govbot query catalog` answer as the bill list (cached by the CLI, so a fraction of a
//! second), and sends the window a few hundred bytes instead of every row. One state that
//! can't be read doesn't blank the map: the batch is retried a state at a time (as the
//! window's catalogStore does), and the ones that fail come back in `failed`.

use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::{blocking, read_catalog};

#[tauri::command]
pub async fn explorer_overview(codes: Vec<String>) -> Result<Value, String> {
    blocking(move || Ok(overview_gated(&codes, |c| crate::catalogs::reads_code(&[crate::catalogs::EXPLORE], c), read_catalog))).await
}

/// `overview_each` for the codes Explore may read; a state it may not (on disk but not in the
/// catalog list, or removed) is one more `failed` entry, not the whole map.
fn overview_gated(codes: &[String], may: impl Fn(&str) -> Result<(), String>, read: impl Fn(&[String]) -> Result<String, String>) -> Value {
    let mut ok = Vec::new();
    let mut refused = Vec::new();
    for c in codes {
        match may(c) {
            Ok(()) => ok.push(c.clone()),
            Err(error) => refused.push(json!({ "code": c, "error": error })),
        }
    }
    let mut v = if ok.is_empty() { json!({ "states": [], "failed": [] }) } else { overview_each(&ok, read) };
    if let Some(failed) = v["failed"].as_array_mut() {
        failed.extend(refused);
    }
    v
}

/// `{ states: [{ code, bills }], failed: [{ code, error }] }` from `read` (read_catalog, or a
/// fake in the tests): one call for every code, and when that fails, one call per code.
fn overview_each(codes: &[String], read: impl Fn(&[String]) -> Result<String, String>) -> Value {
    let catalog = |c: &[String]| -> Result<Value, String> {
        serde_json::from_str(&read(c)?).map_err(|e| format!("reading govbot's bill list: {e}"))
    };
    if let Ok(all) = catalog(codes) {
        return json!({ "states": counts(&all, codes), "failed": [] });
    }
    let (mut states, mut failed) = (Vec::new(), Vec::new());
    for code in codes {
        let one = std::slice::from_ref(code);
        match catalog(one) {
            Ok(c) => states.extend(counts(&c, one)),
            Err(e) => failed.push(json!({ "code": code, "error": e })),
        }
    }
    states.sort_by(|a, b| a["code"].as_str().cmp(&b["code"].as_str()));
    json!({ "states": states, "failed": failed })
}

/// `[{ code, bills }]`: every asked-for code, 0 when it has no bills.
fn counts(catalog: &Value, codes: &[String]) -> Vec<Value> {
    let mut n: BTreeMap<&str, u64> = codes.iter().map(|c| (c.as_str(), 0)).collect();
    for r in catalog["bills"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if let Some(k) = r["state"].as_str().and_then(|s| n.get_mut(s)) {
            *k += 1;
        }
    }
    n.iter().map(|(code, bills)| json!({ "code": code, "bills": bills })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(rows: &[(&str, &str)]) -> String {
        let bills: Vec<Value> = rows.iter().map(|(state, id)| json!({ "state": state, "id": id, "title": "t", "path": "p" })).collect();
        json!({ "bills": bills }).to_string()
    }
    fn codes(c: &[&str]) -> Vec<String> {
        c.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn counts_every_asked_code_and_only_those() {
        let text = catalog(&[("il", "HB1"), ("il", "HB2"), ("wy", "SF1"), ("zz", "X1")]);
        let o = overview_each(&codes(&["il", "wy", "usa"]), |_| Ok(text.clone()));
        assert_eq!(
            o,
            json!({ "states": [{ "code": "il", "bills": 2 }, { "code": "usa", "bills": 0 }, { "code": "wy", "bills": 1 }], "failed": [] })
        );
    }

    #[test]
    fn one_unreadable_state_leaves_the_others() {
        // The batch fails because of "ma"; each state is then read alone.
        let read = |c: &[String]| match c {
            [one] if one == "ma" => Err("ma is broken".to_string()),
            [one] if one == "il" => Ok(catalog(&[("il", "HB1"), ("il", "HB2")])),
            [one] if one == "wy" => Ok("not json".to_string()),
            [_] => Ok(catalog(&[])),
            _ => Err("one of them is broken".to_string()),
        };
        let o = overview_each(&codes(&["wy", "ma", "il", "oh"]), read);
        assert_eq!(o["states"], json!([{ "code": "il", "bills": 2 }, { "code": "oh", "bills": 0 }]));
        let failed: Vec<&str> = o["failed"].as_array().unwrap().iter().map(|f| f["code"].as_str().unwrap()).collect();
        assert_eq!(failed, ["wy", "ma"]);
        assert_eq!(o["failed"][1]["error"], "ma is broken");
        assert!(o["failed"][0]["error"].as_str().unwrap().starts_with("reading govbot's bill list"));
    }

    #[test]
    fn a_state_explore_may_not_read_is_one_failure_not_the_map() {
        let may = |c: &str| if c == "zz" { Err("not in the catalog list".to_string()) } else { Ok(()) };
        let asked = std::cell::RefCell::new(Vec::new());
        let read = |c: &[String]| {
            asked.borrow_mut().push(c.to_vec());
            Ok(catalog(&[("il", "HB1")]))
        };
        let o = overview_gated(&codes(&["zz", "il"]), may, read);
        assert_eq!(o["states"], json!([{ "code": "il", "bills": 1 }]));
        assert_eq!(o["failed"], json!([{ "code": "zz", "error": "not in the catalog list" }]));
        assert_eq!(*asked.borrow(), vec![codes(&["il"])], "the refused code is never read");
        let none = overview_gated(&codes(&["zz"]), may, |_| -> Result<String, String> { panic!("nothing to read") });
        assert_eq!(none, json!({ "states": [], "failed": [{ "code": "zz", "error": "not in the catalog list" }] }));
    }

    #[test]
    fn an_empty_answer_is_all_zeros() {
        let o = overview_each(&codes(&["il"]), |_| Ok("{}".to_string()));
        assert_eq!(o["states"], json!([{ "code": "il", "bills": 0 }]));
    }
}
