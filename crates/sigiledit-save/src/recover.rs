// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finishing or rolling back, at the next launch, a save that was
//! interrupted (requirement 9.6), from the journal it left
//! ([`crate::journal`]).
//!
//! [`recover()`] reads the disk as well as the journal: a file counts as
//! swapped in when it holds what the journal says was written (its length
//! and SHA-256), and a temporary file counts only when it is whole. It
//! checks everything before it changes anything:
//!
//! - **Preparing.** No file was replaced: the temporary files, the backups
//!   made and the folders made for them are removed. *Cleaned up.*
//! - **Swapping, finish.** When every file not yet swapped in has its
//!   temporary file, whole, the rest are swapped in. *Finished.*
//! - **Swapping, roll back.** Otherwise, when every file swapped in has its
//!   backup, those files are restored from it and the temporary files
//!   removed. *Rolled back.* The backups are kept: they are the originals.
//! - **Rolling back.** The rollback the save began is carried on.
//! - **Neither.** Nothing is changed, and the journal and the backups are
//!   kept. *Unrecoverable*, with the files missing.
//!
//! Afterwards every file of the save is either all old or all new, and the
//! journal is removed, unless the outcome is *Unrecoverable*. A journal
//! whose files are all swapped in, with no temporary file left, is that of
//! a save that was done but could not remove it: it is removed and nothing
//! is reported. A journal this build cannot read is reported and kept.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::execute::{hex, restore};
use crate::fs::SaveFs;
use crate::journal::{Journal, JournalFile, Phase};

/// What [`recover()`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recovered {
    /// The save had not replaced any file: what it made was removed.
    CleanedUp,
    /// The save was finished: every file holds the saved edits. `silent`
    /// when it had been done and only its journal was left, which is not
    /// reported.
    Finished {
        /// Whether there was nothing to do but remove the journal.
        silent: bool,
    },
    /// The save was rolled back from the backups: every file is as it was
    /// before.
    RolledBack,
    /// The save could be neither finished nor rolled back: nothing was
    /// changed, or a step failed partway, and the journal and backups are
    /// kept.
    Unrecoverable {
        /// The temporary files and backups missing, or not whole.
        missing: Vec<PathBuf>,
        /// Why a step failed, when one did.
        reason: Option<String>,
    },
    /// The journal could not be read, for the reason given: it is kept,
    /// and nothing was changed.
    Unreadable(String),
}

/// What [`recover()`] did, and to which save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryOutcome {
    /// What was done.
    pub recovered: Recovered,
    /// How many files the save wrote.
    pub files: usize,
    /// When the save started; `None` when the journal could not be read.
    pub started: Option<SystemTime>,
    /// The save's backup folder.
    pub backup_folder: Option<PathBuf>,
}

impl RecoveryOutcome {
    /// Whether there is nothing to tell the user.
    pub fn is_silent(&self) -> bool {
        self.recovered == Recovered::Finished { silent: true }
    }
}

/// Whether the file at `path` holds what the journal says `file` was
/// written as. Its handle is closed when it returns.
fn holds_written(fs: &dyn SaveFs, path: &Path, file: &JournalFile) -> bool {
    let Some(sha256) = &file.sha256 else {
        return false;
    };
    let Ok(mut read) = fs.read_back(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut len = 0u64;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match read.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&chunk[..n]);
                len += n as u64;
            }
            Err(_) => return false,
        }
    }
    len == file.len && hex(hasher) == *sha256
}

/// One file of the save, as the disk has it now.
struct Found {
    /// It holds what was written: swapped in.
    new: bool,
    /// Its temporary file is there.
    temp_there: bool,
    /// Its temporary file is there and whole.
    temp_whole: bool,
    /// Its backup is there.
    backup_there: bool,
}

