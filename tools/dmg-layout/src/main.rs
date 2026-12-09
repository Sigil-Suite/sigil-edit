// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The disk image's window layout, for the release pipeline:
//!
//! - `dmg-layout stage <svg> <font> <staging-dir>` renders the background
//!   from `<svg>`, its words set in `<font>`, and writes it at 1× and 2×
//!   into `<staging-dir>/.background`, with the window's `.DS_Store` beside
//!   it. Prints each file's path.
//! - `dmg-layout inspect <.DS_Store>` prints the view a `.DS_Store` gives:
//!   the window's bounds, its bars, the icon size and arrangement, the
//!   background picture and each icon's position, one per line.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: dmg-layout stage <svg> <font> <staging-dir>\n       \
                     dmg-layout inspect <.DS_Store>";

/// What to do, from the command-line arguments after the program name.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Stage {
        svg: PathBuf,
        font: PathBuf,
        dir: PathBuf,
    },
    Inspect {
        ds_store: PathBuf,
    },
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    match args {
        [command, svg, font, dir] if command == "stage" => Ok(Command::Stage {
            svg: PathBuf::from(svg),
            font: PathBuf::from(font),
            dir: PathBuf::from(dir),
        }),
        [command, ds_store] if command == "inspect" => Ok(Command::Inspect {
            ds_store: PathBuf::from(ds_store),
        }),
        _ => Err(format!("unexpected arguments: {args:?}")),
    }
}

fn run(command: Command) -> Result<String, dmg_layout::Error> {
    match command {
        Command::Stage { svg, font, dir } => {
            let written = dmg_layout::stage(&svg, &font, &dir)?;
            Ok(written
                .iter()
                .map(|path| format!("{}\n", path.display()))
                .collect())
        }
        Command::Inspect { ds_store } => {
            let bytes =
                std::fs::read(&ds_store).map_err(|e| dmg_layout::Error::Read(ds_store, e))?;
            Ok(dmg_layout::inspect(&bytes)?.to_string())
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse_args(&args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match run(command) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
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
    fn stage_takes_the_svg_the_font_and_the_folder() {
        assert_eq!(
            parse_args(&args(&["stage", "bg.svg", "font.ttf", "out"])),
            Ok(Command::Stage {
                svg: PathBuf::from("bg.svg"),
                font: PathBuf::from("font.ttf"),
                dir: PathBuf::from("out"),
            })
        );
    }

    #[test]
    fn inspect_takes_the_ds_store() {
        assert_eq!(
            parse_args(&args(&["inspect", ".DS_Store"])),
            Ok(Command::Inspect {
                ds_store: PathBuf::from(".DS_Store")
            })
        );
    }

    #[test]
    fn other_arguments_are_rejected() {
        assert!(parse_args(&args(&[])).is_err());
        assert!(parse_args(&args(&["stage", "bg.svg", "font.ttf"])).is_err());
        assert!(parse_args(&args(&["stage", "bg.svg", "font.ttf", "out", "more"])).is_err());
        assert!(parse_args(&args(&["inspect"])).is_err());
        assert!(parse_args(&args(&["inspect", "a", "b"])).is_err());
        assert!(parse_args(&args(&["bg.svg", "font.ttf", "out"])).is_err());
    }

    #[test]
    fn inspect_of_a_missing_file_is_a_read_error() {
        let missing = std::env::temp_dir().join("sigiledit-dmg-layout-missing-.DS_Store");
        let error = run(Command::Inspect {
            ds_store: missing.clone(),
        })
        .unwrap_err();
        assert!(matches!(&error, dmg_layout::Error::Read(path, _) if path == &missing));
    }
}
