// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Save changes* dialog (requirements 9.1, 9.3 and 4.3; Save page),
//! opened by File › Save (Ctrl+S), *Review & save…* in *Pending changes*
//! and *Save…* in the prompt on closing with pending edits, and in *Write
//! copies* mode by File › Write Copies… (Ctrl+Shift+S): what it shows and
//! what the user chooses in it.
//!
//! [`SaveState`] holds the [`SaveOptions`] and the [`SavePlan`] the save
//! engine works out from them ([`sigiledit_save::plan()`]), again on every
//! change. The session writes the plan with [`sigiledit_save::execute()`]
//! only when the user presses the primary button; nothing here writes.
//!
//! - **Title row:** *Save changes* and what is pending: *3 edits · 267
//!   tags · 90 files · 1 patient*.
//! - **Save mode:** *Save in place* or *Write copies*, either chosen by a
//!   click. A mode that is unavailable says why: *Save in place* for files
//!   opened from a zip, which then opens in *Write copies*.
//! - **Save in place:** the summary box (*Overwrite 90 files in 3
//!   folders* and the files by kind and place), *Keep backups of the
//!   originals*, ticked and disabled with [`BACKUPS_FORCED_NOTE`] while
//!   several files change (9.6), the *Backup folder*, the changed-on-disk warning with
//!   *Reload and re-apply edits* and *Overwrite anyway*, the edits a reload
//!   dropped, and the DICOMDIR warning when a pending edit changes a SOP
//!   Instance, Series Instance, Study Instance or Frame of Reference UID
//!   (6.5), or when the *UIDs* choice does, with *Rebuild DICOMDIR*, shown
//!   while a DICOMDIR was opened, which writes it again from the files as
//!   saved.
//! - **Write copies:** the *Output folder*, the last one written to when
//!   there is one; *Folder layout*; *If a file exists*; *File names*, the
//!   pattern, unused by *Mirror source*; *Also copy the N unedited files*,
//!   off; and which copies will be skipped or renamed. File › Write
//!   Copies… with files selected in the patient tree copies only those
//!   (story 1044; [`SaveState::copy_only`]). The title row then counts
//!   their edits, *1 of 3 edited files*, the note under the options says
//!   so ([`SaveState::selection_note`]), and, while other files keep edits
//!   pending, the undo note is [`UNDO_NOTE_SELECTION`].
//! - **UIDs** (6.2), in both modes: *Keep existing UIDs (default)*, chosen
//!   each time the dialog opens, or *New SOP Instance UIDs for edited
//!   files, references in loaded files updated* ([`sigiledit_save::uids`]),
//!   with the notes on references not updated (6.5). The new UIDs are
//!   worked out from a number picked when the dialog opens, so the dry run
//!   shows the UIDs the save writes.
//! - **Change log** (9.5): [`crate::change_log::WRITTEN_WITH_EVERY_SAVE`],
//!   and *Also export it as CSV and JSON*, ticked.
//! - **Dry run** (9.4), the right-hand column, read from the same plan the
//!   save writes ([`SavePlan::dry_run`]), so it shows exactly what is
//!   written: its status, the *files written*, *tags changed* and *stale
//!   dose* tiles, one row per file, the change log last; then one warning
//!   per stale dose (5.7), the agent edits, and the undo note:
//!   [`UNDO_NOTE_IN_PLACE`], or [`UNDO_NOTE_COPIES`]. It is worked out
//!   when the dialog opens and again when any option changes; it writes
//!   nothing.
//! - **Footer:** [`ALL_OR_NOTHING_NOTE`] (9.6), or, while the save is
//!   blocked, why.
//! - **Primary button:** *Overwrite N files*, or *Write N copies*, disabled,
//!   with the reason, while a changed file is unsettled, the mode is
//!   unavailable, or copies have no output folder or a *File names* pattern
//!   that cannot be used.

use std::path::PathBuf;

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::references::summation_words;
use sigiledit_model::reload::ReloadReport;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::uids::random_u128;
use sigiledit_model::workspace::display_path;
use sigiledit_model::{FileId, OpenFile, PatientKey, Workspace, dose_grid};
use sigiledit_save::{
    Availability, BACKUPS_FORCED_NOTE, ClashPolicy, DryRun, Layout, SaveFs, SaveMode, SaveOptions,
    SavePlan, SaveWarning, StaleDose, UidChoice, plan, uids_changed,
};

use crate::change_log::WRITTEN_WITH_EVERY_SAVE;
use crate::ui::{AppWindow, DryRunRow};

/// The undo note in *Save in place* mode (4.3; Save page).
pub const UNDO_NOTE_IN_PLACE: &str =
    "Saving clears the undo history and can’t be undone. Originals go to the backup folder first.";

/// The undo note in *Write copies* mode (4.3; Save page).
pub const UNDO_NOTE_COPIES: &str = "Saving clears the undo history and can’t be undone. In this mode the originals stay untouched.";

/// The undo note in *Write copies* mode while it copies only the tree's
/// selection and files outside it have edits (story 1044): nothing is
/// discarded then.
pub const UNDO_NOTE_SELECTION: &str = "Only the selection is copied, so every edit stays pending and the undo history is kept. The originals stay untouched.";

/// The footer's note (9.6; Save page).
pub const ALL_OR_NOTHING_NOTE: &str = "All files are written and verified first, then swapped in together. If anything fails, nothing on disk changes.";

/// What the primary button waits for while a changed file is unsettled.
pub const SETTLE_CHANGED: &str =
    "Choose Reload and re-apply edits or Overwrite anyway for the files changed on disk.";

/// What the primary button waits for while a file copies read Pixel Data
/// from changed on disk.
pub const SETTLE_CHANGED_COPIES: &str =
    "Choose Reload and re-apply edits for the files changed on disk.";

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug)]
pub struct SaveState {
    options: SaveOptions,
    plan: Option<SavePlan>,
    summary: String,
    /// The edits reloads dropped since the dialog opened.
    dropped: Vec<String>,
    /// Whether the opens so far met a DICOMDIR: *Rebuild DICOMDIR* is
    /// offered.
    dicomdirs: bool,
    /// Whether a pending edit itself changes a file's own UID, which the
    /// DICOMDIR warning names as its cause rather than the UID choice.
    edits_change_uids: bool,
    /// While copies take only the tree's selection: how many edited files
    /// it covers, and how many there are in all (story 1044).
    selection: Option<(usize, usize)>,
    error: String,
}

impl Default for SaveState {
    fn default() -> Self {
        SaveState {
            options: SaveOptions::new(""),
            plan: None,
            summary: String::new(),
            dropped: Vec::new(),
            dicomdirs: false,
            edits_change_uids: false,
            selection: None,
            error: String::new(),
        }
    }
}

