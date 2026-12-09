// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 9.3 (#583) and 6.5 (#566), on a real
//! folder: *Write copies* names each copy by the *File names* pattern,
//! follows the clash policy when a name is taken in the output folder, and
//! never writes a DICOMDIR.

use std::path::{Path, PathBuf};

use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Location, Source, StdFs, Workspace};
use sigiledit_save::{
    Action, ClashPolicy, Layout, SaveMode, SaveOptions, SavePlan, StdSaveFs, execute, plan,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-write-copies-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    /// The opened session's folder.
    fn session(&self) -> PathBuf {
        self.0.join("session")
    }

    /// The output folder.
    fn out(&self) -> PathBuf {
        self.0.join("out")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// Every file under `dir` with its bytes.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = files_under(dir)
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    files.sort();
    files
}

/// The small session in the test's session folder, with its DICOMDIR
/// when `with_dicomdir`, opened.
fn opened(dir: &TempDir, with_dicomdir: bool) -> Workspace {
    let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
    std::fs::create_dir_all(dir.session()).unwrap();
    if with_dicomdir {
        let index = test_corpus::dicomdir(&files, &[]);
        std::fs::write(dir.session().join("DICOMDIR"), index.bytes).unwrap();
    }
    write_files(files, &dir.session()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.session()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    workspace
}

/// The open file at `ct/‹name›`.
fn ct(workspace: &Workspace, dir: &TempDir, name: &str) -> FileId {
    let path = dir.session().join("ct").join(name);
    workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(path.clone()))
        .expect("the CT is open")
        .id
}

/// Sets `tag` in `file` to `value`, as one pending edit.
fn edit(workspace: &mut Workspace, file: FileId, tag: u32, value: &str) {
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(file, ElementPath::top(tag), value)],
            Source::User,
        )
        .unwrap();
}

/// The text of `tag` in the file at `path`, read whole from disk.
fn text(path: &Path, tag: u32) -> String {
    let file = sigiledit_dicom::parse_bytes(&std::fs::read(path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file");
    match &file.body.get(tag).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes)
            .trim_end_matches(['\0', ' '])
            .to_owned(),
        _ => panic!("a value"),
    }
}

/// Copies to the test's output folder with `options` changed by `change`.
fn copies(dir: &TempDir, change: impl FnOnce(&mut SaveOptions)) -> SaveOptions {
    let mut options = SaveOptions::new("2026-12-07");
    options.mode = SaveMode::Copies;
    options.output_folder = Some(dir.out());
    change(&mut options);
    options
}

/// The folder a copy of the session's first CT goes in, by *Patient /
/// Study / Series*.
fn ct_folder(dir: &TempDir) -> PathBuf {
    dir.out()
        .join("SYN-CORPUS-0001")
        .join("20260101")
        .join("1 CT")
}

/// Plans and writes, checking that the plan could run.
fn write(workspace: &Workspace, options: &SaveOptions) -> (SavePlan, sigiledit_save::SaveReport) {
    let plan = plan(workspace, options, &StdSaveFs);
    assert!(plan.can_execute(), "{:?}", plan.copies_blocked());
    let report = execute(&plan, workspace, &StdSaveFs, None).expect("the copies are written");
    (plan, report)
}

// @req-9.3 @integration
// Scenario: Naming patterns are applied
//   When the user writes copies with the pattern "{Modality}_{SOPInstanceUID}.dcm"
//   Then each output file is named with its modality and SOP Instance UID
#[test]
fn naming_patterns_are_applied() {
    let dir = TempDir::new("naming");
    let mut workspace = opened(&dir, false);
    let first = ct(&workspace, &dir, "ct-001.dcm");
    edit(&mut workspace, first, SOP_INSTANCE_UID, "1.2.3");
    let originals = snapshot(&dir.session());
    let options = copies(&dir, |options| {
        options.pattern = "{Modality}_{SOPInstanceUID}.dcm".to_owned();
    });
    let (_, report) = write(&workspace, &options);
    let copy = ct_folder(&dir).join("CT_1.2.3.dcm");
    assert_eq!(report.copies, std::slice::from_ref(&copy));
    assert_eq!(text(&copy, SOP_INSTANCE_UID), "1.2.3");
    assert_eq!(files_under(&dir.out()), [copy]);
    assert_eq!(
        snapshot(&dir.session()),
        originals,
        "the originals untouched"
    );
    // No temporary folder is left beside the output folder.
    let mut beside: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    beside.sort();
    assert_eq!(beside, ["out", "session"]);

    // A value with characters no file name may hold is made safe.
    let dir = TempDir::new("naming-safe");
    let mut workspace = opened(&dir, false);
    let first = ct(&workspace, &dir, "ct-001.dcm");
    edit(&mut workspace, first, SERIES_DESCRIPTION, "a/b:c*?");
    let options = copies(&dir, |options| {
        options.pattern = "{SeriesDescription}.dcm".to_owned();
    });
    let (_, report) = write(&workspace, &options);
    assert_eq!(report.copies, [ct_folder(&dir).join("a_b_c__.dcm")]);
    assert_eq!(text(&report.copies[0], SERIES_DESCRIPTION), "a/b:c*?");
}

