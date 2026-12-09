// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Regenerate UIDs* dialog (requirements 6.1 and 6.5; Dialogs and
//! states page, *Regenerate UIDs*): what it shows for the set chosen in the
//! patient tree, and what it regenerates.
//!
//! [`RegenerateState`] holds the set (a patient, study or series, or the
//! files selected), the four checkboxes, the references to SOP Instance
//! UIDs that several loaded files share with the file the user picked for
//! each, and the dry run when one was asked for. The session regenerates
//! with [`Workspace::regenerate_uids`]; nothing here changes a file.
//!
//! - **Scope line:** the set and its object count, *Planning study · 4
//!   objects*: an object is an image series or one RT object
//!   ([`object_of`]). Each shared UID's box ticked adds the files it
//!   brings in: *CT-Sim · 1 object + 24 other files sharing the Study
//!   Instance UID*.
//! - **Checkboxes:** *Study Instance UID*, *Series Instance UIDs*, *SOP
//!   Instance UIDs* ticked, *Frame of Reference UID* not, as on the board.
//! - **Notes:** [`FOLLOW_NOTE`]; the warning [`UNLOADED_FILES_NOTE`], the
//!   one wording every place that updates references uses, with *Add a
//!   folder first…*, which adds a folder and keeps the dialog open, worked
//!   out again ([`RegenerateState::refresh`]).
//! - **Shared UIDs** (6.5): for each Study, Series or Frame of Reference UID
//!   of a kind ticked that loaded files outside the set hold too
//!   ([`Workspace::shared_uids`]), a checkbox unticked by default, *Also
//!   give the N other loaded files with this Frame of Reference UID the new
//!   UID*. Unticked, only the set changes: those files keep the old UID,
//!   its references are left unchanged, and a warning says so
//!   ([`SharedUid::kept_note`]). Ticked, those files join the set for that
//!   UID: they get the new value, the references follow, the scope line
//!   counts them, and the dry run lists them as any file of the set.
//! - **Duplicate block,** for each SOP Instance UID of the set that more
//!   than one loaded file has (2.7): *2 files share SOP Instance UID* and
//!   the UID, [`PICK_NOTE`], and a row per reference to it, labelled with
//!   the referencing file, whose list holds [`NOT_PICKED`], where each row
//!   starts, then each sharing file by name and location. A reference left
//!   at *Not picked* stays unchanged.
//! - [`DICOMDIR_NOTE`], only when files of the set were opened from a
//!   DICOMDIR's folder; and for each zip archive the set's files came
//!   from, *3 files came from planning.zip and can only be written as
//!   copies.*
//! - *Dry run* applies the regeneration to a copy of the workspace and
//!   shows the save's dry run of it ([`SavePlan::dry_run`]); nothing is
//!   staged.
//! - **The same UIDs.** The new UIDs come from a seed picked when the
//!   dialog opens, so *Dry run* and *Add to pending changes*
//!   ([`RegenerateState::regenerate`]) give each file the same new UID, as
//!   the save dialog's `uid_seed` does.

use std::collections::HashSet;

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::text::{charset_of, string};
use sigiledit_model::tree::duplicate_location;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::uids::random_u128;
use sigiledit_model::{
    ApplyError, BulkScope, DuplicatePicks, FileId, JoinedUids, Location, PatientTree, ReferenceHit,
    ReferenceIndex, Resolved, SharedUid, Source, TargetKind, UNLOADED_FILES_NOTE, UidKinds,
    Workspace, object_of,
};
use sigiledit_save::{Availability, DryRun, SaveFs, SaveMode, SaveOptions, SavePlan, plan};

use crate::ui::{AppWindow, DryRunRow, RegenerateDuplicate, RegenerateReference, RegenerateShared};

/// The note under the checkboxes, from the design page.
pub const FOLLOW_NOTE: &str = "References in the other loaded files are updated. Media Storage SOP Instance UID follows each SOP Instance UID.";
/// The link in the warning: adds a folder so its references are found.
pub const ADD_FOLDER_FIRST: &str = "Add a folder first…";
/// The duplicate block's instruction (6.5, 2.7).
pub const PICK_NOTE: &str = "Pick the file each reference means. Unpicked ones stay unchanged.";
/// The first entry of each reference's list, where each row starts.
pub const NOT_PICKED: &str = "Not picked";
/// The note when files of the set were opened from a DICOMDIR (6.5).
pub const DICOMDIR_NOTE: &str =
    "Save in place warns of a stale DICOMDIR and offers Rebuild DICOMDIR.";

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;

/// One SOP Instance UID of the set that more than one loaded file has, and
/// the references to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateGroup {
    /// The UID, without padding.
    pub uid: String,
    /// The loaded files that have it, in load order.
    pub files: Vec<FileId>,
    /// Each sharing file as its list names it: *rtstruct.dcm · patient*.
    pub options: Vec<String>,
    /// Each reference to it, with the referencing file's label.
    pub references: Vec<(ReferenceHit, String)>,
}

