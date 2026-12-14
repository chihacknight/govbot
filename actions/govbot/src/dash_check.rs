//! `govbot dash check <folder>`: is this dashboard fit to be listed?
//!
//! The rules are in `apps/desktop/DASHBOARDS.md` (the manifest, section 1; the checks, end of
//! section 3) and `apps/desktop/dashboards/GOVBOT_WAY.md`. The manifest rules are not written here:
//! `schemas/govbot.dashboard.schema.json` is their one statement and this file evaluates it.
//!
//! The page itself is held by the sandbox, the content-security policy and the host (which must
//! refuse every navigation away from `govbot-dash://<id>/`). This check tells the author early and
//! in plain words. The code scans read text, they do not run the page: a clean result means
//! "nothing found", never "proven". Banned names are looked for in the raw text, comments and
//! strings included, because telling them apart from code is exactly what a hiding trick targets.

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

/// A regex compiled once, on first use (the scans run over every file of a shared dashboard).
macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).expect("static pattern"));
    };
}

/// The `govbot.js` every dashboard ships. A dashboard's copy must be this one, byte for byte.
pub const SHIPPED_SDK: &str = include_str!("../../../apps/desktop/dashboards/sdk/govbot.js");
/// The manifest rules (also read by editors and by other tools).
pub const MANIFEST_SCHEMA: &str = include_str!("../../../schemas/govbot.dashboard.schema.json");
/// `catalogs/data.json` as it was when this govbot was built (empty if the build had none).
const EMBEDDED_REGISTRY: &str = include_str!(concat!(env!("OUT_DIR"), "/embedded_catalogs.json"));

const SDK_FILE: &str = "govbot.js";
const CSS_FILE: &str = "govbot.css";
/// Scanned files above this size are an error and are not read.
const MAX_SCANNED_BYTES: u64 = 2 * 1024 * 1024;
/// A folder is read up to this many bytes and files in all; more is an error (`too-big`), so a
/// shared folder cannot make the check run for minutes or fill the memory.
const MAX_TOTAL_BYTES: u64 = 20 * 1024 * 1024;
const MAX_FILES: usize = 2000;
/// At most this many findings are kept for one rule in one file.
const MAX_PER_RULE: usize = 25;
/// Files that are never read as text (unless a page names them as a script or stylesheet): pictures,
/// fonts, media, and plain notes (`REQUEST.md`, a copy of the guides) that a browser never runs.
const MEDIA: [&str; 21] = [
    "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "bmp", "woff", "woff2", "ttf", "otf", "eot", "mp3", "mp4", "webm", "ogg", "wav", "pdf", "md",
    "txt",
];
/// Names Windows and other file managers drop into a folder: not code unless a page names them.
const JUNK: [&str; 2] = ["thumbs.db", "desktop.ini"];

/// Every `rule` a finding can carry. `schemas/govbot.dash.check.schema.json` lists the same ones.
pub const RULES: [&str; 31] = [
    "not-a-folder", "manifest-missing", "manifest-invalid", "entry-missing", "unknown-catalog", "no-registry", "sdk-missing",
    "sdk-changed", "sdk-not-loaded", "css-not-loaded", "symlink", "special-file", "unreadable", "too-big", "uses-fetch", "uses-network",
    "navigates", "raw-bridge", "remote-url", "uncited-number", "undeclared-catalog", "bad-type", "dynamic-catalog",
    "settings-not-listened", "number-in-text", "no-heading", "img-no-alt", "bad-encoding", "uses-webrtc", "missing-file", "absolute-path",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub level: Level,
    /// A short stable name for the rule, for scripts (one of `RULES`).
    pub rule: &'static str,
    /// Path inside the dashboard folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub folder: String,
    pub id: Option<String>,
    /// True when there are no errors (warnings do not fail a dashboard).
    pub ok: bool,
    pub errors: usize,
    pub warnings: usize,
    pub findings: Vec<Finding>,
}

