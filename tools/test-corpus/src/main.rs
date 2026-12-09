// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `test-corpus <out-dir> [--seed N]`: writes the synthetic test corpus and
//! its `manifest.json` under `<out-dir>`, such as `target/corpus`.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: test-corpus <out-dir> [--seed N]";

/// The output folder and seed from the command-line arguments after the
/// program name.
fn parse_args(args: &[String]) -> Result<(PathBuf, u64), String> {
    let mut dir = None;
    let mut seed = test_corpus::DEFAULT_SEED;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--seed" {
            let value = args.next().ok_or("--seed needs a number")?;
            seed = value
                .parse()
                .map_err(|_| format!("--seed {value} is not a number"))?;
        } else if dir.is_none() && !arg.starts_with('-') {
            dir = Some(PathBuf::from(arg));
        } else {
            return Err(format!("unexpected argument {arg}"));
        }
    }
    Ok((dir.ok_or("no output folder given")?, seed))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, seed) = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let corpus = test_corpus::generate(seed);
    match corpus.write_to(&dir) {
        Ok(()) => {
            println!(
                "wrote {} files and manifest.json to {} (seed {seed})",
                corpus.files.len(),
                dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("could not write the corpus to {}: {e}", dir.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_folder_is_required_and_the_seed_is_optional() {
        assert_eq!(
            parse_args(&args(&["out"])),
            Ok((PathBuf::from("out"), test_corpus::DEFAULT_SEED))
        );
        assert_eq!(
            parse_args(&args(&["out", "--seed", "7"])),
            Ok((PathBuf::from("out"), 7))
        );
        assert_eq!(
            parse_args(&args(&["--seed", "7", "out"])),
            Ok((PathBuf::from("out"), 7))
        );
        assert!(parse_args(&args(&[])).is_err());
        assert!(parse_args(&args(&["out", "--seed"])).is_err());
        assert!(parse_args(&args(&["out", "--seed", "x"])).is_err());
        assert!(parse_args(&args(&["out", "other"])).is_err());
    }
}
