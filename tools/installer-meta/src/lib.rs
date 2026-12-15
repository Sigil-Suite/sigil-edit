// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Windows installer's identity and name, in one place.
//!
//! The release pipeline asks the `installer-meta` binary for the values and
//! passes them to Inno Setup (`ci/windows/sigiledit.iss`) as `/D`
//! definitions, so the pipeline never parses TOML and the script hard-codes
//! nothing. The version is the workspace's, from the root `Cargo.toml`.

use std::fmt;

/// The publisher, in the installer and in Apps and features.
pub const PUBLISHER: &str = "Sigil Suite";

/// The product name, in the installer, the Start menu and Apps and features.
pub const PRODUCT_NAME: &str = "Sigil Edit";

/// The installer's app id, which identifies the installation for upgrades
/// and the uninstaller.
pub const APP_ID: &str = "com.sigil-suite.sigiledit";

/// The app's executable, which the installer installs.
pub const EXE_NAME: &str = "sigiledit.exe";

/// The version of the older installer that the pipeline's install check
/// builds from the same script and installs first, to check that the real
/// installer upgrades it in place. Lower than any version the workspace
/// will have.
pub const UPGRADE_TEST_VERSION: &str = "0.0.1";

/// Why the version could not be found or used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The `Cargo.toml` has no `version` in `[workspace.package]`.
    NoVersion,
    /// The version is empty or holds a character a file name cannot.
    BadVersion(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoVersion => write!(f, "Cargo.toml has no version in [workspace.package]"),
            Error::BadVersion(v) => write!(f, "{v:?} is not a usable version"),
        }
    }
}

impl std::error::Error for Error {}

/// The `version` in the `[workspace.package]` table of a workspace's
/// `Cargo.toml`.
///
/// A plain line scan, enough for the root `Cargo.toml`, which this
/// repository writes: a `version = "…"` line in that table, with no
/// inline table or multi-line string.
pub fn workspace_version(cargo_toml: &str) -> Result<String, Error> {
    let mut in_table = false;
    for line in cargo_toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_table = line == "[workspace.package]";
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "version" {
            continue;
        }
        let value = value.trim();
        let version = value
            .strip_prefix('"')
            .and_then(|rest| rest.split_once('"'))
            .map(|(version, _)| version)
            .ok_or_else(|| Error::BadVersion(value.to_string()))?;
        return check_version(version);
    }
    Err(Error::NoVersion)
}

/// `version`, if it is not empty and holds only the characters of a semver
/// version: ASCII letters and digits, `.`, `-` and `+`.
fn check_version(version: &str) -> Result<String, Error> {
    let usable = !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    if usable {
        Ok(version.to_string())
    } else {
        Err(Error::BadVersion(version.to_string()))
    }
}

/// Whether version `a` is lower than version `b`, comparing their
/// dot-separated numeric parts in order (`0.0.1` < `0.1.0` < `0.1.1` <
/// `0.10.0`), with a missing part as 0. `None` if a part is not a number,
/// as in a pre-release or build suffix, which this does not order.
pub fn is_lower(a: &str, b: &str) -> Option<bool> {
    let parts =
        |v: &str| -> Option<Vec<u64>> { v.split('.').map(|part| part.parse().ok()).collect() };
    let (mut a, mut b) = (parts(a)?, parts(b)?);
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    Some(a < b)
}

/// The installer's file name without `.exe`:
/// `SigilEdit-<version>-x64-setup`.
pub fn installer_base_name(version: &str) -> Result<String, Error> {
    Ok(format!("SigilEdit-{}-x64-setup", check_version(version)?))
}

/// The installer's file name: `SigilEdit-<version>-x64-setup.exe`.
pub fn installer_file_name(version: &str) -> Result<String, Error> {
    Ok(format!("{}.exe", installer_base_name(version)?))
}

