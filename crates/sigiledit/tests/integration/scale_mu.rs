// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of requirement 5.5, semantic editing: the *the plan's
//! MU* row of its `@integration` scenario "v1 semantic edits are available
//! in the UI" (#556), driven through the window, headless, on the MU
//! session written to a temporary folder.
//!
//! The user scales the photon plan's MU from the plan view's footer; every
//! element that carries that MU, the Beam Meterset of each beam of its
//! Fraction Group, changes as one pending command, nothing else in the plan
//! does, and the command undoes together.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, InspectorView, PlanRowKind};
use sigiledit_dicom::{DicomFile, ElementPath, PathStep};
use sigiledit_model::CommandKind;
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
            "sigiledit-integration-scale-mu-{test}-{}",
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

/// Types `text`, one key at a time, into the field that has the focus.
fn type_text(window: &AppWindow, text: &str) {
    for c in text.chars() {
        let key = SharedString::from(c.to_string());
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
    }
    slint::platform::update_timers_and_animations();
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

/// The Beam Meterset of item `beam` of the first Fraction Group.
fn meterset(beam: usize) -> ElementPath {
    ElementPath::nested(
        vec![
            PathStep {
                sequence: 0x300A_0070,
                item: 0,
            },
            PathStep {
                sequence: 0x300C_0004,
                item: beam,
            },
        ],
        0x300A_0086,
    )
}

/// The beam rows' details: *type · radiation · MU · control points*.
fn beam_details(window: &AppWindow) -> Vec<String> {
    window
        .get_plan_rows()
        .iter()
        .filter(|row| row.kind == PlanRowKind::Beam)
        .map(|row| row.detail.to_string())
        .collect()
}

/// @req-5.5 @req-12.2 @integration
/// Scenario Outline: v1 semantic edits are available in the UI, the row
/// *the plan's MU*. With the synthetic patient open, the user scales the
/// plan's MU in the RT views; every element that carries that MU is updated
/// as one pending command, and the command undoes together.
#[test]
fn the_plans_mu_is_one_pending_command_that_undoes_together() {
    let dir = TempDir::new("plan-mu");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "photon.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Plan);
    let before = photon(&session);
    let details = beam_details(window);

    // When the user scales the plan's MU in the RT views: by 1.1, from the
    // plan view's footer, typed into the dialog.
    click(&find(window, "Scale MU…"));
    assert!(window.get_scale_mu_open());
    type_text(window, "1.1");
    assert!(window.get_scale_mu_can_confirm());
    click(&find(window, "Add to pending changes"));
    assert!(!window.get_scale_mu_open());

    // Then every element that carries that MU is updated as one pending
    // command: both Beam Metersets of the Fraction Group, 250 and 100.
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    let command = &pending[0];
    assert_eq!(command.kind, CommandKind::ScaleMu);
    assert_eq!(command.description.title, "Scale MU ×1.1 of \"PHOTON\"");
    let changed: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
    assert_eq!(changed, [&meterset(0), &meterset(1)]);
    let lines: Vec<(String, String)> = command
        .description
        .lines
        .iter()
        .map(|line| (line.old.clone(), line.new.clone()))
        .collect();
    assert_eq!(
        lines,
        [
            ("250".to_owned(), "275".to_owned()),
            ("100".to_owned(), "110".to_owned())
        ]
    );
    // Nothing else in the plan changed: not a Beam Dose, a weight or a
    // control point.
    let mut expected = before.clone();
    expected.set_value(&meterset(0), b"275".to_vec()).unwrap();
    expected.set_value(&meterset(1), b"110".to_vec()).unwrap();
    assert_eq!(photon(&session), expected);
    // The plan view and pending changes show it at once.
    let after = beam_details(window);
    assert!(after[0].contains("275"), "{after:?}");
    assert!(after[1].contains("110"), "{after:?}");
    assert_eq!(window.get_pending_count(), 1);
    assert_eq!(window.get_pending_totals(), "1 edit · 2 tags");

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
    assert_eq!(beam_details(window), details);
}
