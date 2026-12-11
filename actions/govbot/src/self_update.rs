//! `govbot update` on Windows. Elsewhere it runs `scripts/install-nightly.sh`; Windows has no
//! `sh`, and won't overwrite or delete a running program (or a DLL it has loaded), though it
//! will rename one. So govbot downloads the nightly zip itself (govbot.exe and the Visual C++
//! runtime DLLs it needs, see `scripts/windows-vc-runtime.sh`), unpacks it next to the
//! running program, checks the new govbot starts, and moves each current file aside first.
//! `scripts/install-nightly.ps1` does the same for a first install.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The override CI uses to point the update at a local build (`GOVBOT_NIGHTLY_URL`).
pub fn url_override() -> Option<String> {
    std::env::var("GOVBOT_NIGHTLY_URL").ok().filter(|u| !u.is_empty())
}

/// The Windows zip of a release tag (`nightly`, `v0.2.19`), or the override.
pub fn zip_url(tag: &str) -> String {
    url_override().unwrap_or_else(|| {
        format!("https://github.com/chihacknight/govbot/releases/download/{tag}/govbot-windows-x86_64.zip")
    })
}

/// The govbot that is running, which `govbot update` replaces: wherever it came from
/// (the install script's `%USERPROFILE%\.govbot\bin`, a copy on PATH, a build).
pub fn running_exe() -> std::io::Result<PathBuf> {
    std::env::current_exe()
}

/// Unpack the downloaded zip next to `exe` and put its files in place of the current ones,
/// once the new govbot passes `check` (normally `starts`). The zip's `govbot.exe` takes
/// `exe`'s name; the DLLs keep theirs.
pub fn update_from_zip(exe: &Path, zip: &[u8], check: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    if !zip.starts_with(b"PK") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the download is not a zip file"));
    }
    let dir = exe.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    let staged = dir.join(".govbot-update");
    let _ = fs::remove_dir_all(&staged);
    fs::create_dir_all(&staged)?;
    let result = (|| {
        let file = dir.join(".govbot-update.zip");
        fs::write(&file, zip)?;
        let unpacked = unzip(&file, &staged);
        let _ = fs::remove_file(&file);
        unpacked?;
        let name = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
        install_staged(dir, &staged, &name, check)
    })();
    let _ = fs::remove_dir_all(&staged);
    result
}

/// Unpack a zip with Windows' own tar.exe (Windows 10 1803 and later), so govbot carries no
/// zip library. Git Bash's GNU tar, which may come first on PATH, can't read zips.
fn unzip(zip: &Path, into: &Path) -> io::Result<()> {
    let tar = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("tar.exe"))
        .unwrap_or_else(|| PathBuf::from("tar"));
    let status = std::process::Command::new(tar).arg("-xf").arg(zip).arg("-C").arg(into).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("couldn't unpack the download ({status})")))
    }
}

