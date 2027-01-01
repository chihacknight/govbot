//! Chicago's City Council data as one file. The repo publishes `chi-data.zip` nightly (release
//! `chi-data`): the council's bills (`repos/chi-legislation/...`), the ward map
//! (`wards/chicago.geojson`) and the roster (`roster/chi.json`), laid out as the data folder is.
//! `download:chi:current` fetches it, unpacks it next to the data folder, checks that it came out
//! whole and only then swaps it in, so a failed or cancelled download leaves the old copy alone.
//! On Windows `:` in names becomes `_`, as the CLI's `layout.rs` does.

use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::data_dir;
use crate::jobs::{self, Ctx, Spec};
use crate::host::Host;

const URL: &str = "https://github.com/chihacknight/govbot/releases/download/chi-data/chi-data.zip";
/// The sessions folder the zip's bills must sit in, whatever the country/state/place folders are called.
const COUNCIL: &str = "chi-legislation";

/// Where the council's bills live in a data folder (`govbot audit --ward` reads the same folder).
pub fn council_dir(data: &Path) -> PathBuf {
    data.join("repos").join(COUNCIL)
}

fn url() -> String {
    std::env::var("GOVBOT_CHI_DATA_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| URL.to_string())
}

/// A zip path's names on this computer's disk: `:` is not allowed in Windows names.
pub fn disk_name(name: &str, windows: bool) -> String {
    if windows { name.replace(':', "_") } else { name.to_string() }
}

/// How big a Chicago zip may be. The real one is about 110 MB packed, 250 MB and 26,000 files
/// unpacked; these leave ten times that, and stop a swapped release from filling the disk.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub zip_bytes: u64,
    pub bytes: u64,
    pub files: u64,
}

pub const LIMITS: Limits = Limits { zip_bytes: 1 << 30, bytes: 4 << 30, files: 250_000 };
/// The deepest name the zip may hold (the council's go 9 deep) and the longest part of one.
const MAX_DEPTH: usize = 16;
const MAX_PART: usize = 255;

/// What an unpack wrote, to check against what the zip listed.
#[derive(Debug, PartialEq)]
pub struct Unpacked {
    pub files: u64,
    pub bytes: u64,
}

fn mib(n: u64) -> String {
    format!("{:.1} MiB", n as f64 / 1_048_576.0)
}

