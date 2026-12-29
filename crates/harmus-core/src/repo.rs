//! Repository intelligence: structure, languages, frameworks, build systems,
//! dependencies, entry points, tests, and a lightweight import dependency
//! graph used for impact analysis.
//!
//! Everything here is read-only and bounded. The graph is intentionally
//! approximate: it resolves local imports and modules, and ignores external
//! packages. That is enough to answer "what may break if I change this file"
//! without pretending to be a full language server.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAX_SCAN_FILES: usize = 50_000;
const MAX_GRAPH_FILES: usize = 5_000;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// File counts and bytes per language.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LanguageStat {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
}

/// A detected repository.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoOverview {
    pub root: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub languages: Vec<LanguageStat>,
    pub frameworks: Vec<String>,
    pub build_systems: Vec<String>,
    pub package_managers: Vec<String>,
    pub entry_points: Vec<String>,
    pub test_roots: Vec<String>,
    pub config_files: Vec<String>,
    pub dependencies: Vec<String>,
    /// Declared API surfaces: OpenAPI/protobuf/GraphQL documents, route tables
    /// discovered inside source files (bounded).
    #[serde(default)]
    pub api_surfaces: Vec<String>,
    /// Database schema and migration files.
    #[serde(default)]
    pub schema_files: Vec<String>,
    /// Heuristic architecture notes (workspace layout, layered modules, ...).
    #[serde(default)]
    pub architecture: Vec<String>,
}

impl RepoOverview {
    /// A short description suitable for the system prompt.
    pub fn summary_line(&self) -> String {
        let languages = self
            .languages
            .iter()
            .take(4)
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let mut parts = Vec::new();
        if !languages.is_empty() {
            parts.push(format!("languages: {languages}"));
        }
        if !self.build_systems.is_empty() {
            parts.push(format!("build: {}", self.build_systems.join(", ")));
        }
        if !self.frameworks.is_empty() {
            parts.push(format!("frameworks: {}", self.frameworks.join(", ")));
        }
        if !self.test_roots.is_empty() {
            parts.push(format!("tests: {}", self.test_roots.join(", ")));
        }
        if parts.is_empty() {
            "no project metadata detected".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

/// Detect languages, tooling, dependencies, and entry points.
pub fn overview(root: &Path) -> RepoOverview {
    let files = crate::ignore::walk_files(root);
    let mut languages: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut total_bytes = 0u64;
    let mut source_files: Vec<PathBuf> = Vec::new();
    for rel in files.iter().take(MAX_SCAN_FILES) {
        let abs = root.join(rel);
        let Ok(meta) = abs.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        total_bytes += meta.len();
        let language = language_name(rel);
        if language != "other" {
            let entry = languages.entry(language.to_string()).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += meta.len();
            source_files.push(rel.clone());
        }
    }
    let mut languages: Vec<LanguageStat> = languages
        .into_iter()
        .map(|(name, (files, bytes))| LanguageStat { name, files, bytes })
        .collect();
    languages.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));

    let dependencies = detect_dependencies(root, &files);
    let frameworks = detect_frameworks(&dependencies);
    let build_systems = detect_build_systems(root);
    let package_managers = detect_package_managers(root);
    let entry_points = detect_entry_points(root, &files);
    let test_roots = detect_test_roots(root, &source_files);
    let config_files = detect_config_files(root);
    let api_surfaces = detect_api_surfaces(root, &source_files);
    let schema_files = detect_schema_files(root, &files);
    let architecture = detect_architecture(root, &files, &build_systems, &test_roots);

    RepoOverview {
        root: root.to_string_lossy().to_string(),
        file_count: files.len(),
        total_bytes,
        languages,
        frameworks,
        build_systems,
        package_managers,
        entry_points,
        test_roots,
        config_files,
        dependencies,
        api_surfaces,
        schema_files,
        architecture,
    }
}

/// Map a path to a language name.
pub fn language_name(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" | "pyi" => "python",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "cs" => "csharp",
        "swift" => "swift",
        "rb" => "ruby",
        "php" => "php",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "m" | "mm" => "objective-c",
        "scala" => "scala",
        "sh" | "bash" | "zsh" | "fish" => "shell",
        "html" | "htm" => "html",
        "css" | "scss" | "sass" | "less" => "css",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "md" | "mdx" => "markdown",
        "sql" => "sql",
        _ => "other",
    }
}

pub(crate) fn is_source(path: &Path) -> bool {
    matches!(
        language_name(path),
        "rust"
            | "typescript"
            | "javascript"
            | "python"
            | "go"
            | "java"
            | "kotlin"
            | "csharp"
            | "swift"
            | "ruby"
            | "php"
            | "c"
            | "cpp"
            | "scala"
    )
}

fn read_manifest(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap_or_default()
}

fn detect_dependencies(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut deps = BTreeSet::new();
    parse_cargo_dependencies(&read_manifest(root, "Cargo.toml"), &mut deps);
    parse_package_dependencies(&read_manifest(root, "package.json"), &mut deps);
    parse_requirements(&read_manifest(root, "requirements.txt"), &mut deps);
    parse_pyproject(&read_manifest(root, "pyproject.toml"), &mut deps);
    parse_go_mod(&read_manifest(root, "go.mod"), &mut deps);
    parse_composer(&read_manifest(root, "composer.json"), &mut deps);
    parse_gemfile(&read_manifest(root, "Gemfile"), &mut deps);
    parse_msbuild(&read_manifest(root, "Directory.Build.props"), &mut deps);
    parse_gradle(&read_manifest(root, "build.gradle"), &mut deps);
    parse_gradle(&read_manifest(root, "build.gradle.kts"), &mut deps);
    parse_maven(&read_manifest(root, "pom.xml"), &mut deps);
    parse_vcpkg(&read_manifest(root, "vcpkg.json"), &mut deps);
    parse_conan(&read_manifest(root, "conanfile.txt"), &mut deps);

    let mut manifests = 0usize;
    for rel in files {
        if manifests >= 200 {
            break;
        }
        let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let known = matches!(
            name,
            "Cargo.toml"
                | "package.json"
                | "composer.json"
                | "Gemfile"
                | "build.gradle"
                | "build.gradle.kts"
                | "pom.xml"
                | "vcpkg.json"
                | "conanfile.txt"
        ) || name.ends_with(".csproj")
            || name.ends_with(".fsproj");
        if !known {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
            continue;
        };
        manifests += 1;
        match name {
            "Cargo.toml" => parse_cargo_dependencies(&text, &mut deps),
            "package.json" => parse_package_dependencies(&text, &mut deps),
            "composer.json" => parse_composer(&text, &mut deps),
            "Gemfile" => parse_gemfile(&text, &mut deps),
            "build.gradle" | "build.gradle.kts" => parse_gradle(&text, &mut deps),
            "pom.xml" => parse_maven(&text, &mut deps),
            "vcpkg.json" => parse_vcpkg(&text, &mut deps),
            "conanfile.txt" => parse_conan(&text, &mut deps),
            _ => parse_msbuild(&text, &mut deps),
        }
    }
    deps.into_iter().collect()
}

/// `composer.json` require/require-dev keys.
fn parse_composer(text: &str, out: &mut BTreeSet<String>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    for key in ["require", "require-dev"] {
        if let Some(map) = value.get(key).and_then(serde_json::Value::as_object) {
            for name in map.keys() {
                if name != "php" {
                    out.insert(name.clone());
                }
            }
        }
    }
}

/// `Gemfile` gem declarations: `gem "rails", "~> 7.0"`.
fn parse_gemfile(text: &str, out: &mut BTreeSet<String>) {
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("gem ") else {
            continue;
        };
        if let Some(name) = quoted(rest) {
            out.insert(name);
        }
    }
}

