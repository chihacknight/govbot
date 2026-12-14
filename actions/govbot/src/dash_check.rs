//! `govbot dash check <folder>`: is this dashboard fit to be listed?
//!
//! The rules are in `apps/desktop/DASHBOARDS.md` (the manifest, section 1; the checks, end of
//! section 3) and `apps/desktop/dashboards/GOVBOT_WAY.md`. The page itself is held by the
//! sandbox and its content-security policy; this check tells the author early and in plain
//! words. The code scans are heuristics (they read text, they do not run the page), so a clean
//! result means "nothing found", never "proven".

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The `govbot.js` every dashboard ships. A dashboard's copy must be this one, byte for byte.
pub const SHIPPED_SDK: &str = include_str!("../../../apps/desktop/dashboards/sdk/govbot.js");

const SDK_FILE: &str = "govbot.js";
const CSS_FILE: &str = "govbot.css";
const ID_PATTERN: &str = r"^[a-z0-9][a-z0-9-]{0,62}$";
const RESERVED_IDS: [&str; 2] = ["for-you", "explore"];
const KNOWN_KEYS: [&str; 10] = ["id", "name", "version", "author", "description", "icon", "entry", "bridge", "catalogs", "listens"];
const REQUIRED_KEYS: [&str; 7] = ["id", "name", "version", "description", "entry", "bridge", "catalogs"];
const LISTENS: [&str; 2] = ["location", "issues"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub level: Level,
    /// A short stable name for the rule, for scripts (`uses-fetch`, `uncited-number` ...).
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
        self.0.push(Finding { level, rule, file: file.map(String::from), line, message: message.into() });
    }
    fn error(&mut self, rule: &'static str, file: Option<&str>, line: Option<usize>, message: impl Into<String>) {
        self.add(Level::Error, rule, file, line, message);
    }
    fn warn(&mut self, rule: &'static str, file: Option<&str>, line: Option<usize>, message: impl Into<String>) {
        self.add(Level::Warning, rule, file, line, message);
    }
}

/// Catalog identifiers in a registry (`catalogs/data.json`, DCAT-US: `dataset[].identifier`).
pub fn registry_ids(registry: &Path) -> Result<BTreeSet<String>, String> {
    let text = std::fs::read_to_string(registry).map_err(|e| format!("cannot read the catalog registry {}: {e}", registry.display()))?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", registry.display()))?;
    let datasets = json.get("dataset").and_then(Value::as_array).ok_or_else(|| format!("{} has no \"dataset\" list", registry.display()))?;
    Ok(datasets.iter().filter_map(|d| d.get("identifier").and_then(Value::as_str)).map(String::from).collect())
}

/// Check one dashboard folder. `registry` is the list of catalog ids, or why it could not be read.
pub fn check(folder: &Path, registry: &Result<BTreeSet<String>, String>) -> Report {
    let mut c = Collector(Vec::new());
    let mut id = None;
    let files = list_files(folder, &mut c);
    let manifest = read_manifest(folder, &mut c);
    let mut declared: Vec<String> = Vec::new();
    let mut listens = false;
    let mut entry: Option<String> = None;

    if let Some(m) = &manifest {
        id = m.get("id").and_then(Value::as_str).map(String::from);
        check_manifest(m, folder, &files, registry, &mut c);
        declared = m.get("catalogs").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.get("id").and_then(Value::as_str)).map(String::from).collect()).unwrap_or_default();
        listens = m.get("listens").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
        entry = m.get("entry").and_then(Value::as_str).filter(|e| safe_relative(e)).map(String::from);
    }

    check_sdk(folder, entry.as_deref(), &files, &mut c);
    check_code(folder, &files, &declared, listens, &mut c);

    let errors = c.0.iter().filter(|f| f.level == Level::Error).count();
    let warnings = c.0.len() - errors;
    Report { folder: folder.display().to_string(), id, ok: errors == 0, errors, warnings, findings: c.0 }
}

// ---------- files ----------

