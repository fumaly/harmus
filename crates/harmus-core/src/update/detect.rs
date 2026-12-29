//! Installation-source detection.
//!
//! The updater must never write into a tree another tool owns, so it first
//! works out *how* Harmus was installed. Detection is evidence-based: an
//! explicit marker left by an installer, the executable path, the image the
//! process runs in, and the layout only one installer produces. A version
//! string is never used as evidence.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Who owns this installation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallSource {
    Npm,
    Bun,
    Pnpm,
    Yarn,
    Homebrew,
    Nix,
    Docker,
    /// `install.sh` / `install.ps1` (the archive installer).
    OfficialInstaller,
    /// Binaries placed on PATH by hand or by another tool.
    Manual,
    Unknown,
}

impl InstallSource {
    pub fn as_str(self) -> &'static str {
        match self {
            InstallSource::Npm => "npm",
            InstallSource::Bun => "bun",
            InstallSource::Pnpm => "pnpm",
            InstallSource::Yarn => "yarn",
            InstallSource::Homebrew => "homebrew",
            InstallSource::Nix => "nix",
            InstallSource::Docker => "docker",
            InstallSource::OfficialInstaller => "install.sh",
            InstallSource::Manual => "manual",
            InstallSource::Unknown => "unknown",
        }
    }

    /// Human-readable name for the update report.
    pub fn display(self) -> &'static str {
        match self {
            InstallSource::Npm => "npm",
            InstallSource::Bun => "Bun",
            InstallSource::Pnpm => "pnpm",
            InstallSource::Yarn => "Yarn",
            InstallSource::Homebrew => "Homebrew",
            InstallSource::Nix => "Nix",
            InstallSource::Docker => "Docker",
            InstallSource::OfficialInstaller => "Official Installer",
            InstallSource::Manual => "Manual binary",
            InstallSource::Unknown => "Unknown",
        }
    }

    pub fn parse(value: &str) -> Option<InstallSource> {
        match value.trim().to_ascii_lowercase().as_str() {
            "npm" => Some(InstallSource::Npm),
            "bun" => Some(InstallSource::Bun),
            "pnpm" => Some(InstallSource::Pnpm),
            "yarn" => Some(InstallSource::Yarn),
            "homebrew" | "brew" => Some(InstallSource::Homebrew),
            "nix" | "nixos" => Some(InstallSource::Nix),
            "docker" | "container" => Some(InstallSource::Docker),
            "install.sh" | "installer" | "official" => Some(InstallSource::OfficialInstaller),
            "manual" => Some(InstallSource::Manual),
            "unknown" => Some(InstallSource::Unknown),
            _ => None,
        }
    }

    /// A JavaScript package manager owns the installation and updates through
    /// its own command.
    pub fn is_js_package_manager(self) -> bool {
        matches!(
            self,
            InstallSource::Npm | InstallSource::Bun | InstallSource::Pnpm | InstallSource::Yarn
        )
    }

    /// The installation can be replaced by this updater directly.
    pub fn is_self_managed(self) -> bool {
        matches!(
            self,
            InstallSource::OfficialInstaller | InstallSource::Manual | InstallSource::Unknown
        )
    }

    /// The owning package manager's upgrade command, when it has one.
    pub fn upgrade_command(self) -> Option<Vec<String>> {
        let words: &[&str] = match self {
            InstallSource::Npm => &["npm", "install", "-g", "@fumaly/harmus@latest"],
            InstallSource::Bun => &["bun", "add", "-g", "@fumaly/harmus@latest"],
            InstallSource::Pnpm => &["pnpm", "add", "-g", "@fumaly/harmus@latest"],
            InstallSource::Yarn => &["yarn", "global", "add", "@fumaly/harmus@latest"],
            InstallSource::Homebrew => &["brew", "upgrade", "harmus"],
            InstallSource::Docker => &["docker", "pull", "ghcr.io/fumaly/harmus:latest"],
            _ => return None,
        };
        Some(words.iter().map(|word| word.to_string()).collect())
    }
}

