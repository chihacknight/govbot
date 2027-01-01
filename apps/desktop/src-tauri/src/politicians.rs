//! "My Politicians": the commands behind the tab of that name.
//!
//! - `locate_address`: the one network call the tab can make, and only when the person
//!   asks: `govbot locate --dry-run`, which sends the address (on stdin, never an
//!   argument) once to the U.S. Census geocoder and prints only the district ids. Nothing
//!   is written: the window keeps the district numbers, never the address.
//! - `my_audit`: `govbot audit` for the saved districts and issues, read from this computer
//!   (schemas/govbot.audit.schema.json). Its answer, the chamber rankings' and a finished
//!   `my_tag` are kept per stamp of their inputs (`audit_cache.rs`): a page load with nothing
//!   changed answers at once and runs no job; `kept_only` asks for the kept answer alone ("" when
//!   the inputs changed), so the window can show it without a progress list.
//! - `my_tag`: finds a jurisdiction's bills on the person's issues, all on this computer:
//!   `govbot issues --add` writes the built-in definitions of the chosen chips into the
//!   workspace's govbot.yml (idempotent), then `govbot logs ... | govbot tag` (the CLI skips what it has scored)
//!   scores every bill with the local model. Its lines stream as "govbot-progress" events
//!   for `tag:<code>`. A few minutes for a big state. Issues of the person's own are
//!   defined first from their words (`govbot issues --define`).
//! - `my_cancel`: stops running `my_tag` work and any chamber audit (Change, Forget me), which then answer "stopped".
//! - `my_chamber_audit` / `my_chamber_cancel`: one chamber's members on the person's issues, for ranking; and stopping it.
//! - `my_issues`: only the definitions step, for a visit to check whether the built-in
//!   definitions changed (`presets`) and the bills need scoring again.
//! - `my_forget`: Forget me's part in govbot.yml: `govbot issues --remove` for the topics this
//!   tab added (never ones that were there before). Answers carry `ours`, the topics a call
//!   added, so the window can remember them across restarts.

use crate::catalogs::{EXPLORE, FOR_YOU};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use crate::host::Host;

use super::{app_cli, blocking, command, data_dir, run_output, valid_code, workspace, Progress};
use crate::audit_cache::{self, Inputs, Paths};
use crate::jobs::{self, Retry, Spec};

/// A district as the roster writes it: "12", "12A", "at-large", "14th Suffolk". It goes to the
/// CLI as `--lower=<d>`, one argument, so only a leading "-" or a control character is refused.
fn valid_district(d: &str) -> Result<(), String> {
    if !d.is_empty() && d.chars().count() <= 40 && !d.starts_with('-') && !d.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(format!("{d:?} isn't a district"))
    }
}

/// A tag name as the window makes it (`issueTag` in mine.ts): lower case, digits and "-".
pub(crate) fn valid_tag(t: &str) -> Result<(), String> {
    if !t.is_empty() && t.len() <= 40 && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !t.starts_with('-') {
        Ok(())
    } else {
        Err(format!("{t:?} isn't an issue name"))
    }
}

pub(crate) fn audit_args(state: &str, lower: &str, upper: &str, cd: &str, ward: &str, tags: &[String]) -> Result<Vec<String>, String> {
    if state.len() != 2 {
        return Err(format!("{state:?} isn't a state"));
    }
    valid_code(state)?;
    if tags.is_empty() {
        return Err("choose at least one issue".into());
    }
    for t in tags {
        valid_tag(t)?;
    }
    let mut args = vec!["audit".to_string(), format!("--state={state}")];
    // A chamber the state doesn't have (Nebraska's one house, DC's council) is left out.
    for (flag, d) in [("lower", lower), ("upper", upper), ("cd", cd)] {
        if !d.is_empty() {
            valid_district(d)?;
            args.push(format!("--{flag}={d}"));
        }
    }
    // A Chicago ward: its alderperson is audited from the City Council's own records.
    if !ward.is_empty() {
        if ward.len() > 2 || !ward.bytes().all(|b| b.is_ascii_digit()) || ward == "0" {
            return Err(format!("{ward:?} isn't a ward number"));
        }
        args.push(format!("--ward={ward}"));
    }
    args.push(format!("--tags={}", tags.join(",")));
    args.push(format!("--govbot-dir={}", data_dir().display()));
    Ok(args)
}

/// The chambers `govbot audit --chamber` can read whole.
const CHAMBERS: &[&str] = &["lower", "upper", "us_house", "us_senate"];

/// `govbot audit` for every seated member of one chamber (the scorecard ranks the person's
/// politicians against them).
pub(crate) fn chamber_audit_args(state: &str, chamber: &str, tags: &[String]) -> Result<Vec<String>, String> {
    if state.len() != 2 {
        return Err(format!("{state:?} isn't a state"));
    }
    valid_code(state)?;
    if !CHAMBERS.contains(&chamber) {
        return Err(format!("{chamber:?} isn't a chamber"));
    }
    if tags.is_empty() {
        return Err("choose at least one issue".into());
    }
    for t in tags {
        valid_tag(t)?;
    }
    Ok(vec![
        "audit".to_string(),
        format!("--state={state}"),
        format!("--chamber={chamber}"),
        format!("--tags={}", tags.join(",")),
        format!("--govbot-dir={}", data_dir().display()),
    ])
}