impl SaveState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on `workspace`'s pending edits, saving on `date`
    /// (`YYYY-MM-DD`) in `mode`, with the default options, `remembered` as
    /// the output folder of copies (the last one written to), and
    /// `stale_doses` the RTDOSEs the dry run warns about (5.7; see
    /// [`stale_doses`]). When *Save in place* is unavailable, as for files
    /// opened from a zip, it opens in *Write copies*.
    pub fn open(
        &mut self,
        workspace: &Workspace,
        fs: &dyn SaveFs,
        date: &str,
        mode: SaveMode,
        remembered: Option<PathBuf>,
        stale_doses: Vec<StaleDose>,
    ) {
        let mut options = SaveOptions::new(date);
        options.mode = mode;
        // New UIDs of their own for this opening, the same on every replan
        // and in the save (6.2).
        options.uid_seed = random_u128();
        options.output_folder = remembered;
        options.stale_doses = stale_doses;
        *self = SaveState {
            options,
            ..SaveState::default()
        };
        self.replan(workspace, fs);
        if mode == SaveMode::InPlace && !self.in_place_reason().is_empty() {
            self.options.mode = SaveMode::Copies;
            self.replan(workspace, fs);
        }
    }

    /// Works the plan out again, as `workspace` and the disk are now.
    pub fn replan(&mut self, workspace: &Workspace, fs: &dyn SaveFs) {
        self.plan = Some(plan(workspace, &self.options, fs));
        // Only copies are limited to the selection; in place saves all.
        let only = self
            .options
            .only_files
            .as_ref()
            .filter(|_| self.options.mode == SaveMode::Copies);
        self.summary = summary_of(workspace, only);
        self.selection = only.map(|only| {
            let pending = workspace.pending_files();
            let covered = pending.iter().filter(|id| only.contains(id)).count();
            (covered, pending.len())
        });
        self.dicomdirs = !workspace.dicomdirs().is_empty();
        self.edits_change_uids = uids_changed(workspace);
    }

    /// The plan the dialog shows.
    pub fn plan(&self) -> Option<&SavePlan> {
        self.plan.as_ref()
    }

    /// The options chosen.
    pub fn options(&self) -> &SaveOptions {
        &self.options
    }

    /// Whether *Keep backups of the originals* shows ticked: the user's
    /// choice, unless backups are forced.
    pub fn keeps_backups(&self) -> bool {
        self.plan
            .as_ref()
            .map_or(self.options.keep_backups, SavePlan::keeps_backups)
    }

    /// Whether backups are on whatever the user chose, the checkbox
    /// disabled: several files saved in place (9.6).
    pub fn backups_forced(&self) -> bool {
        self.plan.as_ref().is_some_and(SavePlan::backups_forced)
    }

    /// *Keep backups of the originals* is now `on`: the user's choice,
    /// which a save of one file follows. Call [`SaveState::replan`] next.
    pub fn set_keep_backups(&mut self, on: bool) {
        self.options.keep_backups = on;
        self.error.clear();
    }

    /// The user picked `folder` for backups. Call [`SaveState::replan`]
    /// next.
    pub fn set_backup_folder(&mut self, folder: PathBuf) {
        self.options.backup_folder = Some(folder);
        self.error.clear();
    }

    /// The user chose the save mode `mode`. *Save in place* is not chosen
    /// while it is unavailable. Call [`SaveState::replan`] next.
    pub fn set_mode(&mut self, mode: SaveMode) {
        if mode == SaveMode::InPlace && !self.in_place_reason().is_empty() {
            return;
        }
        self.options.mode = mode;
        self.error.clear();
    }

    /// The mode chosen.
    pub fn mode(&self) -> SaveMode {
        self.options.mode
    }

    /// The user picked `folder` as the output folder of copies. Call
    /// [`SaveState::replan`] next.
    pub fn set_output_folder(&mut self, folder: PathBuf) {
        self.options.output_folder = Some(folder);
        self.error.clear();
    }

    /// The user chose the *Folder layout* `layout`. Call
    /// [`SaveState::replan`] next.
    pub fn set_layout(&mut self, layout: Layout) {
        self.options.layout = layout;
        self.error.clear();
    }

    /// The user chose the clash policy `clash`. Call [`SaveState::replan`]
    /// next.
    pub fn set_clash(&mut self, clash: ClashPolicy) {
        self.options.clash = clash;
        self.error.clear();
    }

    /// The user typed `pattern` in *File names*. Call
    /// [`SaveState::replan`] next.
    pub fn set_pattern(&mut self, pattern: &str) {
        pattern.clone_into(&mut self.options.pattern);
        self.error.clear();
    }

    /// *Also copy the N unedited files* is now `on`. Call
    /// [`SaveState::replan`] next.
    pub fn set_include_unedited(&mut self, on: bool) {
        self.options.include_unedited = on;
        self.error.clear();
    }

    /// *Write copies* takes only `files`, the files the patient tree's
    /// selection covers (story 1044), when there are any: their edited
    /// ones, and the unedited ones *Also copy the N unedited files* counts.
    /// Edits of files outside them stay pending. Call
    /// [`SaveState::replan`] next.
    pub fn copy_only(&mut self, files: impl IntoIterator<Item = FileId>) {
        let files: std::collections::BTreeSet<FileId> = files.into_iter().collect();
        self.options.only_files = (!files.is_empty()).then_some(files);
        self.error.clear();
    }

    /// *Rebuild DICOMDIR* is now `on` (6.5). Call [`SaveState::replan`]
    /// next.
    pub fn set_rebuild_dicomdir(&mut self, on: bool) {
        self.options.rebuild_dicomdir = on;
        self.error.clear();
    }

    /// The user chose `uids` in the *UIDs* group (6.2). Call
    /// [`SaveState::replan`] next.
    pub fn set_uid_choice(&mut self, uids: UidChoice) {
        self.options.uids = uids;
        self.error.clear();
    }

    /// The *UIDs* choice: *Keep existing UIDs* each time the dialog opens.
    pub fn uid_choice(&self) -> UidChoice {
        self.options.uids
    }

    /// The note under the *UIDs* group: with new SOP Instance UIDs, that
    /// references in files not loaded are not updated, and the references
    /// to a shared UID left unchanged (6.5); empty with *Keep existing
    /// UIDs*.
    pub fn uid_note(&self) -> String {
        self.plan
            .as_ref()
            .map(|plan| plan.uid_notes.join(" "))
            .unwrap_or_default()
    }

    /// Whether *Rebuild DICOMDIR* is offered: in place, while a DICOMDIR
    /// was opened.
    pub fn can_rebuild_dicomdir(&self) -> bool {
        self.dicomdirs && self.options.mode == SaveMode::InPlace
    }

    /// *Also export it as CSV and JSON* is now `on`. The change log is
    /// written whatever it says. Call [`SaveState::replan`] next.
    pub fn set_export_change_log(&mut self, on: bool) {
        self.options.export_change_log = on;
        self.error.clear();
    }

    /// The dry run of the plan the dialog shows.
    pub fn dry_run(&self) -> Option<DryRun> {
        self.plan.as_ref().map(SavePlan::dry_run)
    }

    /// The *Output folder* field: the folder as the app shows paths; empty
    /// before one is chosen.
    pub fn output_folder_text(&self) -> String {
        self.options
            .output_folder
            .as_deref()
            .map(display_path)
            .unwrap_or_default()
    }

    /// *Also copy the 1,161 unedited files*.
    pub fn unedited_label(&self) -> String {
        let count = self.plan.as_ref().map_or(0, |plan| plan.unedited_count);
        format!(
            "Also copy the {}",
            count_text(count, "unedited file", "unedited files")
        )
    }

    /// What will happen to copies whose name is taken, before anything is
    /// written: *2 files will be skipped: their names are taken in the
    /// output folder. 3 copies get new names.* Empty when nothing is
    /// skipped or renamed, and in place. While copies take only the tree's
    /// selection, it says so first (story 1044): see
    /// [`SaveState::selection_note`].
    pub fn copies_note(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        let mut parts: Vec<String> = self.selection_note().into_iter().collect();
        if plan.options.mode != SaveMode::Copies || plan.options.output_folder.is_none() {
            return parts.join(" ");
        }
        let skipped = plan.skipped().count();
        if skipped > 0 {
            parts.push(format!(
                "{} be skipped: {} taken in the output folder.",
                count_text(skipped, "file will", "files will"),
                if skipped == 1 {
                    "its name is"
                } else {
                    "their names are"
                }
            ));
        }
        let renamed = plan.renamed().count();
        if renamed > 0 {
            parts.push(format!(
                "{}.",
                count_text(renamed, "copy gets a new name", "copies get new names")
            ));
        }
        parts.join(" ")
    }

    /// While copies take only the tree's selection (story 1044): *Copies
    /// of the selection: 1 of 3 edited files. The other 2 keep their edits
    /// pending.*, the second part only while there are others. `None`
    /// otherwise.
    pub fn selection_note(&self) -> Option<String> {
        let (covered, all) = self.selection?;
        let mut note = format!(
            "Copies of the selection: {covered} of {}.",
            count_text(all, "edited file", "edited files")
        );
        let others = all - covered;
        if others > 0 {
            note.push_str(&format!(
                " The other {others} {} pending.",
                if others == 1 {
                    "keeps its edits"
                } else {
                    "keep their edits"
                }
            ));
        }
        Some(note)
    }

    /// Whether files outside the selection copies take have edits, so the
    /// write leaves every edit pending (story 1044).
    fn others_pending(&self) -> bool {
        self.selection.is_some_and(|(covered, all)| covered < all)
    }

    /// *Overwrite anyway*: every changed file that can be overwritten is
    /// to be, as it is on disk now. Call [`SaveState::replan`] next.
    pub fn overwrite_anyway(&mut self) {
        let Some(plan) = &self.plan else {
            return;
        };
        for warning in plan.changed() {
            if let SaveWarning::ChangedOnDisk { file, now, .. } = warning
                && warning.can_overwrite_anyway()
            {
                self.options.overwrite_anyway.insert(*file, *now);
            }
        }
        self.error.clear();
    }

    /// The files changed on disk, which *Reload and re-apply edits* reads
    /// again.
    pub fn changed_files(&self) -> Vec<FileId> {
        self.plan
            .iter()
            .flat_map(SavePlan::changed)
            .filter_map(|warning| match warning {
                SaveWarning::ChangedOnDisk { file, .. } => Some(*file),
                SaveWarning::DicomdirWillNotMatch { .. } => None,
            })
            .collect()
    }

    /// A file was read again: the edits it dropped are listed. Call
    /// [`SaveState::replan`] next.
    pub fn reloaded(&mut self, report: ReloadReport) {
        self.dropped.extend(report.dropped);
        self.error.clear();
    }

    /// The save, or a reload, failed for `reason`: the dialog stays open
    /// and says so until the next change.
    pub fn refuse(&mut self, reason: String) {
        self.error = reason;
    }

    /// Why the last save or reload failed; empty when it did not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// The title row's summary: *3 edits · 267 tags · 90 files · 1
    /// patient*.
    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// The summary box's heading: *Overwrite 90 files in 3 folders*.
    pub fn heading(&self) -> String {
        self.plan
            .as_ref()
            .map(SavePlan::heading)
            .unwrap_or_default()
    }

    /// The summary box's line: the files by kind and place.
    pub fn listing(&self) -> String {
        self.plan
            .as_ref()
            .map(SavePlan::listing)
            .unwrap_or_default()
    }

    /// Why *Save in place* is unavailable; empty when it is available.
    pub fn in_place_reason(&self) -> String {
        match self
            .plan
            .as_ref()
            .map(|plan| plan.availability(SaveMode::InPlace))
        {
            Some(Availability::Unavailable(reason)) => reason,
            _ => String::new(),
        }
    }

    /// The *Backup folder* field: the folder as the app shows paths.
    pub fn backup_folder_text(&self) -> String {
        self.plan
            .as_ref()
            .and_then(|plan| plan.backup_folder.as_deref())
            .map(display_path)
            .unwrap_or_default()
    }

    /// The changed-on-disk warning's first, bold part: *1 file changed on
    /// disk*; empty when none did.
    pub fn changed_title(&self) -> String {
        let count = self.changed_files().len();
        if count == 0 {
            String::new()
        } else {
            format!(
                "{} on disk",
                count_text(count, "file changed", "files changed")
            )
        }
    }

    /// The rest of the warning: *since you opened it: ‹name› (modified
    /// 14:02 by another program).*
    pub fn changed_text(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        let files: Vec<String> = plan
            .changed()
            .filter_map(|warning| match warning {
                SaveWarning::ChangedOnDisk {
                    name,
                    modified,
                    gone,
                    ..
                } => Some(if *gone {
                    format!("{name} (no longer on disk)")
                } else {
                    match modified {
                        Some(time) => format!(
                            "{name} (modified {} by another program)",
                            crate::recovery::time_text(*time)
                        ),
                        None => format!("{name} (changed by another program)"),
                    }
                }),
                SaveWarning::DicomdirWillNotMatch { .. } => None,
            })
            .collect();
        if files.is_empty() {
            return String::new();
        }
        let since = if files.len() == 1 {
            "since you opened it"
        } else {
            "since you opened them"
        };
        format!("{since}: {}.", files.join(", "))
    }

    /// Whether *Overwrite anyway* can act: every changed file can be
    /// overwritten keeping the loaded content.
    pub fn can_overwrite_anyway(&self) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|plan| plan.changed().all(SaveWarning::can_overwrite_anyway))
    }

    /// Why *Overwrite anyway* is disabled; empty when it is not.
    pub fn overwrite_reason(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        let reasons: Vec<String> = plan
            .changed()
            .filter(|warning| !warning.can_overwrite_anyway())
            .filter_map(|warning| match warning {
                SaveWarning::ChangedOnDisk { name, gone, .. } if *gone => Some(format!(
                    "{name} is no longer on disk, so its pixel data can't be written."
                )),
                SaveWarning::ChangedOnDisk { name, .. } => Some(format!(
                    "{name} changed length on disk, so its pixel data can't be kept from the version you opened. Reload it to re-apply your edits."
                )),
                SaveWarning::DicomdirWillNotMatch { .. } => None,
            })
            .collect();
        reasons.join(" ")
    }

    /// The edits reloads dropped, each *‹title› · ‹place›*.
    pub fn dropped(&self) -> &[String] {
        &self.dropped
    }

    /// The DICOMDIR warning; empty when no open DICOMDIR is affected. While
    /// the save rebuilds every DICOMDIR affected (*Rebuild DICOMDIR*, in
    /// place), it says they will be rebuilt to match instead.
    pub fn dicomdir_text(&self) -> String {
        let Some(plan) = self.plan.as_ref() else {
            return String::new();
        };
        let Some(dicomdirs) = plan.stale_dicomdirs() else {
            return String::new();
        };
        let rebuilt = dicomdirs
            .iter()
            .all(|path| plan.generated.iter().any(|entry| &entry.target == path));
        let paths: Vec<String> = dicomdirs.iter().map(|path| display_path(path)).collect();
        // Only the *UIDs* choice changes one when no pending edit does.
        let cause = if self.edits_change_uids {
            "A pending edit changes a UID"
        } else {
            "The new SOP Instance UIDs change a UID"
        };
        format!(
            "{cause}, so {} will {}: {}.",
            if paths.len() == 1 {
                "the open DICOMDIR"
            } else {
                "the open DICOMDIRs"
            },
            if rebuilt {
                "be rebuilt to match"
            } else {
                "no longer match"
            },
            paths.join(", ")
        )
    }

    /// The primary button's text: *Overwrite 90 files*, or *Write 90
    /// copies*.
    pub fn primary_text(&self) -> String {
        let count = self.plan.as_ref().map_or(0, SavePlan::file_count);
        match self.options.mode {
            SaveMode::InPlace => format!("Overwrite {}", count_text(count, "file", "files")),
            SaveMode::Copies => format!("Write {}", count_text(count, "copy", "copies")),
        }
    }

    /// The undo note of the mode chosen: [`UNDO_NOTE_SELECTION`] while
    /// copies of the selection leave other edits pending.
    pub fn undo_note(&self) -> &'static str {
        match self.options.mode {
            SaveMode::InPlace => UNDO_NOTE_IN_PLACE,
            SaveMode::Copies if self.others_pending() => UNDO_NOTE_SELECTION,
            SaveMode::Copies => UNDO_NOTE_COPIES,
        }
    }

    /// Whether the primary button saves.
    pub fn can_save(&self) -> bool {
        self.plan.as_ref().is_some_and(SavePlan::can_execute)
    }

    /// Why the primary button is disabled; empty when it is not.
    pub fn blocked_reason(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        if let Availability::Unavailable(reason) = plan.availability(self.options.mode) {
            reason
        } else if plan.entries.is_empty() {
            "There are no pending edits to save.".to_owned()
        } else if let Some(reason) = plan.copies_blocked() {
            reason
        } else if !plan.unresolved().is_empty() {
            match self.options.mode {
                SaveMode::InPlace => SETTLE_CHANGED.to_owned(),
                SaveMode::Copies => SETTLE_CHANGED_COPIES.to_owned(),
            }
        } else {
            String::new()
        }
    }

    /// Gives the dialog's texts and buttons to the window.
    pub fn sync(&self, window: &AppWindow) {
        window.set_save_summary(self.summary.as_str().into());
        window.set_save_heading(self.heading().into());
        window.set_save_listing(self.listing().into());
        window.set_save_in_place_reason(self.in_place_reason().into());
        window.set_save_keep_backups(self.keeps_backups());
        window.set_save_backups_forced(self.backups_forced());
        window.set_save_backups_forced_note(BACKUPS_FORCED_NOTE.into());
        window.set_save_footer_note(ALL_OR_NOTHING_NOTE.into());
        window.set_save_backup_folder(self.backup_folder_text().into());
        window.set_save_changed_title(self.changed_title().into());
        window.set_save_changed_text(self.changed_text().into());
        window.set_save_can_overwrite_anyway(self.can_overwrite_anyway());
        window.set_save_overwrite_reason(self.overwrite_reason().into());
        let dropped: Vec<SharedString> = self.dropped.iter().map(SharedString::from).collect();
        window.set_save_dropped(ModelRc::new(VecModel::from(dropped)));
        window.set_save_dicomdir_text(self.dicomdir_text().into());
        window.set_save_can_rebuild_dicomdir(self.can_rebuild_dicomdir());
        window.set_save_rebuild_dicomdir(self.options.rebuild_dicomdir);
        window.set_save_uid_new(self.options.uids == UidChoice::NewSop);
        window.set_save_uid_note(self.uid_note().into());
        window.set_save_undo_note(self.undo_note().into());
        window.set_save_copies_mode(self.options.mode == SaveMode::Copies);
        window.set_save_output_folder(self.output_folder_text().into());
        window.set_save_layout_index(match self.options.layout {
            Layout::PatientStudySeries => 0,
            Layout::MirrorSource => 1,
        });
        window.set_save_clash_index(match self.options.clash {
            ClashPolicy::RenameNew => 0,
            ClashPolicy::Skip => 1,
            ClashPolicy::Overwrite => 2,
        });
        window.set_save_pattern(self.options.pattern.as_str().into());
        window.set_save_pattern_enabled(self.options.layout == Layout::PatientStudySeries);
        window.set_save_unedited_label(self.unedited_label().into());
        window.set_save_include_unedited(self.options.include_unedited);
        window.set_save_copies_note(self.copies_note().into());
        window.set_save_primary_text(self.primary_text().into());
        window.set_save_can_confirm(self.can_save());
        window.set_save_blocked(self.blocked_reason().into());
        window.set_save_error(self.error.as_str().into());
        window.set_save_change_log_text(WRITTEN_WITH_EVERY_SAVE.into());
        window.set_save_export_change_log(self.options.export_change_log);
        let dry = self.dry_run();
        let count = |n: Option<usize>| i32::try_from(n.unwrap_or(0)).unwrap_or(i32::MAX);
        window.set_save_dry_status(dry.as_ref().map_or("", |dry| dry.status).into());
        window.set_save_files_written(count(dry.as_ref().map(|dry| dry.files_written)));
        window.set_save_tags_changed(count(dry.as_ref().map(|dry| dry.tags_changed)));
        window.set_save_stale_count(count(dry.as_ref().map(|dry| dry.stale_dose)));
        let rows: Vec<DryRunRow> = dry
            .iter()
            .flat_map(|dry| &dry.rows)
            .map(|row| DryRunRow {
                file: row.file.as_str().into(),
                change: row.change.as_str().into(),
            })
            .collect();
        window.set_save_dry_rows(ModelRc::new(VecModel::from(rows)));
        let notes: Vec<SharedString> = dry
            .iter()
            .flat_map(|dry| &dry.stale_notes)
            .map(SharedString::from)
            .collect();
        window.set_save_stale_notes(ModelRc::new(VecModel::from(notes)));
        window.set_save_agent_note(
            dry.and_then(|dry| dry.agent_note)
                .unwrap_or_default()
                .into(),
        );
    }
}

