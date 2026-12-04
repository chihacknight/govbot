//! Folder names in the data layout: `country:us/state:wy/sessions/<session>/bills/<bill>`.
//!
//! Two of those folders are named `key:value`. Everything that builds or reads one goes
//! through here, so the separator lives in one place: Windows can't hold `:` in a file
//! name (#21).

use std::path::PathBuf;

/// What separates a layout folder's key from its value.
pub fn separator() -> char {
    ':'
}

/// A layout folder name: `folder("state", "wy")` is `state:wy`.
pub fn folder(key: &str, value: &str) -> String {
    format!("{key}{}{value}", separator())
}

/// The value of a layout folder name with this key: `value("state:wy", "state")` is `wy`.
/// `None` for any other folder.
pub fn value<'a>(name: &'a str, key: &str) -> Option<&'a str> {
    name.strip_prefix(key)?.strip_prefix(separator())
}

/// `country:us`, the top folder of every data repo and tags folder.
pub fn country_us() -> String {
    folder("country", "us")
}

/// `country:us/state:<state>`: a state's folder inside a data repo or tags folder.
pub fn state_dir(state: &str) -> PathBuf {
    PathBuf::from(country_us()).join(folder("state", state))
}

/// Country, state and session named in a path to a file inside the layout, e.g.
/// `.../country:us/state:il/sessions/104th/bills/HB1/logs/x.json` gives `us`, `il`, `104th`.
/// Either separator, so a Windows path reads too.
pub fn path_info(path: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let country = parts.iter().find_map(|p| value(p, "country"))?;
    let state = parts.iter().find_map(|p| value(p, "state"))?;
    let session = parts.iter().position(|p| *p == "sessions").and_then(|i| parts.get(i + 1))?;
    Some((country.to_string(), state.to_string(), session.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_data_repos_own() {
        assert_eq!(folder("state", "wy"), "state:wy");
        assert_eq!(country_us(), "country:us");
        assert_eq!(state_dir("wy"), PathBuf::from("country:us").join("state:wy"));
        assert_eq!(state_dir("wy").to_string_lossy().replace('\\', "/"), "country:us/state:wy");
    }

    #[test]
    fn value_reads_only_its_own_key() {
        assert_eq!(value("state:wy", "state"), Some("wy"));
        assert_eq!(value("country:us", "country"), Some("us"));
        assert_eq!(value("country:us", "state"), None);
        assert_eq!(value("statewide", "state"), None);
        assert_eq!(value("sessions", "state"), None);
    }

    #[test]
    fn path_info_finds_country_state_and_session() {
        let info = |p: &str| path_info(p);
        let il = Some(("us".to_string(), "il".to_string(), "104th".to_string()));
        assert_eq!(info("il-legislation/country:us/state:il/sessions/104th/bills/HB1/logs/x.json"), il);
        assert_eq!(info("/data/repos/il-104th/country:us/state:il/sessions/104th/bills/HB1"), il);
        assert_eq!(info(r"C:\data\il-104th\country:us\state:il\sessions\104th\bills\HB1"), il);
        assert_eq!(info("country:us/state:il/bills/HB1"), None, "no session");
        assert_eq!(info("country:us/sessions/104th"), None, "no state");
        assert_eq!(info("state:il/sessions/104th"), None, "no country");
    }
}
