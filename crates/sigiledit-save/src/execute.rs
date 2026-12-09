// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writing a [`SavePlan`] as one transaction (requirements 9.1 and 9.6):
//! every file is replaced, or none is.
//!
//! 1. **Temporary files, verified.** Every file is written whole, with the
//!    byte-faithful writer, to its temporary file in the same folder as the
//!    file it replaces. Each is then read back and compared byte for byte
//!    with a second run of the writer, which also gives the length and
//!    SHA-256 the journal keeps. A file loaded header-first copies its
//!    Pixel Data from the file on disk, whose handle is closed before the
//!    next step, as Windows cannot replace a file that is open.
//! 2. **Backups.** When the plan keeps them, which it always does for a
//!    save in place of several files, each original is copied to its
//!    backup, in folders made as needed. A backup is never written over.
//! 3. **Swaps.** Only once every file passed, each temporary file is put in
//!    place of its file.
//!
//! A DICOMDIR rebuilt (6.5, [`crate::dicomdir`]) is one more file of the
//! same transaction, after the entries: built from the files as they will
//! be written, then written, verified, backed up and swapped in like them,
//! and rolled back with them.
//!
//! With a [`JournalSpec`], each step is recorded in the journal
//! ([`crate::journal`]) before the next, and the journal is removed once
//! the save is done; the next launch finishes or rolls back a save that
//! was interrupted ([`crate::recover()`]). Without one, as in the web
//! build, no journal is kept.
//!
//! A failure before the swaps, recording a step included, removes every
//! temporary file and backup the save made, the folders it made for them
//! and the journal: no file on disk changed. A failure at a swap, or while
//! recording one, restores the files already swapped from their backups
//! and then removes the same: again no file changed. Only when that
//! rollback fails too are the files still replaced listed, and the journal
//! and backups kept for the next launch.
//!
//! Before anything is written, the plan is checked: it must still fit the
//! workspace, be able to run, and each file must still be as the plan saw
//! it on disk.
//!
//! **Copies** (requirement 9.3) replace no original, so they keep no backup
//! and no journal:
//!
//! 1. Every copy is written to the hidden temporary folder beside the
//!    output folder, and read back and compared, as above.
//! 2. The folders the copies go in are made.
//! 3. Each copy is moved into the output folder. One that overwrites a file
//!    there first moves that file aside, into the temporary folder.
//! 4. The files moved aside and the temporary folder are removed.
//!
//! A failure at any step removes the copies already moved in, puts back
//! the files moved aside, and removes the folders and temporary files made,
//! so the output folder is as it was. No step writes, moves or removes an
//! original, or the zip archive a file came from.

use std::fmt;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use sigiledit_dicom::{ReadSeek, WriteError};
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::workspace::display_path;
use sigiledit_model::{FileId, Location, OpenFile, Workspace};

use sigiledit_model::fresh_uid;

use crate::dicomdir::{DicomdirSource, build_dicomdir};
use crate::fs::{SaveFs, missing_folders};
use crate::journal::{FileState, Journal, JournalSpec, Phase};
use crate::plan::{Action, GeneratedEntry, PlanEntry, SaveMode, SavePlan};
use crate::uids::prepare;

/// Why a temporary file failed verification.
pub const READ_BACK_DIFFERS: &str = "what was read back differs from what was written";

/// The step a save failed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveStep {
    /// The plan was checked before anything was written.
    Check,
    /// A temporary file was being written.
    Temporary,
    /// A temporary file was being read back and compared.
    Verify,
    /// An original was being backed up.
    Backup,
    /// A temporary file was being swapped in.
    Swap,
    /// A step was being recorded in the journal.
    Journal,
    /// A copy's folder in the output folder was being made.
    Folder,
    /// A copy was being moved into the output folder.
    Move,
}

impl SaveStep {
    /// The step as an error names it: *while ‹writing its temporary
    /// file›*.
    pub fn doing(self) -> &'static str {
        match self {
            SaveStep::Check => "checking it",
            SaveStep::Temporary => "writing its temporary file",
            SaveStep::Verify => "verifying its temporary file",
            SaveStep::Backup => "backing up the original",
            SaveStep::Swap => "swapping it in",
            SaveStep::Journal => "recording the save in the journal",
            SaveStep::Folder => "making its folder",
            SaveStep::Move => "moving it into the output folder",
        }
    }
}

/// Why a save failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveError {
    /// The name of the file it failed on; `None` when it failed for the
    /// whole save.
    pub file: Option<String>,
    /// The step it failed at.
    pub step: SaveStep,
    /// Why.
    pub reason: String,
    /// The files still replaced, holding their edits on disk, when a swap
    /// failed and restoring the files already swapped failed too; the
    /// journal and backups are then kept for the next launch. As copies,
    /// the copies still in the output folder when putting it back failed.
    /// Empty for any other failure, which changed no file.
    pub swapped: Vec<FileId>,
}

/// *Couldn't write ‹name›: ‹reason›, while ‹step›. No file was changed,
/// and your edits are still pending.* When files could not be restored
/// after a failed swap, it says how many were replaced instead.
impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.file {
            Some(name) => write!(f, "Couldn't write {name}: {}", self.reason)?,
            None => write!(f, "Couldn't save: {}", self.reason)?,
        }
        // A check of the whole save says what it found well enough.
        if self.file.is_some() || self.step != SaveStep::Check {
            write!(f, ", while {}", self.step.doing())?;
        }
        if self.swapped.is_empty() {
            f.write_str(". No file was changed, and your edits are still pending.")
        } else {
            write!(
                f,
                ". {} already replaced; your edits are still pending.",
                count_text(self.swapped.len(), "file was", "files were")
            )
        }
    }
}

impl std::error::Error for SaveError {}

/// What a save wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveReport {
    /// The files written, in the plan's order.
    pub written: Vec<FileId>,
    /// The backups made, in the same order; none when backups are off.
    pub backups: Vec<PathBuf>,
    /// Why the journal could not be removed once the save was done; `None`
    /// when it was, or none was kept. The save is done all the same, and
    /// the next launch removes the journal.
    pub journal_kept: Option<String>,
    /// As copies, the files not written because their name was taken in
    /// the output folder, with the file kept there.
    pub skipped: Vec<(FileId, PathBuf)>,
    /// As copies, the copies written, in the plan's order.
    pub copies: Vec<PathBuf>,
    /// As copies, why the temporary folder, or a file moved aside into it,
    /// could not be removed once the copies were in place; `None` when it
    /// was. The copies are written all the same.
    pub left_behind: Option<String>,
}

/// The reason a write failed, as the error says it.
fn write_reason(error: &WriteError) -> String {
    match error {
        WriteError::Io(error) => error.to_string(),
        other => other.to_string(),
    }
}

/// An entry's file name, as the error names it.
fn name(entry: &PlanEntry) -> String {
    entry.source.file_name()
}

/// What the save has made so far, to remove when it fails.
#[derive(Default)]
struct Made {
    temps: Vec<PathBuf>,
    backups: Vec<PathBuf>,
    /// Folders made for backups, each before the folders inside it.
    folders: Vec<PathBuf>,
}

impl Made {
    /// Removes everything made, best effort: the deepest folders last made
    /// first.
    fn remove(&self, fs: &dyn SaveFs) {
        for path in self.temps.iter().chain(&self.backups) {
            let _ = fs.remove_file(path);
        }
        for folder in self.folders.iter().rev() {
            let _ = fs.remove_dir(folder);
        }
    }
}

/// The journal, as the save keeps it: written whole after each step when
/// there is a [`JournalSpec`], and not at all without one.
struct Recorder<'a> {
    fs: &'a dyn SaveFs,
    spec: Option<&'a JournalSpec>,
    journal: Journal,
}