/// The RTDOSEs a pending plan edit has flagged as no longer matching their
/// plan (5.7; [`sigiledit_model::stale_doses`]), which the dry run counts
/// and warns about, and the pending-changes view lists: one per dose, in
/// load order, however many of its plans were edited, each named by
/// [`dose_name`]. Worked out from the pending commands, so undo, redo,
/// discard and save change it. It never blocks a save.
pub fn stale_doses(workspace: &Workspace) -> Vec<StaleDose> {
    let mut doses: Vec<StaleDose> = Vec::new();
    for info in sigiledit_model::stale_doses(workspace) {
        if doses.iter().any(|dose| dose.dose == info.dose) {
            continue;
        }
        let Some(open) = workspace.get(info.dose) else {
            continue;
        };
        doses.push(StaleDose {
            dose: info.dose,
            name: dose_name(open),
        });
    }
    doses
}

/// An RTDOSE as the stale-dose note names it: its Dose Summation Type in
/// words, as the dose view and the reference graph name it (*Plan dose*),
/// or its file name without one.
pub fn dose_name(open: &OpenFile) -> String {
    dose_grid(&open.file)
        .summation
        .as_deref()
        .map_or_else(|| open.location.file_name(), summation_words)
}

/// The *Folder layout* at `index` in the dialog's list; the default for an
/// index out of range.
pub fn layout_at(index: i32) -> Layout {
    match index {
        1 => Layout::MirrorSource,
        _ => Layout::PatientStudySeries,
    }
}

