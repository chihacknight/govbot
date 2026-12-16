//! Settings > Data: the sources besides the state legislatures. What is on this computer for
//! Chicago's City Council, federal executive orders and campaign money (FEC), read from the files
//! the Home tab already keeps. Nothing here calls the network or the FEC; refreshing executive
//! orders goes through `exec_orders` (a job) and removing the Chicago copy is a job of its own.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use super::{blocking, data_dir, workspace};
use crate::jobs::{self, Spec};
use crate::host::Host;

/// Where the council's bills are read from (`govbot audit --ward` reads the same folder).
fn chicago_dir() -> PathBuf {
    data_dir().join("repos").join("chi-legislation")
}

fn secs(t: std::time::SystemTime) -> Option<i64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Bytes, files and the newest change under a folder. Links are not followed.
fn walk(dir: &Path) -> (u64, u64, Option<i64>) {
    let (mut bytes, mut files, mut newest) = (0u64, 0u64, None::<i64>);
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                todo.push(e.path());
            } else if m.is_file() {
                bytes += m.len();
                files += 1;
                newest = newest.max(m.modified().ok().and_then(secs));
            }
        }
    }
    (bytes, files, newest)
}

fn chicago() -> Value {
    let dir = chicago_dir();
    if !dir.is_dir() {
        return json!({ "here": false });
    }
    let (bytes, files, newest) = walk(&dir);
    json!({ "here": true, "size_bytes": bytes, "files": files, "updated": newest })
}

/// `YYYY-MM-DD`-or-RFC 3339 text to Unix seconds, for the executive-order copy.
fn rfc3339_secs(t: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(t).ok().map(|d| d.timestamp())
}

fn exec_orders() -> Value {
    match super::exec_orders::saved_summary() {
        Some((fetched_at, count)) => json!({ "here": true, "updated": rfc3339_secs(&fetched_at), "orders": count }),
        None => json!({ "here": false }),
    }
}

/// A bioguide id is a capital letter and six digits (as in donors.rs): the only names counted.
fn is_bioguide_file(name: &str) -> bool {
    let Some(id) = name.strip_suffix(".json") else { return false };
    let b = id.as_bytes();
    b.len() == 7 && b[0].is_ascii_uppercase() && b[1..].iter().all(u8::is_ascii_digit)
}

/// The saved campaign-money answers (`donors/<bioguide>.json`): how many, and the newest fetch.
/// Only counts the files; the key is never read.
fn fec_in(dir: &Path) -> Value {
    let mut count = 0u64;
    let mut newest = None::<i64>;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if !is_bioguide_file(&e.file_name().to_string_lossy()) {
                continue;
            }
            let Some(v) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
            if v["schema"] != 1 {
                continue;
            }
            count += 1;
            newest = newest.max(v["fetched_at"].as_i64());
        }
    }
    if count == 0 { json!({ "here": false }) } else { json!({ "here": true, "members": count, "updated": newest }) }
}

/// What the other sources hold on this computer, for Settings' Data list.
#[tauri::command]
pub async fn data_sources() -> Result<Value, String> {
    blocking(|| Ok(json!({ "chicago": chicago(), "exec_orders": exec_orders(), "fec": fec_in(&workspace().join("donors")) }))).await
}

/// Delete the Chicago council copy, as a job (it can't be cancelled half way). The bills are not
/// downloaded by `govbot clone` yet, so this removes the folder itself; only that one folder.
#[tauri::command]
pub async fn remove_chicago(app: Host) -> Result<String, String> {
    blocking(move || {
        let spec = Spec {
            kind: "remove",
            key: "remove:chi:current".into(),
            title: "Removing Chicago City Council data".into(),
            tab: "settings",
            journey_id: None,
            steps: vec!["Deleting"],
            retry: None,
        };
        jobs::run(&app, spec, |_| {
            let dir = chicago_dir();
            match std::fs::symlink_metadata(&dir) {
                Err(_) => Ok("Nothing to remove".into()),
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(&dir).map(|_| "Removed".into()).map_err(|e| format!("{}: {e}", dir.display())),
                // A link is only unlinked: what it points to is not ours to delete.
                Ok(_) => std::fs::remove_file(&dir).map(|_| "Removed".into()).map_err(|e| format!("{}: {e}", dir.display())),
            }
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-sources-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_money_copy_counts_members_and_ignores_other_files() {
        let d = tmp("fec");
        assert_eq!(fec_in(&d)["here"], false);
        std::fs::write(d.join("S000250.json"), r#"{"schema":1,"fetched_at":1000}"#).unwrap();
        std::fs::write(d.join("Q000001.json"), r#"{"schema":1,"fetched_at":2000}"#).unwrap();
        std::fs::write(d.join("legislators.json"), "{}").unwrap();
        std::fs::write(d.join("X000002.json"), r#"{"schema":2,"fetched_at":9}"#).unwrap();
        let v = fec_in(&d);
        assert_eq!((v["members"].as_u64(), v["updated"].as_i64()), (Some(2), Some(2000)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn walk_adds_up_a_folder() {
        let d = tmp("walk");
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/b/x.json"), "12345").unwrap();
        std::fs::write(d.join("y"), "123").unwrap();
        let (bytes, files, newest) = walk(&d);
        assert_eq!((bytes, files), (8, 2));
        assert!(newest.is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
