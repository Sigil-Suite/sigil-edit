// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of requirement 5.7, the stale-dose warning: its `@e2e`
//! scenario "A plan edit flags its doses as stale" (#558), on the MU
//! session written to a temporary folder. It holds an RT Dose of the photon
//! plan and one of the electron plan.
//!
//! The test is `#[ignore = "e2e"]`; run it with
//! `cargo test -p sigiledit --test e2e -- --include-ignored stale_dose::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, InspectorView};
use sigiledit_dicom::DicomFile;
use sigiledit_model::{CommandKind, FileId};
use slint::platform::{PointerEventButton, WindowEvent};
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
            "sigiledit-e2e-stale-dose-{test}-{}",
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

/// The open file named `name`, and the file as the workspace holds it.
fn file(session: &Session, name: &str) -> (FileId, DicomFile) {
    let workspace = session.workspace();
    let open = workspace
        .files()
        .iter()
        .find(|open| open.location.file_name() == name)
        .unwrap_or_else(|| panic!("{name} is open"));
    (open.id, open.file.clone())
}

fn strings(model: slint::ModelRc<SharedString>) -> Vec<String> {
    model.iter().map(|line| line.to_string()).collect()
}

const NOTE: &str = "RTDOSE “Plan dose” no longer matches the edited plan. It is not recalculated.";

/// @req-5.7 @e2e
/// Scenario: A plan edit flags its doses as stale. With the synthetic
/// patient open, and an RTDOSE referencing the plan, the user scales the
/// plan's MU; pending changes flags that RTDOSE as no longer matching the
/// plan, the save dialog repeats the flag, and no element of the RTDOSE is
/// changed.
#[test]
#[ignore = "e2e"]
fn e2e_a_plan_edit_flags_its_doses_as_stale() {
    let dir = TempDir::new("scenario");
    let session = open(&dir);
    let window = session.window();

    // Given an RTDOSE references the plan.
    select_instance(window, "photon-dose.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Dose);
    assert!(
        window
            .get_dose_fields()
            .iter()
            .any(|field| field.label == "Referenced plan" && field.value == "PHOTON · found")
    );
    // It matches its plan: no banner, and nothing flagged.
    assert!(strings(window.get_dose_banner()).is_empty());
    assert!(!exists(window, "Stale dose"));
    assert!(strings(window.get_pending_stale()).is_empty());
    let (dose, dose_before) = file(&session, "photon-dose.dcm");
    let (_, other_before) = file(&session, "electron-dose.dcm");
    let on_disk = std::fs::read(dir.0.join("plans").join("photon-dose.dcm")).unwrap();

    // When the user scales the plan's MU.
    select_instance(window, "photon.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Plan);
    click(&find(window, "Scale MU…"));
    click(&find(window, "To a total MU"));
    type_text(window, "700");
    assert_eq!(window.get_scale_mu_result_total(), "New total: 700 MU");
    click(&find(window, "Add to pending changes"));
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, CommandKind::ScaleMu);

    // Then pending changes flags that RTDOSE as no longer matching the plan,
    // and only it: the electron plan's dose is not flagged.
    assert_eq!(strings(window.get_pending_stale()), [NOTE]);
    assert!(exists(window, NOTE));
    // The dose view says so too, in its banner.
    select_instance(window, "photon-dose.dcm, 1 of 1");
    let banner = "This dose no longer matches plan \"PHOTON\": its MU has pending edits. \
                  It is not recalculated.";
    assert_eq!(strings(window.get_dose_banner()), [banner]);
    assert!(exists(window, banner));
    select_instance(window, "electron-dose.dcm, 1 of 1");
    assert!(strings(window.get_dose_banner()).is_empty());

    // And the save dialog repeats the flag: the *stale dose* tile and its
    // note, and the save is not blocked. *Review & save…* stays below the
    // pending cards and the stale-dose strip, in the 1025 × 700 window,
    // and opens it.
    let review = find(window, "Review & save…");
    let (at, size) = (review.absolute_position(), review.size());
    assert!(
        size.height > 0.0 && at.y >= 0.0 && at.y + size.height <= 700.5,
        "Review & save… at {at:?}, {size:?}"
    );
    click(&review);
    assert!(window.get_save_open());
    assert_eq!(window.get_save_stale_count(), 1);
    assert_eq!(strings(window.get_save_stale_notes()), [NOTE]);
    assert_eq!(window.get_save_files_written(), 1);
    assert!(window.get_save_can_confirm());
    window.set_save_open(false);

    // And no element of the RTDOSE is changed, in memory or on disk.
    assert_eq!(file(&session, "photon-dose.dcm").1, dose_before);
    assert_eq!(file(&session, "electron-dose.dcm").1, other_before);
    assert!(!session.workspace().pending_files().contains(&dose));
    assert!(pending[0].files().iter().all(|id| *id != dose));
    assert_eq!(
        std::fs::read(dir.0.join("plans").join("photon-dose.dcm")).unwrap(),
        on_disk
    );

    // Undone, the flag is gone everywhere; redone, it is back.
    assert!(session.undo());
    assert!(strings(window.get_pending_stale()).is_empty());
    assert!(session.redo());
    assert_eq!(strings(window.get_pending_stale()), [NOTE]);
}
