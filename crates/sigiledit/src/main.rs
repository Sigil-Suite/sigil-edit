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

#[cfg(windows)]
mod gpu_hint;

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
    // Skia on Direct3D 12 unless the starts before found no GPU that
    // offers it, or Skia did not start, then femtovg, unless SLINT_BACKEND
    // says (story 892).
    #[cfg(windows)]
    {
        use sigiledit::windows_renderer::{self as renderer, GpuNote, NoteState};

        let note = RecoveryStore::default_location()
            .map(|store| GpuNote::at(store.path().with_file_name(GpuNote::FILE_NAME)));
        let kept = note.as_ref().and_then(GpuNote::read);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let chosen = renderer::select_default_renderer(
            std::env::var_os("SLINT_BACKEND").as_deref(),
            kept,
            now,
        )?;
        if let (Some(note), Some(state)) = (&note, renderer::note_before_show(kept, chosen, now)) {
            note.keep(state);
        }
        let confirm = note.clone();
        // Whether Skia was confirmed: a failure after that is not Skia's.
        let confirmed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let confirming = confirmed.clone();
        // The look at the adapters, for the next start, if one is due: with
        // Skia chosen, once Skia is confirmed, so that it does not find
        // this start's trial; else once the window has shown.
        let look = note
            .clone()
            .filter(|note| renderer::look_due(kept, note.looked(), now));
        let looks = Looks::default();
        let looking = looks.clone();
        // A Skia that cannot start may panic in wgpu rather than fail
        // (no adapter it can use): caught, so that the start can go on
        // with femtovg; with femtovg chosen, the panic goes on as before.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(
                move || {
                    let Some(state) = renderer::note_after_first_frame(chosen) else {
                        if let Some(note) = look {
                            looking.start(note);
                        }
                        return;
                    };
                    // Skia makes its device and a surface for each window
                    // when it first shows, the first window's in winit's
                    // Resumed on the event loop's first turn, and draws its
                    // first frame then; where it cannot, the event loop ends
                    // with an error at once. This is called once the
                    // workspace's window has shown, at once or once the user
                    // accepts the statement, whose window shows first, so
                    // that the surface confirmed is the one the app works
                    // in. So Skia works once the loop has run SKIA_CONFIRM
                    // past that. A timer started now would count from the
                    // turn's start, before Resumed; a call into the event
                    // loop is made after it, so the timer starts there. Slint tells a
                    // rendering notifier of a frame drawn by Skia on
                    // Direct3D only with its unstable-wgpu-30 feature, which
                    // brings in more crates.
                    let confirm_later = move || {
                        slint::Timer::single_shot(renderer::SKIA_CONFIRM, move || {
                            confirming.store(true, std::sync::atomic::Ordering::SeqCst);
                            if let Some(note) = &confirm {
                                note.keep(state);
                            }
                            if let Some(note) = look {
                                looking.start(note);
                            }
                        });
                    };
                    if let Err(error) = slint::invoke_from_event_loop(confirm_later) {
                        eprintln!(
                            "SigilEdit: cannot confirm that Skia on Direct3D 12 works ({error}); it is taken as working if this start ends cleanly, and as failed if it does not."
                        );
                    }
                },
                looks,
            )
        }));
        let skias = || {
            renderer::start_again_with_femtovg(
                chosen,
                confirmed.load(std::sync::atomic::Ordering::SeqCst),
            )
        };
        let result = match result {
            Ok(Ok(())) => {
                let confirmed = confirmed.load(std::sync::atomic::Ordering::SeqCst);
                if let (Some(note), Some(state)) =
                    (&note, renderer::note_after_clean_exit(chosen, confirmed))
                {
                    note.keep(state);
                }
                Ok(())
            }
            Ok(result) => result,
            Err(panic) if skias() => {
                drop(panic);
                Err(slint::PlatformError::Other("it panicked".into()))
            }
            Err(panic) => std::panic::resume_unwind(panic),
        };
        if let Err(error) = &result
            && skias()
        {
            eprintln!(
                "SigilEdit: Skia on Direct3D 12 did not start ({error}); starting again with femtovg."
            );
            if let Some(note) = &note {
                note.keep(NoteState::SkiaFailed { at: now });
            }
            let status = std::process::Command::new(
                std::env::current_exe()
                    .map_err(|error| slint::PlatformError::Other(error.to_string()))?,
            )
            .args(std::env::args_os().skip(1))
            .env("SLINT_BACKEND", "winit-femtovg")
            .status()
            .map_err(|error| slint::PlatformError::Other(error.to_string()))?;
            std::process::exit(status.code().unwrap_or(1));
        }
        result
    }
    #[cfg(not(windows))]
    run(|| {})
}

/// The look at the adapters a start made, if it made one: started on the
/// event loop's thread, finished when the loop has ended.
#[cfg(windows)]
#[derive(Clone, Default)]
struct Looks(std::sync::Arc<std::sync::Mutex<Option<sigiledit::windows_renderer::Look>>>);

#[cfg(windows)]
impl Looks {
    /// Starts the look for `note`, off the way of the window's first frames.
    fn start(&self, note: sigiledit::windows_renderer::GpuNote) {
        let look = note.refresh_later(
            std::time::Duration::from_secs(1),
            || {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs())
            },
            || sigiledit_render::Renderer::direct3d_12_gpu().is_some(),
        );
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(look);
    }

    /// Calls the look off if it has not begun; if it has, waits for it.
    fn finish(&self) {
        let look = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(look) = look {
            look.finish();
        }
    }
}

/// Opens the app's first window, calls `shown` once the workspace's window
/// has shown (after the statement's, when that is asked first), and runs
/// the event loop until the last window closes. On Windows, finishes the
/// look at the adapters in `looks` then.
fn run(
    shown: impl FnOnce() + 'static,
    #[cfg(windows)] looks: Looks,
) -> Result<(), slint::PlatformError> {
    // Holds the windows for as long as the event loop runs.
    let launch = sigiledit::launch(
        SettingsStore::default_location(),
        RecoveryStore::default_location(),
    )?;
    launch.when_workspace_shows(shown);
    launch.show()?;
    // Files and folders given on the command line open as if picked in
    // File › Open, once the workspace is open. macOS does not pass a file
    // opened from Finder or dropped on the Dock icon as an argument: it sends
    // the open-file event to the app delegate, which the app does not
    // receive yet, as registering a delegate needs `unsafe` code.
    launch.open_paths(std::env::args_os().skip(1).map(PathBuf::from).collect());
    let ran = slint::run_event_loop();
    // A workspace that could not open after Accept and continue ends the
    // loop as Quit does, but the start has failed: so it is not taken as
    // a clean exit that confirms the renderer.
    let result = ran.and(launch.take_failure().map_or(Ok(()), Err));
    // The windows, and the claim on the recovery file, are let go first,
    // so that another start is not held up while the look ends.
    drop(launch);
    // Called off if it has not begun; if it has, the app waits for it.
    #[cfg(windows)]
    looks.finish();
    result
}