/// For You's (and, for tagging, Explore's) reads go through the catalogs' gate: the tab's
/// manifest names the place's catalog (`catalogs::catalog_of`).
fn gate(tabs: &[&str], code: &str) -> Result<(), String> {
    crate::catalogs::reads_code(tabs, code)
}

/// Every member of a chamber on the person's issues: `govbot audit --chamber`'s JSON, for
/// ranking. Slow on a big chamber (a minute or so), so Home shows the cards first.
#[tauri::command]
pub async fn my_chamber_audit(app: Host, state: String, chamber: String, tags: Vec<String>, journey_id: Option<String>, kept_only: Option<bool>) -> Result<String, String> {
    blocking(move || gate(&[FOR_YOU], &state).and_then(|()| chamber_job(&app, &state, &chamber, &tags, journey_id, kept_only.unwrap_or(false)))).await
}

pub(crate) fn chamber_job(app: &Host, state: &str, chamber: &str, tags: &[String], journey: Option<String>, kept_only: bool) -> Result<String, String> {
    let args = chamber_audit_args(state, chamber, tags)?;
    // A U.S. chamber reads Congress's bills and tag files; a state one the state's.
    let codes = [if chamber.starts_with("us_") { "usa" } else { state }];
    let inputs = Inputs { ask: args.clone(), codes: &codes, tags, tag_places: Some(&codes), executives: false };
    let paths = Paths::app();
    audit_cache::through(&inputs, &paths, kept_only, || {
        let spec = Spec {
            kind: "chamber_audit",
            key: format!("chamber:{state}:{chamber}|{}", tags.join(",")),
            title: format!("Ranking the {}", chamber_name(state, chamber)),
            tab: "home",
            journey_id: journey.clone(),
            steps: vec!["Reading bills on your issues", "Counting roll calls"],
            retry: None,
        };
        jobs::run(app, spec, |ctx| {
            audit_cache::count(&inputs, &paths, || {
                let text = run_audit(ctx, &args, "govbot audit --chamber")?;
                let full: Value = serde_json::from_str(&text).map_err(|e| format!("reading govbot audit: {e}"))?;
                Ok(for_ranking(full).to_string())
            })
        })
    })
}

fn chamber_name(state: &str, chamber: &str) -> String {
    match chamber {
        "us_house" => "U.S. House".into(),
        "us_senate" => "U.S. Senate".into(),
        "lower" => format!("{} House", super::catalog_name(state)),
        _ => format!("{} Senate", super::catalog_name(state)),
    }
}

/// Stops a running `my_chamber_audit` (the issues or the data changed, or Forget me); it
/// answers "stopped".
#[tauri::command]
pub fn my_chamber_cancel() {
    jobs::cancel_kinds(&["chamber_audit"]);
}

/// A chamber's look trimmed to what ranking reads: each member, their attendance counts, and
/// for each vote and bill only the answer or role and the issues it is on. The full look is
/// tens of megabytes (every cited item); this is a small part of it.
fn for_ranking(mut v: Value) -> Value {
    let item = |x: &Value, keep: &str| {
        serde_json::json!({ keep: x[keep], "bill": { "identifier": x["bill"]["identifier"], "title": "", "tags": x["bill"]["tags"] } })
    };
    if let Some(people) = v.get_mut("politicians").and_then(Value::as_array_mut) {
        for p in people.iter_mut() {
            let votes: Vec<Value> = p["votes"].as_array().map(|a| a.iter().map(|x| item(x, "vote")).collect()).unwrap_or_default();
            let sponsored: Vec<Value> = p["sponsored"].as_array().map(|a| a.iter().map(|x| item(x, "role")).collect()).unwrap_or_default();
            let mut attendance = p["attendance"].clone();
            if let Some(o) = attendance.as_object_mut() {
                o.remove("missed_votes");
            }
            *p = serde_json::json!({
                "politician": p["politician"], "votes": votes, "sponsored": sponsored, "attendance": attendance,
                "missed": p["missed"], "by_tag": {}, "notes": [],
            });
        }
    }
    v["feed"] = serde_json::json!([]);
    v
}

/// What the person's politicians did on their issues: `govbot audit`'s JSON. A job: the same
/// look asked for twice at once is one run.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn my_audit(app: Host, state: String, lower: String, upper: String, cd: String, ward: Option<String>, tags: Vec<String>, journey_id: Option<String>, kept_only: Option<bool>) -> Result<String, String> {
    blocking(move || {
        let ward = ward.unwrap_or_default();
        gate(&[FOR_YOU], &state)?;
        if !cd.is_empty() {
            gate(&[FOR_YOU], "usa")?;
        }
        if !ward.is_empty() {
            gate(&[FOR_YOU], "chi")?;
        }
        audit_job(&app, &state, &lower, &upper, &cd, &ward, &tags, journey_id, kept_only.unwrap_or(false))
    })
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn audit_job(app: &Host, state: &str, lower: &str, upper: &str, cd: &str, ward: &str, tags: &[String], journey: Option<String>, kept_only: bool) -> Result<String, String> {
    let args = audit_args(state, lower, upper, cd, ward, tags)?;
    // The state's bills, and Congress's and the council's (a senator, the President, an
    // alderperson are read from those even without a district asked for).
    let codes = [state, "usa", "chi"];
    let inputs = Inputs { ask: args.clone(), codes: &codes, tags, tag_places: None, executives: true };
    let paths = Paths::app();
    audit_cache::through(&inputs, &paths, kept_only, || {
        let spec = Spec {
            kind: "audit",
            key: format!("audit:{state}|{lower}|{upper}|{cd}|{ward}|{}", tags.join(",")),
            title: "Auditing your politicians".into(),
            tab: "home",
            journey_id: journey.clone(),
            steps: vec!["Reading bills on your issues", "Counting roll calls"],
            retry: None, // its answer goes back to the caller: the window re-asks and attaches by key
        };
        jobs::run(app, spec, |ctx| audit_cache::count(&inputs, &paths, || run_audit(ctx, &args, "govbot audit")))
    })
}

