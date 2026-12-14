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
/// Files that are never read as text (unless a page names them as a script or stylesheet).
const MEDIA: [&str; 19] = [
    "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "bmp", "woff", "woff2", "ttf", "otf", "eot", "mp3", "mp4", "webm", "ogg", "wav", "pdf",
];

/// Every `rule` a finding can carry. `schemas/govbot.dash.check.schema.json` lists the same ones.
pub const RULES: [&str; 27] = [
    "not-a-folder", "manifest-missing", "manifest-invalid", "entry-missing", "unknown-catalog", "no-registry", "sdk-missing",
    "sdk-changed", "sdk-not-loaded", "css-not-loaded", "symlink", "special-file", "unreadable", "too-big", "uses-fetch", "uses-network",
    "navigates", "raw-bridge", "remote-url", "uncited-number", "undeclared-catalog", "bad-type", "dynamic-catalog",
    "settings-not-listened", "number-in-text", "no-heading", "img-no-alt",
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

struct Collector(Vec<Finding>);

impl Collector {
    fn add(&mut self, level: Level, rule: &'static str, file: Option<&str>, line: Option<usize>, message: impl Into<String>) {
        debug_assert!(RULES.contains(&rule), "unlisted rule {rule}");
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
    rel.rsplit_once('.').is_some_and(|(_, e)| MEDIA.contains(&e.to_ascii_lowercase().as_str()))
}

/// The folder's files: path inside it (`/`-joined) to text, `None` for a file left unread.
struct Folder {
    files: BTreeMap<String, Option<String>>,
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

fn read_text(path: &Path, rel: &str, c: &mut Collector) -> Option<String> {
    let unreadable = |c: &mut Collector, e: std::io::Error| c.error("unreadable", Some(rel), None, format!("This file could not be read ({e}), so it could not be checked."));
    match std::fs::metadata(path) {
        Ok(m) if m.len() > MAX_SCANNED_BYTES => {
            c.error("too-big", Some(rel), None, format!("This file is over {} MiB, too large to check. A dashboard keeps its data in catalogs, not in files.", MAX_SCANNED_BYTES / 1024 / 1024));
            None
        }
        Ok(_) => match std::fs::read(path) {
            Ok(bytes) => Some(decode(&bytes)),
            Err(e) => {
                unreadable(c, e);
                None
            }
        },
        Err(e) => {
            unreadable(c, e);
            None
        }
    }
}

fn walk(dir: &Path, base: &Path, files: &mut BTreeMap<String, Option<String>>, c: &mut Collector) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let rel = path.strip_prefix(base).unwrap_or(&path).components().map(|p| p.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            c.error("symlink", Some(&rel), None, "A link inside a dashboard folder is not allowed: it could point outside the folder. Copy the file instead.");
            files.insert(rel, None);
        } else if ft.is_dir() {
            walk(&path, base, files, c);
        } else if !ft.is_file() {
            c.error("special-file", Some(&rel), None, "This is not a regular file (a pipe or a device). Remove it.");
            files.insert(rel, None);
        } else if media(&rel) {
            files.insert(rel, None); // read later only if a page names it as a script or stylesheet
        } else {
            let text = read_text(&path, &rel, c);
            files.insert(rel, text);
        }
    }
}

impl Folder {
    /// Walk the folder once. Links and special files are errors and are not followed; every file
    /// that is not known media is read (a file over the size limit is an error, not read).
    fn load(folder: &Path, c: &mut Collector) -> Folder {
        let mut files = BTreeMap::new();
        walk(folder, folder, &mut files, c);
        let mut f = Folder { files };
        // A page can name any file as its script or stylesheet; whatever its extension, read it.
        let named: BTreeSet<String> = f.files.iter().filter(|(rel, _)| kind_of(rel) == Kind::Html).filter_map(|(rel, t)| t.as_deref().map(|t| f.referenced(rel, t))).flatten().collect();
        for rel in named.into_iter().filter(|r| media(r)) {
            let text = read_text(&folder.join(&rel), &rel, c);
            f.files.insert(rel, text);
        }
        f
    }

    /// Files a page names with `<script src>` or `<link href>`, as paths from the folder root.
    fn referenced(&self, page: &str, html: &str) -> Vec<String> {
        let base = page.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let re = Regex::new(r#"(?is)<(?:script|link)\b[^>]*?\b(?:src|href)\s*=\s*["']([^"']+)["']"#).expect("static pattern");
        re.captures_iter(html).filter_map(|cap| resolve(base, &cap[1])).filter(|r| self.files.contains_key(r)).collect()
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
    if src.contains("://") || src.starts_with('/') {
        return None;
    }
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
    let mut c = Collector(Vec::new());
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
    check_code(&loaded, &declared, listens, registry, &mut c);

    let errors = c.0.iter().filter(|f| f.level == Level::Error).count();
    let warnings = c.0.len() - errors;
    Report { folder: folder.display().to_string(), id, ok: errors == 0, errors, warnings, findings: c.0 }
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
    let script = Regex::new(r#"(?is)<script\b[^>]*?\bsrc\s*=\s*["']([^"']+)["']"#).expect("static pattern");
    let link = Regex::new(r#"(?is)<link\b[^>]*?\bhref\s*=\s*["']([^"']+)["']"#).expect("static pattern");
    let base = entry.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let loads = |name: &str, tag: &Regex| tag.captures_iter(html).any(|cap| resolve(base, &cap[1]).as_deref() == Some(name)) && loaded.files.contains_key(name);
    if !loads(SDK_FILE, &script) {
        c.error("sdk-not-loaded", Some(entry), None, format!("{entry} does not load govbot.js with <script src=\"govbot.js\">. Without it nothing reaches the host."));
    }
    if !loads(CSS_FILE, &link) {
        c.warn("css-not-loaded", Some(entry), None, format!("{entry} does not link govbot.css, so the dashboard will not look like Govbot (light and dark)."));
    }
}

// ---------- code scans ----------

fn blank(s: &str) -> String {
    s.chars().map(|ch| if ch == '\n' { '\n' } else { ' ' }).collect()
}

/// Replace comment text with spaces, keeping newlines. Used only for the number checks, where a
/// note like "41 bills" in a comment is not on the page. Never used to look for banned names.
fn blank_comments(text: &str, kind: Kind) -> String {
    let mut res: Vec<&str> = vec![r"(?s)/\*.*?\*/"];
    if kind != Kind::Css {
        res.push(r"(?m)^\s*//.*$");
    }
    if kind == Kind::Html {
        res.push(r"(?s)<!--.*?-->");
    }
    let mut out = text.to_string();
    for p in res {
        out = Regex::new(p).expect("static pattern").replace_all(&out, |caps: &regex::Captures| blank(&caps[0])).into_owned();
    }
    out
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].bytes().filter(|b| *b == b'\n').count() + 1
}

/// The text of `<script>` blocks without `src`, as (start offset, body), for an HTML file.
fn inline_scripts(html: &str) -> Vec<(usize, &str)> {
    let re = Regex::new(r"(?is)<script\b([^>]*)>(.*?)</script>").expect("static pattern");
    let has_src = Regex::new(r"(?i)\bsrc\s*=").expect("static pattern");
    re.captures_iter(html).filter(|cap| !has_src.is_match(&cap[1])).map(|cap| (cap.get(2).unwrap().start(), cap.get(2).unwrap().as_str())).collect()
}

fn check_code(loaded: &Folder, declared: &[String], listens: bool, registry: &Result<Registry, String>, c: &mut Collector) {
    // govbot.js is compared byte for byte above; its own code is the bridge and must not be scanned.
    let sources: Vec<(&str, &str, Kind)> = loaded.files.iter().filter(|(rel, _)| rel.as_str() != SDK_FILE).filter_map(|(rel, t)| t.as_deref().map(|t| (rel.as_str(), t, kind_of(rel)))).collect();

    let banned: [(&str, Regex, &str); 11] = [
        ("uses-fetch", Regex::new(r"\bfetch\s*\(").unwrap(), "fetch()"),
        ("uses-network", Regex::new(r"\bXMLHttpRequest\b").unwrap(), "XMLHttpRequest"),
        ("uses-network", Regex::new(r"\bWebSocket\b").unwrap(), "WebSocket"),
        ("uses-network", Regex::new(r"\bEventSource\b").unwrap(), "EventSource"),
        ("uses-network", Regex::new(r"\bsendBeacon\b").unwrap(), "sendBeacon"),
        ("uses-network", Regex::new(r"\bimportScripts\b").unwrap(), "importScripts"),
        ("uses-network", Regex::new(r"\b(?:webkit)?RTCPeerConnection\b|\bRTCDataChannel\b|\bWebTransport\b").unwrap(), "WebRTC or WebTransport"),
        ("raw-bridge", Regex::new(r"\bpostMessage\b|\bwindow\s*\.\s*parent\b").unwrap(), "postMessage or window.parent"),
        ("navigates", Regex::new(r#"\b(?:window|document|self|globalThis|top|parent|frames)\s*\.\s*(?:location|open)\b|\b(?:top|parent)\s*\.\s*(?:document|frames)\b|http-equiv\s*=\s*["']?\s*refresh"#).unwrap(), "window.open, location, top or parent"),
        ("navigates", Regex::new(r"(?:^|[^.\w$])(?:open\s*\(|location\s*(?:\.\s*(?:href|assign|replace|reload)\b|=[^=]))").unwrap(), "location or open("),
        ("navigates", Regex::new(r"(?i)<meta\b[^>]*\brefresh\b").unwrap(), "a meta refresh"),
    ];
    let remote = Regex::new(r#"(?i)https?://([a-z0-9.-]+)|(?:\b(?:src|href|action|poster)\s*=\s*|url\(\s*|@import\s+)["']?//[a-z0-9]"#).expect("static pattern");
    let declaration = Regex::new(r"\b(?:var|let|const)\s*$").expect("static pattern");

    for (rel, text, _) in &sources {
        for (rule, re, name) in &banned {
            // A local variable that happens to be called `location` is not the page's location.
            let hit = re.find_iter(text).find(|m| !(*name == "location or open(" && declaration.is_match(&text[..m.start()])));
            let Some(m) = hit else { continue };
            let msg = match *rule {
                "raw-bridge" => format!("{name}: never write bridge messages by hand. Use govbot.query, govbot.show and the others from govbot.js."),
                "navigates" => format!("{name}: a dashboard must stay on its own page. It cannot open windows, change its address or refresh to another page."),
                _ => format!("{name}: a dashboard has no network. Read data with govbot.query from a declared catalog."),
            };
            // A match inside a comment or a string is reported too: telling them apart is what a hiding trick aims at.
            c.error(rule, Some(rel), Some(line_of(text, m.start())), format!("{msg} (Comments and text count too.)"));
        }
        for m in remote.captures_iter(text) {
            // An XML namespace (the SVG one) names a format; it is never requested.
            if m.get(1).is_some_and(|h| h.as_str().eq_ignore_ascii_case("www.w3.org")) {
                continue;
            }
            let whole = m.get(0).unwrap();
            c.error("remote-url", Some(rel), Some(line_of(text, whole.start())), format!("{}: remote addresses are blocked, even in a comment. Put the file in the dashboard folder.", whole.as_str().trim()));
        }
    }

    // Text with comments blanked, for the number checks (honesty, not security).
    let blanked: Vec<(&str, String, Kind)> = sources.iter().map(|(rel, t, k)| (*rel, blank_comments(t, *k), *k)).collect();
    let all_js: Vec<(&str, &str, usize)> = blanked
        .iter()
        .flat_map(|(rel, t, k)| match k {
            Kind::Js => vec![(*rel, t.as_str(), 0)],
            Kind::Html => inline_scripts(t).into_iter().map(|(at, body)| (*rel, body, at)).collect(),
            Kind::Css => vec![],
        })
        .collect();
    let file_text = |rel: &str| blanked.iter().find(|(r, _, _)| *r == rel).map(|(_, t, _)| t.as_str()).unwrap_or("");

    let query_re = Regex::new(r#"\bgovbot\s*\.\s*query\s*\(\s*(?:["']([^"']*)["'](?:\s*,\s*\{\s*type\s*:\s*["']([^"']*)["'])?)?"#).expect("static pattern");
    let show_re = Regex::new(r"\bgovbot\s*\.\s*show\s*\(").expect("static pattern");
    let any_query = all_js.iter().any(|(_, t, _)| query_re.is_match(t));
    let any_show = all_js.iter().any(|(_, t, _)| show_re.is_match(t));
    if any_query && !any_show {
        c.error("uncited-number", None, None, "The dashboard reads data with govbot.query but never calls govbot.show. Every number, row and chart point must go through govbot.show(el, value, rows) so it gets a source button.");
    }

    // A number written to the page by hand: the right-hand side is a count, a total or a format call.
    let assign = Regex::new(r"\.(?:textContent|innerText|innerHTML)\s*=\s*([^;\n]+)").expect("static pattern");
    let numeric = Regex::new(r"\.length\b|\.total\b|\btotal\b|\.count\b|\bcount\b|toLocaleString|toFixed|\bNumber\(|parseInt|parseFloat|\bMath\.|\.reduce\(|^\s*-?[0-9][0-9.,]*\s*$").expect("static pattern");
    let wants_settings = Regex::new(r#"\bgovbot\s*\.\s*settings\s*\(|\.on\(\s*["']settings["']"#).expect("static pattern");
    for (rel, js, at) in &all_js {
        let base_line = if *at == 0 { 0 } else { line_of(file_text(rel), *at) - 1 };
        for m in assign.captures_iter(js) {
            if numeric.is_match(&m[1]) {
                c.error("uncited-number", Some(rel), Some(base_line + line_of(js, m.get(0).unwrap().start())), format!("A number is written to the page by hand ({}). Use govbot.show(el, value, rows) so it carries its source.", m[1].trim()));
            }
        }
        for m in query_re.captures_iter(js) {
            let line = base_line + line_of(js, m.get(0).unwrap().start());
            let Some(cat) = m.get(1) else {
                c.warn("dynamic-catalog", Some(rel), Some(line), "govbot.query is given a catalog that is not a plain string, so this check cannot tell whether dashboard.json declares it. Use the catalog id as text.");
                continue;
            };
            let cat = cat.as_str();
            if !declared.iter().any(|d| d == cat) {
                c.error("undeclared-catalog", Some(rel), Some(line), format!("govbot.query(\"{cat}\") but \"{cat}\" is not under \"catalogs\" in dashboard.json. The host would answer not-declared."));
            } else if let (Some(ty), Ok(reg)) = (m.get(2), registry) {
                let known = reg.0.get(cat).filter(|t| !t.is_empty());
                if let Some(types) = known.filter(|t| !t.iter().any(|x| x == ty.as_str())) {
                    c.error("bad-type", Some(rel), Some(line), format!("catalog \"{cat}\" has no record type \"{}\". Its types: {}. The host would answer bad-type.", ty.as_str(), types.join(", ")));
                }
            }
        }
        if !listens && wants_settings.is_match(js) {
            c.warn("settings-not-listened", Some(rel), None, "The dashboard asks for settings but dashboard.json has no \"listens\". The host will send nothing: add \"location\" or \"issues\".");
        }
    }

    for (rel, text, kind) in &blanked {
        if *kind == Kind::Html {
            check_html(rel, text, c);
        }
    }
}

fn check_html(rel: &str, text: &str, c: &mut Collector) {
    // Visible text only: scripts, styles and the head are not on the page.
    let hide = Regex::new(r"(?is)<(script|style|head|title|svg)\b.*?</(?:script|style|head|title|svg)>").expect("static pattern");
    let page = hide.replace_all(text, |caps: &regex::Captures| blank(&caps[0])).into_owned();

    // An element whose whole text is a bare number, written into the page by hand.
    let bare = Regex::new(r"(?s)>\s*([+-]?\$?[0-9][0-9,]*(?:\.[0-9]+)?%?)\s*<").expect("static pattern");
    for m in bare.captures_iter(&page) {
        let n = &m[1];
        if is_year(n) {
            continue;
        }
        c.error("uncited-number", Some(rel), Some(line_of(&page, m.get(1).unwrap().start())), format!("The number {n} is written into the page. A number must be put on the page with govbot.show(el, value, rows) so it carries its source."));
    }

    // Numbers inside sentences: not always data, so this only asks.
    let tag = Regex::new(r"(?s)<[^>]*>").expect("static pattern");
    let entity = Regex::new(r"&#?[A-Za-z0-9]+;").expect("static pattern");
    let words = tag.replace_all(&page, |caps: &regex::Captures| blank(&caps[0])).into_owned();
    let words = entity.replace_all(&words, " ").into_owned();
    let number = Regex::new(r"\b[0-9][0-9,]*(?:\.[0-9]+)?(?:st|nd|rd|th)?\b").expect("static pattern");
    for m in number.find_iter(&words) {
        let n = m.as_str();
        if ["st", "nd", "rd", "th"].iter().any(|s| n.ends_with(s)) || is_year(n) {
            continue;
        }
        c.warn("number-in-text", Some(rel), Some(line_of(&words, m.start())), format!("The number {n} is written in the text. If it comes from data, put it on the page with govbot.show so it has a source."));
    }

    if !Regex::new(r"(?i)<h1\b").unwrap().is_match(&page) {
        c.warn("no-heading", Some(rel), None, "The page has no <h1>. Give it a real heading.");
    }
    let has_alt = Regex::new(r"(?i)\balt\s*=").expect("static pattern");
    for m in Regex::new(r"(?is)<img\b[^>]*>").unwrap().find_iter(&page) {
        if !has_alt.is_match(m.as_str()) {
            c.warn("img-no-alt", Some(rel), Some(line_of(&page, m.start())), "An <img> has no alt text.");
        }
    }
}

fn is_year(n: &str) -> bool {
    n.len() == 4 && n.parse::<u32>().is_ok_and(|y| (1800..=2100).contains(&y))
}

// ---------- output ----------

/// Text from the dashboard (ids, file names, messages that quote them) with control characters
/// shown as `\u{..}`, so a terminal cannot be told to hide or fake a line.
fn tame(s: &str) -> String {
    s.chars().map(|ch| if ch.is_control() { format!("\\u{{{:04x}}}", ch as u32) } else { ch.to_string() }).collect()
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
