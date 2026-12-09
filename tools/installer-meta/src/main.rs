// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `installer-meta <Cargo.toml> [<version>]`: prints the Inno Setup
//! definitions for the Windows installer, one `Name=Value` line each, with
//! the version read from the workspace's `<Cargo.toml>`, or `<version>` in
//! its place. The pipeline's install check gives a lower version, to build
//! an older installer to upgrade from.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: installer-meta <Cargo.toml> [<version>]";

/// The `Cargo.toml`, and the version that overrides its own if one is
/// given, from the command-line arguments after the program name.
fn parse_args(args: &[String]) -> Result<(PathBuf, Option<String>), String> {
    match args {
        [path] => Ok((PathBuf::from(path), None)),
        [path, version] => Ok((PathBuf::from(path), Some(version.clone()))),
        _ => Err(format!("expected 1 or 2 arguments, got {}", args.len())),
    }
}

/// The definitions as `Name=Value` lines.
fn lines(defines: &[(&str, String)]) -> String {
    defines
        .iter()
        .map(|(name, value)| format!("{name}={value}\n"))
        .collect()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, version) = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let toml = match std::fs::read_to_string(&path) {
        Ok(toml) => toml,
        Err(e) => {
            eprintln!("could not read {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let version = match version {
        Some(version) => Ok(version),
        None => installer_meta::workspace_version(&toml),
    };
    match version.and_then(|v| installer_meta::iss_defines(&v)) {
        Ok(defines) => {
            print!("{}", lines(&defines));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_one_path() {
        assert_eq!(
            parse_args(&["Cargo.toml".to_string()]),
            Ok((PathBuf::from("Cargo.toml"), None))
        );
        assert!(parse_args(&[]).is_err());
    }

    #[test]
    fn takes_a_version_after_the_path() {
        assert_eq!(
            parse_args(&["Cargo.toml".to_string(), "0.0.1".to_string()]),
            Ok((PathBuf::from("Cargo.toml"), Some("0.0.1".to_string())))
        );
        let three = ["a", "b", "c"].map(str::to_string);
        assert!(parse_args(&three).is_err());
    }

    #[test]
    fn prints_one_line_per_definition() {
        let defines = [
            ("Version", "0.1.0".to_string()),
            ("AppName", "Sigil Edit".to_string()),
        ];
        assert_eq!(lines(&defines), "Version=0.1.0\nAppName=Sigil Edit\n");
    }
}