/// `govbot audit`'s stdout, while its stderr lines (its progress) go to the job. Killed when the
/// job is cancelled, which answers "stopped".
fn run_audit(ctx: &Arc<jobs::Ctx>, args: &[String], what: &str) -> Result<String, String> {
    let mut c = command(app_cli()); // govbot-contract: audit
    c.args(args).current_dir(workspace()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("{what}: {e}"))?;
    let (Some(mut out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{what} gave no output"));
    };
    // Read both while it runs (a chamber's answer is tens of megabytes).
    let out = std::thread::spawn(move || {
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut out, &mut v).map(|_| v)
    });
    let ctx2 = ctx.clone();
    let err = std::thread::spawn(move || {
        let mut all = String::new();
        for piece in super::progress_pieces(BufReader::new(err)) {
            ctx2.line(&piece);
            all.push_str(&piece);
            all.push('\n');
        }
        all
    });
    let held = jobs::hold(child);
    ctx.adopt(&held);
    let status = jobs::wait_held(&held);
    ctx.release(&held);
    let (out, err) = (out.join().unwrap_or_else(|_| Ok(Vec::new())), err.join().unwrap_or_default());
    if ctx.cancelled() {
        return Err("cancelled".into());
    }
    if !status.map_err(|e| format!("{what}: {e}"))?.success() {
        return Err(format!("{what} failed: {}", super::explain_cli_error(&error_lines(&err))));
    }
    String::from_utf8(out.map_err(|e| format!("{what}: {e}"))?).map_err(|e| format!("{what}: {e}"))
}

/// A progress line from the CLI ("Counting roll calls: 4000/12809 bills (31%)"): what it says
/// went on, not what went wrong.
fn is_progress(line: &str) -> bool {
    let Some((_, rest)) = line.trim().rsplit_once(": ") else { return false };
    let count = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == ',');
    rest.ends_with("%)") && rest.split_whitespace().next().and_then(|nm| nm.split_once('/')).is_some_and(|(n, m)| count(n) && count(m))
}

/// What went wrong, from a failed run's stderr: its last lines, without the progress lines.
fn error_lines(err: &str) -> String {
    let lines: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty() && !is_progress(l)).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

/// Keywords from someone's own words when the CLI can't derive any: the words of three
/// letters or more that say something, lower case ("Rent" gives "rent"). One keyword is enough
/// to file a bill under the issue, so "and" or "the" would file nearly every bill: None when
/// nothing is left, and the person is asked for a few more words.
fn fallback_keywords(words: &str) -> Option<String> {
    const SKIP: &[&str] = &[
        "and", "the", "for", "are", "but", "not", "you", "all", "any", "can", "her", "his", "its", "our", "out", "own", "who", "why", "how", "too", "was", "has", "had",
        "with", "from", "this", "that", "they", "them", "their", "what", "when", "more", "less", "about", "into", "over", "than", "then", "also", "just", "very", "my", "your",
        "bill", "bills", "law", "laws", "state", "issue", "issues", "stuff", "things", "people", "new",
        // Words that fill bill titles ("Protecting ... Act"): the CLI's own derivation skips them too
        // (actions/govbot/src/issues.rs GENERIC), so all-generic words are "too general", not keywords.
        "protect", "protects", "protecting", "protection", "protections", "control", "affordable", "support", "supporting", "improve", "improving", "reform", "rights", "right",
        "neighborhood", "neighborhoods", "community", "public", "safety", "funding", "funds", "access", "policy", "policies", "program", "programs", "services", "prevent", "prevention",
        "ensure", "ensuring", "reduce", "increase", "expand", "better", "lower", "higher", "price", "prices", "cost", "costs",
    ];
    let mut out: Vec<String> = Vec::new();
    for w in words.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase) {
        if w.chars().count() >= 3 && !SKIP.contains(&w.as_str()) && !out.contains(&w) {
            out.push(w);
        }
    }
    (!out.is_empty()).then(|| out.join(","))
}

/// What someone typed for an issue of their own: one short line of plain text.
fn own_words(words: &str) -> Result<&str, String> {
    let words = words.trim();
    if words.is_empty() || words.chars().count() > 200 || words.chars().any(char::is_control) {
        return Err("describe your issue in one short line".into());
    }
    Ok(words)
}