/// Every file under the folder as a `/`-joined relative path, in order. A link inside the folder
/// is an error: it could point out of it.
fn list_files(folder: &Path, c: &mut Collector) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>, c: &mut Collector) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let rel = path.strip_prefix(base).unwrap_or(&path).components().map(|p| p.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                c.error("symlink", Some(&rel), None, "A link inside a dashboard folder is not allowed: it could point outside the folder. Copy the file instead.");
            } else if ft.is_dir() {
                walk(&path, base, out, c);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(folder, folder, &mut out, c);
    out
}

fn safe_relative(p: &str) -> bool {
    let b = p.as_bytes();
    !p.is_empty() && !p.starts_with('/') && !p.contains('\\') && !(b.len() >= 2 && b[1] == b':') && !p.split('/').any(|s| s == "..")
}

fn read_text(folder: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(folder.join(rel)).ok()
}

// ---------- manifest ----------

fn read_manifest(folder: &Path, c: &mut Collector) -> Option<Value> {
    let path = folder.join("dashboard.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        c.error("manifest-missing", Some("dashboard.json"), None, "dashboard.json is missing (or not readable text). Every dashboard folder starts with one: see apps/desktop/DASHBOARDS.md section 1.");
        return None;
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => Some(v),
        Ok(_) => {
            c.error("manifest-invalid", Some("dashboard.json"), None, "dashboard.json must be a JSON object ({ ... }).");
            None
        }
        Err(e) => {
            c.error("manifest-invalid", Some("dashboard.json"), Some(e.line()), format!("dashboard.json is not valid JSON: {e}."));
            None
        }
    }
}

