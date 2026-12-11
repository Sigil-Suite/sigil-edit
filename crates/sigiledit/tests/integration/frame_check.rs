// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of the frame-of-reference check (SE-73; 11.15),
//! driven through the window, headless, at the minimum window, on the
//! synthetic patient with a dose of known values (`test_corpus::
//! dose_session`) written to a temporary folder.
//!
//! - *A Frame of Reference mismatch is warned* (11.15): an RT Structure
//!   Set, then an RT Dose, then an RT Plan whose Frame of Reference UID
//!   differs from the planning CT's is shown on it. Each time the Layers
//!   panel shows the warning box naming what can't be drawn and the status
//!   bar says *Different frame of reference from the plan*. Only what does
//!   not share the CT's frame is hidden, its section taking no clicks;
//!   what does is still drawn, and the views are not dimmed.
//! - With both the structure set and the dose of another frame, nothing
//!   that matches is left to draw: the views are dimmed and draw no
//!   overlay, and the Linked tags panel shows its image-only text.
//! - With every object on the CT's frame, the matching text shows and the
//!   overlays are drawn.
//!
//! What the views draw is read from the lines they draw
//! (`Session::graphics_lines`), never from read-back pixels, so every check
//! runs with or without a graphics adapter.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use sigiledit_model::graphics::link::{HINT_TEXT, IMAGE_ONLY_TEXT};
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, PathStep, Source};
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{AnalyticDose, CorpusFile, DEFAULT_SEED, dose_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A Frame of Reference UID no file of the synthetic patient has.
const OTHER_FRAME: &str = "1.2.826.0.1.3680043.2.1125.9";

/// `files` in a folder of their own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-frame-{test}-{}",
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
/// open, and `before` applied to it before anything is shown.
fn open_patient(dir: &TempDir, before: impl FnOnce(&Session)) -> Session {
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
    before(&session);
    session
}

/// Shows the planning CT in the Graphics tab: what is shown on it is
/// checked against its frame.
fn show_ct(session: &Session) {
    let window = session.window();
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    assert!(window.get_graphics_native_shown(), "the CT is shown");
}

/// The open file named `name`.
fn file_named(session: &Session, name: &str) -> FileId {
    session
        .workspace()
        .files()
        .iter()
        .find(|file| file.location.file_name() == name)
        .unwrap_or_else(|| panic!("{name} is open"))
        .id
}

/// Sets `path` of `file` to `value`, as one pending edit.
fn set_value(session: &Session, file: FileId, path: ElementPath, value: &str) {
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(file, path, value)],
            Source::User,
        )
        .unwrap();
}

/// Adds a top-level Frame of Reference UID, `uid`, to `file`, as one
/// pending edit.
fn add_frame(session: &Session, file: FileId, uid: &str) {
    let mut bytes = uid.as_bytes().to_vec();
    if bytes.len() % 2 == 1 {
        bytes.push(0);
    }
    let element = sigiledit_dicom::Element {
        tag: 0x0020_0052,
        vr: sigiledit_dicom::Vr(*b"UI"),
        form: sigiledit_dicom::HeaderForm::Explicit16,
        length: sigiledit_dicom::Length::Defined(bytes.len() as u32),
        value: sigiledit_dicom::Value::Bytes(bytes),
        private_creator: None,
        offset: 0,
    };
    session
        .apply(
            CommandKind::AddElement,
            vec![Edit::InsertElement {
                file,
                path: ElementPath::top(0x0020_0052),
                element,
            }],
            Source::User,
        )
        .unwrap();
}

