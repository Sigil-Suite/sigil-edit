// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 6.2 (#563), on the synthetic patient
//! written to a real folder: a save with *New SOP Instance UIDs for edited
//! files, references in loaded files updated* writes each edited file with
//! a new SOP Instance UID and its Media Storage SOP Instance UID, updates
//! the references to it in the loaded files, keeps every other UID, and
//! writes what its dry run and change log list, in place and as copies;
//! with *Keep existing UIDs*, every file keeps its UIDs. Nothing is written,
//! and nothing loaded changes, until the save runs.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sigiledit_dicom::{DicomFile, LoadMode, Value};
use sigiledit_model::workspace::display_path;
use sigiledit_model::{
    CommandKind, Edit, ElementPath, FileId, Location, ReferenceGraph, ReferenceHit, ReferenceScan,
    Source, StdFs, TargetKind, Workspace, scan_references,
};
use sigiledit_save::{
    SaveMode, SaveOptions, SavePlan, StdSaveFs, UidChoice, execute, plan, prepare,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0002,0003) Media Storage SOP Instance UID.
const MEDIA_STORAGE: u32 = 0x0002_0003;
/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// The UIDs no choice changes: Study Instance, Series Instance, Frame of
/// Reference and SOP Class.
const KEPT_UIDS: [u32; 4] = [0x0020_000D, 0x0020_000E, 0x0020_0052, 0x0008_0016];
/// The files the tests edit, relative to the session's folder.
const EDITED: [&[&str]; 2] = [&["ct", "ct-001.dcm"], &["rt", "rtplan-01.dcm"]];

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-uid-choice-{test}-{}",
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

    /// The backup folder, outside the session, so opening the session
    /// again does not open the backups.
    fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }

    /// The output folder of copies.
    fn out(&self) -> PathBuf {
        self.0.join("out")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`, with its bytes, by path.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(snapshot(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            out.insert(path, bytes);
        }
    }
    out
}

/// The folder at `dir`, opened.
fn open(dir: &Path) -> Workspace {
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    workspace
}

/// The synthetic patient in the test's session folder, opened, with
/// Institution Name edited in the [`EDITED`] files. Returns their ids.
fn opened_and_edited(dir: &TempDir) -> (Workspace, Vec<FileId>) {
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), &dir.session()).unwrap();
    let mut workspace = open(&dir.session());
    let edited: Vec<FileId> = EDITED
        .iter()
        .map(|parts| at(&workspace, &path(&dir.session(), parts)))
        .collect();
    let edits = edited
        .iter()
        .map(|&file| Edit::set_value(file, ElementPath::top(INSTITUTION_NAME), "EDITED"))
        .collect();
    workspace
        .apply(CommandKind::SetValue, edits, Source::User)
        .unwrap();
    (workspace, edited)
}

/// `parts` under `root`.
fn path(root: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// The open file at `path`.
fn at(workspace: &Workspace, path: &Path) -> FileId {
    workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(path.to_path_buf()))
        .unwrap_or_else(|| panic!("{} is open", path.display()))
        .id
}

/// Where the open file `file` was read from.
fn location(workspace: &Workspace, file: FileId) -> PathBuf {
    match &workspace.get(file).unwrap().location {
        Location::Disk(path) => path.clone(),
        Location::ZipEntry { .. } => panic!("not from a zip"),
    }
}

fn trimmed(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_matches(|c| c == '\0' || c == ' ')
        .to_owned()
}

/// The value of `tag` in `file`: in the meta group for a group 0002 tag,
/// else at the top of the body. Empty when absent.
fn value(file: &DicomFile, tag: u32) -> String {
    let set = if tag >> 16 == 0x0002 {
        &file.meta
    } else {
        &file.body
    };
    match set.get(tag).map(|element| &element.value) {
        Some(Value::Bytes(bytes)) => trimmed(bytes),
        _ => String::new(),
    }
}

/// The file at `path`, read whole from disk.
fn read(path: &Path) -> DicomFile {
    sigiledit_dicom::parse_bytes(&std::fs::read(path).unwrap(), LoadMode::Full)
        .expect("a whole Part 10 file")
}

/// The value of the referencing element `hit` names, in `file`.
fn reference(file: &DicomFile, hit: &ReferenceHit) -> String {
    match &hit
        .path
        .element(file)
        .expect("the reference is there")
        .value
    {
        Value::Bytes(bytes) => trimmed(bytes)
            .split('\\')
            .nth(hit.value)
            .unwrap_or_default()
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        other => panic!("not a value: {other:?}"),
    }
}

/// Each edited file with its SOP Instance UID and the references to it
/// in the loaded files, as loaded.
fn references(workspace: &Workspace, edited: &[FileId]) -> Vec<(FileId, String, ReferenceScan)> {
    edited
        .iter()
        .map(|&file| {
            let old = value(&workspace.get(file).unwrap().file, SOP_INSTANCE_UID);
            let scan = scan_references(workspace, TargetKind::SopInstance, &old, None);
            (file, old, scan)
        })
        .collect()
}

/// Every loaded file's own UIDs, as loaded, by id.
fn uids(workspace: &Workspace) -> BTreeMap<FileId, Vec<String>> {
    workspace
        .files()
        .iter()
        .map(|open| {
            let uids = std::iter::once(SOP_INSTANCE_UID)
                .chain(KEPT_UIDS)
                .chain([MEDIA_STORAGE])
                .map(|tag| value(&open.file, tag))
                .collect();
            (open.id, uids)
        })
        .collect()
}

/// The options with new SOP Instance UIDs, in `mode`, backups outside the
/// session and copies to the output folder.
fn new_uids(dir: &TempDir, mode: SaveMode) -> SaveOptions {
    SaveOptions {
        mode,
        backup_folder: Some(dir.backups()),
        output_folder: Some(dir.out()),
        uids: UidChoice::NewSop,
        uid_seed: 0x5167_0006_0002,
        ..SaveOptions::new("2026-12-08")
    }
}

/// The change log's new value of `tag` (its *(gggg,eeee)* start) in the
/// file shown as `file`.
fn logged(plan: &SavePlan, file: &str, tag: &str) -> Vec<String> {
    plan.change_log
        .iter()
        .filter(|row| row.file == file && row.tag.starts_with(tag))
        .map(|row| row.new.clone())
        .collect()
}

/// Checks the written files, `written` the path each loaded file was
/// written to: each edited file has a new SOP Instance UID, which its
/// Media Storage SOP Instance UID and every reference to it hold, as the
/// plan's change log and dry run list; every other UID is kept.
fn check_new_uids(
    workspace: &Workspace,
    plan: &SavePlan,
    scans: &[(FileId, String, ReferenceScan)],
    written: &dyn Fn(FileId) -> PathBuf,
) {
    let before = uids(workspace);
    let dry = plan.dry_run();
    for (file, old, scan) in scans {
        let target = written(*file);
        let on_disk = read(&target);
        let new = value(&on_disk, SOP_INSTANCE_UID);
        assert_ne!(&new, old);
        assert!(sigiledit_standard::vr::is_uid(&new), "{new}");
        assert_eq!(value(&on_disk, MEDIA_STORAGE), new);
        for (index, tag) in KEPT_UIDS.into_iter().enumerate() {
            assert_eq!(value(&on_disk, tag), before[file][1 + index], "{tag:08X}");
        }
        // The change log and the dry run list the UIDs written.
        let shown = display_path(&target);
        assert_eq!(
            logged(plan, &shown, "(0008,0018)"),
            std::slice::from_ref(&new)
        );
        assert_eq!(
            logged(plan, &shown, "(0002,0003)"),
            std::slice::from_ref(&new)
        );
        let name = target.file_name().unwrap().to_string_lossy().into_owned();
        for line in [
            format!("SOP Instance UID → {new}"),
            format!("Media Storage SOP Instance UID → {new}"),
        ] {
            assert!(
                dry.rows
                    .iter()
                    .any(|row| row.file == name && row.change == line),
                "{line} in {:?}",
                dry.rows
            );
        }
        // Every reference to the old UID holds the new one, and the
        // referencing file keeps its own UIDs.
        assert!(!scan.ambiguous());
        for hit in &scan.hits {
            let target = written(hit.file);
            let referencing = read(&target);
            assert_eq!(reference(&referencing, hit), new);
            assert_eq!(
                value(&referencing, SOP_INSTANCE_UID),
                before[&hit.file][0],
                "a referencing file keeps its own UID"
            );
            assert!(
                plan.change_log
                    .iter()
                    .any(|row| row.file == display_path(&target)
                        && row.tag.contains("Referenced SOP Instance UID")
                        && row.old == *old
                        && row.new == new),
                "the reference is logged"
            );
        }
    }
}

// @req-6.2 @integration
// Scenario: Assign new SOP Instance UIDs when saving in place
//   Given the synthetic patient is open and two files have a pending edit
//   When the user saves in place with new SOP Instance UIDs
//   Then each edited file is written with a new SOP Instance UID, followed
//   by its Media Storage SOP Instance UID, every reference to it in the
//   loaded files is updated, and nothing else changes
#[test]
fn saving_in_place_with_new_uids_writes_them_and_updates_references() {
    let dir = TempDir::new("in-place");
    let (workspace, edited) = opened_and_edited(&dir);
    let scans = references(&workspace, &edited);
    assert!(scans.iter().any(|(_, _, scan)| !scan.hits.is_empty()));
    let loaded: Vec<DicomFile> = workspace.files().iter().map(|o| o.file.clone()).collect();
    let pending = workspace.pending().len();
    let disk = snapshot(&dir.session());

    // Planned, and the dialog cancelled: nothing changes.
    let options = new_uids(&dir, SaveMode::InPlace);
    let planned = plan(&workspace, &options, &StdSaveFs);
    drop(planned);
    assert_eq!(snapshot(&dir.session()), disk);

    let plan = plan(&workspace, &options, &StdSaveFs);
    assert!(plan.can_execute());
    // The edited files and those whose references change, nothing else.
    let mut expected: Vec<FileId> = edited.clone();
    for (_, _, scan) in &scans {
        expected.extend(scan.hits.iter().map(|hit| hit.file));
    }
    expected.sort();
    expected.dedup();
    let mut planned: Vec<FileId> = plan.entries.iter().map(|e| e.file).collect();
    planned.sort();
    assert_eq!(planned, expected);
    assert_eq!(plan.dry_run().files_written, expected.len());

    execute(&plan, &workspace, &StdSaveFs, None).expect("the save is written");

    // The loaded data is as it was: the save only read it.
    let now: Vec<DicomFile> = workspace.files().iter().map(|o| o.file.clone()).collect();
    assert_eq!(now, loaded);
    assert_eq!(workspace.pending().len(), pending);

    check_new_uids(&workspace, &plan, &scans, &|file| {
        location(&workspace, file)
    });
    // Only the planned files changed on disk.
    let after = snapshot(&dir.session());
    for (path, bytes) in &disk {
        let changed = after[path] != *bytes;
        let written = plan.entries.iter().any(|entry| entry.target == *path);
        assert_eq!(changed, written, "{}", path.display());
    }
    // Opened again: no reference is broken, and the UIDs of the files not
    // edited are as they were.
    let reopened = open(&dir.session());
    assert_eq!(ReferenceGraph::build(&reopened).broken_count(), 0);
    let before = uids(&workspace);
    for open in workspace.files() {
        if edited.contains(&open.id) {
            continue;
        }
        let again = at(&reopened, &location(&workspace, open.id));
        assert_eq!(uids(&reopened)[&again], before[&open.id]);
    }
}

// @req-6.2 @integration
// Scenario: Assign new SOP Instance UIDs when writing copies
//   Given the synthetic patient is open and two files have a pending edit
//   When the user writes copies with new SOP Instance UIDs
//   Then the copies have the new UIDs and updated references, are named
//   by them, and the opened files are untouched
#[test]
fn writing_copies_with_new_uids_writes_them_and_leaves_the_originals() {
    let dir = TempDir::new("copies");
    let (workspace, edited) = opened_and_edited(&dir);
    let scans = references(&workspace, &edited);
    let disk = snapshot(&dir.session());

    // Every file copied, so the copies alone hold every reference.
    let options = SaveOptions {
        include_unedited: true,
        ..new_uids(&dir, SaveMode::Copies)
    };
    let plan = plan(&workspace, &options, &StdSaveFs);
    assert!(plan.can_execute(), "{:?}", plan.copies_blocked());
    assert!(!dir.out().exists(), "nothing is written by planning");
    let report = execute(&plan, &workspace, &StdSaveFs, None).expect("the copies are written");
    assert!(report.skipped.is_empty());

    let target = |file: FileId| {
        plan.entries
            .iter()
            .find(|entry| entry.file == file)
            .expect("the file is copied")
            .target
            .clone()
    };
    check_new_uids(&workspace, &plan, &scans, &target);
    // Named by the new UID, as the default pattern says.
    for &file in &edited {
        let path = target(file);
        let uid = value(&read(&path), SOP_INSTANCE_UID);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with(&format!("_{uid}.dcm")), "{name}");
    }
    assert_eq!(
        snapshot(&dir.session()),
        disk,
        "the originals are untouched"
    );
    // The copies hold no broken link to the files whose UIDs changed, and
    // the files not edited keep their UIDs.
    let copies = open(&dir.out());
    assert_eq!(ReferenceGraph::build(&copies).broken_count(), 0);
    let before = uids(&workspace);
    for open in workspace.files() {
        if !edited.contains(&open.id) {
            let copy = at(&copies, &target(open.id));
            assert_eq!(uids(&copies)[&copy], before[&open.id]);
        }
    }
}

// @req-6.2 @integration
// Scenario: Keep existing UIDs
//   Given the synthetic patient is open and two files have a pending edit
//   When the user saves in place keeping UIDs, the default
//   Then every file written has the UIDs and references it had
#[test]
fn keeping_uids_writes_them_as_they_were() {
    let dir = TempDir::new("keep");
    let (workspace, edited) = opened_and_edited(&dir);
    let scans = references(&workspace, &edited);
    let options = SaveOptions {
        backup_folder: Some(dir.backups()),
        ..SaveOptions::new("2026-12-08")
    };
    assert_eq!(options.uids, UidChoice::Keep);
    assert!(matches!(prepare(&workspace, &options), Cow::Borrowed(_)));
    let plan = plan(&workspace, &options, &StdSaveFs);
    assert_eq!(plan.entries.len(), edited.len());
    assert!(plan.dry_run().uid_notes.is_empty());
    execute(&plan, &workspace, &StdSaveFs, None).expect("the save is written");

    let before = uids(&workspace);
    for entry in &plan.entries {
        let on_disk = read(&entry.target);
        let shown: Vec<String> = std::iter::once(SOP_INSTANCE_UID)
            .chain(KEPT_UIDS)
            .chain([MEDIA_STORAGE])
            .map(|tag| value(&on_disk, tag))
            .collect();
        assert_eq!(shown, before[&entry.file]);
    }
    for (_, old, scan) in &scans {
        for hit in &scan.hits {
            let referencing = read(&location(&workspace, hit.file));
            assert_eq!(&reference(&referencing, hit), old);
        }
    }
    assert!(
        plan.change_log
            .iter()
            .all(|row| row.tag.starts_with("(0008,0080)"))
    );
}
