// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of bulk edit: the `@e2e` scenarios of requirement 4.4
//! (#548), across a selection of files, a series, a study and a patient,
//! and the bulk-edit part of 3.7's "Selected results can be acted on"
//! (#543), driven through the window on a session of two studies of one
//! patient and a second patient, written to a temporary folder, at the
//! minimum window, 1024 × 700.
//!
//! The tests are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored bulk_edit::`.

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
use sigiledit::ui::{AppWindow, TreeRowKind};
use sigiledit_dicom::{DicomFile, ElementPath, Value};
use sigiledit_model::{CommandKind, FileId, PatientKey, PatientTree, build_tree};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use test_corpus::{
    CORPUS_PATIENT, DEFAULT_SEED, INSTITUTION_NAME, PATIENT_ID, PATIENT_NAME, SECOND_PATIENT,
    SessionSpec, patient_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The value every test sets.
const TEST_SITE: &str = "TEST SITE";

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-bulk-{test}-{}", std::process::id()));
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

/// Two studies of the synthetic patient, from two seeds, and a second
/// patient, written under `dir`, and SigilEdit at its minimum window with
/// them open.
fn open(dir: &TempDir) -> Session {
    let spec = SessionSpec::SMALL;
    for (folder, seed, patient) in [
        ("first", DEFAULT_SEED, &CORPUS_PATIENT),
        ("second", DEFAULT_SEED + 1, &CORPUS_PATIENT),
        ("other", DEFAULT_SEED + 2, &SECOND_PATIENT),
    ] {
        test_corpus::write_files(patient_session(seed, &spec, patient), &dir.path(folder)).unwrap();
    }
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
    session.open_paths(vec![
        dir.path("first"),
        dir.path("second"),
        dir.path("other"),
    ]);
    assert_eq!(session.workspace().files().len(), 3 * spec.file_count());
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

/// The synthetic patient's key.
fn corpus_patient() -> PatientKey {
    PatientKey::Patient {
        id: PATIENT_ID.to_owned(),
        issuer: String::new(),
    }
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

/// Clicks the text field labelled `label` and types `text` into it.
fn fill(window: &AppWindow, label: &str, text: &str) {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
        .unwrap_or_else(|| panic!("a field labelled {label:?}"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    type_text(window, text);
}

fn click(window: &AppWindow, label: &str) {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("a button labelled {label:?}"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The text of a shown element labelled `label`.
fn shown_value(window: &AppWindow, label: &str) -> String {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

/// The patient tree's row whose label starts with `label`, after the row
/// at `from`.
fn tree_row(window: &AppWindow, from: usize, kind: TreeRowKind, label: &str) -> i32 {
    window
        .get_tree_rows()
        .iter()
        .skip(from)
        .find(|row| row.kind == kind && row.label.starts_with(label))
        .unwrap_or_else(|| panic!("a {kind:?} row {label:?}"))
        .index
}

/// The synthetic patient's row.
fn patient_row(window: &AppWindow) -> i32 {
    tree_row(window, 0, TreeRowKind::Patient, PATIENT_NAME)
}

/// The synthetic patient's node in `tree`.
fn corpus_node(tree: &PatientTree) -> &sigiledit_model::tree::PatientNode {
    tree.patients
        .iter()
        .find(|p| p.key == corpus_patient())
        .unwrap()
}

/// Institution Name in `file`, as text.
fn institution(file: &DicomFile) -> Option<String> {
    match &file.body.get(INSTITUTION_NAME)?.value {
        Value::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).trim_end().to_owned()),
        _ => None,
    }
}

/// In the element field, `InstitutionName`; in the value field,
/// [`TEST_SITE`]; then Enter.
fn set_institution(window: &AppWindow) {
    assert!(window.get_bulk_open());
    assert!(window.get_bulk_asks_element());
    // The element field has the focus.
    type_text(window, "InstitutionName");
    assert_eq!(
        shown_value(window, "Element chosen"),
        "Institution Name (0008,0080)"
    );
    fill(window, "Value", TEST_SITE);
    press(window, Key::Return);
}

/// Then every file of `scope` has Institution Name [`TEST_SITE`] pending,
/// and no other file changed; and the change is one entry that one Undo
/// (Ctrl+Z) removes from every file. Nothing was written to disk.
fn check_one_entry_that_undoes_together(
    session: &Session,
    dir: &TempDir,
    scope: &BTreeSet<FileId>,
    before: &[DicomFile],
    on_disk: &BTreeSet<(PathBuf, Vec<u8>)>,
) {
    let window = session.window();
    assert!(!window.get_bulk_open());
    let path = ElementPath::top(INSTITUTION_NAME);
    {
        let workspace = session.workspace();
        for (open, original) in workspace.files().iter().zip(before) {
            if scope.contains(&open.id) {
                assert_eq!(
                    institution(&open.file).as_deref(),
                    Some(TEST_SITE),
                    "{}",
                    open.location
                );
                assert!(workspace.is_pending(open.id, &path), "{}", open.location);
            } else {
                assert_eq!(&open.file, original, "{} changed", open.location);
            }
        }
        let pending = workspace.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::BulkEdit);
        assert_eq!(&pending[0].files(), scope);
        assert_eq!(pending[0].description.lines.len(), scope.len());
    }
    assert_eq!(window.get_pending_count(), 1);
    assert_eq!(&dir.snapshot(), on_disk);

    chord(window, &[Key::Control.into(), "z".into()]);
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files(session), before);
    assert_eq!(&dir.snapshot(), on_disk);
}

// @req-4.4 @e2e
// Scenario Outline: Bulk edit applies one change across a scope
// Examples: a selection of files
#[test]
#[ignore = "e2e"]
fn bulk_edit_applies_one_change_across_a_selection_of_files() {
    let dir = TempDir::new("files");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();

    // The user clicks one instance and Ctrl-clicks two more.
    let instances: Vec<i32> = window
        .get_tree_rows()
        .iter()
        .filter(|row| row.kind == TreeRowKind::Instance)
        .map(|row| row.index)
        .collect();
    window.invoke_tree_row_clicked(instances[0]);
    window.invoke_tree_row_ctrl_clicked(instances[3]);
    window.invoke_tree_row_ctrl_clicked(instances[7]);
    let sigiledit_model::Selection::Instances(selected) = session.selection() else {
        panic!("instances are selected");
    };
    assert_eq!(selected.len(), 3);
    assert!(window.get_can_bulk_edit());

    // When the user bulk-edits Institution Name to "TEST SITE" across the
    // selection, with Edit › Bulk Edit Selection….
    window.invoke_bulk_edit_requested();
    slint::platform::update_timers_and_animations();
    assert_eq!(window.get_bulk_title(), "Bulk edit · 3 selected files");
    set_institution(window);

    let scope: BTreeSet<FileId> = selected.into_iter().collect();
    check_one_entry_that_undoes_together(&session, &dir, &scope, &before, &on_disk);
}

// @req-4.4 @e2e
// Scenario Outline: Bulk edit applies one change across a scope
// Examples: a series
#[test]
#[ignore = "e2e"]
fn bulk_edit_applies_one_change_across_a_series() {
    let dir = TempDir::new("series");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();
    let tree = build_tree(&session.workspace());
    let series = &corpus_node(&tree).studies[0]
        .series
        .iter()
        .find(|s| s.name == "CT-Sim")
        .unwrap();
    let scope: BTreeSet<FileId> = series.instances.iter().map(|i| i.id).collect();
    assert_eq!(scope.len(), 3);

    // When the user bulk-edits Institution Name across the series, from
    // the series' context menu in the patient tree.
    let row = tree_row(
        window,
        patient_row(window) as usize,
        TreeRowKind::Series,
        "CT-Sim",
    );
    window.invoke_tree_bulk_edit(row);
    slint::platform::update_timers_and_animations();
    assert_eq!(window.get_bulk_title(), "Bulk edit · CT-Sim · 3 files");
    set_institution(window);

    check_one_entry_that_undoes_together(&session, &dir, &scope, &before, &on_disk);
}

// @req-4.4 @e2e
// Scenario Outline: Bulk edit applies one change across a scope
// Examples: a study
#[test]
#[ignore = "e2e"]
fn bulk_edit_applies_one_change_across_a_study() {
    let dir = TempDir::new("study");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();
    let tree = build_tree(&session.workspace());
    let patient = corpus_node(&tree);
    assert_eq!(patient.studies.len(), 2);
    let study = &patient.studies[0];
    let scope: BTreeSet<FileId> = study
        .series
        .iter()
        .flat_map(|s| s.instances.iter().map(|i| i.id))
        .collect();
    assert_eq!(scope.len(), SessionSpec::SMALL.file_count());

    // When the user bulk-edits Institution Name across the study, from the
    // study's context menu in the patient tree.
    let row = tree_row(window, patient_row(window) as usize, TreeRowKind::Study, "");
    window.invoke_tree_bulk_edit(row);
    slint::platform::update_timers_and_animations();
    assert_eq!(
        window.get_bulk_title(),
        format!("Bulk edit · Study {}", study.name).as_str()
    );
    set_institution(window);

    check_one_entry_that_undoes_together(&session, &dir, &scope, &before, &on_disk);
}

// @req-4.4 @e2e
// Scenario Outline: Bulk edit applies one change across a scope
// Examples: a patient
#[test]
#[ignore = "e2e"]
fn bulk_edit_applies_one_change_across_a_patient() {
    let dir = TempDir::new("patient");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();
    let tree = build_tree(&session.workspace());
    let scope: BTreeSet<FileId> = corpus_node(&tree)
        .studies
        .iter()
        .flat_map(|study| &study.series)
        .flat_map(|s| s.instances.iter().map(|i| i.id))
        .collect();
    assert_eq!(scope.len(), 2 * SessionSpec::SMALL.file_count());

    // When the user bulk-edits Institution Name across the patient, from
    // the patient's context menu in the patient tree. The second patient's
    // files are not in it.
    window.invoke_tree_bulk_edit(patient_row(window));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        window.get_bulk_title(),
        format!("Bulk edit · Patient {PATIENT_NAME}").as_str()
    );
    set_institution(window);

    check_one_entry_that_undoes_together(&session, &dir, &scope, &before, &on_disk);
}

// @req-3.7 @req-4.4 @e2e
// Scenario: Selected results can be acted on (bulk edit)
#[test]
#[ignore = "e2e"]
fn selected_search_results_are_bulk_edited() {
    let dir = TempDir::new("results");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();

    // Given the user has searched every open file and selected two results.
    chord(
        window,
        &[Key::Control.into(), Key::Shift.into(), "f".into()],
    );
    ElementHandle::find_by_accessible_label(window, "Search all open files")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    type_text(window, "InstitutionName");
    press(window, Key::Return);
    let groups: Vec<_> = window.get_find_rows().iter().collect();
    assert_eq!(groups.len(), 1, "one value, SYNTHETIC");
    window.invoke_find_row_caret(0);
    window.invoke_find_row_checked(1);
    window.invoke_find_row_checked(2);
    slint::platform::update_timers_and_animations();
    let results = session.find_results().unwrap();
    let tree = build_tree(&session.workspace());
    let scope: BTreeSet<FileId> = tree
        .series()
        .flat_map(|s| s.instances.iter().map(|i| i.id))
        .take(2)
        .collect();
    assert!(results.matches.iter().all(|m| m.tag == "(0008,0080)"));

    // When the user bulk-edits them with *Edit 1 selected value…*: the
    // dialog asks for the value only.
    assert!(window.get_find_can_edit());
    click(window, "Edit 1 selected value…");
    assert!(window.get_bulk_open());
    assert!(!window.get_bulk_asks_element());
    assert_eq!(window.get_bulk_title(), "Bulk edit · 2 selected elements");
    type_text(window, TEST_SITE);
    assert_eq!(window.get_bulk_primary_text(), "Set 2 values");
    assert_eq!(
        shown_value(window, "Bulk edit preview"),
        format!("Sets 2 values to “{TEST_SITE}” in 2 files")
    );
    click(window, "Set 2 values");

    // Then those elements have the value pending, as one entry that one
    // Undo removes; the view stays on the results.
    assert!(session.main_view_is_find());
    check_one_entry_that_undoes_together(&session, &dir, &scope, &before, &on_disk);
}

// @req-4.4 @e2e: cancelling bulk edit adds no pending change, and nothing
// is written to disk.
#[test]
#[ignore = "e2e"]
fn cancelling_bulk_edit_changes_nothing() {
    let dir = TempDir::new("cancel");
    let session = open(&dir);
    let window = session.window();
    let before = files(&session);
    let on_disk = dir.snapshot();
    window.invoke_tree_bulk_edit(patient_row(window));
    slint::platform::update_timers_and_animations();
    type_text(window, "InstitutionName");
    fill(window, "Value", TEST_SITE);
    assert!(window.get_bulk_can_confirm());
    press(window, Key::Escape);
    assert!(!window.get_bulk_open());
    window.invoke_tree_bulk_edit(patient_row(window));
    slint::platform::update_timers_and_animations();
    type_text(window, "InstitutionName");
    click(window, "Cancel");
    assert!(!window.get_bulk_open());
    assert!(session.workspace().pending().is_empty());
    assert_eq!(window.get_pending_count(), 0);
    assert_eq!(files(&session), before);
    assert_eq!(dir.snapshot(), on_disk);
}
