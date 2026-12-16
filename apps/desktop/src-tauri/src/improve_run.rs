//! "Improve tagging", run by Claude Code in the background: when Claude Code is on this computer
//! and has Govbot connected, the Improve button starts `claude -p` headless instead of putting a
//! request on the clipboard. Its stream of events becomes plain progress lines in the window, and
//! it ends with a proposed definition the person can Apply or Discard.
//!
//! What Claude can do in this run, and nothing more:
//! - no built-in tools (`--tools ""`: no Bash, no file reading or editing, no web);
//! - only the govbot MCP server, started from our own config (`--strict-mcp-config`), and of its
//!   tools only the three tuning ones that read, in [`ALLOWED_TOOLS`] (`--permission-mode dontAsk` refuses
//!   everything else instead of asking; [`DENIED_TOOLS`] names the writing ones besides);
//! - an environment of its own (an allowlist, [`passed`]: no `GH_TOKEN` or web view token);
//! - no settings or hooks of the person's own (`--setting-sources ""`, `--restricted`), no
//!   session saved, and a working folder of its own (no CLAUDE.md or `.mcp.json` from the
//!   workspace). (`--safe-mode` would go further but also drops our MCP server.)
//!
//! It can't save. The definition the app offers is the one Claude last measured with its
//! judgements (read from the stream, so the numbers shown are the tool's, not the model's), and
//! the app writes it only on Apply, with `govbot issues --replace` (the same call the MCP
//! server's save_topic_definition makes), the measurement kept in the changelog as evidence.
//!
//! One run per issue and place: a second Improve while one runs shows the same run. Each run is a
//! job (jobs.rs), so it is in the "N running" menu and can be stopped there or with Stop; a stop
//! kills Claude Code's whole process group (its MCP server and the scoring it started).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};

use crate::host::Host;
use crate::jobs::{self, Spec};
use crate::{app_cli, command};

/// The govbot MCP tools the run may call: the tuning tools that read, score in memory and write
/// nothing (actions/mcp/src/tune.ts).
pub const ALLOWED_TOOLS: [&str; 3] = ["mcp__govbot__sample_topic_bills", "mcp__govbot__preview_topic_definition", "mcp__govbot__measure_topic_definition"];

/// Refused by name as well (a deny wins over any allow): every govbot tool that writes, and the
/// built-in tools that run code or reach the web, in case a later Claude Code adds them back.
pub const DENIED_TOOLS: [&str; 12] = [
    "mcp__govbot__save_topic_definition",
    "mcp__govbot__setup_workspace",
    "mcp__govbot__clone_government_data",
    "mcp__govbot__save_my_values",
    "mcp__govbot__tag_with_local_ai",
    "mcp__govbot__create_dashboard",
    "mcp__govbot__write_dashboard_file",
    "Bash",
    "Edit",
    "Write",
    "WebFetch",
    "WebSearch",
];

/// What Claude ends with: whether it recommends its last measured definition, and why in a few
/// plain sentences. The definition and the numbers come from the tool calls, not from here.
const OUTPUT_SCHEMA: &str = r#"{"type":"object","properties":{"recommend":{"type":"boolean","description":"true only if the last definition you measured with your judgements is better than the current one"},"summary":{"type":"string","description":"Two to four plain sentences for the person: what you changed and why, and what the numbers say"}},"required":["recommend","summary"],"additionalProperties":false}"#;

/// Stops a run that is still going after this long (a whole state scores in minutes).
const TIME_LIMIT: Duration = Duration::from_secs(45 * 60);

/// A spending stop, in US dollars: far above one run, so it only ends a run that went wrong.
const BUDGET_USD: &str = "5";

/// The model the run uses: judging bill titles doesn't need the largest one.
const MODEL: &str = "sonnet";

// ---------------------------------------------------------------------------
// The command line
// ---------------------------------------------------------------------------

/// The arguments after `claude`. The prompt goes on stdin (no length or quoting limits, and it
/// isn't shown in the process list).
pub fn claude_args(mcp_config: &str) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--model",
        MODEL,
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        mcp_config,
        "--permission-mode",
        "dontAsk",
        "--setting-sources",
        "",
        // Also no code-running built-ins even if a later default adds one, and no
        // bypassPermissions.
        "--restricted",
        "--no-session-persistence",
        "--disable-slash-commands",
        "--max-budget-usd",
        BUDGET_USD,
        "--json-schema",
        OUTPUT_SCHEMA,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.push("--allowedTools".into());
    a.push(ALLOWED_TOOLS.join(","));
    a.push("--disallowedTools".into());
    a.push(DENIED_TOOLS.join(","));
    a
}

/// The MCP config for the run: only govbot, on the folder the app is pointed at. The server and
/// CLI are the ones inside this app (else the installed ones), so the run reads the tools' output
/// in the shape this version expects.
fn mcp_config() -> String {
    let mcp = crate::bundled(&crate::exe("govbot-mcp")).unwrap_or_else(|_| crate::installed_mcp());
    let env = json!({ "GOVBOT_WORKSPACE": crate::workspace(), "GOVBOT_BIN": crate::app_cli() });
    json!({ "mcpServers": { crate::SERVER_NAME: { "command": mcp, "args": [], "env": env } } }).to_string()
}

/// Environment variables the run gets: an allowlist, so tokens in the app's own environment
/// (`GH_TOKEN`, the web view's `GOVBOT_WEB_TOKEN`, an FEC key if one were ever set there) never
/// reach Claude Code or the MCP server it starts. Kept: what finds the home folder, programs,
/// language and temp folders (Windows' too), proxies and certificates, and what Claude Code signs
/// in with (`ANTHROPIC_*`, its OAuth token and config folder, Bedrock / Vertex settings).
pub fn passed(name: &str) -> bool {
    const EXACT: [&str; 27] = [
        "HOME", "USER", "LOGNAME", "LANG", "LANGUAGE", "TZ", "TMPDIR", "TEMP", "TMP", "SHELL",
        "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "ALL_PROXY", "NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "SSL_CERT_DIR",
        "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA",
        "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN",
    ];
    const PREFIXES: [&str; 8] = ["LC_", "XDG_", "ANTHROPIC_", "CLAUDE_CODE_USE_", "AWS_", "GOOGLE_", "CLOUD_ML_", "VERTEX_"];
    let up = name.to_ascii_uppercase();
    EXACT.contains(&up.as_str()) || PREFIXES.iter().any(|p| up.starts_with(p))
}

