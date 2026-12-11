// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the pilot gate's tests (`pilot_gate.rs`) share: recording a
//! measurement for the nightly run's report, before the test asserts on it
//! (the rules and their unit tests are in `tools/gate-report`), a folder of
//! their own, and SigilEdit's window, headless.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub use gate_report::{Measurement, State, timing_not_run, timing_valid};
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use slint::{ComponentHandle, LogicalSize};

/// Records `measurement` in the folder `SIGILEDIT_GATE_REPORT` names, if
/// any, and prints it to the log. Called before the test asserts, so a
/// failing measurement is in the report. A report that cannot be written
/// fails the test: the run must not look green without it.
pub fn record(measurement: &Measurement) {
    if let Err(error) = gate_report::record(measurement) {
        panic!(
            "the measurement {} was not recorded: {error}",
            measurement.id
        );
    }
}

/// Records `measurement`, then fails the test when it failed.
pub fn record_and_check(measurement: &Measurement) {
    record(measurement);
    assert_ne!(
        measurement.state,
        State::Fail,
        "{}",
        gate_report::Measurement::line(measurement)
    );
}

/// A folder of the test's own under the system's temporary folder, removed
/// when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    /// An empty folder for test `test`.
    pub fn new(test: &str) -> TempDir {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-gate-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the folder is made");
        TempDir(std::fs::canonicalize(&dir).expect("the folder exists"))
    }

    /// `relative` under it, one part per folder.
    pub fn join(&self, relative: &[&str]) -> PathBuf {
        relative
            .iter()
            .fold(self.0.clone(), |path, part| path.join(part))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

thread_local! {
    /// Whether Slint's testing backend has started on this thread: it can
    /// start only once a thread.
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// SigilEdit at its minimum window, 1024 × 700, headless, on this test's
/// thread, loading inline so each step is done when it returns. Its
/// renderer is the app's own: a GPU, else the software adapter.
pub fn open_window() -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    let window = session.window();
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    session
}

/// `session`'s Graphics tab opened, with the series whose label starts
/// with `label` chosen and its pixels loaded.
pub fn show_series(session: &Session, label: &str) {
    use slint::Model;

    let window = session.window();
    window.invoke_open_graphics();
    let index = window
        .get_graphics_series()
        .iter()
        .position(|shown| shown.starts_with(label))
        .unwrap_or_else(|| panic!("a series {label} is listed"));
    window.invoke_graphics_choose_series(index as i32);
    assert!(window.get_graphics_native_shown(), "{label} is shown");
}

/// The repository's `corpus/third-party` folder, when it exists.
pub fn third_party_dir() -> Option<PathBuf> {
    Some(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("corpus")
            .join("third-party"),
    )
    .filter(|dir| dir.is_dir())
}

/// Every file under `dir` but a `README.md`, sorted.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|name| name != "README.md") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The mean of `times`, in ms; 0 for none.
pub fn mean_ms(times: &[std::time::Duration]) -> f64 {
    if times.is_empty() {
        return 0.0;
    }
    times
        .iter()
        .map(|time| time.as_secs_f64() * 1000.0)
        .sum::<f64>()
        / times.len() as f64
}
