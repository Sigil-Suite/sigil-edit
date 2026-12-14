// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of requirement 5.5, semantic editing: the *the
//! isocenter* row of its `@integration` scenario "v1 semantic edits are
//! available in the UI" (#556), driven through the window, headless, on the
//! MU session written to a temporary folder.
//!
//! The user shifts the photon plan's isocenter from the plan view's footer;
//! every element that carries it, the Isocenter Position (300A,012C) each
//! beam's first control point holds, changes as one pending command,
//! nothing else in the plan or on disk does, and the command undoes
//! together.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, InspectorView};
use sigiledit_dicom::{DicomFile, ElementPath, PathStep};
use sigiledit_model::{CommandKind, Source, X_LABEL, Y_LABEL, Z_LABEL};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{DEFAULT_SEED, mu_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The MU session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-shift-isocenter-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(mu_session(DEFAULT_SEED), &dir).unwrap();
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

/// The Isocenter Position of the first control point of item `beam` of
/// the Beam Sequence.
fn isocenter(beam: usize) -> ElementPath {
    ElementPath::nested(
        vec![
            PathStep {
                sequence: 0x300A_00B0,
                item: beam,
            },
            PathStep {
                sequence: 0x300A_0111,
                item: 0,
            },
        ],
        0x300A_012C,
    )
}

/// @req-5.5 @req-12.2 @integration
/// Scenario Outline: v1 semantic edits are available in the UI, the row
/// *the isocenter*. With the synthetic patient open, the user shifts the
/// isocenter in the RT views; every element that carries it is updated as
/// one pending command, and the command undoes together.
#[test]
fn the_isocenter_is_one_pending_command_that_undoes_together() {
    let dir = TempDir::new("isocenter");
    let session = open(&dir);
    let window = session.window();
    let on_disk = std::fs::read(dir.0.join("plans").join("photon.dcm")).unwrap();
    select_instance(window, "photon.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Plan);
    let before = photon(&session);

    // When the user shifts the isocenter in the RT views: by (10, −5, 20)
    // mm, from the plan view's footer.
    click(&find(window, "Shift isocenter…"));
    assert!(window.get_shift_isocenter_open());
    for label in [X_LABEL, Y_LABEL, Z_LABEL] {
        find(window, label);
    }
    assert_eq!(
        window.get_shift_isocenter_context(),
        "RTPLAN · PHOTON · applies to beams 1, 2 and 3 · DICOM patient coordinates"
    );
    for (axis, text) in [(0, "10"), (1, "-5"), (2, "20")] {
        window.invoke_shift_isocenter_edited(axis, text.into());
    }
    slint::platform::update_timers_and_animations();
    assert!(window.get_shift_isocenter_can_confirm());
    let preview: Vec<SharedString> = window.get_shift_isocenter_preview().iter().collect();
    assert_eq!(preview, ["(0.0, 0.0, 0.0) → (10.0, −5.0, 20.0) mm"]);
    click(&find(window, "Add to pending changes"));
    assert!(!window.get_shift_isocenter_open());

    // Then every element that carries the isocenter is updated as one
    // pending command: the first control point of each of the three beams.
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    let command = &pending[0];
    assert_eq!(command.kind, CommandKind::ShiftIsocenter);
    assert_eq!(command.source, Source::User);
    assert_eq!(
        command.description.title,
        "Shift isocenter by (10, −5, 20) mm of \"PHOTON\""
    );
    assert!(!command.patients.is_empty(), "labelled with its patient");
    let changed: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
    assert_eq!(changed, [&isocenter(0), &isocenter(1), &isocenter(2)]);
    let lines: Vec<(String, String)> = command
        .description
        .lines
        .iter()
        .map(|line| (line.old.clone(), line.new.clone()))
        .collect();
    let line = ("0\\0\\0".to_owned(), "10\\-5\\20".to_owned());
    assert_eq!(lines, [line.clone(), line.clone(), line]);
    // Nothing else in the plan changed.
    let mut expected = before.clone();
    for beam in 0..3 {
        expected
            .set_value(&isocenter(beam), b"10\\-5\\20".to_vec())
            .unwrap();
    }
    assert_eq!(photon(&session), expected);
    // Pending changes shows it at once, and nothing is written to disk.
    assert_eq!(window.get_pending_count(), 1);
    assert_eq!(window.get_pending_totals(), "1 edit · 3 tags");
    assert_eq!(
        std::fs::read(dir.0.join("plans").join("photon.dcm")).unwrap(),
        on_disk
    );

    // And the command undoes together, by Edit › Undo.
    let control = SharedString::from(Key::Control);
    for event in [
        WindowEvent::KeyPressed {
            text: control.clone(),
        },
        WindowEvent::KeyPressed { text: "z".into() },
        WindowEvent::KeyReleased { text: "z".into() },
        WindowEvent::KeyReleased { text: control },
    ] {
        window.window().dispatch_event(event);
    }
    slint::platform::update_timers_and_animations();
    assert!(session.workspace().pending().is_empty());
    assert_eq!(photon(&session), before);
    assert_eq!(
        std::fs::read(dir.0.join("plans").join("photon.dcm")).unwrap(),
        on_disk
    );
}
