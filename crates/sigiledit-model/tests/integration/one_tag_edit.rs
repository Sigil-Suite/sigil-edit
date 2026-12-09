// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 4.1 (#545), on a real folder: a tag
//! edit typed by the user, checked and staged through
//! [`sigiledit_model::EditTarget`] and applied through the command layer,
//! changes only that one tag.
//!
//! The one automatic exception the requirement allows, Media Storage SOP
//! Instance UID (0002,0003) following a changed SOP Instance UID (6.5), is
//! tested in `media_storage.rs`; neither edit here touches SOP
//! Instance UID.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{DataSet, DicomFile, Value};
use sigiledit_model::tags::{self, TagExpansion};
use sigiledit_model::text::{charset_of, string};
use sigiledit_model::{CommandKind, ElementPath, FileId, NodePath, Source, StdFs, Workspace};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0002,0003) Media Storage SOP Instance UID.
const MEDIA_STORAGE_SOP_INSTANCE_UID: u32 = 0x0002_0003;
/// (0010,0010) Patient's Name.
const PATIENTS_NAME: u32 = 0x0010_0010;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-one-tag-{test}-{}", std::process::id()));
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

/// Types `text` into the row of `tag` in `file` and stages it, as Enter
/// does, then applies it as one command.
fn edit(workspace: &mut Workspace, file: FileId, tag: &str, text: &str) {
    let target = workspace
        .edit_target(file, &row(workspace, file, tag))
        .expect("the value can be edited");
    assert!(target.check(text).is_valid(), "{text:?} is valid");
    let edit = target.stage(text, false).expect("the value stages");
    workspace
        .apply(CommandKind::SetValue, vec![edit], Source::User)
        .expect("the command applies");
}

fn models(workspace: &Workspace) -> Vec<(FileId, DicomFile)> {
    workspace
        .files()
        .iter()
        .map(|f| (f.id, f.file.clone()))
        .collect()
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

// @req-4.1 @integration
// Scenario: One tag edit changes only that tag
//   When the user changes Patient Name in one CT instance
//   Then pending changes lists exactly one element in exactly one file
//   And no UID, reference or other element is pending anywhere
#[test]
fn one_tag_edit_changes_only_that_tag() {
    let (_dir, mut workspace) = opened("patient-name");
    let before = models(&workspace);
    let ct = file_named(&workspace, "ct-001.dcm");

    edit(&mut workspace, ct, "(0010,0010)", "CHANGED^NAME");

    let pending = workspace.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].changes.len(), 1);
    assert_eq!(pending[0].description.lines.len(), 1);
    assert_eq!(pending[0].files().into_iter().collect::<Vec<_>>(), [ct]);
    assert_eq!(
        pending[0].changes[0].path(),
        &ElementPath::top(PATIENTS_NAME)
    );
    assert_eq!(
        workspace.pending_files().into_iter().collect::<Vec<_>>(),
        [ct]
    );

    for (id, original) in &before {
        let now = &workspace.get(*id).unwrap().file;
        if *id != ct {
            assert_eq!(now, original, "file {id:?} changed");
            continue;
        }
        // In the edited file: Patient's Name, and the group 0010 length if
        // there is one, and nothing else.
        assert_eq!(now.meta, original.meta, "the meta group changed");
        let changed = changed_tags(&original.body, &now.body);
        assert!(changed.contains(&PATIENTS_NAME), "{changed:08X?}");
        assert!(
            changed
                .iter()
                .all(|&tag| tag == PATIENTS_NAME || tag == 0x0010_0000),
            "{changed:08X?}"
        );
        // Media Storage SOP Instance UID is untouched: its following a
        // changed SOP Instance UID is the only exception 4.1 allows (6.5),
        // and this edit does not change SOP Instance UID.
        assert_eq!(
            now.meta.get(MEDIA_STORAGE_SOP_INSTANCE_UID),
            original.meta.get(MEDIA_STORAGE_SOP_INSTANCE_UID)
        );
    }
    // Every other element of every file is not pending.
    for open in workspace.files() {
        let rows = tags::rows(
            &open.file,
            &{
                let mut all = TagExpansion::new();
                all.expand_all(&open.file);
                all
            },
            workspace.private_dictionaries(),
        );
        for row in rows {
            let Some(path) = row.path.element_path(&open.file) else {
                continue;
            };
            let expected = open.id == ct && path == ElementPath::top(PATIENTS_NAME);
            assert_eq!(
                workspace.is_pending(open.id, &path),
                expected,
                "{} in {}",
                row.tag,
                open.location.file_name()
            );
        }
    }
}

/// Every value of `tag` at any depth of `data_set`, as text.
fn values_of(data_set: &DataSet, tag: u32, out: &mut Vec<String>) {
    for element in &data_set.elements {
        match &element.value {
            Value::Sequence(sequence) => {
                for item in &sequence.items {
                    values_of(&item.data_set, tag, out);
                }
            }
            Value::Bytes(bytes) if element.tag == tag => out.push(
                String::from_utf8_lossy(bytes)
                    .trim_end_matches(['\0', ' '])
                    .to_owned(),
            ),
            _ => {}
        }
    }
}

// @req-4.1 @integration
// Scenario: Editing a UID by hand does not touch references
//   When the user changes Series Instance UID in one file
//   Then only that element is pending
//   And other files that reference the old UID are unchanged
//
// SigilEdit has no "Also update references" option: a UID edit by hand is
// always one tag (refinement of #456, open question 2).
#[test]
fn editing_a_uid_by_hand_does_not_touch_references() {
    let (_dir, mut workspace) = opened("series-uid");
    let before = models(&workspace);
    let ct = file_named(&workspace, "ct-001.dcm");
    let old_uid = {
        let file = &workspace.get(ct).unwrap().file;
        string(&file.body, SERIES_INSTANCE_UID, &charset_of(file)).unwrap()
    };
    // The structure set references the CT series by its UID.
    let rtstruct = file_named(&workspace, "rtstruct-01.dcm");
    let referenced = |workspace: &Workspace| {
        let mut out = Vec::new();
        values_of(
            &workspace.get(rtstruct).unwrap().file.body,
            SERIES_INSTANCE_UID,
            &mut out,
        );
        out
    };
    assert!(referenced(&workspace).contains(&old_uid));
    let references_before = referenced(&workspace);

    edit(&mut workspace, ct, "(0020,000E)", "2.25.123456789");

    assert_eq!(workspace.pending().len(), 1);
    let changes = &workspace.pending()[0].changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].file(), ct);
    assert_eq!(changes[0].path(), &ElementPath::top(SERIES_INSTANCE_UID));
    // The other files, the references to the old UID among them, are as
    // they were.
    for (id, original) in &before {
        if *id != ct {
            assert_eq!(&workspace.get(*id).unwrap().file, original);
        }
    }
    assert_eq!(referenced(&workspace), references_before);
    assert!(referenced(&workspace).contains(&old_uid));
    // The other CT slices keep the old series UID.
    let others = workspace
        .files()
        .iter()
        .filter(|f| f.id != ct && f.location.file_name().starts_with("ct-"))
        .count();
    assert!(others > 0);
    for open in workspace.files().iter().filter(|f| f.id != ct) {
        if open.location.file_name().starts_with("ct-") {
            let uid = string(
                &open.file.body,
                SERIES_INSTANCE_UID,
                &charset_of(&open.file),
            );
            assert_eq!(uid.as_deref(), Some(old_uid.as_str()));
        }
    }
}
