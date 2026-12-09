// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 13.2, on a real folder: a plan file
//! that lacks a Type 2 attribute raises the warning; its Fix adds the
//! attribute to pending changes like any other edit, the file on disk is
//! unchanged, and undo removes it. Once the fix is saved, checking the file
//! again raises no warning for that attribute.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{Length, LoadMode};
use sigiledit_model::{
    CheckOptions, CommandKind, ElementPath, FileId, Finding, Fix, Place, Results, Source, StdFs,
    Workspace, apply_fix, check, fix_for,
};
use sigiledit_save::{SaveOptions, StdSaveFs, execute, plan};
use test_corpus::{DEFAULT_SEED, generate};

/// (0008,0090) Referring Physician's Name, Type 2, which the broken plan
/// lacks.
const REFERRING_PHYSICIAN: u32 = 0x0008_0090;
/// The plan that lacks it, as the corpus names it.
const BROKEN_PLAN: &str = "broken/missing_type2/rtplan.dcm";
/// The day the test saves on.
const DATE: &str = "2026-12-08";

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sigiledit-fix-{test}-{}", std::process::id()));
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

/// The broken plan, written under `dir` at its corpus path and opened; with
/// its path and id.
fn opened(dir: &TempDir) -> (Workspace, PathBuf, FileId) {
    let corpus = generate(DEFAULT_SEED);
    let file = corpus
        .files
        .iter()
        .find(|file| file.name == BROKEN_PLAN)
        .expect("the corpus has the broken plan");
    let path = BROKEN_PLAN
        .split('/')
        .fold(dir.path().to_path_buf(), |path, part| path.join(part));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &file.bytes).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(std::slice::from_ref(&path), &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let id = workspace.files()[0].id;
    (workspace, path, id)
}

/// The warnings of `file` on Referring Physician's Name.
fn warnings(results: &Results, file: FileId) -> Vec<Finding> {
    results
        .findings()
        .filter(|(id, finding)| {
            *id == file
                && matches!(finding.place, Place::Missing { tag, .. } if tag == REFERRING_PHYSICIAN)
        })
        .map(|(_, finding)| finding.clone())
        .collect()
}

// @req-13.2 @integration
// Scenario: Fix adds a pending change and nothing more
//   Given a warning for a missing attribute with a clear fix
//   When the user chooses Fix
//   Then the fix appears in pending changes like any other edit
//   And the file on disk is unchanged until the user saves
//   And undo removes the fix
#[test]
fn fix_adds_a_pending_change_and_nothing_more() {
    let dir = TempDir::new("pending");
    let (mut workspace, path, file) = opened(&dir);
    let on_disk = std::fs::read(&path).unwrap();
    let original = workspace.get(file).unwrap().file.clone();

    // The warning is raised, with a clear fix.
    let results = check(&workspace, &CheckOptions::default());
    let found = warnings(&results, file);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].label, "Missing");
    assert!(found[0].rule.as_str().starts_with("dicom:type2:"));
    let fix = fix_for(&workspace, file, &found[0]).expect("a fix");
    assert_eq!(fix, Fix::AddEmpty);
    assert_eq!(fix.label(), "Add empty");

    // The user chooses Fix: one entry in pending changes.
    let command = apply_fix(&mut workspace, file, &found[0], &fix, Source::User)
        .unwrap()
        .clone();
    assert_eq!(command.kind, CommandKind::AddMissing);
    assert_eq!(command.description.title, "Add Referring Physician's Name");
    assert_eq!(
        command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["Referring Physician's Name: (absent) → (empty)"]
    );
    assert_eq!(workspace.pending().len(), 1);
    assert!(workspace.is_pending(file, &ElementPath::top(REFERRING_PHYSICIAN)));
    let added = workspace
        .get(file)
        .unwrap()
        .file
        .body
        .get(REFERRING_PHYSICIAN)
        .expect("added")
        .clone();
    assert_eq!(added.length, Length::Defined(0));
    // The warning is gone while the fix is pending.
    assert!(warnings(&check(&workspace, &CheckOptions::default()), file).is_empty());

    // Nothing is written to disk.
    assert_eq!(std::fs::read(&path).unwrap(), on_disk);

    // Undo removes the fix, and the warning is back.
    workspace.undo().unwrap();
    assert!(workspace.pending().is_empty());
    assert_eq!(workspace.get(file).unwrap().file, original);
    assert_eq!(
        warnings(&check(&workspace, &CheckOptions::default()), file).len(),
        1
    );
    assert_eq!(std::fs::read(&path).unwrap(), on_disk);
}

// @req-13.2 @integration
// Scenario: After a saved fix the warning is gone
//   Given the user has applied and saved a fix
//   When the file is checked again
//   Then that warning is no longer raised
#[test]
fn after_a_saved_fix_the_warning_is_gone() {
    let dir = TempDir::new("saved");
    let (mut workspace, path, file) = opened(&dir);
    let results = check(&workspace, &CheckOptions::default());
    let found = warnings(&results, file);
    assert_eq!(found.len(), 1);
    let fix = fix_for(&workspace, file, &found[0]).expect("a fix");
    apply_fix(&mut workspace, file, &found[0], &fix, Source::User).unwrap();

    // Saved in place.
    let options = SaveOptions::new(DATE);
    let planned = plan(&workspace, &options, &StdSaveFs);
    assert!(planned.can_execute(), "{:?}", planned.warnings);
    let report = execute(&planned, &workspace, &StdSaveFs, None).unwrap();
    assert_eq!(report.written, [file]);
    let saved = sigiledit_dicom::parse_bytes(&std::fs::read(&path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file");
    let element = saved.body.get(REFERRING_PHYSICIAN).expect("saved");
    assert_eq!(element.length, Length::Defined(0));

    // Taken in again and checked: no warning for that attribute.
    workspace.reload_saved(file, &StdFs).unwrap();
    workspace.clear_history();
    let results = check(&workspace, &CheckOptions::default());
    assert!(warnings(&results, file).is_empty());
    assert!(
        results
            .findings()
            .filter(|(id, _)| *id == file)
            .all(|(_, finding)| finding.label == "Broken reference"),
        "only the references to files not open remain"
    );

    // A workspace that opens the saved file afresh finds no warning either.
    let mut fresh = Workspace::new();
    fresh.open(std::slice::from_ref(&path), &StdFs);
    let id = fresh.files()[0].id;
    assert!(warnings(&check(&fresh, &CheckOptions::default()), id).is_empty());
}
