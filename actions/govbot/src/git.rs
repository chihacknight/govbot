use crate::error::{Error, Result};
use git2::{build::RepoBuilder, FetchOptions, RemoteCallbacks, Repository};
use std::fs;
use std::path::{Path, PathBuf};

// Repository URL template - fully configurable for any git hosting service
//
// This template uses {locale} as a placeholder that will be replaced with the actual locale.
// You can configure it via the GOVBOT_REPO_URL_TEMPLATE environment variable.
//
// Examples:
//   - GitHub: https://github.com/org/{locale}-suffix.git
//   - GitLab: https://gitlab.com/org/{locale}-suffix.git
//   - Bitbucket: https://bitbucket.org/org/{locale}-suffix.git
//   - Self-hosted GitLab: https://git.example.com/group/{locale}-repo.git
//   - Self-hosted Gitea: https://gitea.example.com/org/{locale}-data.git
//
// To use a custom URL template, set the environment variable:
//   export GOVBOT_REPO_URL_TEMPLATE="https://gitlab.com/myorg/{locale}-data.git"
// govbot-data is the maintained data org. The former org's repos
// (chn-openstates-files, renamed to govbot-archive, now in govbot-history) are
// archived with their format workflows disabled, so they no longer receive fresh
// scraped data -- clone must not point there. Override with GOVBOT_REPO_URL_TEMPLATE for a custom host/org.
const DEFAULT_REPO_URL_TEMPLATE: &str =
    "https://github.com/govbot-data/{locale}-legislation.git";

/// Get the repository URL template from environment or use default
fn get_repo_url_template() -> String {
    std::env::var("GOVBOT_REPO_URL_TEMPLATE")
        .unwrap_or_else(|_| DEFAULT_REPO_URL_TEMPLATE.to_string())
}

/// Build the clone URL for a repository
pub fn build_clone_url(locale: &str) -> String {
    let template = get_repo_url_template();
    template.replace("{locale}", locale)
}

/// Extract repository name from URL template
/// For example: "https://github.com/org/{locale}-suffix.git" -> "{locale}-suffix"
fn extract_repo_name_pattern(template: &str) -> String {
    // Extract the part after the last / and before .git
    if let Some(start) = template.rfind('/') {
        let after_slash = &template[start + 1..];
        if let Some(end) = after_slash.rfind(".git") {
            after_slash[..end].to_string()
        } else {
            // No .git extension, just take after last /
            after_slash.to_string()
        }
    } else {
        // Fallback: return template as-is (might be just the pattern)
        template.to_string()
    }
}

/// Extract organization/group from URL template
/// For example: "https://github.com/org/{locale}-suffix.git" -> "org"
fn extract_repo_org(template: &str) -> String {
    // Extract the part between domain and repository name
    // Format: https://domain.com/org/{locale}-suffix.git
    if let Some(protocol_pos) = template.find("://") {
        let after_protocol = &template[protocol_pos + 3..];
        if let Some(domain_end) = after_protocol.find('/') {
            let after_domain = &after_protocol[domain_end + 1..];
            // Find the next / which should be before the repo name
            if let Some(org_end) = after_domain.find('/') {
                return after_domain[..org_end].to_string();
            }
            // If no second /, the whole thing might be the org (unlikely but handle it)
            if let Some(repo_start) = after_domain.find('{') {
                return after_domain[..repo_start].trim_end_matches('/').to_string();
            }
        }
    }
    // Fallback: return default org (matches DEFAULT_REPO_URL_TEMPLATE)
    "govbot-data".to_string()
}

/// Build the repository name (used for local directory names)
pub fn build_repo_name(locale: &str) -> String {
    let template = get_repo_url_template();
    let pattern = extract_repo_name_pattern(&template);
    pattern.replace("{locale}", locale)
}

/// Build the repository path (org/repo-name format, used for display)
pub fn build_repo_path(locale: &str) -> String {
    let template = get_repo_url_template();
    let org = extract_repo_org(&template);
    let repo_name = build_repo_name(locale);
    format!("{}/{}", org, repo_name)
}

/// One git repository to clone into one local folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoTarget {
    pub url: String,
    /// Folder under repos/: `<locale>-legislation` for the old repo, the repo's own name
    /// for a session pair.
    pub folder: String,
    /// owner/name, for messages
    pub path: String,
    /// A session pair listed in jurisdictions.yml may not be created yet; a missing one is
    /// skipped instead of failing the whole locale.
    pub optional: bool,
}

/// Every repository a locale is cloned from. By default these come from
/// pipeline-manager's jurisdictions.yml and archive-repos.json (see
/// locale_generated::data_repos): the old one-repo-per-state repo (moved to govbot-history
/// for most states), each session pair, and each finished session's govbot-archive repo. Setting GOVBOT_REPO_URL_TEMPLATE keeps the old one-repo-per-locale behaviour
/// for a custom host.
pub fn repo_targets(spec: &str) -> Vec<RepoTarget> {
    let (locale, part) = split_part(spec);
    let targets = all_repo_targets(locale);
    match part {
        None => {
            // An old repo that only repeats sessions with their own repo (e.g. a state's one repo
            // kept from before its 2026-12 move, originals on main) is left out of a plain clone;
            // `<locale>:archive` clones it. The first repo left is the one that must exist.
            let mut kept: Vec<RepoTarget> = targets
                .into_iter()
                .filter(|t| !crate::locale_generated::ON_REQUEST_ONLY.contains(&t.path.as_str()))
                .collect();
            if let Some(first) = kept.first_mut() {
                first.optional = false;
            }
            kept
        }
        Some(part) => {
            let mut kept: Vec<RepoTarget> = targets
                .into_iter()
                .filter(|t| part_of(&t.path) == part)
                .collect();
            // The first repo of the part is the one that must exist (`optional` was set
            // for the whole locale, where only the archive was required): a network error
            // on it is an error, not "not available yet".
            if let Some(first) = kept.first_mut() {
                first.optional = false;
            }
            kept
        }
    }
}

/// Which part of a locale's data a repository holds: `archive` for the read-only records of
/// earlier sessions (the govbot-history repo and each finished session's govbot-archive
/// repo), `current` for everything still updated (a live one-repo locale like dc, or a
/// session pair like govbot-data/il-104th).
pub fn part_of(repo_path: &str) -> &'static str {
    if repo_path.starts_with("govbot-history/") || repo_path.starts_with("govbot-archive/") {
        "archive"
    } else {
        "current"
    }
}

