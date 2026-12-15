// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The macOS bundle for the release pipeline, with the version read from the
//! workspace's `<Cargo.toml>`:
//!
//! - `macos-bundle bundle <Cargo.toml> <out-dir> <binary> <bridge> <icns> <ifu.html>`
//!   assembles `Sigil Edit.app` in `<out-dir>`, the agent bridge beside the
//!   binary and the Instructions for Use in its Resources, and prints its
//!   path;
//! - `macos-bundle dmg-name <Cargo.toml>` prints the `.dmg`'s file name.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: macos-bundle bundle <Cargo.toml> <out-dir> <binary> <bridge> <icns> <ifu.html>\n       \
                     macos-bundle dmg-name <Cargo.toml>";

/// What to do, from the command-line arguments after the program name.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Bundle {
        cargo_toml: PathBuf,
        out_dir: PathBuf,
        binary: PathBuf,
        bridge: PathBuf,
        icns: PathBuf,
        ifu: PathBuf,
    },
    DmgName {
        cargo_toml: PathBuf,
    },
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    match args {
        [command, cargo_toml, out_dir, binary, bridge, icns, ifu] if command == "bundle" => {
            Ok(Command::Bundle {
                cargo_toml: PathBuf::from(cargo_toml),
                out_dir: PathBuf::from(out_dir),
                binary: PathBuf::from(binary),
                bridge: PathBuf::from(bridge),
                icns: PathBuf::from(icns),
                ifu: PathBuf::from(ifu),
            })
        }
        [command, cargo_toml] if command == "dmg-name" => Ok(Command::DmgName {
            cargo_toml: PathBuf::from(cargo_toml),
        }),
        _ => Err(format!("unexpected arguments: {args:?}")),
    }
}

/// The workspace version from the `Cargo.toml` at `path`.
fn version(path: &Path) -> Result<String, String> {
    let toml = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    installer_meta::workspace_version(&toml).map_err(|e| format!("{}: {e}", path.display()))
}

fn run(command: Command) -> Result<String, String> {
    match command {
        Command::Bundle {
            cargo_toml,
            out_dir,
            binary,
            bridge,
            icns,
            ifu,
        } => {
            let version = version(&cargo_toml)?;
            let app = macos_bundle::assemble(&out_dir, &binary, &bridge, &icns, &ifu, &version)
                .map_err(|e| e.to_string())?;
            Ok(app.display().to_string())
        }
        Command::DmgName { cargo_toml } => {
            macos_bundle::dmg_file_name(&version(&cargo_toml)?).map_err(|e| e.to_string())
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
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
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
    fn bundle_takes_the_manifest_folder_binary_bridge_icon_and_ifu() {
        assert_eq!(
            parse_args(&args(&[
                "bundle",
                "Cargo.toml",
                "out",
                "bin",
                "bin-mcp",
                "icon.icns",
                "ifu.html"
            ])),
            Ok(Command::Bundle {
                cargo_toml: PathBuf::from("Cargo.toml"),
                out_dir: PathBuf::from("out"),
                binary: PathBuf::from("bin"),
                bridge: PathBuf::from("bin-mcp"),
                icns: PathBuf::from("icon.icns"),
                ifu: PathBuf::from("ifu.html"),
            })
        );
        // The IFU is required.
        assert!(
            parse_args(&args(&[
                "bundle",
                "Cargo.toml",
                "out",
                "bin",
                "bin-mcp",
                "icon.icns"
            ]))
            .is_err()
        );
        // So is the bridge (bug 1055): the arguments of the bundle before it.
        assert!(
            parse_args(&args(&[
                "bundle",
                "Cargo.toml",
                "out",
                "bin",
                "icon.icns",
                "ifu.html"
            ]))
            .is_err()
        );
    }

    #[test]
    fn dmg_name_takes_the_manifest() {
        assert_eq!(
            parse_args(&args(&["dmg-name", "Cargo.toml"])),
            Ok(Command::DmgName {
                cargo_toml: PathBuf::from("Cargo.toml")
            })
        );
    }

    #[test]
    fn other_arguments_are_rejected() {
        assert!(parse_args(&args(&[])).is_err());
        assert!(parse_args(&args(&["bundle", "Cargo.toml"])).is_err());
        assert!(parse_args(&args(&["dmg-name"])).is_err());
        assert!(parse_args(&args(&["sign", "Cargo.toml"])).is_err());
    }

    #[test]
    fn names_this_workspace_dmg() {
        let cargo_toml = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("Cargo.toml");
        assert_eq!(
            run(Command::DmgName { cargo_toml }),
            Ok(format!(
                "SigilEdit-{}-macos-universal.dmg",
                env!("CARGO_PKG_VERSION")
            ))
        );
    }
}