/// Whether an element labelled `label` is on screen.
fn shows(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

/// The colour the synthetic patient's one structure is drawn in.
const RED: [u8; 4] = [255, 0, 0, 255];

/// Checks that the planning CT shows the mismatch warning for `named`, the
/// objects the box names: the box in the Layers panel and the status.
fn assert_warned(session: &Session, named: &str) {
    let window = session.window();
    let text = window.get_graphics_frame_text().to_string();
    assert_eq!(
        text,
        format!(
            "{named} can't be drawn on this series: it has its own frame of reference. \
             Registration display is part of Sigil RT."
        )
    );
    assert!(window.get_graphics_frame_mismatch(), "shown as the box");
    assert!(shows(window, &text), "the Layers panel shows it");
    assert_eq!(
        window.get_graphics_frame_status(),
        "Different frame of reference from the plan"
    );
}

/// Checks the structure set is not drawn: no contour, and the Structures
/// section lists its row but takes no clicks.
fn assert_structures_hidden(session: &Session) {
    let window = session.window();
    assert!(
        !session
            .graphics_lines()
            .iter()
            .any(|line| line.colour == RED),
        "no contour is drawn"
    );
    assert!(!window.get_graphics_overlays_enabled());
    assert_eq!(window.get_graphics_structures().row_count(), 1);
    window.invoke_graphics_structure_toggled(0);
    assert!(
        window
            .get_graphics_structures()
            .row_data(0)
            .unwrap()
            .visible
    );
}

/// Checks the dose is not drawn: no isodose line, and the Dose section
/// shows, dimmed, and takes no clicks.
fn assert_dose_hidden(session: &Session) {
    let window = session.window();
    assert!(
        session
            .graphics_lines()
            .iter()
            .all(|line| line.colour == RED),
        "no isodose line is drawn"
    );
    let dose = window.get_graphics_dose();
    assert!(dose.present && !dose.enabled && !dose.shown);
    window.invoke_graphics_dose_wash_toggled();
    assert!(!window.get_graphics_dose().wash);
}

/// Checks the structure set, on the CT's frame, is still drawn: its
/// contour, in its colour, and its section enabled.
fn assert_structures_drawn(session: &Session) {
    assert!(session.window().get_graphics_overlays_enabled());
    assert!(
        session
            .graphics_lines()
            .iter()
            .any(|line| line.colour == RED),
        "the contour is drawn"
    );
}

/// Checks the dose, on the CT's frame, is still drawn: its isodose lines,
/// and its section enabled.
fn assert_dose_drawn(session: &Session) {
    assert!(session.window().get_graphics_dose().enabled);
    assert!(
        session
            .graphics_lines()
            .iter()
            .any(|line| line.colour != RED),
        "the isodose lines are drawn"
    );
}

/// Checks something that matches is still drawn: the views are not dimmed
/// and the Linked tags panel asks for a click.
fn assert_not_dimmed(session: &Session) {
    let window = session.window();
    assert!(!window.get_graphics_dimmed(), "the views are not dimmed");
    assert_eq!(window.get_graphics_linked().empty_text, HINT_TEXT);
}

// @req-11.15 @integration: an RTSTRUCT whose Frame of Reference UID
// differs from the displayed CT's is warned when shown on it.
#[test]
fn a_structure_set_of_another_frame_is_warned() {
    let dir = TempDir::new(
        "rtstruct",
        dose_session(DEFAULT_SEED, AnalyticDose::Gradient),
    );
    // Given an RTSTRUCT whose Frame of Reference UID differs from the CT's:
    // its Referenced Frame of Reference.
    let session = open_patient(&dir, |session| {
        let rtstruct = file_named(session, "rtstruct-01.dcm");
        set_value(
            session,
            rtstruct,
            ElementPath::nested(
                vec![PathStep {
                    sequence: 0x3006_0010,
                    item: 0,
                }],
                0x0020_0052,
            ),
            OTHER_FRAME,
        );
    });
    // When the user shows it on that CT...
    show_ct(&session);
    // ...the warning says the frames of reference do not match. The plan,
    // with no frame of its own, is on its structure set's.
    assert_warned(&session, "Structures and beams");
    // Only the structure set is hidden: the dose, on the CT's frame, is
    // still drawn.
    assert_structures_hidden(&session);
    assert_dose_drawn(&session);
    assert_not_dimmed(&session);
    assert_eq!(session.workspace().pending().len(), 1, "only the edit made");
    assert_drawn_once_undone(&session);
}

/// Undoes the edit that gave an object another frame: the overlays are
/// drawn again, so the views drew nothing only for the mismatch.
fn assert_drawn_once_undone(session: &Session) {
    session.undo();
    let window = session.window();
    assert!(!window.get_graphics_frame_mismatch());
    assert!(!window.get_graphics_dimmed());
    assert!(!session.graphics_lines().is_empty(), "drawn again");
}

// @req-11.15 @integration: an RTDOSE of another frame is warned.
#[test]
fn a_dose_of_another_frame_is_warned() {
    let dir = TempDir::new("rtdose", dose_session(DEFAULT_SEED, AnalyticDose::Gradient));
    let session = open_patient(&dir, |session| {
        let rtdose = file_named(session, "rtdose-01.dcm");
        set_value(session, rtdose, ElementPath::top(0x0020_0052), OTHER_FRAME);
    });
    show_ct(&session);
    assert_warned(&session, "Dose");
    // Only the dose is hidden: the structure set, on the CT's frame, is
    // still drawn.
    assert_dose_hidden(&session);
    assert_structures_drawn(&session);
    assert_not_dimmed(&session);
    assert_drawn_once_undone(&session);
}

// @req-11.15 @integration: an RTPLAN of another frame is warned, though
// F14 draws no beams.
#[test]
fn a_plan_of_another_frame_is_warned() {
    let dir = TempDir::new("rtplan", dose_session(DEFAULT_SEED, AnalyticDose::Gradient));
    let session = open_patient(&dir, |session| {
        let rtplan = file_named(session, "rtplan-01.dcm");
        add_frame(session, rtplan, OTHER_FRAME);
    });
    show_ct(&session);
    assert_warned(&session, "Beams");
    // F14 draws no beams: the structure set and the dose, on the CT's
    // frame, are drawn as before.
    assert_structures_drawn(&session);
    assert_dose_drawn(&session);
    assert_not_dimmed(&session);
    assert_drawn_once_undone(&session);
}

// @req-11.15 @integration: with the structure set and the dose both of
// another frame, nothing that matches is left to draw on the CT: the
// warning names all three, the views are dimmed and draw no overlay, both
// sections take no clicks, and the Linked tags panel shows its image-only
// text.
#[test]
fn a_series_with_nothing_of_its_frame_is_image_only() {
    let dir = TempDir::new(
        "image-only",
        dose_session(DEFAULT_SEED, AnalyticDose::Gradient),
    );
    let session = open_patient(&dir, |session| {
        let rtstruct = file_named(session, "rtstruct-01.dcm");
        set_value(
            session,
            rtstruct,
            ElementPath::nested(
                vec![PathStep {
                    sequence: 0x3006_0010,
                    item: 0,
                }],
                0x0020_0052,
            ),
            OTHER_FRAME,
        );
        let rtdose = file_named(session, "rtdose-01.dcm");
        set_value(session, rtdose, ElementPath::top(0x0020_0052), OTHER_FRAME);
    });
    show_ct(&session);
    assert_warned(&session, "Structures, dose and beams");
    let window = session.window();
    assert!(window.get_graphics_dimmed(), "the views are dimmed");
    assert_eq!(
        session.graphics_lines(),
        Vec::new(),
        "no overlay is drawn on the series"
    );
    assert_structures_hidden(&session);
    assert_dose_hidden(&session);
    let linked = window.get_graphics_linked();
    assert!(!linked.shown);
    assert_eq!(linked.empty_text, IMAGE_ONLY_TEXT);
    assert!(shows(window, IMAGE_ONLY_TEXT));
    // The dose back on the CT's frame: it is drawn, and the views are no
    // longer dimmed.
    session.undo();
    assert_warned(&session, "Structures and beams");
    assert_dose_drawn(&session);
    assert_not_dimmed(&session);
}

// @req-11.15 @integration: with the structure set, dose and plan all on the
// CT's frame, the matching text shows, nothing is dimmed and the overlays
// are drawn; a mismatch made after showing it is warned at once.
#[test]
fn objects_on_the_cts_frame_show_the_matching_text() {
    let dir = TempDir::new("match", dose_session(DEFAULT_SEED, AnalyticDose::Gradient));
    let session = open_patient(&dir, |_| {});
    show_ct(&session);
    let window = session.window();
    let text = "Same frame of reference as plan, dose and structures";
    assert_eq!(window.get_graphics_frame_text(), text);
    assert!(!window.get_graphics_frame_mismatch());
    assert!(shows(window, text));
    assert_eq!(
        window.get_graphics_frame_status(),
        "Frame of reference matches plan"
    );
    assert!(!window.get_graphics_dimmed());
    assert!(window.get_graphics_overlays_enabled());
    assert!(window.get_graphics_dose().enabled);
    let lines = session.graphics_lines();
    let red = [255, 0, 0, 255];
    assert!(lines.iter().any(|line| line.colour == red), "the contour");
    assert!(
        lines.iter().any(|line| line.colour != red),
        "the isodose lines"
    );
    // The dose's frame changed while shown: warned at once.
    let rtdose = file_named(&session, "rtdose-01.dcm");
    set_value(&session, rtdose, ElementPath::top(0x0020_0052), OTHER_FRAME);
    assert_warned(&session, "Dose");
    assert_dose_hidden(&session);
    assert_structures_drawn(&session);
    assert_not_dimmed(&session);
    // Undone: matching again.
    session.undo();
    assert_eq!(window.get_graphics_frame_text(), text);
    assert!(!session.graphics_lines().is_empty());
}
