//! `harmus` — the launcher.
//!
//! A release installs a bundled Bun runtime and a bundled copy of the
//! TypeScript CLI. This binary finds both relative to its own location, exports
//! the install layout through the environment, and hands the process over. On
//! Unix `exec` replaces the process, so signals and the exit status behave
//! exactly as if Bun had been started directly.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const RUNTIME_NAMES: [&str; 2] = ["bun", "bun.exe"];

fn main() {
    let code = run();
    std::process::exit(code);
}

fn run() -> i32 {
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("harmus"));
    let exe_dir = exe
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let prefix = if exe_dir
        .file_name()
        .map(|name| name == "bin" || name == ".bin")
        .unwrap_or(false)
    {
        exe_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| exe_dir.clone())
    } else {
        exe_dir.clone()
    };

    let Some(runtime) = find_runtime(&prefix, &exe_dir) else {
        eprintln!(
            "harmus: the bundled Bun runtime was not found.\n  \
             looked for {} in {} and on PATH\n  \
             reinstall Harmus, or set HARMUS_BUN to a Bun executable",
            RUNTIME_NAMES.join(" / "),
            prefix.join("lib").display()
        );
        return 1;
    };

    let Some(cli) = find_cli(&prefix, &exe_dir) else {
        eprintln!(
            "harmus: the CLI bundle (lib/harmus.js) was not found under {}.\n  \
             reinstall Harmus, or run it from a source checkout",
            prefix.display()
        );
        return 1;
    };

    let mut command = Command::new(&runtime);
    command.arg(&cli);
    command.args(env::args_os().skip(1));
    command.env("HARMUS_BIN_DIR", &exe_dir);
    command.env("HARMUS_INSTALL_PREFIX", &prefix);
    command.env("HARMUS_LIB_DIR", prefix.join("lib"));
    command.env("HARMUS_BUN", &runtime);
    let sdk = prefix.join("lib").join("sdk");
    if sdk.exists() {
        command.env("HARMUS_SDK_DIR", &sdk);
    }
    let repo = prefix.join("src");
    if repo.join("packages").exists() {
        command.env("HARMUS_REPO_DIR", &repo);
    } else if exe_dir.join("..").join("packages").exists() {
        command.env("HARMUS_REPO_DIR", exe_dir.join(".."));
    }

    hand_over(command)
}

#[cfg(unix)]
fn hand_over(mut command: Command) -> i32 {
    use std::os::unix::process::CommandExt;
    let error = command.exec();
    eprintln!(
        "harmus: could not start {:?}: {error}",
        command.get_program()
    );
    1
}

#[cfg(not(unix))]
fn hand_over(mut command: Command) -> i32 {
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("harmus: could not start the CLI: {error}");
            1
        }
    }
}

fn find_runtime(prefix: &Path, exe_dir: &Path) -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("HARMUS_BUN") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    for dir in [prefix.join("lib"), exe_dir.to_path_buf()] {
        for name in RUNTIME_NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    which("bun").or_else(|| which("bun.exe"))
}

fn find_cli(prefix: &Path, exe_dir: &Path) -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("HARMUS_CLI") {
        return Some(PathBuf::from(explicit));
    }
    let candidates = [
        prefix.join("lib").join("harmus.js"),
        prefix.join("src/packages/harmus/src/bin.ts"),
        exe_dir.join("harmus.js"),
        exe_dir.join("../packages/harmus/src/bin.ts"),
        exe_dir.join("../../packages/harmus/src/bin.ts"),
        exe_dir.join("../../../packages/harmus/src/bin.ts"),
    ];
    candidates.into_iter().find(|path| path.is_file())
}

fn which(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_is_the_parent_of_bin() {
        let exe_dir = PathBuf::from("/opt/harmus/bin");
        let prefix = if exe_dir
            .file_name()
            .map(|name| name == "bin" || name == ".bin")
            .unwrap_or(false)
        {
            exe_dir.parent().unwrap().to_path_buf()
        } else {
            exe_dir.clone()
        };
        assert_eq!(prefix, PathBuf::from("/opt/harmus"));
    }

    #[test]
    fn missing_runtime_is_reported_not_guessed() {
        let dir = std::env::temp_dir().join(format!("harmus-launcher-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::remove_var("HARMUS_BUN");
        let found = find_runtime(&dir, &dir);
        // Either Bun is on PATH or it is absent; a missing runtime must never
        // resolve to an unrelated executable inside the prefix.
        if let Some(path) = found {
            assert!(path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("bun"));
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