/// The `/D` definitions that `ci/windows/sigiledit.iss` expects, as names
/// and values.
pub fn iss_defines(version: &str) -> Result<Vec<(&'static str, String)>, Error> {
    Ok(vec![
        ("Version", check_version(version)?),
        ("AppId", APP_ID.to_string()),
        ("AppName", PRODUCT_NAME.to_string()),
        ("Publisher", PUBLISHER.to_string()),
        ("ExeName", EXE_NAME.to_string()),
        ("OutputBaseFilename", installer_base_name(version)?),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKSPACE: &str = "[workspace]\nmembers = [\"a\"]\n\n\
        [workspace.package]\nversion = \"1.2.3\"\nedition = \"2024\"\n";

    #[test]
    fn reads_the_workspace_package_version() {
        assert_eq!(workspace_version(WORKSPACE), Ok("1.2.3".to_string()));
    }

    /// A file of the repository, from its path below the workspace root.
    fn repo_file(parts: &[&str]) -> String {
        let mut path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        for part in parts {
            path.push(part);
        }
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn reads_this_workspace_version() {
        let root = repo_file(&["Cargo.toml"]);
        assert_eq!(
            workspace_version(&root),
            Ok(env!("CARGO_PKG_VERSION").to_string())
        );
    }

    #[test]
    fn ignores_versions_in_other_tables() {
        let toml = "[package]\nversion = \"9.9.9\"\n\n\
            [workspace.package]\nedition = \"2024\"\nversion = \"0.4.0\"  # the app\n\n\
            [dependencies]\nversion = \"8\"\n";
        assert_eq!(workspace_version(toml), Ok("0.4.0".to_string()));
    }

    #[test]
    fn a_missing_version_is_rejected() {
        assert_eq!(workspace_version(""), Err(Error::NoVersion));
        assert_eq!(
            workspace_version("[package]\nversion = \"1.0.0\"\n"),
            Err(Error::NoVersion)
        );
        assert_eq!(
            workspace_version("[workspace.package]\nedition = \"2024\"\n"),
            Err(Error::NoVersion)
        );
    }

    #[test]
    fn an_empty_or_unquoted_version_is_rejected() {
        assert_eq!(
            workspace_version("[workspace.package]\nversion = \"\"\n"),
            Err(Error::BadVersion(String::new()))
        );
        assert!(workspace_version("[workspace.package]\nversion = 1\n").is_err());
    }

    #[test]
    fn names_the_installer_after_the_version() {
        assert_eq!(
            installer_file_name("0.1.0"),
            Ok("SigilEdit-0.1.0-x64-setup.exe".to_string())
        );
        assert_eq!(
            installer_base_name("2.0.0-beta.1"),
            Ok("SigilEdit-2.0.0-beta.1-x64-setup".to_string())
        );
    }

    #[test]
    fn a_version_that_cannot_be_a_file_name_is_rejected() {
        for bad in ["", " ", "1.0 0", "1.0\"", "1:0", "1*0"] {
            assert_eq!(
                installer_file_name(bad),
                Err(Error::BadVersion(bad.to_string())),
                "{bad:?}"
            );
        }
    }

    // This crate takes the workspace's version (`version.workspace = true`),
    // so Cargo's own reading of it is what `workspace_version` must find,
    // whatever the version is.
    #[test]
    fn reads_this_workspace_s_version_as_cargo_does() {
        let root = repo_file(&["Cargo.toml"]);
        assert_eq!(
            workspace_version(&root),
            Ok(env!("CARGO_PKG_VERSION").to_string())
        );
    }

    #[test]
    fn orders_versions_by_their_numeric_parts() {
        assert_eq!(is_lower("0.0.1", "0.1.0"), Some(true));
        assert_eq!(is_lower("0.1.0", "0.1.1"), Some(true));
        assert_eq!(is_lower("0.9.0", "0.10.0"), Some(true));
        assert_eq!(is_lower("0.1", "0.1.1"), Some(true));
        assert_eq!(is_lower("0.1.1", "0.1.1"), Some(false));
        assert_eq!(is_lower("0.1.0", "0.1"), Some(false));
        assert_eq!(is_lower("1.0.0", "0.9.9"), Some(false));
    }

    #[test]
    fn does_not_order_a_version_with_a_suffix() {
        assert_eq!(is_lower("1.0.0-beta.1", "1.0.0"), None);
        assert_eq!(is_lower("1.0.0", "1.0.0+build"), None);
        assert_eq!(is_lower("", "1.0.0"), None);
    }

    #[test]
    fn the_upgrade_test_version_is_lower_than_the_workspace_version() {
        let version = workspace_version(&repo_file(&["Cargo.toml"])).unwrap();
        assert_eq!(check_version(UPGRADE_TEST_VERSION), Ok("0.0.1".to_string()));
        assert_eq!(is_lower(UPGRADE_TEST_VERSION, &version), Some(true));
        assert_eq!(
            installer_base_name(UPGRADE_TEST_VERSION),
            Ok("SigilEdit-0.0.1-x64-setup".to_string())
        );
    }

    #[test]
    fn the_pipeline_builds_the_older_installer_at_the_upgrade_test_version() {
        let template = repo_file(&["ci", "templates", "windows-installer.yml"]);
        let version = format!("-Version {UPGRADE_TEST_VERSION}");
        assert!(template.lines().any(|line| line.trim() == version));
        assert!(template.contains("-Check Upgrade"));
        assert!(template.contains("-Check AllUsers"));
    }

    #[test]
    fn the_identity_is_sigil_suite() {
        assert_eq!(PUBLISHER, "Sigil Suite");
        assert_eq!(PRODUCT_NAME, "Sigil Edit");
        assert_eq!(APP_ID, "com.sigil-suite.sigiledit");
    }

    #[test]
    fn defines_every_value_the_script_uses() {
        let defines = iss_defines("0.1.0").unwrap();
        let get = |name| {
            defines
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
                .unwrap_or_else(|| panic!("{name}"))
        };
        assert_eq!(get("Version"), "0.1.0");
        assert_eq!(get("AppId"), APP_ID);
        assert_eq!(get("AppName"), PRODUCT_NAME);
        assert_eq!(get("Publisher"), PUBLISHER);
        assert_eq!(get("ExeName"), EXE_NAME);
        assert_eq!(get("OutputBaseFilename"), "SigilEdit-0.1.0-x64-setup");
    }

    #[test]
    fn the_script_uses_every_definition() {
        let script = repo_file(&["ci", "windows", "sigiledit.iss"]);
        for (name, _) in iss_defines("0.1.0").unwrap() {
            assert!(script.contains(&format!("{{#{name}}}")), "{name}");
        }
    }

    /// The `[Setup]` directives of the script, one `Name=Value` each, with
    /// comments left out.
    fn setup_directives() -> Vec<String> {
        let script = repo_file(&["ci", "windows", "sigiledit.iss"]);
        script
            .lines()
            .map(str::trim)
            .skip_while(|line| *line != "[Setup]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .filter(|line| !line.is_empty() && !line.starts_with(';'))
            .map(str::to_string)
            .collect()
    }

    // SE-82: per user by default, with a choice of all users at the start
    // and on the command line, and an upgrade keeps the earlier choice.
    #[test]
    fn the_script_offers_both_install_modes() {
        let directives = setup_directives();
        for expected in [
            "AppId={#AppId}",
            "PrivilegesRequired=lowest",
            "PrivilegesRequiredOverridesAllowed=commandline dialog",
            "DefaultDirName={autopf}\\{#AppName}",
            "UsePreviousPrivileges=yes",
            "UsePreviousAppDir=yes",
            "CloseApplications=yes",
        ] {
            assert!(
                directives.iter().any(|d| d == expected),
                "{expected} in {directives:?}"
            );
        }
        assert!(
            !directives
                .iter()
                .any(|d| d.starts_with("PrivilegesRequired=") && d != "PrivilegesRequired=lowest"),
            "{directives:?}"
        );
    }

    #[test]
    fn the_shortcut_follows_the_install_mode() {
        let script = repo_file(&["ci", "windows", "sigiledit.iss"]);
        assert!(script.contains("Name: \"{autoprograms}\\{#AppName}\""));
    }

    // Bug 1055: the agent bridge is installed beside the app, which it
    // starts headless from its own folder, in both install modes.
    #[test]
    fn the_script_installs_the_bridge_beside_the_app() {
        let script = repo_file(&["ci", "windows", "sigiledit.iss"]);
        assert!(script.contains("#ifndef BridgeFile"));
        let files: Vec<&str> = script
            .lines()
            .map(str::trim)
            .skip_while(|line| *line != "[Files]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .collect();
        assert!(
            files.contains(
                &"Source: \"{#BridgeFile}\"; DestDir: \"{app}\"; DestName: \"sigiledit-mcp.exe\"; Flags: ignoreversion"
            ),
            "{files:?}"
        );
        assert!(
            files
                .iter()
                .any(|line| line.starts_with("Source: \"{#ExeFile}\"; DestDir: \"{app}\";"))
        );
    }
}
