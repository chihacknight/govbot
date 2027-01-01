//! The version `govbot --version` prints: one product version shared with Desktop and the MCP
//! bundle (see scripts/versions.py and VERSION at the repo root).
//!
//! A release build sets `GOVBOT_VERSION` (the CI counter's full version, `0.2.19`, or a nightly
//! `0.2.19-nightly.20261205.abc1234`). A build without it is a dev build and says so:
//! `0.2.0+dev`. The `+dev` is build metadata, which semver ignores when comparing, so a dev
//! build never sorts below the plain version (a `-dev` suffix would, and the MCP server would call it
//! too old). The commit and its date are appended when known, from `GOVBOT_COMMIT` /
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

/// `govbot dash check` knows the catalogs the repo lists, so it can check a dashboard with no
/// flags: copy `catalogs/data.json` into OUT_DIR for `include_str!` (empty when this checkout
/// has none, and the check then says so and asks for --catalogs). A present file that does not
/// parse stops the build.
fn embed_catalog_registry() {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("embedded_catalogs.json");
    let src = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("../../catalogs/data.json");
    let text = std::fs::read_to_string(&src).unwrap_or_default();
    // A file that is there but is not a registry would only fail later, as "no registry", at run
    // time; fail the build instead, where whoever broke it sees it.
    if src.exists() {
        let ok = serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|v| v.get("dataset").is_some_and(|d| d.is_array()));
        assert!(ok, "{} is not a catalog registry (JSON with a \"dataset\" list); `govbot dash check` embeds it", src.display());
    }
    std::fs::write(out, text).expect("write embedded_catalogs.json");
    // Watch the file once it exists, else the `catalogs` folder if there is one (a path that does
    // not exist would rebuild on every build, and a folder is scanned whole, so never the repo
    // root). A checkout that adds the file changes HEAD, which is watched below.
    let watch = if src.exists() { Some(src.as_path()) } else { src.parent().filter(|p| p.exists()) };
    if let Some(w) = watch {
        println!("cargo:rerun-if-changed={}", w.display());
    }
}

fn main() {
    embed_catalog_registry();
    let version = env("GOVBOT_VERSION").unwrap_or_else(|| format!("{}+dev", std::env::var("CARGO_PKG_VERSION").unwrap_or_default()));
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
    // A new commit or checkout changes the stamp. Watch the files git really updates (HEAD, the
    // branch ref it points to, packed-refs), asked of git so a linked worktree is right too; a
    // path is only watched when it exists (a missing one would rebuild every time).
    for path in watched_git_paths() {
        println!("cargo:rerun-if-changed={path}");
    }
}

fn watched_git_paths() -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |name: &str| {
        if let Some(p) = git(&["rev-parse", "--git-path", name]) {
            if std::path::Path::new(&p).exists() && !out.contains(&p) {
                out.push(p);
            }
        }
    };
    add("HEAD");
    add("packed-refs");
    if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"]) {
        add(&r);
    }
    out
}
