// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the De-identify dialog: the `@e2e` scenarios of
//! requirements 7.2 (#568, *Replacement values are remembered per patient*)
//! and 7.6 (#572, *Burned-in annotation is flagged*), and the smoke test of
//! requirement 7.5 (#571, *De-identification never changes the
//! originals*), which runs in the pull-request gate; driven through the
//! window on the synthetic patient written to a temporary folder. Its
//! integration twin is `tests/integration/deidentify.rs`. They compare
//! texts and bytes, never paths.
//!
//! Bug 1043's test runs on the HNC_001-shaped patient
//! (`test_corpus::hnc_session`, `HncSpec::QUICK`): the whole patient
//! de-identified with the Basic Profile and Modified Dates, as the dialog
//! opens otherwise, and the copies opened in a second window.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::recovery::RecoveryStore;
use sigiledit::session::{Loader, Opener, Picker};
use sigiledit::settings::SharedSettings;
use sigiledit_dicom::{Element, ElementPath, HeaderForm, Length, LoadMode, Value, Vr, parse_bytes};
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, generate};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// (0028,0301) Burned In Annotation.
const BURNED_IN_ANNOTATION: u32 = 0x0028_0301;

/// A temporary folder: the synthetic patient's good files in `patient/`,
/// the app's data folder in `data/`, the output folder `out/`. Removed when
/// dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-deidentify-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("patient")).unwrap();
        let corpus = generate(DEFAULT_SEED);
        for (entry, file) in corpus.manifest.files.iter().zip(&corpus.files) {
            if entry.variant == "good" {
                let name = entry.file.rsplit('/').next().unwrap();
                std::fs::write(dir.join("patient").join(name), &file.bytes).unwrap();
            }
        }
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A picker whose output folder is the test's.
struct OutputPicker(PathBuf);

