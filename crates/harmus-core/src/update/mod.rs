//! The Harmus update system: release discovery, installation-source detection,
//! package-manager-aware update plans, and verified self-updates.
//!
//! Shared by `harmus update` and the TUI's `/update` command, so both report
//! the same facts and take the same path. Nothing here installs anything
//! without the caller passing `approve`, and nothing writes into a tree owned
//! by Homebrew, Nix, Docker, or a JavaScript package manager.

pub mod apply;
pub mod archive;
pub mod detect;
pub mod release;
pub mod sha256;

use crate::config::UpdateSettings;
use detect::{InstallSource, Installation};
use release::{Channel, Release};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// How the update can be carried out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Running the newest release already.
    UpToDate,
    /// This process can download, verify, and install the release.
    SelfManaged,
    /// The owning package manager runs the upgrade.
    PackageManager { command: String },
    /// The installation is immutable; the user follows these steps.
    Instructions { hint: String },
    /// Nothing can be done automatically.
    Unsupported { reason: String },
}

impl Action {
    pub fn as_str(&self) -> &'static str {
        match self {
            Action::UpToDate => "up-to-date",
            Action::SelfManaged => "self-managed",
            Action::PackageManager { .. } => "package-manager",
            Action::Instructions { .. } => "instructions",
            Action::Unsupported { .. } => "unsupported",
        }
    }

    pub fn command(&self) -> Option<&str> {
        match self {
            Action::PackageManager { command } => Some(command),
            _ => None,
        }
    }
}

/// Options for a check.
#[derive(Clone, Debug, Default)]
pub struct CheckOptions {
    /// Pin the lookup to one version instead of the newest in the channel.
    pub version: Option<String>,
    /// Override the configured channel for this check.
    pub channel: Option<Channel>,
    /// Ignore the metadata cache.
    pub force: bool,
    /// Request timeout override.
    pub timeout: Option<Duration>,
}

/// Everything a user or the TUI needs to decide about an update.
#[derive(Clone, Debug)]
pub struct UpdateStatus {
    pub current: String,
    pub channel: Channel,
    pub installation: Installation,
    pub latest: Option<Release>,
    pub update_available: bool,
    pub checked_at: Option<String>,
    /// True when the release list came from the local cache.
    pub stale: bool,
    pub error: Option<String>,
    pub action: Action,
}

impl UpdateStatus {
    pub fn latest_version(&self) -> Option<String> {
        self.latest
            .as_ref()
            .map(|release| release.version.to_string())
    }

    /// Release notes, trimmed for a panel.
    pub fn notes(&self, lines: usize) -> String {
        self.latest
            .as_ref()
            .map(|release| release.notes_excerpt(lines))
            .unwrap_or_default()
    }

    /// The command or instruction that performs the update.
    pub fn guidance(&self) -> Vec<String> {
        match &self.action {
            Action::UpToDate => vec![format!("Harmus {} is the latest release.", self.current)],
            Action::SelfManaged => vec![
                "harmus update --yes".to_string(),
                "downloads the release, verifies its SHA-256, and replaces the binaries atomically"
                    .to_string(),
            ],
            Action::PackageManager { command } => vec![command.clone()],
            Action::Instructions { hint } => vec![hint.clone()],
            Action::Unsupported { reason } => vec![reason.clone()],
        }
    }

    /// One-line notice for a startup check, or `None` when there is nothing to
    /// say.
    pub fn notice(&self) -> Option<String> {
        if !self.update_available {
            return None;
        }
        let latest = self.latest_version()?;
        Some(format!(
            "Harmus {latest} is available (installed {}). Run `harmus update` for details.",
            self.current
        ))
    }