/// Fetch the zip to `dest`, with progress lines. Fails if fewer bytes arrive than announced, or
/// more than `max`.
async fn fetch(url: &str, dest: &Path, max: u64, ctx: &Ctx) -> Result<(), String> {
    // reqwest is built without a TLS provider of its own; an error just means one is installed.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(60))
        .user_agent(concat!("govbot-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let mut r = client.get(url).send().await.map_err(|e| format!("Couldn't reach the Chicago data: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("The Chicago data answered {} ({url})", r.status()));
    }
    let total = r.content_length();
    let too_big = || format!("The Chicago data is bigger than {}, more than it should ever be. Nothing was saved.", mib(max));
    if total.is_some_and(|t| t > max) {
        return Err(too_big());
    }
    let mut out = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let (mut got, mut shown) = (0u64, std::time::Instant::now());
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("The download stopped: {e}"))? {
        if ctx.cancelled() {
            return Err("Cancelled".into());
        }
        got += chunk.len() as u64;
        if got > max {
            return Err(too_big());
        }
        out.write_all(&chunk).map_err(|e| format!("{}: {e}", dest.display()))?;
        if shown.elapsed().as_millis() >= 300 {
            shown = std::time::Instant::now();
            ctx.line(&match total {
                Some(t) => format!("Downloading {} of {}", mib(got), mib(t)),
                None => format!("Downloading {}", mib(got)),
            });
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    match total {
        Some(t) if t != got => Err(format!("The download came up short: {} of {}. Try again.", mib(got), mib(t))),
        _ => Ok(()),
    }
}

/// Unpack every entry under `dest`. A name that leaves `dest` (`..`, absolute) fails the whole
/// unpack. A zip that lists more files or bytes than `limits` is refused before anything is
/// written, and no file is written past the size the zip lists for it. Each file's size and
/// checksum are checked as it is read.
pub fn unpack(zip_path: &Path, dest: &Path, windows: bool, limits: Limits, mut progress: impl FnMut(u64, u64) -> bool) -> Result<Unpacked, String> {
    use std::io::Read;
    let file = std::fs::File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("This isn't a readable zip file: {e}"))?;
    let listed = zip.len() as u64;
    if listed > limits.files {
        return Err(format!("The zip lists {listed} files, more than the {} it should ever have", limits.files));
    }
    let listed_bytes = zip.decompressed_size().ok_or("The zip doesn't say how big its files are")?;
    if listed_bytes > limits.bytes as u128 {
        return Err(format!("The zip unpacks to {}, more than the {} it should ever be", mib(listed_bytes.min(u64::MAX as u128) as u64), mib(limits.bytes)));
    }
    let (mut files, mut bytes) = (0u64, 0u64);
    // Folders count toward `limits.files` too: names alone could otherwise make a huge tree.
    let mut folders: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("Entry {i}: {e}"))?;
        // Our own check, not `enclosed_name`: on Windows that rejects every name with a ':'
        // (it reads "country:us" as a drive prefix), and the data folders all have one.
        let name = entry.name().map_err(|e| format!("Entry {i}: {e}"))?.to_string();
        let label = name.clone();
        let parts: Vec<&str> = name.trim_end_matches('/').split('/').collect();
        if name.starts_with('/') || name.contains('\\') || name.contains('\0')
            || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..")
        {
            return Err(format!("Unsafe name in the zip: {label}"));
        }
        if parts.len() > MAX_DEPTH || parts.iter().any(|p| p.len() > MAX_PART) {
            return Err(format!("A name in the zip is too deep or too long: {}", label.chars().take(120).collect::<String>()));
        }
        let mut path = dest.to_path_buf();
        for p in &parts {
            let n = disk_name(p, windows);
            // After the swap a part must still be one plain name (no drive, no root).
            let mut cs = Path::new(&n).components();
            match (cs.next(), cs.next()) {
                (Some(Component::Normal(_)), None) => path.push(n),
                _ => return Err(format!("Unsafe name in the zip: {label}")),
            }
        }
        let dir = if entry.is_dir() { Some(path.as_path()) } else { path.parent() };
        for a in dir.into_iter().flat_map(Path::ancestors).take_while(|a| *a != dest) {
            if folders.insert(a.to_path_buf()) && files + folders.len() as u64 > limits.files {
                return Err(format!("The zip makes more than {} files and folders", limits.files));
            }
        }
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            continue;
        }
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        let want = entry.size();
        let mut out = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        // At most one byte past what the zip lists: enough to tell it lied, not to fill the disk.
        // Reading to the end is where the zip reader checks the crc.
        let wrote = std::io::copy(&mut (&mut entry).take(want + 1), &mut out).map_err(|e| format!("{label}: {e}"))?;
        if wrote != want {
            return Err(format!("{label} came out {wrote} bytes, not {want}"));
        }
        files += 1;
        if files + folders.len() as u64 > limits.files {
            return Err(format!("The zip makes more than {} files and folders", limits.files));
        }
        bytes += wrote;
        if bytes > limits.bytes {
            return Err(format!("The zip unpacks to more than {}", mib(limits.bytes)));
        }
        if files % 250 == 0 && !progress(files, listed) {
            return Err("Cancelled".into());
        }
    }
    Ok(Unpacked { files, bytes })
}

fn count(dir: &Path) -> (u64, u64) {
    let (mut files, mut bytes) = (0u64, 0u64);
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                todo.push(e.path());
            } else if m.is_file() {
                files += 1;
                bytes += m.len();
            }
        }
    }
    (files, bytes)
}