/// Split `il:archive` / `il:current` into the locale and the part (plain `il` is both).
/// Lets `govbot clone` and `govbot delete` work on one part, e.g. only the current
/// session, without downloading the archive. An unknown part is left in the locale, so
/// validation rejects it.
pub fn split_part(spec: &str) -> (&str, Option<&'static str>) {
    match spec.split_once(':') {
        Some((locale, "archive")) => (locale, Some("archive")),
        Some((locale, "current")) => (locale, Some("current")),
        _ => (spec, None),
    }
}

fn all_repo_targets(locale: &str) -> Vec<RepoTarget> {
    let listed = crate::locale_generated::data_repos(locale);
    if std::env::var("GOVBOT_REPO_URL_TEMPLATE").is_ok() || listed.is_empty() {
        return vec![RepoTarget {
            url: build_clone_url(locale),
            folder: build_repo_name(locale),
            path: build_repo_path(locale),
            optional: false,
        }];
    }
    listed
        .iter()
        .enumerate()
        .map(|(i, (full, folder))| RepoTarget {
            url: format!("https://github.com/{}.git", full),
            folder: folder.to_string(),
            path: full.to_string(),
            optional: i > 0,
        })
        .collect()
}

/// The local folders of a locale's repositories (cloned or not), including an old repo a plain
/// clone leaves out (it may have been cloned with `<locale>:archive`).
pub fn repo_folders(locale: &str) -> Vec<String> {
    match split_part(locale) {
        (code, None) => all_repo_targets(code).into_iter().map(|t| t.folder).collect(),
        _ => repo_targets(locale).into_iter().map(|t| t.folder).collect(),
    }
}

/// Session folders whose data a session pair also holds, so readers must skip them.
///
/// A locale's old one-repo-per-state folder (`<locale>-legislation`) keeps every session it
/// ever scraped. When a session gets its own pair (seeded from that history, then kept
/// current), the pair's folder holds the same session: it is the live copy, and the old
/// folder's `country:us/state:<x>/sessions/<id>` is shadowed. Only cloned folders count.
pub fn shadowed_session_dirs(repos_dir: &Path) -> std::collections::HashSet<std::path::PathBuf> {
    let mut shadowed = std::collections::HashSet::new();
    for locale in crate::locale_generated::WorkingLocale::all() {
        let folders = repo_folders(locale.as_lowercase());
        let Some((old, pairs)) = folders.split_first() else { continue };
        for pair in pairs {
            let Ok(states) = std::fs::read_dir(repos_dir.join(pair).join(crate::layout::country_us())) else { continue };
            for state in states.flatten() {
                let Ok(sessions) = std::fs::read_dir(state.path().join("sessions")) else { continue };
                for session in sessions.flatten() {
                    let old_dir = repos_dir
                        .join(old)
                        .join(crate::layout::country_us())
                        .join(state.file_name())
                        .join("sessions")
                        .join(session.file_name());
                    if old_dir.is_dir() {
                        shadowed.insert(old_dir);
                    }
                }
            }
        }
    }
    shadowed
}

/// True when `path` lies inside one of the shadowed session folders.
pub fn is_shadowed(path: &Path, shadowed: &std::collections::HashSet<std::path::PathBuf>) -> bool {
    !shadowed.is_empty() && path.ancestors().any(|a| shadowed.contains(a))
}

/// Get the default repos directory: $CWD/govbot_data/repos
pub fn default_repos_dir() -> Result<PathBuf> {
    let cwd = std::env::current_dir()
        .map_err(|_| Error::Config("Could not determine current working directory.".to_string()))?;

    Ok(cwd.join("govbot_data").join("repos"))
}

/// Whether a credential request from this URL may be answered with the GitHub token.
fn sends_token_to(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .map(|host| host.rsplit('@').next().unwrap_or(host))
        .is_some_and(|host| host.eq_ignore_ascii_case("github.com"))
}

/// Build callbacks for git operations with optional token authentication
fn build_callbacks(token: Option<&str>, show_progress: bool) -> RemoteCallbacks<'_> {
    let mut callbacks = RemoteCallbacks::new();
    let token = token.map(|t| t.to_string());

    callbacks.credentials(move |url, _username, _allowed| {
        // The token goes only to github.com: another host (a redirect, a data repo's remote)
        // must not get it.
        if let Some(token) = token.as_ref().filter(|_| sends_token_to(url)) {
            // For GitHub, use "x-access-token" as username with token as password
            // This is the standard GitHub PAT authentication method
            git2::Cred::userpass_plaintext("x-access-token", token)
        } else {
            // Try default credentials if no token provided
            git2::Cred::default()
        }
    });

    if show_progress {
        callbacks.transfer_progress(|stats| {
            if stats.total_objects() > 0 {
                let received = stats.received_objects();
                let total = stats.total_objects();
                let percent = if total > 0 {
                    (received * 100) / total
                } else {
                    0
                };

                if received == total {
                    eprint!(
                        "\rReceiving objects: {}/{} (100%)... done.                    \n",
                        received, total
                    );
                } else {
                    eprint!(
                        "\rReceiving objects: {}/{} ({:3}%)",
                        received, total, percent
                    );
                }
            } else {
                eprint!("\rReceiving objects: {}...", stats.received_objects());
            }
            true
        });
    }

    callbacks
}

/// Clone or pull every repository of a locale (see repo_targets).
/// Returns the strongest action taken: "recloned", "clone", "pulled" or "no_updates".
pub fn clone_or_pull_repo_quiet(
    locale: &str,
    repos_dir: &Path,
    token: Option<&str>,
    quiet: bool,
) -> Result<&'static str> {
    clone_or_pull_targets(&repo_targets(locale), repos_dir, token, quiet)
}

/// Whether a failed clone means the repository isn't there, as opposed to a connection that
/// failed: the server answered, with a 404 (what GitHub says to a valid token) or by asking for
/// a login (what it says without one, and again to a token it doesn't accept). libgit2 has no
/// code of its own for most of these, and on Windows its wording differs, so this reads the text.
fn repo_is_missing(e: &git2::Error) -> bool {
    let text = e.message();
    e.code() == git2::ErrorCode::Auth
        || (e.class() == git2::ErrorClass::Http
            && (text.ends_with("status code: 401")
                || text.ends_with("status code: 404")
                || text.contains("authentication replays")))
}