struct Collector(Vec<Finding>, BTreeMap<(&'static str, Option<String>), usize>);

impl Collector {
    fn add(&mut self, level: Level, rule: &'static str, file: Option<&str>, line: Option<usize>, message: impl Into<String>) {
        debug_assert!(RULES.contains(&rule), "unlisted rule {rule}");
        // A crafted file could make one rule fire a million times: keep the first few per file.
        let n = self.1.entry((rule, file.map(String::from))).or_insert(0);
        *n += 1;
        if *n > MAX_PER_RULE {
            return;
        }
        self.0.push(Finding { level, rule, file: file.map(String::from), line, message: message.into() });
    }
    fn error(&mut self, rule: &'static str, file: Option<&str>, line: Option<usize>, message: impl Into<String>) {
        self.add(Level::Error, rule, file, line, message);
    }
    fn warn(&mut self, rule: &'static str, file: Option<&str>, line: Option<usize>, message: impl Into<String>) {
        self.add(Level::Warning, rule, file, line, message);
    }
}

// ---------- the catalog registry ----------

/// Catalog identifiers in the registry, each with the record types its `x-govbot.types` lists.
#[derive(Debug, Default, Clone)]
pub struct Registry(pub BTreeMap<String, Vec<String>>);

/// Read a registry (DCAT-US: `dataset[].identifier`) from its text. `what` names it in errors.
pub fn parse_registry(text: &str, what: &str) -> Result<Registry, String> {
    let json: Value = serde_json::from_str(text).map_err(|e| format!("{what} is not JSON: {e}"))?;
    let datasets = json.get("dataset").and_then(Value::as_array).ok_or_else(|| format!("{what} has no \"dataset\" list"))?;
    let mut out = BTreeMap::new();
    for d in datasets {
        let Some(id) = d.get("identifier").and_then(Value::as_str) else { continue };
        let types = d.pointer("/x-govbot/types").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
        out.insert(id.to_string(), types);
    }
    Ok(Registry(out))
}

pub fn registry_from_file(path: &Path) -> Result<Registry, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read the catalog registry {}: {e}", path.display()))?;
    parse_registry(&text, &path.display().to_string())
}

/// The registry compiled into this govbot: what `dash check` uses when `--catalogs` is not given.
pub fn embedded_registry() -> Result<Registry, String> {
    if EMBEDDED_REGISTRY.trim().is_empty() {
        return Err("this govbot was built without catalogs/data.json".into());
    }
    parse_registry(EMBEDDED_REGISTRY, "the registry built into govbot")
}

// ---------- a small draft-07 evaluator for the manifest schema ----------

/// The schema keywords `validate` understands, plus the ones that only carry words. A test keeps
/// the manifest schema inside this set, so a rule added to the schema can never be silently ignored.
pub const SUPPORTED_KEYWORDS: [&str; 16] = [
    "type", "const", "enum", "pattern", "minLength", "maxLength", "required", "properties", "additionalProperties", "items", "uniqueItems", "not",
    "$schema", "title", "description", "x-message",
];

fn type_matches(t: &Value, v: &Value) -> bool {
    let one = |name: &str| match name {
        "string" => v.is_string(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "boolean" => v.is_boolean(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "null" => v.is_null(),
        _ => false,
    };
    match t {
        Value::String(s) => one(s),
        Value::Array(a) => a.iter().filter_map(Value::as_str).any(one),
        _ => false,
    }
}

/// Check `v` against `schema`; push one plain sentence per broken rule. A node that fails one of
/// its own keywords reports once (its `x-message`, else a generic line) and does not go deeper.
fn validate(schema: &Value, v: &Value, path: &str, out: &mut Vec<String>) {
    let said = schema.get("x-message").and_then(Value::as_str);
    let fail = |generic: String, out: &mut Vec<String>| {
        out.push(match said {
            Some(m) if path.contains('[') => format!("{path}: {m}"),
            Some(m) => m.to_string(),
            None if path.is_empty() => generic,
            None => format!("{path}: {generic}"),
        });
    };
    if let Some(t) = schema.get("type") {
        if !type_matches(t, v) {
            return fail(format!("must be of type {t}"), out);
        }
    }
    if let Some(c) = schema.get("const") {
        if v != c {
            return fail(format!("must be {c}"), out);
        }
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array) {
        if !e.contains(v) {
            return fail("is not one of the allowed values".into(), out);
        }
    }
    if let Some(s) = v.as_str() {
        let n = s.chars().count() as u64;
        if schema.get("minLength").and_then(Value::as_u64).is_some_and(|m| n < m) || schema.get("maxLength").and_then(Value::as_u64).is_some_and(|m| n > m) {
            return fail("has the wrong length".into(), out);
        }
        if let Some(p) = schema.get("pattern").and_then(Value::as_str) {
            if !Regex::new(p).is_ok_and(|re| re.is_match(s)) {
                return fail(format!("does not match {p}"), out);
            }
        }
    }
    if let Some(n) = schema.get("not") {
        let mut inner = Vec::new();
        validate(n, v, path, &mut inner);
        if inner.is_empty() {
            return fail("is not allowed".into(), out);
        }
    }
    if let Some(obj) = v.as_object() {
        let at = if path.is_empty() { String::new() } else { format!("{path}: ") };
        for k in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !obj.contains_key(k) {
                out.push(format!("{at}\"{k}\" is missing"));
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
            let allowed: Vec<&str> = props.map(|p| p.keys().map(String::as_str).collect()).unwrap_or_default();
            for k in obj.keys().filter(|k| !allowed.contains(&k.as_str())) {
                out.push(format!("{at}\"{k}\" is not allowed here. Allowed: {}.", allowed.join(", ")));
            }
        }
        for (k, sub) in props.into_iter().flatten() {
            if let Some(x) = obj.get(k) {
                let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                validate(sub, x, &p, out);
            }
        }
    }
    if let Some(arr) = v.as_array() {
        if schema.get("uniqueItems") == Some(&Value::Bool(true)) {
            let mut seen = Vec::new();
            for x in arr {
                if seen.contains(&x) {
                    return fail("has a repeated entry".into(), out);
                }
                seen.push(x);
            }
        }
        if let Some(items) = schema.get("items") {
            for (i, x) in arr.iter().enumerate() {
                validate(items, x, &format!("{path}[{i}]"), out);
            }
        }
    }
}

/// Problems with a manifest, as plain sentences (empty when it follows the schema).
pub fn manifest_problems(manifest: &Value) -> Vec<String> {
    let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("the manifest schema is valid JSON");
    let mut out = Vec::new();
    validate(&schema, manifest, "", &mut out);
    out
}

// ---------- the folder ----------

fn media(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    JUNK.contains(&name.as_str()) || name.rsplit_once('.').is_some_and(|(_, e)| MEDIA.contains(&e))
}

/// How much of the folder has been read: a total cap, so a shared folder cannot run the check
/// for minutes or fill the memory.
#[derive(Default)]
struct Budget {
    bytes: u64,
    files: usize,
    said: bool,
}

/// The folder's files: path inside it (`/`-joined) to text, `None` for a file left unread.
struct Folder {
    files: BTreeMap<String, Option<String>>,
    /// Paths the walk saw as regular files (not links, pipes or devices): the only ones ever opened.
    regular: BTreeSet<String>,
}

/// Decode as a browser would: a UTF-16 byte-order mark means UTF-16, else UTF-8 with replacement.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], le: bool| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|p| if le { u16::from_le_bytes(*p) } else { u16::from_be_bytes(*p) }).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn read_text(path: &Path, rel: &str, budget: &mut Budget, c: &mut Collector) -> Option<String> {
    use std::io::Read;
    budget.files += 1;
    if budget.bytes >= MAX_TOTAL_BYTES || budget.files > MAX_FILES {
        if !budget.said {
            budget.said = true;
            c.error("too-big", Some(rel), None, format!("The folder is over {} MiB or {MAX_FILES} files, too large to check: this file and the rest were not read. A dashboard keeps its data in catalogs, not in files.", MAX_TOTAL_BYTES / 1024 / 1024));
        }
        return None;
    }
    let unreadable = |c: &mut Collector, e: std::io::Error| c.error("unreadable", Some(rel), None, format!("This file could not be read ({e}), so it could not be checked."));
    // Only ever called for a regular file the walk saw; the read is capped anyway, so a file that
    // grew or changed type since can never run on for ever.
    let mut bytes = Vec::new();
    match std::fs::File::open(path).and_then(|f| f.take(MAX_SCANNED_BYTES + 1).read_to_end(&mut bytes)) {
        Ok(_) if bytes.len() as u64 > MAX_SCANNED_BYTES => {
            c.error("too-big", Some(rel), None, format!("This file is over {} MiB, too large to check. A dashboard keeps its data in catalogs, not in files.", MAX_SCANNED_BYTES / 1024 / 1024));
            None
        }
        Ok(_) => {
            budget.bytes += bytes.len() as u64;
            Some(decode(&bytes))
        }
        Err(e) => {
            unreadable(c, e);
            None
        }
    }
}

/// Names the host never serves (it refuses every name that starts with a dot), so a page cannot
/// load them and the check does not read them: `.DS_Store`, `.git`, `.claude`.
fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

fn walk(dir: &Path, base: &Path, files: &mut BTreeMap<String, Option<String>>, regular: &mut BTreeSet<String>, budget: &mut Budget, c: &mut Collector) {
    let rel_of = |path: &Path| path.strip_prefix(base).unwrap_or(path).components().map(|p| p.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    // A folder or entry that cannot be listed is an error, never a skip: code in it could still be served by name.
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            c.error("unreadable", Some(&rel_of(dir)), None, format!("This folder could not be listed ({e}), so what is in it could not be checked."));
            return;
        }
    };
    let mut entries = Vec::new();
    for e in rd {
        match e {
            Ok(e) => entries.push(e),
            Err(e) => c.error("unreadable", Some(&rel_of(dir)), None, format!("An entry of this folder could not be read ({e}), so it could not be checked.")),
        }
    }
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if hidden(&e.file_name()) {
            continue;
        }
        let path = e.path();
        let rel = rel_of(&path);
        let ft = match e.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                c.error("unreadable", Some(&rel), None, format!("This entry could not be examined ({err}), so it could not be checked."));
                files.insert(rel, None);
                continue;
            }
        };
        if ft.is_symlink() {
            c.error("symlink", Some(&rel), None, "A link inside a dashboard folder is not allowed: it could point outside the folder. Copy the file instead.");
            files.insert(rel, None);
        } else if ft.is_dir() {
            walk(&path, base, files, regular, budget, c);
        } else if !ft.is_file() {
            c.error("special-file", Some(&rel), None, "This is not a regular file (a pipe or a device). Remove it.");
            files.insert(rel, None);
        } else if media(&rel) {
            regular.insert(rel.clone());
            files.insert(rel, None); // read later only if a page names it as a script or stylesheet
        } else {
            regular.insert(rel.clone());
            let text = read_text(&path, &rel, budget, c);
            files.insert(rel, text);
        }
    }
}

impl Folder {
    /// Walk the folder once. Links and special files are errors and are never opened or followed;
    /// every regular file that is not known media is read (a file over the size limit is an error,
    /// not read).
    fn load(folder: &Path, c: &mut Collector) -> Folder {
        let mut files = BTreeMap::new();
        let mut regular = BTreeSet::new();
        let mut budget = Budget::default();
        walk(folder, folder, &mut files, &mut regular, &mut budget, c);
        let mut f = Folder { files, regular };
        // A page can name any file as its script or stylesheet; whatever its extension, read it.
        let named: BTreeSet<String> = f.files.iter().filter(|(rel, _)| kind_of(rel) == Kind::Html).filter_map(|(rel, t)| t.as_deref().map(|t| f.referenced(rel, t))).flatten().collect();
        for rel in named.into_iter().filter(|r| media(r) && f.regular.contains(r)) {
            let text = read_text(&folder.join(&rel), &rel, &mut budget, c);
            f.files.insert(rel, text);
        }
        f
    }

    /// Files a page names as a script (`<script src>`) or a stylesheet (`<link rel=stylesheet|modulepreload href>`),
    /// as paths from the folder root. A favicon or a preloaded font is not one.
    fn referenced(&self, page: &str, html: &str) -> Vec<String> {
        let base = page.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let mut out = script_srcs(html);
        out.extend(link_hrefs(html, true));
        out.iter().filter_map(|r| resolve(base, r)).filter(|r| self.files.contains_key(r)).collect()
    }

    fn text(&self, rel: &str) -> Option<&str> {
        self.files.get(rel).and_then(|t| t.as_deref())
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Html,
    Css,
    Js,
}

fn kind_of(rel: &str) -> Kind {
    match rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("html" | "htm" | "xhtml" | "svg" | "xml") => Kind::Html,
        Some("css") => Kind::Css,
        _ => Kind::Js,
    }
}