impl Recorder<'_> {
    /// Writes the journal as it is now.
    fn record(&self) -> Result<(), String> {
        let Some(spec) = self.spec else {
            return Ok(());
        };
        let bytes = self.journal.to_json().map_err(|error| error.to_string())?;
        self.fs
            .write_journal(&spec.path, &bytes)
            .map_err(|error| error.to_string())
    }

    /// Removes the journal.
    fn remove(&self) -> Result<(), String> {
        match self.spec {
            Some(spec) => self
                .fs
                .remove_journal(&spec.path)
                .map_err(|error| error.to_string()),
            None => Ok(()),
        }
    }
}

/// A [`Write`] that compares what is written with what `back` reads, and
/// keeps the length and SHA-256 of what matched.
struct Verifier<'a> {
    back: &'a mut dyn Read,
    chunk: Vec<u8>,
    hasher: Sha256,
    len: u64,
    differs: bool,
}

impl Write for Verifier<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.chunk.resize(data.len(), 0);
        match self.back.read_exact(&mut self.chunk) {
            Ok(()) if self.chunk == data => {}
            // Shorter, or other bytes.
            Ok(()) => self.differs = true,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => self.differs = true,
            Err(error) => return Err(error),
        }
        if self.differs {
            return Err(io::Error::other(READ_BACK_DIFFERS));
        }
        self.hasher.update(data);
        self.len += data.len() as u64;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The SHA-256 of what `hasher` was fed, as 64 lower-case hex digits.
pub(crate) fn hex(hasher: Sha256) -> String {
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What `entry`, the open file `open`, copies its Pixel Data from: the
/// file on disk, or for a zip entry its bytes in memory, the only copy
/// there is.
fn source<'a>(
    fs: &dyn SaveFs,
    entry: &PlanEntry,
    open: &'a OpenFile,
) -> io::Result<Box<dyn ReadSeek + 'a>> {
    match (&entry.source, &open.bytes) {
        (Location::Disk(path), _) => Ok(fs.open_source(path)?),
        (Location::ZipEntry { .. }, Some(bytes)) => Ok(Box::new(Cursor::new(bytes.as_slice()))),
        (Location::ZipEntry { entry, .. }, None) => Err(io::Error::other(format!(
            "the bytes of {entry} are no longer in memory"
        ))),
    }
}

/// Writes `entry`, the open file `open`, to its temporary file, copying
/// its Pixel Data from its source when it needs to. The source is closed
/// when it returns, as Windows cannot replace a file that is open.
fn write_temp(fs: &dyn SaveFs, entry: &PlanEntry, open: &OpenFile) -> Result<(), String> {
    let mut source = if entry.needs_source {
        Some(source(fs, entry, open).map_err(|error| error.to_string())?)
    } else {
        None
    };
    let written = fs.write_temp(&entry.temp, &mut |out| match source.as_mut() {
        Some(source) => open.file.write(out, Some(&mut **source)),
        None => open.file.write(out, None),
    });
    drop(source);
    written.map_err(|error| write_reason(&error))
}

/// Reads `entry`'s temporary file back and compares it with what `open`
/// writes: its length and SHA-256 when they match, and why not otherwise.
/// Every handle is closed when it returns.
fn verify(fs: &dyn SaveFs, entry: &PlanEntry, open: &OpenFile) -> Result<(u64, String), String> {
    let mut back = fs
        .read_back(&entry.temp)
        .map_err(|error| error.to_string())?;
    let mut source = if entry.needs_source {
        Some(source(fs, entry, open).map_err(|error| error.to_string())?)
    } else {
        None
    };
    let mut verifier = Verifier {
        back: &mut *back,
        chunk: Vec::new(),
        hasher: Sha256::new(),
        len: 0,
        differs: false,
    };
    let written = match source.as_mut() {
        Some(source) => open.file.write(&mut verifier, Some(&mut **source)),
        None => open.file.write(&mut verifier, None),
    };
    drop(source);
    let Verifier {
        hasher,
        len,
        differs,
        ..
    } = verifier;
    if differs {
        return Err(READ_BACK_DIFFERS.to_owned());
    }
    written.map_err(|error| write_reason(&error))?;
    // Nothing more than was written.
    let mut more = [0u8; 1];
    match back.read(&mut more) {
        Ok(0) => {}
        Ok(_) => return Err(READ_BACK_DIFFERS.to_owned()),
        Err(error) => return Err(error.to_string()),
    }
    Ok((len, hex(hasher)))
}

/// Puts `backup` back in place of `target`, through `temp`, which must
/// not exist: the copy is made beside the file, then swapped in.
pub(crate) fn restore(
    fs: &dyn SaveFs,
    backup: &Path,
    temp: &Path,
    target: &Path,
) -> io::Result<()> {
    let restored = fs
        .copy_backup(backup, temp)
        .and_then(|()| fs.swap(temp, target));
    if restored.is_err() {
        let _ = fs.remove_file(temp);
    }
    restored
}

/// A failure of the check before anything is written.
fn refuse(file: Option<String>, reason: &str) -> SaveError {
    SaveError {
        file,
        step: SaveStep::Check,
        reason: reason.to_owned(),
        swapped: Vec::new(),
    }
}