/// [`clone_or_pull_repo_quiet`] for a given list of repositories. An optional one that isn't
/// there yet is skipped, and said so even when `quiet`: the state is missing a session. One that
/// failed for another reason doesn't stop the ones after it, but the whole is then an error.
fn clone_or_pull_targets(
    targets: &[RepoTarget],
    repos_dir: &Path,
    token: Option<&str>,
    quiet: bool,
) -> Result<&'static str> {
    let rank = |a: &str| match a {
        "recloned" => 3,
        "clone" => 2,
        "pulled" => 1,
        _ => 0,
    };
    let mut action = "no_updates";
    let mut failed = Vec::new();
    for target in targets {
        match clone_or_pull_target(target, repos_dir, token, quiet) {
            Ok(a) => {
                if rank(a) > rank(action) {
                    action = a;
                }
            }
            Err(Error::NotDownloaded(repos)) if target.optional => {
                // A session pair named in jurisdictions.yml but not created yet.
                if repos.iter().all(|(_, e)| repo_is_missing(e)) {
                    eprintln!("{} not downloaded: not available yet", target.path);
                } else {
                    failed.extend(repos);
                }
            }
            Err(e) => return Err(e),
        }
    }
    if failed.is_empty() { Ok(action) } else { Err(Error::NotDownloaded(failed)) }
}

/// Clone `target` into `target_dir`; with `windows_layout`, bare into `<target_dir>/.git` (govbot
/// writes the files itself, see checkout.rs: git can't check out the ':' names there).
///
/// A failed clone leaves no folder behind that wasn't there before: a leftover one would make a
/// repo that was never downloaded look like a broken clone. libgit2 clears what it made; the
/// folder around `.git` is ours to remove.
fn clone_into_folder(
    target: &RepoTarget,
    target_dir: &Path,
    builder: &mut RepoBuilder,
    windows_layout: bool,
) -> Result<()> {
    builder.bare(windows_layout);
    let clone_into = if windows_layout { target_dir.join(".git") } else { target_dir.to_path_buf() };
    let mut made_folder = false;
    if windows_layout {
        // libgit2 makes only the last folder of the path on Windows.
        if let Some(parent) = target_dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::create_dir(target_dir) {
            Ok(()) => made_folder = true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }

    let cloned = builder.clone(&target.url, &clone_into).map(drop);
    if cloned.is_err() && made_folder {
        // remove_dir takes only an empty folder, so this can't delete anyone's files.
        let _ = std::fs::remove_dir(target_dir);
    }
    cloned.map_err(|e| Error::NotDownloaded(vec![(target.path.clone(), e)]))
}

/// Clone or pull one repository into its folder.
/// Returns action: "clone", "recloned", "pulled", or "no_updates"
fn clone_or_pull_target(
    target: &RepoTarget,
    repos_dir: &Path,
    token: Option<&str>,
    quiet: bool,
) -> Result<&'static str> {
    let repo_name = target.folder.clone();
    let repo_path = target.path.clone();
    let target_dir = repos_dir.join(&repo_name);
    let mut is_reclone = false;

    // On Windows, a clone that isn't govbot's layout (made by git, or whose first write
    // never finished) has no usable files: start over.
    if cfg!(windows) {
        if let Ok(repo) = Repository::open(&target_dir) {
            if !crate::checkout::is_windows_layout(&repo) {
                drop(repo);
                if !quiet {
                    eprintln!("{} isn't a complete govbot clone; cloning it again...", repo_name);
                }
                delete_folder(&repo_name, repos_dir)?;
                is_reclone = true;
            }
        }
    }

    // Check if repository already exists
    if target_dir.exists() && Repository::open(&target_dir).is_ok() {
        // Repository exists, pull instead
        let repo = Repository::open(&target_dir)
            .map_err(|e| Error::Config(format!("Failed to open repository: {}", e)))?;

        // Pull the latest changes (credentials will be used if token is provided)
        match pull_repo_internal(&repo, token, quiet) {
            Ok(had_updates) => {
                // Explicitly drop the repository to ensure all file handles are closed
                drop(repo);

                // Give the file system a moment to release all locks
                std::thread::sleep(std::time::Duration::from_millis(50));

                return Ok(if had_updates { "pulled" } else { "no_updates" });
            }
            Err(e) => {
                // Check if this is a merge analysis error
                let error_msg = e.to_string();
                if error_msg.contains("Failed to analyze merge")
                    || error_msg.contains("object not found")
                {
                    // Close the repository first
                    drop(repo);

                    // Delete the corrupted repository and reclone
                    if !quiet {
                        eprintln!(
                            "Merge analysis failed, deleting and recloning {}...",
                            repo_name
                        );
                    }

                    // Delete the repository
                    delete_folder(&repo_name, repos_dir)?;

                    // Mark that we're doing a reclone
                    is_reclone = true;

                    // Now fall through to clone it fresh
                } else {
                    // For other errors, close repo and return the error
                    drop(repo);
                    return Err(e);
                }
            }
        }
    }

    // Remove existing directory if it exists (but is not a git repo)
    if target_dir.exists() {
        if !quiet {
            eprintln!("Removing existing directory: {}", target_dir.display());
        }
        std::fs::remove_dir_all(&target_dir)?;
    }

    // Repository doesn't exist, clone it

    let mut fetch_options = FetchOptions::new();
    // Use a reasonable depth (50 commits) instead of depth=1
    // This provides enough history for merge analysis while still being faster than full clone
    // 50 commits is typically enough for several weeks/months of history
    fetch_options.depth(50);
    fetch_options.remote_callbacks(build_callbacks(token, !quiet));

    let mut builder = RepoBuilder::new();
    builder.fetch_options(fetch_options);

    let windows_layout = cfg!(windows);
    clone_into_folder(target, &target_dir, &mut builder, windows_layout)?;

    // After cloning, check if we need to set HEAD to main or master
    let repo = Repository::open(&target_dir)
        .map_err(|e| Error::Config(format!("Failed to open cloned repository: {}", e)))?;

    // Try to find the default branch (main or master)
    // Check local branches first
    let default_branch = if repo.find_branch("main", git2::BranchType::Local).is_ok() {
        "main"
    } else if repo.find_branch("master", git2::BranchType::Local).is_ok() {
        "master"
    } else {
        // Check remote branches
        if repo
            .find_branch("origin/main", git2::BranchType::Remote)
            .is_ok()
        {
            // Create local main branch from remote
            let remote_branch = repo.find_branch("origin/main", git2::BranchType::Remote)?;
            let commit = remote_branch.get().target().ok_or_else(|| {
                Error::Config("Failed to get commit from origin/main".to_string())
            })?;
            let commit_obj = repo.find_commit(commit)?;
            repo.branch("main", &commit_obj, false)?;
            "main"
        } else if repo
            .find_branch("origin/master", git2::BranchType::Remote)
            .is_ok()
        {
            // Create local master branch from remote
            let remote_branch = repo.find_branch("origin/master", git2::BranchType::Remote)?;
            let commit = remote_branch.get().target().ok_or_else(|| {
                Error::Config("Failed to get commit from origin/master".to_string())
            })?;
            let commit_obj = repo.find_commit(commit)?;
            repo.branch("master", &commit_obj, false)?;
            "master"
        } else {
            return Err(Error::Config(
                "Neither 'main' nor 'master' branch found in repository".to_string(),
            ));
        }
    };

    // Set HEAD to the default branch if it's not already set correctly
    let mut checked_out = false;
    if let Ok(head) = repo.head() {
        if let Some(head_name) = head.name() {
            if head_name != format!("refs/heads/{}", default_branch) {
                // HEAD points to a different branch, update it
                repo.set_head(&format!("refs/heads/{}", default_branch))
                    .map_err(|e| {
                        Error::Config(format!("Failed to set HEAD to {}: {}", default_branch, e))
                    })?;
                checkout_head(&repo).map_err(|e| {
                    Error::Config(format!("Failed to checkout {}: {}", default_branch, e))
                })?;
                checked_out = true;
            }
        }
    } else {
        // HEAD doesn't exist, set it to the default branch
        repo.set_head(&format!("refs/heads/{}", default_branch))
            .map_err(|e| {
                Error::Config(format!("Failed to set HEAD to {}: {}", default_branch, e))
            })?;
        checkout_head(&repo)
            .map_err(|e| Error::Config(format!("Failed to checkout {}: {}", default_branch, e)))?;
        checked_out = true;
    }
    // A normal clone has checked its files out already; the Windows layout writes them now.
    if windows_layout && !checked_out {
        checkout_head(&repo).map_err(|e| Error::Config(format!("Failed to write {}: {}", repo_path, e)))?;
    }

    // Explicitly drop the repository to ensure all file handles are closed
    // This is important on macOS where file handles can prevent deletion
    drop(repo);

    // Give the file system a moment to release all locks
    // This helps on macOS where file handles might not be released immediately
    std::thread::sleep(std::time::Duration::from_millis(50));

    // Clear any progress line
    if !quiet {
        eprint!(
            "\r                                                                                \r"
        );
    }

    // Return "recloned" if we deleted and recloned, otherwise "clone"
    Ok(if is_reclone { "recloned" } else { "clone" })
}

