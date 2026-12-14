// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of requirement 5.5, semantic editing: the *a beam's
//! gantry angle*, *a beam's collimator angle* and *a beam's couch angle*
//! rows of its `@integration` scenario "v1 semantic edits are available in
//! the UI" (#556), driven through the window, headless, on the plans
//! session written to a temporary folder.
//!
//! The user edits each angle in the plan view: the arc `ARC1`'s gantry
//! through the arc dialog (rotate the whole arc), and `STATIC2`'s gantry,
//! collimator and couch in place. Every element that carries that angle,
//! the control points of the beam that hold their own value, changes as one
//! pending command; nothing else in the plan does, no element is added; and
//! the command undoes together.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, InspectorView};
use sigiledit_dicom::{DicomFile, ElementPath, PathStep, Value};
use sigiledit_model::CommandKind;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, SharedString};
use test_corpus::{ARC_CONTROL_POINTS, DEFAULT_SEED, plans_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The plans session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-angle-edit-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(plans_session(DEFAULT_SEED), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at the narrowest window that shows the inspector open,
/// 1025 × 700 (at the minimum, 1024, it folds to its rail), with `dir`
/// open.
fn open(dir: &TempDir) -> Session {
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
    session
        .window()
        .window()
        .set_size(LogicalSize::new(1025.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Scrolls the area labelled `area` by the wheel over its middle.
fn scroll(window: &AppWindow, area: &str, dy: f32) {
    let area = find(window, area);
    let (at, size) = (area.absolute_position(), area.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// Selects the instance labelled `label` in the patient tree, scrolling
/// the tree until it is in view, as the user would.
fn select_instance(window: &AppWindow, label: &str) {
    let tree = find(window, "Patient tree");
    let (tree_at, tree_size) = (tree.absolute_position(), tree.size());
    let in_view = |row: &ElementHandle| {
        let (at, size) = (row.absolute_position(), row.size());
        at.y >= tree_at.y && at.y + size.height <= tree_at.y + tree_size.height + 0.5
    };
    for _ in 0..50 {
        if let Some(row) =
            ElementHandle::find_by_accessible_label(window, label).find(|row| in_view(row))
        {
            click(&row);
            return;
        }
        scroll(window, "Patient tree", -84.0);
    }
    panic!("no patient tree row {label:?}");
}

/// Presses and releases `keys`, the first held while the rest are pressed.
fn press(window: &AppWindow, keys: &[SharedString]) {
    for key in keys {
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    }
    for key in keys.iter().rev() {
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.clone() });
    }
    slint::platform::update_timers_and_animations();
}

/// Types `text`, one key at a time, into the field that has the focus.
fn type_text(window: &AppWindow, text: &str) {
    for c in text.chars() {
        press(window, &[SharedString::from(c.to_string())]);
    }
}

/// The photon plan as the workspace holds it now.
fn photon(session: &Session) -> DicomFile {
    session
        .workspace()
        .files()
        .iter()
        .find(|open| open.location.file_name() == "photon.dcm")
        .expect("the photon plan is open")
        .file
        .clone()
}

/// `tag` of control point `point` of beam item `beam`.
fn at(beam: usize, point: usize, tag: u32) -> ElementPath {
    ElementPath::nested(
        vec![
            PathStep {
                sequence: 0x300A_00B0,
                item: beam,
            },
            PathStep {
                sequence: 0x300A_0111,
                item: point,
            },
        ],
        tag,
    )
}

/// The number at `path` of `file`; `None` when there is no element.
fn number(file: &DicomFile, path: &ElementPath) -> Option<f64> {
    let element = sigiledit_model::tags::path::element_at(file, path)?;
    let Value::Bytes(bytes) = &element.value else {
        panic!("not a value at {path:?}");
    };
    String::from_utf8_lossy(bytes).trim().parse().ok()
}

/// The pending command, which must be the only one, with what it changed.
fn only_command(session: &Session) -> sigiledit_model::Command {
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1, "one pending command");
    pending.into_iter().next().unwrap()
}

/// Undoes by Edit › Undo (Ctrl+Z) and checks the plan is as it was.
fn undo(session: &Session, before: &DicomFile) {
    let window = session.window();
    press(
        window,
        &[SharedString::from(Key::Control), SharedString::from("z")],
    );
    assert!(session.workspace().pending().is_empty());
    assert_eq!(&photon(session), before, "the command undoes together");
}

/// @req-5.5 @req-12.2 @integration
/// Scenario Outline: v1 semantic edits are available in the UI, the rows
/// *a beam's gantry angle*, *a beam's collimator angle* and *a beam's couch
/// angle*. With the synthetic patient open, the user edits the angle in the
/// RT views; every element that carries it is updated as one pending
/// command, and the command undoes together.
#[test]
fn each_beam_angle_is_one_pending_command_that_undoes_together() {
    const GANTRY: u32 = 0x300A_011E;
    const DIRECTION: u32 = 0x300A_011F;
    const COLLIMATOR: u32 = 0x300A_0120;
    const COUCH: u32 = 0x300A_0122;
    let dir = TempDir::new("angles");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "photon.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Plan);
    let before = photon(&session);

    // A beam's gantry angle, on the arc ARC1: rotated +10 from the arc
    // dialog, which its first control point's gantry opens.
    window.invoke_plan_row_toggled(0);
    slint::platform::update_timers_and_animations();
    click(&find(window, "Gantry 181.0°"));
    assert!(window.get_arc_edit_open());
    assert_eq!(window.get_arc_edit_choice(), 0, "rotate the whole arc");
    type_text(window, "10");
    click(&find(window, "Add to pending changes"));
    assert!(!window.get_arc_edit_open());
    let command = only_command(&session);
    assert_eq!(command.kind, CommandKind::EditArc);
    assert_eq!(command.description.title, "Beam \"ARC1\" arc rotated +10°");
    // Every control point of the arc holds its own gantry angle: each one
    // changes, wrapped, and nothing else does.
    assert_eq!(command.changes.len(), ARC_CONTROL_POINTS);
    let mut expected = before.clone();
    for (point, change) in command.changes.iter().enumerate() {
        let path = at(0, point, GANTRY);
        assert_eq!(change.path(), &path);
        let old = number(&before, &path).unwrap();
        let new = (old + 10.0) % 360.0;
        assert_eq!(number(&photon(&session), &path), Some(new));
        expected
            .set_value(&path, format!("{new}").into_bytes())
            .unwrap();
    }
    assert_eq!(number(&photon(&session), &at(0, 0, GANTRY)), Some(191.0));
    assert_eq!(
        number(&photon(&session), &at(0, ARC_CONTROL_POINTS - 1, GANTRY)),
        Some(189.0)
    );
    assert_eq!(photon(&session), expected, "nothing else changed");
    assert_eq!(
        sigiledit_model::tags::path::element_at(&photon(&session), &at(0, 0, DIRECTION)),
        sigiledit_model::tags::path::element_at(&before, &at(0, 0, DIRECTION)),
        "the direction is kept"
    );
    undo(&session, &before);
    window.invoke_plan_row_toggled(0);

    // A beam's gantry, collimator and couch angles, on the static beam
    // STATIC2, edited in place on its first control point: the second
    // inherits every angle, so it is given no element.
    window.invoke_plan_row_toggled(1);
    slint::platform::update_timers_and_animations();

    // An entry that changes nothing, 370 for a collimator of 10, is
    // refused with why, and nothing is pending; Esc gives it up.
    click(&find(window, "Coll 10.0°"));
    type_text(window, "370");
    press(window, &[SharedString::from(Key::Return)]);
    assert!(session.workspace().pending().is_empty());
    assert!(window.get_plan_angle_editing());
    assert_eq!(
        window.get_plan_angle_message(),
        "The beam's collimator angle is already that value."
    );
    press(window, &[SharedString::from(Key::Escape)]);
    assert!(!window.get_plan_angle_editing());
    assert_eq!(window.get_plan_angle_message(), "");
    assert_eq!(photon(&session), before);

    for (label, tag, typed, written, title) in [
        (
            "Gantry 90.0°",
            GANTRY,
            "45",
            "45",
            "Beam \"STATIC2\" gantry 90° → 45°",
        ),
        (
            "Coll 10.0°",
            COLLIMATOR,
            "100",
            "100",
            "Beam \"STATIC2\" collimator 10° → 100°",
        ),
        (
            "Couch 350.0°",
            COUCH,
            "-5",
            "355",
            "Beam \"STATIC2\" couch 350° → 355°",
        ),
    ] {
        click(&find(window, label));
        assert!(window.get_plan_angle_editing(), "{label}");
        type_text(window, typed);
        press(window, &[SharedString::from(Key::Return)]);
        assert!(!window.get_plan_angle_editing(), "{label}");
        let command = only_command(&session);
        assert_eq!(command.kind, CommandKind::SetAngle);
        assert_eq!(command.description.title, title);
        let changed: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
        assert_eq!(changed, [&at(1, 0, tag)], "{label}");
        let mut expected = before.clone();
        expected
            .set_value(&at(1, 0, tag), written.as_bytes().to_vec())
            .unwrap();
        assert_eq!(photon(&session), expected, "{label}: nothing else changed");
        // The control point that inherits holds no element still.
        assert!(
            sigiledit_model::tags::path::element_at(&photon(&session), &at(1, 1, tag)).is_none()
        );
        assert_eq!(window.get_pending_count(), 1);
        undo(&session, &before);
    }
}