/// Writes `plan`, made from `workspace`, to `fs` as one transaction, with
/// its journal at `journal` when given: see the module documentation.
/// Copies keep no journal, so `journal` is not used for them. Nothing is
/// written when the plan no longer fits the workspace or the disk.
///
/// The files are written from the workspace as the plan saw it
/// ([`prepare`]): with new SOP Instance UIDs chosen, with the same new UIDs
/// and updated references the plan's dry run lists. `workspace` itself is
/// only read.
pub fn execute(
    plan: &SavePlan,
    workspace: &Workspace,
    fs: &dyn SaveFs,
    journal: Option<&JournalSpec>,
) -> Result<SaveReport, SaveError> {
    let prepared = prepare(workspace, &plan.options);
    let workspace: &Workspace = &prepared;
    if !plan.fits(workspace) {
        return Err(refuse(
            None,
            "the pending edits changed since it was planned",
        ));
    }
    if !plan.can_execute() {
        return Err(refuse(None, "it is not ready to run"));
    }
    if plan.options.mode == SaveMode::Copies {
        return execute_copies(plan, workspace, fs);
    }
    for entry in &plan.entries {
        if fs.stamp(&entry.target).ok() != entry.stamp {
            return Err(refuse(
                Some(name(entry)),
                "it changed on disk since the save was planned",
            ));
        }
    }
    for generated in &plan.generated {
        if fs.stamp(&generated.target).ok() != generated.stamp {
            return Err(refuse(
                Some(display_path(&generated.target)),
                "it changed on disk since the save was planned",
            ));
        }
    }
    // Each DICOMDIR rebuilt, from the files as they will be written.
    let rebuilt: Vec<Vec<u8>> = plan
        .generated
        .iter()
        .map(|generated| rebuilt_dicomdir(generated, workspace))
        .collect();
    let replaced = replaced(plan);

    let started = journal.map_or(SystemTime::UNIX_EPOCH, |spec| spec.started);
    let mut log = Recorder {
        fs,
        spec: journal,
        journal: Journal::new(plan, started),
    };
    if let Err(reason) = log.record() {
        return Err(SaveError {
            file: None,
            step: SaveStep::Journal,
            reason,
            swapped: Vec::new(),
        });
    }

    let mut made = Made::default();
    let fail = |made: &Made, log: &Recorder, file: Option<&Replaced>, step, reason| {
        made.remove(fs);
        let _ = log.remove();
        SaveError {
            file: file.map(|file| file.name.clone()),
            step,
            reason,
            swapped: Vec::new(),
        }
    };

    // 1. Every file to its temporary file, read back and compared: the
    // entries from their open files, then the DICOMDIRs rebuilt.
    for (index, file) in replaced.iter().enumerate() {
        let (written, verified) = match index.checked_sub(plan.entries.len()) {
            None => {
                let entry = &plan.entries[index];
                let Some(open) = workspace.get(entry.file) else {
                    let reason = "it is no longer open".to_owned();
                    return Err(fail(&made, &log, Some(file), SaveStep::Temporary, reason));
                };
                // The source is closed before anything replaces the file
                // it reads.
                let written = write_temp(fs, entry, open);
                if fs.exists(file.temp) {
                    made.temps.push(file.temp.to_path_buf());
                }
                let verified = written.is_ok().then(|| verify(fs, entry, open));
                (written, verified)
            }
            Some(generated) => {
                let bytes = &rebuilt[generated];
                let written = fs
                    .write_temp(file.temp, &mut |out| Ok(out.write_all(bytes)?))
                    .map_err(|error| write_reason(&error));
                if fs.exists(file.temp) {
                    made.temps.push(file.temp.to_path_buf());
                }
                let verified = written.is_ok().then(|| verify_bytes(fs, file.temp, bytes));
                (written, verified)
            }
        };
        if let Err(reason) = written {
            return Err(fail(&made, &log, Some(file), SaveStep::Temporary, reason));
        }
        let (len, sha256) = match verified.expect("verified once written") {
            Ok(verified) => verified,
            Err(reason) => {
                return Err(fail(&made, &log, Some(file), SaveStep::Verify, reason));
            }
        };
        let record = &mut log.journal.files[index];
        record.len = len;
        record.sha256 = Some(sha256);
        record.state = FileState::Verified;
        if let Err(reason) = log.record() {
            return Err(fail(&made, &log, Some(file), SaveStep::Journal, reason));
        }
    }

    // 2. A backup of every original.
    let mut backups = Vec::new();
    if plan.keeps_backups() {
        for (index, file) in replaced.iter().enumerate() {
            let Some(backup) = file.backup else {
                continue;
            };
            // The backup and the folders made for it are in the journal
            // before they are made, so that a crash while they are made
            // leaves nothing the launch clean-up does not remove.
            let dir = backup.parent();
            if let Some(dir) = dir {
                made.folders
                    .extend(missing_folders(fs, dir).into_iter().rev());
            }
            log.journal.folders = made.folders.clone();
            log.journal.files[index].state = FileState::BackingUp;
            if let Err(reason) = log.record() {
                return Err(fail(&made, &log, Some(file), SaveStep::Journal, reason));
            }
            if let Some(dir) = dir
                && let Err(error) = fs.create_dir_all(dir)
            {
                let reason = error.to_string();
                return Err(fail(&made, &log, Some(file), SaveStep::Backup, reason));
            }
            if let Err(error) = fs.copy_backup(file.target, backup) {
                let reason = error.to_string();
                return Err(fail(&made, &log, Some(file), SaveStep::Backup, reason));
            }
            made.backups.push(backup.clone());
            backups.push(backup.clone());
            log.journal.files[index].state = FileState::BackedUp;
            if let Err(reason) = log.record() {
                return Err(fail(&made, &log, Some(file), SaveStep::Journal, reason));
            }
        }
    }

    // 3. Each temporary file in place of its file.
    log.journal.phase = Phase::Swapping;
    if let Err(reason) = log.record() {
        return Err(fail(&made, &log, None, SaveStep::Journal, reason));
    }
    let mut swapped: Vec<usize> = Vec::new();
    for (index, file) in replaced.iter().enumerate() {
        if let Err(error) = fs.swap(file.temp, file.target) {
            let reason = error.to_string();
            return Err(roll_back(
                &replaced,
                fs,
                &mut log,
                &made,
                &swapped,
                (file, SaveStep::Swap, reason),
            ));
        }
        swapped.push(index);
        log.journal.files[index].state = FileState::Swapped;
        if let Err(reason) = log.record() {
            return Err(roll_back(
                &replaced,
                fs,
                &mut log,
                &made,
                &swapped,
                (file, SaveStep::Journal, reason),
            ));
        }
    }

    Ok(SaveReport {
        written: plan.entries.iter().map(|entry| entry.file).collect(),
        backups,
        journal_kept: log.remove().err(),
        ..SaveReport::default()
    })
}

/// One file a save in place replaces: an entry's open file, or a DICOMDIR
/// rebuilt, in the journal's order.
struct Replaced<'a> {
    /// Its name, as an error names it.
    name: String,
    /// The open file; `None` for a DICOMDIR rebuilt.
    file: Option<FileId>,
    target: &'a Path,
    temp: &'a Path,
    backup: Option<&'a PathBuf>,
}

/// Every file `plan` replaces in place: its entries, then its DICOMDIRs
/// rebuilt.
fn replaced(plan: &SavePlan) -> Vec<Replaced<'_>> {
    plan.entries
        .iter()
        .map(|entry| Replaced {
            name: name(entry),
            file: Some(entry.file),
            target: &entry.target,
            temp: &entry.temp,
            backup: entry.backup.as_ref(),
        })
        .chain(plan.generated.iter().map(|generated| Replaced {
            name: display_path(&generated.target),
            file: None,
            target: &generated.target,
            temp: &generated.temp,
            backup: generated.backup.as_ref(),
        }))
        .collect()
}

/// The bytes of the DICOMDIR `generated` rebuilds: its files as the
/// workspace holds them, pending edits made, with a new Media Storage SOP
/// Instance UID of its own.
fn rebuilt_dicomdir(generated: &GeneratedEntry, workspace: &Workspace) -> Vec<u8> {
    let sources: Vec<DicomdirSource> = generated
        .files
        .iter()
        .filter_map(|(id, path)| {
            let open = workspace.get(*id)?;
            Some(DicomdirSource {
                file: &open.file,
                path,
            })
        })
        .collect();
    build_dicomdir(&sources, &fresh_uid(""))
}

/// Reads the temporary file `temp` back and compares it with `bytes`:
/// their length and SHA-256 when they match, and why not otherwise.
fn verify_bytes(fs: &dyn SaveFs, temp: &Path, bytes: &[u8]) -> Result<(u64, String), String> {
    let mut back = fs.read_back(temp).map_err(|error| error.to_string())?;
    let mut verifier = Verifier {
        back: &mut *back,
        chunk: Vec::new(),
        hasher: Sha256::new(),
        len: 0,
        differs: false,
    };
    let written = verifier.write_all(bytes);
    let Verifier {
        hasher,
        len,
        differs,
        ..
    } = verifier;
    if differs {
        return Err(READ_BACK_DIFFERS.to_owned());
    }
    written.map_err(|error| error.to_string())?;
    let mut more = [0u8; 1];
    match back.read(&mut more) {
        Ok(0) => {}
        Ok(_) => return Err(READ_BACK_DIFFERS.to_owned()),
        Err(error) => return Err(error.to_string()),
    }
    Ok((len, hex(hasher)))
}

/// What a write of copies has made so far, to undo when it fails.
#[derive(Default)]
struct CopiesMade {
    /// The folders made, each before the folders inside it: the temporary
    /// folder's, then the output's.
    folders: Vec<PathBuf>,
    /// The temporary files written and not yet moved.
    temps: Vec<PathBuf>,
    /// The copies moved into the output folder, each with where the file it
    /// replaced was moved aside, in order.
    moved: Vec<(usize, Option<PathBuf>)>,
    /// A file moved aside whose copy was not moved in yet: the plan entry
    /// and where it is.
    aside: Option<(usize, PathBuf)>,
}

