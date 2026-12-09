// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of Merge patients, Split patient and Move files to
//! patient: the `@e2e` scenario outline of requirement 2.4 (#533),
//! "Changing which patient a file belongs to is an explicit previewed
//! command", one test per command, driven through the window on two
//! patients written to a temporary folder, at the minimum window, 1024 ×
//! 700.
//!
//! The tests are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored patient_commands::`.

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
use sigiledit::ui::{AppWindow, TreeDot, TreeRowKind};
use sigiledit_dicom::DicomFile;
use sigiledit_model::{CommandKind, PatientKey, build_tree};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use test_corpus::{
    CORPUS_PATIENT, DEFAULT_SEED, PATIENT_ID, PATIENT_NAME, SECOND_PATIENT, SessionSpec,
    patient_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-patients-{test}-{}",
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

/// Given two patients are open: the synthetic patient and a second one,
/// written under `dir`, and SigilEdit at its minimum window with them open.
fn open(dir: &TempDir) -> Session {
    let spec = SessionSpec::SMALL;
    for (folder, seed, patient) in [
        ("first", DEFAULT_SEED, &CORPUS_PATIENT),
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
    session.open_paths(vec![dir.path("first"), dir.path("other")]);
    assert_eq!(session.workspace().files().len(), 2 * spec.file_count());
    assert_eq!(patient_rows(session.window()), two_patients());
    session
}

/// The open files and the folder on disk before the command.
struct Before {
    files: Vec<DicomFile>,
    on_disk: BTreeSet<(PathBuf, Vec<u8>)>,
}

impl Before {
    fn take(session: &Session, dir: &TempDir) -> Self {
        Before {
            files: files(session),
            on_disk: dir.snapshot(),
        }
    }
}

fn files(session: &Session) -> Vec<DicomFile> {
    session
        .workspace()
        .files()
        .iter()
        .map(|f| f.file.clone())
        .collect()
}

fn key(id: &str) -> PatientKey {
    PatientKey::Patient {
        id: id.to_owned(),
        issuer: String::new(),
    }
}

/// The two patients' tree rows: name, and Patient ID at the right.
fn two_patients() -> Vec<(String, String)> {
    vec![
        (PATIENT_NAME.to_owned(), PATIENT_ID.to_owned()),
        (SECOND_PATIENT.name.to_owned(), "SYN-CORPUS-0002".to_owned()),
    ]
}

/// The patient rows of the tree: name, and the text at the right.
fn patient_rows(window: &AppWindow) -> Vec<(String, String)> {
    window
        .get_tree_rows()
        .iter()
        .filter(|row| row.kind == TreeRowKind::Patient)
        .map(|row| (row.label.to_string(), row.right.to_string()))
        .collect()
}

/// The index of the first row of `kind` whose label starts with `label`.
fn tree_row(window: &AppWindow, kind: TreeRowKind, label: &str) -> i32 {
    window
        .get_tree_rows()
        .iter()
        .find(|row| row.kind == kind && row.label.starts_with(label))
        .unwrap_or_else(|| panic!("a {kind:?} row {label:?}"))
        .index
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

/// Clicks the text field labelled `label` and types `text` into it.
fn fill(window: &AppWindow, label: &str, text: &str) {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
        .unwrap_or_else(|| panic!("a field labelled {label:?}"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    for c in text.chars() {
        chord(window, &[c.to_string().into()]);
    }
}

fn click(window: &AppWindow, label: &str) {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("a button labelled {label:?}"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The rows the dialog's preview shows.
fn preview_rows(window: &AppWindow) -> Vec<String> {
    assert!(
        ElementHandle::find_by_accessible_label(window, "Patient preview")
            .next()
            .is_some(),
        "the preview shows"
    );
    window
        .get_patient_preview()
        .iter()
        .map(|row| {
            let text = row.text.to_string();
            assert!(
                ElementHandle::find_by_accessible_label(window, &text)
                    .any(|e| e.accessible_role() == Some(AccessibleRole::ListItem)),
                "{text:?} is shown"
            );
            text
        })
        .collect()
}

/// Then, after confirming: the change is one pending entry labelled with
/// both patients, every element it changed was in the preview, a series
/// dot is pending, and the tree shows `regrouped`. One Undo (Ctrl+Z)
/// restores the earlier grouping and the files. Nothing was written to
/// disk.
fn check_regrouped_pending_and_undone(
    session: &Session,
    dir: &TempDir,
    kind: CommandKind,
    preview: &[String],
    patients: BTreeSet<PatientKey>,
    regrouped: Vec<(String, String)>,
    before: &Before,
) {
    let window = session.window();
    assert!(!window.get_patient_dialog_open());
    assert_eq!(patient_rows(window), regrouped);
    assert_eq!(window.get_pending_count(), 1);
    assert!(
        window
            .get_tree_rows()
            .iter()
            .any(|row| row.kind == TreeRowKind::Series && row.dot == TreeDot::Pending),
        "a series is marked pending"
    );
    {
        let workspace = session.workspace();
        let pending = workspace.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, kind);
        assert_eq!(pending[0].patients, patients);
        // Each line reads *file · Element: old → new*; the preview listed
        // it, folded with others of its source patient.
        for line in &pending[0].description.lines {
            let change = line.text.split_once(" · ").map_or(&*line.text, |(_, c)| c);
            assert!(
                preview.iter().any(|row| row.starts_with(change)),
                "{change:?} is not in the preview {preview:?}"
            );
        }
    }
    assert_eq!(dir.snapshot(), before.on_disk);

    chord(window, &[Key::Control.into(), "z".into()]);
    assert!(session.workspace().pending().is_empty());
    assert_eq!(patient_rows(window), two_patients());
    assert_eq!(files(session), before.files);
    assert_eq!(dir.snapshot(), before.on_disk);
}

// @req-2.4 @e2e
// Scenario Outline: Changing which patient a file belongs to is an explicit
// previewed command
// Examples: Merge patients
#[test]
#[ignore = "e2e"]
fn merge_patients_is_an_explicit_previewed_command() {
    let dir = TempDir::new("merge");
    let session = open(&dir);
    let window = session.window();
    let before = Before::take(&session, &dir);

    // When the user runs Tools › Merge Patients….
    assert!(window.get_can_merge_patients());
    window.invoke_merge_patients_requested();
    slint::platform::update_timers_and_animations();
    assert!(window.get_patient_dialog_open());
    let rows: Vec<(String, String, String)> = window
        .get_patient_rows()
        .iter()
        .map(|r| (r.name.to_string(), r.id.to_string(), r.files.to_string()))
        .collect();
    assert_eq!(
        rows,
        [
            (PATIENT_NAME.into(), PATIENT_ID.into(), "10 files".into()),
            (
                SECOND_PATIENT.name.into(),
                "SYN-CORPUS-0002".into(),
                "10 files".into()
            ),
        ]
    );

    // Then a preview lists every element that will change.
    let preview = preview_rows(window);
    assert_eq!(
        preview,
        [
            "SYNTHETIC^SECOND · SYN-CORPUS-0002 · 10 files",
            "Patient's Name: SYNTHETIC^SECOND → SYNTHETIC^CORPUS",
            "Patient ID: SYN-CORPUS-0002 → SYN-CORPUS-0001",
        ]
    );
    assert_eq!(
        window.get_patient_summary(),
        "Keep the checked identity. 10 files get Patient ID, Issuer, Name and Birth Date \
         from it. Undoes as one step."
    );

    // And after confirming, the tree regroups at once, marked pending; and
    // undo restores the earlier grouping.
    click(window, "Merge into SYN-CORPUS-0001");
    check_regrouped_pending_and_undone(
        &session,
        &dir,
        CommandKind::MergePatients,
        &preview,
        BTreeSet::from([key(PATIENT_ID), key("SYN-CORPUS-0002")]),
        vec![(PATIENT_NAME.to_owned(), PATIENT_ID.to_owned())],
        &before,
    );
}

// @req-2.4 @e2e
// Scenario Outline: Changing which patient a file belongs to is an explicit
// previewed command
// Examples: Split patient
#[test]
#[ignore = "e2e"]
fn split_patient_is_an_explicit_previewed_command() {
    let dir = TempDir::new("split");
    let session = open(&dir);
    let window = session.window();
    let before = Before::take(&session, &dir);

    // When the user selects the synthetic patient's CT series and runs
    // Tools › Split Patient… with a new Patient ID.
    window.invoke_tree_row_clicked(tree_row(window, TreeRowKind::Series, "CT-Sim"));
    assert!(window.get_can_split_patient());
    window.invoke_split_patient_requested();
    slint::platform::update_timers_and_animations();
    assert!(window.get_patient_dialog_open());
    assert_eq!(
        window.get_patient_context(),
        "3 files of SYNTHETIC^CORPUS · SYN-CORPUS-0001"
    );
    assert!(!window.get_patient_can_confirm(), "the ID is required");
    fill(window, "New Patient ID", "SYN-SPLIT");
    assert_eq!(window.get_patient_primary_text(), "Split into SYN-SPLIT");

    // Then a preview lists every element that will change.
    let preview = preview_rows(window);
    assert_eq!(
        preview,
        [
            "SYNTHETIC^CORPUS · SYN-CORPUS-0001 · 3 files",
            "Patient ID: SYN-CORPUS-0001 → SYN-SPLIT",
        ]
    );

    // And after confirming, only the selected files show under a new
    // patient row.
    click(window, "Split into SYN-SPLIT");
    let tree = build_tree(&session.workspace());
    let split = tree
        .patients
        .iter()
        .find(|p| p.key == key("SYN-SPLIT"))
        .expect("a new patient");
    let count = |p: &sigiledit_model::tree::PatientNode| -> usize {
        p.studies
            .iter()
            .flat_map(|s| &s.series)
            .map(|s| s.instances.len())
            .sum()
    };
    assert_eq!(count(split), 3);
    check_regrouped_pending_and_undone(
        &session,
        &dir,
        CommandKind::SplitPatient,
        &preview,
        BTreeSet::from([key(PATIENT_ID), key("SYN-SPLIT")]),
        vec![
            (PATIENT_NAME.to_owned(), PATIENT_ID.to_owned()),
            (PATIENT_NAME.to_owned(), "SYN-SPLIT".to_owned()),
            (SECOND_PATIENT.name.to_owned(), "SYN-CORPUS-0002".to_owned()),
        ],
        &before,
    );
}

// @req-2.4 @e2e
// Scenario Outline: Changing which patient a file belongs to is an explicit
// previewed command
// Examples: Move files to patient
#[test]
#[ignore = "e2e"]
fn move_files_to_patient_is_an_explicit_previewed_command() {
    let dir = TempDir::new("move");
    let session = open(&dir);
    let window = session.window();
    let before = Before::take(&session, &dir);

    // When the user Ctrl-clicks two instances of the synthetic patient and
    // runs Tools › Move Files to Patient…, picking the second patient.
    let second_row = tree_row(window, TreeRowKind::Patient, SECOND_PATIENT.name);
    let instances: Vec<i32> = window
        .get_tree_rows()
        .iter()
        .filter(|row| row.kind == TreeRowKind::Instance && row.index < second_row)
        .map(|row| row.index)
        .collect();
    window.invoke_tree_row_clicked(instances[0]);
    window.invoke_tree_row_ctrl_clicked(instances[1]);
    assert!(window.get_can_move_files());
    window.invoke_move_files_requested();
    slint::platform::update_timers_and_animations();
    assert!(window.get_patient_dialog_open());
    let targets: Vec<(String, bool)> = window
        .get_patient_rows()
        .iter()
        .map(|r| (r.id.to_string(), r.kept))
        .collect();
    assert_eq!(targets, [("SYN-CORPUS-0002".to_owned(), true)]);

    // Then a preview lists every element that will change.
    let preview = preview_rows(window);
    assert_eq!(
        preview,
        [
            "SYNTHETIC^CORPUS · SYN-CORPUS-0001 · 2 files",
            "Patient's Name: SYNTHETIC^CORPUS → SYNTHETIC^SECOND",
            "Patient ID: SYN-CORPUS-0001 → SYN-CORPUS-0002",
        ]
    );

    // And after confirming, the files show under the second patient.
    click(window, "Move to SYN-CORPUS-0002");
    let tree = build_tree(&session.workspace());
    let joined = sigiledit_model::BulkScope::Patient(key("SYN-CORPUS-0002")).files(&tree);
    assert_eq!(joined.len(), 12);
    check_regrouped_pending_and_undone(
        &session,
        &dir,
        CommandKind::MoveToPatient,
        &preview,
        BTreeSet::from([key(PATIENT_ID), key("SYN-CORPUS-0002")]),
        two_patients(),
        &before,
    );
}
