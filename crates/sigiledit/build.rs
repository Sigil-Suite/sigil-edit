// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Generates the app icon from its one source, renders the Instructions for
//! Use from `docs/ifu` into one HTML file, then compiles the Slint UI into
//! Rust.

use std::collections::HashMap;
use std::path::PathBuf;

/// The name under which the `.slint` files reach the generated icons:
/// `@image-url("@sigiledit-icon/sigiledit-256.png")`.
const ICON_LIBRARY: &str = "sigiledit-icon";

fn main() {
    // The icons first: the UI embeds the generated PNG when it compiles
    // (`ui/app-icon.slint`). They are written to OUT_DIR, never to the source
    // tree. A change to the generator itself, a build dependency, reruns this
    // script anyway.
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let svg = manifest_dir.join("..").join("..").join(icon_gen::SOURCE);
    let icon_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("icon");
    println!("cargo:rerun-if-changed={}", svg.display());
    let icons = icon_gen::generate(&svg, &icon_dir).unwrap_or_else(|e| panic!("{e}"));
    // The Slint compiler below names the PNG it embeds as a file to rerun this
    // script for, and Cargo reruns a build script when such a file is newer
    // than the script's last start. A file written while the script ran always
    // is, so the next build ran the script, and compiled the app, once more.
    // The icons follow from the source alone, which the line above tracks, so
    // they take the source's modification time.
    let source_time = std::fs::metadata(&svg)
        .and_then(|metadata| metadata.modified())
        .unwrap_or_else(|e| panic!("{}: {e}", svg.display()));
    for icon in icons {
        std::fs::File::options()
            .write(true)
            .open(&icon)
            .and_then(|file| file.set_modified(source_time))
            .unwrap_or_else(|e| panic!("{}: {e}", icon.display()));
    }

    render_ifu(&manifest_dir);

    // In a Windows build, the `.ico` becomes `sigiledit.exe`'s own resource
    // icon, the one Explorer, the Start menu shortcut and Apps and features
    // show, together with the exe's version info. The target decides, not the
    // host (`cfg!(windows)`), so a cross build gets it right.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources(&icon_dir.join(icon_gen::ICO_FILE));
        export_gpu_request();
    }

    // The UI tests find elements through Slint's testing API, which needs
    // the element debug info. Builds with debug assertions (dev and test)
    // carry it; release builds do not.
    let debug_info = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    // The IBM Plex fonts that `ui/app-window.slint` imports are compiled
    // into the binary, so nothing has to be installed (1.12), and so is the
    // icon.
    let config = slint_build::CompilerConfiguration::new()
        .with_debug_info(debug_info)
        .with_library_paths(HashMap::from([(ICON_LIBRARY.to_string(), icon_dir)]))
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app-window.slint", config).expect("the Slint UI compiles");
}

/// Renders the Instructions for Use (story 1052) from `docs/ifu` into
/// `OUT_DIR/ifu.html`, the one self-contained HTML file the desktop builds
/// carry for Help › Instructions for Use (`src/ifu.rs`). Stamped with the
/// build: `SIGILEDIT_BUILD` and `SIGILEDIT_BUILD_DATE` when set, as the
/// pipeline sets them, else the commit git has checked out when the script
/// runs. The sources' generated parts are checked by `tools/ifu`'s tests,
/// not here.
fn render_ifu(manifest_dir: &std::path::Path) {
    let root = manifest_dir.join("..").join("..");
    let docs_dir = ifu::DOCS_DIR
        .split('/')
        .fold(root.clone(), |path, part| path.join(part));
    // A folder: Cargo reruns the script when anything in it changes.
    println!("cargo:rerun-if-changed={}", docs_dir.display());
    println!("cargo:rerun-if-env-changed={}", ifu::BUILD_VAR);
    println!("cargo:rerun-if-env-changed={}", ifu::DATE_VAR);
    let docs = ifu::Docs::load(&docs_dir).unwrap_or_else(|e| panic!("the IFU: {e}"));
    let html = ifu::html::render(&docs, &ifu::Stamp::of_checkout(&root))
        .unwrap_or_else(|e| panic!("the IFU does not render: {e}"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("ifu.html");
    std::fs::write(&out, html).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

/// Exports the two variables that ask the NVIDIA and AMD drivers for the
/// high-performance GPU (`src/gpu_hint.rs`) from `sigiledit.exe`. Rust
/// exports nothing from an executable by itself, so the linker is told to.
/// The binaries only (`sigiledit.exe` is the crate's one): the library and
/// the test binaries do not define them. `/EXPORT` is the MSVC linker's
/// syntax, which `link.exe` and `rust-lld.exe` both take; a GNU Windows
/// target would need another, and the app is not built for one.
fn export_gpu_request() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for symbol in [
        "NvOptimusEnablement",
        "AmdPowerXpressRequestHighPerformance",
    ] {
        println!("cargo::rustc-link-arg-bins=/EXPORT:{symbol},DATA");
    }
}

/// Compiles the app icon and the version info into the Windows executable.
/// The names match the installer's (`tools/installer-meta`).
fn embed_windows_resources(ico: &std::path::Path) {
    let ico = ico.to_str().expect("the icon's path is valid UTF-8");
    winresource::WindowsResource::new()
        .set_icon(ico)
        .set("ProductName", "Sigil Edit")
        .set("FileDescription", "Sigil Edit")
        .set("CompanyName", "Sigil Suite")
        .compile()
        .unwrap_or_else(|e| panic!("the Windows resources compile: {e}"));
}
