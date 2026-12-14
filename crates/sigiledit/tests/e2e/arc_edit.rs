// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of requirement 5.9, gantry edits on arc beams: its
//! `@e2e` scenario "A gantry edit on an arc asks how to apply it" (#560),
//! on the plans session written to a temporary folder. Its photon plan's
//! arc `ARC1` runs clockwise from 181° to 179° over 180 control points.
//!
//! The test is `#[ignore = "e2e"]`; run it with
//! `cargo test -p sigiledit --test e2e -- --include-ignored arc_edit::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, InspectorView};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{ARC_CONTROL_POINTS, DEFAULT_SEED, plans_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The plans session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-arc-edit-{test}-{}",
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

fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn scroll_over(window: &AppWindow, element: &ElementHandle, dy: f32) {
    let (at, size) = (element.absolute_position(), element.size());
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
        scroll_over(window, &tree, -84.0);
    }
    panic!("no patient tree row {label:?}");
}

/// The radio choices of the arc dialog, in order, each with whether it is
/// chosen.
fn choices(window: &AppWindow) -> Vec<(String, bool)> {
    let dialog = find(window, "Gantry edit on an arc");
    dialog
        .query_descendants()
        .find_all()
        .into_iter()
        .filter(|e| e.accessible_role() == Some(AccessibleRole::RadioButton))
        .map(|e| {
            (
                e.accessible_label().unwrap_or_default().to_string(),
                e.accessible_checked().unwrap_or(false),
            )
        })
        .collect()
}

/// @req-5.9 @e2e
/// Scenario: A gantry edit on an arc asks how to apply it. Given an arc
/// beam from 181 to 179 degrees clockwise, when the user changes its gantry
/// angle, then the dialog offers rotate the whole arc, move only the start,
/// and move only the stop, and rotate the whole arc is selected by default.
#[test]
#[ignore = "e2e"]
fn e2e_a_gantry_edit_on_an_arc_asks_how_to_apply_it() {
    let dir = TempDir::new("asks");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "photon.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Plan);

    // Given an arc beam from 181 to 179 degrees clockwise.
    let beam = window.get_plan_rows().row_data(0).unwrap();
    assert_eq!(beam.title, "1 · ARC1");
    window.invoke_plan_row_toggled(0);
    slint::platform::update_timers_and_animations();
    let rows: Vec<_> = window.get_plan_rows().iter().collect();
    assert_eq!(rows.len(), 3 + ARC_CONTROL_POINTS);
    assert_eq!(rows[1].gantry, "181.0°");
    assert_eq!(rows[ARC_CONTROL_POINTS].gantry, "179.0°");

    // When the user changes its gantry angle: a click on the first control
    // point's gantry.
    click(&find(window, "Gantry 181.0°"));

    // Then the dialog offers the three choices, rotate the whole arc
    // chosen.
    assert!(window.get_arc_edit_open());
    assert_eq!(window.get_arc_edit_title(), "Gantry · Beam “ARC1”");
    assert!(exists(
        window,
        &format!("181° to 179°, clockwise · {ARC_CONTROL_POINTS} control points")
    ));
    assert_eq!(
        choices(window),
        [
            ("Rotate the whole arc".to_owned(), true),
            ("Move only the start".to_owned(), false),
            ("Move only the stop".to_owned(), false),
        ]
    );
    // One primary button, last; nothing to add until a change is typed.
    let cancel = find(window, "Cancel");
    let add = find(window, "Add to pending changes");
    assert!(add.absolute_position().x > cancel.absolute_position().x);
    assert_eq!(add.accessible_enabled(), Some(false));

    // Cancelling changes nothing and adds no pending command.
    click(&cancel);
    assert!(!window.get_arc_edit_open());
    assert!(session.workspace().pending().is_empty());
    assert_eq!(window.get_pending_count(), 0);
}
