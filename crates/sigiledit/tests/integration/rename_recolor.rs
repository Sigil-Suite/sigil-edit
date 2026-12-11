// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of requirement 5.5, semantic editing: the *a
//! structure's name* and *a structure's colour* rows of its `@integration`
//! scenario "v1 semantic edits are available in the UI" (#556), driven
//! through the command layer, as the structure set view's dialogs and an
//! agent's tools call it, on the structure session written to a temporary
//! folder.
//!
//! A rename sets the structure's ROI Name and the ROI Observation Label that
//! repeats it; a recolour sets its ROI Display Color. Each is one pending
//! command from *You*, nothing else in any loaded file or on disk changes,
//! no dose is flagged, and each undoes and redoes together.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit_dicom::{DicomFile, ElementPath, PathStep};
use sigiledit_model::{CommandKind, FileId, Source, stale_doses};
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, LABELLED_ROI, LABELLED_RTSTRUCT, structure_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The structure session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-rename-recolor-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(structure_session(DEFAULT_SEED), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// The bytes of every file in the folder, by path, as on disk now.
    fn contents(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let mut entries: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    out.push((path, bytes));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open.
fn open(dir: &TempDir) -> Session {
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
    session.open_paths(vec![dir.0.clone()]);
    session
}

/// Every open file, by its file name, as the workspace holds it now.
fn files(session: &Session) -> Vec<(String, DicomFile)> {
    session
        .workspace()
        .files()
        .iter()
        .map(|open| (open.location.file_name().to_owned(), open.file.clone()))
        .collect()
}

/// The open structure set.
fn structure_set(session: &Session) -> FileId {
    let name = LABELLED_RTSTRUCT.rsplit('/').next().unwrap();
    session
        .workspace()
        .files()
        .iter()
        .find(|open| open.location.file_name() == name)
        .expect("the structure set is open")
        .id
}

/// The element `tag` of the first item of the top-level sequence
/// `sequence`.
fn in_item(sequence: u32, tag: u32) -> ElementPath {
    ElementPath::nested(vec![PathStep { sequence, item: 0 }], tag)
}

/// `before`, with `edits` made to the structure set and nothing else.
fn expected(
    before: &[(String, DicomFile)],
    edits: &[(ElementPath, &[u8])],
) -> Vec<(String, DicomFile)> {
    let name = LABELLED_RTSTRUCT.rsplit('/').next().unwrap();
    let mut files = before.to_vec();
    let (_, file) = files
        .iter_mut()
        .find(|(file_name, _)| file_name == name)
        .unwrap();
    for (path, value) in edits {
        file.set_value(path, value.to_vec()).unwrap();
    }
    files
}

/// @req-5.5 @req-12.2 @integration
/// Scenario Outline: v1 semantic edits are available in the UI, the row
/// *a structure's name*. With the synthetic patient open, the user renames
/// a structure; every element that carries its name is updated as one
/// pending command, and the command undoes together.
#[test]
fn a_structures_name_is_one_pending_command_that_undoes_together() {
    let dir = TempDir::new("name");
    let session = open(&dir);
    let on_disk = dir.contents();
    let before = files(&session);
    let file = structure_set(&session);

    // When the user renames the structure, PTV, to PTV_7000.
    let command = session
        .rename_structure(file, "1", "PTV_7000", Source::User)
        .expect("the rename is made");

    // Then its ROI Name and the ROI Observation Label that repeated it are
    // updated, as one pending command from *You*.
    let name = in_item(0x3006_0020, 0x3006_0026);
    let label = in_item(0x3006_0080, 0x3006_0085);
    assert_eq!(command.kind, CommandKind::RenameStructure);
    assert_eq!(command.source, Source::User);
    assert_eq!(
        command.description.title,
        format!("Rename structure \"{LABELLED_ROI}\" to \"PTV_7000\"")
    );
    let changed: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
    assert_eq!(changed, [&name, &label]);
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0], command);
    assert_eq!(session.window().get_pending_count(), 1);
    // Nothing else in the structure set, and nothing in any plan, dose or
    // image, differs.
    let renamed = expected(&before, &[(name, b"PTV_7000"), (label, b"PTV_7000")]);
    assert_eq!(files(&session), renamed);
    // It does nothing to a plan, so no dose is flagged.
    assert!(stale_doses(&session.workspace()).is_empty());
    assert_eq!(session.window().get_pending_stale().row_count(), 0);
    // Nothing is written to disk.
    assert_eq!(dir.contents(), on_disk);

    // And the command undoes together, and redoes together.
    assert!(session.undo());
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files(&session), before);
    assert!(session.redo());
    assert_eq!(session.workspace().pending().len(), 1);
    assert_eq!(files(&session), renamed);
    assert_eq!(dir.contents(), on_disk);
}

/// @req-5.5 @req-12.2 @integration
/// Scenario Outline: v1 semantic edits are available in the UI, the row
/// *a structure's colour*. With the synthetic patient open, the user
/// recolours a structure; the element that carries its colour is updated
/// as one pending command, and the command undoes together.
#[test]
fn a_structures_colour_is_one_pending_command_that_undoes_together() {
    let dir = TempDir::new("colour");
    let session = open(&dir);
    let on_disk = dir.contents();
    let before = files(&session);
    let file = structure_set(&session);

    // When the user recolours the structure from red to (0, 128, 255).
    let command = session
        .recolor_structure(file, "1", [0, 128, 255], Source::User)
        .expect("the recolour is made");

    // Then only its ROI Display Color is updated, as one pending command
    // from *You*.
    let color = in_item(0x3006_0039, 0x3006_002A);
    assert_eq!(command.kind, CommandKind::RecolorStructure);
    assert_eq!(command.source, Source::User);
    assert_eq!(
        command.description.title,
        format!("Recolor structure \"{LABELLED_ROI}\" to (0, 128, 255)")
    );
    let changed: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
    assert_eq!(changed, [&color]);
    assert_eq!(session.workspace().pending().to_vec(), [command]);
    let recoloured = expected(&before, &[(color, b"0\\128\\255 ")]);
    assert_eq!(files(&session), recoloured);
    assert!(stale_doses(&session.workspace()).is_empty());
    assert_eq!(dir.contents(), on_disk);

    // And the command undoes together, and redoes together.
    assert!(session.undo());
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files(&session), before);
    assert!(session.redo());
    assert_eq!(files(&session), recoloured);
    assert_eq!(dir.contents(), on_disk);
}
