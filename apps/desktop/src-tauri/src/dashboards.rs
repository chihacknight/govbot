//! Installed dashboards: the folders under `<workspace>/dashboards/`.
//!
//! Each holds a `dashboard.json` (the contract is `apps/desktop/DASHBOARDS.md`). This reads them
//! for the tab bar. A folder that is not a valid dashboard is reported in `problems`, never shown
//! as a tab, so a broken one cannot take the others down. The folders are untrusted: links are
//! never followed, `dashboard.json` must be a regular file of at most 64 KiB, and only its plain
//! text fields are read; nothing in a dashboard folder is run here. This is a listing, not the
//! check: `entry`, `bridge` and `catalogs` are left to `govbot dash check`, which the dashboard
//! host runs before it shows anything.

use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;

const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_NAME: usize = 40;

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
/// Tab names a dashboard may not take, so it cannot pass for a built-in tab.
const BUILT_IN_NAMES: [&str; 5] = ["for you", "explore", "settings", "add", "+"];

/// A text field of the manifest, trimmed, without control or bidi-formatting characters.
fn text(v: &Value, key: &str) -> String {
    let t = v.get(key).and_then(Value::as_str).unwrap_or("");
    let t: String = t.chars().filter(|c| !c.is_control() && !matches!(*c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069 | 0xFEFF)).collect();
    t.trim().to_string()
}

/// `dashboard.json` as text: a regular file (not a link, pipe or device) of at most 64 KiB.
fn read_manifest(dir: &Path) -> Result<String, String> {
    let file = dir.join("dashboard.json");
    let meta = std::fs::symlink_metadata(&file).map_err(|_| "no readable dashboard.json".to_string())?;
    if !meta.is_file() {
        return Err("dashboard.json must be a plain file".into());
    }
    if meta.len() > MAX_MANIFEST {
        return Err("dashboard.json is too large".into());
    }
    let mut raw = String::new();
    std::fs::File::open(&file)
        .and_then(|f| f.take(MAX_MANIFEST + 1).read_to_string(&mut raw))
        .map_err(|_| "dashboard.json is not readable text".to_string())?;
    if raw.len() as u64 > MAX_MANIFEST {
        return Err("dashboard.json is too large".into());
    }
    Ok(raw)
}

fn read_one(dir: &Path, folder: &str) -> Result<Dashboard, String> {
    let raw = read_manifest(dir)?;
    let v: Value = serde_json::from_str(&raw).map_err(|e| format!("dashboard.json is not valid JSON: {e}"))?;
    // Not trimmed or cleaned: the id must be exactly the folder name.
    let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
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
    if name.chars().count() > MAX_NAME {
        return Err(format!("name is longer than {MAX_NAME} characters"));
    }
    if BUILT_IN_NAMES.contains(&name.to_lowercase().as_str()) {
        return Err(format!("\"{name}\" is the name of a built-in tab"));
    }
    Ok(Dashboard { id, name, version: text(&v, "version"), description: text(&v, "description"), icon: text(&v, "icon") })
}

/// Lists `root/*/dashboard.json`, sorted by id. A missing `root` is an empty list.
pub fn list_in(root: &Path) -> Listing {
    let mut out = Listing::default();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    let all: Vec<_> = entries.flatten().collect();
    let links: Vec<_> = all.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink())).collect();
    let mut dirs: Vec<_> = all.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).collect();
    dirs.sort_by_key(|e| e.file_name());
    // Linked folders are not followed; say so rather than hide them.
    for e in &links {
        let folder = e.file_name().to_string_lossy().to_string();
        if !folder.starts_with('.') {
            out.problems.push(Problem { folder, message: "a linked folder is not used; copy the dashboard in instead".into() });
        }
    }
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

/// Async and on a blocking thread: the folders are untrusted and a slow disk must not freeze the window.
#[tauri::command]
pub async fn dashboards_list() -> Listing {
    tauri::async_runtime::spawn_blocking(|| list_in(&dir())).await.unwrap_or_default()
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

/// Deletes one installed dashboard's folder. The id is checked, the folder must be a real folder
/// (not a link) directly under `root`, and links inside it are removed, never followed.
pub fn remove_in(root: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("not a dashboard id".into());
    }
    let p = root.join(id);
    let meta = std::fs::symlink_metadata(&p).map_err(|_| "that dashboard is not installed".to_string())?;
    if !meta.is_dir() {
        return Err("that dashboard is not a plain folder, so it was left alone".into());
    }
    std::fs::remove_dir_all(&p).map_err(|e| format!("could not delete the folder: {e}"))
}

#[tauri::command]
pub async fn dashboard_remove(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || remove_in(&dir(), &id)).await.map_err(|e| e.to_string())?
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
        put(&r, "padded", r#"{"id":" padded ","name":"X"}"#);
        put(&r, "longname", &format!(r#"{{"id":"longname","name":"{}"}}"#, "x".repeat(41)));
        put(&r, "fake", r#"{"id":"fake","name":"Settings"}"#);
        put(&r, "huge", &format!(r#"{{"id":"huge","name":"X","description":"{}"}}"#, "x".repeat(70_000)));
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
        assert_eq!(bad, ["Bad_Id", "broken", "empty", "explore", "fake", "huge", "longname", "noname", "padded", "wrong"]);
        assert!(l.problems.iter().find(|p| p.folder == "wrong").unwrap().message.contains("folder name"));
        let _ = fs::remove_dir_all(&r);
    }

    #[cfg(unix)]
    #[test]
    fn links_and_non_files_are_not_followed() {
        use std::os::unix::fs::symlink;
        let r = scratch("links");
        let real = scratch("links-real");
        put(&real, "x", r#"{"id":"x","name":"X"}"#);
        symlink(real.join("x"), r.join("x")).unwrap(); // a linked folder
        fs::create_dir_all(r.join("pipe")).unwrap();
        symlink("/dev/zero", r.join("pipe").join("dashboard.json")).unwrap(); // a link as the manifest
        fs::create_dir_all(r.join("dir")).unwrap();
        fs::create_dir_all(r.join("dir").join("dashboard.json")).unwrap(); // a folder as the manifest
        let l = list_in(&r);
        assert!(l.dashboards.is_empty());
        let bad: Vec<_> = l.problems.iter().map(|p| p.folder.as_str()).collect();
        assert_eq!(bad, ["x", "dir", "pipe"]);
        let _ = fs::remove_dir_all(&r);
        let _ = fs::remove_dir_all(&real);
    }

    #[test]
    fn remove_deletes_the_folder_only() {
        let r = scratch("remove");
        put(&r, "a", r#"{"id":"a","name":"A"}"#);
        put(&r, "b", r#"{"id":"b","name":"B"}"#);
        assert!(remove_in(&r, "../x").is_err());
        assert!(remove_in(&r, "gone").is_err());
        remove_in(&r, "a").unwrap();
        assert!(!r.join("a").exists() && r.join("b").exists());
        #[cfg(unix)]
        {
            let keep = scratch("remove-keep");
            fs::write(keep.join("f"), "x").unwrap();
            std::os::unix::fs::symlink(&keep, r.join("link")).unwrap();
            assert!(remove_in(&r, "link").is_err(), "a linked folder is refused");
            assert!(keep.join("f").exists());
            let _ = fs::remove_dir_all(&keep);
        }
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
