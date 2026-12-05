//! "My Politicians": the commands behind the tab of that name.
//!
//! - `locate_address`: the one network call the tab can make, and only when the person
//!   asks: `govbot locate --dry-run`, which sends the address (on stdin, never an
//!   argument) once to the U.S. Census geocoder and prints only the district ids. Nothing
//!   is written: the window keeps the district numbers, never the address.
//! - `my_audit`: `govbot audit` for the saved districts and issues, read from this computer
//!   (schemas/govbot.audit.schema.json).
//! - `my_tag`: finds a jurisdiction's bills on the person's issues, all on this computer:
//!   `govbot issues --add` writes the built-in definitions of the chosen chips into the
//!   workspace's govbot.yml (idempotent), then `govbot logs ... | govbot tag --overwrite`
//!   scores every bill with the local model. Its lines stream as "govbot-progress" events
//!   for `tag:<code>`. A few minutes for a big state. Issues of the person's own are
//!   defined first from their words (`govbot issues --define`).
//! - `my_cancel`: stops running `my_tag` work (Change, Forget me), which then answers "stopped".
//! - `my_issues`: only the definitions step, for a visit to check whether the built-in
//!   definitions changed (`presets`) and the bills need scoring again.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tauri::{AppHandle, Emitter};

use super::{app_cli, blocking, command, data_dir, run_output, valid_code, workspace, Progress};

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
fn valid_tag(t: &str) -> Result<(), String> {
    if !t.is_empty() && t.len() <= 40 && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !t.starts_with('-') {
        Ok(())
    } else {
        Err(format!("{t:?} isn't an issue name"))
    }
}

fn audit_args(state: &str, lower: &str, upper: &str, cd: &str, tags: &[String]) -> Result<Vec<String>, String> {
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
    args.push(format!("--tags={}", tags.join(",")));
    args.push(format!("--govbot-dir={}", data_dir().display()));
    Ok(args)
}

/// What the person's politicians did on their issues: `govbot audit`'s JSON.
#[tauri::command]
pub async fn my_audit(state: String, lower: String, upper: String, cd: String, tags: Vec<String>) -> Result<String, String> {
    blocking(move || {
        let args = audit_args(&state, &lower, &upper, &cd, &tags)?;
        let mut c = command(app_cli());
        c.args(&args).current_dir(workspace());
        run_output(c, "govbot audit")
    })
    .await
}

/// Keywords from someone's own words when the CLI can't derive any: the words of three
/// letters or more, lower case ("Rent" gives "rent"), or every word when all are shorter.
fn fallback_keywords(words: &str) -> String {
    let all: Vec<String> = words.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let long: Vec<String> = all.iter().filter(|w| w.chars().count() >= 3).cloned().collect();
    if long.is_empty() { all } else { long }.join(",")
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
fn define_issues(tags: &[String], own: &HashMap<String, String>) -> Result<Value, String> {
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
        if let Err(e) = define(None) {
            if !e.contains("--keywords") {
                return Err(e);
            }
            define(Some(fallback_keywords(words))).map_err(|_| format!("Govbot couldn't make an issue of {words:?}: try a few more words"))?;
        }
    }
    let mut add = command(app_cli());
    add.arg("issues").arg(format!("--add={}", tags.join(","))).current_dir(workspace());
    serde_json::from_str(&run_output(add, "govbot issues")?).map_err(|e| format!("reading govbot issues: {e}"))
}

