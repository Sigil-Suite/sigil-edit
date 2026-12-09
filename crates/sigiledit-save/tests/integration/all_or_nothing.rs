// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 9.6 (#586), all-or-nothing saves, on a
//! real folder: 20 files are saved in place with the 12th failing, or the
//! app "crashing" (a panic, caught), at each step, and the disk and the
//! journal are checked afterwards, and again after the next launch's
//! recovery.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use sigiledit_dicom::{ReadSeek, WriteError};
use sigiledit_model::{
    CommandKind, Edit, ElementPath, FileId, FileStamp, Source, StdFs, Workspace,
};
use sigiledit_save::{
    JournalSpec, Recovered, SaveError, SaveFs, SaveOptions, SavePlan, SaveStep, StdSaveFs,
    TEMP_SUFFIX, execute, plan, recover,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// The day the tests save on.
const DATE: &str = "2026-12-07";
/// How many files the save writes, and which of them fails, counted from 0.
const FILES: usize = 20;
const TWELFTH: usize = 11;

/// A new, empty folder for one test, removed when dropped: the session in
/// `patient/`, the app's data folder, where the journal goes, in `data/`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-all-or-nothing-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn patient(&self) -> PathBuf {
        self.0.join("patient")
    }

    fn journal(&self) -> PathBuf {
        self.0.join("data").join("save-journal.json")
    }

    fn spec(&self) -> JournalSpec {
        JournalSpec {
            path: self.journal(),
            started: std::time::SystemTime::now(),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`, by its path relative to `dir` with `/`
/// separators, with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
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

/// The temporary files under `dir`.
fn temporary_files(dir: &Path) -> Vec<String> {
    snapshot(dir)
        .into_keys()
        .filter(|path| path.ends_with(TEMP_SUFFIX))
        .collect()
}

/// A session of 21 files in several folders, the first 20 in load order
/// edited, and the plan to save them in place with backups turned off.
fn edited(dir: &TempDir) -> (Workspace, SavePlan) {
    let spec = SessionSpec {
        ct_slices: 14,
        ..SessionSpec::SMALL
    };
    write_files(session(DEFAULT_SEED, &spec), &dir.patient()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.patient()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert!(workspace.files().len() > FILES);
    let ids: Vec<FileId> = workspace
        .files()
        .iter()
        .take(FILES)
        .map(|open| open.id)
        .collect();
    let edits = ids
        .iter()
        .map(|&id| Edit::set_value(id, ElementPath::top(INSTITUTION_NAME), "ALL OR NOTHING"))
        .collect();
    workspace
        .apply(CommandKind::SetValue, edits, Source::User)
        .unwrap();
    // Backups turned off: a save of several files in place keeps them all
    // the same.
    let options = SaveOptions {
        keep_backups: false,
        ..SaveOptions::new(DATE)
    };
    let planned = plan(&workspace, &options, &StdSaveFs);
    assert_eq!(planned.entries.len(), FILES);
    assert!(planned.can_execute());
    (workspace, planned)
}

/// A step a failure is injected at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    WriteTemp,
    ReadBack,
    CopyBackup,
    Swap,
    RemoveJournal,
}

/// What happens at the injected step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Injected {
    /// It fails with an error.
    Fails,
    /// The app is killed there: a panic, before the step does anything.
    Crashes,
    /// A read-back returns bytes other than those on disk.
    ReadsOtherwise,
}

/// The real disk, with `injected` happening at the `nth` call of `step`,
/// counted from 0.
struct InjectFs {
    step: Step,
    nth: usize,
    injected: Injected,
    calls: RefCell<BTreeMap<Step, usize>>,
}

impl InjectFs {
    fn new(step: Step, nth: usize, injected: Injected) -> Self {
        InjectFs {
            step,
            nth,
            injected,
            calls: RefCell::default(),
        }
    }

    /// Counts a call of `step`: whether it is the one to inject at.
    fn hit(&self, step: Step) -> bool {
        let mut calls = self.calls.borrow_mut();
        let count = calls.entry(step).or_default();
        let now = *count;
        *count += 1;
        step == self.step && now == self.nth
    }

    /// Fails or crashes at the call to inject at.
    fn call(&self, step: Step) -> io::Result<()> {
        if self.hit(step) {
            match self.injected {
                Injected::Crashes => panic!("injected crash at {step:?}"),
                Injected::Fails => return Err(io::Error::other("injected failure")),
                Injected::ReadsOtherwise => {}
            }
        }
        Ok(())
    }
}

impl SaveFs for InjectFs {
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        StdSaveFs.stamp(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        StdSaveFs.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        StdSaveFs.exists(path)
    }
    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        StdSaveFs.open_source(path)
    }
    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        self.call(Step::WriteTemp)?;
        StdSaveFs.write_temp(temp, write)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        StdSaveFs.create_dir_all(dir)
    }
    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.call(Step::CopyBackup)?;
        StdSaveFs.copy_backup(from, to)
    }
    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        self.call(Step::Swap)?;
        StdSaveFs.swap(temp, target)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdSaveFs.remove_file(path)
    }
    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        StdSaveFs.remove_dir(dir)
    }
    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        let otherwise = self.step == Step::ReadBack && self.injected == Injected::ReadsOtherwise;
        if otherwise {
            if self.hit(Step::ReadBack) {
                let mut bytes = Vec::new();
                StdSaveFs.read_back(path)?.read_to_end(&mut bytes)?;
                let at = bytes.len() / 2;
                bytes[at] ^= 0xff;
                return Ok(Box::new(Cursor::new(bytes)));
            }
        } else {
            self.call(Step::ReadBack)?;
        }
        StdSaveFs.read_back(path)
    }
    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdSaveFs.write_journal(path, bytes)
    }
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdSaveFs.write_private(path, bytes)
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdSaveFs.write_new(path, bytes)
    }
    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        StdSaveFs.read_journal(path)
    }
    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        self.call(Step::RemoveJournal)?;
        StdSaveFs.remove_journal(path)
    }
}

/// Saves `planned` on `fs`, which fails.
fn failed_save(
    dir: &TempDir,
    workspace: &Workspace,
    planned: &SavePlan,
    fs: &InjectFs,
) -> SaveError {
    execute(planned, workspace, fs, Some(&dir.spec())).expect_err("the save fails")
}

/// Saves `planned` on `fs`, which crashes.
fn crashed_save(dir: &TempDir, workspace: &Workspace, planned: &SavePlan, fs: &InjectFs) {
    let spec = dir.spec();
    let crashed = catch_unwind(AssertUnwindSafe(|| {
        execute(planned, workspace, fs, Some(&spec))
    }));
    assert!(crashed.is_err(), "the save crashes");
}

/// The 12th file's name, as the error names it.
fn twelfth(planned: &SavePlan) -> String {
    planned.entries[TWELFTH].source.file_name()
}

/// The disk is as before the save: every file byte-identical, no
/// temporary file, no journal.
fn assert_unchanged(dir: &TempDir, before: &BTreeMap<String, Vec<u8>>, what: &str) {
    let after = snapshot(&dir.patient());
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>(),
        "{what}: the same files"
    );
    assert!(after == *before, "{what}: every file byte-identical");
    assert!(temporary_files(&dir.patient()).is_empty(), "{what}");
    assert!(!dir.journal().exists(), "{what}: no journal");
}

// @req-9.6 @integration
// Scenario: A failed multi-file save leaves disk unchanged
//   Given 20 files have pending edits
//   And writing the 12th file will fail
//   When the user saves in place
//   Then the save reports the failure
//   And all 20 files on disk are identical to before the save
//   And no temporary files remain
#[test]
fn a_failed_multi_file_save_leaves_disk_unchanged() {
    let dir = TempDir::new("failed");
    let (workspace, planned) = edited(&dir);
    let before = snapshot(&dir.patient());
    let pending = workspace.pending().len();

    for (step, injected, expected) in [
        (Step::WriteTemp, Injected::Fails, SaveStep::Temporary),
        (Step::ReadBack, Injected::Fails, SaveStep::Verify),
        (Step::ReadBack, Injected::ReadsOtherwise, SaveStep::Verify),
        (Step::CopyBackup, Injected::Fails, SaveStep::Backup),
        (Step::Swap, Injected::Fails, SaveStep::Swap),
    ] {
        let what = format!("{step:?} {injected:?}");
        let fs = InjectFs::new(step, TWELFTH, injected);
        let error = failed_save(&dir, &workspace, &planned, &fs);
        assert_eq!(error.file, Some(twelfth(&planned)), "{what}");
        assert_eq!(error.step, expected, "{what}");
        assert!(error.swapped.is_empty(), "{what}");
        assert_eq!(
            error.to_string(),
            format!(
                "Couldn't write {}: {}, while {}. No file was changed, and your edits are still pending.",
                twelfth(&planned),
                error.reason,
                expected.doing()
            )
        );
        assert_unchanged(&dir, &before, &what);
        assert_eq!(workspace.pending().len(), pending, "{what}: still pending");
    }

    // A failure at each swap in turn.
    for nth in 0..FILES {
        let fs = InjectFs::new(Step::Swap, nth, Injected::Fails);
        let error = failed_save(&dir, &workspace, &planned, &fs);
        assert_eq!(error.file, Some(planned.entries[nth].source.file_name()));
        assert_unchanged(&dir, &before, &format!("swap {nth}"));
    }
}

// @req-9.6 @integration: a journal that cannot be removed once the save is
// done leaves the save done, and the next launch removes it with no
// change.
#[test]
fn journal_cleanup_failure() {
    let dir = TempDir::new("cleanup");
    let (workspace, planned) = edited(&dir);
    let fs = InjectFs::new(Step::RemoveJournal, 0, Injected::Fails);
    let report = execute(&planned, &workspace, &fs, Some(&dir.spec())).unwrap();
    assert_eq!(report.written.len(), FILES);
    assert!(report.journal_kept.is_some());
    assert!(dir.journal().exists());
    let saved = snapshot(&dir.patient());
    assert!(temporary_files(&dir.patient()).is_empty());

    let outcome = recover(&dir.journal(), &StdSaveFs).expect("a journal");
    assert!(outcome.is_silent());
    assert_eq!(snapshot(&dir.patient()), saved, "no change");
    assert!(!dir.journal().exists());
}

/// The bytes each file of the save was to hold, read after a crash at the
/// 12th swap: the files swapped in, then the temporary files of the rest.
fn intended(planned: &SavePlan) -> Vec<Vec<u8>> {
    planned
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let path = if index < TWELFTH {
                &entry.target
            } else {
                &entry.temp
            };
            std::fs::read(path).unwrap()
        })
        .collect()
}

fn targets(planned: &SavePlan) -> Vec<Vec<u8>> {
    planned
        .entries
        .iter()
        .map(|entry| std::fs::read(&entry.target).unwrap())
        .collect()
}

// @req-9.6 @integration
// Scenario: A crash during the swap is finished or rolled back on next launch
//   Given a multi-file in-place save was interrupted while swapping files
//   When the user starts SigilEdit again
//   Then it reports the interrupted save and completes it or rolls it back
//   from backups
//   And afterwards every file is entirely in its old state or entirely in
//   its new state, all the same way
#[test]
fn a_crash_during_the_swap_is_finished_or_rolled_back() {
    // Every temporary file left is whole: the save is finished.
    let dir = TempDir::new("crash-finish");
    let (workspace, planned) = edited(&dir);
    let originals = targets(&planned);
    let fs = InjectFs::new(Step::Swap, TWELFTH, Injected::Crashes);
    crashed_save(&dir, &workspace, &planned, &fs);
    let new = intended(&planned);
    let now = targets(&planned);
    let replaced = (0..FILES).filter(|&i| now[i] != originals[i]).count();
    assert_eq!(replaced, TWELFTH, "11 files new, 9 old");
    assert!(dir.journal().exists());

    let outcome = recover(&dir.journal(), &StdSaveFs).expect("a journal");
    assert_eq!(outcome.recovered, Recovered::Finished { silent: false });
    assert_eq!(outcome.files, FILES);
    assert_eq!(targets(&planned), new, "every file new");
    assert!(temporary_files(&dir.patient()).is_empty());
    assert!(!dir.journal().exists());
    drop(dir);

    // A temporary file is missing: the save is rolled back.
    let dir = TempDir::new("crash-roll-back");
    let (workspace, planned) = edited(&dir);
    let originals = targets(&planned);
    let fs = InjectFs::new(Step::Swap, TWELFTH, Injected::Crashes);
    crashed_save(&dir, &workspace, &planned, &fs);
    std::fs::remove_file(&planned.entries[FILES - 1].temp).unwrap();

    let outcome = recover(&dir.journal(), &StdSaveFs).expect("a journal");
    assert_eq!(outcome.recovered, Recovered::RolledBack);
    assert_eq!(targets(&planned), originals, "every file old");
    assert!(temporary_files(&dir.patient()).is_empty());
    assert!(!dir.journal().exists());
    // The backups are kept.
    for entry in &planned.entries {
        assert!(entry.backup.as_ref().unwrap().exists());
    }
    drop(dir);

    // A temporary file and the backup of a file swapped in are both
    // missing: nothing is guessed, and the journal and backups are kept.
    let dir = TempDir::new("crash-unrecoverable");
    let (workspace, planned) = edited(&dir);
    let fs = InjectFs::new(Step::Swap, TWELFTH, Injected::Crashes);
    crashed_save(&dir, &workspace, &planned, &fs);
    let temp = planned.entries[FILES - 1].temp.clone();
    let backup = planned.entries[0].backup.clone().unwrap();
    std::fs::remove_file(&temp).unwrap();
    std::fs::remove_file(&backup).unwrap();
    let left = snapshot(&dir.patient());

    let outcome = recover(&dir.journal(), &StdSaveFs).expect("a journal");
    assert_eq!(
        outcome.recovered,
        Recovered::Unrecoverable {
            missing: vec![temp, backup],
            reason: None,
        }
    );
    assert_eq!(snapshot(&dir.patient()), left, "nothing changed");
    assert!(dir.journal().exists(), "the journal is kept");
    drop(dir);

    // A crash at the 12th temporary write: nothing was replaced, and the
    // next launch cleans up.
    let dir = TempDir::new("crash-preparing");
    let (workspace, planned) = edited(&dir);
    let before = snapshot(&dir.patient());
    let fs = InjectFs::new(Step::WriteTemp, TWELFTH, Injected::Crashes);
    crashed_save(&dir, &workspace, &planned, &fs);
    assert_eq!(temporary_files(&dir.patient()).len(), TWELFTH);

    let outcome = recover(&dir.journal(), &StdSaveFs).expect("a journal");
    assert_eq!(outcome.recovered, Recovered::CleanedUp);
    assert_unchanged(&dir, &before, "after cleaning up");
}

// @req-9.6 @integration: backups are written for a save in place of
// several files even when they are turned off.
#[test]
fn backups_are_forced_for_a_multi_file_save() {
    let dir = TempDir::new("forced");
    let (workspace, planned) = edited(&dir);
    assert!(!planned.options.keep_backups);
    assert!(planned.backups_forced());
    let originals = targets(&planned);
    let report = execute(&planned, &workspace, &StdSaveFs, Some(&dir.spec())).unwrap();
    assert_eq!(report.backups.len(), FILES);
    for (entry, original) in planned.entries.iter().zip(&originals) {
        let backup = entry.backup.as_ref().unwrap();
        let relative = backup
            .strip_prefix(dir.patient())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        assert!(
            relative.starts_with(&format!(".sigiledit-backups/{DATE}/")),
            "{relative}"
        );
        assert_eq!(&std::fs::read(backup).unwrap(), original);
    }
    assert!(!dir.journal().exists());
}
