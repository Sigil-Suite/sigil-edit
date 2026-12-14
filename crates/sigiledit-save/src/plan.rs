// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a save will write (requirements 9.1 and 9.3): the one model the
//! *Save changes* dialog shows and [`crate::execute()`] writes, so the two
//! cannot disagree.
//!
//! - **Entries.** *Save in place*: one [`PlanEntry`] per file with pending
//!   edits, in load order: the file it overwrites, the temporary file in the
//!   same folder it is first written to, and its backup. *Write copies*:
//!   one per file copied, the edited files and, when chosen, the unedited
//!   ones, never a DICOMDIR: where in the output folder it goes and what
//!   happens when the name is taken there ([`ClashPolicy`]).
//! - **Backups.** On by default, and always on when a save in place
//!   writes more than one file ([`SavePlan::backups_forced`]): a crash
//!   during the swap is then rolled back from them (9.6). They go in `.sigiledit-backups/‹date›` in
//!   the deepest folder the saved files share, or in the folder the user
//!   picked, with the files' layout under the shared folder mirrored
//!   beneath. A name already taken gets a new one, so an existing backup is
//!   never overwritten.
//! - **Modes.** Each save mode, available or not with the reason. *Save in
//!   place* is unavailable when a file came from a zip archive; *Write
//!   copies* always is.
//! - **Copies.** The output is laid out as *Patient / Study / Series*, with
//!   each file named by the *File names* pattern, or as *Mirror source*,
//!   each file at its path under the folders opened
//!   ([`crate::copies`]). Each copy is first written to a hidden temporary
//!   folder beside the output folder. A name taken in the output folder
//!   follows the clash policy; a name another copy of the same write takes,
//!   ignoring case, and the name of any file open, always gets a new one,
//!   so no copy overwrites another or an original.
//! - **Warnings.** Each file changed on disk since it was opened (its
//!   stamp differs), which holds the save until the user reloads it or
//!   chooses to overwrite it anyway; and the DICOMDIRs that will no longer
//!   match when a SOP Instance, Series Instance, Study Instance or Frame of
//!   Reference UID changes (6.5).
//! - **Rebuild DICOMDIR** (6.5). In place, with *Rebuild DICOMDIR* chosen,
//!   each DICOMDIR opened is written again, listing the loaded files of its
//!   folder as they will be written ([`crate::dicomdir`]): a
//!   [`GeneratedEntry`] of the same transaction, with its temporary file,
//!   its backup and its place in the journal. Copies never write one.
//! - **Summary.** *Overwrite 90 files in 3 folders*, and the files by kind
//!   and place: *RTPLAN (1), RTSTRUCT (1) in Planning; CBCT (88) in
//!   Treatment.*
//! - **Change log** (9.5). One row per changed tag of the files written
//!   ([`crate::change_log`]), and where its CSV and JSON are exported when
//!   *Also export it as CSV and JSON* is ticked: in the output folder as
//!   copies, in the backup folder in place, named so they clash with
//!   nothing there. The dry run ([`crate::dry_run`]) is read from the plan,
//!   so it lists exactly what the save writes (9.4).
//!
//! Planning reads stamps and folder listings, and writes nothing.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use sigiledit_dicom::{DicomFile, Value};
use sigiledit_model::open::is_dicomdir;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::workspace::display_path;
use sigiledit_model::{FileId, FileStamp, Location, OpenFile, Source, Workspace};

use crate::change_log::{self, ChangeLogRow};
use crate::copies::{
    DEFAULT_PATTERN, FolderNames, NamePattern, StandardFolders, mirror_path, safe_name,
    under_shared,
};
use crate::fs::SaveFs;
use crate::names::{BACKUP_FOLDER, temp_name, unique_name, unique_pair};
use crate::uids::{UidChoice, prepare, uid_notes};

/// The UIDs a DICOMDIR's records hold, or that change with them: (0008,0018)
/// SOP Instance UID, (0020,000E) Series Instance UID, (0020,000D) Study
/// Instance UID and (0020,0052) Frame of Reference UID. A pending change of
/// any file's own UID of these at the top level means the DICOMDIRs opened
/// no longer match (6.5).
const DICOMDIR_UIDS: [u32; 4] = [0x0008_0018, 0x0020_000E, 0x0020_000D, 0x0020_0052];
/// (0008,0060) Modality: a file's kind in the summary.
const MODALITY: u32 = 0x0008_0060;

/// A rebuilt DICOMDIR's kind in the summary.
pub const DICOMDIR_KIND: &str = "DICOMDIR";

/// Why *Save in place* is unavailable when a file came from a zip archive.
pub const ZIP_UNAVAILABLE: &str = "Files opened from a zip can't be saved in place.";
/// The note beside *Keep backups of the originals* while backups are
/// forced (9.6; Save page).
pub const BACKUPS_FORCED_NOTE: &str = "(always on when several files change)";
/// Why *Write copies* cannot run yet: no output folder.
pub const CHOOSE_OUTPUT_FOLDER: &str = "Choose an output folder.";
/// Why *Write copies* cannot write to the folder chosen: there is no folder
/// above it for the temporary folder.
pub const OUTPUT_FOLDER_IS_ROOT: &str =
    "Choose an output folder inside another folder, not the top of a drive.";

/// How a save writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SaveMode {
    /// Overwrite the opened files, with backups (requirement 9.1).
    #[default]
    InPlace,
    /// Write copies elsewhere, the originals untouched (requirement 9.3).
    Copies,
}

/// Whether a save mode can be chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    /// It can.
    Available,
    /// It cannot, for the reason given, which the dialog shows.
    Unavailable(String),
}

/// How *Write copies* lays the output out (9.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// A folder per patient, study and series, each file named by the
    /// *File names* pattern.
    #[default]
    PatientStudySeries,
    /// Each file at its path under the folders opened, with its own name.
    MirrorSource,
}

/// What *Write copies* does when the output folder already holds a file of
/// the name a copy gets (9.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClashPolicy {
    /// *Rename new file*: the copy gets a name of its own, and both exist.
    #[default]
    RenameNew,
    /// *Skip*: the existing file is kept and the copy is not written.
    Skip,
    /// *Overwrite*: the copy replaces the existing file.
    Overwrite,
}

/// What the user chose in the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveOptions {
    /// The save mode.
    pub mode: SaveMode,
    /// *Keep backups of the originals*: on by default. The user's choice,
    /// which a save in place of several files overrides
    /// ([`SavePlan::keeps_backups`]).
    pub keep_backups: bool,
    /// The backup folder the user picked; `None` for the default.
    pub backup_folder: Option<PathBuf>,
    /// The day of the save, `YYYY-MM-DD`, which the default backup folder
    /// is named for.
    pub date: String,
    /// The files changed on disk the user chose to overwrite anyway, each
    /// with its stamp when they chose: a file that changes again is asked
    /// about again. `None` for a file that was gone.
    pub overwrite_anyway: BTreeMap<FileId, Option<FileStamp>>,
    /// *Write copies*' *Output folder*; `None` until one is chosen.
    pub output_folder: Option<PathBuf>,
    /// *Write copies*' *Folder layout*.
    pub layout: Layout,
    /// *Write copies*' *If a file exists*.
    pub clash: ClashPolicy,
    /// *Write copies*' *File names* pattern, used by the *Patient / Study /
    /// Series* layout.
    pub pattern: String,
    /// *Also copy the N unedited files*: off by default.
    pub include_unedited: bool,
    /// *Write copies* of these files only, the files selected in the
    /// patient tree (story 1044): their edited ones, and with
    /// [`Self::include_unedited`] their unedited ones too, which are then
    /// the ones counted. `None`, the default, takes every open file. A save
    /// in place ignores it.
    pub only_files: Option<BTreeSet<FileId>>,
    /// *Also export it as CSV and JSON*: on by default. The change log is
    /// written with every save whatever it says; it only decides whether
    /// the CSV and JSON are exported beside the save (9.5).
    pub export_change_log: bool,
    /// The RTDOSEs a pending plan edit has flagged as no longer matching
    /// their plan (5.7). The dry run warns about each; nothing is written
    /// for them, and they never block a save.
    pub stale_doses: Vec<StaleDose>,
    /// *Rebuild DICOMDIR*: off by default. In place, each DICOMDIR opened
    /// is written again from the loaded files of its folder (6.5); as
    /// copies it is ignored, and no DICOMDIR is written.
    pub rebuild_dicomdir: bool,
    /// The *UIDs* choice (6.2): *Keep existing UIDs*, the default, or new
    /// SOP Instance UIDs for the edited files ([`crate::uids`]).
    pub uids: UidChoice,
    /// The number the new SOP Instance UIDs are made from, so a plan worked
    /// out again, and the save, give each file the same new UID. The dialog
    /// picks one at random each time it opens.
    pub uid_seed: u128,
}

/// An RTDOSE that no longer matches the plan it references, because a
/// pending edit changed that plan's geometry or MU (5.7). An input to the
/// plan, never an entry of it: nothing in the dose is changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleDose {
    /// The open RTDOSE.
    pub dose: FileId,
    /// Its name as the dry run's note gives it: *Plan dose*.
    pub name: String,
}

impl SaveOptions {
    /// The default options, for a save on `date`.
    pub fn new(date: &str) -> Self {
        SaveOptions {
            mode: SaveMode::InPlace,
            keep_backups: true,
            backup_folder: None,
            date: date.to_owned(),
            overwrite_anyway: BTreeMap::new(),
            output_folder: None,
            layout: Layout::default(),
            clash: ClashPolicy::default(),
            pattern: DEFAULT_PATTERN.to_owned(),
            include_unedited: false,
            only_files: None,
            export_change_log: true,
            stale_doses: Vec::new(),
            rebuild_dicomdir: false,
            uids: UidChoice::Keep,
            uid_seed: 0,
        }
    }
}

/// What the save does to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Overwrites it, through a temporary file: in place, the opened file;
    /// as a copy, a file already in the output folder.
    Overwrite,
    /// Writes a new copy under the name it was meant to have.
    Create,
    /// Writes a new copy under a name of its own, because the name it was
    /// meant to have is taken.
    Rename,
    /// Writes nothing: the name is taken and the clash policy is *Skip*.
    Skip,
}

