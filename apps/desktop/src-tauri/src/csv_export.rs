//! Writes the Explorer's CSV export. The window picks the file with the save dialog and
//! builds the text; this command only writes it, after checking the path is one a person
//! could have chosen for a CSV: absolute, ending in `.csv`, in a folder that exists, and not
//! inside Govbot's own settings folder.

use std::path::{Path, PathBuf};

use super::{blocking, home};

/// Largest file this will write. IL's 12,800 bills are about 5 MB; this leaves room for
/// every state at once without letting a bug fill a disk.
const MAX_BYTES: usize = 200 * 1024 * 1024;

fn checked(path: &str) -> Result<PathBuf, String> {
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
    let settings = home().join(".govbot");
    let real_parent = p.parent().and_then(|d| d.canonicalize().ok()).unwrap_or_else(|| p.clone());
    if p.starts_with(&settings) || real_parent.starts_with(&settings) {
        return Err("That folder is where Govbot keeps its own settings. Choose another.".into());
    }
    Ok(p)
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    if contents.len() > MAX_BYTES {
        return Err("That export is too large to save.".into());
    }
    std::fs::write(path, contents).map_err(|e| format!("Couldn't save {}: {e}", path.display()))
}

#[tauri::command]
pub async fn write_csv(path: String, contents: String) -> Result<(), String> {
    blocking(move || {
        let p = checked(&path)?;
        write(&p, &contents)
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
    fn the_text_is_written_as_given() {
        let d = scratch("write");
        let p = d.join("a.csv");
        write(&p, "\u{feff}a,b\r\n1,2\r\n").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "\u{feff}a,b\r\n1,2\r\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
