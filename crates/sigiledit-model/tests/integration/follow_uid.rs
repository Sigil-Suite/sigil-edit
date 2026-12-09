// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 6.4 (#565), on the synthetic patient
//! written to a real folder: a SOP Instance UID change followed to its
//! references is one command in pending changes, and one undo puts back the
//! UID and every reference. Nothing is written to the folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_dicom::{DicomFile, Value};
use sigiledit_model::{
    CommandKind, ElementPath, FileId, PathStep, Source, StdFs, TargetKind, Workspace,
    scan_references,
};
use test_corpus::{DEFAULT_SEED, generate};

/// (0002,0003) Media Storage SOP Instance UID.
const MEDIA_STORAGE_SOP_INSTANCE_UID: u32 = 0x0002_0003;
/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// The structure set's new SOP Instance UID.
const NEW_UID: &str = "2.25.640001";

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-follow-uid-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        let mut out = BTreeSet::new();
        for entry in std::fs::read_dir(&self.0).unwrap() {
            let path = entry.unwrap().path();
            out.insert((path.clone(), std::fs::read(&path).unwrap()));
        }
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The synthetic patient's good files, opened from a folder of their own.
fn open_patient(test: &str) -> (TempDir, Workspace) {
    let dir = TempDir::new(test);
    let corpus = generate(DEFAULT_SEED);
    for (entry, file) in corpus.manifest.files.iter().zip(&corpus.files) {
        if entry.variant == "good" {
            let name = entry.file.rsplit('/').next().unwrap();
            std::fs::write(dir.path().join(name), &file.bytes).unwrap();
        }
    }
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    (dir, workspace)
}

fn file_named(workspace: &Workspace, name: &str) -> FileId {
    workspace
        .files()
        .iter()
        .find(|f| f.location.file_name() == name)
        .unwrap_or_else(|| panic!("{name} is open"))
        .id
}

/// The value of the element at `path` of `file`, without padding.
fn uid(workspace: &Workspace, file: FileId, path: &ElementPath) -> String {
    let file = &workspace.get(file).unwrap().file;
    let element = if path.steps.is_empty() && path.tag >> 16 == 0x0002 {
        file.meta.get(path.tag)
    } else {
        let mut data_set = &file.body;
        for step in &path.steps {
            let Some(Value::Sequence(sequence)) = data_set.get(step.sequence).map(|e| &e.value)
            else {
                panic!("a sequence at {:08X}", step.sequence);
            };
            data_set = &sequence.items[step.item].data_set;
        }
        data_set.get(path.tag)
    };
    match element.map(|e| &e.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        other => panic!("no value at {path:?}: {other:?}"),
    }
}

fn models(workspace: &Workspace) -> Vec<(FileId, DicomFile)> {
    workspace
        .files()
        .iter()
        .map(|f| (f.id, f.file.clone()))
        .collect()
}

// @req-6.4 @integration
// Scenario: A followed UID change is one command
#[test]
fn a_followed_uid_change_is_one_command() {
    let (dir, mut workspace) = open_patient("one-command");
    let before_disk = dir.snapshot();
    let before = models(&workspace);
    let set = file_named(&workspace, "rtstruct.dcm");
    let plan = file_named(&workspace, "rtplan.dcm");
    let sop = ElementPath::top(SOP_INSTANCE_UID);
    let media = ElementPath::top(MEDIA_STORAGE_SOP_INSTANCE_UID);
    // RT Plan › Referenced Structure Set Sequence › Referenced SOP Instance
    // UID.
    let plan_reference = ElementPath::nested(
        vec![PathStep {
            sequence: 0x300C_0060,
            item: 0,
        }],
        0x0008_1155,
    );
    let old = uid(&workspace, set, &sop);
    assert_eq!(uid(&workspace, plan, &plan_reference), old);
    let scan = scan_references(&workspace, TargetKind::SopInstance, &old, Some(set));
    assert!(scan.references() >= 1);

    // When the user edits the RTSTRUCT's SOP Instance UID with "Also update
    // references" ticked
    workspace
        .follow_uid(
            set,
            TargetKind::SopInstance,
            NEW_UID.into(),
            false,
            true,
            true,
            Source::User,
        )
        .unwrap();

    // Then the RTPLAN's reference to the structure set holds the new UID
    assert_eq!(uid(&workspace, plan, &plan_reference), NEW_UID);
    assert_eq!(uid(&workspace, set, &sop), NEW_UID);
    assert_eq!(uid(&workspace, set, &media), NEW_UID);

    // And pending changes shows the edit and its reference updates as one
    // command: the edit, its (0002,0003) line, then one line per reference.
    let pending = workspace.pending();
    assert_eq!(pending.len(), 1);
    let command = &pending[0];
    assert_eq!(command.kind, CommandKind::FollowUid);
    assert_eq!(command.changes.len(), 2 + scan.references());
    assert_eq!(command.description.lines.len(), command.changes.len());
    assert_eq!(command.changes[0].path(), &sop);
    assert_eq!(command.changes[1].path(), &media);
    assert!(
        command.changes[2..]
            .iter()
            .any(|c| c.file() == plan && c.path() == &plan_reference)
    );
    assert!(
        command.changes[2..]
            .iter()
            .all(|c| c.file() != set && c.path().tag == 0x0008_1155)
    );
    for hit in &scan.hits {
        let path = hit
            .path
            .element_path(&workspace.get(hit.file).unwrap().file)
            .unwrap();
        assert_eq!(uid(&workspace, hit.file, &path), NEW_UID);
    }

    // When the user undoes once
    workspace.undo().unwrap();

    // Then the UID and every reference are back to their old values
    assert_eq!(models(&workspace), before);
    assert_eq!(uid(&workspace, plan, &plan_reference), old);
    assert!(workspace.pending().is_empty());
    assert_eq!(dir.snapshot(), before_disk, "nothing was written");
}