/// The person's issues into the workspace's govbot.yml: issues of their own are defined from
/// their words (a topic already there is left alone), then the chips' built-in definitions are
/// added, or refreshed when they still hold an older built-in. Answers `govbot issues --add`'s
/// `{added, updated, existing, unknown, presets}`; `presets` changes when the built-ins do.
fn define_issues(tags: &[String], own: &HashMap<String, String>, started: u64) -> Result<Value, String> {
    // One at a time with Forget me, and not at all once it was asked for: what a stopped call
    // would add after the removal would stay behind.
    let _defining = DEFINING.lock().unwrap_or_else(|e| e.into_inner());
    if CANCELS.load(Ordering::SeqCst) != started {
        return Err("cancelled".into());
    }
    let mut ours = Vec::new();
    let result = define_into(tags, own, &mut ours);
    remember(&ours);
    let mut answer = result?;
    if let Some(o) = answer.as_object_mut() {
        o.insert("ours".into(), ours.into());
    }
    Ok(answer)
}

fn define_into(tags: &[String], own: &HashMap<String, String>, ours: &mut Vec<String>) -> Result<Value, String> {
    if tags.is_empty() {
        return Err("choose at least one issue".into());
    }
    for t in tags {
        valid_tag(t)?;
    }
    // Issues of one's own are defined from the person's words first (a topic already in
    // govbot.yml is left alone), then the chips' built-in definitions are added.
    for (t, words) in own {
        let words = own_words(words)?;
        valid_tag(t)?;
        let define = |keywords: Option<String>| {
            let mut c = command(app_cli());
            c.args(["issues", &format!("--define={t}"), &format!("--description={words}")]).current_dir(workspace());
            if let Some(k) = keywords {
                c.arg(format!("--keywords={k}"));
            }
            run_output(c, "govbot issues --define")
        };
        // Short words ("rent", "bus") give the CLI nothing to derive keywords from; then the
        // person's own words are the keywords.
        let defined = match define(None) {
            Ok(out) => out,
            Err(e) if e.contains("--keywords") => {
                let more = || format!("Govbot couldn't make an issue of {words:?}: try a few more words");
                define(Some(fallback_keywords(words).ok_or_else(more)?)).map_err(|_| more())?
            }
            Err(e) => return Err(e),
        };
        // `added` is false when govbot.yml already had that topic: then it isn't ours to remove.
        if serde_json::from_str::<Value>(&defined).ok().and_then(|v| v["added"].as_bool()) == Some(true) {
            ours.push(t.clone());
        }
    }
    let mut add = command(app_cli());
    add.arg("issues").arg(format!("--add={}", tags.join(","))).current_dir(workspace());
    let answer: Value = serde_json::from_str(&run_output(add, "govbot issues")?).map_err(|e| format!("reading govbot issues: {e}"))?;
    ours.extend(added_by(&answer));
    Ok(answer)
}

