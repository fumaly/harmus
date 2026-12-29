//! Applying an update to a self-managed installation.
//!
//! Order matters and is deliberate: download, verify the checksum, extract into
//! a staging directory, verify the staged binary reports the expected version,
//! and only then move the old tree aside. The previous binaries are kept so a
//! failed swap can restore them and a later `--rollback` can undo a good one.

use super::archive;
use super::detect::{self, Installation};
use super::release::{self, Release};
use super::sha256;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Top-level directories of an install prefix that an update replaces.
const MANAGED_DIRS: [&str; 3] = ["bin", "lib", "share"];
const SUM_ASSETS: [&str; 2] = ["SHA256SUMS", "SHA256SUMS.txt"];

pub type Progress<'a> = &'a mut dyn FnMut(&str);

#[derive(Debug)]
pub struct ApplyReport {
    pub from: String,
    pub to: String,
    pub asset: String,
    pub sha256: String,
    pub prefix: PathBuf,
    pub backup: Option<PathBuf>,
    pub steps: Vec<String>,
}

#[derive(Debug)]
pub struct RollbackReport {
    pub restored: String,
    pub backup: PathBuf,
}

#[cfg(unix)]
pub fn exe_name(name: &str) -> String {
    name.to_string()
}

#[cfg(windows)]
pub fn exe_name(name: &str) -> String {
    format!("{name}.exe")
}

/// Version reported by a `harmus-core` executable.
pub fn binary_version(binary: &Path) -> Option<String> {
    let output = std::process::Command::new(binary)
        .arg("version")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .find_map(|word| release::Version::parse(word).map(|v| v.to_string()))
}

fn download(url: &str, dest: &Path, progress: Progress<'_>) -> Result<u64, String> {
    progress(&format!(
        "downloading {}",
        url.rsplit('/').next().unwrap_or(url)
    ));
    let partial = dest.with_extension("part");
    let mut written: u64 = 0;
    if let Some(path) = url.strip_prefix("file://") {
        let mut source = fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut out =
            fs::File::create(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
        written = std::io::copy(&mut source, &mut out).map_err(|e| format!("{path}: {e}"))?;
        out.flush().ok();
    } else {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .build();
        let response = agent
            .get(url)
            .set("User-Agent", release::USER_AGENT)
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(code, _) => format!("download failed: HTTP {code}"),
                ureq::Error::Transport(detail) => format!("download failed: {detail}"),
            })?;
        let mut out =
            fs::File::create(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
        let mut reader = response.into_reader();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut last_report = 0u64;
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|e| format!("download interrupted: {e}"))?;
            if read == 0 {
                break;
            }
            out.write_all(&buffer[..read])
                .map_err(|e| format!("{}: {e}", partial.display()))?;
            written += read as u64;
            if written - last_report >= 8 * 1024 * 1024 {
                last_report = written;
                progress(&format!("downloaded {} MB", written / (1024 * 1024)));
            }
        }
        out.flush().ok();
    }
    if written == 0 {
        let _ = fs::remove_file(&partial);
        return Err("download produced an empty file".to_string());
    }
    fs::rename(&partial, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(written)
}

fn fetch_text(url: &str) -> Result<String, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", release::USER_AGENT)
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("checksum download failed: HTTP {code}"),
            ureq::Error::Transport(detail) => format!("checksum download failed: {detail}"),
        })?;
    response
        .into_string()
        .map_err(|e| format!("checksum download failed: {e}"))
}

fn asset_url(release: &Release, name: &str) -> Option<String> {
    release
        .asset(name)
        .map(|asset| asset.url.clone())
        .or_else(|| Some(release::download_url(&release.tag, name)))
}

/// Expected digest for `asset_name`, read from the release's checksum asset.
fn expected_digest(release: &Release, asset_name: &str) -> Result<String, String> {
    let mut failures = Vec::new();
    for sums_name in SUM_ASSETS {
        let Some(url) = asset_url(release, sums_name) else {
            continue;
        };
        match fetch_text(&url) {
            Ok(text) => {
                let sums = sha256::parse_sums(&text);
                if let Some(digest) = sha256::expected_for(&sums, asset_name) {
                    return Ok(digest.to_string());
                }
                failures.push(format!("{sums_name} does not list {asset_name}"));
            }
            Err(error) => failures.push(error),
        }
    }
    let per_file = format!("{asset_name}.sha256");
    if let Some(url) = asset_url(release, &per_file) {
        match fetch_text(&url) {
            Ok(text) => {
                let sums = sha256::parse_sums(&text);
                if let Some((hash, _)) = sums.first() {
                    return Ok(hash.clone());
                }
                failures.push(format!("{per_file} is empty"));
            }
            Err(error) => failures.push(error),
        }
    }
    Err(format!(
        "release {} publishes no usable checksum for {asset_name} ({})",
        release.tag,
        failures.join("; ")
    ))
}