impl CopiesMade {
    /// Puts the output folder back as it was: removes the copies moved in,
    /// the last first, putting back each file one replaced; then removes
    /// the temporary files and the folders made. When a file cannot be
    /// removed or put back, stops there, keeping the temporary folder and
    /// the files moved aside in it, and says why with the entries still in
    /// the output folder.
    fn undo(&mut self, plan: &SavePlan, fs: &dyn SaveFs) -> Result<(), (String, Vec<usize>)> {
        let still = |made: &CopiesMade| made.moved.iter().map(|(index, _)| *index).collect();
        if let Some((index, aside)) = self.aside.take() {
            let target = &plan.entries[index].target;
            if let Err(error) = fs.swap(&aside, target) {
                self.aside = Some((index, aside));
                return Err((error.to_string(), still(self)));
            }
        }
        while let Some((index, aside)) = self.moved.pop() {
            let entry = &plan.entries[index];
            let undone = fs.remove_file(&entry.target).and_then(|()| match &aside {
                Some(aside) => fs.swap(aside, &entry.target),
                None => Ok(()),
            });
            if let Err(error) = undone {
                self.moved.push((index, aside));
                return Err((error.to_string(), still(self)));
            }
        }
        for temp in self.temps.drain(..) {
            let _ = fs.remove_file(&temp);
        }
        for folder in self.folders.iter().rev() {
            let _ = fs.remove_dir(folder);
        }
        Ok(())
    }
}

/// Writes `plan`'s copies: see the module documentation. The plan was
/// checked against the workspace already.
fn execute_copies(
    plan: &SavePlan,
    workspace: &Workspace,
    fs: &dyn SaveFs,
) -> Result<SaveReport, SaveError> {
    let Some(temp_folder) = &plan.temp_folder else {
        return Err(refuse(None, "it is not ready to run"));
    };
    for entry in &plan.entries {
        if let (Location::Disk(path), true) = (&entry.source, entry.needs_source)
            && fs.stamp(path).ok() != entry.stamp
        {
            return Err(refuse(
                Some(name(entry)),
                "it changed on disk since the save was planned",
            ));
        }
        let changed = match entry.action {
            Action::Create | Action::Rename => fs.exists(&entry.target),
            Action::Overwrite => !fs.exists(&entry.target),
            Action::Skip => false,
        };
        if changed {
            return Err(refuse(
                Some(name(entry)),
                "the output folder changed since the save was planned",
            ));
        }
    }
    let writing: Vec<usize> = (0..plan.entries.len())
        .filter(|&index| plan.entries[index].action != Action::Skip)
        .collect();

    let mut made = CopiesMade::default();
    let fail = |made: &mut CopiesMade, entry: Option<&PlanEntry>, step, reason: String| {
        let (reason, still) = match made.undo(plan, fs) {
            Ok(()) => (reason, Vec::new()),
            Err((why, still)) => (
                format!(
                    "{reason}; then the output folder could not be put back as it was ({why}), and the files moved aside are kept in {}",
                    display_path(temp_folder)
                ),
                still,
            ),
        };
        SaveError {
            file: entry.map(name),
            step,
            reason,
            swapped: still
                .iter()
                .map(|&index| plan.entries[index].file)
                .collect(),
        }
    };

    // 1. Every copy to its temporary file, read back and compared.
    let missing = missing_folders(fs, temp_folder);
    if let Err(error) = fs.create_dir_all(temp_folder) {
        return Err(fail(
            &mut made,
            None,
            SaveStep::Temporary,
            error.to_string(),
        ));
    }
    made.folders.extend(missing.into_iter().rev());
    for &index in &writing {
        let entry = &plan.entries[index];
        let Some(open) = workspace.get(entry.file) else {
            let reason = "it is no longer open".to_owned();
            return Err(fail(&mut made, Some(entry), SaveStep::Temporary, reason));
        };
        let written = write_temp(fs, entry, open);
        if fs.exists(&entry.temp) {
            made.temps.push(entry.temp.clone());
        }
        if let Err(reason) = written {
            return Err(fail(&mut made, Some(entry), SaveStep::Temporary, reason));
        }
        if let Err(reason) = verify(fs, entry, open) {
            return Err(fail(&mut made, Some(entry), SaveStep::Verify, reason));
        }
    }

    // 2. The folders the copies go in.
    for &index in &writing {
        let entry = &plan.entries[index];
        let missing = missing_folders(fs, &entry.folder);
        if missing.is_empty() {
            continue;
        }
        if let Err(error) = fs.create_dir_all(&entry.folder) {
            return Err(fail(
                &mut made,
                Some(entry),
                SaveStep::Folder,
                error.to_string(),
            ));
        }
        made.folders.extend(missing.into_iter().rev());
    }

    // 3. Each copy into the output folder.
    for &index in &writing {
        let entry = &plan.entries[index];
        if let Some(aside) = &entry.aside {
            if let Err(error) = fs.swap(&entry.target, aside) {
                return Err(fail(
                    &mut made,
                    Some(entry),
                    SaveStep::Move,
                    error.to_string(),
                ));
            }
            made.aside = Some((index, aside.clone()));
        } else if fs.exists(&entry.target) {
            let reason = "a file of its name appeared in the output folder".to_owned();
            return Err(fail(&mut made, Some(entry), SaveStep::Move, reason));
        }
        if let Err(error) = fs.swap(&entry.temp, &entry.target) {
            return Err(fail(
                &mut made,
                Some(entry),
                SaveStep::Move,
                error.to_string(),
            ));
        }
        made.aside = None;
        made.temps.retain(|temp| *temp != entry.temp);
        made.moved.push((index, entry.aside.clone()));
    }

    // 4. What is left of the temporary folder.
    let mut left_behind = None;
    for (_, aside) in &made.moved {
        if let Some(aside) = aside
            && let Err(error) = fs.remove_file(aside)
        {
            left_behind.get_or_insert_with(|| error.to_string());
        }
    }
    if let Err(error) = fs.remove_dir(temp_folder) {
        left_behind.get_or_insert_with(|| error.to_string());
    }
    let left_behind = left_behind.map(|reason| {
        format!(
            "the temporary folder {} could not be removed: {reason}",
            display_path(temp_folder)
        )
    });

    Ok(SaveReport {
        written: writing
            .iter()
            .map(|&index| plan.entries[index].file)
            .collect(),
        copies: writing
            .iter()
            .map(|&index| plan.entries[index].target.clone())
            .collect(),
        skipped: plan
            .skipped()
            .map(|entry| (entry.file, entry.target.clone()))
            .collect(),
        left_behind,
        ..SaveReport::default()
    })
}

/// After a failure at a swap, or recording one, described by `failed`:
/// removes the temporary files not swapped in, restores the files at
/// `swapped` (indexes into `replaced`) from their backups, and then
/// removes the backups, the folders made and the journal, so no file is
/// changed. When a file cannot be restored, it stops there and keeps the
/// journal and backups, and the error lists the open files still replaced.
fn roll_back(
    replaced: &[Replaced],
    fs: &dyn SaveFs,
    log: &mut Recorder,
    made: &Made,
    swapped: &[usize],
    failed: (&Replaced, SaveStep, String),
) -> SaveError {
    let (file, step, reason) = failed;
    let error = |still: Vec<FileId>| SaveError {
        file: Some(file.name.clone()),
        step,
        reason: reason.clone(),
        swapped: still,
    };
    for (index, later) in replaced.iter().enumerate() {
        if !swapped.contains(&index) {
            let _ = fs.remove_file(later.temp);
        }
    }
    if !swapped.is_empty() {
        log.journal.phase = Phase::RollingBack;
        // Best effort: the files matter more than the record, and the next
        // launch reads the disk as well as the journal.
        let _ = log.record();
        let mut still: Vec<usize> = swapped.to_vec();
        for &index in swapped.iter().rev() {
            let file = &replaced[index];
            let restored = match file.backup {
                Some(backup) => restore(fs, backup, file.temp, file.target).is_ok(),
                None => false,
            };
            if !restored {
                return error(
                    still
                        .iter()
                        .filter_map(|&index| replaced[index].file)
                        .collect(),
                );
            }
            still.retain(|&other| other != index);
            log.journal.files[index].state = FileState::Restored;
            let _ = log.record();
        }
    }
    made.remove(fs);
    let _ = log.remove();
    error(Vec::new())
}