/// The request. Only the issue's name, its label and the place go in: Claude reads the current
/// definition (and, for an issue of the person's own, their words) with sample_topic_bills.
pub fn prompt(slug: &str, label: &str, state: &str, state_name: &str) -> String {
    format!(
        "Improve how the \"{label}\" issue (topic name \"{slug}\") finds bills in {state_name} (jurisdiction \"{state}\"). \
You are running inside Govbot Desktop, in the background: nobody can answer questions, and you can't save anything. \
The person will see your proposal and decide.\n\
\n\
1. Call sample_topic_bills for this topic and jurisdiction. Judge each bill: is it about the topic? Note the false positives and the bills it misses.\n\
2. Propose a new definition (the full definition: description, include_keywords, exclude_keywords, threshold). Mostly change the keywords and exclude words. Check it with preview_topic_definition and revise it until you are happy with it.\n\
3. Call measure_topic_definition with it, judge every held-out bill it lists, then call it again with the same definition and your labels.\n\
4. If the numbers are worse, you may try one more definition the same way. The last definition you measure with labels is the one Govbot offers.\n\
5. Finish with the structured output: recommend true only if that last definition is better than the current one, and a summary of two to four plain sentences for the person (what changed and why, and what the numbers say; say these are your judgements).\n\
\n\
Scoring a whole state takes a few minutes: when a tool says it is still scoring, call it again with the same arguments. \
Keep your messages between steps to one short sentence each. An issue is about a topic, not a side: judge whether a bill is about it, never whether it is good or bad for it."
    )
}

// ---------------------------------------------------------------------------
// What the window sees
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Change {
    pub identifier: Option<String>,
    pub title: String,
    pub url: Option<String>,
    /// Matched by the current definition.
    pub now: bool,
    /// Matched by the proposed one.
    pub proposed: bool,
    /// Claude's judgement.
    pub about_topic: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Serialize, Debug)]
pub struct Proposal {
    /// The definition as Claude passed it to measure_topic_definition.
    pub definition: Value,
    /// The definition in use now (from sample_topic_bills), when it was read.
    pub current: Option<Value>,
    pub summary: String,
    /// Bills of the whole place matched now and with the proposal, of `bills`.
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub bills: Option<u64>,
    pub precision_before: Option<f64>,
    pub precision_after: Option<f64>,
    pub recall_before: Option<f64>,
    pub recall_after: Option<f64>,
    /// How many held-out bills Claude judged.
    pub judged: Option<u64>,
    /// The bills that change, a few of them (all are in the evidence).
    pub changes: Vec<Change>,
    pub changed: usize,
    /// The whole measurement, kept in the changelog on Apply.
    #[serde(skip)]
    pub evidence: Value,
}

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Failure {
    /// login | quota | budget | timeout | tools | claude | apply
    pub kind: String,
    pub message: String,
}

#[derive(Clone, Serialize, Debug)]
pub struct Line {
    pub at: u64,
    pub text: String,
}

/// One run, as the `improve` event and `improve_runs` give it.
#[derive(Clone, Serialize, Debug)]
pub struct Run {
    pub slug: String,
    pub state: String,
    pub label: String,
    pub job_id: String,
    /// running | proposal | no_change | failed | cancelled | applied
    pub status: String,
    pub lines: Vec<Line>,
    pub proposal: Option<Proposal>,
    /// Claude's summary when it found nothing better.
    pub summary: Option<String>,
    pub error: Option<Failure>,
    pub started: u64,
    pub ended: Option<u64>,
    pub cost_usd: Option<f64>,
    /// Every tool Claude asked for, in order (shown nowhere; for the log and tests).
    pub tools_used: Vec<String>,
    /// Goes up with every change, so the window keeps the newest of two copies.
    pub rev: u64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

static RUNS: Mutex<Vec<Run>> = Mutex::new(Vec::new());

fn runs() -> std::sync::MutexGuard<'static, Vec<Run>> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The one-run rule: claims the issue and place for a new run, or gives the run already going.
fn begin(slug: &str, state: &str, label: &str) -> Result<(), Run> {
    let mut r = runs();
    if let Some(live) = r.iter().find(|x| x.slug == slug && x.state == state && x.status == "running") {
        return Err(live.clone());
    }
    r.retain(|x| !(x.slug == slug && x.state == state));
    r.push(Run {
        slug: slug.into(),
        state: state.into(),
        label: label.into(),
        job_id: String::new(),
        status: "running".into(),
        lines: Vec::new(),
        proposal: None,
        summary: None,
        error: None,
        started: now_ms(),
        ended: None,
        cost_usd: None,
        tools_used: Vec::new(),
        rev: 0,
    });
    Ok(())
}

/// Changes a run and tells the window (and the web view).
fn update(host: Option<&Host>, slug: &str, state: &str, f: impl FnOnce(&mut Run)) -> Option<Run> {
    let snapshot = {
        let mut r = runs();
        let run = r.iter_mut().find(|x| x.slug == slug && x.state == state)?;
        f(run);
        run.rev += 1;
        run.clone()
    };
    if let Some(h) = host {
        let _ = h.emit("improve", &snapshot);
    }
    Some(snapshot)
}

// ---------------------------------------------------------------------------
// Reading Claude Code's stream
// ---------------------------------------------------------------------------

/// How a run ended, from its stream.
#[derive(Debug)]
pub enum Outcome {
    Proposal(Proposal),
    NoChange(String),
    Failed(Failure),
}

/// Turns stream-json events into progress lines and, at the end, an [`Outcome`].
pub struct Parser {
    label: String,
    state_name: String,
    /// Tool calls by id: (name, input).
    calls: Vec<(String, String, Value)>,
    pub tools_used: Vec<String>,
    /// Tools the init event says the session has.
    pub session_tools: Vec<String>,
    current: Option<Value>,
    before: Option<u64>,
    bills: Option<u64>,
    measured: Option<(Value, Value)>,
    structured: Option<Value>,
    result: Option<Value>,
    mcp_problem: Option<String>,
}

fn short(text: &str, max: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        one
    } else {
        format!("{}…", one.chars().take(max - 1).collect::<String>().trim_end())
    }
}

/// The JSON a govbot tool puts at the end of its text (after a blank line).
fn trailing_json(text: &str) -> Option<Value> {
    let mut from = text.len();
    while let Some(i) = text[..from].rfind("\n{").or_else(|| text[..from].rfind("\n[")) {
        if let Ok(v) = serde_json::from_str::<Value>(text[i + 1..].trim()) {
            return Some(v);
        }
        from = i;
    }
    None
}

fn tool_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn pct(v: Option<f64>) -> String {
    v.map(|x| format!("{}%", (x * 100.0).round() as i64)).unwrap_or_else(|| "n/a".into())
}

fn words(v: &Value, key: &str) -> Vec<String> {
    v[key].as_array().map(|a| a.iter().filter_map(|w| w.as_str().map(|s| s.to_lowercase())).collect()).unwrap_or_default()
}

