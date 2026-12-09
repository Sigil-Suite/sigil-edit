// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for the web build's files (requirement 1.3, SE-45):
//! the save engine's all-or-nothing rules (9.6, SE-37) and its rule that a
//! failed write of copies leaves the output folder as it was (SE-38) hold
//! on the web build's [`WebVolume`] as they do on the disk. There is one
//! list of scenarios, each run on a real folder and on the volume, through
//! the same seams, [`FileSource`] and [`SaveFs`].

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sigiledit::web_fs::{Loaded, WebVolume};
use sigiledit_dicom::{ReadSeek, WriteError};
use sigiledit_model::{
    CommandKind, Edit, ElementPath, FileId, FileSource, FileStamp, Source, StdFs, Workspace,
};
use sigiledit_save::{
    ClashPolicy, JournalSpec, SaveFs, SaveMode, SaveOptions, SavePlan, SaveStep, StdSaveFs,
    TEMP_SUFFIX, execute, plan,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// The day the tests save on.
const DATE: &str = "2026-12-07";

/// Where a scenario's files are: a folder `patient` with the session in it
/// and an output folder `out` holding one file, `kept.dcm`, either on the
/// disk or in a [`WebVolume`].
trait Folders {
    /// What the files are opened from.
    fn source(&self) -> &dyn FileSource;
    /// What a save writes through.
    fn save_fs(&self) -> &dyn SaveFs;
    /// The folder the session is in.
    fn patient(&self) -> PathBuf;
    /// The output folder.
    fn out(&self) -> PathBuf;
    /// Where the journal goes.
    fn journal(&self) -> PathBuf;
    /// Every file under `dir`, by its path relative to `dir` with `/`
    /// separators, with its bytes.
    fn snapshot(&self, dir: &Path) -> BTreeMap<String, Vec<u8>>;
}

/// The session's files: each one's path relative to its folder, with `/`
/// separators, and its bytes.
fn session_files() -> Vec<(String, Vec<u8>)> {
    let spec = SessionSpec {
        ct_slices: 6,
        ..SessionSpec::SMALL
    };
    session(DEFAULT_SEED, &spec)
        .into_iter()
        .map(|file| (file.name.replace('\\', "/"), file.bytes))
        .collect()
}

/// A real folder of its own, removed when dropped.
struct OnDisk(PathBuf);

impl OnDisk {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-web-save-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = OnDisk(std::fs::canonicalize(&dir).unwrap());
        let files = session(
            DEFAULT_SEED,
            &SessionSpec {
                ct_slices: 6,
                ..SessionSpec::SMALL
            },
        );
        write_files(files, &dir.patient()).unwrap();
        std::fs::create_dir_all(dir.out()).unwrap();
        std::fs::write(dir.out().join("kept.dcm"), b"kept").unwrap();
        dir
    }
}