/// The clash policy at `index` in *If a file exists*' list; the default for
/// an index out of range.
pub fn clash_at(index: i32) -> ClashPolicy {
    match index {
        1 => ClashPolicy::Skip,
        2 => ClashPolicy::Overwrite,
        _ => ClashPolicy::RenameNew,
    }
}

/// What is pending, for the title row: *3 edits · 267 tags · 90 files · 1
/// patient*. The patients are counted as *Pending changes* counts them.
pub fn summary(workspace: &Workspace) -> String {
    summary_of(workspace, None)
}

/// [`summary`], or with `only`, the files copies of the tree's selection
/// take (story 1044), of the edits to them: *1 edit · 1 tag · 1 of 3
/// edited files · 1 patient*. An edit counts when it changed any of them.
fn summary_of(workspace: &Workspace, only: Option<&std::collections::BTreeSet<FileId>>) -> String {
    let commands: Vec<&sigiledit_model::Command> = workspace
        .pending()
        .iter()
        .filter(|command| only.is_none_or(|only| command.files().iter().any(|f| only.contains(f))))
        .collect();
    let tags: usize = commands
        .iter()
        .map(|command| command.description.lines.len())
        .sum();
    let patients = commands
        .iter()
        .flat_map(|command| command.patients.iter())
        .filter(|key| key.is_patient())
        .collect::<std::collections::BTreeSet<&PatientKey>>()
        .len();
    let pending = workspace.pending_files();
    let files = match only {
        None => count_text(pending.len(), "file", "files"),
        Some(only) => format!(
            "{} of {}",
            pending.iter().filter(|id| only.contains(id)).count(),
            count_text(pending.len(), "edited file", "edited files")
        ),
    };
    // As [`crate::pending::totals`] counts them.
    format!(
        "{} · {} · {files} · {}",
        count_text(commands.len(), "edit", "edits"),
        count_text(tags, "tag", "tags"),
        count_text(patients, "patient", "patients")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{CommandKind, Edit, ElementPath, Source, StdFs};
    use sigiledit_save::StdSaveFs;
    use slint::Model as _;
    use std::time::{Duration, SystemTime};

    /// (0008,0080) Institution Name.
    const INSTITUTION_NAME: u32 = 0x0008_0080;

    fn opened(dir: &SessionDir) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        workspace
    }

    fn id(workspace: &Workspace, name: &str) -> FileId {
        workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == name)
            .unwrap()
            .id
    }

    fn set(workspace: &mut Workspace, names: &[&str], tag: u32, value: &str) {
        let edits = names
            .iter()
            .map(|name| Edit::set_value(id(workspace, name), ElementPath::top(tag), value))
            .collect();
        workspace
            .apply(CommandKind::SetValue, edits, Source::User)
            .unwrap();
    }

    // @req-9.1 @req-4.3 @unit: the dialog's texts, the undo note and the
    // primary button.
    #[test]
    fn the_dialog_states_what_will_be_overwritten() {
        let dir = SessionDir::new("save-state-texts");
        let mut workspace = opened(&dir);
        set(
            &mut workspace,
            &["ct-001.dcm", "ct-002.dcm", "rtplan-01.dcm"],
            INSTITUTION_NAME,
            "A",
        );
        set(&mut workspace, &["ct-001.dcm"], 0x0008_103E, "B");
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        assert_eq!(state.summary(), "2 edits · 4 tags · 3 files · 1 patient");
        assert_eq!(state.heading(), "Overwrite 3 files in 2 folders");
        assert_eq!(state.listing(), "CT (2) in ct; RTPLAN (1) in rt.");
        assert_eq!(state.primary_text(), "Overwrite 3 files");
        assert!(state.can_save());
        assert_eq!(state.blocked_reason(), "");
        assert_eq!(state.in_place_reason(), "");
        assert_eq!(state.changed_title(), "");
        assert_eq!(state.dicomdir_text(), "");
        assert_eq!(
            state.backup_folder_text(),
            dir.shown("patient/.sigiledit-backups/2026-12-07")
        );
        assert!(state.options().keep_backups);
        assert_eq!(
            UNDO_NOTE_IN_PLACE,
            "Saving clears the undo history and can\u{2019}t be undone. Originals go to the backup folder first."
        );

        state.set_keep_backups(false);
        state.set_backup_folder(dir.path("elsewhere"));
        state.replan(&workspace, &StdSaveFs);
        assert!(!state.options().keep_backups);
        assert_eq!(state.backup_folder_text(), dir.shown("elsewhere"));
        // Three files in place: backed up all the same (9.6).
        assert!(
            state
                .plan()
                .unwrap()
                .entries
                .iter()
                .all(|e| e.backup.is_some())
        );
    }

    /// A window, for the tests of what the dialog shows.
    fn window() -> AppWindow {
        crate::test_support::BACKEND_READY.with(|ready| {
            if !ready.replace(true) {
                i_slint_backend_testing::init_no_event_loop();
            }
        });
        AppWindow::new().unwrap()
    }

    // @req-9.6 @unit
    // Scenario: Backups cannot be turned off for multi-file in-place saves
    //   Given backups are turned off in settings
    //   When the user saves several files in place
    //   Then backups are still written and the dialog says why
    #[test]
    fn several_files_force_backups_on_and_the_dialog_says_why() {
        let dir = SessionDir::new("save-state-forced");
        let mut workspace = opened(&dir);
        set(
            &mut workspace,
            &["ct-001.dcm", "ct-002.dcm", "rtplan-01.dcm"],
            INSTITUTION_NAME,
            "A",
        );
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        state.set_keep_backups(false);
        state.replan(&workspace, &StdSaveFs);
        assert!(!state.options().keep_backups, "the choice is kept");
        assert!(state.backups_forced());
        assert!(state.keeps_backups());
        assert!(
            state
                .plan()
                .unwrap()
                .entries
                .iter()
                .all(|entry| entry.backup.is_some())
        );
        let window = window();
        state.sync(&window);
        assert!(window.get_save_keep_backups());
        assert!(window.get_save_backups_forced());
        assert_eq!(
            window.get_save_backups_forced_note(),
            "(always on when several files change)"
        );

        // One file follows the choice again.
        let mut one = opened(&dir);
        set(&mut one, &["ct-001.dcm"], INSTITUTION_NAME, "A");
        state.replan(&one, &StdSaveFs);
        assert!(!state.backups_forced());
        assert!(!state.keeps_backups());
        state.sync(&window);
        assert!(!window.get_save_keep_backups());
        assert!(!window.get_save_backups_forced());
    }

    // @req-9.6 @unit: the footer says the save is all or nothing.
    #[test]
    fn the_footer_says_the_save_is_all_or_nothing() {
        assert_eq!(
            ALL_OR_NOTHING_NOTE,
            "All files are written and verified first, then swapped in together. If anything fails, nothing on disk changes."
        );
        let dir = SessionDir::new("save-state-footer");
        let mut workspace = opened(&dir);
        set(&mut workspace, &["ct-001.dcm"], INSTITUTION_NAME, "A");
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        let window = window();
        state.sync(&window);
        assert_eq!(window.get_save_footer_note(), ALL_OR_NOTHING_NOTE);
        assert_eq!(window.get_save_blocked(), "");
    }

    // @req-9.1 @unit: a file changed on disk is named with when it
    // changed, and holds the save until it is settled.
    #[test]
    fn a_changed_file_is_named_and_holds_the_save() {
        let dir = SessionDir::new("save-state-changed");
        let mut workspace = opened(&dir);
        set(&mut workspace, &["ct-001.dcm"], INSTITUTION_NAME, "A");
        let path = dir.path("patient/ct/ct-001.dcm");
        let time = SystemTime::now() - Duration::from_secs(3600);
        // A temporary, so it is closed at the end of the statement, before
        // the save reads the file.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();

        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        assert_eq!(state.changed_title(), "1 file changed on disk");
        assert_eq!(
            state.changed_text(),
            format!(
                "since you opened it: ct-001.dcm (modified {} by another program).",
                crate::recovery::time_text(time)
            )
        );
        assert!(!state.can_save());
        assert_eq!(state.blocked_reason(), SETTLE_CHANGED);
        assert!(state.can_overwrite_anyway());
        assert_eq!(state.overwrite_reason(), "");
        assert_eq!(state.changed_files(), [id(&workspace, "ct-001.dcm")]);

        state.overwrite_anyway();
        state.replan(&workspace, &StdSaveFs);
        // Still named, now settled.
        assert_eq!(state.changed_title(), "1 file changed on disk");
        assert!(state.can_save());

        // A length change cannot be overwritten anyway.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(&[0, 0]);
        std::fs::write(&path, bytes).unwrap();
        state.replan(&workspace, &StdSaveFs);
        assert!(!state.can_overwrite_anyway());
        assert_eq!(
            state.overwrite_reason(),
            "ct-001.dcm changed length on disk, so its pixel data can't be kept from the version you opened. Reload it to re-apply your edits."
        );
        assert!(!state.can_save());

        // Reloaded, it is no longer changed; its dropped edits are listed.
        state.reloaded(ReloadReport {
            dropped: vec!["Set Institution Name · CT-Sim".to_owned()],
        });
        let report = workspace
            .reload_file(id(&workspace, "ct-001.dcm"), &StdFs)
            .unwrap();
        assert!(report.dropped.is_empty());
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(state.changed_title(), "");
        assert_eq!(state.dropped(), ["Set Institution Name · CT-Sim"]);
        assert!(state.can_save());

        state.refuse("Couldn't write it.".to_owned());
        assert_eq!(state.error(), "Couldn't write it.");
        state.set_keep_backups(true);
        assert_eq!(state.error(), "");
    }

    /// The session opened, with Institution Name set in `names`, and the
    /// dialog opened on it in *Write copies* mode with `remembered` as the
    /// output folder.
    fn copies(
        dir: &SessionDir,
        names: &[&str],
        remembered: Option<PathBuf>,
    ) -> (Workspace, SaveState) {
        let mut workspace = opened(dir);
        set(&mut workspace, names, INSTITUTION_NAME, "A");
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::Copies,
            remembered,
            Vec::new(),
        );
        (workspace, state)
    }

    // @req-9.3 @unit: *Write copies* shows its options, with the remembered
    // output folder, the unedited files counted and not copied, and names
    // the copies on the primary button.
    #[test]
    fn write_copies_shows_its_options_and_the_remembered_folder() {
        let dir = SessionDir::new("save-state-copies");
        let (_, state) = copies(
            &dir,
            &["ct-001.dcm", "ct-002.dcm", "rtplan-01.dcm"],
            Some(dir.path("out")),
        );
        assert_eq!(state.mode(), SaveMode::Copies);
        assert_eq!(state.output_folder_text(), dir.shown("out"));
        assert_eq!(state.unedited_label(), "Also copy the 7 unedited files");
        assert!(!state.options().include_unedited, "off by default");
        assert_eq!(state.primary_text(), "Write 3 copies");
        assert_eq!(state.undo_note(), UNDO_NOTE_COPIES);
        assert_eq!(
            UNDO_NOTE_COPIES,
            "Saving clears the undo history and can\u{2019}t be undone. In this mode the originals stay untouched."
        );
        assert_eq!(state.blocked_reason(), "");
        assert_eq!(state.copies_note(), "");
        assert!(state.can_save());

        let window = window();
        state.sync(&window);
        assert!(window.get_save_copies_mode());
        assert_eq!(window.get_save_output_folder(), dir.shown("out"));
        assert_eq!(window.get_save_layout_index(), 0);
        assert_eq!(window.get_save_clash_index(), 0);
        assert_eq!(window.get_save_pattern(), "{Modality}_{SOPInstanceUID}.dcm");
        assert!(window.get_save_pattern_enabled());
        assert_eq!(
            window.get_save_unedited_label(),
            "Also copy the 7 unedited files"
        );
        assert!(!window.get_save_include_unedited());
        assert_eq!(window.get_save_primary_text(), "Write 3 copies");
        assert_eq!(window.get_save_undo_note(), UNDO_NOTE_COPIES);
    }

    #[test]
    fn copies_without_a_folder_or_with_a_bad_pattern_cannot_be_written() {
        let dir = SessionDir::new("save-state-copies-blocked");
        let (workspace, mut state) = copies(&dir, &["ct-001.dcm"], None);
        assert_eq!(state.output_folder_text(), "");
        assert_eq!(state.blocked_reason(), "Choose an output folder.");
        assert!(!state.can_save());

        state.set_output_folder(dir.path("out"));
        state.set_pattern("{PixelData}.dcm");
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(
            state.blocked_reason(),
            "{PixelData} can't be used in a file name."
        );
        assert!(!state.can_save());
        let window = window();
        state.sync(&window);
        assert!(!window.get_save_can_confirm());
        assert_eq!(
            window.get_save_blocked(),
            "{PixelData} can't be used in a file name."
        );

        // *Mirror source* does not use the pattern.
        state.set_layout(layout_at(1));
        state.replan(&workspace, &StdSaveFs);
        assert!(state.can_save());
        state.sync(&window);
        assert!(!window.get_save_pattern_enabled());
        assert_eq!(window.get_save_layout_index(), 1);

        // The unedited files, when ticked.
        state.set_include_unedited(true);
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(state.primary_text(), "Write 10 copies");

        // Back in place.
        state.set_mode(SaveMode::InPlace);
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(state.primary_text(), "Overwrite 1 file");
        assert_eq!(state.undo_note(), UNDO_NOTE_IN_PLACE);
        assert!(state.can_save());
    }

    // @req-9.3 @unit: the copies to be skipped or renamed are said before
    // anything is written.
    #[test]
    fn the_copies_skipped_or_renamed_are_said_before_the_write() {
        let dir = SessionDir::new("save-state-copies-note");
        let (workspace, mut state) = copies(&dir, &["ct-001.dcm"], Some(dir.path("out")));
        state.set_layout(Layout::MirrorSource);
        // Mirrored at its path under the opened folder.
        std::fs::create_dir_all(dir.path("out/ct")).unwrap();
        std::fs::write(dir.path("out/ct/ct-001.dcm"), b"there").unwrap();
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(state.copies_note(), "1 copy gets a new name.");
        state.set_clash(clash_at(1));
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(
            state.copies_note(),
            "1 file will be skipped: its name is taken in the output folder."
        );
        assert_eq!(
            state.blocked_reason(),
            "Every file would be skipped: its name is taken in the output folder."
        );
        state.set_clash(clash_at(2));
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(state.copies_note(), "");
        assert_eq!(state.primary_text(), "Write 1 copy");
    }

    // @req-6.5 @unit: files opened from a zip open the dialog in *Write
    // copies*, *Save in place* unavailable with the reason.
    #[test]
    fn files_from_a_zip_open_in_write_copies() {
        let dir = SessionDir::empty("save-state-zip");
        let files =
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
        std::fs::write(dir.path("session.zip"), test_corpus::zip_of(&files)).unwrap();
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("session.zip")], &StdFs);
        set(&mut workspace, &["ct-001.dcm"], INSTITUTION_NAME, "A");
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        assert_eq!(state.mode(), SaveMode::Copies);
        assert_eq!(
            state.in_place_reason(),
            "Files opened from a zip can't be saved in place."
        );
        // It cannot be chosen.
        state.set_mode(SaveMode::InPlace);
        assert_eq!(state.mode(), SaveMode::Copies);
        assert_eq!(state.blocked_reason(), "Choose an output folder.");
        state.set_output_folder(dir.path("out"));
        state.replan(&workspace, &StdSaveFs);
        assert!(state.can_save());
    }

    /// Every file under `dir`, with its bytes and modification time.
    fn listing(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>, SystemTime)> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(listing(&path));
            } else {
                let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
                out.push((path.clone(), std::fs::read(&path).unwrap(), modified));
            }
        }
        out.sort();
        out
    }

    fn dry_rows(window: &AppWindow) -> Vec<(String, String)> {
        use slint::Model;
        window
            .get_save_dry_rows()
            .iter()
            .map(|row| (row.file.to_string(), row.change.to_string()))
            .collect()
    }

    fn pair(file: &str, change: &str) -> (String, String) {
        (file.to_owned(), change.to_owned())
    }

    // @req-9.4 @req-9.5 @unit: the dry run shows the counts, one row per
    // file and the change log last; it follows the options, and showing it
    // writes nothing.
    #[test]
    fn the_dry_run_shows_what_the_save_writes_and_follows_the_options() {
        let dir = SessionDir::new("save-state-dry-run");
        let before = listing(&dir.path(""));
        let mut workspace = opened(&dir);
        set(
            &mut workspace,
            &["ct-001.dcm", "ct-002.dcm", "rtplan-01.dcm"],
            INSTITUTION_NAME,
            "A",
        );
        set(&mut workspace, &["ct-001.dcm"], 0x0008_103E, "B");
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        let window = window();
        state.sync(&window);
        assert_eq!(window.get_save_dry_status(), "Up to date");
        assert_eq!(window.get_save_files_written(), 3);
        assert_eq!(window.get_save_tags_changed(), 4);
        assert_eq!(window.get_save_stale_count(), 0);
        assert_eq!(
            dry_rows(&window),
            [
                pair("ct-001.dcm", "Institution Name, Series Description"),
                pair("ct-002.dcm", "Institution Name"),
                pair("rtplan-01.dcm", "Institution Name"),
                pair("changelog.csv / .json", "4 rows"),
            ]
        );
        assert_eq!(
            window.get_save_change_log_text(),
            "A change log is written with every save."
        );
        assert!(window.get_save_export_change_log(), "ticked by default");
        assert_eq!(window.get_save_agent_note(), "");
        assert_eq!(window.get_save_stale_notes().row_count(), 0);

        // Unticked, the log is still written, and not exported.
        state.set_export_change_log(false);
        state.replan(&workspace, &StdSaveFs);
        state.sync(&window);
        assert!(!window.get_save_export_change_log());
        assert_eq!(
            dry_rows(&window).last(),
            Some(&pair("change log", "4 rows"))
        );

        // As copies, the copies, with the unedited ones when asked.
        state.set_mode(SaveMode::Copies);
        state.set_output_folder(dir.path("out"));
        state.set_include_unedited(true);
        state.replan(&workspace, &StdSaveFs);
        state.sync(&window);
        assert_eq!(window.get_save_files_written(), 10);
        assert!(
            dry_rows(&window)
                .iter()
                .any(|(_, change)| change == "unchanged copy")
        );
        assert_eq!(window.get_save_undo_note(), UNDO_NOTE_COPIES);

        assert_eq!(listing(&dir.path("")), before, "nothing written");
    }

    // @req-5.7 @unit: a stale dose is counted and noted, and does not hold
    // the save; an agent's edits are noted.
    #[test]
    fn a_stale_dose_and_agent_edits_are_noted() {
        let dir = SessionDir::with_files(
            "save-state-stale",
            test_corpus::mu_session(test_corpus::DEFAULT_SEED),
        );
        let mut workspace = opened(&dir);
        let plan = id(&workspace, "photon.dcm");
        let dose = id(&workspace, "photon-dose.dcm");
        // A tag edit of the plan flags nothing.
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    ElementPath::top(INSTITUTION_NAME),
                    "A",
                )],
                Source::Agent,
            )
            .unwrap();
        assert!(stale_doses(&workspace).is_empty());
        // Scaling its MU flags its dose, and only its dose.
        workspace
            .scale_mu(
                plan,
                0,
                sigiledit_model::ScaleMode::Factor(2.0),
                Source::User,
            )
            .unwrap();
        let stale = stale_doses(&workspace);
        assert_eq!(
            stale,
            [StaleDose {
                dose,
                name: "Plan dose".to_owned(),
            }]
        );
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            stale,
        );
        // It warns and never blocks the save.
        assert!(state.can_save());
        let window = window();
        state.sync(&window);
        assert_eq!(window.get_save_stale_count(), 1);
        assert_eq!(window.get_save_files_written(), 1);
        let notes: Vec<String> = slint::Model::iter(&window.get_save_stale_notes())
            .map(|note| note.to_string())
            .collect();
        assert_eq!(
            notes,
            ["RTDOSE “Plan dose” no longer matches the edited plan. It is not recalculated."]
        );
        assert_eq!(
            window.get_save_agent_note(),
            "Includes 1 agent edit, shown in pending changes."
        );
        // Still noted after an option changes.
        state.set_keep_backups(false);
        state.replan(&workspace, &StdSaveFs);
        state.sync(&window);
        assert_eq!(window.get_save_stale_count(), 1);
        // Undone, the flag is gone.
        workspace.undo().unwrap();
        assert!(stale_doses(&workspace).is_empty());
    }

    // @req-5.7 @unit: a dose flagged by two edits is one note; a dose with
    // no Dose Summation Type is named by its file.
    #[test]
    fn a_dose_is_noted_once_and_named_by_its_summation_type_or_file() {
        let dir = SessionDir::with_files(
            "save-state-stale-names",
            test_corpus::mu_session(test_corpus::DEFAULT_SEED),
        );
        let mut workspace = opened(&dir);
        let dose = id(&workspace, "photon-dose.dcm");
        let open = workspace.get(dose).unwrap();
        assert_eq!(dose_name(open), "Plan dose");
        workspace
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(dose, ElementPath::top(0x3004_000A))],
                Source::User,
            )
            .unwrap();
        assert_eq!(dose_name(workspace.get(dose).unwrap()), "photon-dose.dcm");
        let plan = id(&workspace, "photon.dcm");
        for _ in 0..2 {
            workspace
                .scale_mu(
                    plan,
                    0,
                    sigiledit_model::ScaleMode::Factor(1.5),
                    Source::User,
                )
                .unwrap();
        }
        assert_eq!(
            stale_doses(&workspace),
            [StaleDose {
                dose,
                name: "photon-dose.dcm".to_owned(),
            }]
        );
    }

    // @req-9.4 @unit: the dialog, its dry run beside the options, fits
    // the 1024 × 700 window in both themes, with the undo note in the dry
    // run column.
    #[test]
    fn the_dialog_fits_the_minimum_window_in_both_themes() {
        use crate::test_support::{find, open_session};
        use crate::ui::ThemeChoice;
        let dir = SessionDir::new("save-state-fit");
        let session = open_session(std::rc::Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let ct = id(&session.workspace(), "ct-001.dcm");
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(ct, ElementPath::top(INSTITUTION_NAME), "A")],
                Source::User,
            )
            .unwrap();
        let window = session.window();
        assert!(session.open_save_dialog());
        // New UIDs chosen, so the UIDs note shows too.
        window.invoke_save_uid_choice_toggled(true);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            let dialog = find(window, "Save changes");
            let (at, size) = (dialog.absolute_position(), dialog.size());
            assert!(at.x >= 0.0 && at.x + size.width <= 1024.0, "{theme:?}");
            assert!(at.y >= 0.0 && at.y + size.height <= 700.0, "{theme:?}");
            let dry = find(window, "Dry run");
            let options = find(window, "Save mode");
            assert!(
                dry.absolute_position().x >= options.absolute_position().x + options.size().width,
                "{theme:?}: the dry run is beside the options"
            );
            assert!(dry.absolute_position().x + dry.size().width <= 1024.0);
            for label in [
                "Dry run status",
                "files written",
                "tags changed",
                "stale dose",
                "Dry run files",
                "Undo note",
                "Change log",
                "Also export it as CSV and JSON",
                "UIDs",
                "Keep existing UIDs (default)",
                NEW_UIDS_LABEL,
                "UIDs note",
            ] {
                let element = find(window, label);
                assert!(element.size().width > 0.0, "{theme:?}: {label}");
                assert!(
                    element.absolute_position().x + element.size().width <= 1024.0,
                    "{theme:?}: {label}"
                );
            }
            let undo = find(window, "Undo note");
            assert!(undo.absolute_position().x >= dry.absolute_position().x);
            // The CT and the structure set that references it.
            assert_eq!(
                find(window, "files written").accessible_value().as_deref(),
                Some("2")
            );
            // The long label wraps inside the options column.
            let new = find(window, NEW_UIDS_LABEL);
            assert!(
                new.absolute_position().x + new.size().width
                    <= options.absolute_position().x + options.size().width + 0.5,
                "{theme:?}: the UIDs option stays in its column"
            );
        }
    }

    /// The second radio button of the *UIDs* group.
    const NEW_UIDS_LABEL: &str =
        "New SOP Instance UIDs for edited files, references in loaded files updated";

    /// The SOP Instance UID the dry run lists for the edited CT.
    fn new_uid_row(state: &SaveState) -> Option<String> {
        state.dry_run().and_then(|dry| {
            dry.rows.into_iter().find_map(|row| {
                (row.file == "ct-001.dcm")
                    .then(|| {
                        row.change
                            .strip_prefix("SOP Instance UID → ")
                            .map(str::to_owned)
                    })
                    .flatten()
            })
        })
    }

    // @req-6.2 @unit: *Keep existing UIDs* is chosen each time the dialog
    // opens; choosing new SOP Instance UIDs works the dry run out again with
    // the new UIDs, the same on every replan, the notes and the DICOMDIR
    // warning; the window shows the choice.
    #[test]
    fn keep_is_chosen_on_open_and_new_uids_change_the_dry_run() {
        let dir = SessionDir::new("save-state-uids");
        let mut workspace = opened(&dir);
        set(&mut workspace, &["ct-001.dcm"], INSTITUTION_NAME, "A");
        let before: Vec<_> = workspace.files().iter().map(|f| f.file.clone()).collect();
        let window = window();
        let mut state = SaveState::new();
        let open = |state: &mut SaveState| {
            state.open(
                &workspace,
                &StdSaveFs,
                "2026-12-08",
                SaveMode::InPlace,
                None,
                Vec::new(),
            );
        };
        open(&mut state);
        assert_eq!(state.uid_choice(), UidChoice::Keep);
        assert_eq!(state.uid_note(), "");
        assert_eq!(state.dicomdir_text(), "");
        assert_eq!(new_uid_row(&state), None);
        let keep = state.dry_run().unwrap();
        state.sync(&window);
        assert!(!window.get_save_uid_new());
        assert_eq!(window.get_save_uid_note(), "");

        state.set_uid_choice(UidChoice::NewSop);
        state.replan(&workspace, &StdSaveFs);
        let dry = state.dry_run().unwrap();
        assert_ne!(dry, keep);
        assert_eq!(dry.files_written, 2);
        assert_eq!(state.primary_text(), "Overwrite 2 files");
        let uid = new_uid_row(&state).expect("the new UID is listed");
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(new_uid_row(&state), Some(uid.clone()), "stable while open");
        assert_eq!(
            state.uid_note(),
            sigiledit_model::UNLOADED_FILES_NOTE.to_owned()
        );
        assert_eq!(
            state.dicomdir_text(),
            format!(
                "The new SOP Instance UIDs change a UID, so the open DICOMDIR will no longer match: {}.",
                dir.shown("patient/DICOMDIR")
            )
        );
        state.sync(&window);
        assert!(window.get_save_uid_new());
        assert_eq!(
            window.get_save_uid_note(),
            sigiledit_model::UNLOADED_FILES_NOTE
        );
        assert_eq!(window.get_save_files_written(), 2);

        // Back to Keep, the dry run is as it was.
        state.set_uid_choice(UidChoice::Keep);
        state.replan(&workspace, &StdSaveFs);
        assert_eq!(state.dry_run().unwrap(), keep);

        // Opened again: Keep, and new UIDs of its own when chosen.
        state.set_uid_choice(UidChoice::NewSop);
        open(&mut state);
        assert_eq!(state.uid_choice(), UidChoice::Keep);
        state.set_uid_choice(UidChoice::NewSop);
        state.replan(&workspace, &StdSaveFs);
        assert_ne!(new_uid_row(&state), Some(uid));
        // Nothing loaded changed.
        let after: Vec<_> = workspace.files().iter().map(|f| f.file.clone()).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn the_lists_indexes_are_the_options() {
        assert_eq!(layout_at(0), Layout::PatientStudySeries);
        assert_eq!(layout_at(1), Layout::MirrorSource);
        assert_eq!(layout_at(-1), Layout::PatientStudySeries);
        assert_eq!(clash_at(0), ClashPolicy::RenameNew);
        assert_eq!(clash_at(1), ClashPolicy::Skip);
        assert_eq!(clash_at(2), ClashPolicy::Overwrite);
        assert_eq!(clash_at(9), ClashPolicy::RenameNew);
    }

    // @req-9.1 @unit: the DICOMDIR warning names the open DICOMDIR.
    #[test]
    fn a_sop_instance_uid_edit_warns_about_the_dicomdir() {
        let dir = SessionDir::new("save-state-dicomdir");
        let mut workspace = opened(&dir);
        set(&mut workspace, &["ct-001.dcm"], 0x0008_0018, "2.25.42");
        let mut state = SaveState::new();
        state.open(
            &workspace,
            &StdSaveFs,
            "2026-12-07",
            SaveMode::InPlace,
            None,
            Vec::new(),
        );
        assert_eq!(
            state.dicomdir_text(),
            format!(
                "A pending edit changes a UID, so the open DICOMDIR will no longer match: {}.",
                dir.shown("patient/DICOMDIR")
            )
        );
        assert!(state.can_save());
    }

    // @req-6.5 @unit: a Study, Series or Frame of Reference UID edit warns
    // about the DICOMDIR too, and Rebuild DICOMDIR adds it to the save.
    #[test]
    fn any_own_uid_edit_warns_and_rebuild_dicomdir_adds_it() {
        for tag in [0x0020_000D, 0x0020_000E, 0x0020_0052, 0x0008_0018] {
            let dir = SessionDir::new(&format!("save-state-rebuild-{tag:08x}"));
            let mut workspace = opened(&dir);
            set(&mut workspace, &["ct-001.dcm"], tag, "2.25.42");
            let mut state = SaveState::new();
            state.open(
                &workspace,
                &StdSaveFs,
                "2026-12-07",
                SaveMode::InPlace,
                None,
                Vec::new(),
            );
            assert!(
                state
                    .dicomdir_text()
                    .contains(&dir.shown("patient/DICOMDIR"))
            );
            assert!(state.can_rebuild_dicomdir());
            assert!(!state.options().rebuild_dicomdir, "off by default");
            let files = state.plan().unwrap().file_count();
            state.set_rebuild_dicomdir(true);
            state.replan(&workspace, &StdSaveFs);
            assert_eq!(state.plan().unwrap().file_count(), files + 1);
            // Ticked, the warning says the DICOMDIR is rebuilt to match.
            assert_eq!(
                state.dicomdir_text(),
                format!(
                    "A pending edit changes a UID, so the open DICOMDIR will be rebuilt to match: {}.",
                    dir.shown("patient/DICOMDIR")
                )
            );
            assert_eq!(
                state.primary_text(),
                format!("Overwrite {} files", files + 1)
            );
        }
    }
}