/// MSBuild `<PackageReference Include="..." />`.
fn parse_msbuild(text: &str, out: &mut BTreeSet<String>) {
    static REF: OnceLock<Regex> = OnceLock::new();
    let re = REF.get_or_init(|| {
        Regex::new(r#"PackageReference\s+Include\s*=\s*"([^"]+)""#).expect("valid regex")
    });
    for caps in re.captures_iter(text) {
        out.insert(caps[1].to_string());
    }
}

/// Gradle dependency coordinates: `implementation("group:artifact:version")`.
fn parse_gradle(text: &str, out: &mut BTreeSet<String>) {
    static COORD: OnceLock<Regex> = OnceLock::new();
    let re = COORD.get_or_init(|| {
        Regex::new(r#"(?:implementation|api|compileOnly|runtimeOnly|testImplementation|kapt)\s*\(?\s*["']([^"':]+):([^"':]+)"#)
            .expect("valid regex")
    });
    for caps in re.captures_iter(text) {
        out.insert(format!("{}:{}", &caps[1], &caps[2]));
    }
}

/// Maven `<dependency><groupId>g</groupId><artifactId>a</artifactId>`.
fn parse_maven(text: &str, out: &mut BTreeSet<String>) {
    static GROUP: OnceLock<Regex> = OnceLock::new();
    static ARTIFACT: OnceLock<Regex> = OnceLock::new();
    let group = GROUP
        .get_or_init(|| Regex::new(r"<groupId>\s*([^<\s]+)\s*</groupId>").expect("valid regex"));
    let artifact = ARTIFACT.get_or_init(|| {
        Regex::new(r"<artifactId>\s*([^<\s]+)\s*</artifactId>").expect("valid regex")
    });
    let groups: Vec<&str> = group
        .captures_iter(text)
        .map(|caps| caps.get(1).map(|m| m.as_str()).unwrap_or_default())
        .collect();
    let artifacts: Vec<&str> = artifact
        .captures_iter(text)
        .map(|caps| caps.get(1).map(|m| m.as_str()).unwrap_or_default())
        .collect();
    for (index, artifact) in artifacts.iter().enumerate() {
        match groups.get(index) {
            Some(group) => {
                out.insert(format!("{group}:{artifact}"));
            }
            None => {
                out.insert((*artifact).to_string());
            }
        }
    }
}

fn parse_vcpkg(text: &str, out: &mut BTreeSet<String>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    if let Some(list) = value
        .get("dependencies")
        .and_then(serde_json::Value::as_array)
    {
        for item in list {
            if let Some(name) = item.as_str() {
                out.insert(name.to_string());
            } else if let Some(name) = item.get("name").and_then(serde_json::Value::as_str) {
                out.insert(name.to_string());
            }
        }
    }
}

fn parse_conan(text: &str, out: &mut BTreeSet<String>) {
    let mut in_requires = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_requires = trimmed.eq_ignore_ascii_case("[requires]");
            continue;
        }
        if in_requires && !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((name, _)) = trimmed.split_once('/') {
                out.insert(name.trim().to_string());
            }
        }
    }
}

/// The first single- or double-quoted string in `text`.
fn quoted(text: &str) -> Option<String> {
    let start = text.find(['"', '\''])?;
    let quote = text[start..].chars().next()?;
    let rest = &text[start + quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

fn parse_cargo_dependencies(text: &str, out: &mut BTreeSet<String>) {
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.trim_matches(&['[', ']'][..]).to_string();
            continue;
        }
        if !section.contains("dependencies") {
            continue;
        }
        if let Some((name, _)) = trimmed.split_once('=') {
            let name = name.trim();
            if !name.is_empty() && !name.starts_with('#') {
                out.insert(name.to_string());
            }
        }
    }
}

fn parse_package_dependencies(text: &str, out: &mut BTreeSet<String>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    for key in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(map) = value.get(key).and_then(serde_json::Value::as_object) {
            for name in map.keys() {
                out.insert(name.clone());
            }
        }
    }
}

fn parse_requirements(text: &str, out: &mut BTreeSet<String>) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('-') {
            continue;
        }
        let name = line
            .split(|c: char| {
                c == '='
                    || c == '<'
                    || c == '>'
                    || c == '!'
                    || c == '~'
                    || c == '['
                    || c == ';'
                    || c.is_whitespace()
            })
            .next()
            .unwrap_or_default()
            .trim();
        if !name.is_empty() {
            out.insert(name.to_string());
        }
    }
}

fn parse_pyproject(text: &str, out: &mut BTreeSet<String>) {
    let mut in_deps = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_deps = trimmed.contains("dependencies");
            continue;
        }
        if !in_deps {
            continue;
        }
        let quoted = trimmed
            .trim_start_matches('"')
            .trim_end_matches(',')
            .trim_end_matches('"');
        if quoted.is_empty() || quoted.starts_with('#') || quoted.starts_with(']') {
            continue;
        }
        let name = quoted
            .split(|c: char| {
                c == '='
                    || c == '<'
                    || c == '>'
                    || c == '!'
                    || c == '~'
                    || c == '['
                    || c == ';'
                    || c.is_whitespace()
            })
            .next()
            .unwrap_or_default()
            .trim();
        if !name.is_empty() {
            out.insert(name.to_string());
        }
    }
}

fn parse_go_mod(text: &str, out: &mut BTreeSet<String>) {
    let mut in_require = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("require (") {
            in_require = true;
            continue;
        }
        if in_require && trimmed == ")" {
            in_require = false;
            continue;
        }
        let candidate = if in_require {
            Some(trimmed)
        } else {
            trimmed.strip_prefix("require ")
        };
        if let Some(candidate) = candidate {
            if let Some(name) = candidate.split_whitespace().next() {
                if !name.is_empty() && !name.starts_with("//") {
                    out.insert(name.to_string());
                }
            }
        }
    }
}

fn detect_frameworks(deps: &[String]) -> Vec<String> {
    const FRAMEWORKS: &[(&str, &str)] = &[
        ("react", "React"),
        ("react-dom", "React"),
        ("next", "Next.js"),
        ("nuxt", "Nuxt"),
        ("vue", "Vue"),
        ("svelte", "Svelte"),
        ("@angular/core", "Angular"),
        ("express", "Express"),
        ("fastify", "Fastify"),
        ("@nestjs/core", "NestJS"),
        ("electron", "Electron"),
        ("react-native", "React Native"),
        ("tailwindcss", "Tailwind CSS"),
        ("vitest", "Vitest"),
        ("jest", "Jest"),
        ("bun-types", "Bun"),
        ("axum", "Axum"),
        ("actix-web", "Actix Web"),
        ("rocket", "Rocket"),
        ("tokio", "Tokio"),
        ("tauri", "Tauri"),
        ("clap", "Clap"),
        ("serde", "Serde"),
        ("django", "Django"),
        ("flask", "Flask"),
        ("fastapi", "FastAPI"),
        ("pytest", "pytest"),
        ("numpy", "NumPy"),
        ("pandas", "pandas"),
        ("github.com/gin-gonic/gin", "Gin"),
        ("github.com/labstack/echo", "Echo"),
        ("github.com/gofiber/fiber", "Fiber"),
        ("github.com/spf13/cobra", "Cobra"),
        // JVM
        (
            "org.springframework.boot:spring-boot-starter-web",
            "Spring Boot",
        ),
        ("org.springframework:spring-core", "Spring"),
        ("io.quarkus:quarkus-core", "Quarkus"),
        ("io.micronaut:micronaut-core", "Micronaut"),
        ("org.junit.jupiter:junit-jupiter", "JUnit"),
        ("org.hibernate.orm:hibernate-core", "Hibernate"),
        ("io.ktor:ktor-server-core", "Ktor"),
        // .NET
        ("Microsoft.AspNetCore.App", "ASP.NET Core"),
        ("Microsoft.EntityFrameworkCore", "Entity Framework Core"),
        ("xunit", "xUnit"),
        ("NUnit", "NUnit"),
        ("Newtonsoft.Json", "Newtonsoft.Json"),
        ("UnityEngine", "Unity"),
        // PHP
        ("laravel/framework", "Laravel"),
        ("symfony/framework-bundle", "Symfony"),
        ("phpunit/phpunit", "PHPUnit"),
        ("slim/slim", "Slim"),
        // Ruby
        ("rails", "Rails"),
        ("sinatra", "Sinatra"),
        ("rspec", "RSpec"),
        ("sidekiq", "Sidekiq"),
        ("rake", "Rake"),
        // C / C++
        ("gtest", "GoogleTest"),
        ("catch2", "Catch2"),
        ("qt6", "Qt"),
        ("qt", "Qt"),
        ("boost", "Boost"),
        ("fmt", "fmt"),
        ("spdlog", "spdlog"),
    ];
    let lower: BTreeSet<String> = deps.iter().map(|d| d.to_lowercase()).collect();
    let matches = |needle: &str| {
        let needle = needle.to_lowercase();
        lower.iter().any(|dep| {
            dep == &needle
                || dep.starts_with(&format!("{needle}:"))
                || dep.ends_with(&format!("/{needle}"))
                || dep.ends_with(&format!(".{needle}"))
        })
    };
    let mut out = BTreeSet::new();
    for (needle, name) in FRAMEWORKS {
        if matches(needle) {
            out.insert(name.to_string());
        }
    }
    out.into_iter().collect()
}