fn tag_inner(app: &AppHandle, code: &str, tags: &[String], own: &HashMap<String, String>) -> Result<Value, String> {
    valid_code(code)?;
    let added = define_issues(tags, own)?;

    let mut logs = command(app_cli());
    logs.args(["logs", "--join=bill", "--filter=none", "--limit=none"])
        .arg(format!("--repos={code}"))
        .arg(format!("--govbot-dir={}", data_dir().display()))
        .current_dir(workspace())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let started = CANCELS.load(Ordering::SeqCst);
    let mut logs = logs.spawn().map_err(|e| format!("govbot logs: {e}"))?;
    let Some(bills) = logs.stdout.take() else {
        let _ = logs.kill();
        let _ = logs.wait();
        return Err("govbot logs gave no output".into());
    };
    let mut tag = command(app_cli());
    tag.args(["tag", "--overwrite"])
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
    let mut last = Vec::new();
    if let Some(err) = err {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = app.emit("govbot-progress", Progress { code: format!("tag:{code}"), line: line.clone() });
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
    if CANCELS.load(Ordering::SeqCst) != started {
        return Err("stopped".into());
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

/// Bring the workspace's definitions of the person's issues up to date, without scoring
/// anything (quick). Desktop compares `presets` and `updated` with what the bills were last
/// scored for, and scores them again when the definitions changed.
#[tauri::command]
pub async fn my_issues(tags: Vec<String>, own: HashMap<String, String>) -> Result<String, String> {
    blocking(move || define_issues(&tags, &own).map(|v| v.to_string())).await
}

/// Find a jurisdiction's bills on the person's issues (see the module notes). Returns
/// `govbot issues --add`'s answer: `{added, existing, unknown}`.
#[tauri::command]
pub async fn my_tag(app: AppHandle, code: String, tags: Vec<String>, own: HashMap<String, String>) -> Result<String, String> {
    blocking(move || tag_inner(&app, &code, &tags, &own).map(|v| v.to_string())).await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_one_short_line() {
        assert!(locate_inner("").is_err());
        assert!(locate_inner("1 Main St\n--manual il").is_err());
        assert!(locate_inner(&"x".repeat(301)).is_err());
    }

    #[test]
    fn audit_arguments_are_checked_before_they_reach_the_cli() {
        let tags = vec!["housing".to_string(), "renter-protections".to_string()];
        let a = audit_args("il", "12", "6", "7", &tags).unwrap();
        assert_eq!(&a[..6], ["audit", "--state=il", "--lower=12", "--upper=6", "--cd=7", "--tags=housing,renter-protections"]);
        assert!(a[6].starts_with("--govbot-dir="));
        assert!(audit_args("il", "at-large", "6", "12A", &tags).is_ok());
        // Massachusetts names its districts; Nebraska has no lower house, DC no state houses.
        assert_eq!(audit_args("ma", "14th Suffolk", "1st Middlesex", "8", &tags).unwrap()[2], "--lower=14th Suffolk");
        assert_eq!(&audit_args("ne", "", "12", "2", &tags).unwrap()[..4], ["audit", "--state=ne", "--upper=12", "--cd=2"]);
        for (s, l, u, c) in [("usa", "1", "1", "1"), ("IL", "1", "1", "1"), ("il", "--yes", "1", "1"), ("il", "1", "a\nb", "1"), ("il", "1", "1", &"9".repeat(41))] {
            assert!(audit_args(s, l, u, c, &tags).is_err(), "{s} {l} {u} {c}");
        }
        assert!(audit_args("il", "1", "1", "1", &[]).is_err());
        assert!(audit_args("il", "1", "1", "1", &["Housing".into()]).is_err());
        assert!(audit_args("il", "1", "1", "1", &["-x".into()]).is_err());
    }

    #[test]
    fn short_own_words_become_the_keywords() {
        assert_eq!(fallback_keywords("Rent"), "rent");
        assert_eq!(fallback_keywords("bus fares, jobs"), "bus,fares,jobs");
        assert_eq!(fallback_keywords("AI in K-12"), "ai,in,k,12");
    }

    #[test]
    fn own_words_are_one_short_line() {
        assert_eq!(own_words("  renter protections ").unwrap(), "renter protections");
        assert!(own_words("").is_err());
        assert!(own_words("two\nlines").is_err());
        assert!(own_words(&"x".repeat(201)).is_err());
    }

    #[test]
    fn the_exit_codes_read_plainly() {
        assert!(locate_problem(Some(3), "").contains("didn't find"));
        assert!(locate_problem(Some(4), "").contains("Couldn't reach"));
        assert!(locate_problem(Some(1), "boom").ends_with("boom"));
    }
}