impl Drop for OnDisk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Folders for OnDisk {
    fn source(&self) -> &dyn FileSource {
        &StdFs
    }
    fn save_fs(&self) -> &dyn SaveFs {
        &StdSaveFs
    }
    fn patient(&self) -> PathBuf {
        self.0.join("patient")
    }
    fn out(&self) -> PathBuf {
        self.0.join("out")
    }
    fn journal(&self) -> PathBuf {
        self.0.join("data").join("save-journal.json")
    }
    fn snapshot(&self, dir: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let relative = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(relative, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }
}

/// The same folders, picked in the browser and read into a volume.
struct InVolume {
    volume: WebVolume,
    patient: PathBuf,
    out: PathBuf,
}

impl InVolume {
    fn new() -> Self {
        let volume = WebVolume::new();
        let patient = volume.new_root("patient");
        for (name, bytes) in session_files() {
            let path = name
                .split('/')
                .fold(patient.clone(), |path, part| path.join(part));
            // Each folder above the file, as the browser's walk lists it.
            let folders: Vec<PathBuf> = path
                .ancestors()
                .skip(1)
                .take_while(|folder| *folder != patient)
                .map(Path::to_path_buf)
                .collect();
            for folder in folders.into_iter().rev() {
                volume.load(&folder, Loaded::Folder);
            }
            volume.load(
                &path,
                Loaded::File {
                    bytes,
                    modified: None,
                },
            );
        }
        let out = volume.new_root("out");
        volume.load(
            &out.join("kept.dcm"),
            Loaded::File {
                bytes: b"kept".to_vec(),
                modified: None,
            },
        );
        InVolume {
            volume,
            patient,
            out,
        }
    }
}

impl Folders for InVolume {
    fn source(&self) -> &dyn FileSource {
        &self.volume
    }
    fn save_fs(&self) -> &dyn SaveFs {
        &self.volume
    }
    fn patient(&self) -> PathBuf {
        self.patient.clone()
    }
    fn out(&self) -> PathBuf {
        self.out.clone()
    }
    fn journal(&self) -> PathBuf {
        PathBuf::from("/").join("data").join("save-journal.json")
    }
    fn snapshot(&self, dir: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(volume: &WebVolume, root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for path in FileSource::list(volume, dir).unwrap() {
                if volume.kind(&path).unwrap() == sigiledit_model::open::EntryKind::Folder {
                    walk(volume, root, &path, out);
                } else {
                    let relative = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(relative, volume.read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.volume, dir, dir, &mut out);
        out
    }
}

/// The files of `folders`' session opened, and every file but one edited.
fn edited(folders: &dyn Folders) -> (Workspace, Vec<FileId>) {
    let mut workspace = Workspace::new();
    let report = workspace.open(&[folders.patient()], folders.source());
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let ids: Vec<FileId> = workspace.files().iter().map(|open| open.id).collect();
    let edited: Vec<FileId> = ids[..ids.len() - 1].to_vec();
    let edits = edited
        .iter()
        .map(|&id| Edit::set_value(id, ElementPath::top(INSTITUTION_NAME), "WEB"))
        .collect();
    workspace
        .apply(CommandKind::SetValue, edits, Source::User)
        .unwrap();
    (workspace, edited)
}

/// A step a failure is injected at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    WriteTemp,
    CopyBackup,
    Swap,
}

/// `inner`, failing at the `nth` call of `step`, counted from 0.
struct Failing<'a> {
    inner: &'a dyn SaveFs,
    step: Step,
    nth: usize,
    calls: RefCell<BTreeMap<Step, usize>>,
}

impl<'a> Failing<'a> {
    fn new(inner: &'a dyn SaveFs, step: Step, nth: usize) -> Self {
        Failing {
            inner,
            step,
            nth,
            calls: RefCell::default(),
        }
    }

    fn call(&self, step: Step) -> io::Result<()> {
        let mut calls = self.calls.borrow_mut();
        let count = calls.entry(step).or_default();
        let now = *count;
        *count += 1;
        if step == self.step && now == self.nth {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "permission denied",
            ))
        } else {
            Ok(())
        }
    }
}

impl SaveFs for Failing<'_> {
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        self.inner.stamp(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        self.inner.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }
    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        self.inner.open_source(path)
    }
    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        self.call(Step::WriteTemp)?;
        self.inner.write_temp(temp, write)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        self.inner.create_dir_all(dir)
    }
    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.call(Step::CopyBackup)?;
        self.inner.copy_backup(from, to)
    }
    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        self.call(Step::Swap)?;
        self.inner.swap(temp, target)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }
    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        self.inner.remove_dir(dir)
    }
    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        self.inner.read_back(path)
    }
    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_journal(path, bytes)
    }
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_private(path, bytes)
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_new(path, bytes)
    }
    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.inner.read_journal(path)
    }
    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_journal(path)
    }
}

/// Plans a save of `workspace` with `options` on `folders`.
fn planned(folders: &dyn Folders, workspace: &Workspace, options: &SaveOptions) -> SavePlan {
    let planned = plan(workspace, options, folders.save_fs());
    assert!(planned.can_execute(), "{:?}", planned.copies_blocked());
    planned
}

