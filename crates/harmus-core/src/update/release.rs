//! Release discovery: semantic versions, the GitHub Releases API, the local
//! metadata cache, and channel selection.
//!
//! Every network response is treated as untrusted data: nothing here decides
//! to install anything, and a malformed or missing field is a distinct error
//! rather than a default.

use serde_json::{json, Value};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

pub const DEFAULT_API_BASE: &str = "https://api.github.com";
pub const DEFAULT_REPO: &str = "fumaly/harmus";
pub const DEFAULT_DOWNLOAD_BASE: &str = "https://github.com";
pub const RELEASES_PER_PAGE: usize = 30;
pub const USER_AGENT: &str = "harmus-updater";

/// Release channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Preview,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Preview => "preview",
        }
    }

    pub fn parse(value: &str) -> Option<Channel> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stable" | "latest" => Some(Channel::Stable),
            "preview" | "prerelease" | "beta" => Some(Channel::Preview),
            _ => None,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Channel::Stable => "stable public releases (prereleases are never offered)",
            Channel::Preview => "stable releases plus prereleases",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A semantic version with an optional prerelease suffix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Prerelease identifiers, e.g. `beta.2`. Empty for a final release.
    pub prerelease: Vec<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim().trim_start_matches('v');
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let core = core.split('+').next().unwrap_or(core);
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let prerelease = pre
            .map(|p| {
                p.split('+')
                    .next()
                    .unwrap_or(p)
                    .split('.')
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Some(Version {
            major,
            minor,
            patch,
            prerelease,
        })
    }

    pub fn core(&self) -> (u64, u64, u64) {
        (self.major, self.minor, self.patch)
    }

    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    /// Whether this version is a breaking-change release relative to `other`.
    pub fn is_major_bump_from(&self, other: &Version) -> bool {
        self.major > other.major
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease.join("."))?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.core().cmp(&other.core()).then_with(|| {
            match (self.is_prerelease(), other.is_prerelease()) {
                (false, false) => std::cmp::Ordering::Equal,
                (false, true) => std::cmp::Ordering::Greater,
                (true, false) => std::cmp::Ordering::Less,
                (true, true) => self.prerelease.cmp(&other.prerelease),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// One downloadable release asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// A published release.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub prerelease: bool,
    pub draft: bool,
    pub notes: String,
    pub published_at: String,
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn from_json(value: &Value) -> Option<Release> {
        let tag = value.get("tag_name")?.as_str()?.to_string();
        let version = Version::parse(&tag)?;
        let assets = value
            .get("assets")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|asset| {
                        Some(Asset {
                            name: asset.get("name")?.as_str()?.to_string(),
                            url: asset.get("browser_download_url")?.as_str()?.to_string(),
                            size: asset.get("size").and_then(Value::as_u64).unwrap_or(0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Release {
            version,
            tag,
            prerelease: value
                .get("prerelease")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            draft: value.get("draft").and_then(Value::as_bool).unwrap_or(false),
            notes: value
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            published_at: value
                .get("published_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            assets,
        })
    }

    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name == name)
    }

    /// First lines of the release notes, trimmed for a terminal panel.
    pub fn notes_excerpt(&self, max_lines: usize) -> String {
        let lines: Vec<&str> = self
            .notes
            .lines()
            .map(str::trim_end)
            .filter(|line| {
                let t = line.trim();
                !t.is_empty() && !t.starts_with("<!--") && !t.starts_with("**Full Changelog")
            })
            .take(max_lines)
            .collect();
        lines.join("\n")
    }
}

/// Why a release lookup failed. Every variant is reportable to a user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    Offline,
    Timeout,
    RateLimited,
    NotFound,
    Http(u16),
    Parse(String),
    Transport(String),
}

impl FetchError {
    pub fn message(&self) -> String {
        match self {
            FetchError::Offline => "update checks are disabled (offline)".to_string(),
            FetchError::Timeout => "the release server did not answer in time".to_string(),
            FetchError::RateLimited => {
                "GitHub API rate limit reached; try again later or set GITHUB_TOKEN".to_string()
            }
            FetchError::NotFound => "no matching release was found".to_string(),
            FetchError::Http(code) => format!("the release server answered HTTP {code}"),
            FetchError::Parse(detail) => format!("the release metadata was not valid: {detail}"),
            FetchError::Transport(detail) => format!("network error: {detail}"),
        }
    }
}

/// Outcome of a release lookup, with the cache state that produced it.
#[derive(Clone, Debug)]
pub struct Fetched {
    pub releases: Vec<Release>,
    pub checked_at: String,
    /// True when the network failed and the cache answered.
    pub stale: bool,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

pub fn api_base() -> String {
    env("HARMUS_UPDATE_API")
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string())
        .trim_end_matches('/')
        .to_string()
}

pub fn repo() -> String {
    env("HARMUS_UPDATE_REPO").unwrap_or_else(|| DEFAULT_REPO.to_string())
}

pub fn download_base() -> String {
    env("HARMUS_UPDATE_DOWNLOAD_BASE")
        .unwrap_or_else(|| DEFAULT_DOWNLOAD_BASE.to_string())
        .trim_end_matches('/')
        .to_string()
}

/// Offline mode: no update requests at all.
pub fn offline() -> bool {
    match env("HARMUS_UPDATE_OFFLINE") {
        Some(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        None => false,
    }
}

fn request_timeout(default: Duration) -> Duration {
    env("HARMUS_UPDATE_TIMEOUT")
        .and_then(|v| v.parse::<u64>().ok())
        .map(|secs| Duration::from_secs(secs.clamp(1, 120)))
        .unwrap_or(default)
}

/// GitHub token used only to lift the anonymous rate limit. Never logged.
fn github_token() -> Option<String> {
    env("GITHUB_TOKEN").or_else(|| env("GH_TOKEN"))
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(timeout.max(Duration::from_secs(5)))
        .build()
}

fn get(url: &str, timeout: Duration) -> Result<String, FetchError> {
    // `file://` URLs let the distribution test-suite serve a release without a
    // network; the release workflow only ever publishes https URLs.
    if let Some(path) = url.strip_prefix("file://") {
        let path = path.split('?').next().unwrap_or(path);
        let candidate = if std::path::Path::new(path).is_file() {
            path.to_string()
        } else {
            format!("{path}.json")
        };
        return std::fs::read_to_string(&candidate).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                FetchError::NotFound
            } else {
                FetchError::Transport(error.to_string())
            }
        });
    }
    let mut request = agent(timeout)
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .set("User-Agent", USER_AGENT);
    if let Some(token) = github_token() {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    match request.call() {
        Ok(response) => response
            .into_string()
            .map_err(|error| FetchError::Transport(error.to_string())),
        Err(ureq::Error::Status(code, response)) => {
            let remaining = response
                .header("x-ratelimit-remaining")
                .and_then(|v| v.parse::<u64>().ok());
            match code {
                404 => Err(FetchError::NotFound),
                403 | 429 if remaining == Some(0) => Err(FetchError::RateLimited),
                other => Err(FetchError::Http(other)),
            }
        }
        Err(ureq::Error::Transport(error)) => {
            let text = error.to_string();
            if text.to_ascii_lowercase().contains("timed out") {
                Err(FetchError::Timeout)
            } else {
                Err(FetchError::Transport(text))
            }
        }
    }
}

/// Release metadata cache under `~/.harmus/update/`.
pub fn cache_dir() -> PathBuf {
    env("HARMUS_UPDATE_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::util::global_agent_dir().join("update"))
}

pub fn cache_path() -> PathBuf {
    cache_dir().join("releases.json")
}

fn load_cache() -> Option<Value> {
    let text = std::fs::read_to_string(cache_path()).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_cache(value: &Value) {
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = cache_path();
    let temp = path.with_extension("json.tmp");
    if std::fs::write(&temp, value.to_string()).is_ok() {
        let _ = std::fs::rename(&temp, &path);
    }
}

/// Releases from the last successful lookup, without touching the network.
pub fn cached_releases(channel: Channel) -> Option<Fetched> {
    let cache = load_cache()?;
    let releases = parse_release_list(cache.get("releases")?).ok()?;
    Some(Fetched {
        checked_at: cache
            .get("checkedAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        releases: filter_channel(releases, channel),
        stale: true,
    })
}

fn parse_release_list(value: &Value) -> Result<Vec<Release>, FetchError> {
    let items = value
        .as_array()
        .ok_or_else(|| FetchError::Parse("expected a JSON array of releases".into()))?;
    Ok(items.iter().filter_map(Release::from_json).collect())
}

/// Keep the releases a channel is allowed to offer.
pub fn filter_channel(mut releases: Vec<Release>, channel: Channel) -> Vec<Release> {
    releases.retain(|release| !release.draft);
    if channel == Channel::Stable {
        releases.retain(|release| !release.prerelease && !release.version.is_prerelease());
    }
    releases.sort_by(|a, b| b.version.cmp(&a.version));
    releases
}

/// The newest release a channel offers.
pub fn newest(releases: &[Release]) -> Option<&Release> {
    releases.first()
}

/// Look up published releases. Falls back to the cache when the network fails,
/// and reports which answered.
pub fn fetch_releases(channel: Channel, timeout: Option<Duration>) -> Result<Fetched, FetchError> {
    if offline() {
        return Err(FetchError::Offline);
    }
    let url = format!(
        "{}/repos/{}/releases?per_page={RELEASES_PER_PAGE}",
        api_base(),
        repo()
    );
    let timeout = request_timeout(timeout.unwrap_or(Duration::from_secs(6)));
    match get(&url, timeout) {
        Ok(body) => {
            let value: Value =
                serde_json::from_str(&body).map_err(|e| FetchError::Parse(e.to_string()))?;
            let releases = parse_release_list(&value)?;
            save_cache(&json!({
                "checkedAt": crate::util::timestamp_iso(),
                "channel": channel.as_str(),
                "releases": value,
            }));
            Ok(Fetched {
                checked_at: crate::util::timestamp_iso(),
                releases: filter_channel(releases, channel),
                stale: false,
            })
        }
        Err(error) => match cached_releases(channel) {
            Some(cached) => Ok(cached),
            None => Err(error),
        },
    }
}

/// Fetch one release by version (with or without the `v` prefix).
pub fn fetch_release(version: &str, timeout: Option<Duration>) -> Result<Release, FetchError> {
    if offline() {
        return Err(FetchError::Offline);
    }
    let tag = if version.starts_with('v') {
        version.to_string()
    } else {
        format!("v{version}")
    };
    let url = format!("{}/repos/{}/releases/tags/{tag}", api_base(), repo());
    let timeout = request_timeout(timeout.unwrap_or(Duration::from_secs(10)));
    let body = get(&url, timeout)?;
    let value: Value = serde_json::from_str(&body).map_err(|e| FetchError::Parse(e.to_string()))?;
    Release::from_json(&value).ok_or_else(|| FetchError::Parse("release has no usable tag".into()))
}

/// The platform target this build runs on, in release-asset form.
pub fn current_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        ("macos", "x86_64") => Some("macos-x64"),
        ("macos", "aarch64") => Some("macos-arm64"),
        ("windows", "x86_64") => Some("windows-x64"),
        _ => None,
    }
}

/// Archive name for a version and target, matching the release workflow.
pub fn archive_name(version: &str, target: &str) -> String {
    let extension = if target.starts_with("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("harmus-v{version}-{target}.{extension}")
}

/// Where an asset lives on the download host (used when the release metadata
/// does not carry a browser URL, e.g. a locally served test release).
pub fn download_url(tag: &str, asset: &str) -> String {
    format!(
        "{}/{}/releases/download/{tag}/{asset}",
        download_base(),
        repo()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, prerelease: bool) -> Release {
        Release {
            version: Version::parse(version).unwrap(),
            tag: format!("v{version}"),
            prerelease,
            draft: false,
            notes: String::new(),
            published_at: String::new(),
            assets: vec![],
        }
    }

    #[test]
    fn parses_and_orders_versions() {
        let a = Version::parse("1.0.0").unwrap();
        let b = Version::parse("v1.0.1").unwrap();
        let pre = Version::parse("1.0.1-beta.1").unwrap();
        let rc = Version::parse("1.0.1-rc.1").unwrap();
        assert!(a < b);
        assert!(b > pre);
        assert!(pre < rc);
        assert_eq!(pre.to_string(), "1.0.1-beta.1");
        assert_eq!(Version::parse("1.0.1").unwrap().prerelease.len(), 0);
        assert!(Version::parse("not-a-version").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
    }

    #[test]
    fn major_bumps_are_detected() {
        let old = Version::parse("1.4.2").unwrap();
        assert!(Version::parse("2.0.0").unwrap().is_major_bump_from(&old));
        assert!(!Version::parse("1.5.0").unwrap().is_major_bump_from(&old));
    }

    #[test]
    fn stable_channel_never_offers_prereleases() {
        let releases = vec![release("1.1.0-beta.1", true), release("1.0.1", false)];
        let stable = filter_channel(releases.clone(), Channel::Stable);
        assert_eq!(stable.len(), 1);
        assert_eq!(stable[0].version.to_string(), "1.0.1");
        let preview = filter_channel(releases, Channel::Preview);
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].version.to_string(), "1.1.0-beta.1");
    }

    #[test]
    fn archive_names_match_the_release_layout() {
        assert_eq!(
            archive_name("1.0.0", "linux-x64"),
            "harmus-v1.0.0-linux-x64.tar.gz"
        );
        assert_eq!(
            archive_name("1.0.0", "macos-arm64"),
            "harmus-v1.0.0-macos-arm64.tar.gz"
        );
        assert_eq!(
            archive_name("1.0.0", "windows-x64"),
            "harmus-v1.0.0-windows-x64.zip"
        );
    }

    #[test]
    fn release_json_without_a_tag_is_rejected() {
        assert!(Release::from_json(&json!({ "name": "x" })).is_none());
        let release = Release::from_json(&json!({
            "tag_name": "v1.2.3",
            "assets": [{"name": "a.tar.gz", "browser_download_url": "https://x/a.tar.gz", "size": 12}]
        }))
        .unwrap();
        assert_eq!(release.version.to_string(), "1.2.3");
        assert_eq!(release.asset("a.tar.gz").unwrap().size, 12);
        assert!(release.asset("missing").is_none());
    }

    #[test]
    fn notes_are_trimmed_for_panels() {
        let mut rel = release("1.0.1", false);
        rel.notes =
            "<!-- comment -->\n## Fixed\n- one thing\n\n- another\n**Full Changelog**: x".into();
        let excerpt = rel.notes_excerpt(4);
        assert!(!excerpt.contains("<!--"));
        assert!(!excerpt.contains("Full Changelog"));
        assert!(excerpt.contains("one thing"));
    }
}