impl DuplicateGroup {
    /// The heading: *2 files share SOP Instance UID*, the UID shown beside
    /// it.
    pub fn heading(&self) -> String {
        format!(
            "{} share SOP Instance UID",
            count_text(self.files.len(), "file", "files")
        )
    }
}

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug)]
pub struct RegenerateState {
    scope: Option<BulkScope>,
    label: String,
    files: Vec<FileId>,
    objects: usize,
    kinds: UidKinds,
    duplicates: Vec<DuplicateGroup>,
    picks: DuplicatePicks,
    shared: Vec<SharedUid>,
    joined: JoinedUids,
    zip_notes: Vec<String>,
    dicomdir: bool,
    dry_run: Option<DryRun>,
    error: String,
    seed: u128,
}

/// The kinds ticked when the dialog opens, as on the board: all but Frame
/// of Reference.
const DEFAULT_KINDS: UidKinds = UidKinds {
    study: true,
    series: true,
    sop: true,
    frame: false,
};

impl Default for RegenerateState {
    fn default() -> Self {
        RegenerateState {
            scope: None,
            label: String::new(),
            files: Vec::new(),
            objects: 0,
            kinds: DEFAULT_KINDS,
            duplicates: Vec::new(),
            picks: DuplicatePicks::new(),
            shared: Vec::new(),
            joined: JoinedUids::new(),
            zip_notes: Vec::new(),
            dicomdir: false,
            dry_run: None,
            error: String::new(),
            seed: 0,
        }
    }
}

/// The numbers the new UIDs are made from: a counter from `seed`, so the
/// same seed always gives the same UIDs.
fn numbers(seed: u128) -> impl FnMut() -> u128 {
    let mut next = seed;
    move || {
        next = next.wrapping_add(1);
        next
    }
}

/// The text of `tag` at the top level of `file`'s body, without padding;
/// empty when absent.
fn own_text(workspace: &Workspace, file: FileId, tag: u32) -> String {
    workspace
        .get(file)
        .and_then(|open| string(&open.file.body, tag, &charset_of(&open.file)))
        .unwrap_or_default()
}

