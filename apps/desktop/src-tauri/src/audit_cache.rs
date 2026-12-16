//! What `govbot audit` (the person's look, each chamber's ranking) and `govbot tag` (finding a
//! place's bills on the issues) last answered, kept on disk with a stamp of everything the answer
//! was read from. A page load or refresh with nothing changed gets the kept answer at once and no
//! job runs; anything that changed (a `git pull` of new data, an issue edited or tuned by
//! Improve, another setup, a new govbot) gives another stamp, and only the work that reads it is
//! done again. Kept in `~/.govbot/cache/audit/`, so the desktop window and the web view share it.
//!
//! The stamp is a SHA-256 of:
//! - what was asked (the CLI arguments; for tagging, the person's own words too);
//! - this app's version and the govbot CLI it runs (its size and modified time);
//! - each asked issue's definition as govbot.yml has it now (its block of the file, so a tuned or
//!   newly applied definition counts, and editing another issue doesn't);
//! - each downloaded repo of the places read: its checked-out commit and, where govbot writes one
//!   (Windows), the `.git/govbot-written` marker naming the commit whose files are all on disk, so
//!   an update stopped halfway isn't taken for the finished one (a Chicago download, which is not a
//!   git repo, by its folder, swapped whole on every download);
//! - the rosters, the matching model, and the tag files of the asked issues (size, modified time):
//!   what `govbot tag` writes, so an audit is counted again after a re-scoring;
//! - for the person's own audit, which executive terms have started and which have ended today
//!   (`govbot audit` shows the officials in office by today's date, and the rosters carry the
//!   incoming terms): it changes only on a handover day, so that day counts once more.
//!
//! Only the run that read the inputs keeps its answer, from inside its job: stamp, count, stamp
//! again, keep if the two agree. A caller that joined a run started before a change (the same ask
//! is one job) finds no answer kept for its stamp and counts once more itself.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// Bumped when what is kept, or how it is stamped, changes: older files then never match.
const FORMAT: &str = "1";
/// Kept answers nobody asked for in this long are removed when another is kept.
const KEEP_DAYS: u64 = 60;

/// The folders an answer is read from.
pub(crate) struct Paths {
    pub workspace: PathBuf,
    /// `<workspace>/govbot_data`: `repos/`, `roster/`, the model.
    pub data: PathBuf,
    pub cli: PathBuf,
    /// Where the answers are kept.
    pub cache: PathBuf,
    /// Today (UTC, as `govbot audit` reads it), `YYYY-MM-DD`.
    pub today: String,
}

impl Paths {
    /// The app's own: the folder it is pointed at now, its CLI, `~/.govbot/cache/audit`.
    pub(crate) fn app() -> Paths {
        Paths { workspace: crate::workspace(), data: crate::data_dir(), cli: crate::app_cli(), cache: cache_dir(), today: chrono::Utc::now().date_naive().format("%Y-%m-%d").to_string() }
    }
}

pub(crate) fn cache_dir() -> PathBuf {
    crate::home().join(".govbot").join("cache").join("audit")
}

/// What one answer is for and what it reads.
pub(crate) struct Inputs<'a> {
    /// What was asked, in full: two different asks never share a kept answer.
    pub ask: Vec<String>,
    /// The places whose downloaded repos it reads (`il`, `usa`, `chi`).
    pub codes: &'a [&'a str],
    pub tags: &'a [String],
    /// Only the tag files of these places (`govbot tag` for one place); None: every place's.
    pub tag_places: Option<&'a [&'a str]>,
    /// It shows the executives in office today (the person's own audit, not a chamber's).
    pub executives: bool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Size and modified time (ns), or "-" for a file that isn't there.
fn file_stamp(p: &Path) -> String {
    match std::fs::metadata(p) {
        Ok(m) => {
            let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            format!("{}:{t}", m.len())
        }
        Err(_) => "-".into(),
    }
}

