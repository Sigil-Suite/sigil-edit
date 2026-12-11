// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The SigilEdit repository's own rules, checked by unit tests:
//!
//! - every source file starts with the MPL 2.0 header (1.10);
//! - the DICOM library, standard data, data model, save engine, renderer and
//!   MCP bridge are separate crates with a library API (1.8, 1.16);
//! - no crate except the app depends on Slint, and no crate depends on the
//!   app (1.16);
//! - no core crate reaches into another crate's source files (1.8);
//! - every dependency comes from crates.io or from this workspace, so no
//!   crate depends on code from outside this workspace (1.1);
//! - no file outside `crates/sigiledit-standard/text/`, the text quoted from
//!   the DICOM Standard and the IHE-RO Technical Framework, reads a file in
//!   it except under `#[cfg(feature = "standard-text")]`, so the public
//!   tree, which leaves that folder out (`PUBLIC-EXCLUDE`), cannot depend on
//!   it by accident;
//! - every test is in exactly one tier of the test pyramid, and every
//!   end-to-end test that is not a smoke test is ignored by default, so the
//!   pull-request gate never runs it (14.2–14.5);
//! - every file in a tier's test binary (`tests/integration/`,
//!   `tests/e2e/`) is a module its `main.rs` declares, so none is left out
//!   of the build;
//! - every pipeline file (`azure-pipelines.yml` and the YAML under `ci/`)
//!   is valid YAML, so a broken one fails here rather than when Azure
//!   Pipelines reads it.
//!
//! This crate is a tool for the repository and is not part of the app.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The MPL 2.0 header (Exhibit A of the licence) that opens every source file.
pub const MPL_HEADER: &str = "\
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
";

/// The app crate: the only crate that may depend on Slint.
pub const APP_CRATE: &str = "sigiledit";

/// The core crates, each behind its own public API.
pub const CORE_CRATES: [&str; 6] = [
    "sigiledit-dicom",
    "sigiledit-standard",
    "sigiledit-model",
    "sigiledit-save",
    "sigiledit-render",
    "sigiledit-mcp",
];

/// The `source` cargo gives a dependency from crates.io.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// Whether `path` is a source file that must carry the MPL header.
pub fn is_source_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("rs" | "slint")
    )
}

/// Whether `contents` starts with the MPL header.
pub fn has_mpl_header(contents: &str) -> bool {
    contents.starts_with(MPL_HEADER)
}

/// Every source file under `root`, skipping build output (`target`) and
/// hidden folders such as `.git`.
pub fn source_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    pending.push(path);
                }
            } else if file_type.is_file() && is_source_file(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Whether a source file reaches outside its own crate for code: a
/// `#[path = …]` module or an `include!`-family macro on a parent path.
pub fn reaches_outside_crate(contents: &str) -> bool {
    contents.lines().any(|line| {
        let line = line.trim_start();
        if line.starts_with("//") {
            return false;
        }
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        compact.contains("#[path=")
            || (compact.contains("include") && compact.contains('!') && compact.contains(".."))
    })
}

/// The folder of the text quoted from the DICOM Standard and the IHE-RO
/// Technical Framework, relative to the workspace root. `PUBLIC-EXCLUDE`
/// lists it, so the public copy of the repository does not have it.
pub const STANDARD_TEXT_DIR: &str = "crates/sigiledit-standard/text/";

/// The file at the workspace root that lists the paths left out of the
/// public copy of the repository, one git pathspec per line.
pub const PUBLIC_EXCLUDE: &str = "PUBLIC-EXCLUDE";

/// Whether the code on `line` names a file of the text folder: a path
/// through `sigiledit-standard/text/`, or `/text/` at the start of a string,
/// as `concat!(env!("CARGO_MANIFEST_DIR"), "/text/…")` writes one in the
/// standard crate. Other strings, such as the MIME type `text/plain`, do
/// not count.
fn names_text_folder(line: &str) -> bool {
    line.contains("sigiledit-standard/text/") || line.contains("\"/text/")
}

/// Whether `compact`, an attribute without its spaces, turns code on only
/// with the `standard-text` feature.
fn is_standard_text_gate(compact: &str) -> bool {
    (compact.starts_with("#[cfg(") || compact.starts_with("#![cfg("))
        && compact.contains("feature=\"standard-text\"")
        && !compact.contains("not(")
}

/// The change in nesting of `code`: brackets opened less brackets closed,
/// outside string and character literals.
fn nesting_change(code: &str) -> i64 {
    let mut change = 0;
    let mut in_string = false;
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_string => {
                chars.next();
            }
            '"' => in_string = !in_string,
            '\'' if !in_string => {
                // A character literal such as '{' or '\'': skip it. A
                // lifetime has no closing quote two characters on.
                let rest: Vec<char> = chars.clone().take(3).collect();
                let skip = match rest.as_slice() {
                    ['\\', _, '\''] => 3,
                    [_, '\'', ..] => 2,
                    _ => 0,
                };
                for _ in 0..skip {
                    chars.next();
                }
            }
            '{' | '(' | '[' if !in_string => change += 1,
            '}' | ')' | ']' if !in_string => change -= 1,
            _ => {}
        }
    }
    change
}