/// One file the save writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanEntry {
    /// The open file.
    pub file: FileId,
    /// Where it was read from.
    pub source: Location,
    /// The file written: in place, the opened file itself, or for a zip
    /// entry its archive, which is never written; as a copy, the file in the
    /// output folder.
    pub target: PathBuf,
    /// What the save does to it.
    pub action: Action,
    /// Its kind in the summary: its Modality, or *Unknown*.
    pub kind: String,
    /// The folder it is in: the target's.
    pub folder: PathBuf,
    /// The temporary file it is first written to: in place, in its own
    /// folder; as a copy, in the temporary folder.
    pub temp: PathBuf,
    /// Where its original is backed up; `None` when backups are not kept.
    pub backup: Option<PathBuf>,
    /// Its stamp on disk when the plan was made; `None` when it is gone.
    /// As a copy, the stamp of the file it reads Pixel Data from, when it
    /// reads one on disk.
    pub stamp: Option<FileStamp>,
    /// Whether it is written with Pixel Data copied from its source: loaded
    /// header-first, with Pixel Data not in the model.
    pub needs_source: bool,
    /// Whether it has pending edits: always in place; as a copy, `false`
    /// for an unedited file copied as it is.
    pub edited: bool,
    /// As a copy that overwrites a file in the output folder, where that
    /// file is moved, in the temporary folder, until the write is done.
    pub aside: Option<PathBuf>,
}

/// A file a save in place writes that is not an open file: a DICOMDIR
/// rebuilt (6.5). Written through the same transaction as the entries:
/// its temporary file, its backup, its place in the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedEntry {
    /// The DICOMDIR it replaces.
    pub target: PathBuf,
    /// The folder it is in, which its records' paths start from.
    pub folder: PathBuf,
    /// The temporary file it is first written to, in its own folder.
    pub temp: PathBuf,
    /// Where the DICOMDIR it replaces is backed up; `None` when backups
    /// are not kept.
    pub backup: Option<PathBuf>,
    /// The DICOMDIR's stamp on disk when the plan was made.
    pub stamp: Option<FileStamp>,
    /// The open files it lists, each with its path from `folder`, one part
    /// per folder and its name last: every loaded file of the folder, in
    /// load order, as it will be written.
    pub files: Vec<(FileId, Vec<String>)>,
}

/// Something the dialog warns about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveWarning {
    /// The file changed on disk since it was opened, or last saved.
    ChangedOnDisk {
        /// The open file.
        file: FileId,
        /// Its name.
        name: String,
        /// When it changed; `None` when the file system keeps no time or
        /// the file is gone.
        modified: Option<SystemTime>,
        /// Its stamp now; `None` when it is gone.
        now: Option<FileStamp>,
        /// Its length differs from the one Pixel Data would be copied
        /// from: it cannot be overwritten keeping the loaded content.
        length_changed: bool,
        /// It is no longer on disk.
        gone: bool,
        /// It is written with Pixel Data copied from disk.
        needs_source: bool,
    },
    /// A pending edit, or the save's *New SOP Instance UIDs* choice (6.2),
    /// changes a SOP Instance, Series Instance, Study Instance or Frame of
    /// Reference UID while DICOMDIRs are open: they will no longer match,
    /// unless *Rebuild DICOMDIR* is chosen (6.5).
    DicomdirWillNotMatch {
        /// The DICOMDIRs, by path.
        dicomdirs: Vec<PathBuf>,
    },
}

impl SaveWarning {
    /// Whether *Overwrite anyway* can save a changed file: not when Pixel
    /// Data has to be copied from a file that is gone or changed length.
    pub fn can_overwrite_anyway(&self) -> bool {
        match self {
            SaveWarning::ChangedOnDisk {
                length_changed,
                gone,
                needs_source,
                ..
            } => !(*needs_source && (*length_changed || *gone)),
            SaveWarning::DicomdirWillNotMatch { .. } => false,
        }
    }
}

/// What a save will write: see the module documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePlan {
    /// The options it was made with.
    pub options: SaveOptions,
    /// The files written, in load order.
    pub entries: Vec<PlanEntry>,
    /// The DICOMDIRs rebuilt, after the entries: only in place, with
    /// *Rebuild DICOMDIR* chosen.
    pub generated: Vec<GeneratedEntry>,
    /// Each save mode and whether it can be chosen.
    pub modes: Vec<(SaveMode, Availability)>,
    /// What the dialog warns about.
    pub warnings: Vec<SaveWarning>,
    /// The deepest folder the files written share.
    pub shared_folder: Option<PathBuf>,
    /// The folder backups go in, whether or not backups are on.
    pub backup_folder: Option<PathBuf>,
    /// How many commands were pending when it was made: a plan made before
    /// a later edit is out of date.
    pub pending_commands: usize,
    /// As copies, the hidden folder beside the output folder every copy is
    /// first written to; `None` in place, or without a usable output
    /// folder.
    pub temp_folder: Option<PathBuf>,
    /// As copies laid out by *Patient / Study / Series*, why the *File
    /// names* pattern cannot be used; `None` when it can.
    pub pattern_error: Option<String>,
    /// How many loaded files have no pending edits, DICOMDIRs left out:
    /// the *N* of *Also copy the N unedited files*.
    pub unedited_count: usize,
    /// The change log: one row per changed tag of the files written,
    /// oldest edit first (9.5).
    pub change_log: Vec<ChangeLogRow>,
    /// Where the change log is exported, its CSV and its JSON, when *Also
    /// export it as CSV and JSON* is ticked: in the output folder as
    /// copies, once one is chosen; in the backup folder in place, also
    /// when no backup is kept. `None` when nothing is exported.
    pub change_log_export: Option<(PathBuf, PathBuf)>,
    /// How many pending commands came from an agent.
    pub agent_edits: usize,
    /// What the dialog says under the *UIDs* choice ([`crate::uids::uid_notes`]):
    /// nothing with *Keep existing UIDs*.
    pub uid_notes: Vec<String>,
    /// The change log's rows of the *New SOP Instance UIDs* choice: each
    /// new SOP Instance UID, its Media Storage SOP Instance UID (0002,0003)
    /// and each reference updated, which the dry run lists one by one.
    /// Empty with *Keep existing UIDs*.
    pub uid_changes: Vec<ChangeLogRow>,
}

