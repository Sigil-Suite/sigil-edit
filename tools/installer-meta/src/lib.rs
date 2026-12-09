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
}