/// A downloaded repo's state: the commit checked out (from `.git` itself, no `git` run), else
/// the folder (Chicago's data is unpacked and swapped in whole, so its folder is new each time).
fn repo_stamp(repo: &Path) -> String {
    let git = repo.join(".git");
    if git.is_dir() {
        // Windows: a pull moves HEAD first and writes this marker last (checkout.rs).
        let written = std::fs::read_to_string(git.join("govbot-written")).map(|t| t.trim().to_string()).unwrap_or_else(|_| "-".into());
        if let Some(sha) = head_commit(&git) {
            return format!("git:{sha}:written={written}");
        }
        return format!("gitfiles:{}:{}", file_stamp(&git.join("HEAD")), file_stamp(&git.join("index")));
    }
    let m = std::fs::metadata(repo);
    #[cfg(unix)]
    let ino = m.as_ref().map(std::os::unix::fs::MetadataExt::ino).unwrap_or(0);
    #[cfg(not(unix))]
    let ino = 0u64;
    let created = m.as_ref().ok().and_then(|m| m.created().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    format!("dir:{}:{ino}:{created}", file_stamp(repo))
}

/// The commit `HEAD` names: directly, through its branch's ref file, or through packed-refs.
fn head_commit(git: &Path) -> Option<String> {
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    let Some(name) = head.strip_prefix("ref: ") else { return Some(head.to_string()) };
    if let Ok(sha) = std::fs::read_to_string(git.join(name)) {
        return Some(sha.trim().to_string());
    }
    let packed = std::fs::read_to_string(git.join("packed-refs")).ok()?;
    packed.lines().find_map(|l| l.strip_suffix(name).and_then(|s| s.strip_suffix(' ')).map(str::to_string))
}

/// Each asked issue's block of govbot.yml, as written (its key line and everything indented under
/// it), or "absent". Read line by line, as govbot writes the file (`tags:` at the top level, one
/// key per topic under it); a file it can't read that way counts whole, which can only mean
/// counting again when it needn't.
fn definitions(yml: &str, tags: &[String]) -> String {
    // Comment lines say nothing about a definition (and one at column 0 must not end the block).
    let lines: Vec<&str> = yml.lines().filter(|l| !l.trim_start().starts_with('#')).collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    // The top-level `tags:` only (at column 0; a nested `tags:` is indented).
    let Some(start) = lines.iter().position(|l| l.trim_end() == "tags:" || l.starts_with("tags: #")) else { return format!("whole:{}", hex(&Sha256::digest(yml))) };
    let body: Vec<&str> = lines[start + 1..].iter().copied().take_while(|l| l.trim().is_empty() || indent(l) > 0).collect();
    let Some(key_indent) = body.iter().find(|l| !l.trim().is_empty()).map(|l| indent(l)) else { return String::new() };
    let key_of = |l: &str| -> Option<String> {
        if indent(l) != key_indent {
            return None;
        }
        let k = l.trim().strip_suffix(':').or_else(|| l.trim().split_once(": ").map(|(k, _)| k))?;
        Some(k.trim_matches(|c| c == '\'' || c == '"').to_string())
    };
    let mut out = String::new();
    for t in tags {
        let block = body.iter().position(|l| key_of(l).as_deref() == Some(t.as_str())).map(|i| {
            let end = body[i + 1..].iter().position(|l| !l.trim().is_empty() && indent(l) <= key_indent).map_or(body.len(), |n| i + 1 + n);
            body[i..end].join("\n")
        });
        out.push_str(&format!("{t}={}\n", block.map_or("absent".into(), |b| hex(&Sha256::digest(b.trim_end())))));
    }
    out
}

/// A folder name as on this computer's disk: Windows writes `state:il` as `state_il`.
fn same_name(disk: &str, name: &str) -> bool {
    disk == name || disk == name.replace(':', "_")
}

/// The folder a place's sessions sit in, in the workspace's tag tree (and the data's).
fn place_folder(code: &str) -> String {
    if code == "chi" { "place:chicago".into() } else { format!("state:{code}") }
}

/// The tag files of the asked issues under the workspace (`country:us/state:il/sessions/<s>/tags/<t>.tag.json`),
/// of the given places only when `places` is set: their paths, sizes and modified times, sorted.
fn tag_files(workspace: &Path, tags: &[String], places: Option<&[&str]>) -> Vec<String> {
    let names: Vec<String> = tags.iter().map(|t| format!("{t}.tag.json")).collect();
    let mut out = Vec::new();
    let Ok(top) = std::fs::read_dir(workspace) else { return out };
    for e in top.flatten() {
        if e.file_name().to_string_lossy().starts_with("country") {
            walk_tags(&e.path(), workspace, &names, places, 0, &mut out);
        }
    }
    out.sort();
    out
}

fn walk_tags(dir: &Path, root: &Path, names: &[String], places: Option<&[&str]>, depth: usize, out: &mut Vec<String>) {
    // country/state/place/sessions/<session>/tags is six folders deep.
    if depth > 7 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            walk_tags(&path, root, names, places, depth + 1, out);
        } else if names.contains(&name) {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            // The place is the folder just above `sessions`.
            let place = parts.iter().position(|p| p == "sessions").and_then(|i| i.checked_sub(1)).map(|i| parts[i].as_str());
            if let Some(ps) = places
                && !place.is_some_and(|p| ps.iter().any(|c| same_name(p, &place_folder(c))))
            {
                continue;
            }
            out.push(format!("{}={}", parts.join("/"), file_stamp(&path)));
        }
    }
}

