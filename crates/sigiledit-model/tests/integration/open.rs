// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 2.1, on real folders: the synthetic
//! patient opens from every kind of input, and files that are not Part 10
//! files are skipped with their reasons. The workspace's list of open files
//! stands in for the patient tree, which comes with SE-20.
//!
//! Each test works in a temporary folder of its own and checks that opening
//! wrote nothing: the folder holds the same files, with the same bytes,
//! before and after.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_dicom::{DataSet, LoadMode, Value, parse_bytes};
use sigiledit_model::{Location, OpenReport, StdFs, Workspace};
use test_corpus::{CorpusFile, DEFAULT_SEED, SessionSpec};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-open-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Canonical, as the workspace's locations are.
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = name
            .split('/')
            .fold(self.0.clone(), |path, part| path.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn write_all(&self, folder: &str, files: &[CorpusFile]) {
        for file in files {
            self.write(&format!("{folder}/{}", file.name), &file.bytes);
        }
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

    /// Opens `paths` in `workspace`, checking that nothing was written.
    fn open(&self, workspace: &mut Workspace, paths: &[PathBuf]) -> OpenReport {
        let before = self.snapshot();
        let report = workspace.open(paths, &StdFs);
        assert_eq!(self.snapshot(), before, "opening wrote to disk");
        report
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(data_set: &DataSet, tag: u32) -> String {
    match data_set.get(tag).map(|e| &e.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

fn small() -> Vec<CorpusFile> {
    test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL)
}

/// The SOP Instance UIDs of `files`.
fn uids_of(files: &[CorpusFile]) -> BTreeSet<String> {
    files
        .iter()
        .map(|f| {
            let file = parse_bytes(&f.bytes, LoadMode::HeaderFirst).unwrap();
            text(&file.body, 0x0008_0018)
        })
        .collect()
}

/// The SOP Instance UIDs of the files open in `workspace`.
fn open_uids(workspace: &Workspace) -> BTreeSet<String> {
    workspace
        .files()
        .iter()
        .map(|f| text(&f.file.body, 0x0008_0018))
        .collect()
}

#[test]
fn the_synthetic_patient_opens_as_a_single_file() {
    let dir = TempDir::new("single-file");
    let files = small();
    let path = dir.write("one.dcm", &files[0].bytes);
    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, std::slice::from_ref(&path));
    assert_eq!(open_uids(&workspace), uids_of(&files[..1]));
    assert_eq!(workspace.files()[0].location, Location::Disk(path.clone()));
    assert_eq!(workspace.files()[0].file.mode, LoadMode::HeaderFirst);
    assert_eq!((report.opened, report.found), (1, 1));
    assert_eq!(report.root, path);
}

#[test]
fn the_synthetic_patient_opens_as_a_folder_with_subfolders() {
    let dir = TempDir::new("folder");
    let files = small();
    dir.write_all("patient", &files);
    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, &[dir.path().join("patient")]);
    assert_eq!(open_uids(&workspace), uids_of(&files));
    assert_eq!(report.opened, files.len());
    assert!(report.skipped.is_empty());
    assert!(workspace.files().iter().all(|f| f.bytes.is_none()));
}

#[test]
fn the_synthetic_patient_opens_as_a_zip_archive() {
    let dir = TempDir::new("zip");
    let files = small();
    let path = dir.write("patient.zip", &test_corpus::zip_of(&files));
    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, std::slice::from_ref(&path));
    assert_eq!(open_uids(&workspace), uids_of(&files));
    assert_eq!(report.opened, files.len());
    for (open, file) in workspace.files().iter().zip(&files) {
        assert_eq!(
            open.location,
            Location::ZipEntry {
                archive: path.clone(),
                entry: file.name.clone(),
            }
        );
        assert_eq!(open.bytes.as_deref(), Some(file.bytes.as_slice()));
    }
}

#[test]
fn the_synthetic_patient_opens_as_a_dicomdir() {
    let dir = TempDir::new("dicomdir");
    let files = small();
    dir.write_all("media", &files);
    let dicomdir = test_corpus::dicomdir(&files, &[]);
    let path = dir.write("media/DICOMDIR", &dicomdir.bytes);
    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, &[path]);
    assert_eq!(open_uids(&workspace), uids_of(&files));
    assert_eq!((report.opened, report.found), (files.len(), files.len()));
    assert!(report.skipped.is_empty());
}