/// Copies to `folders`' output folder, kept as they are on a clash.
fn copies(folders: &dyn Folders) -> SaveOptions {
    let mut options = SaveOptions::new(DATE);
    options.mode = SaveMode::Copies;
    options.output_folder = Some(folders.out());
    options.clash = ClashPolicy::Skip;
    options
}

/// Whether any path in `snapshot` is a temporary file.
fn has_temporary(snapshot: &BTreeMap<String, Vec<u8>>) -> bool {
    snapshot
        .keys()
        .any(|path| path.split('/').any(|part| part.ends_with(TEMP_SUFFIX)))
}

// The scenarios, each run on the disk and on the volume.

/// 9.6: a save in place that fails at any step changes no file and leaves
/// no temporary file; the edits stay pending.
fn a_failed_save_in_place_changes_nothing(folders: &dyn Folders) {
    let (workspace, edited) = edited(folders);
    let before = folders.snapshot(&folders.patient());
    let options = SaveOptions::new(DATE);
    let save = planned(folders, &workspace, &options);
    assert_eq!(save.entries.len(), edited.len());
    let last = edited.len() - 1;
    for (step, nth, expected) in [
        (Step::WriteTemp, last, SaveStep::Temporary),
        (Step::CopyBackup, last, SaveStep::Backup),
        (Step::Swap, last, SaveStep::Swap),
    ] {
        let failing = Failing::new(folders.save_fs(), step, nth);
        let spec = JournalSpec {
            path: folders.journal(),
            started: std::time::UNIX_EPOCH,
        };
        let error = execute(&save, &workspace, &failing, Some(&spec)).expect_err("it fails");
        assert_eq!(error.step, expected, "at {step:?}");
        assert!(
            error.swapped.is_empty(),
            "at {step:?}: no file stays changed"
        );
        let after = folders.snapshot(&folders.patient());
        assert!(after == before, "at {step:?}: every file as it was");
        assert!(!has_temporary(&after), "at {step:?}");
        assert!(!folders.save_fs().exists(&folders.journal()), "at {step:?}");
        assert_eq!(workspace.pending().len(), 1, "the edit is still pending");
    }
}

/// 9.1, 9.6: a save in place writes every edited file, keeps a backup of
/// each, and leaves no temporary file and no journal.
fn a_save_in_place_writes_each_file_and_its_backup(folders: &dyn Folders) {
    let (workspace, edited) = edited(folders);
    let before = folders.snapshot(&folders.patient());
    let save = planned(folders, &workspace, &SaveOptions::new(DATE));
    let spec = JournalSpec {
        path: folders.journal(),
        started: std::time::UNIX_EPOCH,
    };
    let report = execute(&save, &workspace, folders.save_fs(), Some(&spec)).unwrap();
    assert_eq!(report.written.len(), edited.len());
    assert_eq!(report.backups.len(), edited.len());
    let after = folders.snapshot(&folders.patient());
    let changed = before
        .iter()
        .filter(|(path, bytes)| after.get(*path) != Some(*bytes))
        .count();
    assert_eq!(changed, edited.len(), "each edited file, and no other");
    let backups: Vec<_> = after
        .iter()
        .filter(|(path, _)| path.starts_with(".sigiledit-backups/2026-12-07/"))
        .collect();
    assert_eq!(backups.len(), edited.len());
    for (path, bytes) in backups {
        let original = path.trim_start_matches(".sigiledit-backups/2026-12-07/");
        assert_eq!(Some(bytes), before.get(original), "{path} is the original");
    }
    assert!(!has_temporary(&after));
    assert!(!folders.save_fs().exists(&folders.journal()));
}

