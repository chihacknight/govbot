//! The Explorer map's overview: how many bills each downloaded jurisdiction has. It reads the
//! same `govbot query catalog` answer as the bill list (cached by the CLI, so a fraction of a
//! second), and sends the window a few hundred bytes instead of every row.

use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::{blocking, read_catalog};

#[tauri::command]
pub async fn explorer_overview(codes: Vec<String>) -> Result<Value, String> {
    blocking(move || {
        let text = read_catalog(&codes)?;
        let catalog: Value = serde_json::from_str(&text).map_err(|e| format!("reading govbot's bill list: {e}"))?;
        Ok(overview(&catalog, &codes))
    })
    .await
}

/// `{ states: [{ code, bills }] }`: every asked-for code, 0 when it has no bills.
fn overview(catalog: &Value, codes: &[String]) -> Value {
    let mut counts: BTreeMap<&str, u64> = codes.iter().map(|c| (c.as_str(), 0)).collect();
    for r in catalog["bills"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if let Some(n) = r["state"].as_str().and_then(|s| counts.get_mut(s)) {
            *n += 1;
        }
    }
    json!({ "states": counts.iter().map(|(code, bills)| json!({ "code": code, "bills": bills })).collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &str, id: &str) -> Value {
        json!({ "state": state, "session": "1", "bill": id, "id": id, "title": "t", "path": "p" })
    }

    #[test]
    fn counts_every_asked_code_and_only_those() {
        let catalog = json!({ "bills": [row("il", "HB1"), row("il", "HB2"), row("wy", "SF1"), row("zz", "X1")] });
        let codes = ["il".to_string(), "wy".to_string(), "usa".to_string()];
        assert_eq!(
            overview(&catalog, &codes),
            json!({ "states": [{ "code": "il", "bills": 2 }, { "code": "usa", "bills": 0 }, { "code": "wy", "bills": 1 }] })
        );
    }

    #[test]
    fn an_empty_or_odd_answer_is_all_zeros() {
        assert_eq!(overview(&json!({}), &["il".to_string()]), json!({ "states": [{ "code": "il", "bills": 0 }] }));
    }
}
