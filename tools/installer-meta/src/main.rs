// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `installer-meta <Cargo.toml>`: prints the Inno Setup definitions for the
//! Windows installer, one `Name=Value` line each, with the version read from
//! the workspace's `<Cargo.toml>`.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: installer-meta <Cargo.toml>";

/// The `Cargo.toml` from the command-line arguments after the program name.
fn parse_args(args: &[String]) -> Result<PathBuf, String> {
    match args {
        [path] => Ok(PathBuf::from(path)),
        _ => Err(format!("expected 1 argument, got {}", args.len())),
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
    let path = match parse_args(&args) {
        Ok(path) => path,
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
    match installer_meta::workspace_version(&toml).and_then(|v| installer_meta::iss_defines(&v)) {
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
            Ok(PathBuf::from("Cargo.toml"))
        );
        assert!(parse_args(&[]).is_err());
        assert!(parse_args(&["a".to_string(), "b".to_string()]).is_err());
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