fn move_aside(prefix: &Path, items: &[String], backup: &Path) -> Result<(), String> {
    for item in items {
        let source = prefix.join(item);
        if !source.exists() {
            continue;
        }
        let target = backup.join(item);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if target.exists() {
            fs::remove_dir_all(&target)
                .or_else(|_| fs::remove_file(&target))
                .map_err(|e| format!("{}: {e}", target.display()))?;
        }
        fs::rename(&source, &target).map_err(|e| {
            format!(
                "could not move {} aside to {}: {e}",
                source.display(),
                target.display()
            )
        })?;
    }
    Ok(())
}

fn install_items(staged: &Path, prefix: &Path) -> Result<Vec<String>, String> {
    let mut installed = Vec::new();
    for item in MANAGED_DIRS {
        let source = staged.join(item);
        if !source.exists() {
            continue;
        }
        let target = prefix.join(item);
        fs::rename(&source, &target)
            .map_err(|e| format!("could not install {}: {e}", target.display()))?;
        installed.push(item.to_string());
    }
    Ok(installed)
}

fn prune_backups(prefix: &Path, keep: Option<&Path>) {
    let Ok(entries) = fs::read_dir(prefix) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(".backup-") {
            continue;
        }
        if keep.map(|keep| keep == path).unwrap_or(false) {
            continue;
        }
        let _ = fs::remove_dir_all(&path);
    }
}

