// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 9.1 (#582), on a real folder: a save
//! in place writes each file through a temporary file and keeps a backup,
//! and a file changed on disk since it was opened is detected and not
//! overwritten until the user settles it.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Source, StdFs, Workspace};
use sigiledit_save::{SaveOptions, SaveStep, SaveWarning, StdSaveFs, TEMP_SUFFIX, execute, plan};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;
/// The day the tests save on.
const DATE: &str = "2026-12-07";

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-save-in-place-{test}-{}",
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

/// The small session in `dir`, opened.
fn opened(dir: &TempDir) -> Workspace {
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), dir.path()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    workspace
}

/// The open file at `ct/‹name›`.
fn ct(workspace: &Workspace, dir: &TempDir, name: &str) -> FileId {
    let path = dir.path().join("ct").join(name);
    workspace
        .files()
        .iter()
        .find(|open| open.location == sigiledit_model::Location::Disk(path.clone()))
        .expect("the CT is open")
        .id
}

/// Sets Institution Name in `file` to `value`, as one pending edit.
fn edit(workspace: &mut Workspace, file: FileId, value: &str) {
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                file,
                ElementPath::top(INSTITUTION_NAME),
                value,
            )],
            Source::User,
        )
        .unwrap();
}

/// Institution Name of the file at `path`, read whole from disk.
fn institution_name(path: &Path) -> String {
    let file = sigiledit_dicom::parse_bytes(&std::fs::read(path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file");
    match &file.body.get(INSTITUTION_NAME).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
        _ => panic!("a value"),
    }
}

/// Another program changes Institution Name in the file at `path` to
/// SYNTHETIX, keeping its length, and the file gets a modification time
/// other than the one it had, set rather than waited for, as some file
/// systems keep coarse times.
fn changed_by_another_program(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    // Manufacturer, then Institution Name, read SYNTHETIC: the second is
    // changed.
    let at = bytes
        .windows(b"SYNTHETIC".len())
        .enumerate()
        .filter(|(_, window)| *window == b"SYNTHETIC")
        .map(|(at, _)| at)
        .nth(1)
        .unwrap();
    bytes[at + 8] = b'X';
    std::fs::write(path, &bytes).unwrap();
    // A temporary, so it is closed at the end of the statement, before
    // anything else opens the file.
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000))
        .unwrap();
}

// @req-9.1 @integration
// Scenario: Save in place writes safely and keeps a backup
//   Given one file has a pending edit and backups are on, as by default
//   When the user saves in place
//   Then the file holds the new value
//   And a backup of the original exists
//   And no temporary file is left behind
#[test]
fn save_in_place_writes_safely_and_keeps_a_backup() {
    let dir = TempDir::new("writes-safely");
    let mut workspace = opened(&dir);
    let file = ct(&workspace, &dir, "ct-001.dcm");
    let target = dir.path().join("ct").join("ct-001.dcm");
    let original = std::fs::read(&target).unwrap();
    edit(&mut workspace, file, "SAVED IN PLACE");

    let options = SaveOptions::new(DATE);
    assert!(options.keep_backups, "backups are on by default");
    let planned = plan(&workspace, &options, &StdSaveFs);
    assert!(planned.can_execute());
    let report = execute(&planned, &workspace, &StdSaveFs, None).unwrap();
    assert_eq!(report.written, [file]);

    // The file holds the new value, whole.
    assert_eq!(institution_name(&target), "SAVED IN PLACE");
    // A backup of the original, in the dated folder beside it.
    let backup = dir
        .path()
        .join("ct")
        .join(".sigiledit-backups")
        .join(DATE)
        .join("ct-001.dcm");
    assert_eq!(report.backups, std::slice::from_ref(&backup));
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    // No temporary file is left behind.
    let temporary: Vec<PathBuf> = files_under(dir.path())
        .into_iter()
        .filter(|path| path.to_string_lossy().ends_with(TEMP_SUFFIX))
        .collect();
    assert!(temporary.is_empty(), "{temporary:?}");

    // Taken in again, the file is not taken for a change on disk, and it
    // can be edited and saved again: a second backup gets a name of its
    // own.
    workspace.reload_saved(file, &StdFs).unwrap();
    workspace.clear_history();
    edit(&mut workspace, file, "SAVED AGAIN");
    let again = plan(&workspace, &options, &StdSaveFs);
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    let report = execute(&again, &workspace, &StdSaveFs, None).unwrap();
    assert_eq!(institution_name(&target), "SAVED AGAIN");
    assert_eq!(
        report.backups,
        [backup.with_file_name("ct-001 (2).dcm")],
        "an existing backup is never overwritten"
    );
    assert_eq!(std::fs::read(&backup).unwrap(), original);
}

