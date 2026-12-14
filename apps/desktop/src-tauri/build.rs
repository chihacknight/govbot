fn main() {
    embed_dashboard_files();
    embed_build_commit();
    tauri_build::build()
}

/// Bakes the dashboard starter (apps/desktop/dashboards/starter/, when it exists), the govbot
/// way guide and the contract into the app for `dashboards.rs`, as `$OUT_DIR/dashboard_files.rs`.
fn embed_dashboard_files() {
    use std::path::{Path, PathBuf};
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let desktop = manifest.parent().unwrap();
    let starter = desktop.join("dashboards").join("starter");
    let way = desktop.join("dashboards").join("GOVBOT_WAY.md");
    let contract = desktop.join("DASHBOARDS.md");
    // A path that doesn't exist counts as changed on every build, so the starter is watched
    // through its parent until it exists.
    println!("cargo:rerun-if-changed={}", desktop.join("dashboards").display());
    // Never through a link: one pointing at a secret on the build machine (the release job has
    // the updater's signing key in its environment) would be compiled into the app and copied
    // into every new dashboard. Each must be a real file or folder inside apps/desktop.
    let real_desktop = desktop.canonicalize().unwrap();
    let inside = |p: &Path| {
        let meta = std::fs::symlink_metadata(p).unwrap();
        if meta.file_type().is_symlink() || !p.canonicalize().unwrap().starts_with(&real_desktop) {
            panic!("{}: a dashboard file baked into the app can't be a link", p.display());
        }
    };
    for p in [&starter, &way, &contract] {
        if p.exists() {
            inside(p);
            println!("cargo:rerun-if-changed={}", p.display());
        }
    }

    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            // Hidden files (.DS_Store, an editor's swap file) aren't part of the starter.
            if path.file_name().unwrap().to_string_lossy().starts_with('.') {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                panic!("{}: the dashboard starter can't hold links", path.display());
            }
            if meta.is_dir() {
                println!("cargo:rerun-if-changed={}", path.display());
                walk(&path, root, out);
            } else {
                let rel = path.strip_prefix(root).unwrap();
                let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                out.push((rel, path));
            }
        }
    }
    let mut files = Vec::new();
    walk(&starter, &starter, &mut files);

    let mut code = String::from("pub const STARTER: &[(&str, &[u8])] = &[\n");
    for (rel, path) in &files {
        code += &format!("    ({rel:?}, include_bytes!({:?})),\n", path.display().to_string());
    }
    code += "];\n";
    code += &format!("pub const GOVBOT_WAY: &str = include_str!({:?});\n", way.display().to_string());
    code += &format!("pub const CONTRACT: &str = include_str!({:?});\n", contract.display().to_string());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("dashboard_files.rs");
    std::fs::write(out, code).unwrap();
}

/// The commit this app is built from, as `GOVBOT_BUILD_COMMIT` (empty when unknown): the ready-made
/// dashboards are downloaded from exactly that commit of the repo, never from a branch
/// (`dash_registry.rs`). CI gives it as `GITHUB_SHA`; a local build asks git.
fn embed_build_commit() {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=GOVBOT_BUILD_COMMIT");
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    // A normal checkout has `.git/HEAD` to watch; a worktree has a `.git` file, and rebuilds when its sources change anyway.
    let head = manifest.join("..").join("..").join("..").join(".git").join("HEAD");
    if head.is_file() {
        println!("cargo:rerun-if-changed={}", head.display());
    }
    let from_env = std::env::var("GOVBOT_BUILD_COMMIT").ok().or_else(|| std::env::var("GITHUB_SHA").ok());
    let sha = from_env
        .or_else(|| {
            let out = std::process::Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&manifest).output().ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        })
        .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
        .unwrap_or_default();
    println!("cargo:rustc-env=GOVBOT_BUILD_COMMIT={sha}");
}