/// "3 new keywords (tenant union, rent cap, …), 2 dropped, 1 new exclude word".
pub fn definition_change(current: Option<&Value>, proposed: &Value) -> String {
    let Some(cur) = current else {
        let (i, e) = (words(proposed, "include_keywords").len(), words(proposed, "exclude_keywords").len());
        return format!("{i} keyword{}, {e} exclude word{}", if i == 1 { "" } else { "s" }, if e == 1 { "" } else { "s" });
    };
    let diff = |key: &str| {
        let (a, b) = (words(cur, key), words(proposed, key));
        let added: Vec<String> = b.iter().filter(|w| !a.contains(w)).cloned().collect();
        let dropped = a.iter().filter(|w| !b.contains(w)).count();
        (added, dropped)
    };
    let (inc, inc_dropped) = diff("include_keywords");
    let (exc, exc_dropped) = diff("exclude_keywords");
    let mut parts = Vec::new();
    if !inc.is_empty() {
        let shown: Vec<&str> = inc.iter().take(3).map(String::as_str).collect();
        let more = if inc.len() > 3 { ", …" } else { "" };
        parts.push(format!("{} new keyword{} ({}{more})", inc.len(), if inc.len() == 1 { "" } else { "s" }, shown.join(", ")));
    }
    if inc_dropped > 0 {
        parts.push(format!("{inc_dropped} keyword{} dropped", if inc_dropped == 1 { "" } else { "s" }));
    }
    if !exc.is_empty() {
        parts.push(format!("{} new exclude word{}", exc.len(), if exc.len() == 1 { "" } else { "s" }));
    }
    if exc_dropped > 0 {
        parts.push(format!("{exc_dropped} exclude word{} dropped", if exc_dropped == 1 { "" } else { "s" }));
    }
    let th = (cur["threshold"].as_f64(), proposed["threshold"].as_f64());
    if let (Some(a), Some(b)) = th
        && (a - b).abs() > 1e-9
    {
        parts.push(format!("threshold {a} → {b}"));
    }
    if parts.is_empty() { "the same keywords".into() } else { parts.join(", ") }
}

fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Parser {
    pub fn new(label: &str, state_name: &str) -> Self {
        Parser {
            label: label.into(),
            state_name: state_name.into(),
            calls: Vec::new(),
            tools_used: Vec::new(),
            session_tools: Vec::new(),
            current: None,
            before: None,
            bills: None,
            measured: None,
            structured: None,
            result: None,
            mcp_problem: None,
        }
    }

    /// One line of the stream: gives the progress lines it makes (often none).
    pub fn feed(&mut self, raw: &str) -> Vec<String> {
        let Ok(ev) = serde_json::from_str::<Value>(raw.trim()) else { return vec![] };
        match ev["type"].as_str() {
            Some("system") if ev["subtype"] == "init" => self.init(&ev),
            // Claude Code's own stand-in messages ("Not logged in") repeat the result's error.
            Some("assistant") if ev["message"]["model"] == "<synthetic>" => vec![],
            Some("assistant") => ev["message"]["content"].as_array().into_iter().flatten().filter_map(|c| self.said(c)).collect(),
            Some("user") => ev["message"]["content"].as_array().into_iter().flatten().filter_map(|c| self.answered(c)).collect(),
            Some("result") => {
                if let Some(s) = ev.get("structured_output").filter(|s| s.is_object()) {
                    self.structured = Some(s.clone());
                }
                self.result = Some(ev);
                vec![]
            }
            _ => vec![],
        }
    }

    fn init(&mut self, ev: &Value) -> Vec<String> {
        self.session_tools = ev["tools"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        let govbot = ev["mcp_servers"].as_array().into_iter().flatten().find(|s| s["name"] == crate::SERVER_NAME);
        match govbot.and_then(|s| s["status"].as_str()) {
            Some("connected") => vec!["Claude Code started, with Govbot's tools.".into()],
            other => {
                let why = other.unwrap_or("missing");
                self.mcp_problem = Some(format!("Govbot's tools didn't start in Claude Code ({why})."));
                vec![format!("Govbot's tools didn't start in Claude Code ({why}).")]
            }
        }
    }

    fn call(&self, id: &str) -> Option<&(String, String, Value)> {
        self.calls.iter().find(|(i, _, _)| i == id)
    }

    /// An assistant message part: text, or a tool call.
    fn said(&mut self, c: &Value) -> Option<String> {
        match c["type"].as_str()? {
            "text" => {
                let t = c["text"].as_str()?.trim();
                // Its first paragraph: the prompt asks for one short sentence between steps.
                let first = t.split("\n\n").next().unwrap_or("").trim();
                (!first.is_empty()).then(|| short(first, 220))
            }
            "tool_use" => {
                let id = c["id"].as_str().unwrap_or("").to_string();
                let name = c["name"].as_str().unwrap_or("").to_string();
                let input = c["input"].clone();
                self.tools_used.push(name.clone());
                // The same call again after "still scoring": no new line, the wait line says it.
                let again = self.calls.last().is_some_and(|(_, n, i)| *n == name && *i == input);
                let line = match name.as_str() {
                    _ if again => String::new(),
                    "mcp__govbot__sample_topic_bills" => format!(
                        "Scoring every {} bill for {} with the definition in use now (a few minutes the first time).",
                        self.state_name, self.label
                    ),
                    "mcp__govbot__measure_topic_definition" if input["labels"].is_array() => format!(
                        "Checking Claude's judgements of {} bills it hadn't seen.",
                        input["labels"].as_array().map(|a| a.len()).unwrap_or(0)
                    ),
                    "mcp__govbot__preview_topic_definition" => format!(
                        "Trying a draft: {}.",
                        definition_change(self.current.as_ref(), &input["definition"])
                    ),
                    "mcp__govbot__measure_topic_definition" => format!(
                        "Measuring the new definition ({}) on bills Claude hasn't seen.",
                        definition_change(self.current.as_ref(), &input["definition"])
                    ),
                    "StructuredOutput" => {
                        self.structured = Some(input.clone());
                        "Writing up the proposal.".into()
                    }
                    other => format!("Claude asked for {other}, which this run doesn't allow."),
                };
                self.calls.push((id, name, input));
                (!line.is_empty()).then_some(line)
            }
            _ => None,
        }
    }

    /// A tool's answer.
    fn answered(&mut self, c: &Value) -> Option<String> {
        if c["type"] != "tool_result" {
            return None;
        }
        let (_, name, input) = self.call(c["tool_use_id"].as_str()?)?.clone();
        let text = tool_text(&c["content"]);
        if c["is_error"].as_bool().unwrap_or(false) {
            if !name.starts_with("mcp__govbot__") || text.contains("permission") || text.contains("denied") {
                return Some(format!("Blocked: Claude tried {name}, which this run doesn't allow."));
            }
            return Some(format!("A step failed: {}", short(text.lines().next().unwrap_or(""), 200)));
        }
        // "Still scoring 13252 il bills for housing (2m 10s so far). …": Claude calls again.
        if text.starts_with("Still scoring") {
            let re = Regex::new(r"\(([^)]*) so far\)").expect("pattern");
            return Some(match re.captures(&text) {
                Some(m) => format!("Still scoring ({} so far)…", &m[1]),
                None => "Still scoring…".into(),
            });
        }
        match name.as_str() {
            "mcp__govbot__preview_topic_definition" => {
                let re = Regex::new(r"Whole state: (\d+) now, (\d+) proposed").expect("pattern");
                let m = re.captures(&text)?;
                Some(format!("{} → {} bills with this draft.", count(m[1].parse().unwrap_or(0)), count(m[2].parse().unwrap_or(0))))
            }
            "mcp__govbot__sample_topic_bills" => {
                let re = Regex::new(r"(\d+) of (\d+) bills match now").expect("pattern");
                if let Some(m) = re.captures(&text) {
                    self.before = m[1].parse().ok();
                    self.bills = m[2].parse().ok();
                }
                if let Some(def) = trailing_json(&text).map(|v| v["topic"]["definition"].clone()).filter(|d| d.is_object()) {
                    self.current = Some(def);
                }
                match (self.before, self.bills) {
                    (Some(b), Some(n)) => Some(format!("{} matches {} of {} {} bills now. Claude is reading a sample.", self.label, count(b), count(n), self.state_name)),
                    _ => Some("Claude is reading a sample.".into()),
                }
            }
            "mcp__govbot__measure_topic_definition" if input["labels"].is_array() => {
                let result = trailing_json(&text).filter(|v| v["current"].is_object())?;
                let line = format!(
                    "Precision {} → {}, recall {} → {} on {} bills Claude judged; {} change.",
                    pct(result["current"]["precision"].as_f64()),
                    pct(result["proposed"]["precision"].as_f64()),
                    pct(result["current"]["recall"].as_f64()),
                    pct(result["proposed"]["recall"].as_f64()),
                    result["judged"].as_u64().unwrap_or(0),
                    result["changes"].as_array().map(|a| a.len()).unwrap_or(0),
                );
                self.measured = Some((input["definition"].clone(), result));
                Some(line)
            }
            "mcp__govbot__measure_topic_definition" => {
                let re = Regex::new(r"Whole state: (\d+) bills match now; (\d+) would match").expect("pattern");
                let judge = trailing_json(&text).and_then(|v| v.as_array().map(|a| a.len())).unwrap_or(0);
                Some(match re.captures(&text) {
                    Some(m) => format!(
                        "{} → {} bills with the new definition. Claude is judging {judge} bills it hadn't seen.",
                        count(m[1].parse().unwrap_or(0)),
                        count(m[2].parse().unwrap_or(0))
                    ),
                    None => format!("Claude is judging {judge} bills it hadn't seen."),
                })
            }
            _ => None,
        }
    }

    /// How the run ended. `stderr` is the end of Claude Code's error output.
    pub fn finish(&self, stderr: &str) -> Outcome {
        let Some(result) = &self.result else {
            if let Some(p) = &self.mcp_problem {
                return Outcome::Failed(Failure { kind: "tools".into(), message: p.clone() });
            }
            let tail = short(stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(""), 300);
            return Outcome::Failed(Failure {
                kind: "claude".into(),
                message: if tail.is_empty() { "Claude Code stopped before it finished.".into() } else { format!("Claude Code stopped before it finished: {tail}") },
            });
        };
        if result["is_error"].as_bool().unwrap_or(false) || result["subtype"].as_str().is_some_and(|s| s != "success") {
            return Outcome::Failed(classify(result));
        }
        let structured = self.structured.as_ref();
        let summary = structured.and_then(|s| s["summary"].as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let recommend = structured.and_then(|s| s["recommend"].as_bool());
        match (recommend, &self.measured) {
            (Some(true), Some((definition, m))) if definition["include_keywords"].as_array().is_some_and(|a| !a.is_empty()) => {
                let changes: Vec<Change> = m["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| Change {
                        identifier: c["identifier"].as_str().map(String::from),
                        title: c["title"].as_str().unwrap_or("").to_string(),
                        url: c["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")).map(String::from),
                        now: c["now"].as_bool().unwrap_or(false),
                        proposed: c["proposed"].as_bool().unwrap_or(false),
                        about_topic: c["about_topic"].as_bool().unwrap_or(false),
                        reason: c["reason"].as_str().map(String::from),
                    })
                    .collect();
                Outcome::Proposal(Proposal {
                    definition: definition.clone(),
                    current: self.current.clone(),
                    summary: summary.unwrap_or_default(),
                    before: m["whole_state"]["matched_now"].as_u64().or(self.before),
                    after: m["whole_state"]["matched_proposed"].as_u64(),
                    bills: m["whole_state"]["bills"].as_u64().or(self.bills),
                    precision_before: m["current"]["precision"].as_f64(),
                    precision_after: m["proposed"]["precision"].as_f64(),
                    recall_before: m["current"]["recall"].as_f64(),
                    recall_after: m["proposed"]["recall"].as_f64(),
                    judged: m["judged"].as_u64(),
                    changed: changes.len(),
                    changes: changes.into_iter().take(8).collect(),
                    evidence: m.clone(),
                })
            }
            (Some(true), _) => Outcome::Failed(Failure {
                kind: "claude".into(),
                message: "Claude didn't measure its new definition on bills it hadn't seen, so there's nothing to offer.".into(),
            }),
            (Some(false), _) => Outcome::NoChange(summary.unwrap_or_else(|| "Claude didn't find a better definition.".into())),
            (None, _) => Outcome::Failed(Failure { kind: "claude".into(), message: "Claude finished without a proposal.".into() }),
        }
    }
}

/// A failed `result` event, in words the person can act on.
pub fn classify(result: &Value) -> Failure {
    let text = result["result"].as_str().unwrap_or("").to_string();
    let api = result["api_error"].as_str().unwrap_or("");
    let lower = format!("{text} {api}").to_lowercase();
    let subtype = result["subtype"].as_str().unwrap_or("");
    let (kind, message) = if api == "no_credential" || lower.contains("not logged in") || lower.contains("/login") || lower.contains("invalid api key") {
        ("login", "Claude Code isn't signed in on this computer. Open Claude Code in a terminal, sign in, then try again.".to_string())
    } else if subtype == "error_max_budget_usd" || lower.contains("budget") {
        ("budget", "The run reached its spending limit and stopped.".to_string())
    } else if lower.contains("rate limit") || lower.contains("rate_limit") || lower.contains("usage limit") || lower.contains("quota") || lower.contains("overloaded") {
        ("quota", format!("Claude is out of usage for now. {}", short(&text, 200)).trim().to_string())
    } else if subtype == "error_max_turns" {
        ("claude", "Claude took too many steps and stopped.".to_string())
    } else {
        ("claude", if text.trim().is_empty() { format!("Claude Code stopped with an error ({subtype}).") } else { format!("Claude Code stopped: {}", short(&text, 300)) })
    };
    Failure { kind: kind.into(), message }
}

// ---------------------------------------------------------------------------
// Running it
// ---------------------------------------------------------------------------

