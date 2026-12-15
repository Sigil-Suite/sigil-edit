// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The open workspace: the window and the files open in it.
//!
//! Every way of opening files goes through one entry point,
//! [`Session::open_paths`]: File › Open File…, Open Folder… and Open
//! DICOMDIR… (through a [`Picker`]), paths on the command line, and files
//! dropped onto the window. It reads the paths by the rules of
//! [`sigiledit_model::open`], adds what opens to the workspace, shows the
//! workspace counts in the status bar, groups the files again in the
//! patient tree, and shows the Files skipped dialog when anything was
//! skipped. Nothing is written to disk.
//!
//! The tag table shows the file selected in the patient tree, filtered by
//! the *Search tags* field, and File › Private Dictionaries… loads a private
//! dictionary for the rest of the session, through the same [`Picker`]. A
//! click on a row opens its tag info card (3.8), and a click on one of the
//! card's links opens it through a [`LinkOpener`]: the user following a
//! link, never a request of the app's own.
//!
//! Edit › Find in All Files… shows Find in all files (3.7) in place of the
//! Workspace's rows and panels ([`crate::find_view`]). Its *Select in tree*
//! and a double-click on a file select files in the patient tree and show
//! a match in the tag table; its *Export CSV* writes the selected results
//! to a CSV file the user picks, and never a DICOM file.
//!
//! A Ctrl-click (Cmd-click on macOS) in the patient tree adds an instance to
//! the selection. View › Compare Files… shows Compare files (3.6) in the
//! same place ([`crate::compare_view`]), comparing the two instances
//! selected, or one instance before and after its pending edits; it only
//! reads them.
//!
//! Every change to an open file is a command of
//! [`sigiledit_model::commands`], applied through [`Session::apply`]: the
//! UI's entry point, and the in-process route an agent's tools take, so
//! both behave and undo alike (12.2). Edit › Undo and Edit › Redo
//! ([`Session::undo`], [`Session::redo`]) and *Discard* in pending changes
//! ([`Session::discard`]) change the workspace the same way. After each,
//! one refresh shows the result everywhere: the patient tree, regrouped and
//! with its pending dots; the tag table's *old → new* rows; Find in all
//! files and Compare files; the *Pending changes* section and its badge;
//! and the menus. Closing the window with pending changes asks Save…,
//! Discard or Cancel. None of them writes to disk.
//!
//! File › Save (Ctrl+S), *Review & save…* in pending changes and the close
//! prompt's *Save…* open the *Save changes* dialog (9.1, 4.3;
//! [`crate::save_dialog`]) while edits are pending. It shows what the save will overwrite, and a file changed on disk since it
//! was opened holds the save until the user picks *Reload and re-apply
//! edits* ([`Workspace::reload_file`]) or *Overwrite anyway*. Only its
//! primary button writes, through [`sigiledit_save::execute()`], as one
//! transaction (9.6): each file to a temporary file in its own folder, read
//! back and verified, then a backup of each original (on by default, and
//! always when several files are saved), then each swapped in, every step
//! recorded in the save journal beside the recovery file. Then each saved
//! file is read back ([`Workspace::reload_saved`]) and the history cleared
//! ([`Session::clear_history`]). A failed save changes no file, and keeps
//! the dialog open with the file, the step and the reason, and the edits
//! pending. *Cancel*, ✕ and Esc write nothing.
//!
//! File › Write Copies… (Ctrl+Shift+S) opens the same dialog in *Write
//! copies* mode (9.3), which it also opens in when *Save in place* is
//! unavailable, as for files opened from a zip. Its *Output folder* starts
//! as the one copies were last written to, remembered in the settings. The
//! copies are written through a temporary folder beside the output folder
//! and moved in, and a failure leaves the output folder as it was; no
//! original is written. Then the pending edits and the history are dropped
//! ([`Session::discard`]), so every view shows the files as they are on
//! disk, and any copies skipped under *Skip* are reported in *Copies
//! written*.
//!
//! Files are opened from and saved to the session's [`Disk`]: the disk on
//! the desktop, the folders picked in the browser in the web build, where
//! the pickers answer once the user has picked ([`Picker::pick_files_then`])
//! and a save, once written, is made lasting by [`Disk::persist`] before
//! the dialog closes; when that fails, nothing of the save is kept and the
//! dialog says why, as for any failed save.
//!
//! Edit › Edit Value (Enter), or a double-click on a Value cell, edits the
//! selected row's value in place (4.1, 8.4; [`crate::value_editor`]): Enter
//! stages it as one command that sets that one element, Esc or *Cancel*
//! ends it, and a value that cannot be stored stays in the field with its
//! reason. *Write invalid value anyway…* asks first, then stages it as
//! typed, recording the override. Edit › Delete Element (Del), and the row's
//! context menu, delete the selected element as one command. All go through
//! [`Session::apply`]'s route, so each is one pending change of one element.
//!
//! A value the file's character set cannot hold (8.5) is blocked with no
//! override, and offers *Switch file to UTF-8 (ISO_IR 192)…*, as does Edit ›
//! Switch File to UTF-8…. After a confirmation naming the file and its
//! character set, [`Session::switch_to_utf8`] re-encodes the file's text
//! values and sets (0008,0005) as one command. The value being edited stays
//! in its field, checked again in UTF-8, so Enter can stage it. When the
//! switch is refused, an error names why and nothing changes.
//!
//! Edit › Add Element… (Ins) opens the *Add element* panel (4.7;
//! [`crate::add_element`]) on the place the selection is: the item it is in,
//! at any depth, or the top level. What it adds, a standard element or a
//! private one with its creator's reservation, is one command
//! ([`Workspace::add_element`], [`Workspace::add_private_element`]). The new
//! element is shown selected, its Value cell open for editing when it has a
//! text form, so the value typed is checked and staged as any value edit;
//! Esc leaves it empty. A refused add keeps the panel open with the reason,
//! and nothing changes.
//!
//! Edit › Add Missing Attributes… opens the *Add missing attributes* panel
//! (4.7; [`crate::add_missing`]) on the same place, listing the Type 1 and
//! Type 2 attributes its modules require and the file lacks there
//! ([`Workspace::missing_attributes`]). It is disabled while the file's SOP
//! class has no IOD in the bundled standard. The ticked rows are added, each
//! empty or with its value, as one command ([`Workspace::add_missing`]); the
//! selection stays on its row and no value edit starts. A refused add keeps
//! the panel open with the reason, and nothing changes.
//!
//! The info card of a tag with a compliance warning whose fix is clear
//! (13.2) offers the Fix ([`sigiledit_model::fix_for`]): pressed, it adds
//! the fix to pending changes as one command ([`sigiledit_model::apply_fix`])
//! and the checks run again, so the warning goes while the fix is pending
//! and comes back on undo. Where more than one open file raises the same
//! warning, *Fix all of this kind* asks first, naming how many elements it
//! changes in how many files and patients, then applies the fix in each of
//! them as one command ([`sigiledit_model::apply_fix_all`]). A fix that no
//! longer applies says why, and nothing changes.
//!
//! Edit › Add Item (Ctrl+Shift+Ins), Remove Item (Ctrl+Shift+Del), Move Item
//! Up (Alt+Up) and Move Item Down (Alt+Down) act on the selected sequence or
//! item (4.2; [`sigiledit_model::items`]), each as one command; the item
//! added or moved is shown selected, and after a removal its sequence is.
//! Edit › Copy (Ctrl+C) copies the selected element, sequence or item into
//! the app's own clipboard, never the system's; Edit › Paste (Ctrl+V)
//! pastes it at the selection, in this file or another open one, as one
//! command ([`sigiledit_model::paste`]), and shows the pasted row selected.
//! A paste between files not known to be one patient asks first, naming
//! both (2.5): only *Paste anyway* pastes. A paste the target cannot take
//! shows its reason in an error, and nothing changes.
//!
//! Committing an edit of a file's own SOP Instance, Series Instance, Study
//! Instance or Frame of Reference UID opens *Edit a UID* (6.4;
//! [`crate::edit_uid`]) in place of staging it, the value's editor kept in
//! the tag table: *Stage edit* stages the UID edit alone, or with *Also
//! update references* ticked, with every reference to the old UID in the
//! other loaded files as one command ([`Workspace::follow_uid`]); *Cancel*
//! leaves the value being edited in place.
//!
//! Regenerate UIDs (6.1, 6.5; [`crate::regenerate_uids`]) opens from Tools ›
//! Regenerate UIDs… on the series or files selected in the patient tree, or
//! from a patient, study or series row's context menu on that set. *Add to
//! pending changes* stages the regeneration and every reference update as
//! one command ([`Workspace::regenerate_uids`]); *Dry run* shows the save's
//! dry run of it applied to a copy of the workspace, staging nothing; *Add a
//! folder first…* opens a folder, keeping the dialog open and working it
//! out again once the files are added. Tools › Rebuild DICOMDIR… opens
//! *Save changes* in place with *Rebuild DICOMDIR* ticked.
//!
//! Bulk edit (4.4, 3.7; [`crate::bulk_edit`]) sets one value in every file
//! of a scope as one command ([`Workspace::bulk_edit`]): Edit › Bulk Edit
//! Selection… opens it on the files or series selected in the patient
//! tree, or in Find in all files on the selected results, as *Edit N
//! selected values…* does; the patient tree's context menu opens it on a
//! series, study or patient. Edit › Find and Replace… (Ctrl+H; 4.5,
//! [`crate::find_replace`]) replaces text in values across every open
//! file as one command ([`Workspace::find_replace`]), only after a preview
//! has said how many values in how many files will change. Values that
//! cannot be stored are left unchanged in both, and counted. Cancelling
//! either dialog changes nothing.
//!
//! Tools › Merge Patients…, Split Patient… and Move Files to Patient… (2.4;
//! [`crate::patient_commands`]) change which patient files belong to, each
//! as one command ([`Workspace::merge_patients`],
//! [`Workspace::split_patient`], [`Workspace::move_to_patient`]) after a
//! preview of every element that changes. Merge is enabled while two
//! patients or more are open; Split while the files or series selected in
//! the patient tree are all of one patient, never the *(no Patient ID)*
//! group; Move also needs another open patient. Once applied, the tree
//! regroups at once and the change is pending; one undo restores the
//! grouping. A refused command keeps the dialog open with the reason, and
//! cancelling changes nothing.
//!
//! With a [`RecoveryStore`] ([`Session::enable_recovery`]; the desktop app
//! has one, tests and the web build none), the pending commands are
//! autosaved to the recovery file (9.7; [`crate::recovery`]) within
//! [`AUTOSAVE_DELAY`] of a change, and the file is deleted as soon as
//! nothing is pending: after *Discard*, the quit prompt's *Discard*, a save
//! ([`Session::clear_history`]) or undoing every edit. At launch,
//! [`Session::recover_at_launch`] first finishes or rolls back a save the
//! save journal shows was interrupted ([`sigiledit_save::recover()`]), and
//! reports it in *Interrupted save*; a finished save deletes the recovery
//! file, as its edits are saved. Then, or once that dialog's OK is
//! pressed, [`Session::offer_recovery`] shows *Recover unsaved edits* when
//! a recovery file was left behind: *Restore edits* reopens the files and
//! puts the edits back as pending changes, listing any it could not;
//! *Discard* deletes the file. That file is the only one written before a
//! save, and never a DICOM file. A session uses the store only once it has
//! claimed it ([`RecoveryStore::claim`]): a second copy of SigilEdit started
//! while the first runs neither offers nor autosaves, and leaves the first
//! copy's file alone.
//!
//! View › Reference Graph shows the reference graph (5.4;
//! [`crate::reference_graph`]) as a tab in the tag panel's place, rebuilt
//! after every change to the files while it is open; a click on a box
//! selects its object in the patient tree. Tools › Check References… lists
//! the objects with broken references (6.3; [`crate::check_references`]).
//! Neither changes a file.
//!
//! View › Compliance (Ctrl+4) shows the Compliance view (13.3;
//! [`crate::compliance_view`]) in the same place as Find in all files: the
//! latest compliance results of the files of its scope, one row per rule
//! per file, made again whenever new results arrive. *Re-check* and Tools ›
//! Check Compliance… (F7) check every file again from the start. A row's
//! *Go to tag* reveals its attribute in the Tags view, and its Fix works as
//! the info card's. *Export report…* writes the report as HTML and CSV to a
//! folder the user picks, two new files and nothing else, leaving out
//! patient identifiers unless the user unticks it.

use std::cell::{Cell, Ref, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};

use sigiledit_model::paste::PastePlace;
use sigiledit_model::tags::ItemShift;
use sigiledit_model::text::{charset_of, group_thousands};
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::validate::charset_label;
use sigiledit_model::{
    AddTarget, ApplyError, Change, CheckOptions, Clipboard, Command, CommandKind, ComplianceCache,
    CrossPatient, Edit, FileId, FileSource, Finding, ItemDirection, ItemError, LoadBatch, Location,
    NodePath, OpenReport, OpenSkipReason, Part, PastePlan, Profile, ReferenceIndex, Results,
    Selection, Skipped, Source, StructureEditError, SwitchError, Workspace, WorkspaceCounts,
    dose_grid, open, referenced_plans, rt, structures, tags,
};
use sigiledit_save::{ChangeLog, JournalSpec, SaveMode, UidChoice};

use crate::add_element::{AddElementState, AddRequest};
use crate::add_missing::AddMissingState;
use crate::arc_edit::{ArcEditState, CHOICES};
use crate::bulk_edit::BulkEditState;
use crate::check_references::CheckReferencesState;
use crate::compare_view::CompareState;
use crate::compliance_view::{self, ComplianceViewState};
use crate::deid_values::DeidValuesStore;
use crate::deidentify::{DeidentifyState, current_patient};

/// What a *De-identify* run ended with.
type DeidRunResult = Result<crate::deid_run::RunOutcome, crate::deid_run::RunError>;
use crate::disk::Disk;
use crate::dose_view::DoseViewState;
use crate::edit_uid::{EditUidState, followed_kind};
use crate::find_replace::ReplaceState;
use crate::find_view::{self, FindState};
use crate::graphics::GraphicsState;
use crate::inspector_view::view_for;
use crate::links::LinkOpener;
use crate::patient_commands::{IdentityField, PatientDialogState, PatientRequest};
use crate::patient_tree::TreeState;
use crate::pending::PendingState;
use crate::plan_view::{self, PlanViewState};
use crate::recolor_structure::RecolorStructureState;
use crate::recovery::{self, RecoveryClaim, RecoveryStore, Stored};
use crate::reference_graph::{self, ReferenceGraphState};
use crate::regenerate_uids::RegenerateState;
use crate::rename_structure::RenameStructureState;
use crate::save_dialog::{self, SaveState};
use crate::scale_mu::ScaleMuState;
use crate::settings::SharedSettings;
use crate::shift_isocenter::ShiftIsocenterState;
use crate::skipped;
use crate::structure_view::StructureViewState;
use crate::tag_card::ui_card;
use crate::tag_table::TagTableState;
use crate::ui::{AppWindow, InspectorView, MainView, SkippedRow};
use crate::value_editor::{EnterOutcome, ValueEditor};

/// The status bar's left text while files are read.
pub const OPENING: &str = "Opening…";

/// How long after a change to pending changes the recovery file is written
/// (9.7). Changes made meanwhile do not put it off, so a file is written
/// within this time of any change.
pub const AUTOSAVE_DELAY: Duration = Duration::from_secs(2);

/// How long a card stays on screen after a click on a row below it, so the
/// second click of a double-click lands on the same row (Bug 709): Slint's
/// default double-click interval, which is also Windows' default.
pub const CARD_CLOSE_DELAY: Duration = Duration::from_millis(500);

/// Asks the user what to open. Each method returns the paths picked, or
/// none when the user cancels.
pub trait Picker {
    /// File › Open File…: one or more files, zip archives included.
    fn pick_files(&self) -> Vec<PathBuf>;
    /// File › Open Folder…: one folder.
    fn pick_folder(&self) -> Vec<PathBuf>;
    /// File › Open DICOMDIR…: one DICOMDIR file.
    fn pick_dicomdir(&self) -> Vec<PathBuf>;
    /// File › Private Dictionaries…: one private dictionary, a CSV file.
    fn pick_private_dictionary(&self) -> Vec<PathBuf>;
    /// Find in all files' *Export CSV*: where to save the CSV file, or
    /// `None` when the user cancels.
    fn pick_csv_save(&self) -> Option<PathBuf>;
    /// The *Save changes* dialog's *Choose…*: the folder backups go in, or
    /// `None` when the user cancels or there is no folder dialog.
    fn pick_backup_folder(&self) -> Option<PathBuf> {
        None
    }
    /// *Write copies*' *Choose…*: the output folder, or `None` when the
    /// user cancels or there is no folder dialog.
    fn pick_output_folder(&self) -> Option<PathBuf> {
        None
    }
    /// File › Export Change Log…: the folder the last save's change log is
    /// exported to, or `None` when the user cancels or there is no folder
    /// dialog.
    fn pick_change_log_folder(&self) -> Option<PathBuf> {
        None
    }
    /// The Compliance view's *Export report…*: the folder the report is
    /// written to, or `None` when the user cancels or there is no folder
    /// dialog.
    fn pick_report_folder(&self) -> Option<PathBuf> {
        None
    }
    /// *Add folder…* in Tools › Agent Access (MCP)… and the agent consent
    /// prompt, and the panel's output folder *Choose…*: a folder agents may
    /// use (12.10), or `None` when the user cancels or there is no folder
    /// dialog. Desktop only.
    fn pick_agent_folder(&self) -> Option<PathBuf> {
        None
    }
    /// [`Picker::pick_files`], for a picker that answers later, as the
    /// browser's does: `done` is called with the paths picked, at once or
    /// once the user has picked, or with why nothing could be opened.
    fn pick_files_then(&self, done: Picked) {
        done(Ok(self.pick_files()));
    }
    /// [`Picker::pick_folder`], answered through `done`: see
    /// [`Picker::pick_files_then`].
    fn pick_folder_then(&self, done: Picked) {
        done(Ok(self.pick_folder()));
    }
    /// [`Picker::pick_dicomdir`], answered through `done`: see
    /// [`Picker::pick_files_then`].
    fn pick_dicomdir_then(&self, done: Picked) {
        done(Ok(self.pick_dicomdir()));
    }
    /// [`Picker::pick_output_folder`], answered through `done`: see
    /// [`Picker::pick_files_then`].
    fn pick_output_folder_then(&self, done: FolderPicked) {
        done(Ok(self.pick_output_folder()));
    }
    /// [`Picker::pick_backup_folder`], answered through `done`: see
    /// [`Picker::pick_files_then`].
    fn pick_backup_folder_then(&self, done: FolderPicked) {
        done(Ok(self.pick_backup_folder()));
    }
}

/// Called with the paths a picker picked, none when the user cancelled, or
/// with why nothing could be opened.
pub type Picked = Box<dyn FnOnce(Result<Vec<PathBuf>, String>)>;

/// Called with the folder a picker picked, `None` when the user cancelled,
/// or with why it could not be used.
pub type FolderPicked = Box<dyn FnOnce(Result<Option<PathBuf>, String>)>;

/// The operating system's file dialogs, shown on the UI thread. There is
/// no file-type filter for DICOM files, which often have no extension; a
/// private dictionary is a CSV file.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct RfdPicker;

#[cfg(not(target_arch = "wasm32"))]
impl Picker for RfdPicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Open File")
            .pick_files()
            .unwrap_or_default()
    }

    fn pick_folder(&self) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Open Folder")
            .pick_folder()
            .into_iter()
            .collect()
    }

    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Open DICOMDIR")
            .pick_file()
            .into_iter()
            .collect()
    }

    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Private Dictionaries")
            .add_filter("Private dictionary (CSV)", &["csv"])
            .pick_file()
            .into_iter()
            .collect()
    }

    fn pick_csv_save(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Export CSV")
            .add_filter("CSV", &["csv"])
            .set_file_name(crate::find_view::CSV_FILE_NAME)
            .save_file()
    }

    fn pick_backup_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Backup Folder")
            .pick_folder()
    }

    fn pick_output_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Output Folder")
            .pick_folder()
    }

    fn pick_change_log_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Export Change Log")
            .pick_folder()
    }

    fn pick_report_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Export Compliance Report")
            .pick_folder()
    }

    fn pick_agent_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Agent Folder")
            .pick_folder()
    }
}

/// A picker that picks nothing, where there are no file dialogs.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoPicker;

impl Picker for NoPicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_folder(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_csv_save(&self) -> Option<PathBuf> {
        None
    }

    fn pick_report_folder(&self) -> Option<PathBuf> {
        None
    }
}

/// Where files are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loader {
    /// On a thread of its own, so the window stays responsive; the result
    /// is added to the workspace on the UI thread. Needs a running event
    /// loop.
    Background,
    /// On the UI thread, before [`Session::open_paths`] returns: for tests,
    /// and the web build, which has no threads.
    Inline,
}

impl Default for Loader {
    /// [`Loader::Background`] on the desktop, [`Loader::Inline`] on the web.
    fn default() -> Self {
        if cfg!(target_arch = "wasm32") {
            Loader::Inline
        } else {
            Loader::Background
        }
    }
}

/// How a session asks what to open, and where it reads and saves files.
#[derive(Clone)]
pub struct Opener {
    /// Asks the user what to open.
    pub picker: Rc<dyn Picker>,
    /// Where files are read.
    pub loader: Loader,
    /// Opens the tag info card's links, when the user clicks one.
    pub links: Rc<dyn LinkOpener>,
    /// Where the files the picker picks are opened from and saved to.
    pub disk: Rc<dyn Disk>,
}

impl Default for Opener {
    /// The system's file dialogs, browser and disk on the desktop, read in
    /// the background; on the web, the browser's pickers and the folders
    /// picked in it, read inline, and new tabs for the IFU and the About
    /// box's links (the tag info card shows none there).
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let (picker, links, disk): (Rc<dyn Picker>, Rc<dyn LinkOpener>, Rc<dyn Disk>) = (
            Rc::new(RfdPicker),
            Rc::new(crate::links::SystemBrowser),
            Rc::new(crate::disk::StdDisk),
        );
        #[cfg(target_arch = "wasm32")]
        let (picker, links, disk): (Rc<dyn Picker>, Rc<dyn LinkOpener>, Rc<dyn Disk>) = {
            let files = crate::web::WebFiles::new();
            (
                Rc::new(crate::web::WebPicker(files.clone())),
                Rc::new(crate::web::NewTab),
                Rc::new(files),
            )
        };
        Opener {
            picker,
            loader: Loader::default(),
            links,
            disk,
        }
    }
}

/// What the Graphics tab's overlays were last read from: the chosen
/// series, the workspace's revision and file count then, and its RT
/// objects then. A file of a later revision was changed since.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GraphicsSeen {
    key: sigiledit_model::tree::SeriesKey,
    revision: u64,
    files: usize,
    rt: BTreeSet<FileId>,
}

/// The part of a session the window's callbacks share. It holds the window
/// only weakly, so the window's callbacks can hold it without a cycle.
struct Inner {
    window: slint::Weak<AppWindow>,
    workspace: RefCell<Workspace>,
    /// The patient tree of the workspace.
    tree: RefCell<TreeState>,
    /// The tag table, showing the file selected in the tree.
    tags: RefCell<TagTableState>,
    /// Find in all files.
    find: RefCell<FindState>,
    /// Compare files.
    compare: RefCell<CompareState>,
    /// The Compliance view.
    compliance_view: RefCell<ComplianceViewState>,
    /// The Graphics tab and its renderer, shared with the renderer's
    /// answer in the web build.
    graphics: Rc<RefCell<GraphicsState>>,
    /// What the Graphics tab's overlays were last read from, so an edit to
    /// another file reads nothing again; `None` until they are read, and
    /// while the tab is closed.
    graphics_seen: RefCell<Option<GraphicsSeen>>,
    /// The *Pending changes* section.
    pending: RefCell<PendingState>,
    /// The structure set view, above pending changes.
    structure_view: RefCell<StructureViewState>,
    /// The plan view, above pending changes.
    plan_view: RefCell<PlanViewState>,
    /// The number of the plan view's last scroll request.
    plan_scrolls: Cell<i32>,
    /// Set while the Graphics tab's selection is shown in the tag tree, so
    /// the tag tree's selection is not read back into it meanwhile.
    graphics_revealing: Cell<bool>,
    /// The dose view, above pending changes.
    dose_view: RefCell<DoseViewState>,
    /// The reference graph, while its tab is open.
    reference_graph: RefCell<ReferenceGraphState>,
    /// The *Check references* dialog.
    check_references: RefCell<CheckReferencesState>,
    /// The *Add element* panel.
    adding: RefCell<AddElementState>,
    /// The *Add missing attributes* panel.
    missing: RefCell<AddMissingState>,
    /// The *Bulk edit* dialog.
    bulk: RefCell<BulkEditState>,
    /// The *Edit a UID* dialog.
    edit_uid: RefCell<EditUidState>,
    /// The *Scale MU* dialog.
    scale_mu: RefCell<ScaleMuState>,
    /// The *Shift isocenter* dialog.
    shift_isocenter: RefCell<ShiftIsocenterState>,
    /// The *Rename structure* dialog.
    rename_structure: RefCell<RenameStructureState>,
    /// The *Change color* dialog.
    recolor_structure: RefCell<RecolorStructureState>,
    /// The arc dialog.
    arc_edit: RefCell<ArcEditState>,
    /// The *Regenerate UIDs* dialog.
    regenerate: RefCell<RegenerateState>,
    /// The *De-identify* dialog.
    deidentify: RefCell<DeidentifyState>,
    /// The cancel flag of the *De-identify* run writing, when one is.
    deid_cancel: RefCell<Option<Arc<AtomicBool>>>,
    /// The thread of the *De-identify* run writing on the desktop, when
    /// one is, so closing the window can wait for it to clean up.
    deid_thread: RefCell<Option<std::thread::JoinHandle<()>>>,
    /// A *De-identify* run's result, from its thread, until shown.
    deid_arrived: Arc<Mutex<Option<DeidRunResult>>>,
    /// The *Find and replace* dialog.
    replace: RefCell<ReplaceState>,
    /// The *Merge patients*, *Split patient* and *Move files to patient*
    /// dialog.
    patient_dialog: RefCell<PatientDialogState>,
    /// The app's own clipboard: what Edit › Copy copied last.
    clipboard: RefCell<Option<Clipboard>>,
    /// The paste the cross-patient warning asks about, while it shows.
    waiting_paste: RefCell<Option<PastePlan>>,
    /// The warning "Fix all of this kind" asks about, with its file, while
    /// the confirmation shows.
    waiting_fix_all: RefCell<Option<(FileId, Finding)>>,
    /// The *Save changes* dialog.
    save: RefCell<SaveState>,
    /// Whether the window closes once the save under way is done: the
    /// close prompt's *Save…*. When [`Inner::closing`] holds files, they
    /// are closed instead, and the window stays.
    closing_after_save: std::cell::Cell<bool>,
    /// The files File › Close Patient or the tree's *Close* is closing,
    /// while the close prompt asks about their pending changes (story
    /// 1046); `None` while the prompt, if shown, is for quitting.
    closing: RefCell<Option<Vec<FileId>>>,
    /// The app's settings, which remember the output folder of copies.
    settings: SharedSettings,
    /// Opens the info card's links.
    links: Rc<dyn LinkOpener>,
    /// Where files are opened from and saved to.
    disk: Rc<dyn Disk>,
    /// Whether a finished save is being made lasting
    /// ([`Disk::persist`]): the save waits for it.
    persisting: Cell<bool>,
    loader: Loader,
    /// Batches read in the background, waiting for the UI thread.
    arrived: Arc<Mutex<Vec<LoadBatch>>>,
    /// Background reads not yet added.
    reading: std::cell::Cell<usize>,
    /// The recovery file of pending edits.
    recovery: RefCell<RecoveryState>,
    /// The compliance checks (13.0, 13.1): the IHE-RO profiles selected,
    /// the latest results, and the check under way.
    compliance: RefCell<ComplianceState>,
    /// The app's data folder, where every save's change log is kept (9.5);
    /// `None` keeps none, as in tests and the web build.
    change_logs: RefCell<Option<PathBuf>>,
    /// Closes a card left on screen by a click on a row below it, after
    /// [`CARD_CLOSE_DELAY`] ([`TagTableState::settle_card`]).
    card_timer: slint::Timer,
    /// Agent access (12.1), once connected; the web build has none.
    #[cfg(not(target_arch = "wasm32"))]
    agent: RefCell<Option<Rc<crate::agent::AgentAccess>>>,
    /// Where the answer goes to the agent whose save the user approved,
    /// while that save runs (12.7).
    #[cfg(not(target_arch = "wasm32"))]
    agent_save_reply: RefCell<Option<std::sync::mpsc::Sender<crate::agent::view::SaveAnswer>>>,
    /// Window › Job History (12.9); the web build has none.
    #[cfg(not(target_arch = "wasm32"))]
    job_history: RefCell<crate::job_history::JobHistoryState>,
    /// The session's own `Inner`, for the autosave and card timers, which
    /// must not keep it alive.
    this: Weak<Inner>,
}

/// The recovery file (9.7): where it is, the autosave timer, and the file
/// read at launch while *Recover unsaved edits* offers it.
#[derive(Default)]
struct RecoveryState {
    /// Where the file is; `None` writes nothing.
    store: Option<RecoveryStore>,
    /// This session's claim on `store`, held while it runs, so that no
    /// other running copy uses the same file meanwhile.
    claim: Option<RecoveryClaim>,
    /// Runs the autosave [`AUTOSAVE_DELAY`] after a change.
    timer: slint::Timer,
    /// The file the dialog offers, while it shows. Nothing is autosaved
    /// meanwhile, so it is not overwritten before the user decides.
    offered: Option<Stored>,
}

/// A check's results and the cache for the next, sent from the thread
/// that checked.
type Checked = (Results, ComplianceCache);

/// The compliance checks of the open files (13.0, 13.1), run after every
/// change to the workspace and to the IHE-RO profiles selected: on a thread
/// of their own over a snapshot with [`Loader::Background`], so opening
/// files never waits for them, or on the spot with [`Loader::Inline`]. One
/// check runs at a time; a change while it runs asks for one more when it
/// is done.
#[derive(Default)]
struct ComplianceState {
    /// What to check besides the DICOM rules: the profiles selected in
    /// Tools › Compliance Profiles, kept in the settings.
    options: CheckOptions,
    /// The latest results, of the revision and options they name.
    results: Option<Rc<Results>>,
    /// Each file's results at its revision, for the next check.
    cache: ComplianceCache,
    /// Whether a check is under way on its thread.
    running: bool,
    /// Whether the workspace changed while it ran.
    dirty: bool,
    /// What the thread checked, waiting for the UI thread.
    arrived: Arc<Mutex<Option<Checked>>>,
}

/// Closes the *Add element* and *Add missing attributes* panels, as their
/// *Cancel* does: what opens a dialog over them, so that only one overlay
/// shows and handles Enter and Esc.
fn close_add_panels(window: &AppWindow) {
    window.set_add_open(false);
    window.set_add_missing_open(false);
}

/// Closes the *Rename structure* and *Change color* dialogs: what opens
/// another dialog, so that only one shows.
fn close_structure_dialogs(window: &AppWindow) {
    window.set_rename_structure_open(false);
    window.set_recolor_structure_open(false);
}

/// Gives the structure set view's footer (5.5) its state for the selected
/// structure.
fn sync_structure_footer(window: &AppWindow, view: &StructureViewState) {
    let footer = view.footer();
    window.set_structure_rename_enabled(footer.rename_enabled);
    window.set_structure_color_enabled(footer.color_enabled);
    window.set_structure_color_tooltip(footer.color_tooltip.into());
}

/// The workspace window and the files open in it.
pub struct Session {
    window: AppWindow,
    inner: Rc<Inner>,
}

impl Drop for Session {
    /// Gives up the recovery file: the window's callbacks may keep the
    /// session's state alive, but not its claim, so a later session on the
    /// same store can use it.
    fn drop(&mut self) {
        let mut state = self.inner.recovery.borrow_mut();
        state.store = None;
        state.claim = None;
    }
}

impl Session {
    /// Connects opening files to `window`: the File › Open commands
    /// through `opener`'s picker, files dropped onto the window, and the
    /// Files skipped dialog. Files are read from and saved to `opener`'s
    /// disk. `settings` remember the output folder copies were last
    /// written to.
    pub(crate) fn new(window: AppWindow, opener: Opener, settings: SharedSettings) -> Self {
        let options = CheckOptions::with_profiles(settings.get().profiles());
        let inner = Rc::new_cyclic(|this| Inner {
            window: window.as_weak(),
            workspace: RefCell::new(Workspace::new()),
            tree: RefCell::new(TreeState::new()),
            tags: RefCell::new(TagTableState::new()),
            find: RefCell::new(FindState::new()),
            compare: RefCell::new(CompareState::new()),
            compliance_view: RefCell::new(ComplianceViewState::new()),
            graphics: Rc::new(RefCell::new(GraphicsState::new())),
            graphics_seen: RefCell::new(None),
            pending: RefCell::new(PendingState::new()),
            structure_view: RefCell::new(StructureViewState::new()),
            plan_view: RefCell::new(PlanViewState::new()),
            plan_scrolls: Cell::new(0),
            graphics_revealing: Cell::new(false),
            dose_view: RefCell::new(DoseViewState::new()),
            reference_graph: RefCell::new(ReferenceGraphState::new()),
            check_references: RefCell::new(CheckReferencesState::new()),
            adding: RefCell::new(AddElementState::new()),
            missing: RefCell::new(AddMissingState::new()),
            bulk: RefCell::new(BulkEditState::new()),
            edit_uid: RefCell::new(EditUidState::new()),
            scale_mu: RefCell::new(ScaleMuState::new()),
            shift_isocenter: RefCell::new(ShiftIsocenterState::new()),
            rename_structure: RefCell::new(RenameStructureState::new()),
            recolor_structure: RefCell::new(RecolorStructureState::new()),
            arc_edit: RefCell::new(ArcEditState::new()),
            regenerate: RefCell::new(RegenerateState::new()),
            deidentify: RefCell::new(DeidentifyState::new()),
            deid_cancel: RefCell::new(None),
            deid_thread: RefCell::new(None),
            deid_arrived: Arc::default(),
            replace: RefCell::new(ReplaceState::new()),
            patient_dialog: RefCell::new(PatientDialogState::new()),
            clipboard: RefCell::new(None),
            waiting_paste: RefCell::new(None),
            waiting_fix_all: RefCell::new(None),
            save: RefCell::new(SaveState::new()),
            closing_after_save: std::cell::Cell::new(false),
            closing: RefCell::new(None),
            settings,
            links: opener.links,
            disk: opener.disk,
            persisting: Cell::new(false),
            loader: opener.loader,
            arrived: Arc::default(),
            reading: std::cell::Cell::new(0),
            recovery: RefCell::default(),
            compliance: RefCell::new(ComplianceState {
                options,
                ..ComplianceState::default()
            }),
            change_logs: RefCell::new(None),
            card_timer: slint::Timer::default(),
            #[cfg(not(target_arch = "wasm32"))]
            agent: RefCell::default(),
            #[cfg(not(target_arch = "wasm32"))]
            agent_save_reply: RefCell::default(),
            #[cfg(not(target_arch = "wasm32"))]
            job_history: RefCell::default(),
            this: this.clone(),
        });
        let session = Session { window, inner };
        session.connect(opener.picker);
        session
    }

    fn connect(&self, picker: Rc<dyn Picker>) {
        let window = &self.window;

        #[cfg(not(target_arch = "wasm32"))]
        {
            let agent = crate::agent::AgentAccess::connect(
                window,
                self.inner.settings.clone(),
                picker.clone(),
            );
            *self.inner.agent.borrow_mut() = Some(agent.clone());
            // The read tools (12.3) read what the session publishes, and
            // files an agent opens are added as the user's are. The edit
            // tools (12.4) run the UI's own operations here, and a save an
            // agent asks for runs the app's one save once approved (12.7).
            let publish = self.inner.this.clone();
            let open = self.inner.this.clone();
            let edit = self.inner.this.clone();
            let ask_save = self.inner.this.clone();
            let save = self.inner.this.clone();
            let review = self.inner.this.clone();
            let pending_paths = self.inner.this.clone();
            let dry_run = self.inner.this.clone();
            let deid = self.inner.this.clone();
            agent.connect_session(
                crate::agent::SessionHooks {
                    publish: Box::new(move || {
                        if let Some(inner) = publish.upgrade() {
                            inner.publish_to_agents();
                        }
                    }),
                    edit: Box::new(move |tool, op| match edit.upgrade() {
                        Some(inner) => inner.agent_edit(tool, op),
                        None => Err("SigilEdit is closing.".to_owned()),
                    }),
                    ask_save: Box::new(move || match ask_save.upgrade() {
                        Some(inner) => inner.agent_ask_save(),
                        None => Err("SigilEdit is closing.".to_owned()),
                    }),
                    save: Box::new(move |mode, folder, reply| {
                        if let Some(inner) = save.upgrade() {
                            inner.agent_save(mode, folder, reply);
                        }
                    }),
                    review: Box::new(move || {
                        if let Some(inner) = review.upgrade() {
                            inner.agent_review();
                        }
                    }),
                    pending_paths: Box::new(move || {
                        pending_paths
                            .upgrade()
                            .map(|inner| inner.pending_paths())
                            .unwrap_or_default()
                    }),
                    dry_run: Box::new(move |spec| match dry_run.upgrade() {
                        Some(inner) => inner.agent_dry_run(spec),
                        None => Err("SigilEdit is closing.".to_owned()),
                    }),
                    deid: Box::new(move |spec, output| match deid.upgrade() {
                        Some(inner) => inner.agent_deid(spec, output),
                        None => Err("SigilEdit is closing.".to_owned()),
                    }),
                    open: Box::new(move |batch| {
                        let inner = open.upgrade();
                        let window = inner.as_ref().and_then(|inner| inner.window.upgrade());
                        match (inner, window) {
                            (Some(inner), Some(window)) => inner.apply(&window, batch),
                            _ => OpenReport {
                                opened: 0,
                                found: 0,
                                skipped: Vec::new(),
                                root: PathBuf::new(),
                            },
                        }
                    }),
                },
                self.inner.disk.files(),
            );

            // Window › Job History (12.9): the runs recorded in the data
            // folder, read each time it opens.
            let inner = self.inner.clone();
            window.on_job_history_requested(move || inner.open_job_history());
            let inner = self.inner.clone();
            window.on_job_report_clicked(move |index| inner.open_job_report(index));
        }

        let inner = self.inner.clone();
        window.on_batches_arrived(move || inner.take_arrived());
        let inner = self.inner.clone();
        window.on_compliance_arrived(move || inner.compliance_arrived());
        let inner = self.inner.clone();
        window.on_choose_profile(move |id, on| inner.choose_profile(&id, on));
        self.inner.sync_profile_ticks();

        // A small confirmation's glow stays still while the system asks for
        // reduced motion (story 1046).
        window
            .global::<crate::ui::Motion>()
            .set_reduced(crate::reduced_motion::reduced());

        // The patient tree: one model for the window's life, refilled.
        crate::patient_tree::set_texts(window);
        window.set_tree_rows(self.inner.tree.borrow().model());
        let inner = self.inner.clone();
        window.on_tree_row_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.tree.borrow_mut().click(index);
                inner.show_selected();
            }
        });
        let inner = self.inner.clone();
        window.on_tree_row_ctrl_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.tree.borrow_mut().ctrl_click(index);
                inner.show_selected();
            }
        });
        let inner = self.inner.clone();
        window.on_tree_row_shift_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.tree.borrow_mut().shift_click(index);
                inner.show_selected();
            }
        });
        // A row's context menu (story 1044): a row outside the selection is
        // selected first, before the menu shows; De-identify… and Check
        // compliance… then act on the selection, through the window's own
        // callbacks.
        let inner = self.inner.clone();
        window.on_tree_context_opened(move |index| {
            if let Ok(index) = usize::try_from(index) {
                let changed = inner.tree.borrow_mut().context_open(index);
                if changed {
                    inner.show_selected();
                }
            }
        });
        // Close closes the topmost patients, studies and series selected
        // (story 1046), as File › Close Patient does. Compare… opens Compare
        // files on the two files the selection covers (story 1047); the
        // menu enables it only then.
        let inner = self.inner.clone();
        window.on_tree_close(move |_| inner.close_selection());
        let inner = self.inner.clone();
        window.on_close_patient_requested(move || inner.close_selection());
        let inner = self.inner.clone();
        window.on_tree_compare(move |_| inner.compare_selected_pair());
        window.set_tree_compare_available(true);
        window.set_can_show_in_folder(crate::links::CAN_SHOW_IN_FOLDER);
        let inner = self.inner.clone();
        window.on_tree_show_in_folder(move |index| {
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            let file = inner.tree.borrow().first_file_at(index);
            let location = file.and_then(|file| {
                inner
                    .workspace
                    .borrow()
                    .get(file)
                    .map(|open| open.location.clone())
            });
            if crate::links::CAN_SHOW_IN_FOLDER
                && let Some(location) = location
            {
                inner
                    .links
                    .show_in_folder(&crate::links::on_disk(&location));
            }
        });
        let inner = self.inner.clone();
        window.on_tree_caret_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.tree.borrow_mut().toggle(index);
            }
        });

        // The tag table: one model for the window's life, refilled.
        window.set_tag_rows(self.inner.tags.borrow().model());
        let inner = self.inner.clone();
        window.on_tag_caret_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                let workspace = inner.workspace.borrow();
                inner.tags.borrow_mut().toggle(&workspace, index);
                inner.sync_tag_notice();
            }
        });
        let inner = self.inner.clone();
        window.on_tag_row_clicked(move |index| {
            if let (Ok(index), Some(window)) = (usize::try_from(index), inner.window.upgrade()) {
                let workspace = inner.workspace.borrow();
                let auto_open = window.get_auto_open_info();
                inner.tags.borrow_mut().click(&workspace, index, auto_open);
                inner.sync_tag_notice();
                inner.schedule_card_close();
            }
        });
        let inner = self.inner.clone();
        window.on_tag_row_double_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                let workspace = inner.workspace.borrow();
                inner.tags.borrow_mut().open_card(&workspace, index);
                inner.sync_tag_notice();
            }
        });
        // Help › Instructions for Use and the About box's links (story
        // 1052): this build's IFU, and the Sigil Factory site.
        let inner = self.inner.clone();
        window.on_ifu_requested(move || crate::ifu::open(inner.links.as_ref()));
        let inner = self.inner.clone();
        window.on_factory_site_requested(move || inner.links.open(crate::ifu::FACTORY_URL));
        // Only a link of the card on screen opens: the URL is never taken
        // from the window as it is.
        window.set_can_open_links(crate::links::CAN_OPEN_LINKS);
        let inner = self.inner.clone();
        window.on_open_link(move |url| {
            let known = inner
                .tags
                .borrow()
                .card()
                .is_some_and(|card| card.urls().iter().any(|known| known == url.as_str()));
            if known {
                inner.links.open(&url);
            }
        });
        let inner = self.inner.clone();
        window.on_expand_all_sequences(move || {
            let workspace = inner.workspace.borrow();
            inner.tags.borrow_mut().expand_all(&workspace);
            inner.sync_tag_notice();
        });
        let inner = self.inner.clone();
        window.on_collapse_all_sequences(move || {
            let workspace = inner.workspace.borrow();
            inner.tags.borrow_mut().collapse_all(&workspace);
            inner.sync_tag_notice();
        });
        let inner = self.inner.clone();
        window.on_tag_filter_edited(move |text| {
            let changed = inner
                .tags
                .borrow_mut()
                .set_filter(&inner.workspace.borrow(), &text);
            inner.sync_tag_notice();
            if changed && let Some(window) = inner.window.upgrade() {
                window.invoke_scroll_tag_table_to_top();
            }
        });

        // The structure set view: one model for the window's life, refilled.
        // A click on a row selects its structure in the tag tree.
        window.set_structure_rows(self.inner.structure_view.borrow().model());
        let inner = self.inner.clone();
        window.on_structure_row_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.select_structure(index);
            }
        });

        // The plan view: one model of rows and one of summary fields for the
        // window's life, refilled. A click on a row selects its beam or
        // control point in the tag tree; a click on its caret opens or closes
        // it.
        window.set_plan_rows(self.inner.plan_view.borrow().model());
        window.set_plan_fields(self.inner.plan_view.borrow().fields());
        let inner = self.inner.clone();
        window.on_plan_row_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.select_plan_row(index);
            }
        });
        let inner = self.inner.clone();
        window.on_plan_row_toggled(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.plan_view.borrow_mut().toggle(index);
                inner.sync_plan_angle();
            }
        });
        // Its angles (5.5, 5.9): a click edits one in place, or opens the
        // arc dialog; Enter adds the edit, Esc gives it up.
        let inner = self.inner.clone();
        window.on_plan_angle_clicked(move |index, field| {
            if let (Ok(index), Some(angle)) =
                (usize::try_from(index), plan_view::field_angle(field))
            {
                inner.click_plan_angle(index, angle);
            }
        });
        let inner = self.inner.clone();
        window.on_plan_angle_committed(move |text| inner.commit_plan_angle(&text));
        let inner = self.inner.clone();
        window.on_plan_angle_cancelled(move || {
            inner.plan_view.borrow_mut().end_edit();
            inner.sync_plan_angle();
        });

        // The dose view: one model of fields, and one of the stale-dose
        // banner's lines, for the window's life, refilled. It has no
        // callbacks: nothing in it can be clicked.
        window.set_dose_fields(self.inner.dose_view.borrow().model());
        window.set_dose_banner(self.inner.dose_view.borrow().banner_model());

        self.connect_references();
        self.connect_find(picker.clone());
        self.connect_compare();
        self.connect_compliance(picker.clone());
        self.connect_graphics();
        self.connect_beams_eye();
        self.connect_edits();
        self.connect_value_editing();
        self.connect_adding();
        self.connect_add_missing();
        self.connect_fixes();
        self.connect_bulk_edit();
        self.connect_scale_mu();
        self.connect_shift_isocenter();
        self.connect_structure_edits();
        self.connect_arc_edit();
        self.connect_edit_uid();
        self.connect_find_replace();
        self.connect_patient_commands();
        self.connect_items_and_paste();
        self.connect_recovery();
        self.connect_save(picker.clone());
        self.connect_regenerate_uids(picker.clone());
        self.connect_deidentify(picker.clone());

        // Each command asks its picker, then opens what was picked: at
        // once on the desktop, once the user has picked in the browser.
        let command = |pick: fn(&dyn Picker, Picked)| {
            let inner = Rc::downgrade(&self.inner);
            let picker = picker.clone();
            move || {
                let inner = inner.clone();
                pick(
                    &*picker,
                    Box::new(move |picked| {
                        let Some(inner) = inner.upgrade() else {
                            return;
                        };
                        match picked {
                            Ok(paths) => inner.open_paths(paths),
                            Err(reason) => inner.show_error(NOT_OPENED, reason),
                        }
                    }),
                )
            }
        };
        window.on_open_file(command(|picker, done| picker.pick_files_then(done)));
        window.on_open_folder(command(|picker, done| picker.pick_folder_then(done)));
        window.on_open_dicomdir(command(|picker, done| picker.pick_dicomdir_then(done)));
        let inner = self.inner.clone();
        let dictionaries = picker.clone();
        window.on_load_private_dictionary(move || {
            if let Some(path) = dictionaries.pick_private_dictionary().into_iter().next() {
                inner.load_private_dictionary(&path);
            }
        });

        #[cfg(not(target_arch = "wasm32"))]
        {
            let inner = self.inner.clone();
            crate::drop::connect(window, move |paths| inner.open_paths(paths));
        }
    }

    /// Connects the reference graph's tab and its boxes, and Tools › Check
    /// References…: one model each for the window's life, refilled.
    fn connect_references(&self) {
        let window = &self.window;
        {
            let graph = self.inner.reference_graph.borrow();
            window.set_graph_sections(graph.sections());
            window.set_graph_groups(graph.groups());
            window.set_graph_nodes(graph.nodes());
            window.set_graph_arrows(graph.arrows());
        }
        window.set_graph_missing_border(
            reference_graph::dashed_border(
                reference_graph::NODE_WIDTH,
                reference_graph::NODE_HEIGHT,
            )
            .into(),
        );
        window.set_check_rows(self.inner.check_references.borrow().model());
        let inner = self.inner.clone();
        window.on_show_reference_graph(move || inner.show_reference_graph());
        let inner = self.inner.clone();
        window.on_graph_node_clicked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.graph_node_clicked(index);
            }
        });
        let inner = self.inner.clone();
        window.on_check_references_requested(move || inner.check_references());
    }

    /// Connects Find in all files: opening and leaving it, searching, the
    /// pills, options, grouping and filters, the rows, and its actions.
    fn connect_find(&self, picker: Rc<dyn Picker>) {
        let window = &self.window;
        window.set_find_rows(self.inner.find.borrow().rows_model());
        window.set_find_filters(self.inner.find.borrow().filters_model());
        self.inner.sync_find();

        let inner = self.inner.clone();
        window.on_open_find(move || {
            if let Some(window) = inner.window.upgrade() {
                window.set_main_view(MainView::Find);
                inner.sync_find();
                window.invoke_focus_find_search();
            }
        });
        let inner = self.inner.clone();
        window.on_find_back(move || {
            if let Some(window) = inner.window.upgrade() {
                window.set_main_view(MainView::Tags);
            }
        });
        let inner = self.inner.clone();
        window.on_find_search(move |text| {
            {
                let workspace = inner.workspace.borrow();
                let tree = inner.tree.borrow();
                inner
                    .find
                    .borrow_mut()
                    .search(&workspace, tree.tree(), &*workspace, &text);
            }
            inner.sync_find();
        });
        let inner = self.inner.clone();
        window.on_find_toggle_option(move |option| {
            {
                let workspace = inner.workspace.borrow();
                let tree = inner.tree.borrow();
                inner
                    .find
                    .borrow_mut()
                    .toggle_option(option, &workspace, tree.tree(), &*workspace);
            }
            inner.sync_find();
        });
        let inner = self.inner.clone();
        window.on_find_choose_group_by(move |by| {
            inner
                .find
                .borrow_mut()
                .set_group_by(find_view::group_by(by));
            inner.sync_find();
        });
        let inner = self.inner.clone();
        window.on_find_filter_toggled(move |group, index| {
            if let (Ok(group), Ok(index)) = (usize::try_from(group), usize::try_from(index)) {
                inner.find.borrow_mut().toggle_filter(group, index);
                inner.sync_find();
            }
        });
        let inner = self.inner.clone();
        window.on_find_clear_filters(move || {
            inner.find.borrow_mut().clear_filters();
            inner.sync_find();
        });
        let inner = self.inner.clone();
        window.on_find_row_checked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.find.borrow_mut().check(index);
                inner.sync_find();
            }
        });
        let inner = self.inner.clone();
        window.on_find_row_caret(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.find.borrow_mut().caret(index);
                inner.sync_find();
            }
        });
        let inner = self.inner.clone();
        window.on_find_row_double_clicked(move |index| {
            let target = usize::try_from(index)
                .ok()
                .and_then(|index| inner.find.borrow().target(index));
            if let Some((file, path)) = target {
                inner.reveal(BTreeSet::from([file]), file, &path);
            }
        });
        let inner = self.inner.clone();
        window.on_find_select_in_tree(move || {
            let targets = inner.find.borrow().select_targets();
            if let Some((files, (file, path))) = targets {
                inner.reveal(files, file, &path);
            }
        });
        let inner = self.inner.clone();
        window.on_find_export_csv(move || {
            if cfg!(target_arch = "wasm32") || !inner.find.borrow().can_act() {
                return;
            }
            if let Some(path) = picker.pick_csv_save() {
                inner.export_csv(&path);
            }
        });
    }

    /// Connects Compare files: opening it on the files selected in the
    /// tree, leaving it, and *Differences only*.
    fn connect_compare(&self) {
        let window = &self.window;
        window.set_compare_rows(self.inner.compare.borrow().rows_model());
        self.inner.sync_compare();

        let inner = self.inner.clone();
        window.on_open_compare(move || inner.open_compare());
        let inner = self.inner.clone();
        window.on_compare_back(move || {
            if let Some(window) = inner.window.upgrade() {
                window.set_main_view(MainView::Tags);
            }
        });
        let inner = self.inner.clone();
        window.on_compare_toggle_differences_only(move || {
            inner.compare.borrow_mut().toggle_differences_only();
            inner.sync_compare();
        });
    }

    /// Connects the Graphics tab (1.16, 1.18; [`crate::graphics`]): View ›
    /// Graphics and the Layers panel's image series select.
    fn connect_graphics(&self) {
        let window = &self.window;
        window.set_graphics_series(self.inner.graphics.borrow().labels_model());
        window.set_graphics_structures(self.inner.graphics.borrow().structure_rows_model());
        window.set_graphics_dose_levels(self.inner.graphics.borrow().dose_rows_model());
        window.set_graphics_linked_rows(self.inner.graphics.borrow().linked_rows_model());
        window.set_graphics_beams(self.inner.graphics.borrow().beam_rows_model());
        let inner = self.inner.clone();
        window.on_graphics_linked_edit(move |index, text| {
            if let Ok(index) = usize::try_from(index) {
                inner.edit_linked_tag(index, &text);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_open_in_tags(move || inner.open_linked_in_tags());
        let inner = self.inner.clone();
        window.on_open_graphics(move || {
            if let Some(window) = inner.window.upgrade() {
                // The overlays were not read while the tab was closed.
                inner.sync_graphics_series_and(true);
                // The series the select shows is the one loaded (bug 1032).
                inner.choose_shown_graphics_series();
                crate::graphics::open(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_choose_series(move |index| {
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            let request = inner.graphics.borrow_mut().choose(index);
            inner.refresh_graphics_overlays();
            if let Some(request) = request {
                inner.load_graphics_pixels(request);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_pixels_arrived(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::take_arrived(&inner.graphics, &window);
            }
        });
        self.connect_graphics_views();
    }

    /// Connects the 2D viewports' raw input, keys, toolbars, slice slider,
    /// NM selectors, Stack select and *Move crosshair here* to the native
    /// view, and the shortcut card (SE-69, SE-69b, SE-70;
    /// [`crate::graphics::view_input`], [`crate::graphics::view_key`]).
    fn connect_graphics_views(&self) {
        use crate::graphics::{pointer_input, view_input, wheel_input};
        use sigiledit_model::graphics::input::{Action, Modifiers, RawInput};
        use sigiledit_model::graphics::keymap::KeyCommand;
        use sigiledit_model::graphics::view::Point;

        let window = &self.window;
        let view_of = |view: i32| usize::try_from(view).ok();
        let inner = self.inner.clone();
        window.on_graphics_view_pointer(
            move |view, kind, button, x, y, shift, control, alt, meta, touch| {
                let modifiers = Modifiers {
                    shift,
                    control,
                    alt,
                    meta,
                };
                if let (Some(window), Some(view), Some(input)) = (
                    inner.window.upgrade(),
                    view_of(view),
                    pointer_input(kind, button, x, y, modifiers, touch),
                ) {
                    view_input(&inner.graphics, &window, view, input);
                    if inner.graphics.borrow_mut().take_clicked() {
                        inner.graphics_selection_clicked();
                    }
                }
            },
        );
        let inner = self.inner.clone();
        window.on_graphics_view_scrolled(move |view, x, y, dx, dy, shift, control, meta| {
            let modifiers = Modifiers {
                shift,
                control,
                alt: false,
                meta,
            };
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                view_input(
                    &inner.graphics,
                    &window,
                    view,
                    wheel_input(x, y, dx, dy, modifiers),
                );
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_double_clicked(move |view, x, y| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                let at = Point::new(x, y);
                view_input(&inner.graphics, &window, view, RawInput::DoubleClick { at });
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_pinched(move |view, x, y, factor| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                let at = Point::new(x, y);
                view_input(
                    &inner.graphics,
                    &window,
                    view,
                    RawInput::Pinch { at, factor },
                );
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_left(move |view| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                view_input(&inner.graphics, &window, view, RawInput::Leave);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_key(move |view, text, shift, control, alt, meta| {
            let modifiers = Modifiers {
                shift,
                control,
                alt,
                meta,
            };
            match (inner.window.upgrade(), view_of(view)) {
                (Some(window), Some(view)) => {
                    crate::graphics::view_key(&inner.graphics, &window, view, &text, modifiers)
                }
                _ => false,
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_focused(move |view| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                crate::graphics::view_focused(&inner.graphics, &window, view);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_tool(move |view| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                crate::graphics::view_command(
                    &inner.graphics,
                    &window,
                    view,
                    KeyCommand::ToggleWindowLevelTool,
                );
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_zoom(move |view, steps| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                crate::graphics::view_zoom(&inner.graphics, &window, view, steps);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_fit(move |view| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                crate::graphics::view_command(
                    &inner.graphics,
                    &window,
                    view,
                    KeyCommand::Action(Action::Fit),
                );
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_help(move |_view, touch| {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::view_help(&inner.graphics, &window, touch);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_shortcuts_select(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::shortcuts_select(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_shortcuts_close(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::shortcuts_close(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_slice_moved(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::go_to_slice(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_nm_choose(move |selector, index| {
            if let (Some(window), Ok(selector), Ok(index)) = (
                inner.window.upgrade(),
                usize::try_from(selector),
                usize::try_from(index),
            ) {
                crate::graphics::nm_choose(&inner.graphics, &window, selector, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_choose_stack(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::choose_stack(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_view_crosshair(move |view, x, y| {
            if let (Some(window), Some(view)) = (inner.window.upgrade(), view_of(view)) {
                crate::graphics::move_crosshair_here(&inner.graphics, &window, view, x, y);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_choose_window(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::choose_window(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_native_resized(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::native_resized(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_beams_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::toggle_beams(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_beam_toggled(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::toggle_beam(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_beam_chosen(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::choose_beam(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_control_point_step(move |next| {
            inner.step_control_point(next);
        });
        let inner = self.inner.clone();
        window.on_graphics_oblique_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::toggle_oblique(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_snap_to_beam(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::snap_to_beam(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_tilt_set(move |axis, text| {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::set_tilt_field(&inner.graphics, &window, axis == 0, &text);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_oblique_slice_moved(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::oblique_slice_moved(&inner.graphics, &window, index);
            }
        });
        self.connect_graphics_3d();
        let inner = self.inner.clone();
        window.on_graphics_structure_toggled(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::toggle_structure(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_structure_style(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::toggle_structure_style(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_structure_clicked(move |index, shift, ctrl| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::click_structure(&inner.graphics, &window, index, shift, ctrl);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_structures_show_all(move |visible| {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::show_all_structures(&inner.graphics, &window, visible);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_unit(move |percent| {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::choose_dose_unit(&inner.graphics, &window, percent);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_isodose_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::toggle_isodose(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_wash_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::toggle_wash(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_level_toggled(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                crate::graphics::toggle_dose_level(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_edit_levels(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::edit_dose_levels(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_apply_levels(move |text| {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::apply_dose_levels(&inner.graphics, &window, &text);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_dose_cancel_levels(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::cancel_dose_levels(&inner.graphics, &window);
            }
        });
    }

    /// Connects the 3D view and the Layers panel's 3D choices (SE-76;
    /// [`crate::graphics::three_d`]): its raw input, keys, toolbar and menu,
    /// ? button, *Surfaces*, *3D surface level*, *Beams & isocenter* and
    /// *Field outlines*.
    fn connect_graphics_3d(&self) {
        use crate::graphics::three_d;
        use crate::graphics::{pointer_input, wheel_input};
        use sigiledit_model::graphics::input::{Modifiers, RawInput};
        use sigiledit_model::graphics::view::Point;

        let window = &self.window;
        let inner = self.inner.clone();
        window.on_graphics_three_d_pointer(
            move |kind, button, x, y, shift, control, alt, meta, touch| {
                let modifiers = Modifiers {
                    shift,
                    control,
                    alt,
                    meta,
                };
                if let (Some(window), Some(input)) = (
                    inner.window.upgrade(),
                    pointer_input(kind, button, x, y, modifiers, touch),
                ) {
                    three_d::three_d_input(&inner.graphics, &window, input);
                }
            },
        );
        let inner = self.inner.clone();
        window.on_graphics_three_d_scrolled(move |x, y, dx, dy, shift, control, meta| {
            let modifiers = Modifiers {
                shift,
                control,
                alt: false,
                meta,
            };
            if let Some(window) = inner.window.upgrade() {
                three_d::three_d_input(
                    &inner.graphics,
                    &window,
                    wheel_input(x, y, dx, dy, modifiers),
                );
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_three_d_double_clicked(move |x, y| {
            if let Some(window) = inner.window.upgrade() {
                let at = Point::new(x, y);
                three_d::three_d_input(&inner.graphics, &window, RawInput::DoubleClick { at });
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_three_d_pinched(move |x, y, factor| {
            if let Some(window) = inner.window.upgrade() {
                let at = Point::new(x, y);
                three_d::three_d_input(&inner.graphics, &window, RawInput::Pinch { at, factor });
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_three_d_left(move || {
            if let Some(window) = inner.window.upgrade() {
                three_d::three_d_input(&inner.graphics, &window, RawInput::Leave);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_three_d_key(move |text, shift, control, alt, meta| {
            let modifiers = Modifiers {
                shift,
                control,
                alt,
                meta,
            };
            inner.window.upgrade().is_some_and(|window| {
                three_d::three_d_key(&inner.graphics, &window, &text, modifiers)
            })
        });
        let inner = self.inner.clone();
        window.on_graphics_three_d_command(move |command| {
            if let Some(window) = inner.window.upgrade() {
                three_d::three_d_command(&inner.graphics, &window, command);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_three_d_help(move |touch| {
            if let Some(window) = inner.window.upgrade() {
                three_d::three_d_help(&inner.graphics, &window, touch);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_surfaces_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                three_d::toggle_surfaces(&inner.graphics, &window);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_surface_level(move |index| {
            if let (Some(window), Ok(index)) = (inner.window.upgrade(), usize::try_from(index)) {
                three_d::choose_surface_level(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_plan_beams_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                three_d::toggle_plan_layer(&inner.graphics, &window, false);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_plan_outlines_toggled(move || {
            if let Some(window) = inner.window.upgrade() {
                three_d::toggle_plan_layer(&inner.graphics, &window, true);
            }
        });
    }

    /// Connects the beam's-eye view (11.12, SE-78; [`crate::graphics::bev`]):
    /// View › Beam's-Eye View (Ctrl+3) and its view tabs, its beam
    /// selector, step buttons, slider and tag-tree link, its DRR's controls
    /// (SE-79; [`crate::graphics::drr`]), and the entry
    /// points that open it on a beam: the tag table's row context menu, the
    /// RTPLAN view's *BEV* buttons and the 3D view's Plan section.
    fn connect_beams_eye(&self) {
        use crate::graphics::{bev, drr, three_d};

        let window = &self.window;
        let inner = self.inner.clone();
        window.on_open_beams_eye(move || inner.open_beams_eye());
        let inner = self.inner.clone();
        window.on_bev_choose_beam(move |index| {
            let (Ok(index), Some(window)) = (usize::try_from(index), inner.window.upgrade()) else {
                return;
            };
            if bev::choose_beam(&inner.graphics, &window, index) {
                inner.reveal_beam_row();
            }
        });
        let inner = self.inner.clone();
        window.on_bev_step(move |next| inner.step_control_point(next));
        let inner = self.inner.clone();
        window.on_bev_slide(move |index| {
            let (Ok(index), Some(window)) = (usize::try_from(index), inner.window.upgrade()) else {
                return;
            };
            if bev::slide(&inner.graphics, &window, index) {
                inner.reveal_beam_row();
            }
        });
        let inner = self.inner.clone();
        window.on_bev_show_in_tags(move || {
            let row = inner.graphics.borrow().selected_beam_row();
            if let Some((file, path)) = row {
                if let Some(window) = inner.window.upgrade() {
                    window.set_graph_active(false);
                }
                inner.reveal(BTreeSet::from([file]), file, &path);
            }
        });
        let inner = self.inner.clone();
        window.on_bev_resized(move || {
            if let Some(window) = inner.window.upgrade() {
                crate::graphics::bev_resized(&inner.graphics, &window);
            }
        });
        // The DRR's controls (SE-79): view settings only, no tag is edited.
        let inner = self.inner.clone();
        window.on_bev_drr_preset(move |index| {
            if let (Ok(index), Some(window)) = (usize::try_from(index), inner.window.upgrade()) {
                drr::choose_preset(&inner.graphics, &window, index);
            }
        });
        let inner = self.inner.clone();
        window.on_bev_drr_contrast(move |value| {
            if let Some(window) = inner.window.upgrade() {
                drr::set_contrast(&inner.graphics, &window, value);
            }
        });
        let inner = self.inner.clone();
        window.on_bev_drr_brightness(move |value| {
            if let Some(window) = inner.window.upgrade() {
                drr::set_brightness(&inner.graphics, &window, value);
            }
        });
        let inner = self.inner.clone();
        window.on_bev_drr_range(move |min, max| {
            if let Some(window) = inner.window.upgrade() {
                drr::set_range(&inner.graphics, &window, &min, &max);
            }
        });
        let inner = self.inner.clone();
        window.on_bev_drr_show(move |on| {
            if let Some(window) = inner.window.upgrade() {
                drr::set_show(&inner.graphics, &window, on);
            }
        });
        let inner = self.inner.clone();
        window.on_tag_row_context_beams_eye(move |index| {
            if let Ok(index) = usize::try_from(index)
                && inner.select_row(index)
                && let Some((file, node)) = inner.selected_row()
            {
                inner.open_beams_eye_at(file, &node);
            }
        });
        let inner = self.inner.clone();
        window.on_plan_row_beams_eye(move |index| {
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            let (file, path) = {
                let plan = inner.plan_view.borrow();
                (plan.shown(), plan.first_path(index))
            };
            if let (Some(file), Some(path)) = (file, path) {
                inner.open_beams_eye_at(file, &path);
            }
        });
        let inner = self.inner.clone();
        window.on_graphics_plan_beams_eye(move || {
            let Some(window) = inner.window.upgrade() else {
                return;
            };
            let Some(selection) = inner.graphics.borrow().beam_layers().selection() else {
                return;
            };
            three_d::open_beam_in_3d(&inner.graphics, &window, selection);
            bev::open_beam(&inner.graphics, &window, Some(selection));
            inner.reveal_beam_row();
        });
    }

    /// Connects the Compliance view (13.3): View › Compliance and its tab,
    /// Tools › Check Compliance…, the Scope menu, the *Failed only* / *All
    /// rules* switch, *Re-check*, each row's *Go to tag*, Fix and source
    /// link, and *Export report…*.
    fn connect_compliance(&self, picker: Rc<dyn Picker>) {
        let window = &self.window;
        {
            let view = self.inner.compliance_view.borrow();
            window.set_compliance_rows(view.rows_model());
            window.set_compliance_scopes(view.scopes_model());
            window.set_compliance_objects(view.objects_model());
        }
        let inner = self.inner.clone();
        window.on_open_compliance(move || inner.open_compliance());
        let inner = self.inner.clone();
        window.on_check_compliance(move || {
            inner.open_compliance();
            inner.recheck_compliance();
        });
        let inner = self.inner.clone();
        window.on_compliance_choose_scope(move |index| {
            if let Ok(index) = usize::try_from(index)
                && inner.compliance_view.borrow_mut().choose_scope(index)
            {
                inner.sync_compliance_view();
            }
        });
        let inner = self.inner.clone();
        window.on_compliance_show_failed_only(move |on| {
            inner.compliance_view.borrow_mut().set_failed_only(on);
            inner.sync_compliance_header();
        });
        let inner = self.inner.clone();
        window.on_compliance_recheck(move || inner.recheck_compliance());
        let inner = self.inner.clone();
        window.on_compliance_go_to_tag(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.compliance_go_to_tag(index);
            }
        });
        let inner = self.inner.clone();
        window.on_compliance_fix(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.compliance_fix(index);
            }
        });
        let inner = self.inner.clone();
        window.on_compliance_open_link(move |index| {
            let url = usize::try_from(index).ok().and_then(|index| {
                let view = inner.compliance_view.borrow();
                view.row(index).map(|row| row.url().to_owned())
            });
            if let Some(url) = url.filter(|url| !url.is_empty())
                && crate::links::CAN_OPEN_LINKS
            {
                inner.links.open(&url);
            }
        });
        let inner = self.inner.clone();
        window.on_compliance_export(move |leave_out| {
            if let Some(window) = inner.window.upgrade() {
                window.set_compliance_export_open(false);
            }
            if cfg!(target_arch = "wasm32") || !inner.compliance_view.borrow().can_export() {
                return;
            }
            if let Some(folder) = picker.pick_report_folder() {
                inner.export_compliance_report(&folder, !leave_out);
            }
        });
    }

    /// Connects editing: Edit › Undo and Edit › Redo, the *Pending changes*
    /// section's *Patient* select and *Discard*, and the prompt on closing
    /// the window with pending changes.
    fn connect_edits(&self) {
        let window = &self.window;
        {
            let pending = self.inner.pending.borrow();
            window.set_pending_patients(pending.patients_model());
            window.set_pending_cards(pending.cards_model());
            window.set_pending_stale(pending.stale_model());
        }
        self.inner.sync_pending();

        let inner = self.inner.clone();
        window.on_undo(move || {
            inner.undo();
        });
        let inner = self.inner.clone();
        window.on_redo(move || {
            inner.redo();
        });
        let inner = self.inner.clone();
        window.on_discard(move || inner.discard());
        let inner = self.inner.clone();
        window.on_pending_patient_chosen(move |index| {
            if let Ok(index) = usize::try_from(index) {
                {
                    let workspace = inner.workspace.borrow();
                    let tree = inner.tree.borrow();
                    inner
                        .pending
                        .borrow_mut()
                        .choose(index, &workspace, tree.tree());
                }
                inner.sync_pending();
            }
        });

        // Closing the window, and File › Exit (story 1046), take one path
        // ([`Inner::request_exit`]): with pending changes it asks, Discard
        // closes, and Cancel keeps the window and the changes.
        let inner = self.inner.clone();
        window.window().on_close_requested(move || {
            if inner.request_exit() {
                CloseRequestResponse::HideWindow
            } else {
                CloseRequestResponse::KeepWindowShown
            }
        });
        let inner = self.inner.clone();
        window.on_exit_requested(move || {
            if inner.request_exit() {
                inner.quit();
            }
        });
        // The prompt's *Save…* and *Discard*: for Close, they act on the
        // files being closed, and the window stays.
        let inner = self.inner.clone();
        window.on_close_saving(move || {
            inner.closing_after_save.set(true);
            if !inner.open_save_dialog(SaveMode::InPlace) {
                inner.closing_after_save.set(false);
            }
        });
        let inner = self.inner.clone();
        window.on_close_discarding(move || {
            let closing = inner.closing.borrow_mut().take();
            if let Some(files) = closing {
                inner.close_files(&files);
                return;
            }
            inner.discard();
            inner.quit();
        });
        let inner = self.inner.clone();
        window.on_close_prompt_cancelled(move || {
            inner.closing.replace(None);
        });
    }

    /// Connects the *Save changes* dialog: File › Save, *Review & save…*
    /// and File › Write Copies…, the save modes, the backup options, the
    /// options of copies, the changed-on-disk warning's buttons, *Cancel*
    /// and the save.
    fn connect_save(&self, picker: Rc<dyn Picker>) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_save_requested(move || {
            inner.open_save_dialog(SaveMode::InPlace);
        });
        let inner = self.inner.clone();
        window.on_save_copies_requested(move || {
            inner.open_save_dialog(SaveMode::Copies);
        });
        let inner = self.inner.clone();
        window.on_save_mode_chosen(move |copies| {
            let mode = if copies {
                SaveMode::Copies
            } else {
                SaveMode::InPlace
            };
            inner.save.borrow_mut().set_mode(mode);
            inner.replan_save();
        });
        let inner = Rc::downgrade(&self.inner);
        let output_picker = picker.clone();
        window.on_save_choose_output_folder(move || {
            let inner = inner.clone();
            output_picker.pick_output_folder_then(Box::new(move |picked| {
                if let Some(inner) = inner.upgrade() {
                    inner.folder_picked(picked, |save, folder| {
                        save.set_output_folder(canonical(folder));
                    });
                }
            }));
        });
        let inner = self.inner.clone();
        window.on_save_layout_chosen(move |index| {
            inner
                .save
                .borrow_mut()
                .set_layout(save_dialog::layout_at(index));
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_save_clash_chosen(move |index| {
            inner
                .save
                .borrow_mut()
                .set_clash(save_dialog::clash_at(index));
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_save_pattern_edited(move |text| {
            inner.save.borrow_mut().set_pattern(&text);
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_save_unedited_toggled(move |on| {
            inner.save.borrow_mut().set_include_unedited(on);
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_save_export_toggled(move |on| {
            inner.save.borrow_mut().set_export_change_log(on);
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_dry_run_requested(move || {
            inner.open_dry_run();
        });
        let inner = self.inner.clone();
        let log_picker = picker.clone();
        window.on_export_change_log_requested(move || {
            if let Some(folder) = log_picker.pick_change_log_folder() {
                inner.export_change_log(&folder);
            }
        });
        let inner = self.inner.clone();
        window.on_save_backups_toggled(move |on| {
            inner.save.borrow_mut().set_keep_backups(on);
            inner.replan_save();
        });
        let inner = Rc::downgrade(&self.inner);
        window.on_save_choose_backup_folder(move || {
            let inner = inner.clone();
            picker.pick_backup_folder_then(Box::new(move |picked| {
                if let Some(inner) = inner.upgrade() {
                    inner.folder_picked(picked, SaveState::set_backup_folder);
                }
            }));
        });
        let inner = self.inner.clone();
        window.on_save_reload(move || inner.reload_changed());
        let inner = self.inner.clone();
        window.on_save_overwrite_anyway(move || {
            inner.save.borrow_mut().overwrite_anyway();
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_save_confirmed(move || inner.save_confirmed());
        let inner = self.inner.clone();
        window.on_save_cancelled(move || inner.closing_after_save.set(false));
    }

    /// Connects the *Recover unsaved edits* dialog's *Discard* and *Restore
    /// edits*, and the *Interrupted save* dialog's OK, which offers the
    /// recovery file next.
    fn connect_recovery(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_interrupted_save_closed(move || {
            inner.offer_recovery();
        });
        let inner = self.inner.clone();
        window.on_recover_discard(move || inner.discard_offered());
        let inner = self.inner.clone();
        window.on_recover_restore(move || inner.restore_offered());
    }

    /// Connects editing values in place and deleting elements: Edit › Edit
    /// Value and Delete Element, the field's keys and buttons, the override's
    /// confirmation, and the rows' double-click and context menu.
    fn connect_value_editing(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_edit_value(move || inner.start_edit());
        let inner = self.inner.clone();
        window.on_tag_row_value_double_clicked(move |index| {
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            // A row that cannot be edited in place: the status bar says why,
            // and nothing else changes.
            let refused = {
                let workspace = inner.workspace.borrow();
                inner.tags.borrow().why_not_editable(&workspace, index)
            };
            if let Some(reason) = refused {
                if let Some(window) = inner.window.upgrade() {
                    window.set_tag_note(reason.into());
                }
            } else if inner.select_row(index) {
                inner.start_edit();
            }
        });
        let inner = self.inner.clone();
        window.on_tag_row_context_edit(move |index| {
            if let Ok(index) = usize::try_from(index)
                && inner.select_row(index)
            {
                inner.start_edit();
            }
        });
        let inner = self.inner.clone();
        window.on_tag_row_context_delete(move |index| {
            if let Ok(index) = usize::try_from(index)
                && inner.select_row(index)
            {
                inner.delete_selected();
            }
        });
        let inner = self.inner.clone();
        window.on_value_edited(move |text| {
            inner.tags.borrow_mut().edited(&text);
            inner.sync_tag_notice();
        });
        let inner = self.inner.clone();
        window.on_value_enter(move || inner.enter_value());
        let inner = self.inner.clone();
        window.on_value_cancel(move || {
            {
                let workspace = inner.workspace.borrow();
                inner.tags.borrow_mut().cancel_edit(&workspace);
            }
            inner.sync_tag_notice();
        });
        let inner = self.inner.clone();
        window.on_value_force(move || {
            let text = inner
                .tags
                .borrow()
                .editing()
                .filter(|editor| editor.can_override())
                .map(ValueEditor::override_text);
            if let (Some(text), Some(window)) = (text, inner.window.upgrade()) {
                window.set_override_text(text.into());
                window.invoke_show_override_confirm();
            }
        });
        let inner = self.inner.clone();
        window.on_value_force_confirmed(move || inner.force_value());
        let inner = self.inner.clone();
        window.on_delete_element(move || inner.delete_selected());
        let inner = self.inner.clone();
        window.on_switch_to_utf8_requested(move || inner.request_switch());
        let inner = self.inner.clone();
        window.on_switch_to_utf8_confirmed(move || {
            let Some(file) = inner.switch_target() else {
                return;
            };
            if let Err(error) = inner.switch_to_utf8(file)
                && let Some(window) = inner.window.upgrade()
            {
                window.set_dictionary_error_title("Can't switch to UTF-8".into());
                window.set_dictionary_error_text(format!("{error}. Nothing was changed.").into());
                window.invoke_show_dictionary_error();
            }
        });
    }

    /// Connects the *Add element* panel: Edit › Add Element… (Ins), what is
    /// typed and highlighted, the VR picked, the *Private element…* view,
    /// and the add.
    fn connect_adding(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_add_element_requested(move || inner.open_add_panel());
        // Each change to the panel's state is given back to the window.
        let update = |change: fn(&Inner)| {
            let inner = self.inner.clone();
            move || {
                change(&inner);
                inner.sync_adding();
            }
        };
        window.on_add_private_opened(update(|inner| {
            let workspace = inner.workspace.borrow();
            inner.adding.borrow_mut().open_private(&workspace);
        }));
        window.on_add_private_back(update(|inner| inner.adding.borrow_mut().back()));
        let inner = self.inner.clone();
        window.on_add_query_edited(move |text| {
            {
                let workspace = inner.workspace.borrow();
                inner.adding.borrow_mut().set_query(&workspace, &text);
            }
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_highlighted(move |index| {
            inner.adding.borrow_mut().highlight(index);
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_vr_chosen(move |vr| {
            inner.adding.borrow_mut().choose_vr(&vr);
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_creator_chosen(move |index| {
            {
                let workspace = inner.workspace.borrow();
                inner.adding.borrow_mut().choose_creator(&workspace, index);
            }
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_creator_edited(move |text| {
            {
                let workspace = inner.workspace.borrow();
                inner.adding.borrow_mut().set_creator(&workspace, &text);
            }
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_group_edited(move |text| {
            {
                let workspace = inner.workspace.borrow();
                inner.adding.borrow_mut().set_group(&workspace, &text);
            }
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_private_vr_chosen(move |index| {
            inner.adding.borrow_mut().choose_private_vr(index);
            inner.sync_adding();
        });
        let inner = self.inner.clone();
        window.on_add_confirmed(move || {
            let request = inner.adding.borrow().request();
            if let Some(request) = request {
                inner.add(request);
            }
        });
        let inner = self.inner.clone();
        window.on_add_private_confirmed(move || {
            let request = inner.adding.borrow().private_request();
            if let Some(request) = request {
                inner.add(request);
            }
        });
    }

    /// Connects the *Add missing attributes* panel: Edit › Add Missing
    /// Attributes…, the rows ticked, the values typed, and the add.
    fn connect_add_missing(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_add_missing_requested(move || inner.open_add_missing_panel());
        let inner = self.inner.clone();
        window.on_add_missing_ticked(move |index, ticked| {
            inner.missing.borrow_mut().set_ticked(index, ticked);
            inner.sync_add_missing();
        });
        let inner = self.inner.clone();
        window.on_add_missing_value_edited(move |index, text| {
            inner.missing.borrow_mut().set_value(index, &text);
            inner.sync_add_missing();
        });
        let inner = self.inner.clone();
        window.on_add_missing_confirmed(move || {
            if inner.missing.borrow().can_add() {
                inner.add_missing();
            }
        });
    }

    /// Connects the info card's Fix actions (13.2): a warning's Fix, its
    /// "Fix all of this kind", and that confirmation's *Fix all*.
    fn connect_fixes(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_tag_fix(move |entry| {
            if let Ok(entry) = usize::try_from(entry) {
                inner.fix(entry);
            }
        });
        let inner = self.inner.clone();
        window.on_tag_fix_all(move |entry| {
            if let Ok(entry) = usize::try_from(entry) {
                inner.ask_fix_all(entry);
            }
        });
        let inner = self.inner.clone();
        window.on_fix_all_confirmed(move || inner.fix_all());
    }

    /// Connects the *Bulk edit* dialog: Edit › Bulk Edit Selection…, *Edit N
    /// selected values…* in Find in all files, the patient tree's context
    /// menu, the element and value typed, and the set.
    fn connect_bulk_edit(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_bulk_edit_requested(move || {
            let scope = match inner.window.upgrade().map(|w| w.get_main_view()) {
                Some(MainView::Find) => inner.find.borrow().bulk_scope(),
                Some(MainView::Tags) => inner.tree.borrow().selection_scope(),
                _ => None,
            };
            if let Some(scope) = scope {
                inner.open_bulk_edit(scope);
            }
        });
        let inner = self.inner.clone();
        window.on_find_edit_selected(move || {
            let scope = inner.find.borrow().bulk_scope();
            if let Some(scope) = scope {
                inner.open_bulk_edit(scope);
            }
        });
        let inner = self.inner.clone();
        window.on_tree_bulk_edit(move |index| {
            let scope = usize::try_from(index)
                .ok()
                .and_then(|index| inner.tree.borrow().scope_at(index));
            if let Some(scope) = scope {
                inner.open_bulk_edit(scope);
            }
        });
        let inner = self.inner.clone();
        window.on_bulk_element_edited(move |text| {
            {
                let workspace = inner.workspace.borrow();
                let tree = inner.tree.borrow();
                inner
                    .bulk
                    .borrow_mut()
                    .set_element(&text, &workspace, tree.tree());
            }
            inner.sync_bulk_edit();
        });
        let inner = self.inner.clone();
        window.on_bulk_value_edited(move |text| {
            {
                let workspace = inner.workspace.borrow();
                let tree = inner.tree.borrow();
                inner
                    .bulk
                    .borrow_mut()
                    .set_value(&text, &workspace, tree.tree());
            }
            inner.sync_bulk_edit();
        });
        let inner = self.inner.clone();
        window.on_bulk_confirmed(move || {
            if inner.bulk.borrow().can_confirm() {
                inner.bulk_edit();
            }
        });
    }

    /// Connects the *Scale MU* dialog (5.5): *Scale MU…* in the plan view's
    /// footer, the group, mode and value chosen, and *Add to pending
    /// changes*.
    fn connect_scale_mu(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_scale_mu_requested(move || inner.open_scale_mu());
        let inner = self.inner.clone();
        window.on_scale_mu_group_chosen(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.scale_mu.borrow_mut().choose_group(index);
            }
            inner.sync_scale_mu();
        });
        let inner = self.inner.clone();
        window.on_scale_mu_mode_chosen(move |by_total| {
            inner.scale_mu.borrow_mut().set_by_total(by_total);
            inner.sync_scale_mu();
        });
        let inner = self.inner.clone();
        window.on_scale_mu_value_edited(move |text| {
            inner.scale_mu.borrow_mut().set_value(&text);
            inner.sync_scale_mu();
        });
        let inner = self.inner.clone();
        window.on_scale_mu_confirmed(move || {
            if inner.scale_mu.borrow().can_confirm() {
                inner.scale_mu();
            }
        });
    }

    /// Connects the *Shift isocenter* dialog (5.5, 5.8): *Shift isocenter…*
    /// in the plan view's footer, the three fields, and *Add to pending
    /// changes*.
    fn connect_shift_isocenter(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_shift_isocenter_requested(move || inner.open_shift_isocenter());
        let inner = self.inner.clone();
        window.on_shift_isocenter_edited(move |axis, text| {
            if let Ok(axis) = usize::try_from(axis) {
                inner.shift_isocenter.borrow_mut().set_field(axis, &text);
            }
            inner.sync_shift_isocenter();
        });
        let inner = self.inner.clone();
        window.on_shift_isocenter_confirmed(move || {
            if inner.shift_isocenter.borrow().can_confirm() {
                inner.shift_isocenter();
            }
        });
    }

    /// Connects the structure set view's footer and its two dialogs (5.5):
    /// *Rename…* and *Change color…*, their fields, and *Add to pending
    /// changes*.
    fn connect_structure_edits(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_structure_rename_requested(move || inner.open_rename_structure());
        let inner = self.inner.clone();
        window.on_rename_structure_edited(move |text| {
            inner.rename_structure.borrow_mut().set_name(&text);
            inner.sync_rename_structure();
        });
        let inner = self.inner.clone();
        window.on_rename_structure_confirmed(move || {
            if inner.rename_structure.borrow().can_confirm() {
                inner.confirm_rename_structure();
            }
        });
        let inner = self.inner.clone();
        window.on_structure_color_requested(move || inner.open_recolor_structure());
        let inner = self.inner.clone();
        window.on_recolor_structure_edited(move |channel, text| {
            if let Ok(channel) = usize::try_from(channel) {
                inner
                    .recolor_structure
                    .borrow_mut()
                    .set_field(channel, &text);
            }
            inner.sync_recolor_structure();
        });
        let inner = self.inner.clone();
        window.on_recolor_structure_confirmed(move || {
            if inner.recolor_structure.borrow().can_confirm() {
                inner.confirm_recolor_structure();
            }
        });
    }

    /// Connects the arc dialog (5.9): the choice and the change, and *Add to
    /// pending changes*. It is opened from the plan view's angles.
    fn connect_arc_edit(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_arc_edit_choice_chosen(move |index| {
            if let Some(choice) = usize::try_from(index).ok().and_then(|i| CHOICES.get(i)) {
                inner.arc_edit.borrow_mut().choose(*choice);
            }
            inner.sync_arc_edit();
        });
        let inner = self.inner.clone();
        window.on_arc_edit_value_edited(move |text| {
            inner.arc_edit.borrow_mut().set_value(&text);
            inner.sync_arc_edit();
        });
        let inner = self.inner.clone();
        window.on_arc_edit_confirmed(move || {
            if inner.arc_edit.borrow().can_confirm() {
                inner.edit_arc();
            }
        });
    }

    /// Connects the *Edit a UID* dialog: the UID typed, *Also update
    /// references*, *Stage edit* and *Cancel*.
    fn connect_edit_uid(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_edit_uid_edited(move |text| {
            {
                let workspace = inner.workspace.borrow();
                inner.edit_uid.borrow_mut().set_text(&text, &workspace);
            }
            inner.sync_edit_uid();
        });
        let inner = self.inner.clone();
        window.on_edit_uid_follow_toggled(move |on| {
            inner.edit_uid.borrow_mut().set_follow(on);
            inner.sync_edit_uid();
        });
        let inner = self.inner.clone();
        window.on_edit_uid_share_toggled(move |on| {
            inner.edit_uid.borrow_mut().set_share(on);
            inner.sync_edit_uid();
        });
        let inner = self.inner.clone();
        window.on_edit_uid_confirmed(move || inner.stage_edit_uid());
        let inner = self.inner.clone();
        window.on_edit_uid_cancelled(move || inner.close_edit_uid());
    }

    /// Connects the *De-identify* dialog: File › De-identify…, each setting,
    /// which works the dry run out again, *Choose…*, the primary button and
    /// *Cancel*.
    fn connect_deidentify(&self, picker: Rc<dyn Picker>) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_deidentify_requested(move || {
            inner.open_deidentify();
        });
        let inner = self.inner.clone();
        window.on_deid_scope_chosen(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.change_deidentify(true, |state| state.choose_scope(index));
            }
        });
        let inner = self.inner.clone();
        window.on_deid_option_toggled(move |index, on| {
            if let Ok(index) = usize::try_from(index) {
                inner.change_deidentify(true, |state| state.set_option(index, on));
            }
        });
        let inner = self.inner.clone();
        window.on_deid_value_edited(move |index, text| {
            if let Ok(index) = usize::try_from(index) {
                inner.change_deidentify(true, |state| state.set_value(index, &text));
            }
        });
        let inner = self.inner.clone();
        window.on_deid_row_removed(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.change_deidentify(true, |state| state.remove_row(index));
            }
        });
        let inner = self.inner.clone();
        window.on_deid_add_requested(move || {
            inner.change_deidentify(false, DeidentifyState::start_adding);
        });
        let inner = self.inner.clone();
        window.on_deid_add_query_edited(move |query| {
            inner.change_deidentify(false, |state| state.set_add_query(&query));
        });
        let inner = self.inner.clone();
        window.on_deid_add_picked(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.change_deidentify(true, |state| state.add_match(index));
            }
        });
        let inner = self.inner.clone();
        window.on_deid_add_cancelled(move || {
            inner.change_deidentify(false, DeidentifyState::cancel_adding);
        });
        let inner = self.inner.clone();
        window.on_deid_save_toggled(move |on| {
            inner.change_deidentify(false, |state| state.set_save_values(on));
        });
        let inner = self.inner.clone();
        window.on_deid_load_saved(move || {
            inner.change_deidentify(true, |state| {
                state.load_saved();
            });
        });
        let inner = self.inner.clone();
        window.on_deid_forget_saved(move || {
            inner.change_deidentify(false, DeidentifyState::forget_saved);
        });
        let inner = self.inner.clone();
        window.on_deid_keep_names_toggled(move |on| {
            inner.change_deidentify(true, |state| state.set_keep_structure_names(on));
        });
        let inner = self.inner.clone();
        window.on_deid_regenerate_toggled(move |on| {
            inner.change_deidentify(true, |state| state.set_regenerate(on));
        });
        let inner = Rc::downgrade(&self.inner);
        window.on_deid_choose_output_folder(move || {
            let inner = inner.clone();
            picker.pick_output_folder_then(Box::new(move |picked| {
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                match picked {
                    Ok(Some(folder)) => inner.change_deidentify(false, |state| {
                        state.set_output_folder(canonical(folder));
                    }),
                    Ok(None) => {}
                    Err(reason) => inner.show_error(FOLDER_NOT_CHOSEN, reason),
                }
            }));
        });
        let inner = self.inner.clone();
        window.on_deid_confirmed(move || inner.run_deidentify());
        let inner = self.inner.clone();
        window.on_deid_run_finished(move || inner.deidentify_finished());
        let inner = self.inner.clone();
        window.on_deid_cancelled(move || inner.cancel_deidentify());
    }

    /// Connects the *Regenerate UIDs* dialog: Tools › Regenerate UIDs… and
    /// the tree rows' *Regenerate UIDs…*, the checkboxes, the duplicate
    /// picks, *Add a folder first…*, *Dry run*, *Add to pending changes* and
    /// *Cancel*; and Tools › Rebuild DICOMDIR….
    fn connect_regenerate_uids(&self, picker: Rc<dyn Picker>) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_regenerate_uids_requested(move || {
            let scope = inner.tree.borrow().selection_scope();
            if let Some(scope) = scope {
                inner.open_regenerate(scope);
            }
        });
        let inner = self.inner.clone();
        window.on_tree_regenerate_uids(move |index| {
            let scope = usize::try_from(index)
                .ok()
                .and_then(|index| inner.tree.borrow().scope_at(index));
            if let Some(scope) = scope {
                inner.open_regenerate(scope);
            }
        });
        let inner = self.inner.clone();
        window.on_regenerate_kind_toggled(move |index, on| {
            if let Ok(index) = usize::try_from(index) {
                inner.regenerate.borrow_mut().set_kind(index, on);
            }
            inner.sync_regenerate();
        });
        let inner = self.inner.clone();
        window.on_regenerate_share_toggled(move |index, on| {
            if let Ok(index) = usize::try_from(index) {
                inner.regenerate.borrow_mut().set_share(index, on);
            }
            inner.sync_regenerate();
        });
        let inner = self.inner.clone();
        window.on_regenerate_picked(move |index, choice| {
            if let (Ok(index), Ok(choice)) = (usize::try_from(index), usize::try_from(choice)) {
                inner.regenerate.borrow_mut().pick(index, choice);
            }
            inner.sync_regenerate();
        });
        let inner = Rc::downgrade(&self.inner);
        window.on_regenerate_add_folder(move || {
            // The dialog stays open; it is worked out again once the files
            // are added ([`Inner::apply`]). Answered later in the browser,
            // as File › Open Folder… is.
            let inner = inner.clone();
            picker.pick_folder_then(Box::new(move |picked| {
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                match picked {
                    Ok(paths) => inner.open_paths(paths),
                    Err(reason) => inner.show_error(NOT_OPENED, reason),
                }
            }));
        });
        let inner = self.inner.clone();
        window.on_regenerate_dry_run(move || {
            {
                let workspace = inner.workspace.borrow();
                inner.regenerate.borrow_mut().run_dry_run(
                    &workspace,
                    inner.disk.save_fs(),
                    &today(),
                );
            }
            inner.sync_regenerate();
        });
        let inner = self.inner.clone();
        window.on_regenerate_confirmed(move || inner.regenerate_uids());
        let inner = self.inner.clone();
        window.on_regenerate_cancelled(move || inner.close_regenerate());
        let inner = self.inner.clone();
        window.on_rebuild_dicomdir_requested(move || {
            inner.open_rebuild_dicomdir();
        });
        let inner = self.inner.clone();
        window.on_save_rebuild_toggled(move |on| {
            inner.save.borrow_mut().set_rebuild_dicomdir(on);
            inner.replan_save();
        });
        let inner = self.inner.clone();
        window.on_save_uid_choice_toggled(move |new| {
            let choice = if new {
                UidChoice::NewSop
            } else {
                UidChoice::Keep
            };
            inner.save.borrow_mut().set_uid_choice(choice);
            inner.replan_save();
        });
    }

    /// Connects the *Merge patients*, *Split patient* and *Move files to
    /// patient* dialog: the three Tools items, the rows ticked and kept, the
    /// new identity's fields, *Move instead* and the confirm.
    fn connect_patient_commands(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_merge_patients_requested(move || inner.open_merge_patients());
        let inner = self.inner.clone();
        window.on_split_patient_requested(move || inner.open_split_patient());
        let inner = self.inner.clone();
        window.on_move_files_requested(move || inner.open_move_files());
        let inner = self.inner.clone();
        window.on_patient_row_included(move |index, on| {
            if let Ok(index) = usize::try_from(index) {
                inner.with_patient_dialog(|state, workspace, tree| {
                    state.set_included(index, on, workspace, tree);
                });
            }
        });
        let inner = self.inner.clone();
        window.on_patient_row_kept(move |index| {
            if let Ok(index) = usize::try_from(index) {
                inner.with_patient_dialog(|state, workspace, tree| {
                    state.keep(index, workspace, tree);
                });
            }
        });
        let inner = self.inner.clone();
        window.on_patient_field_edited(move |field, text| {
            if let Some(field) = IdentityField::from_index(field) {
                inner.with_patient_dialog(|state, workspace, tree| {
                    state.set_field(field, &text, workspace, tree);
                });
            }
        });
        let inner = self.inner.clone();
        window.on_patient_move_instead_clicked(move || {
            inner.with_patient_dialog(|state, workspace, tree| {
                state.move_instead(workspace, tree);
            });
        });
        let inner = self.inner.clone();
        window.on_patient_confirmed(move || {
            if inner.patient_dialog.borrow().can_confirm() {
                inner.apply_patient_command();
            }
        });
    }

    /// Connects the *Find and replace* dialog: Edit › Find and Replace…, the
    /// fields and options, *Preview* and the replace.
    fn connect_find_replace(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_replace_requested(move || inner.open_find_replace());
        let inner = self.inner.clone();
        window.on_replace_find_edited(move |text| {
            inner.replace.borrow_mut().set_find(&text);
            inner.sync_find_replace();
        });
        let inner = self.inner.clone();
        window.on_replace_replace_edited(move |text| {
            inner.replace.borrow_mut().set_replace(&text);
            inner.sync_find_replace();
        });
        let inner = self.inner.clone();
        window.on_replace_option_toggled(move |option| {
            inner.replace.borrow_mut().toggle(option);
            inner.sync_find_replace();
        });
        let inner = self.inner.clone();
        window.on_replace_preview_requested(move || {
            inner
                .replace
                .borrow_mut()
                .preview(&inner.workspace.borrow());
            inner.sync_find_replace();
        });
        let inner = self.inner.clone();
        window.on_replace_confirmed(move || {
            if inner.replace.borrow().can_confirm() {
                inner.find_replace();
            }
        });
    }

    /// Connects Edit › Copy and Paste, the cross-patient warning's *Paste
    /// anyway*, and the item commands: Add Item, Remove Item, Move Item Up
    /// and Move Item Down.
    fn connect_items_and_paste(&self) {
        let window = &self.window;
        let inner = self.inner.clone();
        window.on_copy_requested(move || inner.copy_selected());
        let inner = self.inner.clone();
        window.on_paste_requested(move || inner.request_paste());
        let inner = self.inner.clone();
        window.on_paste_confirmed(move || inner.confirm_paste());
        let inner = self.inner.clone();
        window.on_add_item(move || inner.item_command(ItemCommand::Add));
        let inner = self.inner.clone();
        window.on_remove_item(move || inner.item_command(ItemCommand::Remove));
        let inner = self.inner.clone();
        window.on_move_item_up(move || inner.item_command(ItemCommand::Move(ItemDirection::Up)));
        let inner = self.inner.clone();
        window
            .on_move_item_down(move || inner.item_command(ItemCommand::Move(ItemDirection::Down)));
    }

    /// Applies `edits` as one command of `kind` from `source`, and shows the
    /// result everywhere: the one way the UI, and an agent's tools, change
    /// an open file (12.2). Returns the command, or why it was refused, in
    /// which case nothing changed. Nothing is written to disk.
    pub fn apply(
        &self,
        kind: CommandKind,
        edits: Vec<Edit>,
        source: Source,
    ) -> Result<Command, ApplyError> {
        self.inner.apply_command(kind, edits, source)
    }

    /// [`Session::apply`] for an agent's tool `tool`: one command from
    /// [`Source::Agent`], named with the tool in pending changes and the
    /// change log (12.8).
    pub fn apply_by_tool(
        &self,
        kind: CommandKind,
        edits: Vec<Edit>,
        tool: &str,
    ) -> Result<Command, ApplyError> {
        self.inner
            .apply_named(kind, edits, Source::Agent, Some(tool))
    }

    /// Renames the structure `roi_number` of the open RT Structure Set
    /// `file` to `name` as one command from `source`, as *Rename…* does, and
    /// shows the result everywhere (5.5, 12.2). Returns the command, or why
    /// it was refused, in which case nothing changed. Nothing is written to
    /// disk.
    pub fn rename_structure(
        &self,
        file: FileId,
        roi_number: &str,
        name: &str,
        source: Source,
    ) -> Result<Command, StructureEditError> {
        self.inner
            .rename_structure_command(file, roi_number, name, source, None)
    }

    /// Sets the display colour of the structure `roi_number` of the open RT
    /// Structure Set `file` to `color` (red, green, blue) as one command
    /// from `source`, as *Change color…* does, and shows the result
    /// everywhere (5.5, 12.2). Returns the command, or why it was refused,
    /// in which case nothing changed. Nothing is written to disk.
    pub fn recolor_structure(
        &self,
        file: FileId,
        roi_number: &str,
        color: [u8; 3],
        source: Source,
    ) -> Result<Command, StructureEditError> {
        self.inner
            .recolor_structure_command(file, roi_number, color, source, None)
    }

    /// *Switch file to UTF-8 (ISO_IR 192)*, confirmed: re-encodes `file`'s
    /// text values in UTF-8 and sets its (0008,0005), as one command, and
    /// shows the result everywhere; the value being edited stays in its
    /// field, checked in UTF-8. Returns the command, or why it was refused,
    /// in which case nothing changed. Nothing is written to disk.
    pub fn switch_to_utf8(&self, file: FileId) -> Result<Command, SwitchError> {
        self.inner.switch_to_utf8(file)
    }

    /// Edit › Undo: reverses the latest pending command. Returns whether
    /// there was one.
    pub fn undo(&self) -> bool {
        self.inner.undo()
    }

    /// Edit › Redo: applies the latest undone command again. Returns
    /// whether there was one.
    pub fn redo(&self) -> bool {
        self.inner.redo()
    }

    /// *Discard*, once confirmed: puts every file back as it is on disk and
    /// empties pending changes and the undo history.
    pub fn discard(&self) {
        self.inner.discard();
    }

    /// Empties pending changes and the undo history and keeps the files as
    /// they are, and deletes the recovery file: the hook Save calls once
    /// the files are written.
    pub fn clear_history(&self) {
        self.inner.clear_history();
    }

    /// File › Save: opens the *Save changes* dialog on the pending edits,
    /// in *Save in place* mode, or *Write copies* when that is unavailable.
    /// Returns whether it opened: not with nothing pending, while a value
    /// is edited. Nothing is written until its
    /// primary button.
    pub fn open_save_dialog(&self) -> bool {
        self.inner.open_save_dialog(SaveMode::InPlace)
    }

    /// File › Write Copies…: opens the *Save changes* dialog in *Write
    /// copies* mode, with the output folder last written to. Returns
    /// whether it opened, as [`Session::open_save_dialog`] does.
    pub fn open_copies_dialog(&self) -> bool {
        self.inner.open_save_dialog(SaveMode::Copies)
    }

    /// File › Dry Run…: opens the *Save changes* dialog as File › Save
    /// does, scrolled to its dry run (9.4). Returns whether it opened.
    pub fn open_dry_run(&self) -> bool {
        self.inner.open_dry_run()
    }

    /// File › Export Change Log…, once `folder` is picked: writes the last
    /// save's change log there as `changelog.csv` and `changelog.json`
    /// (9.5). A failure is shown.
    pub fn export_change_log(&self, folder: &Path) {
        self.inner.export_change_log(folder);
    }

    /// Autosaves pending edits (9.7) to the recovery file in `store` from
    /// now on: within [`AUTOSAVE_DELAY`] of each change, and deleted when
    /// nothing is pending. Without it, as in tests, nothing is written.
    /// Every save's change log is kept in the same folder (9.5).
    ///
    /// The session first claims `store` until it is dropped. When another
    /// running copy holds it, nothing is offered or autosaved, and this
    /// returns `false`; the other copy's file is left as it is. When the
    /// claim cannot be taken for another reason, such as a file system
    /// without locks, the reason is reported on stderr and the store is
    /// used anyway.
    pub fn enable_recovery(&self, store: RecoveryStore) -> bool {
        // Each save's change log goes in the same folder (9.5), also in a
        // copy that does not hold the claim: each is a new file of its own.
        self.inner.change_logs.replace(Some(store.data_dir()));
        self.inner.sync_change_log_export();
        let claim = match store.claim() {
            Ok(Some(claim)) => Some(claim),
            Ok(None) => {
                eprintln!(
                    "Another SigilEdit is using {}: this one does not autosave its pending edits.",
                    store.path().display()
                );
                return false;
            }
            Err(error) => {
                eprintln!(
                    "SigilEdit could not lock {}: {error}",
                    store.lock_path().display()
                );
                None
            }
        };
        let mut state = self.inner.recovery.borrow_mut();
        state.store = Some(store);
        state.claim = claim;
        true
    }

    /// Keeps each save's change log in the data folder `dir` (9.5), as
    /// [`Session::enable_recovery`] does, without the recovery file: for a
    /// headless run (12.9), which autosaves nothing. Window › Job History
    /// lists the runs recorded there.
    pub fn keep_change_logs(&self, dir: PathBuf) {
        self.inner.change_logs.replace(Some(dir));
        self.inner.sync_change_log_export();
    }

    /// Writes the recovery file now, as the autosave does: the pending
    /// commands, or no file when there are none.
    pub fn autosave_now(&self) {
        self.inner.autosave_now();
    }

    /// At launch: when a recovery file was left behind, shows *Recover
    /// unsaved edits* for it and returns `true`. With no file, nothing
    /// shows. A file that cannot be used is reported, and deleted, as it
    /// holds patient data and can never be used; one that could not be
    /// read is reported and kept for the next launch.
    pub fn offer_recovery(&self) -> bool {
        self.inner.offer_recovery()
    }

    /// At launch, before [`Session::offer_recovery`]: when the save journal
    /// beside the recovery file shows a save was interrupted (9.6), finishes
    /// it or rolls it back ([`sigiledit_save::recover()`]) and shows
    /// *Interrupted save*, whose OK then offers the recovery file. A
    /// finished save deletes the recovery file, as its edits are saved; any
    /// other outcome keeps it. With no journal, or only that of a save that
    /// was done, it offers the recovery file at once. Returns whether
    /// *Interrupted save* shows. Without a store, as in the web build or a
    /// second running copy, nothing is recovered.
    pub fn recover_at_launch(&self) -> bool {
        self.inner.recover_at_launch()
    }

    /// Agent access (12.1) in this window. Desktop only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn agent(&self) -> Rc<crate::agent::AgentAccess> {
        self.inner
            .agent
            .borrow()
            .clone()
            .expect("agent access is connected with the session")
    }

    /// Starts the Graphics tab's renderer with `start` when the tab first
    /// opens, in place of the real one: for tests that must not open an
    /// adapter.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_renderer_start(&self, start: crate::graphics::StartRenderer) {
        self.inner.graphics.borrow_mut().set_start(start);
    }

    /// How often the Graphics tab did its costly work since the session
    /// started: draws, resamples, Contour Data reads and isodose tracings.
    /// What the pilot gate measures and the tests of its speed fixes count.
    pub fn graphics_counts(&self) -> crate::graphics::GraphicsCounts {
        self.inner.graphics.borrow().counts()
    }

    /// Times the beam's-eye view projected its structures since the
    /// session started, a reuse of its last projection not counted (bug
    /// 1034).
    pub fn bev_projections(&self) -> u64 {
        self.inner.graphics.borrow().bev_projections()
    }

    /// Times the beam's-eye view's DRR was rendered since the session
    /// started, a reuse of its last image not counted (SE-79): what the
    /// pilot gate measures and the tests of its redraws count.
    pub fn drr_renders(&self) -> u64 {
        self.inner.graphics.borrow().drr_renders()
    }

    /// Reads `clock` for the reformats' once-a-frame gate from now on, in
    /// place of the app's clock: for tests that must say when a frame has
    /// passed. The DRR's redraw rate reads it too.
    pub fn set_graphics_clock(&self, clock: crate::graphics::FrameClock) {
        self.inner.graphics.borrow_mut().set_clock(clock);
    }

    /// Why 2D view `view`'s last draw failed, if it did: 0 is the Axial
    /// viewport's, 1 Coronal's, 2 Sagittal's.
    pub fn graphics_draw_error(&self, view: usize) -> Option<String> {
        self.inner.graphics.borrow().draw_error(view)
    }

    /// The adapter the Graphics tab renders on, once its renderer started.
    pub fn graphics_adapter(&self) -> Option<sigiledit_render::AdapterCandidate> {
        self.inner
            .graphics
            .borrow()
            .renderer()
            .map(|renderer| renderer.adapter().clone())
    }

    /// The Graphics tab's state, for tests.
    #[cfg(test)]
    pub(crate) fn graphics(&self) -> std::cell::Ref<'_, GraphicsState> {
        self.inner.graphics.borrow()
    }

    /// The Graphics tab's state, to change, for tests.
    #[cfg(test)]
    pub(crate) fn graphics_mut(&self) -> std::cell::RefMut<'_, GraphicsState> {
        self.inner.graphics.borrow_mut()
    }

    /// The Graphics tab's state, shared, for tests that draw the views.
    #[cfg(test)]
    pub(crate) fn graphics_cell(&self) -> &Rc<RefCell<GraphicsState>> {
        &self.inner.graphics
    }

    /// Selects row `path` of `file` in the tag tree, as a click on it does,
    /// with `file` selected in the patient tree; the main view stays as it
    /// is. For tests.
    #[cfg(test)]
    pub(crate) fn select_tag_row(&self, file: FileId, path: &NodePath) {
        self.inner
            .tree
            .borrow_mut()
            .select(Selection::Instances(vec![file]));
        self.inner.show_selected();
        self.inner.reveal_row(path);
    }

    /// The lines the Graphics tab's 2D views draw over their images now
    /// (contours and isodose lines, and the halo under a selected one),
    /// each in patient mm: what is drawn, with or without a graphics
    /// adapter. None before a series is loaded.
    pub fn graphics_lines(&self) -> Vec<crate::graphics::DrawnLine> {
        crate::graphics::drawn_lines(&self.inner.graphics, &self.window)
    }

    /// The plane 2D view `view` (0 Axial, 1 Coronal, 2 Sagittal) shows now,
    /// in patient space, once a stack is loaded: tilted while it is the
    /// oblique view (11.3). For tests that check the plane, with or without
    /// a graphics adapter.
    pub fn graphics_plane(
        &self,
        view: usize,
    ) -> Option<sigiledit_model::graphics::reformat::ViewFrame> {
        self.inner
            .graphics
            .borrow()
            .native()
            .and_then(|native| native.viewer.frame(view))
    }

    /// The oblique view (11.3), the crosshair's centre in it and its two
    /// tilt handles (on the horizontal line, then the vertical), in that
    /// view's logical pixels from its top-left corner; `None` while no
    /// view is oblique. For tests that drag a handle as the user does.
    pub fn graphics_tilt_handles(
        &self,
    ) -> Option<(
        usize,
        sigiledit_model::graphics::view::Point,
        [sigiledit_model::graphics::view::Point; 2],
    )> {
        let state = self.inner.graphics.borrow();
        let viewer = &state.native()?.viewer;
        let view = viewer.oblique_view()?;
        let [(_, horizontal), (_, vertical)] = viewer.tilt_handles(view)?;
        Some((
            view,
            viewer.crosshair_on_screen(view)?,
            [horizontal, vertical],
        ))
    }

    /// What is selected in the Graphics tab's views (11.14), if anything.
    pub fn graphics_selected(&self) -> Option<sigiledit_model::graphics::link::Selected> {
        self.inner.graphics.borrow().selected().cloned()
    }

    /// The window.
    pub fn window(&self) -> &AppWindow {
        &self.window
    }

    /// The window, for whoever keeps it. Opening still works: the window's
    /// callbacks keep what they need. The recovery file, if any, is given
    /// up, as when the session is dropped.
    pub fn into_window(self) -> AppWindow {
        self.window.clone_strong()
    }

    /// The files open now.
    pub fn workspace(&self) -> Ref<'_, Workspace> {
        self.inner.workspace.borrow()
    }

    /// What the patient tree's selection shows: one series, or instances
    /// (see [`TreeState::selection`]).
    pub fn selection(&self) -> Selection {
        self.inner.tree.borrow().selection().clone()
    }

    /// Every file the patient tree's selection covers, in tree order
    /// (story 1044): what *Selected files* holds and the context menu acts
    /// on.
    pub fn selected_files(&self) -> Vec<FileId> {
        self.inner.selected_files()
    }

    /// The file the tag table shows.
    pub fn shown_file(&self) -> Option<sigiledit_model::FileId> {
        self.inner.tags.borrow().shown()
    }

    /// The selected row of the tag table, in the file it shows.
    pub fn selected_tag(&self) -> Option<NodePath> {
        self.inner.tags.borrow().selected().cloned()
    }

    /// The latest results of the compliance checks (13.0, 13.1) shown, of
    /// the revision and options they name; `None` before the first check is
    /// done.
    pub fn compliance(&self) -> Option<Rc<Results>> {
        self.inner.compliance.borrow().results.clone()
    }

    /// The IHE-RO profiles selected in Tools › Compliance Profiles (13.1).
    pub fn compliance_profiles(&self) -> BTreeSet<Profile> {
        self.inner.compliance.borrow().options.profiles.clone()
    }

    /// The value being edited in place, if any: its row, the text in its
    /// field, and the line under it.
    pub fn editing(&self) -> Option<(NodePath, String, String)> {
        self.inner.tags.borrow().editing().map(|editor| {
            (
                editor.node().clone(),
                editor.text().to_owned(),
                editor.message(),
            )
        })
    }

    /// Whether Find in all files is shown in place of the Workspace's rows
    /// and panels.
    pub fn main_view_is_find(&self) -> bool {
        self.window.get_main_view() == MainView::Find
    }

    /// Whether Compare files is shown in place of the Workspace's rows and
    /// panels.
    pub fn main_view_is_compare(&self) -> bool {
        self.window.get_main_view() == MainView::Compare
    }

    /// Whether the Compliance view is shown in place of the Workspace's
    /// rows and panels.
    pub fn main_view_is_compliance(&self) -> bool {
        self.window.get_main_view() == MainView::Compliance
    }

    /// The report the Compliance view shows (13.3), naming objects as the
    /// patient tree does; empty before the view first shows results.
    pub fn compliance_report(&self) -> sigiledit_model::Report {
        self.inner.compliance_view.borrow().report().clone()
    }

    /// The Compliance view's *Export report…* (13.3): writes the report of
    /// its scope to `folder` as HTML and CSV, leaving out patient
    /// identifiers unless `identifiers`, as the export dialog's *Choose
    /// folder…* does once a folder is picked. A failure is shown in the
    /// error dialog.
    pub fn export_compliance_report(&self, folder: &Path, identifiers: bool) {
        self.inner.export_compliance_report(folder, identifiers);
    }

    /// The comparison Compare files shows, if it compares files.
    pub fn compare_diff(&self) -> Option<sigiledit_model::Diff> {
        self.inner.compare.borrow().diff().cloned()
    }

    /// What Find in all files found last, if it has searched.
    pub fn find_results(&self) -> Option<sigiledit_model::FindResults> {
        self.inner.find.borrow().results().cloned()
    }

    /// Opens `paths`: files, folders, zip archives and DICOMDIRs, adding
    /// what opens to the workspace. The one entry point for every way of
    /// opening files. An empty list does nothing.
    pub fn open_paths(&self, paths: Vec<PathBuf>) {
        self.inner.open_paths(paths);
    }
}

impl Inner {
    /// View › Compare Files…: compares the two files the tree's selection
    /// covers ([`crate::patient_tree::TreeState::compare_pair`]), or else
    /// one selected file before and after its pending edits, or says what
    /// to select; and shows the view.
    fn open_compare(&self) {
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            let mut compare = self.compare.borrow_mut();
            match tree.compare_pair() {
                Some(files) => compare.open_files(&workspace, files, &*workspace),
                None => compare.open(&workspace, tree.selection(), &*workspace),
            }
        }
        self.show_compare();
    }

    /// The tree's right-click Compare… (story 1047): compares the two files
    /// the selection covers and shows the view. Does nothing unless the
    /// selection covers exactly two files, as the menu then disables it.
    fn compare_selected_pair(&self) {
        let Some(files) = self.tree.borrow().compare_pair() else {
            return;
        };
        {
            let workspace = self.workspace.borrow();
            self.compare
                .borrow_mut()
                .open_files(&workspace, files, &*workspace);
        }
        self.show_compare();
    }

    /// Gives Compare files' texts to the window and shows the view.
    fn show_compare(&self) {
        self.sync_compare();
        if let Some(window) = self.window.upgrade() {
            window.set_main_view(MainView::Compare);
        }
    }

    /// Gives Compare files' texts to the window.
    fn sync_compare(&self) {
        if let Some(window) = self.window.upgrade() {
            self.compare.borrow().sync(&window);
        }
    }

    /// Gives Find in all files' texts and buttons to the window.
    fn sync_find(&self) {
        if let Some(window) = self.window.upgrade() {
            let can_write = !cfg!(target_arch = "wasm32") && window.get_can_open();
            self.find.borrow().sync(&window, can_write);
        }
    }

    /// See [`Session::apply`].
    fn apply_command(
        &self,
        kind: CommandKind,
        edits: Vec<Edit>,
        source: Source,
    ) -> Result<Command, ApplyError> {
        self.apply_named(kind, edits, source, None)
    }

    /// [`Inner::apply_command`], the command named with `tool`, the agent
    /// tool that asked for it, when one did (12.8).
    fn apply_named(
        &self,
        kind: CommandKind,
        edits: Vec<Edit>,
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, ApplyError> {
        let command = {
            let mut workspace = self.workspace.borrow_mut();
            workspace.apply(kind, edits, source)?;
            name_last(&mut workspace, tool)
        };
        self.edits_changed();
        Ok(command)
    }

    /// Selects tag table row `index` with no card. Returns whether it is a
    /// row that can be selected.
    fn select_row(&self, index: usize) -> bool {
        let selected = {
            let workspace = self.workspace.borrow();
            self.tags.borrow_mut().select(&workspace, index)
        };
        self.sync_tag_notice();
        selected
    }

    /// Closes the card a click left on screen above the row clicked, once
    /// the double-click interval has passed, unless something else in the
    /// table closes it first; stops the timer when no card stays.
    fn schedule_card_close(&self) {
        if !self.tags.borrow().card_closing() {
            self.card_timer.stop();
            return;
        }
        let this = self.this.clone();
        self.card_timer
            .start(slint::TimerMode::SingleShot, CARD_CLOSE_DELAY, move || {
                let Some(inner) = this.upgrade() else {
                    return;
                };
                let settled = {
                    let workspace = inner.workspace.borrow();
                    inner.tags.borrow_mut().settle_card(&workspace)
                };
                if settled {
                    inner.sync_tag_notice();
                }
            });
    }

    /// Starts editing the selected row's value in place, when it can be.
    fn start_edit(&self) {
        {
            let workspace = self.workspace.borrow();
            self.tags.borrow_mut().start_edit(&workspace);
        }
        self.sync_tag_notice();
    }

    /// Enter in the field: stages the value as one command, or keeps a
    /// blocked one in the field with its reason.
    fn enter_value(&self) {
        let outcome = {
            let workspace = self.workspace.borrow();
            self.tags.borrow_mut().enter(&workspace)
        };
        if let Some(EnterOutcome::Stage(edit)) = outcome {
            self.stage(edit);
        }
        self.sync_tag_notice();
    }

    /// *Write invalid value*, confirmed: stages the blocked value exactly as
    /// typed, recording the override.
    fn force_value(&self) {
        let edit = self.tags.borrow().editing().and_then(ValueEditor::force);
        if let Some(edit) = edit {
            self.stage(edit);
        }
        self.sync_tag_notice();
    }

    /// Ends the edit and applies `edit`, the value it staged, as one
    /// command. When the file refuses it, the edit stays, with the reason.
    ///
    /// An edit of a file's own SOP Instance, Series Instance, Study Instance
    /// or Frame of Reference UID is not applied here: it opens *Edit a UID*
    /// (6.4), and the edit stays until the dialog stages or cancels.
    fn stage(&self, edit: Edit) {
        if let Some(kind) = followed_kind(&edit) {
            self.open_edit_uid(kind, &edit);
            return;
        }
        let Some(editor) = self.tags.borrow_mut().take_editor() else {
            return;
        };
        if let Err(error) = self.apply_command(CommandKind::SetValue, vec![edit], Source::User) {
            let reason = match &error {
                ApplyError::Edit { error, .. } => format!("Can't be stored: {error}."),
                other => format!("Can't be stored: {other}."),
            };
            let workspace = self.workspace.borrow();
            self.tags
                .borrow_mut()
                .restore_editor(&workspace, editor, reason);
        }
    }

    /// Edit › Delete Element (Del), or the context menu: deletes the
    /// selected element as one command, and selects nothing.
    fn delete_selected(&self) {
        let (edit, node) = {
            let workspace = self.workspace.borrow();
            let tags = self.tags.borrow();
            let (Some(file), Some(node)) = (tags.shown(), tags.selected()) else {
                return;
            };
            if tags.editing().is_some() || !workspace.can_delete(file, node) {
                return;
            }
            let Some(open) = workspace.get(file) else {
                return;
            };
            let Some(path) = node.element_path(&open.file) else {
                return;
            };
            (Edit::delete_element(file, path), node.clone())
        };
        {
            let workspace = self.workspace.borrow();
            self.tags.borrow_mut().clear_selection(&workspace);
        }
        // `can_delete` checked what it can without trying; the file may still
        // refuse, as when a group length it would change is not 4 bytes.
        // Then nothing changed: the row stays selected, and the reason shows.
        if let Err(error) = self.apply_command(CommandKind::DeleteElement, vec![edit], Source::User)
        {
            self.tags
                .borrow_mut()
                .reveal(&self.workspace.borrow(), &node);
            let reason = match &error {
                ApplyError::Edit { error, .. } => format!("{error}"),
                other => format!("{other}"),
            };
            self.show_error(
                "Element not deleted",
                format!("Can't be deleted: {reason}."),
            );
        }
        self.sync_tag_notice();
    }

    /// The file *Switch file to UTF-8* acts on: the one whose value is
    /// being edited, or else the file shown, while it can be switched.
    fn switch_target(&self) -> Option<FileId> {
        let file = {
            let tags = self.tags.borrow();
            tags.editing()
                .map(|editor| editor.target().file)
                .or(tags.shown())?
        };
        self.workspace
            .borrow()
            .can_switch_to_utf8(file)
            .then_some(file)
    }

    /// *Switch file to UTF-8 (ISO_IR 192)…* or Edit › Switch File to
    /// UTF-8…: asks first, naming the file and its character set.
    fn request_switch(&self) {
        let (Some(file), Some(window)) = (self.switch_target(), self.window.upgrade()) else {
            return;
        };
        let text = {
            let workspace = self.workspace.borrow();
            let Some(open) = workspace.get(file) else {
                return;
            };
            utf8_confirm_text(
                &open.location.file_name(),
                &charset_label(&charset_of(&open.file)),
            )
        };
        window.set_utf8_confirm_text(text.into());
        window.invoke_show_utf8_confirm();
    }

    /// See [`Session::switch_to_utf8`].
    fn switch_to_utf8(&self, file: FileId) -> Result<Command, SwitchError> {
        let command = self
            .workspace
            .borrow_mut()
            .switch_to_utf8(file, Source::User)?
            .clone();
        // An added (0008,0005) moves the rows after it: what is open, the
        // selection and the edit follow their elements.
        for change in &command.changes {
            if let Change::InsertElement {
                file: of,
                path,
                index,
                ..
            } = change
                && *of == file
                && path.steps.is_empty()
            {
                self.tags
                    .borrow_mut()
                    .inserted(file, Part::Body, None, *index);
            }
        }
        self.edits_changed();
        {
            let workspace = self.workspace.borrow();
            self.tags.borrow_mut().retarget_editor(&workspace);
        }
        self.sync_tag_notice();
        Ok(command)
    }

    /// Where Edit › Add Element… would add: the item the selected row is
    /// in, or the top level of the file shown; `None` while no file is
    /// shown, a value is being edited, or nothing can be added there.
    fn add_target(&self) -> Option<sigiledit_model::AddTarget> {
        let tags = self.tags.borrow();
        if tags.editing().is_some() {
            return None;
        }
        let file = tags.shown()?;
        self.workspace
            .borrow()
            .add_target(file, tags.selected())
            .ok()
    }

    /// Edit › Add Element… (Ins): opens the panel on where the selection
    /// is, empty.
    fn open_add_panel(&self) {
        let (Some(target), Some(window)) = (self.add_target(), self.window.upgrade()) else {
            return;
        };
        self.adding.borrow_mut().open(target);
        self.sync_adding();
        window.set_add_open(true);
    }

    /// Whether Edit › Add Missing Attributes… is enabled: an element can be
    /// added where the selection is, and the file's SOP class has an IOD in
    /// the bundled standard.
    fn can_add_missing(&self) -> bool {
        self.add_target()
            .is_some_and(|target| self.workspace.borrow().has_iod(target.file))
    }

    /// Edit › Add Missing Attributes…: opens the panel on where the
    /// selection is, every row ticked.
    fn open_add_missing_panel(&self) {
        let (Some(target), Some(window)) = (self.add_target(), self.window.upgrade()) else {
            return;
        };
        let Ok(list) = self.workspace.borrow().missing_attributes(&target) else {
            return;
        };
        self.missing.borrow_mut().open(list);
        self.sync_add_missing();
        window.set_add_missing_open(true);
    }

    /// Gives the *Add missing attributes* panel's state to the window.
    fn sync_add_missing(&self) {
        if let Some(window) = self.window.upgrade() {
            self.missing.borrow().sync(&window);
        }
    }

    /// Adds the panel's ticked rows at its place, as one command, and
    /// closes the panel; the rows after each added element move on, and the
    /// selection follows its element. When the add is refused, the panel
    /// stays open with the reason, and nothing changes.
    fn add_missing(&self) {
        let (target, chosen) = {
            let state = self.missing.borrow();
            let Some(list) = state.list() else {
                return;
            };
            (list.target.clone(), state.chosen())
        };
        let result = self
            .workspace
            .borrow_mut()
            .add_missing(&target, &chosen, Source::User)
            .cloned();
        let command = match result {
            Ok(command) => command,
            Err(error) => {
                self.missing.borrow_mut().refuse(error.to_string());
                self.sync_add_missing();
                return;
            }
        };
        for change in &command.changes {
            if let Change::InsertElement { index, .. } = change {
                self.tags.borrow_mut().inserted(
                    target.file,
                    Part::Body,
                    target.item.as_ref(),
                    *index,
                );
            }
        }
        self.edits_changed();
        if let Some(window) = self.window.upgrade() {
            window.set_add_missing_open(false);
        }
    }

    /// The Fix of the card's warning at `entry`, pressed: adds it to pending
    /// changes as one command. When it no longer applies, says why, and
    /// nothing changes.
    fn fix(&self, entry: usize) {
        let Some(fix) = self
            .tags
            .borrow()
            .card_fixes()
            .iter()
            .find(|fix| fix.entry == entry)
            .cloned()
        else {
            return;
        };
        let result = sigiledit_model::apply_fix(
            &mut self.workspace.borrow_mut(),
            fix.file,
            &fix.finding,
            &fix.fix,
            Source::User,
        )
        .cloned();
        match result {
            Ok(command) => self.fixed(&command, std::slice::from_ref(&fix.finding)),
            Err(error) => self.show_error("Can't fix", error.to_string()),
        }
    }

    /// "Fix all of this kind" of the card's warning at `entry`, pressed:
    /// asks first, naming how many elements, files and patients it changes.
    fn ask_fix_all(&self, entry: usize) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(plan) = self
            .tags
            .borrow()
            .card_fixes()
            .iter()
            .find(|fix| fix.entry == entry)
            .and_then(|fix| {
                let plan = fix.all.clone()?;
                *self.waiting_fix_all.borrow_mut() = Some((fix.file, fix.finding.clone()));
                Some(plan)
            })
        else {
            return;
        };
        window.set_fix_all_text(plan.preview_text().into());
        window.invoke_show_fix_all_confirm();
    }

    /// *Fix all* in the confirmation: the fix of the warning it asked about
    /// in every open file that raises it, as one command, worked out again
    /// from the latest results. When they are stale or it no longer applies,
    /// says why, and nothing changes.
    fn fix_all(&self) {
        let Some((file, finding)) = self.waiting_fix_all.borrow_mut().take() else {
            return;
        };
        let Some(results) = self.compliance.borrow().results.clone() else {
            return;
        };
        let targets: Vec<Finding> =
            sigiledit_model::fix_all_plan(&self.workspace.borrow(), &results, file, &finding)
                .map(|plan| plan.targets.into_iter().map(|(_, f, _)| f).collect())
                .unwrap_or_default();
        let result = sigiledit_model::apply_fix_all(
            &mut self.workspace.borrow_mut(),
            &results,
            file,
            &finding,
            Source::User,
        )
        .cloned();
        match result {
            Ok(command) => self.fixed(&command, &targets),
            Err(error) => self.show_error("Can't fix", error.to_string()),
        }
    }

    /// A fix of `findings` was applied as `command`: the rows after each
    /// element it added move on, and the selection follows its element.
    fn fixed(&self, command: &Command, findings: &[Finding]) {
        let targets: Vec<&AddTarget> = findings
            .iter()
            .filter_map(|finding| match &finding.place {
                sigiledit_model::Place::Missing { target, .. } => Some(target),
                sigiledit_model::Place::Element(_) => None,
            })
            .collect();
        for change in &command.changes {
            if let Change::InsertElement {
                file, path, index, ..
            } = change
                && let Some(target) = targets
                    .iter()
                    .find(|target| target.file == *file && target.path(path.tag) == *path)
            {
                let mut tags = self.tags.borrow_mut();
                tags.inserted(*file, Part::Body, target.item.as_ref(), *index);
                tags.missing_added(*file, target.item.as_ref(), path.tag, *index);
            }
        }
        self.edits_changed();
    }

    /// Opens *Edit a UID* on the UID of `kind` that `edit`, staged by the
    /// value being edited in place, sets: the text typed, and its override.
    /// The editor stays in the tag table until the dialog closes.
    fn open_edit_uid(&self, kind: sigiledit_model::TargetKind, edit: &Edit) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some((target, text)) = self
            .tags
            .borrow()
            .editing()
            .map(|editor| (editor.target().clone(), editor.text().to_owned()))
        else {
            return;
        };
        let overridden = matches!(
            edit,
            Edit::SetValue {
                overridden: true,
                ..
            }
        );
        {
            let workspace = self.workspace.borrow();
            self.edit_uid
                .borrow_mut()
                .open(target, kind, &text, overridden, &workspace);
        }
        self.sync_edit_uid();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        close_add_panels(&window);
        window.set_edit_uid_open(true);
    }

    /// Gives the *Edit a UID* dialog's state to the window.
    fn sync_edit_uid(&self) {
        if let Some(window) = self.window.upgrade() {
            self.edit_uid.borrow().sync(&window);
        }
    }

    /// *Cancel*, Esc or a click outside *Edit a UID*: closes it with
    /// nothing staged. The value is still being edited in place.
    fn close_edit_uid(&self) {
        self.edit_uid.borrow_mut().close();
        if let Some(window) = self.window.upgrade() {
            window.set_edit_uid_open(false);
        }
        self.sync_tag_notice();
    }

    /// *Stage edit*: ends the edit in place and stages the UID typed, with
    /// every reference to the old one when *Also update references* is
    /// ticked, as one command ([`Workspace::follow_uid`]), and closes the
    /// dialog. When the stage is refused, the dialog stays open with the
    /// reason, the edit stays in place, and nothing changes.
    fn stage_edit_uid(&self) {
        let (file, kind, value, overridden, follow, share) = {
            let state = self.edit_uid.borrow();
            let (Some(file), Some(kind), Some((value, overridden))) =
                (state.file(), state.kind(), state.staged_value())
            else {
                return;
            };
            (
                file,
                kind,
                value,
                overridden,
                state.follows(),
                state.shares(),
            )
        };
        let Some(editor) = self.tags.borrow_mut().take_editor() else {
            self.close_edit_uid();
            return;
        };
        let result = self
            .workspace
            .borrow_mut()
            .follow_uid(file, kind, value, overridden, follow, share, Source::User)
            .map(|_| ());
        if let Err(error) = result {
            let reason = match &error {
                ApplyError::Edit { error, .. } => format!("Can't be stored: {error}."),
                other => format!("Can't be stored: {other}."),
            };
            {
                let workspace = self.workspace.borrow();
                self.tags.borrow_mut().resume_editor(&workspace, editor);
            }
            self.edit_uid.borrow_mut().refuse(reason);
            self.sync_edit_uid();
            return;
        }
        self.edits_changed();
        self.close_edit_uid();
    }

    /// Opens the *Regenerate UIDs* dialog on `scope`, unless a value is
    /// being edited in place.
    fn open_regenerate(&self, scope: sigiledit_model::BulkScope) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.tags.borrow().editing().is_some() {
            return;
        }
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            self.regenerate
                .borrow_mut()
                .open(scope, &workspace, tree.tree());
        }
        self.sync_regenerate();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        close_add_panels(&window);
        window.set_regenerate_open(true);
    }

    /// File › De-identify…: opens the *De-identify* dialog on the current
    /// patient, the selection's or else the first in the patient tree,
    /// unless a value is being edited in place. The saved replacement
    /// values are read from the app's data folder, when there is one.
    fn open_deidentify(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.tags.borrow().editing().is_some() || cfg!(target_arch = "wasm32") {
            return;
        }
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            let selection = tree.selection_scope();
            let Some(patient) = current_patient(tree.tree(), selection.as_ref()) else {
                return;
            };
            let store = self
                .change_logs
                .borrow()
                .as_deref()
                .map(DeidValuesStore::in_data_dir);
            self.deidentify
                .borrow_mut()
                .open(patient, selection, &workspace, tree.tree(), store);
        }
        self.sync_deidentify();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        window.set_regenerate_open(false);
        close_add_panels(&window);
        window.set_deid_open(true);
    }

    /// Changes the open *De-identify* dialog's state with `change`, works
    /// its dry run out again when `rerun`, and shows it. Nothing changes
    /// while a run writes.
    fn change_deidentify(&self, rerun: bool, change: impl FnOnce(&mut DeidentifyState)) {
        {
            let mut state = self.deidentify.borrow_mut();
            if !state.is_open() || state.is_running() {
                return;
            }
            change(&mut state);
            if rerun {
                state.update(&self.workspace.borrow());
            }
        }
        self.sync_deidentify();
    }

    /// Gives the *De-identify* dialog's state to the window.
    fn sync_deidentify(&self) {
        if let Some(window) = self.window.upgrade() {
            self.deidentify.borrow().sync(&window);
        }
    }

    /// Works the open *De-identify* dialog out again from the loaded files,
    /// after files were added.
    fn refresh_deidentify(&self) {
        if !self.deidentify.borrow().is_open() {
            return;
        }
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            self.deidentify
                .borrow_mut()
                .refresh(&workspace, tree.tree());
        }
        self.sync_deidentify();
    }

    /// The primary button of *De-identify*: starts a run of the files in
    /// scope ([`crate::deid_run::run`]), which writes the de-identified
    /// copies and the change report. On the desktop it runs on a thread of
    /// its own and raises `deid-run-finished` when it ends; with
    /// [`Loader::Inline`] it runs before this returns. The dialog says
    /// *Writing…* until then, and *Cancel* stops the run.
    fn run_deidentify(&self) {
        let data_dir = self.change_logs.borrow().clone();
        let input = {
            let workspace = self.workspace.borrow();
            let mut state = self.deidentify.borrow_mut();
            if !state.is_open() || state.is_running() {
                return;
            }
            state.start_run(&workspace, data_dir.as_deref())
        };
        let Ok(input) = input else {
            self.sync_deidentify();
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.deid_cancel.replace(Some(cancel.clone()));
        self.sync_deidentify();
        match self.loader {
            Loader::Inline => {
                let result = crate::deid_run::run(input, self.disk.save_fs(), &cancel);
                *self.deid_arrived.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                self.deidentify_finished();
            }
            Loader::Background => {
                let arrived = self.deid_arrived.clone();
                let weak = self.window.clone();
                let thread = std::thread::spawn(move || {
                    // De-identify is desktop-only, where the disk is the
                    // real one.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        crate::deid_run::run(input, &sigiledit_save::StdSaveFs, &cancel)
                    }))
                    .unwrap_or_else(|_| {
                        Err(crate::deid_run::RunError {
                            reason: "The run stopped unexpectedly.".to_owned(),
                            refused: Vec::new(),
                            cancelled: false,
                        })
                    });
                    *arrived.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                    let _ = weak.upgrade_in_event_loop(|window| window.invoke_deid_run_finished());
                });
                self.deid_thread.replace(Some(thread));
            }
        }
    }

    /// The window is closing: a *De-identify* run writing is cancelled, and
    /// its thread waited for, so the run removes its temporary folder, its
    /// report's temporary files and anything else it made before the
    /// process can end (requirement 7.5: a cancelled run leaves nothing).
    /// Its result is taken, so the dialog is no longer writing.
    fn stop_deidentify_run(&self) {
        if let Some(cancel) = self.deid_cancel.borrow().as_ref() {
            cancel.store(true, Ordering::SeqCst);
        }
        let thread = self.deid_thread.borrow_mut().take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
        self.deidentify_finished();
    }

    /// A run of *De-identify* ended: the dialog shows what it did.
    fn deidentify_finished(&self) {
        let result = self
            .deid_arrived
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let Some(result) = result else {
            return;
        };
        self.deid_cancel.replace(None);
        self.deid_thread.replace(None);
        self.deidentify.borrow_mut().finish_run(result);
        self.sync_deidentify();
    }

    /// ✕, *Cancel*, Esc or a click outside *De-identify*: stops a run that
    /// is writing, which then leaves nothing behind; otherwise closes the
    /// dialog.
    fn cancel_deidentify(&self) {
        if self.deidentify.borrow().is_running() {
            if let Some(cancel) = self.deid_cancel.borrow().as_ref() {
                cancel.store(true, Ordering::SeqCst);
            }
            return;
        }
        self.close_deidentify();
    }

    /// Closes *De-identify*. Nothing is saved or written.
    fn close_deidentify(&self) {
        self.deidentify.borrow_mut().close();
        if let Some(window) = self.window.upgrade() {
            window.set_deid_open(false);
        }
    }

    /// Gives the *Regenerate UIDs* dialog's state to the window.
    fn sync_regenerate(&self) {
        if let Some(window) = self.window.upgrade() {
            self.regenerate.borrow().sync(&window);
        }
    }

    /// Works the open *Regenerate UIDs* dialog out again from the loaded
    /// files, after files were added.
    fn refresh_regenerate(&self) {
        if !self.regenerate.borrow().is_open() {
            return;
        }
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            self.regenerate
                .borrow_mut()
                .refresh(&workspace, tree.tree());
        }
        self.sync_regenerate();
    }

    /// *Cancel*, Esc or a click outside *Regenerate UIDs*: closes it with
    /// nothing staged.
    fn close_regenerate(&self) {
        self.regenerate.borrow_mut().close();
        if let Some(window) = self.window.upgrade() {
            window.set_regenerate_open(false);
        }
    }

    /// *Add to pending changes*: regenerates the set's UIDs of the kinds
    /// ticked, with every reference update, as one command
    /// ([`Workspace::regenerate_uids`]), and closes the dialog. When it is
    /// refused, the dialog stays open with the reason, and nothing changes.
    fn regenerate_uids(&self) {
        let state = self.regenerate.borrow().clone();
        if !state.can_confirm() {
            return;
        }
        let result = self.command_by(None, |workspace| state.regenerate(workspace));
        if let Err(error) = result {
            self.regenerate
                .borrow_mut()
                .refuse(format!("Can't regenerate: {error}."));
            self.sync_regenerate();
            return;
        }
        self.close_regenerate();
    }

    /// Tools › Rebuild DICOMDIR…: opens *Save changes* in place with
    /// *Rebuild DICOMDIR* ticked, also with nothing pending, while a
    /// DICOMDIR was opened.
    fn open_rebuild_dicomdir(&self) -> bool {
        if self.workspace.borrow().dicomdirs().is_empty() {
            return false;
        }
        if !self.open_save_dialog_with(SaveMode::InPlace, true) {
            return false;
        }
        self.save.borrow_mut().set_rebuild_dicomdir(true);
        self.replan_save();
        true
    }

    /// Opens the *Bulk edit* dialog on `scope`, unless a value is being
    /// edited in place.
    fn open_bulk_edit(&self, scope: sigiledit_model::BulkScope) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.tags.borrow().editing().is_some() {
            return;
        }
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            self.bulk.borrow_mut().open(scope, &workspace, tree.tree());
        }
        self.sync_bulk_edit();
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        close_add_panels(&window);
        window.set_bulk_open(true);
    }

    /// *Scale MU…* in the plan view's footer: opens the *Scale MU* dialog on
    /// the plan shown, unless a value is being edited in place or MU
    /// scaling is not offered for it (5.10).
    fn open_scale_mu(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(plan) = self.tags.borrow().shown() else {
            return;
        };
        if self.tags.borrow().editing().is_some() {
            return;
        }
        let opened = self
            .scale_mu
            .borrow_mut()
            .open(plan, &self.workspace.borrow());
        if opened.is_err() {
            return;
        }
        self.sync_scale_mu();
        self.plan_view.borrow_mut().end_edit();
        self.sync_plan_angle();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        window.set_regenerate_open(false);
        window.set_arc_edit_open(false);
        window.set_shift_isocenter_open(false);
        close_structure_dialogs(&window);
        close_add_panels(&window);
        window.set_scale_mu_open(true);
    }

    /// *Shift isocenter…* in the plan view's footer: opens the *Shift
    /// isocenter* dialog on the plan shown, unless a value is being edited
    /// in place or the shift is not offered for it (5.10).
    fn open_shift_isocenter(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(plan) = self.tags.borrow().shown() else {
            return;
        };
        if self.tags.borrow().editing().is_some() {
            return;
        }
        let opened = self
            .shift_isocenter
            .borrow_mut()
            .open(plan, &self.workspace.borrow());
        if opened.is_err() {
            return;
        }
        self.sync_shift_isocenter();
        self.plan_view.borrow_mut().end_edit();
        self.sync_plan_angle();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        window.set_regenerate_open(false);
        window.set_arc_edit_open(false);
        window.set_scale_mu_open(false);
        close_structure_dialogs(&window);
        close_add_panels(&window);
        window.set_shift_isocenter_open(true);
    }

    /// Gives the *Shift isocenter* dialog's state to the window.
    fn sync_shift_isocenter(&self) {
        if let Some(window) = self.window.upgrade() {
            self.shift_isocenter.borrow().sync(&window);
        }
    }

    /// Shifts the dialog's plan's isocenter as one command and closes the
    /// dialog. When the shift is refused, the dialog stays open with the
    /// reason, and nothing changes.
    fn shift_isocenter(&self) {
        let (plan, offset) = {
            let state = self.shift_isocenter.borrow();
            let (Some(plan), Some(offset)) = (state.plan(), state.offset()) else {
                return;
            };
            (plan, offset)
        };
        let result = self.shift_isocenter_command(plan, offset, Source::User, None);
        if let Err(error) = result {
            self.shift_isocenter.borrow_mut().refuse(error.to_string());
            self.sync_shift_isocenter();
            return;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_shift_isocenter_open(false);
        }
    }

    /// Shifts the isocenter of every beam of the plan `plan` by `offset`,
    /// as one command from `source`, named with `tool` when an agent's tool
    /// asked (12.8), and shows it everywhere: what the *Shift isocenter*
    /// dialog and the `shift_isocenter` tool share (12.2).
    fn shift_isocenter_command(
        &self,
        plan: FileId,
        offset: [f64; 3],
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, sigiledit_model::IsocenterError> {
        self.command_by(tool, |workspace| {
            workspace.shift_isocenter(plan, offset, source).map(|_| ())
        })
    }

    /// Runs `make`, a workspace operation that applies one command, then
    /// names that command with `tool` when an agent's tool asked for it
    /// (12.8), and shows it everywhere. Returns the command, or why `make`
    /// refused, in which case nothing changed.
    fn command_by<E>(
        &self,
        tool: Option<&str>,
        make: impl FnOnce(&mut Workspace) -> Result<(), E>,
    ) -> Result<Command, E> {
        let command = {
            let mut workspace = self.workspace.borrow_mut();
            make(&mut workspace)?;
            name_last(&mut workspace, tool)
        };
        self.edits_changed();
        Ok(command)
    }

    /// Angle `angle` of row `index` of the plan view was clicked: edits it
    /// in place, or, for the gantry angle of an arc beam, opens the arc
    /// dialog on the beam (5.9). Nothing while a value is edited in the tag
    /// table, or for an angle that cannot be edited.
    fn click_plan_angle(&self, index: usize, angle: sigiledit_model::Angle) {
        if self.tags.borrow().editing().is_some() {
            return;
        }
        let click = self.plan_view.borrow_mut().click_angle(index, angle);
        if let Some(plan_view::AngleClick::Arc(beam)) = click {
            self.open_arc_edit(beam);
        }
        self.sync_plan_angle();
    }

    /// The angle edited in place in the plan view was entered as `text`:
    /// sets it on its beam as one command (5.5). When the text is not a
    /// number, or the edit is refused, it stays open, marked, with why, and
    /// nothing changes.
    fn commit_plan_angle(&self, text: &str) {
        let Some(plan) = self.tags.borrow().shown() else {
            return;
        };
        let Some((beam, angle)) = self.plan_view.borrow().editing() else {
            return;
        };
        let result = plan_view::parse_angle(text).and_then(|value| {
            self.set_angle_command(plan, beam, angle, value, Source::User, None)
                .map(|_| ())
        });
        match result {
            Ok(()) => {
                self.plan_view.borrow_mut().end_edit();
            }
            Err(error) => self.plan_view.borrow_mut().refuse_edit(text, &error),
        }
        self.sync_plan_angle();
    }

    /// Gives the plan view's angle edit state to the window: why the last
    /// edit was refused, and whether one is edited in place.
    fn sync_plan_angle(&self) {
        if let Some(window) = self.window.upgrade() {
            let plan = self.plan_view.borrow();
            window.set_plan_angle_message(plan.angle_message().into());
            window.set_plan_angle_editing(plan.editing().is_some());
        }
    }

    /// Opens the arc dialog on beam `beam` of the plan shown (5.9), unless
    /// its angles are not edited (5.10) or it is not an arc.
    fn open_arc_edit(&self, beam: usize) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(plan) = self.tags.borrow().shown() else {
            return;
        };
        let opened = self
            .arc_edit
            .borrow_mut()
            .open(plan, beam, &self.workspace.borrow());
        if opened.is_err() {
            return;
        }
        self.sync_arc_edit();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        window.set_regenerate_open(false);
        window.set_scale_mu_open(false);
        window.set_shift_isocenter_open(false);
        close_structure_dialogs(&window);
        close_add_panels(&window);
        window.set_arc_edit_open(true);
    }

    /// Gives the arc dialog's state to the window.
    fn sync_arc_edit(&self) {
        if let Some(window) = self.window.upgrade() {
            self.arc_edit.borrow().sync(&window);
        }
    }

    /// Makes the arc dialog's change as one command and closes the dialog.
    /// When the change is refused, the dialog stays open with the reason,
    /// and nothing changes.
    fn edit_arc(&self) {
        let (plan, beam, change, choice) = {
            let state = self.arc_edit.borrow();
            let (Some((plan, beam)), Some(change)) = (state.target(), state.change()) else {
                return;
            };
            (plan, beam, change, state.choice())
        };
        let result = self.edit_arc_command(plan, beam, change, choice, Source::User, None);
        if let Err(error) = result {
            self.arc_edit.borrow_mut().refuse(error.to_string());
            self.sync_arc_edit();
            return;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_arc_edit_open(false);
        }
    }

    /// Sets `angle` of beam `beam` of the plan `plan` to `value`, as one
    /// command from `source`, named with `tool` when an agent's tool asked
    /// (12.8), and shows it everywhere: what the plan view's angle edit and
    /// the `set_beam_angle` tool share (12.2).
    fn set_angle_command(
        &self,
        plan: FileId,
        beam: usize,
        angle: sigiledit_model::Angle,
        value: f64,
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, sigiledit_model::AngleError> {
        self.command_by(tool, |workspace| {
            workspace
                .set_angle(plan, beam, angle, value, source)
                .map(|_| ())
        })
    }

    /// Makes `change` to the gantry angles of the arc beam `beam` of the
    /// plan `plan` by `choice`, as one command from `source`, named with
    /// `tool` when an agent's tool asked (12.8), and shows it everywhere:
    /// what the arc dialog and the `set_beam_angle` tool share (12.2).
    fn edit_arc_command(
        &self,
        plan: FileId,
        beam: usize,
        change: f64,
        choice: sigiledit_model::ArcChoice,
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, sigiledit_model::AngleError> {
        self.command_by(tool, |workspace| {
            workspace
                .edit_arc(plan, beam, change, choice, source)
                .map(|_| ())
        })
    }

    /// Scales the MU of Fraction Group `group` of the plan `plan` by `mode`,
    /// as one command from `source`, named with `tool` when an agent's tool
    /// asked (12.8), and shows it everywhere: what the *Scale MU* dialog and
    /// the `scale_mu` tool share (12.2).
    fn scale_mu_command(
        &self,
        plan: FileId,
        group: usize,
        mode: sigiledit_model::ScaleMode,
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, sigiledit_model::MuError> {
        self.command_by(tool, |workspace| {
            workspace.scale_mu(plan, group, mode, source).map(|_| ())
        })
    }

    /// Gives the *Scale MU* dialog's state to the window.
    fn sync_scale_mu(&self) {
        if let Some(window) = self.window.upgrade() {
            self.scale_mu.borrow().sync(&window);
        }
    }

    /// The structure set shown and its selected structure's ROI Number,
    /// unless a value is being edited in place.
    fn selected_structure(&self) -> Option<(FileId, String)> {
        let file = self.tags.borrow().shown()?;
        if self.tags.borrow().editing().is_some() {
            return None;
        }
        let view = self.structure_view.borrow();
        let (_, structure) = view.selected()?;
        Some((file, structure.roi_number.clone()))
    }

    /// Closes every other dialog before a structure dialog opens.
    fn close_for_structure_dialog(&self, window: &AppWindow) {
        self.plan_view.borrow_mut().end_edit();
        self.sync_plan_angle();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        window.set_regenerate_open(false);
        window.set_arc_edit_open(false);
        window.set_scale_mu_open(false);
        window.set_shift_isocenter_open(false);
        close_structure_dialogs(window);
        close_add_panels(window);
    }

    /// *Rename…* in the structure set view's footer: opens the *Rename
    /// structure* dialog on the selected structure. Nothing with none
    /// selected, or while a value is being edited in place.
    fn open_rename_structure(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if !self.structure_view.borrow().footer().rename_enabled {
            return;
        }
        let Some((file, roi_number)) = self.selected_structure() else {
            return;
        };
        let opened =
            self.rename_structure
                .borrow_mut()
                .open(file, &roi_number, &self.workspace.borrow());
        if opened.is_err() {
            return;
        }
        self.sync_rename_structure();
        self.close_for_structure_dialog(&window);
        window.set_rename_structure_open(true);
    }

    /// Gives the *Rename structure* dialog's state to the window.
    fn sync_rename_structure(&self) {
        if let Some(window) = self.window.upgrade() {
            self.rename_structure.borrow().sync(&window);
        }
    }

    /// Renames the dialog's structure as one command and closes the dialog.
    /// When the rename is refused, the dialog stays open with the reason,
    /// and nothing changes.
    fn confirm_rename_structure(&self) {
        let (file, roi_number, name) = {
            let state = self.rename_structure.borrow();
            let (Some(file), Some(roi), Some(name)) =
                (state.file(), state.roi_number(), state.new_name())
            else {
                return;
            };
            (file, roi.to_owned(), name)
        };
        if let Err(error) =
            self.rename_structure_command(file, &roi_number, &name, Source::User, None)
        {
            self.rename_structure.borrow_mut().refuse(error.to_string());
            self.sync_rename_structure();
            return;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_rename_structure_open(false);
        }
    }

    /// Renames a structure as one command, named with `tool` when an
    /// agent's tool asked (12.8), and shows it everywhere: see
    /// [`Session::rename_structure`].
    fn rename_structure_command(
        &self,
        file: FileId,
        roi_number: &str,
        name: &str,
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, StructureEditError> {
        self.command_by(tool, |workspace| {
            workspace
                .rename_structure(file, roi_number, name, source)
                .map(|_| ())
        })
    }

    /// *Change color…* in the structure set view's footer: opens the
    /// *Change color* dialog on the selected structure. Nothing with none
    /// selected, for a structure with no ROI Contour item, or while a value
    /// is being edited in place.
    fn open_recolor_structure(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if !self.structure_view.borrow().footer().color_enabled {
            return;
        }
        let Some((file, roi_number)) = self.selected_structure() else {
            return;
        };
        let opened =
            self.recolor_structure
                .borrow_mut()
                .open(file, &roi_number, &self.workspace.borrow());
        if opened.is_err() {
            return;
        }
        self.sync_recolor_structure();
        self.close_for_structure_dialog(&window);
        window.set_recolor_structure_open(true);
    }

    /// Gives the *Change color* dialog's state to the window.
    fn sync_recolor_structure(&self) {
        if let Some(window) = self.window.upgrade() {
            self.recolor_structure.borrow().sync(&window);
        }
    }

    /// Recolours the dialog's structure as one command and closes the
    /// dialog. When the change is refused, the dialog stays open with the
    /// reason, and nothing changes.
    fn confirm_recolor_structure(&self) {
        let (file, roi_number, color) = {
            let state = self.recolor_structure.borrow();
            let (Some(file), Some(roi), Some(color)) =
                (state.file(), state.roi_number(), state.color())
            else {
                return;
            };
            (file, roi.to_owned(), color)
        };
        if let Err(error) =
            self.recolor_structure_command(file, &roi_number, color, Source::User, None)
        {
            self.recolor_structure
                .borrow_mut()
                .refuse(error.to_string());
            self.sync_recolor_structure();
            return;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_recolor_structure_open(false);
        }
    }

    /// Recolours a structure as one command, named with `tool` when an
    /// agent's tool asked (12.8), and shows it everywhere: see
    /// [`Session::recolor_structure`].
    fn recolor_structure_command(
        &self,
        file: FileId,
        roi_number: &str,
        color: [u8; 3],
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, StructureEditError> {
        self.command_by(tool, |workspace| {
            workspace
                .recolor_structure(file, roi_number, color, source)
                .map(|_| ())
        })
    }

    /// Scales the dialog's plan's MU as one command and closes the dialog.
    /// When the scaling is refused, the dialog stays open with the reason,
    /// and nothing changes.
    fn scale_mu(&self) {
        let (plan, group, mode) = {
            let state = self.scale_mu.borrow();
            let (Some(plan), Some(mode)) = (state.plan(), state.mode()) else {
                return;
            };
            (plan, state.group(), mode)
        };
        let result = self.scale_mu_command(plan, group, mode, Source::User, None);
        if let Err(error) = result {
            self.scale_mu.borrow_mut().refuse(error.to_string());
            self.sync_scale_mu();
            return;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_scale_mu_open(false);
        }
    }

    /// Gives the *Bulk edit* dialog's state to the window.
    fn sync_bulk_edit(&self) {
        if let Some(window) = self.window.upgrade() {
            self.bulk.borrow().sync(&window);
        }
    }

    /// Sets the dialog's value in its scope, as one command, and closes the
    /// dialog. When the set is refused, the dialog stays open with the
    /// reason, and nothing changes.
    fn bulk_edit(&self) {
        let (scope, tag, value) = {
            let state = self.bulk.borrow();
            let Some(scope) = state.scope().cloned() else {
                return;
            };
            (scope, state.tag(), state.value().to_owned())
        };
        if let Err(error) = self.bulk_at(&scope, tag, &value, Source::User, None) {
            self.bulk.borrow_mut().refuse(error.to_string());
            self.sync_bulk_edit();
            return;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_bulk_open(false);
        }
    }

    /// Sets `value` in `scope`, as one bulk edit from `source`, named with
    /// `tool` when an agent's tool asked (12.8), and shows it everywhere:
    /// what the dialog's set and the `bulk_edit` tool share (12.2).
    fn bulk_at(
        &self,
        scope: &sigiledit_model::BulkScope,
        tag: Option<u32>,
        value: &str,
        source: Source,
        tool: Option<&str>,
    ) -> Result<Command, sigiledit_model::BulkError> {
        let command = {
            let tree = self.tree.borrow();
            let mut workspace = self.workspace.borrow_mut();
            workspace.bulk_edit(tree.tree(), scope, tag, value, source)?;
            name_last(&mut workspace, tool)
        };
        self.edits_changed();
        Ok(command)
    }

    /// Every file the patient tree's selection covers, in tree order: see
    /// [`TreeState::selected_files`].
    fn selected_files(&self) -> Vec<FileId> {
        self.tree.borrow().selected_files()
    }

    /// Changes the patient dialog's state with `change`, given the
    /// workspace and its tree, and gives it to the window.
    fn with_patient_dialog(
        &self,
        change: impl FnOnce(&mut PatientDialogState, &Workspace, &sigiledit_model::PatientTree),
    ) {
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            change(
                &mut self.patient_dialog.borrow_mut(),
                &workspace,
                tree.tree(),
            );
        }
        self.sync_patient_dialog();
    }

    /// Shows the patient dialog, as `open` fills it, unless a value is
    /// being edited in place or `open` opens nothing; the *Bulk edit* and
    /// *Find and replace* dialogs, and the *Add element* and *Add missing
    /// attributes* panels, close.
    fn open_patient_dialog(
        &self,
        open: impl FnOnce(&mut PatientDialogState, &Workspace, &sigiledit_model::PatientTree) -> bool,
    ) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.tags.borrow().editing().is_some() {
            return;
        }
        let opened = {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            open(
                &mut self.patient_dialog.borrow_mut(),
                &workspace,
                tree.tree(),
            )
        };
        if !opened {
            return;
        }
        self.sync_patient_dialog();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        close_add_panels(&window);
        window.set_patient_dialog_open(true);
    }

    /// Tools › Merge Patients…: opens the dialog on the open patients.
    fn open_merge_patients(&self) {
        let enough = self.can_merge_patients();
        self.open_patient_dialog(|state, workspace, tree| {
            if enough {
                state.open_merge(workspace, tree);
            }
            enough
        });
    }

    /// Tools › Split Patient…: opens the dialog on the selected files.
    fn open_split_patient(&self) {
        let files = self.selected_files();
        self.open_patient_dialog(|state, workspace, tree| state.open_split(files, workspace, tree));
    }

    /// Tools › Move Files to Patient…: opens the dialog on the selected
    /// files.
    fn open_move_files(&self) {
        let files = self.selected_files();
        self.open_patient_dialog(|state, workspace, tree| {
            state.open_move(files, None, workspace, tree)
        });
    }

    /// Whether two patients or more are open, not counting the *(no
    /// Patient ID)* group.
    fn can_merge_patients(&self) -> bool {
        let tree = self.tree.borrow();
        tree.tree()
            .patients
            .iter()
            .filter(|patient| patient.key.is_patient())
            .count()
            >= 2
    }

    /// Gives the patient dialog's state to the window.
    fn sync_patient_dialog(&self) {
        if let Some(window) = self.window.upgrade() {
            self.patient_dialog.borrow().sync(&window);
        }
    }

    /// Applies what the patient dialog asks, as one command, and closes the
    /// dialog: the tree regroups at once, marked pending. When the command
    /// is refused, the dialog stays open with the reason, and nothing
    /// changes.
    fn apply_patient_command(&self) {
        let Some(request) = self.patient_dialog.borrow().request() else {
            return;
        };
        let result = {
            let tree = self.tree.borrow();
            let tree = tree.tree();
            let mut workspace = self.workspace.borrow_mut();
            match &request {
                PatientRequest::Merge { patients, keep } => {
                    workspace.merge_patients(tree, patients, keep, Source::User)
                }
                PatientRequest::Split { files, identity } => {
                    workspace.split_patient(tree, files, identity, Source::User)
                }
                PatientRequest::Move { files, target } => {
                    workspace.move_to_patient(tree, files, target, Source::User)
                }
            }
            .map(|_| ())
        };
        if let Err(error) = result {
            self.patient_dialog.borrow_mut().refuse(error.to_string());
            self.sync_patient_dialog();
            return;
        }
        self.edits_changed();
        if let Some(window) = self.window.upgrade() {
            window.set_patient_dialog_open(false);
        }
    }

    /// Opens the *Find and replace* dialog, unless a value is being edited
    /// in place, with Find in all files' text when it has one.
    fn open_find_replace(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.tags.borrow().editing().is_some() {
            return;
        }
        let text = self.find.borrow().query().text.trim().to_owned();
        self.replace.borrow_mut().open(&text);
        self.sync_find_replace();
        window.set_bulk_open(false);
        window.set_patient_dialog_open(false);
        close_add_panels(&window);
        window.set_replace_open(true);
    }

    /// Gives the *Find and replace* dialog's state to the window.
    fn sync_find_replace(&self) {
        if let Some(window) = self.window.upgrade() {
            self.replace.borrow().sync(&window);
        }
    }

    /// Replaces as the dialog asks, as one command, and closes the dialog.
    /// When the replace is refused, the dialog stays open with the reason,
    /// and nothing changes.
    fn find_replace(&self) {
        let query = self.replace.borrow().query().clone();
        let result = self
            .workspace
            .borrow_mut()
            .find_replace(&query, Source::User)
            .map(|_| ());
        if let Err(error) = result {
            self.replace.borrow_mut().refuse(error.to_string());
            self.sync_find_replace();
            return;
        }
        self.edits_changed();
        if let Some(window) = self.window.upgrade() {
            window.set_replace_open(false);
        }
    }

    /// Gives the panel's state to the window.
    fn sync_adding(&self) {
        if let Some(window) = self.window.upgrade() {
            self.adding.borrow().sync(&window);
        }
    }

    /// Adds what `request` asks at the panel's target, as one command, and
    /// shows it: selected, scrolled to, and its Value cell open for editing
    /// when it has a text form. The panel closes. When the add is refused,
    /// the panel stays open with the reason, and nothing changes.
    fn add(&self, request: AddRequest) {
        let Some(target) = self.adding.borrow().target().cloned() else {
            return;
        };
        let added = match self.add_at(&target, &request, Source::User, None) {
            Ok((_, added)) => added,
            Err(error) => {
                self.adding.borrow_mut().refuse(error.to_string());
                self.sync_adding();
                return;
            }
        };
        if let Some(window) = self.window.upgrade() {
            window.set_add_open(false);
        }
        let Some((index, tag)) = added else {
            return;
        };
        let node = match &target.item {
            Some(item) => item.element_at(index, tag),
            None => Some(NodePath::top(Part::Body, index, tag)),
        };
        let Some(node) = node else {
            return;
        };
        let row = self
            .tags
            .borrow_mut()
            .reveal(&self.workspace.borrow(), &node);
        self.start_edit();
        if let (Some(row), Some(window)) = (row, self.window.upgrade()) {
            window.invoke_scroll_tag_table_to_row(row as i32);
        }
    }

    /// Adds what `request` asks at `target`, as one command from `source`,
    /// named with `tool` when an agent's tool asked (12.8), and shows it
    /// everywhere: what the panel's add and the `add_element` tool share
    /// (12.2). Returns the command and the place and tag of the element
    /// asked for. The rows after each added element move on: what is open,
    /// the selection and a value being edited follow their elements.
    fn add_at(
        &self,
        target: &AddTarget,
        request: &AddRequest,
        source: Source,
        tool: Option<&str>,
    ) -> Result<(Command, Option<(usize, u32)>), sigiledit_model::AddError> {
        let command = {
            let mut workspace = self.workspace.borrow_mut();
            match request {
                AddRequest::Standard { tag, vr } => workspace.add_element(target, *tag, vr, source),
                AddRequest::Private { group, creator, vr } => {
                    workspace.add_private_element(target, *group, creator, vr, source)
                }
            }?;
            name_last(&mut workspace, tool)
        };
        let mut added = None;
        for change in &command.changes {
            if let Change::InsertElement { index, element, .. } = change {
                self.tags.borrow_mut().inserted(
                    target.file,
                    Part::Body,
                    target.item.as_ref(),
                    *index,
                );
                added = Some((*index, element.tag));
            }
        }
        self.edits_changed();
        Ok((command, added))
    }

    /// The file shown and its selected row, while no value is being edited:
    /// what Copy and the item commands act on.
    fn selected_row(&self) -> Option<(FileId, NodePath)> {
        let tags = self.tags.borrow();
        if tags.editing().is_some() {
            return None;
        }
        Some((tags.shown()?, tags.selected()?.clone()))
    }

    /// Shows `text` in the error dialog, titled `title`.
    fn show_error(&self, title: &str, text: String) {
        if let Some(window) = self.window.upgrade() {
            window.set_dictionary_error_title(title.into());
            window.set_dictionary_error_text(text.into());
            window.invoke_show_dictionary_error();
        }
    }

    /// Selects the row at `node` of the file shown, opening what is above
    /// it, and scrolls to it.
    fn reveal_row(&self, node: &NodePath) {
        let row = self
            .tags
            .borrow_mut()
            .reveal(&self.workspace.borrow(), node);
        self.sync_tag_notice();
        if let (Some(row), Some(window)) = (row, self.window.upgrade()) {
            window.invoke_scroll_tag_table_to_row(row as i32);
        }
    }

    /// Edit › Copy (Ctrl+C): copies the selected row into the app's own
    /// clipboard, in place of what it held.
    fn copy_selected(&self) {
        let Some((file, node)) = self.selected_row() else {
            return;
        };
        let copied = self.workspace.borrow().copy(file, &node);
        match copied {
            Ok(clipboard) => *self.clipboard.borrow_mut() = Some(clipboard),
            Err(why) => self.show_error("Can't copy", format!("{why}.")),
        }
        self.sync_tag_notice();
    }

    /// Edit › Paste (Ctrl+V): pastes the clipboard at the selection of the
    /// file shown. A paste between files not known to be one patient shows
    /// the warning first; a refused one shows its reason.
    fn request_paste(&self) {
        self.waiting_paste.borrow_mut().take();
        let Some(clipboard) = self.clipboard.borrow().clone() else {
            return;
        };
        let (file, selected) = {
            let tags = self.tags.borrow();
            let Some(file) = tags.shown() else {
                return;
            };
            if tags.editing().is_some() {
                return;
            }
            (file, tags.selected().cloned())
        };
        let plan = self
            .workspace
            .borrow()
            .paste_plan(&clipboard, file, selected.as_ref());
        match plan {
            Err(refused) => self.show_error("Can't paste", refused.to_string()),
            Ok(plan) => match &plan.cross_patient {
                Some(warning) => {
                    let Some(window) = self.window.upgrade() else {
                        return;
                    };
                    window.set_paste_warning_text(paste_warning_text(warning).into());
                    *self.waiting_paste.borrow_mut() = Some(plan);
                    window.invoke_show_paste_warning();
                }
                None => self.apply_paste(&plan),
            },
        }
    }

    /// *Paste anyway*: pastes what the warning asked about, planned again
    /// against the files as they are now.
    fn confirm_paste(&self) {
        let Some(waiting) = self.waiting_paste.borrow_mut().take() else {
            return;
        };
        let Some(clipboard) = self.clipboard.borrow().clone() else {
            return;
        };
        let plan =
            self.workspace
                .borrow()
                .paste_plan(&clipboard, waiting.file, waiting.selected.as_ref());
        match plan {
            Ok(plan) => self.apply_paste(&plan),
            Err(refused) => self.show_error("Can't paste", refused.to_string()),
        }
    }

    /// Applies `plan` as one command, and shows the pasted row selected and
    /// scrolled to; when the file refuses it, shows why, and nothing
    /// changes.
    fn apply_paste(&self, plan: &PastePlan) {
        let result = self
            .workspace
            .borrow_mut()
            .paste(plan, Source::User)
            .cloned();
        let command = match result {
            Ok(command) => command,
            Err(refused) => {
                self.show_error("Can't paste", refused.to_string());
                return;
            }
        };
        // What is open and the selection follow the rows the paste moved.
        let pasted = match &plan.place {
            PastePlace::Element { item } => {
                let mut added = None;
                for change in &command.changes {
                    if let Change::InsertElement { index, element, .. } = change {
                        self.tags.borrow_mut().inserted(
                            plan.file,
                            Part::Body,
                            item.as_ref(),
                            *index,
                        );
                        added = Some((*index, element.tag));
                    }
                }
                added.and_then(|(index, tag)| match item {
                    Some(item) => item.element_at(index, tag),
                    None => Some(NodePath::top(Part::Body, index, tag)),
                })
            }
            PastePlace::Item { sequence, index } => {
                self.tags.borrow_mut().item_changed(
                    plan.file,
                    sequence,
                    ItemShift::Inserted(*index),
                );
                sequence.item_at(*index)
            }
        };
        self.edits_changed();
        if let Some(node) = pasted
            && self.tags.borrow().shown() == Some(plan.file)
        {
            self.reveal_row(&node);
        }
    }

    /// Edit › Add Item, Remove Item, Move Item Up or Move Item Down, on the
    /// selected sequence or item, as one command. The item added or moved
    /// is then selected, and after a removal its sequence; when the command
    /// is refused, an error says why, and nothing changes.
    fn item_command(&self, command: ItemCommand) {
        let Some((file, node)) = self.selected_row() else {
            return;
        };
        match self.item_at(file, &node, command, Source::User, None) {
            Ok((_, shown)) => {
                if let Some(node) = shown {
                    self.reveal_row(&node);
                }
            }
            Err(error) => self.show_error(command.error_title(), error.to_string()),
        }
    }

    /// Runs the item `command` at the row `node` of `file`, as one command
    /// from `source`, named with `tool` when an agent's tool asked (12.8),
    /// and shows it everywhere: what the item commands and the item tools
    /// share (12.2). What is open, the selection and a value being edited
    /// in the sequence's items follow their items. Returns the command and
    /// the row to show after it.
    fn item_at(
        &self,
        file: FileId,
        node: &NodePath,
        command: ItemCommand,
        source: Source,
        tool: Option<&str>,
    ) -> Result<(Command, Option<NodePath>), ItemError> {
        let (applied, sequence, shift, shown) = {
            let mut workspace = self.workspace.borrow_mut();
            let place = workspace.item_place(file, node)?;
            let (shift, shown) = match command {
                ItemCommand::Add => {
                    let index = place.insert_index();
                    workspace.add_item(file, node, source)?;
                    (ItemShift::Inserted(index), place.item_node(index))
                }
                ItemCommand::Remove => {
                    workspace.remove_item(file, node, source)?;
                    (
                        ItemShift::Removed(place.selected.unwrap_or_default()),
                        Some(place.node.clone()),
                    )
                }
                ItemCommand::Move(direction) => {
                    let from = place.selected.unwrap_or_default();
                    let to = match direction {
                        ItemDirection::Up => from.saturating_sub(1),
                        ItemDirection::Down => from + 1,
                    };
                    workspace.move_item(file, node, direction, source)?;
                    (ItemShift::Moved { from, to }, place.item_node(to))
                }
            };
            (name_last(&mut workspace, tool), place.node, shift, shown)
        };
        self.tags.borrow_mut().item_changed(file, &sequence, shift);
        self.edits_changed();
        Ok((applied, shown))
    }

    /// See [`Session::undo`].
    fn undo(&self) -> bool {
        if self.persisting.get() {
            return false;
        }
        let undone = self.workspace.borrow_mut().undo().is_some();
        if undone {
            self.edits_changed();
        }
        undone
    }

    /// See [`Session::redo`].
    fn redo(&self) -> bool {
        if self.persisting.get() {
            return false;
        }
        let redone = self.workspace.borrow_mut().redo().is_some();
        if redone {
            self.edits_changed();
        }
        redone
    }

    /// See [`Session::clear_history`].
    fn clear_history(&self) {
        self.workspace.borrow_mut().clear_history();
        self.edits_changed();
    }

    /// See [`Session::open_save_dialog`] and [`Session::open_copies_dialog`]:
    /// opens the dialog in `mode`.
    fn open_save_dialog(&self, mode: SaveMode) -> bool {
        self.open_save_dialog_with(mode, false)
    }

    /// [`Inner::open_save_dialog`]; with `rebuild`, for Tools › Rebuild
    /// DICOMDIR…, also with nothing pending.
    fn open_save_dialog_with(&self, mode: SaveMode, rebuild: bool) -> bool {
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        if self.persisting.get()
            || (self.workspace.borrow().pending().is_empty() && !rebuild)
            || self.tags.borrow().editing().is_some()
        {
            return false;
        }
        let remembered = self.settings.get().copies_folder.map(canonical);
        let stale = save_dialog::stale_doses(&self.workspace.borrow());
        self.save.borrow_mut().open(
            &self.workspace.borrow(),
            self.disk.save_fs(),
            &today(),
            mode,
            remembered,
            stale,
        );
        // File › Write Copies… with files selected copies only those (story
        // 1044).
        if mode == SaveMode::Copies {
            let selected = self.tree.borrow().selected_files();
            if !selected.is_empty() {
                let mut save = self.save.borrow_mut();
                save.copy_only(selected);
                save.replan(&self.workspace.borrow(), self.disk.save_fs());
            }
        }
        window.set_save_show_dry_run(false);
        self.sync_save();
        window.set_bulk_open(false);
        window.set_replace_open(false);
        window.set_patient_dialog_open(false);
        close_add_panels(&window);
        window.set_save_open(true);
        true
    }

    /// A folder picked with *Choose…* in the *Save changes* dialog: given
    /// to the dialog by `choose`, and the save planned again; nothing when
    /// the user cancelled, and why when it cannot be used.
    fn folder_picked(
        &self,
        picked: Result<Option<PathBuf>, String>,
        choose: impl FnOnce(&mut SaveState, PathBuf),
    ) {
        match picked {
            Ok(Some(folder)) => {
                choose(&mut self.save.borrow_mut(), folder);
                self.replan_save();
            }
            Ok(None) => {}
            Err(reason) => self.show_error(FOLDER_NOT_CHOSEN, reason),
        }
    }

    /// See [`Session::open_dry_run`].
    fn open_dry_run(&self) -> bool {
        if !self.open_save_dialog(SaveMode::InPlace) {
            return false;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_save_show_dry_run(true);
        }
        true
    }

    /// After a save of `plan`: writes its change log (9.5) to the data
    /// folder, when there is one, and exports it when the plan says so.
    /// Returns why it was not written, when it was not.
    fn write_change_log(&self, plan: &sigiledit_save::SavePlan) -> Option<String> {
        let (saved, stamp) = crate::change_log::now();
        let log = ChangeLog::new(plan, &saved);
        let data_file = self
            .change_logs
            .borrow()
            .as_deref()
            .map(|dir| crate::change_log::data_file(dir, &stamp, self.disk.save_fs()));
        let result =
            sigiledit_save::write_change_log(plan, &log, data_file.as_deref(), self.disk.save_fs());
        self.sync_change_log_export();
        // A headless run's write of copies: its change log goes in the
        // run's report too (12.9).
        #[cfg(not(target_arch = "wasm32"))]
        if self.agent_save_reply.borrow().is_some()
            && let Some(journal) = self.agent_journal()
        {
            journal.update(|run| {
                run.add_copies(crate::jobs::CopiesWritten {
                    files: None,
                    log: Some(log.clone()),
                })
            });
        }
        result.err()
    }

    /// See [`Session::export_change_log`].
    fn export_change_log(&self, folder: &Path) {
        let Some(dir) = self.change_logs.borrow().clone() else {
            return;
        };
        if let Err(reason) = crate::change_log::export_newest(&dir, folder, self.disk.save_fs()) {
            self.show_error("The change log was not exported", reason);
        }
    }

    /// Enables File › Export Change Log… while a change log is kept, on the
    /// desktop.
    fn sync_change_log_export(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let kept = self
            .change_logs
            .borrow()
            .as_deref()
            .is_some_and(|dir| crate::change_log::newest(dir, self.disk.save_fs()).is_some());
        window.set_can_export_change_log(kept && !cfg!(target_arch = "wasm32"));
    }

    /// Gives the *Save changes* dialog's state to the window. While a
    /// finished save is being made lasting, the dialog says *Saving…* and
    /// takes no action, so it stays open until the save has ended.
    fn sync_save(&self) {
        if let Some(window) = self.window.upgrade() {
            self.save.borrow().sync(&window);
            let busy = self.persisting.get();
            window.set_save_busy(busy);
            if busy {
                window.set_save_primary_text(SAVING.into());
                window.set_save_can_confirm(false);
            }
        }
    }

    /// Works the dialog's plan out again, as the workspace and the disk are
    /// now, and shows it.
    fn replan_save(&self) {
        self.save
            .borrow_mut()
            .replan(&self.workspace.borrow(), self.disk.save_fs());
        self.sync_save();
    }

    /// *Reload and re-apply edits*: reads each file changed on disk again
    /// and puts the pending edits back on it, listing those that no longer
    /// fit. A file that does not read stops it, with the reason.
    fn reload_changed(&self) {
        let files = self.save.borrow().changed_files();
        let mut reloaded = false;
        for file in files {
            let result = self
                .workspace
                .borrow_mut()
                .reload_file(file, &*self.disk.files());
            match result {
                Ok(report) => {
                    reloaded = true;
                    self.save.borrow_mut().reloaded(report);
                }
                Err(error) => {
                    self.save.borrow_mut().refuse(format!("{error}."));
                    break;
                }
            }
        }
        if reloaded {
            self.edits_changed();
        }
        let error = self.save.borrow().error().to_owned();
        self.replan_save();
        if !error.is_empty() {
            self.save.borrow_mut().refuse(error);
            self.sync_save();
        }
    }

    /// The primary button: plans again with the disk as it is now, and when
    /// nothing holds the save, writes it. Each saved file is then read back
    /// and the history cleared, and the dialog closes; or, when the save
    /// fails, the dialog stays open with the file and the reason and the
    /// edits stay pending. Copies are written by
    /// [`Inner::copies_confirmed`].
    fn save_confirmed(&self) {
        if self.persisting.get() {
            return;
        }
        self.replan_save();
        let Some(plan) = self.save.borrow().plan().cloned() else {
            return;
        };
        if !plan.can_execute() {
            return;
        }
        if plan.options.mode == SaveMode::Copies {
            self.copies_confirmed(&plan);
            return;
        }
        // A journal launch recovery kept, as it could not finish or roll
        // back its save, is the only record of that save: it is set aside,
        // not overwritten by this save's.
        let store = self.recovery.borrow().store.clone();
        if let Some(store) = store
            && let Err(error) = store.set_journal_aside(SystemTime::now())
        {
            self.replan_save();
            self.save.borrow_mut().refuse(format!(
                "Couldn't save: the journal of an earlier save that did not finish is still there, \
                 and could not be set aside: {error}. No file was changed, and your edits are still pending."
            ));
            self.sync_save();
            return;
        }
        // The journal goes beside the recovery file, only in the copy that
        // holds it: the one that recovers it at its next launch.
        let journal = self
            .recovery
            .borrow()
            .store
            .as_ref()
            .map(|store| JournalSpec {
                path: store.journal_path(),
                started: SystemTime::now(),
            });
        let result = sigiledit_save::execute(
            &plan,
            &self.workspace.borrow(),
            self.disk.save_fs(),
            journal.as_ref(),
        );
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                // Files still swapped in after a rollback that failed hold
                // their edits: read back, they are not taken for a change on
                // disk by the next save.
                let files = self.disk.files();
                if !self.disk.give_up() {
                    for &file in &error.swapped {
                        let _ = self.workspace.borrow_mut().reload_saved(file, &*files);
                    }
                }
                self.closing_after_save.set(false);
                self.replan_save();
                self.save.borrow_mut().refuse(error.to_string());
                self.sync_save();
                return;
            }
        };
        if let (Some(reason), Some(journal)) = (&report.journal_kept, &journal) {
            eprintln!(
                "SigilEdit saved, but could not remove its save journal {}: {reason}. The next launch removes it.",
                journal.path.display()
            );
        }
        // The files are swapped in: the change log is written before the
        // history it is made from is cleared.
        let log_error = self.write_change_log(&plan);
        self.persist(move |inner| inner.saved(&report, log_error));
    }

    /// Makes the save just written lasting ([`Disk::persist`]), then calls
    /// `then`. When it cannot be, nothing of the save is kept: the dialog
    /// stays open with why, and the edits stay pending. Until `done` is
    /// called the dialog stays open, says *Saving…* and cannot be closed,
    /// and nothing can be edited, undone or saved again, so the save's end
    /// meets the workspace and the dialog as the save left them.
    fn persist(&self, then: impl FnOnce(&Inner) + 'static) {
        self.persisting.set(true);
        self.sync_save();
        let this = self.this.clone();
        self.disk.persist(Box::new(move |result| {
            let Some(inner) = this.upgrade() else {
                return;
            };
            inner.persisting.set(false);
            inner.sync_save();
            match result {
                Ok(()) => then(&inner),
                Err(reason) => {
                    inner.closing_after_save.set(false);
                    inner.replan_save();
                    inner.save.borrow_mut().refuse(reason);
                    inner.sync_save();
                    inner.agent_save_failed();
                }
            }
        }));
    }

    /// After a save in place of `report` is lasting: each saved file is
    /// read back and the history cleared, and the dialog closes, saying
    /// what was not read back or why the change log was not written.
    fn saved(&self, report: &sigiledit_save::SaveReport, log_error: Option<String>) {
        let files = self.disk.files();
        let mut unread = Vec::new();
        for &file in &report.written {
            let result = self.workspace.borrow_mut().reload_saved(file, &*files);
            if let Err(error) = result {
                unread.push(error.to_string());
            }
        }
        self.clear_history();
        self.agent_saved(SaveMode::InPlace, report.written.len(), log_error.is_none());
        let Some(window) = self.window.upgrade() else {
            return;
        };
        window.set_save_open(false);
        if !unread.is_empty() {
            self.closing_after_save.set(false);
            let log = log_error
                .map(|reason| format!(" The change log was not written: {reason}"))
                .unwrap_or_default();
            self.show_error(
                "Saved, but not read back",
                format!(
                    "{} Reload the files before editing them again.{log}",
                    unread.join(" ")
                ),
            );
            return;
        }
        if let Some(reason) = log_error {
            self.closing_after_save.set(false);
            self.show_error(CHANGE_LOG_NOT_WRITTEN, reason);
            return;
        }
        if self.closing_after_save.replace(false) {
            self.closed_after_save();
        }
    }

    /// The primary button in *Write copies* mode, for `plan`, which can
    /// run: writes the copies, with no journal, as they replace no original.
    /// Then the output folder is remembered, the pending edits and the undo
    /// history are dropped, every view shows the files as they are on disk,
    /// and the dialog closes, saying which copies were skipped when any
    /// were. When the write fails, the dialog stays open with the file and
    /// the reason, and the edits stay pending.
    fn copies_confirmed(&self, plan: &sigiledit_save::SavePlan) {
        let result =
            sigiledit_save::execute(plan, &self.workspace.borrow(), self.disk.save_fs(), None);
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.disk.give_up();
                self.closing_after_save.set(false);
                self.replan_save();
                self.save.borrow_mut().refuse(error.to_string());
                self.sync_save();
                return;
            }
        };
        // The change log, before the edits it is made from are dropped.
        let log_error = self.write_change_log(plan);
        let plan = plan.clone();
        self.persist(move |inner| inner.copies_written(&plan, &report, log_error));
    }

    /// After a write of copies of `plan` is lasting: see
    /// [`Inner::copies_confirmed`].
    fn copies_written(
        &self,
        plan: &sigiledit_save::SavePlan,
        report: &sigiledit_save::SaveReport,
        log_error: Option<String>,
    ) {
        if let Some(output) = plan.options.output_folder.clone() {
            self.settings
                .update(|settings| settings.copies_folder = Some(output));
        }
        if let Some(reason) = &report.left_behind {
            eprintln!("SigilEdit wrote the copies, but {reason}.");
        }
        // Copies of the selection only (story 1044): while files outside it
        // have edits, every edit stays pending, so none is lost; otherwise
        // the edits are dropped, as after any write of copies.
        let others_pending = plan.options.only_files.as_ref().is_some_and(|only| {
            self.workspace
                .borrow()
                .pending_files()
                .iter()
                .any(|id| !only.contains(id))
        });
        if others_pending {
            self.closing_after_save.set(false);
        } else {
            self.discard();
        }
        self.agent_saved(SaveMode::Copies, report.copies.len(), log_error.is_none());
        let Some(window) = self.window.upgrade() else {
            return;
        };
        window.set_save_open(false);
        if let Some(reason) = log_error {
            self.closing_after_save.set(false);
            let text = if report.skipped.is_empty() {
                reason
            } else {
                format!("{reason} {}", copies_written_text(plan, report))
            };
            self.show_error(CHANGE_LOG_NOT_WRITTEN, text);
            return;
        }
        if !report.skipped.is_empty() {
            // Shown rather than closed over, so the user sees it; with
            // nothing pending, closing again does not ask.
            self.closing_after_save.set(false);
            self.show_error("Copies written", copies_written_text(plan, report));
            return;
        }
        if self.closing_after_save.replace(false) {
            self.closed_after_save();
        }
    }

    /// The close prompt's *Save…* is done: the files being closed close,
    /// or with none, the app quits.
    fn closed_after_save(&self) {
        let closing = self.closing.borrow_mut().take();
        match closing {
            Some(files) => self.close_files(&files),
            None => self.quit(),
        }
    }

    /// Hides the window and ends the event loop: the app quits.
    fn quit(&self) {
        if let Some(window) = self.window.upgrade() {
            let _ = window.hide();
        }
        // Without a running event loop, as in tests, there is nothing to
        // end.
        let _ = slint::quit_event_loop();
    }

    /// The window is asked to close, or File › Exit was chosen (story
    /// 1046). A *De-identify* run writing is cancelled first, and waited
    /// for, so it removes what it made before the app can end. Gives
    /// whether the app can quit now: with nothing pending in any patient
    /// open. Otherwise the close prompt asks about every pending change,
    /// and the app stays open until it is answered.
    fn request_exit(&self) -> bool {
        self.stop_deidentify_run();
        self.closing.replace(None);
        if self.workspace.borrow().pending().is_empty() {
            return true;
        }
        if let Some(window) = self.window.upgrade() {
            window.set_close_prompt_files(false);
            window.invoke_show_close_prompt();
        }
        false
    }

    /// File › Close Patient (Ctrl+W) and the tree's *Close* (story 1046):
    /// closes the topmost patients, studies and series selected, at once
    /// when none of their files has a pending change. Otherwise the close
    /// prompt asks once, counting the pending changes of everything being
    /// closed: *Discard* closes them and drops those changes, *Cancel*
    /// keeps everything open. *Save…* is offered only when those are all
    /// the pending changes, as a save writes every one. Nothing while a
    /// save or a *De-identify* run is writing.
    fn close_selection(&self) {
        if self.persisting.get() || self.deidentify.borrow().is_running() {
            return;
        }
        let files = self.tree.borrow().files_to_close();
        if files.is_empty() {
            return;
        }
        let (closed, total) = {
            let workspace = self.workspace.borrow();
            (
                workspace.pending_in(&files).len(),
                workspace.pending().len(),
            )
        };
        if closed == 0 {
            self.close_files(&files);
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        self.closing.replace(Some(files));
        window
            .set_close_files_text(crate::pending::close_files_text(closed, total - closed).into());
        window.set_close_files_can_save(closed == total);
        window.set_close_prompt_files(true);
        window.invoke_show_close_prompt();
    }

    /// Closes the open files `files`, dropping their pending changes, and
    /// shows the workspace without them everywhere: the patient tree, its
    /// selection, the tag table, Graphics, the pending changes and the
    /// status bar. Nothing is written to disk.
    fn close_files(&self, files: &[FileId]) {
        self.workspace.borrow_mut().close_files(files);
        self.edits_changed();
        self.refresh_regenerate();
        self.refresh_deidentify();
    }

    /// See [`Session::discard`].
    fn discard(&self) {
        self.workspace.borrow_mut().discard();
        self.edits_changed();
    }

    /// Shows what the pending commands are now, everywhere, after a command
    /// was applied, undone or redone, or the commands were discarded: the
    /// patient tree regrouped with its pending dots, the tag table, Find in
    /// all files and Compare files run again, the *Pending changes* section,
    /// the menus' Undo and Redo, and the status bar's counts.
    fn edits_changed(&self) {
        let counts = {
            let mut tree = self.tree.borrow_mut();
            tree.rebuild(&self.workspace.borrow());
            tree.counts()
        };
        self.show_selected();
        self.rerun_find();
        self.rerun_compare();
        self.sync_pending();
        self.sync_reference_graph();
        self.sync_graphics_series();
        self.refresh_graphics_info();
        if self.reading.get() == 0
            && let Some(window) = self.window.upgrade()
        {
            window.set_status_left(counts_text(&counts).into());
        }
        self.schedule_autosave();
    }

    /// After a change to pending changes: deletes the recovery file at once
    /// when nothing is pending, and otherwise writes it after
    /// [`AUTOSAVE_DELAY`], unless a write is already due. Nothing while
    /// *Recover unsaved edits* offers the file left behind.
    fn schedule_autosave(&self) {
        let state = self.recovery.borrow();
        let Some(store) = &state.store else {
            return;
        };
        if state.offered.is_some() {
            return;
        }
        if self.workspace.borrow().pending().is_empty() {
            state.timer.stop();
            store.remove();
            return;
        }
        if !state.timer.running() {
            let this = self.this.clone();
            state
                .timer
                .start(slint::TimerMode::SingleShot, AUTOSAVE_DELAY, move || {
                    if let Some(inner) = this.upgrade() {
                        inner.autosave_now();
                    }
                });
        }
    }

    /// See [`Session::autosave_now`]. A failed write is reported on stderr
    /// and does not stop the app.
    fn autosave_now(&self) {
        let state = self.recovery.borrow();
        let Some(store) = &state.store else {
            return;
        };
        if state.offered.is_some() {
            return;
        }
        state.timer.stop();
        let record = self.workspace.borrow().recovery_record();
        let Some(record) = record else {
            store.remove();
            return;
        };
        let written = record
            .to_json()
            .map_err(|error| error.to_string())
            .and_then(|json| store.save(&json).map_err(|error| error.to_string()));
        if let Err(error) = written {
            eprintln!(
                "SigilEdit could not autosave its pending edits to {}: {error}",
                store.path().display()
            );
        }
    }

    /// See [`Session::recover_at_launch`].
    fn recover_at_launch(&self) -> bool {
        let store = self.recovery.borrow().store.clone();
        let Some(store) = store else {
            self.offer_recovery();
            return false;
        };
        let outcome = sigiledit_save::recover(&store.journal_path(), self.disk.save_fs());
        let Some(outcome) = outcome.filter(|outcome| !outcome.is_silent()) else {
            self.offer_recovery();
            return false;
        };
        if outcome.recovered == (sigiledit_save::Recovered::Finished { silent: false }) {
            // Its edits are on disk: nothing is left to recover.
            store.remove();
        }
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        let time = outcome.started.map(recovery::time_text).unwrap_or_default();
        let (title, text) = recovery::interrupted_save_message(&outcome, &time);
        window.set_interrupted_save_title(title.into());
        window.set_interrupted_save_text(text.into());
        window.invoke_show_interrupted_save();
        true
    }

    /// See [`Session::offer_recovery`].
    fn offer_recovery(&self) -> bool {
        let (store, offered) = {
            let state = self.recovery.borrow();
            (state.store.clone(), state.offered.is_some())
        };
        let Some(store) = store else {
            return false;
        };
        if offered {
            return true;
        }
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        let stored = match store.load() {
            Ok(Some(stored)) => stored,
            Ok(None) => return false,
            Err(error) => {
                // A file that is not a record can never be used, and holds
                // patient data, so it goes. One that could not be read may
                // be readable next time (antivirus, a sharing violation), so
                // it stays for the next launch.
                if matches!(error, recovery::RecoveryLoadError::Record(_)) {
                    store.remove();
                }
                self.show_error("Unsaved edits could not be recovered", error.to_string());
                return false;
            }
        };
        let summary = stored.record.summary();
        window.set_recover_message(
            recovery::recovery_message(
                &recovery::time_text(stored.modified),
                summary.edits,
                summary.patients,
            )
            .into(),
        );
        let lines: Vec<SharedString> = summary.lines.into_iter().map(Into::into).collect();
        window.set_recover_lines(ModelRc::new(VecModel::from(lines)));
        self.recovery.borrow_mut().offered = Some(stored);
        window.invoke_show_recover_edits();
        true
    }

    /// *Discard* in *Recover unsaved edits*: deletes the recovery file.
    fn discard_offered(&self) {
        let store = {
            let mut state = self.recovery.borrow_mut();
            if state.offered.take().is_none() {
                return;
            }
            state.store.clone()
        };
        if let Some(store) = store {
            store.remove();
        }
        // Anything made pending since launch is autosaved as usual.
        self.schedule_autosave();
    }

    /// *Restore edits* in *Recover unsaved edits*: reopens the record's
    /// files, puts its edits back as pending changes, shows the result
    /// everywhere and autosaves it, and lists any edit not restored.
    fn restore_offered(&self) {
        let Some(stored) = self.recovery.borrow_mut().offered.take() else {
            return;
        };
        let paths = stored.record.paths();
        let open = self.workspace.borrow().locations();
        // Read here, whatever the loader, so the edits go back on the files
        // at once. A file that does not open is listed with its edits.
        let batch = read_guarded(&paths, &*self.disk.files(), &open, open::read);
        let report = {
            let mut workspace = self.workspace.borrow_mut();
            workspace.add(batch);
            workspace.restore(&stored.record)
        };
        self.edits_changed();
        if !report.not_restored.is_empty() {
            self.show_error(
                "Some edits were not restored",
                recovery::not_restored_text(&report),
            );
        }
    }

    /// Lists pending changes again and gives them, and whether Undo and
    /// Redo can act, to the window.
    fn sync_pending(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let workspace = self.workspace.borrow();
        self.pending
            .borrow_mut()
            .refresh(&workspace, self.tree.borrow().tree());
        self.pending.borrow_mut().sync(&window);
        window.set_can_undo(workspace.can_undo());
        window.set_can_redo(workspace.can_redo());
        window.set_can_save(!workspace.pending().is_empty());
        drop(workspace);
        self.recheck();
    }

    /// Checks the open files against the bundled DICOM Standard again,
    /// pending edits included, when they changed since the results shown:
    /// after every load, command, undo, redo, discard, reload and save,
    /// which all end in [`Inner::sync_pending`]. With [`Loader::Background`]
    /// the check runs on a thread over a snapshot of the workspace, one at
    /// a time; with [`Loader::Inline`] it runs here.
    ///
    /// A change to the profiles selected checks again too, though the
    /// workspace did not change ([`Inner::choose_profile`]).
    fn recheck(&self) {
        self.publish_to_agents();
        let revision = self.workspace.borrow().revision();
        let mut state = self.compliance.borrow_mut();
        if state.running {
            state.dirty = true;
            return;
        }
        if state.results.as_ref().is_some_and(|results| {
            results.revision() == revision && *results.options() == state.options
        }) {
            return;
        }
        let options = state.options.clone();
        match self.loader {
            Loader::Inline => {
                let checked =
                    sigiledit_model::check_cached(&self.workspace.borrow(), &options, &state.cache);
                drop(state);
                self.take_checked(checked);
            }
            Loader::Background => {
                state.running = true;
                state.dirty = false;
                let snapshot = self.workspace.borrow().snapshot();
                let cache = state.cache.clone();
                let arrived = state.arrived.clone();
                let weak = self.window.clone();
                std::thread::spawn(move || {
                    // A check that panics shows nothing, but the next change
                    // checks again.
                    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        sigiledit_model::check_cached(&snapshot, &options, &cache)
                    }));
                    if let Ok(checked) = checked {
                        *arrived.lock().unwrap_or_else(|e| e.into_inner()) = Some(checked);
                    }
                    let _ = weak.upgrade_in_event_loop(|window| window.invoke_compliance_arrived());
                });
                drop(state);
                // The results shown are of an older revision or other
                // profiles: the series pills show no count until the new
                // ones arrive, as the tag table shows no warning.
                self.tree.borrow_mut().set_issue_counts(HashMap::new());
                self.sync_compliance_header();
            }
        }
    }

    /// Publishes the workspace as it is now, and the profiles selected, to
    /// the agents' read tools (12.3), while agent access is on: after
    /// every change, as [`Inner::recheck`] runs. The web build has none.
    fn publish_to_agents(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let agent = self.agent.borrow().clone();
            if let Some(agent) = agent {
                agent.publish(
                    &self.workspace.borrow(),
                    &self.compliance.borrow().options.profiles,
                );
            }
        }
    }

    /// View › Compliance, its tab, and Tools › Check Compliance…: shows the
    /// Compliance view on the files selected in the patient tree, or every
    /// open file, with the latest results.
    fn open_compliance(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let selected = self.tree.borrow().selected_files();
        self.compliance_view.borrow_mut().open(&selected);
        window.set_compliance_export_open(false);
        window.set_main_view(MainView::Compliance);
        self.sync_compliance_view();
    }

    /// *Re-check*, and Tools › Check Compliance…: checks every open file
    /// again from the start, for the profiles selected now, through the
    /// same route as after a change; the view shows the new results when
    /// they are done.
    fn recheck_compliance(&self) {
        {
            let mut state = self.compliance.borrow_mut();
            state.cache = ComplianceCache::default();
            if !state.running {
                state.results = None;
            }
        }
        self.recheck();
        self.sync_compliance_header();
    }

    /// Whether a check is under way, or the results shown are not of the
    /// workspace as it is now, with the profiles selected now.
    fn compliance_checking(&self) -> bool {
        let revision = self.workspace.borrow().revision();
        let state = self.compliance.borrow();
        state.running
            || !state.results.as_ref().is_some_and(|results| {
                results.revision() == revision && *results.options() == state.options
            })
    }

    /// Makes the Compliance view's report again from the latest results,
    /// while it is shown, and gives it to the window.
    fn sync_compliance_view(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if window.get_main_view() != MainView::Compliance {
            return;
        }
        let results = self.compliance.borrow().results.clone();
        let checking = self.compliance_checking();
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            self.compliance_view.borrow_mut().refresh(
                &workspace,
                tree.tree(),
                &tree.selected_files(),
                results.as_deref(),
                checking,
            );
        }
        self.sync_compliance_header();
    }

    /// Gives the Compliance view's texts and switches to the window, the
    /// rows staying as they are.
    fn sync_compliance_header(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let profiles = self.compliance.borrow().options.profiles.clone();
        self.compliance_view.borrow().sync(&window, &profiles);
        if self.compliance_checking() && !self.workspace.borrow().files().is_empty() {
            window.set_compliance_checking(true);
            window.set_compliance_can_export(false);
        }
    }

    /// *Go to tag* on the Compliance view's row `index`: selects its file
    /// in the patient tree and shows the Tags view at the attribute: the
    /// element that breaks the rule, the row of the attribute the file
    /// lacks, or for a rule with no warning the first element with the
    /// attribute's tag; at the file's first row when it has none.
    fn compliance_go_to_tag(&self, index: usize) {
        let target = {
            let view = self.compliance_view.borrow();
            let workspace = self.workspace.borrow();
            view.row(index)
                .map(|row| (row.file, row.target(&workspace)))
        };
        let Some((file, path)) = target else {
            return;
        };
        if let Some(window) = self.window.upgrade() {
            window.set_graph_active(false);
        }
        match path {
            Some(path) => self.reveal(BTreeSet::from([file]), file, &path),
            None => {
                self.tree
                    .borrow_mut()
                    .select(Selection::Instances(vec![file]));
                if let Some(window) = self.window.upgrade() {
                    window.set_main_view(MainView::Tags);
                }
                self.show_selected();
            }
        }
    }

    /// The fix button of the Compliance view's row `index`: adds the fix
    /// of its first warning to pending changes as one command, as the info
    /// card's Fix does. When it no longer applies, says why, and nothing
    /// changes.
    fn compliance_fix(&self, index: usize) {
        let Some((file, finding, fix)) = self
            .compliance_view
            .borrow()
            .fix(index)
            .map(|(file, finding, fix)| (file, finding.clone(), fix.clone()))
        else {
            return;
        };
        let result = sigiledit_model::apply_fix(
            &mut self.workspace.borrow_mut(),
            file,
            &finding,
            &fix,
            Source::User,
        )
        .cloned();
        match result {
            Ok(command) => self.fixed(&command, std::slice::from_ref(&finding)),
            Err(error) => self.show_error("Can't fix", error.to_string()),
        }
    }

    /// See [`Session::export_compliance_report`].
    fn export_compliance_report(&self, folder: &Path, identifiers: bool) {
        // Results of an older revision, or of other profiles, are not
        // exported as if they were of the files now.
        let results = self.compliance.borrow().results.clone();
        let Some(results) = results.filter(|_| !self.compliance_checking()) else {
            self.show_error(
                "The report was not exported",
                "The files are still being checked.".to_owned(),
            );
            return;
        };
        let report = {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            let files = self.compliance_view.borrow().files().to_vec();
            sigiledit_model::Report::new(&results, &workspace, tree.tree(), &files, identifiers)
        };
        let date = compliance_view::today();
        match compliance_view::export(&report, &date, folder, self.disk.save_fs()) {
            Ok((html, csv)) => self.show_error(
                "Report exported",
                format!(
                    "{} and {} in {}",
                    file_name(&html),
                    file_name(&csv),
                    sigiledit_model::workspace::display_path(folder)
                ),
            ),
            Err(reason) => self.show_error("The report was not exported", reason),
        }
    }

    /// A check run on its thread is done: shows its results if they are of
    /// the workspace as it is now, and checks again if it changed meanwhile.
    fn compliance_arrived(&self) {
        let arrived = {
            let mut state = self.compliance.borrow_mut();
            state.running = false;
            state.arrived.clone()
        };
        let checked = arrived.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(checked) = checked {
            self.take_checked(checked);
        }
        let dirty = std::mem::take(&mut self.compliance.borrow_mut().dirty);
        if dirty {
            self.recheck();
        }
    }

    /// Keeps `checked`'s cache, and shows its results in the tag table, the
    /// info card and the patient tree's series pills, unless the workspace
    /// changed since it was checked, as their paths may no longer match the
    /// files, or the profiles selected changed: those are dropped.
    fn take_checked(&self, (results, cache): Checked) {
        let revision = self.workspace.borrow().revision();
        {
            let mut state = self.compliance.borrow_mut();
            let current = results.revision() == revision && *results.options() == state.options;
            state.cache = cache;
            if !current {
                return;
            }
            state.results = Some(Rc::new(results));
        }
        self.show_compliance();
    }

    /// Tools › Compliance Profiles switched the profile whose id is `id` on
    /// or off (13.1): keeps the selection in the settings and checks again,
    /// so its warnings come or go at once. No file, pending change, undo
    /// step or recovery file changes.
    fn choose_profile(&self, id: &str, on: bool) {
        if let Some(profile) = Profile::from_id(id) {
            let profiles = {
                let mut state = self.compliance.borrow_mut();
                if on {
                    state.options.profiles.insert(profile);
                } else {
                    state.options.profiles.remove(&profile);
                }
                state.options.profiles.clone()
            };
            self.settings
                .update(|settings| settings.set_profiles(&profiles));
            self.recheck();
        }
        self.sync_profile_ticks();
        self.sync_compliance_view();
    }

    /// Ticks each Tools › Compliance Profiles item whose profile is
    /// selected.
    fn sync_profile_ticks(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let profiles = &self.compliance.borrow().options.profiles;
        window.set_brto_ii_ticked(profiles.contains(&Profile::BrtoIi));
        window.set_mmro_iii_ticked(profiles.contains(&Profile::MmroIii));
        window.set_tppc_ticked(profiles.contains(&Profile::Tppc));
    }

    /// Gives the latest compliance results to the tag table, the info card
    /// and the patient tree, without scrolling either.
    fn show_compliance(&self) {
        let Some(results) = self.compliance.borrow().results.clone() else {
            return;
        };
        self.tree
            .borrow_mut()
            .set_issue_counts(results.issue_counts().clone());
        self.tags
            .borrow_mut()
            .set_results(&self.workspace.borrow(), Some(results));
        self.sync_tag_notice();
        self.sync_compliance_view();
    }

    /// Compares the same files again, as the workspace has them now.
    fn rerun_compare(&self) {
        {
            let workspace = self.workspace.borrow();
            self.compare.borrow_mut().rerun(&workspace, &*workspace);
        }
        self.sync_compare();
    }

    /// Runs Find in all files' search again over the files open now, if it
    /// has searched.
    fn rerun_find(&self) {
        {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            self.find
                .borrow_mut()
                .rerun(&workspace, tree.tree(), &*workspace);
        }
        self.sync_find();
    }

    /// Selects `files` in the patient tree, goes back to the Tags view, and
    /// shows the element at `path` of `file` in the tag table, selected and
    /// scrolled to: *Select in tree*, or a double-click on a file in Find in
    /// all files.
    fn reveal(&self, files: BTreeSet<FileId>, file: FileId, path: &NodePath) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        self.tree
            .borrow_mut()
            .select(Selection::Instances(files.into_iter().collect()));
        window.set_main_view(MainView::Tags);
        self.show_selected();
        if self.tags.borrow().shown() != Some(file) {
            return;
        }
        let row = self
            .tags
            .borrow_mut()
            .reveal(&self.workspace.borrow(), path);
        self.sync_tag_notice();
        if let Some(row) = row {
            window.invoke_scroll_tag_table_to_row(row as i32);
        }
    }

    /// Writes the selected results of Find in all files to `path` as CSV;
    /// when that fails, says why. Nothing else is written.
    fn export_csv(&self, path: &std::path::Path) {
        let text = self.find.borrow().csv(&self.workspace.borrow());
        if let Err(error) = std::fs::write(path, text) {
            let Some(window) = self.window.upgrade() else {
                return;
            };
            window.set_dictionary_error_title("CSV not exported".into());
            window.set_dictionary_error_text(format!("{}: {error}", file_name(path)).into());
            window.invoke_show_dictionary_error();
        }
    }

    /// Shows the file selected in the patient tree in the tag table, back at
    /// its first row when it is another file.
    fn show_selected(&self) {
        let file = self.tree.borrow().shown_file();
        let changed = self.tags.borrow_mut().show(&self.workspace.borrow(), file);
        if let Some(window) = self.window.upgrade() {
            // The files the selection covers, for the context menu's
            // Compare….
            let files = self.tree.borrow().selected_files().len();
            window.set_tree_selected_files(i32::try_from(files).unwrap_or(i32::MAX));
            // File › Close Patient and the context menu's Close: a patient,
            // study or series is selected (story 1046).
            let can_close = self.tree.borrow().can_close();
            window.set_can_close(can_close);
            window.set_tree_close_available(can_close);
            // *Instance N of M* in the tag header: 0 of 0 with no file.
            let (index, count) = file
                .and_then(|file| self.tree.borrow().instance_position(file))
                .unwrap_or((0, 0));
            window.set_tag_instance_index(i32::try_from(index).unwrap_or(i32::MAX));
            window.set_tag_instance_count(i32::try_from(count).unwrap_or(i32::MAX));
        }
        self.reference_graph
            .borrow_mut()
            .select(self.tree.borrow().selection());
        self.sync_inspector_view();
        self.sync_tag_notice();
        if changed && let Some(window) = self.window.upgrade() {
            window.invoke_scroll_tag_table_to_top();
        }
    }

    /// The reference graph's tab, View › Reference Graph or Ctrl+5: shows
    /// the Tags view with the reference graph in the tag panel's place,
    /// built from the files as they are now.
    fn show_reference_graph(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        window.set_main_view(MainView::Tags);
        window.set_graph_active(true);
        self.sync_reference_graph();
    }

    /// Lists the workspace's image series again in the Graphics tab's
    /// select, keeping the one chosen while it is open, and the structures
    /// shown on it. While the tab is closed the overlays are not read
    /// again, and no pixels are loaded (2.3): opening it does that. While
    /// it is shown, a series is chosen and loaded when none is, as when
    /// the first image series is added or the one chosen was closed (bug
    /// 1032).
    fn sync_graphics_series(&self) {
        let shown = self.window.upgrade().is_some_and(|window| {
            matches!(
                window.get_main_view(),
                MainView::Graphics | MainView::BeamsEye
            )
        });
        self.sync_graphics_series_and(shown);
        if shown {
            self.choose_shown_graphics_series();
        }
    }

    /// With no series chosen in the Graphics tab, chooses the one it is to
    /// show, as the user would ([`Inner::choose_graphics_series`]): the
    /// series selected in the patient tree when the select lists it, else
    /// the first listed ([`crate::graphics::GraphicsState::series_to_choose`]).
    /// Its overlays are read and its pixels loaded. Nothing when a series
    /// is chosen already, loaded or loading, or none is listed (bug 1032:
    /// in 0.3.0 the select showed a series that nothing loaded, and the
    /// views kept the renderer's test slice).
    fn choose_shown_graphics_series(&self) {
        let index = {
            let tree = self.tree.borrow();
            self.graphics
                .borrow()
                .series_to_choose(tree.tree(), tree.selection())
        };
        if let Some(index) = index {
            self.choose_graphics_series(index);
        }
    }

    /// [`Inner::sync_graphics_series`], reading the overlays again only
    /// when `overlays`.
    fn sync_graphics_series_and(&self, overlays: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let index = self
            .graphics
            .borrow_mut()
            .set_series(self.tree.borrow().tree());
        window.set_graphics_series_index(i32::try_from(index).unwrap_or(0));
        window.set_beams_eye_available(self.beams_eye_available());
        crate::graphics::show_load(&self.graphics.borrow(), &window);
        crate::graphics::show_native(&self.graphics.borrow(), &window);
        if overlays {
            self.refresh_graphics_overlays();
        } else {
            self.graphics_seen.replace(None);
        }
    }

    /// What [`Inner::refresh_graphics_overlays`] must read again for the
    /// series `key`, from the files changed since it last read them, and
    /// what it reads them from now. All of it the first time, for another
    /// series, or once files were added.
    fn graphics_read(
        &self,
        key: &sigiledit_model::tree::SeriesKey,
    ) -> (crate::graphics::OverlayRead, u64, usize) {
        use crate::graphics::OverlayRead;

        let workspace = self.workspace.borrow();
        let (revision, files) = (workspace.revision(), workspace.files().len());
        let seen = self.graphics_seen.borrow();
        let Some(seen) = seen
            .as_ref()
            .filter(|seen| &seen.key == key && seen.files == files)
        else {
            return (OverlayRead::Contours, revision, files);
        };
        if seen.revision == revision {
            return (OverlayRead::Nothing, revision, files);
        }
        let edited: Vec<(FileId, bool)> = workspace
            .files()
            .iter()
            .filter(|open| open.revision() > seen.revision)
            .map(|open| {
                let rt =
                    seen.rt.contains(&open.id) || sigiledit_model::rt::kind(&open.file).is_some();
                (open.id, rt)
            })
            .collect();
        let series: Vec<FileId> = self
            .tree
            .borrow()
            .tree()
            .find_series(key)
            .map(|series| series.instances.iter().map(|i| i.id).collect())
            .unwrap_or_default();
        let shown_set = self.graphics.borrow().overlays().set();
        let read = crate::graphics::overlay_read(&edited, &series, shown_set);
        (read, revision, files)
    }

    /// Finds the RT Structure Set and the RT Dose shown on the chosen
    /// series again, from the files as they are now, pending edits included
    /// ([`crate::graphics::structures_for`], [`crate::graphics::dose_for`]),
    /// and checks them and the patient's RT Plan against the series' Frame
    /// of Reference ([`crate::graphics::frame_check`], 11.15): each is
    /// drawn only when it shares that frame, whatever the others do. The
    /// plan's beams are read again with it ([`crate::graphics::plan_for`]),
    /// so an edited angle or isocentre moves its beam (SE-75a). Then
    /// shows the Structures and Dose sections, the beam list, the check,
    /// and the Linked tags panel, and redraws the
    /// views when what they draw changed, as after a new ROI Display Color
    /// or Dose Grid Scaling. A dose shown for the first time has its pixels
    /// loaded, as the series' are. Reads only; nothing is edited or
    /// written.
    ///
    /// After an edit, what is read again depends on the files it changed
    /// ([`crate::graphics::overlay_read`]): nothing for a file that is no
    /// RT object and not of the chosen series, and the structure set's
    /// Contour Data only when the set itself or the series changed.
    fn refresh_graphics_overlays(&self) {
        use crate::graphics::OverlayRead;

        let Some(window) = self.window.upgrade() else {
            return;
        };
        let chosen = self.graphics.borrow().chosen().cloned();
        let read = match &chosen {
            Some(key) => {
                let (read, revision, files) = self.graphics_read(key);
                if read == OverlayRead::Nothing {
                    if let Some(seen) = self.graphics_seen.borrow_mut().as_mut() {
                        seen.revision = revision;
                    }
                    return;
                }
                let rt = self
                    .workspace
                    .borrow()
                    .files()
                    .iter()
                    .filter(|open| sigiledit_model::rt::kind(&open.file).is_some())
                    .map(|open| open.id)
                    .collect();
                self.graphics_seen.replace(Some(GraphicsSeen {
                    key: key.clone(),
                    revision,
                    files,
                    rt,
                }));
                read
            }
            None => {
                self.graphics_seen.replace(None);
                OverlayRead::Contours
            }
        };
        let mut keep_contours = false;
        let (shown, dose, plan, check, cbct) = match chosen {
            Some(key) => {
                let workspace = self.workspace.borrow();
                let tree = self.tree.borrow();
                // Built once for every object looked up below (PR 411's
                // review): the refresh runs after every edit.
                let index = ReferenceIndex::build(&workspace);
                let mut shown = match read {
                    OverlayRead::Contours => {
                        crate::graphics::structures_for(&workspace, &index, tree.tree(), &key)
                    }
                    _ => {
                        let set = crate::graphics::structure_set_for(
                            &workspace,
                            &index,
                            tree.tree(),
                            &key,
                        );
                        match set {
                            // The same set, not edited: its contours stay.
                            Some(set)
                                if Some(set.file) == self.graphics.borrow().overlays().set() =>
                            {
                                keep_contours = true;
                                Some(set)
                            }
                            _ => crate::graphics::structures_for(
                                &workspace,
                                &index,
                                tree.tree(),
                                &key,
                            ),
                        }
                    }
                };
                let wanted = self.graphics.borrow().wanted_plan();
                let plan = crate::graphics::plan_for(&workspace, &index, tree.tree(), &key, wanted);
                // The shown plan's own dose, so its beams are never drawn
                // over another plan's dose (PR 496's review).
                let mut dose = crate::graphics::dose_for(
                    &workspace,
                    &index,
                    tree.tree(),
                    &key,
                    plan.as_ref().map(|plan| plan.file),
                );
                let series = crate::graphics::series_frame(&workspace, &index, tree.tree(), &key);
                let check = crate::graphics::frame_check(
                    series.as_deref(),
                    shown.as_ref(),
                    dose.as_ref(),
                    plan.as_ref(),
                );
                // Each is drawn only when it shares the series' frame: a
                // mismatch of one does not hide another that matches.
                if let Some(shown) = shown.as_mut() {
                    shown.enabled &=
                        check.draws(sigiledit_model::graphics::frames::Shown::Structures);
                }
                if let Some(dose) = dose.as_mut() {
                    dose.enabled &= check.draws(sigiledit_model::graphics::frames::Shown::Dose);
                }
                let cbct = crate::graphics::is_cbct(tree.tree(), &key);
                (shown, dose, plan, check, cbct)
            }
            None => (None, None, None, Default::default(), false),
        };
        let mut changed = self.graphics.borrow_mut().set_check(check, cbct);
        changed |= match shown {
            Some(set) if keep_contours => self.graphics.borrow_mut().keep_structures(set.enabled),
            shown => self.graphics.borrow_mut().set_structures(shown),
        };
        let (dose_changed, load) = self.graphics.borrow_mut().set_dose(dose);
        changed |= dose_changed;
        // After the check: the plan's beams are drawn only when it draws it.
        changed |= self.graphics.borrow_mut().set_plan(plan);
        let pending = self.plan_pending();
        changed |= self.graphics.borrow_mut().set_plan_pending(pending);
        self.graphics
            .borrow_mut()
            .refresh_linked(&self.workspace.borrow());
        crate::graphics::show_structures(&self.graphics.borrow(), &window);
        crate::graphics::show_dose(&self.graphics.borrow(), &window);
        crate::graphics::show_beams(&self.graphics.borrow(), &window);
        crate::graphics::show_frame(&self.graphics.borrow(), &window);
        crate::graphics::show_linked(&self.graphics.borrow(), &window);
        if changed {
            crate::graphics::refresh(&self.graphics, &window);
        }
        if let Some(file) = load {
            let mode = match self.loader {
                Loader::Background => crate::graphics::LoadMode::Background,
                Loader::Inline => crate::graphics::LoadMode::Inline,
            };
            let workspace = self.workspace.borrow();
            crate::graphics::start_dose_load(
                &self.graphics,
                &window,
                file,
                &workspace,
                self.disk.files(),
                mode,
            );
        }
    }

    /// Whether View › Beam's-Eye View has a plan to show: an open photon or
    /// electron RT Plan has beams (SE-78).
    fn beams_eye_available(&self) -> bool {
        self.workspace.borrow().files().iter().any(|open| {
            sigiledit_model::rt::plan::is_editable(&open.file)
                && !sigiledit_model::rt::plan::beams(&open.file)
                    .beams
                    .is_empty()
        })
    }

    /// The pending marks of the plan the Graphics tab shows, for the
    /// beam's-eye view (SE-78): each beam with a pending edit anywhere in
    /// its item, and at each control point, each angle in force there whose
    /// element, where it is held, has one.
    fn plan_pending(&self) -> crate::graphics::bev::PlanPending {
        use sigiledit_model::rt::plan::{COLLIMATOR_ANGLE, COUCH_ANGLE, GANTRY_ANGLE};

        let graphics = self.graphics.borrow();
        let workspace = self.workspace.borrow();
        let Some((file, open)) = graphics
            .beam_layers()
            .plan()
            .and_then(|file| Some((file, workspace.get(file)?)))
        else {
            return Default::default();
        };
        let mut pending = crate::graphics::bev::PlanPending::default();
        for beam in graphics.beams() {
            let steps = beam.path.item_steps(&open.file);
            pending.beams.push(
                steps
                    .as_ref()
                    .is_some_and(|steps| workspace.has_pending_under(file, steps)),
            );
            let mut holders: [Option<bool>; 3] = [None; 3];
            let mut points = Vec::with_capacity(beam.points.len());
            for point in &beam.points {
                let item = point.path.item(&open.file);
                let steps = point.path.item_steps(&open.file);
                for (holder, tag) in
                    holders
                        .iter_mut()
                        .zip([GANTRY_ANGLE, COLLIMATOR_ANGLE, COUCH_ANGLE])
                {
                    if let (Some(item), Some(steps)) = (item, steps.as_ref())
                        && item.data_set.get(tag).is_some()
                    {
                        let path = sigiledit_dicom::ElementPath::nested(steps.clone(), tag);
                        *holder = Some(workspace.is_pending(file, &path));
                    }
                }
                points.push(holders.map(|held| held.unwrap_or(false)));
            }
            pending.angles.push(points);
        }
        pending
    }

    /// View › Beam's-Eye View, Ctrl+3, or its view tab: the beam's-eye
    /// view on the beam selected, else on the first beam of the plan the
    /// Graphics tab shows, else on the first beam of the first open plan
    /// with beams; with none, the view says so.
    fn open_beams_eye(&self) {
        use crate::graphics::bev;
        use sigiledit_model::graphics::beams::BeamSelection;

        let Some(window) = self.window.upgrade() else {
            return;
        };
        let (shown, selection) = {
            let graphics = self.graphics.borrow();
            (
                !graphics.beams().is_empty(),
                graphics.beam_layers().selection(),
            )
        };
        if shown {
            let first = BeamSelection {
                beam: 0,
                control_point: 0,
            };
            bev::open_beam(&self.graphics, &window, Some(selection.unwrap_or(first)));
            if selection.is_none() {
                self.reveal_beam_row();
            }
            return;
        }
        let first = {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            tree.tree()
                .series()
                .flat_map(|series| &series.instances)
                .filter_map(|instance| workspace.get(instance.id))
                .find_map(|open| {
                    let beams = sigiledit_model::graphics::beam_geometry::plan_beams(&open.file);
                    Some((open.id, beams.first()?.path.clone()))
                })
        };
        match first {
            Some((file, path)) => self.open_beams_eye_at(file, &path),
            None => {
                bev::open_beam(&self.graphics, &window, None);
            }
        }
    }

    /// Opens the beam's-eye view on the beam that row `node` of the RT Plan
    /// `file` lies in, at its control point when it lies in one (SE-78):
    /// the Graphics tab first shows a series of the plan's patient that
    /// shows the plan, one that shares its Frame of Reference if there is
    /// one, when it does not show it yet. The beam's item, or its control
    /// point's, is then selected in the tag tree. Nothing for a row in no
    /// beam. View only: no tag is written.
    fn open_beams_eye_at(&self, file: FileId, node: &NodePath) {
        use crate::graphics::bev;

        let Some(window) = self.window.upgrade() else {
            return;
        };
        let beams = self
            .workspace
            .borrow()
            .get(file)
            .map(|open| sigiledit_model::graphics::beam_geometry::plan_beams(&open.file))
            .unwrap_or_default();
        let Some(selection) = sigiledit_model::graphics::link::beam_selected_by(&beams, node)
        else {
            return;
        };
        if self.graphics.borrow().beam_layers().plan() != Some(file) {
            // Another plan on the same CT (bug 1032): the overlays are read
            // again for it even when its series is chosen already.
            if self.graphics.borrow_mut().want_plan(file) {
                self.graphics_seen.replace(None);
            }
            self.show_series_for_plan(file);
        }
        if self.graphics.borrow().beam_layers().plan() != Some(file) {
            bev::open_with_note(&self.graphics, &window, bev::NO_SERIES_TEXT);
            return;
        }
        bev::open_beam(&self.graphics, &window, Some(selection));
        self.reveal_beam_row();
    }

    /// Chooses in the Graphics tab an image series that shows the RT Plan
    /// `file` ([`crate::graphics::plan_for`]): the plan's CT, the series
    /// its structure set was drawn on, when it is open, so the beam's-eye
    /// view and its DRR open on it; else the first that shares the plan's
    /// Frame of Reference, else the first; none when no series shows it.
    /// Its pixels load as when the user chooses it.
    fn show_series_for_plan(&self, file: FileId) {
        let choice = {
            let workspace = self.workspace.borrow();
            let tree = self.tree.borrow();
            let index = ReferenceIndex::build(&workspace);
            let graphics = self.graphics.borrow();
            let candidates: Vec<(usize, bool, bool)> = graphics
                .series_keys()
                .iter()
                .enumerate()
                .filter_map(|(at, key)| {
                    let plan = crate::graphics::plan_for(
                        &workspace,
                        &index,
                        tree.tree(),
                        key,
                        Some(file),
                    )?;
                    (plan.file == file).then(|| {
                        let series =
                            crate::graphics::series_frame(&workspace, &index, tree.tree(), key);
                        let same = sigiledit_model::graphics::overlay::frame_of_reference_matches(
                            series.as_deref(),
                            Some(&plan.frame),
                        );
                        let referenced = !key.series_uid.is_empty()
                            && plan.series.as_deref() == Some(key.series_uid.as_str());
                        (at, same, referenced)
                    })
                })
                .collect();
            crate::graphics::series_for_plan(&candidates)
        };
        if let Some(index) = choice {
            self.choose_graphics_series(index);
        }
    }

    /// Chooses series `index` of the Graphics tab's select, as the user
    /// does: its overlays read and its pixels loaded.
    fn choose_graphics_series(&self, index: usize) {
        if let Some(window) = self.window.upgrade() {
            window.set_graphics_series_index(i32::try_from(index).unwrap_or(0));
        }
        let request = self.graphics.borrow_mut().choose(index);
        self.refresh_graphics_overlays();
        if let Some(request) = request {
            self.load_graphics_pixels(request);
        }
    }

    /// A click in a view changed what is selected there (11.14): selects
    /// its file in the patient tree, so the tag tree shows it, and its
    /// element or item in the tag tree, opening what is above it and
    /// scrolling to it; the Graphics tab stays shown. The Linked tags panel
    /// lists its tags. With nothing selected, the tag tree is left as it
    /// is. Nothing changes in the file.
    fn graphics_selection_clicked(&self) {
        let row = self
            .graphics
            .borrow()
            .selected_row(&self.workspace.borrow());
        if let Some((file, path)) = row {
            self.graphics_revealing.set(true);
            self.tree
                .borrow_mut()
                .select(Selection::Instances(vec![file]));
            self.show_selected();
            if self.tags.borrow().shown() == Some(file) {
                self.reveal_row(&path);
            }
            self.graphics_revealing.set(false);
        }
        self.show_graphics_selection();
    }

    /// The stepper's *Next* (`next`) or *Previous* was clicked (11.11,
    /// SE-77): the beam selected steps one control point, stopping at its
    /// first and last, and every view draws it there. The control point's
    /// item is then selected in the tag tree, its plan shown there, as a
    /// click in a view does, and the Linked tags panel lists it; the
    /// Graphics tab stays shown. View only: no tag is written.
    fn step_control_point(&self, next: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let direction = if next {
            sigiledit_model::graphics::stepping::Direction::Next
        } else {
            sigiledit_model::graphics::stepping::Direction::Previous
        };
        if !crate::graphics::step_control_point(&self.graphics, &window, direction) {
            return;
        }
        self.reveal_beam_row();
    }

    /// Selects the item of the beam and control point selected in the
    /// views in the tag tree, its plan shown there, as a click in a view
    /// does, and the Linked tags panel lists it; the view shown stays. View
    /// only: no tag is written.
    fn reveal_beam_row(&self) {
        let row = self.graphics.borrow().selected_beam_row();
        if let Some((file, path)) = row {
            self.graphics_revealing.set(true);
            self.tree
                .borrow_mut()
                .select(Selection::Instances(vec![file]));
            self.show_selected();
            if self.tags.borrow().shown() == Some(file) {
                self.reveal_row(&path);
            }
            self.graphics_revealing.set(false);
        }
        self.show_graphics_selection();
    }

    /// Shows the Graphics tab's selection: the Linked tags panel listed
    /// again, from the files as they are now, and the views redrawn with
    /// it highlighted.
    fn show_graphics_selection(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        self.graphics
            .borrow_mut()
            .refresh_linked(&self.workspace.borrow());
        crate::graphics::show_linked(&self.graphics.borrow(), &window);
        crate::graphics::refresh(&self.graphics, &window);
    }

    /// The tag tree's selection changed (11.14): what its selected row is
    /// in, a structure or contour of the structure set shown on the chosen
    /// series or its dose, is selected in the views and highlighted there;
    /// a row in nothing drawn there selects nothing. A row of the plan
    /// shown selects the beam and control point it is in, or no beam
    /// (SE-75a); a row of another file leaves the beam selected as it is.
    /// Not while the views' own selection is being shown in the tag tree,
    /// and only once a series is chosen in the Graphics tab.
    fn link_tag_selection(&self) {
        if self.graphics_revealing.get() || self.graphics.borrow().chosen().is_none() {
            return;
        }
        let (selected, beam) = {
            let tags = self.tags.borrow();
            let graphics = self.graphics.borrow();
            let shown = tags.shown();
            (
                shown.and_then(|file| graphics.selected_by(file, tags.selected())),
                shown.and_then(|file| graphics.beam_selected_by(file, tags.selected())),
            )
        };
        let focus = self.graphics.borrow().panel_focus();
        let beam_changed = beam.is_some_and(|beam| self.graphics.borrow_mut().select_beam(beam));
        if let Some(window) = self.window.upgrade()
            && beam_changed
        {
            // The stepper follows the control point selected (SE-77).
            crate::graphics::show_beams(&self.graphics.borrow(), &window);
        }
        let changed = self.graphics.borrow_mut().select(selected) || beam_changed;
        // A row of what is already selected still puts it in the Linked
        // tags panel.
        if changed || self.graphics.borrow().panel_focus() != focus {
            self.show_graphics_selection();
        }
    }

    /// The Linked tags panel's row `index` was given the value `text`: the
    /// edit is made as the tag table makes one, checked against the
    /// element's VR and VM, as one pending change to that one element
    /// (4.1). A value that cannot be stored is not, and the panel says why.
    fn edit_linked_tag(&self, index: usize, text: &str) {
        let Some((file, node)) = self.graphics.borrow().linked_row(index) else {
            return;
        };
        let target = self.workspace.borrow().edit_target(file, &node);
        let error = match target {
            Err(why) => Some(format!("Can't be edited: {why}.")),
            Ok(target) => {
                let mut editor = ValueEditor::start(target, node);
                editor.edited(text.to_owned());
                match editor.enter() {
                    EnterOutcome::Unchanged => None,
                    EnterOutcome::Blocked => Some(editor.message()),
                    EnterOutcome::Stage(edit) if followed_kind(&edit).is_some() => {
                        Some("This UID is edited in the Tags tab.".to_owned())
                    }
                    EnterOutcome::Stage(edit) => self
                        .apply_command(CommandKind::SetValue, vec![edit], Source::User)
                        .err()
                        .map(|error| match &error {
                            ApplyError::Edit { error, .. } => format!("Can't be stored: {error}."),
                            other => format!("Can't be stored: {other}."),
                        }),
                }
            }
        };
        self.graphics
            .borrow_mut()
            .set_linked_error(error.unwrap_or_default());
        if let Some(window) = self.window.upgrade() {
            crate::graphics::show_linked(&self.graphics.borrow(), &window);
        }
    }

    /// The Linked tags panel's *Open in Tags*: shows the Tags tab with the
    /// file of what it lists shown and its element or item selected: the
    /// selection's, or the control point's item (SE-77).
    fn open_linked_in_tags(&self) {
        let row = self
            .graphics
            .borrow()
            .linked_target(&self.workspace.borrow());
        if let Some((file, path)) = row {
            if let Some(window) = self.window.upgrade() {
                window.set_graph_active(false);
            }
            self.reveal(BTreeSet::from([file]), file, &path);
        }
    }

    /// After an edit: reads the headers of the loaded series' files again
    /// and shows what changed (title, unit, chip, values), keeping its
    /// pixels, slice, zoom and pan; after an edit to Rows, Columns or the
    /// slices' count, loads its pixels again, whether they were loaded,
    /// still loading or failed to load. Nothing changes when the edit was
    /// to another series.
    fn refresh_graphics_info(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let ids: Vec<FileId> = {
            let graphics = self.graphics.borrow();
            match (graphics.pixels(), graphics.chosen()) {
                (crate::graphics::PixelState::Loaded(pixels), _) => {
                    pixels.files.iter().map(|file| file.id).collect()
                }
                (
                    crate::graphics::PixelState::Loading { .. }
                    | crate::graphics::PixelState::Failed(_),
                    Some(key),
                ) => self.series_files(key),
                _ => return,
            }
        };
        let info =
            sigiledit_model::graphics::series::SeriesInfo::read(&self.workspace.borrow(), &ids);
        let refreshed = self.graphics.borrow_mut().refresh_info(info);
        match refreshed {
            crate::graphics::Refreshed::Unchanged => {}
            crate::graphics::Refreshed::Changed => {
                crate::graphics::refresh(&self.graphics, &window);
            }
            // Rows, Columns or the slices' count changed: the pixels are
            // decoded again with them.
            crate::graphics::Refreshed::Reload(request) => {
                crate::graphics::refresh(&self.graphics, &window);
                self.load_graphics_pixels(request);
            }
        }
    }

    /// The files of the series `key` names, as the patient tree groups
    /// them now; none when it is gone.
    fn series_files(&self, key: &sigiledit_model::tree::SeriesKey) -> Vec<FileId> {
        self.tree
            .borrow()
            .tree()
            .find_series(key)
            .map(|series| {
                series
                    .instances
                    .iter()
                    .map(|instance| instance.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Loads the pixels of the series `request` names, and only its files
    /// (2.3), through the files the session opened them with.
    fn load_graphics_pixels(&self, request: crate::graphics::PixelRequest) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let ids = self.series_files(&request.key);
        let mode = match self.loader {
            Loader::Background => crate::graphics::LoadMode::Background,
            Loader::Inline => crate::graphics::LoadMode::Inline,
        };
        let workspace = self.workspace.borrow();
        crate::graphics::start_load(
            &self.graphics,
            &window,
            request,
            &workspace,
            &ids,
            self.disk.files(),
            mode,
        );
    }

    /// Builds the reference graph again from the files as they are now,
    /// pending edits included, while its tab is the one chosen, and says
    /// whether any file is open, for the items that need one. Choosing the
    /// tab builds it again ([`Self::show_reference_graph`]).
    fn sync_reference_graph(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        window.set_has_files(!self.workspace.borrow().files().is_empty());
        if !window.get_graph_active() {
            return;
        }
        let mut state = self.reference_graph.borrow_mut();
        {
            let tree = self.tree.borrow();
            state.refresh(&self.workspace.borrow(), tree.tree(), tree.selection());
        }
        window.set_graph_count(state.header().into());
        window.set_graph_footer(state.footer().into());
        let (width, height) = state.size();
        window.set_graph_width(width);
        window.set_graph_height(height);
    }

    /// A box of the reference graph was clicked: selects its object in the
    /// patient tree, as Find's *Select in tree* does, and shows it. The
    /// graph stays on screen. A missing target selects nothing.
    fn graph_node_clicked(&self, index: usize) {
        let Some(selection) = self.reference_graph.borrow().selection_at(index) else {
            return;
        };
        self.tree.borrow_mut().select(selection);
        self.show_selected();
    }

    /// Tools › Check References…: lists every open object with a broken
    /// reference, as the files are now, and shows the dialog. Nothing
    /// changes.
    fn check_references(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let mut state = self.check_references.borrow_mut();
        state.refresh(&self.workspace.borrow(), self.tree.borrow().tree());
        window.set_check_summary(state.summary().into());
        close_add_panels(&window);
        window.invoke_show_check_references();
    }

    /// Shows the RT view for the file in the tag table at the top of the
    /// inspector, or none, and lists it again as the workspace holds the
    /// file now, pending edits included.
    fn sync_inspector_view(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let workspace = self.workspace.borrow();
        let tags = self.tags.borrow();
        let file = tags.shown().and_then(|id| workspace.get(id));
        let view = view_for(file.and_then(|file| rt::kind(&file.file)));
        let set = (view == InspectorView::StructureSet)
            .then(|| file.map(|file| structures(&file.file)))
            .flatten();
        let mut state = self.structure_view.borrow_mut();
        state.refresh(set.as_ref(), self.tree.borrow().tree(), tags.selected());
        window.set_structure_subtitle(state.subtitle().into());
        sync_structure_footer(&window, &state);
        let content = (view == InspectorView::Plan)
            .then(|| file.and_then(plan_view::content_of))
            .flatten();
        let mut plan = self.plan_view.borrow_mut();
        plan.refresh(tags.shown(), content, tags.selected());
        window.set_plan_subtitle(plan.subtitle().into());
        window.set_plan_summary(plan.is_summary());
        let footer = plan_view::edit_footer(file.filter(|_| view == InspectorView::Plan));
        window.set_plan_edits_shown(footer.shown);
        window.set_plan_mu_message(footer.mu_message.into());
        window.set_plan_isocenter_message(footer.isocenter_message.into());
        window.set_plan_angle_message(plan.angle_message().into());
        window.set_plan_angle_editing(plan.editing().is_some());
        // The referenced plans are resolved only while a dose is shown.
        let dose = (view == InspectorView::Dose)
            .then(|| {
                file.map(|file| {
                    let index = ReferenceIndex::build(&workspace);
                    (
                        dose_grid(&file.file),
                        referenced_plans(&index, &workspace, file.id),
                    )
                })
            })
            .flatten();
        // The stale-dose banner (5.7): the flags of the dose shown.
        let stale: Vec<sigiledit_model::StaleDoseInfo> = match file {
            Some(file) if view == InspectorView::Dose => sigiledit_model::stale_doses(&workspace)
                .into_iter()
                .filter(|info| info.dose == file.id)
                .collect(),
            _ => Vec::new(),
        };
        let mut dose_view = self.dose_view.borrow_mut();
        dose_view.refresh(dose);
        dose_view.set_stale(&stale);
        window.set_dose_subtitle(dose_view.subtitle().into());
        window.set_inspector_view(view);
    }

    /// A row of the plan view was clicked: shows the Tags view and selects
    /// the beam's or control point's item in the tag table, opening what is
    /// above it and scrolling to it. A leaf pair's row selects nothing.
    /// Nothing changes in the file.
    fn select_plan_row(&self, index: usize) {
        let Some(path) = self.plan_view.borrow().first_path(index) else {
            return;
        };
        if let Some(window) = self.window.upgrade() {
            window.set_main_view(MainView::Tags);
        }
        self.reveal_row(&path);
    }

    /// A row of the structure set view was clicked: shows the Tags view and
    /// selects the structure's Structure Set ROI item in the tag table,
    /// opening what is above it and scrolling to it. Nothing changes in the
    /// file.
    fn select_structure(&self, index: usize) {
        let Some(path) = self.structure_view.borrow().first_path(index) else {
            return;
        };
        if let Some(window) = self.window.upgrade() {
            window.set_main_view(MainView::Tags);
        }
        self.reveal_row(&path);
    }

    /// Tells the tag panel whether the filter matches nothing in the file
    /// shown, and its text, and gives it the info card on screen, after
    /// anything the tag table lists changed.
    fn sync_tag_notice(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let tags = self.tags.borrow();
        // Why a value could not be edited is said until the table changes.
        window.set_tag_note(Default::default());
        window.set_tag_no_matches(tags.no_matches());
        window.set_tag_filter_text(tags.filter_text().into());
        window.set_tag_card(
            tags.card()
                .map(|card| ui_card(card, tags.card_fixes()))
                .unwrap_or_default(),
        );
        // The columns make room for the tag of the deepest row listed.
        window.set_tag_deepest(tags.deepest() as i32);
        // What Edit › Edit Value and Delete Element can act on: the selected
        // row, while no value is being edited.
        let editing = tags.editing().is_some();
        let (can_edit, can_delete) = match (tags.shown(), tags.selected()) {
            (Some(file), Some(node)) if !editing => {
                let workspace = self.workspace.borrow();
                (
                    workspace.can_edit_value(file, node),
                    workspace.can_delete(file, node),
                )
            }
            _ => (false, false),
        };
        window.set_value_editing(editing);
        window.set_can_edit_value(can_edit);
        window.set_can_delete_element(can_delete);
        window.set_can_switch_to_utf8(
            tags.shown()
                .is_some_and(|file| self.workspace.borrow().can_switch_to_utf8(file)),
        );
        // What Edit › Add Element… adds to: a file is shown, no value is
        // being edited, and an element can be added where the selection is.
        window.set_can_add_element(self.add_target().is_some());
        // Edit › Add Missing Attributes… also needs the file's IOD.
        window.set_can_add_missing(self.can_add_missing());
        // Edit › Bulk Edit Selection… in the Tags view: files or a series
        // are selected in the patient tree, and no value is being edited.
        window.set_can_bulk_edit(!editing && self.tree.borrow().selection_scope().is_some());
        // Tools › Regenerate UIDs…: a series or files are selected, as for
        // bulk edit. Rebuild DICOMDIR…: a DICOMDIR was opened, on the
        // desktop.
        window.set_can_regenerate_uids(!editing && self.tree.borrow().selection_scope().is_some());
        // File › De-identify…: a patient is loaded, no value is being
        // edited, on the desktop.
        window.set_can_deidentify(
            !editing && !cfg!(target_arch = "wasm32") && {
                let tree = self.tree.borrow();
                current_patient(tree.tree(), tree.selection_scope().as_ref()).is_some()
            },
        );
        window.set_can_rebuild_dicomdir(
            !editing
                && !cfg!(target_arch = "wasm32")
                && !self.workspace.borrow().dicomdirs().is_empty(),
        );
        // Tools › Merge Patients…: two open patients or more. Split
        // Patient…: the selected files are all of one open patient. Move
        // Files to Patient…: that, and another open patient. None while a
        // value is being edited.
        let can_merge = self.can_merge_patients();
        let can_split = {
            let files = self.selected_files();
            sigiledit_model::selection_patient(self.tree.borrow().tree(), &files).is_some()
        };
        window.set_can_merge_patients(!editing && can_merge);
        window.set_can_split_patient(!editing && can_split);
        window.set_can_move_files(!editing && can_split && can_merge);
        // Copy and the item commands act on the selected row, while no value
        // is being edited.
        let (can_copy, can_add_item, can_remove_item, can_move_up, can_move_down) =
            match (tags.shown(), tags.selected()) {
                (Some(file), Some(node)) if !editing => {
                    let workspace = self.workspace.borrow();
                    (
                        workspace.can_copy(file, node),
                        workspace.can_add_item(file, node),
                        workspace.can_remove_item(file, node),
                        workspace.can_move_item(file, node, ItemDirection::Up),
                        workspace.can_move_item(file, node, ItemDirection::Down),
                    )
                }
                _ => (false, false, false, false, false),
            };
        window.set_can_copy(can_copy);
        window.set_can_add_item(can_add_item);
        window.set_can_remove_item(can_remove_item);
        window.set_can_move_item_up(can_move_up);
        window.set_can_move_item_down(can_move_down);
        // Paste: something was copied, a file is shown and no value is being
        // edited; an item needs a sequence or an item selected. Every other
        // refusal is reported, with its reason, when Paste is chosen.
        let can_paste = match (self.clipboard.borrow().as_ref(), tags.shown()) {
            (Some(clipboard), Some(file)) if !editing => {
                !clipboard.is_item()
                    || tags.selected().is_some_and(|node| {
                        !matches!(
                            self.workspace.borrow().item_place(file, node),
                            Err(ItemError::NotASequence)
                        )
                    })
            }
            _ => false,
        };
        window.set_can_paste(can_paste);
        // The field over the edited row. Its text is given when the edit
        // starts; then the field holds what the user types.
        match (tags.editing(), tags.editing_row()) {
            (Some(editor), Some(row)) => {
                window.set_tag_edit_text(editor.text().into());
                window.set_tag_edit_blocked(editor.is_blocked());
                window.set_tag_edit_warning(editor.warning().is_some());
                window.set_tag_edit_label(row.label.into());
                window.set_tag_editing_index(row.index as i32);
            }
            _ => {
                window.set_tag_edit_blocked(false);
                window.set_tag_edit_warning(false);
                window.set_tag_edit_label("".into());
                window.set_tag_editing_index(-1);
            }
        }
        // The structure set view selects the structure the selected row is
        // in, and its footer acts on it.
        {
            let mut structures = self.structure_view.borrow_mut();
            structures.select(tags.selected());
            sync_structure_footer(&window, &structures);
        }
        // The plan view selects the beam or control point the selected row
        // is in, opening its beam, and brings it into view.
        let mut plan = self.plan_view.borrow_mut();
        if let Some((top, height)) = plan
            .select(tags.selected())
            .and_then(|row| plan.row_span(row))
        {
            let request = self.plan_scrolls.get().wrapping_add(1);
            self.plan_scrolls.set(request);
            window.set_plan_scroll_top(top);
            window.set_plan_scroll_height(height);
            window.set_plan_scroll_request(request);
        }
        drop(plan);
        drop(tags);
        // The Graphics tab selects what the selected row is in (11.14).
        self.link_tag_selection();
    }

    /// Loads the private dictionary at `path` for the rest of the session
    /// and names the rows again; or, when it does not load, says why and
    /// changes nothing.
    fn load_private_dictionary(&self, path: &std::path::Path) {
        match tags::load(path, &*self.disk.files()) {
            Ok(dictionary) => {
                self.workspace
                    .borrow_mut()
                    .add_private_dictionary(dictionary);
                self.tags.borrow_mut().refresh(&self.workspace.borrow());
                self.sync_tag_notice();
                self.rerun_find();
                self.rerun_compare();
                self.sync_pending();
            }
            Err(error) => {
                let Some(window) = self.window.upgrade() else {
                    return;
                };
                window.set_dictionary_error_title("Private dictionary not loaded".into());
                window.set_dictionary_error_text(format!("{}: {error}", file_name(path)).into());
                window.invoke_show_dictionary_error();
            }
        }
    }

    fn open_paths(&self, paths: Vec<PathBuf>) {
        self.open_paths_with(paths, open::read);
    }

    /// [`Inner::open_paths`], with the files read by `read`.
    fn open_paths_with(&self, paths: Vec<PathBuf>, read: ReadFn) {
        if paths.is_empty() {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        window.set_status_left(OPENING.into());
        let open = self.workspace.borrow().locations();
        let files = self.disk.files();
        match self.loader {
            Loader::Inline => {
                let batch = read_guarded(&paths, &*files, &open, read);
                self.apply(&window, batch);
            }
            Loader::Background => {
                self.reading.set(self.reading.get() + 1);
                let arrived = self.arrived.clone();
                let weak = self.window.clone();
                std::thread::spawn(move || {
                    let batch = read_guarded(&paths, &*files, &open, read);
                    arrived
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(batch);
                    let _ = weak.upgrade_in_event_loop(|window| window.invoke_batches_arrived());
                });
            }
        }
    }

    /// Adds the batches read in the background.
    fn take_arrived(&self) {
        let batches = std::mem::take(&mut *self.arrived.lock().unwrap_or_else(|e| e.into_inner()));
        let Some(window) = self.window.upgrade() else {
            return;
        };
        for batch in batches {
            self.reading.set(self.reading.get().saturating_sub(1));
            self.apply(&window, batch);
        }
    }

    /// Adds `batch` to the workspace, groups the patient tree again, shows
    /// the counts, and the Files skipped dialog when anything was skipped.
    /// Adding drops files already open, so two opens read at the same time
    /// load a file once.
    fn apply(&self, window: &AppWindow, batch: LoadBatch) -> OpenReport {
        let report = self.workspace.borrow_mut().add(batch);
        let mut tree = self.tree.borrow_mut();
        tree.rebuild(&self.workspace.borrow());
        let counts = tree.counts();
        drop(tree);
        self.show_selected();
        self.rerun_find();
        self.sync_pending();
        self.sync_reference_graph();
        self.sync_graphics_series();
        self.refresh_regenerate();
        self.refresh_deidentify();
        window.set_status_left(status_text(&counts, &report, self.reading.get() > 0).into());
        if !report.skipped.is_empty() {
            show_skipped(window, &report);
        }
        report
    }
}

/// The latest pending command of `workspace`, just applied, named with
/// `tool`, the agent tool that asked for it, when one did (12.8).
fn name_last(workspace: &mut Workspace, tool: Option<&str>) -> Command {
    if let Some(tool) = tool {
        workspace.name_tool_of_last(tool);
    }
    workspace
        .pending()
        .last()
        .expect("a command was just applied")
        .clone()
}

/// The agent's tag tools and save (12.4, 12.7): the desktop only.
#[cfg(not(target_arch = "wasm32"))]
impl Inner {
    /// Runs the edit `op` of the agent tool `tool` as the matching UI
    /// action runs it, with the same checks, as one command from
    /// [`Source::Agent`] named with the tool, and shows it everywhere
    /// (12.2, 12.8). An agent never writes against a warning, and its UID
    /// edit changes no reference (4.1). Returns what the edit did, or why
    /// it was refused, in which case nothing changed.
    fn agent_edit(
        &self,
        tool: &'static str,
        op: crate::agent::edit_tools::EditOp,
    ) -> crate::agent::view::EditAnswer {
        use crate::agent::edit_tools::{EditOp, EditOutcome, NewElement, Note, Skipped};
        // The values an RT command's title quotes, for masking (12.11).
        const BEAM_SEQUENCE: u32 = 0x300A_00B0;
        const BEAM_NAME: u32 = 0x300A_00C2;
        const RT_PLAN_LABEL: u32 = 0x300A_0002;
        const STRUCTURE_SET_ROI_SEQUENCE: u32 = 0x3006_0020;
        const ROI_NAME: u32 = 0x3006_0026;
        const RT_ROI_OBSERVATIONS_SEQUENCE: u32 = 0x3006_0080;
        const ROI_OBSERVATION_LABEL: u32 = 0x3006_0085;
        if self.persisting.get() {
            return Err(
                "A save is under way in SigilEdit. Try again once it has ended.".to_owned(),
            );
        }
        // The dialog's dry run lists what its save writes (9.4): no agent
        // edit lands under it unseen (12.7).
        if self
            .window
            .upgrade()
            .is_some_and(|window| window.get_save_open())
        {
            return Err(crate::agent::edit_tools::SAVE_DIALOG_OPEN.to_owned());
        }
        let named = Some(tool);
        let mut skipped = None;
        let mut title_source = None;
        let mut notes = Vec::new();
        let command = match op {
            EditOp::Set { file, path, value } => {
                let edit = {
                    let workspace = self.workspace.borrow();
                    let node = agent_node(&workspace, file, &path)?;
                    let target = workspace
                        .edit_target(file, &node)
                        .map_err(|why| format!("{why}. Nothing was changed."))?;
                    if target.text == value {
                        return Err(
                            "The element already holds this value. Nothing was changed.".to_owned()
                        );
                    }
                    target
                        .stage(&value, false)
                        .map_err(|error| error.reason())?
                };
                self.apply_named(CommandKind::SetValue, vec![edit], Source::Agent, named)
                    .map_err(|error| match &error {
                        ApplyError::Edit { error, .. } => format!("Can't be stored: {error}."),
                        other => format!("Can't be stored: {other}."),
                    })?
            }
            EditOp::Add {
                file,
                into,
                element,
            } => {
                let target = {
                    let workspace = self.workspace.borrow();
                    let item = match &into {
                        Some(into) => {
                            let node = agent_node(&workspace, file, into)?;
                            if !node.is_item() {
                                return Err(format!(
                                    "into must name an item, such as {into}[1]. Nothing was added."
                                ));
                            }
                            Some(node)
                        }
                        None => None,
                    };
                    workspace
                        .add_target(file, item.as_ref())
                        .map_err(|why| format!("{why}. Nothing was added."))?
                };
                let request = match element {
                    NewElement::Standard { tag, vr } => AddRequest::Standard {
                        tag,
                        vr: match vr {
                            Some(vr) => vr,
                            None => dictionary_vr(tag)?,
                        },
                    },
                    NewElement::Private { group, creator, vr } => {
                        AddRequest::Private { group, creator, vr }
                    }
                };
                self.add_at(&target, &request, Source::Agent, named)
                    .map_err(|error| error.to_string())?
                    .0
            }
            EditOp::Delete { file, path } => {
                let edit =
                    {
                        let workspace = self.workspace.borrow();
                        let node = agent_node(&workspace, file, &path)?;
                        let tags = self.tags.borrow();
                        if tags.shown() == Some(file) && tags.editing().is_some() {
                            return Err(
                                "The user is editing a value of this file in SigilEdit. Try \
                                    again once they have finished. Nothing was deleted."
                                    .to_owned(),
                            );
                        }
                        let path = workspace
                        .can_delete(file, &node)
                        .then(|| workspace.get(file).and_then(|open| node.element_path(&open.file)))
                        .flatten()
                        .ok_or_else(|| {
                            format!(
                                "{path} can't be deleted: SigilEdit deletes only the first element \
                                 with a tag in its data set, never an item, the top-level Pixel \
                                 Data, the Transfer Syntax UID or an element of a deflated file. \
                                 Nothing was deleted."
                            )
                        })?;
                        Edit::delete_element(file, path)
                    };
                // As the UI's delete does, the selection in the file ends.
                if self.tags.borrow().shown() == Some(file) {
                    let workspace = self.workspace.borrow();
                    self.tags.borrow_mut().clear_selection(&workspace);
                }
                self.apply_named(CommandKind::DeleteElement, vec![edit], Source::Agent, named)
                    .map_err(|error| match &error {
                        ApplyError::Edit { error, .. } => format!("Can't be deleted: {error}."),
                        other => format!("Can't be deleted: {other}."),
                    })?
            }
            EditOp::AddItem { file, path } => {
                let node = agent_node(&self.workspace.borrow(), file, &path)?;
                self.item_at(file, &node, ItemCommand::Add, Source::Agent, named)
                    .map_err(|error| format!("{error}"))?
                    .0
            }
            EditOp::RemoveItem { file, path } => {
                let item_command = ItemCommand::Remove;
                let node = agent_node(&self.workspace.borrow(), file, &path)?;
                self.item_at(file, &node, item_command, Source::Agent, named)
                    .map_err(|error| format!("{error}"))?
                    .0
            }
            EditOp::Bulk { files, tag, value } => {
                let scope = sigiledit_model::BulkScope::Files(files.clone());
                {
                    let workspace = self.workspace.borrow();
                    if let Some(missing) = files.iter().find(|id| workspace.get(**id).is_none()) {
                        return Err(format!(
                            "No open file has file_id {}. list_series gives the file_ids.",
                            missing.0
                        ));
                    }
                    let tree = self.tree.borrow();
                    let plan = workspace.bulk_plan(tree.tree(), &scope, Some(tag), &value);
                    skipped = Some(Skipped {
                        missing: plan.missing,
                        unchanged: plan.unchanged,
                        not_editable: plan.not_editable,
                        blocked: plan.blocked.len(),
                    });
                }
                self.bulk_at(&scope, Some(tag), &value, Source::Agent, named)
                    .map_err(|error| error.to_string())?
            }
            EditOp::SetAngle {
                file,
                beam,
                angle,
                value,
            } => {
                title_source = Some(vec![BEAM_SEQUENCE, BEAM_NAME]);
                self.set_angle_command(file, beam, angle, value, Source::Agent, named)
                    .map_err(|error| error.to_string())?
            }
            EditOp::EditArc {
                file,
                beam,
                change,
                choice,
            } => {
                title_source = Some(vec![BEAM_SEQUENCE, BEAM_NAME]);
                self.edit_arc_command(file, beam, change, choice, Source::Agent, named)
                    .map_err(|error| error.to_string())?
            }
            EditOp::ShiftIsocenter { file, offset } => {
                title_source = Some(vec![RT_PLAN_LABEL]);
                self.shift_isocenter_command(file, offset, Source::Agent, named)
                    .map_err(|error| error.to_string())?
            }
            EditOp::ScaleMu { file, group, mode } => {
                title_source = Some(vec![RT_PLAN_LABEL]);
                self.scale_mu_command(file, group, mode, Source::Agent, named)
                    .map_err(|error| error.to_string())?
            }
            EditOp::RenameStructure {
                file,
                roi_number,
                name,
            } => {
                title_source = Some(vec![STRUCTURE_SET_ROI_SEQUENCE, ROI_NAME]);
                // What the rename leaves, read before it, as the dialog
                // reads it: a label kept is said in words.
                let kept = self
                    .workspace
                    .borrow()
                    .structure_edit_view(file, &roi_number)
                    .ok()
                    .and_then(|view| sigiledit_model::label_kept(&view.targets, &name));
                let command = self
                    .rename_structure_command(file, &roi_number, &name, Source::Agent, named)
                    .map_err(|error| error.to_string())?;
                if let Some(text) = kept {
                    notes.push(Note {
                        text,
                        source: Some(vec![RT_ROI_OBSERVATIONS_SEQUENCE, ROI_OBSERVATION_LABEL]),
                    });
                }
                command
            }
            EditOp::RecolorStructure {
                file,
                roi_number,
                color,
            } => {
                title_source = Some(vec![STRUCTURE_SET_ROI_SEQUENCE, ROI_NAME]);
                self.recolor_structure_command(file, &roi_number, color, Source::Agent, named)
                    .map_err(|error| error.to_string())?
            }
            EditOp::RegenerateUids { files, kinds } => {
                // The dialog's default state: no duplicate reference
                // picked, no shared UID given to the files outside the set.
                self.command_by(named, |workspace| {
                    workspace
                        .regenerate_uids(
                            &files,
                            kinds,
                            &sigiledit_model::DuplicatePicks::default(),
                            &sigiledit_model::JoinedUids::default(),
                            Source::Agent,
                        )
                        .map(|_| ())
                })
                .map_err(|error| format!("Can't regenerate: {error}."))?
            }
        };
        let workspace = self.workspace.borrow();
        let mut outcome = EditOutcome::of(&workspace, &command);
        outcome.skipped = skipped;
        outcome.title_source = title_source;
        outcome.notes = notes;
        Ok(outcome)
    }

    /// `dry_run`: what a save of the pending edits would do now, as the
    /// *Regenerate UIDs* dialog's *Dry run* works it out: in place, or
    /// copies where in place is not available; with `spec`'s regeneration
    /// first, on a copy of the workspace. Nothing is staged or written.
    fn agent_dry_run(
        &self,
        spec: crate::agent::rt_tools::DryRunSpec,
    ) -> crate::agent::view::DryRunAnswer {
        use sigiledit_save::{Availability, SaveOptions, plan};
        let workspace = self.workspace.borrow();
        let mut preview;
        let shown: &Workspace = match spec.regenerate {
            Some((files, kinds)) => {
                preview = workspace.clone();
                preview
                    .regenerate_uids(
                        &files,
                        kinds,
                        &sigiledit_model::DuplicatePicks::default(),
                        &sigiledit_model::JoinedUids::default(),
                        Source::Agent,
                    )
                    .map_err(|error| format!("Can't regenerate: {error}."))?;
                &preview
            }
            None => &workspace,
        };
        let mut options = SaveOptions::new(&today());
        // As the Save changes dialog's dry run counts them (5.7).
        options.stale_doses = save_dialog::stale_doses(shown);
        let fs = self.disk.save_fs();
        if plan(shown, &options, fs).availability(SaveMode::InPlace) != Availability::Available {
            options.mode = SaveMode::Copies;
        }
        Ok(plan(shown, &options, fs).dry_run())
    }

    /// `deidentify`: the run the *De-identify* dialog would start for
    /// `spec`, into `output`, set up and checked by the dialog's own state
    /// ([`DeidentifyState`]) without a window: its blockers refuse what the
    /// dialog refuses. No saved values are read or written, and no copy of
    /// the report is kept in the data folder. Nothing is written here.
    fn agent_deid(
        &self,
        spec: crate::agent::rt_tools::DeidSpec,
        output: PathBuf,
    ) -> crate::agent::view::DeidAnswer {
        let workspace = self.workspace.borrow();
        let tree = self.tree.borrow();
        let tree = tree.tree();
        let mut state = DeidentifyState::new();
        let selection = match &spec.files {
            Some(files) => {
                if let Some(missing) = files.iter().find(|id| workspace.get(**id).is_none()) {
                    return Err(format!(
                        "No open file has file_id {}. list_series gives the file_ids.",
                        missing.0
                    ));
                }
                Some(sigiledit_model::BulkScope::Files(files.clone()))
            }
            None => None,
        };
        let patient = match (spec.patient, &selection) {
            (Some(index), None) => tree
                .patients
                .get(index)
                .map(|patient| patient.key.clone())
                .ok_or_else(|| format!("No patient {index}. list_patients gives the handles."))?,
            (None, Some(_)) => current_patient(tree, selection.as_ref())
                .ok_or_else(|| "No patient is open.".to_owned())?,
            _ => return Err("Give patient or file_ids, not both.".to_owned()),
        };
        state.open(patient, selection, &workspace, tree, None);
        if let Some(files) = &spec.files {
            state.choose_scope(1);
            // The agent's tool stays on one patient; the dialog can span
            // several (story 1044).
            if state.scope_index() != 1
                || state.files().len() != files.len()
                || state.spans_patients()
            {
                return Err(
                    "file_ids must all be files of one patient. Nothing was written.".to_owned(),
                );
            }
        }
        crate::agent::rt_tools::configure_deid(&mut state, &spec)?;
        state.update(&workspace);
        state.set_output_folder(output);
        state.start_run(&workspace, None)
    }

    /// Where each file with pending edits lies: its path on disk, or its
    /// zip archive's. What an agent's save in place would write (12.10).
    fn pending_paths(&self) -> Vec<PathBuf> {
        let workspace = self.workspace.borrow();
        let mut paths: Vec<PathBuf> = workspace
            .pending_files()
            .into_iter()
            .filter_map(|id| workspace.get(id))
            .map(|open| match &open.location {
                Location::Disk(path) => path.clone(),
                Location::ZipEntry { archive, .. } => archive.clone(),
            })
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// What the *Agent asks to save* prompt says of the save an agent asks
    /// for: refused while a save runs, and with nothing pending.
    fn agent_ask_save(&self) -> Result<crate::agent::SaveSummary, String> {
        if self.persisting.get() {
            return Err("A save is under way in SigilEdit. Nothing else was saved.".to_owned());
        }
        crate::agent::SaveSummary::of(&self.workspace.borrow())
            .ok_or_else(|| crate::agent::NOTHING_PENDING.to_owned())
    }

    /// *Approve save*: saves the pending edits in `mode`, copies to
    /// `folder`, through the app's one save, the *Save changes* dialog's, as
    /// its primary button would with the default options; the dialog stays
    /// closed. `reply` is answered once the save has ended: with what was
    /// written, or with why nothing was, the dialog then open to show the
    /// user why, and the edits still pending.
    fn agent_save(
        &self,
        mode: SaveMode,
        folder: Option<PathBuf>,
        reply: std::sync::mpsc::Sender<crate::agent::view::SaveAnswer>,
    ) {
        if self.persisting.get() {
            let _ = reply.send(Err(
                "A save is under way in SigilEdit. Nothing else was saved.".to_owned(),
            ));
            return;
        }
        if self.workspace.borrow().pending().is_empty() {
            let _ = reply.send(Err(crate::agent::NOTHING_PENDING.to_owned()));
            return;
        }
        let remembered = match mode {
            SaveMode::Copies => folder.map(canonical),
            SaveMode::InPlace => self.settings.get().copies_folder.map(canonical),
        };
        let stale = save_dialog::stale_doses(&self.workspace.borrow());
        self.save.borrow_mut().open(
            &self.workspace.borrow(),
            self.disk.save_fs(),
            &today(),
            mode,
            remembered,
            stale,
        );
        if self.save.borrow().mode() != mode {
            let reason = self.save.borrow().in_place_reason();
            let _ = reply.send(Err(format!(
                "SigilEdit cannot save these files in place: {reason} Nothing was written; ask \
                 for copies instead."
            )));
            return;
        }
        self.sync_save();
        *self.agent_save_reply.borrow_mut() = Some(reply);
        self.save_confirmed();
        if !self.persisting.get() {
            self.agent_save_failed();
        }
    }

    /// The agent's approved save ended without writing: its agent is told
    /// why, and the *Save changes* dialog opens on it, so the user sees why
    /// too. Nothing when no agent's save is running.
    fn agent_save_failed(&self) {
        let Some(reply) = self.agent_save_reply.borrow_mut().take() else {
            return;
        };
        let reason = {
            let save = self.save.borrow();
            match save.error() {
                "" => "the save needs the user's attention in the Save changes dialog.".to_owned(),
                error => error.to_owned(),
            }
        };
        let _ = reply.send(Err(format!(
            "SigilEdit did not save: {reason} The edits are still pending."
        )));
        if let Some(journal) = self.agent_journal() {
            journal.update(|run| {
                run.failure
                    .get_or_insert_with(|| format!("Copies not written: {reason}"));
            });
        }
        if let Some(window) = self.window.upgrade() {
            window.set_save_show_dry_run(false);
            window.set_save_open(true);
        }
    }

    /// The agent's approved save is written, in `mode`: `files` files, and
    /// the change log when `logged`. Nothing when no agent's save is
    /// running.
    fn agent_saved(&self, mode: SaveMode, files: usize, logged: bool) {
        if self.agent_save_reply.borrow().is_some()
            && let Some(journal) = self.agent_journal()
        {
            journal.update(|run| match run.copies.last_mut() {
                Some(last) if last.files.is_none() => last.files = Some(files),
                _ => run.add_copies(crate::jobs::CopiesWritten {
                    files: Some(files),
                    log: None,
                }),
            });
        }
        if let Some(reply) = self.agent_save_reply.borrow_mut().take() {
            let _ = reply.send(Ok(crate::agent::edit_tools::SaveOutcome {
                mode,
                files_written: files,
                change_log_written: logged,
            }));
        }
    }

    /// Window › Job History: reads the history in the data folder again,
    /// and opens the dialog on it.
    fn open_job_history(&self) {
        let store = self
            .change_logs
            .borrow()
            .as_deref()
            .map(crate::jobs::JobStore::in_data_dir);
        self.job_history.borrow_mut().load(store);
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let now = chrono::Local::now().fixed_offset();
        let rows = crate::job_history::rows(self.job_history.borrow().records(), now);
        window.set_job_rows(ModelRc::new(VecModel::from(rows)));
        window.set_job_history_open(true);
    }

    /// A row's *Report*: opens the report of the job at `index`.
    fn open_job_report(&self, index: i32) {
        let report = usize::try_from(index)
            .ok()
            .and_then(|index| self.job_history.borrow().report(index));
        if let Some(report) = report {
            self.links.open(&report.to_string_lossy());
        }
    }

    /// The headless run's journal (12.9); `None` with the window.
    fn agent_journal(&self) -> Option<Arc<crate::agent::headless::RunJournal>> {
        self.agent.borrow().as_ref()?.view().journal()
    }

    /// *Review changes*: shows pending changes, in the inspector, opening
    /// it when collapsed.
    fn agent_review(&self) {
        if let Some(window) = self.window.upgrade() {
            window.set_inspector_collapsed(false);
            window.invoke_layout_changed();
        }
    }
}

/// The web build has no agents: nothing to answer.
#[cfg(target_arch = "wasm32")]
impl Inner {
    fn agent_save_failed(&self) {}
    fn agent_saved(&self, _: SaveMode, _: usize, _: bool) {}
}

/// The row `path` names in the open file `file`, as the agent tools read
/// it.
#[cfg(not(target_arch = "wasm32"))]
fn agent_node(workspace: &Workspace, file: FileId, path: &str) -> Result<NodePath, String> {
    let open = workspace.get(file).ok_or_else(|| {
        format!(
            "No open file has file_id {}. list_series gives the file_ids.",
            file.0
        )
    })?;
    tags::parse_path(&open.file, path)
}

/// The one VR the dictionary gives the standard element `tag`; refused,
/// naming them, when it gives several, as the panel then asks for one.
#[cfg(not(target_arch = "wasm32"))]
fn dictionary_vr(tag: u32) -> Result<String, String> {
    let vrs = sigiledit_standard::element(tag)
        .map(|row| row.vr.clone())
        .unwrap_or_default();
    match vrs.as_slice() {
        [vr] => Ok(vr.clone()),
        [] => Err(format!(
            "{} can't be added here. Nothing was added.",
            tags::rows::tag_text(tag)
        )),
        several => Err(format!(
            "{} can be {}: give its vr. Nothing was added.",
            tags::rows::tag_text(tag),
            several.join(" or ")
        )),
    }
}

/// `folder` as the opened files' paths are written, links resolved, so a
/// copy is never planned in place of an opened file reached another way;
/// `folder` itself when it cannot be resolved, as when it does not exist
/// yet.
fn canonical(folder: PathBuf) -> PathBuf {
    std::fs::canonicalize(&folder).unwrap_or(folder)
}

/// The title of the message when what was picked could not be opened, as
/// when the browser refused it.
const NOT_OPENED: &str = "Couldn't open";

/// The title of the message when a folder picked with *Choose…* in the
/// *Save changes* dialog cannot be used.
const FOLDER_NOT_CHOSEN: &str = "Folder not chosen";

/// The title of the message when a save was written but its change log
/// was not (9.5).
const CHANGE_LOG_NOT_WRITTEN: &str = "Saved, but the change log was not written";

/// The *Save changes* dialog's primary button while a finished save is
/// still being written to the user's folders (the web build).
const SAVING: &str = "Saving…";

/// The most skipped files *Copies written* names.
const SKIPPED_NAMED: usize = 10;

/// *Copies written*, after a write of copies some were skipped from:
/// *Wrote 3 copies to ‹folder›. Skipped 2 files whose names were taken:
/// CT_1.dcm, CT_2.dcm.*
fn copies_written_text(
    plan: &sigiledit_save::SavePlan,
    report: &sigiledit_save::SaveReport,
) -> String {
    let folder = plan
        .options
        .output_folder
        .as_deref()
        .map(sigiledit_model::workspace::display_path)
        .unwrap_or_default();
    let mut names: Vec<String> = report
        .skipped
        .iter()
        .take(SKIPPED_NAMED)
        .map(|(_, path)| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    let more = report.skipped.len().saturating_sub(SKIPPED_NAMED);
    if more > 0 {
        names.push(format!("and {more} more"));
    }
    format!(
        "Wrote {} to {folder}. Skipped {} whose {} taken: {}.",
        count_text(report.copies.len(), "copy", "copies"),
        count_text(report.skipped.len(), "file", "files"),
        if report.skipped.len() == 1 {
            "name was"
        } else {
            "names were"
        },
        names.join(", ")
    )
}

/// Today in local time, `YYYY-MM-DD`: the day a backup folder is named for.
fn today() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        chrono::Local::now().format("%Y-%m-%d").to_string()
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::today()
    }
}

/// How an open reads its paths from `files`, given the locations already
/// open.
type ReadFn = fn(&[PathBuf], &dyn FileSource, &HashSet<Location>) -> LoadBatch;

/// `read(paths, files, open)`, or, when it panics (a bug in reading or
/// parsing), every path given skipped as *Could not read file*. So an open
/// always ends: *Opening…* clears, and the Files skipped dialog lists what
/// did not open instead of the open being lost.
fn read_guarded(
    paths: &[PathBuf],
    files: &dyn FileSource,
    open: &HashSet<Location>,
    read: ReadFn,
) -> LoadBatch {
    // A panic leaves nothing of `files` or `open` half changed: the read
    // only reads them.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(paths, files, open)))
        .unwrap_or_else(|_| LoadBatch {
            loaded: Vec::new(),
            skipped: paths
                .iter()
                .map(|path| Skipped {
                    location: Location::Disk(
                        files.canonical(path).unwrap_or_else(|_| path.clone()),
                    ),
                    reason: OpenSkipReason::CouldNotRead,
                })
                .collect(),
            root: open::root(paths, files),
            dicomdirs: Vec::new(),
        })
}

/// One of the item commands of the Edit menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemCommand {
    /// Add Item.
    Add,
    /// Remove Item.
    Remove,
    /// Move Item Up or Move Item Down.
    Move(ItemDirection),
}

impl ItemCommand {
    /// The title of the error when the command is refused.
    fn error_title(self) -> &'static str {
        match self {
            ItemCommand::Add => "Can't add the item",
            ItemCommand::Remove => "Can't remove the item",
            ItemCommand::Move(_) => "Can't move the item",
        }
    }
}

/// The cross-patient warning's text, naming both patients.
fn paste_warning_text(warning: &CrossPatient) -> String {
    format!(
        "Copied from {}. Pasting it into {}'s file mixes two patients' data.",
        warning.from, warning.into
    )
}

/// The body of *Switch file to UTF-8?*: `file` is the file's name, and
/// `charset` its character set as [`charset_label`] names it.
fn utf8_confirm_text(file: &str, charset: &str) -> String {
    format!(
        "{file} is stored in {charset}. Every text value will be rewritten in UTF-8 \
         (ISO_IR 192) and will read the same. This is one pending change; nothing is written \
         until you save."
    )
}

/// The last part of `path`, or all of it when it has none.
fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The status bar's left text after an open: the workspace's patients,
/// studies, series and instances, or *No files open*, then the skipped
/// files when there are any, and when the open found nothing new, that.
/// While other opens are still being read, [`OPENING`].
pub fn status_text(counts: &WorkspaceCounts, report: &OpenReport, still_reading: bool) -> String {
    if still_reading {
        return OPENING.to_owned();
    }
    let mut text = counts_text(counts);
    if report.found == 0 {
        text.push_str(&format!(
            " · no new files in {}",
            sigiledit_model::workspace::display_path(&report.root)
        ));
    }
    text
}

/// The workspace's patients, studies, series and instances, or *No files
/// open*, then the skipped files when there are any.
fn counts_text(counts: &WorkspaceCounts) -> String {
    let mut parts = if counts.instances == 0 {
        vec!["No files open".to_owned()]
    } else {
        vec![
            count_text(counts.patients, "patient", "patients"),
            count_text(counts.studies, "study", "studies"),
            count_text(counts.series, "series", "series"),
            count_text(counts.instances, "instance", "instances"),
        ]
    };
    if counts.skipped > 0 {
        parts.push(format!("{} skipped", group_thousands(counts.skipped)));
    }
    parts.join(" · ")
}

/// Fills in and shows the Files skipped dialog for `report`.
fn show_skipped(window: &AppWindow, report: &OpenReport) {
    let rows: Vec<SkippedRow> = skipped::rows(report)
        .into_iter()
        .map(|row| SkippedRow {
            name: row.name.into(),
            reason: row.reason.into(),
        })
        .collect();
    window.set_skipped_title(skipped::title(report.skipped.len()).into());
    window.set_skipped_summary(skipped::summary(report).into());
    window.set_skipped_rows(ModelRc::new(VecModel::from(rows)));
    window.set_skipped_list_text(skipped::list_text(report).into());
    window.invoke_show_files_skipped();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{SessionDir, exists, open_session};
    use sigiledit_model::StdFs;
    use sigiledit_save::StdSaveFs;
    use slint::Model;
    use std::path::Path;

    #[test]
    fn a_read_that_panics_ends_the_open_and_lists_what_did_not_open() {
        let dir = SessionDir::new("read-panics");
        let session = open_session(Rc::default());
        let paths = vec![dir.path("patient/ct"), dir.path("patient/rt")];
        session
            .inner
            .open_paths_with(paths.clone(), |_, _, _| panic!("a bug in reading"));
        let window = session.window();
        assert_ne!(window.get_status_left(), OPENING);
        assert_eq!(window.get_status_left(), "No files open · 2 skipped");
        assert!(exists(window, "Files skipped"));
        assert!(exists(window, "2 files skipped"));
        assert_eq!(session.inner.workspace.borrow().skipped_count(), 2);

        // The same guard on the background thread's read.
        let batch = read_guarded(&paths, &StdFs, &HashSet::new(), |_, _, _| {
            panic!("a bug in reading")
        });
        assert!(batch.loaded.is_empty());
        assert_eq!(
            batch.skipped,
            paths
                .iter()
                .map(|path| Skipped {
                    location: Location::Disk(path.clone()),
                    reason: OpenSkipReason::CouldNotRead,
                })
                .collect::<Vec<_>>()
        );
        assert_eq!(batch.root, dir.path("patient"));
        // A read that does not panic is passed through.
        let batch = read_guarded(&paths, &StdFs, &HashSet::new(), open::read);
        assert!(!batch.loaded.is_empty());
    }

    /// The small session, opened, with ct-001.dcm's Patient's Name set to
    /// `EDITED^NAME` through the session, as the UI and an agent do.
    fn edited(test: &str) -> (SessionDir, Session) {
        let session = open_session(Rc::default());
        crate::test_support::unfold_inspector(&session);
        edited_on(test, session)
    }

    /// [`edited`], on `session`.
    fn edited_on(test: &str, session: Session) -> (SessionDir, Session) {
        let dir = SessionDir::new(test);
        session.open_paths(vec![dir.path("patient")]);
        let ct = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct,
                    sigiledit_model::ElementPath::top(0x0010_0010),
                    "EDITED^NAME",
                )],
                Source::User,
            )
            .unwrap();
        (dir, session)
    }

    fn click_tree_row(session: &Session, label: &str) {
        let index = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with(label))
            .unwrap_or_else(|| panic!("a tree row {label:?}"))
            .index;
        session.window().invoke_tree_row_clicked(index);
    }

    fn name_row(session: &Session) -> crate::ui::TagTableRow {
        session
            .window()
            .get_tag_rows()
            .iter()
            .find(|row| row.tag == "(0010,0010)")
            .expect("the Patient's Name row")
    }

    // @req-4.3: a pending edit reads old → new in the tag table, and the
    // selected row stays selected.
    #[test]
    fn a_pending_edit_is_marked_in_the_tag_table() {
        let (_dir, session) = edited("marks-tags");
        click_tree_row(&session, "ct-001.dcm");
        let row = name_row(&session);
        assert!(row.pending);
        assert_eq!(row.old_value, test_corpus::PATIENT_NAME);
        assert_eq!(row.value, "EDITED^NAME");
        assert!(!row.selected);
        // Scrolled into view, the row reads out as pending, old → new.
        let table = crate::test_support::find(session.window(), "Tag table");
        let (at, size) = (table.absolute_position(), table.size());
        let label = "(0010,0010) Patient's Name, pending";
        for _ in 0..20 {
            if exists(session.window(), label) {
                break;
            }
            session.window().window().dispatch_event(
                slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(
                        at.x + size.width / 2.0,
                        at.y + size.height / 2.0,
                    ),
                    delta_x: 0.0,
                    delta_y: -84.0,
                },
            );
            slint::platform::update_timers_and_animations();
        }
        let element = crate::test_support::find(session.window(), label);
        assert_eq!(
            element.accessible_value().as_deref(),
            Some(format!("{} → EDITED^NAME", test_corpus::PATIENT_NAME).as_str())
        );
        // Other rows are not marked.
        let marked = session
            .window()
            .get_tag_rows()
            .iter()
            .filter(|row| row.pending)
            .count();
        assert_eq!(marked, 1);

        session.window().invoke_tag_row_clicked(row.index);
        let row = name_row(&session);
        assert!(row.selected && row.pending);

        // Undone, the row reads the value on disk again.
        assert!(session.undo());
        let row = name_row(&session);
        assert!(!row.pending);
        assert_eq!(row.value, test_corpus::PATIENT_NAME);
        assert!(row.selected);
    }

    // The patient tree marks the series that holds the edited file.
    #[test]
    fn a_series_with_a_pending_edit_has_the_pending_dot() {
        let (_dir, session) = edited("marks-tree");
        let rows: Vec<_> = session.window().get_tree_rows().iter().collect();
        let pending: Vec<&str> = rows
            .iter()
            .filter(|row| row.dot == crate::ui::TreeDot::Pending)
            .map(|row| row.label.as_str())
            .collect();
        assert_eq!(pending, ["CT-Sim · 3 instances"]);
        assert!(exists(
            session.window(),
            "CT-Sim · 3 instances, CT, pending"
        ));
        session.discard();
        assert!(
            session
                .window()
                .get_tree_rows()
                .iter()
                .all(|row| row.dot != crate::ui::TreeDot::Pending)
        );
    }

    /// The issues of the open file named `name`, in the latest results.
    fn issues_of(session: &Session, name: &str) -> usize {
        let id = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == name)
            .unwrap()
            .id;
        session.compliance().unwrap().file_issue_count(id)
    }

    // @req-13.0 @unit: the checks run when files load and again after each
    // change to pending changes, undo included.
    #[test]
    fn the_checks_run_again_after_each_change() {
        let (_dir, session) = edited("compliance-rerun");
        let current = |session: &Session| {
            session.compliance().unwrap().revision() == session.workspace().revision()
        };
        assert!(current(&session));
        let before = issues_of(&session, "ct-001.dcm");
        let ct = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct,
                    sigiledit_model::ElementPath::top(0x0008_0020),
                    "2026-01-01",
                )],
                Source::User,
            )
            .unwrap();
        assert!(current(&session));
        assert_eq!(issues_of(&session, "ct-001.dcm"), before + 1);
        // The series pill counts it.
        let series = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.label.starts_with("CT-Sim"))
            .unwrap();
        assert!(series.issues as usize > before);
        assert_eq!(
            series.issues_tooltip.as_str(),
            sigiledit_model::tree::labels::compliance_issues_text(series.issues as usize)
        );
        session.undo();
        assert!(current(&session));
        assert_eq!(issues_of(&session, "ct-001.dcm"), before);
    }

    // @req-13.0 @unit: results checked at an older revision are not shown;
    // a check that ran while the workspace changed is run again.
    #[test]
    fn stale_results_are_dropped_and_the_check_runs_again() {
        let (_dir, session) = edited("compliance-stale");
        let older = session.workspace().snapshot();
        session.undo();
        let shown = session.compliance().unwrap();
        assert_eq!(shown.revision(), session.workspace().revision());
        // What a check of the files before the undo found.
        let stale = sigiledit_model::check_cached(
            &older,
            &CheckOptions::default(),
            &ComplianceCache::default(),
        );
        assert_ne!(stale.0.revision(), session.workspace().revision());
        session.inner.take_checked(stale);
        assert!(Rc::ptr_eq(&session.compliance().unwrap(), &shown));

        // As if a check on its thread came back stale while the workspace
        // changed again.
        let stale = sigiledit_model::check_cached(
            &older,
            &CheckOptions::default(),
            &ComplianceCache::default(),
        );
        {
            let mut state = session.inner.compliance.borrow_mut();
            state.running = true;
            *state.arrived.lock().unwrap() = Some(stale);
        }
        session.redo();
        assert!(session.inner.compliance.borrow().dirty);
        session.inner.compliance_arrived();
        let state = session.inner.compliance.borrow();
        assert!(!state.running && !state.dirty);
        assert_eq!(
            state.results.as_ref().unwrap().revision(),
            session.workspace().revision()
        );
    }

    /// (0008,0090) Referring Physician's Name, Type 2.
    const REFERRING_PHYSICIAN: u32 = 0x0008_0090;

    /// The small session, opened, with Referring Physician's Name deleted
    /// from its three CT files as one command, and ct-001.dcm shown. Returns
    /// the CT files' ids, ct-001.dcm first.
    fn without_referring_physician(test: &str) -> (SessionDir, Session, Vec<FileId>) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let mut cts: Vec<(String, FileId)> = session
            .workspace()
            .files()
            .iter()
            .filter(|f| f.location.file_name().starts_with("ct-"))
            .map(|f| (f.location.file_name(), f.id))
            .collect();
        cts.sort();
        let cts: Vec<FileId> = cts.into_iter().map(|(_, id)| id).collect();
        assert_eq!(cts.len(), 3);
        session
            .apply(
                CommandKind::DeleteElement,
                cts.iter()
                    .map(|&ct| {
                        Edit::delete_element(
                            ct,
                            sigiledit_model::ElementPath::top(REFERRING_PHYSICIAN),
                        )
                    })
                    .collect(),
                Source::User,
            )
            .unwrap();
        click_tree_row(&session, "ct-001.dcm");
        assert_eq!(session.shown_file(), Some(cts[0]));
        (dir, session, cts)
    }

    /// The tag table's row of Referring Physician's Name: its *(missing)*
    /// row, or the element's, never the row its deletion leaves.
    fn referring_row(session: &Session) -> Option<crate::ui::TagTableRow> {
        session
            .window()
            .get_tag_rows()
            .iter()
            .find(|row| row.tag == "(0008,0090)" && !row.deleted)
    }

    fn has_referring_physician(session: &Session, file: FileId) -> bool {
        session
            .workspace()
            .get(file)
            .unwrap()
            .file
            .body
            .get(REFERRING_PHYSICIAN)
            .is_some()
    }

    // @req-13.2 @unit: Fix on the card's warning adds one pending change in
    // one file; the warning goes, and undo brings it back; nothing is
    // written to disk.
    #[test]
    fn fix_on_the_card_adds_one_pending_change() {
        let (_dir, session, cts) = without_referring_physician("fix-card");
        let path = match &session.workspace().get(cts[0]).unwrap().location {
            Location::Disk(path) => path.clone(),
            other => panic!("{other:?}"),
        };
        let on_disk = std::fs::read(&path).unwrap();
        let window = session.window();
        let row = referring_row(&session).expect("the missing row");
        assert!(row.missing);
        window.invoke_tag_row_clicked(row.index);
        let card = window.get_tag_card();
        let fixes: Vec<crate::ui::TagCardFix> = card.fixes.iter().collect();
        assert_eq!(fixes.len(), 1, "{fixes:?}");
        assert_eq!(fixes[0].label, "Add empty");
        assert_eq!(fixes[0].all_label, crate::tag_card::FIX_ALL_LABEL);

        window.invoke_tag_fix(fixes[0].entry);
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 2);
        let fix = pending.last().unwrap();
        assert_eq!(fix.kind, CommandKind::AddMissing);
        assert_eq!(fix.changes.len(), 1);
        assert_eq!(fix.files(), BTreeSet::from([cts[0]]));
        assert!(has_referring_physician(&session, cts[0]));
        assert!(!has_referring_physician(&session, cts[1]));
        // The row is the element now, still selected with its card, which
        // names no issue and offers no fix.
        let row = referring_row(&session).unwrap();
        assert!(!row.missing && row.selected && row.pending);
        let card = window.get_tag_card();
        assert_eq!(card.fixes.row_count(), 0);
        assert!(!card.compliance_warn, "{}", card.compliance);
        // Nothing is written to disk.
        assert_eq!(std::fs::read(&path).unwrap(), on_disk);

        // One undo removes it, and the warning is back.
        assert!(session.undo());
        assert!(!has_referring_physician(&session, cts[0]));
        assert!(referring_row(&session).unwrap().missing);
        assert_eq!(session.workspace().pending().len(), 1);
    }

    // @req-13.2 @unit: "Fix all of this kind" says first how many elements,
    // files and patients it changes, then fixes every file as one command
    // that one undo reverts.
    #[test]
    fn fix_all_of_this_kind_asks_then_fixes_every_file() {
        let (_dir, session, cts) = without_referring_physician("fix-all");
        let window = session.window();
        let row = referring_row(&session).unwrap();
        window.invoke_tag_row_clicked(row.index);
        let entry = window.get_tag_card().fixes.row_data(0).unwrap().entry;
        window.invoke_tag_fix_all(entry);
        assert!(
            window
                .get_fix_all_text()
                .starts_with("Add empty changes 3 elements in 3 files of 1 patient."),
            "{}",
            window.get_fix_all_text()
        );
        // Nothing changes until it is confirmed.
        assert_eq!(session.workspace().pending().len(), 1);

        window.invoke_fix_all_confirmed();
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 2);
        let fix = pending.last().unwrap();
        assert_eq!(fix.kind, CommandKind::AddMissing);
        assert_eq!(fix.changes.len(), 3);
        assert_eq!(fix.files(), cts.iter().copied().collect::<BTreeSet<_>>());
        for &ct in &cts {
            assert!(has_referring_physician(&session, ct));
        }
        assert!(!referring_row(&session).unwrap().missing);
        // A second confirmation, with nothing asked, does nothing.
        window.invoke_fix_all_confirmed();
        assert_eq!(session.workspace().pending().len(), 2);

        assert!(session.undo());
        for &ct in &cts {
            assert!(!has_referring_physician(&session, ct));
        }
        assert_eq!(session.workspace().pending().len(), 1);
    }

    /// The small session, opened in a session of its own on `settings`.
    fn opened_with(test: &str, settings: SharedSettings) -> (SessionDir, Session) {
        let dir = SessionDir::new(test);
        let session = crate::test_support::open_session_with_settings(settings);
        session.open_paths(vec![dir.path("patient")]);
        (dir, session)
    }

    /// The findings of IHE-RO profile rules in `file`, in the latest results.
    fn profile_issues(session: &Session, file: FileId) -> usize {
        session
            .compliance()
            .unwrap()
            .of_file(file)
            .filter(|result| result.rule.origin != sigiledit_model::Origin::Dicom)
            .map(|result| result.findings().len())
            .sum()
    }

    /// The ✓ of BRTO-II, MMRO-III and TPPC in Tools › Compliance Profiles.
    fn profile_ticks(session: &Session) -> [bool; 3] {
        let window = session.window();
        [
            window.get_brto_ii_ticked(),
            window.get_mmro_iii_ticked(),
            window.get_tppc_ticked(),
        ]
    }

    /// The pill count of the series whose label starts with `label`.
    fn series_issues(session: &Session, label: &str) -> i32 {
        session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.label.starts_with(label))
            .unwrap()
            .issues
    }

    // @req-13.1 @req-13.2 @unit: switching a profile on adds its warnings to
    // the tag table, the info card and the series pill at once, and
    // switching it off removes them; no file, pending change or undo step
    // changes.
    #[test]
    fn switching_a_profile_adds_and_removes_its_warnings_at_once() {
        let (dir, session) = opened_with("profile-switch", SharedSettings::load(None));
        let window = session.window();
        assert!(
            session.compliance_profiles().is_empty(),
            "none on first run"
        );
        assert_eq!(profile_ticks(&session), [false; 3]);
        let plan = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
        let path = dir.path("patient/rt/rtplan-01.dcm");
        let bytes = std::fs::read(&path).unwrap();
        let revision = session.workspace().revision();
        let dicom = issues_of(&session, "rtplan-01.dcm");
        assert_eq!(profile_issues(&session, plan), 0);
        let pill = series_issues(&session, "RTPLAN");
        show_file(&session, plan);
        let labels = |session: &Session| -> Vec<String> {
            session
                .window()
                .get_tag_rows()
                .iter()
                .map(|row| row.issue_label.to_string())
                .filter(|label| !label.is_empty())
                .collect()
        };
        assert!(!labels(&session).contains(&"Profile rule".to_owned()));

        window.invoke_choose_profile("TPPC".into(), true);
        assert_eq!(
            session.compliance_profiles(),
            BTreeSet::from([Profile::Tppc])
        );
        assert_eq!(profile_ticks(&session), [false, false, true]);
        let added = profile_issues(&session, plan);
        assert!(added > 0);
        assert_eq!(issues_of(&session, "rtplan-01.dcm"), dicom + added);
        assert_eq!(series_issues(&session, "RTPLAN"), pill + added as i32);
        assert!(labels(&session).contains(&"Profile rule".to_owned()));
        // The card of a flagged row names the rule and its IHE-RO source.
        let row = window
            .get_tag_rows()
            .iter()
            .find(|row| row.issue_label == "Profile rule")
            .unwrap();
        window.invoke_tag_row_clicked(row.index);
        let card = window.get_tag_card();
        assert!(
            card.compliance.contains("IHE-RO TPPC · RO TF-3 § "),
            "{}",
            card.compliance
        );
        assert!(card.compliance_warn);
        // Nothing changed but the warnings.
        assert!(session.workspace().pending().is_empty());
        assert_eq!(session.workspace().revision(), revision);
        assert!(!window.get_can_undo() && !window.get_can_save());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        // A second profile adds its own, independently of the first.
        window.invoke_choose_profile("BRTO-II".into(), true);
        assert_eq!(profile_ticks(&session), [true, false, true]);
        assert!(profile_issues(&session, plan) > added);
        window.invoke_choose_profile("BRTO-II".into(), false);
        assert_eq!(profile_issues(&session, plan), added);

        window.invoke_choose_profile("TPPC".into(), false);
        assert!(session.compliance_profiles().is_empty());
        assert_eq!(profile_ticks(&session), [false; 3]);
        assert_eq!(profile_issues(&session, plan), 0);
        assert_eq!(issues_of(&session, "rtplan-01.dcm"), dicom);
        assert_eq!(series_issues(&session, "RTPLAN"), pill);
        assert!(!labels(&session).contains(&"Profile rule".to_owned()));
        assert!(session.workspace().pending().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        // An id that is not offered changes nothing.
        window.invoke_choose_profile("CDEB".into(), true);
        assert!(session.compliance_profiles().is_empty());
        assert_eq!(profile_ticks(&session), [false; 3]);
    }

    // @req-13.1 @unit: with no profile selected, an info card says it was
    // checked against DICOM alone; with profiles, it names them.
    #[test]
    fn the_card_names_the_profiles_checked() {
        let (dir, session) = opened_with("profile-card", SharedSettings::load(None));
        let window = session.window();
        let plan = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
        show_file(&session, plan);
        window.invoke_tag_row_clicked(name_row(&session).index);
        assert_eq!(
            window.get_tag_card().compliance,
            "No issues under DICOM 2026c"
        );
        window.invoke_choose_profile("MMRO-III".into(), true);
        window.invoke_choose_profile("BRTO-II".into(), true);
        assert_eq!(
            window.get_tag_card().compliance,
            "No issues under DICOM 2026c, BRTO-II, MMRO-III"
        );
    }

    // @req-13.1 @unit: profile warnings never block a save.
    #[test]
    fn a_file_with_a_profile_warning_saves() {
        let (dir, session) = opened_with("profile-save", SharedSettings::load(None));
        let window = session.window();
        window.invoke_choose_profile("TPPC".into(), true);
        let plan = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
        assert!(profile_issues(&session, plan) > 0);
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    sigiledit_model::ElementPath::top(0x0010_0010),
                    "EDITED^NAME",
                )],
                Source::User,
            )
            .unwrap();
        assert!(profile_issues(&session, plan) > 0);
        assert!(session.open_save_dialog());
        click_button(window, "Overwrite 1 file");
        assert!(!window.get_save_open());
        assert_eq!(
            name_on_disk(&dir.path("patient/rt/rtplan-01.dcm")),
            "EDITED^NAME"
        );
        assert!(session.workspace().pending().is_empty());
        assert!(profile_issues(&session, plan) > 0);
    }

    // @req-13.1 @unit: results checked with other profiles than those now
    // selected are not shown, though the workspace did not change.
    #[test]
    fn results_of_other_profiles_are_dropped() {
        let (_dir, session) = opened_with("profile-stale", SharedSettings::load(None));
        session.window().invoke_choose_profile("TPPC".into(), true);
        let shown = session.compliance().unwrap();
        assert_eq!(
            shown.options(),
            &CheckOptions::with_profiles([Profile::Tppc])
        );
        let stale = sigiledit_model::check_cached(
            &session.workspace(),
            &CheckOptions::default(),
            &ComplianceCache::default(),
        );
        assert_eq!(stale.0.revision(), session.workspace().revision());
        session.inner.take_checked(stale);
        assert!(Rc::ptr_eq(&session.compliance().unwrap(), &shown));

        // A check that ran on its thread while the selection changed is
        // dropped, and the check runs again.
        let stale = sigiledit_model::check_cached(
            &session.workspace(),
            &CheckOptions::with_profiles([Profile::Tppc]),
            &ComplianceCache::default(),
        );
        {
            let mut state = session.inner.compliance.borrow_mut();
            state.running = true;
            *state.arrived.lock().unwrap() = Some(stale);
        }
        session
            .window()
            .invoke_choose_profile("MMRO-III".into(), true);
        assert!(session.inner.compliance.borrow().dirty);
        session.inner.compliance_arrived();
        let state = session.inner.compliance.borrow();
        assert!(!state.running && !state.dirty);
        assert_eq!(
            state.results.as_ref().unwrap().options(),
            &CheckOptions::with_profiles([Profile::MmroIii, Profile::Tppc])
        );
    }

    // @req-13.1 @unit: the selection is kept in the settings file and
    // selected again in the next session.
    #[test]
    fn the_profile_selection_is_kept_between_runs() {
        let settings_dir = SessionDir::empty("profile-settings");
        let store =
            crate::settings::SettingsStore::new(settings_dir.path("SigilEdit/settings.json"));
        {
            let (_dir, session) =
                opened_with("profile-kept-1", SharedSettings::load(Some(store.clone())));
            assert!(session.compliance_profiles().is_empty());
            session
                .window()
                .invoke_choose_profile("MMRO-III".into(), true);
            session.window().invoke_choose_profile("TPPC".into(), true);
            session
                .window()
                .invoke_choose_profile("MMRO-III".into(), false);
        }
        assert_eq!(store.load().compliance_profiles, ["TPPC"]);
        let (dir, session) = opened_with("profile-kept-2", SharedSettings::load(Some(store)));
        assert_eq!(
            session.compliance_profiles(),
            BTreeSet::from([Profile::Tppc])
        );
        assert_eq!(profile_ticks(&session), [false, false, true]);
        let plan = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
        assert!(profile_issues(&session, plan) > 0, "checked on opening");
    }

    // @req-3.7: Find in all files marks a match whose element is pending.
    #[test]
    fn find_marks_an_edited_match() {
        let (_dir, session) = edited("marks-find");
        let window = session.window();
        window.invoke_open_find();
        window.invoke_find_search("EDITED".into());
        let rows: Vec<_> = window.get_find_rows().iter().collect();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].pending);
        let results = session.find_results().unwrap();
        assert!(results.matches.iter().all(|m| m.edited));
        assert_ne!(window.get_find_pending(), "");
        // Once discarded, the search runs again over the files as on disk.
        session.discard();
        assert!(window.get_find_rows().iter().all(|row| !row.pending));
        assert!(session.find_results().unwrap().matches.is_empty());
    }

    // @req-2.4: a Patient ID edit regroups the tree at once, and the series
    // shown stays selected, under its new patient.
    #[test]
    fn a_patient_id_edit_regroups_the_tree_and_keeps_the_selection() {
        let dir = SessionDir::new("marks-regroup");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        click_tree_row(&session, "RTPLAN · PLAN01");
        let plan = session.shown_file().unwrap();
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    sigiledit_model::ElementPath::top(0x0010_0020),
                    "OTHER-ID",
                )],
                Source::Agent,
            )
            .unwrap();
        let window = session.window();
        assert_eq!(
            window.get_status_left(),
            "2 patients · 2 studies · 6 series · 10 instances"
        );
        assert_eq!(session.shown_file(), Some(plan));
        let Selection::Series(key) = session.selection() else {
            panic!("a series stays selected");
        };
        assert_eq!(
            key.patient,
            sigiledit_model::PatientKey::Patient {
                id: "OTHER-ID".to_owned(),
                issuer: String::new()
            }
        );
        assert!(session.undo());
        assert_eq!(
            window.get_status_left(),
            "1 patient · 1 study · 6 series · 10 instances"
        );
        assert_eq!(session.shown_file(), Some(plan));
    }

    /// The small session, opened, with ct-001.dcm shown. Returns its id.
    fn ct_shown(test: &str) -> (SessionDir, Session, FileId) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        click_tree_row(&session, "ct-001.dcm");
        let ct = session.shown_file().unwrap();
        (dir, session, ct)
    }

    /// The open files, as they are now.
    fn files(session: &Session) -> Vec<sigiledit_dicom::DicomFile> {
        session
            .workspace()
            .files()
            .iter()
            .map(|f| f.file.clone())
            .collect()
    }

    // @req-4.3: a delete the file refuses keeps the row selected and says
    // why; nothing is pending.
    #[test]
    fn a_refused_delete_keeps_the_selection_and_says_why() {
        let (_dir, session, ct) = ct_shown("delete-refused");
        // A Patient group length of 2 bytes, which deleting Patient's Name
        // would have to change.
        let group_length = sigiledit_dicom::Element {
            tag: 0x0010_0000,
            vr: sigiledit_dicom::Vr(*b"UL"),
            form: sigiledit_dicom::HeaderForm::Explicit16,
            length: sigiledit_dicom::Length::Defined(2),
            value: sigiledit_dicom::Value::Bytes(vec![8, 0]),
            private_creator: None,
            offset: 0,
        };
        session
            .apply(
                CommandKind::AddElement,
                vec![Edit::InsertElement {
                    file: ct,
                    path: sigiledit_model::ElementPath::top(0x0010_0000),
                    element: group_length,
                }],
                Source::User,
            )
            .unwrap();
        let window = session.window();
        window.invoke_tag_row_clicked(name_row(&session).index);
        assert!(window.get_can_delete_element());
        window.invoke_delete_element();
        assert!(name_row(&session).selected, "the row stays selected");
        assert_eq!(window.get_dictionary_error_title(), "Element not deleted");
        assert_eq!(
            window.get_dictionary_error_text(),
            format!(
                "Can't be deleted: {}.",
                sigiledit_dicom::EditError::BadGroupLength
            )
        );
        assert_eq!(session.workspace().pending().len(), 1, "only the addition");
    }

    /// Edits Patient's Name, types a Japanese name, and presses Enter.
    fn type_japanese_name(session: &Session) {
        let window = session.window();
        window.invoke_tag_row_clicked(name_row(session).index);
        window.invoke_edit_value();
        window.invoke_value_edited(JAPANESE.into());
        window.invoke_value_enter();
    }

    const JAPANESE: &str = "山田^太郎";

    fn editor_entry(session: &Session) -> crate::ui::TagTableRow {
        session
            .window()
            .get_tag_rows()
            .iter()
            .find(|row| row.kind == crate::ui::TagRowKind::Editor)
            .expect("the editor entry")
    }

    /// From the block: blocked, the switch offered and confirmed, then the
    /// name staged. Two undos give back the files as opened.
    fn block_switch_and_commit(
        session: &Session,
        ct: FileId,
        originals: &[sigiledit_dicom::DicomFile],
    ) {
        let window = session.window();
        type_japanese_name(session);
        // Blocked: nothing staged, no override, the switch offered.
        assert!(session.workspace().pending().is_empty());
        assert!(name_row(session).blocked);
        let entry = editor_entry(session);
        assert!(entry.blocked && entry.can_switch_charset && !entry.can_override);
        assert_eq!(
            entry.value,
            "This file's character set is ISO_IR 100 (Latin-1), which can't store 山, 田, 太 \
             and 1 more."
        );
        assert!(window.get_can_switch_to_utf8());

        window.invoke_switch_to_utf8_requested();
        assert_eq!(
            window.get_utf8_confirm_text(),
            "ct-001.dcm is stored in ISO_IR 100 (Latin-1). Every text value will be rewritten \
             in UTF-8 (ISO_IR 192) and will read the same. This is one pending change; nothing \
             is written until you save."
        );
        window.invoke_switch_to_utf8_confirmed();
        let pending: Vec<CommandKind> = session
            .workspace()
            .pending()
            .iter()
            .map(|c| c.kind)
            .collect();
        assert_eq!(pending, [CommandKind::SwitchToUtf8]);
        assert!(!window.get_can_switch_to_utf8());
        // The edit stays, unblocked, on Patient's Name.
        let (node, text, message) = session.editing().expect("the edit stays");
        assert_eq!(node.levels[0].tag, 0x0010_0010);
        assert_eq!(text, JAPANESE);
        assert!(message.starts_with("PN · "), "{message}");
        assert!(!name_row(session).blocked);
        assert!(!editor_entry(session).can_switch_charset);

        window.invoke_value_enter();
        assert!(session.editing().is_none());
        let pending: Vec<CommandKind> = session
            .workspace()
            .pending()
            .iter()
            .map(|c| c.kind)
            .collect();
        assert_eq!(pending, [CommandKind::SwitchToUtf8, CommandKind::SetValue]);
        assert_eq!(name_row(session).value, JAPANESE);
        assert_eq!(session.shown_file(), Some(ct));

        assert!(session.undo());
        assert!(session.undo());
        assert_eq!(files(session), originals);
    }

    // @req-8.5: a value the character set cannot hold is blocked, offers the
    // switch, and after it can be committed.
    #[test]
    fn a_blocked_name_is_committed_after_switching_the_file_to_utf8() {
        let (_dir, session, ct) = ct_shown("utf8-switch");
        let originals = files(&session);
        block_switch_and_commit(&session, ct, &originals);
    }

    // @req-8.5: with no (0008,0005), the switch adds it, and the edit stays
    // on its element below it.
    #[test]
    fn a_file_with_no_character_set_gets_one_and_the_edit_survives() {
        let (_dir, session, ct) = ct_shown("utf8-switch-absent");
        session
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(
                    ct,
                    sigiledit_model::ElementPath::top(0x0008_0005),
                )],
                Source::User,
            )
            .unwrap();
        session.inner.workspace.borrow_mut().clear_history();
        session.inner.edits_changed();
        let originals = files(&session);
        let window = session.window();
        type_japanese_name(&session);
        let entry = editor_entry(&session);
        assert_eq!(
            entry.value,
            "This file's character set is the default repertoire (ASCII), which can't store 山, \
             田, 太 and 1 more."
        );
        assert!(entry.can_switch_charset);
        let selected = session.selected_tag().unwrap();
        window.invoke_switch_to_utf8_requested();
        assert!(
            window
                .get_utf8_confirm_text()
                .starts_with("ct-001.dcm is stored in the default repertoire (ASCII). ")
        );
        window.invoke_switch_to_utf8_confirmed();
        let command = session.workspace().pending()[0].clone();
        assert!(
            command
                .description
                .lines
                .iter()
                .any(|line| line.text == "Specific Character Set: (absent) → ISO_IR 192")
        );
        // The selection and the edit moved one row down with their element.
        let moved = session.selected_tag().unwrap();
        assert_eq!(moved.levels[0].element, selected.levels[0].element + 1);
        assert_eq!(session.editing().unwrap().0, moved);
        let added = session
            .window()
            .get_tag_rows()
            .iter()
            .find(|row| row.tag == "(0008,0005)")
            .expect("the added row");
        assert!(added.pending);
        assert_eq!(added.old_value, sigiledit_model::ABSENT);
        window.invoke_value_enter();
        assert_eq!(session.workspace().pending().len(), 2);
        assert_eq!(name_row(&session).value, JAPANESE);
        assert!(session.undo() && session.undo());
        assert_eq!(files(&session), originals);
    }

    // @req-8.5: text that does not read stops the switch, names the element,
    // and changes nothing.
    #[test]
    fn a_value_that_does_not_read_stops_the_switch_with_an_error() {
        let (_dir, session, ct) = ct_shown("utf8-switch-unreadable");
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct,
                    sigiledit_model::ElementPath::top(0x0010_0010),
                    b"A\x81B".to_vec(),
                )],
                Source::User,
            )
            .unwrap();
        session.inner.workspace.borrow_mut().clear_history();
        session.inner.edits_changed();
        let before = files(&session);
        let window = session.window();
        assert!(window.get_can_switch_to_utf8());
        window.invoke_switch_to_utf8_requested();
        window.invoke_switch_to_utf8_confirmed();
        assert_eq!(window.get_dictionary_error_title(), "Can't switch to UTF-8");
        assert_eq!(
            window.get_dictionary_error_text(),
            "Patient's Name can't be read in ISO_IR 100 (Latin-1): byte 81H at offset 1 is not \
             a character of the declared character sets. Nothing was changed."
        );
        assert!(session.workspace().pending().is_empty());
        assert_eq!(files(&session), before);
        assert!(matches!(
            session.switch_to_utf8(ct),
            Err(SwitchError::Unreadable { .. })
        ));
    }

    // @req-8.5: Edit › Switch File to UTF-8… acts on the file shown, and only
    // while it can be switched.
    #[test]
    fn the_menu_item_is_enabled_only_for_a_file_that_can_be_switched() {
        let session = open_session(Rc::default());
        assert!(!session.window().get_can_switch_to_utf8());
        // Asked with no file shown, nothing happens.
        session.window().invoke_switch_to_utf8_requested();
        assert_eq!(session.window().get_utf8_confirm_text(), "");

        let (_dir, session, ct) = ct_shown("utf8-switch-menu");
        let window = session.window();
        assert!(window.get_can_switch_to_utf8());
        // Not editing: the file shown.
        window.invoke_switch_to_utf8_requested();
        assert!(
            window
                .get_utf8_confirm_text()
                .starts_with("ct-001.dcm is stored in ")
        );
        window.invoke_switch_to_utf8_confirmed();
        assert_eq!(session.workspace().pending().len(), 1);
        assert!(!window.get_can_switch_to_utf8());
        assert_eq!(session.switch_to_utf8(ct), Err(SwitchError::AlreadyUtf8));
        // Undone, it can be switched again.
        assert!(session.undo());
        assert!(window.get_can_switch_to_utf8());
    }

    /// The tag table row of `tag`.
    fn row_of(session: &Session, tag: &str) -> crate::ui::TagTableRow {
        session
            .window()
            .get_tag_rows()
            .iter()
            .find(|row| row.tag == tag)
            .unwrap_or_else(|| panic!("a {tag} row"))
    }

    // @req-4.7: Ins with a row two items down selected names that item, and
    // what is added goes there.
    #[test]
    fn ins_with_a_nested_row_selected_adds_into_its_item() {
        let dir = SessionDir::new("add-nested");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        click_tree_row(&session, "RTPLAN · PLAN01");
        let plan = session.shown_file().unwrap();
        let window = session.window();
        // Nothing selected: the top level.
        assert!(window.get_can_add_element());
        window.invoke_add_element_requested();
        assert!(window.get_add_open());
        assert_eq!(window.get_add_target_text(), "Into: top level");
        // The panel fits the 1024 × 700 window.
        let panel = crate::test_support::find(window, "Add element");
        let (at, size) = (panel.absolute_position(), panel.size());
        assert!(at.x >= 0.0 && at.y >= 0.0, "{at:?}");
        assert!(at.x + size.width <= 1024.0, "{at:?} {size:?}");
        assert!(at.y + size.height <= 700.0, "{at:?} {size:?}");
        window.set_add_open(false);

        // Gantry Angle of the first control point of the first beam.
        let angle = {
            let workspace = session.workspace();
            let file = &workspace.get(plan).unwrap().file;
            let beams = file
                .body
                .elements
                .iter()
                .position(|e| e.tag == 0x300A_00B0)
                .unwrap();
            let beam = NodePath::top(Part::Body, beams, 0x300A_00B0)
                .item_at(0)
                .unwrap();
            let item = beam.item(file).unwrap();
            let points = item
                .data_set
                .elements
                .iter()
                .position(|e| e.tag == 0x300A_0111)
                .unwrap();
            let cp = beam
                .element_at(points, 0x300A_0111)
                .unwrap()
                .item_at(0)
                .unwrap();
            let angle = cp
                .item(file)
                .unwrap()
                .data_set
                .elements
                .iter()
                .position(|e| e.tag == 0x300A_011E)
                .unwrap();
            cp.element_at(angle, 0x300A_011E).unwrap()
        };
        session
            .inner
            .tags
            .borrow_mut()
            .reveal(&session.workspace(), &angle);
        session.inner.sync_tag_notice();
        window.invoke_add_element_requested();
        assert_eq!(
            window.get_add_target_text(),
            "Into: Beam Sequence [1] › Control Point Sequence [1]"
        );
        // With a full list and a VR to pick, the panel still fits.
        window.invoke_add_query_edited("value".into());
        window.invoke_add_highlighted(0);
        let panel = crate::test_support::find(window, "Add element");
        assert!(window.get_add_matches().row_count() >= 7);
        assert!(panel.absolute_position().y + panel.size().height <= 700.0);
        // Gantry Angle is already there: dimmed, and not added.
        window.invoke_add_query_edited("gantry angle".into());
        let first = window.get_add_matches().row_data(0).unwrap();
        assert_eq!(first.name, "Gantry Angle");
        assert!(first.present);
        assert_eq!(first.note, crate::add_element::ALREADY_PRESENT);
        assert!(!window.get_add_can_confirm());
        window.invoke_add_confirmed();
        assert!(session.workspace().pending().is_empty());
        // Table Top Pitch Angle is not.
        window.invoke_add_query_edited("Table Top Pitch Angle".into());
        assert!(window.get_add_can_confirm());
        assert_eq!(window.get_add_primary_text(), "Add Table Top Pitch Angle");
        window.invoke_add_confirmed();
        assert!(!window.get_add_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::AddElement);
        assert_eq!(
            pending[0].description.title,
            "Add Table Top Pitch Angle [beam 1, cp 1]"
        );
        // Selected, in the item, its value open for editing.
        let (node, text, _) = session.editing().expect("the value is edited");
        assert_eq!(node.parent(), angle.parent());
        assert_eq!(node.levels.last().unwrap().tag, 0x300A_0140);
        assert_eq!(text, "");
        assert_eq!(session.selected_tag(), Some(node));
        assert!(row_of(&session, "(300A,0140)").pending);
        // Esc leaves it empty; undo removes it.
        window.invoke_value_cancel();
        assert_eq!(session.workspace().pending().len(), 1);
        assert!(session.undo());
        assert!(session.workspace().pending().is_empty());
    }

    // @req-4.7: the added element is selected with its editor open, is
    // pending, and the value typed is a value edit.
    #[test]
    fn adding_selects_the_new_row_with_its_editor_open() {
        let (_dir, session, ct) = ct_shown("add-select");
        let originals = files(&session);
        let window = session.window();
        window.invoke_add_element_requested();
        window.invoke_add_query_edited("Station Name".into());
        assert_eq!(
            window.get_add_matches().row_data(0).unwrap().tag,
            "(0008,1010)"
        );
        window.invoke_add_confirmed();
        assert!(!window.get_add_open());
        let row = row_of(&session, "(0008,1010)");
        assert!(row.pending && row.selected && row.editing);
        assert_eq!(row.old_value, sigiledit_model::ABSENT);
        assert_eq!(row.vr, "SH");
        let (node, _, message) = session.editing().unwrap();
        assert_eq!(node.levels[0].tag, 0x0008_1010);
        assert!(message.starts_with("SH · "), "{message}");
        // The rows stay in tag order around it.
        let tags: Vec<String> = window
            .get_tag_rows()
            .iter()
            .filter(|row| row.depth == 0 && row.tag.starts_with("(0008"))
            .map(|row| row.tag.to_string())
            .collect();
        let mut sorted = tags.clone();
        sorted.sort();
        assert_eq!(tags, sorted);

        window.invoke_value_edited("CT-SIM-2".into());
        window.invoke_value_enter();
        let kinds: Vec<CommandKind> = session
            .workspace()
            .pending()
            .iter()
            .map(|c| c.kind)
            .collect();
        assert_eq!(kinds, [CommandKind::AddElement, CommandKind::SetValue]);
        assert_eq!(row_of(&session, "(0008,1010)").value, "CT-SIM-2");
        assert_eq!(session.shown_file(), Some(ct));
        assert!(session.undo() && session.undo());
        assert_eq!(files(&session), originals);
        // Undone, it can be added again.
        assert!(window.get_can_add_element());
    }

    // @req-4.7: Edit › Add Missing Attributes… lists what the file lacks
    // at the top level, every row ticked; confirming adds them as one
    // command and closes the panel; then nothing is missing.
    #[test]
    fn add_missing_attributes_lists_and_adds_what_the_file_lacks() {
        const STUDY_DATE: u32 = 0x0008_0020;
        let (_dir, session, ct) = ct_shown("add-missing");
        session
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(
                    ct,
                    sigiledit_model::ElementPath::top(STUDY_DATE),
                )],
                Source::User,
            )
            .unwrap();
        session.inner.workspace.borrow_mut().clear_history();
        session.inner.edits_changed();
        let originals = files(&session);
        let window = session.window();
        assert!(window.get_can_add_missing());
        window.invoke_add_missing_requested();
        assert!(window.get_add_missing_open());
        assert!(!window.get_add_missing_nothing());
        let modules = window.get_add_missing_modules_text();
        assert!(
            modules.starts_with("Required at this location and not in the file · ")
                && modules.contains("General Study Module"),
            "{modules}"
        );
        let rows: Vec<_> = window.get_add_missing_rows().iter().collect();
        assert!(rows.iter().all(|row| row.ticked));
        let date = rows
            .iter()
            .find(|row| row.tag == "(0008,0020)")
            .expect("Study Date is listed");
        assert_eq!(date.name, "Study Date");
        assert_eq!(date.reason, "DICOM Type 2");
        assert!(date.takes_value);
        let count = rows.len();
        let primary = if count == 1 {
            "Add 1 attribute".to_owned()
        } else {
            format!("Add {count} attributes")
        };
        assert_eq!(window.get_add_missing_primary_text(), primary.as_str());
        assert!(window.get_add_missing_can_confirm());
        // The panel fits the 1024 × 700 window.
        let panel = crate::test_support::find(window, "Add missing attributes");
        let (at, size) = (panel.absolute_position(), panel.size());
        assert!(at.x >= 0.0 && at.y >= 0.0, "{at:?}");
        assert!(at.x + size.width <= 1024.0, "{at:?} {size:?}");
        assert!(at.y + size.height <= 700.0, "{at:?} {size:?}");

        // A value that cannot be stored disables the add and shows why.
        let index = rows
            .iter()
            .position(|row| row.tag == "(0008,0020)")
            .unwrap() as i32;
        window.invoke_add_missing_value_edited(index, "tomorrow".into());
        assert!(!window.get_add_missing_can_confirm());
        let row = window
            .get_add_missing_rows()
            .row_data(index as usize)
            .unwrap();
        assert!(
            row.error.starts_with("Can't be stored as DA"),
            "{}",
            row.error
        );
        window.invoke_add_missing_value_edited(index, "20260102".into());
        assert!(window.get_add_missing_can_confirm());

        window.invoke_add_missing_confirmed();
        assert!(!window.get_add_missing_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::AddMissing);
        assert_eq!(pending[0].description.lines.len(), count);
        assert!(
            pending[0]
                .description
                .lines
                .iter()
                .any(|line| line.text == "Study Date: (absent) → 20260102")
        );
        // No value edit starts.
        assert!(session.editing().is_none());

        // Nothing is missing now: the panel says so, with only Close.
        window.invoke_add_missing_requested();
        assert!(window.get_add_missing_nothing());
        assert!(crate::test_support::exists(window, "Nothing missing"));
        assert!(crate::test_support::exists(window, "Close"));
        assert!(!crate::test_support::exists(window, "Cancel"));
        window.set_add_missing_open(false);

        // One undo removes them all.
        assert!(session.undo());
        assert_eq!(files(&session), originals);
    }

    // @req-4.7: with no IOD for the file's SOP class the menu item is
    // disabled, and asking opens nothing.
    #[test]
    fn add_missing_attributes_is_disabled_without_an_iod() {
        let (_dir, session, ct) = ct_shown("add-missing-no-iod");
        let window = session.window();
        assert!(window.get_can_add_missing());
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct,
                    sigiledit_model::ElementPath::top(0x0008_0016),
                    "1.2.3",
                )],
                Source::User,
            )
            .unwrap();
        session.inner.edits_changed();
        assert!(!window.get_can_add_missing());
        assert!(window.get_can_add_element());
        window.invoke_add_missing_requested();
        assert!(!window.get_add_missing_open());
    }

    // Find and Replace, bulk edit and the patient dialogs close the Add
    // element and Add missing attributes panels, so only one overlay shows.
    #[test]
    fn another_dialog_closes_the_add_panels() {
        let (_dir, session, _ct) = ct_shown("add-panels-closed");
        let window = session.window();
        for dialog in ["replace", "bulk", "split"] {
            for missing in [false, true] {
                if missing {
                    window.invoke_add_missing_requested();
                    assert!(window.get_add_missing_open(), "{dialog}");
                } else {
                    window.invoke_add_element_requested();
                    assert!(window.get_add_open(), "{dialog}");
                }
                match dialog {
                    "replace" => window.invoke_replace_requested(),
                    "bulk" => window.invoke_bulk_edit_requested(),
                    _ => window.invoke_split_patient_requested(),
                }
                slint::platform::update_timers_and_animations();
                assert!(!window.get_add_open(), "{dialog}");
                assert!(!window.get_add_missing_open(), "{dialog}");
                let open = match dialog {
                    "replace" => window.get_replace_open(),
                    "bulk" => window.get_bulk_open(),
                    _ => window.get_patient_dialog_open(),
                };
                assert!(open, "{dialog}");
                window.set_replace_open(false);
                window.set_bulk_open(false);
                window.set_patient_dialog_open(false);
            }
        }
    }

    // @req-4.7: a refused add keeps the panel open with the reason, and
    // nothing changes.
    #[test]
    fn a_refused_add_keeps_the_panel_open_and_changes_nothing() {
        let (_dir, session, _ct) = ct_shown("add-refused");
        let originals = files(&session);
        let window = session.window();
        window.invoke_add_element_requested();
        // (FFFA,FFFA) sorts after Pixel Data, which a header-first file has
        // not loaded.
        window.invoke_add_query_edited("(FFFA,FFFA)".into());
        assert!(window.get_add_can_confirm());
        window.invoke_add_confirmed();
        assert!(window.get_add_open());
        let error = window.get_add_error();
        assert!(error.ends_with("Nothing was added."), "{error}");
        assert!(session.workspace().pending().is_empty());
        assert_eq!(files(&session), originals);

        // The private view: a group that is not private is refused before
        // anything is asked.
        window.invoke_add_private_opened();
        assert!(window.get_add_private_view());
        assert!(window.get_add_new_creator());
        window.invoke_add_creator_edited("SIGIL TEST".into());
        window.invoke_add_group_edited("0008".into());
        assert!(!window.get_add_private_can_confirm());
        assert!(
            window
                .get_add_private_error()
                .starts_with("Group 0008 is not a private group")
        );
        window.invoke_add_group_edited("0009".into());
        assert_eq!(
            window.get_add_private_preview(),
            "Reserves (0009,0010) · adds (0009,1000)"
        );
        window.invoke_add_private_confirmed();
        assert!(!window.get_add_open());
        let command = session.workspace().pending()[0].clone();
        assert_eq!(command.kind, CommandKind::AddPrivateElement);
        assert_eq!(command.description.lines.len(), 2);
        // A UN element has no text form: selected, not edited.
        assert!(session.editing().is_none());
        assert_eq!(session.selected_tag().unwrap().levels[0].tag, 0x0009_1000);
        assert!(session.undo());
        assert_eq!(files(&session), originals);
    }

    #[test]
    fn nothing_can_be_added_with_no_file_shown_or_while_a_value_is_edited() {
        let session = open_session(Rc::default());
        assert!(!session.window().get_can_add_element());
        session.window().invoke_add_element_requested();
        assert!(!session.window().get_add_open());
        let (_dir, session, _ct) = ct_shown("add-while-editing");
        let window = session.window();
        assert!(window.get_can_add_element());
        window.invoke_tag_row_clicked(name_row(&session).index);
        window.invoke_edit_value();
        assert!(!window.get_can_add_element());
        window.invoke_add_element_requested();
        assert!(!window.get_add_open());
    }

    /// Shows open file `file` in the tag table, as a click on its instance
    /// in the patient tree does.
    fn show_file(session: &Session, file: FileId) {
        session
            .inner
            .tree
            .borrow_mut()
            .select(Selection::Instances(vec![file]));
        session.inner.show_selected();
        assert_eq!(session.shown_file(), Some(file));
    }

    /// Selects the row at `node` of the file shown.
    fn select_node(session: &Session, node: &NodePath) {
        session
            .inner
            .tags
            .borrow_mut()
            .reveal(&session.workspace(), node);
        session.inner.sync_tag_notice();
        assert_eq!(session.selected_tag().as_ref(), Some(node));
    }

    /// The open file `name` of the folder `folder`.
    fn file_named(session: &Session, folder: &Path, name: &str) -> FileId {
        session
            .workspace()
            .files()
            .iter()
            .find(|f| match &f.location {
                Location::Disk(path) => path.starts_with(folder) && f.location.file_name() == name,
                _ => false,
            })
            .unwrap_or_else(|| panic!("{name} is open"))
            .id
    }

    /// The Beam Sequence's row in `file`.
    fn beams_of(session: &Session, file: FileId) -> NodePath {
        let workspace = session.workspace();
        let index = workspace
            .get(file)
            .unwrap()
            .file
            .body
            .elements
            .iter()
            .position(|e| e.tag == 0x300A_00B0)
            .unwrap();
        NodePath::top(Part::Body, index, 0x300A_00B0)
    }

    /// Copy, Paste and the item menu flags, in that order.
    fn item_flags(window: &AppWindow) -> [bool; 6] {
        [
            window.get_can_copy(),
            window.get_can_paste(),
            window.get_can_add_item(),
            window.get_can_remove_item(),
            window.get_can_move_item_up(),
            window.get_can_move_item_down(),
        ]
    }

    // @req-4.2: the Edit menu's Copy, Paste and item commands follow the
    // selection, and the item commands are one command each, with the item
    // they act on selected after.
    #[test]
    fn copy_paste_and_the_item_commands_follow_the_selection() {
        let (dir, session, _) = ct_shown("items-menu");
        let window = session.window();
        let plan = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
        show_file(&session, plan);
        let original = session.workspace().get(plan).unwrap().file.clone();
        // Nothing selected, nothing copied.
        assert_eq!(item_flags(window), [false; 6]);
        let beams = beams_of(&session, plan);
        select_node(&session, &beams);
        assert_eq!(item_flags(window), [true, false, true, false, false, false]);
        let first = beams.item_at(0).unwrap();
        select_node(&session, &first);
        assert_eq!(item_flags(window), [true, false, true, true, false, true]);
        // Copied, an item can be pasted where a sequence or item is
        // selected, and not on another element.
        window.invoke_copy_requested();
        assert!(window.get_can_paste());
        let name = {
            let workspace = session.workspace();
            let file = &workspace.get(plan).unwrap().file;
            let index = file
                .body
                .elements
                .iter()
                .position(|e| e.tag == 0x0010_0010)
                .unwrap();
            NodePath::top(Part::Body, index, 0x0010_0010)
        };
        select_node(&session, &name);
        assert_eq!(
            item_flags(window),
            [true, false, false, false, false, false]
        );
        // While a value is edited, none of them.
        window.invoke_edit_value();
        assert!(session.editing().is_some());
        assert_eq!(item_flags(window), [false; 6]);
        window.invoke_value_cancel();

        // Add Item after the first beam: the new item is selected.
        select_node(&session, &first);
        window.invoke_add_item();
        assert_eq!(session.selected_tag(), beams.item_at(1));
        // Move it up: it stays selected, at the top.
        window.invoke_move_item_up();
        assert_eq!(session.selected_tag(), beams.item_at(0));
        assert!(!window.get_can_move_item_up());
        // Remove it: the sequence is selected.
        window.invoke_remove_item();
        assert_eq!(session.selected_tag(), Some(beams.clone()));
        let pending: Vec<CommandKind> = session
            .workspace()
            .pending()
            .iter()
            .map(|c| c.kind)
            .collect();
        assert_eq!(
            pending,
            [
                CommandKind::ItemAdd,
                CommandKind::ItemMove,
                CommandKind::ItemRemove
            ]
        );
        assert!(row_of(&session, "(300A,00B0)").pending);
        assert_eq!(window.get_pending_count(), 3);
        while session.undo() {}
        assert_eq!(session.workspace().get(plan).unwrap().file, original);
    }

    // @req-2.5 @req-4.2: a beam item pasted into a plan of another patient
    // asks first, naming both; nothing changes until *Paste anyway*. Into a
    // plan of the same patient, it is pasted at once.
    #[test]
    fn a_paste_into_another_patients_file_warns_first_and_confirming_applies_it() {
        let dir = SessionDir::new("paste-cross-patient");
        test_corpus::write_files(
            test_corpus::patient_session(
                7,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::SECOND_PATIENT,
            ),
            &dir.path("other"),
        )
        .unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient"), dir.path("other")]);
        let window = session.window();
        let ours = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
        let theirs = file_named(&session, &dir.path("other"), "rtplan-01.dcm");
        show_file(&session, ours);
        let our_beams = beams_of(&session, ours);
        select_node(&session, &our_beams.item_at(0).unwrap());
        window.invoke_copy_requested();

        // Into another patient's plan: the warning, and nothing pasted.
        show_file(&session, theirs);
        let their_beams = beams_of(&session, theirs);
        select_node(&session, &their_beams);
        assert!(window.get_can_paste());
        let before = files(&session);
        window.invoke_paste_requested();
        assert_eq!(
            window.get_paste_warning_text(),
            format!(
                "Copied from {} ({}). Pasting it into {} ({})'s file mixes two patients' data.",
                test_corpus::PATIENT_NAME,
                test_corpus::PATIENT_ID,
                test_corpus::SECOND_PATIENT.name,
                test_corpus::SECOND_PATIENT.id.unwrap()
            )
        );
        assert!(exists(window, "Paste into another patient?"));
        assert_eq!(files(&session), before);
        assert!(session.workspace().pending().is_empty());
        // Cancel leaves it: a later paste asks again.
        crate::test_support::find(window, "Cancel").invoke_accessible_default_action();
        assert_eq!(files(&session), before);
        // Paste anyway pastes it, at the end, selected.
        window.invoke_paste_requested();
        window.invoke_paste_confirmed();
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::Paste);
        assert_eq!(
            pending[0].description.title,
            "Paste item into Beam Sequence"
        );
        let count = {
            let workspace = session.workspace();
            match &workspace
                .get(theirs)
                .unwrap()
                .file
                .body
                .get(0x300A_00B0)
                .unwrap()
                .value
            {
                sigiledit_dicom::Value::Sequence(sequence) => sequence.items.len(),
                other => panic!("not a sequence: {other:?}"),
            }
        };
        assert_eq!(session.selected_tag(), their_beams.item_at(count - 1));
        // A confirmation with nothing waiting does nothing.
        window.invoke_paste_confirmed();
        assert_eq!(session.workspace().pending().len(), 1);

        // Into the same plan: no warning, pasted at once after the item.
        show_file(&session, ours);
        select_node(&session, &our_beams.item_at(0).unwrap());
        window.set_paste_warning_text("".into());
        window.invoke_paste_requested();
        assert_eq!(window.get_paste_warning_text(), "");
        assert_eq!(session.workspace().pending().len(), 2);
        assert_eq!(session.selected_tag(), our_beams.item_at(1));
    }

    // Story rules (1.12, 1.13): the warning fits the 1024 × 700 window in
    // both themes.
    #[test]
    fn the_cross_patient_warning_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("paste-warning-fit");
        test_corpus::write_files(
            test_corpus::patient_session(
                7,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::SECOND_PATIENT,
            ),
            &dir.path("other"),
        )
        .unwrap();
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient"), dir.path("other")]);
            let window = session.window();
            let ours = file_named(&session, &dir.path("patient"), "rtplan-01.dcm");
            let theirs = file_named(&session, &dir.path("other"), "rtplan-01.dcm");
            show_file(&session, ours);
            select_node(&session, &beams_of(&session, ours).item_at(0).unwrap());
            window.invoke_copy_requested();
            show_file(&session, theirs);
            select_node(&session, &beams_of(&session, theirs));
            window.invoke_paste_requested();
            slint::platform::update_timers_and_animations();
            for label in ["Paste into another patient?", "Paste anyway"] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            assert!(session.workspace().pending().is_empty());
        }
    }

    // @req-4.7: a paste the target cannot take shows its reason, and
    // nothing changes.
    #[test]
    fn a_refused_paste_shows_its_reason_and_changes_nothing() {
        let (_dir, session, ct) = ct_shown("paste-refused");
        let window = session.window();
        let name = {
            let workspace = session.workspace();
            let file = &workspace.get(ct).unwrap().file;
            let index = file
                .body
                .elements
                .iter()
                .position(|e| e.tag == 0x0010_0010)
                .unwrap();
            NodePath::top(Part::Body, index, 0x0010_0010)
        };
        select_node(&session, &name);
        window.invoke_copy_requested();
        assert!(window.get_can_paste());
        let before = files(&session);
        window.invoke_paste_requested();
        assert_eq!(window.get_dictionary_error_title(), "Can't paste");
        assert_eq!(
            window.get_dictionary_error_text(),
            "(0010,0010) Patient's Name is already present here. Nothing was pasted."
        );
        assert_eq!(files(&session), before);
        assert!(session.workspace().pending().is_empty());
    }

    fn report(found: usize, root: &str) -> OpenReport {
        OpenReport {
            opened: found,
            found,
            skipped: Vec::new(),
            root: Path::new(root).to_path_buf(),
        }
    }

    fn counts(patients: usize, instances: usize, skipped: usize) -> WorkspaceCounts {
        WorkspaceCounts {
            patients,
            studies: patients,
            series: instances.min(12),
            instances,
            skipped,
        }
    }

    #[test]
    fn the_status_counts_the_workspace() {
        assert_eq!(
            status_text(&counts(1, 1, 0), &report(1, "/a"), false),
            "1 patient · 1 study · 1 series · 1 instance"
        );
        assert_eq!(
            status_text(&counts(2, 1_251, 0), &report(2_500, "/a"), false),
            "2 patients · 2 studies · 12 series · 1,251 instances"
        );
        assert_eq!(
            status_text(&counts(1, 4, 3), &report(4, "/a"), false),
            "1 patient · 1 study · 4 series · 4 instances · 3 skipped"
        );
        assert_eq!(
            status_text(&counts(1, 4, 0), &report(0, "/data/p"), false),
            "1 patient · 1 study · 4 series · 4 instances · no new files in /data/p"
        );
        assert_eq!(
            status_text(&counts(1, 4, 0), &report(4, "/a"), true),
            OPENING
        );
    }

    #[test]
    fn with_no_files_open_the_status_says_so() {
        assert_eq!(
            status_text(&WorkspaceCounts::default(), &report(1, "/a"), false),
            "No files open"
        );
        assert_eq!(
            status_text(&counts(0, 0, 2), &report(2, "/a"), false),
            "No files open · 2 skipped"
        );
    }

    #[test]
    fn the_default_opener_reads_in_the_background_on_the_desktop() {
        assert_eq!(Opener::default().loader, Loader::Background);
        assert!(NoPicker.pick_files().is_empty());
        assert!(NoPicker.pick_folder().is_empty());
        assert!(NoPicker.pick_dicomdir().is_empty());
        assert!(NoPicker.pick_private_dictionary().is_empty());
        assert!(NoPicker.pick_csv_save().is_none());
    }

    /// The index of the patient tree's first row whose accessible label
    /// starts with `label`.
    fn tree_row(session: &Session, label: &str) -> i32 {
        session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with(label))
            .unwrap_or_else(|| panic!("a tree row {label:?}"))
            .index
    }

    /// Clicks the shown button labelled `label`.
    fn click_button(window: &AppWindow, label: &str) {
        use i_slint_backend_testing::ElementHandle;
        use i_slint_core::items::AccessibleRole;
        ElementHandle::find_by_accessible_label(window, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("a button labelled {label:?}"))
            .mock_single_click(slint::platform::PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    /// Presses and releases Esc.
    fn press_escape(window: &AppWindow) {
        press_key(
            window,
            slint::SharedString::from(slint::platform::Key::Escape),
        );
    }

    /// Presses and releases `key`.
    fn press_key(window: &AppWindow, key: slint::SharedString) {
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.clone() });
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key });
        slint::platform::update_timers_and_animations();
    }

    // @req-4.4 @unit: Edit › Bulk Edit Selection… follows the tree's
    // selection; Cancel and Esc add no pending change, and the set is one.
    #[test]
    fn bulk_edit_follows_the_selection_and_cancelling_adds_nothing() {
        let dir = SessionDir::new("bulk-cancel");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let before = files(&session);
        assert!(!window.get_can_bulk_edit());
        window.invoke_tree_row_clicked(tree_row(&session, "CT-Sim"));
        assert!(window.get_can_bulk_edit());
        for cancel in [true, false] {
            window.invoke_bulk_edit_requested();
            slint::platform::update_timers_and_animations();
            assert!(window.get_bulk_open());
            assert_eq!(window.get_bulk_title(), "Bulk edit · CT-Sim · 3 files");
            assert!(window.get_bulk_asks_element());
            window.invoke_bulk_element_edited("InstitutionName".into());
            window.invoke_bulk_value_edited("TEST SITE".into());
            assert_eq!(
                window.get_bulk_element_text(),
                "Institution Name (0008,0080)"
            );
            assert_eq!(window.get_bulk_primary_text(), "Set in 3 files");
            assert!(window.get_bulk_can_confirm());
            if cancel {
                click_button(window, "Cancel");
            } else {
                press_escape(window);
            }
            assert!(!window.get_bulk_open());
            assert!(session.workspace().pending().is_empty());
            assert_eq!(files(&session), before);
        }
        window.invoke_bulk_edit_requested();
        window.invoke_bulk_element_edited("(0008,0080)".into());
        window.invoke_bulk_value_edited("TEST SITE".into());
        window.invoke_bulk_confirmed();
        assert!(!window.get_bulk_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::BulkEdit);
        assert_eq!(
            pending[0].description.title,
            "Set Institution Name in 3 files"
        );
        assert!(session.undo());
        assert_eq!(files(&session), before);
    }

    // @req-6.1 @req-6.5 @unit: Regenerate UIDs… on a patient row opens the
    // dialog on the patient with the board's ticks and notes; Cancel and
    // Dry run stage nothing; Add to pending changes stages one command,
    // (0002,0003) on its own lines, that one undo takes back.
    #[test]
    fn regenerate_uids_opens_on_a_tree_row_and_stages_one_command() {
        let dir = SessionDir::new("regenerate-dialog");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let before = files(&session);
        window.invoke_tree_regenerate_uids(tree_row(&session, test_corpus::PATIENT_NAME));
        assert!(window.get_regenerate_open());
        assert!(
            window
                .get_regenerate_scope()
                .starts_with(&format!("{} · ", test_corpus::PATIENT_NAME)),
            "{}",
            window.get_regenerate_scope()
        );
        assert!(window.get_regenerate_scope().ends_with(" objects"));
        assert!(window.get_regenerate_study());
        assert!(window.get_regenerate_series());
        assert!(window.get_regenerate_sop());
        assert!(!window.get_regenerate_frame());
        assert_eq!(
            window.get_regenerate_unloaded_warning(),
            sigiledit_model::UNLOADED_FILES_NOTE
        );
        assert_eq!(
            window.get_regenerate_add_folder_text(),
            crate::regenerate_uids::ADD_FOLDER_FIRST
        );
        assert_eq!(
            window.get_regenerate_dicomdir_note(),
            crate::regenerate_uids::DICOMDIR_NOTE
        );
        assert_eq!(window.get_regenerate_duplicates().row_count(), 0);
        assert!(window.get_regenerate_can_confirm());

        window.invoke_regenerate_cancelled();
        assert!(!window.get_regenerate_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_tree_regenerate_uids(tree_row(&session, test_corpus::PATIENT_NAME));
        window.invoke_regenerate_kind_toggled(3, true);
        assert!(window.get_regenerate_frame());
        window.invoke_regenerate_dry_run();
        assert!(window.get_regenerate_dry_shown());
        let written = usize::try_from(window.get_regenerate_dry_files_written()).unwrap();
        assert_eq!(written, session.workspace().files().len());
        assert!(window.get_regenerate_dry_rows().row_count() > 0);
        assert!(
            session.workspace().pending().is_empty(),
            "a dry run stages nothing"
        );
        assert_eq!(files(&session), before);

        window.invoke_regenerate_confirmed();
        assert!(!window.get_regenerate_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::RegenerateUids);
        let media = sigiledit_model::ElementPath::top(0x0002_0003);
        let follows = pending[0]
            .changes
            .iter()
            .filter(|change| change.path() == &media)
            .count();
        assert_eq!(follows, session.workspace().files().len());
        assert_eq!(pending[0].changes.len(), pending[0].description.lines.len());
        assert!(session.undo());
        assert_eq!(files(&session), before);
    }

    // @req-6.1 @unit: Tools › Regenerate UIDs… is enabled once a series or
    // files are selected, and opens on them.
    #[test]
    fn regenerate_uids_from_the_menu_acts_on_the_selection() {
        let dir = SessionDir::new("regenerate-menu");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        assert!(!window.get_can_regenerate_uids());
        click_tree_row(&session, "ct-001.dcm");
        assert!(window.get_can_regenerate_uids());
        window.invoke_regenerate_uids_requested();
        assert!(window.get_regenerate_open());
        assert_eq!(window.get_regenerate_scope(), "1 selected file · 1 object");
        window.invoke_regenerate_cancelled();
        click_tree_row(&session, "CT-Sim");
        window.invoke_regenerate_uids_requested();
        assert_eq!(window.get_regenerate_scope(), "CT-Sim · 1 object");
    }

    // @req-6.5 @unit: Add a folder first… opens the folder picker, keeps the
    // dialog open, and lists the duplicates the new files bring, each
    // reference at Not picked.
    #[test]
    fn add_a_folder_first_keeps_the_dialog_open_and_refreshes_it() {
        let dir = SessionDir::new("regenerate-add-folder");
        let set = std::fs::read_dir(dir.path("patient/rt"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.to_string_lossy().contains("rtstruct"))
            .expect("a structure set");
        std::fs::create_dir_all(dir.path("copy")).unwrap();
        std::fs::copy(&set, dir.path("copy").join(set.file_name().unwrap())).unwrap();
        let picker = Rc::new(crate::test_support::FakePicker {
            folder: vec![dir.path("copy")],
            ..Default::default()
        });
        let session = open_session(picker.clone());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_tree_regenerate_uids(tree_row(&session, test_corpus::PATIENT_NAME));
        assert_eq!(window.get_regenerate_duplicates().row_count(), 0);
        let scope = window.get_regenerate_scope();

        window.invoke_regenerate_add_folder();
        assert_eq!(picker.calls.get(), 1);
        assert!(window.get_regenerate_open(), "the dialog stays open");
        let duplicates = window.get_regenerate_duplicates();
        assert_eq!(duplicates.row_count(), 1);
        assert_eq!(
            duplicates.row_data(0).unwrap().heading,
            "2 files share SOP Instance UID"
        );
        let references = window.get_regenerate_references();
        assert!(references.row_count() > 0);
        for reference in references.iter() {
            assert_eq!(reference.choice, 0, "starts at Not picked");
            assert_eq!(
                reference.options.row_data(0).unwrap(),
                crate::regenerate_uids::NOT_PICKED
            );
            assert_eq!(reference.options.row_count(), 3);
        }
        assert_ne!(window.get_regenerate_scope(), scope, "the counts are new");

        // References left at Not picked stay unchanged: they still hold the
        // shared UID, which no loaded file has any more.
        let shared = duplicates.row_data(0).unwrap().uid.to_string();
        let hits = |session: &Session| {
            sigiledit_model::scan_references(
                &session.workspace(),
                sigiledit_model::TargetKind::SopInstance,
                &shared,
                None,
            )
        };
        let before = hits(&session);
        assert_eq!(before.hits.len(), references.row_count());
        window.invoke_regenerate_confirmed();
        assert!(!window.get_regenerate_open());
        let after = hits(&session);
        assert_eq!(after.hits, before.hits, "the references are unchanged");
        assert_eq!(after.sharing, 0, "both sharing files have new UIDs");
    }

    // @req-6.5 @unit: Add a folder first… works with a picker that answers
    // later, as the web build's does: the folder picked is added once the
    // user has picked, and a refused pick says why.
    #[test]
    fn add_a_folder_first_waits_for_a_picker_that_answers_later() {
        let dir = SessionDir::new("regenerate-add-folder-later");
        let set = std::fs::read_dir(dir.path("patient/rt"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.to_string_lossy().contains("rtstruct"))
            .expect("a structure set");
        std::fs::create_dir_all(dir.path("copy")).unwrap();
        std::fs::copy(&set, dir.path("copy").join(set.file_name().unwrap())).unwrap();
        let picker = Rc::new(crate::test_support::FakePicker {
            answers_later: true,
            ..Default::default()
        });
        let session = open_session(picker.clone());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_tree_regenerate_uids(tree_row(&session, test_corpus::PATIENT_NAME));
        assert_eq!(window.get_regenerate_duplicates().row_count(), 0);

        window.invoke_regenerate_add_folder();
        let done = picker
            .later
            .borrow_mut()
            .take()
            .expect("the picker is asked");
        assert_eq!(window.get_regenerate_duplicates().row_count(), 0);
        done(Ok(vec![dir.path("copy")]));
        assert!(window.get_regenerate_open(), "the dialog stays open");
        assert_eq!(window.get_regenerate_duplicates().row_count(), 1);

        window.invoke_regenerate_add_folder();
        let done = picker
            .later
            .borrow_mut()
            .take()
            .expect("the picker is asked");
        done(Err("The browser refused access.".into()));
        assert_eq!(window.get_dictionary_error_title(), NOT_OPENED);
        assert_eq!(
            window.get_dictionary_error_text(),
            "The browser refused access."
        );
    }

    // @req-6.1 @unit: the Regenerate UIDs dialog fits the 1024 × 700
    // window in both themes, its dry run shown.
    #[test]
    fn the_regenerate_uids_dialog_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("regenerate-fit");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.invoke_tree_regenerate_uids(tree_row(&session, test_corpus::PATIENT_NAME));
            window.invoke_regenerate_dry_run();
            slint::platform::update_timers_and_animations();
            for label in [
                "Regenerate UIDs",
                "Regenerate scope",
                "Study Instance UID",
                "Frame of Reference UID",
                "Files not loaded",
                crate::regenerate_uids::ADD_FOLDER_FIRST,
                // The buttons' row: *Dry run* is between these two. The dry
                // run itself scrolls in the body.
                "Cancel",
                "Add to pending changes",
            ] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            window.invoke_regenerate_cancelled();
        }
    }

    /// Every file under `dir`, with its bytes, in path order.
    fn tree_bytes(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    found.push((path, bytes));
                }
            }
        }
        found.sort();
        found
    }

    // @req-7.2 @req-7.6 @unit: File › De-identify… is enabled once a
    // patient is loaded and opens the dialog on it: the patient and *always
    // written as copies*, the whole patient first in the scope list, every
    // option off, the no-guarantee statement; settings work the dry run out
    // again; ✕ and Cancel close it, and nothing is written or staged.
    #[test]
    fn de_identify_opens_from_the_file_menu_and_cancel_writes_nothing() {
        let dir = SessionDir::new("deid-dialog");
        let picker = Rc::new(crate::test_support::FakePicker {
            output_folder: Some(dir.path("out")),
            ..crate::test_support::FakePicker::default()
        });
        let session = open_session(picker);
        let window = session.window();
        assert!(!window.get_can_deidentify(), "no patient yet");
        session.open_paths(vec![dir.path("patient")]);
        assert!(window.get_can_deidentify());
        let on_disk = tree_bytes(&dir.path(""));
        let before = files(&session);

        window.invoke_deidentify_requested();
        assert!(window.get_deid_open());
        assert_eq!(
            window.get_deid_patient(),
            format!(
                "{} · {}",
                test_corpus::PATIENT_NAME,
                crate::deidentify::COPIES_NOTE
            )
        );
        assert!(
            window
                .get_deid_scopes()
                .row_data(0)
                .unwrap()
                .starts_with("Whole patient · ")
        );
        assert_eq!(window.get_deid_options().row_count(), 7);
        assert!(window.get_deid_options().iter().all(|o| !o.checked));
        assert_eq!(window.get_deid_warning(), sigiledit_model::NO_GUARANTEE);
        assert_eq!(
            window.get_deid_copies(),
            session.workspace().files().len().to_string()
        );
        assert_eq!(window.get_deid_burned_count(), "0");
        assert_eq!(window.get_deid_dry_status(), crate::deidentify::UP_TO_DATE);
        assert!(!window.get_deid_can_run(), "no output folder yet");
        assert!(!window.get_deid_can_save_values(), "no data folder here");

        // A setting works the dry run out again.
        let rows = window.get_deid_dry_rows().row_count();
        let offset = window
            .get_deid_rows()
            .iter()
            .position(|row| row.name == crate::deidentify::OFFSET_NAME)
            .unwrap();
        window.invoke_deid_value_edited(i32::try_from(offset).unwrap(), "-42 days".into());
        assert!(window.get_deid_options().row_data(0).unwrap().checked);
        assert_eq!(window.get_deid_dry_rows().row_count(), rows + 1);
        assert!(
            window
                .get_deid_dry_rows()
                .iter()
                .any(|row| row.label == "Dates shifted \u{2212}42 days")
        );
        window.invoke_deid_choose_output_folder();
        assert!(window.get_deid_can_run());

        // ✕ and Cancel raise `deid-cancelled`.
        crate::test_support::find(window, "Close").invoke_accessible_default_action();
        assert!(!window.get_deid_open());
        window.invoke_deidentify_requested();
        assert!(window.get_deid_open());
        window.invoke_deid_cancelled();
        assert!(!window.get_deid_open());
        assert_eq!(tree_bytes(&dir.path("")), on_disk, "nothing written");
        assert_eq!(files(&session), before);
        assert!(session.workspace().pending().is_empty());
    }

    // @req-7.6 @unit: the De-identify dialog fits the 1024 × 700 window in
    // both themes: the title bar, both columns and the footer.
    #[test]
    fn the_de_identify_dialog_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("deid-fit");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.invoke_deidentify_requested();
            window.invoke_deid_regenerate_toggled(true);
            slint::platform::update_timers_and_animations();
            for label in [
                "De-identify",
                "Scope",
                "Close",
                "Profile",
                "No guarantee",
                "copies to write",
                "files with burned-in text",
                "De-identify note",
                "Cancel",
            ] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            let primary = window.get_deid_primary_text();
            let element = crate::test_support::find(window, &primary);
            let (at, size) = (element.absolute_position(), element.size());
            assert!(at.x + size.width <= 1024.5 && at.y + size.height <= 700.5);
            window.invoke_deid_cancelled();
        }
    }

    // @req-7.3 @req-7.5 @unit: the primary button writes the de-identified
    // copies and the change report beside the output folder; the dialog
    // shows what was written, inside the 1024 × 700 window in both themes,
    // and *Cancel* becomes *Close*. The loaded files, the originals on
    // disk and the pending edits are unchanged.
    #[test]
    fn de_identify_writes_the_copies_and_shows_what_it_did() {
        let dir = SessionDir::new("deid-run-window");
        let picker = Rc::new(crate::test_support::FakePicker {
            output_folder: Some(dir.path("out")),
            ..crate::test_support::FakePicker::default()
        });
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let originals = tree_bytes(&dir.path("patient"));
        let before = files(&session);
        window.invoke_deidentify_requested();
        window.invoke_deid_choose_output_folder();
        assert!(window.get_deid_can_run());
        window.invoke_deid_confirmed();

        assert!(!window.get_deid_busy());
        assert!(!window.get_deid_result_failed());
        let result: Vec<String> = window
            .get_deid_result()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert_eq!(
            result[0],
            format!(
                "Wrote {} de-identified copies to {}.",
                before.len(),
                dir.shown("out")
            ),
            "{result:?}"
        );
        assert!(
            result[1].contains(&dir.shown("out-report.json")),
            "{result:?}"
        );
        assert!(dir.path("out-report.json").exists());
        assert!(dir.path("out-report.csv").exists());
        assert_eq!(window.get_deid_cancel_text(), crate::deidentify::CLOSE_TEXT);
        assert_eq!(tree_bytes(&dir.path("patient")), originals);
        assert_eq!(files(&session), before);
        assert!(session.workspace().pending().is_empty());

        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            for label in ["Run result", "Close", "De-identify note"] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
        }
        window.invoke_deid_cancelled();
        assert!(!window.get_deid_open());
    }

    /// The disk, its writes of a copy held until `cancel` is set, as a run
    /// cancelled partway sees it.
    struct HeldUntilCancelled(Arc<AtomicBool>);

    impl sigiledit_save::SaveFs for HeldUntilCancelled {
        fn stamp(&self, path: &Path) -> std::io::Result<sigiledit_model::FileStamp> {
            StdSaveFs.stamp(path)
        }
        fn list(&self, dir: &Path) -> std::io::Result<Vec<String>> {
            StdSaveFs.list(dir)
        }
        fn exists(&self, path: &Path) -> bool {
            StdSaveFs.exists(path)
        }
        fn open_source(&self, path: &Path) -> std::io::Result<Box<dyn sigiledit_dicom::ReadSeek>> {
            StdSaveFs.open_source(path)
        }
        fn write_temp(
            &self,
            temp: &Path,
            write: &mut dyn FnMut(
                &mut dyn std::io::Write,
            ) -> Result<(), sigiledit_dicom::WriteError>,
        ) -> Result<(), sigiledit_dicom::WriteError> {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !self.0.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            StdSaveFs.write_temp(temp, write)
        }
        fn create_dir_all(&self, dir: &Path) -> std::io::Result<()> {
            StdSaveFs.create_dir_all(dir)
        }
        fn copy_backup(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            StdSaveFs.copy_backup(from, to)
        }
        fn swap(&self, temp: &Path, target: &Path) -> std::io::Result<()> {
            StdSaveFs.swap(temp, target)
        }
        fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            StdSaveFs.remove_file(path)
        }
        fn remove_dir(&self, dir: &Path) -> std::io::Result<()> {
            StdSaveFs.remove_dir(dir)
        }
        fn read_back(&self, path: &Path) -> std::io::Result<Box<dyn std::io::Read>> {
            StdSaveFs.read_back(path)
        }
        fn write_journal(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            StdSaveFs.write_journal(path, bytes)
        }
        fn write_private(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            StdSaveFs.write_private(path, bytes)
        }
        fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            StdSaveFs.write_new(path, bytes)
        }
        fn read_journal(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
            StdSaveFs.read_journal(path)
        }
        fn remove_journal(&self, path: &Path) -> std::io::Result<()> {
            StdSaveFs.remove_journal(path)
        }
    }

    // @req-7.5 @unit: closing the window while a De-identify run is writing
    // on its thread cancels the run and waits for it, so it leaves no output
    // folder, no temporary folder, no report or temporary report file, and
    // no report in the data folder before the app can end.
    #[test]
    fn closing_the_window_during_a_run_cancels_it_and_leaves_nothing() {
        let dir = SessionDir::new("deid-run-close");
        let data = dir.path("data");
        std::fs::create_dir_all(&data).unwrap();
        let picker = Rc::new(crate::test_support::FakePicker {
            output_folder: Some(dir.path("out")),
            ..crate::test_support::FakePicker::default()
        });
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let originals = tree_bytes(&dir.path("patient"));
        window.invoke_deidentify_requested();
        window.invoke_deid_choose_output_folder();
        assert!(window.get_deid_can_run());

        // A run on a thread of its own, as on the desktop, held partway
        // through writing the copies.
        let inner = &session.inner;
        let input = {
            let workspace = inner.workspace.borrow();
            inner
                .deidentify
                .borrow_mut()
                .start_run(&workspace, Some(&data))
                .expect("the run starts")
        };
        assert!(inner.deidentify.borrow().is_running());
        let cancel = Arc::new(AtomicBool::new(false));
        inner.deid_cancel.replace(Some(cancel.clone()));
        let arrived = inner.deid_arrived.clone();
        let started = Arc::new(AtomicBool::new(false));
        let thread = {
            let started = started.clone();
            std::thread::spawn(move || {
                started.store(true, Ordering::SeqCst);
                let disk = HeldUntilCancelled(cancel.clone());
                let result = crate::deid_run::run(input, &disk, &cancel);
                *arrived.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            })
        };
        inner.deid_thread.replace(Some(thread));
        while !started.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }

        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert!(inner.deid_thread.borrow().is_none(), "waited for");
        assert!(!inner.deidentify.borrow().is_running());
        assert!(window.get_deid_result_failed());
        let mut left: Vec<String> = std::fs::read_dir(dir.path(""))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["data", "patient"], "nothing beside the originals");
        assert_eq!(
            std::fs::read_dir(&data).unwrap().count(),
            0,
            "no report kept"
        );
        assert_eq!(tree_bytes(&dir.path("patient")), originals);
    }

    // @req-6.5 @unit: Tools › Rebuild DICOMDIR… opens Save changes in place
    // with Rebuild DICOMDIR ticked, the DICOMDIR its one file written.
    #[test]
    fn rebuild_dicomdir_opens_the_save_with_the_option_on() {
        let dir = SessionDir::new("rebuild-dicomdir-menu");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        assert!(window.get_can_rebuild_dicomdir());
        window.invoke_rebuild_dicomdir_requested();
        assert!(window.get_save_open());
        assert!(window.get_save_can_rebuild_dicomdir());
        assert!(window.get_save_rebuild_dicomdir());
        assert_eq!(window.get_save_files_written(), 1);
        assert!(window.get_save_can_confirm());
        window.invoke_save_rebuild_toggled(false);
        assert!(!window.get_save_rebuild_dicomdir());
        assert_eq!(window.get_save_files_written(), 0);
        assert!(!window.get_save_can_confirm());

        let plain = SessionDir::with_files(
            "rebuild-dicomdir-none",
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL),
        );
        let session = open_session(Rc::default());
        session.open_paths(vec![plain.path("patient")]);
        assert!(!session.window().get_can_rebuild_dicomdir());
    }

    // @req-6.4 @req-6.5 @unit: committing an edit of a file's own UID opens
    // Edit a UID with the option off; Cancel leaves the value being edited
    // and stages nothing. The other slices hold the series UID too, so the
    // box to give it to them shows, unticked: the option counts 0, the note
    // says the references are left, and Stage edit stages the edit alone,
    // the other slices and the references unchanged. Ticked, the other
    // slices and the references move with the edit, as one command.
    #[test]
    fn a_uid_edit_opens_edit_a_uid_and_stages_alone_with_the_option_off() {
        let (_dir, session, ct) = ct_shown("edit-uid");
        let window = session.window();
        let before = files(&session);
        window.invoke_tag_row_clicked(row_of(&session, "(0020,000E)").index);
        window.invoke_edit_value();
        window.invoke_value_edited("2.25.42".into());
        window.invoke_value_enter();
        assert!(window.get_edit_uid_open());
        assert!(session.workspace().pending().is_empty());
        assert_eq!(session.editing().unwrap().1, "2.25.42");
        assert!(
            window
                .get_edit_uid_context()
                .starts_with("(0020,000E) Series Instance UID · "),
        );
        assert_eq!(window.get_edit_uid_value(), "2.25.42");
        assert!(!window.get_edit_uid_follow());
        assert!(window.get_edit_uid_share_shown(), "the other slices");
        assert!(!window.get_edit_uid_share(), "unticked by default");
        assert!(window.get_edit_uid_share_enabled());
        // The structure set references the CT series, but those references
        // still point at the other slices: none would change.
        assert_eq!(
            window.get_edit_uid_option_text(),
            "Also update 0 references to the old UID in 0 other loaded files"
        );
        assert!(!window.get_edit_uid_option_enabled());
        assert!(
            window
                .get_edit_uid_shared_note()
                .contains("keep the old Series Instance UID"),
            "{}",
            window.get_edit_uid_shared_note()
        );
        assert!(window.get_edit_uid_can_confirm());

        window.invoke_edit_uid_cancelled();
        assert!(!window.get_edit_uid_open());
        assert_eq!(session.editing().unwrap().1, "2.25.42");
        assert!(session.workspace().pending().is_empty());
        assert_eq!(files(&session), before);

        window.invoke_value_enter();
        assert!(window.get_edit_uid_open());
        window.invoke_edit_uid_edited("2.25.43".into());
        window.invoke_edit_uid_confirmed();
        assert!(!window.get_edit_uid_open());
        assert!(session.editing().is_none());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::SetValue);
        assert_eq!(pending[0].files().into_iter().collect::<Vec<_>>(), [ct]);
        assert_eq!(pending[0].changes.len(), 1);
        assert_eq!(row_of(&session, "(0020,000E)").value, "2.25.43");
        assert!(session.undo());
        assert_eq!(files(&session), before);

        // Ticked: the other slices take the new UID, and the structure
        // set's references follow, in one command.
        window.invoke_tag_row_clicked(row_of(&session, "(0020,000E)").index);
        window.invoke_edit_value();
        window.invoke_value_edited("2.25.44".into());
        window.invoke_value_enter();
        assert!(window.get_edit_uid_open());
        window.invoke_edit_uid_share_toggled(true);
        assert!(window.get_edit_uid_share());
        assert!(window.get_edit_uid_follow(), "the references follow");
        assert!(window.get_edit_uid_option_enabled());
        assert_eq!(window.get_edit_uid_shared_note(), "");
        window.invoke_edit_uid_confirmed();
        assert!(!window.get_edit_uid_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::FollowUid);
        let changed = pending[0].files();
        let slices = session
            .workspace()
            .files()
            .iter()
            .filter(|open| {
                sigiledit_model::text::string(
                    &open.file.body,
                    0x0020_000E,
                    &sigiledit_model::text::charset_of(&open.file),
                )
                .as_deref()
                    == Some("2.25.44")
            })
            .count();
        assert!(slices > 1, "the other slices take the new UID");
        assert!(changed.len() > slices, "the structure set's references");
        assert!(session.undo());
        assert_eq!(files(&session), before);
    }

    // @req-4.4 @unit: Enter in the bulk edit's Element field moves to the
    // Value field and confirms nothing; Enter there confirms.
    #[test]
    fn enter_in_the_bulk_element_field_moves_to_the_value() {
        let dir = SessionDir::new("bulk-enter");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_tree_row_clicked(tree_row(&session, "CT-Sim"));
        window.invoke_bulk_edit_requested();
        slint::platform::update_timers_and_animations();
        let type_text = |text: &str| {
            for c in text.chars() {
                press_key(window, c.to_string().into());
            }
        };
        // The Element field has the focus.
        type_text("InstitutionName");
        assert_eq!(
            window.get_bulk_element_text(),
            "Institution Name (0008,0080)"
        );
        press_key(window, slint::platform::Key::Return.into());
        assert!(window.get_bulk_open(), "Enter in Element confirms nothing");
        assert!(session.workspace().pending().is_empty());
        // What is typed next goes to the Value field.
        type_text("TEST SITE");
        assert_eq!(window.get_bulk_value(), "TEST SITE");
        assert_eq!(window.get_bulk_element_query(), "InstitutionName");
        press_key(window, slint::platform::Key::Return.into());
        assert!(!window.get_bulk_open());
        assert_eq!(session.workspace().pending().len(), 1);
    }

    // @req-2.4 @unit: Tools › Merge Patients…, Split Patient… and Move
    // Files to Patient… follow the open patients and the tree's selection;
    // cancelling adds nothing, and a confirmed merge is one command that
    // regroups the tree and one undo restores.
    #[test]
    fn the_patient_commands_follow_the_patients_and_the_selection() {
        let dir = SessionDir::new("patient-commands");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        assert!(!window.get_can_merge_patients());
        assert!(!window.get_can_split_patient());
        assert!(!window.get_can_move_files());
        window.invoke_tree_row_clicked(tree_row(&session, "CT-Sim"));
        assert!(window.get_can_split_patient());
        assert!(!window.get_can_merge_patients(), "one patient");
        assert!(!window.get_can_move_files(), "no other patient");

        let second = test_corpus::patient_session(
            2,
            &test_corpus::SessionSpec::SMALL,
            &test_corpus::SECOND_PATIENT,
        );
        test_corpus::write_files(second, &dir.path("second")).unwrap();
        session.open_paths(vec![dir.path("second")]);
        assert!(window.get_can_merge_patients());
        assert!(window.get_can_split_patient());
        assert!(window.get_can_move_files());

        let before = files(&session);
        for title in ["Merge patients", "Split patient", "Move files to patient"] {
            match title {
                "Merge patients" => window.invoke_merge_patients_requested(),
                "Split patient" => window.invoke_split_patient_requested(),
                _ => window.invoke_move_files_requested(),
            }
            slint::platform::update_timers_and_animations();
            assert!(window.get_patient_dialog_open(), "{title}");
            assert_eq!(window.get_patient_title(), title);
            click_button(window, "Cancel");
            assert!(!window.get_patient_dialog_open(), "{title}");
            assert!(session.workspace().pending().is_empty());
            assert_eq!(files(&session), before);
        }
        window.invoke_merge_patients_requested();
        slint::platform::update_timers_and_animations();
        press_escape(window);
        assert!(!window.get_patient_dialog_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_merge_patients_requested();
        assert_eq!(
            window.get_patient_primary_text(),
            "Merge into SYN-CORPUS-0001"
        );
        assert!(window.get_patient_can_confirm());
        window.invoke_patient_confirmed();
        assert!(!window.get_patient_dialog_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::MergePatients);
        assert_eq!(window.get_pending_count(), 1);
        assert!(
            !window.get_can_merge_patients(),
            "one patient after the merge"
        );
        assert!(!window.get_can_move_files());

        assert!(session.undo());
        assert_eq!(files(&session), before);
        assert!(window.get_can_merge_patients());
    }

    // @req-4.4 @unit: the patient tree's context menu opens bulk edit on a
    // patient, a study (one under the (no Patient ID) group too) or a
    // series; the (no Patient ID) group and an instance have none.
    #[test]
    fn the_tree_opens_bulk_edit_on_a_patient_study_or_series() {
        let dir = SessionDir::new("bulk-tree");
        test_corpus::write_files(
            test_corpus::patient_session(
                3,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::NO_PATIENT_ID,
            ),
            &dir.path("nobody"),
        )
        .unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient"), dir.path("nobody")]);
        let window = session.window();
        for (row, title) in [
            (
                test_corpus::PATIENT_NAME,
                format!("Bulk edit · Patient {}", test_corpus::PATIENT_NAME),
            ),
            ("SYN1", "Bulk edit · Study SYN1".to_owned()),
            ("CT-Sim", "Bulk edit · CT-Sim · 3 files".to_owned()),
        ] {
            window.set_bulk_open(false);
            window.invoke_tree_bulk_edit(tree_row(&session, row));
            assert!(window.get_bulk_open(), "{row}");
            assert_eq!(window.get_bulk_title(), title.as_str());
        }
        window.set_bulk_open(false);
        for row in ["(no Patient ID)", "ct-001.dcm"] {
            window.invoke_tree_bulk_edit(tree_row(&session, row));
            assert!(!window.get_bulk_open(), "{row}");
        }
        // A study under the (no Patient ID) group is that group's files of
        // the study.
        let group = tree_row(&session, "(no Patient ID)");
        let study = window
            .get_tree_rows()
            .iter()
            .skip_while(|row| row.index <= group)
            .take_while(|row| row.kind != crate::ui::TreeRowKind::Patient)
            .find(|row| row.kind == crate::ui::TreeRowKind::Study)
            .expect("a study under (no Patient ID)");
        window.invoke_tree_bulk_edit(study.index);
        assert!(window.get_bulk_open());
        assert!(window.get_bulk_title().starts_with("Bulk edit · Study "));
        let in_group: usize = {
            let tree = session.inner.tree.borrow();
            let group = tree
                .tree()
                .patients
                .iter()
                .find(|p| !p.key.is_patient())
                .unwrap();
            assert_eq!(group.studies.len(), 1);
            group.studies[0]
                .series
                .iter()
                .map(|series| series.instances.len())
                .sum()
        };
        window.invoke_bulk_element_edited("InstitutionName".into());
        window.invoke_bulk_value_edited("TEST SITE".into());
        assert_eq!(
            window.get_bulk_primary_text(),
            format!("Set in {in_group} files").as_str()
        );
        assert!(session.workspace().pending().is_empty());
    }

    // @req-4.5 @unit: Find and Replace previews before it replaces; Cancel
    // and Esc add no pending change, and the replace is one.
    #[test]
    fn find_and_replace_previews_first_and_cancelling_adds_nothing() {
        let dir = SessionDir::new("replace-cancel");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let before = files(&session);
        let count = before.len();
        for cancel in [true, false] {
            window.invoke_replace_requested();
            slint::platform::update_timers_and_animations();
            assert!(window.get_replace_open());
            window.invoke_replace_find_edited("SYNTHETIC".into());
            window.invoke_replace_replace_edited("SITE".into());
            assert!(!window.get_replace_can_confirm());
            window.invoke_replace_preview_requested();
            assert!(window.get_replace_can_confirm());
            assert!(
                window
                    .get_replace_preview()
                    .ends_with(&format!(" in {count} files will change")),
                "{}",
                window.get_replace_preview()
            );
            if cancel {
                click_button(window, "Cancel");
            } else {
                press_escape(window);
            }
            assert!(!window.get_replace_open());
            assert!(session.workspace().pending().is_empty());
            assert_eq!(files(&session), before);
        }
        window.invoke_replace_requested();
        window.invoke_replace_find_edited("SYNTHETIC".into());
        window.invoke_replace_confirmed();
        assert!(window.get_replace_open(), "no preview, no replace");
        assert!(session.workspace().pending().is_empty());
        window.invoke_replace_preview_requested();
        window.invoke_replace_confirmed();
        assert!(!window.get_replace_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::FindReplace);
        assert!(session.undo());
        assert_eq!(files(&session), before);
    }

    // @req-4.4 @req-4.5: both dialogs fit the 1024 × 700 window in both
    // themes.
    #[test]
    fn both_dialogs_fit_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("bulk-replace-fit");
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            let fits = |labels: &[&str]| {
                for label in labels {
                    let element = crate::test_support::find(window, label);
                    let (at, size) = (element.absolute_position(), element.size());
                    assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                    assert!(
                        at.x >= 0.0
                            && at.y >= 0.0
                            && at.x + size.width <= 1024.5
                            && at.y + size.height <= 700.5,
                        "{theme:?}: {label} at {at:?}, {size:?}"
                    );
                }
            };
            // Every file, with a value no file can store, so the blocked
            // list is at its longest.
            let all: Vec<FileId> = session.workspace().files().iter().map(|f| f.id).collect();
            session
                .inner
                .open_bulk_edit(sigiledit_model::BulkScope::Files(all));
            window.invoke_bulk_element_edited("SeriesNumber".into());
            window.invoke_bulk_value_edited("abc".into());
            slint::platform::update_timers_and_animations();
            assert_eq!(window.get_bulk_blocked().row_count(), 6);
            fits(&[
                "Bulk edit",
                "Element",
                "Value",
                "Bulk edit preview",
                "Set in 0 files",
            ]);
            window.set_bulk_open(false);

            window.invoke_replace_requested();
            window.invoke_replace_find_edited("SYNTHETIC".into());
            window.invoke_replace_preview_requested();
            slint::platform::update_timers_and_animations();
            let primary = window.get_replace_primary_text().to_string();
            fits(&[
                "Find and replace",
                "Find",
                "Replace with",
                "Replace match options",
                "Replace preview",
                primary.as_str(),
            ]);
        }
    }

    /// (0008,0080) Institution Name, which every corpus file has.
    const INSTITUTION_NAME: u32 = 0x0008_0080;

    /// A session at the minimum window that autosaves to a recovery file in
    /// `dir`'s `appdata` folder.
    fn recovering(dir: &SessionDir) -> (Session, RecoveryStore) {
        let store = RecoveryStore::new(dir.path("appdata/SigilEdit/recovery.json"));
        let session = open_session(Rc::default());
        session.enable_recovery(store.clone());
        (session, store)
    }

    /// Opens the small session in `session` and sets Institution Name in
    /// each of its first `count` files, one command each.
    fn institution_edits(session: &Session, dir: &SessionDir, count: usize) {
        session.open_paths(vec![dir.path("patient")]);
        let ids: Vec<FileId> = session
            .workspace()
            .files()
            .iter()
            .take(count)
            .map(|f| f.id)
            .collect();
        for (n, id) in ids.into_iter().enumerate() {
            session
                .apply(
                    CommandKind::SetValue,
                    vec![Edit::set_value(
                        id,
                        sigiledit_model::ElementPath::top(INSTITUTION_NAME),
                        format!("EDIT {n}"),
                    )],
                    Source::User,
                )
                .unwrap();
        }
    }

    fn wait(ms: u64) {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    }

    // @req-9.7: the recovery file is written within the autosave delay of a
    // change, even while changes go on, and is gone once nothing is pending:
    // after undoing every edit, after Discard, after a save and after the
    // quit prompt's Discard.
    #[test]
    fn pending_edits_are_autosaved_and_the_file_goes_with_them() {
        let dir = SessionDir::new("recovery-autosave");
        let (session, store) = recovering(&dir);
        institution_edits(&session, &dir, 1);
        assert!(!store.path().exists());
        wait(1_000);
        assert!(!store.path().exists());
        // A change meanwhile does not put the write off.
        institution_edits(&session, &dir, 2);
        wait(1_000);
        assert!(store.path().exists());
        let written = store.load().unwrap().unwrap().record;
        assert_eq!(written, session.workspace().recovery_record().unwrap());
        assert_eq!(written.summary().edits, 3);

        while session.undo() {}
        assert!(!store.path().exists());
        wait(5_000);
        assert!(!store.path().exists());

        session.redo();
        wait(2_000);
        assert!(store.path().exists());
        session.discard();
        assert!(!store.path().exists());

        institution_edits(&session, &dir, 1);
        session.autosave_now();
        assert!(store.path().exists());
        session.clear_history();
        assert!(!store.path().exists());
        assert!(!session.window().get_can_undo());

        institution_edits(&session, &dir, 1);
        session.autosave_now();
        assert!(store.path().exists());
        session.window().invoke_close_discarding();
        assert!(!store.path().exists());
        wait(5_000);
        assert!(!store.path().exists());
    }

    #[test]
    fn without_a_store_nothing_is_written() {
        let dir = SessionDir::new("recovery-none");
        let session = open_session(Rc::default());
        institution_edits(&session, &dir, 1);
        session.autosave_now();
        wait(5_000);
        assert!(!dir.path("appdata").exists());
        assert!(!session.offer_recovery());
    }

    /// A recovery file with `count` edits left behind by a session that
    /// ended without discarding them.
    fn crashed(dir: &SessionDir, count: usize) {
        let (session, _) = recovering(dir);
        institution_edits(&session, dir, count);
        session.autosave_now();
    }

    // @req-9.7: a recovery file left at launch is offered with the time,
    // the counts and one line per edit; Discard deletes it.
    #[test]
    fn a_file_left_behind_is_offered_and_discard_deletes_it() {
        let dir = SessionDir::new("recovery-offer");
        crashed(&dir, 5);
        let (session, store) = recovering(&dir);
        let window = session.window();
        assert!(session.offer_recovery());
        slint::platform::update_timers_and_animations();
        assert!(exists(window, "Recover unsaved edits"));
        let time = recovery::time_text(store.load().unwrap().unwrap().modified);
        assert_eq!(
            window.get_recover_message(),
            format!(
                "SigilEdit closed unexpectedly at {time}. 5 unsaved edits on 1 patient can be \
                 restored. Your files were not changed."
            )
        );
        let lines: Vec<String> = window
            .get_recover_lines()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert_eq!(lines.len(), 5);
        assert!(
            lines
                .iter()
                .all(|line| line.starts_with("Set Institution Name · "))
        );
        for line in &lines {
            assert!(exists(window, line), "{line}");
        }
        click_recover(window, "Discard");
        assert!(!store.path().exists());
        assert!(!exists(window, "Recover unsaved edits"));
        assert!(session.workspace().files().is_empty());
        assert!(session.workspace().pending().is_empty());
        // Edits made after that are autosaved as usual.
        institution_edits(&session, &dir, 1);
        wait(2_000);
        assert!(store.path().exists());
    }

    /// Clicks the *Recover unsaved edits* button labelled `label`.
    fn click_recover(window: &AppWindow, label: &str) {
        use i_slint_backend_testing::ElementHandle;
        use i_slint_core::items::AccessibleRole;
        let card = crate::test_support::find(window, "Recover unsaved edits");
        let (at, size) = (card.absolute_position(), card.size());
        ElementHandle::find_by_accessible_label(window, label)
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .find(|e| {
                let p = e.absolute_position();
                p.x >= at.x && p.y >= at.y && p.x <= at.x + size.width && p.y <= at.y + size.height
            })
            .unwrap_or_else(|| panic!("the dialog's {label:?} button"))
            .mock_single_click(slint::platform::PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    // @req-9.7: Restore edits reopens the files and puts the edits back in
    // order, as pending changes that undo like any other; the file is
    // written again for them.
    #[test]
    fn restore_edits_puts_the_edits_back_as_pending_changes() {
        let dir = SessionDir::new("recovery-restore");
        let expected = {
            let (session, _) = recovering(&dir);
            institution_edits(&session, &dir, 5);
            session.autosave_now();
            session
                .workspace()
                .pending()
                .iter()
                .map(|c| c.description.clone())
                .collect::<Vec<_>>()
        };
        let (session, store) = recovering(&dir);
        assert!(session.offer_recovery());
        // Nothing is autosaved while the dialog asks: the file stays as left.
        let left = std::fs::read_to_string(store.path()).unwrap();
        session.autosave_now();
        wait(5_000);
        assert_eq!(std::fs::read_to_string(store.path()).unwrap(), left);

        let window = session.window();
        click_recover(window, "Restore edits");
        assert!(!exists(window, "Recover unsaved edits"));
        assert!(!exists(window, "Some edits were not restored"));
        let restored: Vec<_> = session
            .workspace()
            .pending()
            .iter()
            .map(|c| c.description.clone())
            .collect();
        assert_eq!(restored, expected);
        // Only the files the edits change are opened again.
        assert_eq!(session.workspace().files().len(), 5);
        assert_eq!(window.get_pending_count(), 5);
        assert!(window.get_can_undo());
        wait(2_000);
        assert_eq!(
            store.load().unwrap().unwrap().record,
            session.workspace().recovery_record().unwrap()
        );
        while session.undo() {}
        assert!(!store.path().exists());
    }

    // @req-9.7: a file that has moved is listed as not restored with its
    // edits, and the rest are restored.
    #[test]
    fn edits_of_a_moved_file_are_listed_and_the_rest_restored() {
        let dir = SessionDir::new("recovery-moved");
        crashed(&dir, 3);
        let (session, store) = recovering(&dir);
        let moved = store.load().unwrap().unwrap().record.paths()[0].clone();
        let name = file_name(&moved);
        std::fs::rename(&moved, dir.path("moved.dcm")).unwrap();
        assert!(session.offer_recovery());
        click_recover(session.window(), "Restore edits");
        let window = session.window();
        assert_eq!(
            window.get_dictionary_error_title(),
            "Some edits were not restored"
        );
        let text = window.get_dictionary_error_text().to_string();
        assert!(text.starts_with("2 of 3 unsaved edits restored."), "{text}");
        assert!(text.contains(&format!("{name} was not found")), "{text}");
        assert_eq!(session.workspace().pending().len(), 2);
        assert!(!exists(window, "Files skipped"));
    }

    // @req-9.7: with no recovery file, as after a clean quit, no dialog
    // shows; a file that cannot be used is reported, deleted, and does not
    // crash the app; one that cannot be read is reported and kept.
    #[test]
    fn no_file_shows_nothing_and_a_bad_file_is_reported() {
        let dir = SessionDir::new("recovery-bad");
        let (session, store) = recovering(&dir);
        assert!(!session.offer_recovery());
        assert!(!exists(session.window(), "Recover unsaved edits"));

        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "{ not a record").unwrap();
        assert!(!session.offer_recovery());
        let window = session.window();
        assert!(!exists(window, "Recover unsaved edits"));
        assert_eq!(
            window.get_dictionary_error_title(),
            "Unsaved edits could not be recovered"
        );
        assert!(
            window
                .get_dictionary_error_text()
                .starts_with("It could not be used: the file is damaged")
        );
        assert!(!store.path().exists());

        // One that cannot be read, here a folder in its place, is reported
        // and kept for the next launch.
        std::fs::create_dir(store.path()).unwrap();
        assert!(!session.offer_recovery());
        assert!(
            window
                .get_dictionary_error_text()
                .starts_with("The file could not be read: ")
        );
        assert!(store.path().is_dir());
    }

    // Story rules (1.12, 1.13): the dialog fits the 1024 × 700 window in
    // both themes, with a long list.
    #[test]
    fn the_recover_dialog_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("recovery-fit");
        crashed(&dir, 5);
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let (session, _) = recovering(&dir);
            session.window().invoke_choose_theme(theme);
            assert!(session.offer_recovery());
            let window = session.window();
            let many: Vec<SharedString> = (0..40)
                .map(|n| format!("Set Institution Name · CT-Sim · {n} files").into())
                .collect();
            window.set_recover_lines(ModelRc::new(VecModel::from(many)));
            slint::platform::update_timers_and_animations();
            for label in ["Recover unsaved edits", "Unsaved edits", "Restore edits"] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
        }
    }

    /// Every file under `dir`, with its bytes.
    fn files_under(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut out = std::collections::BTreeMap::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(files_under(&path));
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.insert(path, bytes);
            }
        }
        out
    }

    /// The DICOM files of `files`: those named `.dcm`.
    fn dicom_files(
        files: std::collections::BTreeMap<PathBuf, Vec<u8>>,
    ) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        files
            .into_iter()
            .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "dcm"))
            .collect()
    }

    /// The names of the exported change logs under `dir`, sorted.
    fn change_logs_under(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = files_under(dir)
            .into_keys()
            .filter_map(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|name| name.starts_with("changelog"))
            .collect();
        names.sort();
        names
    }

    /// Patient's Name of the file at `path`, read whole from disk.
    fn name_on_disk(path: &Path) -> String {
        let bytes = std::fs::read(path).unwrap();
        let file = sigiledit_dicom::parse_bytes(&bytes, sigiledit_dicom::LoadMode::Full)
            .expect("a whole file");
        match &file.body.get(0x0010_0010).unwrap().value {
            sigiledit_dicom::Value::Bytes(bytes) => {
                String::from_utf8_lossy(bytes).trim_end().to_owned()
            }
            _ => panic!("a value"),
        }
    }

    // @req-9.1 @unit: File › Save and *Review & save…* open the dialog;
    // *Cancel*, ✕ and Esc close it and write nothing.
    #[test]
    fn the_save_dialog_opens_and_cancelling_writes_nothing() {
        let (dir, session) = edited("save-cancel");
        let window = session.window();
        let before = files_under(&dir.path("patient"));
        assert!(window.get_can_save());

        window.invoke_save_requested();
        assert!(window.get_save_open());
        assert!(exists(window, "Save changes"));
        assert_eq!(window.get_save_heading(), "Overwrite 1 file in 1 folder");
        assert_eq!(window.get_save_listing(), "CT (1) in ct.");
        assert_eq!(window.get_save_primary_text(), "Overwrite 1 file");
        assert!(window.get_save_can_confirm());
        assert!(window.get_save_keep_backups());
        assert_eq!(
            window.get_save_undo_note(),
            crate::save_dialog::UNDO_NOTE_IN_PLACE
        );
        click_button(window, "Cancel");
        assert!(!window.get_save_open());

        click_button(window, "Review & save…");
        assert!(window.get_save_open());
        click_button(window, "Close");
        assert!(!window.get_save_open());

        assert!(session.open_save_dialog());
        press_escape(window);
        assert!(!window.get_save_open());

        assert_eq!(files_under(&dir.path("patient")), before);
        assert_eq!(session.workspace().pending().len(), 1);
    }

    /// The real disk, whose [`Disk::persist`] calls back only when the
    /// test says, as the web build's write to the user's folders does.
    #[derive(Default)]
    struct SlowDisk(RefCell<Option<crate::disk::Persisted>>);

    impl crate::disk::Disk for SlowDisk {
        fn files(&self) -> std::sync::Arc<dyn sigiledit_model::FileSource> {
            crate::disk::StdDisk.files()
        }

        fn save_fs(&self) -> &dyn sigiledit_save::SaveFs {
            crate::disk::StdDisk.save_fs()
        }

        fn persist(&self, done: crate::disk::Persisted) {
            assert!(self.0.replace(Some(done)).is_none(), "one save at a time");
        }
    }

    impl SlowDisk {
        /// Ends the write waiting, with `result`.
        fn finish(&self, result: Result<(), String>) {
            let done = self.0.take().expect("a write waiting");
            done(result);
            slint::platform::update_timers_and_animations();
        }
    }

    /// A save in place confirmed on a [`SlowDisk`], whose write has not
    /// ended: the dialog stays open, says *Saving…*, and *Cancel*, ✕, Esc,
    /// undo and opening the dialog again do nothing.
    fn saving_slowly(test: &str) -> (SessionDir, Session, Rc<SlowDisk>) {
        let disk = Rc::new(SlowDisk::default());
        let (dir, session) = edited_on(
            test,
            crate::test_support::open_session_with_disk(disk.clone()),
        );
        let window = session.window();
        assert!(session.open_save_dialog());
        click_button(window, "Overwrite 1 file");
        assert!(window.get_save_open());
        assert!(window.get_save_busy());
        assert_eq!(window.get_save_primary_text(), SAVING);
        assert!(!window.get_save_can_confirm());

        click_button(window, "Cancel");
        assert!(window.get_save_open(), "Cancel waits for the save");
        click_button(window, "Close");
        assert!(window.get_save_open(), "✕ waits for the save");
        press_escape(window);
        assert!(window.get_save_open(), "Esc waits for the save");
        assert!(!session.undo(), "nothing is undone mid-save");
        assert!(!session.open_save_dialog(), "no second save mid-save");
        assert_eq!(session.workspace().pending().len(), 1);
        (dir, session, disk)
    }

    // @req-9.1 @unit: on the web the save ends after the browser has
    // written it; until then the dialog cannot be closed and nothing can
    // be edited, so no edit made meanwhile is cleared by the save's end.
    #[test]
    fn the_save_dialog_waits_for_a_slow_write_and_then_closes() {
        let (dir, session, disk) = saving_slowly("save-slow");
        let window = session.window();
        disk.finish(Ok(()));
        assert!(!window.get_save_open());
        assert!(!window.get_save_busy());
        assert!(session.workspace().pending().is_empty());
        assert_eq!(
            name_on_disk(&dir.path("patient/ct/ct-001.dcm")),
            "EDITED^NAME"
        );
    }

    // @req-9.1 @unit: a slow write that fails is reported in the dialog,
    // which is still open, and the edits stay pending.
    #[test]
    fn a_slow_write_that_fails_is_shown_in_the_open_dialog() {
        let (_dir, session, disk) = saving_slowly("save-slow-fails");
        let window = session.window();
        disk.finish(Err("The browser refused to write ct-001.dcm.".to_owned()));
        assert!(window.get_save_open());
        assert!(!window.get_save_busy());
        assert_eq!(
            window.get_save_error(),
            "The browser refused to write ct-001.dcm."
        );
        assert_ne!(window.get_save_primary_text(), SAVING);
        assert_eq!(session.workspace().pending().len(), 1);
        click_button(window, "Cancel");
        assert!(!window.get_save_open());
    }

    // @req-6.2 @unit: choosing new SOP Instance UIDs in the dialog works
    // its dry run out again; the save in place writes the new UID and the
    // updated reference, and the files are read back with them, no link
    // broken. Cancel writes nothing, and the dialog opens again on Keep.
    #[test]
    fn new_sop_instance_uids_are_chosen_saved_and_read_back() {
        let (dir, session) = edited("save-new-uids");
        let window = session.window();
        let before = files_under(&dir.path("patient"));
        let ct = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        let uid = |session: &Session| match &session
            .workspace()
            .get(ct)
            .unwrap()
            .file
            .body
            .get(0x0008_0018)
            .unwrap()
            .value
        {
            sigiledit_dicom::Value::Bytes(bytes) => String::from_utf8_lossy(bytes)
                .trim_end_matches(['\0', ' '])
                .to_owned(),
            _ => panic!("a value"),
        };
        let old = uid(&session);

        assert!(session.open_save_dialog());
        assert!(!window.get_save_uid_new());
        assert_eq!(window.get_save_files_written(), 1);
        window.invoke_save_uid_choice_toggled(true);
        assert!(window.get_save_uid_new());
        assert_eq!(window.get_save_files_written(), 2);
        assert_eq!(window.get_save_primary_text(), "Overwrite 2 files");
        click_button(window, "Cancel");
        assert_eq!(files_under(&dir.path("patient")), before);
        assert_eq!(uid(&session), old);

        assert!(session.open_save_dialog());
        assert!(!window.get_save_uid_new(), "Keep each time it opens");
        window.invoke_save_uid_choice_toggled(true);
        click_button(window, "Overwrite 2 files");
        assert!(!window.get_save_open());
        let new = uid(&session);
        assert_ne!(new, old);
        assert!(session.workspace().pending().is_empty());
        let scan = sigiledit_model::scan_references(
            &session.workspace(),
            sigiledit_model::TargetKind::SopInstance,
            &new,
            None,
        );
        assert!(!scan.hits.is_empty(), "the structure set holds the new UID");
        assert_eq!(
            sigiledit_model::ReferenceGraph::build(&session.workspace()).broken_count(),
            0
        );
    }

    // @req-9.1 @req-4.3 @unit: a save writes the file, clears the history,
    // and the same file can be edited, with a length change, and saved
    // again, with no changed-on-disk warning for SigilEdit's own write.
    #[test]
    fn a_save_clears_the_history_and_the_file_can_be_saved_again() {
        let (dir, session) = edited("save-again");
        let window = session.window();
        let path = dir.path("patient/ct/ct-001.dcm");
        let original = std::fs::read(&path).unwrap();
        assert!(session.open_save_dialog());
        click_button(window, "Overwrite 1 file");
        assert!(!window.get_save_open());
        assert_eq!(name_on_disk(&path), "EDITED^NAME");
        assert!(session.workspace().pending().is_empty());
        assert!(!window.get_can_undo() && !window.get_can_redo());
        assert!(!window.get_can_save());
        let backups = dir.path("patient/ct/.sigiledit-backups");
        let made = dicom_files(files_under(&backups));
        assert_eq!(made.len(), 1);
        assert_eq!(made.values().next(), Some(&original));
        // The change log is exported beside the backup (9.5).
        let logs = change_logs_under(&backups);
        assert_eq!(logs, ["changelog.csv", "changelog.json"]);

        let id = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0010_0010),
                    "A MUCH LONGER NAME^THAN BEFORE",
                )],
                Source::User,
            )
            .unwrap();
        assert!(session.open_save_dialog());
        assert_eq!(window.get_save_changed_title(), "");
        assert!(window.get_save_can_confirm());
        click_button(window, "Overwrite 1 file");
        assert!(!window.get_save_open());
        assert_eq!(name_on_disk(&path), "A MUCH LONGER NAME^THAN BEFORE");
        assert_eq!(dicom_files(files_under(&backups)).len(), 2);
        // The second save's export takes names of its own.
        assert_eq!(
            change_logs_under(&backups),
            [
                "changelog (2).csv",
                "changelog (2).json",
                "changelog.csv",
                "changelog.json"
            ]
        );
    }

    // @req-9.1 @unit: a failed save says which file and why, keeps the
    // edits pending, and changes nothing on disk.
    #[test]
    fn a_failed_save_keeps_the_edits_and_says_which_file_and_why() {
        let dir = SessionDir::new("save-fails");
        // Backups can't go in a folder that is a file.
        let picker = Rc::new(crate::test_support::FakePicker {
            backup_folder: Some(dir.path("patient/rt/rtplan-01.dcm")),
            ..Default::default()
        });
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        let id = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0008_0080),
                    "FAILS",
                )],
                Source::User,
            )
            .unwrap();
        let window = session.window();
        let before = files_under(&dir.path("patient"));
        assert!(session.open_save_dialog());
        click_button(window, "Choose…");
        assert_eq!(
            window.get_save_backup_folder(),
            dir.shown("patient/rt/rtplan-01.dcm")
        );
        click_button(window, "Overwrite 1 file");
        assert!(window.get_save_open());
        let error = window.get_save_error().to_string();
        assert!(error.starts_with("Couldn't write ct-001.dcm: "), "{error}");
        assert!(
            error.ends_with("No file was changed, and your edits are still pending."),
            "{error}"
        );
        assert_eq!(session.workspace().pending().len(), 1);
        assert!(window.get_can_undo());
        assert_eq!(files_under(&dir.path("patient")), before);
    }

    /// The close prompt's button labelled `label`.
    fn prompt_button(window: &AppWindow, label: &str) -> i_slint_backend_testing::ElementHandle {
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(window, "CardButton")
            .find(|button| button.accessible_label().as_deref() == Some(label))
            .unwrap_or_else(|| panic!("a card button {label:?}"))
    }

    // @req-9.1 @unit: the close prompt's *Save…* opens the dialog, and the
    // window closes once the save is done; cancelled, it stays.
    #[test]
    fn saving_from_the_close_prompt_closes_the_window() {
        let (dir, session) = edited("save-close");
        let window = session.window();
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        prompt_button(window, "Save…").mock_single_click(slint::platform::PointerEventButton::Left);
        assert!(window.get_save_open());
        click_button(window, "Cancel");
        assert!(window.window().is_visible());

        // Saved from the dialog itself, the window stays.
        assert!(session.open_save_dialog());
        click_button(window, "Overwrite 1 file");
        assert!(window.window().is_visible());
        assert_eq!(
            name_on_disk(&dir.path("patient/ct/ct-001.dcm")),
            "EDITED^NAME"
        );

        let id = session.workspace().files()[0].id;
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0008_0080),
                    "CLOSING",
                )],
                Source::User,
            )
            .unwrap();
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        prompt_button(window, "Save…").mock_single_click(slint::platform::PointerEventButton::Left);
        click_button(window, "Overwrite 1 file");
        assert!(session.workspace().pending().is_empty());
        assert!(!window.window().is_visible());
    }

    /// The HNC_001-shaped patient (Feature F16, decision 2), its CT made
    /// small, in `patient/`, with a second patient in `second/` when
    /// `second`, opened in a session whose output folder is `out/`.
    fn hnc_open(test: &str, second: bool) -> (SessionDir, Session) {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        let dir = SessionDir::with_files(
            test,
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        let mut paths = vec![dir.path("patient")];
        if second {
            let files = test_corpus::patient_session(
                21,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::SECOND_PATIENT,
            );
            test_corpus::write_files(files, &dir.path("second")).unwrap();
            paths.push(dir.path("second"));
        }
        let session = open_session(Rc::new(crate::test_support::FakePicker {
            output_folder: Some(dir.path("out")),
            ..crate::test_support::FakePicker::default()
        }));
        session.open_paths(paths);
        (dir, session)
    }

    /// The labels of the patient rows, in the tree's order.
    fn patient_rows(session: &Session) -> Vec<String> {
        session
            .window()
            .get_tree_rows()
            .iter()
            .filter(|row| row.kind == crate::ui::TreeRowKind::Patient)
            .map(|row| row.label.to_string())
            .collect()
    }

    /// The tree row labelled `label`, from row `from` on.
    fn tree_row_from(session: &Session, from: usize, label: &str) -> crate::ui::PatientTreeRow {
        session
            .window()
            .get_tree_rows()
            .iter()
            .skip(from)
            .find(|row| row.label == label)
            .unwrap_or_else(|| panic!("a tree row {label:?}"))
    }

    /// The open file `name` under the folder `folder` of `dir`.
    fn file_in(session: &Session, dir: &SessionDir, folder: &str, name: &str) -> FileId {
        let folder = dir.path(folder);
        session
            .workspace()
            .files()
            .iter()
            .find(|open| {
                open.location.file_name() == name
                    && matches!(&open.location, Location::Disk(path) if path.starts_with(&folder))
            })
            .unwrap_or_else(|| panic!("{name} in {}", folder.display()))
            .id
    }

    /// Sets the Institution Name of `file`, as one pending command.
    fn edit_institution(session: &Session, file: FileId, value: &str) {
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    file,
                    sigiledit_model::ElementPath::top(0x0008_0080),
                    value,
                )],
                Source::User,
            )
            .unwrap();
    }

    /// Presses Control (Cmd on macOS) and `key` together.
    fn press_ctrl(window: &AppWindow, key: char) {
        let control = slint::SharedString::from(slint::platform::Key::Control);
        let key = slint::SharedString::from(key.to_string());
        for event in [
            slint::platform::WindowEvent::KeyPressed {
                text: control.clone(),
            },
            slint::platform::WindowEvent::KeyPressed { text: key.clone() },
            slint::platform::WindowEvent::KeyReleased { text: key },
            slint::platform::WindowEvent::KeyReleased { text: control },
        ] {
            window.window().dispatch_event(event);
        }
        slint::platform::update_timers_and_animations();
    }

    const CLOSE_TITLE: &str = "Close with pending changes?";

    // Story 1046: File › Close Patient (Ctrl+W) is enabled with a patient
    // selected, on the HNC_001-shaped original and on its de-identified
    // copy, and closes one with no pending changes at once: the tree, the
    // selection and the status bar show what is left.
    #[test]
    fn close_patient_closes_a_clean_original_or_copy_at_once() {
        let (dir, session) = hnc_open("close-patient-clean", false);
        let window = session.window();
        window.invoke_deidentify_requested();
        window.invoke_deid_choose_output_folder();
        assert!(window.get_deid_can_run(), "{}", window.get_deid_blocked());
        window.invoke_deid_confirmed();
        assert!(!window.get_deid_result_failed());
        window.invoke_deid_cancelled();
        session.open_paths(vec![dir.path("out")]);
        let original = test_corpus::HNC_PATIENT_NAME.to_owned();
        let copy = "ANON-0001".to_owned();
        let mut patients = patient_rows(&session);
        patients.sort();
        assert_eq!(patients, [copy.clone(), original.clone()]);
        let files = session.workspace().files().len();
        assert!(!window.get_can_close(), "nothing is selected");
        assert!(!window.get_tree_close_available());

        // The copy, by Ctrl+W.
        let row = tree_row_from(&session, 0, &copy);
        window.invoke_tree_row_clicked(row.index);
        assert!(window.get_can_close());
        assert!(window.get_tree_close_available());
        press_ctrl(window, 'w');
        assert!(!exists(window, CLOSE_TITLE), "nothing was pending");
        assert_eq!(patient_rows(&session), std::slice::from_ref(&original));
        assert_eq!(session.workspace().files().len(), files / 2);
        assert!(
            window
                .get_status_left()
                .starts_with("1 patient · 1 study · "),
            "{}",
            window.get_status_left()
        );
        assert_eq!(session.selection(), Selection::None);
        assert!(!window.get_can_close());

        // The original, by the menu's callback.
        click_tree_row(&session, &original);
        assert!(window.get_can_close());
        window.invoke_close_patient_requested();
        assert!(session.workspace().files().is_empty());
        assert!(patient_rows(&session).is_empty());
        assert_eq!(window.get_status_left(), "No files open");
        assert!(
            window.window().is_visible(),
            "closing a patient keeps the app"
        );
    }

    // Story 1046: with pending changes in what is closing, Close asks once,
    // counting only those; Cancel keeps every file and change, and Discard
    // closes, dropping them, while the other patient's change stays. Save…
    // is offered only when what is closing holds every pending change.
    #[test]
    fn close_with_pending_changes_asks_once_and_cancel_keeps_everything() {
        let (dir, session) = hnc_open("close-patient-pending", true);
        let window = session.window();
        let ct = file_in(&session, &dir, "patient", "ct-001.dcm");
        let plan = file_in(&session, &dir, "patient", "rtplan-1.dcm");
        let other = file_in(&session, &dir, "second", "ct-001.dcm");
        edit_institution(&session, ct, "CT EDIT");
        edit_institution(&session, plan, "PLAN EDIT");
        edit_institution(&session, other, "OTHER EDIT");
        let files = session.workspace().files().len();

        window.invoke_tree_row_clicked(0);
        window.invoke_close_patient_requested();
        assert!(exists(window, CLOSE_TITLE));
        assert!(exists(window, &crate::pending::close_files_text(2, 1)));
        assert!(
            !exists(window, "Save…"),
            "the second patient's edit is pending too"
        );
        // Cancel keeps it all.
        prompt_button(window, "Cancel")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert!(!exists(window, CLOSE_TITLE));
        assert_eq!(session.workspace().files().len(), files);
        assert_eq!(session.workspace().pending().len(), 3);
        // Escape does too.
        window.invoke_close_patient_requested();
        press_key(
            window,
            slint::SharedString::from(slint::platform::Key::Escape),
        );
        assert!(!exists(window, CLOSE_TITLE));
        assert_eq!(session.workspace().files().len(), files);

        // Discard closes the patient, and drops its two edits only.
        window.invoke_close_patient_requested();
        prompt_button(window, "Discard")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(patient_rows(&session), ["SYNTHETIC^SECOND"]);
        assert_eq!(session.workspace().pending().len(), 1);
        assert_eq!(session.workspace().pending_files(), HashSet::from([other]));
        assert_eq!(window.get_pending_count(), 1);
        assert!(window.window().is_visible());

        // Closing what holds every pending change offers Save… as well.
        window.invoke_tree_row_clicked(0);
        window.invoke_close_patient_requested();
        assert!(exists(window, &crate::pending::close_files_text(1, 0)));
        assert_eq!(
            prompt_button(window, "Save…").accessible_enabled(),
            Some(true)
        );
        prompt_button(window, "Discard")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert!(session.workspace().files().is_empty());
        assert!(session.workspace().pending().is_empty());
        assert!(window.window().is_visible());
    }

    // Story 1046: the close prompt's Save… for Close saves, then closes
    // the files, and the window stays.
    #[test]
    fn saving_from_the_close_prompt_of_close_patient_closes_the_files() {
        let (dir, session) = hnc_open("close-patient-save", false);
        let window = session.window();
        let ct = file_in(&session, &dir, "patient", "ct-001.dcm");
        edit_institution(&session, ct, "SAVED EDIT");
        window.invoke_tree_row_clicked(0);
        window.invoke_close_patient_requested();
        prompt_button(window, "Save…").mock_single_click(slint::platform::PointerEventButton::Left);
        assert!(window.get_save_open());
        click_button(window, "Overwrite 1 file");
        assert!(session.workspace().files().is_empty());
        assert!(window.window().is_visible(), "the window stays");
        let bytes = std::fs::read(dir.path("patient/ct/ct-001.dcm")).unwrap();
        let on_disk = sigiledit_dicom::parse_bytes(&bytes, sigiledit_dicom::LoadMode::Full)
            .expect("a whole file");
        match &on_disk.body.get(0x0008_0080).unwrap().value {
            sigiledit_dicom::Value::Bytes(bytes) => {
                assert_eq!(String::from_utf8_lossy(bytes).trim_end(), "SAVED EDIT");
            }
            _ => panic!("a value"),
        }
    }

    // Story 1046: with several rows selected, Close closes the topmost
    // patients, studies and series: two series close as two, and a patient
    // with one of its series as the patient; the rest stays open.
    #[test]
    fn close_acts_on_the_topmost_rows_selected() {
        let (_dir, session) = hnc_open("close-patient-topmost", true);
        let window = session.window();
        let series_of = |label: &str| -> Vec<FileId> {
            let tree = sigiledit_model::build_tree(&session.workspace());
            tree.series()
                .find(|series| series.label.starts_with(label))
                .unwrap_or_else(|| panic!("a series {label:?}"))
                .instances
                .iter()
                .map(|instance| instance.id)
                .collect()
        };
        let ct_label = format!("{} · 6 instances", test_corpus::HNC_CT_DESCRIPTION);
        let ct = tree_row_from(&session, 0, &ct_label);
        let ct_files = series_of(test_corpus::HNC_CT_DESCRIPTION);
        let rows: Vec<crate::ui::PatientTreeRow> = window.get_tree_rows().iter().collect();
        let other_series = rows
            .iter()
            .find(|row| row.kind == crate::ui::TreeRowKind::Series && row.index != ct.index)
            .unwrap()
            .clone();
        let before = session.workspace().files().len();

        // Two series, and a file inside the first: the two series close.
        window.invoke_tree_row_clicked(ct.index);
        window.invoke_tree_row_ctrl_clicked(other_series.index);
        window.invoke_tree_row_ctrl_clicked(ct.index + 1);
        let closing = session.inner.tree.borrow().files_to_close();
        assert!(closing.starts_with(&ct_files), "{closing:?}");
        assert!(closing.len() > ct_files.len());
        window.invoke_tree_close(ct.index);
        let after = session.workspace().files().len();
        assert_eq!(after, before - closing.len());
        assert!(
            ct_files
                .iter()
                .all(|id| session.workspace().get(*id).is_none())
        );
        assert_eq!(patient_rows(&session).len(), 2, "both patients stay");

        // The HNC patient with one of its series left: the patient closes.
        window.invoke_tree_row_clicked(0);
        let series = tree_row_from(&session, 0, &other_series_label(&session));
        window.invoke_tree_row_ctrl_clicked(series.index);
        window.invoke_tree_close(0);
        assert_eq!(patient_rows(&session), ["SYNTHETIC^SECOND"]);

        // A file alone is not closed: Close is not available.
        let file = window
            .get_tree_rows()
            .iter()
            .find(|row| row.kind == crate::ui::TreeRowKind::Instance)
            .unwrap();
        window.invoke_tree_row_clicked(file.index);
        assert!(!window.get_can_close());
        assert!(!window.get_tree_close_available());
        let left = session.workspace().files().len();
        window.invoke_close_patient_requested();
        assert_eq!(session.workspace().files().len(), left);
    }

    /// The label of the first series row of the first patient.
    fn other_series_label(session: &Session) -> String {
        session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.kind == crate::ui::TreeRowKind::Series)
            .unwrap()
            .label
            .to_string()
    }

    // Story 1046: File › Exit quits at once with nothing pending in any
    // patient; with a change pending it asks first, as closing the window
    // does, and Cancel keeps the window and the change.
    #[test]
    fn exit_quits_and_asks_first_with_pending_changes() {
        let (_dir, session) = hnc_open("exit-clean", false);
        window_is_shown(&session);
        session.window().invoke_exit_requested();
        assert!(!session.window().window().is_visible());

        let (dir, session) = hnc_open("exit-pending", true);
        let window = session.window();
        let other = file_in(&session, &dir, "second", "ct-001.dcm");
        edit_institution(&session, other, "OTHER EDIT");
        window_is_shown(&session);
        window.invoke_exit_requested();
        assert!(exists(window, "Close SigilEdit with pending changes?"));
        assert!(exists(window, &crate::pending::close_text(1)));
        prompt_button(window, "Cancel")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert!(window.window().is_visible());
        assert_eq!(session.workspace().pending().len(), 1);
        // A Close prompt cancelled before does not turn Exit's Discard into
        // a Close.
        window.invoke_tree_row_clicked(0);
        window.invoke_close_patient_requested();
        assert!(!exists(window, CLOSE_TITLE), "the HNC patient is clean");
        window.invoke_tree_row_clicked(0);
        window.invoke_close_patient_requested();
        assert!(exists(window, CLOSE_TITLE));
        prompt_button(window, "Cancel")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        window.invoke_exit_requested();
        prompt_button(window, "Discard")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert!(!window.window().is_visible());
        assert!(session.workspace().pending().is_empty());
    }

    /// Shows `session`'s window, as a running app's is.
    fn window_is_shown(session: &Session) {
        session.window().show().unwrap();
        assert!(session.window().window().is_visible());
    }

    /// The `Glow` elements on screen, with their opacity now.
    fn glows(window: &AppWindow) -> Vec<f32> {
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(window, "Glow")
            .map(|glow| glow.computed_opacity())
            .collect()
    }

    // Story 1046: a small confirmation, such as Discard pending changes,
    // has the accent glow, which pulses slowly; with reduced motion it
    // stays lit. The large dialogs, Save changes and De-identify, and the
    // Compliance view, where the profiles are chosen, have none.
    #[test]
    fn small_confirmations_glow_and_large_dialogs_do_not() {
        let (_dir, session) = edited("confirm-glow");
        let window = session.window();
        // The session starts with the machine's own setting, which is
        // reduced on a Windows agent with animations off: pin it.
        window.global::<crate::ui::Motion>().set_reduced(false);
        assert!(glows(window).is_empty(), "no dialog is open");
        crate::test_support::find(window, "Discard")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
        assert!(exists(window, "Discard pending changes?"));
        let mut seen = Vec::new();
        for _ in 0..8 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
            slint::platform::update_timers_and_animations();
            let now = glows(window);
            assert_eq!(now.len(), 1, "one glow, the card's");
            seen.push(now[0]);
        }
        let (low, high) = seen
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        assert!(low >= 0.34 && high <= 1.0, "{seen:?}");
        assert!(high - low > 0.3, "it pulses over 2.4 s: {seen:?}");

        // Reduced motion: lit, and still.
        window.global::<crate::ui::Motion>().set_reduced(true);
        for _ in 0..4 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
            slint::platform::update_timers_and_animations();
            assert_eq!(glows(window), [1.0]);
        }
        press_key(
            window,
            slint::SharedString::from(slint::platform::Key::Escape),
        );
        assert!(!exists(window, "Discard pending changes?"));
        window.global::<crate::ui::Motion>().set_reduced(false);

        // The close prompt is one of the small ones too.
        window.invoke_exit_requested();
        assert!(exists(window, "Close SigilEdit with pending changes?"));
        assert_eq!(glows(window).len(), 1);
        prompt_button(window, "Cancel")
            .mock_single_click(slint::platform::PointerEventButton::Left);

        // The large dialogs have none.
        assert!(session.open_save_dialog());
        assert!(window.get_save_open());
        assert!(glows(window).is_empty(), "Save changes");
        click_button(window, "Cancel");
        window.invoke_deidentify_requested();
        assert!(window.get_deid_open());
        assert!(glows(window).is_empty(), "De-identify");
        window.invoke_deid_cancelled();
        window.invoke_open_compliance();
        assert_eq!(window.get_main_view(), crate::ui::MainView::Compliance);
        assert!(glows(window).is_empty(), "Compliance");
    }

    // Story rules (1.12, 1.13): the dialog fits the 1024 × 700 window in
    // both themes, its buttons in view.
    #[test]
    fn the_save_dialog_fits_the_minimum_window_in_both_themes() {
        let (_dir, session) = edited("save-fit");
        let window = session.window();
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            assert!(session.open_save_dialog());
            slint::platform::update_timers_and_animations();
            for label in [
                "Save changes",
                "Close",
                "Cancel",
                "Overwrite 1 file",
                "Save mode",
            ] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            click_button(window, "Cancel");

            // *Write copies*, with each of its options.
            assert!(session.open_copies_dialog());
            slint::platform::update_timers_and_animations();
            for label in [
                "Save changes",
                "Cancel",
                "Write 1 copy",
                "Output folder",
                "Folder layout",
                "If a file exists",
                "File names",
                "Also copy the 9 unedited files",
            ] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            assert!(window.get_save_copies_mode());
            click_button(window, "Cancel");
        }
    }

    /// The `.dcm` files under `dir`, at any depth.
    fn dcm_files_under(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|ext| ext == "dcm") {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }

    // Story 1044: File › Write Copies… with files selected in the patient
    // tree writes copies of those only, on the HNC_001-shaped patient and
    // another; the edits of the files outside the selection stay pending,
    // and so do the rest, so none is lost.
    #[test]
    fn write_copies_writes_only_the_files_selected() {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        let dir = crate::test_support::SessionDir::with_files(
            "copies-of-selection",
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        test_corpus::write_files(
            test_corpus::patient_session(
                51,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::SECOND_PATIENT,
            ),
            &dir.path("second"),
        )
        .unwrap();
        let picker = Rc::new(crate::test_support::FakePicker {
            output_folder: Some(dir.path("out")),
            ..Default::default()
        });
        std::fs::create_dir_all(dir.path("out")).unwrap();
        let session = open_session(picker.clone());
        session.open_paths(vec![dir.path("patient"), dir.path("second")]);
        let window = session.window();
        let id = |folder: &str, name: &str| {
            let path = dir.path(&format!("{folder}/{name}"));
            session
                .workspace()
                .files()
                .iter()
                .find(|f| f.location == Location::Disk(path.clone()))
                .unwrap()
                .id
        };
        let (plan, dose, other) = (
            id("patient", "rt/rtplan-1.dcm"),
            id("patient", "rt/rtdose-1.dcm"),
            id("second", "rt/rtplan-01.dcm"),
        );
        for file in [plan, dose, other] {
            session
                .apply(
                    CommandKind::SetValue,
                    vec![Edit::set_value(
                        file,
                        sigiledit_dicom::ElementPath::top(0x0008_0080),
                        "SELECTED",
                    )],
                    Source::User,
                )
                .unwrap();
        }
        let row = |file: FileId| {
            let label = session.workspace().get(file).unwrap().location.file_name();
            let skip = if file == other {
                window
                    .get_tree_rows()
                    .iter()
                    .position(|r| r.label == "SYNTHETIC^SECOND")
                    .unwrap()
            } else {
                0
            };
            window
                .get_tree_rows()
                .iter()
                .skip(skip)
                .find(|r| r.label == label)
                .unwrap()
                .index
        };

        // Two of the three edited files, of one patient.
        window.invoke_tree_row_clicked(row(plan));
        window.invoke_tree_row_ctrl_clicked(row(dose));
        assert!(session.open_copies_dialog());
        click_button(window, "Choose…");
        // The dialog says the copies take the selection only, counts what
        // it writes, and that the other edits stay pending.
        assert_eq!(
            window.get_save_summary(),
            "2 edits · 2 tags · 2 of 3 edited files · 1 patient"
        );
        assert_eq!(
            window.get_save_copies_note(),
            "Copies of the selection: 2 of 3 edited files. The other 1 keeps its edits pending."
        );
        assert_eq!(
            window.get_save_undo_note(),
            crate::save_dialog::UNDO_NOTE_SELECTION
        );
        assert_eq!(window.get_save_primary_text(), "Write 2 copies");
        // In place saves every file, and says so.
        window.invoke_save_mode_chosen(false);
        assert_eq!(
            window.get_save_summary(),
            "3 edits · 3 tags · 3 files · 2 patients"
        );
        assert_eq!(window.get_save_copies_note(), "");
        assert_eq!(
            window.get_save_undo_note(),
            crate::save_dialog::UNDO_NOTE_IN_PLACE
        );
        window.invoke_save_mode_chosen(true);
        assert_eq!(
            window.get_save_undo_note(),
            crate::save_dialog::UNDO_NOTE_SELECTION
        );
        click_button(window, "Write 2 copies");
        assert!(
            !window.get_save_open(),
            "the dialog closes: {}",
            window.get_save_error()
        );
        assert_eq!(dcm_files_under(&dir.path("out")).len(), 2);
        assert_eq!(session.workspace().pending().len(), 3, "nothing is lost");

        // One file of each patient.
        let _ = std::fs::remove_dir_all(dir.path("out"));
        std::fs::create_dir_all(dir.path("out")).unwrap();
        window.invoke_tree_row_clicked(row(plan));
        window.invoke_tree_row_ctrl_clicked(row(other));
        assert_eq!(session.selected_files(), [plan, other]);
        assert!(session.open_copies_dialog());
        click_button(window, "Choose…");
        click_button(window, "Write 2 copies");
        let written = dcm_files_under(&dir.path("out"));
        assert_eq!(written.len(), 2);
        let ids: BTreeSet<String> = written
            .iter()
            .map(|path| {
                let file = sigiledit_dicom::parse_bytes(
                    &std::fs::read(path).unwrap(),
                    sigiledit_dicom::LoadMode::Full,
                )
                .unwrap();
                sigiledit_model::text::string(
                    &file.body,
                    0x0010_0020,
                    &sigiledit_standard::SpecificCharacterSet::default(),
                )
                .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            ids,
            [
                test_corpus::HNC_PATIENT_ID.to_owned(),
                test_corpus::SECOND_PATIENT.id.unwrap().to_owned()
            ]
            .into_iter()
            .collect()
        );

        // Every edited file selected: the edits are dropped, as after any
        // write of copies.
        let _ = std::fs::remove_dir_all(dir.path("out"));
        std::fs::create_dir_all(dir.path("out")).unwrap();
        window.invoke_tree_row_ctrl_clicked(row(dose));
        assert!(session.open_copies_dialog());
        click_button(window, "Choose…");
        click_button(window, "Write 3 copies");
        assert_eq!(dcm_files_under(&dir.path("out")).len(), 3);
        assert!(session.workspace().pending().is_empty());
    }

    /// The *Interrupted save* dialog's OK.
    fn click_interrupted_ok(window: &AppWindow) {
        use i_slint_backend_testing::ElementHandle;
        use i_slint_core::items::AccessibleRole;
        let card = crate::test_support::find(window, recovery::INTERRUPTED_SAVE_TITLE);
        let (at, size) = (card.absolute_position(), card.size());
        ElementHandle::find_by_accessible_label(window, "OK")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .find(|e| {
                let p = e.absolute_position();
                p.x >= at.x && p.y >= at.y && p.x <= at.x + size.width && p.y <= at.y + size.height
            })
            .expect("the dialog's OK button")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    /// The real disk, whose `nth` swap, counted from 0, crashes: a panic
    /// before it does anything, as when the app is killed.
    struct CrashAtSwap {
        nth: usize,
        swaps: std::cell::Cell<usize>,
    }

    impl sigiledit_save::SaveFs for CrashAtSwap {
        fn stamp(&self, path: &Path) -> std::io::Result<sigiledit_model::FileStamp> {
            StdSaveFs.stamp(path)
        }
        fn list(&self, dir: &Path) -> std::io::Result<Vec<String>> {
            StdSaveFs.list(dir)
        }
        fn exists(&self, path: &Path) -> bool {
            StdSaveFs.exists(path)
        }
        fn open_source(&self, path: &Path) -> std::io::Result<Box<dyn sigiledit_dicom::ReadSeek>> {
            StdSaveFs.open_source(path)
        }
        fn write_temp(
            &self,
            temp: &Path,
            write: &mut dyn FnMut(
                &mut dyn std::io::Write,
            ) -> Result<(), sigiledit_dicom::WriteError>,
        ) -> Result<(), sigiledit_dicom::WriteError> {
            StdSaveFs.write_temp(temp, write)
        }
        fn create_dir_all(&self, dir: &Path) -> std::io::Result<()> {
            StdSaveFs.create_dir_all(dir)
        }
        fn copy_backup(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            StdSaveFs.copy_backup(from, to)
        }
        fn swap(&self, temp: &Path, target: &Path) -> std::io::Result<()> {
            let now = self.swaps.replace(self.swaps.get() + 1);
            if now == self.nth {
                panic!("SigilEdit is killed while saving");
            }
            StdSaveFs.swap(temp, target)
        }
        fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            StdSaveFs.remove_file(path)
        }
        fn remove_dir(&self, dir: &Path) -> std::io::Result<()> {
            StdSaveFs.remove_dir(dir)
        }
        fn read_back(&self, path: &Path) -> std::io::Result<Box<dyn std::io::Read>> {
            StdSaveFs.read_back(path)
        }
        fn write_journal(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            StdSaveFs.write_journal(path, bytes)
        }
        fn write_private(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            StdSaveFs.write_private(path, bytes)
        }
        fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            StdSaveFs.write_new(path, bytes)
        }
        fn read_journal(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
            StdSaveFs.read_journal(path)
        }
        fn remove_journal(&self, path: &Path) -> std::io::Result<()> {
            StdSaveFs.remove_journal(path)
        }
    }

    /// A session that autosaved its edits to 3 files and was killed at its
    /// save's second swap: the plan it was saving, and each file's bytes
    /// before.
    fn killed_while_saving(dir: &SessionDir) -> (sigiledit_save::SavePlan, Vec<Vec<u8>>) {
        let (session, store) = recovering(dir);
        institution_edits(&session, dir, 3);
        session.autosave_now();
        let plan = sigiledit_save::plan(
            &session.workspace(),
            &sigiledit_save::SaveOptions::new("2026-12-07"),
            &StdSaveFs,
        );
        let originals = plan
            .entries
            .iter()
            .map(|entry| std::fs::read(&entry.target).unwrap())
            .collect();
        let spec = JournalSpec {
            path: store.journal_path(),
            started: SystemTime::now(),
        };
        let fs = CrashAtSwap {
            nth: 1,
            swaps: std::cell::Cell::new(0),
        };
        let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sigiledit_save::execute(&plan, &session.workspace(), &fs, Some(&spec))
        }));
        assert!(killed.is_err(), "the save is killed");
        assert!(store.journal_path().exists());
        assert!(store.path().exists());
        (plan, originals)
    }

    fn targets(plan: &sigiledit_save::SavePlan) -> Vec<Vec<u8>> {
        plan.entries
            .iter()
            .map(|entry| std::fs::read(&entry.target).unwrap())
            .collect()
    }

    // @req-9.6 @unit: a save in place writes through the journal beside
    // the recovery file and removes it once done; several files are backed
    // up even with backups turned off.
    #[test]
    fn a_save_with_a_store_leaves_no_journal() {
        let dir = SessionDir::new("save-journal");
        let (session, store) = recovering(&dir);
        institution_edits(&session, &dir, 2);
        let window = session.window();
        assert!(session.open_save_dialog());
        assert!(window.get_save_backups_forced());
        assert!(exists(window, "Backups always on"));
        window.invoke_save_backups_toggled(false);
        assert!(window.get_save_keep_backups(), "still on");
        click_button(window, "Overwrite 2 files");
        assert!(!window.get_save_open());
        assert!(session.workspace().pending().is_empty());
        assert!(!store.journal_path().exists());
        let backups = files_under(&dir.path("patient"))
            .into_keys()
            .filter(|path| {
                path.components()
                    .any(|part| part.as_os_str() == sigiledit_save::BACKUP_FOLDER)
            })
            .filter(|path| path.extension().is_some_and(|ext| ext == "dcm"))
            .count();
        assert_eq!(backups, 2, "both backed up");
    }

    // @req-9.5 @unit: a save writes its change log to the data folder,
    // beside the recovery file and as private as it, before the history is
    // cleared; Export Change Log… then writes it where the user picks.
    #[test]
    fn a_save_keeps_its_change_log_and_export_change_log_writes_it() {
        let dir = SessionDir::new("save-change-log");
        let picker = Rc::new(crate::test_support::FakePicker {
            change_log_folder: Some(dir.path("exported")),
            ..Default::default()
        });
        let store = RecoveryStore::new(dir.path("appdata/SigilEdit/recovery.json"));
        let session = open_session(picker.clone());
        session.enable_recovery(store.clone());
        let window = session.window();
        assert!(!window.get_can_export_change_log(), "no log kept yet");
        institution_edits(&session, &dir, 1);
        assert!(session.open_save_dialog());
        assert_eq!(window.get_save_tags_changed(), 1);
        click_button(window, "Overwrite 1 file");
        assert!(!window.get_save_open());
        assert!(session.workspace().pending().is_empty(), "history cleared");

        let data = store.data_dir();
        let kept: Vec<String> = std::fs::read_dir(&data)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(crate::change_log::PREFIX))
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        let log = sigiledit_save::ChangeLog::from_json(
            &std::fs::read_to_string(data.join(&kept[0])).unwrap(),
        )
        .unwrap();
        assert_eq!(log.rows.len(), 1);
        assert_eq!(log.rows[0].tag, "(0008,0080) Institution Name");
        assert_eq!(log.rows[0].new, "EDIT 0");
        assert_eq!(log.rows[0].source, "You");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(data.join(&kept[0]))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(window.get_can_export_change_log());

        window.invoke_export_change_log_requested();
        assert_eq!(picker.calls.get(), 1);
        let exported = dir.path("exported");
        let read = |name: &str| std::fs::read_to_string(exported.join(name)).unwrap();
        assert_eq!(
            sigiledit_save::ChangeLog::from_json(&read("changelog.json")),
            Ok(log)
        );
        assert!(read("changelog.csv").contains("EDIT 0"));
        assert!(!exists(window, "The change log was not exported"));
    }

    // @req-9.4 @unit: File › Dry Run… opens the dialog, scrolled to its dry
    // run; with nothing pending it does nothing.
    #[test]
    fn dry_run_opens_the_dialog_at_its_dry_run() {
        let (dir, session) = edited("dry-run-menu");
        let window = session.window();
        let before = files_under(&dir.path("patient"));
        window.invoke_dry_run_requested();
        assert!(window.get_save_open());
        assert!(window.get_save_show_dry_run());
        assert_eq!(window.get_save_files_written(), 1);
        assert!(exists(window, "Dry run"));
        click_button(window, "Cancel");
        // File › Save opens it at the top again.
        assert!(session.open_save_dialog());
        assert!(!window.get_save_show_dry_run());
        click_button(window, "Cancel");
        assert_eq!(files_under(&dir.path("patient")), before, "nothing written");

        session.discard();
        assert!(!session.open_dry_run());
        assert!(!window.get_save_open());
    }

    // @req-9.6 @unit: an interrupted save whose temporary files are all
    // there is finished at launch, reported before anything else, and its
    // edits, now saved, are not offered again.
    #[test]
    fn an_interrupted_save_is_finished_at_launch_and_reported_first() {
        let dir = SessionDir::new("interrupted-finish");
        let (plan, originals) = killed_while_saving(&dir);
        let (session, store) = recovering(&dir);
        let window = session.window();
        assert!(session.recover_at_launch());
        slint::platform::update_timers_and_animations();
        assert!(exists(window, "Interrupted save"));
        assert!(!exists(window, "Recover unsaved edits"));
        let text = window.get_interrupted_save_text().to_string();
        assert!(text.starts_with("SigilEdit closed at "), "{text}");
        assert!(
            text.ends_with(
                " while saving 3 files. The save was finished: every file holds the saved edits."
            ),
            "{text}"
        );
        let now = targets(&plan);
        assert!(now.iter().zip(&originals).all(|(new, old)| new != old));
        assert!(!store.journal_path().exists());
        assert!(!store.path().exists(), "the saved edits are not offered");

        click_interrupted_ok(window);
        assert!(!exists(window, "Interrupted save"));
        assert!(!exists(window, "Recover unsaved edits"));
    }

    // @req-9.6 @unit: one that cannot be finished is rolled back, and
    // *Recover unsaved edits* offers its edits once OK is pressed.
    #[test]
    fn an_interrupted_save_is_rolled_back_and_its_edits_offered_after_ok() {
        let dir = SessionDir::new("interrupted-roll-back");
        let (plan, originals) = killed_while_saving(&dir);
        std::fs::remove_file(&plan.entries[2].temp).unwrap();
        let (session, store) = recovering(&dir);
        let window = session.window();
        assert!(session.recover_at_launch());
        slint::platform::update_timers_and_animations();
        assert!(window.get_interrupted_save_text().ends_with(
            "The save was rolled back from the backups: every file is as it was before."
        ));
        assert_eq!(targets(&plan), originals);
        assert!(!store.journal_path().exists());
        assert!(store.path().exists(), "the edits are kept");
        assert!(!exists(window, "Recover unsaved edits"));

        click_interrupted_ok(window);
        assert!(exists(window, "Recover unsaved edits"));
    }

    // @req-9.6 @unit: with no journal, the recovery file is offered at
    // once; a copy without the claim recovers nothing.
    #[test]
    fn only_the_copy_holding_the_claim_recovers() {
        let dir = SessionDir::new("interrupted-claim");
        crashed(&dir, 2);
        let (session, _) = recovering(&dir);
        assert!(!session.recover_at_launch());
        assert!(exists(session.window(), "Recover unsaved edits"));
        drop(session);

        let dir = SessionDir::new("interrupted-second-copy");
        killed_while_saving(&dir);
        let (first, store) = recovering(&dir);
        let second = open_session(Rc::default());
        assert!(!second.enable_recovery(store.clone()));
        assert!(!second.recover_at_launch());
        assert!(!exists(second.window(), "Interrupted save"));
        assert!(store.journal_path().exists(), "left for the first copy");
        drop(first);
    }

    /// The small session, opened, with its first RT Structure Set shown.
    fn rtstruct_shown(test: &str) -> (SessionDir, Session, FileId) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::default());
        crate::test_support::unfold_inspector(&session);
        session.open_paths(vec![dir.path("patient")]);
        click_tree_row(&session, "rtstruct-01.dcm");
        let file = session.shown_file().expect("the structure set is shown");
        (dir, session, file)
    }

    fn structure_rows(session: &Session) -> Vec<crate::ui::StructureRow> {
        session.window().get_structure_rows().iter().collect()
    }

    /// The path of the first top-level element `tag` of `file`.
    fn top_path(session: &Session, file: FileId, tag: u32) -> NodePath {
        let workspace = session.workspace();
        let body = &workspace.get(file).unwrap().file.body;
        let index = body.elements.iter().position(|e| e.tag == tag).unwrap();
        NodePath::top(Part::Body, index, tag)
    }

    // @req-5.1: an RT Structure Set shows the structure set view, titled and
    // with its column heads; any other instance hides it.
    #[test]
    fn the_structure_set_view_shows_for_an_rt_structure_set_only() {
        let (_dir, session, _) = rtstruct_shown("structure-view-shows");
        let window = session.window();
        assert_eq!(window.get_inspector_view(), InspectorView::StructureSet);
        // The series the set is drawn on, named as the patient tree names it.
        let ct_series = session
            .inner
            .tree
            .borrow()
            .tree()
            .series()
            .find(|series| series.modality == "CT")
            .unwrap()
            .name
            .clone();
        assert_eq!(
            window.get_structure_subtitle(),
            format!("RTSTRUCT · 1 structure · on {ct_series}")
        );
        for label in ["Structure set view", "Pending changes"] {
            assert!(exists(window, label), "{label}");
        }
        for text in ["Structure set view", "NAME", "CONTOURS", "SLICES"] {
            let shown =
                i_slint_backend_testing::ElementHandle::find_by_element_type_name(window, "Text")
                    .any(|element| element.accessible_label().is_some_and(|l| l == text));
            assert!(shown, "{text}");
        }
        let rows = structure_rows(&session);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!((row.name.as_str(), row.type_label.as_str()), ("PTV", "PTV"));
        assert_eq!((row.contours.as_str(), row.slices.as_str()), ("1", "1"));
        assert!(row.has_color);
        assert_eq!(row.color, slint::Color::from_rgb_u8(255, 0, 0));
        assert!(exists(window, "PTV, PTV, 1 contour, 1 slice"));

        click_tree_row(&session, "ct-001.dcm");
        assert_eq!(window.get_inspector_view(), InspectorView::None);
        assert!(!exists(window, "Structure set view"));
        assert!(structure_rows(&session).is_empty());
        // An RT Plan shows the plan view instead.
        click_tree_row(&session, "rtplan-01.dcm");
        assert_eq!(window.get_inspector_view(), InspectorView::Plan);
        assert!(!exists(window, "Structure set view"));
    }

    // @req-5.1: selection is two-way between the view and the tag tree.
    #[test]
    fn selecting_a_structure_and_its_items_in_the_tag_tree_go_together() {
        let (_dir, session, file) = rtstruct_shown("structure-view-select");
        let window = session.window();
        window.set_main_view(MainView::Find);
        window.invoke_structure_row_clicked(0);
        let roi_item = top_path(&session, file, 0x3006_0020).item_at(0).unwrap();
        assert_eq!(session.selected_tag(), Some(roi_item.clone()));
        assert_eq!(window.get_main_view(), MainView::Tags);
        // The collapsed sequence above it opened, and its row is listed.
        assert!(
            window
                .get_tag_rows()
                .iter()
                .any(|row| row.selected && row.depth == 1)
        );
        assert!(structure_rows(&session)[0].selected);
        assert!(session.workspace().pending().is_empty());

        // A row inside the structure's ROI Contour item selects it.
        let contour_item = top_path(&session, file, 0x3006_0039).item_at(0).unwrap();
        let color = contour_item.element_at(0, 0x3006_002A).unwrap();
        select_node(&session, &top_path(&session, file, 0x0008_0016));
        assert!(!structure_rows(&session)[0].selected);
        session.inner.reveal_row(&color);
        assert!(structure_rows(&session)[0].selected);
        // A click on a top-level row clears it.
        let top = window
            .get_tag_rows()
            .iter()
            .find(|row| row.tag == "(0008,0016)")
            .unwrap();
        window.invoke_tag_row_clicked(top.index);
        assert!(!structure_rows(&session)[0].selected);
        // So does the RT ROI Observations sequence's own row, which is in no
        // structure's item.
        select_node(&session, &top_path(&session, file, 0x3006_0080));
        assert!(!structure_rows(&session)[0].selected);
        let observation = top_path(&session, file, 0x3006_0080).item_at(0).unwrap();
        select_node(&session, &observation);
        assert!(structure_rows(&session)[0].selected);
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.1: a pending edit to a structure's name, colour or contours
    // shows in the view at once, and undo restores it.
    #[test]
    fn pending_edits_show_in_the_structure_set_view() {
        use sigiledit_model::{ElementPath, PathStep};
        let (_dir, session, file) = rtstruct_shown("structure-view-edits");
        let step = |sequence: u32| PathStep { sequence, item: 0 };
        let set = |path: ElementPath, value: &str| {
            session
                .apply(
                    CommandKind::SetValue,
                    vec![Edit::set_value(file, path, value)],
                    Source::User,
                )
                .unwrap();
        };
        set(
            ElementPath::nested(vec![step(0x3006_0020)], 0x3006_0026),
            "PTV_7000",
        );
        assert_eq!(structure_rows(&session)[0].name, "PTV_7000");
        set(
            ElementPath::nested(vec![step(0x3006_0039)], 0x3006_002A),
            "0\\128\\255 ",
        );
        let row = &structure_rows(&session)[0];
        assert_eq!(row.color, slint::Color::from_rgb_u8(0, 128, 255));
        assert_eq!(row.name, "PTV_7000");

        // Remove the one contour through Edit › Remove Item.
        let contours = top_path(&session, file, 0x3006_0039)
            .item_at(0)
            .unwrap()
            .element_at(1, 0x3006_0040)
            .unwrap()
            .item_at(0)
            .unwrap();
        select_node(&session, &contours);
        session.inner.item_command(ItemCommand::Remove);
        let row = &structure_rows(&session)[0];
        assert_eq!((row.contours.as_str(), row.slices.as_str()), ("0", "0"));
        assert_eq!(session.workspace().pending().len(), 3);

        // Undo restores each.
        assert!(session.undo());
        let row = &structure_rows(&session)[0];
        assert_eq!((row.contours.as_str(), row.slices.as_str()), ("1", "1"));
        assert!(session.undo());
        assert_eq!(
            structure_rows(&session)[0].color,
            slint::Color::from_rgb_u8(255, 0, 0)
        );
        assert!(session.undo());
        assert_eq!(structure_rows(&session)[0].name, "PTV");

        // The view itself changes nothing.
        session.window().invoke_structure_row_clicked(0);
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.1: with the structure set view shown, it and pending changes
    // both fit the minimum window, in both themes.
    #[test]
    fn the_structure_set_view_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("structure-view-fit");
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let session = open_session(Rc::default());
            crate::test_support::unfold_inspector(&session);
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            click_tree_row(&session, "rtstruct-01.dcm");
            slint::platform::update_timers_and_animations();
            let window = session.window();
            for label in [
                "Structure set view",
                "Pending changes",
                "PTV, PTV, 1 contour, 1 slice",
            ] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= crate::test_support::INSPECTOR_WINDOW_WIDTH + 0.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            let view = crate::test_support::find(window, "Structure set view");
            let pending = crate::test_support::find(window, "Pending changes");
            assert!(view.size().height >= 140.0, "{theme:?}");
            assert!(pending.size().height >= 160.0, "{theme:?}");
            assert!(
                view.absolute_position().y + view.size().height
                    <= pending.absolute_position().y + 0.5,
                "{theme:?}: the view is above pending changes"
            );
        }
    }

    /// The small session, opened, with its RT Plan shown.
    fn rtplan_shown(test: &str) -> (SessionDir, Session, FileId) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::default());
        crate::test_support::unfold_inspector(&session);
        session.open_paths(vec![dir.path("patient")]);
        click_tree_row(&session, "rtplan-01.dcm");
        let file = session.shown_file().expect("the plan is shown");
        (dir, session, file)
    }

    fn plan_rows(session: &Session) -> Vec<crate::ui::PlanRow> {
        session.window().get_plan_rows().iter().collect()
    }

    fn plan_titles(session: &Session) -> Vec<String> {
        plan_rows(session)
            .iter()
            .map(|row| row.title.to_string())
            .collect()
    }

    /// The path of the element `tag` of the item `item` of `file`: the
    /// first element with that tag.
    fn child(session: &Session, file: FileId, item: &NodePath, tag: u32) -> NodePath {
        let workspace = session.workspace();
        let open = workspace.get(file).unwrap();
        let data_set = &item.item(&open.file).unwrap().data_set;
        let index = data_set.elements.iter().position(|e| e.tag == tag).unwrap();
        item.element_at(index, tag).unwrap()
    }

    /// The path of control point `point` of beam `beam` of `file`.
    fn control_point(session: &Session, file: FileId, beam: usize, point: usize) -> NodePath {
        let beam = top_path(session, file, 0x300A_00B0).item_at(beam).unwrap();
        child(session, file, &beam, 0x300A_0111)
            .item_at(point)
            .unwrap()
    }

    // @req-5.2: an RT Plan shows the plan view, its beams closed; a CT or
    // an RT Structure Set does not.
    #[test]
    fn the_plan_view_shows_for_an_rt_plan_only() {
        let (_dir, session, _) = rtplan_shown("plan-view-shows");
        let window = session.window();
        assert_eq!(window.get_inspector_view(), InspectorView::Plan);
        assert_eq!(window.get_plan_subtitle(), "RTPLAN · PLAN01 · 2 beams");
        assert!(!window.get_plan_summary());
        for label in ["Plan view", "Pending changes"] {
            assert!(exists(window, label), "{label}");
        }
        assert_eq!(plan_titles(&session), ["1 · BEAM1", "2 · BEAM2"]);
        let beam = &plan_rows(&session)[0];
        // The corpus plan has no Fraction Group, so no Beam Meterset.
        assert_eq!(beam.detail, "STATIC · PHOTON · — · 2 control points");
        assert!(beam.can_open && !beam.open);
        assert!(exists(
            window,
            "Beam 1 · BEAM1, STATIC · PHOTON · — · 2 control points"
        ));

        // Its caret opens its control points.
        window.invoke_plan_row_toggled(0);
        assert_eq!(
            plan_titles(&session),
            ["1 · BEAM1", "CP 0", "CP 1", "2 · BEAM2"]
        );
        let rows = plan_rows(&session);
        assert_eq!(
            (rows[1].gantry.as_str(), rows[1].gantry_inherited),
            ("0.0°", false)
        );
        assert_eq!(
            (rows[2].gantry.as_str(), rows[2].gantry_inherited),
            ("0.0°", true)
        );
        assert_eq!(rows[2].collimator, "—");
        assert_eq!(rows[2].detail, "—");
        assert!(session.workspace().pending().is_empty());

        for (name, view) in [
            ("ct-001.dcm", InspectorView::None),
            ("rtstruct-01.dcm", InspectorView::StructureSet),
        ] {
            click_tree_row(&session, name);
            assert_eq!(window.get_inspector_view(), view, "{name}");
            assert!(!exists(window, "Plan view"), "{name}");
            assert!(plan_rows(&session).is_empty(), "{name}");
            assert_eq!(window.get_plan_subtitle(), "", "{name}");
        }
        // Back on the plan, its beams start closed again.
        click_tree_row(&session, "rtplan-01.dcm");
        assert_eq!(plan_titles(&session), ["1 · BEAM1", "2 · BEAM2"]);
    }

    // @req-5.2: selection is two-way between the plan view and the tag tree.
    #[test]
    fn selecting_a_beam_or_control_point_and_its_items_in_the_tag_tree_go_together() {
        let (_dir, session, file) = rtplan_shown("plan-view-select");
        let window = session.window();
        window.set_main_view(MainView::Find);
        window.invoke_plan_row_clicked(1);
        let second_beam = top_path(&session, file, 0x300A_00B0).item_at(1).unwrap();
        assert_eq!(session.selected_tag(), Some(second_beam.clone()));
        assert_eq!(window.get_main_view(), MainView::Tags);
        // The collapsed Beam Sequence opened, and the item's row is listed.
        assert!(
            window
                .get_tag_rows()
                .iter()
                .any(|row| row.selected && row.depth == 1)
        );
        assert!(plan_rows(&session)[1].selected);

        // A Gantry Angle inside a control point of the closed first beam:
        // the beam opens and its control point is selected and brought into
        // view.
        let point = control_point(&session, file, 0, 0);
        let angle = child(&session, file, &point, 0x300A_011E);
        let requests = window.get_plan_scroll_request();
        session.inner.reveal_row(&angle);
        assert_eq!(
            plan_titles(&session),
            ["1 · BEAM1", "CP 0", "CP 1", "2 · BEAM2"]
        );
        let selected: Vec<bool> = plan_rows(&session).iter().map(|r| r.selected).collect();
        assert_eq!(selected, [false, true, false, false]);
        assert_ne!(window.get_plan_scroll_request(), requests);
        assert_eq!(window.get_plan_scroll_top(), 44.0);
        assert_eq!(window.get_plan_scroll_height(), 64.0);

        // Clicking a control point selects its item.
        window.invoke_plan_row_clicked(2);
        assert_eq!(
            session.selected_tag(),
            Some(control_point(&session, file, 0, 1))
        );
        assert!(plan_rows(&session)[2].selected);

        // A top-level row clears it.
        let top = window
            .get_tag_rows()
            .iter()
            .find(|row| row.tag == "(0008,0016)")
            .unwrap();
        window.invoke_tag_row_clicked(top.index);
        assert!(plan_rows(&session).iter().all(|row| !row.selected));
        // So does the Beam Sequence's own row, which is in no beam.
        select_node(&session, &top_path(&session, file, 0x300A_00B0));
        assert!(plan_rows(&session).iter().all(|row| !row.selected));
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.2: a pending Gantry Angle edit shows at once, where it is held
    // and where it is inherited, and undo restores it.
    #[test]
    fn pending_edits_show_in_the_plan_view() {
        use sigiledit_model::{ElementPath, PathStep};
        let (_dir, session, file) = rtplan_shown("plan-view-edits");
        let window = session.window();
        window.invoke_plan_row_toggled(0);
        let gantry = |row: usize| {
            let row = &plan_rows(&session)[row];
            (row.gantry.to_string(), row.gantry_inherited)
        };
        assert_eq!(gantry(1), ("0.0°".to_owned(), false));
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    file,
                    ElementPath::nested(
                        vec![
                            PathStep {
                                sequence: 0x300A_00B0,
                                item: 0,
                            },
                            PathStep {
                                sequence: 0x300A_0111,
                                item: 0,
                            },
                        ],
                        0x300A_011E,
                    ),
                    "12.5",
                )],
                Source::User,
            )
            .unwrap();
        // Still open, the value shown at once on both control points.
        assert_eq!(plan_rows(&session).len(), 4);
        assert_eq!(gantry(1), ("12.5°".to_owned(), false));
        assert_eq!(gantry(2), ("12.5°".to_owned(), true));
        assert_eq!(session.workspace().pending().len(), 1);

        assert!(session.undo());
        assert_eq!(gantry(1), ("0.0°".to_owned(), false));
        assert_eq!(gantry(2), ("0.0°".to_owned(), true));
        assert!(session.workspace().pending().is_empty());

        // The view itself changes nothing.
        window.invoke_plan_row_clicked(1);
        window.invoke_plan_row_toggled(1);
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.2 @req-5.5: the plan view's only controls are the angles a
    // control point holds itself (SE-59), and *Scale MU…* (SE-61) and
    // *Shift isocenter…* (SE-60) in a photon plan's footer, and each beam
    // and control-point row's *BEV*, which opens the beam's-eye view and
    // edits nothing (SE-78): nothing else in its rows takes text or is a button,
    // checkbox, switch, slider or combo box, so MLC positions, jaws and
    // control-point weights are read-only. An ion or brachytherapy plan has
    // no control (5.10).
    #[test]
    fn the_plan_view_has_no_edit_controls_but_its_angles() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        let dir = SessionDir::with_files(
            "plan-view-controls",
            test_corpus::plans_session(test_corpus::DEFAULT_SEED),
        );
        let session = open_session(Rc::default());
        crate::test_support::unfold_inspector(&session);
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let is_angle = |label: &str| {
            ["Gantry ", "Coll ", "Couch "]
                .iter()
                .any(|name| label.starts_with(name))
        };
        for name in ["photon.dcm", "ion.dcm", "brachy.dcm"] {
            click_tree_row(&session, name);
            if name == "photon.dcm" {
                window.invoke_plan_row_toggled(0);
                window.invoke_plan_row_toggled(1);
                assert!(plan_rows(&session).len() > 20);
            }
            slint::platform::update_timers_and_animations();
            let view = crate::test_support::find(window, "Plan view");
            let controls: Vec<ElementHandle> = view.query_descendants().find_all();
            let buttons: Vec<String> = controls
                .iter()
                .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
                .filter_map(|e| e.accessible_label().map(|label| label.to_string()))
                .collect();
            let (views, buttons): (Vec<String>, Vec<String>) = buttons
                .into_iter()
                .partition(|label| label == "Beam's-eye view");
            assert_eq!(views.is_empty(), name != "photon.dcm", "{name}: {views:?}");
            let (angles, footer): (Vec<String>, Vec<String>) =
                buttons.into_iter().partition(|label| is_angle(label));
            let expected: &[&str] = if name == "photon.dcm" {
                assert!(
                    angles.iter().any(|label| label == "Gantry 181.0°"),
                    "{angles:?}"
                );
                &["Scale MU…", "Shift isocenter…"]
            } else {
                assert!(angles.is_empty(), "{name}: {angles:?}");
                &[]
            };
            assert_eq!(footer, expected, "{name}");
            let roles: Vec<AccessibleRole> = controls
                .iter()
                .filter(|e| {
                    let label = e.accessible_label().unwrap_or_default();
                    label != "Scale MU…"
                        && label != "Shift isocenter…"
                        && label != "Beam's-eye view"
                        && !is_angle(&label)
                })
                .filter_map(ElementHandle::accessible_role)
                .collect();
            // Its rows, or its summary's fields, are there to check.
            assert!(roles.contains(&AccessibleRole::ListItem), "{name}");
            for role in [
                AccessibleRole::Button,
                AccessibleRole::Checkbox,
                AccessibleRole::Combobox,
                AccessibleRole::Slider,
                AccessibleRole::Spinbox,
                AccessibleRole::Switch,
                AccessibleRole::TextInput,
                AccessibleRole::RadioButton,
            ] {
                assert!(!roles.contains(&role), "{name}: {role:?}");
            }
        }
    }

    // @req-5.2: with the arc beam of 180 control points open, the plan view
    // and pending changes both fit the minimum window in both themes, and
    // bringing the last control point into view builds its row.
    #[test]
    fn the_plan_view_fits_the_minimum_window_in_both_themes() {
        use i_slint_backend_testing::ElementHandle;
        let dir = SessionDir::with_files(
            "plan-view-fit",
            test_corpus::plans_session(test_corpus::DEFAULT_SEED),
        );
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let session = open_session(Rc::default());
            crate::test_support::unfold_inspector(&session);
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            click_tree_row(&session, "photon.dcm");
            let window = session.window();
            window.invoke_plan_row_toggled(0);
            assert_eq!(plan_rows(&session).len(), 3 + 180);
            slint::platform::update_timers_and_animations();
            let view = crate::test_support::find(window, "Plan view");
            let pending = crate::test_support::find(window, "Pending changes");
            let row_labelled = |prefix: &str| {
                let prefix = prefix.to_owned();
                view.query_descendants()
                    .match_predicate(move |e: &ElementHandle| {
                        e.accessible_label()
                            .is_some_and(|label| label.starts_with(prefix.as_str()))
                    })
                    .find_first()
            };
            for element in [
                &view,
                &pending,
                &row_labelled("Beam 1 · ARC1").unwrap(),
                &row_labelled("Control point 0,").unwrap(),
            ] {
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= crate::test_support::INSPECTOR_WINDOW_WIDTH + 0.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {:?} at {at:?}, {size:?}",
                    element.accessible_label()
                );
            }
            assert!(view.size().height >= 140.0, "{theme:?}");
            assert!(pending.size().height >= 160.0, "{theme:?}");
            assert!(
                view.absolute_position().y + view.size().height
                    <= pending.absolute_position().y + 0.5,
                "{theme:?}: the view is above pending changes"
            );
            // Only the rows on screen are built.
            assert!(row_labelled("Control point 179,").is_none(), "{theme:?}");

            // Selecting the last control point in the tag tree brings it
            // into view.
            let file = session.shown_file().unwrap();
            let last = control_point(&session, file, 0, 179);
            session.inner.reveal_row(&last);
            slint::platform::update_timers_and_animations();
            let row = row_labelled("Control point 179,").expect("the last control point is built");
            let (at, size) = (row.absolute_position(), row.size());
            let (view_at, view_size) = (view.absolute_position(), view.size());
            assert!(
                at.y >= view_at.y && at.y + size.height <= view_at.y + view_size.height + 0.5,
                "{theme:?}: the last control point at {at:?} in {view_at:?}, {view_size:?}"
            );
            assert!(session.workspace().pending().is_empty());
        }
    }

    /// What the tag header's instance stepper reads.
    fn instance_text(session: &Session) -> (i32, i32) {
        let window = session.window();
        (
            window.get_tag_instance_index(),
            window.get_tag_instance_count(),
        )
    }

    // Bug 1035: the tag header reads *Instance N of M*, the shown file's
    // place in its series and the series' count: 1 of 1 for an RT Plan,
    // Structure Set or Dose alone in its series, N of 176 in the CT of the
    // HNC_001-shaped patient, and 0 of 0 with nothing shown.
    #[test]
    fn the_tag_header_counts_the_instances_of_the_series() {
        let spec = test_corpus::HncSpec {
            image_size: 16,
            structures: 2,
            ..test_corpus::HncSpec::FULL
        };
        let dir = SessionDir::with_files(
            "instance-count",
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        let session = open_session(Rc::default());
        // Wide enough for the header to show the stepper rather than its
        // overflow menu.
        session
            .window()
            .window()
            .set_size(slint::LogicalSize::new(1440.0, 900.0));
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(instance_text(&session), (0, 0));
        for name in ["rtplan-1.dcm", "rtstruct.dcm", "rtdose-1.dcm"] {
            click_tree_row(&session, name);
            slint::platform::update_timers_and_animations();
            assert_eq!(instance_text(&session), (1, 1), "{name}");
            assert!(exists(session.window(), "Instance 1 of 1"), "{name}");
        }
        click_tree_row(&session, test_corpus::HNC_CT_DESCRIPTION);
        assert_eq!(instance_text(&session), (1, 176));
        // Stepping and the varying-tags filter are not built, so their
        // controls stay disabled even with 176 instances, and say why.
        for label in ["Previous instance", "Next instance", "Varying tags only"] {
            let control = crate::test_support::find(session.window(), label);
            assert_eq!(control.accessible_enabled(), Some(false), "{label}");
            assert_eq!(
                control.accessible_description().as_deref(),
                Some("Not built yet"),
                "{label}"
            );
        }
        let tree = session.inner.tree.borrow();
        let ct = tree
            .tree()
            .series()
            .find(|series| series.instances.len() == 176)
            .expect("the CT series");
        for at in [0, 41, 175] {
            assert_eq!(
                tree.instance_position(ct.instances[at].id),
                Some((at + 1, 176))
            );
        }
    }

    /// The small session, opened, with its first RT Dose shown.
    fn rtdose_shown(test: &str) -> (SessionDir, Session, FileId) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::default());
        crate::test_support::unfold_inspector(&session);
        session.open_paths(vec![dir.path("patient")]);
        click_tree_row(&session, "rtdose-01.dcm");
        let file = session.shown_file().expect("the dose is shown");
        (dir, session, file)
    }

    fn dose_fields(session: &Session) -> Vec<crate::ui::DoseField> {
        session.window().get_dose_fields().iter().collect()
    }

    /// The dose view's values, field by field.
    fn dose_values(session: &Session) -> Vec<(String, String)> {
        dose_fields(session)
            .iter()
            .map(|f| (f.label.to_string(), f.value.to_string()))
            .collect()
    }

    /// The value of the dose view's field `label`, and whether it shows in
    /// the error colour.
    fn dose_value(session: &Session, label: &str) -> (String, bool) {
        let field = dose_fields(session)
            .into_iter()
            .find(|f| f.label == label)
            .unwrap_or_else(|| panic!("a dose field {label:?}"));
        (field.value.to_string(), field.error)
    }

    // @req-5.3: an RT Dose shows the dose view beside the tag tree; no
    // other instance does.
    #[test]
    fn the_dose_view_shows_for_an_rt_dose_only() {
        let (_dir, session, file) = rtdose_shown("dose-view-shows");
        let window = session.window();
        assert_eq!(window.get_inspector_view(), InspectorView::Dose);
        assert_eq!(window.get_dose_subtitle(), "RTDOSE · Plan dose");
        for label in ["Dose view", "Pending changes"] {
            assert!(exists(window, label), "{label}");
        }
        let expected = [
            ("Dose Units", "GY"),
            ("Dose Type", "PHYSICAL"),
            ("Summation Type", "PLAN"),
            ("Grid size", "16 × 16 × 1"),
            ("Grid spacing", "1 × 1 × — mm"),
            ("Grid origin (mm)", "−8, −8, 0"),
            ("Frame offsets", "1 · 0 mm"),
            ("Dose Grid Scaling", "0.0001"),
            ("Referenced plan", "PLAN01 · found"),
        ]
        .map(|(label, value)| (label.to_owned(), value.to_owned()));
        assert_eq!(dose_values(&session), expected);
        assert!(dose_fields(&session).iter().all(|f| !f.error));
        // The tag tree shows the same instance.
        assert_eq!(session.shown_file(), Some(file));
        assert!(
            window
                .get_tag_rows()
                .iter()
                .any(|row| row.tag == "(3004,000E)")
        );
        assert!(session.workspace().pending().is_empty());

        for (name, view) in [
            ("ct-001.dcm", InspectorView::None),
            ("rtplan-01.dcm", InspectorView::Plan),
            ("rtstruct-01.dcm", InspectorView::StructureSet),
        ] {
            click_tree_row(&session, name);
            assert_eq!(window.get_inspector_view(), view, "{name}");
            assert!(!exists(window, "Dose view"), "{name}");
            assert!(dose_fields(&session).is_empty(), "{name}");
            assert_eq!(window.get_dose_subtitle(), "", "{name}");
        }
    }

    // @req-5.3: a pending edit to Dose Grid Scaling or to the referenced
    // plan's UID shows at once, and undo restores it.
    #[test]
    fn pending_edits_show_in_the_dose_view() {
        use sigiledit_model::{ElementPath, PathStep};
        let (_dir, session, file) = rtdose_shown("dose-view-edits");
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    file,
                    ElementPath::top(0x3004_000E),
                    "0.0002",
                )],
                Source::User,
            )
            .unwrap();
        assert_eq!(
            dose_value(&session, "Dose Grid Scaling"),
            ("0.0002".to_owned(), false)
        );
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    file,
                    ElementPath::nested(
                        vec![PathStep {
                            sequence: 0x300C_0002,
                            item: 0,
                        }],
                        0x0008_1155,
                    ),
                    "2.25.99",
                )],
                Source::User,
            )
            .unwrap();
        assert_eq!(
            dose_value(&session, "Referenced plan"),
            ("2.25.99 · not loaded".to_owned(), true)
        );
        assert_eq!(session.workspace().pending().len(), 2);

        assert!(session.undo());
        assert_eq!(
            dose_value(&session, "Referenced plan"),
            ("PLAN01 · found".to_owned(), false)
        );
        assert!(session.undo());
        assert_eq!(
            dose_value(&session, "Dose Grid Scaling"),
            ("0.0001".to_owned(), false)
        );
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.3: the dose view has no edit controls: nothing in it takes
    // text or is a button, checkbox, switch, slider or combo box.
    #[test]
    fn the_dose_view_has_no_edit_controls() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        let (_dir, session, _) = rtdose_shown("dose-view-controls");
        slint::platform::update_timers_and_animations();
        let view = crate::test_support::find(session.window(), "Dose view");
        let roles: Vec<AccessibleRole> = view
            .query_descendants()
            .find_all()
            .iter()
            .filter_map(ElementHandle::accessible_role)
            .collect();
        // Its fields are there to check.
        assert!(roles.contains(&AccessibleRole::ListItem));
        for role in [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::Slider,
            AccessibleRole::Spinbox,
            AccessibleRole::Switch,
            AccessibleRole::TextInput,
            AccessibleRole::RadioButton,
        ] {
            assert!(!roles.contains(&role), "{role:?}");
        }
    }

    // @req-5.3: with the dose view shown, it and pending changes both fit
    // the minimum window, in both themes.
    #[test]
    fn the_dose_view_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("dose-view-fit");
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let session = open_session(Rc::default());
            crate::test_support::unfold_inspector(&session);
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            click_tree_row(&session, "rtdose-01.dcm");
            slint::platform::update_timers_and_animations();
            let window = session.window();
            for label in ["Dose view", "Pending changes", "Dose Units: GY"] {
                let element = crate::test_support::find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= crate::test_support::INSPECTOR_WINDOW_WIDTH + 0.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
            let view = crate::test_support::find(window, "Dose view");
            let pending = crate::test_support::find(window, "Pending changes");
            assert!(view.size().height >= 140.0, "{theme:?}");
            assert!(pending.size().height >= 160.0, "{theme:?}");
            assert!(
                view.absolute_position().y + view.size().height
                    <= pending.absolute_position().y + 0.5,
                "{theme:?}: the view is above pending changes"
            );
        }
    }

    /// The reference graph's boxes, as the window has them.
    fn graph_nodes(session: &Session) -> Vec<crate::ui::GraphNodeBox> {
        session.window().get_graph_nodes().iter().collect()
    }

    /// The box titled `title`.
    fn graph_node(session: &Session, title: &str) -> crate::ui::GraphNodeBox {
        graph_nodes(session)
            .into_iter()
            .find(|node| node.title == title)
            .unwrap_or_else(|| panic!("a box titled {title:?}"))
    }

    /// The name the patient tree gives the series of `modality` whose
    /// name starts with `name`.
    fn series_named(session: &Session, name: &str) -> sigiledit_model::SeriesKey {
        session
            .inner
            .tree
            .borrow()
            .tree()
            .series()
            .find(|series| series.name.starts_with(name))
            .unwrap_or_else(|| panic!("a series named {name:?}"))
            .key
            .clone()
    }

    /// Whether an element labelled `label` with `role` is on screen.
    fn shown_with_role(
        window: &AppWindow,
        label: &str,
        role: i_slint_core::items::AccessibleRole,
    ) -> bool {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(window, label)
            .any(|e| e.accessible_role() == Some(role))
    }

    // @req-5.4 (bug 1058): the reference graph is always the fifth tab,
    // after Compliance, with no ×; choosing it shows the graph in the tag
    // panel's place, with its header, boxes, arrows and footer, built from
    // the files open then.
    #[test]
    fn the_reference_graph_is_always_the_fifth_tab_in_place_of_the_tag_panel() {
        use i_slint_core::items::AccessibleRole;
        let dir = SessionDir::new("graph-opens");
        let session = open_session(Rc::default());
        let window = session.window();
        assert!(!window.get_has_files());
        let tabs = |window: &AppWindow| -> Vec<String> {
            let mut tabs: Vec<_> =
                i_slint_backend_testing::ElementHandle::find_by_element_type_name(
                    window, "ViewTab",
                )
                .filter(|tab| tab.accessible_role() == Some(AccessibleRole::Tab))
                .collect();
            tabs.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
            tabs.iter()
                .map(|tab| tab.accessible_label().unwrap_or_default().to_string())
                .collect()
        };
        let five = [
            "Tag tree",
            "Graphics",
            "Beam's-eye view",
            "Compliance",
            "Reference graph",
        ];
        assert_eq!(tabs(window), five, "with nothing open");
        session.open_paths(vec![dir.path("patient")]);
        assert!(window.get_has_files());
        assert_eq!(tabs(window), five);
        assert!(!exists(window, "Close reference graph"));

        window.set_main_view(MainView::Find);
        window.invoke_show_reference_graph();
        slint::platform::update_timers_and_animations();
        assert_eq!(window.get_main_view(), MainView::Tags);
        assert!(window.get_graph_active());
        assert_eq!(tabs(window), five);
        assert!(shown_with_role(
            window,
            "Reference graph",
            AccessibleRole::Groupbox
        ));
        assert!(!exists(window, "Close reference graph"));
        assert!(!exists(window, "Tag panel"));
        assert!(exists(window, "Patient panel") && exists(window, "Inspector"));
        assert!(exists(
            window,
            "What points at what · arrows run from the referencing object"
        ));

        // The small session: the planning CT and two CBCTs, a structure
        // set on the CT, a plan on it and a dose of the plan.
        let ct = series_named(&session, "CT-Sim");
        let ct_name = session
            .inner
            .tree
            .borrow()
            .tree()
            .find_series(&ct)
            .unwrap()
            .name
            .clone();
        let mut titles: Vec<String> = graph_nodes(&session)
            .iter()
            .map(|node| node.title.to_string())
            .collect();
        titles.sort();
        let mut expected = vec![
            ct_name.clone(),
            "RTDOSE".to_owned(),
            "RTPLAN".to_owned(),
            "RTSTRUCT".to_owned(),
        ];
        expected.extend(
            session
                .inner
                .tree
                .borrow()
                .tree()
                .series()
                .filter(|series| series.name.starts_with("CBCT"))
                .map(|series| series.name.clone()),
        );
        expected.sort();
        assert_eq!(titles, expected);
        // Each box reads out its title and line. Those scrolled out of the
        // graph's area are not on screen, so the model is read.
        let spoken: Vec<String> = graph_nodes(&session)
            .iter()
            .map(|node| node.accessible.to_string())
            .collect();
        for label in [
            format!("{ct_name}, 3 instances"),
            "RTSTRUCT, 1 structure".to_owned(),
            "RTPLAN, PLAN01".to_owned(),
            "RTDOSE, Plan dose".to_owned(),
        ] {
            assert!(spoken.contains(&label), "{label} in {spoken:?}");
        }
        // The first group's box is on screen.
        assert!(exists(window, &graph_nodes(&session)[0].accessible));
        assert!(
            graph_nodes(&session)
                .iter()
                .all(|node| node.state == crate::ui::GraphNodeState::Normal)
        );
        assert_eq!(window.get_graph_arrows().row_count(), 3);
        assert!(window.get_graph_arrows().iter().all(|arrow| !arrow.broken));
        assert_eq!(window.get_graph_count(), "");
        let footer = window.get_graph_footer();
        assert!(
            footer.contains(&format!("{ct_name} share Frame of Reference"))
                || footer.contains("share Frame of Reference"),
            "{footer}"
        );
        assert!(footer.ends_with(crate::reference_graph::HINT), "{footer}");
        assert!(exists(window, &footer));
        assert!(window.get_graph_width() > 0.0 && window.get_graph_height() > 0.0);

        // One patient: no section is drawn.
        assert_eq!(window.get_graph_sections().row_count(), 0);

        // The *Tag tree* tab shows the tag panel again, the graph's tab
        // stays; its tab shows the graph again.
        click_tab(window, "Tag tree");
        assert!(exists(window, "Tag panel"));
        assert!(!window.get_graph_active());
        assert_eq!(tabs(window), five);
        click_tab(window, "Reference graph");
        assert!(!exists(window, "Tag panel"));
        assert!(window.get_graph_active());
        assert_eq!(tabs(window), five);
        assert!(session.workspace().pending().is_empty());
    }

    // Bug 1058: while another tab is shown the graph is not built again on
    // every change; choosing its tab, by a click, builds it from the files
    // as they are then.
    #[test]
    fn choosing_the_graphs_tab_builds_it_from_the_files_open_then() {
        let dir = SessionDir::new("graph-tab-builds");
        let session = open_session(Rc::default());
        let window = session.window();
        session.open_paths(vec![dir.path("patient/rt")]);
        click_tab(window, "Reference graph");
        let before = window.get_graph_nodes().row_count();
        assert!(before > 0);
        click_tab(window, "Tag tree");
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(window.get_graph_nodes().row_count(), before, "not built");
        click_tab(window, "Reference graph");
        assert!(
            !graph_nodes(&session)
                .iter()
                .any(|node| node.title.starts_with("Missing")),
            "built again with the CT open"
        );
    }

    // @req-5.4 (bug 1058): with two patients open, the graph has a labelled
    // section per patient, in the patient tree's order, named as the tree
    // names it, each with its own broken references; every box and arrow
    // stays in its patient's section, and the footer has a line per
    // patient.
    #[test]
    fn two_patients_are_drawn_in_sections_of_their_own() {
        let dir = SessionDir::new("graph-two-patients");
        // The second patient without its structure set: its plan's link is
        // broken.
        let second: Vec<_> = test_corpus::patient_session(
            21,
            &test_corpus::SessionSpec::SMALL,
            &test_corpus::SECOND_PATIENT,
        )
        .into_iter()
        .filter(|file| !file.name.contains("rtstruct"))
        .collect();
        test_corpus::write_files(second, &dir.path("second")).unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient"), dir.path("second")]);
        let window = session.window();
        window.invoke_show_reference_graph();
        slint::platform::update_timers_and_animations();

        let patients: Vec<(String, String)> = session
            .inner
            .tree
            .borrow()
            .tree()
            .patients
            .iter()
            .map(|p| (p.label.clone(), p.right.clone()))
            .collect();
        assert_eq!(patients.len(), 2);
        let sections: Vec<_> = window.get_graph_sections().iter().collect();
        let shown: Vec<(String, String)> = sections
            .iter()
            .map(|s| (s.label.to_string(), s.id.to_string()))
            .collect();
        assert_eq!(shown, patients, "in the tree's order");
        assert!(
            patients
                .iter()
                .any(|(_, id)| id == test_corpus::SECOND_PATIENT.id.unwrap())
        );
        let second = patients
            .iter()
            .position(|(_, id)| id == test_corpus::SECOND_PATIENT.id.unwrap())
            .unwrap();
        for (index, section) in sections.iter().enumerate() {
            let count = if index == second {
                "1 broken reference"
            } else {
                ""
            };
            assert_eq!(section.count, count, "section {index}");
        }
        assert_eq!(window.get_graph_count(), "1 broken reference");
        assert!(sections[0].y + sections[0].height < sections[1].y);

        // Each box in its patient's section, and only there.
        let inside = |s: &crate::ui::GraphSectionBox, x: f32, y: f32, w: f32, h: f32| {
            x >= s.x && y >= s.y && x + w <= s.x + s.width && y + h <= s.y + s.height
        };
        let nodes = graph_nodes(&session);
        let state = session.inner.reference_graph.borrow();
        let graph = state.graph();
        for node in &nodes {
            let patient = &graph.nodes[node.index as usize].patient;
            let own = session
                .inner
                .tree
                .borrow()
                .tree()
                .patients
                .iter()
                .position(|p| p.key == *patient)
                .unwrap();
            for (index, section) in sections.iter().enumerate() {
                assert_eq!(
                    inside(section, node.x, node.y, node.width, node.height),
                    index == own,
                    "{} in section {index}",
                    node.accessible
                );
            }
        }
        let missing = nodes
            .iter()
            .find(|node| node.title.starts_with("Missing"))
            .expect("the second patient's missing structure set");
        assert!(inside(
            &sections[second],
            missing.x,
            missing.y,
            missing.width,
            missing.height
        ));
        assert_eq!(
            window.get_graph_arrows().row_count(),
            graph.edges_within_patients().count()
        );
        drop(state);

        // The footer: a line per patient, then the hint.
        let footer = window.get_graph_footer().to_string();
        let lines: Vec<&str> = footer.lines().collect();
        assert_eq!(lines.len(), 3, "{footer}");
        for ((label, id), line) in patients.iter().zip(&lines) {
            assert!(line.starts_with(&format!("{label} ({id}): ")), "{line}");
        }
        assert!(lines[second].ends_with("1 broken reference."), "{footer}");
        assert_eq!(lines[2], crate::reference_graph::HINT);
        // The sections are on screen, read out with their counts.
        assert!(exists(window, &sections[0].accessible));
        assert!(
            sections[second]
                .accessible
                .ends_with(", 1 broken reference")
        );
    }

    /// Clicks the view tab `label`.
    fn click_tab(window: &AppWindow, label: &str) {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(window, label)
            .find(|e| e.accessible_role() == Some(i_slint_core::items::AccessibleRole::Tab))
            .unwrap_or_else(|| panic!("a tab {label:?}"))
            .invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
    }

    // @req-5.4: a click on a box selects its object in the patient tree:
    // an image series its series row, an RT object its instance row; the
    // box is drawn selected, and the graph stays.
    #[test]
    fn clicking_a_box_selects_its_object_in_the_patient_tree() {
        let dir = SessionDir::new("graph-select");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_show_reference_graph();
        let ct = series_named(&session, "CT-Sim");
        let ct_name = session
            .inner
            .tree
            .borrow()
            .tree()
            .find_series(&ct)
            .unwrap()
            .name
            .clone();

        window.invoke_graph_node_clicked(graph_node(&session, &ct_name).index);
        assert_eq!(session.selection(), Selection::Series(ct.clone()));
        let row = window
            .get_tree_rows()
            .iter()
            .find(|row| row.selected)
            .expect("a selected tree row");
        assert_eq!(row.kind, crate::ui::TreeRowKind::Series);
        let node = graph_node(&session, &ct_name);
        assert_eq!(node.state, crate::ui::GraphNodeState::Selected);
        assert_eq!(node.line, "3 instances · selected");
        assert!(window.get_graph_active());

        window.invoke_graph_node_clicked(graph_node(&session, "RTPLAN").index);
        let plan = file_named(&session, &dir.path("patient/rt"), "rtplan-01.dcm");
        assert_eq!(session.selection(), Selection::Instances(vec![plan]));
        assert_eq!(session.shown_file(), Some(plan));
        assert_eq!(graph_node(&session, "RTPLAN").line, "PLAN01 · selected");
        assert_eq!(graph_node(&session, &ct_name).line, "3 instances");
        let row = window
            .get_tree_rows()
            .iter()
            .find(|row| row.selected)
            .unwrap();
        assert_eq!(row.kind, crate::ui::TreeRowKind::Instance);
        assert!(
            row.accessible.starts_with("rtplan-01.dcm"),
            "{}",
            row.accessible
        );

        // A click in the patient tree moves the box's selection with it.
        click_tree_row(&session, "rtdose-01.dcm");
        assert_eq!(
            graph_node(&session, "RTDOSE").state,
            crate::ui::GraphNodeState::Selected
        );
        assert_eq!(
            graph_node(&session, "RTPLAN").state,
            crate::ui::GraphNodeState::Normal
        );
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.4: a reference to a file that is not open is drawn broken: a
    // dashed `err` arrow to a missing-target box showing the UID, the
    // referencing box broken, and the count in the header. A click on the
    // missing target selects nothing.
    #[test]
    fn a_missing_structure_set_is_drawn_broken_and_selects_nothing() {
        let dir = SessionDir::new("graph-missing");
        std::fs::remove_file(dir.path("patient/rt/rtstruct-01.dcm")).unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        click_tree_row(&session, "rtdose-01.dcm");
        let before = session.selection();
        window.invoke_show_reference_graph();

        assert_eq!(window.get_graph_count(), "1 broken reference");
        assert!(exists(window, "1 broken reference"));
        let missing = graph_node(&session, "Missing RTSTRUCT");
        assert_eq!(missing.state, crate::ui::GraphNodeState::Missing);
        assert!(missing.line.contains('…'), "{}", missing.line);
        assert!(missing.accessible.starts_with("Missing RTSTRUCT, 2.25."));
        assert!(!missing.accessible.contains('…'));
        assert_eq!(
            graph_node(&session, "RTPLAN").state,
            crate::ui::GraphNodeState::Broken
        );
        let broken: Vec<_> = window
            .get_graph_arrows()
            .iter()
            .filter(|arrow| arrow.broken)
            .collect();
        assert_eq!(broken.len(), 1);
        assert!(broken[0].line.matches('M').count() > 1, "dashed");
        assert!(!window.get_graph_missing_border().is_empty());

        window.invoke_graph_node_clicked(missing.index);
        assert_eq!(session.selection(), before);
        assert!(window.get_graph_active());
    }

    // @req-5.4: the graph shows the files as they are in memory: a pending
    // edit that changes a referenced UID breaks the link at once, and undo
    // mends it.
    #[test]
    fn a_pending_edit_updates_the_reference_graph() {
        use sigiledit_model::{ElementPath, PathStep};
        let dir = SessionDir::new("graph-edits");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_show_reference_graph();
        assert_eq!(window.get_graph_count(), "");
        let plan = file_named(&session, &dir.path("patient/rt"), "rtplan-01.dcm");
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    ElementPath::nested(
                        vec![PathStep {
                            sequence: 0x300C_0060,
                            item: 0,
                        }],
                        0x0008_1155,
                    ),
                    "2.25.1",
                )],
                Source::User,
            )
            .unwrap();
        assert_eq!(window.get_graph_count(), "1 broken reference");
        assert_eq!(
            graph_node(&session, "RTPLAN").state,
            crate::ui::GraphNodeState::Broken
        );
        assert_eq!(
            graph_node(&session, "Missing RTSTRUCT").accessible,
            "Missing RTSTRUCT, 2.25.1"
        );
        assert!(session.undo());
        assert_eq!(window.get_graph_count(), "");
        assert!(
            !graph_nodes(&session)
                .iter()
                .any(|node| node.title.starts_with("Missing"))
        );
    }

    // @req-6.3: Tools › Check References… lists every open object with a
    // broken reference and, under it, each missing target's UID and kind;
    // with none, it says so. Nothing changes.
    #[test]
    fn check_references_lists_each_broken_object_and_its_missing_targets() {
        let dir = SessionDir::new("check-references");
        let session = open_session(Rc::default());
        // The RT objects without the planning CT.
        session.open_paths(vec![dir.path("patient/rt")]);
        let window = session.window();
        assert!(window.get_has_files());
        window.invoke_check_references_requested();
        slint::platform::update_timers_and_animations();
        assert!(exists(window, "Check references"));
        assert_eq!(
            window.get_check_summary(),
            "1 object with broken references"
        );
        let rows: Vec<_> = window.get_check_rows().iter().collect();
        assert_eq!(
            rows.len(),
            5,
            "the structure set, its series and three slices"
        );
        assert!(!rows[0].target);
        assert_eq!(
            (rows[0].title.as_str(), rows[0].line.as_str()),
            ("RTSTRUCT", "1 structure")
        );
        assert_eq!(rows[1].kind, "series");
        assert!(
            rows[2..]
                .iter()
                .all(|row| row.target && row.kind == "instance · CT")
        );
        assert!(exists(window, "RTSTRUCT, 1 structure, 4 missing targets"));
        assert!(exists(
            window,
            &format!("Missing instance · CT {}", rows[2].uid)
        ));
        click_button(window, "Close");
        assert!(!exists(window, "Check references"));

        // The whole session: nothing is broken.
        session.open_paths(vec![dir.path("patient")]);
        window.invoke_check_references_requested();
        slint::platform::update_timers_and_animations();
        assert_eq!(window.get_check_summary(), "No broken references");
        assert_eq!(window.get_check_rows().row_count(), 0);
        assert!(exists(window, "No broken references"));
        press_escape(window);
        assert!(!exists(window, "Check references"));
        assert!(session.workspace().pending().is_empty());
    }

    // @req-5.4 @req-6.3: the graph, with a broken reference, and the check's
    // dialog fit the minimum window, in both themes.
    #[test]
    fn the_reference_graph_and_the_check_fit_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("graph-fit");
        std::fs::remove_file(dir.path("patient/rt/rtstruct-01.dcm")).unwrap();
        let inside = |window: &AppWindow, label: &str, theme: crate::ui::ThemeChoice| {
            let element = crate::test_support::find(window, label);
            let (at, size) = (element.absolute_position(), element.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
            assert!(
                at.x >= 0.0
                    && at.y >= 0.0
                    && at.x + size.width <= 1024.5
                    && at.y + size.height <= 700.5,
                "{theme:?}: {label} at {at:?}, {size:?}"
            );
        };
        for theme in [crate::ui::ThemeChoice::Dark, crate::ui::ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            window.invoke_show_reference_graph();
            slint::platform::update_timers_and_animations();
            for label in [
                "Reference graph",
                "1 broken reference",
                "Patient panel",
                "Inspector",
                window.get_graph_footer().as_ref(),
            ] {
                inside(window, label, theme);
            }
            // The graph's area keeps a usable height.
            let graph = crate::test_support::find(window, "Reference graph");
            let graph = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                window,
                "Reference graph",
            )
            .find(|e| e.accessible_role() == Some(i_slint_core::items::AccessibleRole::Groupbox))
            .unwrap_or(graph);
            assert!(
                graph.size().height >= 300.0,
                "{theme:?}: {:?}",
                graph.size()
            );

            window.invoke_check_references_requested();
            slint::platform::update_timers_and_animations();
            for label in ["Check references", "Close", "Broken references"] {
                inside(window, label, theme);
            }
        }
    }
}
