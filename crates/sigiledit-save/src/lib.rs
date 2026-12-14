// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The SigilEdit save engine: writing edits back to disk.
//!
//! This is a core crate. It is usable on its own, outside SigilEdit, and
//! other crates reach it only through its public API. It does not depend on
//! the UI (Slint) or on any other SigilEdit crate's internals. It reads no
//! clock and knows no app folder: the caller passes the date a backup
//! folder is named for, and where the journal goes and when the save
//! started.
//!
//! A save has two halves, so that what the *Save changes* dialog shows is
//! exactly what is written:
//!
//! - [`plan`](mod@plan): [`plan()`] works out a [`SavePlan`] from the
//!   workspace's pending edits and the [`SaveOptions`] chosen: one entry per
//!   file to write, with its temporary file and its backup; which save modes
//!   are available; the files changed on disk since they were opened and
//!   the DICOMDIRs that will no longer match; and the summary the dialog
//!   shows (requirement 9.1). Planning reads the disk and writes nothing.
//! - [`execute`](mod@execute): [`execute()`] writes a plan as one
//!   transaction (requirement 9.6): every file to a temporary file in the
//!   same folder as the file it replaces, read back and compared byte for
//!   byte; then a backup of every original, always kept when several files
//!   are saved in place; then, only once every file passed, each temporary
//!   file swapped in. A failure before the swaps removes what the save made,
//!   and a failure at a swap restores the files already swapped from their
//!   backups: either way no file changes.
//! - [`journal`](mod@journal): each step of a save is recorded in a
//!   [`Journal`] at the path the app gives ([`JournalSpec`]), removed once
//!   the save is done.
//! - [`recover`](mod@recover): at the next launch, [`recover()`] finishes
//!   or rolls back a save the journal shows was interrupted, so every file
//!   of it is all old or all new.
//! - [`copies`](mod@copies): *Write copies* (requirement 9.3) plans and
//!   writes through the same two halves, to a chosen output folder: the
//!   rules that name the copies and their folders are here. Copies are
//!   written to a temporary folder beside the output folder, verified, then
//!   moved in one by one under the clash policy; a failure puts the output
//!   folder back as it was. No original, and no DICOMDIR, is ever written.
//! - [`deid_report`](mod@deid_report): the change report of a
//!   de-identification run (requirements 7.3 and 7.5), [`DeidReport`]:
//!   per file written, each tag altered and the action, never a value, and
//!   the no-guarantee statement last. A run writes its copies through
//!   *Write copies* with [`DeidFolders`] and no change log.
//!
//! - [`dicomdir`](mod@dicomdir): *Rebuild DICOMDIR* (requirement 6.5),
//!   [`build_dicomdir`] writes a DICOMDIR listing the files of a folder as
//!   they will be written; a save in place with it chosen rewrites each
//!   DICOMDIR opened in the same transaction as the files.
//! - [`change_log`](mod@change_log): the change log (requirement 9.5),
//!   one [`ChangeLogRow`] per changed tag, worked out with the plan from
//!   the pending commands: file, tag, old and new value, source, action and
//!   override. [`write_change_log`] writes it with every save, as JSON to
//!   the file the app gives, and exports it as CSV and JSON beside the save
//!   when *Also export it as CSV and JSON* is ticked.
//! - [`dry_run`](mod@dry_run): [`SavePlan::dry_run`] reads the *Dry run*
//!   column (9.4) from the plan: the *files written*, *tags changed* and
//!   *stale dose* counts, one row per file with what changes in it, long
//!   runs of similar files collapsed, the change log last, and the notes on
//!   stale doses (5.7) and agent edits. Because it is read from the plan
//!   [`execute()`] writes, it lists exactly what the save writes.
//!
//! - [`uids`](mod@uids): the per-save *UIDs* choice (requirement 6.2),
//!   [`UidChoice`] in [`SaveOptions`]. With new SOP Instance UIDs, the plan
//!   and the save both work from [`prepare`]'s copy of the workspace, which
//!   gives each edited file a new SOP Instance UID and updates the
//!   references to it in the loaded files, so the dry run and change log
//!   list exactly the UIDs written. The loaded workspace is never changed.
//!
//! The disk is reached through [`SaveFs`], one call per step, so every
//! step's failure is tested on an in-memory disk; [`StdSaveFs`] is the real
//! one. [`names`] gives the temporary files and backups names that clash
//! with nothing, whatever the case.

pub mod change_log;
pub mod copies;
pub mod deid_report;
pub mod dicomdir;
pub mod dry_run;
pub mod execute;
pub mod fs;
pub mod journal;
pub mod names;
pub mod plan;
pub mod recover;
pub mod uids;

#[cfg(test)]
mod test_disk;

pub use change_log::{
    CHANGE_LOG_VERSION, CSV_HEADER, ChangeLog, ChangeLogRow, action_label, write_change_log,
};
pub use copies::{
    COUNTER, DEFAULT_PATTERN, DEID_PATIENT_FOLDER, DeidFolders, FolderNames, MISSING_FOLDER,
    MISSING_VALUE, NamePattern, StandardFolders, mirror_path, safe_name, under_shared, whole_path,
};
pub use deid_report::{
    DEID_CSV_HEADER, DEID_REPORT_VERSION, DeidRefused, DeidReport, DeidReportFile, DeidReportRow,
    DeidReportUid, NOT_WRITTEN, REPLACED_BY, UID_ROW, action_text, failure_reason, path_text,
};
pub use dicomdir::{DicomdirSource, MEDIA_STORAGE_DIRECTORY_STORAGE, build_dicomdir};
pub use dry_run::{
    CHANGE_LOG_ROW, DICOMDIR_REBUILT, DryRun, DryRunRow, UNCHANGED_COPY, UP_TO_DATE, stale_note,
};
pub use execute::{READ_BACK_DIFFERS, SaveError, SaveReport, SaveStep, execute};
pub use fs::{SaveFs, StdSaveFs};
pub use journal::{FileState, Journal, JournalFile, JournalSpec, Phase};
pub use names::{BACKUP_FOLDER, TEMP_SUFFIX, temp_name, unique_name, unique_pair};
pub use plan::{
    Action, Availability, BACKUPS_FORCED_NOTE, CHOOSE_OUTPUT_FOLDER, ClashPolicy, DICOMDIR_KIND,
    GeneratedEntry, Layout, OUTPUT_FOLDER_IS_ROOT, PlanEntry, SaveMode, SaveOptions, SavePlan,
    SaveWarning, StaleDose, ZIP_UNAVAILABLE, plan, plan_with, uids_changed,
};
pub use recover::{Recovered, RecoveryOutcome, recover};
pub use uids::{UidChoice, new_uid_files, prepare, uid_notes};