/// `src` as written in a page that sits in `base`, as a path from the folder root (`None` if it
/// leaves the folder or is a full address).
fn resolve(base: &str, src: &str) -> Option<String> {
    // `/x.js` is the folder's root under the host's address; `//host/x` and `scheme://` are remote.
    if src.contains("://") || src.starts_with("//") {
        return None;
    }
    let (base, src) = if let Some(rest) = src.strip_prefix('/') { ("", rest) } else { (base, src) };
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for p in src.split(['?', '#']).next().unwrap_or("").split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

// ---------- the check ----------

/// Check one dashboard folder. `registry` is the catalog registry, or why it could not be read.
pub fn check(folder: &Path, registry: &Result<Registry, String>) -> Report {
    let mut c = Collector(Vec::new(), BTreeMap::new());
    let loaded = Folder::load(folder, &mut c);
    let mut id = None;
    let mut declared: Vec<String> = Vec::new();
    let mut listens = false;
    let mut entry: Option<String> = None;

    match loaded.text("dashboard.json") {
        None if loaded.files.contains_key("dashboard.json") => {} // a link or unreadable file: already reported
        None => c.error("manifest-missing", Some("dashboard.json"), None, "dashboard.json is missing. Every dashboard folder starts with one: see apps/desktop/DASHBOARDS.md section 1."),
        Some(text) => match serde_json::from_str::<Value>(text) {
            Err(e) => c.error("manifest-invalid", Some("dashboard.json"), Some(e.line()), format!("dashboard.json is not valid JSON: {e}.")),
            Ok(m) => {
                id = m.get("id").and_then(Value::as_str).map(String::from);
                check_manifest(&m, folder, &loaded, registry, &mut c);
                declared = m.get("catalogs").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.get("id").and_then(Value::as_str)).map(String::from).collect()).unwrap_or_default();
                listens = m.get("listens").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
                entry = m.get("entry").and_then(Value::as_str).and_then(|e| resolve("", e));
            }
        },
    }

    check_sdk(&loaded, entry.as_deref(), &mut c);
    webrtc_pass(folder, &mut c);
    check_code(&loaded, &declared, listens, registry, &mut c);

    let errors = c.0.iter().filter(|f| f.level == Level::Error).count();
    let warnings = c.0.len() - errors;
    Report { folder: folder.display().to_string(), id, ok: errors == 0, errors, warnings, findings: c.0 }
}

/// The names the host refuses to run a dashboard for (`dash_frame::WEBRTC`): WebRTC and WebTransport
/// reach the network past the CSP.
const WEBRTC_NAMES: [&str; 3] = ["RTCPeerConnection", "RTCDataChannel", "WebTransport"];

/// Looks for those names the way the host does: every regular file of the folder, hidden names,
/// media, notes and any extension included (a page can name any file as a script), as a substring
/// (`RTCPeerConnectionIceEvent` counts), in the text as written and with `\u`, `\x`, octal and `&#..;`
/// escapes decoded once and twice (an entity then an escape, or the other way round). One finding per file.
fn webrtc_pass(folder: &Path, c: &mut Collector) {
    use std::io::Read;
    let rel_of = |p: &Path| p.strip_prefix(folder).unwrap_or(p).components().map(|x| x.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    let mut stack = vec![(folder.to_path_buf(), 0usize)];
    let (mut files, mut total) = (0usize, 0u64);
    // The host counts every file (media and hidden names too) by its size on disk, and refuses the
    // folder past 2000 files, 20 MiB or 32 levels (`dash_frame::files_of`): so does the check.
    let too_big = |c: &mut Collector, why: &str| {
        if !c.0.iter().any(|f| f.rule == "too-big" && f.file.is_none()) {
            c.error("too-big", None, None, format!("{why} Govbot Desktop does not run a dashboard bigger than 2000 files, 20 MiB in all or 32 folders deep. A dashboard keeps its data in catalogs, not in files."));
        }
    };
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue }; // a folder that cannot be listed is reported by the walk
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && !ft.is_symlink() {
                if depth >= 32 {
                    return too_big(c, "This folder is more than 32 folders deep.");
                }
                stack.push((e.path(), depth + 1));
                continue;
            }
            if !ft.is_file() {
                continue; // links and special files are reported by the walk and never opened
            }
            files += 1;
            total += e.metadata().map(|m| m.len()).unwrap_or(0);
            if files > MAX_FILES || total > MAX_TOTAL_BYTES {
                return too_big(c, &format!("This folder has more than {MAX_FILES} files or is over {} MiB.", MAX_TOTAL_BYTES / 1024 / 1024));
            }
            let mut bytes = Vec::new();
            // Read at most the file's share of the budget; a file that grew since is cut off.
            if std::fs::File::open(e.path()).and_then(|f| f.take(MAX_TOTAL_BYTES + 1).read_to_end(&mut bytes)).is_err() {
                continue;
            }
            let text = decode(&bytes);
            // Two rounds, as the host reads a file (`dash_frame::texts_of`): an attribute's entity and then the
            // script's escape (`&#92;u0052TC...`), or the other way round.
            let decoded = normalized(&text, Kind::Html);
            let decoded2 = normalized(&decoded, Kind::Html);
            if let Some(name) = WEBRTC_NAMES.iter().find(|n| text.contains(**n) || decoded.contains(**n) || decoded2.contains(**n)) {
                let rel = rel_of(&e.path());
                let line = text.find(name).or_else(|| decoded.find(name)).or_else(|| decoded2.find(name)).map(|at| Lines::new(&text).at(at.min(text.len().saturating_sub(1))));
                c.error("uses-webrtc", Some(&rel), line, format!("{name}: a dashboard has no network, and the host does not run a dashboard with a file that names WebRTC or WebTransport. It reads every file in the folder, notes and hidden names too. (Comments and text count too.)"));
            }
        }
    }
}

fn check_manifest(m: &Value, folder: &Path, loaded: &Folder, registry: &Result<Registry, String>, c: &mut Collector) {
    const F: Option<&str> = Some("dashboard.json");
    for p in manifest_problems(m) {
        c.error("manifest-invalid", F, None, p);
    }
    // The three rules a schema cannot say.
    if let Some(id) = m.get("id").and_then(Value::as_str) {
        let name = folder.canonicalize().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        if let Some(name) = name.filter(|n| n != id) {
            c.error("manifest-invalid", F, None, format!("id \"{id}\" must equal the folder name, but the folder is called \"{name}\"."));
        }
    }
    if let Some(e) = m.get("entry").and_then(Value::as_str) {
        if let Some(rel) = resolve("", e) {
            if !loaded.files.contains_key(&rel) {
                c.error("entry-missing", F, None, format!("entry \"{e}\" is not a file in the folder."));
            }
        }
    }
    let mut seen = BTreeSet::new();
    for it in m.get("catalogs").and_then(Value::as_array).into_iter().flatten() {
        let Some(cid) = it.get("id").and_then(Value::as_str) else { continue };
        if !seen.insert(cid) {
            c.error("manifest-invalid", F, None, format!("catalog \"{cid}\" is listed twice."));
            continue;
        }
        match registry {
            Ok(r) if !r.0.contains_key(cid) => {
                let known: Vec<&str> = r.0.keys().map(String::as_str).collect();
                c.error("unknown-catalog", F, None, format!("catalog \"{cid}\" is not in the catalog registry. Known catalogs: {}.", if known.is_empty() { "none".into() } else { known.join(", ") }));
            }
            Ok(_) => {}
            Err(why) => c.error("no-registry", F, None, format!("cannot check catalog \"{cid}\": {why}. Pass --catalogs FILE.")),
        }
    }
}

fn normalize(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end().to_string()
}

fn check_sdk(loaded: &Folder, entry: Option<&str>, c: &mut Collector) {
    match loaded.text(SDK_FILE) {
        None if loaded.files.contains_key(SDK_FILE) => {}
        None => c.error("sdk-missing", Some(SDK_FILE), None, "govbot.js is missing. Copy it from apps/desktop/dashboards/sdk/ into the folder: every dashboard ships it."),
        Some(mine) if normalize(mine) != normalize(SHIPPED_SDK) => c.error("sdk-changed", Some(SDK_FILE), None, "govbot.js is not the version this govbot ships. Do not edit it: copy it again from apps/desktop/dashboards/sdk/."),
        Some(_) => {}
    }
    let Some(entry) = entry else { return };
    let Some(html) = loaded.text(entry) else { return };
    let base = entry.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let loads = |name: &str, refs: &[String]| refs.iter().any(|r| resolve(base, r).as_deref() == Some(name)) && loaded.files.contains_key(name);
    let (scripts, sheets) = (script_srcs(html), link_hrefs(html, true));
    if !loads(SDK_FILE, &scripts) {
        c.error("sdk-not-loaded", Some(entry), None, format!("{entry} does not load govbot.js with <script src=\"govbot.js\">. Without it nothing reaches the host."));
    }
    if !loads(CSS_FILE, &sheets) {
        c.warn("css-not-loaded", Some(entry), None, format!("{entry} does not link govbot.css, so the dashboard will not look like Govbot (light and dark)."));
    }
}

// ---------- code scans ----------