fn detect_build_systems(root: &Path) -> Vec<String> {
    let candidates = [
        ("Cargo.toml", "cargo"),
        ("package.json", "node"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
        ("go.mod", "go"),
        ("pyproject.toml", "python"),
        ("setup.py", "python"),
        ("requirements.txt", "pip"),
        ("Makefile", "make"),
        ("CMakeLists.txt", "cmake"),
        ("build.gradle", "gradle"),
        ("build.gradle.kts", "gradle"),
        ("settings.gradle", "gradle"),
        ("settings.gradle.kts", "gradle"),
        ("pom.xml", "maven"),
        ("build.zig", "zig"),
        ("Package.swift", "swiftpm"),
        ("composer.json", "composer"),
        ("Gemfile", "bundler"),
        ("Rakefile", "rake"),
        ("meson.build", "meson"),
        ("WORKSPACE", "bazel"),
        ("WORKSPACE.bazel", "bazel"),
        ("MODULE.bazel", "bazel"),
        ("BUILD.bazel", "bazel"),
        ("build.ninja", "ninja"),
        ("vcpkg.json", "vcpkg"),
        ("conanfile.txt", "conan"),
        ("conanfile.py", "conan"),
        ("mix.exs", "mix"),
    ];
    let mut out = BTreeSet::new();
    for (file, name) in candidates {
        if root.join(file).is_file() {
            out.insert(name.to_string());
        }
    }
    // .NET projects and solutions may live below the root.
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.ends_with(".csproj") || name.ends_with(".fsproj") || name.ends_with(".sln") {
                out.insert("dotnet".to_string());
                break;
            }
        }
    }
    out.into_iter().collect()
}