    /// Terminal rendering shared by the CLI and the TUI panel.
    pub fn render(&self) -> String {
        let mut out = String::from("Harmus Update\n\n");
        out.push_str(&format!("Installed version: {}\n", self.current));
        out.push_str(&format!(
            "Latest version:    {}\n",
            self.latest_version()
                .unwrap_or_else(|| "unknown".to_string())
        ));
        out.push_str(&format!(
            "Installation:      {} ({})\n",
            self.installation.source.display(),
            self.installation.prefix.display()
        ));
        out.push_str(&format!("Channel:           {}\n", self.channel));
        if let Some(checked) = &self.checked_at {
            out.push_str(&format!(
                "Checked:           {checked}{}\n",
                if self.stale { " (cached)" } else { "" }
            ));
        }
        out.push('\n');
        if let Some(error) = &self.error {
            out.push_str(&format!("Could not check for updates: {error}\n"));
            out.push_str("The installed version is unchanged.\n");
            if let Some(latest) = &self.latest {
                out.push_str(&format!(
                    "\nNewest version known from the local cache: {}\n",
                    latest.version
                ));
            }
            return out;
        }
        if self.latest.is_none() {
            out.push_str("No release metadata yet: run `harmus update --check` when online.\n");
            return out;
        }
        if !self.update_available {
            out.push_str("You are running the latest release.\n");
            return out;
        }
        out.push_str("An update is available.\n");
        let notes = self.notes(12);
        if !notes.is_empty() {
            out.push_str("\nWhat's new:\n");
            for line in notes.lines() {
                out.push_str(&format!("  {line}\n"));
            }
        }
        out.push('\n');
        match &self.action {
            Action::SelfManaged => {
                out.push_str("Run: harmus update --yes\n");
                out.push_str("The download is checksum-verified before anything is replaced.\n");
            }
            Action::PackageManager { command } => {
                out.push_str(&format!("Run: {command}\n"));
            }
            Action::Instructions { hint } => {
                out.push_str(hint);
                out.push('\n');
            }
            Action::Unsupported { reason } => {
                out.push_str(&format!("Cannot update automatically: {reason}\n"));
            }
            Action::UpToDate => {}
        }
        out
    }

    pub fn to_json(&self) -> Value {
        json!({
            "current": self.current,
            "channel": self.channel.as_str(),
            "installation": self.installation.to_json(),
            "latest": self.latest_version(),
            "updateAvailable": self.update_available,
            "checkedAt": self.checked_at,
            "stale": self.stale,
            "error": self.error,
            "action": self.action.as_str(),
            "command": self.action.command(),
            "guidance": self.guidance(),
            "notes": self.notes(12),
            "assets": self
                .latest
                .as_ref()
                .map(|release| release
                    .assets
                    .iter()
                    .map(|asset| json!({ "name": asset.name, "size": asset.size }))
                    .collect::<Vec<_>>())
                .unwrap_or_default(),
        })
    }
}

fn channel_for(settings: &UpdateSettings, requested: Option<Channel>) -> Channel {
    requested
        .or_else(|| Channel::parse(&settings.channel))
        .unwrap_or(Channel::Stable)
}

fn platform_available(release: &Release) -> bool {
    match release::current_target() {
        Some(target) => release
            .asset(&release::archive_name(&release.version.to_string(), target))
            .is_some(),
        None => false,
    }
}

/// The plan for `source`, given whether a newer release exists.
fn action_for(
    source: InstallSource,
    available: bool,
    platform_build: bool,
    read_only: bool,
) -> Action {
    if !available {
        return Action::UpToDate;
    }
    if read_only {
        return Action::Instructions {
            hint: "This Harmus tree is managed outside the updater (a source checkout or a                    packager build). Update it the way it was installed:\n  git pull, then \
                   cd crates && cargo build --release\nHarmus will not replace these files."
                .to_string(),
        };
    }
    match source {
        InstallSource::OfficialInstaller => Action::SelfManaged,
        InstallSource::Npm
        | InstallSource::Bun
        | InstallSource::Pnpm
        | InstallSource::Yarn
        | InstallSource::Homebrew => Action::PackageManager {
            command: source
                .upgrade_command()
                .map(|words| words.join(" "))
                .unwrap_or_default(),
        },
        InstallSource::Nix => {
            if platform_build {
                Action::Instructions {
                    hint: "Nix owns this installation. Update declaratively:\n  nix profile upgrade '.*harmus.*'\n  or, for a flake input: nix flake update harmus\nthen re-run `nix profile install` or `home-manager switch`.\nHarmus never writes into /nix/store.".to_string(),
                }
            } else {
                Action::Unsupported {
                    reason: "no release build exists for this platform".to_string(),
                }
            }
        }
        InstallSource::Docker => Action::Instructions {
            hint: "This process runs inside an immutable container image. Update on the host:\n  docker pull ghcr.io/fumaly/harmus:latest\nthen start a new container. Harmus does not modify a running image.".to_string(),
        },
        InstallSource::Manual | InstallSource::Unknown => Action::Instructions {
            hint: format!(
                "This installation is not managed by a package manager Harmus can update.\nDownload the archive for your platform from\n  https://github.com/{}/releases\nand replace the binaries in the directory that holds harmus-core.\n`harmus update --yes` replaces them in place and needs no elevated rights.",
                release::repo()
            ),
        },
    }
}

