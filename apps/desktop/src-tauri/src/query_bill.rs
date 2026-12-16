//! The Explorer's bill panel: one Tauri command over `govbot query bill`.
//!
//! `query_bill` runs the app's own copy of the CLI with an argument list (never a shell
//! string; values go as `--flag=value` so they can't be read as options) and returns its
//! JSON text, with one field added: `folder`, where the bill's folder is on this computer,
//! for "Show in folder". The folder is null when it can't be placed safely inside the
//! data folder (a data repo is not trusted, so `..` and absolute parts are refused).

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use super::{app_cli, blocking, command, data_dir, valid_code, workspace};

/// A name from a data repo as it is on disk: a `:` is `_` on Windows (see layout.rs in the CLI,
/// whose checkout writes it that way) and stays on Mac and Linux.
fn on_disk(part: &str, windows: bool) -> String {
    if windows { part.replace(':', "_") } else { part.to_string() }
}

/// A bill folder inside `repos_dir`: `<repo>/<path>`. None if a part is empty, `.`/`..`,
/// ends with a dot, or holds a control character or one of `\ * ? " < > |`. A `:` is allowed
/// inside a part (`country:us`), so Windows drive forms are refused separately: a part
/// whose second character is `:` is a drive prefix. On Windows the folder names are the
/// checkout's (`country_us`, not `country:us`), so "Show in folder" finds the real folder.
fn bill_folder_on_disk(repos_dir: &Path, repo: &str, path: &str) -> Option<PathBuf> {
    let mut out = repos_dir.to_path_buf();
    for part in std::iter::once(repo).chain(path.split('/')) {
        let drive = part.chars().nth(1) == Some(':');
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with('.')
            || drive
            || part.contains('/')
            || part.chars().any(|c| c.is_control() || "\\*?\"<>|".contains(c))
        {
            return None;
        }
        out.push(on_disk(part, cfg!(windows)));
    }
    Some(out)
}

/// The CLI's "No bill ..." (which suggests a `govbot clone` command) in the app's words:
/// the bill isn't in the data on this computer. Anything else is passed on.
fn query_problem(state: &str, bill: &str, stderr: &str) -> String {
    if stderr.contains("No bill \"") {
        let st = state.to_uppercase();
        return format!(
            "{bill} isn't in the {st} data on this computer. It may be newer than your download, or {st} may not be downloaded: update or download it on Home, then open the bill again."
        );
    }
    format!("govbot query bill failed: {}", stderr.trim())
}

fn query_bill_inner(state: &str, session: &str, bill: &str) -> Result<String, String> {
    valid_code(state)?;
    let mut c = command(app_cli());
    c.args(["query", "bill"])
        .arg(format!("--jurisdiction={state}"))
        .arg(format!("--identifier={bill}"))
        .arg(format!("--govbot-dir={}", data_dir().display()))
        // Where `govbot summarize` keeps its AI summaries (beside the tag files).
        .arg(format!("--tags-dir={}", workspace().display()));
    if !session.is_empty() {
        c.arg(format!("--session={session}"));
    }
    // stdout is the JSON; stderr can carry warnings (a skipped bad line in a vote log), which
    // must not be parsed with it, so the two are read apart (as `explorer_catalog` does).
    let run = c.output().map_err(|e| format!("govbot query bill: {e}"))?;
    if !run.status.success() {
        return Err(query_problem(state, bill, &String::from_utf8_lossy(&run.stderr)));
    }
    let mut out: Value = serde_json::from_slice(&run.stdout).map_err(|e| format!("reading govbot's answer: {e}"))?;
    let cite = &out["bill"]["citation"];
    let repo = cite["repo"].as_str().unwrap_or_default();
    let path = cite["path"].as_str().unwrap_or_default();
    // The citation names metadata.json; the folder is its parent.
    let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or(path);
    let on_disk = bill_folder_on_disk(&data_dir().join("repos"), repo, dir).filter(|p| p.is_dir());
    // The app's addition: an absolute path (the CLI's `bill.folder` is relative to the repo).
    out["folder_on_disk"] = json!(on_disk.map(|p| p.display().to_string()));
    Ok(out.to_string())
}

/// One bill in full, with its roll calls and where it is on disk. `bill` is the bill's
/// folder name (a catalog row's `bill`); an empty `session` means the only one it is in.
#[tauri::command]
pub async fn query_bill(state: String, session: String, bill: String) -> Result<String, String> {
    blocking(move || {
        crate::catalogs::reads_code(&[crate::catalogs::FOR_YOU, crate::catalogs::EXPLORE], &state)?;
        query_bill_inner(&state, &session, &bill)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bill_folder_stays_inside_the_repos_folder() {
        let base = Path::new("/data/repos");
        let ok = bill_folder_on_disk(base, "wy-legislation", "country:us/state:wy/sessions/2025/bills/HB0001").unwrap();
        assert!(ok.starts_with(base) && ok.ends_with("HB0001"));
        for (repo, path) in [
            ("..", "a/b"),
            ("wy-legislation", "../../etc"),
            ("wy-legislation", "a/../../b"),
            ("wy-legislation", "/etc/passwd"),
            ("/abs", "a"),
            ("wy-legislation", "a\\b"),
            ("wy-legislation", "C:/x"),
            ("wy-legislation", "a/C:x"),
            ("wy-legislation", "bills/HB1."),
            ("", "a"),
        ] {
            assert!(bill_folder_on_disk(base, repo, path).is_none(), "{repo} {path}");
        }
    }

    #[test]
    fn a_colon_is_an_underscore_on_disk_only_on_windows() {
        assert_eq!(on_disk("country:us", true), "country_us");
        assert_eq!(on_disk("country:us", false), "country:us");
        let base = Path::new("repos");
        let bill = bill_folder_on_disk(base, "wy-legislation", "country:us/state:wy/sessions/2025/bills/HB0001").unwrap();
        let tail: Vec<_> = bill.components().skip(2).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let first = if cfg!(windows) { "country_us" } else { "country:us" };
        assert_eq!(tail[0], first);
        // A drive prefix is refused before the mapping could hide it.
        assert!(bill_folder_on_disk(base, "wy-legislation", "C:/x").is_none());
    }

    #[test]
    fn a_bad_jurisdiction_never_reaches_the_cli() {
        for bad in ["", "IL", "il,wy", "../x", "il wy", "--help"] {
            assert!(query_bill_inner(bad, "", "HB1").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_missing_bill_is_said_plainly() {
        let m = query_problem("il", "HB9", "Error: No bill \"HB9\" in il session 104th. Check the identifier, or run `govbot clone il` if it is newer than your copy.");
        assert!(m.starts_with("HB9 isn't in the IL data on this computer."), "{m}");
        assert!(!m.contains("govbot clone"));
        assert_eq!(query_problem("il", "HB9", "boom\n"), "govbot query bill failed: boom");
    }
}
