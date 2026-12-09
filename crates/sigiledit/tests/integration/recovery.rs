// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of requirement 9.7, recovering pending edits: the two
//! `@integration` scenarios of requirement #587, driven through the app's
//! public API on the synthetic patient, headless.
//!
//! A crash is simulated: the session is dropped without discarding or
//! saving, which leaves the recovery file behind as a killed app does, and
//! a new session on the same recovery store is the next start.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::recovery::{self, RecoveryStore};
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::{APP_FOLDER, SharedSettings};
use sigiledit_dicom::ElementPath;
use sigiledit_model::{Command, CommandKind, Edit, FileId, Location, Source};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, SessionSpec};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The synthetic patient in `patient/`, and an app-data folder of its own,
/// in a temporary folder removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-recovery-{test}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dir = fs::canonicalize(dir).unwrap();
        test_corpus::write_files(
            test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
            &dir.join("patient"),
        )
        .unwrap();
        TempDir(dir)
    }

    fn patient(&self) -> PathBuf {
        self.0.join("patient")
    }

    /// The user's local app-data folder for this test.
    fn app_data(&self) -> PathBuf {
        self.0.join("appdata")
    }

    /// The recovery store where the app puts it, with the environment
    /// variables the platform names pointing into this folder.
    fn store(&self) -> RecoveryStore {
        let app_data = self.app_data();
        let home = self.0.clone();
        let var = |name: &str| -> Option<OsString> {
            match name {
                "LOCALAPPDATA" | "XDG_DATA_HOME" => Some(app_data.clone().into()),
                "HOME" => Some(home.clone().into()),
                _ => None,
            }
        };
        let folder = recovery::data_dir(std::env::consts::OS, var).expect("an app-data folder");
        RecoveryStore::new(folder.join(APP_FOLDER).join(recovery::FILE_NAME))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A start of SigilEdit at its minimum window, reading inline, autosaving
/// to `store`.
fn start(store: &RecoveryStore) -> Session {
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
    session.enable_recovery(store.clone());
    session
}

/// (0008,0080) Institution Name, (0010,0010) Patient's Name, (0020,0010)
/// Study ID, (0008,0090) Referring Physician's Name and (0008,0050)
/// Accession Number: five elements every file of the synthetic patient has.
const EDITED: [(u32, &str); 5] = [
    (0x0008_0080, "RECOVERED HOSPITAL"),
    (0x0010_0010, "RECOVERED^NAME"),
    (0x0020_0010, "STUDY9"),
    (0x0008_0090, "REFERRING^DOCTOR"),
    (0x0008_0050, "ACC42"),
];

/// Five pending edits, one command each, across the first files opened.
fn five_edits(session: &Session) {
    let ids: Vec<FileId> = session.workspace().files().iter().map(|f| f.id).collect();
    for (n, (tag, value)) in EDITED.into_iter().enumerate() {
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(ids[n % 3], ElementPath::top(tag), value)],
                Source::User,
            )
            .expect("the edit applies");
    }
}

/// Every file under `dir`, with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    files
}

/// The pending commands with each change's file named by its location, so
/// two sessions' commands compare whatever their file ids.
fn pending(session: &Session) -> Vec<(Command, Vec<Location>)> {
    let workspace = session.workspace();
    workspace
        .pending()
        .iter()
        .map(|command| {
            let locations = command
                .changes
                .iter()
                .map(|change| workspace.get(change.file()).unwrap().location.clone())
                .collect();
            let mut command = command.clone();
            command.changes = command
                .changes
                .iter()
                .map(|change| match change.clone() {
                    sigiledit_model::Change::SetValue {
                        path,
                        old,
                        new,
                        overridden,
                        ..
                    } => sigiledit_model::Change::SetValue {
                        file: FileId(0),
                        path,
                        old,
                        new,
                        overridden,
                    },
                    other => panic!("only values are set here: {other:?}"),
                })
                .collect();
            (command, locations)
        })
        .collect()
}

