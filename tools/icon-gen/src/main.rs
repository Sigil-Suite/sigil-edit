// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `icon-gen <svg> <out-dir>`: writes SigilEdit's icon files, generated from
//! `<svg>`, into `<out-dir>`. `icon-gen web <svg> <out-dir>` writes the web
//! build's favicon, web app icons and manifest instead.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: icon-gen [web] <svg> <out-dir>";

/// Which icons to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Set {
    /// The app's: the `.ico`, the PNG and the `.icns`.
    App,
    /// The web build's.
    Web,
}

/// Which icons, the SVG and the output folder, from the command-line
/// arguments after the program name.
fn parse_args(args: &[String]) -> Result<(Set, PathBuf, PathBuf), String> {
    match args {
        [web, svg, dir] if web == "web" => Ok((Set::Web, PathBuf::from(svg), PathBuf::from(dir))),
        // `web` and one more is the web set missing its folder.
        [svg, dir] if svg != "web" => Ok((Set::App, PathBuf::from(svg), PathBuf::from(dir))),
        _ => Err(format!(
            "expected 2 arguments, or web and 2, got {}",
            args.len()
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (set, svg, dir) = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let generated = match set {
        Set::App => icon_gen::generate(&svg, &dir),
        Set::Web => icon_gen::generate_web(&svg, &dir),
    };
    match generated {
        Ok(written) => {
            for path in written {
                println!("{}", path.display());
            }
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
    fn takes_the_svg_then_the_folder() {
        assert_eq!(
            parse_args(&args(&["icon.svg", "out"])),
            Ok((Set::App, PathBuf::from("icon.svg"), PathBuf::from("out")))
        );
    }

    #[test]
    fn web_writes_the_web_icons() {
        assert_eq!(
            parse_args(&args(&["web", "icon.svg", "out"])),
            Ok((Set::Web, PathBuf::from("icon.svg"), PathBuf::from("out")))
        );
    }

    #[test]
    fn needs_exactly_two_arguments_or_web_and_two() {
        assert!(parse_args(&args(&[])).is_err());
        assert!(parse_args(&args(&["icon.svg"])).is_err());
        assert!(parse_args(&args(&["icon.svg", "out", "more"])).is_err());
        assert!(parse_args(&args(&["web", "icon.svg"])).is_err());
        assert!(parse_args(&args(&["web", "icon.svg", "out", "more"])).is_err());
    }
}