/// Clone or pull a repository for a given locale (clones if doesn't exist, pulls if it does)
pub fn clone_or_pull_repo(locale: &str, repos_dir: &Path, token: Option<&str>) -> Result<()> {
    clone_or_pull_repo_quiet(locale, repos_dir, token, false).map(|_| ())
}

/// Clone a repository for a given locale (deprecated - use clone_or_pull_repo)
pub fn clone_repo(locale: &str, repos_dir: &Path, token: Option<&str>) -> Result<()> {
    clone_or_pull_repo(locale, repos_dir, token)
}

/// Clone a repository for a given locale with quiet option (deprecated - use clone_or_pull_repo_quiet)
pub fn clone_repo_quiet(
    locale: &str,
    repos_dir: &Path,
    token: Option<&str>,
    quiet: bool,
) -> Result<()> {
    clone_or_pull_repo_quiet(locale, repos_dir, token, quiet).map(|_| ())
}

/// Internal function to pull changes from a repository
/// Returns true if updates were made, false if already up to date
fn pull_repo_internal(repo: &Repository, token: Option<&str>, quiet: bool) -> Result<bool> {
    // Determine the current local branch name
    let head = repo
        .head()
        .map_err(|e| Error::Config(format!("Failed to get HEAD: {}", e)))?;

    let local_branch_name = head
        .name()
        .and_then(|name| name.strip_prefix("refs/heads/"))
        .ok_or_else(|| Error::Config("Failed to determine local branch name".to_string()))?;

    // Fetch from remote - try both main and master
    let mut remote = repo
        .find_remote("origin")
        .map_err(|e| Error::Config(format!("Failed to find remote 'origin': {}", e)))?;

    // Check if this is a shallow repository by looking for .git/shallow file
    let is_shallow = repo.path().join("shallow").exists();

    let mut fetch_options = FetchOptions::new();
    fetch_options.remote_callbacks(build_callbacks(token, !quiet));

    // If it's a shallow repo, we need to fetch more history for merge analysis to work
    // The issue is that shallow clones only have 1 commit, so merge_analysis can't find
    // the common ancestor. We need to fetch enough history to unshallow the repo.
    if is_shallow {
        // Fetch all refs to get full history - this unshallows the repository
        // This ensures merge_analysis can find the common ancestor between local and remote
        let all_refs = vec!["+refs/*:refs/remotes/origin/*"];
        let _ = remote.fetch(&all_refs, Some(&mut fetch_options), None);
    }

    // Fetch both main and master branches (only fail if both fail)
    let refspecs = vec![
        "refs/heads/main:refs/remotes/origin/main",
        "refs/heads/master:refs/remotes/origin/master",
    ];

    // Try to fetch both branches - ignore errors for individual branches
    let fetch_result = remote.fetch(&refspecs, Some(&mut fetch_options), None);

    // If fetch completely fails, return error
    if fetch_result.is_err() {
        // Check if at least one branch exists remotely by trying to find them
        let has_main = repo
            .find_branch("origin/main", git2::BranchType::Remote)
            .is_ok();
        let has_master = repo
            .find_branch("origin/master", git2::BranchType::Remote)
            .is_ok();

        if !has_main && !has_master {
            return Err(Error::Config(
                "Failed to fetch from remote and neither 'main' nor 'master' branch found"
                    .to_string(),
            ));
        }
        // If at least one exists, continue (fetch might have partially succeeded)
    }

    // Determine which remote branch to use based on local branch
    // If local is main, use origin/main; if local is master, use origin/master
    // Otherwise, prefer main over master
    let (remote_branch_name, target_local_branch) = if local_branch_name == "main" {
        if repo
            .find_branch("origin/main", git2::BranchType::Remote)
            .is_ok()
        {
            ("origin/main", "main")
        } else if repo
            .find_branch("origin/master", git2::BranchType::Remote)
            .is_ok()
        {
            ("origin/master", "master")
        } else {
            return Err(Error::Config(
                "Neither 'main' nor 'master' branch found in remote repository".to_string(),
            ));
        }
    } else if local_branch_name == "master" {
        if repo
            .find_branch("origin/master", git2::BranchType::Remote)
            .is_ok()
        {
            ("origin/master", "master")
        } else if repo
            .find_branch("origin/main", git2::BranchType::Remote)
            .is_ok()
        {
            ("origin/main", "main")
        } else {
            return Err(Error::Config(
                "Neither 'main' nor 'master' branch found in remote repository".to_string(),
            ));
        }
    } else {
        // Local branch is neither main nor master - prefer main, fallback to master
        if repo
            .find_branch("origin/main", git2::BranchType::Remote)
            .is_ok()
        {
            ("origin/main", "main")
        } else if repo
            .find_branch("origin/master", git2::BranchType::Remote)
            .is_ok()
        {
            ("origin/master", "master")
        } else {
            return Err(Error::Config(
                "Neither 'main' nor 'master' branch found in remote repository".to_string(),
            ));
        }
    };

    let remote_branch = repo
        .find_branch(remote_branch_name, git2::BranchType::Remote)
        .map_err(|e| {
            Error::Config(format!(
                "Failed to find remote branch {}: {}",
                remote_branch_name, e
            ))
        })?;

    let remote_commit = remote_branch.get().target().ok_or_else(|| {
        Error::Config(format!("Failed to get commit from {}", remote_branch_name))
    })?;

    let fetch_commit = repo
        .find_annotated_commit(remote_commit)
        .map_err(|e| Error::Config(format!("Failed to get annotated commit: {}", e)))?;

    // If local branch doesn't match the target, switch to it
    if local_branch_name != target_local_branch {
        // Check if local branch exists, if not create it
        if repo
            .find_branch(target_local_branch, git2::BranchType::Local)
            .is_err()
        {
            let commit_obj = repo.find_commit(remote_commit)?;
            repo.branch(target_local_branch, &commit_obj, false)?;
        }

        repo.set_head(&format!("refs/heads/{}", target_local_branch))
            .map_err(|e| {
                Error::Config(format!(
                    "Failed to set HEAD to {}: {}",
                    target_local_branch, e
                ))
            })?;
        checkout_head(repo)
            .map_err(|e| {
                Error::Config(format!("Failed to checkout {}: {}", target_local_branch, e))
            })?;
    }

    let analysis = repo
        .merge_analysis(&[&fetch_commit])
        .map_err(|e| Error::Config(format!("Failed to analyze merge: {}", e)))?;

    if analysis.0.is_up_to_date() {
        // Already up to date. On Windows the files may not be: finish a write that stopped.
        if cfg!(windows) {
            checkout_head(repo).map_err(|e| Error::Config(format!("Failed to write the files: {}", e)))?;
        }
        return Ok(false);
    } else if analysis.0.is_fast_forward() {
        // Fast-forward merge
        let mut reference = head
            .resolve()
            .map_err(|e| Error::Config(format!("Failed to resolve HEAD: {}", e)))?;
        reference
            .set_target(fetch_commit.id(), "Fast-forward")
            .map_err(|e| Error::Config(format!("Failed to update reference: {}", e)))?;
        repo.set_head(reference.name().unwrap())
            .map_err(|e| Error::Config(format!("Failed to set HEAD: {}", e)))?;
        checkout_head(repo)
            .map_err(|e| Error::Config(format!("Failed to checkout: {}", e)))?;

        // Updates were made
        return Ok(true);
    } else {
        // Need to merge
        return Err(Error::Config(
            "Repository has diverged and cannot be fast-forwarded. Please resolve manually."
                .to_string(),
        ));
    }
}