/// Whether a source file reads a file of the text folder
/// ([`STANDARD_TEXT_DIR`]) outside an item, statement or module marked
/// `#[cfg(feature = "standard-text")]`: an `include_str!`, an
/// `include_bytes!`, or a path to read at run time, written as a string.
/// A file whose inner attribute is that gate is gated whole. Comments do
/// not count.
pub fn reads_standard_text_ungated(contents: &str) -> bool {
    // The gate seen, waiting for its item; then the nesting outside the
    // gated item while inside it.
    let mut pending = false;
    let mut gated_outside: Option<i64> = None;
    let mut depth: i64 = 0;
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        if is_standard_text_gate(&compact) {
            if compact.starts_with("#![") {
                return false;
            }
            if gated_outside.is_none() {
                pending = true;
            }
            continue;
        }
        if pending && compact.starts_with("#[") {
            continue;
        }
        if pending {
            gated_outside = Some(depth);
            pending = false;
        }
        if gated_outside.is_none() && names_text_folder(trimmed) {
            return true;
        }
        depth += nesting_change(trimmed);
        if let Some(outside) = gated_outside
            && depth <= outside
            && (trimmed.ends_with(';') || trimmed.ends_with('}') || trimmed.ends_with("},"))
        {
            gated_outside = None;
        }
    }
    false
}

/// Whether `name` is a Slint UI package.
pub fn is_ui_package(name: &str) -> bool {
    name == "slint" || name.starts_with("slint-") || name.starts_with("i-slint-")
}

/// One dependency of a workspace package, as `cargo metadata` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The package name.
    pub name: String,
    /// Where it comes from: `None` for a path dependency.
    pub source: Option<String>,
    /// Its folder, for a path dependency.
    pub path: Option<PathBuf>,
}

/// One workspace package, as `cargo metadata` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The package name.
    pub name: String,
    /// The folder holding its `Cargo.toml`.
    pub dir: PathBuf,
    /// Whether it has a library target, that is, a public API.
    pub has_lib: bool,
    /// Its normal, build and dev dependencies.
    pub dependencies: Vec<Dependency>,
}

/// Reads the workspace packages from `cargo metadata --format-version 1` JSON.
pub fn parse_metadata(json: &str) -> Result<Vec<Package>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let packages = root["packages"]
        .as_array()
        .ok_or("cargo metadata has no `packages` list")?;
    let members: Vec<&str> = root["workspace_members"]
        .as_array()
        .ok_or("cargo metadata has no `workspace_members` list")?
        .iter()
        .filter_map(Value::as_str)
        .collect();

    packages
        .iter()
        .filter(|p| p["id"].as_str().is_some_and(|id| members.contains(&id)))
        .map(parse_package)
        .collect()
}

fn parse_package(package: &Value) -> Result<Package, String> {
    let name = package["name"]
        .as_str()
        .ok_or("a package has no name")?
        .to_owned();
    let manifest = package["manifest_path"]
        .as_str()
        .ok_or_else(|| format!("{name} has no manifest path"))?;
    let dir = Path::new(manifest)
        .parent()
        .ok_or_else(|| format!("{name}'s manifest path has no folder"))?
        .to_path_buf();
    let has_lib = package["targets"].as_array().is_some_and(|targets| {
        targets.iter().any(|t| {
            t["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k == "lib"))
        })
    });
    let dependencies = package["dependencies"]
        .as_array()
        .ok_or_else(|| format!("{name} has no dependency list"))?
        .iter()
        .map(|d| {
            Ok(Dependency {
                name: d["name"]
                    .as_str()
                    .ok_or_else(|| format!("a dependency of {name} has no name"))?
                    .to_owned(),
                source: d["source"].as_str().map(str::to_owned),
                path: d["path"].as_str().map(PathBuf::from),
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Package {
        name,
        dir,
        has_lib,
        dependencies,
    })
}

/// Every way the workspace packages break the crate rules, one message each.
/// An empty list means the dependency graph is sound.
pub fn dependency_violations(packages: &[Package], workspace_root: &Path) -> Vec<String> {
    let mut violations = Vec::new();

    for core in CORE_CRATES {
        match packages.iter().find(|p| p.name == core) {
            None => violations.push(format!("the core crate {core} is missing")),
            Some(p) if !p.has_lib => {
                violations.push(format!("the core crate {core} has no library API"))
            }
            Some(_) => {}
        }
    }
    if !packages.iter().any(|p| p.name == APP_CRATE) {
        violations.push(format!("the app crate {APP_CRATE} is missing"));
    }

    for package in packages {
        for dep in &package.dependencies {
            if package.name != APP_CRATE && is_ui_package(&dep.name) {
                violations.push(format!(
                    "{} depends on the UI package {}; only {APP_CRATE} may",
                    package.name, dep.name
                ));
            }
            if dep.name == APP_CRATE {
                violations.push(format!("{} depends on the app crate", package.name));
            }
            match (&dep.source, &dep.path) {
                (None, Some(path)) => {
                    let is_member = packages.iter().any(|p| &p.dir == path);
                    if !is_member || !path.starts_with(workspace_root) {
                        violations.push(format!(
                            "{} depends on {} at {}, outside this workspace",
                            package.name,
                            dep.name,
                            path.display()
                        ));
                    }
                }
                (Some(source), _) if source == CRATES_IO => {}
                (Some(source), _) => violations.push(format!(
                    "{} depends on {} from {source}; only crates.io and this workspace are allowed",
                    package.name, dep.name
                )),
                (None, None) => violations.push(format!(
                    "{} depends on {} from an unknown source",
                    package.name, dep.name
                )),
            }
        }
    }

    violations
}

/// The `#[ignore]` reason that marks an end-to-end test as outside the
/// pull-request gate.
pub const E2E_IGNORE_REASON: &str = "e2e";

/// The name prefix of a smoke test: an end-to-end test the pull-request gate
/// runs.
pub const SMOKE_PREFIX: &str = "smoke_";

/// The tier of a test file in a crate's `tests` folder, from its name or
/// from the tier's folder it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestFileTier {
    /// A module of `tests/integration/main.rs`, or `integration_<name>.rs`.
    Integration,
    /// A module of `tests/e2e/main.rs`, or `e2e_<name>.rs`: end-to-end
    /// tests, a few of them smoke tests.
    EndToEnd,
}

/// The tier whose one test binary a folder directly in a `tests` folder
/// holds: `integration` (`tests/integration/main.rs` and its modules) or
/// `e2e`. Other folders hold helper modules.
pub fn tier_folder(name: &str) -> Option<TestFileTier> {
    match name {
        "integration" => Some(TestFileTier::Integration),
        "e2e" => Some(TestFileTier::EndToEnd),
        _ => None,
    }
}

/// Whether a test binary's `main.rs` declares the module `name` (`mod
/// name;`, with or without a visibility). A file in a tier's folder that no
/// `mod` names is never compiled, so its tests would never run.
pub fn declares_module(main: &str, name: &str) -> bool {
    let declaration = format!("mod {name};");
    main.lines().any(|line| {
        let line = line.trim();
        let line = line
            .strip_prefix("pub(crate) ")
            .or_else(|| line.strip_prefix("pub "))
            .unwrap_or(line);
        line == declaration
    })
}

/// The `tests` folder of the package that `path` is in, if `path` is under
/// one: the nearest folder named `tests` beside a `Cargo.toml`.
fn package_tests_dir(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|dir| {
        dir.file_name().is_some_and(|name| name == "tests")
            && dir
                .parent()
                .is_some_and(|package| package.join("Cargo.toml").is_file())
    })
}

/// Whether `path` is a test target of its own: a Rust file directly inside a
/// `tests` folder. Files in folders below `tests` are the modules of a
/// tier's binary (see [`tier_folder`]) or shared helper modules. The caller
/// checks that the `tests` folder is a package's, beside its `Cargo.toml`.
pub fn is_test_target(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "rs")
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|d| d == "tests")
}