fn detect_package_managers(root: &Path) -> Vec<String> {
    let candidates = [
        ("Cargo.lock", "cargo"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
        ("package-lock.json", "npm"),
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("go.sum", "go modules"),
        ("poetry.lock", "poetry"),
        ("uv.lock", "uv"),
        ("Pipfile.lock", "pipenv"),
        ("Gemfile.lock", "bundler"),
        ("composer.lock", "composer"),
        ("packages.lock.json", "nuget"),
        ("mix.lock", "hex"),
    ];
    let mut out = BTreeSet::new();
    for (file, name) in candidates {
        if root.join(file).is_file() {
            out.insert(name.to_string());
        }
    }
    out.into_iter().collect()
}

fn detect_entry_points(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut out = BTreeSet::new();
    let candidates = [
        "src/main.rs",
        "src/lib.rs",
        "main.rs",
        "src/index.ts",
        "src/index.tsx",
        "src/index.js",
        "index.ts",
        "index.js",
        "main.py",
        "app.py",
        "__main__.py",
        "manage.py",
        "main.go",
        "cmd/main.go",
        "Program.cs",
        "src/Program.cs",
        "public/index.php",
        "index.php",
        "config.ru",
        "app/main.rb",
        "main.rb",
        "src/main.c",
        "src/main.cpp",
        "main.c",
        "main.cpp",
        "src/Application.java",
        "src/main/java/Application.java",
    ];
    for candidate in candidates {
        if root.join(candidate).is_file() {
            out.insert(candidate.to_string());
        }
    }
    if let Ok(text) = std::fs::read_to_string(root.join("package.json")) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(main) = value.get("main").and_then(serde_json::Value::as_str) {
                if root.join(main).is_file() {
                    out.insert(main.to_string());
                }
            }
            if let Some(bin) = value.get("bin") {
                match bin {
                    serde_json::Value::String(path) => {
                        if root.join(path).is_file() {
                            out.insert(path.clone());
                        }
                    }
                    serde_json::Value::Object(map) => {
                        for path in map.values().filter_map(serde_json::Value::as_str) {
                            if root.join(path).is_file() {
                                out.insert(path.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    // Nested workspace crates and packages.
    for rel in files {
        let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let parent = rel.parent().and_then(|p| p.to_str()).unwrap_or_default();
        let nested = parent.contains("src/") || parent.ends_with("src");
        if nested
            && matches!(
                name,
                "main.rs"
                    | "lib.rs"
                    | "index.ts"
                    | "index.tsx"
                    | "index.js"
                    | "bin.ts"
                    | "main.py"
                    | "app.py"
                    | "main.go"
                    | "Program.cs"
                    | "main.c"
                    | "main.cpp"
                    | "main.rb"
                    | "index.php"
            )
            && !is_test_file(rel)
        {
            out.insert(rel.to_string_lossy().to_string());
        }
        // Spring/Quarkus applications carry an annotation rather than a
        // conventional file name.
        if matches!(
            rel.extension().and_then(|e| e.to_str()),
            Some("java") | Some("kt")
        ) && parent.contains("src/main")
        {
            if let Ok(text) = std::fs::read_to_string(root.join(rel)) {
                if text.contains("@SpringBootApplication")
                    || text.contains("@QuarkusMain")
                    || text.contains("fun main(")
                {
                    out.insert(rel.to_string_lossy().to_string());
                }
            }
        }
    }

    // Go commands under cmd/*/main.go.
    let cmd = root.join("cmd");
    if let Ok(entries) = std::fs::read_dir(&cmd) {
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            if rel.join("main.go").is_file() {
                out.insert(rel.join("main.go").to_string_lossy().to_string());
            }
        }
    }
    out.into_iter().take(30).collect()
}

fn detect_test_roots(root: &Path, source_files: &[PathBuf]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for dir in [
        "tests",
        "test",
        "__tests__",
        "spec",
        "src/test",
        "src/test/java",
        "src/test/kotlin",
        "test/unit",
        "Tests",
    ] {
        if root.join(dir).is_dir() {
            out.insert(dir.to_string());
        }
    }
    for file in source_files {
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if is_test_file(Path::new(name)) {
            if let Some(parent) = file.parent() {
                let parent = parent.to_string_lossy();
                if !parent.is_empty() {
                    out.insert(parent.to_string());
                }
            }
        }
    }
    out.into_iter().collect()
}

fn detect_config_files(root: &Path) -> Vec<String> {
    let candidates = [
        "harmus.md",
        "AGENTS.md",
        ".harmus/settings.json",
        ".harmusignore",
        "Cargo.toml",
        "package.json",
        "tsconfig.json",
        "pyproject.toml",
        "requirements.txt",
        "go.mod",
        "Makefile",
        "CMakeLists.txt",
        "Dockerfile",
        "rust-toolchain.toml",
        "bunfig.toml",
        ".github/workflows",
    ];
    let mut out = BTreeSet::new();
    for candidate in candidates {
        if root.join(candidate).exists() {
            out.insert(candidate.to_string());
        }
    }
    out.into_iter().collect()
}

/// Declared API documents plus source files that define routes. Bounded so a
/// large monorepo does not turn this into a full scan of every file's text.
fn detect_api_surfaces(root: &Path, source_files: &[PathBuf]) -> Vec<String> {
    let mut out = BTreeSet::new();
    let spec_candidates = [
        "openapi.yaml",
        "openapi.yml",
        "openapi.json",
        "swagger.yaml",
        "swagger.json",
        "api/openapi.yaml",
        "docs/openapi.yaml",
        "schema.graphql",
        "api.graphql",
    ];
    for candidate in spec_candidates {
        if root.join(candidate).is_file() {
            out.insert(candidate.to_string());
        }
    }
    static ROUTE: OnceLock<Regex> = OnceLock::new();
    let route = ROUTE.get_or_init(|| {
        Regex::new(
            r#"(?:\.(?:get|post|put|patch|delete)\s*\(\s*["'`]/|@(?:Get|Post|Put|Patch|Delete|Request)Mapping\s*\(\s*"|(?:app|router)\.(?:get|post|put|patch|delete)\s*\(\s*["']/|\[(?:HttpGet|HttpPost|HttpPut|HttpDelete)\b)"#,
        )
        .expect("valid regex")
    });
    let mut scanned = 0usize;
    for rel in source_files {
        if scanned >= 2000 {
            break;
        }
        let ext = rel.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if !matches!(
            ext,
            "rs" | "ts" | "tsx" | "js" | "py" | "go" | "java" | "kt" | "cs" | "php" | "rb"
        ) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
            continue;
        };
        scanned += 1;
        if route.is_match(&text) {
            out.insert(rel.to_string_lossy().to_string());
        }
    }
    out.into_iter().take(60).collect()
}

/// Database schema and migration files across common ecosystems.
fn detect_schema_files(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for candidate in [
        "prisma/schema.prisma",
        "schema.prisma",
        "diesel.toml",
        "alembic.ini",
        "migrations",
        "db/migrate",
        "database/migrations",
        "src/main/resources/db/migration",
        "Migrations",
        "schema.sql",
        "db/schema.rb",
    ] {
        if root.join(candidate).exists() {
            out.insert(candidate.to_string());
        }
    }
    for rel in files {
        let lower = rel.to_string_lossy().to_lowercase();
        let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if (lower.contains("migration")
            || lower.contains("/migrate/")
            || lower.contains("migrations/"))
            && (name.ends_with(".sql")
                || name.ends_with(".py")
                || name.ends_with(".rb")
                || name.ends_with(".ts")
                || name.ends_with(".js")
                || name.ends_with(".java")
                || name.ends_with(".cs")
                || name.ends_with(".go")
                || name.ends_with(".php")
                || matches!(name, "schema.sql" | "schema.prisma"))
        {
            out.insert(rel.to_string_lossy().to_string());
        }
    }
    out.into_iter().take(80).collect()
}

/// Describe the repository's shape without pretending to be an architecture
/// oracle. Each note is a short, checkable observation.
fn detect_architecture(
    root: &Path,
    files: &[PathBuf],
    build_systems: &[String],
    test_roots: &[String],
) -> Vec<String> {
    let mut notes = Vec::new();
    let manifests = files
        .iter()
        .filter(|p| {
            matches!(
                p.file_name().and_then(|n| n.to_str()).unwrap_or_default(),
                "Cargo.toml"
                    | "package.json"
                    | "go.mod"
                    | "pyproject.toml"
                    | "pom.xml"
                    | "build.gradle"
                    | "composer.json"
            )
        })
        .count();
    if manifests > 1 {
        notes.push(format!("multi-package workspace ({manifests} manifests)"));
    }
    for (dir, label) in [
        ("api", "api layer"),
        ("domain", "domain layer"),
        ("infrastructure", "infrastructure layer"),
        ("infra", "infrastructure layer"),
        ("adapters", "adapters layer"),
        ("usecases", "use-case layer"),
        ("handlers", "handlers layer"),
        ("models", "models"),
        ("services", "services"),
        ("routes", "routes"),
    ] {
        if root.join("src").join(dir).is_dir() || root.join(dir).is_dir() {
            notes.push(label.to_string());
        }
    }
    if root.join("bin").is_dir() {
        notes.push("cli entrypoints under bin/".into());
    }
    if root.join("Dockerfile").is_file() || root.join("docker-compose.yml").is_file() {
        notes.push("containerized service".into());
    }
    if root.join("crates").is_dir() {
        notes.push("rust workspace (crates/)".into());
    }
    if root.join("packages").is_dir() {
        notes.push("js/ts workspace (packages/)".into());
    }
    if !test_roots.is_empty() {
        notes.push(format!("tests in {}", test_roots.join(", ")));
    }
    if build_systems.iter().any(|b| b == "cmake" || b == "bazel") {
        notes.push("native build system".into());
    }
    notes
}

/// One public API change found in a diff.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApiChange {
    pub path: String,
    /// `removed`, `added`, or `changed`.
    pub kind: String,
    pub symbol: String,
    pub line: u64,
}

/// Detect public API changes in the working-tree diff for `paths` (or the
/// whole diff when `paths` is empty).
///
/// Detection is textual and conservative: a removed line that declares a
/// public item is a removal; adding the same symbol elsewhere is a change.
pub fn public_api_changes(root: &Path, paths: &[String], staged: bool) -> Vec<ApiChange> {
    let mut args: Vec<String> = vec!["diff".into(), "--unified=0".into(), "--no-color".into()];
    if staged {
        args.push("--cached".into());
    }
    if !paths.is_empty() {
        args.push("--".into());
        args.extend(paths.iter().cloned());
    }
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let Ok(diff) = crate::git::git(root, &args_ref) else {
        return Vec::new();
    };
    parse_api_diff(&diff)
}

/// Parse a unified diff for public declarations that were removed or added.
pub fn parse_api_diff(diff: &str) -> Vec<ApiChange> {
    let mut removed: Vec<ApiChange> = Vec::new();
    let mut added: Vec<ApiChange> = Vec::new();
    let mut path = String::new();
    let mut old_line: u64 = 0;
    let mut new_line: u64 = 0;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            path = rest.trim().to_string();
            continue;
        }
        if line.starts_with("@@") {
            let (old_start, new_start) = parse_hunk_line(line).unwrap_or((1, 1));
            old_line = old_start;
            new_line = new_start;
            continue;
        }
        if line.starts_with("---") || line.starts_with("+++") || line.starts_with("diff ") {
            continue;
        }
        if let Some(text) = line.strip_prefix('-') {
            if let Some(symbol) = public_declaration(text) {
                removed.push(ApiChange {
                    path: path.clone(),
                    kind: "removed".into(),
                    symbol,
                    line: old_line,
                });
            }
            old_line += 1;
        } else if let Some(text) = line.strip_prefix('+') {
            if let Some(symbol) = public_declaration(text) {
                added.push(ApiChange {
                    path: path.clone(),
                    kind: "added".into(),
                    symbol,
                    line: new_line,
                });
            }
            new_line += 1;
        } else if line.starts_with(' ') {
            old_line += 1;
            new_line += 1;
        }
    }
    // A symbol removed and re-added is a signature/implementation change.
    let added_names: BTreeSet<(String, String)> = added
        .iter()
        .map(|c| (c.path.clone(), c.symbol.clone()))
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for change in removed {
        if !seen.insert((change.path.clone(), change.symbol.clone())) {
            continue;
        }
        let mut change = change;
        if added_names.contains(&(change.path.clone(), change.symbol.clone())) {
            change.kind = "changed".into();
        }
        out.push(change);
    }
    out
}

fn parse_hunk_line(line: &str) -> Option<(u64, u64)> {
    let mut parts = line.split_whitespace();
    let _ = parts.next()?;
    let old = parts.next()?.trim_start_matches('-');
    let new = parts.next()?.trim_start_matches('+');
    let old = old.split(',').next()?.parse().ok()?;
    let new = new.split(',').next()?.parse().ok()?;
    Some((old, new))
}

/// The name of a public declaration, when `line` declares one.
fn public_declaration(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
        return None;
    }
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            r"^\s*pub(?:\([^)]*\))?\s+(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?(?:fn|struct|enum|trait|type|mod|union|static|const)\s+([A-Za-z_]\w*)",
            r"^\s*export\s+(?:default\s+)?(?:declare\s+)?(?:async\s+)?(?:function|class|interface|type|enum|const|let|var)\s+([A-Za-z_$][\w$]*)",
            r"^\s*(?:export\s+)?(?:public|protected)\s+(?:static\s+|final\s+|abstract\s+|virtual\s+|override\s+|sealed\s+|partial\s+|async\s+|readonly\s+)*(?:class|interface|enum|record|struct|void|[A-Z][\w<>,\[\]]*)\s+([A-Za-z_]\w*)\s*[({<]",
            r"^\s*def\s+([A-Za-z_]\w*[?!]?)",
            r"^\s*(?:public\s+|private\s+|protected\s+)?(?:static\s+)?function\s+([A-Za-z_]\w*)",
            r"^func\s+(?:\([^)]*\)\s*)?([A-Z]\w*)",
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    });
    for pattern in patterns {
        if let Some(caps) = pattern.captures(trimmed) {
            return Some(caps[1].to_string());
        }
    }
    None
}