/// Make the files on disk match HEAD: git's own forced checkout, or on Windows govbot
/// writes them (checkout.rs).
fn checkout_head(repo: &Repository) -> Result<()> {
    if cfg!(windows) {
        return crate::checkout::write_head(repo);
    }
    Ok(repo.checkout_head(Some(git2::build::CheckoutBuilder::default().force()))?)
}

/// Pull a repository for a given locale
pub fn pull_repo(locale: &str, repos_dir: &Path, token: Option<&str>) -> Result<()> {
    pull_repo_quiet(locale, repos_dir, token, false)
}

/// Pull a repository for a given locale with quiet option
pub fn pull_repo_quiet(
    locale: &str,
    repos_dir: &Path,
    token: Option<&str>,
    quiet: bool,
) -> Result<()> {
    for target in repo_targets(locale) {
        pull_target(&target, repos_dir, token, quiet)?;
    }
    Ok(())
}

fn pull_target(target: &RepoTarget, repos_dir: &Path, token: Option<&str>, quiet: bool) -> Result<()> {
    let repo_path = target.path.clone();
    let target_dir = repos_dir.join(&target.folder);

    let repo = match Repository::open(&target_dir) {
        Ok(repo) => repo,
        Err(_) => {
            if !quiet {
                eprintln!("Repository does not exist: {}. Skipping.", repo_path);
            }
            return Ok(());
        }
    };

    if cfg!(windows) && !crate::checkout::is_windows_layout(&repo) {
        return Err(Error::Config(format!(
            "{} isn't a complete govbot clone; run `govbot clone` to clone it again",
            repo_path
        )));
    }

    // Pull the latest changes (credentials will be used if token is provided)
    if !quiet {
        eprintln!("Pulling repository: {}", repo_path);
    }

    pull_repo_internal(&repo, token, quiet)?;

    // Explicitly drop the repository to ensure all file handles are closed
    drop(repo);

    // Give the file system a moment to release all locks
    std::thread::sleep(std::time::Duration::from_millis(50));

    // Clear any progress line
    if !quiet {
        eprint!(
            "\r                                                                                \r"
        );
        eprintln!("Successfully pulled {}", repo_path);
    }
    Ok(())
}

/// Calculate the size of a directory in bytes
pub fn get_directory_size(path: &Path) -> Result<u64> {
    if !path.exists() {
        return Ok(0);
    }

    let mut total_size = 0u64;

    fn calculate_size(entry: &fs::DirEntry, total: &mut u64) -> Result<()> {
        let metadata = entry.metadata()?;
        if metadata.is_file() {
            *total += metadata.len();
        } else if metadata.is_dir() {
            // Recursively calculate size of subdirectories
            for sub_entry in fs::read_dir(entry.path())? {
                let sub_entry = sub_entry?;
                calculate_size(&sub_entry, total)?;
            }
        }
        Ok(())
    }

    for entry in fs::read_dir(path)? {
        let entry = entry?;
        calculate_size(&entry, &mut total_size)?;
    }

    Ok(total_size)
}

