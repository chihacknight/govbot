//! Folder names in the data layout: `country:us/state:wy/sessions/<session>/bills/<bill>`.
//!
//! Two of those folders are named `key:value`. Everything that builds or reads one goes
//! through here. Windows can't hold `:` in a file name (#21), so there every `:` in a data
//! repo's file names is `_` on disk (`country_us/state_wy`), and govbot writes a clone's
//! files itself (`checkout.rs`). Paths that leave the machine (citations, `sources.log`,
//! RSS guids) keep the repo's own `:` names everywhere: see `repo_path`.

use std::path::PathBuf;

/// What separates a layout folder's key from its value on disk.
#[cfg(not(windows))]
const SEPARATOR: char = ':';
#[cfg(windows)]
const SEPARATOR: char = '_';

/// A file or folder name from a data repo as it is on disk here (`:` is `_` on Windows).
pub fn on_disk(name: &str) -> String {
    name.replace(':', &SEPARATOR.to_string())
}

/// A layout folder name on disk: `folder("state", "wy")` is `state:wy` (`state_wy` on Windows).
pub fn folder(key: &str, value: &str) -> String {
    format!("{key}{SEPARATOR}{value}")
}

/// The value of a layout folder name with this key: `value("state:wy", "state")` is `wy`.
/// Reads both spellings (`state:wy`, `state_wy`), so a path from a Windows run reads on a
/// Mac and the other way round. `None` for any other folder.
pub fn value<'a>(name: &'a str, key: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(key)?;
    rest.strip_prefix(':').or_else(|| rest.strip_prefix('_'))
}

/// `country:us`, the top folder of every data repo and tags folder.
pub fn country_us() -> String {
    folder("country", "us")
}

/// `country:us/state:<state>`: a state's folder inside a data repo or tags folder.
pub fn state_dir(state: &str) -> PathBuf {
    PathBuf::from(country_us()).join(state_folders(state))
}

/// What sits under `country:us`: `state:<state>`; Chicago's council is a place inside
/// Illinois, `state:il/place:chicago`.
pub fn state_folders(state: &str) -> PathBuf {
    if state == CHICAGO {
        return PathBuf::from(folder("state", "il")).join(folder("place", "chicago"));
    }
    PathBuf::from(folder("state", state))
}

/// govbot's code for the Chicago City Council (the place `chicago` in Illinois).
pub const CHICAGO: &str = "chi";

/// A path inside a data repo as the repo itself names it: `/` between folders and the
/// layout folders as `country:us/state:wy`, whatever this computer's disk uses. For
/// anything that leaves the machine, so a Windows run cites the same paths (and GitHub
/// links) as everyone else. Off Windows the disk already uses those names.
pub fn repo_path(disk_path: &str) -> String {
    if !cfg!(windows) {
        return disk_path.to_string();
    }
    repo_names(disk_path)
}