/// Stops Claude Code and everything it started: its process group (it leads one of its own),
/// then the child itself.
fn kill_tree(child: &Arc<Mutex<Child>>) {
    let pid = child.lock().unwrap_or_else(|e| e.into_inner()).id();
    #[cfg(unix)]
    {
        let group = format!("-{pid}");
        let _ = command("kill").args(["-s", "TERM", "--", &group]).status();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(2) {
            if child.lock().unwrap_or_else(|e| e.into_inner()).try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = command("kill").args(["-s", "KILL", "--", &group]).status();
    }
    #[cfg(windows)]
    {
        let _ = command("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).status();
    }
    let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
}

/// `~/.govbot/run/improve`: the run's working folder, its MCP config and Apply's files. Only
/// this user may enter it (0700 on Mac and Linux).
fn run_dir() -> Result<PathBuf, String> {
    let dir = crate::home().join(".govbot").join("run").join("improve");
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(dir)
}

/// A new folder with a random name inside `parent`, made by this call (it fails if the name is
/// taken, so nobody can have put it, or a link, there first), 0700 on Mac and Linux.
fn fresh_dir(parent: &std::path::Path) -> Result<PathBuf, String> {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).map_err(|e| format!("No random numbers: {e}"))?;
    let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let dir = parent.join(format!("apply-{name}"));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Writes a file that must not exist yet (never through a link someone left), 0600 on Mac and Linux.
fn write_new(path: &std::path::Path, text: &str) -> Result<(), String> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("couldn't write {}: {e}", path.display()))
}

/// Claude Code processes of the runs going now, so quitting stops them (`stop_all`).
static LIVE: Mutex<Vec<jobs::Held>> = Mutex::new(Vec::new());

fn live() -> std::sync::MutexGuard<'static, Vec<jobs::Held>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Stops every run going now with everything it started: on quitting the app (`RunEvent::Exit`)
/// and when the headless server is stopped (Ctrl-C or SIGTERM). Each run leads a process group
/// of its own, so without this a quit would leave Claude Code spending with no time limit (the
/// limit is a thread of the app). All at once, so quitting waits at most about 2 seconds.
///
/// Windows: `taskkill /T` takes Claude Code's tree while Claude Code is still running, which it is
/// at quit time. Not covered: the app being killed outright (no Exit event), or a child whose
/// parent already died; a Job Object with kill-on-close would cover both, but needs Windows APIs
/// this app doesn't link yet and can't be built or tested from here.
pub fn stop_all() {
    let held: Vec<jobs::Held> = live().drain(..).collect();
    let stopping: Vec<_> = held.into_iter().map(|h| std::thread::spawn(move || kill_tree(&h))).collect();
    for t in stopping {
        let _ = t.join();
    }
}

/// The raw stream of the last run for this issue and place, for support (bill titles and
/// Claude's words; no keys: none go in).
fn log_file(slug: &str, state: &str) -> PathBuf {
    crate::home().join(".govbot").join("logs").join(format!("improve-{slug}-{state}.jsonl"))
}

fn work(ctx: &Arc<jobs::Ctx>, slug: &str, state: &str, label: &str) -> Result<String, String> {
    let host = ctx.app().cloned();
    let say = |text: String| {
        ctx.line(&text);
        update(host.as_ref(), slug, state, |r| r.lines.push(Line { at: now_ms(), text }));
    };
    let claude = crate::find_claude().ok_or("Claude Code isn't installed on this computer.")?;
    let state_name = crate::catalog_name(state);
    let dir = run_dir()?;
    // A file, not an argument: Windows' claude.cmd goes through cmd.exe, which mangles quotes.
    let config = dir.join("mcp.json");
    std::fs::write(&config, mcp_config()).map_err(|e| format!("couldn't write {}: {e}", config.display()))?;
    let mut c = command(&claude);
    c.args(claude_args(&config.to_string_lossy())).current_dir(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c.env_clear().env("PATH", crate::login_path());
    for (k, v) in std::env::vars_os() {
        if passed(&k.to_string_lossy()) {
            c.env(k, v);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = c.spawn().map_err(|e| format!("couldn't start Claude Code: {e}"))?;
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let held = jobs::hold(child);
    ctx.adopt(&held);
    live().push(held.clone());
    if let Some(mut s) = stdin.take() {
        let _ = s.write_all(prompt(slug, label, state, &state_name).as_bytes());
    }
    // The end of stderr, for a crash before any result.
    let err_tail = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_string(&mut text);
        }
        text.chars().rev().take(4000).collect::<Vec<_>>().into_iter().rev().collect::<String>()
    });
    // Stop on Stop (the jobs menu's or the panel's) or the time limit: the whole group.
    let finished = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (ctx, held, finished, timed_out) = (ctx.clone(), held.clone(), finished.clone(), timed_out.clone());
        std::thread::spawn(move || {
            let t = Instant::now();
            while !finished.load(Ordering::SeqCst) {
                let late = t.elapsed() > TIME_LIMIT;
                if ctx.cancelled() || late {
                    timed_out.store(late, Ordering::SeqCst);
                    kill_tree(&held);
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        })
    };

    ctx.step(1);
    let mut parser = Parser::new(label, &state_name);
    let mut log = std::fs::File::create(log_file(slug, state)).ok();
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if let Some(f) = log.as_mut() {
                let _ = writeln!(f, "{line}");
            }
            for text in parser.feed(&line) {
                say(text);
            }
            let used = parser.tools_used.clone();
            let step = match used.last().map(String::as_str) {
                Some("mcp__govbot__preview_topic_definition" | "mcp__govbot__measure_topic_definition") => 2,
                Some("StructuredOutput") => 3,
                Some(_) => 1,
                None => 1,
            };
            ctx.step(step);
            update(None, slug, state, |r| r.tools_used = used);
        }
    }
    let _ = jobs::wait_held(&held);
    finished.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    // Claude Code has exited (or was killed by the job's own cancel, which may beat the watcher):
    // stop whatever it started that is still running (the MCP server, a scoring run). They hold
    // its stderr open, so this also lets the stderr reader finish.
    kill_tree(&held);
    live().retain(|h| !Arc::ptr_eq(h, &held));
    ctx.release(&held);
    let stderr = err_tail.join().unwrap_or_default();
    let cost = parser.result.as_ref().and_then(|r| r["total_cost_usd"].as_f64());

    let outcome = if ctx.cancelled() && !timed_out.load(Ordering::SeqCst) {
        update(host.as_ref(), slug, state, |r| {
            r.status = "cancelled".into();
            r.ended = Some(now_ms());
            r.cost_usd = cost;
        });
        return Err("cancelled".into());
    } else if timed_out.load(Ordering::SeqCst) {
        Outcome::Failed(Failure { kind: "timeout".into(), message: format!("Claude Code was still working after {} minutes, so it was stopped.", TIME_LIMIT.as_secs() / 60) })
    } else {
        parser.finish(&stderr)
    };
    let (status, answer) = match &outcome {
        Outcome::Proposal(_) => ("proposal", Ok("A new definition is ready to review.".to_string())),
        Outcome::NoChange(_) => ("no_change", Ok("Claude didn't find a better definition.".to_string())),
        Outcome::Failed(f) => ("failed", Err(f.message.clone())),
    };
    update(host.as_ref(), slug, state, |r| {
        r.status = status.into();
        r.ended = Some(now_ms());
        r.cost_usd = cost;
        match outcome {
            Outcome::Proposal(p) => r.proposal = Some(p),
            Outcome::NoChange(s) => r.summary = Some(s),
            Outcome::Failed(f) => r.error = Some(f),
        }
    });
    answer
}