/// Put every file of `staged` (an unpacked download: `govbot.exe` and its DLLs) into `dir`,
/// `govbot.exe` as `exe_name`. Nothing moves unless the staged govbot passes `check`, run
/// where it is so it loads the staged DLLs. Each current file is renamed to
/// `<name>.<stamp>.old`, since a running program or loaded DLL can't be deleted; if a move
/// fails, everything already moved goes back.
pub fn install_staged(
    dir: &Path,
    staged: &Path,
    exe_name: &str,
    check: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let new_exe = staged.join("govbot.exe");
    if !new_exe.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the download has no govbot.exe"));
    }
    check(&new_exe)?;

    let mut moves = Vec::new();
    for entry in fs::read_dir(staged)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let from = entry.file_name().to_string_lossy().into_owned();
            let to = if from == "govbot.exe" { exe_name.to_string() } else { from.clone() };
            moves.push((from, to));
        }
    }
    for (_, to) in &moves {
        remove_old_copies(dir, to);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();

    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for (from, to) in &moves {
        let dest = dir.join(to);
        let aside = dir.join(format!("{to}.{stamp}.old"));
        let had = dest.exists();
        let moved = (|| {
            if had {
                fs::rename(&dest, &aside)?;
            }
            fs::rename(staged.join(from), &dest)
        })();
        if let Err(e) = moved {
            if had && !dest.exists() {
                let _ = fs::rename(&aside, &dest);
            }
            for (dest, aside) in done.into_iter().rev() {
                let _ = fs::remove_file(&dest);
                if let Some(aside) = aside {
                    let _ = fs::rename(&aside, &dest);
                }
            }
            return Err(e);
        }
        done.push((dest, had.then_some(aside)));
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
                    "the new govbot didn't start ({status}); kept the current one"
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

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    /// A download unpacked into `<tmp>/staged`, and a current install in `<tmp>/bin`.
    fn setup(staged: &[(&str, &str)], current: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let (s, b) = (tmp.path().join("staged"), tmp.path().join("bin"));
        fs::create_dir_all(&s).unwrap();
        fs::create_dir_all(&b).unwrap();
        for (n, c) in staged {
            fs::write(s.join(n), c).unwrap();
        }
        for (n, c) in current {
            fs::write(b.join(n), c).unwrap();
        }
        (tmp, s, b)
    }

    #[test]
    fn puts_the_program_and_its_dlls_in_place() {
        let (_tmp, staged, bin) = setup(
            &[("govbot.exe", "new"), ("vcruntime140.dll", "new dll")],
            &[("govbot.exe", "old"), ("vcruntime140.dll", "old dll"), ("govbot.exe.1.old", "stale")],
        );
        let mut checked = None;
        install_staged(&bin, &staged, "govbot.exe", |p| {
            checked = Some(p.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(checked.unwrap(), staged.join("govbot.exe"), "checked where its DLLs are");
        assert_eq!(fs::read_to_string(bin.join("govbot.exe")).unwrap(), "new");
        assert_eq!(fs::read_to_string(bin.join("vcruntime140.dll")).unwrap(), "new dll");
        let names = names(&bin);
        assert_eq!(names.len(), 4, "the two files, each old one moved aside, no stale copy: {names:?}");
        assert!(names.iter().filter(|n| n.ends_with(".old")).all(|n| !n.contains(".1.old")));
    }

    #[test]
    fn the_program_keeps_the_running_ones_name() {
        let (_tmp, staged, bin) = setup(&[("govbot.exe", "new")], &[("govbot-x86_64-pc-windows-msvc.exe", "old")]);
        install_staged(&bin, &staged, "govbot-x86_64-pc-windows-msvc.exe", |_| Ok(())).unwrap();
        assert_eq!(fs::read_to_string(bin.join("govbot-x86_64-pc-windows-msvc.exe")).unwrap(), "new");
        assert!(!bin.join("govbot.exe").exists());
    }

    #[test]
    fn nothing_moves_when_the_new_program_does_not_start() {
        let current = [("govbot.exe", "old"), ("vcruntime140.dll", "old dll")];
        let (_tmp, staged, bin) = setup(&[("govbot.exe", "broken"), ("vcruntime140.dll", "new dll")], &current);
        let err = install_staged(&bin, &staged, "govbot.exe", |_| Err(io::Error::other("didn't start"))).unwrap_err();
        assert_eq!(err.to_string(), "didn't start");
        assert_eq!(names(&bin), ["govbot.exe", "vcruntime140.dll"]);
        assert_eq!(fs::read_to_string(bin.join("govbot.exe")).unwrap(), "old");
    }

    #[test]
    fn refuses_a_download_without_govbot() {
        let (_tmp, staged, bin) = setup(&[("readme.txt", "hi")], &[("govbot.exe", "old")]);
        let err = install_staged(&bin, &staged, "govbot.exe", |_| Ok(())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(names(&bin), ["govbot.exe"]);
    }

    #[test]
    fn refuses_a_download_that_is_not_a_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("govbot.exe");
        fs::write(&exe, "current").unwrap();
        let err = update_from_zip(&exe, b"<html>Not Found</html>", |_| Ok(())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&exe).unwrap(), "current");
    }

    #[test]
    fn a_program_that_is_not_there_does_not_start() {
        assert!(starts(Path::new("definitely-not-here/govbot.exe")).is_err());
    }
}
