//! The folder Govbot keeps its data in, and Claude reads from.
//!
//! The whole app is built around one folder (the "workspace"). Downloads go to
//! `<folder>/govbot_data`, and Connect hands the same folder to Claude as
//! `GOVBOT_WORKSPACE`. The person's choice lives in `~/.govbot/desktop-settings.json`
//! (`{ "workspace": "/absolute/path" }`, beside the app's other settings such as
//! `index_paused`); without it the folder is `~/govbot-workspace`,
//! the MCP server's default.
//!
//! A settings file that is missing, unreadable, not JSON or names a folder that can't be
//! used never stops the app: it falls back to the default, and says why in the log (once
//! per reason) and in the window.
//!
//! Choosing a folder only points the app at it. Nothing is moved or copied, and the app
//! writes nowhere but the chosen folder and `~/.govbot`.

use crate::{connect, home};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub fn default_workspace() -> PathBuf {
    home().join("govbot-workspace")
}

fn settings_path() -> PathBuf {
    home().join(".govbot").join("desktop-settings.json")
}

/// Whether a saved folder can still be used: an absolute path that is a folder. `prepare`
/// always makes the folder before saving it, so a missing one was deleted or its drive
/// unplugged: fail, so the app falls back instead of creating `/Volumes/X` again.
fn usable(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("{} isn't a full path", path.display()));
    }
    match path.metadata() {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(format!("{} isn't a folder", path.display())),
        Err(_) => Err(format!("{} isn't there (is its drive connected?)", path.display())),
    }
}

/// The folder saved in a settings file: `Ok(None)` when there's none, `Err(why)` when
/// the file or the folder in it can't be used.
fn saved_in(file: &Path) -> Result<Option<PathBuf>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} couldn't be read: {e}", file.display())),
    };
    let text = crate::without_bom(&text);
    if text.trim().is_empty() {
        return Ok(None);
    }
    let value: Value = serde_json::from_str(text)
        .map_err(|e| format!("{} isn't valid JSON: {e}", file.display()))?;
    let Some(raw) = value.get("workspace") else { return Ok(None) };
    // An older Windows build saved the `\\?\C:\...` form `canonicalize` returns; read it plainly.
    let path = dunce::simplified(Path::new(raw.as_str().ok_or("the saved folder isn't text")?)).to_path_buf();
    usable(&path)?;
    Ok(Some(path))
}

/// The last reason a saved folder was ignored, so a problem is logged once, not on every call.
static IGNORED: Mutex<Option<String>> = Mutex::new(None);

/// A folder fixed for this run: the headless web server's `GOVBOT_WORKSPACE` (web.rs), so a
/// container names its data volume. The desktop window never sets it: there the folder is the
/// person's choice, saved in settings.
static FIXED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn fix_for_this_run(path: PathBuf) {
    let _ = FIXED.set(path);
}

pub fn is_fixed() -> bool {
    FIXED.get().is_some()
}

/// Which folder the app uses right now, and why it isn't the saved one, if it isn't.
pub fn current() -> (PathBuf, Option<String>) {
    if let Some(p) = FIXED.get() {
        return (p.clone(), None);
    }
    match saved_in(&settings_path()) {
        Ok(Some(p)) => (p, None),
        Ok(None) => (default_workspace(), None),
        Err(why) => {
            let mut last = IGNORED.lock().unwrap_or_else(|e| e.into_inner());
            if last.as_deref() != Some(why.as_str()) {
                connect::log("app", "workspace_setting_ignored", json!(why));
                *last = Some(why.clone());
            }
            (default_workspace(), Some(why))
        }
    }
}

pub fn workspace() -> PathBuf {
    current().0
}

/// A path for the window: the home folder shown as `~` on Mac and Linux. Windows shows the
/// full path, since `~` means nothing to most Windows users.
pub fn shown(path: &Path) -> String {
    if cfg!(windows) {
        return path.display().to_string();
    }
    match path.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// A folder's real path, in the plain form (`C:\Users\...`, not Windows' `\\?\C:\Users\...`,
/// which other programs and `cmd` can't use), or the path as given when it doesn't exist.
fn real(p: &Path) -> PathBuf {
    dunce::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Whether two paths name the same folder (a trailing slash, `/tmp` vs `/private/tmp`).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| real(p);
    a == b || norm(a) == norm(b)
}

/// Check a folder the person picked and make it ready: absolute, a folder (made if it
/// doesn't exist), not the drive's root or Govbot's own settings folder, and writable.
/// Returns the folder's real path.
pub fn prepare(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw.trim());
    if raw.trim().is_empty() || !path.is_absolute() {
        return Err("Choose a folder by its full path.".into());
    }
    if path.parent().is_none() {
        return Err("Choose a folder inside the drive, not the drive itself.".into());
    }
    // Both spellings of the settings folder: as written, and its real path (on Windows the
    // real path also fixes the letter case, so `c:\users\jane\.govbot` is caught too).
    let own = home().join(".govbot");
    let own_real = real(&own);
    let inside_settings = |p: &Path| p.starts_with(&own) || p.starts_with(&own_real);
    const OWN: &str = "That folder is where Govbot keeps its own settings. Choose another.";
    if inside_settings(&path) {
        return Err(OWN.into());
    }
    if path.exists() && !path.is_dir() {
        return Err(format!("{} is a file, not a folder.", path.display()));
    }
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("Couldn't use {}: {e}", path.display()))?;
    let probe = path.join(format!(".govbot-write-test-{}", std::process::id()));
    std::fs::write(&probe, "").map_err(|_| format!("Govbot can't write to {}. Choose another folder.", path.display()))?;
    let _ = std::fs::remove_file(&probe);
    let real = dunce::canonicalize(&path).map_err(|e| e.to_string())?;
    if inside_settings(&real) {
        return Err(OWN.into());
    }
    Ok(real)
}

