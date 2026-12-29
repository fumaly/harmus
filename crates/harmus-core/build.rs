//! Makes the repository `VERSION` file the single source of truth for the
//! version every Harmus layer reports.

use std::path::PathBuf;

fn main() {
    let version_file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("VERSION"))
        .expect("repository root");
    println!("cargo:rerun-if-changed={}", version_file.display());
    let version = std::fs::read_to_string(&version_file)
        .map(|text| text.trim().to_string())
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=HARMUS_VERSION={version}");
}