/// The topics `govbot issues --add` put in (not the ones refreshed or already there).
fn added_by(answer: &Value) -> Vec<String> {
    answer["added"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
}

// Topics this run of the app added to govbot.yml, for Forget me even before the window saved them.
static OURS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static DEFINING: Mutex<()> = Mutex::new(());

fn remember(slugs: &[String]) {
    let mut o = OURS.lock().unwrap_or_else(|e| e.into_inner());
    for s in slugs {
        if !o.contains(s) {
            o.push(s.clone());
        }
    }
}

/// What to remove: the window's saved list and this run's, once each, valid names only.
fn to_remove(saved: &[String], session: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for s in saved.iter().chain(session) {
        valid_tag(s)?;
        if !out.contains(s) {
            out.push(s.clone());
        }
    }
    Ok(out)
}

/// Forget me: take the topics this tab added out of govbot.yml (`govbot issues --remove`).
/// `saved` is the window's list from earlier runs. The tag files made for them stay.
/// Answers `{removed, missing}`. Call `my_cancel` first.
#[tauri::command]
pub async fn my_forget(saved: Vec<String>) -> Result<String, String> {
    blocking(move || {
        // The kept looks and rankings hold the person's districts and issues: they go too.
        audit_cache::clear(&Paths::app());
        let _defining = DEFINING.lock().unwrap_or_else(|e| e.into_inner());
        let mut session = OURS.lock().unwrap_or_else(|e| e.into_inner());
        let slugs = to_remove(&saved, &session)?;
        if slugs.is_empty() {
            return Ok(r#"{"removed":[],"missing":[]}"#.to_string());
        }
        let mut c = command(app_cli());
        c.arg("issues").arg(format!("--remove={}", slugs.join(","))).current_dir(workspace());
        let out = run_output(c, "govbot issues --remove")?;
        session.clear();
        Ok(out)
    })
    .await
}

/// `started`: CANCELS when the command was called, so a cancel at any point stops it.
/// `defined` runs once the definitions are in govbot.yml, just before the bills are read.
fn tag_inner(ctx: &Arc<jobs::Ctx>, code: &str, tags: &[String], own: &HashMap<String, String>, started: u64, defined: impl FnOnce()) -> Result<Value, String> {
    valid_code(code)?;
    let stopped = || CANCELS.load(Ordering::SeqCst) != started || ctx.cancelled();
    let added = define_issues(tags, own, started)?;
    defined();
    if stopped() {
        return Err("cancelled".into());
    }

    let mut logs = command(app_cli());
    logs.args(["logs", "--join=bill", "--filter=none", "--limit=none"])
        .arg(format!("--repos={code}"))
        .arg(format!("--govbot-dir={}", data_dir().display()))
        .current_dir(workspace())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut logs = logs.spawn().map_err(|e| format!("govbot logs: {e}"))?;
    let Some(bills) = logs.stdout.take() else {
        let _ = logs.kill();
        let _ = logs.wait();
        return Err("govbot logs gave no output".into());
    };
    let mut tag = command(app_cli());
    tag.args(["tag"])
        .current_dir(workspace())
        .stdin(Stdio::from(bills))
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut tag = match tag.spawn() {
        Ok(t) => t,
        Err(e) => {
            let _ = logs.kill();
            let _ = logs.wait();
            return Err(format!("govbot tag: {e}"));
        }
    };
    let err = tag.stderr.take();
    let (logs, tag) = (hold(logs), hold(tag));
    ctx.adopt(&logs);
    ctx.adopt(&tag);
    // A cancel between the check above and `hold` found nothing to kill.
    if stopped() {
        for h in [&tag, &logs] {
            let _ = h.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
    let mut last = Vec::new();
    if let Some(err) = err {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if let Some(app) = ctx.app() {
                let _ = app.emit("govbot-progress", Progress { code: format!("tag:{code}"), line: line.clone() });
            }
            ctx.line(&line);
            last.push(line);
            if last.len() > 20 {
                last.remove(0);
            }
        }
    }
    let tagged = wait_held(&tag);
    let listed = wait_held(&logs);
    release(&tag);
    release(&logs);
    ctx.release(&tag);
    ctx.release(&logs);
    if stopped() {
        return Err("cancelled".into());
    }
    // tag first: when it stops early, logs fails only because nothing reads its output.
    if !tagged.map_err(|e| format!("govbot tag: {e}"))?.success() {
        return Err(format!("scoring the bills failed: {}", last.join(" ").trim()));
    }
    if !listed.map_err(|e| format!("govbot logs: {e}"))?.success() {
        return Err("reading the downloaded bills failed (govbot logs)".into());
    }
    Ok(added)
}

/// The fingerprint of each chosen issue's definition as it is in govbot.yml now (`govbot issues
/// --show`): a topic Claude tuned changes it, which the built-in `presets` fingerprint can't see.
/// Chamber rankings are kept per these, so a re-scored topic never reuses an older ranking.
#[tauri::command]
pub async fn my_definitions(tags: Vec<String>) -> Result<String, String> {
    blocking(move || {
        let mut out = serde_json::Map::new();
        for t in &tags {
            valid_tag(t)?;
            let mut c = command(app_cli());
            c.args(["issues", "--show", t]).current_dir(workspace()); // govbot-contract: issues
            // A topic not defined here yet has no fingerprint (the ranking waits for its scoring anyway).
            let fp = run_output(c, "govbot issues --show").ok().and_then(|o| serde_json::from_str::<Value>(&o).ok()).and_then(|v| v["fingerprint"].as_str().map(String::from));
            out.insert(t.clone(), fp.map_or(Value::Null, Value::String));
        }
        Ok(Value::Object(out).to_string())
    })
    .await
}

/// Bring the workspace's definitions of the person's issues up to date, without scoring
/// anything (quick). Desktop compares `presets` and `updated` with what the bills were last
/// scored for, and scores them again when the definitions changed.
#[tauri::command]
pub async fn my_issues(tags: Vec<String>, own: HashMap<String, String>) -> Result<String, String> {
    let started = CANCELS.load(Ordering::SeqCst);
    blocking(move || define_issues(&tags, &own, started).map(|v| v.to_string())).await
}

/// Find a jurisdiction's bills on the person's issues (see the module notes). Returns
/// `govbot issues --add`'s answer: `{added, existing, unknown}`.
#[tauri::command]
pub async fn my_tag(app: Host, code: String, tags: Vec<String>, own: HashMap<String, String>, journey_id: Option<String>) -> Result<String, String> {
    blocking(move || gate(&[FOR_YOU, EXPLORE], &code).and_then(|()| tag_job(&app, &code, &tags, &own, journey_id))).await
}

pub(crate) fn tag_job(app: &Host, code: &str, tags: &[String], own: &HashMap<String, String>, journey: Option<String>) -> Result<String, String> {
    let started = CANCELS.load(Ordering::SeqCst);
    let key = format!("tag:{code}|{}|{}", tags.join(","), {
        // Two different issues of their own words are different work.
        let mut o: Vec<_> = own.iter().filter(|(k, _)| tags.contains(k)).map(|(k, v)| format!("{k}={v}")).collect();
        o.sort();
        o.join(";")
    });
    let codes = [code];
    let inputs = Inputs { ask: vec![key.clone()], codes: &codes, tags, tag_places: Some(&codes), executives: false };
    let paths = Paths::app();
    // Found already for these same bills, definitions and model: only the definitions step runs
    // (quick; it answers what the window keeps), nothing is scored again and no job shows. A run
    // for the same work already going is attached to below instead.
    if !jobs::is_running(&key)
        && let Ok(added) = define_issues(tags, own, started)
        && audit_cache::is_current(&inputs, &paths)
    {
        return Ok(added.to_string());
    }
    let spec = Spec {
        kind: "tag",
        key,
        title: match code {
            "chi" => "Finding Chicago council matters on your issues".into(),
            "usa" => "Finding your bills in Congress".into(),
            _ => format!("Finding your bills in {}", super::catalog_name(code)),
        },
        tab: "home",
        journey_id: journey,
        steps: vec!["Finding your bills"],
        retry: Some(Retry::Tag { code: code.into(), tags: tags.to_vec(), own: own.clone() }),
    };
    jobs::run(app, spec, |ctx| {
        // What the scoring reads, once the definitions are written and before it starts.
        let mut before = String::new();
        let added = tag_inner(ctx, code, tags, own, started, || before = audit_cache::input_stamp(&inputs, &paths))?;
        // The tag files as this run left them, if nothing it read changed meanwhile (a pull of the
        // same repo while scoring): the next ask with nothing changed skips the scoring.
        audit_cache::mark_current(&inputs, &paths, &before);
        Ok(added.to_string())
    })
}

// The `logs | tag` children of running `my_tag` calls, so `my_cancel` can stop them when the
// person changes their setup or asks to be forgotten.
type Held = Arc<Mutex<Child>>;
static RUNNING: Mutex<Vec<Held>> = Mutex::new(Vec::new());
static CANCELS: AtomicU64 = AtomicU64::new(0);

fn running() -> std::sync::MutexGuard<'static, Vec<Held>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}
fn hold(c: Child) -> Held {
    let h = Arc::new(Mutex::new(c));
    running().push(h.clone());
    h
}
fn release(h: &Held) {
    running().retain(|x| !Arc::ptr_eq(x, h));
}
/// Waits without keeping the child locked, so `my_cancel` can kill it meanwhile.
fn wait_held(h: &Held) -> std::io::Result<ExitStatus> {
    loop {
        if let Some(status) = h.lock().unwrap_or_else(|e| e.into_inner()).try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Stops every running `my_tag` (its `logs` and `tag`); they answer "stopped".
#[tauri::command]
pub fn my_cancel() {
    jobs::cancel_kinds(&["tag", "audit", "chamber_audit"]);
    CANCELS.fetch_add(1, Ordering::SeqCst);
    for h in running().iter() {
        let _ = h.lock().unwrap_or_else(|e| e.into_inner()).kill();
    }
}

/// What `govbot locate` exits with when the address isn't found, or Census can't be reached.
fn locate_problem(code: Option<i32>, stderr: &str) -> String {
    match code {
        Some(3) => "The Census geocoder didn't find that address. Check the street and ZIP code, or pick your districts instead.".into(),
        Some(4) => "Couldn't reach the Census geocoder. Check your connection, or pick your districts instead.".into(),
        _ => format!("The address lookup failed: {}", stderr.trim()),
    }
}

fn locate_inner(address: &str) -> Result<String, String> {
    let address = address.trim();
    if address.is_empty() || address.len() > 300 || address.contains('\n') {
        return Err("Type one address on one line.".into());
    }
    let mut c = command(app_cli());
    c.args(["locate", "--dry-run"])
        .current_dir(workspace())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("govbot: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{address}").map_err(|e| format!("govbot: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("govbot: {e}"))?;
    if out.status.success() {
        String::from_utf8(out.stdout).map_err(|e| format!("reading the districts: {e}"))
    } else {
        Err(locate_problem(out.status.code(), &String::from_utf8_lossy(&out.stderr)))
    }
}

/// The districts for an address: `govbot locate`'s JSON (`{state, divisions: [{ocd, kind}]}`).
#[tauri::command]
pub async fn locate_address(address: String) -> Result<String, String> {
    blocking(move || locate_inner(&address)).await
}

/// The Chicago ward for a point (from `locate_address`), looked up on this computer from the
/// ward boundaries in the data folder: `govbot reps --point-stdin` (the point goes in on
/// stdin, not on the command line). Answers `{ward, near_line, note}`: ward "" when there is
/// none; `note` says when the ward map isn't on this computer. The point is not kept.
#[tauri::command]
pub async fn locate_ward(state: String, lower: String, upper: String, cd: String, lat: f64, lon: f64) -> Result<String, String> {
    blocking(move || {
        if state != "il" {
            return Ok(r#"{"ward":"","near_line":false,"note":""}"#.to_string());
        }
        gate(&[FOR_YOU], "chi")?;
        if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 || lon.abs() > 180.0 {
            return Err("That point is not on the map.".into());
        }
        for d in [&lower, &upper, &cd] {
            if !d.is_empty() {
                valid_district(d)?;
            }
        }
        // The ward map ships in the Chicago data file and isn't fetched here: the setup downloads
        // that as its own step and asks again (`map_missing` says it should).
        let answer = reps_at(&lower, &upper, &cd, lat, lon)?;
        Ok(ward_result(&answer))
    })
    .await
}

/// `govbot reps` for a point in Illinois, as its JSON.
fn reps_at(lower: &str, upper: &str, cd: &str, lat: f64, lon: f64) -> Result<Value, String> {
    let mut c = command(app_cli());
    c.args(["reps", "--state=il", "--point-stdin", &format!("--govbot-dir={}", data_dir().display())])
        .current_dir(workspace())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (flag, d) in [("lower", lower), ("upper", upper), ("cd", cd)] {
        if !d.is_empty() {
            c.arg(format!("--{flag}={d}"));
        }
    }
    let mut child = c.spawn().map_err(|e| format!("govbot reps: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{lat},{lon}").map_err(|e| format!("govbot reps: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("govbot reps: {e}"))?;
    if !out.status.success() {
        return Err(crate::explain_cli_error(String::from_utf8_lossy(&out.stderr).trim()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("reading govbot reps: {e}"))
}

/// No ward came back and the CLI says why: the ward map isn't on this computer.
fn ward_map_missing(reps: &Value) -> bool {
    reps["location"]["ward"].as_str().unwrap_or_default().is_empty() && !ward_note(reps).is_empty()
}

fn ward_note(reps: &Value) -> &str {
    reps["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|n| n.contains("ward map")).unwrap_or_default()
}

/// `ward_answer`, plus `map_missing` when the ward map isn't here yet (then the note is empty:
/// the person is never shown "not on this computer", the setup downloads the data and asks again).
fn ward_result(reps: &Value) -> String {
    let mut v: Value = serde_json::from_str(&ward_answer(reps)).unwrap_or(Value::Null);
    let missing = ward_map_missing(reps);
    if missing {
        v["note"] = json!("");
    }
    v["map_missing"] = json!(missing);
    v.to_string()
}

/// `{ward, near_line, note}` from `govbot reps`'s JSON: the ward's number, whether the point
/// is close to its boundary, and the CLI's note about a missing ward map (the one mentioning
/// "ward map").
fn ward_answer(reps: &Value) -> String {
    let note = ward_note(reps);
    json!({
        "ward": reps["location"]["ward"].as_str().unwrap_or_default(),
        "near_line": reps["location"]["ward_near_line"].as_bool().unwrap_or(false),
        "note": note,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ward_answer_carries_the_caveats() {
        let near = json!({"location": {"ward": "42", "ward_near_line": true}, "notes": []});
        assert_eq!(serde_json::from_str::<Value>(&ward_answer(&near)).unwrap(), json!({"ward": "42", "near_line": true, "note": ""}));
        let none = json!({"location": {}, "notes": ["The Chicago ward map is not on this computer (x), so no ward was looked up."]});
        let v: Value = serde_json::from_str(&ward_answer(&none)).unwrap();
        assert_eq!(v["ward"], "");
        assert!(v["note"].as_str().unwrap().contains("ward map"));
    }

    #[test]
    fn a_missing_ward_map_is_asked_for_not_shown_as_an_error() {
        let missing = json!({"location": {}, "notes": ["The Chicago ward map is not on this computer (/x/wards/chicago.geojson), so no ward was looked up."]});
        assert!(ward_map_missing(&missing));
        let v: Value = serde_json::from_str(&ward_result(&missing)).unwrap();
        assert_eq!((v["ward"].as_str(), v["note"].as_str(), v["map_missing"].as_bool()), (Some(""), Some(""), Some(true)));
        // A ward found, or no ward for another reason (outside Chicago): nothing missing.
        assert!(!ward_map_missing(&json!({"location": {"ward": "42"}, "notes": []})));
        assert!(!ward_map_missing(&json!({"location": {}, "notes": []})));
        let ok: Value = serde_json::from_str(&ward_result(&json!({"location": {"ward": "44"}, "notes": []}))).unwrap();
        assert_eq!((ok["ward"].as_str(), ok["map_missing"].as_bool()), (Some("44"), Some(false)));
    }

    #[test]
    fn an_address_is_one_short_line() {
        assert!(locate_inner("").is_err());
        assert!(locate_inner("1 Main St\n--manual il").is_err());
        assert!(locate_inner(&"x".repeat(301)).is_err());
    }

    #[test]
    fn audit_arguments_are_checked_before_they_reach_the_cli() {
        let tags = vec!["housing".to_string(), "renter-protections".to_string()];
        let a = audit_args("il", "12", "6", "7", "", &tags).unwrap();
        assert_eq!(&a[..6], ["audit", "--state=il", "--lower=12", "--upper=6", "--cd=7", "--tags=housing,renter-protections"]);
        assert!(a[6].starts_with("--govbot-dir="));
        assert!(audit_args("il", "at-large", "6", "12A", "", &tags).is_ok());
        // Massachusetts names its districts; Nebraska has no lower house, DC no state houses.
        assert_eq!(audit_args("ma", "14th Suffolk", "1st Middlesex", "8", "", &tags).unwrap()[2], "--lower=14th Suffolk");
        assert_eq!(&audit_args("ne", "", "12", "2", "", &tags).unwrap()[..4], ["audit", "--state=ne", "--upper=12", "--cd=2"]);
        for (s, l, u, c) in [("usa", "1", "1", "1"), ("IL", "1", "1", "1"), ("il", "--yes", "1", "1"), ("il", "1", "a\nb", "1"), ("il", "1", "1", &"9".repeat(41))] {
            assert!(audit_args(s, l, u, c, "", &tags).is_err(), "{s} {l} {u} {c}");
        }
        assert!(audit_args("il", "1", "1", "1", "", &[]).is_err());
        let w = audit_args("il", "12", "6", "7", "42", &tags).unwrap();
        assert!(w.contains(&"--ward=42".to_string()), "{w:?}");
        for bad in ["0", "420", "4x", "-1", "42 "] {
            assert!(audit_args("il", "12", "6", "7", bad, &tags).is_err(), "{bad}");
        }
        assert!(audit_args("il", "1", "1", "1", "", &["Housing".into()]).is_err());
        assert!(audit_args("il", "1", "1", "1", "", &["-x".into()]).is_err());
    }

    #[test]
    fn a_chamber_look_keeps_only_what_ranking_reads() {
        let bill = serde_json::json!({"identifier": "HB1", "title": "A LONG TITLE", "tags": [{"tag": "housing", "score": 0.8}], "deep_link": "x"});
        let full = serde_json::json!({"schema": 1, "state": "il", "tags": ["housing"], "coverage": {"bills_scanned": 3}, "feed": [{"text": "x"}],
            "politicians": [{"politician": {"id": "p", "name": "Pat"}, "missed": {"roll_calls": 1},
                "votes": [{"vote": "yes", "bill": bill, "motion": "Third Reading", "citation": {"path": "a"}}],
                "sponsored": [{"role": "primary", "bill": bill, "citation": {"path": "b"}}],
                "attendance": {"roll_calls": 9, "not_voting": 1, "missed_votes": [{"bill": bill}]}, "notes": ["n"]}]});
        let s = for_ranking(full);
        let p = &s["politicians"][0];
        assert_eq!(p["votes"][0], serde_json::json!({"vote": "yes", "bill": {"identifier": "HB1", "title": "", "tags": [{"tag": "housing", "score": 0.8}]}}));
        assert_eq!(p["sponsored"][0]["role"], "primary");
        assert_eq!(p["attendance"], serde_json::json!({"roll_calls": 9, "not_voting": 1}));
        assert_eq!(p["politician"]["name"], "Pat");
        assert_eq!(s["feed"], serde_json::json!([]));
        assert_eq!(s["coverage"]["bills_scanned"], 3);
    }

    #[test]
    fn a_failed_audit_says_what_went_wrong_without_its_progress_lines() {
        let err = "Reading bills on your issues: 1/682 (0%)\nReading bills on your issues: 682/682 (100%)\nCounting roll calls: 4,000/12,809 bills (31%)\nError: No space left on device (os error 28)\n";
        assert_eq!(error_lines(err), "Error: No space left on device (os error 28)");
        assert!(is_progress("Counting roll calls: 12809/12809 bills (100%)"));
        assert!(!is_progress("Error: reading HB1: 3/4 fields (bad)"));
        assert!(!is_progress("Note: 50% of bills scored"));
        let many: String = (0..30).map(|i| format!("line {i}\n")).collect();
        assert_eq!(error_lines(&many).lines().count(), 12, "only the last lines");
    }

    #[test]
    fn chamber_audit_takes_only_known_chambers() {
        let tags = vec!["housing".to_string()];
        let a = chamber_audit_args("il", "lower", &tags).unwrap();
        assert_eq!(a[..4], ["audit", "--state=il", "--chamber=lower", "--tags=housing"]);
        assert!(chamber_audit_args("il", "--all", &tags).is_err());
        assert!(chamber_audit_args("il", "senate", &tags).is_err());
        assert!(chamber_audit_args("il", "upper", &[]).is_err());
        assert!(chamber_audit_args("illinois", "upper", &tags).is_err());
    }

    #[test]
    fn short_own_words_become_the_keywords() {
        assert_eq!(fallback_keywords("Rent").as_deref(), Some("rent"));
        assert_eq!(fallback_keywords("bus fares, jobs").as_deref(), Some("bus,fares,jobs"));
        assert_eq!(fallback_keywords("rent and jobs").as_deref(), Some("rent,jobs"));
        assert_eq!(fallback_keywords("The rent, the RENT").as_deref(), Some("rent"));
        assert_eq!(fallback_keywords("AI in K-12"), None);
        assert_eq!(fallback_keywords("and the"), None);
        assert_eq!(fallback_keywords("protecting our neighborhood"), None);
        assert_eq!(fallback_keywords("protecting renters").as_deref(), Some("renters"));
    }

    #[test]
    fn own_words_are_one_short_line() {
        assert_eq!(own_words("  renter protections ").unwrap(), "renter protections");
        assert!(own_words("").is_err());
        assert!(own_words("two\nlines").is_err());
        assert!(own_words(&"x".repeat(201)).is_err());
    }

    #[test]
    fn only_topics_govbot_added_are_ours() {
        let answer = serde_json::json!({"added": ["housing"], "updated": ["transit"], "existing": ["schools"], "unknown": []});
        assert_eq!(added_by(&answer), vec!["housing"]);
        assert!(added_by(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn forget_removes_each_valid_topic_once() {
        let saved = vec!["housing".to_string(), "rent".to_string()];
        assert_eq!(to_remove(&saved, &["rent".into(), "transit".into()]).unwrap(), vec!["housing", "rent", "transit"]);
        assert!(to_remove(&["--all".into()], &[]).is_err());
        assert!(to_remove(&[], &[]).unwrap().is_empty());
    }

    #[test]
    fn the_exit_codes_read_plainly() {
        assert!(locate_problem(Some(3), "").contains("didn't find"));
        assert!(locate_problem(Some(4), "").contains("Couldn't reach"));
        assert!(locate_problem(Some(1), "boom").ends_with("boom"));
    }
}