impl RegenerateState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on `scope`, a patient, study or series, or the files
    /// selected, with the board's checkboxes ticked, every reference at
    /// *Not picked*, every shared UID's box unticked, and a new seed for the
    /// UIDs.
    pub fn open(&mut self, scope: BulkScope, workspace: &Workspace, tree: &PatientTree) {
        *self = RegenerateState {
            scope: Some(scope),
            seed: random_u128(),
            ..RegenerateState::default()
        };
        self.refresh(workspace, tree);
    }

    /// Whether the dialog is open.
    pub fn is_open(&self) -> bool {
        self.scope.is_some()
    }

    /// Closes the dialog.
    pub fn close(&mut self) {
        *self = RegenerateState::default();
    }

    /// Works out again what the dialog shows from the loaded files as they
    /// are now, after *Add a folder first…* added files: the set's files and
    /// objects, the duplicates and their references, the shared UIDs, the
    /// notes. The checkboxes, each pick still possible, each shared UID's
    /// box and the seed are kept; the dry run is dropped.
    pub fn refresh(&mut self, workspace: &Workspace, tree: &PatientTree) {
        let Some(scope) = &self.scope else {
            return;
        };
        self.label = scope_name(scope, tree);
        self.files = scope.files(tree);
        self.objects = self
            .files
            .iter()
            .filter_map(|&id| workspace.get(id).map(object_of))
            .collect::<HashSet<_>>()
            .len();
        self.duplicates = duplicates(workspace, &self.files);
        let hits: HashSet<(&ReferenceHit, FileId)> = self
            .duplicates
            .iter()
            .flat_map(|group| {
                group
                    .references
                    .iter()
                    .flat_map(move |(hit, _)| group.files.iter().map(move |&file| (hit, file)))
            })
            .collect();
        self.picks.retain(|hit, file| hits.contains(&(hit, *file)));
        self.shared = workspace.shared_uids(&self.files);
        let shared: HashSet<(TargetKind, &str)> = self
            .shared
            .iter()
            .map(|s| (s.kind, s.old_uid.as_str()))
            .collect();
        self.joined
            .retain(|(kind, uid)| shared.contains(&(*kind, uid.as_str())));
        self.zip_notes = zip_notes(workspace, &self.files);
        self.dicomdir = from_dicomdir(workspace, &self.files);
        self.dry_run = None;
        self.error.clear();
    }

    /// The scope line: *Planning study · 4 objects*, then, for each shared
    /// UID whose box is ticked, the files it adds that no earlier part
    /// counted: *+ 24 other files sharing the Study Instance UID*.
    pub fn scope_line(&self) -> String {
        let mut line = format!(
            "{} · {}",
            self.label,
            count_text(self.objects, "object", "objects")
        );
        let mut counted: HashSet<FileId> = self.files.iter().copied().collect();
        for (index, shared) in self.shared().into_iter().enumerate() {
            if !self.shares(index) {
                continue;
            }
            let added = shared
                .others
                .iter()
                .filter(|file| counted.insert(**file))
                .count();
            if added > 0 {
                line.push_str(&format!(
                    " + {} sharing the {}",
                    count_text(added, "other file", "other files"),
                    shared.kind.uid_name()
                ));
            }
        }
        line
    }

    /// The files regenerated, in the patient tree's order.
    pub fn files(&self) -> &[FileId] {
        &self.files
    }

    /// The kinds ticked.
    pub fn kinds(&self) -> UidKinds {
        self.kinds
    }

    /// Checkbox `index` (0 Study, 1 Series, 2 SOP Instance, 3 Frame of
    /// Reference) is now `on`. The dry run is dropped.
    pub fn set_kind(&mut self, index: usize, on: bool) {
        match index {
            0 => self.kinds.study = on,
            1 => self.kinds.series = on,
            2 => self.kinds.sop = on,
            3 => self.kinds.frame = on,
            _ => return,
        }
        self.dry_run = None;
        self.error.clear();
    }

    /// The duplicate block's groups, in the order first met.
    pub fn duplicates(&self) -> &[DuplicateGroup] {
        &self.duplicates
    }

    /// The picks made, for [`Workspace::regenerate_uids`].
    pub fn picks(&self) -> &DuplicatePicks {
        &self.picks
    }

    /// The shared UIDs offered a box: those of a kind ticked, Study first,
    /// then Series, then Frame of Reference.
    pub fn shared(&self) -> Vec<&SharedUid> {
        self.shared
            .iter()
            .filter(|s| self.kinds.contains(s.kind))
            .collect()
    }

    /// Whether shared UID `index`'s box is ticked; each starts unticked.
    pub fn shares(&self, index: usize) -> bool {
        self.shared()
            .get(index)
            .is_some_and(|s| self.joined.contains(&(s.kind, s.old_uid.clone())))
    }

    /// Shared UID `index`'s box is now `on`. The dry run is dropped.
    pub fn set_share(&mut self, index: usize, on: bool) {
        let Some(key) = self
            .shared()
            .get(index)
            .map(|s| (s.kind, s.old_uid.clone()))
        else {
            return;
        };
        if on {
            self.joined.insert(key);
        } else {
            self.joined.remove(&key);
        }
        self.dry_run = None;
        self.error.clear();
    }

    /// The UIDs whose box is ticked, for [`Workspace::regenerate_uids`].
    pub fn joined(&self) -> &JoinedUids {
        &self.joined
    }

    /// The warnings for each shared UID whose box is unticked: the other
    /// files keep the old UID, and its references are left unchanged.
    pub fn kept_notes(&self) -> Vec<String> {
        self.shared()
            .into_iter()
            .filter(|s| !self.joined.contains(&(s.kind, s.old_uid.clone())))
            .map(SharedUid::kept_note)
            .collect()
    }

    /// Regenerates `workspace` as the dialog says, with the UIDs the dry run
    /// showed: what *Dry run* applies to a copy, and *Add to pending
    /// changes* stages.
    pub fn regenerate(&self, workspace: &mut Workspace) -> Result<(), ApplyError> {
        workspace
            .regenerate_uids_with(
                &self.files,
                self.kinds,
                &self.picks,
                &self.joined,
                Source::User,
                &mut numbers(self.seed),
            )
            .map(|_| ())
    }

    /// Every reference of the duplicate block, in order, with its group.
    fn references(&self) -> impl Iterator<Item = (usize, &ReferenceHit, &str)> {
        self.duplicates.iter().enumerate().flat_map(|(group, g)| {
            g.references
                .iter()
                .map(move |(hit, label)| (group, hit, label.as_str()))
        })
    }

    /// The entry chosen in reference `index`'s list: 0 for *Not picked*,
    /// otherwise 1 and up for the sharing files in order.
    pub fn choice(&self, index: usize) -> usize {
        let Some((group, hit, _)) = self.references().nth(index) else {
            return 0;
        };
        self.picks
            .get(hit)
            .and_then(|file| self.duplicates[group].files.iter().position(|f| f == file))
            .map_or(0, |at| at + 1)
    }

    /// Entry `choice` of reference `index`'s list is now chosen: *Not
    /// picked* for 0, a sharing file otherwise. The dry run is dropped.
    pub fn pick(&mut self, index: usize, choice: usize) {
        let Some((group, hit, _)) = self.references().nth(index) else {
            return;
        };
        let hit = hit.clone();
        match choice
            .checked_sub(1)
            .and_then(|at| self.duplicates[group].files.get(at))
        {
            Some(&file) => {
                self.picks.insert(hit, file);
            }
            None => {
                self.picks.remove(&hit);
            }
        }
        self.dry_run = None;
        self.error.clear();
    }

    /// The zip notes, one per archive.
    pub fn zip_notes(&self) -> &[String] {
        &self.zip_notes
    }

    /// The DICOMDIR note; empty unless files of the set were opened from a
    /// DICOMDIR's folder.
    pub fn dicomdir_note(&self) -> &'static str {
        if self.dicomdir { DICOMDIR_NOTE } else { "" }
    }

    /// Whether *Add to pending changes* and *Dry run* can act: a file is in
    /// the set and a checkbox is ticked.
    pub fn can_confirm(&self) -> bool {
        !self.files.is_empty() && self.kinds.any()
    }

    /// Why the last regeneration was refused; empty when it was not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// The regeneration was refused for `reason`.
    pub fn refuse(&mut self, reason: String) {
        self.error = reason;
    }

    /// The dry run shown; `None` until *Dry run* is pressed, and after any
    /// change.
    pub fn dry_run(&self) -> Option<&DryRun> {
        self.dry_run.as_ref()
    }

    /// *Dry run*: regenerates a copy of `workspace` as the dialog says, and
    /// works out the dry run of saving it on `date`, in place, or as copies
    /// when the set came from a zip, reading `fs`. The workspace itself is
    /// not changed, and nothing is staged or written.
    pub fn run_dry_run(&mut self, workspace: &Workspace, fs: &dyn SaveFs, date: &str) {
        let mut preview = workspace.clone();
        if let Err(error) = self.regenerate(&mut preview) {
            self.dry_run = None;
            self.error = format!("Can't regenerate: {error}.");
            return;
        }
        let mut options = SaveOptions::new(date);
        let in_place: SavePlan = plan(&preview, &options, fs);
        if in_place.availability(SaveMode::InPlace) != Availability::Available {
            options.mode = SaveMode::Copies;
        }
        self.dry_run = Some(plan(&preview, &options, fs).dry_run());
        self.error.clear();
    }

    /// Gives the dialog's state to the window.
    pub fn sync(&self, window: &AppWindow) {
        window.set_regenerate_scope(self.scope_line().into());
        window.set_regenerate_study(self.kinds.study);
        window.set_regenerate_series(self.kinds.series);
        window.set_regenerate_sop(self.kinds.sop);
        window.set_regenerate_frame(self.kinds.frame);
        window.set_regenerate_follow_note(FOLLOW_NOTE.into());
        window.set_regenerate_unloaded_warning(UNLOADED_FILES_NOTE.into());
        let shared: Vec<RegenerateShared> = self
            .shared()
            .iter()
            .enumerate()
            .map(|(index, s)| RegenerateShared {
                text: s.option_text().into(),
                checked: self.shares(index),
            })
            .collect();
        window.set_regenerate_shared(ModelRc::new(VecModel::from(shared)));
        let kept: Vec<SharedString> = self
            .kept_notes()
            .into_iter()
            .map(SharedString::from)
            .collect();
        window.set_regenerate_kept_notes(ModelRc::new(VecModel::from(kept)));
        window.set_regenerate_add_folder_text(ADD_FOLDER_FIRST.into());
        window.set_regenerate_pick_note(PICK_NOTE.into());
        let groups: Vec<RegenerateDuplicate> = self
            .duplicates
            .iter()
            .map(|group| RegenerateDuplicate {
                heading: group.heading().into(),
                uid: group.uid.as_str().into(),
            })
            .collect();
        window.set_regenerate_duplicates(ModelRc::new(VecModel::from(groups)));
        let references: Vec<RegenerateReference> = self
            .references()
            .enumerate()
            .map(|(index, (group, _, label))| {
                let options: Vec<SharedString> = std::iter::once(NOT_PICKED.to_owned())
                    .chain(self.duplicates[group].options.iter().cloned())
                    .map(SharedString::from)
                    .collect();
                RegenerateReference {
                    group: i32::try_from(group).unwrap_or(i32::MAX),
                    label: label.into(),
                    options: ModelRc::new(VecModel::from(options)),
                    choice: i32::try_from(self.choice(index)).unwrap_or(0),
                }
            })
            .collect();
        window.set_regenerate_references(ModelRc::new(VecModel::from(references)));
        window.set_regenerate_dicomdir_note(self.dicomdir_note().into());
        let zips: Vec<SharedString> = self.zip_notes.iter().map(SharedString::from).collect();
        window.set_regenerate_zip_notes(ModelRc::new(VecModel::from(zips)));
        window.set_regenerate_can_confirm(self.can_confirm());
        window.set_regenerate_error(self.error.as_str().into());
        let dry = self.dry_run.as_ref();
        let count = |n: Option<usize>| i32::try_from(n.unwrap_or(0)).unwrap_or(i32::MAX);
        window.set_regenerate_dry_shown(dry.is_some());
        window.set_regenerate_dry_status(dry.map_or("", |dry| dry.status).into());
        window.set_regenerate_dry_files_written(count(dry.map(|dry| dry.files_written)));
        window.set_regenerate_dry_tags_changed(count(dry.map(|dry| dry.tags_changed)));
        window.set_regenerate_dry_stale_count(count(dry.map(|dry| dry.stale_dose)));
        let rows: Vec<DryRunRow> = dry
            .into_iter()
            .flat_map(|dry| &dry.rows)
            .map(|row| DryRunRow {
                file: row.file.as_str().into(),
                change: row.change.as_str().into(),
            })
            .collect();
        window.set_regenerate_dry_rows(ModelRc::new(VecModel::from(rows)));
    }
}