/// Download, verify, stage, swap, and verify again.
pub fn apply(
    installation: &Installation,
    release: &Release,
    progress: Progress<'_>,
) -> Result<ApplyReport, String> {
    if installation.read_only {
        return Err(format!(
            "{} is managed outside the updater; nothing was changed",
            installation.prefix.display()
        ));
    }
    let target = release::current_target().ok_or_else(|| {
        format!(
            "no release archive is built for {}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let version = release.version.to_string();
    let asset_name = release::archive_name(&version, target);
    if release.asset(&asset_name).is_none() {
        return Err(format!(
            "release {} does not publish {asset_name}; this platform has no verified build for that version",
            release.tag
        ));
    }
    let asset_url = asset_url(release, &asset_name).expect("asset url");

    let prefix = installation.prefix.clone();
    let work = prefix
        .join("update")
        .join(format!("stage-{version}-{}", crate::util::short_id()));
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;

    let result = (|| -> Result<ApplyReport, String> {
        let mut steps = Vec::new();
        progress("resolving checksum");
        let expected = expected_digest(release, &asset_name)?;
        let archive_path = work.join(&asset_name);
        let size = download(&asset_url, &archive_path, progress)?;
        steps.push(format!("downloaded {asset_name} ({size} bytes)"));

        progress("verifying checksum");
        let actual = sha256::file_hex(&archive_path)
            .map_err(|e| format!("{}: {e}", archive_path.display()))?;
        if actual != expected {
            return Err(format!(
                "checksum mismatch for {asset_name}: expected {expected}, got {actual}. Nothing was installed."
            ));
        }
        steps.push(format!("sha256 {actual} matches the release checksum"));

        progress("extracting");
        let staged = work.join("staged");
        archive::extract(&archive_path, &staged).map_err(|e| e.to_string())?;
        let staged_core = staged.join("bin").join(exe_name("harmus-core"));
        if !staged_core.exists() {
            return Err(format!(
                "archive {asset_name} does not contain bin/{}",
                exe_name("harmus-core")
            ));
        }

        progress("verifying the staged build");
        let staged_version = binary_version(&staged_core).ok_or_else(|| {
            "the staged harmus-core did not report a version; nothing was installed".to_string()
        })?;
        if staged_version != version {
            return Err(format!(
                "staged binary reports {staged_version} but the release is {version}; nothing was installed"
            ));
        }
        steps.push(format!("staged harmus-core reports {staged_version}"));

        // Only now touch the existing installation.
        let previous = binary_version(&installation.bin_dir.join(exe_name("harmus-core")))
            .or_else(|| installation.installed_version.clone())
            .unwrap_or_else(|| crate::VERSION.to_string());
        let backup = prefix.join(format!(".backup-{previous}-to-{version}"));
        progress("installing");
        let managed: Vec<String> = MANAGED_DIRS
            .iter()
            .filter(|item| staged.join(item).exists())
            .map(|item| item.to_string())
            .collect();
        move_aside(&prefix, &managed, &backup)?;
        steps.push(format!("moved the previous {} aside", managed.join(", ")));

        if let Err(error) = install_items(&staged, &prefix) {
            let _ = move_aside(&backup, &managed, &prefix);
            return Err(format!("{error}; the previous installation was restored"));
        }
        steps.push(format!(
            "installed {} from {asset_name}",
            managed.join(", ")
        ));

        progress("confirming the update");
        let installed = binary_version(&prefix.join("bin").join(exe_name("harmus-core")));
        if installed.as_deref() != Some(version.as_str()) {
            let _ = move_aside(&prefix, &managed, &backup);
            let _ = move_aside(&backup, &managed, &prefix);
            return Err(format!(
                "the installed binary reports {} instead of {version}; the previous installation was restored",
                installed.unwrap_or_else(|| "no version".to_string())
            ));
        }
        steps.push(format!(
            "installed harmus-core reports {}",
            installed.clone().unwrap_or_default()
        ));

        detect::write_marker(&prefix, installation.source, &version)
            .map_err(|e| format!("could not record the install marker: {e}"))?;
        steps.push("recorded the installed version".to_string());

        Ok(ApplyReport {
            from: previous,
            to: version.clone(),
            asset: asset_name.clone(),
            sha256: actual,
            prefix: prefix.clone(),
            backup: Some(backup.clone()),
            steps,
        })
    })();

    match result {
        Ok(report) => {
            prune_backups(&prefix, report.backup.as_deref());
            let _ = fs::remove_dir_all(&work);
            Ok(report)
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&work);
            Err(error)
        }
    }
}

/// Restore the previous installation kept by the last update.
pub fn rollback(installation: &Installation) -> Result<RollbackReport, String> {
    let prefix = installation.prefix.clone();
    let mut backups: Vec<PathBuf> = fs::read_dir(&prefix)
        .map_err(|e| format!("{}: {e}", prefix.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().starts_with(".backup-"))
                .unwrap_or(false)
        })
        .collect();
    backups.sort();
    let backup = backups.pop().ok_or_else(|| {
        format!(
            "no previous installation is kept under {}",
            prefix.display()
        )
    })?;
    let items: Vec<String> = fs::read_dir(&backup)
        .map_err(|e| format!("{}: {e}", backup.display()))?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    if items.is_empty() {
        return Err(format!("{} is empty", backup.display()));
    }
    let reverted = prefix.join(".reverted");
    move_aside(&prefix, &items, &reverted)?;
    if let Err(error) = move_aside(&backup, &items, &prefix) {
        let _ = move_aside(&reverted, &items, &prefix);
        return Err(format!("{error}; nothing changed"));
    }
    let _ = fs::remove_dir_all(&reverted);
    let restored = binary_version(&prefix.join("bin").join(exe_name("harmus-core")))
        .unwrap_or_else(|| "unknown".to_string());
    detect::write_marker(&prefix, installation.source, &restored).ok();
    Ok(RollbackReport { restored, backup })
}

/// Copy a locally built release tree into an install prefix. The distribution
/// test-suite uses this to create an installed tree without a network.
pub fn install_from_directory(source: &Path, prefix: &Path) -> Result<String, String> {
    fs::create_dir_all(prefix).map_err(|e| format!("{}: {e}", prefix.display()))?;
    let staged = prefix
        .join("update")
        .join(format!("local-{}", crate::util::short_id()));
    for item in MANAGED_DIRS {
        let from = source.join(item);
        if !from.exists() {
            continue;
        }
        copy_tree(&from, &staged.join(item))?;
    }
    let managed: Vec<String> = MANAGED_DIRS
        .iter()
        .filter(|item| staged.join(item).exists())
        .map(|item| item.to_string())
        .collect();
    let backup = prefix.join(".backup-local");
    move_aside(prefix, &managed, &backup)?;
    install_items(&staged, prefix)?;
    let _ = fs::remove_dir_all(&staged);
    let version = binary_version(&prefix.join("bin").join(exe_name("harmus-core")))
        .ok_or_else(|| "installed harmus-core did not report a version".to_string())?;
    detect::write_marker(prefix, detect::InstallSource::OfficialInstaller, &version).ok();
    Ok(version)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in fs::read_dir(from)
        .map_err(|e| format!("{}: {e}", from.display()))?
        .flatten()
    {
        let source = entry.path();
        let target = to.join(entry.file_name());
        if source.is_dir() {
            copy_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target).map_err(|e| format!("{}: {e}", source.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&source)
                    .map(|m| m.permissions().mode())
                    .unwrap_or(0o644);
                let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_version_of_a_binary() {
        assert!(binary_version(Path::new("/nonexistent/harmus-core")).is_none());
    }

    #[test]
    fn install_from_directory_swaps_the_tree() {
        // A real harmus-core binary is only available from an integration test
        // run; the shell suite (scripts/tests/update-self-managed.sh) covers the
        // full swap with a built binary.
        let Ok(core) = std::env::var("CARGO_BIN_EXE_harmus-core") else {
            return;
        };
        let core = PathBuf::from(core);
        let root = std::env::temp_dir().join(format!("harmus-install-{}", crate::util::short_id()));
        let source = root.join("release");
        fs::create_dir_all(source.join("bin")).unwrap();
        fs::create_dir_all(source.join("lib")).unwrap();
        fs::write(source.join("lib/harmus.js"), b"cli").unwrap();
        fs::copy(&core, source.join("bin/harmus-core")).unwrap();
        let prefix = root.join("prefix");
        let version = install_from_directory(&source, &prefix).unwrap();
        assert_eq!(version, crate::VERSION);
        assert!(prefix.join("lib/harmus.js").exists());
        let marker: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(prefix.join("install.json")).unwrap())
                .unwrap();
        assert_eq!(marker["method"], serde_json::json!("install.sh"));
        fs::remove_dir_all(&root).ok();
    }
}
