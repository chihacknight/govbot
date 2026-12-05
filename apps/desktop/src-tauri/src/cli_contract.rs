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
    (&["query", "bill"], &["--jurisdiction", "--identifier", "--session", "--govbot-dir", "--tags-dir"]),
    (&["roster"], &["--state", "--govbot-dir"]),
    (&["audit"], &["--state", "--lower", "--upper", "--cd", "--tags", "--govbot-dir"]),
    (&["issues"], &["--define", "--description", "--add", "--remove"]),
    (&["logs"], &["--join", "--filter", "--limit", "--repos", "--govbot-dir"]),
    (&["tag"], &["--overwrite"]),
    (&["locate"], &["--dry-run"]),
];

const SOURCES: &[(&str, &str)] = &[
    ("lib.rs", include_str!("lib.rs")),
    ("people.rs", include_str!("people.rs")),
    ("query_bill.rs", include_str!("query_bill.rs")),
    ("politicians.rs", include_str!("politicians.rs")),
    ("overview.rs", include_str!("overview.rs")),
];

/// The first quoted word after `.args([` / `.arg(` / `&[` in `text`, if it is a command word.
fn first_word(text: &str) -> Option<String> {
    for open in [".args([\"", ".arg(\"", "&[\""] {
        if let Some(i) = text.find(open) {
            let rest = &text[i + open.len()..];
            let w: String = rest.chars().take_while(|c| c.is_ascii_lowercase()).collect();
            if !w.is_empty() && rest[w.len()..].starts_with('"') {
                return Some(w);
            }
        }
    }
    None
}

#[test]
fn contract_matches_the_code() {
    let known: Vec<&str> = CONTRACT.iter().map(|(c, _)| c[0]).collect();
    let mut seen = 0;
    for (file, src) in SOURCES {
        // Only the code above the tests: test fixtures also mention commands.
        let code = src.split("#[cfg(test)]").next().unwrap_or(src);
        let lines: Vec<&str> = code.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let calls = line.contains("app_cli()");
            let progress = line.contains("run_with_progress(&app, &[\"");
            if !calls && !progress {
                continue;
            }
            let window = lines[i..(i + 8).min(lines.len())].join("\n");
            let window = if progress { line.to_string() } else { window };
            if let Some(w) = first_word(&window) {
                seen += 1;
                assert!(known.contains(&w.as_str()), "{file}:{} runs `govbot {w}`, which is not in CONTRACT (src/cli_contract.rs)", i + 1);
            }
        }
    }
    assert!(seen >= 8, "the scan found only {seen} govbot calls; has the code's shape changed?");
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
            if !help.contains(f) {
                missing.push(format!("`{name}` has no {f}"));
            }
        }
    }
    assert!(missing.is_empty(), "the app calls govbot things this build lacks:\n{}", missing.join("\n"));
}
