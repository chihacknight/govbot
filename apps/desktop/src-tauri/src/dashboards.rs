//! Installed dashboards: the folders under `<workspace>/dashboards/`.
//!
//! Each holds a `dashboard.json` (the contract is `apps/desktop/DASHBOARDS.md`). This reads them
//! for the tab bar. A folder that is not a valid dashboard is reported in `problems`, never shown
//! as a tab, so a broken one cannot take the others down. Only the manifest's plain text fields
//! are read; nothing in a dashboard folder is run here.

use serde::Serialize;
use serde_json::Value;
use std::path::Path;

/// What the tab bar needs about one dashboard.
#[derive(Serialize, Debug, PartialEq)]
pub struct Dashboard {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: String,
}

/// A folder that could not be listed, and why, in plain words.
#[derive(Serialize, Debug, PartialEq)]
pub struct Problem {
    pub folder: String,
    pub message: String,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Listing {
    pub dashboards: Vec<Dashboard>,
    pub problems: Vec<Problem>,
}

/// `^[a-z0-9][a-z0-9-]{0,62}$`
fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=63).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

const RESERVED: [&str; 2] = ["for-you", "explore"];

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn read_one(dir: &Path, folder: &str) -> Result<Dashboard, String> {
    let raw = std::fs::read_to_string(dir.join("dashboard.json"))
        .map_err(|_| "no readable dashboard.json".to_string())?;
    let v: Value = serde_json::from_str(&raw).map_err(|e| format!("dashboard.json is not valid JSON: {e}"))?;
    let id = text(&v, "id");
    if !valid_id(&id) {
        return Err("id must be lowercase letters, digits and dashes".into());
    }
    if id != folder {
        return Err(format!("id \"{id}\" does not match the folder name"));
    }
    if RESERVED.contains(&id.as_str()) {
        return Err(format!("\"{id}\" is a reserved name"));
    }
    let name = text(&v, "name");
    if name.is_empty() {
        return Err("name is missing".into());
    }
    Ok(Dashboard { id, name, version: text(&v, "version"), description: text(&v, "description"), icon: text(&v, "icon") })
}

/// Lists `root/*/dashboard.json`, sorted by id. A missing `root` is an empty list.
pub fn list_in(root: &Path) -> Listing {
    let mut out = Listing::default();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    let mut dirs: Vec<_> = entries.flatten().filter(|e| e.path().is_dir()).collect();
    dirs.sort_by_key(|e| e.file_name());
    for e in dirs {
        let folder = e.file_name().to_string_lossy().to_string();
        if folder.starts_with('.') {
            continue;
        }
        match read_one(&e.path(), &folder) {
            Ok(d) => out.dashboards.push(d),
            Err(message) => out.problems.push(Problem { folder, message }),
        }
    }
    out
}

pub fn dir() -> std::path::PathBuf {
    crate::folder::workspace().join("dashboards")
}

#[tauri::command]
pub fn dashboards_list() -> Listing {
    list_in(&dir())
}

/// The folder of one dashboard, for "Open folder". The id is checked, so it cannot name a path.
#[tauri::command]
pub fn dashboard_folder(id: String) -> Result<String, String> {
    if !valid_id(&id) {
        return Err("not a dashboard id".into());
    }
    let p = dir().join(&id);
    if !p.is_dir() {
        return Err("that dashboard is not installed".into());
    }
    Ok(p.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-dash-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(root: &Path, folder: &str, json: &str) {
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("dashboard.json"), json).unwrap();
    }

    #[test]
    fn lists_valid_manifests_and_reports_the_rest() {
        let r = scratch("list");
        put(&r, "housing-votes", r#"{"id":"housing-votes","name":"Housing votes","version":"0.1.0","description":"d","icon":"home"}"#);
        put(&r, "a-first", r#"{"id":"a-first","name":"First"}"#);
        put(&r, "wrong", r#"{"id":"other","name":"X"}"#);
        put(&r, "explore", r#"{"id":"explore","name":"X"}"#);
        put(&r, "Bad_Id", r#"{"id":"Bad_Id","name":"X"}"#);
        put(&r, "noname", r#"{"id":"noname"}"#);
        put(&r, "broken", "{not json");
        fs::create_dir_all(r.join("empty")).unwrap();
        fs::create_dir_all(r.join(".hidden")).unwrap();
        fs::write(r.join("a-file.txt"), "x").unwrap();

        let l = list_in(&r);
        let ids: Vec<_> = l.dashboards.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["a-first", "housing-votes"], "sorted, valid only");
        assert_eq!(l.dashboards[1].name, "Housing votes");
        assert_eq!(l.dashboards[1].icon, "home");
        let bad: Vec<_> = l.problems.iter().map(|p| p.folder.as_str()).collect();
        assert_eq!(bad, ["Bad_Id", "broken", "empty", "explore", "noname", "wrong"]);
        assert!(l.problems.iter().find(|p| p.folder == "wrong").unwrap().message.contains("folder name"));
        let _ = fs::remove_dir_all(&r);
    }

    #[test]
    fn a_missing_folder_is_an_empty_list() {
        assert_eq!(list_in(Path::new("/nonexistent/govbot/dashboards")), Listing::default());
    }

    #[test]
    fn id_rules() {
        for ok in ["a", "0", "housing-votes", "a-b-c"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in ["", "-a", "A", "a_b", "a b", "../x", &"a".repeat(64)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