/// The tier a test target's file name puts it in, or `None` for a name that
/// gives no tier.
pub fn test_file_tier(path: &Path) -> Option<TestFileTier> {
    let stem = path.file_stem()?.to_str()?;
    if stem.starts_with("integration_") {
        Some(TestFileTier::Integration)
    } else if stem.starts_with("e2e_") {
        Some(TestFileTier::EndToEnd)
    } else {
        None
    }
}

/// One test function found in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestFn {
    /// The function name.
    pub name: String,
    /// `None` when the test runs by default; `Some(reason)` when it carries
    /// `#[ignore]`, with an empty reason for a bare `#[ignore]`.
    pub ignore: Option<String>,
}

/// The test functions in `contents`: functions marked `#[test]` (or
/// `#[<path>::test]`), with their `#[ignore]` reason if they have one.
///
/// This reads attributes line by line and is meant for this repository's
/// own, rustfmt-formatted code, not for every Rust file.
pub fn test_functions(contents: &str) -> Vec<TestFn> {
    let mut found = Vec::new();
    let mut is_test = false;
    let mut ignore: Option<String> = None;
    for line in contents.lines() {
        let mut rest = line.trim();
        if rest.starts_with("//") {
            continue;
        }
        while let Some(attr_body) = rest.strip_prefix("#[") {
            let Some(end) = attr_body.find(']') else {
                break;
            };
            let attr: String = attr_body[..end]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if attr == "test" || attr.ends_with("::test") {
                is_test = true;
            } else if attr == "ignore" {
                ignore = Some(String::new());
            } else if let Some(reason) = attr.strip_prefix("ignore=") {
                ignore = Some(reason.trim_matches('"').to_owned());
            }
            rest = attr_body[end + 1..].trim_start();
        }
        if rest.is_empty() {
            continue;
        }
        if is_test && let Some(name) = fn_name(rest) {
            found.push(TestFn {
                name: name.to_owned(),
                ignore: ignore.take(),
            });
        }
        is_test = false;
        ignore = None;
    }
    found
}

/// The function name declared on `line`, if it declares a function.
fn fn_name(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word == "fn" {
            let next = words.next()?;
            let end = next
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(next.len());
            return Some(&next[..end]);
        }
        if !matches!(word, "pub" | "async" | "const" | "unsafe") && !word.starts_with("pub(") {
            return None;
        }
    }
    None
}

/// Every way the tests in one source file break the test-tier rules, one
/// message each. `is_e2e_file` says whether the file is an end-to-end test
/// target; `file` names it in the messages.
///
/// - In an end-to-end file, a smoke test (`smoke_<name>`) runs by default and
///   every other test is marked `#[ignore = "e2e"]`.
/// - Outside end-to-end files, no test is named as a smoke test or marked as
///   an end-to-end test, so smoke tests stay a subset of the end-to-end tests.
pub fn test_tier_violations(file: &str, is_e2e_file: bool, contents: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for test in test_functions(contents) {
        let is_smoke = test.name.starts_with(SMOKE_PREFIX);
        let is_e2e_ignored = test.ignore.as_deref() == Some(E2E_IGNORE_REASON);
        if is_e2e_file {
            if is_smoke && test.ignore.is_some() {
                violations.push(format!(
                    "{file}: the smoke test {} is ignored; the pull-request gate must run it",
                    test.name
                ));
            } else if !is_smoke && !is_e2e_ignored {
                violations.push(format!(
                    "{file}: the end-to-end test {} needs #[ignore = \"{E2E_IGNORE_REASON}\"], \
                     or the {SMOKE_PREFIX} prefix if it is a smoke test",
                    test.name
                ));
            }
        } else if is_smoke {
            violations.push(format!(
                "{file}: {} is named as a smoke test but is not in an end-to-end test file",
                test.name
            ));
        } else if is_e2e_ignored {
            violations.push(format!(
                "{file}: {} is marked as an end-to-end test but is not in an end-to-end test file",
                test.name
            ));
        }
    }
    violations
}