fn blank(s: &str) -> String {
    s.chars().map(|ch| if ch == '\n' { '\n' } else { ' ' }).collect()
}

lazy_re!(BLOCK_COMMENT, r"(?s)/\*.*?\*/");
lazy_re!(LINE_COMMENT, r"(?m)^\s*//.*$");
lazy_re!(HTML_COMMENT, r"(?s)<!--.*?-->");

/// Replace comment text with spaces, keeping newlines. Used only for the number checks, where a
/// note like "41 bills" in a comment is not on the page. Never used to look for banned names.
fn blank_comments(text: &str, kind: Kind) -> String {
    let mut res: Vec<&Regex> = vec![&BLOCK_COMMENT];
    if kind != Kind::Css {
        res.push(&LINE_COMMENT);
    }
    if kind == Kind::Html {
        res.push(&HTML_COMMENT);
    }
    let mut out = text.to_string();
    for re in res {
        out = re.replace_all(&out, |caps: &regex::Captures| blank(&caps[0])).into_owned();
    }
    out
}

/// Line numbers by binary search: a scan of a big file can have many matches.
struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str) -> Lines {
        Lines(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i).collect())
    }
    fn at(&self, offset: usize) -> usize {
        self.0.partition_point(|&n| n < offset) + 1
    }
}

// ----- reading HTML the way a browser tokenizes it (tags and attributes only) -----

/// One start tag: its name, where it starts, its attributes (name lower-cased, value, offset of the
/// value) and, for `<script>`, the range of its body.
struct Tag {
    name: String,
    start: usize,
    attrs: Vec<(String, String, usize)>,
    body: Option<(usize, usize)>,
}

impl Tag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _, _)| n == name).map(|(_, v, _)| v.trim())
    }
}

/// Find `needle` (lower case) in `hay` from `from`, ignoring ASCII case.
fn find_ci(hay: &str, from: usize, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    (from..h.len().saturating_sub(n.len() - 1)).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Whether `hay` has `needle` (lower case) at `at`, ignoring ASCII case.
fn at_ci(hay: &[u8], at: usize, needle: &str) -> bool {
    hay.get(at..at + needle.len()).is_some_and(|s| s.eq_ignore_ascii_case(needle.as_bytes()))
}

/// `<script` or `</script` at `at` (after the `<`+name length `n`) followed by white space, `/` or `>`:
/// the only forms a browser treats as a script tag.
fn script_tag_at(b: &[u8], at: usize, closing: bool) -> bool {
    let name = if closing { "</script" } else { "<script" };
    at_ci(b, at, name) && b.get(at + name.len()).is_none_or(|c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>'))
}

/// Where a script body that starts at `from` ends, following the browser's escaped states: `<!--`
/// enters "escaped", a `<script` in it enters "double escaped" (where `</script>` does not end the
/// script), `-->` leaves both. Returns the offset of the real `</script`, or the end of the text.
fn script_end(html: &str, from: usize) -> usize {
    let b = html.as_bytes();
    let (mut k, mut state) = (from, 0u8); // 0 data, 1 escaped, 2 double escaped
    while k < b.len() {
        if b[k] == b'<' {
            if script_tag_at(b, k, true) {
                if state == 2 {
                    state = 1;
                    k += 8;
                    continue;
                }
                return k;
            }
            if state == 0 && b[k..].starts_with(b"<!--") {
                state = 1;
                k += 4;
                continue;
            }
            if state == 1 && script_tag_at(b, k, false) {
                state = 2;
                k += 7;
                continue;
            }
        } else if b[k] == b'-' && state > 0 && b[k..].starts_with(b"-->") {
            state = 0;
            k += 3;
            continue;
        }
        k += 1;
    }
    b.len()
}

/// Read one start tag whose `<` is at `st` (the text after it begins with a letter): its name,
/// attributes and the offset just past its `>`. An attribute value ends at its matching quote (or the
/// end of the text), a bare one at white space or `>`; a stray quote in a name is part of the name,
/// as a browser reads it.
fn read_tag(html: &str, st: usize) -> (String, Vec<(String, String, usize)>, usize) {
    let b = html.as_bytes();
    let mut j = st + 1;
    let ns = j;
    while j < b.len() && !(b[j].is_ascii_whitespace() || b[j] == b'/' || b[j] == b'>') {
        j += 1;
    }
    let name = html[ns..j].to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        while j < b.len() && (b[j].is_ascii_whitespace() || b[j] == b'/') {
            j += 1;
        }
        if j >= b.len() {
            break;
        }
        if b[j] == b'>' {
            j += 1;
            break;
        }
        let a0 = j;
        j += 1;
        while j < b.len() && !(b[j].is_ascii_whitespace() || matches!(b[j], b'/' | b'>' | b'=')) {
            j += 1;
        }
        let an = html[a0..j].to_ascii_lowercase();
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && b[j] == b'=' {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let (v0, v1);
            if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                v0 = j + 1;
                v1 = html[v0..].find(b[j] as char).map(|e| v0 + e).unwrap_or(b.len());
                j = (v1 + 1).min(b.len());
            } else {
                v0 = j;
                while j < b.len() && !(b[j].is_ascii_whitespace() || b[j] == b'>') {
                    j += 1;
                }
                v1 = j;
            }
            attrs.push((an, html[v0..v1].to_string(), v0));
        } else {
            attrs.push((an, String::new(), j));
        }
    }
    (name, attrs, j)
}

/// Elements whose content a browser with scripting on reads as plain text (no tags inside).
const RAW_TEXT: [&str; 8] = ["style", "textarea", "title", "xmp", "iframe", "noembed", "noframes", "noscript"];

/// Every start tag in `html`, read as a browser tokenizes it: comments (`<!-- -->`, `<!...>`, `<?...>`)
/// are skipped; the content of `<style>`, `<textarea>`, `<title>`, `<xmp>`, `<iframe>`, `<noembed>`,
/// `<noframes>` and `<noscript>` is text (an SVG `<title>` is not); a `<script>` body ends at its real
/// `</script`, following the escaped states.
fn html_tags(html: &str) -> Vec<Tag> {
    let b = html.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut foreign = false;
    while let Some(off) = html[i..].find('<') {
        let st = i + off;
        if b[st..].starts_with(b"<!--") {
            // `<!-->` and `<!--->` end the comment at once.
            let from = st + 4;
            i = if b[from..].starts_with(b">") { from + 1 } else if b[from..].starts_with(b"->") { from + 2 } else { html[from..].find("-->").map(|e| from + e + 3).unwrap_or(b.len()) };
            continue;
        }
        if matches!(b.get(st + 1), Some(b'!' | b'?')) {
            i = html[st..].find('>').map(|e| st + e + 1).unwrap_or(b.len());
            continue;
        }
        if b.get(st + 1) == Some(&b'/') {
            if at_ci(b, st + 2, "svg") || at_ci(b, st + 2, "math") {
                foreign = false;
            }
            i = st + 2;
            continue;
        }
        if !b.get(st + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            i = st + 1;
            continue;
        }
        let (name, attrs, j) = read_tag(html, st);
        let mut body = None;
        let mut next = j;
        if name == "script" {
            let end = script_end(html, j);
            body = Some((j, end));
            next = end;
        } else if matches!(name.as_str(), "svg" | "math") {
            foreign = true;
        } else if !foreign && RAW_TEXT.contains(&name.as_str()) {
            next = find_ci(html, j, &format!("</{name}")).unwrap_or(b.len());
        }
        out.push(Tag { name, start: st, attrs, body });
        i = next.max(st + 1);
    }
    out
}

/// Every `<script` the text has, found without reading the HTML around it, so a comment, a
/// `<noscript>` or a quote that a tokenizer would read differently cannot hide one. A superset of
/// what a browser runs: text that only looks like a script is read as one too.
fn script_tags(html: &str) -> Vec<Tag> {
    let b = html.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(st) = find_ci(html, i, "<script") {
        if !script_tag_at(b, st, false) {
            i = st + 1;
            continue;
        }
        let (name, attrs, j) = read_tag(html, st);
        let end = script_end(html, j);
        out.push(Tag { name, start: st, attrs, body: Some((j, end)) });
        i = end.max(st + 1);
    }
    out
}

/// The tags of an HTML file: the tokenizer's, plus every script the superset scan found.
fn all_tags(html: &str) -> Vec<Tag> {
    let mut tags = html_tags(html);
    let known: BTreeSet<usize> = tags.iter().filter(|t| t.name == "script").map(|t| t.start).collect();
    tags.extend(script_tags(html).into_iter().filter(|t| !known.contains(&t.start)));
    tags
}

/// `src` of every `<script>`.
fn script_srcs(html: &str) -> Vec<String> {
    all_tags(html).iter().filter(|t| t.name == "script").filter_map(|t| t.attr("src").map(String::from)).collect()
}