/// Format bytes into human-readable format
pub fn format_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    const THRESHOLD: f64 = 1024.0;

    if bytes == 0 {
        return "0 B".to_string();
    }

    let bytes_f = bytes as f64;
    let exp = (bytes_f.ln() / THRESHOLD.ln()).floor() as usize;
    let exp = exp.min(UNITS.len() - 1);

    let size = bytes_f / THRESHOLD.powi(exp as i32);

    if exp == 0 {
        format!("{} {}", bytes, UNITS[exp])
    } else {
        format!("{:.1} {}", size, UNITS[exp])
    }
}

/// Get estimated remote repository size by doing a lightweight fetch
/// This fetches only refs and estimates size from transfer progress
pub fn get_remote_repo_size_estimate(
    repo: &Repository,
    token: Option<&str>,
    _quiet: bool,
) -> Result<u64> {
    use std::sync::{Arc, Mutex};

    let mut remote = repo
        .find_remote("origin")
        .map_err(|e| Error::Config(format!("Failed to find remote 'origin': {}", e)))?;

    let size_estimate = Arc::new(Mutex::new(0u64));
    let size_estimate_clone = size_estimate.clone();

    let mut fetch_options = FetchOptions::new();
    let token = token.map(|t| t.to_string());

    let mut callbacks = RemoteCallbacks::new();
    callbacks.credentials(move |url, _username, _allowed| {
        // The token goes only to github.com: another host (a redirect, a data repo's remote)
        // must not get it.
        if let Some(token) = token.as_ref().filter(|_| sends_token_to(url)) {
            git2::Cred::userpass_plaintext("x-access-token", token)
        } else {
            git2::Cred::default()
        }
    });

    // Track transfer progress to estimate size
    callbacks.transfer_progress(move |stats| {
        // received_bytes() gives us the total bytes received so far
        let bytes = stats.received_bytes() as u64;
        let mut size = size_estimate_clone.lock().unwrap();
        *size = bytes;
        true
    });

    fetch_options.remote_callbacks(callbacks);

    // Do a lightweight fetch - fetch refs only, not objects
    // This will give us size information without downloading everything
    let _fetch_result = remote.fetch(
        &["refs/heads/*:refs/remotes/origin/*"],
        Some(&mut fetch_options),
        None,
    );

    // Even if fetch fails, we might have gotten some size info
    let estimated_size = *size_estimate.lock().unwrap();

    if estimated_size > 0 {
        Ok(estimated_size)
    } else {
        // Fallback: estimate from local pack files if they exist
        let pack_dir = repo.path().join("objects").join("pack");
        if pack_dir.exists() {
            Ok(get_directory_size(&pack_dir).unwrap_or(0))
        } else {
            Ok(0)
        }
    }
}

/// Extract suffix from URL template (everything after {locale})
/// For example: "{locale}-legislation" -> "-legislation"
fn extract_repo_suffix(template: &str) -> String {
    let pattern = extract_repo_name_pattern(template);
    if let Some(locale_pos) = pattern.find("{locale}") {
        // Get everything after {locale}
        pattern[locale_pos + 8..].to_string() // 8 is length of "{locale}"
    } else {
        // Fallback: try common patterns
        "-legislation".to_string()
    }
}

/// Get all available locale repositories in the repos directory
pub fn get_available_locales(repos_dir: &Path) -> Result<Vec<String>> {
    if !repos_dir.exists() {
        return Ok(Vec::new());
    }

    let template = get_repo_url_template();
    let suffix = extract_repo_suffix(&template);
    let mut locales = Vec::new();

    for entry in std::fs::read_dir(repos_dir)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_dir() && Repository::open(&path).is_ok() {
            if let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) {
                // Check for current format first, then old format for backward compatibility
                if !suffix.is_empty() {
                    if let Some(locale) = dir_name.strip_suffix(&suffix) {
                        locales.push(locale.to_string());
                        continue;
                    }
                }
                // A session pair's folder (e.g. tx-90r) belongs to its state's locale
                if let Some(locale) = crate::locale_generated::locale_for_folder(dir_name) {
                    locales.push(locale.to_string());
                    continue;
                }
                // Fallback to old format for backward compatibility
                if let Some(locale) = dir_name.strip_suffix("-data-pipeline") {
                    locales.push(locale.to_string());
                }
            }
        }
    }

    locales.sort();
    locales.dedup();
    Ok(locales)
}

/// Recursively remove a directory and all its contents
/// This is more robust than remove_dir_all on macOS
/// Clear read-only bits so a stubborn file or folder can be deleted (git marks pack files
/// read-only). Unix opens the mode up; Windows clears the read-only attribute.
fn make_writable(path: &Path) {
    let Ok(m) = std::fs::metadata(path) else { return };
    let mut perms = m.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o777);
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    let _ = std::fs::set_permissions(path, perms);
}