/// Save the choice (`None` goes back to the default) in `file`, keeping any other keys
/// already there.
fn save_in(file: &Path, folder: Option<&Path>) -> Result<(), String> {
    set_in(file, "workspace", folder.map(|p| json!(p)))
}

/// Every setting in `file`; empty when it is missing or not a JSON object.
fn settings_in(file: &Path) -> Map<String, Value> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
        .unwrap_or_default()
}

/// Set one key in `file` (`None` removes it), keeping the others, and write it whole. A
/// settings file that isn't valid JSON is replaced: it only ever holds these few keys.
fn set_in(file: &Path, key: &str, value: Option<Value>) -> Result<(), String> {
    let mut settings = settings_in(file);
    match value {
        Some(v) => {
            settings.insert(key.into(), v);
        }
        None => {
            settings.remove(key);
        }
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("json.govbot-tmp");
    let text = serde_json::to_string_pretty(&Value::Object(settings)).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text + "\n").map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

pub fn save(folder: Option<&Path>) -> Result<(), String> {
    save_in(&settings_path(), folder)
}

/// Another of the app's settings (`index_paused`: see index_job.rs), or `None`.
pub fn setting(key: &str) -> Option<Value> {
    settings_in(&settings_path()).remove(key)
}

/// Save another of the app's settings (`None` removes it), keeping the rest.
pub fn set_setting(key: &str, value: Option<Value>) -> Result<(), String> {
    set_in(&settings_path(), key, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn saved_folder_is_read_and_bad_settings_fall_back() {
        let d = scratch("read");
        let file = d.join("settings.json");
        let chosen = d.join("mine");
        std::fs::create_dir_all(&chosen).unwrap();

        assert_eq!(saved_in(&file), Ok(None), "no file");
        std::fs::write(&file, "").unwrap();
        assert_eq!(saved_in(&file), Ok(None), "empty file");
        std::fs::write(&file, r#"{"other":1}"#).unwrap();
        assert_eq!(saved_in(&file), Ok(None), "no workspace key");
        std::fs::write(&file, json!({ "workspace": chosen }).to_string()).unwrap();
        assert_eq!(saved_in(&file), Ok(Some(chosen.clone())));

        for bad in [
            "{ not json".to_string(),
            r#"{"workspace":42}"#.to_string(),
            r#"{"workspace":"relative/path"}"#.to_string(),
            json!({ "workspace": chosen.join("new") }).to_string(),     // missing, even in a folder that exists: unplugged drive
            json!({ "workspace": d.join("gone/deeper") }).to_string(),
            json!({ "workspace": file }).to_string(),                   // a file, not a folder
        ] {
            std::fs::write(&file, &bad).unwrap();
            assert!(saved_in(&file).is_err(), "should fall back: {bad}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn picking_a_folder_is_validated_and_made_ready() {
        let d = scratch("pick");
        assert!(prepare("").is_err());
        assert!(prepare("relative").is_err());
        assert!(prepare("/").is_err());
        let file = d.join("a-file");
        std::fs::write(&file, "x").unwrap();
        assert!(prepare(&file.display().to_string()).unwrap_err().contains("file"));

        let made = prepare(&d.join("a/b").display().to_string()).unwrap();
        assert!(made.is_dir(), "created");
        assert_eq!(std::fs::read_dir(&made).unwrap().count(), 0, "the write test left nothing behind");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = d.join("readonly");
            std::fs::create_dir_all(&ro).unwrap();
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
            // Running as root ignores the mode, so only check when it really is read-only.
            if std::fs::write(ro.join("probe"), "").is_err() {
                assert!(prepare(&ro.display().to_string()).unwrap_err().contains("can't write"));
            }
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn saving_keeps_other_keys_and_replaces_a_broken_file() {
        let d = scratch("save");
        let file = d.join(".govbot/desktop-settings.json");
        let chosen = d.join("mine");
        save_in(&file, Some(&chosen)).unwrap();
        assert!(saved_in(&file).is_err(), "a saved folder that's gone is not used");
        std::fs::create_dir_all(&chosen).unwrap();
        assert_eq!(saved_in(&file), Ok(Some(chosen.clone())));

        std::fs::write(&file, json!({ "workspace": chosen, "keep": true }).to_string()).unwrap();
        save_in(&file, None).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v.get("workspace").is_none() && v["keep"] == true);

        std::fs::write(&file, "{ not json").unwrap();
        save_in(&file, Some(&chosen)).unwrap();
        assert_eq!(saved_in(&file), Ok(Some(chosen)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn same_folder_ignores_spelling() {
        let d = scratch("same");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        assert!(same_folder(&d, &d.join("")));
        assert!(same_folder(&d, &d.join("sub/..")));
        assert!(!same_folder(&d, &d.join("sub")));
        assert!(!same_folder(&d, &d.join("nope")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