/// `href` of every `<link>`; with `only_code`, just the ones a browser runs or applies
/// (`rel` has `stylesheet` or `modulepreload`).
fn link_hrefs(html: &str, only_code: bool) -> Vec<String> {
    html_tags(html)
        .iter()
        .filter(|t| t.name == "link")
        .filter(|t| !only_code || t.attr("rel").is_some_and(|r| r.split_whitespace().any(|w| w.eq_ignore_ascii_case("stylesheet") || w.eq_ignore_ascii_case("modulepreload"))))
        .filter_map(|t| t.attr("href").map(String::from))
        .collect()
}

/// The text of `<script>` blocks without `src`, as (start offset, body), for an HTML file.
fn inline_scripts(html: &str) -> Vec<(usize, &str)> {
    all_tags(html).iter().filter(|t| t.name == "script" && t.attr("src").is_none()).filter_map(|t| t.body).map(|(a, z)| (a, &html[a..z])).collect()
}

lazy_re!(ENTITY, r"&(?:#[xX]([0-9a-fA-F]+)|#([0-9]+)|([A-Za-z]+));?");
lazy_re!(JS_ESCAPE, r"\\u\{0*([0-9a-fA-F]{1,6})\}|\\u([0-9a-fA-F]{4})|\\x([0-9a-fA-F]{2})|\\([0-7]{1,3})");

/// Entities and `\u`, `\x` and octal escapes decoded, as a browser would before it reads an
/// address or an attribute: `&#104;ttp://` and `"\u0068ttp://"` are `http://`. A tab or a line
/// break written as an entity is dropped (a browser strips them from an address); any other
/// control character stays as written, so line numbers do not move.
fn normalized(text: &str, kind: Kind) -> String {
    let mut out = text.to_string();
    let ch = |n: u32| char::from_u32(n).filter(|c| !c.is_control());
    if kind == Kind::Html {
        out = ENTITY
            .replace_all(&out, |c: &regex::Captures| {
                let whole = c[0].to_string();
                let num = c.get(1).and_then(|h| u32::from_str_radix(h.as_str(), 16).ok()).or_else(|| c.get(2).and_then(|d| d.as_str().parse::<u32>().ok()));
                if let Some(n) = num {
                    return if matches!(n, 9 | 10 | 13) { String::new() } else { ch(n).map(String::from).unwrap_or(whole) };
                }
                // A number too big for a character (`&#99999999999;`) has no name group: left as written.
                match c.get(3).map_or("", |m| m.as_str()) {
                    "amp" => "&".into(),
                    "lt" => "<".into(),
                    "gt" => ">".into(),
                    "quot" => "\"".into(),
                    "apos" => "'".into(),
                    "colon" => ":".into(),
                    "sol" => "/".into(),
                    "period" => ".".into(),
                    "lpar" => "(".into(),
                    "rpar" => ")".into(),
                    "equals" => "=".into(),
                    "Tab" | "NewLine" => String::new(),
                    _ => whole,
                }
            })
            .into_owned();
    }
    if kind != Kind::Css {
        out = JS_ESCAPE
            .replace_all(&out, |c: &regex::Captures| {
                let hex = c.get(1).or(c.get(2)).or(c.get(3)).map(|m| (m.as_str(), 16)).or_else(|| c.get(4).map(|m| (m.as_str(), 8)));
                hex.and_then(|(h, radix)| u32::from_str_radix(h, radix).ok()).and_then(ch).map(String::from).unwrap_or_else(|| c[0].to_string())
            })
            .into_owned();
    }
    out
}

/// An attribute value with its character references decoded, control characters included
/// (`&#1;javascript:` is `\u{1}javascript:` to the URL parser, which strips the control character).
fn decode_attr(value: &str) -> String {
    ENTITY
        .replace_all(value, |c: &regex::Captures| {
            let num = c.get(1).and_then(|h| u32::from_str_radix(h.as_str(), 16).ok()).or_else(|| c.get(2).and_then(|d| d.as_str().parse::<u32>().ok()));
            match (num, c.get(3).map(|m| m.as_str())) {
                (Some(n), _) => char::from_u32(n).map(String::from).unwrap_or_else(|| c[0].to_string()),
                (_, Some("colon")) => ":".into(),
                (_, Some("Tab" | "NewLine")) => String::new(),
                _ => c[0].to_string(),
            }
        })
        .into_owned()
}

lazy_re!(ON_HANDLER, r"^on[a-z]+$");

/// Byte ranges of text a browser runs as script: a JS file whole; in HTML every `<script>` body
/// (even one that also has `src`), every `on...=` value and every `javascript:` value, taken whole.
fn script_regions<'a>(text: &'a str, kind: Kind, tags: &[Tag]) -> Vec<(usize, &'a str)> {
    match kind {
        Kind::Js => vec![(0, text)],
        Kind::Css => vec![],
        Kind::Html => {
            let mut out = Vec::new();
            for t in tags {
                if let Some((a, z)) = t.body {
                    out.push((a, &text[a..z]));
                }
                for (name, value, at) in &t.attrs {
                    // As the URL parser reads it: character references decoded, tabs and line breaks
                    // dropped, leading control characters and spaces stripped.
                    let cleaned: String = decode_attr(value).chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
                    if ON_HANDLER.is_match(name) || cleaned.trim_start_matches(|c: char| c <= ' ').to_ascii_lowercase().starts_with("javascript:") {
                        out.push((*at, &text[*at..*at + value.len()]));
                    }
                }
            }
            out
        }
    }
}

// ----- the page's own `location`, found with its scope -----

lazy_re!(
    LOCATION_USE,
    r"^\s*(?:\.\s*(?:assign|replace|reload)\s*\(|\[|\.\s*(?:href|host|hostname|protocol|port|pathname|search)\s*(?:\|\||&&|\?\?|\*\*|<<|>>>?|[-+*/%&|^])?=[^=]|(?:\|\||&&|\?\?|\*\*|<<|>>>?|[-+*/%&|^])?=[^=>])"
);
// `(location) = x` and `for (location in o)`, `for (location of a)`
lazy_re!(LOCATION_PAREN, r"^\s*\)+\s*=[^=>]");
lazy_re!(LOCATION_FOR_IN, r"^\s+(?:in|of)\b");
lazy_re!(LOCATION_WORD, r"\blocation\b");

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// A slice of `text` from `from`, at most `len` bytes long, cut at a character boundary.
fn window(text: &str, from: usize, len: usize) -> &str {
    let mut end = (from + len).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[from..end]
}

#[derive(Clone)]
struct Frame {
    /// `location` is declared in this block or one around it (`let`, `const`, `function`).
    shadow: bool,
    /// For a function: `location` is a parameter or a `var` of this function.
    var_shadow: bool,
    /// The nearest function frame (0 is the top level).
    function: usize,
}

/// What a parenthesis opened after.
#[derive(Clone, Copy, PartialEq)]
enum Head {
    /// `if`, `for`, `while`, `switch`, `catch`, `with` (the keyword).
    Block(&'static str),
    /// `function name(`: a parameter list.
    Func,
    /// `name(`: a call, or a method head when `{` follows on the same line.
    Method,
    Other,
}

#[derive(Clone, Copy)]
struct Paren {
    head: Head,
    from: usize,
    /// `location` is declared in this head (`for (const location of ...)`, `catch (location)`).
    declared: bool,
}

#[derive(Clone, Copy)]
struct Closed {
    head: Head,
    named: bool,
    declared: bool,
    end: usize,
}

/// The text of a template literal from `i` (just after its opening backtick, or after the `}` that
/// ended a `${...}`): where it ends and whether it stopped at a `${`.
fn scan_template(js: &str, mut i: usize) -> (usize, bool) {
    let b = js.as_bytes();
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'`' => return (i + 1, false),
            b'$' if b.get(i + 1) == Some(&b'{') => return (i + 2, true),
            _ => {}
        }
        i += 1;
    }
    (b.len(), false)
}

const KEYWORDS: [&str; 12] = ["return", "typeof", "case", "in", "of", "void", "delete", "throw", "new", "else", "do", "yield"];

/// Offsets in `js` where the page's own `location` is assigned, called or indexed. It reads the
/// code once (strings, template literals with their `${}` read as code, comments and regular
/// expressions skipped, braces tracked) so a variable of the author's own called `location`,
/// declared in a function or with `let`/`const`, is told from the page's: a top-level `var
/// location` is the page's own, and its initializer navigates.
///
/// A classic script reads `<!--` and a line-leading `-->` as line comments and a module does not,
/// so a text that has either is read both ways and what either finds counts.
fn location_navigations(js: &str) -> Vec<usize> {
    let mut found = lex_location(js, false);
    if js.contains("<!--") || js.contains("-->") {
        found.extend(lex_location(js, true));
        found.sort_unstable();
        found.dedup();
    }
    found
}

