// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 4.7 (#551), on a real folder: a private
//! element added under a new Private Creator gets a free block reserved for
//! the creator and an element number inside it, as one pending command, and
//! nothing is written to disk.

use std::path::{Path, PathBuf};

use sigiledit_dicom::Value;
use sigiledit_model::{CommandKind, ElementPath, Source, StdFs, Workspace};
use test_corpus::{DEFAULT_SEED, PRIVATE_CREATOR, write_files};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sigiledit-add-{test}-{}", std::process::id()));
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

/// @req-4.7 @integration: A private element is added with its creator.
#[test]
fn a_private_element_under_a_new_creator_gets_a_free_block_and_a_number_in_it() {
    let dir = TempDir::new("private");
    // The corpus's CT, which reserves block 0x10 of group 0009.
    let corpus = test_corpus::generate(DEFAULT_SEED);
    write_files(corpus.files, dir.path()).unwrap();
    let on_disk = dir.path().join("good").join("ct-1.dcm");
    let mut workspace = Workspace::new();
    let report = workspace.open(std::slice::from_ref(&on_disk), &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let open = &workspace.files()[0];
    assert_eq!(open.location.file_name(), "ct-1.dcm");
    let ct = open.id;
    let bytes_before = std::fs::read(&on_disk).unwrap();
    let reserved = open.file.body.get(0x0009_0010).expect("a reservation");
    assert_eq!(
        reserved.value,
        Value::Bytes(PRIVATE_CREATOR.as_bytes().to_vec())
    );

    let target = workspace.add_target(ct, None).unwrap();
    let command = workspace
        .add_private_element(&target, 0x0009, "SIGIL TEST", "LO", Source::User)
        .unwrap()
        .clone();

    // The lowest free block, 0x11, is reserved for the creator, and the
    // element gets the lowest number in it.
    let file = &workspace.get(ct).unwrap().file;
    let reservation = file.body.get(0x0009_0011).expect("the new reservation");
    assert_eq!(reservation.value, Value::Bytes(b"SIGIL TEST".to_vec()));
    let element = file.body.get(0x0009_1100).expect("the new element");
    assert_eq!(element.private_creator.as_deref(), Some("SIGIL TEST"));
    assert_eq!(element.value, Value::Bytes(Vec::new()));
    // The corpus's own block keeps its creator.
    assert_eq!(
        file.body
            .get(0x0009_1001)
            .unwrap()
            .private_creator
            .as_deref(),
        Some(PRIVATE_CREATOR)
    );

    // One pending command, two lines, one undo.
    assert_eq!(command.kind, CommandKind::AddPrivateElement);
    assert_eq!(workspace.pending().len(), 1);
    let lines: Vec<&str> = command
        .description
        .lines
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "Private Creator: (absent) → SIGIL TEST");
    assert!(workspace.is_pending(ct, &ElementPath::top(0x0009_0011)));
    assert!(workspace.is_pending(ct, &ElementPath::top(0x0009_1100)));

    // Nothing was written.
    assert_eq!(std::fs::read(&on_disk).unwrap(), bytes_before);
    let original = workspace.original(ct).unwrap().clone();
    workspace.undo().unwrap();
    assert_eq!(workspace.get(ct).unwrap().file, original);
    assert!(workspace.pending().is_empty());
}