/// The session opened with the first CT edited, and a file already in the
/// output folder where its copy goes: its path.
fn with_a_file_there(dir: &TempDir, workspace: &mut Workspace) -> PathBuf {
    let first = ct(workspace, dir, "ct-001.dcm");
    edit(workspace, first, INSTITUTION_NAME, "COPIED");
    let planned = plan(workspace, &copies(dir, |_| {}), &StdSaveFs);
    let there = planned.entries[0].target.clone();
    std::fs::create_dir_all(there.parent().unwrap()).unwrap();
    std::fs::write(&there, b"already here").unwrap();
    there
}

// @req-9.3 @integration
// Scenario Outline: Name clashes follow the chosen policy
//   Given the output folder already holds a file with the same name
//   When the user writes copies with clash policy "skip"
//   Then the existing file is kept and the skip is reported
#[test]
fn a_name_clash_with_skip_keeps_the_existing_file_and_reports_it() {
    let dir = TempDir::new("clash-skip");
    let mut workspace = opened(&dir, false);
    let there = with_a_file_there(&dir, &mut workspace);
    // Another edited file, so that something is written.
    let second = ct(&workspace, &dir, "ct-002.dcm");
    edit(&mut workspace, second, INSTITUTION_NAME, "COPIED");
    let options = copies(&dir, |options| options.clash = ClashPolicy::Skip);
    let (plan, report) = write(&workspace, &options);
    assert_eq!(plan.entries[0].action, Action::Skip);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].1, there);
    assert_eq!(std::fs::read(&there).unwrap(), b"already here");
    assert_eq!(report.copies.len(), 1);
    assert_eq!(text(&report.copies[0], INSTITUTION_NAME), "COPIED");
}

// @req-9.3 @integration
// Scenario Outline: Name clashes follow the chosen policy
//   Given the output folder already holds a file with the same name
//   When the user writes copies with clash policy "overwrite"
//   Then the existing file is replaced
#[test]
fn a_name_clash_with_overwrite_replaces_the_existing_file() {
    let dir = TempDir::new("clash-overwrite");
    let mut workspace = opened(&dir, false);
    let there = with_a_file_there(&dir, &mut workspace);
    let options = copies(&dir, |options| options.clash = ClashPolicy::Overwrite);
    let (_, report) = write(&workspace, &options);
    assert_eq!(report.copies, std::slice::from_ref(&there));
    assert_eq!(text(&there, INSTITUTION_NAME), "COPIED");
    assert_eq!(files_under(&dir.out()), [there]);
    let mut beside: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    beside.sort();
    assert_eq!(beside, ["out", "session"], "nothing left aside");
}

// @req-9.3 @integration
// Scenario Outline: Name clashes follow the chosen policy
//   Given the output folder already holds a file with the same name
//   When the user writes copies with clash policy "rename"
//   Then the new file gets a distinct name and both exist
#[test]
fn a_name_clash_with_rename_gives_the_new_file_a_distinct_name() {
    let dir = TempDir::new("clash-rename");
    let mut workspace = opened(&dir, false);
    let there = with_a_file_there(&dir, &mut workspace);
    let options = copies(&dir, |options| options.clash = ClashPolicy::RenameNew);
    let (_, report) = write(&workspace, &options);
    let name = there.file_name().unwrap().to_string_lossy().into_owned();
    let renamed = there.with_file_name(name.replace(".dcm", " (2).dcm"));
    assert_eq!(report.copies, std::slice::from_ref(&renamed));
    assert_eq!(std::fs::read(&there).unwrap(), b"already here");
    assert_eq!(text(&renamed, INSTITUTION_NAME), "COPIED");
}

// @req-6.5 @integration
// Scenario: Write copies never copies a stale DICOMDIR
//   Given the patient was opened from a DICOMDIR and has UID changes pending
//   When the user writes copies
//   Then the output folder contains no DICOMDIR that lists the old UIDs
#[test]
fn write_copies_never_copies_a_stale_dicomdir() {
    for layout in [Layout::PatientStudySeries, Layout::MirrorSource] {
        let dir = TempDir::new(&format!("dicomdir-{layout:?}"));
        let mut workspace = opened(&dir, true);
        assert_eq!(workspace.dicomdirs().len(), 1, "the DICOMDIR is open");
        let first = ct(&workspace, &dir, "ct-001.dcm");
        edit(&mut workspace, first, SOP_INSTANCE_UID, "2.25.42");
        let options = copies(&dir, |options| {
            options.layout = layout;
            options.include_unedited = true;
        });
        let (plan, _) = write(&workspace, &options);
        assert_eq!(plan.entries.len(), workspace.files().len());
        let written = files_under(&dir.out());
        assert_eq!(written.len(), workspace.files().len(), "{layout:?}");
        for path in written {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            assert!(!name.eq_ignore_ascii_case("DICOMDIR"), "{layout:?}: {name}");
            let file =
                sigiledit_dicom::parse_bytes(&std::fs::read(&path).unwrap(), LoadMode::HeaderFirst)
                    .unwrap();
            assert!(
                !sigiledit_model::open::is_dicomdir(&file),
                "{layout:?}: {name} is a DICOMDIR"
            );
        }
        assert!(dir.session().join("DICOMDIR").exists(), "left where it was");
    }
}