fn lex_location(js: &str, html_comments: bool) -> Vec<usize> {
    let b = js.as_bytes();
    let n = b.len();
    let mut stack = vec![Frame { shadow: false, var_shadow: false, function: 0 }];
    let mut parens: Vec<Paren> = Vec::new();
    let mut tmpl: Vec<usize> = Vec::new(); // stack lengths at which a `${` opened
    let mut last_close: Option<Closed> = None;
    let mut arrow_params = false;
    let mut after_arrow = false;
    let mut fn_state = 0u8; // 1 after `function` (or `function*`), 2 after its name
    let mut prev = 0u8; // the last significant byte (b'a' stands for a word, string or regex)
    let mut prev_word: Option<&str> = None;
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let ch = b[i];
        if ch.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let line_start = || b[..i].iter().rev().take_while(|c| **c != b'\n').all(|c| c.is_ascii_whitespace());
        if (ch == b'/' && i + 1 < n && b[i + 1] == b'/') || (html_comments && ((ch == b'<' && b[i..].starts_with(b"<!--")) || (ch == b'-' && b[i..].starts_with(b"-->") && line_start()))) {
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if ch == b'/' && i + 1 < n && b[i + 1] == b'*' {
            i = js[i + 2..].find("*/").map(|e| i + 2 + e + 2).unwrap_or(n);
            continue;
        }
        let was_fn = std::mem::take(&mut fn_state);
        // after a closed template literal or a `}` that ended `${...}`
        let resume_template = |i: &mut usize, stack: &mut Vec<Frame>, tmpl: &mut Vec<usize>| -> bool {
            let (ni, sub) = scan_template(js, *i);
            *i = ni;
            if sub {
                let top = stack[stack.len() - 1].clone();
                stack.push(top);
                tmpl.push(stack.len());
            }
            sub
        };
        match ch {
            b'`' => {
                i += 1;
                let sub = resume_template(&mut i, &mut stack, &mut tmpl);
                (prev, prev_word, after_arrow) = (if sub { b'{' } else { b'a' }, None, false);
            }
            b'\'' | b'"' => {
                i += 1;
                while i < n && b[i] != ch && b[i] != b'\n' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                (prev, prev_word, after_arrow) = (b'a', None, false);
            }
            b'/' => {
                let block_paren = prev == b')' && last_close.is_some_and(|c| matches!(c.head, Head::Block("if" | "for" | "while" | "with")));
                let regex_ok = prev == 0 || b"(,=:[!&|?{};+-*%<>~^".contains(&prev) || block_paren || matches!(prev_word, Some(w) if KEYWORDS.contains(&w));
                i += 1;
                if regex_ok {
                    let mut class = false;
                    while i < n && b[i] != b'\n' {
                        match b[i] {
                            b'\\' => i += 1,
                            b'[' => class = true,
                            b']' => class = false,
                            b'/' if !class => break,
                            _ => {}
                        }
                        i += 1;
                    }
                    i += 1;
                    while i < n && is_ident_byte(b[i]) {
                        i += 1;
                    }
                    prev = b'a';
                } else {
                    prev = b'/';
                }
                (prev_word, after_arrow) = (None, false);
            }
            c if is_ident_byte(c) => {
                let st = i;
                while i < n && is_ident_byte(b[i]) {
                    i += 1;
                }
                let w = &js[st..i];
                fn_state = if w == "function" && prev != b'.' { 1 } else if was_fn == 1 { 2 } else { 0 };
                if prev != b'.' {
                    let top = stack.len() - 1;
                    if matches!(w, "var" | "let" | "const" | "function") {
                        let mut j = i;
                        while j < n && b[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if w == "function" && j < n && b[j] == b'*' {
                            j += 1;
                            while j < n && b[j].is_ascii_whitespace() {
                                j += 1;
                            }
                        }
                        let k = j;
                        while j < n && is_ident_byte(b[j]) {
                            j += 1;
                        }
                        if &js[k..j] == "location" {
                            if w == "var" {
                                let f = stack[top].function;
                                if f != 0 {
                                    stack[f].var_shadow = true;
                                }
                            } else if w != "function" && parens.last().is_some_and(|p| matches!(p.head, Head::Block(_))) {
                                // `for (const location of ...)`: this head and its block only
                                if let Some(p) = parens.last_mut() {
                                    p.declared = true;
                                }
                            } else {
                                stack[top].shadow = true;
                            }
                        }
                    } else if w == "location" {
                        let f = &stack[top];
                        let own = f.shadow || stack[f.function].var_shadow || parens.iter().any(|p| p.declared);
                        let rest = window(js, i, 160);
                        let bare = BLOCK_COMMENT.replace_all(rest, " ");
                        let in_for_head = parens.last().is_some_and(|p| p.head == Head::Block("for"));
                        if !own && (LOCATION_USE.is_match(&bare) || (prev == b'(' && LOCATION_PAREN.is_match(&bare)) || (in_for_head && LOCATION_FOR_IN.is_match(&bare))) {
                            out.push(st);
                        }
                    }
                }
                (prev, prev_word, after_arrow) = (b'a', Some(w), false);
            }
            b'(' => {
                let head = match prev_word {
                    Some(k @ ("if" | "for" | "while" | "switch" | "catch" | "with")) if prev != b'.' => Head::Block(match k {
                        "if" => "if",
                        "for" => "for",
                        "while" => "while",
                        "switch" => "switch",
                        "catch" => "catch",
                        _ => "with",
                    }),
                    _ if was_fn > 0 => Head::Func,
                    Some(w) if prev == b'a' && !KEYWORDS.contains(&w) => Head::Method,
                    _ => Head::Other,
                };
                parens.push(Paren { head, from: i + 1, declared: false });
                (prev, prev_word, after_arrow) = (b'(', None, false);
                i += 1;
            }
            b')' => {
                if let Some(p) = parens.pop() {
                    let named = i - p.from <= 2000 && LOCATION_WORD.is_match(&js[p.from..i]);
                    // `catch (location)` declares it for the block
                    let declared = p.declared || (p.head == Head::Block("catch") && named);
                    last_close = Some(Closed { head: p.head, named, declared, end: i + 1 });
                }
                (prev, prev_word, after_arrow) = (b')', None, false);
                i += 1;
            }
            b'=' if i + 1 < n && b[i + 1] == b'>' => {
                arrow_params = prev == b')' && last_close.is_some_and(|c| c.named);
                (prev, prev_word, after_arrow) = (b'>', None, true);
                i += 2;
            }
            b'{' => {
                let closed = if prev == b')' { last_close } else { None };
                // `function f(...) {`, `(...) => {`, and `name(...) {` on one line are function bodies;
                // after a call with a line break (`String(x)\n{`) it is a block.
                let function = after_arrow || closed.is_some_and(|c| c.head == Head::Func || (c.head == Head::Method && !js[c.end..i].contains('\n')));
                let param = function && if after_arrow { arrow_params } else { closed.is_some_and(|c| c.named) };
                let head_decl = !function && closed.is_some_and(|c| c.declared);
                let parent = stack[stack.len() - 1].clone();
                let idx = stack.len();
                // a function inside a function sees the outer function's `var location`
                let outer = stack[parent.function].var_shadow;
                stack.push(Frame { shadow: parent.shadow || param || head_decl, var_shadow: param || outer, function: if function { idx } else { parent.function } });
                (prev, prev_word, after_arrow) = (b'{', None, false);
                i += 1;
            }
            b'}' => {
                if tmpl.last() == Some(&stack.len()) {
                    stack.pop();
                    tmpl.pop();
                    i += 1;
                    let sub = resume_template(&mut i, &mut stack, &mut tmpl);
                    (prev, prev_word, after_arrow) = (if sub { b'{' } else { b'a' }, None, false);
                } else {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                    (prev, prev_word, after_arrow) = (b'}', None, false);
                    i += 1;
                }
            }
            b'+' | b'-' if i + 1 < n && b[i + 1] == ch => {
                // `x++ / 2` divides; `++x` and `x + +y` do not make a regex either
                (prev, prev_word, after_arrow) = (if matches!(prev, b'a' | b')' | b']') { b'a' } else { ch }, None, false);
                i += 2;
            }
            b'*' if was_fn == 1 => {
                fn_state = 1;
                (prev, prev_word, after_arrow) = (ch, None, false);
                i += 1;
            }
            _ => {
                (prev, prev_word, after_arrow) = (ch, None, false);
                i += 1;
            }
        }
    }
    out
}

/// Brace depth before each byte of `text` (an estimate: strings and comments are not skipped).
fn brace_depths(text: &str) -> Vec<i32> {
    let mut d = 0;
    text.bytes()
        .map(|b| {
            let here = d;
            match b {
                b'{' => d += 1,
                b'}' => d -= 1,
                _ => {}
            }
            here
        })
        .collect()
}

/// The `type` of a `govbot.query(cat, { type: "x", ... })` call: the literal top-level key of the
/// options object that follows the catalog (`rest` starts after the catalog string).
fn query_type(rest: &str) -> Option<String> {
    let rest = window(rest, 0, 4000).trim_start().strip_prefix(',')?.trim_start();
    if !rest.starts_with('{') {
        return None;
    }
    let depth = brace_depths(rest);
    let end = depth.iter().enumerate().skip(1).find(|(_, d)| **d == 0).map(|(i, _)| i).unwrap_or(rest.len());
    let obj = &rest[..end];
    lazy_re!(KEY, r#"["']?\btype\b["']?\s*:\s*["']([^"']*)["']"#);
    let found = KEY.captures_iter(obj).find(|c| depth[c.get(0).unwrap().start()] == 1).map(|c| c[1].to_string());
    found
}

lazy_re!(HTTP_EQUIV, r"(?i)http-equiv");
lazy_re!(XMLNS_BEFORE, r#"(?i)xmlns(?::[\w.-]+)?\s*=\s*["']?\s*$"#);
lazy_re!(REMOTE, r#"(?i)https?://([a-z0-9.-]+)|(?:\b(?:src|href|action|poster|url)\s*=\s*|url\(\s*|@import\s+)["']?//[a-z0-9]"#);
lazy_re!(CHARSET, r#"(?i)\bcharset\s*=\s*["']?\s*([\w:.-]+)|@charset\s+["']([^"']+)["']"#);

fn check_code(loaded: &Folder, declared: &[String], listens: bool, registry: &Result<Registry, String>, c: &mut Collector) {
    // govbot.js is compared byte for byte above; its own code is the bridge and must not be scanned.
    let sources: Vec<(&str, &str, Kind)> = loaded.files.iter().filter(|(rel, _)| rel.as_str() != SDK_FILE).filter_map(|(rel, t)| t.as_deref().map(|t| (rel.as_str(), t, kind_of(rel)))).collect();

    // Names a dashboard may never use, looked for anywhere in the text.
    static BANNED: LazyLock<Vec<(&'static str, Regex, &'static str)>> = LazyLock::new(|| {
        let r = |rule: &'static str, p: &str, name: &'static str| (rule, Regex::new(p).expect("static pattern"), name);
        vec![
            r("uses-fetch", r"\bfetch\s*\(", "fetch()"),
            r("uses-network", r"\bXMLHttpRequest\b", "XMLHttpRequest"),
            r("uses-network", r"\bWebSocket\b", "WebSocket"),
            r("uses-network", r"\bEventSource\b", "EventSource"),
            r("uses-network", r"\bsendBeacon\b", "sendBeacon"),
            r("uses-network", r"\bimportScripts\b", "importScripts"),
            r("uses-network", r"(?i)\b(?:dns-)?prefetch\b|\bpreconnect\b|\bprerender\b", "prefetch, preconnect or prerender"),
            r("raw-bridge", r"\bpostMessage\b|\bwindow\s*\.\s*parent\b", "postMessage or window.parent"),
            r(
                "navigates",
                r#"\b(?:window|document|self|globalThis|top|parent|frames)\s*(?:\.\s*|\[\s*["'`])(?:location|open)\b|\b(?:top|parent)\s*\.\s*(?:document|frames)\b|\bnavigation\s*\.\s*navigate\b|\bhttpEquiv\b|(?i:http-equiv\s*=\s*["']?\s*refresh)"#,
                "window.open, location, top, parent, navigation or a meta refresh",
            ),
            // An address built in pieces ("https://" + host, "https:" + "//...", `https://${host}`).
            r(
                "remote-url",
                r#"(?i)["'`]\s*https?:(?://)?\s*["'`]\s*\+|\+\s*["'`]\s*(?:https?:)?//\s*["'`]|https?://\$\{"#,
                "an address built from pieces",
            ),
        ]
    });

    for (rel, raw, kind) in &sources {
        if raw.contains('\0') || raw.contains('\u{1b}') {
            c.error("bad-encoding", Some(rel), None, "This file has a NUL or ESC character, so a browser may read it differently from this check. Save it as plain UTF-8 text.");
        }
        // Raw text and decoded text both: a browser sees the decoded one, an author's eye the raw one.
        let decoded = normalized(raw, *kind);
        let texts: Vec<&str> = if decoded == **raw { vec![raw] } else { vec![raw, &decoded] };
        let mut said: BTreeSet<(String, usize)> = BTreeSet::new();
        for text in texts {
            let lines = Lines::new(text);
            for (rule, re, name) in BANNED.iter() {
                let Some(m) = re.find(text) else { continue };
                if !said.insert((name.to_string(), 0)) {
                    continue;
                }
                let msg = match *rule {
                    "raw-bridge" => format!("{name}: never write bridge messages by hand. Use govbot.query, govbot.show and the others from govbot.js."),
                    "navigates" => format!("{name}: a dashboard must stay on its own page. It cannot open windows, change its address or refresh to another page."),
                    "remote-url" => format!("{name}: remote addresses are blocked. Put the file in the dashboard folder."),
                    "uses-webrtc" => format!("{name}: a dashboard has no network, and the host does not run a page that names WebRTC or WebTransport."),
                    _ => format!("{name}: a dashboard has no network. Read data with govbot.query from a declared catalog."),
                };
                // A match inside a comment or a string is reported too: telling them apart is what a hiding trick aims at.
                c.error(rule, Some(rel), Some(lines.at(m.start())), format!("{msg} (Comments and text count too.)"));
            }
            let tags = if *kind == Kind::Html { all_tags(text) } else { Vec::new() };
            for (at, js) in script_regions(text, *kind, &tags) {
                for off in location_navigations(js) {
                    let line = lines.at(at + off);
                    if said.insert(("location".to_string(), line)) {
                        c.error("navigates", Some(rel), Some(line), "location: a dashboard must stay on its own page. It cannot change its address. (If this is your own variable named location, declare it inside a function or with let, or rename it. Comments and text count too.)");
                    }
                }
                if HTTP_EQUIV.is_match(js) && said.insert(("http-equiv".to_string(), 0)) {
                    c.error("navigates", Some(rel), None, "http-equiv in script: a dashboard cannot make a meta refresh.");
                }
            }
            for m in REMOTE.captures_iter(text) {
                // An XML namespace names a format; it is never requested.
                let whole = m.get(0).unwrap();
                let mut from = whole.start().saturating_sub(64);
                while !text.is_char_boundary(from) {
                    from += 1;
                }
                if (m.get(1).is_some_and(|h| h.as_str().eq_ignore_ascii_case("www.w3.org")) && !text[whole.end()..].starts_with('@')) || (*kind == Kind::Html && XMLNS_BEFORE.is_match(&text[from..whole.start()])) {
                    continue;
                }
                let line = lines.at(whole.start());
                if said.insert((whole.as_str().trim().to_string(), line)) {
                    c.error("remote-url", Some(rel), Some(line), format!("{}: remote addresses are blocked, even in a comment. Put the file in the dashboard folder.", whole.as_str().trim()));
                }
            }
            if *kind != Kind::Js || text.contains("@charset") {
                for m in CHARSET.captures_iter(text) {
                    let label = m.get(1).or(m.get(2)).map(|x| x.as_str()).unwrap_or("");
                    if !label.eq_ignore_ascii_case("utf-8") && !label.eq_ignore_ascii_case("utf8") {
                        c.error("bad-encoding", Some(rel), Some(lines.at(m.get(0).unwrap().start())), format!("charset \"{label}\": a dashboard is plain UTF-8 text and the host serves it as UTF-8, so any other charset would make the page differ from what was checked."));
                    }
                }
            }
        }
        // A script or stylesheet the page names must be in the folder (the host never serves hidden names).
        if *kind == Kind::Html {
            let base = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            for named in script_srcs(raw).into_iter().chain(link_hrefs(raw, true)) {
                if named.starts_with('/') && !named.starts_with("//") {
                    c.error("absolute-path", Some(rel), None, format!("The page names \"{named}\". A path that starts with / leaves the dashboard on Windows, where the host serves it from http://govbot-dash.localhost/<id>/, so it would be blocked there. Write it relative to the page (\"{}\").", named.trim_start_matches('/')));
                }
                let Some(path) = resolve(base, &named) else { continue };
                if !path.is_empty() && path != SDK_FILE && !loaded.files.contains_key(&path) {
                    c.error("missing-file", Some(rel), None, format!("The page names \"{named}\" but it is not in the dashboard folder (or its name starts with a dot, which the host never serves)."));
                }
            }
        }
    }

    // Text with comments blanked, for the number checks (honesty, not security).
    let blanked: Vec<(&str, String, Kind)> = sources.iter().map(|(rel, t, k)| (*rel, blank_comments(t, *k), *k)).collect();
    let all_js: Vec<(&str, &str, usize, usize)> = blanked
        .iter()
        .flat_map(|(rel, t, k)| {
            let lines = Lines::new(t);
            match k {
                Kind::Js => vec![(*rel, t.as_str(), 0, 0)],
                Kind::Html => inline_scripts(t).into_iter().map(|(at, body)| (*rel, body, at, lines.at(at) - 1)).collect(),
                Kind::Css => vec![],
            }
        })
        .collect();

    lazy_re!(QUERY, r#"\bgovbot\s*\.\s*query\s*\(\s*(?:["']([^"']*)["'])?"#);
    lazy_re!(SHOW, r"\bgovbot\s*\.\s*show\s*\(");
    let any_query = all_js.iter().any(|(_, t, _, _)| QUERY.is_match(t));
    let any_show = all_js.iter().any(|(_, t, _, _)| SHOW.is_match(t));
    if any_query && !any_show {
        c.error("uncited-number", None, None, "The dashboard reads data with govbot.query but never calls govbot.show. Every number, row and chart point must go through govbot.show(el, value, rows) so it gets a source button.");
    }

    // A number written to the page by hand: the right-hand side is a count, a total or a format call.
    lazy_re!(ASSIGN, r"\.(?:textContent|innerText|innerHTML)\s*=\s*([^;\n]+)");
    lazy_re!(
        NUMERIC,
        r"\.length\b|\.total\b|\btotal\b|\.count\b|\bcount\b|toLocaleString|toFixed|\bNumber\(|parseInt|parseFloat|\bMath\.|\.reduce\(|^\s*-?[0-9][0-9.,]*\s*$"
    );
    lazy_re!(WANTS_SETTINGS, r#"\bgovbot\s*\.\s*settings\s*\(|\.on\(\s*["']settings["']"#);
    for (rel, js, _at, base_line) in &all_js {
        let lines = Lines::new(js);
        for m in ASSIGN.captures_iter(js) {
            if NUMERIC.is_match(&m[1]) {
                c.error("uncited-number", Some(rel), Some(base_line + lines.at(m.get(0).unwrap().start())), format!("A number is written to the page by hand ({}). Use govbot.show(el, value, rows) so it carries its source.", m[1].trim()));
            }
        }
        for m in QUERY.captures_iter(js) {
            let line = base_line + lines.at(m.get(0).unwrap().start());
            let Some(cat) = m.get(1) else {
                c.warn("dynamic-catalog", Some(rel), Some(line), "govbot.query is given a catalog that is not a plain string, so this check cannot tell whether dashboard.json declares it. Use the catalog id as text.");
                continue;
            };
            let cat = cat.as_str();
            if !declared.iter().any(|d| d == cat) {
                c.error("undeclared-catalog", Some(rel), Some(line), format!("govbot.query(\"{cat}\") but \"{cat}\" is not under \"catalogs\" in dashboard.json. The host would answer not-declared."));
            } else if let (Some(ty), Ok(reg)) = (query_type(&js[m.get(0).unwrap().end()..]), registry) {
                let known = reg.0.get(cat).filter(|t| !t.is_empty());
                if let Some(types) = known.filter(|t| !t.contains(&ty)) {
                    c.error("bad-type", Some(rel), Some(line), format!("catalog \"{cat}\" has no record type \"{ty}\". Its types: {}. The host would answer bad-type.", types.join(", ")));
                }
            }
        }
        if !listens && WANTS_SETTINGS.is_match(js) {
            c.warn("settings-not-listened", Some(rel), None, "The dashboard asks for settings but dashboard.json has no \"listens\". The host will send nothing: add \"location\" or \"issues\".");
        }
    }

    for (rel, text, kind) in &blanked {
        if *kind == Kind::Html {
            check_html(rel, text, c);
        }
    }
}

lazy_re!(HIDE, r"(?is)<(script|style|head|title|svg)\b.*?</(?:script|style|head|title|svg)>");
lazy_re!(BARE_NUMBER, r"(?s)>\s*([+-]?\$?[0-9][0-9,]*(?:\.[0-9]+)?%?)\s*<");
lazy_re!(ANY_TAG, r"(?s)<[^>]*>");
lazy_re!(ANY_ENTITY, r"&#?[A-Za-z0-9]+;");
lazy_re!(NUMBER_WORD, r"\b[0-9][0-9,]*(?:\.[0-9]+)?(?:st|nd|rd|th)?\b");
lazy_re!(H1, r"(?i)<h1\b");
lazy_re!(IMG, r"(?is)<img\b[^>]*>");
lazy_re!(ALT, r"(?i)\balt\s*=");

fn check_html(rel: &str, text: &str, c: &mut Collector) {
    // Visible text only: scripts, styles and the head are not on the page.
    let page = HIDE.replace_all(text, |caps: &regex::Captures| blank(&caps[0])).into_owned();
    let lines = Lines::new(&page);

    // An element whose whole text is a bare number, written into the page by hand.
    for m in BARE_NUMBER.captures_iter(&page) {
        let n = &m[1];
        if is_year(n) {
            continue;
        }
        c.error("uncited-number", Some(rel), Some(lines.at(m.get(1).unwrap().start())), format!("The number {n} is written into the page. A number must be put on the page with govbot.show(el, value, rows) so it carries its source."));
    }

    // Numbers inside sentences: not always data, so this only asks.
    let words = ANY_TAG.replace_all(&page, |caps: &regex::Captures| blank(&caps[0])).into_owned();
    let words = ANY_ENTITY.replace_all(&words, " ").into_owned();
    for m in NUMBER_WORD.find_iter(&words) {
        let n = m.as_str();
        if ["st", "nd", "rd", "th"].iter().any(|s| n.ends_with(s)) || is_year(n) {
            continue;
        }
        c.warn("number-in-text", Some(rel), Some(lines.at(m.start())), format!("The number {n} is written in the text. If it comes from data, put it on the page with govbot.show so it has a source."));
    }

    if !H1.is_match(&page) {
        c.warn("no-heading", Some(rel), None, "The page has no <h1>. Give it a real heading.");
    }
    for m in IMG.find_iter(&page) {
        if !ALT.is_match(m.as_str()) {
            c.warn("img-no-alt", Some(rel), Some(lines.at(m.start())), "An <img> has no alt text.");
        }
    }
}

fn is_year(n: &str) -> bool {
    n.len() == 4 && n.parse::<u32>().is_ok_and(|y| (1800..=2100).contains(&y))
}

// ---------- output ----------

/// Text from the dashboard (ids, file names, messages that quote them) with control and
/// direction-override characters shown as `\u{..}`, so a terminal cannot be told to hide or fake a line.
fn tame(s: &str) -> String {
    s.chars().map(|ch| if ch.is_control() || matches!(ch, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { format!("\\u{{{:04x}}}", ch as u32) } else { ch.to_string() }).collect()
}

impl Report {
    /// A report for a folder that could not be checked at all (exit code 2).
    pub fn unreadable(folder: &Path, message: &str) -> Report {
        let findings = vec![Finding { level: Level::Error, rule: "not-a-folder", file: None, line: None, message: message.to_string() }];
        Report { folder: folder.display().to_string(), id: None, ok: false, errors: 1, warnings: 0, findings }
    }

    /// Plain lines for a person.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for f in &self.findings {
            let at = match (&f.file, f.line) {
                (Some(file), Some(line)) => format!("{}:{line}", tame(file)),
                (Some(file), None) => tame(file),
                _ => "-".to_string(),
            };
            let tag = match f.level {
                Level::Error => "error  ",
                Level::Warning => "warning",
            };
            out.push_str(&format!("{tag} {at}  {} [{}]\n", tame(&f.message), f.rule));
        }
        let name = tame(self.id.as_deref().unwrap_or(&self.folder));
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        if self.ok {
            out.push_str(&format!("{name}: passes ({} warning{}).\n", self.warnings, plural(self.warnings)));
        } else {
            out.push_str(&format!("{name}: {} error{}, {} warning{}. Fix the errors; the tab shows \"Draft\" until it passes.\n", self.errors, plural(self.errors), self.warnings, plural(self.warnings)));
        }
        out
    }
}
