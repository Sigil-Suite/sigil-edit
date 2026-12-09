// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 4.7 (#551), on a real folder: *Add
//! missing attributes* at the top level of a plan file whose RT General Plan
//! module lacks RT Plan Time (Type 2) lists it; picked and left empty, it is
//! added with zero length as one pending command, and nothing is written to
//! disk.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{Length, Value};
use sigiledit_model::{
    CommandKind, ElementPath, MissingChoice, RequiredType, Source, StdFs, Workspace,
};
use test_corpus::{COMPARE_COPY, DEFAULT_SEED, compare_session, write_files};

/// RT Plan Time, which [`COMPARE_COPY`] lacks.
const RT_PLAN_TIME: u32 = 0x300A_0007;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-add-missing-{test}-{}",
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

/// @req-4.7 @integration: Add missing attributes lists what the module
/// requires.
#[test]
fn a_missing_type_2_attribute_of_rt_general_plan_is_listed_and_added_empty() {
    let dir = TempDir::new("plan");
    write_files(compare_session(DEFAULT_SEED), dir.path()).unwrap();
    let on_disk = COMPARE_COPY
        .split('/')
        .fold(dir.path().to_path_buf(), |path, part| path.join(part));
    let bytes_before = std::fs::read(&on_disk).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(std::slice::from_ref(&on_disk), &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let plan = workspace.files()[0].id;
    assert!(workspace.has_iod(plan));
    let original = workspace.get(plan).unwrap().file.clone();
    assert!(original.body.get(RT_PLAN_TIME).is_none());

    // The user chooses Add missing attributes at the top level.
    let target = workspace.add_target(plan, None).unwrap();
    let list = workspace.missing_attributes(&target).unwrap();
    let time = list.get(RT_PLAN_TIME).expect("RT Plan Time is listed");
    assert_eq!(time.name, "RT Plan Time");
    assert_eq!(time.required, RequiredType::Two);
    assert_eq!(time.required.reason(), "DICOM Type 2");
    assert!(
        list.modules.iter().any(|m| m == "RT General Plan Module"),
        "{:?}",
        list.modules
    );
    // Only Type 1 and 2 attributes the file lacks.
    assert!(
        list.attributes
            .iter()
            .all(|a| original.body.get(a.tag).is_none())
    );

    // Picked and left empty.
    let command = workspace
        .add_missing(&target, &[MissingChoice::empty(RT_PLAN_TIME)], Source::User)
        .unwrap()
        .clone();
    assert_eq!(command.kind, CommandKind::AddMissing);
    assert_eq!(command.description.title, "Add RT Plan Time");
    assert_eq!(command.description.lines.len(), 1);
    assert_eq!(
        command.description.lines[0].text,
        "RT Plan Time: (absent) → (empty)"
    );
    let added = workspace
        .get(plan)
        .unwrap()
        .file
        .body
        .get(RT_PLAN_TIME)
        .expect("RT Plan Time is added")
        .clone();
    assert_eq!(added.length, Length::Defined(0));
    assert_eq!(added.value, Value::Bytes(Vec::new()));
    // Listed in pending changes.
    assert_eq!(workspace.pending().len(), 1);
    assert!(workspace.is_pending(plan, &ElementPath::top(RT_PLAN_TIME)));
    // No longer missing.
    assert!(
        workspace
            .missing_attributes(&target)
            .unwrap()
            .get(RT_PLAN_TIME)
            .is_none()
    );

    // Nothing is written to disk; undo gives the file as opened back.
    assert_eq!(std::fs::read(&on_disk).unwrap(), bytes_before);
    assert_eq!(workspace.original(plan), Some(&original));
    workspace.undo().unwrap();
    assert_eq!(workspace.get(plan).unwrap().file, original);
    assert!(workspace.pending().is_empty());
    drop(workspace);
}
