// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirements 4.2 (#546), 4.7 (#551) and 2.5 (#534),
//! on real folders: a beam item copied from one plan and pasted into the
//! Beam Sequence of another plan of the same patient gives one more item
//! with the same elements and values, as one pending command, with no
//! warning; pasted into a plan of another patient, the plan carries the
//! cross-patient warning naming both, and nothing changes until the paste is
//! applied. Nothing is written to disk.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{DicomFile, Value};
use sigiledit_model::{
    CommandKind, Copied, CrossPatient, ElementPath, FileId, Location, NodePath, Part, Source,
    StdFs, Workspace,
};
use test_corpus::{CORPUS_PATIENT, SECOND_PATIENT, SessionSpec, write_files};

/// (300A,00B0) Beam Sequence.
const BEAMS: u32 = 0x300A_00B0;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-paste-{test}-{}", std::process::id()));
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

/// The open file read from `path`.
fn file_at(workspace: &Workspace, path: &Path) -> FileId {
    workspace
        .files()
        .iter()
        .find(|open| matches!(&open.location, Location::Disk(at) if at.as_path() == path))
        .unwrap_or_else(|| panic!("{} is open", path.display()))
        .id
}

fn dicom(workspace: &Workspace, id: FileId) -> DicomFile {
    workspace.get(id).unwrap().file.clone()
}

/// The Beam Sequence's row in `file`.
fn beams_row(file: &DicomFile) -> NodePath {
    let index = file
        .body
        .elements
        .iter()
        .position(|element| element.tag == BEAMS)
        .expect("a Beam Sequence");
    NodePath::top(Part::Body, index, BEAMS)
}

fn beams(file: &DicomFile) -> Vec<sigiledit_dicom::Item> {
    match &file.body.get(BEAMS).unwrap().value {
        Value::Sequence(sequence) => sequence.items.clone(),
        other => panic!("not a sequence: {other:?}"),
    }
}

/// @req-4.2 @req-4.7 @req-2.5 @integration: a beam item copied into
/// another plan of the same patient, and into a plan of another patient.
#[test]
fn a_beam_item_is_copied_into_another_plan_and_another_patient_is_warned_of() {
    let dir = TempDir::new("beam");
    let ours = dir.path().join("ours");
    let theirs = dir.path().join("theirs");
    let spec = SessionSpec {
        rtplans: 2,
        ..SessionSpec::SMALL
    };
    write_files(
        test_corpus::patient_session(1, &spec, &CORPUS_PATIENT),
        &ours,
    )
    .unwrap();
    write_files(
        test_corpus::patient_session(2, &SessionSpec::SMALL, &SECOND_PATIENT),
        &theirs,
    )
    .unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[ours.clone(), theirs.clone()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);

    let plan_a_path = ours.join("rt").join("rtplan-01.dcm");
    let plan_b_path = ours.join("rt").join("rtplan-02.dcm");
    let other_path = theirs.join("rt").join("rtplan-01.dcm");
    let plan_a = file_at(&workspace, &plan_a_path);
    let plan_b = file_at(&workspace, &plan_b_path);
    let other = file_at(&workspace, &other_path);
    let on_disk: Vec<Vec<u8>> = [&plan_a_path, &plan_b_path, &other_path]
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect();

    // Copy beam 1 of plan A.
    let a = dicom(&workspace, plan_a);
    let clipboard = workspace
        .copy(plan_a, &beams_row(&a).item_at(0).unwrap())
        .unwrap();
    let Copied::Item { item: copied, .. } = clipboard.content.clone() else {
        panic!("an item was copied");
    };

    // Into plan B's Beam Sequence, at the end: same patient, no warning.
    let b_before = dicom(&workspace, plan_b);
    let count = beams(&b_before).len();
    let plan = workspace
        .paste_plan(&clipboard, plan_b, Some(&beams_row(&b_before)))
        .unwrap();
    assert_eq!(plan.cross_patient, None);
    let command = workspace.paste(&plan, Source::User).unwrap().clone();
    assert_eq!(command.kind, CommandKind::Paste);
    assert_eq!(command.description.lines.len(), 1);
    assert_eq!(workspace.pending().len(), 1);
    let b_after = dicom(&workspace, plan_b);
    let items = beams(&b_after);
    assert_eq!(items.len(), count + 1);
    assert_eq!(items[count], copied);
    // Nothing else of plan B changed: taking the item out gives it back.
    let mut back = b_after.clone();
    back.remove_item(&ElementPath::top(BEAMS), count).unwrap();
    assert_eq!(back, b_before);
    assert_eq!(dicom(&workspace, plan_a), a);

    // Into the other patient's plan: the plan warns, naming both, and the
    // file is unchanged until the paste is applied.
    let other_before = dicom(&workspace, other);
    let plan = workspace
        .paste_plan(&clipboard, other, Some(&beams_row(&other_before)))
        .unwrap();
    assert_eq!(
        plan.cross_patient,
        Some(CrossPatient {
            from: format!("{} ({})", CORPUS_PATIENT.name, CORPUS_PATIENT.id.unwrap()),
            into: format!("{} ({})", SECOND_PATIENT.name, SECOND_PATIENT.id.unwrap()),
        })
    );
    assert_eq!(dicom(&workspace, other), other_before);
    assert_eq!(workspace.pending().len(), 1);
    // Confirmed, it applies as its own command.
    workspace.paste(&plan, Source::User).unwrap();
    assert_eq!(
        beams(&dicom(&workspace, other)).len(),
        beams(&other_before).len() + 1
    );
    assert_eq!(workspace.pending().len(), 2);

    // Nothing was written to disk; undo gives every file back.
    workspace.undo().unwrap();
    workspace.undo().unwrap();
    assert_eq!(dicom(&workspace, plan_b), b_before);
    assert_eq!(dicom(&workspace, other), other_before);
    for (path, bytes) in [&plan_a_path, &plan_b_path, &other_path]
        .iter()
        .zip(&on_disk)
    {
        assert!(std::fs::read(path).unwrap() == *bytes, "{}", path.display());
    }
}
