// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of saving in place (requirement 9.1, #582) and of
//! saving clearing the undo history (requirement 4.3, #547), driven
//! through the window, 1025 × 700 (the narrowest with the inspector open;
//! at the minimum, 1024, it folds to its rail), on synthetic
//! sessions written to a temporary folder.
//!
//! - `smoke_save_in_place_writes_safely_and_keeps_a_backup` is the `@smoke`
//!   test of 9.1's "Save in place writes safely and keeps a backup".
//! - The others are `#[ignore = "e2e"]`; run them with
//!   `cargo test -p sigiledit --test e2e -- --include-ignored save::`.

use std::cell::Cell;
use std::collections::BTreeMap;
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
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Source};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-save-{test}-{}", std::process::id()));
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

/// Every file under `dir`, with its bytes.
fn files_under(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            out.insert(path, bytes);
        }
    }
    out
}

/// A session shaped by `spec` written to `dir`, and SigilEdit at its
/// minimum window with it open.
fn open(dir: &TempDir, spec: &SessionSpec) -> Session {
    write_files(session(DEFAULT_SEED, spec), dir.path()).unwrap();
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
    session.open_paths(vec![dir.path().to_path_buf()]);
    assert_eq!(session.workspace().files().len(), spec.file_count());
    session
}

/// The open files, in load order.
fn ids(session: &Session) -> Vec<FileId> {
    session.workspace().files().iter().map(|f| f.id).collect()
}

/// Sets Institution Name in `files` to `value`, as one command.
fn set_institution(session: &Session, files: &[FileId], value: &str) {
    let edits = files
        .iter()
        .map(|&file| Edit::set_value(file, ElementPath::top(INSTITUTION_NAME), value))
        .collect();
    session
        .apply(CommandKind::SetValue, edits, Source::User)
        .expect("the edit applies");
}