/// Freshness of the cached release list.
pub fn cache_is_fresh(settings: &UpdateSettings) -> bool {
    if settings.check_interval_hours == 0 {
        return false;
    }
    let Some(cached) = release::cached_releases(Channel::Stable) else {
        return false;
    };
    let Some(checked) = parse_iso_seconds(&cached.checked_at) else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now.saturating_sub(checked) < settings.check_interval_hours.saturating_mul(3600)
}

/// Parse the `YYYY-MM-DDTHH:MM:SSZ` timestamps written by `util::timestamp_iso`.
fn parse_iso_seconds(text: &str) -> Option<u64> {
    let mut parts = text.split(['-', 'T', ':', 'Z']);
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next()?.parse().ok()?;
    let second: i64 = parts.next()?.parse().ok()?;
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(seconds).ok()
}

/// Check for a newer release without installing anything.
pub fn check(settings: &UpdateSettings, options: &CheckOptions) -> UpdateStatus {
    let channel = channel_for(settings, options.channel);
    let installation = detect::detect();
    let current_text = crate::VERSION.to_string();
    let current = release::Version::parse(&current_text);
    let mut status = UpdateStatus {
        current: current_text,
        channel,
        installation,
        latest: None,
        update_available: false,
        checked_at: None,
        stale: false,
        error: None,
        action: Action::UpToDate,
    };

    if !settings.enabled {
        status.error = Some("update checks are disabled (updates.enabled = false)".to_string());
        status.action = Action::Unsupported {
            reason: "update checks are disabled in the configuration".to_string(),
        };
        return status;
    }

    let pinned = options
        .version
        .as_deref()
        .and_then(release::Version::parse)
        .map(|version| version.to_string());

    if let Some(pinned) = pinned {
        match release::fetch_release(&pinned, options.timeout) {
            Ok(found) => {
                status.latest = Some(found);
                status.checked_at = Some(crate::util::timestamp_iso());
            }
            Err(error) => {
                status.error = Some(error.message());
                status.action = Action::Unsupported {
                    reason: "the requested release could not be fetched".to_string(),
                };
                return status;
            }
        }
    } else {
        let use_cache = !options.force && cache_is_fresh(settings);
        let fetched = if use_cache {
            release::cached_releases(channel).map(|cached| release::Fetched {
                stale: true,
                ..cached
            })
        } else {
            match release::fetch_releases(channel, options.timeout) {
                Ok(fetched) => Some(fetched),
                Err(error) => {
                    status.error = Some(error.message());
                    // A cached list still shows what is out there.
                    if let Some(cached) = release::cached_releases(channel) {
                        status.latest = release::newest(&cached.releases).cloned();
                        status.checked_at = Some(cached.checked_at);
                        status.stale = true;
                        if let (Some(current), Some(latest)) = (&current, &status.latest) {
                            status.update_available = latest.version > *current;
                        }
                    }
                    status.action = if status.latest.is_none() {
                        Action::Unsupported {
                            reason: "release metadata is unavailable".to_string(),
                        }
                    } else if status.update_available {
                        action_for(
                            status.installation.source,
                            true,
                            true,
                            status.installation.read_only,
                        )
                    } else {
                        Action::UpToDate
                    };
                    return status;
                }
            }
        };
        if let Some(fetched) = fetched {
            status.checked_at = Some(fetched.checked_at);
            status.stale = fetched.stale;
            status.latest = release::newest(&fetched.releases).cloned();
        }
    }

    let Some(latest) = status.latest.clone() else {
        status.error = Some("no release matched the channel".to_string());
        status.action = Action::Unsupported {
            reason: "no release matched the channel".to_string(),
        };
        return status;
    };
    status.update_available = current
        .as_ref()
        .map(|current| latest.version > *current)
        .unwrap_or(true);
    status.action = action_for(
        status.installation.source,
        status.update_available,
        platform_available(&latest),
        status.installation.read_only,
    );
    status
}

