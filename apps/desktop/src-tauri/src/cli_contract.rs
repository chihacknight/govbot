//! What the app asks of the govbot it ships with. A release once went out whose govbot
//! predated the My Politicians tab (`govbot issues` did not exist yet), so the tab failed on
//! every machine. This list is the one place that says which commands and flags the app
//! calls. Two tests keep it honest:
//!
//! - `contract_matches_the_code`: every command the Rust code runs is in the list (add a
//!   call, add a line here, or this fails).
//! - `bundled_govbot_has_everything_the_app_calls`: the govbot built from this same commit
//!   (`binaries/govbot-<target>`, put there by scripts/build-sidecars.sh; or the file named
//!   by GOVBOT_CONTRACT_BIN) answers `--help` for each command and lists each flag. In CI a
//!   missing binary fails the test; on a laptop without one it is skipped.

/// (command words, flags the app passes to it).
const CONTRACT: &[(&[&str], &[&str])] = &[
    (&["clone"], &["--list", "--json", "--no-sizes", "--govbot-dir"]),
    (&["delete"], &[]),
    (&["query", "catalog"], &["--jurisdiction", "--govbot-dir", "--tags-dir"]),
    (&["query", "votes"], &["--jurisdiction", "--limit", "--session", "--identifier", "--person", "--chamber", "--motion", "--tag", "--govbot-dir", "--tags-dir"]),
    (&["query", "bill"], &["--jurisdiction", "--identifier", "--session", "--govbot-dir", "--tags-dir"]),
    (&["roster"], &["--state", "--govbot-dir"]),
    (&["audit"], &["--state", "--lower", "--upper", "--cd", "--ward", "--chamber", "--tags", "--govbot-dir"]),
    (&["issues"], &["--define", "--description", "--keywords", "--add", "--remove", "--list", "--show", "--replace", "--with", "--evidence"]),
    (&["logs"], &["--join", "--filter", "--limit", "--repos", "--govbot-dir"]),
    (&["tag"], &[]),
    (&["locate"], &["--dry-run"]),
    (&["reps"], &["--state", "--lower", "--upper", "--cd", "--point-stdin", "--govbot-dir"]),
    (&["dash", "check"], &["--json"]),
    (&["index", "bills"], &["--govbot-dir"]),
    (&["index", "status"], &["--govbot-dir"]),
];

const SOURCES: &[(&str, &str)] = &[
    ("lib.rs", include_str!("lib.rs")),
    ("people.rs", include_str!("people.rs")),
    ("query_bill.rs", include_str!("query_bill.rs")),
    ("politicians.rs", include_str!("politicians.rs")),
    ("overview.rs", include_str!("overview.rs")),
    ("catalogs.rs", include_str!("catalogs.rs")),
    ("catalogs/exec_orders.rs", include_str!("catalogs/exec_orders.rs")),
    ("improve_tagging.rs", include_str!("improve_tagging.rs")),
    ("improve_run.rs", include_str!("improve_run.rs")),
    ("dashboards.rs", include_str!("dashboards.rs")),
    ("index_job.rs", include_str!("index_job.rs")),
];

/// The quoted strings in `text`, in order (no escapes: the calls here don't use them).
fn literals(text: &str) -> Vec<String> {
    text.split('"').skip(1).step_by(2).map(String::from).collect()
}

/// The CONTRACT entry whose command words lead `words`.
fn entry<'a>(words: &[String]) -> Option<&'a (&'a [&'a str], &'a [&'a str])> {
    CONTRACT.iter().filter(|(c, _)| c.iter().zip(words).filter(|(a, b)| *a == b).count() == c.len() && words.len() >= c.len()).max_by_key(|(c, _)| c.len())
}

/// The code of one source file above its tests.
fn code_of(src: &str) -> &str {
    src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src)
}

/// Every place the app runs govbot must say which command it runs, so this list cannot
/// silently fall behind: either the command is written out in the call (`.args(["issues",
/// ...])`), or the call carries a `// govbot-contract: <command>` comment (when the words
/// are built elsewhere, as for `audit`). Every `--flag` written in the call must be in the
/// list for that command.
#[test]
fn contract_matches_the_code() {
    let mut seen = 0;
    for (file, src) in SOURCES {
        let lines: Vec<&str> = code_of(src).lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let site = line.contains("command(app_cli())");
            let progress = line.contains("run_with_progress(&app, &[\"");
            if !site && !progress {
                continue;
            }
            // The call: up to the next blank line, the next govbot call, or 14 lines.
            let mut end = i + 1;
            while end < lines.len() && end < i + 14 && !lines[end].trim().is_empty() && !lines[end].contains("command(app_cli())") {
                end += 1;
            }
            let window = if progress { line.to_string() } else { lines[i..end].join("\n") };
            let lits = literals(&window);
            let marker = window.split("// govbot-contract:").nth(1).map(|m| m.lines().next().unwrap_or("").trim().to_string());
            let words: Vec<String> = match &marker {
                Some(m) if m == "callers" => {
                    seen += 1;
                    continue; // run_with_progress: each caller is checked at its own call
                }
                Some(m) => m.split_whitespace().map(String::from).collect(),
                None => lits.iter().take_while(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_lowercase())).cloned().collect(),
            };
            let at = format!("{file}:{}", i + 1);
            let Some((cmd, flags)) = entry(&words) else {
                panic!("{at}: runs govbot with no command in CONTRACT (found {words:?}); write the command word in the call or add `// govbot-contract: <command>`");
            };
            seen += 1;
            for l in &lits {
                // A flag built in a loop ("--{flag}=...") can't be read here; its values are
                // listed in the loop and checked by the bundled-binary test below.
                if let Some(f) = l.strip_prefix("--").filter(|f| !f.contains('{') || f.contains('=')) {
                    if f.starts_with('{') {
                        continue;
                    }
                    let f = format!("--{}", f.split('=').next().unwrap_or(""));
                    assert!(flags.contains(&f.as_str()), "{at}: `govbot {}` is called with {f}, which is not in CONTRACT", cmd.join(" "));
                }
            }
        }
    }
    assert!(seen >= 12, "the scan found only {seen} govbot calls; has the code's shape changed?");
}

