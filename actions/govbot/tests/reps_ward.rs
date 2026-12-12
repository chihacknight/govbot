//! `govbot reps --point`: the Chicago ward comes from boundary GeoJSON on this computer.

use std::process::Command;

fn reps(dir: &std::path::Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_govbot"))
        .current_dir(dir)
        .arg("reps")
        .args(args)
        .arg(format!("--govbot-dir={}", dir.join("govbot_data").display()))
        .output()
        .unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into(), String::from_utf8_lossy(&out.stderr).into())
}

const WARDS: &str = r#"{"type":"FeatureCollection","features":[
 {"type":"Feature","properties":{"ward":"42"},"geometry":{"type":"Polygon","coordinates":[[[-87.7,41.8],[-87.6,41.8],[-87.6,41.9],[-87.7,41.9],[-87.7,41.8]]]}}]}"#;

#[test]
fn a_point_in_a_ward_adds_the_ward_and_nothing_leaves_the_computer() {
    let d = tempfile::tempdir().unwrap();
    let wards = d.path().join("w.geojson");
    std::fs::write(&wards, WARDS).unwrap();
    let w = wards.to_str().unwrap();
    let (code, out, err) = reps(d.path(), &["--state=il", "--lower=12", "--upper=6", "--cd=7", "--point=41.85,-87.65", &format!("--wards={w}")]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["location"]["ward"], "42");
    assert_eq!(v["location"]["method"], "point");
    assert_eq!(v["location"]["sent_to_census"], false);

    // Outside every ward: no ward key.
    let (_, out, _) = reps(d.path(), &["--state=il", "--lower=12", "--upper=6", "--cd=7", "--point=40.0,-80.0", &format!("--wards={w}")]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["location"].get("ward").is_none(), "{out}");
}

#[test]
fn a_point_alone_or_a_bad_point_is_refused_plainly() {
    let d = tempfile::tempdir().unwrap();
    let (code, _, err) = reps(d.path(), &["--state=il", "--point=41.85,-87.65"]);
    assert_ne!(code, 0);
    assert!(err.contains("give the district numbers too"), "{err}");
    let (code, _, err) = reps(d.path(), &["--state=il", "--lower=12", "--point=95,0"]);
    assert_ne!(code, 0);
    assert!(err.contains("out of range"), "{err}");
}