/// Whether a file name looks like a test file.
pub fn is_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let lower = name.to_lowercase();
    if lower.ends_with("_test.rs")
        || lower.ends_with("_tests.rs")
        || lower.starts_with("test_")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.js")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with("_test.py")
        || lower.ends_with("_test.go")
        || lower.ends_with("_test.rb")
        || lower.ends_with("_spec.rb")
        || lower.ends_with("test.java")
        || lower.ends_with("tests.java")
        || lower.ends_with("test.kt")
        || lower.ends_with("tests.kt")
        || lower.ends_with("test.cs")
        || lower.ends_with("tests.cs")
        || lower.ends_with("test.php")
        || lower.ends_with(".spec.php")
    {
        return true;
    }
    path.components().any(|c| {
        let part = c.as_os_str().to_string_lossy().to_lowercase();
        part == "tests" || part == "test" || part == "__tests__" || part == "spec"
    })
}

/// One directed import edge between local files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DepEdge {
    pub from: String,
    pub to: String,
}

/// The local import graph.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DepGraph {
    pub nodes: Vec<String>,
    pub edges: Vec<DepEdge>,
}

/// What a set of changes may affect.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Impact {
    pub changed: Vec<String>,
    pub dependents: Vec<String>,
    pub tests: Vec<String>,
    pub depth: usize,
}

impl Impact {
    pub fn render(&self) -> String {
        let mut out = format!("Impact for {} changed file(s)\n", self.changed.len());
        for path in &self.changed {
            out.push_str(&format!("  changed: {path}\n"));
        }
        if self.dependents.is_empty() {
            out.push_str("  dependents: none found\n");
        } else {
            out.push_str(&format!("  dependents (depth {}):\n", self.depth));
            for path in self.dependents.iter().take(60) {
                out.push_str(&format!("    {path}\n"));
            }
        }
        if self.tests.is_empty() {
            out.push_str("  relevant tests: none identified\n");
        } else {
            out.push_str("  relevant tests:\n");
            for path in self.tests.iter().take(40) {
                out.push_str(&format!("    {path}\n"));
            }
        }
        out
    }
}

/// Build the local import graph, bounded to a reasonable number of files.
pub fn dependency_graph(root: &Path) -> DepGraph {
    let files: Vec<PathBuf> = crate::ignore::walk_files(root)
        .into_iter()
        .filter(|p| is_source(p))
        .take(MAX_GRAPH_FILES)
        .collect();
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut seen = HashSet::new();
    for rel in &files {
        let node = rel.to_string_lossy().replace('\\', "/");
        nodes.push(node.clone());
        let abs = root.join(rel);
        if abs
            .metadata()
            .map(|m| m.len() > MAX_FILE_BYTES)
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&abs) else {
            continue;
        };
        for target in imports_for(rel, &text) {
            let targets = resolve_imports(root, rel, &target, &files);
            for resolved in targets {
                let to = resolved.to_string_lossy().replace('\\', "/");
                if to == node {
                    continue;
                }
                if seen.insert((node.clone(), to.clone())) {
                    edges.push(DepEdge {
                        from: node.clone(),
                        to,
                    });
                }
            }
        }
    }
    DepGraph { nodes, edges }
}

/// Resolve one import. Package/namespace imports (C#, JVM) can name a
/// directory rather than a file; those expand to the files below it so an
/// impact analysis sees the dependency. The expansion is bounded.
pub(crate) fn resolve_imports(
    root: &Path,
    from: &Path,
    target: &str,
    files: &[PathBuf],
) -> Vec<PathBuf> {
    if let Some(resolved) = resolve_import(root, from, target) {
        return vec![resolved];
    }
    let Some(module) = target
        .strip_prefix("cs:")
        .or_else(|| target.strip_prefix("jvm:"))
    else {
        return Vec::new();
    };
    let package: PathBuf = module.split('.').filter(|part| !part.is_empty()).collect();
    let package = package.to_string_lossy().replace('\\', "/");
    if package.is_empty() {
        return Vec::new();
    }
    let needle = format!("/{package}");
    files
        .iter()
        .filter(|candidate| {
            let path = candidate.to_string_lossy().replace('\\', "/");
            let ext = candidate.extension().and_then(|e| e.to_str()).unwrap_or("");
            matches!(ext, "cs" | "java" | "kt" | "scala")
                && (path.starts_with(&package)
                    || path.contains(&needle)
                    || path.contains(&format!("/{package}/")))
        })
        .take(20)
        .cloned()
        .collect()
}

pub(crate) fn imports_for(path: &Path, text: &str) -> Vec<String> {
    match language_name(path) {
        "rust" => rust_imports(path, text),
        "typescript" | "javascript" => js_imports(text),
        "python" => python_imports(text),
        "go" => go_imports(text),
        "java" | "kotlin" | "scala" => jvm_imports(text),
        "csharp" => csharp_imports(text),
        "c" | "cpp" | "objective-c" => c_imports(text),
        "php" => php_imports(text),
        "ruby" => ruby_imports(text),
        _ => Vec::new(),
    }
}

/// `import com.example.Foo;` / `import static ...` in JVM languages.
fn jvm_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("import ") else {
            continue;
        };
        let rest = rest.trim_start_matches("static ").trim();
        let path = rest.trim_end_matches(';').trim();
        if path.is_empty() || path.starts_with("java.") || path.starts_with("javax.") {
            continue;
        }
        let path = path.trim_end_matches(".*");
        if !path.is_empty() {
            out.push(format!("jvm:{path}"));
        }
    }
    out
}