/// The set as the scope line names it: the patient, *Planning study*, the
/// series, or *3 selected files*.
fn scope_name(scope: &BulkScope, tree: &PatientTree) -> String {
    match scope {
        BulkScope::Patient(key) => tree
            .patients
            .iter()
            .find(|p| &p.key == key)
            .map_or_else(String::new, |p| p.label.clone()),
        BulkScope::Study { patient, uid } => {
            let name = tree
                .patients
                .iter()
                .filter(|p| &p.key == patient)
                .flat_map(|p| &p.studies)
                .find(|study| &study.uid == uid)
                .map_or_else(String::new, |study| study.name.clone());
            format!("{name} study")
        }
        BulkScope::Series(key) => tree
            .find_series(key)
            .map_or_else(String::new, |series| series.name.clone()),
        BulkScope::Files(_) | BulkScope::Matches(_) => {
            count_text(scope.files(tree).len(), "selected file", "selected files")
        }
    }
}

/// The SOP Instance UIDs of `files` that more than one loaded file has,
/// each with its sharing files and the references to it in the loaded
/// files, in the order first met.
fn duplicates(workspace: &Workspace, files: &[FileId]) -> Vec<DuplicateGroup> {
    let index = ReferenceIndex::build(workspace);
    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for &file in files {
        let uid = own_text(workspace, file, SOP_INSTANCE_UID);
        if uid.is_empty() || groups.iter().any(|group| group.uid == uid) {
            continue;
        }
        let Resolved::Found(sharing) = index.resolve(TargetKind::SopInstance, &uid) else {
            continue;
        };
        if sharing.len() < 2 {
            continue;
        }
        let first = workspace.get(sharing[0]).map(|open| open.location.clone());
        let options = sharing
            .iter()
            .filter_map(|&id| workspace.get(id))
            .map(|open| {
                let place = first
                    .as_ref()
                    .map(|first| duplicate_location(&open.location, first))
                    .unwrap_or_default();
                format!("{} · {place}", open.location.file_name())
            })
            .collect();
        let scan = index.scan(workspace, TargetKind::SopInstance, &uid, None);
        let references = scan
            .hits
            .into_iter()
            .map(|hit| {
                let label = workspace.get(hit.file).map_or_else(String::new, |open| {
                    let modality = own_text(workspace, hit.file, MODALITY);
                    let name = open.location.file_name();
                    if modality.is_empty() {
                        name
                    } else {
                        format!("{modality} · {name}")
                    }
                });
                (hit, label)
            })
            .collect();
        groups.push(DuplicateGroup {
            uid,
            files: sharing,
            options,
            references,
        });
    }
    groups
}

