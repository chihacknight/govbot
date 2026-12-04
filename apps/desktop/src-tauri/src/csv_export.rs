//! Writes the Explorer's CSV export. The save dialog is opened here, not in the window, and
//! the file goes only to the path the dialog returns: a script in the window can't choose
//! where a file is written, only offer text for the person to save. The window builds the
//! text. The path is checked once more: absolute, ending in `.csv` (added when the person
//! left it off), in a folder that exists, and not inside Govbot's own settings folder.

use std::path::{Path, PathBuf};

use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use super::{blocking, home};

/// Largest file this will write. IL's 12,800 bills are about 5 MB; this leaves room for
/// every state at once without letting a bug fill a disk.
const MAX_BYTES: usize = 200 * 1024 * 1024;

fn checked(path: &str) -> Result<PathBuf, String> {
    checked_in(path, &home().join(".govbot"))
}

/// `checked`, with the settings folder named (so a test can use a scratch one).
fn checked_in(path: &str, settings: &Path) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    if !p.is_absolute() {
        return Err("Choose a file by its full path.".into());
    }
    let is_csv = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if !is_csv {
        return Err("The file name must end in .csv.".into());
    }
    if p.is_dir() {
        return Err(format!("{} is a folder.", p.display()));
    }
    match p.parent() {
        Some(dir) if dir.is_dir() => {}
        _ => return Err(format!("The folder for {} doesn't exist.", p.display())),
    }
    // Both sides canonical, so a symlinked home (`/home` -> `/var/home`) can't get around it.
    let real_settings = settings.canonicalize().unwrap_or_else(|_| settings.to_path_buf());
    let real_parent = p.parent().and_then(|d| d.canonicalize().ok()).unwrap_or_else(|| p.clone());
    if p.starts_with(settings) || real_parent.starts_with(settings) || real_parent.starts_with(&real_settings) {
        return Err("That folder is where Govbot keeps its own settings. Choose another.".into());
    }
    Ok(p)
}

/// Writes the file. `new_file`: the path is one the dialog did not confirm (we added the
/// `.csv`), so its overwrite prompt never covered it: create it only if nothing is there.
fn write(path: &Path, contents: &str, new_file: bool) -> Result<(), String> {
    if contents.len() > MAX_BYTES {
        return Err("That export is too large to save.".into());
    }
    if !new_file {
        return std::fs::write(path, contents).map_err(|e| format!("Couldn't save {}: {e}", path.display()));
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{name} already exists. Choose another name or type the full name.")
        } else {
            format!("Couldn't save {}: {e}", path.display())
        }
    })?;
    f.write_all(contents.as_bytes()).map_err(|e| format!("Couldn't save {}: {e}", path.display()))
}

/// A name for the dialog and the file: always ends in `.csv` (GTK and portal dialogs don't
/// add the extension from the filter).
fn with_csv_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        path
    } else {
        let mut s = path.into_os_string();
        s.push(".csv");
        PathBuf::from(s)
    }
}

/// Asks where to save, then writes `contents` there. `Ok(None)`: the person cancelled.
#[tauri::command]
pub async fn export_csv(app: AppHandle, name: String, contents: String) -> Result<Option<String>, String> {
    blocking(move || {
        if contents.len() > MAX_BYTES {
            return Err("That export is too large to save.".into());
        }
        let chosen = app
            .dialog()
            .file()
            .set_title("Export bills as CSV")
            .set_file_name(&name)
            .add_filter("CSV", &["csv"])
            .blocking_save_file();
        let Some(chosen) = chosen else { return Ok(None) };
        let path = chosen.into_path().map_err(|e| format!("Couldn't read the chosen file: {e}"))?;
        let named = with_csv_extension(path.clone());
        let p = checked(&named.display().to_string())?;
        write(&p, &contents, named != path)?;
        Ok(Some(p.display().to_string()))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-csv-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_a_full_csv_path_in_a_real_folder_is_accepted() {
        let d = scratch("ok");
        let good = d.join("bills.csv");
        assert_eq!(checked(good.to_str().unwrap()).unwrap(), good);
        assert!(checked(d.join("BILLS.CSV").to_str().unwrap()).is_ok(), "any case");
        for bad in [
            "bills.csv".to_string(),
            d.join("bills.txt").display().to_string(),
            d.join("bills").display().to_string(),
            d.join("nope/bills.csv").display().to_string(),
            d.display().to_string(),
            home().join(".govbot/x.csv").display().to_string(),
            String::new(),
        ] {
            assert!(checked(&bad).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_name_without_the_extension_gets_it() {
        assert_eq!(with_csv_extension(PathBuf::from("/a/bills")), PathBuf::from("/a/bills.csv"));
        assert_eq!(with_csv_extension(PathBuf::from("/a/bills.CSV")), PathBuf::from("/a/bills.CSV"));
        assert_eq!(with_csv_extension(PathBuf::from("/a/b.txt")), PathBuf::from("/a/b.txt.csv"));
    }

    #[cfg(unix)]
    #[test]
    fn the_settings_folder_is_refused_even_through_a_symlink() {
        // `home` is a symlink to the real home, as with /home -> /var/home: the settings
        // folder is named through one path and the chosen file reached through the other.
        let real = scratch("realhome");
        std::fs::create_dir_all(real.join(".govbot")).unwrap();
        let link = std::env::temp_dir().join(format!("govbot-csv-link-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let settings = link.join(".govbot");
        let through_real = real.join(".govbot").join("x.csv").display().to_string();
        let through_link = settings.join("x.csv").display().to_string();
        assert!(checked_in(&through_real, &settings).is_err(), "real path, settings named by the link");
        assert!(checked_in(&through_link, &settings).is_err(), "through the link");
        assert!(checked_in(&real.join("ok.csv").display().to_string(), &settings).is_ok(), "next to it is fine");
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&real);
    }

    #[test]
    fn the_text_is_written_as_given() {
        let d = scratch("write");
        let p = d.join("a.csv");
        write(&p, "\u{feff}a,b\r\n1,2\r\n", false).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "\u{feff}a,b\r\n1,2\r\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_name_we_extended_never_replaces_an_existing_file() {
        let d = scratch("exists");
        let p = d.join("bills.csv");
        std::fs::write(&p, "mine").unwrap();
        // The dialog confirmed "bills", not "bills.csv": the existing file is not ours to replace.
        let err = write(&p, "new", true).unwrap_err();
        assert_eq!(err, "bills.csv already exists. Choose another name or type the full name.");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "mine");
        // A path the dialog confirmed (overwrite prompt answered) is written over.
        write(&p, "new", false).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");
        // And a name that is free is created.
        let fresh = d.join("fresh.csv");
        write(&fresh, "x", true).unwrap();
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "x");
        let _ = std::fs::remove_dir_all(&d);
    }
}