impl Picker for OutputPicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_folder(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_csv_save(&self) -> Option<PathBuf> {
        None
    }
    fn pick_output_folder(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with the patient open and
/// the app's data folder in `data/`.
fn open(dir: &TempDir) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(OutputPicker(dir.path("out"))),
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
    session.enable_recovery(RecoveryStore::new(dir.path("data").join("recovery.json")));
    session.open_paths(vec![dir.path("patient")]);
    session
}

/// The elements labelled `label`, with their accessible values.
fn values(window: &sigiledit::ui::AppWindow, label: &str) -> Vec<String> {
    ElementHandle::find_by_accessible_label(window, label)
        .filter_map(|element| element.accessible_value())
        .map(|value| value.to_string())
        .collect()
}

/// The index of the replacement row named `name`.
fn row(window: &sigiledit::ui::AppWindow, name: &str) -> i32 {
    let at = window
        .get_deid_rows()
        .iter()
        .position(|row| row.name == name)
        .unwrap_or_else(|| panic!("a row named {name}"));
    i32::try_from(at).unwrap()
}

/// @req-7.2 @e2e: Replacement values are remembered per patient.
#[test]
#[ignore = "e2e"]
fn replacement_values_are_remembered_per_patient() {
    // Background: the synthetic patient is open
    let dir = TempDir::new("remembered");
    let session = open(&dir);
    let window = session.window();

    // Given the user de-identified this patient before with Patient ID
    // "PT03": typed it, ticked Save these values for this patient, and
    // started the run
    window.invoke_deidentify_requested();
    assert!(window.get_deid_open());
    assert!(window.get_deid_can_save_values());
    window.invoke_deid_value_edited(row(window, "Patient ID"), "PT03".into());
    window.invoke_deid_value_edited(row(window, "Patient's Name"), "STUDY01^PT03".into());
    window.invoke_deid_save_toggled(true);
    window.invoke_deid_choose_output_folder();
    assert!(window.get_deid_can_run(), "{}", window.get_deid_blocked());
    window.invoke_deid_confirmed();
    window.invoke_deid_cancelled();
    assert!(!window.get_deid_open());

    // When the user opens the de-identify dialog for the same patient again
    window.invoke_deidentify_requested();
    slint::platform::update_timers_and_animations();

    // Then Patient ID is pre-filled with "PT03"
    let rows = window.get_deid_rows();
    let id = rows.row_data(usize::try_from(row(window, "Patient ID")).unwrap());
    assert_eq!(id.unwrap().value, "PT03");
    assert!(values(window, "Patient ID").contains(&"PT03".to_owned()));
    assert!(window.get_deid_save_values());
    // Only on this machine: the app's data folder holds them.
    assert!(
        dir.path("data")
            .join(sigiledit::deid_values::FILE_NAME)
            .exists()
    );
}

/// @req-7.6 @e2e: Burned-in annotation is flagged.
#[test]
#[ignore = "e2e"]
fn burned_in_annotation_is_flagged() {
    // Background: the synthetic patient is open
    // Given a file whose Burned In Annotation (0028,0301) is YES
    let dir = TempDir::new("burned-in");
    let name = "ct-1.dcm";
    let path = dir.path("patient").join(name);
    let mut file = parse_bytes(&std::fs::read(&path).unwrap(), LoadMode::Full).unwrap();
    let index = file
        .body
        .elements
        .iter()
        .position(|e| e.tag > BURNED_IN_ANNOTATION)
        .unwrap_or(file.body.elements.len());
    file.insert_element(
        &ElementPath::top(BURNED_IN_ANNOTATION),
        index,
        Element {
            tag: BURNED_IN_ANNOTATION,
            vr: Vr(*b"CS"),
            form: HeaderForm::Explicit16,
            length: Length::Defined(4),
            value: Value::Bytes(b"YES ".to_vec()),
            private_creator: None,
            offset: 0,
        },
    )
    .unwrap();
    let mut bytes = Vec::new();
    file.write(&mut bytes, None).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let session = open(&dir);
    let window = session.window();

    // When the user opens the de-identify dialog
    window.invoke_deidentify_requested();
    slint::platform::update_timers_and_animations();
    assert!(window.get_deid_open());

    // Then that file is flagged as possibly showing identifiers in its
    // image
    assert_eq!(window.get_deid_burned_count(), "1");
    assert_eq!(values(window, "Burned-in file"), [name]);
    assert_eq!(values(window, "files with burned-in text"), ["1"]);
    assert!(!values(window, "Burned-in note").is_empty());
}

/// Every file under `dir`, with its bytes, sorted by path.
fn files_under(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

/// @req-7.5 @integration @smoke: De-identification never changes the
/// originals.
#[test]
fn smoke_de_identification_never_changes_the_originals() {
    // Background: the synthetic patient is open
    let dir = TempDir::new("originals");
    // Given checksums of every original file: their bytes, which a
    // checksum is made from
    let before = files_under(&dir.path("patient"));
    let session = open(&dir);
    let window = session.window();

    // When the user runs de-identification to an output folder
    window.invoke_deidentify_requested();
    slint::platform::update_timers_and_animations();
    window.invoke_deid_choose_output_folder();
    assert!(window.get_deid_can_run(), "{}", window.get_deid_blocked());
    // And the dialog offered no in-place option: its two buttons are
    // Cancel and the copies' primary button
    assert!(window.get_deid_primary_text().starts_with("Write "));
    assert!(
        window
            .get_deid_patient()
            .ends_with("always written as copies")
    );
    for label in ["Save in place", "In place", "Overwrite"] {
        assert_eq!(
            ElementHandle::find_by_accessible_label(window, label).count(),
            0,
            "{label}"
        );
    }
    window.invoke_deid_confirmed();
    slint::platform::update_timers_and_animations();

    // Then every original file has the same checksum as before
    assert!(
        !window.get_deid_result_failed(),
        "{:?}",
        values(window, "Run result")
    );
    assert_eq!(files_under(&dir.path("patient")), before);
    let written = files_under(&dir.path("out"));
    assert_eq!(written.len(), before.len());
    assert!(dir.path("out-report.json").exists());
    assert!(values(window, "Run result")[0].starts_with("Wrote "));
}

/// SigilEdit at its minimum window, 1024 × 700, with `folder` open, its
/// output folder `out`, and no data folder.
fn open_folder(folder: PathBuf, out: PathBuf) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(OutputPicker(out)),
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
    session.open_paths(vec![folder]);
    session
}

/// Bug 1043 @e2e: on the HNC_001-shaped patient, File › De-identify… of the
/// whole patient with Modified Dates writes copies that open as one
/// patient, *ANON-0001*, whose structures keep their names in Graphics and
/// the beam's-eye view, and whose report lists each UID replaced.
#[test]
#[ignore = "e2e"]
fn the_hnc_copies_open_as_one_patient_with_their_structure_names() {
    use test_corpus::{HncSpec, hnc_roi_names, hnc_session_files};

    let spec = HncSpec::QUICK;
    let dir = std::env::temp_dir().join(format!(
        "sigiledit-e2e-deidentify-hnc-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    test_corpus::write_files(hnc_session_files(DEFAULT_SEED, &spec), &dir.join("patient")).unwrap();
    let dir = TempDir(std::fs::canonicalize(dir).unwrap());
    let session = open_folder(dir.path("patient"), dir.path("out"));
    let window = session.window();
    assert!(
        window.get_status_left().starts_with("1 patient · "),
        "{}",
        window.get_status_left()
    );

    // The dialog opens with the pseudonym and Keep structure names, and
    // says what happens to structure names.
    window.invoke_deidentify_requested();
    slint::platform::update_timers_and_animations();
    assert!(window.get_deid_open());
    let rows = window.get_deid_rows();
    for name in ["Patient's Name", "Patient ID"] {
        let at = usize::try_from(row(window, name)).unwrap();
        assert_eq!(rows.row_data(at).unwrap().value, "ANON-0001", "{name}");
    }
    assert!(window.get_deid_keep_names());
    assert_eq!(
        window.get_deid_keep_names_text(),
        sigiledit::deidentify::KEEP_NAMES_TEXT
    );
    assert!(
        values(window, "Profile note")
            .contains(&sigiledit::deidentify::STRUCTURE_NAMES_NOTE.to_owned())
    );
    let modified = sigiledit::deidentify::OFFERED
        .iter()
        .position(|&o| o == sigiledit_standard::DeidOption::RetainLongitudinalModifiedDates)
        .unwrap();
    window.invoke_deid_option_toggled(i32::try_from(modified).unwrap(), true);
    window.invoke_deid_choose_output_folder();
    assert!(window.get_deid_can_run(), "{}", window.get_deid_blocked());
    window.invoke_deid_confirmed();
    slint::platform::update_timers_and_animations();
    assert!(
        !window.get_deid_result_failed(),
        "{:?}",
        values(window, "Run result")
    );
    let report: sigiledit_save::DeidReport =
        serde_json::from_str(&std::fs::read_to_string(dir.path("out-report.json")).unwrap())
            .unwrap();
    assert!(
        report.uids.len() > spec.file_count(),
        "every instance UID, and the study, series and frame UIDs"
    );

    // The copies, opened: one patient, its ID the pseudonym.
    let copies = open_folder(dir.path("out"), dir.path("unused"));
    let window = copies.window();
    let status = window.get_status_left().to_string();
    assert!(status.starts_with("1 patient · "), "{status}");
    assert!(
        status.ends_with(&format!("{} instances", spec.file_count())),
        "{status}"
    );
    let tree = sigiledit_model::build_tree(&copies.workspace());
    assert_eq!(tree.patients.len(), 1);
    assert_eq!(tree.patients[0].label, "ANON-0001");

    // Graphics lists each structure by its own name, and so does the
    // beam's-eye view's legend: none is *ROI n*.
    let names: Vec<String> = hnc_roi_names(spec.structures)
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    window.invoke_open_graphics();
    slint::platform::update_timers_and_animations();
    let listed: Vec<String> = window
        .get_graphics_structures()
        .iter()
        .map(|row| row.name.to_string())
        .collect();
    assert_eq!(listed, names);
    window.invoke_graphics_structures_show_all(true);
    window.invoke_open_beams_eye();
    slint::platform::update_timers_and_animations();
    let legend: Vec<String> = window
        .get_bev()
        .legend_structures
        .iter()
        .map(|entry| entry.label.to_string())
        .collect();
    assert!(!legend.is_empty(), "the legend lists the structures");
    for label in &legend {
        assert!(names.contains(label), "{label} is a structure's own name");
        assert!(!label.starts_with("ROI "), "{label}");
    }
    // The DRR draws through the copies' CT, where there is an adapter.
    if copies.graphics_adapter().is_some() {
        window.invoke_bev_drr_show(true);
        let view = window.get_bev();
        assert!(view.drr_shown, "the DRR is drawn: {}", view.drr_reason);
    }
}