/// For each zip archive `files` came from, in the order first met: *3
/// files came from planning.zip and can only be written as copies.*
fn zip_notes(workspace: &Workspace, files: &[FileId]) -> Vec<String> {
    let mut archives: Vec<(std::path::PathBuf, usize)> = Vec::new();
    for open in files.iter().filter_map(|&id| workspace.get(id)) {
        let Location::ZipEntry { archive, .. } = &open.location else {
            continue;
        };
        match archives.iter_mut().find(|(path, _)| path == archive) {
            Some((_, count)) => *count += 1,
            None => archives.push((archive.clone(), 1)),
        }
    }
    archives
        .into_iter()
        .map(|(archive, count)| {
            let name = archive
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| sigiledit_model::workspace::display_path(&archive));
            format!(
                "{} from {name} and can only be written as copies.",
                count_text(count, "file came", "files came")
            )
        })
        .collect()
}

/// Whether any of `files` is on disk under the folder of a DICOMDIR the
/// opens met: the set was opened from a DICOMDIR.
fn from_dicomdir(workspace: &Workspace, files: &[FileId]) -> bool {
    let folders: Vec<&std::path::Path> = workspace
        .dicomdirs()
        .iter()
        .filter_map(|dicomdir| dicomdir.parent())
        .collect();
    files
        .iter()
        .filter_map(|&id| workspace.get(id))
        .any(|open| match &open.location {
            Location::Disk(path) => folders.iter().any(|folder| path.starts_with(folder)),
            Location::ZipEntry { .. } => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{StdFs, build_tree};
    use sigiledit_save::StdSaveFs;

    /// The workspace opened from `paths`, and its tree.
    fn opened(paths: &[std::path::PathBuf]) -> (Workspace, PatientTree) {
        let mut workspace = Workspace::new();
        workspace.open(paths, &StdFs);
        let tree = build_tree(&workspace);
        (workspace, tree)
    }

    fn patient(tree: &PatientTree) -> BulkScope {
        BulkScope::Patient(tree.patients[0].key.clone())
    }

    fn files(workspace: &Workspace) -> Vec<sigiledit_dicom::DicomFile> {
        workspace.files().iter().map(|f| f.file.clone()).collect()
    }

    // @req-6.1 @unit: the scope line names the set and counts its objects,
    // for a patient, a study and a series; the board's checkboxes are
    // ticked.
    #[test]
    fn the_scope_line_counts_the_objects_of_a_patient_study_or_series() {
        let dir = SessionDir::new("regenerate-scope");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let mut state = RegenerateState::new();
        assert!(!state.is_open());

        state.open(patient(&tree), &workspace, &tree);
        assert!(state.is_open());
        let objects: HashSet<_> = workspace.files().iter().map(object_of).collect();
        assert_eq!(
            state.scope_line(),
            format!(
                "{} · {}",
                tree.patients[0].label,
                count_text(objects.len(), "object", "objects")
            )
        );
        assert_eq!(state.files().len(), workspace.files().len());
        assert_eq!(state.kinds(), DEFAULT_KINDS);
        assert!(!state.kinds().frame, "Frame of Reference starts unticked");
        assert!(state.can_confirm());

        let study = &tree.patients[0].studies[0];
        state.open(
            BulkScope::Study {
                patient: tree.patients[0].key.clone(),
                uid: study.uid.clone(),
            },
            &workspace,
            &tree,
        );
        assert!(
            state
                .scope_line()
                .starts_with(&format!("{} study · ", study.name))
        );

        let series = tree.series().find(|s| s.name == "CT-Sim").unwrap();
        state.open(BulkScope::Series(series.key.clone()), &workspace, &tree);
        assert_eq!(state.scope_line(), "CT-Sim · 1 object");

        // With no checkbox ticked, nothing can be added.
        for index in 0..4 {
            state.set_kind(index, false);
        }
        assert!(!state.can_confirm());
    }

    // @req-6.5 @unit: the DICOMDIR note shows only when the set was opened
    // from a DICOMDIR's folder; no zip note for files on disk.
    #[test]
    fn the_dicomdir_note_shows_only_with_a_dicomdir() {
        let dir = SessionDir::new("regenerate-dicomdir");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let mut state = RegenerateState::new();
        state.open(patient(&tree), &workspace, &tree);
        assert_eq!(state.dicomdir_note(), DICOMDIR_NOTE);
        assert!(state.zip_notes().is_empty());

        let plain = SessionDir::with_files(
            "regenerate-no-dicomdir",
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL),
        );
        let (workspace, tree) = opened(&[plain.path("patient")]);
        state.open(patient(&tree), &workspace, &tree);
        assert_eq!(state.dicomdir_note(), "");
    }

    // @req-6.5 @unit: files from a zip are counted by archive, and said to
    // be written as copies only.
    #[test]
    fn the_zip_note_counts_the_files_of_each_archive() {
        let dir = SessionDir::empty("regenerate-zip");
        let files =
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
        let count = files.len();
        std::fs::write(dir.path("planning.zip"), test_corpus::zip_of(&files)).unwrap();
        let (workspace, tree) = opened(&[dir.path("planning.zip")]);
        assert_eq!(workspace.files().len(), count);
        let mut state = RegenerateState::new();
        state.open(patient(&tree), &workspace, &tree);
        assert_eq!(
            state.zip_notes(),
            [format!(
                "{count} files came from planning.zip and can only be written as copies."
            )]
        );
    }

    /// The small session, and in `copy/` a second copy of its structure
    /// set: two loaded files share its SOP Instance UID.
    fn with_duplicate(test: &str) -> SessionDir {
        let dir = SessionDir::new(test);
        let set = std::fs::read_dir(dir.path("patient/rt"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.to_string_lossy().contains("rtstruct"))
            .expect("a structure set");
        std::fs::create_dir_all(dir.path("copy")).unwrap();
        std::fs::copy(&set, dir.path("copy").join(set.file_name().unwrap())).unwrap();
        dir
    }

    // @req-6.5 @req-2.7 @unit: files sharing a SOP Instance UID are listed
    // with a live count and the UID; each reference has a row that starts
    // at Not picked, with one entry per sharing file by name and location.
    #[test]
    fn duplicates_are_listed_and_each_reference_starts_unpicked() {
        let dir = with_duplicate("regenerate-duplicates");
        let (workspace, tree) = opened(&[dir.path("patient"), dir.path("copy")]);
        let mut state = RegenerateState::new();
        state.open(patient(&tree), &workspace, &tree);
        assert_eq!(state.duplicates().len(), 1);
        let group = state.duplicates()[0].clone();
        assert_eq!(group.heading(), "2 files share SOP Instance UID");
        assert!(sigiledit_standard::vr::is_uid(&group.uid));
        assert_eq!(group.options.len(), 2);
        assert!(group.options[1].ends_with(" · copy"), "{:?}", group.options);
        assert!(!group.references.is_empty(), "the plan references it");
        assert!(group.references[0].1.starts_with("RTPLAN · "));
        for index in 0..group.references.len() {
            assert_eq!(state.choice(index), 0, "starts at Not picked");
        }

        // A pick is kept, and Not picked takes it back.
        state.pick(0, 2);
        assert_eq!(state.choice(0), 2);
        assert_eq!(state.picks().len(), 1);
        state.pick(0, 0);
        assert_eq!(state.choice(0), 0);
        assert!(state.picks().is_empty());
    }

    // @req-6.5 @unit: Add a folder first… refreshes the counts and the
    // duplicates, keeping the checkboxes.
    #[test]
    fn adding_a_folder_refreshes_the_counts_and_duplicates() {
        let dir = with_duplicate("regenerate-refresh");
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        let tree = build_tree(&workspace);
        let mut state = RegenerateState::new();
        state.open(patient(&tree), &workspace, &tree);
        state.set_kind(3, true);
        let before = state.scope_line();
        assert!(state.duplicates().is_empty());

        workspace.open(&[dir.path("copy")], &StdFs);
        let tree = build_tree(&workspace);
        state.refresh(&workspace, &tree);
        assert_eq!(state.duplicates().len(), 1);
        assert_eq!(
            state.duplicates()[0].heading(),
            "2 files share SOP Instance UID"
        );
        assert_ne!(state.scope_line(), before, "the copy is one more object");
        assert!(state.kinds().frame, "the checkboxes are kept");
    }

    // @req-6.1 @unit: Dry run shows the save's dry run of the regeneration
    // and leaves the workspace as it was, nothing staged.
    #[test]
    fn dry_run_previews_the_save_and_stages_nothing() {
        let dir = SessionDir::new("regenerate-dry-run");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let before = files(&workspace);
        let mut state = RegenerateState::new();
        state.open(patient(&tree), &workspace, &tree);
        assert!(state.dry_run().is_none());
        state.run_dry_run(&workspace, &StdSaveFs, "2026-12-08");
        let dry = state.dry_run().expect("a dry run");
        assert_eq!(dry.files_written, workspace.files().len());
        assert!(dry.tags_changed > workspace.files().len());
        assert_eq!(files(&workspace), before);
        assert!(workspace.pending().is_empty());
        // A change drops it.
        state.set_kind(0, false);
        assert!(state.dry_run().is_none());
    }

    // @req-6.1 @unit: the dry run's new UIDs are the ones Add to pending
    // changes stages.
    #[test]
    fn the_dry_run_shows_the_uids_that_are_staged() {
        let dir = SessionDir::new("regenerate-same-uids");
        let (mut workspace, tree) = opened(&[dir.path("patient")]);
        let mut state = RegenerateState::new();
        state.open(patient(&tree), &workspace, &tree);
        state.run_dry_run(&workspace, &StdSaveFs, "2026-12-08");
        let dry = state.dry_run().expect("a dry run").clone();
        // The copy the dry run regenerates holds the very files staged.
        let mut preview = workspace.clone();
        state.regenerate(&mut preview).unwrap();
        state.regenerate(&mut workspace).unwrap();
        assert_eq!(files(&preview), files(&workspace));
        let options = SaveOptions::new("2026-12-08");
        let staged = plan(&workspace, &options, &StdSaveFs);
        assert_eq!(staged.dry_run().rows, dry.rows);
        // The change log the dry run's save would write holds the staged
        // UIDs, value for value.
        let previewed = plan(&preview, &options, &StdSaveFs);
        assert_eq!(previewed.change_log, staged.change_log);
        for open in workspace.files() {
            let uid = own_text(&workspace, open.id, SOP_INSTANCE_UID);
            assert!(
                previewed.change_log.iter().any(|row| row.new == uid),
                "{uid} not in the dry run's change log"
            );
        }
        // Opened again, the dialog draws new UIDs of its own.
        let mut again = RegenerateState::new();
        again.open(patient(&tree), &workspace, &tree);
        let mut other = preview.clone();
        again.regenerate(&mut other).unwrap();
        assert_ne!(files(&other), files(&workspace));
    }

    // @req-6.5 @unit: a series whose Study and Frame of Reference UIDs other
    // loaded files hold offers a box for each kind ticked, unticked by
    // default: only the set changes, the others keep the old UID and the
    // references to it, and the note says so. Ticked, those files join the
    // set: the scope line counts them, the dry run writes them, and they
    // take the new UID.
    #[test]
    fn a_shared_uid_outside_the_set_offers_a_box() {
        let dir = SessionDir::new("regenerate-shared");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let series = tree.series().find(|s| s.name == "CT-Sim").unwrap();
        let mut state = RegenerateState::new();
        state.open(BulkScope::Series(series.key.clone()), &workspace, &tree);
        // Study is ticked by default, Frame of Reference not.
        let kinds: Vec<TargetKind> = state.shared().iter().map(|s| s.kind).collect();
        assert!(kinds.contains(&TargetKind::Study), "{kinds:?}");
        assert!(!kinds.contains(&TargetKind::FrameOfReference));
        state.set_kind(3, true);
        let index = state
            .shared()
            .iter()
            .position(|s| s.kind == TargetKind::FrameOfReference)
            .expect("the RT objects hold the CT's frame");
        for at in 0..state.shared().len() {
            assert!(!state.shares(at), "unticked by default");
        }
        assert!(state.joined().is_empty());
        let notes: Vec<String> = state.shared().iter().map(|s| s.kept_note()).collect();
        assert_eq!(state.kept_notes(), notes);
        assert_eq!(state.scope_line(), "CT-Sim · 1 object");
        let frame = state.shared()[index].clone();
        assert!(
            frame.option_text().contains("Frame of Reference UID"),
            "{}",
            frame.option_text()
        );

        // Unticked: only the set changes.
        let set: HashSet<FileId> = state.files().iter().copied().collect();
        let originals = files(&workspace);
        // The files a regeneration changes: those the dry run writes.
        let changed = |staged: &Workspace| -> HashSet<FileId> {
            staged
                .files()
                .iter()
                .zip(&originals)
                .filter(|(open, was)| open.file != **was)
                .map(|(open, _)| open.id)
                .collect()
        };
        state.run_dry_run(&workspace, &StdSaveFs, "2026-12-08");
        let narrow = state.dry_run().expect("a dry run").files_written;
        let mut staged = workspace.clone();
        state.regenerate(&mut staged).unwrap();
        let narrow_changed = changed(&staged);
        assert_eq!(narrow, narrow_changed.len());
        for &other in &frame.others {
            assert_eq!(
                own_text(&staged, other, 0x0020_0052),
                frame.old_uid,
                "{other:?} keeps the old frame"
            );
        }
        assert_eq!(
            sigiledit_model::scan_references(
                &staged,
                TargetKind::FrameOfReference,
                &frame.old_uid,
                None
            )
            .hits
            .len(),
            frame.references
        );

        // Ticked: the frame's other files join the set.
        state.set_share(index, true);
        assert!(state.shares(index));
        assert!(state.dry_run().is_none(), "a change drops the dry run");
        assert_eq!(state.kept_notes().len(), notes.len() - 1);
        assert!(!state.kept_notes().contains(&frame.kept_note()));
        let added = frame.others.iter().filter(|f| !set.contains(f)).count();
        assert_eq!(
            state.scope_line(),
            format!(
                "CT-Sim · 1 object + {} sharing the Frame of Reference UID",
                count_text(added, "other file", "other files")
            )
        );
        state.run_dry_run(&workspace, &StdSaveFs, "2026-12-08");
        let wide = state.dry_run().expect("a dry run").files_written;
        let mut staged = workspace.clone();
        state.regenerate(&mut staged).unwrap();
        let wide_changed = changed(&staged);
        assert_eq!(wide, wide_changed.len());
        assert!(wide > narrow, "the dry run writes the files that join");
        for &other in &frame.others {
            assert!(wide_changed.contains(&other), "{other:?} is written");
            assert_ne!(own_text(&staged, other, 0x0020_0052), frame.old_uid);
        }
        assert!(
            sigiledit_model::scan_references(
                &staged,
                TargetKind::FrameOfReference,
                &frame.old_uid,
                None
            )
            .hits
            .is_empty()
        );
    }
}