/// `using Foo.Bar;` in C#, skipping framework namespaces.
fn csharp_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("using ") else {
            continue;
        };
        if rest.starts_with('(') || rest.starts_with("var ") || rest.starts_with("static ") {
            continue;
        }
        let path = rest.trim_end_matches(';').trim();
        let first = path.split('.').next().unwrap_or_default();
        if path.is_empty() || matches!(first, "System" | "Microsoft" | "Windows") {
            continue;
        }
        out.push(format!("cs:{path}"));
    }
    out
}

/// Local `#include "..."` directives. Angle-bracket includes are system
/// headers and only resolved when the project has a matching file.
fn c_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("#include") else {
            continue;
        };
        let rest = rest.trim();
        if let Some(name) = rest.strip_prefix('"').and_then(|r| r.split('"').next()) {
            if !name.is_empty() {
                out.push(format!("inc:{name}"));
            }
        } else if let Some(name) = rest.strip_prefix('<').and_then(|r| r.split('>').next()) {
            if !name.is_empty() {
                out.push(format!("sysinc:{name}"));
            }
        }
    }
    out
}

/// `use App\Models\User;`, `require_once 'x.php'`, `include 'x.php'`.
fn php_imports(text: &str) -> Vec<String> {
    static REQUIRE: OnceLock<Regex> = OnceLock::new();
    let require = REQUIRE.get_or_init(|| {
        Regex::new(r#"(?:require|include)(?:_once)?\s*\(?\s*['"]([^'"]+)['"]"#)
            .expect("valid regex")
    });
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("use ") {
            let path = rest.trim_end_matches(';').trim();
            let path = path.strip_prefix("function ").unwrap_or(path);
            let path = path.strip_prefix('\\').unwrap_or(path);
            if !path.is_empty() {
                out.push(format!("php:{path}"));
            }
        }
        for caps in require.captures_iter(trimmed) {
            let target = &caps[1];
            if target.ends_with(".php") || target.starts_with('.') {
                out.push(format!("inc:{target}"));
            }
        }
    }
    out
}

/// `require_relative "x"`, `require "x"`, `load "x"`.
fn ruby_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let (kind, rest) = if let Some(rest) = trimmed.strip_prefix("require_relative ") {
            ("rb:", rest)
        } else if let Some(rest) = trimmed.strip_prefix("require ") {
            ("rb:lib:", rest)
        } else if let Some(rest) = trimmed.strip_prefix("load ") {
            ("rb:", rest)
        } else {
            continue;
        };
        if let Some(target) = quoted(rest) {
            if kind == "rb:lib:" {
                out.push(format!("rb:lib:{target}"));
            } else {
                out.push(format!("{kind}{target}"));
            }
        }
    }
    out
}

fn rust_imports(path: &Path, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("mod ") {
            let name = rest.trim_end_matches(';').trim();
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                out.push(format!("mod:{name}"));
            }
        }
        if let Some(rest) = trimmed.strip_prefix("use ") {
            let path = rest.split(';').next().unwrap_or(rest).trim();
            if path.starts_with("crate::")
                || path.starts_with("super::")
                || path.starts_with("self::")
            {
                out.push(format!("use:{path}"));
            }
        }
    }
    let _ = path;
    out
}