/// Presses Control (Cmd on macOS) and `key` together.
fn press_ctrl(window: &AppWindow, key: char) {
    let keys = [
        SharedString::from(Key::Control),
        SharedString::from(key.to_string()),
    ];
    for key in &keys {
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

/// Clicks the button labelled `label`.
fn click(window: &AppWindow, label: &str) {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("a button labelled {label:?}"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The text of the element labelled `label`.
fn shown(window: &AppWindow, label: &str) -> String {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

/// Institution Name of the file at `path`, read whole from disk.
fn institution_on_disk(path: &Path) -> String {
    let file = sigiledit_dicom::parse_bytes(&std::fs::read(path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file");
    match &file.body.get(INSTITUTION_NAME).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
        _ => panic!("a value"),
    }
}

// @req-9.1 @smoke
// Scenario: Save in place writes safely and keeps a backup
//   Given one file has a pending edit and backups are on, as by default
//   When the user saves in place
//   Then the file holds the new value
//   And a backup of the original exists
//   And no temporary file is left behind
#[test]
fn smoke_save_in_place_writes_safely_and_keeps_a_backup() {
    let dir = TempDir::new("smoke");
    let session = open(&dir, &SessionSpec::SMALL);
    let window = session.window();
    let target = dir.path().join("ct").join("ct-001.dcm");
    let original = std::fs::read(&target).unwrap();
    let file = session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location == sigiledit_model::Location::Disk(target.clone()))
        .unwrap()
        .id;
    set_institution(&session, &[file], "SAVED SITE");

    // Ctrl+S opens the dialog, with backups on.
    press_ctrl(window, 's');
    assert!(window.get_save_open());
    assert!(window.get_save_keep_backups());
    assert_eq!(
        shown(window, "Overwrite heading"),
        "Overwrite 1 file in 1 folder"
    );
    click(window, "Overwrite 1 file");
    assert!(!window.get_save_open());

    // The file holds the new value.
    assert_eq!(institution_on_disk(&target), "SAVED SITE");
    // A backup of the original exists, in one dated folder.
    let backups = dir.path().join("ct").join(".sigiledit-backups");
    let dated: Vec<PathBuf> = std::fs::read_dir(&backups)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(dated.len(), 1);
    assert_eq!(
        std::fs::read(dated[0].join("ct-001.dcm")).unwrap(),
        original
    );
    // No temporary file is left behind.
    let temporary: Vec<PathBuf> = files_under(dir.path())
        .into_keys()
        .filter(|path| path.to_string_lossy().ends_with(".sigiledit-tmp"))
        .collect();
    assert!(temporary.is_empty(), "{temporary:?}");
}

// @req-9.1 @e2e
// Scenario: Bulk overwrites are confirmed with a summary
//   Given 200 files have pending edits
//   When the user saves in place
//   Then a summary states how many files will be overwritten before
//   anything is written
#[test]
#[ignore = "e2e"]
fn bulk_overwrites_are_confirmed_with_a_summary() {
    let dir = TempDir::new("bulk");
    let spec = SessionSpec {
        ct_slices: 197,
        cbct_series: 0,
        cbct_slices: 0,
        rtstructs: 1,
        rtplans: 1,
        rtdoses: 1,
        image_size: 16,
    };
    let session = open(&dir, &spec);
    let window = session.window();
    set_institution(&session, &ids(&session), "BULK SITE");
    assert_eq!(session.workspace().pending_files().len(), 200);
    let before = files_under(dir.path());

    press_ctrl(window, 's');
    assert!(window.get_save_open());
    // The summary states how many files in how many folders, by kind and
    // place, before anything is written.
    assert_eq!(
        shown(window, "Overwrite heading"),
        "Overwrite 200 files in 2 folders"
    );
    assert_eq!(
        shown(window, "Overwrite listing"),
        "CT (197) in ct; RTDOSE (1), RTPLAN (1), RTSTRUCT (1) in rt."
    );
    assert_eq!(
        shown(window, "Save summary"),
        "1 edit · 200 tags · 200 files · 1 patient"
    );
    assert_eq!(window.get_save_primary_text(), "Overwrite 200 files");
    assert_eq!(files_under(dir.path()), before, "nothing written yet");

    // Cancel writes nothing.
    click(window, "Cancel");
    assert!(!window.get_save_open());
    assert_eq!(files_under(dir.path()), before);
    assert_eq!(session.workspace().pending().len(), 1);
}

// @req-4.3 @e2e
// Scenario: Saving clears the undo history
//   Given the user has made edits
//   When the user saves
//   Then Undo is disabled
//   And the save dialog said beforehand that a save cannot be undone and
//   that the backup is the way back
#[test]
#[ignore = "e2e"]
fn saving_clears_the_undo_history() {
    let dir = TempDir::new("undo");
    let session = open(&dir, &SessionSpec::SMALL);
    let window = session.window();
    let files = ids(&session);
    set_institution(&session, &files[..2], "FIRST");
    set_institution(&session, &files[2..3], "SECOND");
    assert!(window.get_can_undo());
    // Something to redo, too.
    press_ctrl(window, 'z');
    set_institution(&session, &files[2..3], "SECOND");
    press_ctrl(window, 'z');
    assert!(window.get_can_redo());

    click(window, "Review & save…");
    assert!(window.get_save_open());
    // Beforehand, the dialog says a save can't be undone and the backup is
    // the way back.
    assert_eq!(
        shown(window, "Undo note"),
        "Saving clears the undo history and can\u{2019}t be undone. Originals go to the backup folder first."
    );
    click(window, "Overwrite 2 files");
    assert!(!window.get_save_open());

    // Undo and Redo are disabled, and nothing is pending.
    assert!(!window.get_can_undo());
    assert!(!window.get_can_redo());
    assert!(!session.undo());
    assert!(exists(window, "No pending changes"));
    assert!(!window.get_can_save());
    // Every view shows the saved values with no pending mark.
    assert!(
        window
            .get_tree_rows()
            .iter()
            .all(|row| row.dot != sigiledit::ui::TreeDot::Pending)
    );
    assert!(window.get_tag_rows().iter().all(|row| !row.pending));
    for &file in &files[..2] {
        let open = session.workspace().get(file).unwrap().clone();
        let sigiledit_model::Location::Disk(path) = &open.location else {
            panic!("a disk file");
        };
        assert_eq!(institution_on_disk(path), "FIRST");
    }
}