// @req-9.1 @integration
// Scenario: A file changed on disk since opening is detected
//   Given a file was modified by another program after SigilEdit opened it
//   When the user saves an edit to it in place
//   Then SigilEdit says the file changed on disk and asks before overwriting
#[test]
fn a_file_changed_on_disk_since_opening_is_detected() {
    let dir = TempDir::new("changed-on-disk");
    let mut workspace = opened(&dir);
    let first = ct(&workspace, &dir, "ct-001.dcm");
    let second = ct(&workspace, &dir, "ct-002.dcm");
    let first_path = dir.path().join("ct").join("ct-001.dcm");
    let second_path = dir.path().join("ct").join("ct-002.dcm");
    edit(&mut workspace, first, "MINE");
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                second,
                ElementPath::top(SERIES_DESCRIPTION),
                "RELOADED",
            )],
            Source::User,
        )
        .unwrap();
    changed_by_another_program(&first_path);
    changed_by_another_program(&second_path);
    let theirs = std::fs::read(&first_path).unwrap();
    let theirs_second = std::fs::read(&second_path).unwrap();

    // The plan names each file and when it changed, and holds the save.
    let mut options = SaveOptions::new(DATE);
    let planned = plan(&workspace, &options, &StdSaveFs);
    let changed: Vec<SaveWarning> = planned.changed().cloned().collect();
    assert_eq!(changed.len(), 2);
    let SaveWarning::ChangedOnDisk {
        file,
        name,
        modified,
        now,
        length_changed,
        ..
    } = changed[0].clone()
    else {
        unreachable!()
    };
    assert_eq!(file, first);
    assert_eq!(name, "ct-001.dcm");
    assert_eq!(
        modified,
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000))
    );
    assert!(!length_changed);
    assert!(changed[0].can_overwrite_anyway());
    assert_eq!(planned.unresolved(), [first, second]);
    let error = execute(&planned, &workspace, &StdSaveFs, None).unwrap_err();
    assert_eq!(error.step, SaveStep::Check);
    assert_eq!(
        std::fs::read(&first_path).unwrap(),
        theirs,
        "not overwritten"
    );
    assert_eq!(std::fs::read(&second_path).unwrap(), theirs_second);
    assert!(!dir.path().join("ct").join(".sigiledit-backups").exists());

    // *Overwrite anyway* for the first: still held by the second.
    options.overwrite_anyway.insert(first, now);
    assert_eq!(
        plan(&workspace, &options, &StdSaveFs).unresolved(),
        [second]
    );
    // *Reload and re-apply edits* for the second: read again, its edit
    // applied to the new content.
    let report = workspace.reload_file(second, &StdFs).unwrap();
    assert!(report.dropped.is_empty());
    let settled = plan(&workspace, &options, &StdSaveFs);
    assert!(settled.can_execute(), "{:?}", settled.unresolved());
    execute(&settled, &workspace, &StdSaveFs, None).unwrap();

    // The first holds the loaded content over their change, which is in
    // its backup.
    assert_eq!(institution_name(&first_path), "MINE");
    let backups = dir.path().join("ct").join(".sigiledit-backups").join(DATE);
    assert_eq!(std::fs::read(backups.join("ct-001.dcm")).unwrap(), theirs);
    // The second holds both their change and the edit.
    assert_eq!(institution_name(&second_path), "SYNTHETIX");
    let saved = sigiledit_dicom::parse_bytes(&std::fs::read(&second_path).unwrap(), LoadMode::Full)
        .unwrap();
    assert_eq!(
        saved.body.get(SERIES_DESCRIPTION).map(|e| &e.value),
        Some(&Value::Bytes(b"RELOADED".to_vec()))
    );
}