fn js_imports(text: &str) -> Vec<String> {
    static FROM: OnceLock<Regex> = OnceLock::new();
    static REQUIRE: OnceLock<Regex> = OnceLock::new();
    let from = FROM.get_or_init(|| {
        Regex::new(r#"(?:from|import)\s*\(?\s*["']([^"']+)["']"#).expect("valid regex")
    });
    let require = REQUIRE
        .get_or_init(|| Regex::new(r#"require\s*\(\s*["']([^"']+)["']"#).expect("valid regex"));
    let mut out = Vec::new();
    for caps in from.captures_iter(text) {
        out.push(caps[1].to_string());
    }
    for caps in require.captures_iter(text) {
        out.push(caps[1].to_string());
    }
    out
}

fn python_imports(text: &str) -> Vec<String> {
    static FROM: OnceLock<Regex> = OnceLock::new();
    static IMPORT: OnceLock<Regex> = OnceLock::new();
    let from =
        FROM.get_or_init(|| Regex::new(r"^\s*from\s+(\.*[\w.]*)\s+import").expect("valid regex"));
    let import = IMPORT.get_or_init(|| Regex::new(r"^\s*import\s+([\w.]+)").expect("valid regex"));
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(caps) = from.captures(line) {
            out.push(format!("py:{}", &caps[1]));
        } else if let Some(caps) = import.captures(line) {
            out.push(format!("py:{}", &caps[1]));
        }
    }
    out
}

fn go_imports(text: &str) -> Vec<String> {
    static QUOTED: OnceLock<Regex> = OnceLock::new();
    let quoted = QUOTED.get_or_init(|| Regex::new(r#""([A-Za-z0-9_./-]+)""#).expect("valid regex"));
    let mut out = Vec::new();
    let mut in_block = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "import (" {
            in_block = true;
            continue;
        }
        if in_block && trimmed == ")" {
            in_block = false;
            continue;
        }
        let candidate = if in_block {
            Some(trimmed)
        } else {
            trimmed.strip_prefix("import ")
        };
        if let Some(candidate) = candidate {
            if let Some(caps) = quoted.captures(candidate) {
                out.push(format!("go:{}", &caps[1]));
            }
        }
    }
    out
}

pub(crate) fn resolve_import(root: &Path, from: &Path, target: &str) -> Option<PathBuf> {
    let from_dir = from.parent().unwrap_or(Path::new(""));
    let candidates: Vec<PathBuf> = if let Some(name) = target.strip_prefix("mod:") {
        vec![
            from_dir.join(format!("{name}.rs")),
            from_dir.join(name).join("mod.rs"),
        ]
    } else if let Some(path) = target.strip_prefix("use:") {
        let mut parts = path.split("::").collect::<Vec<_>>();
        while parts
            .first()
            .is_some_and(|p| matches!(*p, "crate" | "super" | "self"))
        {
            parts.remove(0);
        }
        if parts.is_empty() {
            return None;
        }
        let mut base = PathBuf::from("src");
        for part in &parts[..parts.len() - 1] {
            base.push(part);
        }
        let last = parts[parts.len() - 1];
        let mut out = vec![
            base.join(format!("{last}.rs")),
            base.join(last).join("mod.rs"),
            base.join(format!("{last}.ts")),
        ];
        // `use crate::foo::Bar` may refer to an item in foo.rs.
        if parts.len() >= 2 {
            let module = &parts[..parts.len() - 1];
            let mut mod_path = PathBuf::from("src");
            for part in module {
                mod_path.push(part);
            }
            out.push(mod_path.with_extension("rs"));
        }
        out
    } else if let Some(module) = target.strip_prefix("py:") {
        let mut base = from_dir.to_path_buf();
        let mut module = module;
        while let Some(rest) = module.strip_prefix('.') {
            base.pop();
            module = rest;
        }
        if module.is_empty() {
            return None;
        }
        let path = module.replace('.', "/");
        vec![
            base.join(format!("{path}.py")),
            base.join(&path).join("__init__.py"),
        ]
    } else if let Some(module) = target.strip_prefix("go:") {
        let go_mod = std::fs::read_to_string(root.join("go.mod")).unwrap_or_default();
        let prefix = go_mod
            .lines()
            .find_map(|l| l.trim().strip_prefix("module "))
            .map(str::trim)
            .unwrap_or_default();
        if !prefix.is_empty() {
            if let Some(rest) = module.strip_prefix(prefix) {
                let rest = rest.trim_start_matches('/');
                if rest.is_empty() {
                    return None;
                }
                return Some(PathBuf::from(rest).join("main.go"));
            }
        }
        return None;
    } else if let Some(module) = target.strip_prefix("jvm:") {
        let parts: Vec<&str> = module.split('.').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            return None;
        }
        let rel: PathBuf = parts.iter().collect();
        // The package path can sit below any source root (`src/main/java`,
        // `src/main/kotlin`, or the workspace root).
        let mut out = Vec::new();
        let mut base = Some(from_dir);
        while let Some(dir) = base {
            for ext in ["java", "kt", "scala"] {
                out.push(dir.join(&rel).with_extension(ext));
            }
            base = dir.parent();
            if dir.as_os_str().is_empty() {
                break;
            }
        }
        for ext in ["java", "kt", "scala"] {
            out.push(rel.with_extension(ext));
        }
        out
    } else if let Some(module) = target.strip_prefix("cs:") {
        let parts: Vec<&str> = module.split('.').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            return None;
        }
        let rel: PathBuf = parts.iter().collect();
        let mut out = vec![rel.with_extension("cs")];
        if parts.len() > 1 {
            let stripped: PathBuf = parts[1..].iter().collect();
            out.push(stripped.with_extension("cs"));
        }
        out
    } else if let Some(name) = target.strip_prefix("inc:") {
        let mut out = vec![
            from_dir.join(name),
            PathBuf::from(name),
            PathBuf::from("include").join(name),
            PathBuf::from("src").join(name),
        ];
        if !name.ends_with(".php") {
            out.push(from_dir.join(format!("{name}.php")));
        }
        out
    } else if let Some(name) = target.strip_prefix("sysinc:") {
        vec![PathBuf::from("include").join(name), PathBuf::from(name)]
    } else if let Some(module) = target.strip_prefix("php:") {
        let parts: Vec<&str> = module.split('\\').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        let rel: PathBuf = parts.iter().collect();
        out.push(rel.with_extension("php"));
        if parts.len() > 1 {
            // PSR-4 roots commonly map the first namespace segment to `src/`
            // or `app/`, so try the path without it as well.
            let stripped: PathBuf = parts[1..].iter().collect();
            out.push(PathBuf::from("src").join(&stripped).with_extension("php"));
            out.push(PathBuf::from("app").join(&stripped).with_extension("php"));
            out.push(stripped.with_extension("php"));
        }
        out
    } else if let Some(module) = target.strip_prefix("rb:") {
        let (module, under_lib) = match module.strip_prefix("lib:") {
            Some(rest) => (rest, true),
            None => (module, false),
        };
        let mut candidates = Vec::new();
        let with_ext = |p: PathBuf| {
            if p.extension().is_some() {
                p
            } else {
                p.with_extension("rb")
            }
        };
        if module.starts_with('.') {
            candidates.push(with_ext(crate::security::normalize(&from_dir.join(module))));
        } else if under_lib {
            candidates.push(with_ext(PathBuf::from("lib").join(module)));
            candidates.push(with_ext(PathBuf::from(module)));
        } else {
            candidates.push(with_ext(from_dir.join(module)));
            candidates.push(with_ext(PathBuf::from(module)));
        }
        candidates
    } else if target.starts_with('.') {
        let joined = crate::security::normalize(&from_dir.join(target));
        let mut out = vec![joined.clone()];
        for ext in ["ts", "tsx", "js", "jsx", "mjs", "cjs"] {
            out.push(joined.with_extension(ext));
        }
        for ext in ["ts", "tsx", "js", "jsx"] {
            out.push(joined.join(format!("index.{ext}")));
        }
        out
    } else if target.starts_with("@/") {
        let joined = PathBuf::from("src").join(target.trim_start_matches("@/"));
        let mut out = vec![joined.clone()];
        for ext in ["ts", "tsx", "js", "jsx"] {
            out.push(joined.with_extension(ext));
        }
        out
    } else {
        return None;
    };

    candidates
        .into_iter()
        .find(|candidate| root.join(candidate).is_file())
}

/// Reverse-dependency and relevant-test analysis for changed files.
pub fn impact(root: &Path, changed: &[String], depth: usize) -> Impact {
    let graph = dependency_graph(root);
    let normalize = |p: &str| -> String {
        let path = Path::new(p);
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        abs.strip_prefix(root)
            .unwrap_or(&abs)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let changed_set: HashSet<String> = changed.iter().map(|p| normalize(p)).collect();
    let mut reverse: HashMap<String, Vec<String>> = HashMap::new();
    for edge in &graph.edges {
        reverse
            .entry(edge.to.clone())
            .or_default()
            .push(edge.from.clone());
    }
    let mut dependents = BTreeSet::new();
    let mut frontier: VecDeque<(String, usize)> =
        changed_set.iter().map(|p| (p.clone(), 0usize)).collect();
    let mut visited = changed_set.clone();
    while let Some((node, level)) = frontier.pop_front() {
        if level >= depth {
            continue;
        }
        for parent in reverse.get(&node).cloned().unwrap_or_default() {
            if visited.insert(parent.clone()) {
                dependents.insert(parent.clone());
                frontier.push_back((parent, level + 1));
            }
        }
    }

    let mut tests = BTreeSet::new();
    let all_test_files: Vec<String> = graph
        .nodes
        .iter()
        .filter(|n| is_test_file(Path::new(n)))
        .cloned()
        .collect();
    for test in &all_test_files {
        if dependents.contains(test) || changed_set.contains(test) {
            tests.insert(test.clone());
        }
    }
    // Name-based fallback: foo.rs -> foo_test.rs, foo.test.ts, test_foo.py.
    for changed_path in &changed_set {
        let stem = Path::new(changed_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if stem.is_empty() {
            continue;
        }
        for test in &all_test_files {
            let test_stem = Path::new(test)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if test_stem.contains(&stem) || stem.contains(&test_stem) {
                tests.insert(test.clone());
            }
        }
    }

    Impact {
        changed: changed_set.into_iter().collect(),
        dependents: dependents.into_iter().collect(),
        tests: tests.into_iter().collect(),
        depth,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-repo-{}", crate::util::short_id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"demo\"\n\n[dependencies]\nserde = \"1\"\naxum = \"0.7\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("package.json"),
            "{\"dependencies\":{\"react\":\"18\"},\"devDependencies\":{\"vitest\":\"1\"}}",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("crates/core")).unwrap();
        std::fs::write(
            dir.join("crates/core/Cargo.toml"),
            "[package]\nname = \"core\"\n\n[dependencies]\ntokio = \"1\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("crates/core/src")).unwrap();
        std::fs::write(dir.join("crates/core/src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            dir.join("src/main.rs"),
            "mod lib_mod;\nuse crate::lib_mod::run;\nfn main(){ run(); }\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/lib_mod.rs"), "pub fn run() {}\n").unwrap();
        std::fs::write(dir.join("src/util.ts"), "export function helper() {}\n").unwrap();
        std::fs::write(
            dir.join("src/app.ts"),
            "import { helper } from \"./util\";\nexport function start(){ helper(); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("tests/app.test.ts"),
            "import { start } from \"../src/app\";\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn detects_languages_frameworks_and_tooling() {
        let dir = project();
        let ov = overview(&dir);
        assert!(ov.languages.iter().any(|l| l.name == "rust"));
        assert!(ov.languages.iter().any(|l| l.name == "typescript"));
        assert!(ov.frameworks.contains(&"Axum".to_string()));
        assert!(ov.frameworks.contains(&"React".to_string()));
        assert!(ov.build_systems.contains(&"cargo".to_string()));
        let entry_points: Vec<String> = ov
            .entry_points
            .iter()
            .map(|path| path.replace('\\', "/"))
            .collect();
        assert!(entry_points.contains(&"src/main.rs".to_string()));
        assert!(entry_points.contains(&"crates/core/src/main.rs".to_string()));
        assert!(ov.test_roots.contains(&"tests".to_string()));
        assert!(ov.dependencies.contains(&"serde".to_string()));
        assert!(ov.dependencies.contains(&"tokio".to_string()));
        assert!(ov.summary_line().contains("rust"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn builds_dependency_graph_and_impact() {
        let dir = project();
        let graph = dependency_graph(&dir);
        assert!(graph
            .edges
            .iter()
            .any(|e| e.from == "src/main.rs" && e.to == "src/lib_mod.rs"));
        assert!(graph
            .edges
            .iter()
            .any(|e| e.from == "src/app.ts" && e.to == "src/util.ts"));

        let first = impact(&dir, &["src/util.ts".into()], 2);
        assert!(first.dependents.contains(&"src/app.ts".to_string()));
        assert!(first.tests.contains(&"tests/app.test.ts".to_string()));
        assert!(first.render().contains("src/app.ts"));

        let second = impact(&dir, &["src/lib_mod.rs".into()], 2);
        assert!(second.dependents.contains(&"src/main.rs".to_string()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn identifies_test_files() {
        assert!(is_test_file(Path::new("tests/a.rs")));
        assert!(is_test_file(Path::new("src/a_test.rs")));
        assert!(is_test_file(Path::new("src/a.test.ts")));
        assert!(is_test_file(Path::new("pkg/test_a.py")));
        assert!(is_test_file(Path::new("src/test/java/AppTest.java")));
        assert!(is_test_file(Path::new("src/App.Tests.cs")));
        assert!(is_test_file(Path::new("spec/user_spec.rb")));
        assert!(!is_test_file(Path::new("src/a.rs")));
    }

    fn multi_language_project() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-repo-ml-{}", crate::util::short_id()));
        std::fs::create_dir_all(dir.join("src/main/java/com/example/app")).unwrap();
        std::fs::create_dir_all(dir.join("src/main/java/com/example/util")).unwrap();
        std::fs::create_dir_all(dir.join("src/Models")).unwrap();
        std::fs::create_dir_all(dir.join("lib/demo")).unwrap();
        std::fs::create_dir_all(dir.join("src/Demo")).unwrap();
        std::fs::create_dir_all(dir.join("include/demo")).unwrap();
        std::fs::create_dir_all(dir.join("src/Demo/Models")).unwrap();
        std::fs::create_dir_all(dir.join("migrations")).unwrap();
        std::fs::write(
            dir.join("src/main/java/com/example/app/Main.java"),
            "package com.example.app;\nimport com.example.util.Helper;\npublic class Main {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/main/java/com/example/util/Helper.java"),
            "package com.example.util;\npublic class Helper {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/Models/User.php"),
            "<?php\nnamespace App\\Models;\nclass User {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/Controller.php"),
            "<?php\nuse App\\Models\\User;\nrequire_once 'Models/User.php';\n",
        )
        .unwrap();
        std::fs::write(dir.join("lib/demo/user.rb"), "class User\nend\n").unwrap();
        std::fs::write(dir.join("lib/demo/app.rb"), "require_relative 'user'\n").unwrap();
        std::fs::write(
            dir.join("src/Demo/Program.cs"),
            "using Demo.Models;\nclass Program { static void Main() {} }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/Demo/Models/User.cs"),
            "namespace Demo.Models;\npublic class User {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("include/demo/api.h"),
            "#pragma once\nint api(void);\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/main.c"),
            "#include \"demo/api.h\"\n#include <stdio.h>\nint main(void){return api();}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("composer.json"),
            r#"{"require":{"php":"^8.2","laravel/framework":"^10.0"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("Gemfile"), "gem \"rails\", \"~> 7.0\"\n").unwrap();
        std::fs::write(
            dir.join("build.gradle"),
            "dependencies {\n  implementation(\"org.springframework.boot:spring-boot-starter-web:3.2.0\")\n}\n",
        )
        .unwrap();
        std::fs::write(dir.join("openapi.yaml"), "openapi: 3.0.0\n").unwrap();
        std::fs::write(
            dir.join("migrations/001_init.sql"),
            "create table users(id int);\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn resolves_jvm_php_ruby_csharp_and_c_imports() {
        let dir = multi_language_project();
        let graph = dependency_graph(&dir);
        let has = |from: &str, to: &str| {
            graph
                .edges
                .iter()
                .any(|edge| edge.from == from && edge.to == to)
        };
        assert!(
            has(
                "src/main/java/com/example/app/Main.java",
                "src/main/java/com/example/util/Helper.java"
            ),
            "{:?}",
            graph.edges
        );
        assert!(
            has("src/Controller.php", "src/Models/User.php"),
            "{:?}",
            graph.edges
        );
        assert!(
            has("lib/demo/app.rb", "lib/demo/user.rb"),
            "{:?}",
            graph.edges
        );
        assert!(
            has("src/Demo/Program.cs", "src/Demo/Models/User.cs"),
            "{:?}",
            graph.edges
        );
        assert!(has("src/main.c", "include/demo/api.h"), "{:?}", graph.edges);
        // System headers are not local dependencies.
        assert!(!graph.edges.iter().any(|edge| edge.to.contains("stdio")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detects_frameworks_build_systems_and_api_schema() {
        let dir = multi_language_project();
        let ov = overview(&dir);
        assert!(
            ov.frameworks.contains(&"Laravel".to_string()),
            "{:?}",
            ov.frameworks
        );
        assert!(
            ov.frameworks.contains(&"Rails".to_string()),
            "{:?}",
            ov.frameworks
        );
        assert!(
            ov.frameworks.contains(&"Spring Boot".to_string()),
            "{:?}",
            ov.frameworks
        );
        assert!(ov.build_systems.contains(&"gradle".to_string()));
        assert!(ov.build_systems.contains(&"composer".to_string()));
        assert!(ov.build_systems.contains(&"bundler".to_string()));
        assert!(ov.api_surfaces.contains(&"openapi.yaml".to_string()));
        assert!(ov
            .schema_files
            .iter()
            .any(|file| file.contains("001_init.sql")));
        assert!(ov
            .architecture
            .iter()
            .any(|note| note.contains("multi-package")));
        assert!(ov.dependencies.iter().any(|d| d == "laravel/framework"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_public_api_changes_from_a_diff() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
index 111..222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,0 +10,2 @@
+pub fn added_helper() {}
+fn private_helper() {}
@@ -20,2 +21,1 @@ impl Thing {
-pub fn removed_api(&self) {}
-pub struct Gone;
+pub struct Gone;
diff --git a/web/app.ts b/web/app.ts
index 333..444 100644
--- a/web/app.ts
+++ b/web/app.ts
@@ -1,1 +1,1 @@
-export function start() {}
+export function start(flag: boolean) {}
";
        let changes = parse_api_diff(diff);
        assert!(
            changes.iter().any(|c| c.path == "src/lib.rs"
                && c.kind == "removed"
                && c.symbol == "removed_api"),
            "{changes:?}"
        );
        assert!(
            changes
                .iter()
                .any(|c| c.kind == "changed" && c.symbol == "Gone"),
            "{changes:?}"
        );
        assert!(
            changes
                .iter()
                .any(|c| c.kind == "changed" && c.symbol == "start"),
            "{changes:?}"
        );
        assert!(!changes.iter().any(|c| c.symbol == "private_helper"));
        assert!(!changes.iter().any(|c| c.symbol == "added_helper"));
    }
}