fn check_manifest(m: &Value, folder: &Path, files: &[String], registry: &Result<BTreeSet<String>, String>, c: &mut Collector) {
    const F: Option<&str> = Some("dashboard.json");
    let obj = m.as_object().expect("checked by read_manifest");
    let mut bad = |c: &mut Collector, msg: String| c.error("manifest-invalid", F, None, msg);

    for k in REQUIRED_KEYS {
        if !obj.contains_key(k) {
            bad(c, format!("\"{k}\" is missing from dashboard.json."));
        }
    }
    for k in obj.keys() {
        if !KNOWN_KEYS.contains(&k.as_str()) {
            bad(c, format!("\"{k}\" is not a dashboard.json field. Allowed: {}.", KNOWN_KEYS.join(", ")));
        }
    }

    let text = |k: &str, max: usize, c: &mut Collector, bad: &mut dyn FnMut(&mut Collector, String)| {
        if let Some(v) = obj.get(k) {
            match v.as_str() {
                Some(s) if s.trim().is_empty() => bad(c, format!("\"{k}\" is empty.")),
                Some(s) if s.chars().count() > max => bad(c, format!("\"{k}\" is longer than {max} characters.")),
                Some(_) => {}
                None => bad(c, format!("\"{k}\" must be text.")),
            }
        }
    };
    text("name", 60, c, &mut bad);
    text("description", 200, c, &mut bad);
    if obj.contains_key("author") {
        text("author", 100, c, &mut bad);
    }

    let id_re = Regex::new(ID_PATTERN).expect("static pattern");
    if let Some(v) = obj.get("id") {
        match v.as_str() {
            Some(id) if !id_re.is_match(id) => bad(c, format!("id \"{id}\" must be lowercase letters, digits and dashes, starting with a letter or digit (at most 63 characters).")),
            Some(id) if RESERVED_IDS.contains(&id) => bad(c, format!("id \"{id}\" is reserved for a built-in dashboard. Pick another.")),
            Some(id) => {
                let name = folder.canonicalize().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
                if let Some(name) = name.filter(|n| n != id) {
                    bad(c, format!("id \"{id}\" must equal the folder name, but the folder is called \"{name}\"."));
                }
            }
            None => bad(c, "\"id\" must be text.".into()),
        }
    }
    if let Some(v) = obj.get("version") {
        let ok = v.as_str().is_some_and(|s| Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$").expect("static pattern").is_match(s));
        if !ok {
            bad(c, "\"version\" must look like 0.1.0.".into());
        }
    }
    if let Some(v) = obj.get("icon") {
        if !v.as_str().is_some_and(|s| Regex::new(r"^[a-z0-9][a-z0-9-]{0,30}$").expect("static pattern").is_match(s)) {
            bad(c, "\"icon\" must be the name of a built-in icon (lowercase letters, digits, dashes).".into());
        }
    }
    if let Some(v) = obj.get("bridge") {
        if v.as_u64() != Some(1) {
            bad(c, "\"bridge\" must be 1: this govbot speaks bridge 1 only.".into());
        }
    }
    if let Some(v) = obj.get("entry") {
        match v.as_str() {
            Some(e) if !safe_relative(e) => c.error("entry-unsafe", F, None, format!("entry \"{e}\" must be a path inside the folder: no \"..\", no leading \"/\", no backslash.")),
            Some(e) if !files.iter().any(|f| f == e) => c.error("entry-missing", F, None, format!("entry \"{e}\" is not a file in the folder.")),
            Some(_) => {}
            None => bad(c, "\"entry\" must be text.".into()),
        }
    }

    match obj.get("catalogs") {
        Some(Value::Array(items)) => {
            let mut seen = BTreeSet::new();
            for (i, it) in items.iter().enumerate() {
                let Some(cid) = it.get("id").and_then(Value::as_str) else {
                    bad(c, format!("catalogs[{i}] needs an \"id\" (text)."));
                    continue;
                };
                if !it.get("required").is_some_and(Value::is_boolean) {
                    bad(c, format!("catalogs[{i}] (\"{cid}\") needs \"required\": true or false."));
                }
                if it.as_object().is_some_and(|o| o.keys().any(|k| k != "id" && k != "required")) {
                    bad(c, format!("catalogs[{i}] (\"{cid}\") has a field other than \"id\" and \"required\"."));
                }
                if !id_re.is_match(cid) {
                    bad(c, format!("catalog id \"{cid}\" is not a valid identifier."));
                } else if !seen.insert(cid.to_string()) {
                    bad(c, format!("catalog \"{cid}\" is listed twice."));
                } else {
                    match registry {
                        Ok(known) if !known.contains(cid) => {
                            let list: Vec<&str> = known.iter().map(String::as_str).collect();
                            c.error("unknown-catalog", F, None, format!("catalog \"{cid}\" is not in the catalog registry. Known catalogs: {}.", if list.is_empty() { "none".into() } else { list.join(", ") }));
                        }
                        Ok(_) => {}
                        Err(why) => c.error("no-registry", F, None, format!("cannot check catalog \"{cid}\": {why}. Point --catalogs at catalogs/data.json.")),
                    }
                }
            }
        }
        Some(_) => bad(c, "\"catalogs\" must be a list.".into()),
        None => {}
    }

    if let Some(v) = obj.get("listens") {
        match v.as_array() {
            Some(a) => {
                let mut seen = BTreeSet::new();
                for x in a {
                    match x.as_str() {
                        Some(s) if LISTENS.contains(&s) => {
                            if !seen.insert(s) {
                                bad(c, format!("listens has \"{s}\" twice."));
                            }
                        }
                        _ => bad(c, format!("listens may hold only \"location\" and \"issues\" (found {x}).")),
                    }
                }
            }
            None => bad(c, "\"listens\" must be a list.".into()),
        }
    }
}

// ---------- govbot.js and govbot.css ----------

fn normalize(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end().to_string()
}

fn check_sdk(folder: &Path, entry: Option<&str>, files: &[String], c: &mut Collector) {
    match read_text(folder, SDK_FILE) {
        None => c.error("sdk-missing", Some(SDK_FILE), None, "govbot.js is missing. Copy it from apps/desktop/dashboards/sdk/ into the folder: every dashboard ships it."),
        Some(mine) if normalize(&mine) != normalize(SHIPPED_SDK) => c.error("sdk-changed", Some(SDK_FILE), None, "govbot.js is not the version this govbot ships. Do not edit it: copy it again from apps/desktop/dashboards/sdk/."),
        Some(_) => {}
    }
    let Some(entry) = entry else { return };
    let Some(html) = read_text(folder, entry) else { return };
    let base = entry.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let loads = |name: &str, tag: &Regex| tag.captures_iter(&html).any(|cap| resolve(base, &cap[1]).as_deref() == Some(name)) && files.iter().any(|f| f == name);
    let script = Regex::new(r#"(?is)<script\b[^>]*?\bsrc\s*=\s*["']([^"']+)["']"#).expect("static pattern");
    let link = Regex::new(r#"(?is)<link\b[^>]*?\bhref\s*=\s*["']([^"']+)["']"#).expect("static pattern");
    if !loads(SDK_FILE, &script) {
        c.error("sdk-not-loaded", Some(entry), None, format!("{entry} does not load govbot.js with <script src=\"govbot.js\">. Without it nothing reaches the host."));
    }
    if !loads(CSS_FILE, &link) {
        c.warn("css-not-loaded", Some(entry), None, format!("{entry} does not link govbot.css, so the dashboard will not look like Govbot (light and dark)."));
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

// ---------- code scans ----------

/// A text file the scans read, with comments blanked (line numbers stay the same).
struct Source {
    rel: String,
    kind: Kind,
    text: String,
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Html,
    Js,
    Css,
}

fn kind_of(rel: &str) -> Option<Kind> {
    match rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("html" | "htm" | "svg") => Some(Kind::Html),
        Some("js" | "mjs") => Some(Kind::Js),
        Some("css") => Some(Kind::Css),
        _ => None,
    }
}

/// Replace comment text with spaces, keeping newlines, so a note like "no fetch here" is not code.
fn blank_comments(text: &str, kind: Kind) -> String {
    let blank = |m: &regex::Match| m.as_str().chars().map(|ch| if ch == '\n' { '\n' } else { ' ' }).collect::<String>();
    let mut out = text.to_string();
    let mut res: Vec<&str> = vec![r"(?s)/\*.*?\*/"];
    if kind != Kind::Css {
        // A whole-line // note (in a script, inline or not).
        res.push(r"(?m)^\s*//.*$");
    }
    if kind == Kind::Html {
        res.push(r"(?s)<!--.*?-->");
    }
    for p in res {
        let re = Regex::new(p).expect("static pattern");
        out = re.replace_all(&out, |caps: &regex::Captures| blank(&caps.get(0).unwrap())).into_owned();
    }
    out
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].bytes().filter(|b| *b == b'\n').count() + 1
}

/// The text of `<script>` blocks without `src`, as (start offset, body), for an HTML file.
fn inline_scripts(html: &str) -> Vec<(usize, &str)> {
    let re = Regex::new(r"(?is)<script\b([^>]*)>(.*?)</script>").expect("static pattern");
    re.captures_iter(html).filter(|cap| !Regex::new(r"(?i)\bsrc\s*=").expect("static pattern").is_match(&cap[1])).map(|cap| (cap.get(2).unwrap().start(), cap.get(2).unwrap().as_str())).collect()
}

fn check_code(folder: &Path, files: &[String], declared: &[String], listens: bool, c: &mut Collector) {
    let mut sources = Vec::new();
    for rel in files {
        // govbot.js is checked byte for byte above; its own code is the bridge and must not be scanned.
        if rel == SDK_FILE {
            continue;
        }
        if let (Some(kind), Some(text)) = (kind_of(rel), read_text(folder, rel)) {
            sources.push(Source { rel: rel.clone(), kind, text: blank_comments(&text, kind_of(rel).unwrap()) });
        }
    }

    let banned: [(&str, Regex, &str); 7] = [
        ("uses-fetch", Regex::new(r"\bfetch\s*\(").unwrap(), "fetch()"),
        ("uses-network", Regex::new(r"\bXMLHttpRequest\b").unwrap(), "XMLHttpRequest"),
        ("uses-network", Regex::new(r"\bWebSocket\b").unwrap(), "WebSocket"),
        ("uses-network", Regex::new(r"\bEventSource\b").unwrap(), "EventSource"),
        ("uses-network", Regex::new(r"\bsendBeacon\b").unwrap(), "sendBeacon"),
        ("uses-network", Regex::new(r"\bimportScripts\s*\(").unwrap(), "importScripts"),
        ("raw-bridge", Regex::new(r"\bpostMessage\s*\(|\bwindow\.parent\b|\bparent\.postMessage\b").unwrap(), "postMessage or window.parent"),
    ];
    let remote = Regex::new(r#"(?i)https?://([a-z0-9.-]+)|(?:\b(?:src|href|action|poster)\s*=\s*|url\(\s*|@import\s+)["']?//[a-z0-9]"#).expect("static pattern");

    for s in &sources {
        for (rule, re, name) in &banned {
            if let Some(m) = re.find(&s.text) {
                let msg = if *rule == "raw-bridge" {
                    format!("{name}: never write bridge messages by hand. Use govbot.query, govbot.show and the others from govbot.js.")
                } else {
                    format!("{name}: a dashboard has no network. Read data with govbot.query from a declared catalog.")
                };
                c.error(rule, Some(&s.rel), Some(line_of(&s.text, m.start())), msg);
            }
        }
        for m in remote.captures_iter(&s.text) {
            let whole = m.get(0).unwrap();
            // An XML namespace (the SVG one) names a format; it is never requested.
            if m.get(1).is_some_and(|h| h.as_str().eq_ignore_ascii_case("www.w3.org")) {
                continue;
            }
            c.error("remote-url", Some(&s.rel), Some(line_of(&s.text, whole.start())), format!("{}: remote addresses are blocked. Put the file in the dashboard folder.", whole.as_str().trim()));
        }
    }

    let all_js: Vec<(String, String, usize)> = sources
        .iter()
        .flat_map(|s| match s.kind {
            Kind::Js => vec![(s.rel.clone(), s.text.clone(), 0)],
            Kind::Html => inline_scripts(&s.text).into_iter().map(|(at, body)| (s.rel.clone(), body.to_string(), at)).collect(),
            Kind::Css => vec![],
        })
        .collect();
    // Script bodies from HTML are slices of that file; remember the file text to give real line numbers.
    let file_text = |rel: &str| sources.iter().find(|s| s.rel == rel).map(|s| s.text.as_str()).unwrap_or("");

    let query_re = Regex::new(r#"\bgovbot\s*\.\s*query\s*\(\s*(?:["']([^"']*)["'])?"#).expect("static pattern");
    let any_query = all_js.iter().any(|(_, t, _)| query_re.is_match(t));
    let any_show = all_js.iter().any(|(_, t, _)| Regex::new(r"\bgovbot\s*\.\s*show\s*\(").unwrap().is_match(t));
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
            let rhs = &m[1];
            if numeric.is_match(rhs) {
                c.error("uncited-number", Some(rel), Some(base_line + line_of(js, m.get(0).unwrap().start())), format!("A number is written to the page by hand ({}). Use govbot.show(el, value, rows) so it carries its source.", rhs.trim()));
            }
        }
        for m in query_re.captures_iter(js) {
            match m.get(1) {
                Some(id) if !id.as_str().is_empty() && !declared.iter().any(|d| d == id.as_str()) => {
                    c.error("undeclared-catalog", Some(rel), Some(base_line + line_of(js, m.get(0).unwrap().start())), format!("govbot.query(\"{}\") but \"{}\" is not under \"catalogs\" in dashboard.json. The host would answer not-declared.", id.as_str(), id.as_str()));
                }
                _ => {}
            }
        }
        if !listens && wants_settings.is_match(js) {
            c.warn("settings-not-listened", Some(rel), None, "The dashboard asks for settings but dashboard.json has no \"listens\". The host will send nothing: add \"location\" or \"issues\".");
        }
    }

    for s in sources.iter().filter(|s| s.kind == Kind::Html) {
        check_html(s, c);
    }
}

fn check_html(s: &Source, c: &mut Collector) {
    // Visible text only: scripts, styles and the head are not on the page.
    let hide = Regex::new(r"(?is)<(script|style|head|title|svg)\b.*?</(?:script|style|head|title|svg)>").expect("static pattern");
    let blanked = hide.replace_all(&s.text, |caps: &regex::Captures| caps[0].chars().map(|ch| if ch == '\n' { '\n' } else { ' ' }).collect::<String>()).into_owned();

    // An element whose whole text is a bare number, written into the page by hand.
    let bare = Regex::new(r"(?s)>\s*([+-]?\$?[0-9][0-9,]*(?:\.[0-9]+)?%?)\s*<").expect("static pattern");
    for m in bare.captures_iter(&blanked) {
        let n = &m[1];
        if is_year(n) {
            continue;
        }
        c.error("uncited-number", Some(&s.rel), Some(line_of(&blanked, m.get(1).unwrap().start())), format!("The number {n} is written into the page. A number must be put on the page with govbot.show(el, value, rows) so it carries its source."));
    }

    // Numbers inside sentences: not always data, so this only asks.
    let tag = Regex::new(r"(?s)<[^>]*>").expect("static pattern");
    let text_only = tag.replace_all(&blanked, |caps: &regex::Captures| caps[0].chars().map(|ch| if ch == '\n' { '\n' } else { ' ' }).collect::<String>()).into_owned();
    let word_num = Regex::new(r"\b[0-9][0-9,]*(?:\.[0-9]+)?(?:st|nd|rd|th)?\b").expect("static pattern");
    for m in word_num.find_iter(&text_only) {
        let n = m.as_str();
        let ordinal = n.ends_with("st") || n.ends_with("nd") || n.ends_with("rd") || n.ends_with("th");
        if ordinal || is_year(n) {
            continue;
        }
        c.warn("number-in-text", Some(&s.rel), Some(line_of(&text_only, m.start())), format!("The number {n} is written in the text. If it comes from data, put it on the page with govbot.show so it has a source."));
    }

    if !Regex::new(r"(?i)<h1\b").unwrap().is_match(&blanked) {
        c.warn("no-heading", Some(&s.rel), None, "The page has no <h1>. Give it a real heading.");
    }
    let has_alt = Regex::new(r"(?i)\balt\s*=").expect("static pattern");
    for m in Regex::new(r"(?is)<img\b[^>]*>").unwrap().find_iter(&blanked) {
        if !has_alt.is_match(m.as_str()) {
            c.warn("img-no-alt", Some(&s.rel), Some(line_of(&blanked, m.start())), "An <img> has no alt text.");
        }
    }
}

fn is_year(n: &str) -> bool {
    n.len() == 4 && n.parse::<u32>().is_ok_and(|y| (1800..=2100).contains(&y))
}

// ---------- output ----------

impl Report {
    /// Plain lines for a person.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for f in &self.findings {
            let at = match (&f.file, f.line) {
                (Some(file), Some(line)) => format!("{file}:{line}"),
                (Some(file), None) => file.clone(),
                _ => "-".to_string(),
            };
            let tag = match f.level {
                Level::Error => "error  ",
                Level::Warning => "warning",
            };
            out.push_str(&format!("{tag} {at}  {} [{}]\n", f.message, f.rule));
        }
        let name = self.id.as_deref().unwrap_or(&self.folder);
        if self.ok {
            out.push_str(&format!("{name}: passes ({} warning{}).\n", self.warnings, if self.warnings == 1 { "" } else { "s" }));
        } else {
            out.push_str(&format!("{name}: {} error{}, {} warning{}. Fix the errors; the tab shows \"Draft\" until it passes.\n", self.errors, if self.errors == 1 { "" } else { "s" }, self.warnings, if self.warnings == 1 { "" } else { "s" }));
        }
        out
    }
}

/// Where the registry lives when `--catalogs` is not given.
pub fn default_registry() -> PathBuf {
    PathBuf::from("catalogs/data.json")
}
