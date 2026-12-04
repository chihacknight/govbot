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

/// The govbot that is running, which `govbot update` replaces: wherever it came from
/// (the install script's `%USERPROFILE%\.govbot\bin`, a copy on PATH, a build).
pub fn running_exe() -> std::io::Result<PathBuf> {
    std::env::current_exe()
}

/// Put `new` at `exe`, even while `exe` is running. The new program is staged next to it and
/// must pass `check` (normally `starts`) before anything moves; if it doesn't, it is deleted
/// and `exe` stays. The current file is renamed to `<exe>.<stamp>.old`, since a running one
/// can't be deleted. Old copies that are no longer running are removed on the way.
pub fn replace_exe(exe: &Path, new: &[u8], check: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    if !new.starts_with(b"MZ") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the download is not a Windows program"));
    }
    let dir = exe.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    fs::create_dir_all(dir)?;
    let name = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    remove_old_copies(dir, &name);

    // Windows runs a file as a program only if its name ends in .exe.
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    let staged = dir.join(format!("{stem}.new.exe"));
    fs::write(&staged, new)?;
    if let Err(e) = check(&staged) {
        let _ = fs::remove_file(&staged);
        return Err(e);
    }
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

/// Whether the program at `path` starts: `--version` exits 0 within 30 seconds. A program
/// that can't load (a missing DLL) may show a dialog and wait, so it is stopped after that.
pub fn starts(path: &Path) -> io::Result<()> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "the new govbot didn't start ({status}); kept the current one. If the Microsoft Visual C++ Redistributable (x64) isn't installed, install it from https://aka.ms/vs/17/release/vc_redist.x64.exe"
                )))
            };
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("the new govbot didn't finish starting within 30 seconds; kept the current one"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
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

        replace_exe(&exe, b"MZ first", |_| Ok(())).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"MZ first");

        fs::write(tmp.path().join("bin").join("govbot.exe.1.old"), "stale").unwrap();
        replace_exe(&exe, b"MZ second", |_| Ok(())).unwrap();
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
        let err = replace_exe(&exe, b"<html>Not Found</html>", |_| Ok(())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&exe).unwrap(), b"MZ current");
    }

    #[test]
    fn keeps_the_current_program_when_the_new_one_does_not_start() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("govbot.exe");
        fs::write(&exe, "MZ current").unwrap();
        let mut staged_at = None;
        let err = replace_exe(&exe, b"MZ broken", |p| {
            staged_at = Some(p.to_path_buf());
            assert_eq!(fs::read(p).unwrap(), b"MZ broken");
            Err(io::Error::other("didn't start"))
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "didn't start");
        assert_eq!(fs::read(&exe).unwrap(), b"MZ current");
        assert_eq!(staged_at.unwrap().file_name().unwrap(), "govbot.new.exe");
        let names: Vec<_> = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("govbot.exe")], "the staged copy is gone");
    }

    #[test]
    fn a_program_that_is_not_there_does_not_start() {
        assert!(starts(Path::new("definitely-not-here/govbot.exe")).is_err());
    }
}
