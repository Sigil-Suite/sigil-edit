// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `gate-report <folder>`: reads the pilot gate's measurements in
//! `<folder>`, one `<id>.json` each, and writes the report beside them,
//! `pilot-gate.md` and `pilot-gate.json`, and prints the Markdown. It exits
//! 0 when the report is written, whatever the measurements say: a failed
//! measurement has already failed its test, and so the run.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: gate-report <folder>";

/// The folder, from the command-line arguments after the program name.
fn parse_args(args: &[String]) -> Result<PathBuf, String> {
    match args {
        [folder] if !folder.is_empty() => Ok(PathBuf::from(folder)),
        _ => Err(format!("expected 1 argument, got {}", args.len())),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = match parse_args(&args) {
        Ok(folder) => folder,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match gate_report::write_report(&folder) {
        Ok(md) => {
            print!("{md}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("gate-report: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_folder_is_the_one_argument() {
        assert_eq!(
            parse_args(&["out".to_owned()]).unwrap(),
            PathBuf::from("out")
        );
        assert!(parse_args(&[]).is_err());
        assert!(parse_args(&[String::new()]).is_err());
        assert!(parse_args(&["a".to_owned(), "b".to_owned()]).is_err());
    }
}