/// Finishes or rolls back the save whose journal is at `journal`: see the
/// module documentation. `None` when there is no journal.
pub fn recover(journal: &Path, fs: &dyn SaveFs) -> Option<RecoveryOutcome> {
    let unreadable = |reason: String| RecoveryOutcome {
        recovered: Recovered::Unreadable(reason),
        files: 0,
        started: None,
        backup_folder: None,
    };
    let record = match fs.read_journal(journal) {
        Ok(Some(bytes)) => match Journal::from_json(&bytes) {
            Ok(record) => record,
            Err(error) => return Some(unreadable(error.to_string())),
        },
        Ok(None) => return None,
        Err(error) => return Some(unreadable(error.to_string())),
    };
    let recovered = match record.phase {
        Phase::Preparing => clean_up(&record, fs),
        Phase::Swapping | Phase::RollingBack => finish_or_roll_back(&record, fs),
    };
    if !matches!(recovered, Recovered::Unrecoverable { .. }) {
        // Should this fail, the next launch finds the disk as this one
        // leaves it, and comes to the same outcome.
        let _ = fs.remove_journal(journal);
    }
    Some(RecoveryOutcome {
        recovered,
        files: record.files.len(),
        started: Some(record.started),
        backup_folder: record.backup_folder.clone(),
    })
}

/// A save interrupted before any swap: removes its temporary files, the
/// backups it recorded and the folders it made for them, best effort.
fn clean_up(record: &Journal, fs: &dyn SaveFs) -> Recovered {
    for file in &record.files {
        if fs.exists(&file.temp) {
            let _ = fs.remove_file(&file.temp);
        }
        if matches!(
            file.state,
            crate::journal::FileState::BackingUp | crate::journal::FileState::BackedUp
        ) && let Some(backup) = &file.backup
            && fs.exists(backup)
        {
            let _ = fs.remove_file(backup);
        }
    }
    for folder in record.folders.iter().rev() {
        let _ = fs.remove_dir(folder);
    }
    Recovered::CleanedUp
}

/// A save interrupted while swapping or rolling back: see the module
/// documentation.
fn finish_or_roll_back(record: &Journal, fs: &dyn SaveFs) -> Recovered {
    let found: Vec<Found> = record
        .files
        .iter()
        .map(|file| {
            let temp_there = fs.exists(&file.temp);
            Found {
                new: holds_written(fs, &file.target, file),
                temp_there,
                temp_whole: temp_there && holds_written(fs, &file.temp, file),
                backup_there: file.backup.as_deref().is_some_and(|path| fs.exists(path)),
            }
        })
        .collect();
    let pairs = || record.files.iter().zip(&found);

    if found.iter().all(|f| f.new && !f.temp_there) {
        return Recovered::Finished { silent: true };
    }

    // Finish: every file not swapped in has its temporary file, whole.
    let no_temp: Vec<PathBuf> = pairs()
        .filter(|(_, f)| !f.new && !f.temp_whole)
        .map(|(file, _)| file.temp.clone())
        .collect();
    if record.phase == Phase::Swapping && no_temp.is_empty() {
        for (file, f) in pairs() {
            if f.new {
                continue;
            }
            if let Err(error) = fs.swap(&file.temp, &file.target) {
                return Recovered::Unrecoverable {
                    missing: Vec::new(),
                    reason: Some(format!(
                        "{} could not be swapped in: {error}",
                        file_name(&file.target)
                    )),
                };
            }
        }
        return Recovered::Finished { silent: false };
    }

    // Roll back: every file swapped in has its backup.
    let no_backup: Vec<PathBuf> = pairs()
        .filter(|(_, f)| f.new && !f.backup_there)
        .map(|(file, _)| file.backup.clone().unwrap_or_else(|| file.target.clone()))
        .collect();
    if !no_backup.is_empty() {
        let mut missing = no_temp;
        missing.extend(no_backup);
        return Recovered::Unrecoverable {
            missing,
            reason: None,
        };
    }
    for (file, f) in pairs() {
        if !f.new {
            continue;
        }
        let Some(backup) = &file.backup else {
            continue;
        };
        if f.temp_there {
            let _ = fs.remove_file(&file.temp);
        }
        if let Err(error) = restore(fs, backup, &file.temp, &file.target) {
            return Recovered::Unrecoverable {
                missing: Vec::new(),
                reason: Some(format!(
                    "{} could not be restored from its backup: {error}",
                    file_name(&file.target)
                )),
            };
        }
    }
    for (file, f) in pairs() {
        if f.temp_there && !f.new {
            let _ = fs.remove_file(&file.temp);
        }
    }
    Recovered::RolledBack
}

