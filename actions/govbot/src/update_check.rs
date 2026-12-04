//! `govbot update` decides before it installs: is the channel's latest version newer than
//! the running one? (One version across the CLI, Desktop and the Claude extension: see
//! VERSION and scripts/versions.py.)
//!
//! Two channels. **Release** (the default): the newest `v<major>.<minor>.<patch>` release,
//! found from the redirect of `github.com/<repo>/releases/latest` (no API quota). **Nightly**
//! (`--nightly`): the rolling `nightly` release; its `govbot-mcp-version.json` names the
//! version stamped into that build.

/// What comparing the running version with the channel's latest says.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Same release (or the same nightly).
    Current,
    /// The running one is newer than the channel's latest: nothing to do, never a downgrade.
    Ahead,
    /// The channel has a newer one.
    Update,
    /// Can't tell (an unstamped dev build, an unreadable version): install, as before.
    Unknown,
}

struct Parsed {
    core: (u64, u64, u64),
    /// The UTC stamp of a nightly (`nightly.202612051200`), if it is one.
    nightly: Option<String>,
    /// `+dev`: an unstamped build from the repo.
    dev: bool,
}

/// The version word of `govbot --version` output (`govbot 0.2.19 (abc1234, 2026-12-05)`) or of
/// a bare version (`0.2.19-nightly.202612051200.abc1234`).
fn parse(text: &str) -> Option<Parsed> {
    // The first word only: `0.2.19 (abc1234, 2026-12-05)` must not be read through the date.
    let text = text.trim();
    let text = text.strip_prefix("govbot ").unwrap_or(text);
    let word = text.split_whitespace().next()?;
    let dev = word.contains("+dev");
    let (version, _meta) = word.split_once('+').unwrap_or((word, ""));
    let (core, pre) = version.split_once('-').unwrap_or((version, ""));
    let mut parts = core.split('.');
    let core = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    let nightly = pre
        .strip_prefix("nightly.")
        .and_then(|rest| rest.split('.').next())
        .filter(|stamp| !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string);
    Some(Parsed { core, nightly, dev })
}

pub fn decide(running: &str, latest: &str) -> Decision {
    let (Some(r), Some(l)) = (parse(running), parse(latest)) else {
        return Decision::Unknown;
    };
    if r.core != l.core {
        return if r.core > l.core { Decision::Ahead } else { Decision::Update };
    }
    match (&r.nightly, &l.nightly) {
        (Some(a), Some(b)) => match (a.len().cmp(&b.len()), a.cmp(b)) {
            (std::cmp::Ordering::Equal, std::cmp::Ordering::Equal) => Decision::Current,
            (std::cmp::Ordering::Less, _) | (std::cmp::Ordering::Equal, std::cmp::Ordering::Less) => Decision::Update,
            _ => Decision::Ahead,
        },
        // A release of N comes after N's nightlies.
        (None, Some(_)) if !r.dev => Decision::Ahead,
        (None, None) if !r.dev => Decision::Current,
        _ => Decision::Unknown,
    }
}

/// Where the checks look: github.com, or `GOVBOT_UPDATE_BASE` (a test points it at a local server).
pub fn base_url() -> String {
    std::env::var("GOVBOT_UPDATE_BASE")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "https://github.com".to_string())
        .trim_end_matches('/')
        .to_string()
}

pub const REPO: &str = "chihacknight/govbot";

/// The version a `v<major>.<minor>.<patch>` tag names, or None for any other tag
/// (`desktop-v0.1.21`, `nightly`).
pub fn release_version(tag: &str) -> Option<String> {
    let v = tag.strip_prefix('v')?;
    let mut parts = v.split('.');
    for _ in 0..3 {
        parts.next()?.parse::<u64>().ok()?;
    }
    parts.next().is_none().then(|| v.to_string())
}

/// What `/releases/latest` says.
#[derive(Debug, PartialEq, Eq)]
pub enum LatestRelease {
    /// The repo's latest release is this tag.
    Tag(String),
    /// GitHub answered, and there is no release at all (it redirects to `/releases`).
    None,
}

