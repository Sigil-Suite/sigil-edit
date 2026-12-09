// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 3.4 (#540), on a real folder: private
//! elements show their Private Creator, and a user-supplied private
//! dictionary names them.
//!
//! Each test works in a temporary folder of its own and checks that opening
//! the files, loading the dictionary and listing the rows wrote nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_model::tags::{TagExpansion, TagRow, TagRowKind, load, rows};
use sigiledit_model::{FileId, StdFs, Workspace};
use test_corpus::{
    ACME_CREATOR, ACME_FILE, DEFAULT_SEED, acme_dictionary_csv, tag_tree_session, write_files,
};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-private-{test}-{}", std::process::id()));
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

/// The tag-tree session written to `dir` and opened from it.
fn open_session(dir: &TempDir) -> (Workspace, FileId) {
    write_files(tag_tree_session(DEFAULT_SEED), dir.path()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let acme = dir.path().join("ct").join("ct-001.dcm");
    let id = workspace
        .files()
        .iter()
        .find(|file| file.location == sigiledit_model::Location::Disk(acme.clone()))
        .unwrap_or_else(|| panic!("{ACME_FILE} is open"))
        .id;
    (workspace, id)
}

/// Every row of the file with every sequence and item open.
fn all_rows(workspace: &Workspace, id: FileId) -> Vec<TagRow> {
    let file = &workspace.get(id).unwrap().file;
    let mut expansion = TagExpansion::new();
    expansion.expand_all(file);
    rows(file, &expansion, workspace.private_dictionaries())
}

/// Whether `row` is a private data element: (gggg,xxee) in an odd group,
/// xx ≥ 0x10.
fn is_private_data(row: &TagRow) -> bool {
    if row.kind == TagRowKind::Item {
        return false;
    }
    let tag = row.path.levels.last().unwrap().tag;
    (tag >> 16) % 2 == 1 && tag & 0xFFFF >= 0x1000
}

fn row<'a>(rows: &'a [TagRow], tag: &str, depth: usize) -> &'a TagRow {
    rows.iter()
        .find(|row| row.tag == tag && row.depth == depth)
        .unwrap_or_else(|| panic!("no row {tag} at depth {depth}"))
}

/// @req-3.4: Private tags show their Private Creator.
#[test]
fn private_tags_show_their_private_creator() {
    let dir = TempDir::new("creator");
    let (workspace, id) = open_session(&dir);
    let before = dir.snapshot();

    let rows = all_rows(&workspace, id);
    let private: Vec<&TagRow> = rows.iter().filter(|row| is_private_data(row)).collect();
    // (0029,1001), (0029,1002), (0029,1003), (0029,1010), and (0029,1001)
    // inside the private sequence's item.
    let tags: Vec<(&str, usize)> = private
        .iter()
        .map(|row| (row.tag.as_str(), row.depth))
        .collect();
    assert_eq!(
        tags,
        [
            ("(0029,1001)", 0),
            ("(0029,1002)", 0),
            ("(0029,1003)", 0),
            ("(0029,1010)", 0),
            ("(0029,1001)", 2),
        ]
    );
    for row in &private {
        assert_eq!(row.creator, ACME_CREATOR, "{}", row.tag);
    }
    // The private sequence nests, its item beneath it.
    let sequence = row(&rows, "(0029,1010)", 0);
    assert_eq!(sequence.value, "1 item");
    assert!(sequence.open);
    assert!(rows.iter().any(|r| r.depth == 1 && r.name == "Item 1"));

    assert_eq!(dir.snapshot(), before, "nothing was written");
}

/// @req-3.4: A user-supplied private dictionary names private tags.
#[test]
fn a_user_supplied_private_dictionary_names_private_tags() {
    let dir = TempDir::new("dictionary");
    let (mut workspace, id) = open_session(&dir);
    let csv = dir.path().join("acme.csv");
    std::fs::write(&csv, acme_dictionary_csv()).unwrap();
    let before = dir.snapshot();

    let unnamed = all_rows(&workspace, id);
    assert_eq!(row(&unnamed, "(0029,1001)", 0).name, "Private");
    assert_eq!(row(&unnamed, "(0029,1003)", 0).vr, "UN");

    let dictionary = load(&csv, &StdFs).unwrap();
    assert_eq!(dictionary.len(), 4);
    workspace.add_private_dictionary(dictionary);

    let named = all_rows(&workspace, id);
    let shown = |tag: &str, depth: usize| {
        let row = row(&named, tag, depth);
        (row.name.clone(), row.keyword.clone(), row.vr.clone())
    };
    let expected =
        |name: &str, keyword: &str, vr: &str| (name.to_owned(), keyword.to_owned(), vr.to_owned());
    assert_eq!(
        shown("(0029,1001)", 0),
        expected("Acme Site Name", "AcmeSiteName", "LO")
    );
    assert_eq!(
        shown("(0029,1002)", 0),
        expected("Acme Dose Scale", "AcmeDoseScale", "DS")
    );
    // Written as UN in the file: the dictionary gives its VR, and its value
    // reads as text.
    assert_eq!(
        shown("(0029,1003)", 0),
        expected("Acme Laterality", "AcmeLaterality", "LO")
    );
    assert_eq!(row(&named, "(0029,1003)", 0).value, "LEFT");
    assert_eq!(
        shown("(0029,1010)", 0),
        expected("Acme Beam Sequence", "AcmeBeamSequence", "SQ")
    );
    // Inside the private sequence's item, by its own reservation.
    assert_eq!(shown("(0029,1001)", 2).0, "Acme Site Name");
    // Standard elements are as before.
    assert_eq!(
        row(&named, "(0010,0010)", 0).name,
        row(&unnamed, "(0010,0010)", 0).name
    );

    // A file that cannot be read is refused, and changes nothing.
    let missing = load(&dir.path().join("missing.csv"), &StdFs).unwrap_err();
    assert_eq!(missing.to_string(), "Could not read file");

    assert_eq!(dir.snapshot(), before, "nothing was written");
}
