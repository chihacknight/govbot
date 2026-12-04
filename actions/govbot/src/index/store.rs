//! On-disk layout and change detection for indexes.
//!
//! Layout: `<govbot_data>/index/<repo-folder>/<kind>/manifest.json`, where the manifest
//! records, per bill, a sha256 of the bytes the index was built from. Comparing it with
//! the repo's current hashes tells a builder which bills to (re)index or drop.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::logs_jsonl::{is_legacy_vote_file, VOTE_EVENT_LOG_FILE};

pub const SCHEMA: u32 = 1;
const MANIFEST_FILE: &str = "manifest.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexKind {
    Bills,
    People,
}

impl IndexKind {
    pub fn dir_name(self) -> &'static str {
        match self {
            IndexKind::Bills => "bills",
            IndexKind::People => "people",
        }
    }
}

/// `<index_root>/<repo-folder>/<kind>/`
pub fn kind_dir(index_root: &Path, repo: &str, kind: IndexKind) -> PathBuf {
    index_root.join(repo).join(kind.dir_name())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub kind: String,
    pub built_at: String,
    /// bill id (`<state>/<session>/<bill>`) -> sha256 hex of its inputs
    pub inputs: BTreeMap<String, String>,
}

impl Manifest {
    pub fn new(kind: IndexKind, inputs: BTreeMap<String, String>) -> Self {
        Manifest {
            schema: SCHEMA,
            kind: kind.dir_name().to_string(),
            built_at: chrono::Utc::now().to_rfc3339(),
            inputs,
        }
    }

    /// `None` when no manifest exists yet; an error when one exists but is unreadable.
    pub fn load(kind_dir: &Path) -> Result<Option<Manifest>> {
        let path = kind_dir.join(MANIFEST_FILE);
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let manifest: Manifest =
            serde_json::from_str(&raw).with_context(|| format!("parsing {}", path.display()))?;
        Ok(Some(manifest))
    }