fn valid_label(label: &str) -> Result<(), String> {
    if !label.trim().is_empty() && label.chars().count() <= 60 && !label.chars().any(|c| c.is_control() || c == '"') {
        Ok(())
    } else {
        Err(format!("{label:?} isn't an issue label"))
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Whether the Improve button can run Claude Code here: it is installed and has this app's
/// Govbot set up (read from its config; no health check, so it answers at once).
#[tauri::command]
pub fn improve_available() -> bool {
    crate::find_claude().is_some() && crate::connect::claude_code_has_ours()
}

/// Every run since the app started (a reloaded window picks its panels up again).
#[tauri::command]
pub fn improve_runs() -> Vec<Run> {
    runs().clone()
}

/// Starts a run for this issue and place, or gives the one already going.
#[tauri::command]
pub fn improve_start(app: Host, slug: String, state: String, label: String) -> Result<Run, String> {
    crate::politicians::valid_tag(&slug)?;
    crate::valid_code(&state)?;
    valid_label(&label)?;
    if let Err(live) = begin(&slug, &state, &label) {
        return Ok(live);
    }
    let spec = Spec {
        kind: "improve",
        key: format!("improve:{slug}:{state}"),
        title: format!("Improving {label} in {}", crate::catalog_name(&state)),
        tab: "home",
        journey_id: None,
        steps: vec!["Starting Claude Code", "Reading a sample", "Trying a new definition", "Writing up the proposal"],
        retry: None,
    };
    let (s, st, l) = (slug.clone(), state.clone(), label.clone());
    let started = jobs::spawn(app.clone(), spec, move |ctx| work(ctx, &s, &st, &l));
    match started {
        Ok(id) => update(Some(&app), &slug, &state, |r| r.job_id = id).ok_or_else(|| "the run is gone".to_string()),
        Err(e) => {
            update(Some(&app), &slug, &state, |r| {
                r.status = "failed".into();
                r.error = Some(Failure { kind: "claude".into(), message: e.clone() });
            });
            Err(e)
        }
    }
}

/// Stop: cancels the run's job, which kills Claude Code and what it started.
#[tauri::command]
pub fn improve_cancel(id: String) {
    jobs::job_cancel(id);
}

/// Apply: writes the proposed definition with `govbot issues --replace`, the measurement kept in
/// the changelog (`govbot issues --undo` puts the old one back).
#[tauri::command]
pub async fn improve_apply(app: Host, slug: String, state: String) -> Result<Run, String> {
    crate::blocking(move || {
        crate::politicians::valid_tag(&slug)?;
        let proposal = runs()
            .iter()
            .find(|r| r.slug == slug && r.state == state && r.status == "proposal")
            .and_then(|r| r.proposal.clone())
            .ok_or("There's no proposal to apply.")?;
        let dir = fresh_dir(&run_dir()?)?;
        let def = dir.join("definition.json");
        let evidence = dir.join("evidence.json");
        let written = write_new(&def, &proposal.definition.to_string()).and_then(|_| write_new(&evidence, &proposal.evidence.to_string()));
        let out = written.and_then(|_| {
            let mut c = command(app_cli());
            c.args(["issues", "--replace", &slug, "--with"]).arg(&def).arg("--evidence").arg(&evidence).current_dir(crate::workspace());
            crate::run_output(c, "govbot issues --replace")
        });
        let _ = std::fs::remove_dir_all(&dir);
        match out {
            Ok(_) => update(Some(&app), &slug, &state, |r| {
                r.status = "applied".into();
                r.error = None;
            })
            .ok_or_else(|| "the run is gone".to_string()),
            Err(e) => {
                update(Some(&app), &slug, &state, |r| r.error = Some(Failure { kind: "apply".into(), message: e.clone() }));
                Err(e)
            }
        }
    })
    .await
}

/// Discard (or close a finished panel): forgets the run. Nothing was written.
#[tauri::command]
pub fn improve_discard(app: Host, slug: String, state: String) {
    let gone = {
        let mut r = runs();
        let i = r.iter().position(|x| x.slug == slug && x.state == state && x.status != "running");
        i.map(|i| r.remove(i))
    };
    if let Some(mut run) = gone {
        run.status = "discarded".into();
        run.proposal = None;
        let _ = app.emit("improve", &run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(p: &mut Parser, events: &[Value]) -> Vec<String> {
        events.iter().flat_map(|e| p.feed(&e.to_string())).collect()
    }

    fn use_tool(id: &str, name: &str, input: Value) -> Value {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } })
    }

    fn result_of(id: &str, text: &str) -> Value {
        json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": [{ "type": "text", "text": text }] }] } })
    }

    fn sample_text() -> String {
        let data = json!({ "topic": { "slug": "housing", "definition": { "description": "Housing", "include_keywords": ["rent", "tenant", "eviction"], "exclude_keywords": ["rental car"], "threshold": 0.72 } }, "sample": {} });
        format!("housing in il: 412 of 9120 bills match now. Below are train-side bills only.\n\nJudge each one.\n\n{}", serde_json::to_string_pretty(&data).unwrap())
    }

    fn proposed() -> Value {
        json!({ "description": "Housing", "include_keywords": ["rent", "tenant", "eviction", "landlord", "housing authority"], "exclude_keywords": ["rental car", "car rental"], "threshold": 0.72 })
    }

    fn measured_text() -> String {
        let r = json!({
            "judged": 40, "not_judged": [],
            "current": { "precision": 0.7, "recall": 0.8 }, "proposed": { "precision": 0.9, "recall": 0.85 },
            "changes": [{ "id": "x", "identifier": "HB 1", "title": "Rental car tax", "url": "https://ilga.gov/hb1", "now": true, "proposed": false, "about_topic": false, "reason": "cars" },
                        { "id": "y", "identifier": "SB 2", "title": "Landlord duties", "url": "javascript:alert(1)", "now": false, "proposed": true, "about_topic": true }],
            "fixed": 2, "broken": 0,
            "whole_state": { "bills": 9120, "matched_now": 412, "matched_proposed": 388 }
        });
        format!("On 40 held-out il bills:\n  now: ...\n\nShow the person this table.\n\n{}", serde_json::to_string_pretty(&r).unwrap())
    }

    fn whole_run() -> Vec<Value> {
        vec![
            json!({ "type": "system", "subtype": "init", "tools": ["mcp__govbot__sample_topic_bills", "StructuredOutput"], "mcp_servers": [{ "name": "govbot", "status": "connected" }] }),
            json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "I'll start by sampling.\n\nMore detail here." }] } }),
            use_tool("t0", "mcp__govbot__sample_topic_bills", json!({ "topic": "housing", "jurisdiction": "il" })),
            result_of("t0", "Still scoring 9120 il bills for housing (40s so far). A whole state can take several minutes.\nTell the person it is still scoring, then call sample_topic_bills again."),
            use_tool("t1", "mcp__govbot__sample_topic_bills", json!({ "topic": "housing", "jurisdiction": "il" })),
            result_of("t1", &sample_text()),
            use_tool("p1", "mcp__govbot__preview_topic_definition", json!({ "topic": "housing", "jurisdiction": "il", "definition": proposed() })),
            result_of("p1", "housing in il, on 4560 train-side bills: 200 match now, 190 with the proposal (+3 added, -13 dropped). Whole state: 412 now, 388 proposed.\n\n{}"),
            use_tool("t2", "mcp__govbot__measure_topic_definition", json!({ "topic": "housing", "jurisdiction": "il", "definition": proposed() })),
            result_of("t2", "Judge these 2 held-out il bills.\nWhole state: 412 bills match now; 388 would match with this definition (of 9120).\nJudge only...\n\n[\n {\"id\": \"x\"},\n {\"id\": \"y\"}\n]"),
            use_tool("t3", "mcp__govbot__measure_topic_definition", json!({ "topic": "housing", "jurisdiction": "il", "definition": proposed(), "labels": [{ "id": "x", "about_topic": false }, { "id": "y", "about_topic": true }] })),
            result_of("t3", &measured_text()),
            use_tool("t4", "StructuredOutput", json!({ "recommend": true, "summary": "Added landlord words." })),
            json!({ "type": "result", "subtype": "success", "is_error": false, "total_cost_usd": 0.42, "structured_output": { "recommend": true, "summary": "Added landlord words." } }),
        ]
    }

    #[test]
    fn a_whole_run_reads_as_plain_progress_and_ends_with_the_measured_proposal() {
        let mut p = Parser::new("Housing", "Illinois");
        let lines = feed_all(&mut p, &whole_run());
        assert_eq!(
            lines,
            vec![
                "Claude Code started, with Govbot's tools.",
                "I'll start by sampling.",
                "Scoring every Illinois bill for Housing with the definition in use now (a few minutes the first time).",
                "Still scoring (40s so far)…",
                "Housing matches 412 of 9,120 Illinois bills now. Claude is reading a sample.",
                "Trying a draft: 2 new keywords (landlord, housing authority), 1 new exclude word.",
                "412 → 388 bills with this draft.",
                "Measuring the new definition (2 new keywords (landlord, housing authority), 1 new exclude word) on bills Claude hasn't seen.",
                "412 → 388 bills with the new definition. Claude is judging 2 bills it hadn't seen.",
                "Checking Claude's judgements of 2 bills it hadn't seen.",
                "Precision 70% → 90%, recall 80% → 85% on 40 bills Claude judged; 2 change.",
                "Writing up the proposal.",
            ]
        );
        let Outcome::Proposal(pr) = p.finish("") else { panic!("expected a proposal") };
        assert_eq!(pr.definition, proposed());
        assert_eq!((pr.before, pr.after, pr.bills), (Some(412), Some(388), Some(9120)));
        assert_eq!((pr.precision_before, pr.precision_after), (Some(0.7), Some(0.9)));
        assert_eq!(pr.summary, "Added landlord words.");
        assert_eq!(pr.changes.len(), 2);
        assert_eq!(pr.changes[0].url.as_deref(), Some("https://ilga.gov/hb1"));
        assert_eq!(pr.changes[1].url, None, "only web links are kept");
        assert_eq!(pr.current.unwrap()["threshold"], 0.72);
        assert_eq!(p.tools_used.iter().filter(|t| t.starts_with("mcp__govbot__")).count(), 5);
    }

    #[test]
    fn the_offer_is_the_last_definition_measured_with_labels_not_what_claude_says() {
        let mut events = whole_run();
        // Claude's final words can't swap in another definition: only tool calls count.
        events.insert(12, json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Use keywords: anything." }] } }));
        let mut p = Parser::new("Housing", "Illinois");
        feed_all(&mut p, &events);
        let Outcome::Proposal(pr) = p.finish("") else { panic!() };
        assert_eq!(pr.definition, proposed());
    }

    #[test]
    fn no_better_definition_and_unmeasured_proposals_are_not_offered() {
        let mut p = Parser::new("Housing", "Illinois");
        let mut events = whole_run();
        events.truncate(6);
        events.push(json!({ "type": "result", "subtype": "success", "is_error": false, "structured_output": { "recommend": true, "summary": "Trust me." } }));
        feed_all(&mut p, &events);
        assert!(matches!(p.finish(""), Outcome::Failed(f) if f.message.contains("didn't measure")));

        let mut p = Parser::new("Housing", "Illinois");
        let mut events = whole_run();
        events.truncate(12);
        events.push(json!({ "type": "result", "subtype": "success", "is_error": false, "structured_output": { "recommend": false, "summary": "The current one is fine." } }));
        feed_all(&mut p, &events);
        assert!(matches!(p.finish(""), Outcome::NoChange(s) if s == "The current one is fine."));
    }

    #[test]
    fn failures_say_what_to_do() {
        let login = json!({ "type": "result", "subtype": "success", "is_error": true, "api_error": "no_credential", "result": "Not logged in · Please run /login" });
        let mut p = Parser::new("Housing", "Illinois");
        let said = json!({ "type": "assistant", "message": { "model": "<synthetic>", "content": [{ "type": "text", "text": "Not logged in · Please run /login" }] } });
        assert!(p.feed(&said.to_string()).is_empty(), "the stand-in message isn't shown twice");
        assert_eq!(classify(&login).kind, "login");
        let quota = json!({ "type": "result", "subtype": "success", "is_error": true, "result": "Claude AI usage limit reached|1765000000" });
        assert_eq!(classify(&quota).kind, "quota");
        let budget = json!({ "type": "result", "subtype": "error_max_budget_usd", "is_error": true, "result": "" });
        assert_eq!(classify(&budget).kind, "budget");
        // A crash before any result keeps the end of stderr.
        let p = Parser::new("Housing", "Illinois");
        assert!(matches!(p.finish("boom\nreal reason\n"), Outcome::Failed(f) if f.message.ends_with("real reason")));
        // Govbot's server not starting is named.
        let mut p = Parser::new("Housing", "Illinois");
        let lines = p.feed(&json!({ "type": "system", "subtype": "init", "tools": [], "mcp_servers": [{ "name": "govbot", "status": "failed" }] }).to_string());
        assert_eq!(lines, vec!["Govbot's tools didn't start in Claude Code (failed)."]);
        assert!(matches!(p.finish(""), Outcome::Failed(f) if f.kind == "tools"));
    }

    #[test]
    fn a_blocked_tool_is_said_plainly() {
        let mut p = Parser::new("Housing", "Illinois");
        let lines = feed_all(
            &mut p,
            &[
                use_tool("b1", "Bash", json!({ "command": "python3 x.py" })),
                json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "b1", "is_error": true, "content": "No such tool available: Bash" }] } }),
            ],
        );
        assert_eq!(lines, vec!["Claude asked for Bash, which this run doesn't allow.", "Blocked: Claude tried Bash, which this run doesn't allow."]);
    }

    #[test]
    fn the_command_line_allows_only_the_read_only_tuning_tools_and_never_asks() {
        let a = claude_args("{}");
        let after = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].clone()).unwrap_or_else(|| panic!("{flag} missing"));
        assert_eq!(after("--tools"), "", "no built-in tools");
        assert_eq!(after("--allowedTools"), "mcp__govbot__sample_topic_bills,mcp__govbot__preview_topic_definition,mcp__govbot__measure_topic_definition");
        assert_eq!(after("--permission-mode"), "dontAsk");
        assert_eq!(after("--setting-sources"), "");
        assert_eq!(after("--output-format"), "stream-json");
        assert!(a.contains(&"--strict-mcp-config".to_string()));
        assert!(a.contains(&"--restricted".to_string()));
        assert!(a.contains(&"--no-session-persistence".to_string()));
        let denied = after("--disallowedTools");
        for t in ["mcp__govbot__save_topic_definition", "Bash", "WebFetch", "Write", "Edit"] {
            assert!(denied.split(',').any(|d| d == t), "{t} must be denied");
        }
        assert!(!ALLOWED_TOOLS.iter().any(|t| DENIED_TOOLS.contains(t)));
        assert!(ALLOWED_TOOLS.iter().all(|t| !t.contains("save")));
        assert!(!a.contains(&"--dangerously-skip-permissions".to_string()));
    }

    #[test]
    fn the_prompt_carries_no_secrets_and_the_env_drops_them() {
        let p = prompt("housing", "Housing", "il", "Illinois");
        assert!(p.contains("topic name \"housing\"") && p.contains("Illinois (jurisdiction \"il\")"));
        assert!(p.contains("can't save"));
        assert!(!p.to_lowercase().contains("fec"));
        for name in ["GOVBOT_WEB_TOKEN", "FEC_API_KEY", "GOVBOT_FEC_KEY", "CLAUDECODE", "GH_TOKEN", "GITHUB_TOKEN", "OPENAI_API_KEY", "GOVBOT_WORKSPACE"] {
            assert!(!passed(name), "{name} must not reach Claude Code");
        }
        for name in ["HOME", "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "LC_ALL", "SystemRoot", "HTTPS_PROXY"] {
            assert!(passed(name), "{name}");
        }
    }

    #[test]
    fn one_run_per_issue_and_place() {
        assert!(begin("test-one-run", "il", "Housing").is_ok());
        let again = begin("test-one-run", "il", "Housing");
        assert!(matches!(again, Err(r) if r.status == "running"), "a second start gives the running one");
        assert!(begin("test-one-run", "usa", "Housing").is_ok(), "another place is another run");
        update(None, "test-one-run", "il", |r| r.status = "proposal".into());
        assert!(begin("test-one-run", "il", "Housing").is_ok(), "a finished run can be started again");
        assert_eq!(runs().iter().filter(|r| r.slug == "test-one-run" && r.state == "il").count(), 1, "and replaces the old one");
    }

    /// What a Stop left behind once: Claude Code killed, its MCP server and scoring still running and
    /// holding its stderr, so the run never ended. kill_tree takes the whole group.
    #[cfg(unix)]
    #[test]
    fn stopping_takes_what_claude_code_started_with_it() {
        use std::os::unix::process::CommandExt;
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "sleep 30 & sleep 30"]).stdout(Stdio::null()).stderr(Stdio::piped()).process_group(0);
        let mut child = c.spawn().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let held = jobs::hold(child);
        held.lock().unwrap().kill().unwrap();
        let _ = jobs::wait_held(&held);
        let t = Instant::now();
        let reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
        });
        kill_tree(&held);
        reader.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(10), "the background sleep was left running");
    }

    #[test]
    fn apply_files_go_in_a_new_private_folder_and_are_never_written_through_a_link() {
        let base = std::env::temp_dir().join(format!("govbot-improve-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let a = fresh_dir(&base).unwrap();
        let b = fresh_dir(&base).unwrap();
        assert_ne!(a, b, "a random name each time");
        let f = a.join("definition.json");
        write_new(&f, "{}").unwrap();
        assert!(write_new(&f, "{}").is_err(), "an existing file is not overwritten");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
            let target = base.join("victim");
            std::fs::write(&target, "keep").unwrap();
            std::os::unix::fs::symlink(&target, b.join("evidence.json")).unwrap();
            assert!(write_new(&b.join("evidence.json"), "x").is_err(), "a planted link is refused");
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Quitting stops a run that is going, with what it started.
    #[cfg(unix)]
    #[test]
    fn quitting_stops_every_run_going() {
        use std::os::unix::process::CommandExt;
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "sleep 30 & sleep 30"]).stdout(Stdio::null()).stderr(Stdio::piped()).process_group(0);
        let mut child = c.spawn().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let held = jobs::hold(child);
        live().push(held.clone());
        let t = Instant::now();
        let reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
        });
        stop_all();
        reader.join().unwrap();
        assert!(held.lock().unwrap().try_wait().unwrap().is_some(), "Claude Code itself is stopped");
        assert!(t.elapsed() < Duration::from_secs(10), "and what it started");
        assert!(!live().iter().any(|h| Arc::ptr_eq(h, &held)));
    }

    #[test]
    fn labels_are_checked() {
        assert!(valid_label("Housing").is_ok());
        assert!(valid_label("Renter \"protections\"").is_err());
        assert!(valid_label("a\nb").is_err());
        assert!(valid_label("").is_err());
    }

    #[test]
    fn definition_changes_read_plainly() {
        let cur = json!({ "include_keywords": ["rent", "tenant"], "exclude_keywords": [], "threshold": 0.72 });
        let new = json!({ "include_keywords": ["rent"], "exclude_keywords": ["car"], "threshold": 0.7 });
        assert_eq!(definition_change(Some(&cur), &new), "1 keyword dropped, 1 new exclude word, threshold 0.72 → 0.7");
        assert_eq!(definition_change(None, &new), "1 keyword, 1 exclude word");
        assert_eq!(count(1234567), "1,234,567");
    }
}