fn json_file(path: &Path) -> Result<Value, String> {
    let t = std::fs::read_to_string(path).map_err(|_| format!("The zip has no {}", path.file_name().unwrap_or_default().to_string_lossy()))?;
    serde_json::from_str(&t).map_err(|e| format!("{} isn't valid: {e}", path.file_name().unwrap_or_default().to_string_lossy()))
}

/// Is what was unpacked the whole thing? Every file the unpack wrote is on disk with the bytes
/// written, the council's bills, the ward map and the roster are there and read.
pub fn check(dir: &Path, u: &Unpacked) -> Result<(), String> {
    let (files, bytes) = count(dir);
    if (files, bytes) != (u.files, u.bytes) {
        return Err(format!("Unpacked {files} files ({bytes} bytes), expected {} ({} bytes)", u.files, u.bytes));
    }
    let council = dir.join("repos").join(COUNCIL);
    if count(&council).0 == 0 {
        return Err("The zip has no council bills".into());
    }
    let wards = json_file(&dir.join("wards").join("chicago.geojson"))?;
    if wards["features"].as_array().is_none_or(|f| f.is_empty()) {
        return Err("The ward map has no wards".into());
    }
    let roster = json_file(&dir.join("roster").join("chi.json"))?;
    if !roster.is_object() {
        return Err("The roster isn't readable".into());
    }
    Ok(())
}