/// Whether `path` is a temporary file a save makes.
pub fn is_temporary(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(crate::names::TEMP_SUFFIX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{ClashPolicy, Layout, SaveOptions, plan};
    use crate::test_disk::{Op, TestDisk, journal_path, opened, set};
    use sigiledit_dicom::{ElementPath, LoadMode, Value};

    fn options() -> SaveOptions {
        SaveOptions::new("2026-12-07")
    }

    fn spec() -> JournalSpec {
        JournalSpec {
            path: journal_path(),
            started: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_796_000_000),
        }
    }

    fn institution_name(bytes: &[u8]) -> String {
        let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::Full).unwrap();
        match &file.body.get(0x0008_0080).unwrap().value {
            Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
            _ => panic!("a value"),
        }
    }

    /// Two files edited, the disk as it was before.
    fn two_edited() -> (TestDisk, Workspace, Vec<FileId>, TestDisk) {
        let (disk, mut workspace) = opened();
        let before = disk.snapshot();
        let ids = set(&mut workspace, &["ct/ct-001.dcm", "rt/rtplan-01.dcm"]);
        (disk, workspace, ids, before)
    }

    /// The message of a failure at `step` on `name`.
    fn message(name: &str, step: SaveStep) -> String {
        format!(
            "Couldn't write {name}: injected failure, while {}. No file was changed, and your edits are still pending.",
            step.doing()
        )
    }

    #[test]
    fn a_save_writes_each_file_through_a_temporary_file_and_keeps_a_backup() {
        let (disk, workspace, ids, before) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        let report = execute(&plan, &workspace, &disk, Some(&spec())).unwrap();
        assert_eq!(report.written, ids);
        assert_eq!(report.backups.len(), 2);
        assert_eq!(report.journal_kept, None);
        for entry in &plan.entries {
            let saved = disk.get(&entry.target).unwrap();
            assert_eq!(institution_name(&saved), "EDITED");
            // The whole file, Pixel Data copied from the original.
            let original = before.get(&entry.target).unwrap();
            assert_eq!(pixel_data(&saved), pixel_data(&original));
            let backup = disk.get(entry.backup.as_ref().unwrap()).unwrap();
            assert_eq!(backup, before.get(&entry.target).unwrap());
        }
        assert!(disk.paths().iter().all(|path| !is_temporary(path)));
        assert_eq!(disk.get(&journal_path()), None, "the journal is removed");
    }

    /// The bytes of `bytes` from its Pixel Data on.
    fn pixel_data(bytes: &[u8]) -> &[u8] {
        let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
        match file.pixel_data.and_then(|info| info.offset) {
            Some(offset) => &bytes[offset as usize..],
            None => &[],
        }
    }

    #[test]
    fn with_backups_off_one_file_is_saved_without_a_copy() {
        let (disk, mut workspace) = opened();
        let before = disk.snapshot();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let options = SaveOptions {
            keep_backups: false,
            ..options()
        };
        let plan = plan(&workspace, &options, &disk);
        let report = execute(&plan, &workspace, &disk, None).unwrap();
        assert!(report.backups.is_empty());
        let made: Vec<PathBuf> = disk
            .paths()
            .into_iter()
            .filter(|path| before.get(path).is_none())
            .collect();
        assert!(made.is_empty(), "{made:?}");
    }

    // @req-9.6: several files in place are backed up even with backups
    // turned off.
    #[test]
    fn with_backups_off_several_files_are_still_backed_up() {
        let (disk, workspace, _, before) = two_edited();
        let options = SaveOptions {
            keep_backups: false,
            ..options()
        };
        let plan = plan(&workspace, &options, &disk);
        let report = execute(&plan, &workspace, &disk, None).unwrap();
        assert_eq!(report.backups.len(), 2);
        for entry in &plan.entries {
            assert_eq!(
                disk.get(entry.backup.as_ref().unwrap()),
                before.get(&entry.target)
            );
        }
    }

    #[test]
    fn a_failure_writing_a_temporary_file_changes_nothing() {
        for nth in [0, 1] {
            let (disk, workspace, _, before) = two_edited();
            let plan = plan(&workspace, &options(), &disk);
            disk.fail(Op::WriteTemp, nth);
            let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
            assert_eq!(error.step, SaveStep::Temporary);
            assert!(error.swapped.is_empty());
            assert_eq!(
                error.to_string(),
                message(&plan.entries[nth].source.file_name(), SaveStep::Temporary)
            );
            assert!(disk.same_as(&before), "after a failure at file {nth}");
        }
    }

    #[test]
    fn a_failure_reading_pixel_data_changes_nothing() {
        let (disk, workspace, _, before) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        // Only the CT has Pixel Data to copy.
        disk.fail(Op::OpenSource, 0);
        let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
        assert_eq!(error.step, SaveStep::Temporary);
        assert!(disk.same_as(&before));
    }

    // @req-9.6: a temporary file is read back and compared byte for byte
    // before anything is swapped in.
    #[test]
    fn a_temporary_file_that_reads_back_otherwise_fails_verification_and_changes_nothing() {
        for nth in [0, 1] {
            let (disk, workspace, _, before) = two_edited();
            let plan = plan(&workspace, &options(), &disk);
            disk.corrupt_read_back(nth);
            let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
            assert_eq!(error.step, SaveStep::Verify);
            assert_eq!(error.file, Some(plan.entries[nth].source.file_name()));
            assert_eq!(error.reason, READ_BACK_DIFFERS);
            assert!(disk.same_as(&before), "after a mismatch at file {nth}");

            // An error reading it back fails the same way.
            let (disk, workspace, _, before) = two_edited();
            disk.fail(Op::ReadBack, nth);
            let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
            assert_eq!(
                error.to_string(),
                message(&plan.entries[nth].source.file_name(), SaveStep::Verify)
            );
            assert!(disk.same_as(&before));
        }
    }

    #[test]
    fn a_failure_making_a_backup_changes_nothing() {
        for (op, nth) in [(Op::CopyBackup, 0), (Op::CopyBackup, 1), (Op::CreateDir, 1)] {
            let (disk, workspace, _, before) = two_edited();
            let plan = plan(&workspace, &options(), &disk);
            disk.fail(op, nth);
            let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
            assert_eq!(error.step, SaveStep::Backup, "{op:?} {nth}");
            assert!(disk.same_as(&before), "after {op:?} {nth}");
        }
    }

    #[test]
    fn a_failure_at_the_first_swap_changes_nothing() {
        let (disk, workspace, _, before) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        disk.fail(Op::Swap, 0);
        let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
        assert_eq!(error.step, SaveStep::Swap);
        assert!(error.swapped.is_empty());
        assert!(disk.same_as(&before));
    }

    // @req-9.6: the files already swapped in are restored from their
    // backups, so the save changes nothing.
    #[test]
    fn a_failure_at_a_later_swap_rolls_back_and_changes_nothing() {
        let (disk, workspace, _, before) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        disk.fail(Op::Swap, 1);
        let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
        assert!(error.swapped.is_empty());
        assert_eq!(error.to_string(), message("rtplan-01.dcm", SaveStep::Swap));
        assert!(disk.same_as(&before), "files, times, backups and journal");
    }

    /// The small session with its DICOMDIR, the first CT slice given a new
    /// SOP Instance UID, planned in place with *Rebuild DICOMDIR*.
    fn dicomdir_rebuilt() -> (TestDisk, Workspace, SavePlan, TestDisk) {
        let (disk, _) = TestDisk::with_dicomdir();
        // Times, so a file put back from its backup is as it was; opened
        // again with them.
        for path in disk.paths() {
            disk.touch(&path, crate::test_disk::opened_time());
        }
        let mut workspace = Workspace::new();
        workspace.open(&[std::path::PathBuf::from("/p")], &disk);
        let before = disk.snapshot();
        let ct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        workspace
            .apply(
                sigiledit_model::CommandKind::SetValue,
                vec![sigiledit_model::Edit::set_value(
                    ct,
                    ElementPath::top(0x0008_0018),
                    "2.25.4242",
                )],
                sigiledit_model::Source::User,
            )
            .unwrap();
        let plan = plan(
            &workspace,
            &SaveOptions {
                rebuild_dicomdir: true,
                ..options()
            },
            &disk,
        );
        assert_eq!(plan.generated.len(), 1);
        (disk, workspace, plan, before)
    }

    /// The Referenced SOP Instance UIDs a DICOMDIR's records list.
    fn listed(bytes: &[u8]) -> Vec<String> {
        let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::Full).unwrap();
        let Value::Sequence(records) = &file.body.get(0x0004_1220).unwrap().value else {
            panic!("a record sequence");
        };
        records
            .items
            .iter()
            .filter_map(
                |record| match record.data_set.get(0x0004_1511).map(|e| &e.value) {
                    Some(Value::Bytes(bytes)) => Some(
                        String::from_utf8_lossy(bytes)
                            .trim_end_matches('\0')
                            .to_owned(),
                    ),
                    _ => None,
                },
            )
            .collect()
    }

    // @req-6.5 @unit: Rebuild DICOMDIR rewrites the DICOMDIR in the same
    // transaction, listing the new UID, with a backup and in the journal.
    #[test]
    fn a_rebuilt_dicomdir_is_written_with_the_files() {
        let (disk, workspace, plan, _) = dicomdir_rebuilt();
        let dicomdir = plan.generated[0].target.clone();
        let old = disk.get(&dicomdir).unwrap();
        let journal = Journal::new(&plan, SystemTime::UNIX_EPOCH);
        assert_eq!(journal.files.len(), 2);
        assert_eq!(journal.files[1].target, dicomdir);
        let report = execute(&plan, &workspace, &disk, Some(&spec())).unwrap();
        assert_eq!(report.backups.len(), 2);
        let written = disk.get(&dicomdir).unwrap();
        assert_ne!(written, old);
        let uids = listed(&written);
        assert!(uids.contains(&"2.25.4242".to_owned()), "{uids:?}");
        assert_eq!(uids.len(), workspace.files().len());
        // The old DICOMDIR is backed up, and no temporary file is left.
        assert_eq!(
            disk.get(plan.generated[0].backup.as_ref().unwrap()),
            Some(old)
        );
        assert!(!disk.paths().iter().any(|path| is_temporary(path)));
        assert_eq!(disk.get(&journal_path()), None);
    }

    // @req-6.5 @unit: a failure at the DICOMDIR's swap puts back the files
    // already swapped: nothing changes.
    #[test]
    fn a_failure_swapping_the_dicomdir_rolls_back_the_files() {
        let (disk, workspace, plan, before) = dicomdir_rebuilt();
        disk.fail(Op::Swap, 1);
        let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
        assert_eq!(error.step, SaveStep::Swap);
        assert!(error.swapped.is_empty());
        assert!(disk.same_as(&before), "files, times, backups and journal");
    }

    // @req-9.6: every step is recorded in the journal before the next.
    #[test]
    fn the_journal_records_each_step() {
        // The journal as written before each call of `op`, read after a
        // crash there.
        let journal_at = |op: Op, nth: usize| {
            let (disk, workspace, _, _) = two_edited();
            let plan = plan(&workspace, &options(), &disk);
            disk.crash(op, nth);
            let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute(&plan, &workspace, &disk, Some(&spec()))
            }));
            assert!(crashed.is_err(), "{op:?} {nth} crashes");
            let bytes = disk.get(&journal_path()).expect("a journal");
            Journal::from_json(&bytes).unwrap()
        };
        let states = |journal: &Journal| -> Vec<FileState> {
            journal.files.iter().map(|file| file.state).collect()
        };

        let planned = journal_at(Op::WriteTemp, 0);
        assert_eq!(planned.phase, Phase::Preparing);
        assert_eq!(planned.started, spec().started);
        assert_eq!(states(&planned), [FileState::Planned, FileState::Planned]);
        assert!(planned.files.iter().all(|file| file.sha256.is_none()));

        let verified = journal_at(Op::WriteTemp, 1);
        assert_eq!(states(&verified), [FileState::Verified, FileState::Planned]);
        let first = &verified.files[0];
        assert!(first.len > 0);
        assert_eq!(first.sha256.as_ref().map(String::len), Some(64));

        // The backup and its folders are recorded before they are made.
        let backing_up = journal_at(Op::CreateDir, 0);
        assert_eq!(backing_up.phase, Phase::Preparing);
        assert_eq!(
            states(&backing_up),
            [FileState::BackingUp, FileState::Verified]
        );
        assert!(!backing_up.folders.is_empty(), "the folders to be made");

        let backed_up = journal_at(Op::CopyBackup, 1);
        assert_eq!(backed_up.phase, Phase::Preparing);
        assert_eq!(
            states(&backed_up),
            [FileState::BackedUp, FileState::BackingUp]
        );
        assert!(!backed_up.folders.is_empty(), "the folders made");

        let swapping = journal_at(Op::Swap, 1);
        assert_eq!(swapping.phase, Phase::Swapping);
        assert_eq!(states(&swapping), [FileState::Swapped, FileState::BackedUp]);
    }

    #[test]
    fn a_failure_recording_a_step_before_the_swaps_changes_nothing() {
        // The journal is written once at the start, once per file verified,
        // twice per backup (before and after it is made), and once as the
        // swaps start: 0, 1, 3, 4, 5 and 7.
        for nth in [0, 1, 3, 4, 5, 7] {
            let (disk, workspace, _, before) = two_edited();
            let plan = plan(&workspace, &options(), &disk);
            disk.fail(Op::WriteJournal, nth);
            let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
            assert_eq!(error.step, SaveStep::Journal, "{nth}");
            assert!(error.swapped.is_empty());
            assert!(disk.same_as(&before), "after journal write {nth}");
        }
        let (disk, workspace, _, _) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        disk.fail(Op::WriteJournal, 0);
        let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Couldn't save: injected failure, while recording the save in the journal. No file was changed, and your edits are still pending."
        );
    }

    #[test]
    fn a_failure_recording_a_swap_rolls_back_and_changes_nothing() {
        // The writes after the first and second swaps.
        for nth in [8, 9] {
            let (disk, workspace, _, before) = two_edited();
            let plan = plan(&workspace, &options(), &disk);
            disk.fail(Op::WriteJournal, nth);
            let error = execute(&plan, &workspace, &disk, Some(&spec())).unwrap_err();
            assert_eq!(error.step, SaveStep::Journal, "{nth}");
            assert!(error.swapped.is_empty());
            assert!(disk.same_as(&before), "after journal write {nth}");
        }
    }

    // @req-9.6: a journal that cannot be removed leaves the save done, and
    // the next launch removes it.
    #[test]
    fn a_failure_removing_the_journal_leaves_the_save_done() {
        let (disk, workspace, ids, _) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        disk.fail(Op::RemoveJournal, 0);
        let report = execute(&plan, &workspace, &disk, Some(&spec())).unwrap();
        assert_eq!(report.written, ids);
        assert_eq!(report.journal_kept.as_deref(), Some("injected failure"));
        let journal = Journal::from_json(&disk.get(&journal_path()).unwrap()).unwrap();
        assert!(
            journal
                .files
                .iter()
                .all(|file| file.state == FileState::Swapped)
        );
        for entry in &plan.entries {
            assert_eq!(
                institution_name(&disk.get(&entry.target).unwrap()),
                "EDITED"
            );
        }
    }

    // @req-9.6: a rollback that cannot restore a file stops, and keeps the
    // journal and the backups for the next launch.
    #[test]
    fn a_rollback_that_fails_keeps_the_journal_and_backups() {
        let (disk, mut workspace) = opened();
        let ids = set(
            &mut workspace,
            &["ct/ct-001.dcm", "ct/ct-002.dcm", "rt/rtplan-01.dcm"],
        );
        let plan = plan(&workspace, &options(), &disk);
        // The third swap fails; restoring the second, the first restore
        // made, fails too.
        disk.fail(Op::Swap, 2);
        let wrapped = FailCopyAfterSwap {
            disk: &disk,
            armed: std::cell::Cell::new(false),
            removes_too: false,
        };
        let error = execute(&plan, &workspace, &wrapped, Some(&spec())).unwrap_err();
        assert_eq!(error.swapped, [ids[0], ids[1]]);
        assert_eq!(
            error.to_string(),
            "Couldn't write rtplan-01.dcm: injected failure, while swapping it in. 2 files were already replaced; your edits are still pending."
        );
        let journal = Journal::from_json(&disk.get(&journal_path()).unwrap()).unwrap();
        assert_eq!(journal.phase, Phase::RollingBack);
        for entry in &plan.entries {
            assert!(disk.get(entry.backup.as_ref().unwrap()).is_some());
        }
        assert!(disk.paths().iter().all(|path| !is_temporary(path)));
    }

    /// A disk whose backup copies, and with `removes_too` file removals,
    /// fail once a swap has failed.
    struct FailCopyAfterSwap<'a> {
        disk: &'a TestDisk,
        armed: std::cell::Cell<bool>,
        removes_too: bool,
    }

    impl SaveFs for FailCopyAfterSwap<'_> {
        fn stamp(&self, path: &Path) -> io::Result<sigiledit_model::FileStamp> {
            SaveFs::stamp(self.disk, path)
        }
        fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
            SaveFs::list(self.disk, dir)
        }
        fn exists(&self, path: &Path) -> bool {
            self.disk.exists(path)
        }
        fn open_source(&self, path: &Path) -> io::Result<Box<dyn sigiledit_dicom::ReadSeek>> {
            self.disk.open_source(path)
        }
        fn write_temp(
            &self,
            temp: &Path,
            write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
        ) -> Result<(), WriteError> {
            self.disk.write_temp(temp, write)
        }
        fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
            self.disk.create_dir_all(dir)
        }
        fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
            if self.armed.get() {
                return Err(io::Error::other("cannot restore"));
            }
            self.disk.copy_backup(from, to)
        }
        fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
            let swapped = self.disk.swap(temp, target);
            if swapped.is_err() {
                self.armed.set(true);
            }
            swapped
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            if self.armed.get() && self.removes_too {
                return Err(io::Error::other("cannot remove"));
            }
            self.disk.remove_file(path)
        }
        fn remove_dir(&self, dir: &Path) -> io::Result<()> {
            self.disk.remove_dir(dir)
        }
        fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
            self.disk.read_back(path)
        }
        fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.disk.write_journal(path, bytes)
        }
        fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.disk.write_private(path, bytes)
        }
        fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.disk.write_new(path, bytes)
        }
        fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
            self.disk.read_journal(path)
        }
        fn remove_journal(&self, path: &Path) -> io::Result<()> {
            self.disk.remove_journal(path)
        }
    }

    #[test]
    fn a_plan_out_of_date_or_not_ready_is_refused_and_nothing_is_written() {
        let (disk, mut workspace, _, _) = two_edited();
        let stale = plan(&workspace, &options(), &disk);
        set(&mut workspace, &["ct/ct-002.dcm"]);
        let snapshot = disk.snapshot();
        let error = execute(&stale, &workspace, &disk, Some(&spec())).unwrap_err();
        assert_eq!(error.step, SaveStep::Check);
        assert_eq!(
            error.to_string(),
            "Couldn't save: the pending edits changed since it was planned. No file was changed, and your edits are still pending."
        );
        assert!(disk.same_as(&snapshot));

        // A file changed on disk and not settled.
        let target = PathBuf::from("/p/ct/ct-002.dcm");
        disk.touch(&target, std::time::SystemTime::UNIX_EPOCH);
        let unsettled = plan(&workspace, &options(), &disk);
        assert!(execute(&unsettled, &workspace, &disk, None).is_err());

        // A file that changes after the plan was made.
        let (disk, workspace, _, _) = two_edited();
        let planned = plan(&workspace, &options(), &disk);
        disk.touch(
            &planned.entries[0].target,
            std::time::SystemTime::UNIX_EPOCH,
        );
        let error = execute(&planned, &workspace, &disk, None).unwrap_err();
        assert_eq!(error.file.as_deref(), Some("ct-001.dcm"));
        assert_eq!(error.step, SaveStep::Check);
        assert_eq!(
            error.to_string(),
            "Couldn't write ct-001.dcm: it changed on disk since the save was planned, while checking it. No file was changed, and your edits are still pending."
        );
    }

    /// Copies with `clash`, by *Mirror source*, to `/out`.
    fn copies(clash: ClashPolicy) -> SaveOptions {
        SaveOptions {
            mode: SaveMode::Copies,
            output_folder: Some(PathBuf::from("/out")),
            layout: Layout::MirrorSource,
            clash,
            ..options()
        }
    }

    /// Two files edited, `/out/ct/ct-001.dcm` already there, and the disk
    /// as it was before the write.
    fn two_to_copy() -> (TestDisk, Workspace, Vec<FileId>, TestDisk) {
        let (disk, workspace, ids, _) = two_edited();
        let there = Path::new("/out").join("ct").join("ct-001.dcm");
        disk.put(&there, b"there before".to_vec());
        disk.touch(&there, crate::test_disk::opened_time());
        let before = disk.snapshot();
        (disk, workspace, ids, before)
    }

    /// Whether the files under `/p`, the originals, are as in `before`,
    /// bytes and times.
    fn originals_unchanged(disk: &TestDisk, before: &TestDisk) -> bool {
        before
            .paths()
            .iter()
            .filter(|path| path.starts_with("/p"))
            .all(|path| {
                disk.get(path) == before.get(path)
                    && SaveFs::stamp(disk, path).ok() == SaveFs::stamp(before, path).ok()
            })
    }

    // @req-9.3 @unit: copies are written, the originals never touched, and
    // no temporary folder is left.
    #[test]
    fn copies_are_written_and_the_originals_are_untouched() {
        let (disk, workspace, ids, before) = two_to_copy();
        let options = SaveOptions {
            include_unedited: true,
            ..copies(ClashPolicy::RenameNew)
        };
        let plan = plan(&workspace, &options, &disk);
        let report = execute(&plan, &workspace, &disk, Some(&spec())).unwrap();
        assert_eq!(report.written.len(), 10);
        assert_eq!(report.copies.len(), 10);
        assert!(report.skipped.is_empty());
        assert_eq!(report.left_behind, None);
        assert!(report.backups.is_empty());
        assert_eq!(disk.get(&journal_path()), None, "copies keep no journal");
        assert!(originals_unchanged(&disk, &before));
        let there = Path::new("/out").join("ct").join("ct-001.dcm");
        assert_eq!(disk.get(&there).as_deref(), Some(&b"there before"[..]));
        for entry in &plan.entries {
            let copy = disk.get(&entry.target).expect("a copy");
            let Location::Disk(source) = &entry.source else {
                unreachable!()
            };
            let original = before.get(source).unwrap();
            if ids.contains(&entry.file) {
                assert_eq!(institution_name(&copy), "EDITED");
                assert_eq!(pixel_data(&copy), pixel_data(&original));
            } else {
                assert_eq!(copy, original, "an unedited file, unchanged");
            }
        }
        assert_eq!(
            plan.entries[4].target,
            Path::new("/out").join("ct").join("ct-001 (2).dcm")
        );
        let temp_folder = plan.temp_folder.as_ref().unwrap();
        assert!(!disk.exists(temp_folder));
    }

    // @req-6.5 @unit: a zip entry, loaded header-first, is written whole
    // from its bytes in memory, and the zip is unchanged.
    #[test]
    fn a_zip_entry_is_copied_whole_and_the_zip_is_unchanged() {
        let (disk, mut workspace) = TestDisk::zipped();
        let ids = set(&mut workspace, &["ct/ct-001.dcm"]);
        let zip = Path::new("/z").join("session.zip");
        let zip_before = disk.get(&zip);
        let plan = plan(&workspace, &copies(ClashPolicy::RenameNew), &disk);
        assert!(plan.entries[0].needs_source);
        let report = execute(&plan, &workspace, &disk, None).unwrap();
        let copy = disk.get(&report.copies[0]).unwrap();
        assert_eq!(institution_name(&copy), "EDITED");
        let original = workspace.get(ids[0]).unwrap().bytes.clone().unwrap();
        assert_eq!(pixel_data(&copy), pixel_data(&original));
        assert_eq!(disk.get(&zip), zip_before);
    }

    // @req-9.3 @unit: *Skip* keeps the file there and reports it;
    // *Overwrite* replaces it, leaving nothing aside.
    #[test]
    fn skip_keeps_the_file_there_and_overwrite_replaces_it() {
        let (disk, workspace, ids, _) = two_to_copy();
        let there = Path::new("/out").join("ct").join("ct-001.dcm");
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Skip), &disk);
        let report = execute(&plan, &workspace, &disk, None).unwrap();
        assert_eq!(report.skipped, [(ids[0], there.clone())]);
        assert_eq!(report.written, [ids[1]]);
        assert_eq!(disk.get(&there).as_deref(), Some(&b"there before"[..]));

        let (disk, workspace, _, _) = two_to_copy();
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Overwrite), &disk);
        let report = execute(&plan, &workspace, &disk, None).unwrap();
        assert!(report.skipped.is_empty());
        assert_eq!(institution_name(&disk.get(&there).unwrap()), "EDITED");
        assert_eq!(report.left_behind, None);
        assert!(!disk.exists(plan.temp_folder.as_ref().unwrap()));
    }

    // @req-9.3 @unit: a failure at any step leaves the output folder, and
    // everything else, as it was.
    #[test]
    fn a_failure_writing_copies_leaves_the_disk_as_it_was() {
        // Swaps: the file there aside (0), the first copy in (1), the
        // second (2). Folders: the temporary folder (0), `out/rt` (1).
        let failures = [
            (Op::WriteTemp, 0, SaveStep::Temporary),
            (Op::WriteTemp, 1, SaveStep::Temporary),
            (Op::OpenSource, 0, SaveStep::Temporary),
            (Op::ReadBack, 1, SaveStep::Verify),
            (Op::CreateDir, 0, SaveStep::Temporary),
            (Op::CreateDir, 1, SaveStep::Folder),
            (Op::Swap, 0, SaveStep::Move),
            (Op::Swap, 1, SaveStep::Move),
            (Op::Swap, 2, SaveStep::Move),
        ];
        for (op, nth, step) in failures {
            let (disk, workspace, _, before) = two_to_copy();
            let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Overwrite), &disk);
            disk.fail(op, nth);
            let error = execute(&plan, &workspace, &disk, None).unwrap_err();
            assert_eq!(error.step, step, "{op:?} {nth}");
            assert!(error.swapped.is_empty(), "{op:?} {nth}");
            assert!(disk.same_as(&before), "after {op:?} {nth}");
        }
        let (disk, workspace, _, before) = two_to_copy();
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Overwrite), &disk);
        disk.corrupt_read_back(0);
        let error = execute(&plan, &workspace, &disk, None).unwrap_err();
        assert_eq!(error.step, SaveStep::Verify);
        assert_eq!(error.reason, READ_BACK_DIFFERS);
        assert!(disk.same_as(&before));

        let (disk, workspace, _, _) = two_to_copy();
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Overwrite), &disk);
        disk.fail(Op::Swap, 2);
        assert_eq!(
            execute(&plan, &workspace, &disk, None)
                .unwrap_err()
                .to_string(),
            "Couldn't write rtplan-01.dcm: injected failure, while moving it into the output folder. No file was changed, and your edits are still pending."
        );
    }

    // @req-9.3 @unit: when the output folder cannot be put back, the files
    // moved aside are kept in the temporary folder, and the error says so.
    #[test]
    fn a_rollback_of_copies_that_fails_keeps_the_temporary_folder() {
        let (disk, workspace, ids, _) = two_to_copy();
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Overwrite), &disk);
        disk.fail(Op::Swap, 2);
        let wrapped = FailCopyAfterSwap {
            disk: &disk,
            armed: std::cell::Cell::new(false),
            removes_too: true,
        };
        let error = execute(&plan, &workspace, &wrapped, None).unwrap_err();
        assert_eq!(error.swapped, [ids[0]]);
        let temp_folder = plan.temp_folder.clone().unwrap();
        assert!(
            error.reason.ends_with(&format!(
                "the files moved aside are kept in {}",
                display_path(&temp_folder)
            )),
            "{}",
            error.reason
        );
        assert_eq!(
            disk.get(plan.entries[0].aside.as_ref().unwrap()).as_deref(),
            Some(&b"there before"[..])
        );
    }

    #[test]
    fn copies_are_refused_when_the_output_folder_changed_since_planned() {
        let (disk, workspace, _, _) = two_to_copy();
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::RenameNew), &disk);
        disk.put(&plan.entries[1].target, b"new".to_vec());
        let snapshot = disk.snapshot();
        let error = execute(&plan, &workspace, &disk, None).unwrap_err();
        assert_eq!(error.step, SaveStep::Check);
        assert_eq!(error.file.as_deref(), Some("rtplan-01.dcm"));
        assert!(disk.same_as(&snapshot));

        let (disk, workspace, _, _) = two_to_copy();
        let plan = crate::plan::plan(&workspace, &copies(ClashPolicy::Overwrite), &disk);
        disk.remove(&plan.entries[0].target);
        assert!(execute(&plan, &workspace, &disk, None).is_err());
    }

    #[test]
    fn each_step_is_named() {
        let steps = [
            SaveStep::Check,
            SaveStep::Temporary,
            SaveStep::Verify,
            SaveStep::Backup,
            SaveStep::Swap,
            SaveStep::Journal,
            SaveStep::Folder,
            SaveStep::Move,
        ];
        let named: Vec<&str> = steps.iter().map(|step| step.doing()).collect();
        assert_eq!(
            named,
            [
                "checking it",
                "writing its temporary file",
                "verifying its temporary file",
                "backing up the original",
                "swapping it in",
                "recording the save in the journal",
                "making its folder",
                "moving it into the output folder",
            ]
        );
    }

    #[test]
    fn an_edited_value_is_what_the_saved_file_holds() {
        let (disk, workspace, ids, _) = two_edited();
        let plan = plan(&workspace, &options(), &disk);
        execute(&plan, &workspace, &disk, None).unwrap();
        let saved = disk.get(&plan.entries[0].target).unwrap();
        let file = sigiledit_dicom::parse_bytes(&saved, LoadMode::HeaderFirst).unwrap();
        assert_eq!(
            file.body.get(0x0008_0080).map(|e| &e.value),
            workspace
                .get(ids[0])
                .unwrap()
                .file
                .body
                .get(ElementPath::top(0x0008_0080).tag)
                .map(|e| &e.value)
        );
    }
}
