// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `ifu`: builds and checks SigilEdit's Instructions for Use from
//! `docs/ifu`. Run from anywhere in the repository with `cargo run -p ifu --`:
//!
//! ```text
//! ifu update               write the parts generated from the code
//! ifu check                fail if the IFU has drifted from the code
//! ifu build --out <dir>    write <dir>/SigilEdit-IFU-<version>.html and,
//!                          in <dir>/typst, the Typst input for the PDF
//! ifu html <file>          write only the HTML, to <file>
//! ```
//!
//! The build and its date come from `SIGILEDIT_BUILD` and
//! `SIGILEDIT_BUILD_DATE`, else from git.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ifu::generate::{Facts, workspace_version};
use ifu::{DOCS_DIR, Docs, Stamp};

/// The repository's root: where this tool's crate sits, two folders up.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root")
        .to_path_buf()
}

/// The facts of the checkout at `root`.
fn facts(root: &Path) -> Result<Facts, String> {
    let path = root.join("Cargo.toml");
    let toml = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let version = workspace_version(&toml)
        .ok_or_else(|| format!("{} has no [workspace.package] version", path.display()))?;
    Ok(Facts::of_this_build(&version))
}

fn run(args: &[String]) -> Result<(), String> {
    let root = root();
    let docs_dir = root.join(DOCS_DIR);
    match args {
        [command] if command == "update" => {
            let changed = ifu::check::update(&docs_dir, &facts(&root)?)?;
            for path in &changed {
                println!("updated {}", path.display());
            }
            if changed.is_empty() {
                println!("the generated parts are current");
            }
            Ok(())
        }
        [command] if command == "check" => {
            let problems = ifu::check::check(&docs_dir, &facts(&root)?);
            if problems.is_empty() {
                println!("the IFU is current");
                Ok(())
            } else {
                Err(format!(
                    "the IFU has drifted from the code:\n{}",
                    problems.join("\n")
                ))
            }
        }
        [command, flag, out] if command == "build" && flag == "--out" => {
            let docs = Docs::load(&docs_dir)?;
            let stamp = Stamp::of_checkout(&root);
            let version = docs.version().ok_or("the IFU states no version")?;
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            let html = out.join(sigiledit_facts::ifu_file_name(&version));
            std::fs::write(&html, ifu::html::render(&docs, &stamp)?)
                .map_err(|e| format!("{}: {e}", html.display()))?;
            println!("{}", html.display());
            let typst = ifu::typst::write(&docs, &stamp, &out.join("typst"))?;
            println!("{}", typst.display());
            Ok(())
        }
        [command, file] if command == "html" => {
            let docs = Docs::load(&docs_dir)?;
            let stamp = Stamp::of_checkout(&root);
            std::fs::write(file, ifu::html::render(&docs, &stamp)?)
                .map_err(|e| format!("{file}: {e}"))?;
            println!("{file}");
            Ok(())
        }
        _ => Err("usage: ifu update | check | build --out <dir> | html <file>".to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ifu: {error}");
            ExitCode::FAILURE
        }
    }
}
