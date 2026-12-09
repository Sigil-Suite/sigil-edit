// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The save journal (requirement 9.6): what a save has done so far, written
//! whole after each step, so that the next launch can finish or roll back a
//! save that was interrupted ([`crate::recover()`]).
//!
//! It lists every file of the save with its temporary file, its backup, and
//! once verified the length and SHA-256 of what was written, so the next
//! launch can tell a temporary file that is whole, and a file already
//! swapped in, without the workspace. Its [`Phase`] says how far the save
//! got: still preparing (no file replaced), swapping, or rolling back.
//!
//! The app says where the journal goes and when the save started
//! ([`JournalSpec`]); the engine reads no clock and knows no app folder. A
//! journal this build cannot read is reported and kept, never guessed at.

use std::fmt;
use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::plan::SavePlan;

/// The journal format this build writes and reads.
pub const JOURNAL_VERSION: u32 = 1;

/// Where a save keeps its journal, and when it started: given by the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalSpec {
    /// The journal file.
    pub path: PathBuf,
    /// When the save started, which the next launch reports.
    pub started: SystemTime,
}

/// How far a save got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Temporary files and backups are being made: no file was replaced.
    Preparing,
    /// Every temporary file was verified and every backup made; the
    /// temporary files are being swapped in.
    Swapping,
    /// A swap failed and the files swapped in are being restored from
    /// their backups.
    RollingBack,
}

/// The last step done for one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileState {
    /// Nothing done yet.
    Planned,
    /// Its temporary file was written and read back whole.
    Verified,
    /// Its original is being backed up: the backup, and the folders made
    /// for it, may be there in part.
    BackingUp,
    /// Its original was backed up.
    BackedUp,
    /// Its temporary file was swapped in.
    Swapped,
    /// It was restored from its backup.
    Restored,
}

/// One file of a save, as the journal records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalFile {
    /// The file the save replaces.
    pub target: PathBuf,
    /// The temporary file it is first written to.
    pub temp: PathBuf,
    /// Its backup; `None` with backups off.
    pub backup: Option<PathBuf>,
    /// The length of what was written, once verified.
    pub len: u64,
    /// The SHA-256 of what was written, in lower-case hex, once verified.
    pub sha256: Option<String>,
    /// The last step done for it.
    pub state: FileState,
}

/// A save's journal: see the module documentation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    /// The format, [`JOURNAL_VERSION`].
    pub version: u32,
    /// When the save started.
    pub started: SystemTime,
    /// How far it got.
    pub phase: Phase,
    /// The folder its backups go in, as the dialog showed it.
    pub backup_folder: Option<PathBuf>,
    /// The folders it made for backups, each before the folders inside it.
    pub folders: Vec<PathBuf>,
    /// Its files, in the plan's order: the entries, then the DICOMDIRs
    /// rebuilt.
    pub files: Vec<JournalFile>,
}

/// Why a journal could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalError(pub String);

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JournalError {}

impl Journal {
    /// The journal of `plan` before anything is written: every file
    /// planned, the DICOMDIRs rebuilt last.
    pub fn new(plan: &SavePlan, started: SystemTime) -> Self {
        Journal {
            version: JOURNAL_VERSION,
            started,
            phase: Phase::Preparing,
            backup_folder: plan.backup_folder.clone(),
            folders: Vec::new(),
            files: plan
                .entries
                .iter()
                .map(|entry| JournalFile {
                    target: entry.target.clone(),
                    temp: entry.temp.clone(),
                    backup: entry.backup.clone(),
                    len: 0,
                    sha256: None,
                    state: FileState::Planned,
                })
                .chain(plan.generated.iter().map(|entry| JournalFile {
                    target: entry.target.clone(),
                    temp: entry.temp.clone(),
                    backup: entry.backup.clone(),
                    len: 0,
                    sha256: None,
                    state: FileState::Planned,
                }))
                .collect(),
        }
    }

    /// The journal as JSON. Fails for a path that is not UTF-8, which JSON
    /// cannot hold.
    pub fn to_json(&self) -> Result<Vec<u8>, JournalError> {
        serde_json::to_vec_pretty(self).map_err(|error| JournalError(error.to_string()))
    }

    /// The journal in `bytes`. Fails for anything but a journal of this
    /// build's version.
    pub fn from_json(bytes: &[u8]) -> Result<Self, JournalError> {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let Version { version } = serde_json::from_slice(bytes)
            .map_err(|error| JournalError(format!("it is not a save journal ({error})")))?;
        if version != JOURNAL_VERSION {
            return Err(JournalError(format!(
                "it is a version {version} journal, which this version of SigilEdit cannot read"
            )));
        }
        serde_json::from_slice(bytes)
            .map_err(|error| JournalError(format!("it is not a save journal ({error})")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn journal() -> Journal {
        Journal {
            version: JOURNAL_VERSION,
            started: SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_000_000),
            phase: Phase::Swapping,
            backup_folder: Some(PathBuf::from("/p").join(".sigiledit-backups")),
            folders: vec![PathBuf::from("/p").join(".sigiledit-backups")],
            files: vec![JournalFile {
                target: PathBuf::from("/p").join("a.dcm"),
                temp: PathBuf::from("/p").join(".a.dcm.sigiledit-tmp"),
                backup: Some(PathBuf::from("/p").join(".sigiledit-backups").join("a.dcm")),
                len: 3,
                sha256: Some("ab".repeat(32)),
                state: FileState::BackedUp,
            }],
        }
    }

    #[test]
    fn a_journal_reads_back_as_written() {
        let journal = journal();
        let json = journal.to_json().unwrap();
        assert_eq!(Journal::from_json(&json).unwrap(), journal);
    }

    #[test]
    fn a_journal_this_build_cannot_read_is_refused() {
        let mut value: serde_json::Value =
            serde_json::from_slice(&journal().to_json().unwrap()).unwrap();
        value["version"] = serde_json::json!(2);
        let error = Journal::from_json(value.to_string().as_bytes()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "it is a version 2 journal, which this version of SigilEdit cannot read"
        );
        assert!(
            Journal::from_json(b"{ not json")
                .unwrap_err()
                .to_string()
                .starts_with("it is not a save journal")
        );
        assert!(Journal::from_json(br#"{"version":1}"#).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_cannot_be_journalled() {
        use std::os::unix::ffi::OsStrExt;
        let mut journal = journal();
        journal.files[0].target = PathBuf::from(std::ffi::OsStr::from_bytes(b"/p/\xff.dcm"));
        assert!(journal.to_json().is_err());
    }
}
