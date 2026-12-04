//! The version `govbot --version` prints: one product version shared with Desktop and the MCP
//! bundle (see scripts/versions.py and VERSION at the repo root).
//!
//! A release build sets `GOVBOT_VERSION` (the CI counter's full version, `0.2.19`, or a nightly
//! `0.2.19-nightly.20261205.abc1234`). A build without it is a dev build and says so:
//! `0.2.0-dev`. The commit and its date are appended when known, from `GOVBOT_COMMIT` /
//! `GITHUB_SHA` / `GOVBOT_BUILD_DATE`, else from git, and are left out when there is no git
//! (a source tarball, the Windows CI checkout): `govbot 0.2.19 (abc1234, 2026-12-05)`.

use std::process::Command;

fn env(name: &str) -> Option<String> {
    println!("cargo:rerun-if-env-changed={name}");
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

fn main() {
    let version = env("GOVBOT_VERSION").unwrap_or_else(|| format!("{}-dev", std::env::var("CARGO_PKG_VERSION").unwrap_or_default()));
    let commit = env("GOVBOT_COMMIT")
        .or_else(|| env("GITHUB_SHA"))
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .map(|sha| sha.chars().take(7).collect::<String>());
    let date = env("GOVBOT_BUILD_DATE").or_else(|| git(&["log", "-1", "--format=%cs"]));
    let long = match (commit, date) {
        (Some(commit), Some(date)) => format!("{version} ({commit}, {date})"),
        (Some(commit), None) => format!("{version} ({commit})"),
        _ => version.clone(),
    };
    println!("cargo:rustc-env=GOVBOT_VERSION={version}");
    println!("cargo:rustc-env=GOVBOT_VERSION_LONG={long}");
    // A new commit changes the stamp; so does a checkout of another branch.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
}