    /// Write a temp file next to the manifest, then rename it into place.
    pub fn save(&self, kind_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(kind_dir)?;
        let tmp = kind_dir.join(format!("{MANIFEST_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, kind_dir.join(MANIFEST_FILE))?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Diff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl Diff {
    pub fn between(old: Option<&Manifest>, current: &BTreeMap<String, String>) -> Diff {
        let empty = BTreeMap::new();
        let old = old.map_or(&empty, |m| &m.inputs);
        let mut diff = Diff::default();
        for (id, hash) in current {
            match old.get(id) {
                None => diff.added.push(id.clone()),
                Some(prev) if prev != hash => diff.changed.push(id.clone()),
                _ => {}
            }
        }
        diff.removed = old
            .keys()
            .filter(|id| !current.contains_key(*id))
            .cloned()
            .collect();
        diff
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

/// Repo folders under `repos_dir` that hold bill data (they contain `country:us`), sorted.
/// Detected by layout rather than `.git` so the mocks work too.
pub fn repo_folders_present(repos_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(repos_dir) else {
        return Vec::new();
    };
    let mut folders: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join(crate::layout::country_us()).is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    folders.sort();
    folders
}

/// sha256 hex of every bill's inputs in one repo folder, keyed `<state>/<session>/<bill>`.
///
/// Inputs are `metadata.json` followed by the bill's vote events: `vote_event_logs.jsonl`,
/// or in the old layout the real vote files in `logs/`, sorted by name. Sessions shadowed by
/// a session pair are skipped, as every other reader does.
pub fn current_inputs(repo_dir: &Path, repos_dir: &Path) -> Result<BTreeMap<String, String>> {
    let shadowed = crate::git::shadowed_session_dirs(repos_dir);
    let mut out = BTreeMap::new();
    for state in sorted_dirs(&repo_dir.join(crate::layout::country_us())) {
        let state_name = file_name(&state);
        let state_name = crate::layout::value(&state_name, "state")
            .unwrap_or(&state_name)
            .to_string();
        for session in sorted_dirs(&state.join("sessions")) {
            if shadowed.contains(&session) {
                continue;
            }
            let session_name = file_name(&session);
            for bill in sorted_dirs(&session.join("bills")) {
                let Ok(metadata) = std::fs::read(bill.join("metadata.json")) else {
                    continue;
                };
                let mut hasher = Sha256::new();
                hasher.update(&metadata);
                for path in vote_files(&bill) {
                    if let Ok(bytes) = std::fs::read(&path) {
                        hasher.update(&bytes);
                    }
                }
                let id = format!("{state_name}/{session_name}/{}", file_name(&bill));
                out.insert(id, hex(&hasher.finalize()));
            }
        }
    }
    Ok(out)
}

fn vote_files(bill: &Path) -> Vec<PathBuf> {
    let jsonl = bill.join(VOTE_EVENT_LOG_FILE);
    if jsonl.is_file() {
        return vec![jsonl];
    }
    let Ok(entries) = std::fs::read_dir(bill.join("logs")) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_str().is_some_and(is_legacy_vote_file))
        .map(|e| e.path())
        .collect();
    paths.sort();
    paths
}

fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `wy-legislation/country:us/state:wy/sessions/2025/bills`, under repos/.
    fn wy_2025_bills() -> PathBuf {
        Path::new("wy-legislation")
            .join(crate::layout::state_dir("wy"))
            .join("sessions/2025/bills")
    }

    /// Copy `HB0001..HB0003` of wy 2025 into `<tmp>/repos/wy-legislation`.
    fn mini_repos() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("mocks/govbot_data/repos")
            .join(wy_2025_bills());
        let dst = tmp.path().join("repos").join(wy_2025_bills());
        for id in ["HB0001", "HB0002", "HB0003"] {
            std::fs::create_dir_all(dst.join(id)).unwrap();
            for entry in std::fs::read_dir(src.join(id)).unwrap().flatten() {
                if entry.path().is_file() {
                    std::fs::copy(entry.path(), dst.join(id).join(entry.file_name())).unwrap();
                }
            }
        }
        tmp
    }

    fn inputs(tmp: &tempfile::TempDir) -> BTreeMap<String, String> {
        let repos = tmp.path().join("repos");
        current_inputs(&repos.join("wy-legislation"), &repos).unwrap()
    }

    fn bill_dir(tmp: &tempfile::TempDir, id: &str) -> PathBuf {
        tmp.path().join("repos").join(wy_2025_bills()).join(id)
    }

    #[test]
    fn manifest_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("wy-legislation/bills");
        assert!(Manifest::load(&dir).unwrap().is_none());
        let m = Manifest::new(
            IndexKind::Bills,
            BTreeMap::from([("wy/2025/HB1".into(), "ab".into())]),
        );
        m.save(&dir).unwrap();
        assert_eq!(Manifest::load(&dir).unwrap(), Some(m));
    }

    #[test]
    fn atomic_save_leaves_no_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        Manifest::new(IndexKind::People, BTreeMap::new())
            .save(tmp.path())
            .unwrap();
        Manifest::new(IndexKind::People, BTreeMap::new())
            .save(tmp.path())
            .unwrap();
        let names: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("manifest.json")]);
    }

    #[test]
    fn diff_detects_added_changed_removed() {
        let tmp = mini_repos();
        let first = inputs(&tmp);
        assert_eq!(first.len(), 3);
        let manifest = Manifest::new(IndexKind::Bills, first);
        assert!(Diff::between(Some(&manifest), &inputs(&tmp)).is_empty());

        // changed: a vote log appears; removed: a bill goes; added: a new bill appears.
        std::fs::write(
            bill_dir(&tmp, "HB0001").join("vote_event_logs.jsonl"),
            "{}\n",
        )
        .unwrap();
        std::fs::remove_dir_all(bill_dir(&tmp, "HB0002")).unwrap();
        std::fs::create_dir_all(bill_dir(&tmp, "HB0009")).unwrap();
        std::fs::write(bill_dir(&tmp, "HB0009").join("metadata.json"), "{}").unwrap();

        let diff = Diff::between(Some(&manifest), &inputs(&tmp));
        assert_eq!(diff.added, vec!["wy/2025/HB0009"]);
        assert_eq!(diff.changed, vec!["wy/2025/HB0001"]);
        assert_eq!(diff.removed, vec!["wy/2025/HB0002"]);
    }

    #[test]
    fn no_manifest_means_everything_is_added() {
        let tmp = mini_repos();
        assert_eq!(Diff::between(None, &inputs(&tmp)).added.len(), 3);
    }
}