/// Swap the unpacked copy into `data`: the council folder as a whole (the old one is put back if
/// the swap fails), the two files over their old ones.
pub fn install(staging: &Path, data: &Path) -> Result<(), String> {
    let new = staging.join("repos").join(COUNCIL);
    let live = data.join("repos").join(COUNCIL);
    let old = data.join("repos").join(format!(".{COUNCIL}-old"));
    std::fs::create_dir_all(live.parent().unwrap()).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&old);
    let had = std::fs::symlink_metadata(&live).is_ok();
    if had {
        std::fs::rename(&live, &old).map_err(|e| format!("{}: {e}", live.display()))?;
    }
    if let Err(e) = std::fs::rename(&new, &live) {
        if had {
            let _ = std::fs::rename(&old, &live);
        }
        return Err(format!("{}: {e}", live.display()));
    }
    let _ = std::fs::remove_dir_all(&old);
    for rel in [Path::new("wards").join("chicago.geojson"), Path::new("roster").join("chi.json")] {
        let to = data.join(&rel);
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::rename(staging.join(&rel), &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

fn work(ctx: &Arc<Ctx>) -> Result<String, String> {
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    let zip: PathBuf = data.join(".chi-data.zip.part");
    let staging = data.join(".chi-data-new");
    let _ = std::fs::remove_dir_all(&staging);
    let clean = || {
        let _ = std::fs::remove_file(&zip);
        let _ = std::fs::remove_dir_all(&staging);
    };
    let result = (|| {
        ctx.step(0);
        ctx.line("Downloading the Chicago City Council data");
        tauri::async_runtime::block_on(fetch(&url(), &zip, LIMITS.zip_bytes, ctx))?;
        ctx.step(1);
        ctx.line("Unpacking");
        let u = unpack(&zip, &staging, cfg!(windows), LIMITS, |done, total| {
            ctx.line(&format!("Unpacking {done}/{total} files"));
            !ctx.cancelled()
        })?;
        ctx.step(2);
        ctx.line("Checking the files");
        check(&staging, &u)?;
        install(&staging, &data)?;
        super::forget_all();
        Ok(format!("Chicago City Council data: {} files, {}", u.files, mib(u.bytes)))
    })();
    clean();
    result
}

pub(crate) fn download_job(app: &Host, journey: Option<String>) -> Result<String, String> {
    let spec = Spec {
        kind: "download",
        key: "download:chi:current".into(),
        title: "Downloading Chicago City Council".into(),
        tab: "settings",
        journey_id: journey,
        steps: vec!["Downloading", "Unpacking", "Checking"],
        retry: Some(jobs::Retry::Download { code: "chi".into(), part: "current".into() }),
    };
    jobs::run(app, spec, work)
}

/// Delete the council copy, as a job (it can't be cancelled half way): only that one folder. A
/// link there is only unlinked: what it points to is not ours to delete.
pub(crate) fn remove_job(app: &crate::host::Host) -> Result<String, String> {
    let spec = Spec {
        kind: "remove",
        key: "remove:chi:current".into(),
        title: "Removing Chicago City Council data".into(),
        tab: "settings",
        journey_id: None,
        steps: vec!["Deleting"],
        retry: None,
    };
    jobs::run(app, spec, |_| {
        let dir = council_dir(&data_dir());
        match std::fs::symlink_metadata(&dir) {
            Err(_) => Ok("Nothing to remove".into()),
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&dir).map(|_| "Removed".into()).map_err(|e| format!("{}: {e}", dir.display())),
            Ok(_) => std::fs::remove_file(&dir).map(|_| "Removed".into()).map_err(|e| format!("{}: {e}", dir.display())),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-chi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make(path: &Path, entries: &[(&str, &str)]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, body) in entries {
            z.start_file(*n, SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    const BILL: &str = "repos/chi-legislation/country:us/state:il/place:chicago/sessions/2023-2027/bills/O2024-1/metadata.json";
    /// BILL as this OS stores it (':' becomes '_' on Windows).
    fn bill_on_disk() -> String {
        BILL.split('/').map(|p| disk_name(p, cfg!(windows))).collect::<Vec<_>>().join("/")
    }
    const WARDS: &str = r#"{"features":[{"properties":{"ward":1}}]}"#;

    fn whole(path: &Path) {
        make(path, &[(BILL, "{}"), ("wards/chicago.geojson", WARDS), ("roster/chi.json", r#"{"schema":1}"#), ("README.md", "x")]);
    }

    #[test]
    fn a_whole_zip_unpacks_checks_and_installs() {
        let d = tmp("whole");
        whole(&d.join("a.zip"));
        let u = unpack(&d.join("a.zip"), &d.join("new"), cfg!(windows), LIMITS, |_, _| true).unwrap();
        assert_eq!(u.files, 4);
        check(&d.join("new"), &u).unwrap();
        let data = d.join("data");
        std::fs::create_dir_all(data.join("repos/chi-legislation")).unwrap();
        std::fs::write(data.join("repos/chi-legislation/stale"), "old").unwrap();
        install(&d.join("new"), &data).unwrap();
        assert!(data.join(bill_on_disk()).is_file());
        assert!(!data.join("repos/chi-legislation/stale").exists(), "the old copy is replaced, not merged");
        assert!(data.join("wards/chicago.geojson").is_file() && data.join("roster/chi.json").is_file());
        assert!(!data.join("repos/.chi-legislation-old").exists());
    }

    #[test]
    fn windows_names_swap_the_colon() {
        let d = tmp("win");
        whole(&d.join("a.zip"));
        unpack(&d.join("a.zip"), &d.join("new"), true, LIMITS, |_, _| true).unwrap();
        assert!(d.join("new/repos/chi-legislation/country_us/state_il/place_chicago/sessions/2023-2027/bills/O2024-1/metadata.json").is_file());
        assert_eq!(disk_name("country:us", false), "country:us");
    }

    #[test]
    fn a_zip_missing_a_part_fails_the_check() {
        let d = tmp("missing");
        make(&d.join("a.zip"), &[(BILL, "{}"), ("roster/chi.json", "{}")]);
        let u = unpack(&d.join("a.zip"), &d.join("new"), cfg!(windows), LIMITS, |_, _| true).unwrap();
        assert!(check(&d.join("new"), &u).unwrap_err().contains("chicago.geojson"));
        make(&d.join("b.zip"), &[("wards/chicago.geojson", WARDS), ("roster/chi.json", "{}")]);
        let u = unpack(&d.join("b.zip"), &d.join("new2"), cfg!(windows), LIMITS, |_, _| true).unwrap();
        assert!(check(&d.join("new2"), &u).unwrap_err().contains("bills"));
    }

    #[test]
    fn a_file_gone_after_unpacking_fails_the_check() {
        let d = tmp("gone");
        whole(&d.join("a.zip"));
        let u = unpack(&d.join("a.zip"), &d.join("new"), cfg!(windows), LIMITS, |_, _| true).unwrap();
        std::fs::remove_file(d.join("new").join(bill_on_disk())).unwrap();
        assert!(check(&d.join("new"), &u).unwrap_err().contains("expected"));
    }

    #[test]
    fn a_name_that_leaves_the_folder_is_refused_and_a_cut_zip_fails() {
        let d = tmp("bad");
        make(&d.join("a.zip"), &[("../evil", "x")]);
        assert!(unpack(&d.join("a.zip"), &d.join("new"), cfg!(windows), LIMITS, |_, _| true).is_err());
        assert!(!d.join("evil").exists());
        whole(&d.join("b.zip"));
        let bytes = std::fs::read(d.join("b.zip")).unwrap();
        std::fs::write(d.join("cut.zip"), &bytes[..bytes.len() / 2]).unwrap();
        assert!(unpack(&d.join("cut.zip"), &d.join("new2"), cfg!(windows), LIMITS, |_, _| true).is_err());
    }

    #[test]
    fn a_zip_bigger_than_the_limits_is_refused_before_anything_is_written() {
        let d = tmp("big");
        whole(&d.join("a.zip"));
        let few = Limits { files: 3, ..LIMITS };
        assert!(unpack(&d.join("a.zip"), &d.join("new"), cfg!(windows), few, |_, _| true).unwrap_err().contains("4 files"));
        assert!(!d.join("new").exists(), "nothing written");
        let small = Limits { bytes: 10, ..LIMITS };
        assert!(unpack(&d.join("a.zip"), &d.join("new"), cfg!(windows), small, |_, _| true).unwrap_err().contains("unpacks to"));
        assert!(!d.join("new").exists(), "nothing written");
    }

    #[test]
    fn names_can_not_make_a_deep_or_huge_tree() {
        let d = tmp("deep");
        let deep = format!("{}f.json", "a/".repeat(MAX_DEPTH));
        make(&d.join("deep.zip"), &[(deep.as_str(), "{}")]);
        assert!(unpack(&d.join("deep.zip"), &d.join("new"), cfg!(windows), LIMITS, |_, _| true).unwrap_err().contains("too deep or too long"));
        let long = format!("{}/f.json", "x".repeat(MAX_PART + 1));
        make(&d.join("long.zip"), &[(long.as_str(), "{}")]);
        assert!(unpack(&d.join("long.zip"), &d.join("new2"), cfg!(windows), LIMITS, |_, _| true).unwrap_err().contains("too deep or too long"));
        // Three small files, but seven folders: the folders count too.
        make(&d.join("tree.zip"), &[("a/b/c/1", "x"), ("d/e/f/2", "x"), ("g/3", "x")]);
        let few = Limits { files: 8, ..LIMITS };
        assert!(unpack(&d.join("tree.zip"), &d.join("new3"), cfg!(windows), few, |_, _| true).unwrap_err().contains("files and folders"));
        assert!(unpack(&d.join("tree.zip"), &d.join("new4"), cfg!(windows), Limits { files: 10, ..LIMITS }, |_, _| true).is_ok());
    }

    /// Hand check on a real zip: `GOVBOT_E2E_ZIP=chi-data.zip GOVBOT_E2E_DIR=/some/data cargo test -- --ignored real_zip`.
    #[test]
    #[ignore]
    fn real_zip_unpacks_checks_and_installs() {
        let (zip, data) = (std::env::var("GOVBOT_E2E_ZIP").unwrap(), PathBuf::from(std::env::var("GOVBOT_E2E_DIR").unwrap()));
        let staging = data.join(".chi-data-new");
        let _ = std::fs::remove_dir_all(&staging);
        let u = unpack(Path::new(&zip), &staging, false, LIMITS, |_, _| true).unwrap();
        check(&staging, &u).unwrap();
        install(&staging, &data).unwrap();
        println!("installed {} files, {} bytes into {}", u.files, u.bytes, data.display());
    }
}
