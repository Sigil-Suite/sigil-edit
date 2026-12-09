// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the per-save UID choice (requirement 6.2, #563),
//! driven through the window at the minimum window, 1024 × 700, on the
//! synthetic patient written to a temporary folder: the two rows of the
//! `@e2e` scenario "The save dialog offers a UID choice". Both are
//! `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored uid_choice::`.
//! Their integration twin, on the save engine alone, is
//! `tests/integration/uid_choice.rs` in `sigiledit-save`.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::{
    CommandKind, Edit, ElementPath, Location, ReferenceGraph, Source, TargetKind, scan_references,
};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;

/// The two radio buttons of the *UIDs* group.
const KEEP: &str = "Keep existing UIDs (default)";
const NEW: &str = "New SOP Instance UIDs for edited files, references in loaded files updated";

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-uid-choice-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The synthetic patient written to `dir`, and SigilEdit at its minimum
/// window with it open.
fn open(dir: &TempDir) -> Session {
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), dir.path()).unwrap();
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
        .set_size(LogicalSize::new(1024.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.path().to_path_buf()]);
    session
}

/// The element labelled `label` with `role`.
fn find(window: &AppWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("a {role:?} labelled {label:?}"))
}

/// Chooses the *UIDs* radio button labelled `label`, as assistive
/// technology does: the dialog's body may have it scrolled out of view.
fn choose(window: &AppWindow, label: &str) {
    find(window, label, AccessibleRole::RadioButton).invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
}

fn chosen(window: &AppWindow, label: &str) -> bool {
    find(window, label, AccessibleRole::RadioButton).accessible_checked() == Some(true)
}

/// Clicks the button labelled `label`.
fn click(window: &AppWindow, label: &str) {
    find(window, label, AccessibleRole::Button).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The SOP Instance UID of the file at `path`, read whole from disk.
fn sop_on_disk(path: &Path) -> String {
    let file = sigiledit_dicom::parse_bytes(&std::fs::read(path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file");
    match &file.body.get(SOP_INSTANCE_UID).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes)
            .trim_end_matches(['\0', ' '])
            .to_owned(),
        _ => panic!("a value"),
    }
}

/// Given the synthetic patient is open and one file has a pending edit,
/// the user saves in place choosing `label`. Returns the edited file's
/// SOP Instance UID before and after, and the session.
fn save_choosing(test: &str, label: &str) -> (String, String, Session, TempDir) {
    let dir = TempDir::new(test);
    let session = open(&dir);
    let window = session.window();
    let target = dir.path().join("ct").join("ct-001.dcm");
    let file = session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location == Location::Disk(target.clone()))
        .unwrap()
        .id;
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                file,
                ElementPath::top(INSTITUTION_NAME),
                "EDITED",
            )],
            Source::User,
        )
        .expect("the edit applies");
    let before = sop_on_disk(&target);

    assert!(session.open_save_dialog());
    assert!(chosen(window, KEEP), "Keep is chosen when the dialog opens");
    assert!(!chosen(window, NEW));
    choose(window, label);
    assert!(chosen(window, label));
    let primary = window.get_save_primary_text().to_string();
    click(window, &primary);
    assert!(!window.get_save_open(), "{}", window.get_save_error());
    let after = sop_on_disk(&target);
    (before, after, session, dir)
}

// @req-6.2 @e2e
// Scenario Outline: The save dialog offers a UID choice
//   Examples: Keep UIDs → unchanged
#[test]
#[ignore = "e2e"]
fn keeping_uids_leaves_the_edited_files_uid_unchanged() {
    let (before, after, session, _dir) = save_choosing("keep", KEEP);
    assert_eq!(after, before);
    assert_eq!(
        ReferenceGraph::build(&session.workspace()).broken_count(),
        0
    );
}

// @req-6.2 @e2e
// Scenario Outline: The save dialog offers a UID choice
//   Examples: Assign new SOP Instance UIDs → new, with references in loaded
//   files updated
#[test]
#[ignore = "e2e"]
fn new_uids_give_the_edited_file_a_new_uid_with_references_updated() {
    let (before, after, session, _dir) = save_choosing("new", NEW);
    assert_ne!(after, before);
    let workspace = session.workspace();
    assert!(
        scan_references(&workspace, TargetKind::SopInstance, &before, None)
            .hits
            .is_empty(),
        "no reference is left to the old UID"
    );
    assert!(
        !scan_references(&workspace, TargetKind::SopInstance, &after, None)
            .hits
            .is_empty(),
        "the references hold the new UID"
    );
    assert_eq!(ReferenceGraph::build(&workspace).broken_count(), 0);
}