fn remove_dir_all_robust(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }

    if path.is_file() {
        // Make file writable before removing
        make_writable(path);
        return std::fs::remove_file(path);
    }

    // For directories, recursively remove contents first
    let entries: Vec<_> = std::fs::read_dir(path)?.collect();

    for entry_result in entries {
        let entry = entry_result?;
        let entry_path = entry.path();

        // Make writable before trying to remove
        make_writable(&entry_path);

        if entry_path.is_dir() {
            // Recursively remove subdirectory
            if remove_dir_all_robust(&entry_path).is_err() {
                // If recursive removal fails, try a few more times
                for _ in 0..3 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if remove_dir_all_robust(&entry_path).is_ok() {
                        break;
                    }
                }
                // If still failing, try direct removal
                let _ = std::fs::remove_dir_all(&entry_path);
            }
        } else {
            // Try to remove file multiple times
            let mut removed = false;
            for _ in 0..3 {
                if std::fs::remove_file(&entry_path).is_ok() {
                    removed = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            if !removed {
                // Last resort: try to make it writable again and remove
                make_writable(&entry_path);
                let _ = std::fs::remove_file(&entry_path);
            }
        }
    }

    // Make directory writable before removing
    make_writable(path);

    // Now try to remove the directory itself
    // Retry multiple times for macOS
    let mut last_error = None;
    for _ in 0..5 {
        match std::fs::remove_dir(path) {
            Ok(_) => return Ok(()),
            Err(e) => {
                last_error = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }

    // Final attempt with remove_dir_all
    match std::fs::remove_dir_all(path) {
        Ok(_) => Ok(()),
        Err(e) => {
            // Return the more specific error if available
            if let Some(prev_error) = last_error {
                Err(prev_error)
            } else {
                Err(e)
            }
        }
    }
}

/// Delete every local clone of a locale (its local folders only; nothing remote), and what
/// `govbot index` and `govbot tag` built from each, the votes index included (see [`delete_index_of`]).
pub fn delete_repo(locale: &str, repos_dir: &Path) -> Result<()> {
    for folder in repo_folders(locale) {
        delete_folder(&folder, repos_dir)?;
        // The index is rebuilt from the data, so failing to remove it (a file held open on
        // Windows) must not stop the delete halfway through a state: say so and go on.
        if let Err(e) = delete_index_of(&folder, repos_dir) {
            eprintln!("⚠️  {e}; remove it by hand or run `govbot delete` again.");
        }
    }
    Ok(())
}

/// Removes `<data>/index/<folder>/` (the data folder is `repos_dir`'s parent): the search index,
/// its vectors, the catalog cache and tag vectors, all built from that one clone, so they go with
/// it. Left behind, they took disk space and nothing read them. Also removes one left by an
/// older govbot whose clone is already gone. The index folder's shared files (`index.lock`,
/// `events.jsonl`, `_issues/`) are not a repo's and stay.
fn delete_index_of(folder: &str, repos_dir: &Path) -> Result<()> {
    let dir = repos_dir.parent().unwrap_or(repos_dir).join("index").join(folder);
    if !dir.exists() {
        return Ok(());
    }
    remove_dir_all_robust(&dir).map_err(|e| Error::Config(format!("Failed to delete the search index of {folder}: {e}")))
}

/// Delete one local clone folder under repos_dir
fn delete_folder(repo_name: &str, repos_dir: &Path) -> Result<()> {
    let target_dir = repos_dir.join(repo_name);

    if !target_dir.exists() {
        return Ok(()); // Repository doesn't exist, nothing to delete
    }

    // Try to open and close the repository first to release any locks
    // This helps on macOS where git files might be locked
    if let Ok(repo) = Repository::open(&target_dir) {
        // Try to close the index explicitly if possible
        // The index file is often the one that gets locked
        let git_dir = repo.path();
        let index_path = git_dir.join("index");

        // Force close the repository to release file handles
        drop(repo);

        // Give it a moment for file handles to be released
        std::thread::sleep(std::time::Duration::from_millis(100));

        // Try to remove the index file explicitly if it exists
        // This often helps on macOS
        if index_path.exists() {
            let _ = std::fs::remove_file(&index_path);
        }
    }

    // Use robust removal that handles macOS edge cases
    let Err(e) = remove_dir_all_robust(&target_dir) else { return Ok(()) };
    // Windows has no `rm`, and nothing to gain from a shell there: give the error as is.
    if cfg!(windows) {
        return Err(Error::Config(format!("Failed to delete repository {}: {}", repo_name, e)));
    }
    // If robust removal fails, try using shell command as fallback
    // This is often more reliable on macOS for stubborn directories
    match std::process::Command::new("rm").arg("-rf").arg(&target_dir).output() {
        Ok(result) if result.status.success() => Ok(()),
        Ok(result) => Err(Error::Config(format!(
            "Failed to delete repository {}: {} (shell fallback also failed: {})",
            repo_name,
            e,
            String::from_utf8_lossy(&result.stderr)
        ))),
        Err(shell_err) => Err(Error::Config(format!(
            "Failed to delete repository {}: {} (shell fallback unavailable: {})",
            repo_name, e, shell_err
        ))),
    }
}

#[cfg(test)]
mod part_tests {
    use super::*;

    #[test]
    fn deleting_a_state_deletes_its_index_too() {
        let data = tempfile::tempdir().unwrap();
        let (repos, index) = (data.path().join("repos"), data.path().join("index"));
        let folders = repo_folders("wy");
        // The first folder cloned and indexed; the second gone, but its index left by an older
        // govbot; another state's index and the index folder's own files.
        std::fs::create_dir_all(repos.join(&folders[0]).join("files")).unwrap(); // no `:`: Windows can't hold it
        for f in &folders[..2] {
            std::fs::create_dir_all(index.join(f).join("bills/bm25-k")).unwrap();
        }
        std::fs::create_dir_all(index.join("il-legislation/bills")).unwrap();
        std::fs::write(index.join("index.lock"), "").unwrap();
        std::fs::write(index.join("events.jsonl"), "").unwrap();

        delete_repo("wy", &repos).unwrap();

        assert!(!repos.join(&folders[0]).exists());
        assert!(!index.join(&folders[0]).exists() && !index.join(&folders[1]).exists());
        assert!(index.join("il-legislation/bills").exists(), "another state's index stays");
        assert!(index.join("index.lock").exists() && index.join("events.jsonl").exists());
    }

    /// A repository that doesn't exist (yet), as a clone target.
    fn missing_target(dir: &Path, name: &str) -> RepoTarget {
        let mut target = repo_targets("wy").remove(0);
        target.url = format!("file://{}", dir.join("nowhere").join(name).display());
        target.path = format!("govbot-data/{name}");
        target.folder = name.to_string();
        target.optional = true;
        target
    }

    #[test]
    fn a_failed_clone_leaves_no_new_folder_in_either_layout() {
        let dir = tempfile::tempdir().unwrap();
        for windows_layout in [true, false] {
            // `repos` isn't there yet either, as on a first download.
            let target_dir = dir.path().join(format!("repos-{windows_layout}")).join("mo-2027");
            let target = missing_target(dir.path(), "mo-2027");
            let e = clone_into_folder(&target, &target_dir, &mut RepoBuilder::new(), windows_layout).unwrap_err();
            assert!(e.to_string().contains("govbot-data/mo-2027"), "{e}");
            assert!(!target_dir.exists(), "windows_layout: {windows_layout}");
        }
    }

    #[test]
    fn a_failed_clone_keeps_a_folder_that_was_there() {
        let dir = tempfile::tempdir().unwrap();
        for windows_layout in [true, false] {
            let target = missing_target(dir.path(), "mo-2027");
            let empty = dir.path().join(format!("empty-{windows_layout}"));
            let full = dir.path().join(format!("full-{windows_layout}"));
            std::fs::create_dir_all(&empty).unwrap();
            std::fs::create_dir_all(full.join(".git")).unwrap();
            std::fs::write(full.join("notes.txt"), "mine").unwrap();
            std::fs::write(full.join(".git/other-clone"), "mine").unwrap();
            for folder in [&empty, &full] {
                clone_into_folder(&target, folder, &mut RepoBuilder::new(), windows_layout).unwrap_err();
                assert!(folder.exists(), "windows_layout: {windows_layout}");
            }
            assert_eq!(std::fs::read_to_string(full.join("notes.txt")).unwrap(), "mine");
            assert_eq!(std::fs::read_to_string(full.join(".git/other-clone")).unwrap(), "mine");
        }
    }

    /// A web server that answers every request with `status`, as GitHub does for a repository
    /// that doesn't exist: 401 without a token, 404 with one. Returns its address.
    fn server_answering(status: &'static str) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(|s| s.ok()) {
                let mut lines = BufReader::new(&stream).lines().map_while(|l| l.ok());
                while lines.next().is_some_and(|l| !l.is_empty()) {}
                let _ = write!(
                    &stream,
                    "HTTP/1.1 {status}\r\nWWW-Authenticate: Basic realm=\"GitHub\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        url
    }

    /// An address nothing listens on: the connection is refused.
    fn no_server() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    }

    #[test]
    fn a_missing_repo_is_told_from_a_failed_connection_on_every_system() {
        use git2::{ErrorClass, ErrorCode};
        // libgit2's own words: http.c (Mac, Linux), then winhttp.c (Windows).
        for (code, text) in [
            (ErrorCode::Auth, "remote authentication required but no callback set"),
            (ErrorCode::GenericError, "unexpected http status code: 404"),
            (ErrorCode::GenericError, "too many redirects or authentication replays"),
            (ErrorCode::GenericError, "request failed with status code: 401"),
            (ErrorCode::GenericError, "request failed with status code: 404"),
        ] {
            assert!(repo_is_missing(&git2::Error::new(code, ErrorClass::Http, text)), "{text}");
        }
        for (class, text) in [
            (ErrorClass::Http, "unexpected http status code: 503"),
            (ErrorClass::Http, "request failed with status code: 429"),
            (ErrorClass::Net, "failed to resolve address for github.com: Name or service not known"),
            (ErrorClass::Os, "failed to send request: The operation timed out"),
        ] {
            assert!(!repo_is_missing(&git2::Error::new(ErrorCode::GenericError, class, text)), "{text}");
        }
    }

    #[test]
    fn a_repo_that_is_not_there_yet_is_skipped_but_a_failed_connection_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let repos = dir.path().join("repos");
        let at = |server: &str, name: &str| {
            let mut target = missing_target(dir.path(), name);
            target.url = format!("{server}/{name}.git");
            target
        };
        let (no_token, token, down) = (server_answering("401 Unauthorized"), server_answering("404 Not Found"), no_server());

        let missing = [at(&no_token, "mo-2027"), at(&token, "mo-2028")];
        assert_eq!(clone_or_pull_targets(&missing, &repos, None, true).unwrap(), "no_updates");
        // A token the server doesn't accept changes nothing.
        assert_eq!(clone_or_pull_targets(&missing, &repos, Some("expired"), true).unwrap(), "no_updates");

        // Every repo is tried; the error names the ones that failed, not the one not there yet.
        let targets = [at(&down, "mo-2025"), at(&no_token, "mo-2027"), at(&down, "mo-2026")];
        let e = clone_or_pull_targets(&targets, &repos, None, true).unwrap_err().to_string();
        assert!(e.starts_with("not downloaded: govbot-data/mo-2025 (") && e.contains("; govbot-data/mo-2026 ("), "{e}");
        assert!(!e.contains("mo-2027"), "{e}");

        // One that must exist is an error even when it isn't there.
        let mut first = at(&no_token, "mo-2027");
        first.optional = false;
        assert!(clone_or_pull_targets(&[first], &repos, None, true).is_err());
    }

    #[test]
    fn the_token_goes_only_to_github_com() {
        assert!(sends_token_to("https://github.com/chihacknight/vi-legislation.git"));
        assert!(sends_token_to("https://GitHub.com/x/y"));
        for other in [
            "http://github.com/x/y",
            "https://github.com.evil.example/x/y",
            "https://evil.example/github.com/x/y",
            "https://github.com@evil.example/x/y",
            "git@github.com:x/y.git",
            "ssh://github.com/x/y",
            "",
        ] {
            assert!(!sends_token_to(other), "{other}");
        }
    }

    #[test]
    fn a_part_suffix_picks_current_or_archive_repos() {
        assert_eq!(split_part("il:archive"), ("il", Some("archive")));
        assert_eq!(split_part("il:current"), ("il", Some("current")));
        assert_eq!(split_part("il"), ("il", None));
        assert_eq!(split_part("il:bogus"), ("il:bogus", None));

        // Illinois: an archive repo plus the 104th session pair.
        let all: Vec<String> = repo_targets("il").into_iter().map(|t| t.path).collect();
        let current: Vec<String> = repo_targets("il:current").into_iter().map(|t| t.path).collect();
        let archive: Vec<String> = repo_targets("il:archive").into_iter().map(|t| t.path).collect();
        assert!(archive.iter().all(|p| part_of(p) == "archive") && !archive.is_empty());
        assert!(current.iter().all(|p| part_of(p) == "current") && !current.is_empty());
        assert_eq!(part_of("govbot-archive/tx-891"), "archive");
        assert_eq!(part_of("govbot-history/tx-legislation-data"), "archive");
        assert_eq!(part_of("govbot-data/tx-90r"), "current");
        assert_eq!(current.len() + archive.len(), all.len());
        // The repo a part is cloned from is required: a failure there is an error.
        assert!(!repo_targets("il:current")[0].optional);
        assert!(!repo_targets("il:archive")[0].optional);

        // DC, whose one repo became the dc-26 pair (2026-12): the old copy holds only that session,
        // so a plain clone is the current part alone and `dc:archive` is the old copy.
        let paths = |spec: &str| -> Vec<String> { repo_targets(spec).into_iter().map(|t| t.path).collect() };
        assert_eq!(paths("dc"), paths("dc:current"));
        assert_eq!(paths("dc"), vec!["govbot-data/dc-26".to_string()]);
        assert_eq!(paths("dc:archive").len(), 1);
        assert!(paths("dc:archive")[0].starts_with("govbot-history/dc-legislation-pre-fresh-"));
    }
}
