// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of find and replace: the `@e2e` scenario of requirement
//! 4.5 (#549), driven through the window with Edit › Find and Replace…
//! (Ctrl+H) on the replace session written to a temporary folder, at the
//! minimum window, 1024 × 700.
//!
//! The tests are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored find_replace::`.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use sigiledit_dicom::{DataSet, DicomFile, Value};
use sigiledit_model::CommandKind;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use test_corpus::{DEFAULT_SEED, REPLACE_OLD, replace_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// What the scenario replaces [`REPLACE_OLD`] with.
const REPLACE_NEW: &str = "PTV_NEW";

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-replace-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        fn walk(dir: &std::path::Path, out: &mut BTreeSet<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The replace session, written under `dir`, and SigilEdit at its minimum
/// window with it open.
fn open(dir: &TempDir) -> Session {
    test_corpus::write_files(replace_session(DEFAULT_SEED), &dir.path("patient")).unwrap();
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
    session.open_paths(vec![dir.path("patient")]);
    session
}

fn files(session: &Session) -> Vec<DicomFile> {
    session
        .workspace()
        .files()
        .iter()
        .map(|f| f.file.clone())
        .collect()
}

/// Presses `keys` together, then releases them.
fn chord(window: &AppWindow, keys: &[SharedString]) {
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

fn press(window: &AppWindow, key: impl Into<SharedString>) {
    chord(window, &[key.into()]);
}

/// Types `text` into the focused field, one key at a time.
fn type_text(window: &AppWindow, text: &str) {
    for c in text.chars() {
        press(window, c.to_string());
    }
}

fn element(window: &AppWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("a {role:?} labelled {label:?}"))
}

fn click(window: &AppWindow, label: &str) {
    element(window, label, AccessibleRole::Button).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The preview line's text.
fn preview(window: &AppWindow) -> String {
    ElementHandle::find_by_accessible_label(window, "Replace preview")
        .next()
        .expect("the preview")
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

/// Every text value at any depth of `data_set` that holds `text`.
fn holding(data_set: &DataSet, text: &str, out: &mut Vec<String>) {
    for element in &data_set.elements {
        match &element.value {
            Value::Sequence(sequence) => {
                for item in &sequence.items {
                    holding(&item.data_set, text, out);
                }
            }
            Value::Bytes(bytes) => {
                let value = String::from_utf8_lossy(bytes).trim_end().to_owned();
                if value.contains(text) {
                    out.push(value);
                }
            }
            _ => {}
        }
    }
}

/// For each open file, its values that hold `text`.
fn values_holding(session: &Session, text: &str) -> Vec<Vec<String>> {
    session
        .workspace()
        .files()
        .iter()
        .map(|open| {
            let mut out = Vec::new();
            holding(&open.file.body, text, &mut out);
            out
        })
        .collect()
}

// @req-4.5 @e2e
// Scenario: Find and replace previews its changes
#[test]
#[ignore = "e2e"]
fn find_and_replace_previews_its_changes() {
    let dir = TempDir::new("preview");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();
    let old = values_holding(&session, REPLACE_OLD);
    let holders = old.iter().filter(|values| !values.is_empty()).count();
    let count: usize = old.iter().map(Vec::len).sum();
    assert_eq!((count, holders), (4, 4), "{old:?}");

    // When the user replaces "PTV_OLD" with "PTV_NEW" in all files, with
    // Edit › Find and Replace… (Ctrl+H).
    chord(window, &[Key::Control.into(), "h".into()]);
    assert!(window.get_replace_open());
    // The Find field has the focus.
    type_text(window, REPLACE_OLD);
    element(window, "Replace with", AccessibleRole::TextInput)
        .mock_single_click(PointerEventButton::Left);
    type_text(window, REPLACE_NEW);
    assert!(
        !window.get_replace_can_confirm(),
        "no replace before a preview"
    );
    press(window, Key::Return);

    // Then a preview shows how many values in how many files will change,
    // and nothing has changed yet.
    assert_eq!(preview(window), "4 values in 4 files will change");
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files(&session), before);

    // And after confirming, those values are pending as one entry.
    click(window, "Replace 4 values");
    assert!(!window.get_replace_open());
    {
        let workspace = session.workspace();
        let pending = workspace.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::FindReplace);
        assert_eq!(pending[0].description.title, "Replace in 4 values");
        assert_eq!(pending[0].files().len(), 4);
        assert_eq!(pending[0].description.lines.len(), 4);
    }
    assert_eq!(window.get_pending_count(), 1);
    assert!(
        values_holding(&session, REPLACE_OLD)
            .iter()
            .all(Vec::is_empty)
    );
    let new = values_holding(&session, REPLACE_NEW);
    for (old, new) in old.iter().zip(&new) {
        let expected: Vec<String> = old
            .iter()
            .map(|value| value.replace(REPLACE_OLD, REPLACE_NEW))
            .collect();
        assert_eq!(new, &expected);
    }
    assert_eq!(dir.snapshot(), on_disk, "nothing written before Save");

    // One Undo removes it from every file.
    chord(window, &[Key::Control.into(), "z".into()]);
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files(&session), before);
}

// @req-4.5 @e2e: a change after the preview needs a new one; cancelling
// adds no pending change, and nothing is written to disk.
#[test]
#[ignore = "e2e"]
fn a_change_needs_a_new_preview_and_cancelling_changes_nothing() {
    let dir = TempDir::new("cancel");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();
    chord(window, &[Key::Control.into(), "h".into()]);
    type_text(window, REPLACE_OLD);
    click(window, "Preview");
    assert!(window.get_replace_can_confirm());
    // Match case changes the query: the preview is gone. The dialog's
    // toggle comes after the Find in all files view's, which is hidden.
    ElementHandle::find_by_accessible_label(window, "Match case")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .last()
        .expect("the dialog's Match case")
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert!(window.get_replace_match_case());
    assert!(!window.get_replace_can_confirm());
    click(window, "Preview");
    assert_eq!(preview(window), "4 values in 4 files will change");
    click(window, "Cancel");
    assert!(!window.get_replace_open());
    chord(window, &[Key::Control.into(), "h".into()]);
    type_text(window, REPLACE_OLD);
    press(window, Key::Return);
    press(window, Key::Escape);
    assert!(!window.get_replace_open());
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files(&session), before);
    assert_eq!(dir.snapshot(), on_disk);
}