/// [`repo_path`]'s renaming, on every system (so it is tested everywhere): either separator
/// becomes `/` and each layout folder, `country`, `state` and Chicago's `place`, is
/// spelled with `:`.
fn repo_names(disk_path: &str) -> String {
    let mut in_layout = true;
    disk_path
        .split(['/', '\\'])
        .map(|part| {
            // The layout folders come before `sessions`; below it a name is the data's own
            // (a bill's `state_budget.pdf` stays as it is).
            in_layout &= part != "sessions";
            if in_layout {
                for key in ["country", "state", "place"] {
                    if let Some(v) = value(part, key) {
                        return format!("{key}:{v}");
                    }
                }
            }
            part.to_string()
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Country, state and session named in a path to a file inside the layout, e.g.
/// `.../country:us/state:il/sessions/104th/bills/HB1/logs/x.json` gives `us`, `il`, `104th`.
/// Either separator and either folder spelling. `None` when one is missing, or when the
/// session is not a plain folder name (empty, `.`, `..`, or holding a `:`), since callers
/// build paths from it.
pub fn path_info(path: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let country = parts.iter().find_map(|p| value(p, "country"))?;
    let mut state = parts.iter().find_map(|p| value(p, "state"))?;
    // A place folder under the state is its own jurisdiction.
    if parts.iter().any(|p| value(p, "place") == Some("chicago")) {
        state = CHICAGO;
    }
    let session = parts.iter().position(|p| *p == "sessions").and_then(|i| parts.get(i + 1))?;
    if session.is_empty() || *session == "." || *session == ".." || session.contains(':') {
        return None;
    }
    Some((country.to_string(), state.to_string(), session.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_on_disk() {
        if cfg!(windows) {
            assert_eq!(folder("state", "wy"), "state_wy");
            assert_eq!(on_disk("x-country:us-state:wy.json"), "x-country_us-state_wy.json");
        } else {
            assert_eq!(folder("state", "wy"), "state:wy");
            assert_eq!(on_disk("state:wy"), "state:wy");
        }
        assert_eq!(country_us(), on_disk("country:us"));
        assert_eq!(state_dir("wy"), PathBuf::from(on_disk("country:us")).join(on_disk("state:wy")));
    }

    #[test]
    fn value_reads_both_spellings_and_only_its_own_key() {
        for name in ["state:wy", "state_wy"] {
            assert_eq!(value(name, "state"), Some("wy"));
        }
        assert_eq!(value("country:us", "country"), Some("us"));
        assert_eq!(value("country:us", "state"), None);
        assert_eq!(value("statewide", "state"), None);
        assert_eq!(value("sessions", "state"), None);
    }

    #[test]
    fn repo_paths_use_the_repos_own_names() {
        let disk = PathBuf::from("wy-legislation")
            .join(state_dir("wy"))
            .join("sessions/2025/bills/HB1/action_logs.jsonl");
        assert_eq!(
            repo_path(&disk.to_string_lossy().replace('\\', "/")),
            "wy-legislation/country:us/state:wy/sessions/2025/bills/HB1/action_logs.jsonl"
        );
    }

    #[test]
    fn windows_folder_names_become_the_repos_own_including_chicagos_place() {
        assert_eq!(
            repo_names(r"chi-legislation\country_us\state_il\place_chicago\sessions\2023-2027\bills\O2026-1\metadata.json"),
            "chi-legislation/country:us/state:il/place:chicago/sessions/2023-2027/bills/O2026-1/metadata.json"
        );
        assert_eq!(repo_names("country_us/state_wy/sessions/2025/tags/public budgets.tag.json"), "country:us/state:wy/sessions/2025/tags/public budgets.tag.json");
        // Below `sessions` a name is the data's own, even one that looks like a layout folder.
        assert_eq!(repo_names(r"il-104th\country_us\state_il\sessions\104th\bills\HB1\files\state_budget.pdf"), "il-104th/country:us/state:il/sessions/104th/bills/HB1/files/state_budget.pdf");
        // A name that only begins with a key's letters (no `_` or `:` right after) stays.
        assert_eq!(repo_names("country_us/state_il/sessions/104th/bills/placeholder_1/statement_x.json"), "country:us/state:il/sessions/104th/bills/placeholder_1/statement_x.json");
    }

    #[test]
    fn path_info_finds_country_state_and_session() {
        let il = Some(("us".to_string(), "il".to_string(), "104th".to_string()));
        assert_eq!(path_info("il-legislation/country:us/state:il/sessions/104th/bills/HB1/logs/x.json"), il);
        assert_eq!(path_info("/data/repos/il-104th/country:us/state:il/sessions/104th/bills/HB1"), il);
        assert_eq!(path_info(r"C:\data\il-104th\country_us\state_il\sessions\104th\bills\HB1"), il);
        assert_eq!(path_info("country:us/state:il/bills/HB1"), None, "no session");
        assert_eq!(path_info("country:us/sessions/104th"), None, "no state");
        assert_eq!(path_info("state:il/sessions/104th"), None, "no country");
    }

    #[test]
    fn path_info_refuses_a_session_that_is_not_a_folder_name() {
        for bad in ["..", ".", "", "C:"] {
            let path = format!("x/country:us/state:il/sessions/{bad}/bills");
            assert_eq!(path_info(&path), None, "{path}");
        }
    }
}
