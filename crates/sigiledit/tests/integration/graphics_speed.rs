// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of the Graphics tab's three speed fixes (SE-74, the
//! owner's decisions on the reviews of SE-70, SE-71 and SE-72), driven
//! through the window, headless, on the synthetic patient with a dose of
//! known values (`test_corpus::dose_session`) written to a temporary folder
//! and its planning CT shown in the Graphics tab. Each counts the costly
//! work through `Session::graphics_counts`, so it holds with or without a
//! graphics adapter.
//!
//! - A burst of crosshair moves within one frame resamples each reformat
//!   once; the next frame resamples again, and the release once more at
//!   full resolution. Only the draws with every reformat resampled or
//!   cached count as frames for the pilot gate, not the redraws that left
//!   one behind its plane (which needs an adapter, as frames are drawn).
//! - A tag edit to a file that is no RT object and not of the chosen series
//!   reads no Contour Data again; an edit of the structure set shown does.
//!   With the tab closed, nothing is read until it opens.
//! - A pan or zoom does not trace the isodose lines again; a level shown
//!   again does.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, MainView};
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Location, Source};
use slint::platform::Key;
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use test_corpus::{AnalyticDose, CorpusFile, DEFAULT_SEED, dose_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// `files` in a folder of their own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-speed-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(files, &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with the synthetic patient
/// and its dose open, its planning CT shown in the Graphics tab.
fn open_ct(test: &str) -> (TempDir, Session) {
    let dir = TempDir::new(test, dose_session(DEFAULT_SEED, AnalyticDose::Gradient));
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
    session.open_paths(vec![dir.0.clone()]);
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    assert!(window.get_graphics_native_shown());
    (dir, session)
}

/// The first open file whose path, with `/`, contains `part`.
fn file_with(session: &Session, part: &str) -> FileId {
    session
        .workspace()
        .files()
        .iter()
        .find(|open| match &open.location {
            Location::Disk(path) => path.to_string_lossy().replace('\\', "/").contains(part),
            Location::ZipEntry { .. } => false,
        })
        .unwrap_or_else(|| panic!("a file at {part} is open"))
        .id
}

/// Sets top-level `tag` of `file` to `value`, as one pending edit.
fn set_value(session: &Session, file: FileId, tag: u32, value: &str) {
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(file, ElementPath::top(tag), value)],
            Source::User,
        )
        .unwrap();
}

/// A pointer event of `kind` (0 down, 1 up, 2 move) of the left button at
/// `x`, `y` in the Axial view.
fn pointer(window: &AppWindow, kind: i32, x: f32, y: f32) {
    window.invoke_graphics_view_pointer(0, kind, 0, x, y, false, false, false, false, false);
}

