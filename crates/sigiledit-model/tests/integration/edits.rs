// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 4.3 (#547), on a real folder: an edit
//! made through the command layer's API takes effect only when saved, so
//! closing with it discarded leaves every file on disk as it was.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_dicom::DicomFile;
use sigiledit_model::text::{charset_of, person_name};
use sigiledit_model::{CommandKind, Edit, ElementPath, Source, StdFs, Workspace};
use test_corpus::{DEFAULT_SEED, PATIENT_NAME, SessionSpec, session, write_files};

/// (0010,0010) Patient's Name.
const PATIENTS_NAME: u32 = 0x0010_0010;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-edits-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut BTreeSet<(PathBuf, Vec<u8>)>) {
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

fn models(workspace: &Workspace) -> Vec<DicomFile> {
    workspace.files().iter().map(|f| f.file.clone()).collect()
}

fn patient_name(file: &DicomFile) -> Option<String> {
    person_name(&file.body, PATIENTS_NAME, &charset_of(file))
}

// @req-4.3 @integration
// Scenario: An edit takes effect only when saved
//   Given the user has edited a value
//   When the user closes SigilEdit and discards pending changes
//   Then the file on disk is unchanged
#[test]
fn an_edit_takes_effect_only_when_saved() {
    let dir = TempDir::new("only-when-saved");
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), dir.path()).unwrap();
    let on_disk = dir.snapshot();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let opened = models(&workspace);

    // Given the user has edited a value: Patient's Name, through the
    // layer's API, as the UI and an agent both do.
    let file = workspace.files()[0].id;
    let command = workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                file,
                ElementPath::top(PATIENTS_NAME),
                "EDITED^NAME",
            )],
            Source::User,
        )
        .expect("the edit applies");
    assert_eq!(command.changes.len(), 1);
    // The model shows it, and the disk does not.
    assert_eq!(workspace.pending().len(), 1);
    let edited = &workspace.get(file).unwrap().file;
    assert_eq!(patient_name(edited).as_deref(), Some("EDITED^NAME"));
    assert_eq!(dir.snapshot(), on_disk, "applying wrote to disk");
    // Undoing and redoing write nothing either.
    workspace.undo().unwrap();
    workspace.redo().unwrap();
    assert_eq!(dir.snapshot(), on_disk, "undo or redo wrote to disk");

    // When the user closes SigilEdit and discards pending changes.
    workspace.discard();
    assert!(workspace.pending().is_empty());
    assert!(!workspace.can_undo() && !workspace.can_redo());
    assert_eq!(models(&workspace), opened, "discard left a file edited");
    assert_eq!(
        patient_name(&workspace.get(file).unwrap().file).as_deref(),
        Some(PATIENT_NAME)
    );
    drop(workspace);

    // Then the file on disk is unchanged.
    assert_eq!(dir.snapshot(), on_disk, "a file on disk changed");
    let mut reopened = Workspace::new();
    reopened.open(&[dir.path().to_path_buf()], &StdFs);
    assert_eq!(models(&reopened), opened);
}