/// Status assembled from the local cache only, without a network request.
pub fn status_from_cache(settings: &UpdateSettings, channel: Option<Channel>) -> UpdateStatus {
    let channel = channel_for(settings, channel);
    let installation = detect::detect();
    let mut status = UpdateStatus {
        current: crate::VERSION.to_string(),
        channel,
        installation,
        latest: None,
        update_available: false,
        checked_at: None,
        stale: true,
        error: None,
        action: Action::UpToDate,
    };
    let Some(cached) = release::cached_releases(channel) else {
        status.action = Action::Unsupported {
            reason: "no release metadata is cached yet; run `harmus update --check`".to_string(),
        };
        return status;
    };
    status.checked_at = Some(cached.checked_at);
    status.latest = release::newest(&cached.releases).cloned();
    if let (Some(current), Some(latest)) = (
        release::Version::parse(&status.current),
        status.latest.as_ref(),
    ) {
        status.update_available = latest.version > current;
    }
    status.action = action_for(
        status.installation.source,
        status.update_available,
        status
            .latest
            .as_ref()
            .map(platform_available)
            .unwrap_or(false),
        status.installation.read_only,
    );
    status
}

/// Whether a startup update check should run now, based on the cache age.
pub fn check_due(settings: &UpdateSettings) -> bool {
    settings.enabled && settings.startup_check && !release::offline() && !cache_is_fresh(settings)
}

/// Carry out the update plan. Package-manager commands run only with `approve`.
pub fn run(
    status: &UpdateStatus,
    approve: bool,
    progress: apply::Progress<'_>,
) -> Result<String, String> {
    match &status.action {
        Action::UpToDate => Ok(format!(
            "Harmus {} is already the newest release in the {} channel.",
            status.current, status.channel
        )),
        Action::SelfManaged => {
            let latest = status
                .latest
                .as_ref()
                .ok_or_else(|| "no release to install".to_string())?;
            if !approve {
                return Err("the update needs explicit approval (pass --yes)".to_string());
            }
            let report = apply::apply(&status.installation, latest, progress)?;
            Ok(format!(
                "Harmus updated: {} -> {} ({} verified, sha256 {})\nRestart Harmus to use the new version.\nPrevious binaries: {}\nRoll back with: harmus update --rollback",
                report.from,
                report.to,
                report.asset,
                report.sha256,
                report
                    .backup
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "(none)".to_string())
            ))
        }
        Action::PackageManager { command } => {
            if !approve {
                return Err(format!("run: {command}"));
            }
            progress(&format!("running {command}"));
            let mut parts = command.split_whitespace();
            let program = parts
                .next()
                .ok_or_else(|| "the package manager command is empty".to_string())?;
            let args: Vec<&str> = parts.collect();
            let exit = std::process::Command::new(program)
                .args(&args)
                .status()
                .map_err(|e| format!("could not run {program}: {e}"))?;
            if !exit.success() {
                return Err(format!(
                    "`{command}` failed with {exit}. The installed version is unchanged."
                ));
            }
            Ok(format!(
                "`{command}` finished. Run `harmus version` to confirm the new version."
            ))
        }
        Action::Instructions { hint } => Ok(hint.clone()),
        Action::Unsupported { reason } => Err(reason.clone()),
    }
}

/// Revert the most recent self-managed update.
pub fn rollback(installation: &Installation) -> Result<String, String> {
    let report = apply::rollback(installation)?;
    Ok(format!(
        "Restored Harmus {} from {}",
        report.restored,
        report.backup.display()
    ))
}

/// Executable name with the platform extension.
pub fn exe_name(name: &str) -> String {
    apply::exe_name(name)
}

