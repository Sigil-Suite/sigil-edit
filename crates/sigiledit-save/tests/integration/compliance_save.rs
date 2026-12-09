// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirements 13.0 and 8.1, on a real folder:
//! compliance warnings never block a save. A plan that lacks a Type 1
//! attribute is warned about; the user edits another tag and saves in
//! place, and the save succeeds with the edit on disk.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::{
    CheckOptions, CommandKind, Edit, ElementPath, Location, Place, Source, StdFs, Workspace, check,
};
use sigiledit_save::{SaveOptions, StdSaveFs, execute, plan};
use test_corpus::{DEFAULT_SEED, generate};

/// (0008,0060) Modality, which the broken plan lacks.
const MODALITY: u32 = 0x0008_0060;
/// (300A,0002) RT Plan Label, which the user edits.
const RT_PLAN_LABEL: u32 = 0x300A_0002;
/// The day the test saves on.
const DATE: &str = "2026-12-07";
/// The plan that lacks Modality, as the corpus names it.
const BROKEN_PLAN: &str = "broken/missing_type1/rtplan.dcm";

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-compliance-save-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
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

/// The corpus's good files, but its plan, and the plan that lacks
/// Modality, written under `dir` at their corpus paths and opened; with the
/// broken plan's path.
fn opened(dir: &TempDir) -> (Workspace, PathBuf) {
    let corpus = generate(DEFAULT_SEED);
    for file in &corpus.files {
        let good = file.name.starts_with("good/") && file.name != "good/rtplan.dcm";
        if !good && file.name != BROKEN_PLAN {
            continue;
        }
        let path = file
            .name
            .split('/')
            .fold(dir.path().to_path_buf(), |path, part| path.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &file.bytes).unwrap();
    }
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let plan = BROKEN_PLAN
        .split('/')
        .fold(dir.path().to_path_buf(), |path, part| path.join(part));
    (workspace, plan)
}

/// RT Plan Label of the file at `path`, read whole from disk.
fn plan_label(path: &Path) -> String {
    let file = sigiledit_dicom::parse_bytes(&std::fs::read(path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file");
    match &file.body.get(RT_PLAN_LABEL).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
        _ => panic!("a value"),
    }
}

// @req-13.0 @req-8.1 @integration
// Scenario: Compliance failures never block a save
//   Given a file with compliance warnings
//   When the user edits a tag and saves
//   Then the save succeeds
#[test]
fn a_file_with_compliance_warnings_is_edited_and_saved() {
    let dir = TempDir::new("never-blocks");
    let (mut workspace, path) = opened(&dir);
    let file = workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(path.clone()))
        .expect("the plan is open")
        .id;

    // The plan is warned about: Modality is missing.
    let results = check(&workspace, &CheckOptions::default());
    let warnings: Vec<_> = results
        .findings()
        .filter(|(id, _)| *id == file)
        .map(|(_, finding)| finding)
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert!(matches!(
        warnings[0].place,
        Place::Missing { tag: MODALITY, .. }
    ));
    assert!(warnings[0].message.contains("Modality"));
    assert_eq!(results.findings().count(), 1, "the other files are good");

    // The user edits another tag and saves in place.
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                file,
                ElementPath::top(RT_PLAN_LABEL),
                "SAVED",
            )],
            Source::User,
        )
        .unwrap();
    let options = SaveOptions::new(DATE);
    let planned = plan(&workspace, &options, &StdSaveFs);
    assert!(planned.can_execute(), "{:?}", planned.warnings);
    let report = execute(&planned, &workspace, &StdSaveFs, None).unwrap();
    assert_eq!(report.written, [file]);
    assert_eq!(plan_label(&path), "SAVED");

    // Taken in again, the file still lacks Modality, and says so.
    workspace.reload_saved(file, &StdFs).unwrap();
    workspace.clear_history();
    let results = check(&workspace, &CheckOptions::default());
    assert_eq!(results.file_issue_count(file), 1);
}