/// Every file under a folder (two levels: the rosters and the executive rosters), with its size
/// and modified time, sorted.
fn tree(dir: &Path, depth: usize, out: &mut Vec<String>, root: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            if depth < 2 {
                tree(&path, depth + 1, out, root);
            }
        } else {
            out.push(format!("{}={}", path.strip_prefix(root).unwrap_or(&path).display(), file_stamp(&path)));
        }
    }
}

/// Which executive terms in the rosters have started and which have ended by `today`: one flag
/// per `start` and `end` date, in file order. Changes only on a handover day.
fn executive_terms(data: &Path, today: &str) -> String {
    fn walk(v: &serde_json::Value, today: &str, out: &mut String) {
        match v {
            serde_json::Value::Object(o) => {
                for (k, x) in o {
                    match (k.as_str(), x.as_str()) {
                        ("start", Some(d)) if d.len() >= 10 => out.push(if &d[..10] <= today { 'S' } else { 's' }),
                        ("end", Some(d)) if d.len() >= 10 => out.push(if &d[..10] < today { 'E' } else { 'e' }),
                        _ => walk(x, today, out),
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, today, out)),
            _ => {}
        }
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(data.join("roster").join("executive")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    let mut out = String::new();
    for f in files {
        out.push_str(&format!("{}=", f.file_name().unwrap_or_default().to_string_lossy()));
        if let Ok(v) = std::fs::read_to_string(&f).map_err(|_| ()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|_| ())) {
            walk(&v, today, &mut out);
        }
        out.push(';');
    }
    out
}

/// The stamp of everything an answer reads (see the module notes).
pub(crate) fn stamp(i: &Inputs, p: &Paths) -> String {
    stamp_of(i, p, true)
}

/// The stamp of what a run reads, without what it writes (the tag files): for `govbot tag`.
pub(crate) fn input_stamp(i: &Inputs, p: &Paths) -> String {
    stamp_of(i, p, false)
}

fn stamp_of(i: &Inputs, p: &Paths, with_tag_files: bool) -> String {
    let mut parts: Vec<String> = vec![format!("format={FORMAT}"), format!("app={}", env!("CARGO_PKG_VERSION"))];
    parts.push(format!("ask={}", i.ask.join("\u{1f}")));
    parts.push(format!("cli={}", file_stamp(&p.cli)));
    let yml = std::fs::read_to_string(p.workspace.join("govbot.yml")).unwrap_or_default();
    parts.push(format!("definitions={}", definitions(&yml, i.tags)));
    let mut repos: Vec<String> = std::fs::read_dir(p.data.join("repos"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // Every repo of a place is named `<code>-...` (`il-104th`, `il-legislation`, `chi-legislation`).
            i.codes.iter().any(|c| name.starts_with(&format!("{c}-"))).then(|| format!("{name}={}", repo_stamp(&e.path())))
        })
        .collect();
    repos.sort();
    parts.push(format!("repos={}", repos.join(",")));
    let mut rosters = Vec::new();
    let roster = p.data.join("roster");
    tree(&roster, 0, &mut rosters, &roster);
    rosters.sort();
    parts.push(format!("rosters={}", rosters.join(",")));
    parts.push(format!("model={}", file_stamp(&p.data.join("model.onnx"))));
    if i.executives {
        parts.push(format!("executives={}", executive_terms(&p.data, &p.today)));
    }
    if with_tag_files {
        parts.push(format!("tags={}", tag_files(&p.workspace, i.tags, i.tag_places).join(",")));
    }
    hex(&Sha256::digest(parts.join("\n")))
}

/// The file an ask's answer is kept in: one per ask, replaced when its inputs change.
fn slot(i: &Inputs, p: &Paths) -> PathBuf {
    p.cache.join(format!("{}.txt", &hex(&Sha256::digest(i.ask.join("\u{1f}")))[..32]))
}

/// The kept answer for this ask, if it was read from inputs with this stamp.
fn kept(file: &Path, stamp: &str) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let (head, answer) = text.split_once('\n')?;
    (head == stamp).then(|| answer.to_string())
}

/// Keeps an answer (written whole, then moved into place), and drops answers nobody asked for in
/// KEEP_DAYS. Best effort: an answer that can't be kept is only counted again next time.
fn keep(file: &Path, stamp: &str, answer: &str) {
    let Some(dir) = file.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    // Unique per save: two saves in one app (the window and the web view) never share a file.
    static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = file.with_extension(format!("tmp{}-{}", std::process::id(), SAVES.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    if std::fs::write(&tmp, format!("{stamp}\n{answer}")).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    let old = SystemTime::now() - std::time::Duration::from_secs(KEEP_DAYS * 86_400);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < old) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Marks a kept answer as asked for now (its modified time), so it isn't dropped as unused.
fn touch(file: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(file) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// The kept answer when nothing it reads has changed; else `run`'s answer. `run` starts the job (or
/// joins the same ask's running one), whose work goes through `count`, which keeps the answer. A
/// joined run may have read older inputs (it started before a change), and the inputs may change
/// while a run reads them: then no answer is kept for the stamp there is now, and this counts once
/// more. `kept_only`: never run, answer "" when nothing current is kept.
pub(crate) fn through(i: &Inputs, p: &Paths, kept_only: bool, run: impl Fn() -> Result<String, String>) -> Result<String, String> {
    let file = slot(i, p);
    if let Some(answer) = kept(&file, &stamp(i, p)) {
        touch(&file);
        return Ok(answer);
    }
    if kept_only {
        return Ok(String::new());
    }
    let mut answer = run()?;
    for again in [true, false] {
        if let Some(current) = kept(&file, &stamp(i, p)) {
            return Ok(current);
        }
        if again {
            answer = run()?;
        }
    }
    // The inputs moved under this count too: answer it, keep nothing (the next visit counts).
    Ok(answer)
}

/// The work of a job that `through` started: stamp, `work`, stamp again, and keep the answer when
/// the two agree, so only a run that read these very inputs keeps anything.
pub(crate) fn count(i: &Inputs, p: &Paths, work: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
    let before = stamp(i, p);
    let answer = work()?;
    if stamp(i, p) == before {
        keep(&slot(i, p), &before, &answer);
    }
    Ok(answer)
}

/// Whether the work for these inputs was done and nothing it reads changed since (`mark_current`).
/// For work whose result is on disk already (the tag files `govbot tag` writes): only the stamp is kept.
pub(crate) fn is_current(i: &Inputs, p: &Paths) -> bool {
    let file = slot(i, p);
    let current = kept(&file, &stamp(i, p)).is_some();
    if current {
        touch(&file);
    }
    current
}

/// The work for these inputs is done, as things are now (after it wrote its files), if what it
/// read is what was there when it began (`before`: `input_stamp` then). A repo pulled or a
/// definition changed meanwhile isn't marked, so the next ask scores it.
pub(crate) fn mark_current(i: &Inputs, p: &Paths, before: &str) {
    if input_stamp(i, p) == before {
        keep(&slot(i, p), &stamp(i, p), "");
    }
}

/// Forget me: every kept answer goes (they hold the person's districts and issues).
pub(crate) fn clear(p: &Paths) {
    let _ = std::fs::remove_dir_all(&p.cache);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A folder name as the app writes it on this OS (Windows can't have `:` in names).
    fn d(path: &str) -> String {
        if cfg!(windows) { path.replace(':', "_") } else { path.to_string() }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-audit-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const YML: &str = "repos: [il]\ntags:\n  housing:\n    description: Rent\n    include_keywords:\n    - rent\n  transit:\n    description: Buses\n'other': x\n";

    /// A workspace with Illinois and Congress downloaded (git repos), Chicago unpacked, rosters,
    /// and housing scored in Illinois.
    fn setup(name: &str) -> (Paths, Vec<String>) {
        let w = tmp(name);
        let data = w.join("govbot_data");
        for (repo, sha) in [("il-104th", "aaa"), ("usa-119", "bbb"), ("wy-2026", "ccc")] {
            let git = data.join("repos").join(repo).join(".git");
            std::fs::create_dir_all(git.join("refs/heads")).unwrap();
            std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
            std::fs::write(git.join("refs/heads/main"), format!("{sha}\n")).unwrap();
        }
        std::fs::create_dir_all(data.join(d("repos/chi-legislation/country:us"))).unwrap();
        std::fs::create_dir_all(data.join("roster/executive")).unwrap();
        std::fs::write(data.join("roster/il.json"), "{}").unwrap();
        std::fs::write(data.join("roster/executive/il.json"), "{}").unwrap();
        for place in ["state:il", "state:usa", "state:il/place:chicago"] {
            let tags = w.join(d("country:us")).join(d(place)).join("sessions/s1/tags");
            std::fs::create_dir_all(&tags).unwrap();
            std::fs::write(tags.join("housing.tag.json"), "{}").unwrap();
            std::fs::write(tags.join("schools.tag.json"), "{}").unwrap();
        }
        std::fs::write(w.join("govbot.yml"), YML).unwrap();
        std::fs::write(w.join("govbot"), "cli v1").unwrap();
        let p = Paths { workspace: w.clone(), data, cli: w.join("govbot"), cache: w.join("cache"), today: "2026-12-16".into() };
        (p, vec!["housing".to_string()])
    }

    fn audit<'a>(tags: &'a [String]) -> Inputs<'a> {
        Inputs { ask: vec!["audit".into(), "--state=il".into(), "--lower=11".into()], codes: &["il", "usa", "chi"], tags, tag_places: None, executives: true }
    }

    /// Writes a file again with other contents (another size, so the stamp can't miss it on a
    /// file system with coarse times).
    fn rewrite(p: &Path, text: &str) {
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn the_same_inputs_give_the_same_stamp_and_each_input_changes_it() {
        let (p, tags) = setup("inputs");
        let a = audit(&tags);
        let s = stamp(&a, &p);
        assert_eq!(stamp(&a, &p), s, "nothing changed");

        // Another state's data, another issue's definition or tag file: not read, so no change.
        rewrite(&p.data.join("repos/wy-2026/.git/refs/heads/main"), "ddd\n");
        rewrite(&p.workspace.join("govbot.yml"), &YML.replace("Buses", "Trains and buses"));
        rewrite(&p.workspace.join(d("country:us/state:il/sessions/s1/tags/schools.tag.json")), "{\"x\":1}");
        assert_eq!(stamp(&a, &p), s, "only what the audit reads counts");

        // Each thing it does read.
        let changes: Vec<(&str, Box<dyn Fn()>)> = vec![
            ("a git pull of Illinois", Box::new(|| rewrite(&p.data.join("repos/il-104th/.git/refs/heads/main"), "eee\n"))),
            ("a git pull of Congress", Box::new(|| rewrite(&p.data.join("repos/usa-119/.git/refs/heads/main"), "fff\n"))),
            ("the issue's definition tuned", Box::new(|| rewrite(&p.workspace.join("govbot.yml"), &YML.replace("- rent", "- rent\n    - tenant")))),
            ("the bills scored again", Box::new(|| rewrite(&p.workspace.join(d("country:us/state:usa/sessions/s1/tags/housing.tag.json")), "{\"a\":2}"))),
            ("a roster refreshed", Box::new(|| rewrite(&p.data.join("roster/executive/il.json"), "{\"people\":[]}"))),
            ("a new govbot", Box::new(|| rewrite(&p.cli, "cli v2, longer"))),
            ("Chicago's data downloaded again", Box::new(|| {
                std::fs::remove_dir_all(p.data.join("repos/chi-legislation")).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                std::fs::create_dir_all(p.data.join(d("repos/chi-legislation/country:us/x"))).unwrap();
            })),
        ];
        let mut last = s;
        for (what, change) in changes {
            change();
            let now = stamp(&a, &p);
            assert_ne!(now, last, "{what}");
            last = now;
        }
        // Another setup is another ask, kept apart.
        let other = Inputs { ask: vec!["audit".into(), "--state=il".into(), "--lower=12".into()], ..audit(&tags) };
        assert_ne!(slot(&other, &p), slot(&audit(&tags), &p));
    }

    #[test]
    fn tagging_one_place_reads_only_that_places_tag_files() {
        let (p, tags) = setup("places");
        let il = Inputs { ask: vec!["tag".into(), "il".into()], codes: &["il"], tags: &tags, tag_places: Some(&["il"]), executives: false };
        let s = stamp(&il, &p);
        rewrite(&p.workspace.join(d("country:us/state:usa/sessions/s1/tags/housing.tag.json")), "{\"usa\":1}");
        rewrite(&p.workspace.join(d("country:us/state:il/place:chicago/sessions/s1/tags/housing.tag.json")), "{\"chi\":1}");
        rewrite(&p.data.join("repos/usa-119/.git/refs/heads/main"), "zzz\n");
        assert_eq!(stamp(&il, &p), s, "Congress and Chicago are other places");
        rewrite(&p.workspace.join(d("country:us/state:il/sessions/s1/tags/housing.tag.json")), "{\"il\":1}");
        assert_ne!(stamp(&il, &p), s);
    }

    #[test]
    fn a_kept_answer_is_returned_until_an_input_changes() {
        let (p, tags) = setup("through");
        let a = audit(&tags);
        let runs = Cell::new(0);
        let run = || {
            count(&a, &p, || {
                runs.set(runs.get() + 1);
                Ok(format!("answer {}\nsecond line", runs.get()))
            })
        };
        assert_eq!(through(&a, &p, true, run), Ok(String::new()), "nothing kept yet: kept_only runs nothing");
        assert_eq!(runs.get(), 0);
        assert_eq!(through(&a, &p, false, run).unwrap(), "answer 1\nsecond line");
        for _ in 0..3 {
            assert_eq!(through(&a, &p, false, run).unwrap(), "answer 1\nsecond line", "a reload");
            assert_eq!(through(&a, &p, true, run).unwrap(), "answer 1\nsecond line");
        }
        assert_eq!(runs.get(), 1, "counted once");
        rewrite(&p.workspace.join("govbot.yml"), &YML.replace("Rent", "Rent and eviction"));
        assert_eq!(through(&a, &p, true, run), Ok(String::new()), "the definition changed");
        assert_eq!(through(&a, &p, false, run).unwrap(), "answer 2\nsecond line");
        assert_eq!(through(&a, &p, false, run).unwrap(), "answer 2\nsecond line");
        assert_eq!(runs.get(), 2);
        clear(&p);
        assert_eq!(through(&a, &p, true, run), Ok(String::new()), "Forget me");
    }

    #[test]
    fn an_answer_read_while_its_inputs_changed_is_not_kept_and_is_counted_again() {
        let (p, tags) = setup("midrun");
        let a = audit(&tags);
        let tag_file = p.workspace.join(d("country:us/state:il/sessions/s1/tags/housing.tag.json"));
        let runs = Cell::new(0);
        // The first count sees the tag file rewritten under it; the second reads it as it stays.
        let run = || {
            count(&a, &p, || {
                runs.set(runs.get() + 1);
                if runs.get() == 1 {
                    rewrite(&tag_file, "{\"scored\":\"meanwhile\"}");
                }
                Ok(format!("count {}", runs.get()))
            })
        };
        assert_eq!(through(&a, &p, false, run).unwrap(), "count 2", "counted again on the finished files");
        assert_eq!(through(&a, &p, true, run).unwrap(), "count 2", "and that one is kept");
        // Inputs that keep moving (after a change, so "count 2" isn't current): answered, never kept.
        rewrite(&tag_file, "{\"scored\":\"again, later\"}");
        let n = Cell::new(0);
        let moving = || {
            count(&a, &p, || {
                n.set(n.get() + 1);
                rewrite(&tag_file, &"x".repeat(10 + n.get()));
                Ok("moving".into())
            })
        };
        assert_eq!(through(&a, &p, false, moving).unwrap(), "moving");
        assert_eq!(n.get(), 2, "one more count, not a loop");
        assert_eq!(through(&a, &p, true, moving), Ok(String::new()));
        // A failed run keeps nothing either.
        assert!(through(&a, &p, false, || count(&a, &p, || Err("boom".into()))).is_err());
        assert_eq!(through(&a, &p, true, moving), Ok(String::new()));
    }

    /// The race the review found: a caller arriving after an input changed joins the job counting
    /// the older inputs (the same ask is one job). Only that job's own count may keep its answer,
    /// under the stamp it began with; the joining caller counts again on the new inputs.
    #[test]
    fn a_caller_that_joins_a_run_of_older_inputs_counts_again_and_keeps_only_the_new_answer() {
        use std::sync::Arc;
        let (p, tags) = setup("race");
        let p = Arc::new(p);
        let tags = Arc::new(tags);
        let usa = p.workspace.join(d("country:us/state:usa/sessions/s1/tags/housing.tag.json"));
        let counts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ask = |p: Arc<Paths>, tags: Arc<Vec<String>>, counts: Arc<std::sync::atomic::AtomicUsize>, usa: PathBuf| {
            let a = audit(&tags);
            let run = || {
                let spec = crate::jobs::Spec { kind: "audit", key: "test:audit-cache-race".into(), title: "t".into(), tab: "home", journey_id: None, steps: vec!["One"], retry: None };
                crate::jobs::run_headless(spec, |_| {
                    count(&a, &p, || {
                        let n = counts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        // What the count reads: Congress scored or not, when it starts.
                        let scored = std::fs::read_to_string(&usa).unwrap().contains("scored");
                        std::thread::sleep(std::time::Duration::from_millis(400));
                        Ok(format!("count {n}: congress {}", if scored { "scored" } else { "unscored" }))
                    })
                })
            };
            through(&a, &p, false, run)
        };
        let first = {
            let (p, tags, counts, usa) = (p.clone(), tags.clone(), counts.clone(), usa.clone());
            std::thread::spawn(move || ask(p, tags, counts, usa))
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        // Congress's scoring finishes while the first count runs; then the re-audit asks.
        rewrite(&usa, "{\"scored\":true}");
        let second = ask(p.clone(), tags.clone(), counts.clone(), usa.clone()).unwrap();
        let first = first.join().unwrap().unwrap();
        assert!(second.ends_with("congress scored"), "{second}");
        assert!(first.ends_with("congress scored"), "the first caller's inputs moved too: {first}");
        assert_eq!(counts.load(std::sync::atomic::Ordering::SeqCst), 2, "the old count and one new one");
        let a = audit(&tags);
        let kept = through(&a, &p, true, || Ok(String::new())).unwrap();
        assert!(kept.ends_with("congress scored"), "only the new answer is kept: {kept}");
    }

    #[test]
    fn scoring_is_current_until_its_bills_definitions_or_tag_files_change() {
        let (p, tags) = setup("tagged");
        let il = Inputs { ask: vec!["tag:il|housing|".into()], codes: &["il"], tags: &tags, tag_places: Some(&["il"]), executives: false };
        assert!(!is_current(&il, &p), "never scored");
        // The run writes its tag files, then marks the work done as things are now.
        let before = input_stamp(&il, &p);
        rewrite(&p.workspace.join(d("country:us/state:il/sessions/s1/tags/housing.tag.json")), "{\"scored\":true}");
        mark_current(&il, &p, &before);
        assert!(is_current(&il, &p));
        assert!(is_current(&il, &p), "a reload");
        rewrite(&p.data.join("repos/il-104th/.git/refs/heads/main"), "new\n");
        assert!(!is_current(&il, &p), "new bills to score");
        mark_current(&il, &p, &input_stamp(&il, &p));
        std::fs::remove_file(p.workspace.join(d("country:us/state:il/sessions/s1/tags/housing.tag.json"))).unwrap();
        assert!(!is_current(&il, &p), "its tag file is gone");
    }

    #[test]
    fn scoring_during_a_pull_is_not_marked_as_scoring_the_new_bills() {
        let (p, tags) = setup("tagpull");
        let il = Inputs { ask: vec!["tag:il|housing|".into()], codes: &["il"], tags: &tags, tag_places: Some(&["il"]), executives: false };
        let before = input_stamp(&il, &p);
        // Illinois is pulled while its bills are scored, then the run ends.
        rewrite(&p.data.join("repos/il-104th/.git/refs/heads/main"), "pulled\n");
        rewrite(&p.workspace.join(d("country:us/state:il/sessions/s1/tags/housing.tag.json")), "{\"scored\":\"old bills\"}");
        mark_current(&il, &p, &before);
        assert!(!is_current(&il, &p), "the pulled bills still need scoring");
    }

    #[test]
    fn a_handover_day_and_an_unfinished_windows_update_change_the_stamp() {
        let (mut p, tags) = setup("terms");
        let a = audit(&tags);
        rewrite(&p.data.join("roster/executive/il.json"), r#"{"officials":[{"office":"comptroller","start":"2023-01-09","end":"2027-01-10"},{"office":"comptroller","start":"2027-01-11","end":""}]}"#);
        p.today = "2026-12-16".into();
        let before = stamp(&a, &p);
        p.today = "2027-01-10".into();
        assert_eq!(stamp(&a, &p), before, "the same officials in office");
        p.today = "2027-01-11".into();
        assert_ne!(stamp(&a, &p), before, "the comptroller changed");
        let chamber = Inputs { executives: false, ..audit(&tags) };
        let c = stamp(&chamber, &p);
        p.today = "2027-01-12".into();
        assert_eq!(stamp(&chamber, &p), c, "a chamber ranking has no executives");

        // Windows: HEAD moved, the files not all written yet; then the update finishes.
        let git = p.data.join("repos/il-104th/.git");
        rewrite(&git.join("govbot-written"), "aaa\n");
        let s0 = stamp(&a, &p);
        rewrite(&git.join("refs/heads/main"), "bbb\n");
        let halfway = stamp(&a, &p);
        rewrite(&git.join("govbot-written"), "bbb\n");
        assert!(s0 != halfway && halfway != stamp(&a, &p), "the finished update is another stamp");
    }

    #[test]
    fn definitions_are_read_per_issue() {
        let d = definitions(YML, &["housing".into(), "transit".into(), "other".into(), "schools".into()]);
        let lines: Vec<&str> = d.lines().collect();
        assert!(lines[0].starts_with("housing=") && lines[0].len() == "housing=".len() + 64, "{d}");
        assert!(lines[1].starts_with("transit="));
        // `other` is a top-level key, not an issue.
        assert_eq!(&lines[2..], ["other=absent", "schools=absent"]);
        // Quoted keys and four-space indents read the same.
        let quoted = "tags:\n    'housing':\n        description: Rent\n    transit:\n        description: Buses\n";
        assert!(definitions(quoted, &["housing".into()]).starts_with("housing=") && !definitions(quoted, &["housing".into()]).contains("absent"));
        // The housing block alone: editing transit leaves it.
        assert_eq!(definitions(YML, &["housing".into()]), definitions(&YML.replace("Buses", "Trains"), &["housing".into()]));
        assert_ne!(definitions(YML, &["housing".into()]), definitions(&YML.replace("- rent", "- rents"), &["housing".into()]));
        // A comment at column 0 inside `tags:` doesn't end it; a nested `tags:` isn't the start.
        let commented = "tags:\n  housing:\n    description: Rent\n# tuned below\n  transit:\n    description: Buses\n";
        assert!(!definitions(commented, &["transit".into()]).contains("absent"));
        let nested = "other:\n  tags:\n    housing: x\ntags:\n  transit:\n    description: Buses\n";
        assert!(definitions(nested, &["housing".into()]).contains("housing=absent"));
        // No `tags:` line: the whole file counts.
        assert!(definitions("tags: {housing: {description: x}}\n", &["housing".into()]).starts_with("whole:"));
    }

    #[test]
    fn a_commit_is_read_from_a_ref_file_or_packed_refs() {
        let g = tmp("git").join(".git");
        std::fs::create_dir_all(&g).unwrap();
        std::fs::write(g.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(g.join("packed-refs"), "# pack-refs with: peeled\n123abc refs/heads/main\n456def refs/heads/other\n").unwrap();
        assert_eq!(head_commit(&g).as_deref(), Some("123abc"));
        std::fs::write(g.join("HEAD"), "789fed\n").unwrap();
        assert_eq!(head_commit(&g).as_deref(), Some("789fed"), "a detached HEAD");
    }
}