/// Clicks the *Recover unsaved edits* button labelled `label`.
fn click_recover(session: &Session, label: &str) {
    let window = session.window();
    let card = ElementHandle::find_by_accessible_label(window, "Recover unsaved edits")
        .next()
        .expect("the Recover unsaved edits dialog");
    let (at, size) = (card.absolute_position(), card.size());
    ElementHandle::find_by_accessible_label(window, label)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .find(|e| {
            let p = e.absolute_position();
            p.x >= at.x && p.y >= at.y && p.x <= at.x + size.width && p.y <= at.y + size.height
        })
        .unwrap_or_else(|| panic!("the dialog's {label:?} button"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

// @req-9.7 @integration
// Scenario: Pending edits are recovered after a crash
#[test]
fn pending_edits_are_recovered_after_a_crash() {
    let dir = TempDir::new("crash");
    let store = dir.store();
    let on_disk = snapshot(&dir.patient());

    // Given the synthetic patient is open, and the user has five pending
    // edits.
    let before = {
        let session = start(&store);
        session.open_paths(vec![dir.patient()]);
        five_edits(&session);
        session.autosave_now();
        let before = pending(&session);
        assert_eq!(before.len(), 5);
        // When SigilEdit is killed: nothing is discarded or saved.
        drop(session);
        before
    };
    assert!(store.path().exists());

    // And started again: it offers to restore the five edits.
    let session = start(&store);
    assert!(session.offer_recovery());
    let window = session.window();
    assert!(
        window
            .get_recover_message()
            .contains("5 unsaved edits on 1 patient can be restored"),
        "{}",
        window.get_recover_message()
    );
    let lines: Vec<String> = window
        .get_recover_lines()
        .iter()
        .map(|line| line.to_string())
        .collect();
    let titles: Vec<String> = before
        .iter()
        .map(|(command, _)| {
            format!(
                "{} · {}",
                command.description.title, command.description.place
            )
        })
        .collect();
    assert_eq!(lines, titles);

    // When the user restores them, pending changes holds the same five
    // edits, in the same order.
    click_recover(&session, "Restore edits");
    assert_eq!(pending(&session), before);
    assert_eq!(window.get_pending_count(), 5);

    // No DICOM file was written at any point.
    assert_eq!(snapshot(&dir.patient()), on_disk);
    // They undo like any pending edit.
    while session.undo() {}
    assert!(session.workspace().pending().is_empty());
}

// @req-9.7 @integration
// Scenario: The recovery file stays private and is cleaned up
#[test]
fn the_recovery_file_stays_private_and_is_cleaned_up() {
    let dir = TempDir::new("private");
    let store = dir.store();

    for end in ["save", "discard"] {
        let session = start(&store);
        session.open_paths(vec![dir.patient()]);
        five_edits(&session);

        // Given pending edits have been autosaved.
        i_slint_backend_testing::mock_elapsed_time(recovery_delay());
        slint::platform::update_timers_and_animations();
        // Then the recovery file is in the user's app-data folder.
        assert!(store.path().exists(), "{end}");
        let app_data = if cfg!(target_os = "macos") {
            dir.0.join("Library").join("Application Support")
        } else {
            dir.app_data()
        };
        assert_eq!(
            store.path(),
            app_data.join("SigilEdit").join("recovery.json"),
            "{end}"
        );
        // And readable only by that user.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{end}");
        }

        // When the user saves or discards the edits, the recovery file is
        // deleted.
        match end {
            "save" => session.clear_history(),
            _ => session.discard(),
        }
        assert!(!store.path().exists(), "{end}");
        i_slint_backend_testing::mock_elapsed_time(recovery_delay());
        slint::platform::update_timers_and_animations();
        assert!(!store.path().exists(), "{end}");

        // And the next start offers nothing.
        drop(session);
        let next = start(&store);
        assert!(!next.offer_recovery(), "{end}");
    }
}

// @req-9.7 @integration
// A second copy of SigilEdit started while the first has pending edits
// neither offers them as a crash's nor touches the first copy's file.
#[test]
fn a_second_running_copy_leaves_the_first_copys_edits_alone() {
    let dir = TempDir::new("second-copy");
    let store = dir.store();

    let first = start(&store);
    first.open_paths(vec![dir.patient()]);
    five_edits(&first);
    first.autosave_now();
    let written = fs::read(store.path()).expect("the first copy's recovery file");

    // A second copy on the same store does not claim it.
    let second = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    assert!(!second.enable_recovery(store.clone()));
    // It does not offer the first copy's live edits.
    assert!(!second.offer_recovery());
    // Its own edits, and their undo and discard, leave the file as it is.
    second.open_paths(vec![dir.patient()]);
    five_edits(&second);
    second.autosave_now();
    i_slint_backend_testing::mock_elapsed_time(recovery_delay());
    slint::platform::update_timers_and_animations();
    assert_eq!(fs::read(store.path()).unwrap(), written);
    while second.undo() {}
    assert_eq!(fs::read(store.path()).unwrap(), written);
    second.discard();
    assert_eq!(fs::read(store.path()).unwrap(), written);
    drop(second);

    // When the first copy ends, as in a crash, the next start offers its
    // edits.
    drop(first);
    let next = start(&store);
    assert!(next.offer_recovery());
    assert!(
        next.window()
            .get_recover_message()
            .contains("5 unsaved edits on 1 patient can be restored")
    );
}

/// Long enough for an autosave to be due.
fn recovery_delay() -> std::time::Duration {
    sigiledit::session::AUTOSAVE_DELAY
}