/// Every way the source files under `root` break the test-tier rules: test
/// targets whose names give no tier, files in a tier's folder that its
/// `main.rs` leaves out, and tests tagged for the wrong tier.
pub fn workspace_test_tier_violations(root: &Path) -> io::Result<Vec<String>> {
    let mut violations = Vec::new();
    for path in source_files(root)? {
        let file = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let mut is_e2e_file = false;
        if let Some(tests) = package_tests_dir(&path) {
            let in_tests = path.strip_prefix(tests).unwrap_or(&path);
            let mut parts = in_tests.iter().filter_map(|part| part.to_str());
            let first = parts.next().unwrap_or_default();
            let second = parts.next();
            if second.is_none() {
                match test_file_tier(&path) {
                    None => violations.push(format!(
                        "{file}: a test file directly in tests/ is named integration_<name>.rs \
                         or e2e_<name>.rs; most tests are a module of tests/integration/ or \
                         tests/e2e/"
                    )),
                    Some(tier) => is_e2e_file = tier == TestFileTier::EndToEnd,
                }
            } else if let (Some(tier), Some(second)) = (tier_folder(first), second) {
                is_e2e_file = tier == TestFileTier::EndToEnd;
                let module = second.strip_suffix(".rs").unwrap_or(second);
                if second != "main.rs" {
                    let main = tests.join(first).join("main.rs");
                    let declared =
                        fs::read_to_string(&main).is_ok_and(|main| declares_module(&main, module));
                    if !declared {
                        violations.push(format!(
                            "{file}: tests/{first}/main.rs does not declare `mod {module};`, \
                             so these tests never build or run"
                        ));
                    }
                }
            }
        }
        let contents = fs::read_to_string(&path)?;
        violations.extend(test_tier_violations(&file, is_e2e_file, &contents));
    }
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("the workspace root is two folders up")
            .to_path_buf()
    }

    fn package(name: &str, dir: &str, dependencies: Vec<Dependency>) -> Package {
        Package {
            name: name.to_owned(),
            dir: PathBuf::from(dir),
            has_lib: true,
            dependencies,
        }
    }

    fn crates_io(name: &str) -> Dependency {
        Dependency {
            name: name.to_owned(),
            source: Some(CRATES_IO.to_owned()),
            path: None,
        }
    }

    fn local(name: &str, path: &str) -> Dependency {
        Dependency {
            name: name.to_owned(),
            source: None,
            path: Some(PathBuf::from(path)),
        }
    }

    fn sound_workspace() -> Vec<Package> {
        let mut packages: Vec<Package> = CORE_CRATES
            .iter()
            .map(|c| package(c, &format!("/ws/crates/{c}"), vec![]))
            .collect();
        packages.push(package(
            APP_CRATE,
            "/ws/crates/sigiledit",
            vec![
                crates_io("slint"),
                local("sigiledit-model", "/ws/crates/sigiledit-model"),
            ],
        ));
        packages
    }

    fn core_mut<'a>(packages: &'a mut [Package], name: &str) -> &'a mut Package {
        packages.iter_mut().find(|p| p.name == name).unwrap()
    }

    // MPL header

    #[test]
    fn a_file_starting_with_the_header_has_it() {
        assert!(has_mpl_header(&format!("{MPL_HEADER}\nfn main() {{}}\n")));
    }

    #[test]
    fn a_file_without_the_header_lacks_it() {
        assert!(!has_mpl_header("fn main() {}\n"));
    }

    #[test]
    fn a_header_below_other_text_does_not_count() {
        assert!(!has_mpl_header(&format!("//! Docs\n{MPL_HEADER}")));
    }

    #[test]
    fn rust_and_slint_files_are_source_files() {
        assert!(is_source_file(Path::new("src/lib.rs")));
        assert!(is_source_file(Path::new("ui/app-window.slint")));
        assert!(!is_source_file(Path::new("Cargo.toml")));
        assert!(!is_source_file(Path::new("README.md")));
    }

    #[test]
    fn every_source_file_in_the_repo_has_the_mpl_header() {
        let files = source_files(&workspace_root()).unwrap();
        assert!(!files.is_empty());
        let missing: Vec<_> = files
            .iter()
            .filter(|f| !has_mpl_header(&fs::read_to_string(f).unwrap()))
            .collect();
        assert!(missing.is_empty(), "no MPL header in {missing:#?}");
    }

    #[test]
    fn the_licence_file_is_the_mpl_2_0() {
        let licence = fs::read_to_string(workspace_root().join("LICENSE")).unwrap();
        assert!(licence.starts_with("Mozilla Public License Version 2.0\n"));
        assert!(licence.contains("Exhibit B - \"Incompatible With Secondary Licenses\" Notice"));
    }

    // Reaching into other crates

    #[test]
    fn a_path_module_reaches_outside_the_crate() {
        assert!(reaches_outside_crate(
            "#[path = \"../../sigiledit-dicom/src/vr.rs\"]\nmod vr;"
        ));
    }

    #[test]
    fn including_a_parent_path_reaches_outside_the_crate() {
        assert!(reaches_outside_crate(
            "include!(\"../../sigiledit-model/src/command.rs\");"
        ));
        assert!(reaches_outside_crate(
            "const X: &str = include_str!( \"../../x/data.json\" );"
        ));
    }

    #[test]
    fn including_build_output_stays_inside_the_crate() {
        assert!(!reaches_outside_crate(
            "include!(concat!(env!(\"OUT_DIR\"), \"/elements.rs\"));"
        ));
    }

    #[test]
    fn comments_do_not_reach_outside_the_crate() {
        assert!(!reaches_outside_crate(
            "// never include!(\"../other/src/lib.rs\")"
        ));
    }

    #[test]
    fn no_crate_source_file_reaches_outside_its_crate() {
        // Only the shipped crates: this tool's own tests quote the patterns.
        let offending: Vec<_> = source_files(&workspace_root().join("crates"))
            .unwrap()
            .into_iter()
            .filter(|f| reaches_outside_crate(&fs::read_to_string(f).unwrap()))
            .collect();
        assert!(
            offending.is_empty(),
            "reaching outside the crate: {offending:#?}"
        );
    }

    // The Standard's text

    #[test]
    fn including_the_text_folder_without_the_gate_reads_it_ungated() {
        let ungated = [
            "pub const D: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/text/d.json\"));",
            "pub const D: &str = include_str!(concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \"/text/d.json\"\n));",
            "const S: &str = include_str!(\"../../crates/sigiledit-standard/text/sources.json\");",
            "fn f() { let _ = std::fs::read(\"crates/sigiledit-standard/text/ihe_ro.json\"); }",
            "#[cfg(test)]\nconst D: &[u8] = include_bytes!(\"/text/d.json\");",
        ];
        for contents in ungated {
            assert!(reads_standard_text_ungated(contents), "{contents}");
        }
    }

    #[test]
    fn including_the_text_folder_under_the_gate_is_allowed() {
        let gated = [
            "#[cfg(feature = \"standard-text\")]\npub const D: &str = include_str!(concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \"/text/d.json\"\n));",
            "#[cfg(feature = \"standard-text\")]\n#[test]\nfn t() {\n    let s = include_str!(\"../../crates/sigiledit-standard/text/s.json\");\n    assert!(!s.is_empty());\n}",
            "#[cfg(all(test, feature = \"standard-text\"))]\nmod tests {\n    const S: &str = include_str!(\"/text/s.json\");\n}",
            "fn rows() -> Vec<u8> {\n    #[cfg(feature = \"standard-text\")]\n    let rows = include_bytes!(\"/text/d.json\").to_vec();\n    #[cfg(not(feature = \"standard-text\"))]\n    let rows = Vec::new();\n    rows\n}",
            "#![cfg(feature = \"standard-text\")]\nconst D: &str = include_str!(\"/text/d.json\");",
        ];
        for contents in gated {
            assert!(!reads_standard_text_ungated(contents), "{contents}");
        }
    }

    #[test]
    fn the_gate_ends_with_its_item() {
        let after = "#[cfg(feature = \"standard-text\")]\nconst A: &str = include_str!(\"/text/a.json\");\nconst B: &str = include_str!(\"/text/b.json\");";
        assert!(reads_standard_text_ungated(after), "B is not gated");
        let after_block = "#[cfg(feature = \"standard-text\")]\nmod gated {\n    const A: &str = \"{\";\n}\nconst B: &str = include_str!(\"/text/b.json\");";
        assert!(
            reads_standard_text_ungated(after_block),
            "B after the module"
        );
        let not = "#[cfg(not(feature = \"standard-text\"))]\nconst A: &str = include_str!(\"/text/a.json\");";
        assert!(reads_standard_text_ungated(not), "not(…) is no gate");
    }

    #[test]
    fn comments_and_other_text_paths_do_not_read_the_text_folder() {
        for contents in [
            "// include_str!(\"/text/d.json\")",
            "/// See `crates/sigiledit-standard/text/descriptions.json`.",
            "//! The `text` folder: `sigiledit-standard/text/ihe_ro.json`.",
            "const MIME: &str = \"text/plain\";",
            "panic!(\"text/{file} does not load\");",
            "let folder = data.join(\"text\");",
        ] {
            assert!(!reads_standard_text_ungated(contents), "{contents}");
        }
    }

    #[test]
    fn nesting_ignores_brackets_in_strings_and_characters() {
        assert_eq!(nesting_change("f(a, [b], { c })"), 0);
        assert_eq!(nesting_change("let s = \"({[\";"), 0);
        assert_eq!(nesting_change("match c { '{' => 1, '\\'' => 2,"), 1);
        assert_eq!(nesting_change("fn f<'a>(x: &'a str) {"), 1);
    }

    #[test]
    fn no_file_outside_the_text_folder_reads_it_ungated() {
        // This tool's own tests quote the patterns.
        let root = workspace_root();
        let offending: Vec<_> = source_files(&root)
            .unwrap()
            .into_iter()
            .filter(|f| {
                let relative = f.strip_prefix(&root).unwrap_or(f);
                !relative.starts_with(Path::new("crates").join("sigiledit-standard").join("text"))
                    && !relative.starts_with(Path::new("tools").join("repo-rules"))
            })
            .filter(|f| reads_standard_text_ungated(&fs::read_to_string(f).unwrap()))
            .collect();
        assert!(
            offending.is_empty(),
            "reading the text folder without #[cfg(feature = \"standard-text\")]: \
             {offending:#?}"
        );
    }

    #[test]
    fn the_public_copy_leaves_out_the_text_folder_and_nothing_else() {
        let listed = fs::read_to_string(workspace_root().join(PUBLIC_EXCLUDE)).unwrap();
        let lines: Vec<&str> = listed.lines().collect();
        assert_eq!(lines, [STANDARD_TEXT_DIR]);
    }

    // Dependency graph

    #[test]
    fn slint_packages_are_ui_packages() {
        assert!(is_ui_package("slint"));
        assert!(is_ui_package("slint-build"));
        assert!(is_ui_package("i-slint-core"));
        assert!(!is_ui_package("serde_json"));
        assert!(!is_ui_package("slintlike"));
    }

    #[test]
    fn a_sound_workspace_has_no_violations() {
        assert_eq!(
            dependency_violations(&sound_workspace(), Path::new("/ws")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_core_depending_on_slint_is_a_violation() {
        let mut packages = sound_workspace();
        core_mut(&mut packages, "sigiledit-render")
            .dependencies
            .push(crates_io("i-slint-core"));
        let violations = dependency_violations(&packages, Path::new("/ws"));
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("sigiledit-render depends on the UI package"));
    }

    #[test]
    fn depending_on_the_app_is_a_violation() {
        let mut packages = sound_workspace();
        core_mut(&mut packages, "sigiledit-mcp")
            .dependencies
            .push(local(APP_CRATE, "/ws/crates/sigiledit"));
        let violations = dependency_violations(&packages, Path::new("/ws"));
        assert_eq!(violations, ["sigiledit-mcp depends on the app crate"]);
    }

    #[test]
    fn a_path_dependency_outside_the_workspace_is_a_violation() {
        let mut packages = sound_workspace();
        core_mut(&mut packages, "sigiledit-dicom")
            .dependencies
            .push(local("other-core", "/elsewhere/other/core"));
        let violations = dependency_violations(&packages, Path::new("/ws"));
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("outside this workspace"));
    }

    #[test]
    fn a_git_dependency_is_a_violation() {
        let mut packages = sound_workspace();
        core_mut(&mut packages, "sigiledit-save")
            .dependencies
            .push(Dependency {
                name: "sigil-factory".to_owned(),
                source: Some("git+https://example.com/sigil-factory".to_owned()),
                path: None,
            });
        let violations = dependency_violations(&packages, Path::new("/ws"));
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("only crates.io and this workspace"));
    }

    #[test]
    fn a_missing_core_is_a_violation() {
        let packages: Vec<_> = sound_workspace()
            .into_iter()
            .filter(|p| p.name != "sigiledit-standard")
            .collect();
        assert_eq!(
            dependency_violations(&packages, Path::new("/ws")),
            ["the core crate sigiledit-standard is missing"]
        );
    }

    #[test]
    fn a_core_without_a_library_is_a_violation() {
        let mut packages = sound_workspace();
        core_mut(&mut packages, "sigiledit-model").has_lib = false;
        assert_eq!(
            dependency_violations(&packages, Path::new("/ws")),
            ["the core crate sigiledit-model has no library API"]
        );
    }

    #[test]
    fn metadata_json_is_read_for_workspace_members_only() {
        let json = r#"{
            "workspace_members": ["path+file:///ws/crates/a#0.1.0"],
            "packages": [
                {
                    "id": "path+file:///ws/crates/a#0.1.0",
                    "name": "a",
                    "manifest_path": "/ws/crates/a/Cargo.toml",
                    "targets": [{ "kind": ["lib"] }],
                    "dependencies": [
                        { "name": "serde_json", "source": "registry+https://github.com/rust-lang/crates.io-index", "path": null },
                        { "name": "b", "source": null, "path": "/ws/crates/b" }
                    ]
                },
                {
                    "id": "registry+https://github.com/rust-lang/crates.io-index#serde_json@1.0.0",
                    "name": "serde_json",
                    "manifest_path": "/registry/serde_json/Cargo.toml",
                    "targets": [],
                    "dependencies": []
                }
            ]
        }"#;
        let packages = parse_metadata(json).unwrap();
        assert_eq!(
            packages,
            [package(
                "a",
                "/ws/crates/a",
                vec![crates_io("serde_json"), local("b", "/ws/crates/b")]
            )]
        );
    }

    #[test]
    fn malformed_metadata_is_an_error() {
        assert!(parse_metadata("{}").is_err());
        assert!(parse_metadata("not json").is_err());
    }

    #[test]
    fn the_workspace_dependency_graph_follows_the_crate_rules() {
        let root = workspace_root();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let output = Command::new(cargo)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .current_dir(&root)
            .output()
            .expect("cargo metadata runs");
        assert!(
            output.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let json = String::from_utf8(output.stdout).unwrap();
        let packages = parse_metadata(&json).unwrap();
        // Cargo's own workspace root, spelled as it spells the package paths: on Windows,
        // canonicalize would add a \\?\ prefix that no package path has.
        let metadata: Value = serde_json::from_str(&json).unwrap();
        let root = PathBuf::from(
            metadata["workspace_root"]
                .as_str()
                .expect("cargo metadata names the workspace root"),
        );
        let violations = dependency_violations(&packages, &root);
        assert!(violations.is_empty(), "crate rules broken: {violations:#?}");
    }

    // Test tiers

    fn test_fn(name: &str, ignore: Option<&str>) -> TestFn {
        TestFn {
            name: name.to_owned(),
            ignore: ignore.map(str::to_owned),
        }
    }

    #[test]
    fn files_directly_in_tests_are_test_targets() {
        assert!(is_test_target(Path::new(
            "crates/sigiledit/tests/e2e_open.rs"
        )));
        assert!(!is_test_target(Path::new(
            "crates/sigiledit/tests/common/mod.rs"
        )));
        assert!(!is_test_target(Path::new("crates/sigiledit/src/main.rs")));
        assert!(!is_test_target(Path::new(
            "crates/sigiledit/tests/fixture.dcm"
        )));
    }

    #[test]
    fn a_test_file_name_gives_its_tier() {
        assert_eq!(
            test_file_tier(Path::new("tests/integration_round_trip.rs")),
            Some(TestFileTier::Integration)
        );
        assert_eq!(
            test_file_tier(Path::new("tests/e2e_save.rs")),
            Some(TestFileTier::EndToEnd)
        );
        assert_eq!(test_file_tier(Path::new("tests/round_trip.rs")), None);
    }

    #[test]
    fn test_functions_are_found_with_their_ignore_reason() {
        let source = r#"
#[test]
fn plain() {}

#[test]
#[ignore = "e2e"]
fn full_workflow() {}

#[test]
#[ignore]
fn bare_ignore() {}

#[ignore = "e2e"]
#[test]
pub fn attributes_in_either_order() {}

#[test] #[ignore = "e2e"] fn one_line() {}

#[tokio::test]
async fn async_test() {}

fn helper() {}

#[test]
#[should_panic]
fn panics() {}
"#;
        assert_eq!(
            test_functions(source),
            [
                test_fn("plain", None),
                test_fn("full_workflow", Some("e2e")),
                test_fn("bare_ignore", Some("")),
                test_fn("attributes_in_either_order", Some("e2e")),
                test_fn("one_line", Some("e2e")),
                test_fn("async_test", None),
                test_fn("panics", None),
            ]
        );
    }

    #[test]
    fn an_ignore_without_a_test_does_not_carry_to_the_next_function() {
        let source = "#[ignore = \"e2e\"]\nfn helper() {}\n#[test]\nfn later() {}\n";
        assert_eq!(test_functions(source), [test_fn("later", None)]);
    }

    #[test]
    fn commented_out_tests_are_not_tests() {
        assert!(test_functions("// #[test]\n// fn old() {}\n").is_empty());
    }

    #[test]
    fn a_sound_e2e_file_has_no_violations() {
        let source = "#[test]\nfn smoke_open_edit_save() {}\n\
                      #[test]\n#[ignore = \"e2e\"]\nfn full_de_identify() {}\n";
        assert!(test_tier_violations("e2e_x.rs", true, source).is_empty());
    }

    #[test]
    fn an_e2e_test_that_is_not_ignored_is_a_violation() {
        let violations =
            test_tier_violations("e2e_x.rs", true, "#[test]\nfn full_de_identify() {}\n");
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("full_de_identify needs #[ignore = \"e2e\"]"));
    }

    #[test]
    fn an_e2e_test_ignored_for_another_reason_is_a_violation() {
        let source = "#[test]\n#[ignore = \"slow\"]\nfn full_de_identify() {}\n";
        assert_eq!(test_tier_violations("e2e_x.rs", true, source).len(), 1);
    }

    #[test]
    fn an_ignored_smoke_test_is_a_violation() {
        let source = "#[test]\n#[ignore = \"e2e\"]\nfn smoke_open() {}\n";
        let violations = test_tier_violations("e2e_x.rs", true, source);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("the smoke test smoke_open is ignored"));
    }

    #[test]
    fn a_smoke_test_outside_an_e2e_file_is_a_violation() {
        let violations =
            test_tier_violations("integration_x.rs", false, "#[test]\nfn smoke_open() {}\n");
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("not in an end-to-end test file"));
    }

    #[test]
    fn an_e2e_tagged_test_outside_an_e2e_file_is_a_violation() {
        let source = "#[test]\n#[ignore = \"e2e\"]\nfn full_workflow() {}\n";
        assert_eq!(test_tier_violations("src/lib.rs", false, source).len(), 1);
    }

    #[test]
    fn unit_and_integration_tests_have_no_violations() {
        let source = "#[test]\nfn parses() {}\n#[test]\n#[ignore]\nfn needs_fixture() {}\n";
        assert!(test_tier_violations("src/lib.rs", false, source).is_empty());
    }

    #[test]
    fn a_test_file_without_a_tier_is_a_violation() {
        let root = std::env::temp_dir().join(format!("repo-rules-tiers-{}", std::process::id()));
        let tests = root.join("crates/a/tests");
        fs::create_dir_all(tests.join("common")).unwrap();
        fs::write(root.join("crates/a/Cargo.toml"), "").unwrap();
        fs::write(tests.join("round_trip.rs"), "#[test]\nfn works() {}\n").unwrap();
        fs::write(
            tests.join("integration_save.rs"),
            "#[test]\nfn works() {}\n",
        )
        .unwrap();
        fs::write(tests.join("common/mod.rs"), "pub fn helper() {}\n").unwrap();
        let violations = workspace_test_tier_violations(&root);
        fs::remove_dir_all(&root).unwrap();
        let violations = violations.unwrap();
        assert_eq!(violations.len(), 1, "{violations:#?}");
        assert!(violations[0].contains("round_trip.rs"));
    }

    #[test]
    fn a_folder_in_tests_gives_its_tier_by_name() {
        assert_eq!(tier_folder("integration"), Some(TestFileTier::Integration));
        assert_eq!(tier_folder("e2e"), Some(TestFileTier::EndToEnd));
        assert_eq!(tier_folder("common"), None);
        assert_eq!(tier_folder("e2e_save"), None);
    }

    #[test]
    fn a_main_declares_a_module_with_or_without_a_visibility() {
        let main = "//! Tests.\n\nmod save;\npub mod open;\npub(crate) mod common;\n// mod old;\n";
        assert!(declares_module(main, "save"));
        assert!(declares_module(main, "open"));
        assert!(declares_module(main, "common"));
        assert!(!declares_module(main, "old"));
        assert!(!declares_module(main, "sav"));
        assert!(!declares_module(main, "saves"));
    }

    #[test]
    fn the_modules_of_a_tier_binary_follow_its_tier_and_are_declared() {
        let root = std::env::temp_dir().join(format!("repo-rules-binaries-{}", std::process::id()));
        let tests = root.join("crates/a/tests");
        fs::create_dir_all(tests.join("e2e")).unwrap();
        fs::create_dir_all(tests.join("integration/common")).unwrap();
        fs::write(root.join("crates/a/Cargo.toml"), "").unwrap();
        fs::write(tests.join("e2e/main.rs"), "mod save;\nmod open;\n").unwrap();
        fs::write(
            tests.join("e2e/save.rs"),
            "#[test]\nfn smoke_save() {}\n#[test]\n#[ignore = \"e2e\"]\nfn full_save() {}\n",
        )
        .unwrap();
        // An end-to-end test that is neither a smoke test nor ignored.
        fs::write(tests.join("e2e/open.rs"), "#[test]\nfn full_open() {}\n").unwrap();
        // A module main.rs leaves out: it would never build or run.
        fs::write(tests.join("e2e/forgotten.rs"), "#[test]\nfn smoke_x() {}\n").unwrap();
        fs::write(
            tests.join("integration/main.rs"),
            "mod common;\nmod edits;\n",
        )
        .unwrap();
        fs::write(
            tests.join("integration/common/mod.rs"),
            "pub fn helper() {}\n",
        )
        .unwrap();
        // A smoke test outside the end-to-end tier.
        fs::write(
            tests.join("integration/edits.rs"),
            "#[test]\nfn smoke_edit() {}\n",
        )
        .unwrap();
        let violations = workspace_test_tier_violations(&root);
        fs::remove_dir_all(&root).unwrap();
        let mut violations = violations.unwrap();
        violations.sort();
        assert_eq!(violations.len(), 3, "{violations:#?}");
        assert!(violations[0].contains("forgotten.rs"));
        assert!(violations[0].contains("does not declare `mod forgotten;`"));
        assert!(violations[1].contains("full_open needs #[ignore = \"e2e\"]"));
        assert!(violations[2].contains("smoke_edit is named as a smoke test"));
    }

    #[test]
    fn every_test_in_the_repo_is_in_one_tier() {
        // Only the shipped crates: this tool's own tests quote the patterns.
        let violations = workspace_test_tier_violations(&workspace_root().join("crates")).unwrap();
        assert!(violations.is_empty(), "test tiers broken: {violations:#?}");
    }

    // Pipeline YAML

    /// Why `contents` is not valid YAML, if it is not.
    fn yaml_error(contents: &str) -> Option<String> {
        yaml_rust2::YamlLoader::load_from_str(contents)
            .err()
            .map(|error| error.to_string())
    }

    /// The pipeline's files: `azure-pipelines.yml` and every YAML file
    /// under `ci/`.
    fn pipeline_files(root: &Path) -> Vec<PathBuf> {
        fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, files);
                } else if path
                    .extension()
                    .is_some_and(|extension| extension == "yml" || extension == "yaml")
                {
                    files.push(path);
                }
            }
        }
        let mut files = vec![root.join("azure-pipelines.yml")];
        walk(&root.join("ci"), &mut files);
        files.sort();
        files
    }

    // PR 411's review: a script whose plain value ends in `::` (a Rust test
    // filter) is read as a mapping, and the whole pipeline fails to load.
    #[test]
    fn a_plain_value_ending_in_a_colon_is_not_valid_yaml() {
        let step = |script: &str| {
            format!(
                "steps:
  - bash: {script}
"
            )
        };
        assert!(yaml_error(&step("cargo test -- pilot_gate::")).is_some());
        assert_eq!(yaml_error(&step("'cargo test -- pilot_gate::'")), None);
        assert_eq!(yaml_error(&step("cargo test -- pilot_gate")), None);
    }

    #[test]
    fn every_pipeline_file_is_valid_yaml() {
        let files = pipeline_files(&workspace_root());
        assert!(files.len() > 1, "the pipeline's files are found: {files:?}");
        let broken: Vec<String> = files
            .iter()
            .filter_map(|path| {
                let contents = fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                yaml_error(&contents).map(|error| format!("{}: {error}", path.display()))
            })
            .collect();
        assert!(
            broken.is_empty(),
            "pipeline files that are not YAML: {broken:#?}"
        );
    }
}
