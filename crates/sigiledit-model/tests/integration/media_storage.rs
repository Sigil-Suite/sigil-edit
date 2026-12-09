// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 6.5 (#566), on a real folder: Media
//! Storage SOP Instance UID (0002,0003) follows a SOP Instance UID changed
//! by hand, through [`sigiledit_model::EditTarget`] and the command layer.
//! It is the one exception to the one-tag rule of 4.1, so nothing else
//! changes on its own.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{DataSet, DicomFile, Value};
use sigiledit_model::tags::{self, TagExpansion};
use sigiledit_model::{CommandKind, ElementPath, FileId, NodePath, Source, StdFs, Workspace};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0002,0003) Media Storage SOP Instance UID.
const MEDIA_STORAGE_SOP_INSTANCE_UID: u32 = 0x0002_0003;
/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// The new SOP Instance UID: odd in length, so it is stored padded.
const NEW_UID: &str = "2.25.123456789";

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-media-storage-{test}-{}",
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

/// The SMALL session, opened from a folder of its own.
fn opened(test: &str) -> (TempDir, Workspace) {
    let dir = TempDir::new(test);
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), dir.path()).unwrap();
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

/// The tag tree's top-level row of `tag` in `file`, as the user selects it.
fn row(workspace: &Workspace, file: FileId, tag: &str) -> NodePath {
    let open = workspace.get(file).unwrap();
    tags::rows(
        &open.file,
        &TagExpansion::new(),
        workspace.private_dictionaries(),
    )
    .into_iter()
    .find(|row| row.tag == tag)
    .unwrap_or_else(|| panic!("a {tag} row"))
    .path
}

fn models(workspace: &Workspace) -> Vec<(FileId, DicomFile)> {
    workspace
        .files()
        .iter()
        .map(|f| (f.id, f.file.clone()))
        .collect()
}

/// The value of the top-level element `tag` of `data_set`.
fn bytes(data_set: &DataSet, tag: u32) -> Vec<u8> {
    match &data_set
        .get(tag)
        .unwrap_or_else(|| panic!("{tag:08X}"))
        .value
    {
        Value::Bytes(bytes) => bytes.clone(),
        other => panic!("{tag:08X} is not a value: {other:?}"),
    }
}

/// The tags of the top-level elements of `data_set` that differ from
/// `before`'s, which has the same elements in the same order.
fn changed_tags(before: &DataSet, after: &DataSet) -> Vec<u32> {
    assert_eq!(before.elements.len(), after.elements.len());
    before
        .elements
        .iter()
        .zip(&after.elements)
        .filter(|(a, b)| a != b)
        .map(|(a, b)| {
            assert_eq!(a.tag, b.tag);
            a.tag
        })
        .collect()
}

// @req-6.5 @req-4.1 @integration
// Scenario: Media Storage SOP Instance UID follows SOP Instance UID
//   When the user changes the SOP Instance UID of a file
//   Then Media Storage SOP Instance UID (0002,0003) takes the same value
//   And it is shown as its own line in pending changes
//   And no other element changed on its own
#[test]
fn media_storage_sop_instance_uid_follows_sop_instance_uid() {
    let (_dir, mut workspace) = opened("follow");
    let before = models(&workspace);
    let ct = file_named(&workspace, "ct-001.dcm");
    let original = &before.iter().find(|(id, _)| *id == ct).unwrap().1;
    assert_eq!(
        bytes(&original.meta, MEDIA_STORAGE_SOP_INSTANCE_UID),
        bytes(&original.body, SOP_INSTANCE_UID),
        "the corpus file starts with the two equal"
    );

    // The user edits SOP Instance UID in place and presses Enter.
    let target = workspace
        .edit_target(ct, &row(&workspace, ct, "(0008,0018)"))
        .expect("SOP Instance UID can be edited");
    assert_eq!(target.warning(), None);
    let edit = target.stage(NEW_UID, false).expect("the value stages");
    workspace
        .apply(CommandKind::SetValue, vec![edit], Source::User)
        .expect("the command applies");

    // (0002,0003) takes the same value.
    let now = workspace.get(ct).unwrap().file.clone();
    let stored = b"2.25.123456789".to_vec();
    assert_eq!(bytes(&now.body, SOP_INSTANCE_UID), stored);
    assert_eq!(bytes(&now.meta, MEDIA_STORAGE_SOP_INSTANCE_UID), stored);

    // One command, with (0002,0003) on a line of its own.
    let pending = workspace.pending();
    assert_eq!(pending.len(), 1);
    let command = &pending[0];
    assert_eq!(command.description.title, "Set SOP Instance UID");
    let paths: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
    assert_eq!(
        paths,
        [
            &ElementPath::top(SOP_INSTANCE_UID),
            &ElementPath::top(MEDIA_STORAGE_SOP_INSTANCE_UID)
        ]
    );
    let lines: Vec<&str> = command
        .description
        .lines
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("SOP Instance UID: "), "{lines:?}");
    assert!(
        lines[1].starts_with("Media Storage SOP Instance UID: "),
        "{lines:?}"
    );
    assert!(lines[1].ends_with(&format!(" → {NEW_UID}")), "{lines:?}");

    // Nothing else changed on its own: in that file, only the two UIDs and
    // the group lengths that hold them; every other file as it was.
    for (id, original) in &before {
        let file = &workspace.get(*id).unwrap().file;
        if *id != ct {
            assert_eq!(file, original, "file {id:?} changed");
            continue;
        }
        let meta = changed_tags(&original.meta, &file.meta);
        assert!(
            meta.contains(&MEDIA_STORAGE_SOP_INSTANCE_UID),
            "{meta:08X?}"
        );
        assert!(
            meta.iter()
                .all(|&tag| tag == MEDIA_STORAGE_SOP_INSTANCE_UID || tag == 0x0002_0000),
            "{meta:08X?}"
        );
        let body = changed_tags(&original.body, &file.body);
        assert!(body.contains(&SOP_INSTANCE_UID), "{body:08X?}");
        assert!(
            body.iter()
                .all(|&tag| tag == SOP_INSTANCE_UID || tag == 0x0008_0000),
            "{body:08X?}"
        );
    }
    // Exactly the two elements are pending, in that one file.
    for open in workspace.files() {
        let mut all = TagExpansion::new();
        all.expand_all(&open.file);
        for row in tags::rows(&open.file, &all, workspace.private_dictionaries()) {
            let Some(path) = row.path.element_path(&open.file) else {
                continue;
            };
            let expected = open.id == ct
                && (path == ElementPath::top(SOP_INSTANCE_UID)
                    || path == ElementPath::top(MEDIA_STORAGE_SOP_INSTANCE_UID));
            assert_eq!(
                workspace.is_pending(open.id, &path),
                expected,
                "{} in {}",
                row.tag,
                open.location.file_name()
            );
        }
    }

    // One undo puts back both, and every file is as it was opened.
    workspace.undo().expect("a command to undo");
    assert!(workspace.pending().is_empty());
    assert_eq!(models(&workspace), before);
}