impl std::fmt::Display for InstallSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A detected installation.
#[derive(Clone, Debug)]
pub struct Installation {
    pub source: InstallSource,
    /// Install root (`~/.harmus`, a Homebrew prefix, a node_modules package…).
    pub prefix: PathBuf,
    /// Directory holding the executables.
    pub bin_dir: PathBuf,
    /// How the source was determined, for `--json` and `doctor`.
    pub evidence: Vec<String>,
    /// Version recorded at install time, when a marker file has one.
    pub installed_version: Option<String>,
    /// The tree is managed elsewhere (a source checkout, a packager build):
    /// the updater reports what to do but never replaces files.
    pub read_only: bool,
    /// Path of the running executable.
    pub exe: PathBuf,
}

impl Installation {
    pub fn is_self_managed(&self) -> bool {
        self.source.is_self_managed()
    }

    /// Metadata file the official installer writes.
    pub fn marker_path(&self) -> PathBuf {
        self.prefix.join("install.json")
    }

    pub fn to_json(&self) -> Value {
        json!({
            "source": self.source.as_str(),
            "display": self.source.display(),
            "prefix": self.prefix.to_string_lossy(),
            "binDir": self.bin_dir.to_string_lossy(),
            "exe": self.exe.to_string_lossy(),
            "installedVersion": self.installed_version,
            "selfManaged": self.is_self_managed(),
            "readOnly": self.read_only,
            "evidence": self.evidence,
        })
    }
}

fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("harmus-core"))
}

/// The directory the running binary lives in, with symlinks resolved on a
/// best-effort basis so a `~/.harmus/bin/harmus-core` symlink still reports the
/// real install root.
fn exe_dir(exe: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    resolved
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Install root: an explicit override, else the parent of the binary directory
/// when that binary sits in a `bin` directory, else the binary directory.
pub fn install_prefix(exe: &Path) -> (PathBuf, PathBuf) {
    if let Some(prefix) = std::env::var_os("HARMUS_INSTALL_PREFIX") {
        let prefix = PathBuf::from(prefix);
        let bin = prefix.join("bin");
        return (prefix, bin);
    }
    let bin = exe_dir(exe);
    let name = bin.file_name().map(|n| n.to_string_lossy().to_string());
    let prefix = match name.as_deref() {
        Some("bin") | Some(".bin") => bin
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| bin.clone()),
        _ => bin.clone(),
    };
    (prefix, bin)
}

struct Marker {
    method: Option<InstallSource>,
    version: Option<String>,
    prefix: Option<PathBuf>,
    read_only: bool,
}

fn read_marker(prefix: &Path) -> Marker {
    let mut marker = Marker {
        method: None,
        version: None,
        prefix: None,
        read_only: false,
    };
    for candidate in [
        prefix.join("install.json"),
        prefix.join(".harmus-install.json"),
    ] {
        let Ok(text) = std::fs::read_to_string(&candidate) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        marker.method = value
            .get("method")
            .or_else(|| value.get("installMethod"))
            .and_then(Value::as_str)
            .and_then(InstallSource::parse);
        marker.version = value
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string);
        marker.prefix = value
            .get("prefix")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        marker.read_only = value
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if marker.method.is_some() {
            break;
        }
    }
    marker
}

fn path_contains(path: &str, needle: &str) -> bool {
    path.to_ascii_lowercase().contains(needle)
}

/// JavaScript package manager that owns a `node_modules` installation.
fn js_package_manager(path: &str) -> InstallSource {
    if path_contains(path, "/.bun/") || path_contains(path, "bun/install/global") {
        InstallSource::Bun
    } else if path_contains(path, "/.pnpm/") || path_contains(path, "/pnpm/global") {
        InstallSource::Pnpm
    } else if path_contains(path, ".yarn/") || path_contains(path, "/yarn/global") {
        InstallSource::Yarn
    } else {
        // A `node_modules` path with no manager marker is npm's global root:
        // npm is the only manager that installs there without a private store.
        InstallSource::Npm
    }
}

