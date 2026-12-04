//! `govbot update` on Windows. Elsewhere it runs `scripts/install-nightly.sh`; Windows has no
//! `sh`, and won't overwrite or delete a running program, though it will rename one. So
//! govbot downloads the nightly `.exe` itself and moves the running one aside first.
//! `scripts/install-nightly.ps1` does the same for a first install.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The nightly Windows build, or `GOVBOT_NIGHTLY_URL` (CI points it at a local build).
pub fn nightly_url() -> String {
    std::env::var("GOVBOT_NIGHTLY_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            "https://github.com/chihacknight/govbot/releases/download/nightly/govbot-windows-x86_64.exe".to_string()
        })
}

/// Where the install script puts govbot on Windows: `%USERPROFILE%\.govbot\bin\govbot.exe`.
pub fn installed_exe() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")?;
    Some(PathBuf::from(home).join(".govbot").join("bin").join("govbot.exe"))
}

/// Put `new` at `exe`, even while `exe` is running. The current file is renamed to
/// `<exe>.<stamp>.old`, since a running one can't be deleted. Old copies that are no longer
/// running are removed on the way.
pub fn replace_exe(exe: &Path, new: &[u8]) -> io::Result<()> {
    if !new.starts_with(b"MZ") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the download is not a Windows program"));
    }
    let dir = exe.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    fs::create_dir_all(dir)?;
    let name = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    remove_old_copies(dir, &name);

    let staged = dir.join(format!("{name}.new"));
    fs::write(&staged, new)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let aside = dir.join(format!("{name}.{stamp}.old"));
    let moved = exe.exists();
    if moved {
        if let Err(e) = fs::rename(exe, &aside) {
            let _ = fs::remove_file(&staged);
            return Err(e);
        }
    }
    if let Err(e) = fs::rename(&staged, exe) {
        if moved {
            let _ = fs::rename(&aside, exe);
        }
        return Err(e);
    }
    Ok(())
}

fn remove_old_copies(dir: &Path, name: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with(&format!("{name}.")) && file.ends_with(".old") {
            // Still running if this fails; a later update gets it.
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_the_file_and_keeps_no_stale_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("bin").join("govbot.exe");

        replace_exe(&exe, b"MZ first").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"MZ first");

        fs::write(tmp.path().join("bin").join("govbot.exe.1.old"), "stale").unwrap();
        replace_exe(&exe, b"MZ second").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"MZ second");

        let mut names: Vec<String> = fs::read_dir(exe.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        // The stale copy is gone; the one just moved aside stays until the next update.
        assert_eq!(names.len(), 2, "{names:?}");
        assert_eq!(names[0], "govbot.exe");
        assert!(names[1].starts_with("govbot.exe.") && names[1].ends_with(".old") && names[1] != "govbot.exe.1.old");
    }

    #[test]
    fn refuses_a_download_that_is_not_a_program() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("govbot.exe");
        fs::write(&exe, "MZ current").unwrap();
        let err = replace_exe(&exe, b"<html>Not Found</html>").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&exe).unwrap(), b"MZ current");
    }
}
