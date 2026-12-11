//! `govbot clone --list --json`: with `--no-sizes` the list comes back without walking any
//! repo (Govbot Desktop asks for sizes separately, because measuring is slow on big repos).

use std::process::Command;

fn list(dir: &std::path::Path, extra: &[&str]) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["clone", "--list", "--json"])
        .args(extra)
        .arg("--govbot-dir")
        .arg(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn no_sizes_still_says_what_is_cloned_but_leaves_sizes_null() {
    let tmp = tempfile::tempdir().unwrap();
    let il = tmp.path().join("repos").join("il-legislation");
    std::fs::create_dir_all(il.join(".git")).unwrap();
    std::fs::write(il.join("a.txt"), vec![0u8; 1234]).unwrap();

    let find = |v: &serde_json::Value| {
        v["locales"].as_array().unwrap().iter().find(|l| l["code"] == "il").unwrap().clone()
    };
    let measured = find(&list(tmp.path(), &[]));
    assert_eq!(measured["cloned"], true);
    assert!(measured["size_bytes"].as_u64().unwrap() >= 1234);

    let quick = find(&list(tmp.path(), &["--no-sizes"]));
    assert_eq!(quick["cloned"], true);
    assert!(quick["size_bytes"].is_null());
    assert!(quick["repos"].as_array().unwrap().iter().all(|r| r["size_bytes"].is_null()));
}

#[test]
fn no_sizes_without_json_is_refused() {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .args(["clone", "--list", "--no-sizes"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--json"));
}