fn is_homebrew_path(path: &str) -> bool {
    path_contains(path, "/cellar/harmus")
        || path_contains(path, "/opt/homebrew/")
        || path_contains(path, "/home/linuxbrew/")
        || path_contains(path, "/usr/local/opt/harmus")
}

fn is_nix_path(path: &str) -> bool {
    path.starts_with("/nix/store/") || path_contains(path, "/nix/store/")
}

fn in_docker() -> bool {
    if Path::new("/.dockerenv").exists() {
        return true;
    }
    std::fs::read_to_string("/proc/1/cgroup")
        .map(|text| {
            text.contains("docker")
                || text.contains("kubepods")
                || text.contains("containerd")
                || text.contains("podman")
        })
        .unwrap_or(false)
}

fn under_home(path: &Path) -> bool {
    path.starts_with(crate::util::home_dir())
}

/// Detect the installation that owns the running binary.
pub fn detect() -> Installation {
    let exe = current_exe();
    let (prefix, bin_dir) = install_prefix(&exe);
    let exe_text = exe.to_string_lossy().to_string();
    let prefix_text = prefix.to_string_lossy().to_string();
    let marker = read_marker(&prefix);
    let mut evidence = Vec::new();

    // 1. An explicit method — the Docker image sets this, and tests use it.
    let explicit = std::env::var("HARMUS_INSTALL_METHOD")
        .ok()
        .and_then(|value| InstallSource::parse(&value))
        .or_else(|| {
            std::env::var("HARMUS_LAUNCHER")
                .ok()
                .and_then(|value| InstallSource::parse(&value))
        });
    if let Some(source) = explicit {
        evidence.push("HARMUS_INSTALL_METHOD".to_string());
        return Installation {
            source,
            prefix,
            bin_dir,
            evidence,
            installed_version: marker.version,
            read_only: marker.read_only,
            exe,
        };
    }

    // 2. A marker written by an installer.
    if let Some(source) = marker.method {
        evidence.push(format!("marker {}", prefix.join("install.json").display()));
        let marker_prefix = marker.prefix.clone();
        return Installation {
            source,
            prefix: marker_prefix.unwrap_or(prefix),
            bin_dir,
            evidence,
            installed_version: marker.version,
            read_only: marker.read_only,
            exe,
        };
    }

    // 3. Immutable stores first: those paths can never be replaced in place.
    let (source, evidence_text) = if is_nix_path(&exe_text) {
        (InstallSource::Nix, "executable under /nix/store")
    } else if path_contains(&exe_text, "node_modules")
        || path_contains(&exe_text, "/.bin/")
        || path_contains(&prefix_text, "node_modules")
    {
        let manager = js_package_manager(&format!("{exe_text} {prefix_text}"));
        (manager, "executable inside node_modules")
    } else if is_homebrew_path(&exe_text) || is_homebrew_path(&prefix_text) {
        (
            InstallSource::Homebrew,
            "executable inside a Homebrew prefix",
        )
    } else if in_docker() && !under_home(&prefix) {
        (
            InstallSource::Docker,
            "container environment outside the home directory",
        )
    } else if prefix.join("lib").join("harmus.js").exists() {
        // The bundled layout only the official installer produces.
        (InstallSource::OfficialInstaller, "bundled install layout")
    } else if prefix.file_name().map(|n| n == ".harmus").unwrap_or(false) {
        (InstallSource::OfficialInstaller, "prefix is ~/.harmus")
    } else {
        (
            InstallSource::Manual,
            "no installer or package-manager markers",
        )
    };
    evidence.push(evidence_text.to_string());

    Installation {
        source,
        prefix,
        bin_dir,
        evidence,
        installed_version: marker.version,
        read_only: marker.read_only,
        exe,
    }
}