/// The text of a string element, without its padding.
fn text(file: &DicomFile, tag: u32) -> String {
    match file.body.get(tag).map(|element| &element.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// Whether `file` is written with Pixel Data copied from its source.
fn needs_source(file: &DicomFile) -> bool {
    file.deflated_body.is_none()
        && file
            .body
            .elements
            .iter()
            .any(|element| element.value == Value::NotLoaded)
}

/// The deepest folder all of `folders` are in; `None` when they share none,
/// as folders on two Windows drives do.
fn shared(folders: &[&Path]) -> Option<PathBuf> {
    let (first, rest) = folders.split_first()?;
    let mut common: Vec<Component> = first.components().collect();
    for folder in rest {
        let same = common
            .iter()
            .zip(folder.components())
            .take_while(|(a, b)| **a == *b)
            .count();
        common.truncate(same);
    }
    (!common.is_empty()).then(|| common.into_iter().collect())
}

/// Whether a save in `options`' mode of `files` files cannot do without
/// backups: one in place of more than one file (9.6).
fn backups_forced(options: &SaveOptions, files: usize) -> bool {
    options.mode == SaveMode::InPlace && files > 1
}

/// Whether a save in `options`' mode of `files` files keeps backups: never
/// as copies, which replace no original.
fn keeps_backups(options: &SaveOptions, files: usize) -> bool {
    options.mode == SaveMode::InPlace && (backups_forced(options, files) || options.keep_backups)
}

/// Works out what saving `workspace`'s pending edits with `options` will
/// write, reading stamps and folder listings from `fs`. Writes nothing.
/// Copies laid out by *Patient / Study / Series* are put in folders named
/// by [`StandardFolders`].
pub fn plan(workspace: &Workspace, options: &SaveOptions, fs: &dyn SaveFs) -> SavePlan {
    plan_with(workspace, options, fs, &StandardFolders)
}

/// [`plan()`], with the patient, study and series folders of copies named
/// by `folders`.
///
/// With new SOP Instance UIDs chosen, the plan is made from the workspace
/// as the save writes it ([`prepare`]): the new UIDs, their (0002,0003)
/// lines and the references updated are among its pending changes, so the
/// entries, file names, warnings, change log and dry run include them.
/// `workspace` is not changed.
pub fn plan_with(
    workspace: &Workspace,
    options: &SaveOptions,
    fs: &dyn SaveFs,
    folders: &dyn FolderNames,
) -> SavePlan {
    let prepared = prepare(workspace, options);
    let mut plan = plan_prepared(&prepared, options, fs, folders);
    plan.uid_notes = uid_notes(workspace, options);
    // The save's own command, applied last to the prepared copy.
    if let (Cow::Owned(prepared), Some(command)) = (&prepared, prepared.pending().last()) {
        debug_assert_eq!(prepared.pending().len(), workspace.pending().len() + 1);
        plan.uid_changes = change_log::command_rows(command, &plan.entries);
    }
    plan
}

/// [`plan_with`], from the workspace as the save writes it.
fn plan_prepared(
    workspace: &Workspace,
    options: &SaveOptions,
    fs: &dyn SaveFs,
    folders: &dyn FolderNames,
) -> SavePlan {
    let unedited_count = {
        let pending = workspace.pending_files();
        workspace
            .files()
            .iter()
            .filter(|open| copies_may_take(options, open.id))
            .filter(|open| !pending.contains(&open.id) && !is_dicomdir(&open.file))
            .count()
    };
    let mut plan = match options.mode {
        SaveMode::InPlace => plan_in_place(workspace, options, fs),
        SaveMode::Copies => plan_copies(workspace, options, fs, folders),
    };
    plan.unedited_count = unedited_count;
    plan.change_log = change_log::rows(workspace, &plan.entries);
    plan.agent_edits = workspace
        .pending()
        .iter()
        .filter(|command| command.source == Source::Agent)
        .count();
    plan.change_log_export = export_paths(&plan, fs);
    plan
}

/// The change log's CSV and JSON name.
const CHANGE_LOG_STEM: &str = "changelog";

/// Where `plan`'s change log is exported: see [`SavePlan::change_log_export`].
/// Both files get the lowest ` (n)` free for both, ignoring case, among
/// the names in the folder and those this save gives there.
fn export_paths(plan: &SavePlan, fs: &dyn SaveFs) -> Option<(PathBuf, PathBuf)> {
    if !plan.options.export_change_log {
        return None;
    }
    let folder = match plan.options.mode {
        SaveMode::InPlace => plan.backup_folder.clone()?,
        SaveMode::Copies => {
            plan.temp_folder.as_ref()?;
            plan.options.output_folder.clone()?
        }
    };
    let mut taken = fs.list(&folder).unwrap_or_default();
    let given = plan.entries.iter().flat_map(|entry| {
        let target = (plan.options.mode == SaveMode::Copies && entry.action != Action::Skip)
            .then_some(&entry.target);
        target.into_iter().chain(&entry.backup)
    });
    taken.extend(
        given
            .filter(|path| path.parent() == Some(folder.as_path()))
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned()),
    );
    let (csv, json) = unique_pair(
        taken.iter().map(String::as_str),
        CHANGE_LOG_STEM,
        ".csv",
        ".json",
    );
    Some((folder.join(csv), folder.join(json)))
}

/// The modes, given whether a file with pending edits came from a zip.
fn modes(workspace: &Workspace) -> Vec<(SaveMode, Availability)> {
    let pending = workspace.pending_files();
    let from_zip = workspace.files().iter().any(|open| {
        pending.contains(&open.id) && matches!(open.location, Location::ZipEntry { .. })
    });
    let in_place = if from_zip {
        Availability::Unavailable(ZIP_UNAVAILABLE.to_owned())
    } else {
        Availability::Available
    };
    vec![
        (SaveMode::InPlace, in_place),
        (SaveMode::Copies, Availability::Available),
    ]
}

/// A file's kind in the summary: its Modality, or *Unknown*.
fn kind(open: &OpenFile) -> String {
    match text(&open.file, MODALITY) {
        modality if modality.is_empty() => "Unknown".to_owned(),
        modality => modality,
    }
}

/// [`plan()`] in place.
fn plan_in_place(workspace: &Workspace, options: &SaveOptions, fs: &dyn SaveFs) -> SavePlan {
    let pending = workspace.pending_files();
    let files: Vec<_> = workspace
        .files()
        .iter()
        .filter(|open| pending.contains(&open.id))
        .collect();

    let mut entries = Vec::new();
    // Temporary file names already given, by folder.
    let mut temps: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for open in &files {
        let target = match &open.location {
            Location::Disk(path) => path.clone(),
            Location::ZipEntry { archive, .. } => archive.clone(),
        };
        let folder = target.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let given = temps
            .entry(folder.clone())
            .or_insert_with(|| fs.list(&folder).unwrap_or_default());
        let temp_file = temp_name(&name, given.iter().map(String::as_str));
        given.push(temp_file.clone());
        entries.push(PlanEntry {
            file: open.id,
            source: open.location.clone(),
            temp: folder.join(&temp_file),
            target,
            action: Action::Overwrite,
            kind: kind(open),
            folder,
            backup: None,
            stamp: None,
            needs_source: needs_source(&open.file),
            edited: true,
            aside: None,
        });
    }

    let mut generated = Vec::new();
    if options.rebuild_dicomdir {
        for dicomdir in workspace.dicomdirs() {
            let Ok(stamp) = fs.stamp(dicomdir) else {
                continue;
            };
            let folder = dicomdir.parent().map(Path::to_path_buf).unwrap_or_default();
            let name = dicomdir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let given = temps
                .entry(folder.clone())
                .or_insert_with(|| fs.list(&folder).unwrap_or_default());
            let temp_file = temp_name(&name, given.iter().map(String::as_str));
            given.push(temp_file.clone());
            generated.push(GeneratedEntry {
                target: dicomdir.clone(),
                temp: folder.join(&temp_file),
                files: dicomdir_files(workspace, &folder),
                folder,
                backup: None,
                stamp: Some(stamp),
            });
        }
    }
    let written = entries.len() + generated.len();

    let folders: Vec<&Path> = entries
        .iter()
        .map(|entry| entry.folder.as_path())
        .chain(generated.iter().map(|entry| entry.folder.as_path()))
        .collect();
    let shared_folder = shared(&folders);
    // With no folder shared, as for files on two drives, the backups go in
    // the first file's folder, each under its whole path, drive and all.
    let backup_folder = match (&options.backup_folder, &shared_folder) {
        (Some(picked), _) => Some(picked.clone()),
        (None, Some(shared)) => Some(shared.join(BACKUP_FOLDER).join(&options.date)),
        (None, None) => folders
            .first()
            .map(|folder| folder.join(BACKUP_FOLDER).join(&options.date)),
    };
    if keeps_backups(options, written)
        && let Some(root) = &backup_folder
    {
        // Backup names already given, by folder.
        let mut given: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        let targets = entries
            .iter_mut()
            .map(|entry| (&entry.target, &mut entry.backup))
            .chain(
                generated
                    .iter_mut()
                    .map(|entry| (&entry.target, &mut entry.backup)),
            );
        for (target, backup) in targets {
            let mirrored = root.join(under_shared(target, shared_folder.as_deref()));
            let dir = mirrored.parent().map(Path::to_path_buf).unwrap_or_default();
            let name = mirrored
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let taken = given
                .entry(dir.clone())
                .or_insert_with(|| fs.list(&dir).unwrap_or_default());
            let unique = unique_name(taken.iter().map(String::as_str), &name);
            taken.push(unique.clone());
            *backup = Some(dir.join(unique));
        }
    }

    let modes = modes(workspace);

    let mut warnings = Vec::new();
    for entry in &mut entries {
        let Some(open) = workspace.get(entry.file) else {
            continue;
        };
        if !matches!(entry.source, Location::Disk(_)) {
            continue;
        }
        let now = fs.stamp(&entry.target).ok();
        entry.stamp = now;
        if now.is_some() && now == open.stamp {
            continue;
        }
        warnings.push(SaveWarning::ChangedOnDisk {
            file: entry.file,
            name: open.location.file_name(),
            modified: now.and_then(|stamp| stamp.modified),
            now,
            length_changed: now.is_some_and(|stamp| stamp.len != open.file.source_len),
            gone: now.is_none(),
            needs_source: entry.needs_source,
        });
    }
    if uids_changed(workspace) && !workspace.dicomdirs().is_empty() {
        warnings.push(SaveWarning::DicomdirWillNotMatch {
            dicomdirs: workspace.dicomdirs().iter().cloned().collect(),
        });
    }

    SavePlan {
        options: options.clone(),
        entries,
        generated,
        modes,
        warnings,
        shared_folder,
        backup_folder,
        pending_commands: workspace.pending().len(),
        temp_folder: None,
        pattern_error: None,
        unedited_count: 0,
        change_log: Vec::new(),
        change_log_export: None,
        agent_edits: 0,
        uid_notes: Vec::new(),
        uid_changes: Vec::new(),
    }
}

/// Whether a pending change sets a file's own SOP Instance, Series
/// Instance, Study Instance or Frame of Reference UID: then the DICOMDIRs
/// opened no longer match (6.5).
pub fn uids_changed(workspace: &Workspace) -> bool {
    workspace
        .pending()
        .iter()
        .flat_map(|command| &command.changes)
        .any(|change| {
            let path = change.path();
            path.steps.is_empty() && DICOMDIR_UIDS.contains(&path.tag)
        })
}

/// The open files a DICOMDIR in `folder` lists when rebuilt: every loaded
/// file on disk under `folder` but a DICOMDIR, in load order, each with its
/// path from `folder`. A file outside the folder, or in a zip, is left out.
fn dicomdir_files(workspace: &Workspace, folder: &Path) -> Vec<(FileId, Vec<String>)> {
    workspace
        .files()
        .iter()
        .filter(|open| !is_dicomdir(&open.file))
        .filter_map(|open| {
            let Location::Disk(path) = &open.location else {
                return None;
            };
            let rest = path.strip_prefix(folder).ok()?;
            let parts: Vec<String> = rest
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            (!parts.is_empty()).then_some((open.id, parts))
        })
        .collect()
}

/// `path` as a key that is the same for paths that differ only in case,
/// and for a canonical Windows path and the same path as a folder dialog
/// gives it, without `\\?\`.
fn folded(path: &Path) -> String {
    display_path(path).to_lowercase()
}

/// The folders of a write of copies, spelled as first met: a folder whose
/// name differs only in case from one met before, in this write or on disk,
/// is that folder, as the Windows and macOS file systems take it.
struct Folders<'a> {
    fs: &'a dyn SaveFs,
    /// The spelling of each folder met, by its folded path.
    spelled: HashMap<String, PathBuf>,
}

impl Folders<'_> {
    /// `relative`, under `root`, with each folder spelled as first met.
    fn place(&mut self, root: &Path, relative: &Path) -> PathBuf {
        let mut at = root.to_path_buf();
        for part in relative.iter() {
            let wanted = at.join(part);
            let key = folded(&wanted);
            if let Some(known) = self.spelled.get(&key) {
                at = known.clone();
                continue;
            }
            let lower = part.to_string_lossy().to_lowercase();
            let on_disk = self
                .fs
                .list(&at)
                .unwrap_or_default()
                .into_iter()
                .find(|name| name.to_lowercase() == lower);
            let spelled = match on_disk {
                Some(name) => at.join(name),
                None => wanted,
            };
            self.spelled.insert(key, spelled.clone());
            at = spelled;
        }
        at
    }
}

/// Whether a write of copies with `options` may take file `id`: any file,
/// or with [`SaveOptions::only_files`], those it lists. Always in place.
fn copies_may_take(options: &SaveOptions, id: FileId) -> bool {
    options.mode != SaveMode::Copies
        || options
            .only_files
            .as_ref()
            .is_none_or(|only| only.contains(&id))
}

