//! `govbot --version` says one product version, in the shape Desktop, the MCP server and the
//! release check read: `govbot <version>` and, when the commit is known, ` (<sha7>, <date>)`.

use std::process::Command;

fn version_line() -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot")).arg("--version").output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[test]
fn a_build_without_a_release_stamp_says_it_is_a_dev_build_of_the_repos_version() {
    // CI release builds compile with GOVBOT_VERSION set; this test sees the same environment.
    let want = match option_env!("GOVBOT_VERSION") {
        Some(stamp) if !stamp.trim().is_empty() => stamp.trim().to_string(),
        _ => format!("{}+dev", env!("CARGO_PKG_VERSION")),
    };
    let line = version_line();
    assert!(line.starts_with(&format!("govbot {want}")), "{line} should start with govbot {want}");
}

#[test]
fn the_line_has_the_shape_the_other_programs_parse() {
    let line = version_line();
    let re = regex::Regex::new(r"^govbot \d+\.\d+\.\d+(-[0-9A-Za-z.\-]+)?(\+[0-9A-Za-z.\-]+)?( \([0-9a-f]{7}(, \d{4}-\d{2}-\d{2})?\))?$").unwrap();
    assert!(re.is_match(&line), "unexpected --version text: {line:?}");
}