/// The latest release's tag, from the `/releases/latest` redirect. Any failure to get a
/// proper answer (timeout, rate limit, 5xx, no redirect) is an `Err`, never "no release":
/// the caller must not fall back to the nightly because GitHub had a bad minute.
///
/// "Latest" is one release for everything: from step 5 on, `v<major>.<minor>.<patch>` is the
/// tag that carries Desktop's installers and `latest.json` as well as the CLI binaries, so
/// GitHub's latest release is the CLI's too. While Desktop alone still tags `desktop-v*`,
/// the tag is not a `v` one and the caller falls back to the nightly (see `release_version`).
pub async fn latest_release_tag() -> Result<LatestRelease, String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(format!("{}/{REPO}/releases/latest", base_url()))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_redirection() {
        return Err(format!("GitHub answered HTTP {}", response.status().as_u16()));
    }
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|l| l.to_str().ok())
        .ok_or("GitHub's answer had no location")?;
    let path = location.split(['?', '#']).next().unwrap_or(location).trim_end_matches('/');
    match path.rsplit_once("/releases/tag/") {
        Some((_, tag)) if !tag.is_empty() => Ok(LatestRelease::Tag(tag.to_string())),
        _ if path.ends_with("/releases") => Ok(LatestRelease::None),
        _ => Err(format!("unexpected redirect to {location}")),
    }
}

/// The version stamped into the current nightly, from `govbot-mcp-version.json`.
pub async fn latest_nightly_version() -> Option<String> {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().ok()?;
    let url = format!("{}/{REPO}/releases/download/nightly/govbot-mcp-version.json", base_url());
    let text = client.get(url).send().await.ok()?.error_for_status().ok()?.text().await.ok()?;
    let body: serde_json::Value = serde_json::from_str(&text).ok()?;
    body.get("mcp")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_numbers_update_and_older_ones_never_downgrade() {
        assert_eq!(decide("govbot 0.2.17 (abc1234, 2026-12-05)", "0.2.19"), Decision::Update);
        assert_eq!(decide("govbot 0.2.19 (abc1234, 2026-12-05)", "0.2.19"), Decision::Current);
        assert_eq!(decide("govbot 0.2.21", "0.2.19"), Decision::Ahead);
        assert_eq!(decide("govbot 0.2.9", "0.2.10"), Decision::Update, "numbers, not text");
        assert_eq!(decide("govbot 0.1.0+dev (abc1234, 2026-12-05)", "0.2.0"), Decision::Update);
    }

    #[test]
    fn nightlies_of_one_release_compare_by_their_stamp() {
        let a = "0.2.19-nightly.202612051200.abc1234";
        let b = "0.2.19-nightly.202612061200.def5678";
        assert_eq!(decide(&format!("govbot {a}"), b), Decision::Update);
        assert_eq!(decide(&format!("govbot {b} (def5678, 2026-12-06)"), a), Decision::Ahead);
        assert_eq!(decide(&format!("govbot {a}"), a), Decision::Current);
    }

    #[test]
    fn a_release_is_after_its_own_nightlies() {
        assert_eq!(decide("govbot 0.2.19", "0.2.19-nightly.202612061200.def5678"), Decision::Ahead);
        assert_eq!(decide("govbot 0.2.18-nightly.202612061200.def5678", "0.2.19"), Decision::Update);
    }

    #[test]
    fn what_cannot_be_compared_installs_as_before() {
        // An unstamped build of the same numbers: the nightly may or may not be newer code.
        assert_eq!(decide("govbot 0.2.0+dev (abc1234, 2026-12-05)", "0.2.0-nightly.202612061200"), Decision::Unknown);
        assert_eq!(decide("govbot hello", "0.2.19"), Decision::Unknown);
        assert_eq!(decide("govbot 0.2.19", "latest"), Decision::Unknown);
    }

    #[test]
    fn the_exact_text_of_a_stamped_build_compares_through_its_date() {
        // GOVBOT_VERSION_LONG has no "govbot " in front and a date with dashes after the version.
        let long = "0.2.19 (abc1234, 2026-12-05)";
        assert_eq!(decide(long, "0.2.19"), Decision::Current);
        assert_eq!(decide(long, "0.2.20"), Decision::Update);
        assert_eq!(decide("0.2.19-nightly.202612051200.abc1234 (abc1234, 2026-12-05)", "0.2.19-nightly.202612051200.abc1234"), Decision::Current);
        assert_eq!(decide("govbot 0.2.19 (abc1234, 2026-12-05)", "0.2.19"), Decision::Current);
    }

    #[test]
    fn only_v_number_tags_are_releases_of_the_cli() {
        assert_eq!(release_version("v0.2.19"), Some("0.2.19".into()));
        assert_eq!(release_version("desktop-v0.1.21"), None);
        assert_eq!(release_version("nightly"), None);
        assert_eq!(release_version("v0.2"), None);
    }
}