/// The name of the file at `path`.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execute::{execute, is_temporary};
    use crate::journal::{FileState, JournalSpec};
    use crate::plan::{SaveOptions, SavePlan, plan};
    use crate::test_disk::{Op, TestDisk, journal_path, opened, set};
    use std::time::Duration;

    fn started() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_000_000)
    }

    /// Three files edited, a save of them that crashed at `op`'s `nth`
    /// call, the disk as it was before, and the bytes each file was to
    /// hold.
    fn crashed(op: Op, nth: usize) -> (TestDisk, SavePlan, TestDisk, Vec<Vec<u8>>) {
        let (disk, mut workspace) = opened();
        let before = disk.snapshot();
        set(
            &mut workspace,
            &["ct/ct-001.dcm", "ct/ct-002.dcm", "rt/rtplan-01.dcm"],
        );
        let options = SaveOptions {
            keep_backups: false,
            ..SaveOptions::new("2026-12-07")
        };
        let plan = plan(&workspace, &options, &disk);
        // What a save that is not interrupted writes.
        let done = disk.snapshot();
        execute(&plan, &workspace, &done, None).unwrap();
        let saved = plan
            .entries
            .iter()
            .map(|entry| done.get(&entry.target).unwrap())
            .collect();

        disk.crash(op, nth);
        let spec = JournalSpec {
            path: journal_path(),
            started: started(),
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            execute(&plan, &workspace, &disk, Some(&spec))
        }));
        assert!(result.is_err(), "the save crashes");
        disk.heal();
        (disk, plan, before, saved)
    }

    fn targets(disk: &TestDisk, plan: &SavePlan) -> Vec<Vec<u8>> {
        plan.entries
            .iter()
            .map(|entry| disk.get(&entry.target).unwrap())
            .collect()
    }

    fn no_temporary_file(disk: &TestDisk) -> bool {
        disk.paths().iter().all(|path| !is_temporary(path))
    }

    #[test]
    fn with_no_journal_there_is_nothing_to_recover() {
        let (disk, _) = opened();
        assert_eq!(recover(&journal_path(), &disk), None);
    }

    // @req-9.6: a save that crashed before any swap is cleaned up, and no
    // file was changed.
    #[test]
    fn a_save_interrupted_while_preparing_is_cleaned_up() {
        for (op, nth) in [(Op::WriteTemp, 2), (Op::CopyBackup, 1)] {
            let (disk, _, before, _) = crashed(op, nth);
            let outcome = recover(&journal_path(), &disk).unwrap();
            assert_eq!(outcome.recovered, Recovered::CleanedUp, "{op:?}");
            assert_eq!(outcome.files, 3);
            assert_eq!(outcome.started, Some(started()));
            assert!(disk.same_as(&before), "after {op:?} {nth}");
        }
    }

    // A crash while a backup is copied leaves it in part, in a folder made
    // for it: the clean-up removes both.
    #[test]
    fn a_backup_half_made_when_the_save_crashed_is_cleaned_up() {
        let (disk, plan, before, _) = crashed(Op::CopyBackup, 0);
        let backup = plan.entries[0].backup.clone().expect("a backup");
        disk.put(&backup, b"half a backup".to_vec());
        let outcome = recover(&journal_path(), &disk).unwrap();
        assert_eq!(outcome.recovered, Recovered::CleanedUp);
        assert_eq!(disk.get(&backup), None);
        assert!(disk.same_as(&before), "the backup and its folders removed");
    }

    // @req-9.6: a crash during the swap is finished when every temporary
    // file left is whole.
    #[test]
    fn a_save_interrupted_while_swapping_is_finished() {
        let (disk, plan, _, saved) = crashed(Op::Swap, 1);
        let outcome = recover(&journal_path(), &disk).unwrap();
        assert_eq!(outcome.recovered, Recovered::Finished { silent: false });
        assert!(!outcome.is_silent());
        assert_eq!(outcome.backup_folder, plan.backup_folder);
        assert_eq!(targets(&disk, &plan), saved);
        assert!(no_temporary_file(&disk));
        assert_eq!(disk.get(&journal_path()), None);
        // The backups are kept.
        for entry in &plan.entries {
            assert!(disk.get(entry.backup.as_ref().unwrap()).is_some());
        }
    }

    // @req-9.6: when a temporary file is missing or not whole, the files
    // swapped in are restored from their backups.
    #[test]
    fn a_save_that_cannot_be_finished_is_rolled_back() {
        for damage in ["missing", "not whole"] {
            let (disk, plan, before, _) = crashed(Op::Swap, 1);
            let last = &plan.entries[2].temp;
            if damage == "missing" {
                disk.remove(last);
            } else {
                let mut bytes = disk.get(last).unwrap();
                bytes.pop();
                disk.put(last, bytes);
            }
            let outcome = recover(&journal_path(), &disk).unwrap();
            assert_eq!(outcome.recovered, Recovered::RolledBack, "{damage}");
            assert_eq!(targets(&disk, &plan), targets(&before, &plan));
            for entry in &plan.entries {
                assert_eq!(
                    SaveFs::stamp(&disk, &entry.target).ok(),
                    SaveFs::stamp(&before, &entry.target).ok(),
                    "restored as it was, time included"
                );
                assert!(disk.get(entry.backup.as_ref().unwrap()).is_some());
            }
            assert!(no_temporary_file(&disk));
            assert_eq!(disk.get(&journal_path()), None);
        }
    }

    // @req-9.6: a rollback the save began is carried on.
    #[test]
    fn a_rollback_that_was_interrupted_is_carried_on() {
        let (disk, mut workspace) = opened();
        let before = disk.snapshot();
        set(
            &mut workspace,
            &["ct/ct-001.dcm", "ct/ct-002.dcm", "rt/rtplan-01.dcm"],
        );
        let plan = plan(&workspace, &SaveOptions::new("2026-12-07"), &disk);
        let spec = JournalSpec {
            path: journal_path(),
            started: started(),
        };
        // The third swap fails, and the rollback's first restore, the
        // fourth swap call, crashes.
        disk.fail(Op::Swap, 2);
        let wrapped = CrashOnFourthSwap {
            disk: &disk,
            swaps: std::cell::Cell::new(0),
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            execute(&plan, &workspace, &wrapped, Some(&spec))
        }));
        assert!(result.is_err());
        disk.heal();
        let journal = Journal::from_json(&disk.get(&journal_path()).unwrap()).unwrap();
        assert_eq!(journal.phase, Phase::RollingBack);

        let outcome = recover(&journal_path(), &disk).unwrap();
        assert_eq!(outcome.recovered, Recovered::RolledBack);
        assert_eq!(targets(&disk, &plan), targets(&before, &plan));
        assert!(no_temporary_file(&disk));
    }

    /// A disk whose fourth swap crashes.
    struct CrashOnFourthSwap<'a> {
        disk: &'a TestDisk,
        swaps: std::cell::Cell<usize>,
    }

    impl SaveFs for CrashOnFourthSwap<'_> {
        fn stamp(&self, path: &Path) -> std::io::Result<sigiledit_model::FileStamp> {
            SaveFs::stamp(self.disk, path)
        }
        fn list(&self, dir: &Path) -> std::io::Result<Vec<String>> {
            SaveFs::list(self.disk, dir)
        }
        fn exists(&self, path: &Path) -> bool {
            self.disk.exists(path)
        }
        fn open_source(&self, path: &Path) -> std::io::Result<Box<dyn sigiledit_dicom::ReadSeek>> {
            self.disk.open_source(path)
        }
        fn write_temp(
            &self,
            temp: &Path,
            write: &mut dyn FnMut(
                &mut dyn std::io::Write,
            ) -> Result<(), sigiledit_dicom::WriteError>,
        ) -> Result<(), sigiledit_dicom::WriteError> {
            self.disk.write_temp(temp, write)
        }
        fn create_dir_all(&self, dir: &Path) -> std::io::Result<()> {
            self.disk.create_dir_all(dir)
        }
        fn copy_backup(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            self.disk.copy_backup(from, to)
        }
        fn swap(&self, temp: &Path, target: &Path) -> std::io::Result<()> {
            self.swaps.set(self.swaps.get() + 1);
            if self.swaps.get() == 4 {
                panic!("crash while rolling back");
            }
            self.disk.swap(temp, target)
        }
        fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            self.disk.remove_file(path)
        }
        fn remove_dir(&self, dir: &Path) -> std::io::Result<()> {
            self.disk.remove_dir(dir)
        }
        fn read_back(&self, path: &Path) -> std::io::Result<Box<dyn Read>> {
            self.disk.read_back(path)
        }
        fn write_journal(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            self.disk.write_journal(path, bytes)
        }
        fn write_private(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            self.disk.write_private(path, bytes)
        }
        fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            self.disk.write_new(path, bytes)
        }
        fn read_journal(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
            self.disk.read_journal(path)
        }
        fn remove_journal(&self, path: &Path) -> std::io::Result<()> {
            self.disk.remove_journal(path)
        }
    }

    // @req-9.6: with a temporary file and a backup both missing, nothing is
    // guessed: nothing changes, and the journal and backups are kept.
    #[test]
    fn a_save_that_can_be_neither_finished_nor_rolled_back_is_left_as_it_is() {
        let (disk, plan, _, _) = crashed(Op::Swap, 1);
        let temp = plan.entries[2].temp.clone();
        let backup = plan.entries[0].backup.clone().unwrap();
        disk.remove(&temp);
        disk.remove(&backup);
        let left = disk.snapshot();
        let outcome = recover(&journal_path(), &disk).unwrap();
        assert_eq!(
            outcome.recovered,
            Recovered::Unrecoverable {
                missing: vec![temp, backup],
                reason: None,
            }
        );
        assert!(disk.same_as(&left), "nothing changed, the journal kept");
    }

    // @req-9.6: the journal of a save that was done is removed, and nothing
    // is reported.
    #[test]
    fn the_journal_of_a_save_that_was_done_is_removed_silently() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "ct/ct-002.dcm"]);
        let plan = plan(&workspace, &SaveOptions::new("2026-12-07"), &disk);
        disk.fail(Op::RemoveJournal, 0);
        let spec = JournalSpec {
            path: journal_path(),
            started: started(),
        };
        let report = execute(&plan, &workspace, &disk, Some(&spec)).unwrap();
        assert!(report.journal_kept.is_some());
        disk.heal();
        let done = disk.get(&plan.entries[0].target);
        let outcome = recover(&journal_path(), &disk).unwrap();
        assert!(outcome.is_silent());
        assert_eq!(disk.get(&plan.entries[0].target), done);
        assert_eq!(disk.get(&journal_path()), None);
    }

    #[test]
    fn a_journal_that_cannot_be_read_is_reported_and_kept() {
        let (disk, _) = opened();
        disk.put(&journal_path(), b"{ not a journal".to_vec());
        let outcome = recover(&journal_path(), &disk).unwrap();
        assert!(matches!(outcome.recovered, Recovered::Unreadable(_)));
        assert_eq!(outcome.started, None);
        assert!(disk.get(&journal_path()).is_some());
    }

    #[test]
    fn a_file_is_swapped_in_only_when_it_holds_what_was_written() {
        let (disk, _) = opened();
        let path = PathBuf::from("/p").join("x");
        disk.put(&path, b"abc".to_vec());
        let mut hasher = Sha256::new();
        hasher.update(b"abc");
        let mut file = JournalFile {
            target: path.clone(),
            temp: path.clone(),
            backup: None,
            len: 3,
            sha256: Some(hex(hasher)),
            state: FileState::Verified,
        };
        assert!(holds_written(&disk, &path, &file));
        file.len = 4;
        assert!(!holds_written(&disk, &path, &file));
        file.len = 3;
        file.sha256 = None;
        assert!(!holds_written(&disk, &path, &file));
    }
}