#[test]
fn a_dicomdir_entry_whose_file_is_missing_is_skipped() {
    let dir = TempDir::new("dicomdir-missing");
    let files = small();
    dir.write_all("media", &files);
    let dicomdir = test_corpus::dicomdir(&files, &["CT/MISSING1"]);
    let path = dir.write("media/DICOMDIR", &dicomdir.bytes);
    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, &[path]);
    assert_eq!(open_uids(&workspace), uids_of(&files));
    let skipped: Vec<_> = report
        .skipped
        .iter()
        .map(|s| (s.location.clone(), s.reason.to_string()))
        .collect();
    assert_eq!(
        skipped,
        [(
            Location::Disk(dir.path().join("media").join("CT").join("MISSING1")),
            "Listed in DICOMDIR but not found".to_owned()
        )]
    );
    assert_eq!(report.found, files.len() + 1);
}

#[test]
fn files_that_are_not_part_10_are_skipped_with_their_reasons() {
    let dir = TempDir::new("skipped");
    let files = small();
    dir.write_all("patient", &files);
    let good = &files[0].bytes;
    // The good file's body alone: no preamble, `DICM` or meta group.
    let group_length = u32::from_le_bytes(good[140..144].try_into().unwrap()) as usize;
    let raw = &good[144 + group_length..];
    // A good CT cut short inside its Pixel Data.
    let truncated = &good[..good.len() - 64];
    dir.write("patient/notes.txt", b"Patient notes, not DICOM.\n");
    dir.write("patient/raw/raw_0001", raw);
    dir.write("patient/CT_0045.dcm", truncated);

    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, &[dir.path().join("patient")]);

    assert_eq!(open_uids(&workspace), uids_of(&files));
    let patient = dir.path().join("patient");
    let skipped: BTreeSet<_> = report
        .skipped
        .iter()
        .map(|s| (s.location.clone(), s.reason.to_string()))
        .collect();
    let expected: BTreeSet<_> = [
        ("notes.txt", "Not a DICOM Part 10 file"),
        ("raw/raw_0001", "No File Meta Information"),
        ("CT_0045.dcm", "File ends before its data does"),
    ]
    .into_iter()
    .map(|(name, reason)| {
        let path = name
            .split('/')
            .fold(patient.clone(), |p, part| p.join(part));
        (Location::Disk(path), reason.to_owned())
    })
    .collect();
    assert_eq!(skipped, expected);
    for skipped in &report.skipped {
        assert!(!workspace.contains(&skipped.location));
    }
    assert_eq!(report.opened, files.len());
    assert_eq!(report.found, files.len() + 3);
}

#[test]
fn opening_again_adds_and_never_loads_a_file_twice() {
    let dir = TempDir::new("again");
    let files = small();
    dir.write_all("patient", &files[..4]);
    let mut workspace = Workspace::new();
    dir.open(&mut workspace, &[dir.path().join("patient")]);
    assert_eq!(workspace.files().len(), 4);

    dir.write_all("patient", &files[4..]);
    let report = dir.open(&mut workspace, &[dir.path().join("patient")]);
    assert_eq!(report.opened, files.len() - 4);
    assert_eq!(open_uids(&workspace), uids_of(&files));

    let report = dir.open(&mut workspace, &[dir.path().join("patient")]);
    assert_eq!((report.opened, report.found), (0, 0));
    assert_eq!(workspace.files().len(), files.len());
}

#[test]
fn a_zip_inside_a_folder_opens_and_a_zip_inside_it_is_skipped() {
    let dir = TempDir::new("nested");
    let files = small();
    let path = dir.write(
        "export/archive.zip",
        &test_corpus::nested_zip(&files[..2], &files[2..]),
    );
    let mut workspace = Workspace::new();
    let report = dir.open(&mut workspace, &[dir.path().join("export")]);
    assert_eq!(open_uids(&workspace), uids_of(&files[..2]));
    let skipped: Vec<_> = report
        .skipped
        .iter()
        .map(|s| (s.location.clone(), s.reason.to_string()))
        .collect();
    assert_eq!(
        skipped,
        [(
            Location::ZipEntry {
                archive: path,
                entry: test_corpus::INNER_ZIP_NAME.to_owned()
            },
            "Not a DICOM Part 10 file".to_owned()
        )]
    );
}