/// [`plan()`] as copies.
fn plan_copies(
    workspace: &Workspace,
    options: &SaveOptions,
    fs: &dyn SaveFs,
    folder_names: &dyn FolderNames,
) -> SavePlan {
    let pending = workspace.pending_files();
    let files: Vec<&OpenFile> = workspace
        .files()
        .iter()
        .filter(|open| options.include_unedited || pending.contains(&open.id))
        .filter(|open| copies_may_take(options, open.id))
        .filter(|open| !is_dicomdir(&open.file))
        .collect();

    // The folders of every file opened, which *Mirror source* keeps under the
    // deepest they share: measured over all of them, not only the files this
    // write copies, so a file keeps its path under the opened folders whatever
    // is edited or included.
    let source_folders: Vec<&Path> = workspace
        .files()
        .iter()
        .filter_map(|open| match &open.location {
            Location::Disk(path) => path.parent(),
            Location::ZipEntry { archive, .. } => archive.parent(),
        })
        .collect();
    let shared_folder = shared(&source_folders);

    let (pattern, pattern_error) = match options.layout {
        Layout::PatientStudySeries => match NamePattern::parse(&options.pattern) {
            Ok(pattern) => (Some(pattern), None),
            Err(reason) => (None, Some(reason)),
        },
        Layout::MirrorSource => (None, None),
    };

    // The files open, their archives and DICOMDIRs, which a copy never
    // replaces, whatever the policy.
    let mut originals: HashSet<String> = workspace
        .files()
        .iter()
        .map(|open| match &open.location {
            Location::Disk(path) => folded(path),
            Location::ZipEntry { archive, .. } => folded(archive),
        })
        .collect();
    originals.extend(workspace.dicomdirs().iter().map(|path| folded(path)));

    let output = options.output_folder.as_deref();
    let temp_folder = output.and_then(|output| {
        let parent = output.parent().filter(|p| !p.as_os_str().is_empty())?;
        let name = output.file_name()?.to_string_lossy().into_owned();
        let listing = fs.list(parent).unwrap_or_default();
        Some(parent.join(temp_name(&name, listing.iter().map(String::as_str))))
    });
    let root = output.map(Path::to_path_buf).unwrap_or_default();

    let mut folders = Folders {
        fs,
        spelled: HashMap::new(),
    };
    // The names in each target folder: on disk, and given by this write.
    let mut existing: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let mut given: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let mut entries = Vec::new();
    for (index, open) in files.iter().enumerate() {
        let (relative_folder, wanted) = match options.layout {
            Layout::PatientStudySeries => {
                let [patient, study, series] = folder_names.folders(&open.file);
                let name = match &pattern {
                    Some(pattern) => pattern.name_at(&open.file, index),
                    None => safe_name(&open.location.file_name(), "unknown"),
                };
                (Path::new(&patient).join(study).join(series), name)
            }
            Layout::MirrorSource => {
                let mirrored = mirror_path(&open.location, shared_folder.as_deref());
                let name = mirrored
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| open.location.file_name());
                let folder = mirrored.parent().map(Path::to_path_buf).unwrap_or_default();
                (folder, name)
            }
        };
        // Never a file named DICOMDIR, which readers take for an index.
        let wanted = if wanted.eq_ignore_ascii_case("DICOMDIR") {
            format!("{wanted}.dcm")
        } else {
            wanted
        };
        let folder = folders.place(&root, &relative_folder);
        let on_disk = existing.entry(folder.clone()).or_insert_with(|| {
            if output.is_some() {
                fs.list(&folder).unwrap_or_default()
            } else {
                Vec::new()
            }
        });
        let taken_here = given.entry(folder.clone()).or_default();
        let lower = wanted.to_lowercase();
        let in_write = taken_here.iter().any(|name| name.to_lowercase() == lower);
        let there = on_disk
            .iter()
            .find(|name| name.to_lowercase() == lower)
            .cloned();
        let original = originals.contains(&folded(&folder.join(&wanted)));
        let unique = || {
            unique_name(
                on_disk.iter().chain(taken_here.iter()).map(String::as_str),
                &wanted,
            )
        };
        let (action, name) = if in_write || original {
            (Action::Rename, unique())
        } else {
            match (there, options.clash) {
                (None, _) => (Action::Create, wanted.clone()),
                (Some(_), ClashPolicy::RenameNew) => (Action::Rename, unique()),
                (Some(there), ClashPolicy::Skip) => (Action::Skip, there),
                // The file there, by its own spelling.
                (Some(there), ClashPolicy::Overwrite) => (Action::Overwrite, there),
            }
        };
        if action != Action::Skip {
            taken_here.push(name.clone());
        }
        let temp = temp_folder
            .as_ref()
            .map(|temp| temp.join(format!("{index:06}.dcm")))
            .unwrap_or_default();
        let aside = (action == Action::Overwrite)
            .then(|| {
                temp_folder
                    .as_ref()
                    .map(|temp| temp.join(format!("old-{index:06}.dcm")))
            })
            .flatten();
        let needs_source = needs_source(&open.file);
        entries.push(PlanEntry {
            file: open.id,
            source: open.location.clone(),
            target: folder.join(&name),
            action,
            kind: kind(open),
            folder,
            temp,
            backup: None,
            stamp: None,
            needs_source,
            edited: pending.contains(&open.id),
            aside,
        });
    }

    // Only a copy that reads Pixel Data from disk depends on the file there.
    let mut warnings = Vec::new();
    for entry in &mut entries {
        let (Location::Disk(path), true) = (&entry.source, entry.needs_source) else {
            continue;
        };
        let Some(open) = workspace.get(entry.file) else {
            continue;
        };
        let now = fs.stamp(path).ok();
        entry.stamp = now;
        if now.is_some() && now == open.stamp {
            continue;
        }
        warnings.push(SaveWarning::ChangedOnDisk {
            file: entry.file,
            name: open.location.file_name(),
            modified: now.and_then(|stamp| stamp.modified),
            now,
            length_changed: now.is_some_and(|stamp| stamp.len != open.file.source_len),
            gone: now.is_none(),
            needs_source: true,
        });
    }

    SavePlan {
        options: options.clone(),
        entries,
        generated: Vec::new(),
        modes: modes(workspace),
        warnings,
        shared_folder,
        backup_folder: None,
        pending_commands: workspace.pending().len(),
        temp_folder,
        pattern_error,
        unedited_count: 0,
        change_log: Vec::new(),
        change_log_export: None,
        agent_edits: 0,
        uid_notes: Vec::new(),
        uid_changes: Vec::new(),
    }
}