/// Whether `prefix` is the installation this process may write to.
pub fn is_own_prefix(prefix: &Path) -> bool {
    detect::install_prefix(&detect::detect().exe).0 == prefix
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> UpdateSettings {
        UpdateSettings::default()
    }

    #[test]
    fn timestamp_parsing_round_trips() {
        let now = crate::util::timestamp_iso();
        let seconds = parse_iso_seconds(&now).expect("parse");
        assert!(seconds > 1_600_000_000, "got {seconds} from {now}");
        assert!(parse_iso_seconds("not-a-date").is_none());
    }

    #[test]
    fn package_managers_own_their_updates() {
        assert_eq!(
            action_for(InstallSource::Homebrew, true, true, false).command(),
            Some("brew upgrade harmus")
        );
        assert_eq!(
            action_for(InstallSource::Npm, true, true, false).command(),
            Some("npm install -g @fumaly/harmus@latest")
        );
        assert_eq!(
            action_for(InstallSource::Bun, true, true, false).command(),
            Some("bun add -g @fumaly/harmus@latest")
        );
        assert_eq!(
            action_for(InstallSource::OfficialInstaller, true, true, false),
            Action::SelfManaged
        );
    }

    #[test]
    fn immutable_installations_get_instructions_not_commands() {
        assert!(matches!(
            action_for(InstallSource::Nix, true, true, false),
            Action::Instructions { .. }
        ));
        assert!(matches!(
            action_for(InstallSource::Docker, true, true, false),
            Action::Instructions { .. }
        ));
        assert!(matches!(
            action_for(InstallSource::Manual, true, true, false),
            Action::Instructions { .. }
        ));
    }

    #[test]
    fn nothing_to_do_reports_up_to_date() {
        assert_eq!(
            action_for(InstallSource::Npm, false, true, false),
            Action::UpToDate
        );
    }

    #[test]
    fn disabled_checks_do_not_hit_the_network() {
        let mut settings = settings();
        settings.enabled = false;
        let status = check(&settings, &CheckOptions::default());
        assert!(status.error.is_some());
        assert!(!status.update_available);
        assert!(matches!(status.action, Action::Unsupported { .. }));
    }

    #[test]
    fn offline_checks_report_an_error_but_stay_safe() {
        let mut settings = settings();
        settings.enabled = true;
        std::env::set_var("HARMUS_UPDATE_OFFLINE", "1");
        std::env::set_var(
            "HARMUS_UPDATE_CACHE_DIR",
            std::env::temp_dir().join(format!("harmus-cache-{}", crate::util::short_id())),
        );
        let status = check(&settings, &CheckOptions::default());
        std::env::remove_var("HARMUS_UPDATE_OFFLINE");
        assert!(status.error.is_some());
        assert!(!status.update_available);
        assert_eq!(status.current, crate::VERSION);
    }

    #[test]
    fn self_managed_updates_require_approval() {
        let installation = detect::Installation {
            source: InstallSource::OfficialInstaller,
            prefix: std::path::PathBuf::from("/tmp/harmus-test-prefix"),
            bin_dir: std::path::PathBuf::from("/tmp/harmus-test-prefix/bin"),
            evidence: vec![],
            installed_version: Some("1.0.0".into()),
            read_only: false,
            exe: std::path::PathBuf::from("/tmp/harmus-test-prefix/bin/harmus-core"),
        };
        let status = UpdateStatus {
            current: "1.0.0".into(),
            channel: Channel::Stable,
            installation,
            latest: Some(Release {
                version: release::Version::parse("1.0.1").unwrap(),
                tag: "v1.0.1".into(),
                prerelease: false,
                draft: false,
                notes: "- fixed things".into(),
                published_at: String::new(),
                assets: vec![],
            }),
            update_available: true,
            checked_at: None,
            stale: false,
            error: None,
            action: Action::SelfManaged,
        };
        let mut log = Vec::new();
        let result = run(&status, false, &mut |step| log.push(step.to_string()));
        assert!(result.is_err());
        assert!(log.is_empty(), "nothing may run without approval");
    }

    #[test]
    fn notice_is_only_emitted_when_an_update_exists() {
        let installation = detect::Installation {
            source: InstallSource::OfficialInstaller,
            prefix: std::path::PathBuf::from("/tmp/harmus"),
            bin_dir: std::path::PathBuf::from("/tmp/harmus/bin"),
            evidence: vec![],
            installed_version: None,
            read_only: false,
            exe: std::path::PathBuf::from("/tmp/harmus/bin/harmus-core"),
        };
        let mut status = UpdateStatus {
            current: "1.0.0".into(),
            channel: Channel::Stable,
            installation,
            latest: None,
            update_available: false,
            checked_at: None,
            stale: false,
            error: None,
            action: Action::UpToDate,
        };
        assert!(status.notice().is_none());
        status.update_available = true;
        status.latest = Some(Release {
            version: release::Version::parse("1.0.1").unwrap(),
            tag: "v1.0.1".into(),
            prerelease: false,
            draft: false,
            notes: "- fixed things".into(),
            published_at: String::new(),
            assets: vec![],
        });
        assert!(status.notice().unwrap().contains("1.0.1"));
        assert!(status.render().contains("An update is available."));
        assert!(status.to_json()["updateAvailable"].as_bool().unwrap());
    }
}