/// `audit`'s flags are built in a loop, so the scan can't read them: check what the code
/// really produces.
#[test]
fn audit_arguments_are_in_the_contract() {
    let tags = vec!["housing".to_string()];
    let mut args = crate::politicians::audit_args("il", "12", "6", "7", "42", &tags).unwrap();
    args.extend(crate::politicians::chamber_audit_args("il", "lower", &tags).unwrap().into_iter().skip(1));
    let (_, flags) = entry(&[args[0].clone()]).expect("audit is in CONTRACT");
    for a in &args[1..] {
        let f = a.split('=').next().unwrap();
        assert!(flags.contains(&f), "audit is called with {f}, which is not in CONTRACT");
    }
}

/// The votes filters' flags are picked from a list, so the scan can't read them either.
#[test]
fn vote_filter_flags_are_in_the_contract() {
    let (_, flags) = entry(&["query".to_string(), "votes".to_string()]).expect("query votes is in CONTRACT");
    for (_, flag) in crate::catalogs::legislation::VOTE_FILTERS {
        assert!(flags.contains(flag), "query votes is called with {flag}, which is not in CONTRACT");
    }
}

/// `help` lists `flag` as a whole word (`--add` is not satisfied by `--address`).
fn lists_flag(help: &str, flag: &str) -> bool {
    help.match_indices(flag).any(|(i, _)| {
        let before = help[..i].chars().last().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-'));
        let after = help[i + flag.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-'));
        before && after
    })
}

fn bundled_govbot() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("GOVBOT_CONTRACT_BIN") {
        return Some(p.into());
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries");
    std::fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| e.path()).find(|p| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        n.starts_with("govbot-") && !n.starts_with("govbot-mcp")
    })
}

#[test]
fn bundled_govbot_has_everything_the_app_calls() {
    let Some(bin) = bundled_govbot().filter(|p| p.is_file()) else {
        if std::env::var_os("CI").is_some() {
            panic!("no bundled govbot to check: run scripts/build-sidecars.sh before cargo test");
        }
        eprintln!("skipped: no bundled govbot (run scripts/build-sidecars.sh or set GOVBOT_CONTRACT_BIN)");
        return;
    };
    let mut missing = Vec::new();
    for (words, flags) in CONTRACT {
        let out = std::process::Command::new(&bin).args(*words).arg("--help").output().expect("run govbot");
        let name = format!("govbot {}", words.join(" "));
        if !out.status.success() {
            missing.push(format!("`{name}` does not exist in this govbot"));
            continue;
        }
        let help = String::from_utf8_lossy(&out.stdout);
        for f in *flags {
            if !lists_flag(&help, f) {
                missing.push(format!("`{name}` has no {f}"));
            }
        }
    }
    assert!(missing.is_empty(), "the app calls govbot things this build lacks:\n{}", missing.join("\n"));
}

/// A dashboard Build with Claude Code makes passes the bundled govbot's `dash check` as it is:
/// the starter, made this dashboard's, is a finished dashboard, so a new tab starts out of Draft
/// only once Claude has changed it and the check still passes.
#[test]
fn a_new_dashboard_passes_the_bundled_dash_check() {
    let Some(bin) = bundled_govbot().filter(|p| p.metadata().is_ok_and(|m| m.len() > 0)) else {
        if std::env::var_os("CI").is_some() {
            panic!("no bundled govbot to check with: run scripts/build-sidecars.sh before cargo test");
        }
        eprintln!("skipped: no bundled govbot (run scripts/build-sidecars.sh or set GOVBOT_CONTRACT_BIN)");
        return;
    };
    let ws = std::env::temp_dir().join(format!("govbot-dash-scaffold-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    std::fs::create_dir_all(&ws).unwrap();
    let session = crate::dashboards::Session { request: "Show housing bills.", govbot: &bin, mcp_server: serde_json::json!({ "command": "govbot-mcp" }) };
    let dir = crate::dashboards::scaffold(&ws, "housing-votes", "Housing votes", &session).unwrap();
    let out = std::process::Command::new(&bin).args(["dash", "check"]).arg(&dir).arg("--json").output().expect("run govbot dash check");
    let check = crate::dashboards::read_check(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&ws);
    assert!(check.ran && check.ok, "dash check on a new dashboard: {check:?}\n{}", String::from_utf8_lossy(&out.stdout));
}