/// Mark a tree as managed elsewhere, so the updater only reports instructions.
pub fn write_read_only_marker(prefix: &Path, reason: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(prefix)?;
    let path = prefix.join("install.json");
    let value = json!({
        "method": "manual",
        "readOnly": true,
        "reason": reason,
        "prefix": prefix.to_string_lossy(),
        "installedAt": crate::util::timestamp_iso(),
    });
    std::fs::write(&path, format!("{value}\n"))
}

/// Write (or refresh) the installer marker. Preserves fields written earlier,
/// so an update records the new version without losing the install method.
pub fn write_marker(prefix: &Path, source: InstallSource, version: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(prefix)?;
    let path = prefix.join("install.json");
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({}));
    if !value.is_object() {
        value = json!({});
    }
    let object = value.as_object_mut().expect("object");
    object.insert("method".into(), json!(source.as_str()));
    object.insert("version".into(), json!(version));
    object.insert("prefix".into(), json!(prefix.to_string_lossy()));
    object.insert("updatedAt".into(), json!(crate::util::timestamp_iso()));
    object
        .entry("installedAt")
        .or_insert_with(|| json!(crate::util::timestamp_iso()));
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, format!("{value}\n"))?;
    std::fs::rename(&temp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manager_paths_are_identified() {
        assert_eq!(
            js_package_manager("/Users/x/.bun/install/global/node_modules/@fumaly/harmus/bin"),
            InstallSource::Bun
        );
        assert_eq!(
            js_package_manager("/home/x/.local/share/pnpm/global/5/node_modules/@fumaly/harmus"),
            InstallSource::Pnpm
        );
        assert_eq!(
            js_package_manager("/usr/local/share/.config/yarn/global/node_modules/@fumaly/harmus"),
            InstallSource::Yarn
        );
        assert_eq!(
            js_package_manager("/usr/local/lib/node_modules/@fumaly/harmus/bin"),
            InstallSource::Npm
        );
    }

    #[test]
    fn immutable_and_system_prefixes_are_recognised() {
        assert!(is_nix_path("/nix/store/abc-harmus-1.0.0/bin/harmus-core"));
        assert!(!is_nix_path("/home/x/.harmus/bin/harmus-core"));
        assert!(is_homebrew_path(
            "/opt/homebrew/Cellar/harmus/1.0.0/bin/harmus-core"
        ));
        assert!(!is_homebrew_path("/home/x/.harmus/bin/harmus-core"));
    }

    #[test]
    fn upgrade_commands_match_the_owner() {
        assert_eq!(
            InstallSource::Npm.upgrade_command().unwrap().join(" "),
            "npm install -g @fumaly/harmus@latest"
        );
        assert_eq!(
            InstallSource::Homebrew.upgrade_command().unwrap().join(" "),
            "brew upgrade harmus"
        );
        assert!(InstallSource::Nix.upgrade_command().is_none());
        assert!(InstallSource::OfficialInstaller.upgrade_command().is_none());
    }

    #[test]
    fn ownership_flags_are_exclusive() {
        assert!(InstallSource::Npm.is_js_package_manager());
        assert!(!InstallSource::Npm.is_self_managed());
        assert!(InstallSource::OfficialInstaller.is_self_managed());
        assert!(!InstallSource::Homebrew.is_self_managed());
        assert!(!InstallSource::Nix.is_self_managed());
        assert!(!InstallSource::Docker.is_self_managed());
    }

    #[test]
    fn marker_round_trip_keeps_the_install_method() {
        let dir = std::env::temp_dir().join(format!("harmus-marker-{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_marker(&dir, InstallSource::OfficialInstaller, "1.0.0").unwrap();
        write_marker(&dir, InstallSource::OfficialInstaller, "1.0.1").unwrap();
        let marker = read_marker(&dir);
        assert_eq!(marker.method, Some(InstallSource::OfficialInstaller));
        assert_eq!(marker.version.as_deref(), Some("1.0.1"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