impl SavePlan {
    /// How many files it writes: every entry but those skipped, and every
    /// DICOMDIR rebuilt.
    pub fn file_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.action != Action::Skip)
            .count()
            + self.generated.len()
    }

    /// The copies not written because their name is taken in the output
    /// folder and the clash policy is *Skip*.
    pub fn skipped(&self) -> impl Iterator<Item = &PlanEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.action == Action::Skip)
    }

    /// The copies written under a name of their own, because the name they
    /// were meant to have is taken.
    pub fn renamed(&self) -> impl Iterator<Item = &PlanEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.action == Action::Rename)
    }

    /// Why *Write copies* cannot run as chosen: no output folder, one at the
    /// top of a drive, a *File names* pattern that cannot be used, or every
    /// file skipped. `None` when it can, and in place.
    pub fn copies_blocked(&self) -> Option<String> {
        if self.options.mode != SaveMode::Copies {
            return None;
        }
        if self.options.output_folder.is_none() {
            return Some(CHOOSE_OUTPUT_FOLDER.to_owned());
        }
        if self.temp_folder.is_none() {
            return Some(OUTPUT_FOLDER_IS_ROOT.to_owned());
        }
        if let Some(reason) = &self.pattern_error {
            return Some(reason.clone());
        }
        if !self.entries.is_empty() && self.file_count() == 0 {
            return Some(format!(
                "Every file would be skipped: {} in the output folder.",
                if self.entries.len() == 1 {
                    "its name is taken"
                } else {
                    "their names are taken"
                }
            ));
        }
        None
    }

    /// Whether backups are on whatever the user chose: the save is in place
    /// and writes more than one file, so that a crash during the swap can
    /// be rolled back (9.6). The dialog shows *Keep backups of the
    /// originals* ticked and disabled, with [`BACKUPS_FORCED_NOTE`].
    pub fn backups_forced(&self) -> bool {
        backups_forced(&self.options, self.entries.len() + self.generated.len())
    }

    /// Whether the save keeps backups: forced, or chosen.
    pub fn keeps_backups(&self) -> bool {
        keeps_backups(&self.options, self.entries.len() + self.generated.len())
    }

    /// The folders the files are in, in first-seen order, those of the
    /// DICOMDIRs rebuilt last.
    fn folders(&self) -> Vec<&Path> {
        let mut folders: Vec<&Path> = Vec::new();
        let all = self
            .entries
            .iter()
            .map(|entry| &entry.folder)
            .chain(self.generated.iter().map(|entry| &entry.folder));
        for folder in all {
            if !folders.contains(&folder.as_path()) {
                folders.push(folder);
            }
        }
        folders
    }

    /// The summary's heading: *Overwrite 90 files in 3 folders*.
    pub fn heading(&self) -> String {
        format!(
            "Overwrite {} in {}",
            count_text(self.file_count(), "file", "files"),
            count_text(self.folders().len(), "folder", "folders")
        )
    }

    /// A folder as the summary names it: from the shared folder, or by its
    /// own name when it is the shared folder.
    fn place(&self, folder: &Path) -> String {
        let own_name = || {
            folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| display_path(folder))
        };
        match self
            .shared_folder
            .as_deref()
            .and_then(|shared| folder.strip_prefix(shared).ok())
        {
            Some(rest) if !rest.as_os_str().is_empty() => display_path(rest),
            _ => own_name(),
        }
    }

    /// The summary's line: the files by kind and place, folders in the
    /// order first met and kinds in each the same, *RTPLAN (1), RTSTRUCT
    /// (1) in Planning; CBCT (88) in Treatment.*
    pub fn listing(&self) -> String {
        let groups: Vec<String> = self
            .folders()
            .into_iter()
            .map(|folder| {
                let mut kinds: Vec<(&str, usize)> = Vec::new();
                let written = self
                    .entries
                    .iter()
                    .filter(|e| e.folder == folder)
                    .map(|e| e.kind.as_str())
                    .chain(
                        self.generated
                            .iter()
                            .filter(|e| e.folder == folder)
                            .map(|_| DICOMDIR_KIND),
                    );
                for written in written {
                    match kinds.iter_mut().find(|(kind, _)| *kind == written) {
                        Some((_, count)) => *count += 1,
                        None => kinds.push((written, 1)),
                    }
                }
                let kinds: Vec<String> = kinds
                    .iter()
                    .map(|(kind, count)| format!("{kind} ({count})"))
                    .collect();
                format!("{} in {}", kinds.join(", "), self.place(folder))
            })
            .collect();
        if groups.is_empty() {
            String::new()
        } else {
            format!("{}.", groups.join("; "))
        }
    }

    /// Whether `mode` can be chosen, and if not why.
    pub fn availability(&self, mode: SaveMode) -> Availability {
        self.modes
            .iter()
            .find(|(m, _)| *m == mode)
            .map(|(_, availability)| availability.clone())
            .unwrap_or_else(|| Availability::Unavailable(String::new()))
    }

    /// The files changed on disk, as warned.
    pub fn changed(&self) -> impl Iterator<Item = &SaveWarning> {
        self.warnings
            .iter()
            .filter(|warning| matches!(warning, SaveWarning::ChangedOnDisk { .. }))
    }

    /// The DICOMDIRs that will no longer match, when any.
    pub fn stale_dicomdirs(&self) -> Option<&[PathBuf]> {
        self.warnings.iter().find_map(|warning| match warning {
            SaveWarning::DicomdirWillNotMatch { dicomdirs } => Some(dicomdirs.as_slice()),
            SaveWarning::ChangedOnDisk { .. } => None,
        })
    }

    /// The files changed on disk the user has not settled: neither reloaded
    /// (then they are no longer changed) nor chosen to overwrite anyway as
    /// they are now. As copies, which overwrite none of them, only a reload
    /// settles one.
    pub fn unresolved(&self) -> Vec<FileId> {
        let copies = self.options.mode == SaveMode::Copies;
        self.changed()
            .filter_map(|warning| match warning {
                SaveWarning::ChangedOnDisk { file, now, .. } => {
                    let chosen = !copies
                        && self.options.overwrite_anyway.get(file) == Some(now)
                        && warning.can_overwrite_anyway();
                    (!chosen).then_some(*file)
                }
                SaveWarning::DicomdirWillNotMatch { .. } => None,
            })
            .collect()
    }

    /// Whether the save can run: something to write, its mode available,
    /// every changed file settled, and as copies nothing in
    /// [`SavePlan::copies_blocked`]. A DICOMDIR rebuilt is something to
    /// write, with no pending edit.
    pub fn can_execute(&self) -> bool {
        !(self.entries.is_empty() && self.generated.is_empty())
            && self.availability(self.options.mode) == Availability::Available
            && self.unresolved().is_empty()
            && self.copies_blocked().is_none()
    }

    /// Whether the plan still fits `workspace`: the same number of pending
    /// commands, on the same files, as the save writes it (with new SOP
    /// Instance UIDs chosen, the files whose references they update
    /// included). Unedited copies are not counted, nor a DICOMDIR, which
    /// copies leave out.
    pub fn is_current(&self, workspace: &Workspace) -> bool {
        self.fits(&prepare(workspace, &self.options))
    }

    /// [`SavePlan::is_current`], for the workspace as the save writes it,
    /// already [prepared](prepare).
    pub(crate) fn fits(&self, workspace: &Workspace) -> bool {
        let files: HashSet<FileId> = self
            .entries
            .iter()
            .filter(|entry| entry.edited)
            .map(|entry| entry.file)
            .collect();
        let pending: HashSet<FileId> = workspace
            .pending_files()
            .into_iter()
            .filter(|&id| {
                self.options.mode == SaveMode::InPlace
                    || (copies_may_take(&self.options, id)
                        && workspace
                            .get(id)
                            .is_some_and(|open| !is_dicomdir(&open.file)))
            })
            .collect();
        workspace.pending().len() == self.pending_commands && pending == files
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_disk::{TestDisk, opened, set};
    use sigiledit_dicom::ElementPath;
    use sigiledit_model::{CommandKind, Edit, Source};

    /// (0008,0018) SOP Instance UID.
    const SOP_INSTANCE_UID: u32 = 0x0008_0018;

    fn date() -> SaveOptions {
        SaveOptions::new("2026-12-07")
    }

    fn p(parts: &[&str]) -> PathBuf {
        parts
            .iter()
            .fold(PathBuf::from("/"), |path, part| path.join(part))
    }

    #[test]
    fn nothing_pending_plans_nothing() {
        let (disk, workspace) = opened();
        let plan = plan(&workspace, &date(), &disk);
        assert!(plan.entries.is_empty());
        assert!(!plan.can_execute());
        assert_eq!(plan.heading(), "Overwrite 0 files in 0 folders");
        assert_eq!(plan.listing(), "");
        assert_eq!(plan.backup_folder, None);
    }

    #[test]
    fn one_file_is_overwritten_through_a_temporary_file_with_a_backup() {
        let (disk, mut workspace) = opened();
        let ct = set(&mut workspace, &["ct/ct-001.dcm"]);
        let plan = plan(&workspace, &date(), &disk);
        assert_eq!(plan.entries.len(), 1);
        let entry = &plan.entries[0];
        assert_eq!(entry.file, ct[0]);
        assert_eq!(entry.target, p(&["p", "ct", "ct-001.dcm"]));
        assert_eq!(entry.temp, p(&["p", "ct", ".ct-001.dcm.sigiledit-tmp"]));
        assert_eq!(entry.kind, "CT");
        assert_eq!(entry.action, Action::Overwrite);
        assert!(entry.needs_source);
        let root = p(&["p", "ct", ".sigiledit-backups", "2026-12-07"]);
        assert_eq!(plan.backup_folder, Some(root.clone()));
        assert_eq!(entry.backup, Some(root.join("ct-001.dcm")));
        assert_eq!(plan.heading(), "Overwrite 1 file in 1 folder");
        assert_eq!(plan.listing(), "CT (1) in ct.");
        assert!(plan.warnings.is_empty());
        assert!(plan.can_execute());
        assert!(plan.is_current(&workspace));
    }

    #[test]
    fn several_folders_share_one_backup_folder_with_their_layout_mirrored() {
        let (disk, mut workspace) = opened();
        set(
            &mut workspace,
            &[
                "rt/rtplan-01.dcm",
                "ct/ct-001.dcm",
                "cbct-01/cbct-001.dcm",
                "rt/rtstruct-01.dcm",
            ],
        );
        let plan = plan(&workspace, &date(), &disk);
        let root = p(&["p", ".sigiledit-backups", "2026-12-07"]);
        assert_eq!(plan.shared_folder, Some(p(&["p"])));
        assert_eq!(plan.backup_folder, Some(root.clone()));
        let backups: Vec<PathBuf> = plan
            .entries
            .iter()
            .map(|entry| entry.backup.clone().unwrap())
            .collect();
        // Load order: the folders by name.
        assert_eq!(
            backups,
            [
                root.join("cbct-01").join("cbct-001.dcm"),
                root.join("ct").join("ct-001.dcm"),
                root.join("rt").join("rtplan-01.dcm"),
                root.join("rt").join("rtstruct-01.dcm"),
            ]
        );
        assert_eq!(plan.heading(), "Overwrite 4 files in 3 folders");
        assert_eq!(
            plan.listing(),
            "CT (1) in cbct-01; CT (1) in ct; RTPLAN (1), RTSTRUCT (1) in rt."
        );
    }

    // @req-9.5: in place, the change log is exported to the backup folder,
    // the dated one also when no backup is kept; beside the backups, it
    // takes no name they take.
    #[test]
    fn the_change_log_is_exported_to_the_backup_folder_even_without_backups() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let off = SaveOptions {
            keep_backups: false,
            ..date()
        };
        let plan = plan(&workspace, &off, &disk);
        assert!(!plan.keeps_backups());
        let root = p(&["p", "ct", ".sigiledit-backups", "2026-12-07"]);
        assert_eq!(
            plan.change_log_export,
            Some((root.join("changelog.csv"), root.join("changelog.json")))
        );

        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let picked = p(&["backups"]);
        let options = SaveOptions {
            backup_folder: Some(picked.clone()),
            ..date()
        };
        // A backup this save makes takes `changelog.json` there: as if the
        // file were named so.
        let mut plan = super::plan(&workspace, &options, &disk);
        plan.entries[0].backup = Some(picked.join("changelog.json"));
        assert_eq!(
            export_paths(&plan, &disk),
            Some((
                picked.join("changelog (2).csv"),
                picked.join("changelog (2).json")
            ))
        );
    }

    #[test]
    fn a_picked_folder_is_used_as_picked_and_a_taken_name_gets_a_new_one() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "ct/ct-002.dcm"]);
        let picked = p(&["backups"]);
        disk.put(&picked.join("ct-001.dcm"), b"an earlier backup".to_vec());
        disk.put(&picked.join("CT-002.DCM"), b"another".to_vec());
        let options = SaveOptions {
            backup_folder: Some(picked.clone()),
            ..date()
        };
        let plan = plan(&workspace, &options, &disk);
        assert_eq!(plan.backup_folder, Some(picked.clone()));
        assert_eq!(
            plan.entries
                .iter()
                .map(|entry| entry.backup.clone().unwrap())
                .collect::<Vec<_>>(),
            [picked.join("ct-001 (2).dcm"), picked.join("ct-002 (2).dcm")]
        );
    }

    // @req-9.6 @unit
    // Scenario: Backups cannot be turned off for multi-file in-place saves
    //   Given backups are turned off in settings
    //   When the user saves several files in place
    //   Then backups are still written and the dialog says why
    #[test]
    fn backups_cannot_be_turned_off_for_a_save_in_place_of_several_files() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "rt/rtplan-01.dcm"]);
        let off = SaveOptions {
            keep_backups: false,
            ..date()
        };
        let plan = plan(&workspace, &off, &disk);
        assert!(plan.backups_forced());
        assert!(plan.keeps_backups());
        assert!(!plan.options.keep_backups, "the user's choice is kept");
        assert!(plan.entries.iter().all(|entry| entry.backup.is_some()));
        assert_eq!(BACKUPS_FORCED_NOTE, "(always on when several files change)");

        // One file follows the choice.
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let one = super::plan(&workspace, &off, &disk);
        assert!(!one.backups_forced());
        assert!(!one.keeps_backups());
        assert_eq!(one.entries[0].backup, None);
        let on = super::plan(&workspace, &date(), &disk);
        assert!(!on.backups_forced());
        assert!(on.keeps_backups());
    }

    #[test]
    fn with_backups_off_no_backup_is_planned_but_the_folder_is_shown() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let options = SaveOptions {
            keep_backups: false,
            ..date()
        };
        let plan = plan(&workspace, &options, &disk);
        assert_eq!(plan.entries[0].backup, None);
        assert!(plan.backup_folder.is_some());
    }

    #[test]
    fn a_temporary_name_already_taken_gets_a_new_one() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        disk.put(
            &p(&["p", "ct", ".ct-001.dcm.sigiledit-tmp"]),
            b"left behind".to_vec(),
        );
        let plan = plan(&workspace, &date(), &disk);
        assert_eq!(
            plan.entries[0].temp,
            p(&["p", "ct", ".ct-001.dcm (2).sigiledit-tmp"])
        );
    }

    #[test]
    fn a_file_changed_on_disk_holds_the_save_until_it_is_settled() {
        let (disk, mut workspace) = opened();
        let ids = set(&mut workspace, &["ct/ct-001.dcm", "ct/ct-002.dcm"]);
        let path = p(&["p", "ct", "ct-001.dcm"]);
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        disk.touch(&path, time);
        let mut options = date();
        let plan_now = plan(&workspace, &options, &disk);
        let warning = plan_now.changed().next().unwrap().clone();
        let SaveWarning::ChangedOnDisk {
            file,
            name,
            modified,
            now,
            length_changed,
            gone,
            ..
        } = &warning
        else {
            unreachable!()
        };
        assert_eq!(*file, ids[0]);
        assert_eq!(name, "ct-001.dcm");
        assert_eq!(*modified, Some(time));
        assert!(!length_changed && !gone);
        assert!(warning.can_overwrite_anyway());
        assert_eq!(plan_now.unresolved(), [ids[0]]);
        assert!(!plan_now.can_execute());

        // Overwrite anyway, as the file is now.
        options.overwrite_anyway.insert(ids[0], *now);
        let settled = plan(&workspace, &options, &disk);
        assert!(settled.unresolved().is_empty());
        assert!(settled.can_execute());

        // It changes again: it is asked about again.
        disk.touch(&path, time + std::time::Duration::from_secs(60));
        let again = plan(&workspace, &options, &disk);
        assert_eq!(again.unresolved(), [ids[0]]);
    }

    #[test]
    fn a_header_first_file_whose_length_changed_cannot_be_overwritten_anyway() {
        let (disk, mut workspace) = opened();
        let ids = set(&mut workspace, &["ct/ct-001.dcm"]);
        let path = p(&["p", "ct", "ct-001.dcm"]);
        let mut bytes = disk.get(&path).unwrap();
        bytes.extend_from_slice(&[0, 0]);
        disk.put(&path, bytes);
        let mut options = date();
        let first = plan(&workspace, &options, &disk);
        let warning = first.changed().next().unwrap();
        assert!(matches!(
            warning,
            SaveWarning::ChangedOnDisk {
                length_changed: true,
                gone: false,
                ..
            }
        ));
        assert!(!warning.can_overwrite_anyway());
        let SaveWarning::ChangedOnDisk { now, .. } = warning else {
            unreachable!()
        };
        options.overwrite_anyway.insert(ids[0], *now);
        assert_eq!(plan(&workspace, &options, &disk).unresolved(), [ids[0]]);

        // Gone, it cannot either.
        disk.remove(&path);
        let gone = plan(&workspace, &options, &disk);
        assert!(matches!(
            gone.changed().next().unwrap(),
            SaveWarning::ChangedOnDisk {
                gone: true,
                now: None,
                ..
            }
        ));
        assert!(!gone.can_execute());
    }

    #[test]
    fn a_sop_instance_uid_edit_warns_that_an_open_dicomdir_will_not_match() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        assert_eq!(plan(&workspace, &date(), &disk).stale_dicomdirs(), None);
        let ct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-002.dcm")
            .unwrap()
            .id;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct,
                    ElementPath::top(SOP_INSTANCE_UID),
                    "2.25.1",
                )],
                Source::User,
            )
            .unwrap();
        // No DICOMDIR is open.
        assert_eq!(plan(&workspace, &date(), &disk).stale_dicomdirs(), None);

        let (disk, mut workspace) = TestDisk::with_dicomdir();
        let ct = set(&mut workspace, &["ct/ct-001.dcm"])[0];
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct,
                    ElementPath::top(SOP_INSTANCE_UID),
                    "2.25.1",
                )],
                Source::User,
            )
            .unwrap();
        let plan = plan(&workspace, &date(), &disk);
        assert_eq!(plan.stale_dicomdirs(), Some(&[p(&["p", "DICOMDIR"])][..]));
        // A warning, not a block.
        assert!(plan.can_execute());
    }

    /// The small session with its DICOMDIR, `tag` of its first CT slice
    /// set to a new UID.
    fn dicomdir_with_uid_changed(tag: u32) -> (TestDisk, Workspace) {
        let (disk, mut workspace) = TestDisk::with_dicomdir();
        let ct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(ct, ElementPath::top(tag), "2.25.77")],
                Source::User,
            )
            .unwrap();
        (disk, workspace)
    }

    // @req-6.5 @unit: a change of any of the four own UIDs warns that the
    // DICOMDIR no longer matches; another UID does not.
    #[test]
    fn a_study_series_or_frame_of_reference_uid_edit_also_warns() {
        for tag in [0x0008_0018, 0x0020_000E, 0x0020_000D, 0x0020_0052] {
            let (disk, workspace) = dicomdir_with_uid_changed(tag);
            let plan = plan(&workspace, &date(), &disk);
            assert_eq!(
                plan.stale_dicomdirs(),
                Some(&[p(&["p", "DICOMDIR"])][..]),
                "{tag:08X}"
            );
            assert!(uids_changed(&workspace));
        }
        // A SOP Class UID is not one of them.
        let (disk, workspace) = dicomdir_with_uid_changed(0x0008_0016);
        assert_eq!(plan(&workspace, &date(), &disk).stale_dicomdirs(), None);
    }

    // @req-6.5 @unit: Rebuild DICOMDIR in place adds the DICOMDIR to the
    // save, backed up and counted as a written file; as copies it adds
    // nothing.
    #[test]
    fn rebuild_dicomdir_in_place_writes_it_and_copies_never_do() {
        let (disk, workspace) = dicomdir_with_uid_changed(0x0008_0018);
        let off = plan(&workspace, &date(), &disk);
        assert!(off.generated.is_empty());
        assert_eq!(off.file_count(), 1);

        let options = SaveOptions {
            rebuild_dicomdir: true,
            ..date()
        };
        let on = plan(&workspace, &options, &disk);
        assert_eq!(on.generated.len(), 1);
        let generated = &on.generated[0];
        assert_eq!(generated.target, p(&["p", "DICOMDIR"]));
        assert_eq!(generated.temp, p(&["p", ".DICOMDIR.sigiledit-tmp"]));
        assert!(generated.stamp.is_some());
        // Every loaded file of the folder, by its path from there.
        assert_eq!(generated.files.len(), workspace.files().len());
        let (ct, path) = generated
            .files
            .iter()
            .find(|(id, _)| workspace.get(*id).unwrap().location.file_name() == "ct-001.dcm")
            .unwrap();
        assert_eq!(path, &["ct".to_owned(), "ct-001.dcm".to_owned()]);
        assert!(on.entries.iter().any(|entry| entry.file == *ct));
        // Two files written in place: backups are forced, the DICOMDIR's
        // too.
        assert_eq!(on.file_count(), 2);
        assert!(on.backups_forced());
        assert!(generated.backup.is_some());
        assert!(on.listing().contains("DICOMDIR (1)"), "{}", on.listing());
        let dry = on.dry_run();
        assert_eq!(dry.files_written, 2);
        assert!(
            dry.rows
                .iter()
                .any(|row| row.file == "DICOMDIR" && row.change == crate::DICOMDIR_REBUILT)
        );
        assert!(on.can_execute());

        // As copies, even with the option set, no DICOMDIR.
        let copies = plan(
            &workspace,
            &SaveOptions {
                mode: SaveMode::Copies,
                output_folder: Some(p(&["out"])),
                include_unedited: true,
                rebuild_dicomdir: true,
                ..date()
            },
            &disk,
        );
        assert!(copies.generated.is_empty());
        assert!(
            copies
                .entries
                .iter()
                .all(|entry| !entry.target.ends_with("DICOMDIR"))
        );
        assert!(
            copies
                .dry_run()
                .rows
                .iter()
                .all(|row| row.file != "DICOMDIR")
        );
    }

    // @req-6.5 @unit: with no DICOMDIR open, the option adds nothing.
    #[test]
    fn rebuild_dicomdir_without_one_open_adds_nothing() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let options = SaveOptions {
            rebuild_dicomdir: true,
            ..date()
        };
        let plan = plan(&workspace, &options, &disk);
        assert!(plan.generated.is_empty());
        assert_eq!(plan.file_count(), 1);
    }

    // @req-6.5 @unit: zip input can only be written as copies.
    #[test]
    fn a_file_from_a_zip_makes_save_in_place_unavailable() {
        let (disk, mut workspace) = TestDisk::zipped();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let plan = plan(&workspace, &date(), &disk);
        assert_eq!(
            plan.availability(SaveMode::InPlace),
            Availability::Unavailable(ZIP_UNAVAILABLE.to_owned())
        );
        assert_eq!(plan.availability(SaveMode::Copies), Availability::Available);
        assert!(!plan.can_execute());
        assert!(
            plan.warnings.is_empty(),
            "a zip entry has no stamp to check"
        );

        // As copies, it can be written, under the archive's name.
        let copies = super::plan(
            &workspace,
            &SaveOptions {
                layout: Layout::MirrorSource,
                ..copies(&["out"])
            },
            &disk,
        );
        assert_eq!(
            copies.availability(SaveMode::InPlace),
            Availability::Unavailable(ZIP_UNAVAILABLE.to_owned())
        );
        assert!(copies.can_execute());
        assert_eq!(
            copies.entries[0].target,
            p(&["out", "session", "ct", "ct-001.dcm"])
        );
        assert!(copies.entries[0].needs_source);
        assert!(copies.warnings.is_empty());
    }

    /// The default options with new SOP Instance UIDs chosen (6.2).
    fn new_uids(options: SaveOptions) -> SaveOptions {
        SaveOptions {
            uids: crate::uids::UidChoice::NewSop,
            uid_seed: 1000,
            ..options
        }
    }

    /// The SOP Instance UID of `file` in `workspace`.
    fn sop_uid(workspace: &Workspace, file: FileId) -> String {
        text(&workspace.get(file).unwrap().file, SOP_INSTANCE_UID)
    }

    // @req-6.2 @req-6.5 @unit: the new UIDs warn that an open DICOMDIR will
    // no longer match, as an edit of the UID does; keeping them does not.
    #[test]
    fn new_uids_warn_that_an_open_dicomdir_will_not_match() {
        let (disk, mut workspace) = TestDisk::with_dicomdir();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        assert!(!uids_changed(&workspace));
        assert_eq!(plan(&workspace, &date(), &disk).stale_dicomdirs(), None);
        let plan = plan(&workspace, &new_uids(date()), &disk);
        assert_eq!(plan.stale_dicomdirs(), Some(&[p(&["p", "DICOMDIR"])][..]));
        assert!(plan.can_execute());
        // Rebuilt, it lists the files with their new UIDs.
        let rebuilt = super::plan(
            &workspace,
            &SaveOptions {
                rebuild_dicomdir: true,
                ..new_uids(date())
            },
            &disk,
        );
        assert_eq!(rebuilt.generated.len(), 1);
    }

    // @req-6.2 @unit: copies are named by the new UID, and a plan with new
    // UIDs is current until the pending edits change.
    #[test]
    fn copies_are_named_by_the_new_uid_and_the_plan_stays_current() {
        let (disk, mut workspace) = opened();
        let ct = set(&mut workspace, &["ct/ct-001.dcm"])[0];
        let old = sop_uid(&workspace, ct);
        let keep = plan(&workspace, &copies(&["out"]), &disk);
        let name = |plan: &SavePlan| {
            let entry = plan.entries.iter().find(|e| e.file == ct).unwrap();
            entry
                .target
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(name(&keep), format!("CT_{old}.dcm"));

        let options = new_uids(copies(&["out"]));
        let new = plan(&workspace, &options, &disk);
        let prepared = crate::uids::prepare(&workspace, &options);
        let uid = sop_uid(&prepared, ct);
        assert_ne!(uid, old);
        assert_eq!(name(&new), format!("CT_{uid}.dcm"));
        assert!(new.is_current(&workspace));
        // The workspace still holds the old UID.
        assert_eq!(sop_uid(&workspace, ct), old);

        set(&mut workspace, &["ct/ct-002.dcm"]);
        assert!(!new.is_current(&workspace));
    }

    /// Copies to the folder at `output`, from the root, with the default
    /// options otherwise.
    fn copies(output: &[&str]) -> SaveOptions {
        SaveOptions {
            mode: SaveMode::Copies,
            output_folder: Some(p(output)),
            ..date()
        }
    }

    /// Sets `tag` to `value` in the file at `name` in the session's `ct`
    /// folder.
    fn set_text(workspace: &mut Workspace, name: &str, tag: u32, value: &str) {
        let path = p(&["p", "ct", name]);
        let id = workspace
            .files()
            .iter()
            .find(|open| open.location == Location::Disk(path.clone()))
            .unwrap()
            .id;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(id, ElementPath::top(tag), value)],
                Source::User,
            )
            .unwrap();
    }

    /// The targets of `plan`'s entries, with their actions.
    fn targets(plan: &SavePlan) -> Vec<(PathBuf, Action)> {
        plan.entries
            .iter()
            .map(|entry| (entry.target.clone(), entry.action))
            .collect()
    }

    // @req-9.3 @unit: each layout places a copy as chosen.
    #[test]
    fn copies_are_placed_by_patient_study_and_series_or_as_the_source() {
        let (disk, mut workspace) = opened();
        set_text(&mut workspace, "ct-001.dcm", SOP_INSTANCE_UID, "1.2.3");
        let plan = plan(&workspace, &copies(&["out"]), &disk);
        assert_eq!(plan.entries.len(), 1, "only the edited file");
        assert_eq!(
            targets(&plan),
            [(
                p(&["out", "SYN-CORPUS-0001", "20260101", "1 CT", "CT_1.2.3.dcm"]),
                Action::Create
            )]
        );
        let entry = &plan.entries[0];
        assert!(entry.edited);
        assert_eq!(entry.backup, None);
        assert_eq!(entry.aside, None);
        assert_eq!(
            entry.folder,
            p(&["out", "SYN-CORPUS-0001", "20260101", "1 CT"])
        );
        let temp_folder = p(&[".out.sigiledit-tmp"]);
        assert_eq!(plan.temp_folder, Some(temp_folder.clone()));
        assert_eq!(entry.temp, temp_folder.join("000000.dcm"));
        assert_eq!(plan.copies_blocked(), None);
        assert!(plan.can_execute());
        assert!(plan.is_current(&workspace));

        // Mirrored under the folder the opened files share.
        set(&mut workspace, &["rt/rtplan-01.dcm"]);
        let mirrored = super::plan(
            &workspace,
            &SaveOptions {
                layout: Layout::MirrorSource,
                ..copies(&["out"])
            },
            &disk,
        );
        assert_eq!(
            targets(&mirrored),
            [
                (p(&["out", "ct", "ct-001.dcm"]), Action::Create),
                (p(&["out", "rt", "rtplan-01.dcm"]), Action::Create),
            ]
        );
    }

    // @req-9.3 @unit: the unedited files are copied only when chosen, and
    // counted either way.
    #[test]
    fn unedited_files_are_copied_only_when_chosen() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let options = SaveOptions {
            layout: Layout::MirrorSource,
            ..copies(&["out"])
        };
        let off = plan(&workspace, &options, &disk);
        assert_eq!(off.entries.len(), 1);
        assert_eq!(off.unedited_count, 9);
        let on = plan(
            &workspace,
            &SaveOptions {
                include_unedited: true,
                ..options
            },
            &disk,
        );
        assert_eq!(on.entries.len(), 10);
        assert_eq!(on.unedited_count, 9);
        assert_eq!(on.entries.iter().filter(|entry| entry.edited).count(), 1);
        assert_eq!(on.file_count(), 10);
        assert!(on.is_current(&workspace), "unedited copies are not pending");
        // In load order: the folders by name.
        assert_eq!(on.entries[0].target, p(&["out", "cbct-01", "cbct-001.dcm"]));
        // Each to a temporary file of its own.
        let temps: HashSet<&PathBuf> = on.entries.iter().map(|entry| &entry.temp).collect();
        assert_eq!(temps.len(), 10);
        // In place, the count is the same.
        assert_eq!(plan(&workspace, &date(), &disk).unedited_count, 9);
    }

    // Story 1044: Write copies of the files selected in the patient tree
    // takes only those, edited, and unedited when asked, which are then the
    // ones counted; in place, the selection is ignored.
    #[test]
    fn copies_of_the_selection_take_only_its_files() {
        let (disk, mut workspace) = opened();
        set(
            &mut workspace,
            &["ct/ct-001.dcm", "ct/ct-002.dcm", "rt/rtplan-01.dcm"],
        );
        let id = |name: &str| {
            workspace
                .files()
                .iter()
                .find(|open| open.location.file_name() == name)
                .unwrap()
                .id
        };
        let only: BTreeSet<FileId> = [id("ct-001.dcm"), id("rtplan-01.dcm"), id("ct-003.dcm")]
            .into_iter()
            .collect();
        let options = SaveOptions {
            layout: Layout::MirrorSource,
            only_files: Some(only.clone()),
            ..copies(&["out"])
        };
        let edited = plan(&workspace, &options, &disk);
        let files: BTreeSet<FileId> = edited.entries.iter().map(|entry| entry.file).collect();
        assert_eq!(
            files,
            [id("ct-001.dcm"), id("rtplan-01.dcm")]
                .into_iter()
                .collect()
        );
        assert_eq!(edited.unedited_count, 1, "ct-003 is the one unedited");
        let all = plan(
            &workspace,
            &SaveOptions {
                include_unedited: true,
                ..options.clone()
            },
            &disk,
        );
        let files: BTreeSet<FileId> = all.entries.iter().map(|entry| entry.file).collect();
        assert_eq!(files, only);
        assert!(
            all.is_current(&workspace),
            "the edits outside it do not count"
        );
        // In place, every edited file is written.
        let in_place = plan(
            &workspace,
            &SaveOptions {
                only_files: Some(only),
                ..date()
            },
            &disk,
        );
        assert_eq!(in_place.entries.len(), 3);
    }

    // @req-9.3 @unit: *Mirror source* keeps each file's path under the
    // folders opened, also when only files of one subfolder are copied, and
    // whether or not the unedited files are included.
    #[test]
    fn mirror_source_measures_from_the_files_opened() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        for include_unedited in [false, true] {
            let plan = plan(
                &workspace,
                &SaveOptions {
                    layout: Layout::MirrorSource,
                    include_unedited,
                    ..copies(&["out"])
                },
                &disk,
            );
            let edited = plan
                .entries
                .iter()
                .find(|entry| entry.edited)
                .expect("the edited file");
            assert_eq!(
                edited.target,
                p(&["out", "ct", "ct-001.dcm"]),
                "include_unedited: {include_unedited}"
            );
            assert_eq!(plan.shared_folder, Some(p(&["p"])));
        }
    }

    // @req-9.3 @unit: a name taken in the output folder follows the clash
    // policy, ignoring case.
    #[test]
    fn a_name_taken_in_the_output_folder_follows_the_clash_policy() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "ct/ct-002.dcm"]);
        // Both mirrored under `ct`, as they are under the opened folder.
        disk.put(&p(&["out", "ct", "ct-001.dcm"]), b"there".to_vec());
        disk.put(&p(&["out", "ct", "CT-002.DCM"]), b"there".to_vec());
        let options = |clash| SaveOptions {
            layout: Layout::MirrorSource,
            clash,
            ..copies(&["out"])
        };

        let renamed = plan(&workspace, &options(ClashPolicy::RenameNew), &disk);
        assert_eq!(
            targets(&renamed),
            [
                (p(&["out", "ct", "ct-001 (2).dcm"]), Action::Rename),
                (p(&["out", "ct", "ct-002 (2).dcm"]), Action::Rename),
            ]
        );
        assert_eq!(renamed.renamed().count(), 2);

        let skipped = plan(&workspace, &options(ClashPolicy::Skip), &disk);
        assert_eq!(
            targets(&skipped),
            [
                (p(&["out", "ct", "ct-001.dcm"]), Action::Skip),
                (p(&["out", "ct", "CT-002.DCM"]), Action::Skip),
            ]
        );
        assert_eq!(skipped.file_count(), 0);
        assert_eq!(skipped.skipped().count(), 2);
        assert_eq!(
            skipped.copies_blocked().as_deref(),
            Some("Every file would be skipped: their names are taken in the output folder.")
        );
        assert!(!skipped.can_execute());

        let overwritten = plan(&workspace, &options(ClashPolicy::Overwrite), &disk);
        // The file there, by its own spelling, moved aside meanwhile.
        assert_eq!(
            targets(&overwritten),
            [
                (p(&["out", "ct", "ct-001.dcm"]), Action::Overwrite),
                (p(&["out", "ct", "CT-002.DCM"]), Action::Overwrite),
            ]
        );
        let temp_folder = p(&[".out.sigiledit-tmp"]);
        assert_eq!(
            overwritten.entries[1].aside,
            Some(temp_folder.join("old-000001.dcm"))
        );
        assert!(overwritten.can_execute());
    }

    // @req-9.3 @unit: two copies of one write never take one name, whatever
    // the policy.
    #[test]
    fn two_copies_of_one_write_never_take_one_name() {
        let (disk, mut workspace) = opened();
        set(
            &mut workspace,
            &["ct/ct-001.dcm", "ct/ct-002.dcm", "ct/ct-003.dcm"],
        );
        // Differing only in case: one file on Windows and macOS.
        set_text(&mut workspace, "ct-002.dcm", 0x0008_103E, "SAME");
        set_text(&mut workspace, "ct-003.dcm", 0x0008_103E, "same");
        set_text(&mut workspace, "ct-001.dcm", 0x0008_103E, "Same");
        let folder = p(&["out", "SYN-CORPUS-0001", "20260101", "1 CT"]);
        for clash in [
            ClashPolicy::RenameNew,
            ClashPolicy::Skip,
            ClashPolicy::Overwrite,
        ] {
            let plan = plan(
                &workspace,
                &SaveOptions {
                    clash,
                    pattern: "{SeriesDescription}.dcm".to_owned(),
                    ..copies(&["out"])
                },
                &disk,
            );
            assert_eq!(
                targets(&plan),
                [
                    (folder.join("Same.dcm"), Action::Create),
                    (folder.join("SAME (2).dcm"), Action::Rename),
                    (folder.join("same (3).dcm"), Action::Rename),
                ],
                "{clash:?}"
            );
        }

        // One taken on disk too: the first follows the policy, the next
        // still get names of their own.
        disk.put(&folder.join("same.DCM"), b"there".to_vec());
        let plan = plan(
            &workspace,
            &SaveOptions {
                clash: ClashPolicy::Overwrite,
                pattern: "{SeriesDescription}.dcm".to_owned(),
                ..copies(&["out"])
            },
            &disk,
        );
        assert_eq!(
            targets(&plan),
            [
                (folder.join("same.DCM"), Action::Overwrite),
                (folder.join("SAME (2).dcm"), Action::Rename),
                (folder.join("same (3).dcm"), Action::Rename),
            ]
        );
    }

    // @req-9.3 @unit: folder names that differ only in case are one folder,
    // spelled as first met, on disk or in the write.
    #[test]
    fn folders_differing_only_in_case_are_one() {
        let (disk, mut workspace) = opened();
        set_text(&mut workspace, "ct-001.dcm", 0x0010_0020, "pat-1");
        set_text(&mut workspace, "ct-002.dcm", 0x0010_0020, "PAT-1");
        disk.put(&p(&["out", "Pat-1", "notes.txt"]), b"there".to_vec());
        let plan = plan(&workspace, &copies(&["out"]), &disk);
        let folder = p(&["out", "Pat-1", "20260101", "1 CT"]);
        assert!(plan.entries.iter().all(|entry| entry.folder == folder));
    }

    // @req-9.3 @unit: a copy never takes the place of a file that is open,
    // even with the output folder the opened one.
    #[test]
    fn a_copy_never_replaces_an_open_file() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        for clash in [
            ClashPolicy::RenameNew,
            ClashPolicy::Skip,
            ClashPolicy::Overwrite,
        ] {
            let plan = plan(
                &workspace,
                &SaveOptions {
                    layout: Layout::MirrorSource,
                    clash,
                    ..copies(&["p"])
                },
                &disk,
            );
            assert_eq!(
                targets(&plan),
                [(p(&["p", "ct", "ct-001 (2).dcm"]), Action::Rename)],
                "{clash:?}"
            );
        }
    }

    // @req-6.5 @unit: no DICOMDIR is copied, and no copy is named DICOMDIR.
    #[test]
    fn no_dicomdir_is_copied_or_named() {
        let (disk, mut workspace) = TestDisk::with_dicomdir();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        for layout in [Layout::PatientStudySeries, Layout::MirrorSource] {
            let plan = plan(
                &workspace,
                &SaveOptions {
                    layout,
                    include_unedited: true,
                    ..copies(&["out"])
                },
                &disk,
            );
            assert_eq!(plan.entries.len(), 10, "{layout:?}");
            assert_eq!(plan.unedited_count, 9);
            assert!(plan.entries.iter().all(|entry| {
                entry.source.file_name() != "DICOMDIR" && !entry.target.ends_with("DICOMDIR")
            }));
            assert_eq!(plan.stale_dicomdirs(), None, "an in-place warning");
        }
        let named = plan(
            &workspace,
            &SaveOptions {
                pattern: "dicomdir".to_owned(),
                include_unedited: true,
                ..copies(&["out"])
            },
            &disk,
        );
        let names: Vec<String> = named
            .entries
            .iter()
            .map(|entry| {
                entry
                    .target
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert!(names.contains(&"dicomdir.dcm".to_owned()), "{names:?}");
        assert!(
            names
                .iter()
                .all(|name| !name.eq_ignore_ascii_case("DICOMDIR"))
        );
    }

    #[test]
    fn copies_without_a_usable_folder_or_pattern_are_blocked_with_the_reason() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let none = plan(
            &workspace,
            &SaveOptions {
                output_folder: None,
                ..copies(&["out"])
            },
            &disk,
        );
        assert_eq!(none.copies_blocked().as_deref(), Some(CHOOSE_OUTPUT_FOLDER));
        assert_eq!(none.file_count(), 1, "the count is shown all the same");
        assert!(!none.can_execute());

        let root = plan(&workspace, &copies(&[]), &disk);
        assert_eq!(root.temp_folder, None);
        assert_eq!(
            root.copies_blocked().as_deref(),
            Some(OUTPUT_FOLDER_IS_ROOT)
        );

        let bad = SaveOptions {
            pattern: "{PixelData}.dcm".to_owned(),
            ..copies(&["out"])
        };
        let blocked = plan(&workspace, &bad, &disk);
        assert_eq!(
            blocked.copies_blocked().as_deref(),
            Some("{PixelData} can't be used in a file name.")
        );
        assert!(!blocked.can_execute());
        // *Mirror source* does not use the pattern.
        let mirrored = plan(
            &workspace,
            &SaveOptions {
                layout: Layout::MirrorSource,
                ..bad
            },
            &disk,
        );
        assert_eq!(mirrored.pattern_error, None);
        assert!(mirrored.can_execute());

        // A temporary folder's name already taken gets a new one.
        disk.put(&p(&[".out.sigiledit-tmp", "left"]), b"left behind".to_vec());
        let again = plan(&workspace, &copies(&["out"]), &disk);
        assert_eq!(again.temp_folder, Some(p(&[".out (2).sigiledit-tmp"])));
    }

    #[test]
    fn copies_keep_no_backups() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "rt/rtplan-01.dcm"]);
        let plan = plan(&workspace, &copies(&["out"]), &disk);
        assert!(!plan.backups_forced());
        assert!(!plan.keeps_backups());
        assert_eq!(plan.backup_folder, None);
        assert!(plan.entries.iter().all(|entry| entry.backup.is_none()));
    }

    // @req-9.3 @unit: a copy reading Pixel Data from a file changed on disk
    // waits for a reload: *Overwrite anyway* does not settle it.
    #[test]
    fn a_source_changed_on_disk_holds_copies_until_reloaded() {
        let (disk, mut workspace) = opened();
        let ids = set(&mut workspace, &["ct/ct-001.dcm", "rt/rtplan-01.dcm"]);
        disk.touch(&p(&["p", "ct", "ct-001.dcm"]), SystemTime::UNIX_EPOCH);
        let mut options = copies(&["out"]);
        let plan_now = plan(&workspace, &options, &disk);
        assert_eq!(plan_now.unresolved(), [ids[0]]);
        let SaveWarning::ChangedOnDisk { now, .. } = plan_now.changed().next().unwrap() else {
            unreachable!()
        };
        options.overwrite_anyway.insert(ids[0], *now);
        assert_eq!(plan(&workspace, &options, &disk).unresolved(), [ids[0]]);
    }

    #[test]
    fn a_later_edit_makes_the_plan_out_of_date() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let plan = plan(&workspace, &date(), &disk);
        set(&mut workspace, &["ct/ct-001.dcm"]);
        assert!(!plan.is_current(&workspace));
    }

    /// The small session split over two roots that share no folder, as two
    /// Windows drives do: the CT files under `left`, the rest under `right`.
    /// Returns the disk, the workspace, and the paths of `left/ct/ct-001.dcm`
    /// and `right/rt/rtplan-01.dcm`, both edited.
    fn on_two_roots() -> (TestDisk, Workspace, [PathBuf; 2]) {
        let disk = TestDisk::default();
        for file in
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL)
        {
            let root = if file.name.starts_with("ct/") {
                "left"
            } else {
                "right"
            };
            disk.put(&Path::new(root).join(&file.name), file.bytes);
        }
        let mut workspace = Workspace::new();
        workspace.open(&[PathBuf::from("left"), PathBuf::from("right")], &disk);
        let edited = [
            Path::new("left").join("ct").join("ct-001.dcm"),
            Path::new("right").join("rt").join("rtplan-01.dcm"),
        ];
        let edits = edited
            .iter()
            .map(|path| {
                let id = workspace
                    .files()
                    .iter()
                    .find(|open| open.location == Location::Disk(path.clone()))
                    .expect("open")
                    .id;
                Edit::set_value(id, ElementPath::top(0x0008_0080), "EDITED")
            })
            .collect();
        workspace
            .apply(CommandKind::SetValue, edits, Source::User)
            .unwrap();
        (disk, workspace, edited)
    }

    // @req-9.1 @req-9.3 @unit: files that share no folder are never written
    // beside their originals: in place, the backups go in the first file's
    // folder, each under its whole path; as copies, *Mirror source* puts each
    // under the output folder by its whole path.
    #[test]
    fn files_with_no_shared_folder_are_backed_up_and_mirrored_by_their_whole_path() {
        let (disk, workspace, [ct, rtplan]) = on_two_roots();

        let in_place = plan(&workspace, &date(), &disk);
        assert_eq!(in_place.shared_folder, None);
        let root = Path::new("left")
            .join("ct")
            .join(BACKUP_FOLDER)
            .join("2026-12-07");
        assert_eq!(in_place.backup_folder, Some(root.clone()));
        let backups: Vec<PathBuf> = in_place
            .entries
            .iter()
            .map(|entry| entry.backup.clone().expect("backed up"))
            .collect();
        assert_eq!(backups, [root.join(&ct), root.join(&rtplan)]);

        let copies = plan(
            &workspace,
            &SaveOptions {
                layout: Layout::MirrorSource,
                ..copies(&["out"])
            },
            &disk,
        );
        assert_eq!(copies.shared_folder, None);
        assert_eq!(
            targets(&copies),
            [
                (p(&["out"]).join(&ct), Action::Create),
                (p(&["out"]).join(&rtplan), Action::Create),
            ]
        );
    }

    #[test]
    fn the_shared_folder_is_the_deepest_one_all_are_in() {
        let a = p(&["data", "p1", "ct"]);
        let b = p(&["data", "p1", "rt"]);
        let c = p(&["data", "p2"]);
        assert_eq!(shared(&[&a]), Some(a.clone()));
        assert_eq!(shared(&[&a, &b]), Some(p(&["data", "p1"])));
        assert_eq!(shared(&[&a, &b, &c]), Some(p(&["data"])));
        assert_eq!(shared(&[]), None);
        // Folders that share no part, as on two Windows drives.
        let left = Path::new("left").join("ct");
        let right = Path::new("right").join("ct");
        assert_eq!(shared(&[&left, &right]), None);
    }
}