// The owner's decision on SE-70's review: a burst of moves within one
// frame makes one resample.
#[test]
fn a_burst_of_crosshair_moves_within_one_frame_resamples_once() {
    let (_dir, session) = open_ct("burst");
    let window = session.window();
    let now = Rc::new(Cell::new(1_000.0));
    let clock = now.clone();
    session.set_graphics_clock(Rc::new(move || clock.get()));
    // The crosshair starts at the volume's centre, which the fitted image
    // puts at the view's centre: a press there drags both its lines.
    let (cx, cy) = (
        window.get_graphics_native_width() / 2.0,
        window.get_graphics_native_height() / 2.0,
    );
    let before = session.graphics_counts().resamples;
    pointer(window, 0, cx, cy);
    for step in 1..=10 {
        pointer(window, 2, cx + 6.0 * step as f32, cy + 3.0 * step as f32);
    }
    assert_eq!(
        session.graphics_counts().resamples - before,
        2,
        "ten moves in one frame: each reformat resampled once"
    );
    now.set(1_016.0);
    pointer(window, 2, cx + 70.0, cy + 35.0);
    assert_eq!(
        session.graphics_counts().resamples - before,
        4,
        "the next frame: once more each"
    );
    pointer(window, 1, cx + 70.0, cy + 35.0);
    assert_eq!(
        session.graphics_counts().resamples - before,
        6,
        "the release: once more each, at full resolution"
    );
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// The owner's decision on PR 411's review (SE-74): the pilot gate's
// frame rate counts only the draws whose reformats were resampled or
// cached. Within one frame a drag redraws the views with its reformats
// left behind their planes; those redraws are no frames.
#[test]
fn a_burst_of_crosshair_moves_within_one_frame_counts_one_frame() {
    let (_dir, session) = open_ct("frames");
    session.graphics_adapter().expect("the app renders");
    let window = session.window();
    let now = Rc::new(Cell::new(1_000.0));
    let clock = now.clone();
    session.set_graphics_clock(Rc::new(move || clock.get()));
    let (cx, cy) = (
        window.get_graphics_native_width() / 2.0,
        window.get_graphics_native_height() / 2.0,
    );
    let frames = || session.graphics_counts().frames;
    pointer(window, 0, cx, cy);
    let before = frames();
    for step in 1..=10 {
        pointer(window, 2, cx + 6.0 * step as f32, cy + 3.0 * step as f32);
    }
    assert_eq!(
        frames() - before,
        1,
        "ten moves in one frame: one frame, then nine stale redraws"
    );
    now.set(1_016.0);
    pointer(window, 2, cx + 70.0, cy + 35.0);
    assert_eq!(frames() - before, 2, "the next frame");
    pointer(window, 2, cx + 76.0, cy + 38.0);
    assert_eq!(frames() - before, 2, "a stale redraw in it: no frame");
    pointer(window, 1, cx + 76.0, cy + 38.0);
    assert_eq!(frames() - before, 3, "the release, at full resolution");
}

// The owner's decision on SE-71's review: an unrelated tag edit does not
// read Contour Data again; an edit of the shown structure set does.
#[test]
fn only_an_edit_of_the_structure_set_or_the_series_reads_the_contours_again() {
    let (_dir, session) = open_ct("contours");
    let window = session.window();
    let reads = || session.graphics_counts().contour_reads;
    let first = reads();
    assert!(
        first >= 1,
        "the structure set was read when the CT was chosen"
    );

    let cbct = file_with(&session, "cbct-01/");
    set_value(&session, cbct, 0x0008_103E, "CBCT EDITED");
    assert_eq!(reads(), first, "a CBCT tag: no Contour Data read");

    let rtstruct = file_with(&session, "rtstruct-01.dcm");
    set_value(&session, rtstruct, 0x3006_0002, "EDITED");
    assert_eq!(reads(), first + 1, "the structure set shown: read again");

    let ct = file_with(&session, "ct/");
    set_value(&session, ct, 0x0008_103E, "CT EDITED");
    assert_eq!(
        reads(),
        first + 2,
        "a file of the chosen series: read again"
    );

    // With the Tags tab shown, nothing is read until Graphics opens again.
    window.set_main_view(MainView::Tags);
    set_value(&session, rtstruct, 0x3006_0002, "AGAIN");
    assert_eq!(reads(), first + 2, "the Graphics tab is closed");
    window.invoke_open_graphics();
    assert_eq!(reads(), first + 3, "read once it opens");
    let rows = window.get_graphics_structures();
    assert!(rows.row_count() > 0, "the structures are listed");
}

// The owner's decision on SE-72's review: a pan or zoom does not trace the
// isodose lines again.
#[test]
fn a_pan_or_zoom_does_not_trace_the_isodose_lines_again() {
    let (_dir, session) = open_ct("isodose");
    let window = session.window();
    assert!(window.get_graphics_dose().isodose, "the isodose lines show");
    let traces = || session.graphics_counts().isoline_traces;
    let lines = session.graphics_lines();
    assert!(!lines.is_empty(), "isodose lines are drawn");
    let drawn = traces();
    assert!(drawn > 0);

    window.invoke_graphics_view_zoom(0, 1);
    window.invoke_graphics_view_zoom(1, -1);
    let right = SharedString::from(Key::RightArrow);
    assert!(window.invoke_graphics_view_key(0, right, true, false, false, false));
    assert_eq!(traces(), drawn, "the lines are moved, not traced again");
    assert_eq!(session.graphics_lines().len(), lines.len());

    // A level hidden and shown again is traced again, on each view.
    window.invoke_graphics_dose_level_toggled(0);
    window.invoke_graphics_dose_level_toggled(0);
    assert!(traces() > drawn, "a level shown again is traced");
}
