// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! SigilEdit, a local DICOM tag editor with RT-aware graphics.
//!
//! The app's entry point. On first launch it shows the "Not for clinical use"
//! statement and opens the workspace once the user accepts it; afterwards it
//! opens the workspace at once. The acceptance, the panel sizes and the theme
//! are remembered in the user's settings file. Pending edits are autosaved
//! to the recovery file in the user's local app-data folder and offered back
//! after a crash. The app ends when its last window closes, or when the user
//! quits the statement. Paths given as arguments are opened in the
//! workspace.
//!
//! `sigiledit --headless-agent`, which the `sigiledit-mcp` bridge starts
//! when SigilEdit is not open, runs its core headless for agents instead,
//! with no window (12.9; `sigiledit::agent::headless`).

// Release builds on Windows are GUI apps and open no console window.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::path::PathBuf;

use sigiledit::recovery::RecoveryStore;
use sigiledit::settings::SettingsStore;

fn main() -> Result<(), slint::PlatformError> {
    // The web build has no agent access, so no headless core.
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args_os().nth(1).as_deref() == Some(sigiledit::agent::headless::FLAG.as_ref()) {
        return match sigiledit::agent::headless::run()? {
            sigiledit::agent::headless::HeadlessEnd::Served => Ok(()),
            sigiledit::agent::headless::HeadlessEnd::AccessOff => {
                eprintln!("SigilEdit: agent access is off, so it does not run headless.");
                std::process::exit(2)
            }
            sigiledit::agent::headless::HeadlessEnd::NotListening(why) => {
                eprintln!("SigilEdit cannot run headless: {why}");
                std::process::exit(1)
            }
            sigiledit::agent::headless::HeadlessEnd::AppOpen => {
                eprintln!("SigilEdit is open with its window, so it does not run headless.");
                std::process::exit(3)
            }
        };
    }
    // Holds the windows for as long as the event loop runs.
    let launch = sigiledit::launch(
        SettingsStore::default_location(),
        RecoveryStore::default_location(),
    )?;
    launch.show()?;
    // Files and folders given on the command line open as if picked in
    // File › Open, once the workspace is open. macOS does not pass a file
    // opened from Finder or dropped on the Dock icon as an argument: it sends
    // the open-file event to the app delegate, which the app does not
    // receive yet, as registering a delegate needs `unsafe` code.
    launch.open_paths(std::env::args_os().skip(1).map(PathBuf::from).collect());
    slint::run_event_loop()
}