/// SE-38: a write of copies that fails while moving them in leaves the
/// output folder as it was, and never changes an opened file.
fn a_failed_write_of_copies_leaves_the_output_folder_as_it_was(folders: &dyn Folders) {
    let (workspace, _) = edited(folders);
    let patient = folders.snapshot(&folders.patient());
    let out = folders.snapshot(&folders.out());
    let save = planned(folders, &workspace, &copies(folders));
    for (step, nth) in [(Step::WriteTemp, 2), (Step::Swap, 2)] {
        let failing = Failing::new(folders.save_fs(), step, nth);
        execute(&save, &workspace, &failing, None).expect_err("it fails");
        assert!(folders.snapshot(&folders.out()) == out, "at {step:?}");
        assert!(
            folders.snapshot(&folders.patient()) == patient,
            "at {step:?}"
        );
        let names = folders.save_fs().list(&folders.out()).unwrap();
        assert_eq!(names, ["kept.dcm"], "at {step:?}: no folder or file left");
    }
}

/// 9.3: copies are written to the output folder, beside what was there,
/// and the opened files are not changed.
fn a_write_of_copies_adds_the_copies(folders: &dyn Folders) {
    let (workspace, edited) = edited(folders);
    let patient = folders.snapshot(&folders.patient());
    let save = planned(folders, &workspace, &copies(folders));
    let report = execute(&save, &workspace, folders.save_fs(), None).unwrap();
    assert_eq!(report.copies.len(), edited.len());
    let out = folders.snapshot(&folders.out());
    assert_eq!(out.len(), edited.len() + 1);
    assert_eq!(out.get("kept.dcm").map(Vec::as_slice), Some(&b"kept"[..]));
    assert!(!has_temporary(&out));
    assert!(folders.snapshot(&folders.patient()) == patient);
}

/// Runs `scenario` on a real folder and on the volume.
fn on_both(test: &str, scenario: fn(&dyn Folders)) {
    scenario(&OnDisk::new(test));
    scenario(&InVolume::new());
}

// @req-9.6 @integration: SE-37's all-or-nothing save, on the web build's
// files as on the disk.
#[test]
fn a_failed_save_in_place_changes_nothing_on_the_disk_or_the_volume() {
    on_both("failed-in-place", a_failed_save_in_place_changes_nothing);
}

// @req-1.3 @integration
#[test]
fn a_save_in_place_writes_each_file_and_its_backup_on_the_disk_or_the_volume() {
    on_both("in-place", a_save_in_place_writes_each_file_and_its_backup);
}

// @req-9.3 @integration: SE-38's rule, on the web build's files as on the
// disk.
#[test]
fn a_failed_write_of_copies_leaves_the_output_folder_on_the_disk_or_the_volume() {
    on_both(
        "failed-copies",
        a_failed_write_of_copies_leaves_the_output_folder_as_it_was,
    );
}

// @req-1.3 @integration
#[test]
fn a_write_of_copies_adds_the_copies_on_the_disk_or_the_volume() {
    on_both("copies", a_write_of_copies_adds_the_copies);
}

// The web build keeps no journal: a save on the volume writes its journal
// only to the volume's private area, which is never flushed, and what a
// flush would write is the save's net effect alone: the edited files and
// their backups.
#[test]
fn on_the_volume_only_the_net_effect_is_flushed() {
    let folders = InVolume::new();
    let (workspace, edited) = edited(&folders);
    let save = planned(&folders, &workspace, &SaveOptions::new(DATE));
    let spec = JournalSpec {
        path: folders.journal(),
        started: std::time::UNIX_EPOCH,
    };
    execute(&save, &workspace, &folders.volume, Some(&spec)).unwrap();
    let changes = folders.volume.changes();
    let written: Vec<&Path> = changes.iter().map(|step| step.path()).collect();
    assert!(
        written
            .iter()
            .all(|path| path.starts_with(&folders.patient))
    );
    assert!(
        written
            .iter()
            .all(|path| !path.to_string_lossy().ends_with(TEMP_SUFFIX))
    );
    let files = changes
        .iter()
        .filter(|step| matches!(step, sigiledit::web_fs::Step::Write { .. }))
        .count();
    assert_eq!(files, 2 * edited.len(), "each file and its backup");
    folders.volume.commit(&[]);
    assert!(folders.volume.changes().is_empty());
}
