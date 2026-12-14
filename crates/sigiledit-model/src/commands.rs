// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The command layer (requirements 2.4, 4.3 and 12.2): the only way an open
//! file changes.
//!
//! - **One entry point.** [`Workspace::apply`] takes what a caller asks for,
//!   a list of [`Edit`]s, and applies them as one [`Command`]. The UI and
//!   the MCP bridge both call it, so behaviour and undo are the same
//!   whoever asks (12.2); a command records its [`Source`], *You* or
//!   *Agent*.
//! - **What a command records.** Its kind, its source, each [`Change`] it
//!   made with the bytes before and after, the patients it touches (each
//!   file's [`PatientKey`] before and after, so a Patient ID edit names both
//!   patients), and its [`Description`], worked out when it is applied.
//! - **All or nothing.** When one edit of a command is refused, the ones
//!   already made are put back and nothing is recorded: no command is ever
//!   half applied.
//! - **One history for the workspace** (2.4, 4.3). [`Workspace::pending`]
//!   lists the commands applied and not undone, oldest first: the pending
//!   changes. [`Workspace::undo`] reverses the latest, as one step however
//!   many elements and files it changed; [`Workspace::redo`] applies it
//!   again; a new command clears what could be redone.
//! - **The files as on disk.** Before a file's first change, the workspace
//!   keeps an untouched copy of it. [`Workspace::discard`] puts every copy
//!   back and empties the history; [`Workspace::clear_history`], the hook
//!   Save calls once the files are written, empties it and keeps the files
//!   as they are.
//! - **One automatic change.** A command changes only the elements its
//!   edits name (requirement 4.1), with one exception that every command
//!   kind gets, whoever builds it: when a command sets the top-level SOP
//!   Instance UID (0008,0018) of a file whose File Meta Information has
//!   Media Storage SOP Instance UID (0002,0003), (0002,0003) takes the same
//!   value (6.5). It is a change of the same command, on its own line, and
//!   undoes and redoes with it. An absent (0002,0003) is never added, and
//!   an edit of (0002,0003) changes nothing else.
//!
//! Undo and redo put back the exact bytes with
//! [`DicomFile::restore_value`], a deleted element, sequence and all, with
//! [`DicomFile::insert_element`], and take an added element out again with
//! [`DicomFile::remove_element`]; an item with [`DicomFile::insert_item`]
//! and [`DicomFile::remove_item`], and a moved one with
//! [`DicomFile::move_item`] the other way. So a file whose commands are all
//! undone is equal to the file as it was opened. Nothing here writes to
//! disk.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use sigiledit_dicom::{
    DicomFile, EditError, Element, ElementPath, Item, PathStep, Value, pad_value,
};

use crate::diff::item_place;
use crate::references::{TargetKind, follow_change, scan_references};
use crate::rt::plain;
use crate::tags::path::{Part, data_set_at, element_at};
use crate::tags::private_dict::PrivateDictionaries;
use crate::tags::rows::{naming, shown_vr, tag_text};
use crate::tags::value::{ValueContexts, value_text};
use crate::text::{charset_of, string};
use crate::tree::PatientKey;
use crate::tree::labels::{count_text, patient_right, series_name};
use crate::workspace::{FileId, Workspace};

/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;
/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0002,0003) Media Storage SOP Instance UID.
const MEDIA_STORAGE_SOP_INSTANCE_UID: u32 = 0x0002_0003;

/// Who asked for a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The user, in the UI.
    User,
    /// An agent, through the MCP bridge.
    Agent,
}

impl Source {
    /// The source as the pending-changes card names it: *You* or *Agent*.
    pub fn label(self) -> &'static str {
        match self {
            Source::User => "You",
            Source::Agent => "Agent",
        }
    }
}

/// What kind of command it is. Later stories add kinds; it is matched
/// exhaustively wherever every kind must be handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// Sets the values of one or more elements, in one or more files.
    SetValue,
    /// Deletes one or more elements, in one or more files.
    DeleteElement,
    /// Switches one file to UTF-8 (ISO_IR 192), requirement 8.5: re-encodes
    /// its text values and sets (0008,0005), adding it when absent. Built by
    /// [`Workspace::switch_to_utf8`].
    SwitchToUtf8,
    /// Adds one standard element (requirement 4.7), empty, in tag order at
    /// the top level or in an item at any depth. Built by
    /// [`Workspace::add_element`].
    AddElement,
    /// Adds one private element (4.7), and before it the reservation of its
    /// Private Creator's block when the creator has none there: one
    /// command, two lines. Built by [`Workspace::add_private_element`].
    AddPrivateElement,
    /// Adds one empty item to a sequence (requirement 4.2), at any depth.
    /// Built by [`Workspace::add_item`].
    ItemAdd,
    /// Removes one item of a sequence (4.2). Built by
    /// [`Workspace::remove_item`].
    ItemRemove,
    /// Moves one item of a sequence one place up or down (4.2). Built by
    /// [`Workspace::move_item`].
    ItemMove,
    /// Pastes what was copied (4.2, 4.7): one element or sequence, or one
    /// item into a sequence with the same tag, exactly as copied; and before
    /// a private element, the reservation of its creator's block when the
    /// creator has none there. Built by [`Workspace::paste`].
    Paste,
    /// Adds the Type 1 and Type 2 attributes the user picked of those the
    /// modules require at one place and the file lacks there (4.7), each
    /// empty or with its value, in tag order: one line each. Built by
    /// [`Workspace::add_missing`].
    AddMissing,
    /// Sets one value in every element of a scope (requirement 4.4): one
    /// element in each file of a selection, series, study or patient, or
    /// the elements of selected Find results. One line per element. Built
    /// by [`Workspace::bulk_edit`].
    BulkEdit,
    /// Replaces matched text in values across every open file (requirement
    /// 4.5). One line per element. Built by [`Workspace::find_replace`].
    FindReplace,
    /// Merges patients (requirement 2.4): every file of the patients not
    /// kept gets the kept identity's Patient ID, Issuer of Patient ID,
    /// Patient's Name and Patient's Birth Date. One line per element. Built
    /// by [`Workspace::merge_patients`].
    MergePatients,
    /// Splits files off their patient (2.4): the selected files get a new
    /// identity's four patient elements. One line per element. Built by
    /// [`Workspace::split_patient`].
    SplitPatient,
    /// Moves files to another open patient (2.4): the selected files get
    /// that patient's four patient elements. One line per element. Built by
    /// [`Workspace::move_to_patient`].
    MoveToPatient,
    /// Sets a file's own SOP Instance, Series Instance, Study Instance or
    /// Frame of Reference UID and follows the change to every reference to
    /// the old UID in the other loaded files (requirement 6.4): the edit,
    /// its Media Storage SOP Instance UID follow, and one line per
    /// referencing element, undone together. Built by
    /// [`Workspace::follow_uid`].
    FollowUid,
    /// Gives a set of files new Study, Series, SOP Instance or Frame of
    /// Reference UIDs, of the kinds chosen, and points every reference to
    /// an old UID in the loaded files at its new one (requirement 6.1): one
    /// line per element, each SOP Instance UID's Media Storage SOP Instance
    /// UID follow on its own, undone together. Built by
    /// [`Workspace::regenerate_uids`](crate::Workspace::regenerate_uids).
    RegenerateUids,
    /// Scales the MU of one Fraction Group of a photon or electron plan
    /// (requirement 5.5): every Beam Meterset (300A,0086) of the group's
    /// Referenced Beam Sequence, by a factor or to a total, one line per
    /// beam. Built by [`Workspace::scale_mu`](crate::Workspace::scale_mu).
    ScaleMu,
    /// Sets one beam's gantry, collimator or couch angle of a photon or
    /// electron plan (requirement 5.5): the new value on every control
    /// point of the beam that holds its own value for that angle, one line
    /// each. Built by [`Workspace::set_angle`](crate::Workspace::set_angle).
    SetAngle,
    /// Changes an arc beam's gantry angles by a change (requirement 5.9):
    /// the whole arc, or only its start or its stop, one line per control
    /// point changed; the Gantry Rotation Direction is kept. Built by
    /// [`Workspace::edit_arc`](crate::Workspace::edit_arc).
    EditArc,
    /// Shifts the isocenter of a photon or electron plan (requirement
    /// 5.8): one offset, in mm in the DICOM patient coordinate system,
    /// added to every Isocenter Position (300A,012C) a control point of the
    /// plan's beams holds, one line each. Built by
    /// [`Workspace::shift_isocenter`](crate::Workspace::shift_isocenter).
    ShiftIsocenter,
    /// Renames a structure of an RT Structure Set (requirement 5.5): its
    /// ROI Name (3006,0026) and, where it is exactly the old name, its ROI
    /// Observation Label (3006,0085). Built by
    /// [`Workspace::rename_structure`](crate::Workspace::rename_structure).
    RenameStructure,
    /// Sets the ROI Display Color (3006,002A) of a structure of an RT
    /// Structure Set (requirement 5.5). Built by
    /// [`Workspace::recolor_structure`](crate::Workspace::recolor_structure).
    RecolorStructure,
}

/// What a command does to an RT plan, for the stale-dose flag (requirement
/// 5.7): a dose of a plan with a pending [`PlanEffect::Geometry`] or
/// [`PlanEffect::Mu`] command no longer matches it. Read from the command's
/// kind alone, so a restored command has it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlanEffect {
    /// Nothing a dose depends on: every tag edit, and every command that is
    /// not a semantic plan edit.
    None,
    /// The plan's geometry: its beam angles or isocenter.
    Geometry,
    /// The plan's MU.
    Mu,
}

impl CommandKind {
    /// What a command of this kind does to the plan it changes. Matched
    /// exhaustively, so a new kind must say.
    pub fn plan_effect(self) -> PlanEffect {
        match self {
            CommandKind::SetValue
            | CommandKind::DeleteElement
            | CommandKind::SwitchToUtf8
            | CommandKind::AddElement
            | CommandKind::AddPrivateElement
            | CommandKind::ItemAdd
            | CommandKind::ItemRemove
            | CommandKind::ItemMove
            | CommandKind::Paste
            | CommandKind::AddMissing
            | CommandKind::BulkEdit
            | CommandKind::FindReplace
            | CommandKind::MergePatients
            | CommandKind::SplitPatient
            | CommandKind::MoveToPatient
            | CommandKind::FollowUid
            | CommandKind::RegenerateUids
            | CommandKind::RenameStructure
            | CommandKind::RecolorStructure => PlanEffect::None,
            CommandKind::ScaleMu => PlanEffect::Mu,
            CommandKind::SetAngle | CommandKind::EditArc | CommandKind::ShiftIsocenter => {
                PlanEffect::Geometry
            }
        }
    }
}

/// The title of a [`CommandKind::SwitchToUtf8`] command in pending changes.
pub const SWITCH_TO_UTF8_TITLE: &str = "Switch to UTF-8 (ISO_IR 192)";

/// What a caller asks a command to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Sets the value of the element at `path` of the open file `file` to
    /// `value`, padded to even length as its VR requires.
    SetValue {
        /// The open file.
        file: FileId,
        /// The element, by tag.
        path: ElementPath,
        /// The new value's bytes, as the file stores them.
        value: Vec<u8>,
        /// Whether the value was written against a warning, for the change
        /// log; the pending-changes view shows such a change in red.
        overridden: bool,
    },
    /// Deletes the element at `path` of the open file `file`, a sequence
    /// with all its items included.
    DeleteElement {
        /// The open file.
        file: FileId,
        /// The element, by tag.
        path: ElementPath,
    },
    /// Adds `element` at `path` of the open file `file`, in tag order among
    /// the elements of the data set the path's steps lead to. Refused when
    /// that data set already has an element with the tag.
    InsertElement {
        /// The open file.
        file: FileId,
        /// Where it goes, by tag: the element's own tag.
        path: ElementPath,
        /// The element, its tag `path`'s.
        element: Element,
    },
    /// Adds `item` at `index` of the items of the sequence at `sequence` of
    /// the open file `file`; an index equal to the number of items adds it
    /// at the end.
    InsertItem {
        /// The open file.
        file: FileId,
        /// The sequence, by tag.
        sequence: ElementPath,
        /// Where the item goes among the items, from 0.
        index: usize,
        /// The item, kept exactly as given.
        item: Item,
    },
    /// Removes item `index` of the sequence at `sequence` of the open file
    /// `file`.
    RemoveItem {
        /// The open file.
        file: FileId,
        /// The sequence, by tag.
        sequence: ElementPath,
        /// The item, from 0.
        index: usize,
    },
    /// Moves item `from` of the sequence at `sequence` of the open file
    /// `file` to `to`, its place once moved.
    MoveItem {
        /// The open file.
        file: FileId,
        /// The sequence, by tag.
        sequence: ElementPath,
        /// The item, from 0.
        from: usize,
        /// Its place once moved, from 0.
        to: usize,
    },
}

impl Edit {
    /// Sets the value at `path` of `file` to `value`, with no override.
    pub fn set_value(file: FileId, path: ElementPath, value: impl Into<Vec<u8>>) -> Self {
        Edit::SetValue {
            file,
            path,
            value: value.into(),
            overridden: false,
        }
    }

    /// Deletes the element at `path` of `file`.
    pub fn delete_element(file: FileId, path: ElementPath) -> Self {
        Edit::DeleteElement { file, path }
    }

    /// The file the edit changes.
    pub fn file(&self) -> FileId {
        match self {
            Edit::SetValue { file, .. }
            | Edit::DeleteElement { file, .. }
            | Edit::InsertElement { file, .. }
            | Edit::InsertItem { file, .. }
            | Edit::RemoveItem { file, .. }
            | Edit::MoveItem { file, .. } => *file,
        }
    }

    /// The element the edit changes: for an item edit, the sequence.
    pub fn path(&self) -> &ElementPath {
        match self {
            Edit::SetValue { path, .. }
            | Edit::DeleteElement { path, .. }
            | Edit::InsertElement { path, .. } => path,
            Edit::InsertItem { sequence, .. }
            | Edit::RemoveItem { sequence, .. }
            | Edit::MoveItem { sequence, .. } => sequence,
        }
    }
}

/// What a command did to one element: enough to undo and redo it exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The value at `path` of `file` went from `old` to `new`.
    SetValue {
        /// The open file.
        file: FileId,
        /// The element, by tag.
        path: ElementPath,
        /// The bytes it held before.
        old: Vec<u8>,
        /// The bytes it holds after, as stored: padded.
        new: Vec<u8>,
        /// Whether the value was written against a warning.
        overridden: bool,
    },
    /// The element at `path` of `file`, at `index` of its data set, was
    /// removed. The whole element is kept, so undo puts it back as it was
    /// without looking anything up.
    RemoveElement {
        /// The open file.
        file: FileId,
        /// The element, by tag.
        path: ElementPath,
        /// Where it was in its data set.
        index: usize,
        /// The element as it was, a sequence's items included.
        element: Element,
    },
    /// `element` was added at `index` of the data set of `path` of `file`.
    InsertElement {
        /// The open file.
        file: FileId,
        /// The element, by tag.
        path: ElementPath,
        /// Where it went in its data set.
        index: usize,
        /// The element as added.
        element: Element,
    },
    /// `item` was added at `index` of the items of the sequence at `path`
    /// of `file`.
    InsertItem {
        /// The open file.
        file: FileId,
        /// The sequence, by tag.
        path: ElementPath,
        /// Where it went among the items.
        index: usize,
        /// The item as added.
        item: Item,
    },
    /// Item `index` of the sequence at `path` of `file` was removed. The
    /// whole item is kept, so undo puts it back as it was.
    RemoveItem {
        /// The open file.
        file: FileId,
        /// The sequence, by tag.
        path: ElementPath,
        /// Where it was among the items.
        index: usize,
        /// The item as it was.
        item: Item,
    },
    /// Item `from` of the sequence at `path` of `file` moved to `to`.
    MoveItem {
        /// The open file.
        file: FileId,
        /// The sequence, by tag.
        path: ElementPath,
        /// Where it was.
        from: usize,
        /// Where it is now.
        to: usize,
    },
}

impl Change {
    /// The file the change is in.
    pub fn file(&self) -> FileId {
        match self {
            Change::SetValue { file, .. }
            | Change::RemoveElement { file, .. }
            | Change::InsertElement { file, .. }
            | Change::InsertItem { file, .. }
            | Change::RemoveItem { file, .. }
            | Change::MoveItem { file, .. } => *file,
        }
    }

    /// The element it changed: for an item change, the sequence, whose row
    /// the tag tree marks pending.
    pub fn path(&self) -> &ElementPath {
        match self {
            Change::SetValue { path, .. }
            | Change::RemoveElement { path, .. }
            | Change::InsertElement { path, .. }
            | Change::InsertItem { path, .. }
            | Change::RemoveItem { path, .. }
            | Change::MoveItem { path, .. } => path,
        }
    }

    /// Whether it was written against a warning. A removal, an addition or
    /// an item change never is.
    pub fn overridden(&self) -> bool {
        match self {
            Change::SetValue { overridden, .. } => *overridden,
            Change::RemoveElement { .. }
            | Change::InsertElement { .. }
            | Change::InsertItem { .. }
            | Change::RemoveItem { .. }
            | Change::MoveItem { .. } => false,
        }
    }

    /// Whether it adds, removes or moves an item: the only changes that
    /// move other elements' paths.
    fn is_item_change(&self) -> bool {
        match self {
            Change::InsertItem { .. } | Change::RemoveItem { .. } | Change::MoveItem { .. } => true,
            Change::SetValue { .. }
            | Change::RemoveElement { .. }
            | Change::InsertElement { .. } => false,
        }
    }

    /// Puts back what was there before the change.
    fn revert(&self, file: &mut DicomFile) -> Result<(), EditError> {
        match self {
            Change::SetValue { path, old, .. } => file.restore_value(path, old.clone()),
            Change::RemoveElement {
                path,
                index,
                element,
                ..
            } => file.insert_element(path, *index, element.clone()),
            Change::InsertElement { path, .. } => file.remove_element(path).map(|_| ()),
            Change::InsertItem { path, index, .. } => file.remove_item(path, *index).map(|_| ()),
            Change::RemoveItem {
                path, index, item, ..
            } => file.insert_item(path, *index, item.clone()),
            Change::MoveItem { path, from, to, .. } => file.move_item(path, *to, *from),
        }
    }

    /// Whether `file` is in the state the change expects before it is made:
    /// the old value is there, the element or item to remove is there as it
    /// was, there is room for what is added, and the items to move exist.
    /// What a restored command (requirement 9.7) checks before each change,
    /// so a file that no longer matches is never half changed.
    pub(crate) fn matches(&self, file: &DicomFile) -> bool {
        match self {
            Change::SetValue { path, old, .. } => element_at(file, path).is_some_and(
                |element| matches!(&element.value, Value::Bytes(bytes) if bytes == old),
            ),
            Change::RemoveElement {
                path,
                index,
                element,
                ..
            } => data_set_at(file, path).is_some_and(|set| {
                set.elements.iter().position(|e| e.tag == path.tag) == Some(*index)
                    && set.elements[*index] == *element
            }),
            Change::InsertElement { path, index, .. } => data_set_at(file, path)
                .is_some_and(|set| set.get(path.tag).is_none() && *index <= set.elements.len()),
            Change::InsertItem { path, index, .. } => {
                items_at(file, path).is_some_and(|items| *index <= items.len())
            }
            Change::RemoveItem {
                path, index, item, ..
            } => items_at(file, path).is_some_and(|items| items.get(*index) == Some(item)),
            Change::MoveItem { path, from, to, .. } => {
                items_at(file, path).is_some_and(|items| *from < items.len() && *to < items.len())
            }
        }
    }

    /// Makes the change again.
    pub(crate) fn reapply(&self, file: &mut DicomFile) -> Result<(), EditError> {
        match self {
            Change::SetValue { path, new, .. } => file.restore_value(path, new.clone()),
            Change::RemoveElement { path, .. } => file.remove_element(path).map(|_| ()),
            Change::InsertElement {
                path,
                index,
                element,
                ..
            } => file.insert_element(path, *index, element.clone()),
            Change::InsertItem {
                path, index, item, ..
            } => file.insert_item(path, *index, item.clone()),
            Change::RemoveItem { path, index, .. } => file.remove_item(path, *index).map(|_| ()),
            Change::MoveItem { path, from, to, .. } => file.move_item(path, *from, *to),
        }
    }
}

/// The items of the sequence at `path` of `file`, when it is a sequence.
fn items_at<'a>(file: &'a DicomFile, path: &ElementPath) -> Option<&'a [Item]> {
    match &element_at(file, path)?.value {
        Value::Sequence(sequence) => Some(&sequence.items),
        _ => None,
    }
}

/// One line of a command's description: one changed element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// *‹label›: ‹old› → ‹new›*, *‹label›: ‹old› → (deleted)*, or for an
    /// added element *‹label›: (absent) → ‹new›*, after the file's name when
    /// the command changes several files.
    pub text: String,
    /// Whether the change was written against a warning: shown in red.
    pub overridden: bool,
    /// The element's name alone: *Gantry Angle*.
    pub name: String,
    /// The element's name with its item place, without the file's name:
    /// *Gantry Angle [beam 1, cp 1]*, or the name alone at the top level.
    pub label: String,
    /// The value before, as the line shows it: [`crate::diff::ABSENT`] for
    /// an added element, *item N* for an item removed or moved.
    pub old: String,
    /// The value after, as the line shows it: [`DELETED`] for a deleted
    /// element or a removed item, *item N* for an item added or moved.
    pub new: String,
}

/// How a command is shown in pending changes, worked out when it is
/// applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    /// What changed: *Set Patient's Name*, *Set 3 values*, *Delete Station
    /// Name*, *Delete 2 elements*, *Add Institution Name* or *Add private
    /// element (0009,1100)*.
    pub title: String,
    /// Where the edit is: the series' name, with the number of files when
    /// it changes several (*CT-Sim · 3 files*), or the number of files
    /// alone across several series.
    pub place: String,
    /// One line per changed element, in the order they changed.
    pub lines: Vec<Line>,
}

/// One applied command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// What kind of command it is.
    pub kind: CommandKind,
    /// Who asked for it.
    pub source: Source,
    /// What it changed, in order: undone in reverse.
    pub changes: Vec<Change>,
    /// The patients it touches: each changed file's patient before and
    /// after the command.
    pub patients: BTreeSet<PatientKey>,
    /// How it is shown.
    pub description: Description,
    /// The agent tool that made it (12.8), such as `set_element`; `None`
    /// for the user's own edits. Set by [`Workspace::name_tool_of_last`].
    pub tool: Option<String>,
}

impl Command {
    /// The files it changed.
    pub fn files(&self) -> BTreeSet<FileId> {
        self.changes.iter().map(Change::file).collect()
    }
}

/// Why a command was not applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The command had no edits.
    Empty,
    /// An edit names a file that is not open.
    FileNotOpen(FileId),
    /// The file refused an edit.
    Edit {
        /// The file.
        file: FileId,
        /// The element.
        path: ElementPath,
        /// Why.
        error: EditError,
    },
    /// An element to add is already in its data set.
    AlreadyPresent {
        /// The file.
        file: FileId,
        /// The element.
        path: ElementPath,
    },
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::Empty => f.write_str("the command changes nothing"),
            ApplyError::FileNotOpen(file) => write!(f, "file {} is not open", file.0),
            ApplyError::Edit { path, error, .. } => write!(f, "{}: {error}", tag_text(path.tag)),
            ApplyError::AlreadyPresent { path, .. } => {
                write!(f, "{} is already there", tag_text(path.tag))
            }
        }
    }
}

impl std::error::Error for ApplyError {}

/// The workspace's history: the commands applied and undone, the files as
/// they were before their first change, and which elements are pending.
#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    /// Applied and not undone, oldest first: the pending changes.
    undo: Vec<Command>,
    /// Undone, the latest undone last: what redo applies.
    redo: Vec<Command>,
    /// Each changed file as it was before its first change.
    pub(crate) originals: HashMap<FileId, DicomFile>,
    /// The elements pending commands changed, each at the path it has now:
    /// an item added, removed or moved later shifts the paths inside its
    /// sequence's later items.
    pending: HashMap<FileId, HashMap<ElementPath, Mark>>,
    /// The elements pending commands removed, oldest first, each at the
    /// path it would have now, with the command and change that hold it.
    removals: HashMap<FileId, Vec<(ElementPath, usize, usize)>>,
}

/// What pending commands left on one element: whether each of its changes,
/// oldest first, was written against a warning. Never empty while held.
#[derive(Clone, Debug, Default)]
struct Mark {
    overridden: Vec<bool>,
}

impl History {
    /// Marks `command`'s changes as pending, `command` being about to be
    /// pushed onto `undo`.
    fn mark(&mut self, command: &Command) {
        let at = self.undo.len();
        for (index, change) in command.changes.iter().enumerate() {
            let file = change.file();
            if change.is_item_change() {
                self.follow_item_change(change);
            }
            self.pending
                .entry(file)
                .or_default()
                .entry(change.path().clone())
                .or_default()
                .overridden
                .push(change.overridden());
            if let Change::RemoveElement { path, .. } = change {
                self.removals
                    .entry(file)
                    .or_default()
                    .push((path.clone(), at, index));
            }
        }
    }

    /// Moves the marks and removals inside the sequence an item `change`
    /// adds, removes or moves an item of, to where their elements are now.
    /// Only the paths inside that sequence are touched.
    fn follow_item_change(&mut self, change: &Change) {
        let file = change.file();
        if let Some(paths) = self.pending.get_mut(&file) {
            let inside: Vec<ElementPath> = paths
                .keys()
                .filter(|path| inside_item(path, change))
                .cloned()
                .collect();
            // All taken out before any goes back, so that a shifted path
            // never lands on one not yet moved.
            let taken: Vec<(ElementPath, Mark)> = inside
                .into_iter()
                .filter_map(|path| paths.remove(&path).map(|mark| (path, mark)))
                .collect();
            for (path, mark) in taken {
                if let Some(path) = follow(&path, change) {
                    paths.insert(path, mark);
                }
            }
        }
        if let Some(removals) = self.removals.get_mut(&file) {
            removals.retain_mut(|(path, _, _)| {
                if !inside_item(path, change) {
                    return true;
                }
                match follow(path, change) {
                    Some(moved) => {
                        *path = moved;
                        true
                    }
                    None => false,
                }
            });
        }
    }

    /// Takes off the marks of `command`, just popped from `undo`. Marks
    /// follow later item changes, so a command with an item change is
    /// undone by marking the rest again; any other's changes are at the
    /// paths they were made at, and each is taken off where it is.
    fn unmark(&mut self, command: &Command) {
        if command.changes.iter().any(Change::is_item_change) {
            self.remark();
            return;
        }
        let at = self.undo.len();
        for change in command.changes.iter().rev() {
            let file = change.file();
            let Some(paths) = self.pending.get_mut(&file) else {
                continue;
            };
            if let Some(mark) = paths.get_mut(change.path()) {
                mark.overridden.pop();
                if mark.overridden.is_empty() {
                    paths.remove(change.path());
                }
            }
            if paths.is_empty() {
                self.pending.remove(&file);
            }
        }
        for file in command.files() {
            if let Some(removals) = self.removals.get_mut(&file) {
                removals.retain(|(_, c, _)| *c != at);
                if removals.is_empty() {
                    self.removals.remove(&file);
                }
            }
        }
    }

    /// Marks again what `undo` holds: after a command with an item change
    /// is undone.
    fn remark(&mut self) {
        self.pending.clear();
        self.removals.clear();
        for command in std::mem::take(&mut self.undo) {
            self.mark(&command);
            self.undo.push(command);
        }
    }

    /// Adds `command`, already made, to the pending changes, and clears
    /// what could be redone: a command put back by a restore (requirement
    /// 9.7), which is then pending like any other.
    pub(crate) fn push_restored(&mut self, command: Command) {
        self.mark(&command);
        self.undo.push(command);
        self.redo.clear();
    }

    /// Empties everything.
    fn clear(&mut self) {
        *self = History::default();
    }

    /// Forgets the files `closed` (story 1046): their originals, and their
    /// changes in every command that could be undone or redone. A command
    /// left with no change is dropped; one that changed other files too
    /// keeps the changes to those, in order. The marks are made again from
    /// what is left, as removals hold the places of commands and changes.
    pub(crate) fn forget(&mut self, closed: &HashSet<FileId>) {
        self.originals.retain(|id, _| !closed.contains(id));
        let trim = |commands: &mut Vec<Command>| {
            for command in commands.iter_mut() {
                command
                    .changes
                    .retain(|change| !closed.contains(&change.file()));
            }
            commands.retain(|command| !command.changes.is_empty());
        };
        trim(&mut self.undo);
        trim(&mut self.redo);
        self.remark();
    }
}

/// Where the element at `path` of a file is after `change` to that file:
/// moved to another item index when `change` adds, removes or moves an
/// earlier item of a sequence around it, and `None` when it was inside the
/// item removed. Any other change leaves it where it is.
fn follow(path: &ElementPath, change: &Change) -> Option<ElementPath> {
    if !inside_item(path, change) {
        return Some(path.clone());
    }
    let depth = change.path().steps.len();
    let item = path.steps[depth].item;
    let shifted = match *change {
        Change::InsertItem { index, .. } if item >= index => item + 1,
        Change::RemoveItem { index, .. } if item == index => return None,
        Change::RemoveItem { index, .. } if item > index => item - 1,
        Change::MoveItem { from, to, .. } => {
            if item == from {
                to
            } else {
                let without = if item > from { item - 1 } else { item };
                if without >= to { without + 1 } else { without }
            }
        }
        _ => item,
    };
    let mut moved = path.clone();
    moved.steps[depth].item = shifted;
    Some(moved)
}

/// Whether `path` is inside an item of the sequence an item `change` adds,
/// removes or moves an item of: the only paths [`follow`] can move. Never
/// for any other change.
fn inside_item(path: &ElementPath, change: &Change) -> bool {
    if !change.is_item_change() {
        return false;
    }
    let sequence = change.path();
    let depth = sequence.steps.len();
    path.steps.len() > depth
        && path.steps[..depth] == sequence.steps[..]
        && path.steps[depth].sequence == sequence.tag
}

/// The patient `file` belongs to.
fn patient_of(file: &DicomFile) -> PatientKey {
    PatientKey::of(file, &charset_of(file))
}

/// Whether `path` addresses the File Meta Information.
fn in_meta(path: &ElementPath) -> bool {
    path.steps.is_empty() && path.tag >> 16 == 0x0002
}

/// The element at `path` named as Compare files names it: *Gantry Angle
/// [beam 1, cp 1]*, or the name alone at the top level.
pub(crate) fn element_label(
    file: &DicomFile,
    path: &ElementPath,
    dictionaries: &PrivateDictionaries,
) -> String {
    let (name, place) = element_name_and_place(file, path, dictionaries);
    if place.is_empty() {
        name
    } else {
        format!("{name} [{place}]")
    }
}

/// The element at `path`'s name, *Gantry Angle*, and its item place,
/// *beam 1, cp 1*, which is empty at the top level.
pub(crate) fn element_name_and_place(
    file: &DicomFile,
    path: &ElementPath,
    dictionaries: &PrivateDictionaries,
) -> (String, String) {
    let mut data_set = if in_meta(path) {
        &file.meta
    } else {
        &file.body
    };
    let mut place: Vec<String> = Vec::new();
    for step in &path.steps {
        let Some(element) = data_set.get(step.sequence) else {
            break;
        };
        let name = naming(element, dictionaries).name;
        place = item_place(&place, step.sequence, &name, step.item);
        match &element.value {
            Value::Sequence(sequence) if step.item < sequence.items.len() => {
                data_set = &sequence.items[step.item].data_set;
            }
            _ => break,
        }
    }
    let name = data_set
        .get(path.tag)
        .map(|element| naming(element, dictionaries).name)
        .unwrap_or_else(|| tag_text(path.tag));
    (name, place.join(", "))
}

/// What a deleted element reads as in pending changes and the tag tree.
pub const DELETED: &str = "(deleted)";

/// Item `index`, from 0, as a line of pending changes names it: *item 1*.
fn item_text(index: usize) -> String {
    format!("item {}", index + 1)
}

/// A line of a command's description before its new value is read.
struct Draft {
    /// The label, after the file's name when the command changes several.
    label: String,
    /// The element's name alone.
    name: String,
    /// The label without the file's name.
    bare: String,
    /// The value before the change.
    old_text: String,
    /// The value after, when it is not read from the file: `(deleted)`.
    new: Option<String>,
    /// Whether the change was written against a warning.
    overridden: bool,
}

/// The value at `path` of `file` as the tag tree shows it.
fn value_shown(file: &DicomFile, path: &ElementPath, dictionaries: &PrivateDictionaries) -> String {
    let Some(element) = element_at(file, path) else {
        return crate::diff::ABSENT.to_owned();
    };
    let vr = shown_vr(element, &naming(element, dictionaries));
    let part = if in_meta(path) {
        Part::Meta
    } else {
        Part::Body
    };
    let contexts = ValueContexts::of(file);
    value_text(element, &vr, contexts.get(part, !path.steps.is_empty())).value
}

impl Workspace {
    /// Where a command's edits go before they are made: the hook that adds
    /// the edits a rule makes follow another (requirement 6.5), so that
    /// every command kind gets them. Each edit comes back with whether the
    /// rule added it.
    ///
    /// The one rule: right after each edit that sets the top-level SOP
    /// Instance UID (0008,0018) of an open file, an edit that sets its Media
    /// Storage SOP Instance UID (0002,0003) to the same bytes, with the same
    /// override. None is added when the file's meta has no (0002,0003) with
    /// a value, when the command already edits that (0002,0003) itself, or
    /// when it already holds the value, so no line reads *x → x*. The bytes
    /// go unpadded, so the file pads them as (0002,0003)'s VR requires.
    fn normalise(&self, edits: Vec<Edit>) -> Vec<(Edit, bool)> {
        let media_storage = ElementPath::top(MEDIA_STORAGE_SOP_INSTANCE_UID);
        let edited_by_hand: HashSet<FileId> = edits
            .iter()
            .filter(|edit| edit.path() == &media_storage)
            .map(Edit::file)
            .collect();
        // What each file's (0002,0003) holds once the follows so far are
        // made: a command may set (0008,0018) more than once.
        let mut held: HashMap<FileId, Vec<u8>> = HashMap::new();
        let mut normalised = Vec::with_capacity(edits.len());
        for edit in edits {
            let follow = match &edit {
                Edit::SetValue {
                    file,
                    path,
                    value,
                    overridden,
                } if *path == ElementPath::top(SOP_INSTANCE_UID)
                    && !edited_by_hand.contains(file) =>
                {
                    self.get(*file)
                        .and_then(|open| open.file.meta.get(MEDIA_STORAGE_SOP_INSTANCE_UID))
                        .and_then(|element| match &element.value {
                            Value::Bytes(bytes) => Some((element.vr, bytes)),
                            _ => None,
                        })
                        .and_then(|(vr, stored)| {
                            let padded = pad_value(vr, value.clone());
                            let now = held.get(file).unwrap_or(stored);
                            (*now != padded).then(|| {
                                held.insert(*file, padded);
                                Edit::SetValue {
                                    file: *file,
                                    path: media_storage.clone(),
                                    value: value.clone(),
                                    overridden: *overridden,
                                }
                            })
                        })
                }
                _ => None,
            };
            normalised.push((edit, false));
            normalised.extend(follow.map(|follow| (follow, true)));
        }
        normalised
    }

    /// Applies `edits`, in order, as one command of `kind` asked for by
    /// `source`, and returns it. It joins the pending changes, and what
    /// could be redone is gone.
    ///
    /// The command also makes the one change a rule adds to an edit: Media
    /// Storage SOP Instance UID (0002,0003) follows a changed SOP Instance
    /// UID (0008,0018), on a line of its own (see the module's
    /// documentation). Its title counts only the edits asked for.
    ///
    /// Nothing changes when the command is refused: when it has no edits,
    /// an edit names a file that is not open, or a file refuses an edit
    /// (see [`DicomFile::set_value`]). Nothing is written to disk.
    pub fn apply(
        &mut self,
        kind: CommandKind,
        edits: Vec<Edit>,
        source: Source,
    ) -> Result<&Command, ApplyError> {
        self.apply_titled(kind, edits, source, None)
    }

    /// [`Workspace::apply`], with `title` in place of the one worked out
    /// from the kind and the changed elements, when given: for a semantic
    /// edit whose title its elements' labels cannot say (*Scale MU ×1.1 of
    /// "Plan"*).
    pub(crate) fn apply_titled(
        &mut self,
        kind: CommandKind,
        edits: Vec<Edit>,
        source: Source,
        title: Option<String>,
    ) -> Result<&Command, ApplyError> {
        if edits.is_empty() {
            return Err(ApplyError::Empty);
        }
        let edits = self.normalise(edits);
        let files: BTreeSet<FileId> = edits.iter().map(|(edit, _)| edit.file()).collect();
        let mut patients = BTreeSet::new();
        for &id in &files {
            let open = self.get(id).ok_or(ApplyError::FileNotOpen(id))?;
            patients.insert(patient_of(&open.file));
        }
        let place = self.place(&files);
        let several_files = files.len() > 1;

        // Keep each file as it is before its first change.
        let mut kept = Vec::new();
        for &id in &files {
            if !self.history.originals.contains_key(&id) {
                let file = self.get(id).expect("checked above").file.clone();
                self.history.originals.insert(id, file);
                kept.push(id);
            }
        }

        let mut changes = Vec::with_capacity(edits.len());
        // Each change's line, but for the new value: that is read once every
        // edit is made, so a value re-encoded before (0008,0005) changes
        // reads in the character set it ends up in.
        let mut drafts: Vec<Draft> = Vec::with_capacity(edits.len());
        // Each changed element's label, without the file's name, taken
        // before it changed: a deleted element has none after. An added one
        // has none before, and is labelled once it is there.
        let mut labels = Vec::with_capacity(edits.len());
        // Whether each change was added by the rule in `normalise`: its line
        // is shown, but the title counts only the edits asked for.
        let mut follows = Vec::with_capacity(edits.len());
        let label_of = |workspace: &Workspace, file: FileId, path: &ElementPath| {
            let open = workspace.get(file).expect("checked above");
            let (name, place) =
                element_name_and_place(&open.file, path, workspace.private_dictionaries());
            let label = if place.is_empty() {
                name.clone()
            } else {
                format!("{name} [{place}]")
            };
            let shown = if several_files {
                format!("{} · {label}", open.location.file_name())
            } else {
                label.clone()
            };
            (label, shown, name)
        };
        for (edit, follow) in edits {
            follows.push(follow);
            let (file, path) = (edit.file(), edit.path().clone());
            let (label, bare, name, old_text) = {
                let (bare, label, name) = label_of(self, file, &path);
                labels.push(bare.clone());
                let open = self.get(file).expect("checked above");
                (
                    label,
                    bare,
                    name,
                    value_shown(&open.file, &path, self.private_dictionaries()),
                )
            };
            match edit {
                Edit::SetValue {
                    value, overridden, ..
                } => {
                    let old = {
                        let open = self.get(file).expect("checked above");
                        element_at(&open.file, &path).and_then(|e| match &e.value {
                            Value::Bytes(bytes) => Some(bytes.clone()),
                            _ => None,
                        })
                    };
                    // An element with no plain value is refused by the file,
                    // with its reason.
                    let target = self.file_mut(file).expect("checked above");
                    if let Err(error) = target.set_value(&path, value) {
                        self.roll_back(&changes, &kept);
                        return Err(ApplyError::Edit { file, path, error });
                    }
                    let old = old.unwrap_or_default();
                    let open = self.get(file).expect("checked above");
                    let new = match element_at(&open.file, &path).map(|e| &e.value) {
                        Some(Value::Bytes(bytes)) => bytes.clone(),
                        _ => unreachable!("a value was just set"),
                    };
                    drafts.push(Draft {
                        label,
                        name,
                        bare,
                        old_text,
                        new: None,
                        overridden,
                    });
                    changes.push(Change::SetValue {
                        file,
                        path,
                        old,
                        new,
                        overridden,
                    });
                }
                Edit::DeleteElement { .. } => {
                    let target = self.file_mut(file).expect("checked above");
                    let (index, element) = match target.remove_element(&path) {
                        Ok(removed) => removed,
                        Err(error) => {
                            self.roll_back(&changes, &kept);
                            return Err(ApplyError::Edit { file, path, error });
                        }
                    };
                    drafts.push(Draft {
                        label,
                        name,
                        bare,
                        old_text,
                        new: Some(DELETED.to_owned()),
                        overridden: false,
                    });
                    changes.push(Change::RemoveElement {
                        file,
                        path,
                        index,
                        element,
                    });
                }
                Edit::InsertElement { element, .. } => {
                    let open = self.get(file).expect("checked above");
                    let place = data_set_at(&open.file, &path);
                    if place.is_some_and(|set| set.get(path.tag).is_some()) {
                        self.roll_back(&changes, &kept);
                        return Err(ApplyError::AlreadyPresent { file, path });
                    }
                    // In tag order: before the first element with a greater
                    // tag. A path that leads nowhere is refused by the file.
                    let index = place.map_or(0, |set| {
                        set.elements
                            .iter()
                            .position(|e| e.tag > path.tag)
                            .unwrap_or(set.elements.len())
                    });
                    let target = self.file_mut(file).expect("checked above");
                    if let Err(error) = target.insert_element(&path, index, element.clone()) {
                        self.roll_back(&changes, &kept);
                        return Err(ApplyError::Edit { file, path, error });
                    }
                    let (bare, label, name) = label_of(self, file, &path);
                    *labels.last_mut().expect("pushed above") = bare.clone();
                    drafts.push(Draft {
                        label,
                        name,
                        bare,
                        old_text,
                        new: None,
                        overridden: false,
                    });
                    changes.push(Change::InsertElement {
                        file,
                        path,
                        index,
                        element,
                    });
                }
                Edit::InsertItem { index, item, .. } => {
                    let target = self.file_mut(file).expect("checked above");
                    if let Err(error) = target.insert_item(&path, index, item.clone()) {
                        self.roll_back(&changes, &kept);
                        return Err(ApplyError::Edit { file, path, error });
                    }
                    drafts.push(Draft {
                        label,
                        name,
                        bare,
                        old_text: crate::diff::ABSENT.to_owned(),
                        new: Some(item_text(index)),
                        overridden: false,
                    });
                    changes.push(Change::InsertItem {
                        file,
                        path,
                        index,
                        item,
                    });
                }
                Edit::RemoveItem { index, .. } => {
                    let target = self.file_mut(file).expect("checked above");
                    let item = match target.remove_item(&path, index) {
                        Ok(item) => item,
                        Err(error) => {
                            self.roll_back(&changes, &kept);
                            return Err(ApplyError::Edit { file, path, error });
                        }
                    };
                    drafts.push(Draft {
                        label,
                        name,
                        bare,
                        old_text: item_text(index),
                        new: Some(DELETED.to_owned()),
                        overridden: false,
                    });
                    changes.push(Change::RemoveItem {
                        file,
                        path,
                        index,
                        item,
                    });
                }
                Edit::MoveItem { from, to, .. } => {
                    let target = self.file_mut(file).expect("checked above");
                    if let Err(error) = target.move_item(&path, from, to) {
                        self.roll_back(&changes, &kept);
                        return Err(ApplyError::Edit { file, path, error });
                    }
                    drafts.push(Draft {
                        label,
                        name,
                        bare,
                        old_text: item_text(from),
                        new: Some(item_text(to)),
                        overridden: false,
                    });
                    changes.push(Change::MoveItem {
                        file,
                        path,
                        from,
                        to,
                    });
                }
            }
        }
        let lines = changes
            .iter()
            .zip(drafts)
            .map(|(change, draft)| {
                let new_text = draft.new.unwrap_or_else(|| {
                    let open = self.get(change.file()).expect("checked above");
                    value_shown(&open.file, change.path(), self.private_dictionaries())
                });
                Line {
                    text: format!("{}: {} → {new_text}", draft.label, draft.old_text),
                    overridden: draft.overridden,
                    name: draft.name,
                    label: draft.bare,
                    old: draft.old_text,
                    new: new_text,
                }
            })
            .collect();
        // The files whose references a followed UID change updates: those of
        // the asked-for changes after the first, but the first's own file.
        let first_file = changes.first().map(Change::file);
        let reference_files: BTreeSet<FileId> = changes
            .iter()
            .zip(&follows)
            .skip(1)
            .filter(|(change, follow)| !**follow && Some(change.file()) != first_file)
            .map(|(change, _)| change.file())
            .collect();
        let labels: Vec<String> = labels
            .into_iter()
            .zip(follows)
            .filter_map(|(label, follow)| (!follow).then_some(label))
            .collect();

        // Each changed file's patient after the command: a patient command
        // names the one its files end up in.
        let mut after = BTreeSet::new();
        for &id in &files {
            after.insert(patient_of(&self.get(id).expect("checked above").file));
        }
        let to_patient = match after.first() {
            Some(PatientKey::Patient { id, issuer }) => patient_right(id, issuer),
            _ => String::new(),
        };
        patients.extend(after);
        let last_tag = changes.last().map_or(0, |change| change.path().tag);
        let last_label = labels.last().cloned().unwrap_or_default();
        let title = title.unwrap_or_else(|| match (kind, labels.as_slice()) {
            (CommandKind::SetValue, [label]) => format!("Set {label}"),
            (CommandKind::SetValue, _) => format!("Set {} values", labels.len()),
            (CommandKind::DeleteElement, [label]) => format!("Delete {label}"),
            (CommandKind::DeleteElement, _) => format!("Delete {} elements", labels.len()),
            (CommandKind::SwitchToUtf8, _) => SWITCH_TO_UTF8_TITLE.to_owned(),
            (CommandKind::AddElement, [label]) => format!("Add {label}"),
            (CommandKind::AddElement, _) => format!("Add {} elements", labels.len()),
            (CommandKind::AddPrivateElement, _) => {
                format!("Add private element {}", tag_text(last_tag))
            }
            (CommandKind::ItemAdd, _) => format!("Add item to {last_label}"),
            (CommandKind::ItemRemove, _) => match changes.last() {
                Some(Change::RemoveItem { index, .. }) => {
                    format!("Remove item {} of {last_label}", index + 1)
                }
                _ => format!("Remove item of {last_label}"),
            },
            (CommandKind::ItemMove, _) => match changes.last() {
                Some(Change::MoveItem { from, .. }) => {
                    format!("Move item {} of {last_label}", from + 1)
                }
                _ => format!("Move item of {last_label}"),
            },
            (CommandKind::Paste, _) => match changes.last() {
                Some(Change::InsertItem { .. }) => format!("Paste item into {last_label}"),
                _ => format!("Paste {last_label}"),
            },
            (CommandKind::AddMissing, [label]) => format!("Add {label}"),
            (CommandKind::AddMissing, _) => {
                format!("Add {} missing attributes", labels.len())
            }
            (CommandKind::BulkEdit, _) => {
                let distinct: BTreeSet<&String> = labels.iter().collect();
                match distinct.first() {
                    Some(label) if distinct.len() == 1 => {
                        format!(
                            "Set {label} in {}",
                            count_text(files.len(), "file", "files")
                        )
                    }
                    _ => format!("Set {} values", labels.len()),
                }
            }
            (CommandKind::FindReplace, _) => {
                format!("Replace in {}", count_text(labels.len(), "value", "values"))
            }
            (CommandKind::MergePatients, _) => format!(
                "Merge {} into {to_patient}",
                count_text(patients.len(), "patient", "patients")
            ),
            (CommandKind::SplitPatient, _) => format!(
                "Split {} to new patient {to_patient}",
                count_text(files.len(), "file", "files")
            ),
            (CommandKind::MoveToPatient, _) => format!(
                "Move {} to patient {to_patient}",
                count_text(files.len(), "file", "files")
            ),
            (CommandKind::FollowUid, [label, references @ ..]) => format!(
                "Set {label} and update {} in {}",
                count_text(references.len(), "reference", "references"),
                count_text(reference_files.len(), "file", "files")
            ),
            (CommandKind::FollowUid, []) => format!("Set {} values", labels.len()),
            (CommandKind::RegenerateUids, _) => format!(
                "Regenerate UIDs in {}",
                count_text(files.len(), "file", "files")
            ),
            (CommandKind::ScaleMu, _) => {
                format!("Scale MU in {}", count_text(labels.len(), "beam", "beams"))
            }
            (CommandKind::SetAngle, _) => format!(
                "Set an angle at {}",
                count_text(labels.len(), "control point", "control points")
            ),
            (CommandKind::EditArc, _) => format!(
                "Change an arc at {}",
                count_text(labels.len(), "control point", "control points")
            ),
            (CommandKind::ShiftIsocenter, _) => format!(
                "Shift isocenter at {}",
                count_text(labels.len(), "control point", "control points")
            ),
            (CommandKind::RenameStructure, _) => format!(
                "Rename a structure at {}",
                count_text(labels.len(), "element", "elements")
            ),
            (CommandKind::RecolorStructure, _) => format!(
                "Recolor a structure at {}",
                count_text(labels.len(), "element", "elements")
            ),
        });
        let command = Command {
            kind,
            source,
            changes,
            patients,
            description: Description {
                title,
                place,
                lines,
            },
            tool: None,
        };
        self.history.mark(&command);
        self.history.undo.push(command);
        self.history.redo.clear();
        Ok(self.history.undo.last().expect("just pushed"))
    }

    /// Sets the own UID of `kind` of the open file `file` (its top-level
    /// (0008,0018), (0020,000E), (0020,000D) or (0020,0052)) to `value`, as
    /// [`EditTarget::stage`](crate::EditTarget::stage) built it, with
    /// `overridden` when it was written against a warning; and, when
    /// `follow_references`, every reference to the old UID in the other
    /// loaded files with it (requirement 6.4), callable without any dialog.
    ///
    /// - With `follow_references` and `share_with_others` both off, or when
    ///   nothing else would change, it is the edit alone, as one
    ///   [`CommandKind::SetValue`] command: no reference changes.
    /// - Otherwise it is one [`CommandKind::FollowUid`] command: the edit,
    ///   the Media Storage SOP Instance UID (0002,0003) that follows a SOP
    ///   Instance UID on its own line ([`Workspace::apply`]), then each
    ///   referencing element [`rewrite_references`](crate::rewrite_references) gives for
    ///   [`scan_references`]' references. Undo and redo take them all
    ///   together. References to a SOP Instance UID several loaded files
    ///   share are left unchanged.
    /// - A Study, Series or Frame of Reference UID that other loaded files
    ///   hold too ([`ReferenceScan::kept_by`](crate::ReferenceScan::kept_by))
    ///   is, with `share_with_others`, given to those files as well, each as
    ///   a line of the same command, and the references follow; without
    ///   it, those files keep the old UID and no reference changes, so the
    ///   edit is staged alone ([`follow_change`]). `share_with_others` takes
    ///   effect on its own, with `follow_references` off or no reference to
    ///   the old UID: those files still get the new UID, in one
    ///   [`CommandKind::FollowUid`] command, so a study, series or frame is
    ///   never split. Where no other file holds the old UID, it asks for
    ///   nothing. Otherwise another
    ///   file's own UID of `kind` is never changed.
    ///
    /// Refused, with nothing changed, as [`Workspace::apply`] refuses.
    #[allow(clippy::too_many_arguments)]
    pub fn follow_uid(
        &mut self,
        file: FileId,
        kind: TargetKind,
        value: Vec<u8>,
        overridden: bool,
        follow_references: bool,
        share_with_others: bool,
        source: Source,
    ) -> Result<&Command, ApplyError> {
        let open = self.get(file).ok_or(ApplyError::FileNotOpen(file))?;
        let old_uid = plain(&open.file.body, kind.own_tag()).unwrap_or_default();
        let new_uid = String::from_utf8_lossy(&value).into_owned();
        let edit = Edit::SetValue {
            file,
            path: ElementPath::top(kind.own_tag()),
            value,
            overridden,
        };
        let references = if follow_references || share_with_others {
            let scan = scan_references(self, kind, &old_uid, Some(file));
            // Sharing takes effect on its own only where other loaded files
            // hold the old UID; otherwise it asks for nothing.
            if follow_references || !scan.kept_by(&[file]).is_empty() {
                follow_change(self, &scan, &[file], &new_uid, share_with_others, None)
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        if references.is_empty() {
            return self.apply(CommandKind::SetValue, vec![edit], source);
        }
        let mut edits = Vec::with_capacity(references.len() + 1);
        edits.push(edit);
        edits.extend(references);
        self.apply(CommandKind::FollowUid, edits, source)
    }

    /// Puts back `changes`, latest first, and forgets the copies of `kept`:
    /// a command that was refused part way leaves nothing behind.
    pub(crate) fn roll_back(&mut self, changes: &[Change], kept: &[FileId]) {
        for change in changes.iter().rev() {
            let file = self.file_mut(change.file()).expect("a changed file");
            change
                .revert(file)
                .expect("a value just set can be put back");
        }
        for id in kept {
            self.history.originals.remove(id);
        }
    }

    /// Where the edit is, for its description: see [`Description::place`].
    fn place(&self, files: &BTreeSet<FileId>) -> String {
        let mut series: BTreeMap<String, String> = BTreeMap::new();
        for &id in files {
            let Some(open) = self.get(id) else {
                continue;
            };
            let charset = charset_of(&open.file);
            let body = &open.file.body;
            let uid = string(body, SERIES_INSTANCE_UID, &charset).unwrap_or_default();
            let description = string(body, SERIES_DESCRIPTION, &charset);
            let modality = string(body, MODALITY, &charset).unwrap_or_default();
            series
                .entry(uid)
                .or_insert_with(|| series_name(description.as_deref(), &modality));
        }
        let files_text = count_text(files.len(), "file", "files");
        match series.into_values().collect::<Vec<_>>().as_slice() {
            [name] if files.len() == 1 => name.clone(),
            [name] => format!("{name} · {files_text}"),
            _ => files_text,
        }
    }

    /// Reverses the latest pending command, as one step, and returns it.
    /// `None` when nothing is pending.
    pub fn undo(&mut self) -> Option<&Command> {
        let command = self.history.undo.pop()?;
        for change in command.changes.iter().rev() {
            let file = self.file_mut(change.file()).expect("a file stays open");
            change
                .revert(file)
                .expect("undo puts back what its command changed");
        }
        self.history.unmark(&command);
        self.history.redo.push(command);
        self.history.redo.last()
    }

    /// Applies the latest undone command again, and returns it. `None` when
    /// nothing was undone since the last command.
    pub fn redo(&mut self) -> Option<&Command> {
        let command = self.history.redo.pop()?;
        for change in &command.changes {
            let file = self.file_mut(change.file()).expect("a file stays open");
            change
                .reapply(file)
                .expect("redo makes again what its command changed");
        }
        self.history.mark(&command);
        self.history.undo.push(command);
        self.history.undo.last()
    }

    /// Names `tool` as the agent tool that made the latest pending command
    /// (12.8), as the pending changes and the change log show it. Nothing
    /// changes unless that command's source is [`Source::Agent`]: a user's
    /// edit names no tool. Called right after an agent's edit is applied.
    pub fn name_tool_of_last(&mut self, tool: &str) {
        if let Some(command) = self.history.undo.last_mut()
            && command.source == Source::Agent
        {
            command.tool = Some(tool.to_owned());
        }
    }

    /// Whether a command can be undone.
    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    /// Whether a command can be redone.
    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    /// The pending changes: the commands applied and not undone, oldest
    /// first. One list for the whole workspace.
    pub fn pending(&self) -> &[Command] {
        &self.history.undo
    }

    /// Puts every changed file back as it was opened, and empties the
    /// pending changes and the history. Nothing is written to disk.
    pub fn discard(&mut self) {
        let originals = std::mem::take(&mut self.history.originals);
        for (id, original) in originals {
            if let Some(file) = self.file_mut(id) {
                *file = original;
            }
        }
        self.history.clear();
    }

    /// Empties the pending changes and the history, and keeps the files as
    /// they are: what Save calls once the files are written. Nothing can be
    /// undone or redone afterwards.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// The open file `id` as it was before its first change, while it has
    /// been changed since the history was last cleared.
    pub fn original(&self, id: FileId) -> Option<&DicomFile> {
        self.history.originals.get(&id)
    }

    /// The pending commands that change any of `files`, oldest first: what
    /// closing them would drop (story 1046).
    pub fn pending_in(&self, files: &[FileId]) -> Vec<&Command> {
        let files: HashSet<FileId> = files.iter().copied().collect();
        self.history
            .undo
            .iter()
            .filter(|command| command.changes.iter().any(|c| files.contains(&c.file())))
            .collect()
    }

    /// The files a pending command changed.
    pub fn pending_files(&self) -> HashSet<FileId> {
        self.history.pending.keys().copied().collect()
    }

    /// Whether a pending command changed the element at `path` of `file`.
    pub fn is_pending(&self, file: FileId, path: &ElementPath) -> bool {
        self.history
            .pending
            .get(&file)
            .is_some_and(|paths| paths.contains_key(path))
    }

    /// Whether a pending command changed any element inside the item that
    /// `steps` lead to in `file`, at any depth, or removed one there: an
    /// edit anywhere in a beam's or a control point's item (SE-78), where
    /// [`Workspace::is_pending`] asks of one element only. With no steps,
    /// whether `file` has any pending change.
    pub fn has_pending_under(&self, file: FileId, steps: &[PathStep]) -> bool {
        let under = |path: &ElementPath| path.steps.starts_with(steps);
        self.history
            .pending
            .get(&file)
            .is_some_and(|paths| paths.keys().any(under))
            || self
                .history
                .removals
                .get(&file)
                .is_some_and(|removals| removals.iter().any(|(path, _, _)| under(path)))
    }

    /// Whether the latest pending change to the element at `path` of `file`
    /// was written against a warning (8.4): its value is shown in red.
    pub fn is_overridden(&self, file: FileId, path: &ElementPath) -> bool {
        self.history
            .pending
            .get(&file)
            .and_then(|paths| paths.get(path))
            .and_then(|mark| mark.overridden.last().copied())
            .unwrap_or(false)
    }

    /// The elements pending commands removed from `file`, oldest first, each
    /// with where it was: what the tag tree marks as deleted.
    pub fn pending_removals(&self, file: FileId) -> Vec<(ElementPath, Element)> {
        let Some(removals) = self.history.removals.get(&file) else {
            return Vec::new();
        };
        removals
            .iter()
            .filter_map(|(path, command, change)| {
                match self.history.undo.get(*command)?.changes.get(*change)? {
                    Change::RemoveElement { element, .. } => Some((path.clone(), element.clone())),
                    _ => None,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::tests::{file as tree_file, sq, text};
    use crate::workspace::Location;
    use sigiledit_dicom::{LoadMode, parse_bytes};

    const PATIENTS_NAME: u32 = 0x0010_0010;
    const PATIENT_ID: u32 = 0x0010_0020;

    /// A corpus file, parsed header-first as the app opens it.
    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus
            .files
            .iter()
            .find(|f| f.name == name)
            .expect("a corpus file");
        parse_bytes(&file.bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    /// A workspace holding `files`, each at `/data/<name>`.
    fn workspace(files: Vec<(&str, DicomFile)>) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: files
                .into_iter()
                .map(|(name, file)| Loaded {
                    location: Location::Disk(format!("/data/{name}").into()),
                    file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    /// Two CT slices and the plan.
    fn three_files() -> Workspace {
        workspace(vec![
            ("ct-1.dcm", corpus_file("good/ct-1.dcm")),
            ("ct-2.dcm", corpus_file("good/ct-2.dcm")),
            ("rtplan.dcm", corpus_file("good/rtplan.dcm")),
        ])
    }

    fn files(workspace: &Workspace) -> Vec<DicomFile> {
        workspace.files().iter().map(|f| f.file.clone()).collect()
    }

    fn name(id: u64, value: &str) -> Edit {
        Edit::set_value(FileId(id), ElementPath::top(PATIENTS_NAME), value)
    }

    fn set(workspace: &mut Workspace, edits: Vec<Edit>, source: Source) -> Command {
        workspace
            .apply(CommandKind::SetValue, edits, source)
            .expect("the command applies")
            .clone()
    }

    fn value(workspace: &Workspace, id: u64, path: &ElementPath) -> Vec<u8> {
        match &element_at(&workspace.get(FileId(id)).unwrap().file, path)
            .unwrap()
            .value
        {
            Value::Bytes(bytes) => bytes.clone(),
            other => panic!("not a value: {other:?}"),
        }
    }

    fn corpus_patient() -> PatientKey {
        PatientKey::Patient {
            id: test_corpus::PATIENT_ID.to_owned(),
            issuer: String::new(),
        }
    }

    // @req-12.2 @req-2.4: a command records what it did, who asked for it,
    // and the patients it touches.
    #[test]
    fn a_command_records_its_changes_source_patients_and_description() {
        let mut workspace = three_files();
        let before = value(&workspace, 0, &ElementPath::top(PATIENTS_NAME));
        let command = set(&mut workspace, vec![name(0, "NEW^NAME")], Source::User);
        assert_eq!(command.kind, CommandKind::SetValue);
        assert_eq!(command.source, Source::User);
        assert_eq!(
            command.changes,
            [Change::SetValue {
                file: FileId(0),
                path: ElementPath::top(PATIENTS_NAME),
                old: before,
                new: b"NEW^NAME".to_vec(),
                overridden: false,
            }]
        );
        assert_eq!(command.patients, BTreeSet::from([corpus_patient()]));
        assert_eq!(command.files(), BTreeSet::from([FileId(0)]));
        assert_eq!(
            command.description,
            Description {
                title: "Set Patient's Name".to_owned(),
                place: "CT".to_owned(),
                lines: vec![Line {
                    text: format!("Patient's Name: {} → NEW^NAME", test_corpus::PATIENT_NAME),
                    overridden: false,
                    name: "Patient's Name".to_owned(),
                    label: "Patient's Name".to_owned(),
                    old: test_corpus::PATIENT_NAME.to_owned(),
                    new: "NEW^NAME".to_owned(),
                }],
            }
        );
        assert_eq!(workspace.pending(), [command]);
        assert_eq!(
            value(&workspace, 0, &ElementPath::top(PATIENTS_NAME)),
            b"NEW^NAME"
        );
    }

    #[test]
    fn an_odd_value_is_stored_padded_and_recorded_as_stored() {
        let mut workspace = three_files();
        let command = set(&mut workspace, vec![name(0, "ODD")], Source::User);
        let Change::SetValue { new, .. } = &command.changes[0] else {
            panic!("a value was set");
        };
        assert_eq!(new, b"ODD ");
        assert_eq!(
            command.description.lines[0].text,
            format!("Patient's Name: {} → ODD", test_corpus::PATIENT_NAME)
        );
    }

    // @req-12.2: a command from an agent is the same as one from the user,
    // but for its source.
    #[test]
    fn commands_from_the_user_and_an_agent_differ_only_in_their_source() {
        let mut by_user = three_files();
        let mut by_agent = three_files();
        let user = set(&mut by_user, vec![name(2, "A^B")], Source::User);
        let agent = set(&mut by_agent, vec![name(2, "A^B")], Source::Agent);
        assert_ne!(user, agent);
        assert_eq!(
            Command {
                source: Source::User,
                ..agent
            },
            user
        );
        assert_eq!(files(&by_user), files(&by_agent));
        assert_eq!(Source::User.label(), "You");
        assert_eq!(Source::Agent.label(), "Agent");
        // Each undoes the same way.
        by_user.undo().unwrap();
        by_agent.undo().unwrap();
        assert_eq!(files(&by_user), files(&by_agent));
    }

    // @req-12.8 @unit: the tool is named on the latest command only when an
    // agent made it; a user's edit names none, and the name stays through
    // undo and redo.
    #[test]
    fn a_tool_is_named_only_on_an_agents_latest_command() {
        let mut workspace = three_files();
        workspace.name_tool_of_last("set_element");
        assert!(workspace.pending().is_empty(), "nothing to name");
        set(&mut workspace, vec![name(0, "A^B")], Source::User);
        workspace.name_tool_of_last("set_element");
        assert_eq!(workspace.pending()[0].tool, None, "a user's edit");
        set(&mut workspace, vec![name(1, "C^D")], Source::Agent);
        assert_eq!(workspace.pending()[1].tool, None, "until named");
        workspace.name_tool_of_last("set_element");
        assert_eq!(workspace.pending()[1].tool.as_deref(), Some("set_element"));
        assert_eq!(workspace.pending()[0].tool, None, "only the latest");
        workspace.undo().unwrap();
        workspace.redo().unwrap();
        assert_eq!(workspace.pending()[1].tool.as_deref(), Some("set_element"));
    }

    // @req-2.4: a Patient ID edit touches the patient the file leaves and
    // the one it joins, and the tree regroups at once.
    #[test]
    fn a_patient_id_edit_names_both_patients_and_the_tree_regroups() {
        let mut workspace = three_files();
        let command = set(
            &mut workspace,
            vec![Edit::set_value(
                FileId(1),
                ElementPath::top(PATIENT_ID),
                "OTHER-ID",
            )],
            Source::User,
        );
        let other = PatientKey::Patient {
            id: "OTHER-ID".to_owned(),
            issuer: String::new(),
        };
        assert_eq!(
            command.patients,
            BTreeSet::from([corpus_patient(), other.clone()])
        );
        let tree = crate::tree::build(&workspace);
        let keys: Vec<_> = tree.patients.iter().map(|p| p.key.clone()).collect();
        assert_eq!(keys.len(), 2);
        assert!(keys.contains(&other));
        // Only that element in that file is pending.
        assert_eq!(workspace.pending_files(), HashSet::from([FileId(1)]));
        assert!(workspace.is_pending(FileId(1), &ElementPath::top(PATIENT_ID)));
        // Undo regroups it back.
        workspace.undo().unwrap();
        assert_eq!(crate::tree::build(&workspace).patients.len(), 1);
    }

    // @req-4.3: Unsaved edits can be undone and redone.
    #[test]
    fn three_edits_undone_twice_and_redone_once_leave_the_first_two() {
        let mut workspace = three_files();
        let first = set(&mut workspace, vec![name(0, "FIRST")], Source::User);
        let second = set(&mut workspace, vec![name(1, "SECOND")], Source::User);
        let third = set(&mut workspace, vec![name(2, "THIRD")], Source::Agent);
        assert!(workspace.can_undo());
        assert!(!workspace.can_redo());

        assert_eq!(workspace.undo(), Some(&third));
        assert_eq!(workspace.undo(), Some(&second));
        assert!(workspace.can_redo());
        assert_eq!(workspace.pending(), std::slice::from_ref(&first));
        assert_eq!(workspace.redo(), Some(&second));
        assert_eq!(workspace.pending(), [first, second]);
        assert!(workspace.can_redo());

        let path = ElementPath::top(PATIENTS_NAME);
        assert_eq!(value(&workspace, 1, &path), b"SECOND");
        assert_ne!(value(&workspace, 2, &path), b"THIRD ");
        assert_eq!(
            workspace.get(FileId(2)).unwrap().file,
            *workspace.original(FileId(2)).unwrap()
        );
    }

    #[test]
    fn a_new_command_after_an_undo_clears_redo() {
        let mut workspace = three_files();
        set(&mut workspace, vec![name(0, "FIRST")], Source::User);
        workspace.undo().unwrap();
        assert!(workspace.can_redo());
        let other = set(&mut workspace, vec![name(1, "OTHER")], Source::User);
        assert!(!workspace.can_redo());
        assert_eq!(workspace.redo(), None);
        assert_eq!(workspace.pending(), [other]);
    }

    #[test]
    fn undo_and_redo_say_when_there_is_nothing_to_do() {
        let mut workspace = three_files();
        assert!(!workspace.can_undo());
        assert!(!workspace.can_redo());
        assert_eq!(workspace.undo(), None);
        assert_eq!(workspace.redo(), None);
        assert!(workspace.pending().is_empty());
    }

    // @req-4.3: a command over many elements in several files is one entry
    // and undoes as one.
    #[test]
    fn a_command_over_several_elements_and_files_is_one_entry_that_undoes_as_one() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        let physician = ElementPath::top(0x0008_0090);
        let command = set(
            &mut workspace,
            vec![
                name(0, "ONE"),
                Edit::set_value(FileId(0), physician.clone(), "DR^WHO"),
                name(1, "TWO"),
            ],
            Source::User,
        );
        assert_eq!(workspace.pending().len(), 1);
        assert_eq!(command.changes.len(), 3);
        assert_eq!(command.files(), BTreeSet::from([FileId(0), FileId(1)]));
        assert_eq!(command.description.title, "Set 3 values");
        assert_eq!(command.description.place, "CT · 2 files");
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].starts_with("ct-1.dcm · Patient's Name: "),
            "{lines:?}"
        );
        assert!(lines[1].starts_with("ct-1.dcm · Referring Physician's Name: "));
        assert!(lines[1].ends_with(" → DR^WHO"));
        assert!(lines[2].starts_with("ct-2.dcm · Patient's Name: "));
        // The label leaves the file's name out: the change log has a column
        // for it.
        assert_eq!(command.description.lines[2].label, "Patient's Name");
        assert_eq!(command.description.lines[1].new, "DR^WHO");

        workspace.undo().unwrap();
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending_files().is_empty());
        workspace.redo().unwrap();
        assert_eq!(value(&workspace, 0, &physician), b"DR^WHO");
        assert_eq!(
            value(&workspace, 1, &ElementPath::top(PATIENTS_NAME)),
            b"TWO "
        );
        assert_eq!(
            workspace.pending_files(),
            HashSet::from([FileId(0), FileId(1)])
        );
    }

    #[test]
    fn files_in_several_series_are_counted() {
        let mut workspace = three_files();
        let command = set(
            &mut workspace,
            vec![name(0, "A"), name(2, "B")],
            Source::User,
        );
        assert_eq!(command.description.place, "2 files");
        let plan = set(&mut workspace, vec![name(2, "C")], Source::User);
        assert_eq!(plan.description.place, "RTPLAN");
    }

    // @req-4.4 @req-4.5: a bulk edit and a replace are titled by what they
    // set and how many values.
    #[test]
    fn bulk_edit_and_find_replace_titles_name_the_element_and_count() {
        let mut workspace = three_files();
        let bulk = |workspace: &mut Workspace, edits| {
            workspace
                .apply(CommandKind::BulkEdit, edits, Source::User)
                .unwrap()
                .description
                .title
                .clone()
        };
        assert_eq!(
            bulk(
                &mut workspace,
                vec![name(0, "A"), name(1, "A"), name(2, "A")]
            ),
            "Set Patient's Name in 3 files"
        );
        assert_eq!(
            bulk(&mut workspace, vec![name(0, "B")]),
            "Set Patient's Name in 1 file"
        );
        assert_eq!(
            bulk(
                &mut workspace,
                vec![
                    name(0, "C"),
                    Edit::set_value(FileId(1), ElementPath::top(0x0008_0090), "DR^WHO"),
                ]
            ),
            "Set 2 values"
        );
        let replace = |workspace: &mut Workspace, edits| {
            workspace
                .apply(CommandKind::FindReplace, edits, Source::User)
                .unwrap()
                .clone()
        };
        let command = replace(&mut workspace, vec![name(0, "D"), name(1, "D")]);
        assert_eq!(command.description.title, "Replace in 2 values");
        assert_eq!(command.description.lines.len(), 2);
        assert_eq!(
            replace(&mut workspace, vec![name(2, "E")])
                .description
                .title,
            "Replace in 1 value"
        );
    }

    // @req-2.4 @unit: a patient command is titled with the patient its
    // files end up in, and counts the patients merged or the files moved.
    #[test]
    fn patient_commands_name_the_patient_the_files_end_up_in() {
        let id = |file: u64, value: &str| {
            Edit::set_value(FileId(file), ElementPath::top(PATIENT_ID), value)
        };
        let mut workspace = three_files();
        let command = workspace
            .apply(
                CommandKind::MoveToPatient,
                vec![id(0, "SE-0002")],
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.description.title, "Move 1 file to patient SE-0002");
        let target = PatientKey::Patient {
            id: "SE-0002".to_owned(),
            issuer: String::new(),
        };
        assert_eq!(
            command.patients,
            BTreeSet::from([corpus_patient(), target.clone()])
        );

        let command = workspace
            .apply(
                CommandKind::SplitPatient,
                vec![id(1, "SE-0003"), id(2, "SE-0003")],
                Source::User,
            )
            .unwrap();
        assert_eq!(
            command.description.title,
            "Split 2 files to new patient SE-0003"
        );

        // Both files of SE-0003 join SE-0002: two patients merged.
        let command = workspace
            .apply(
                CommandKind::MergePatients,
                vec![id(1, "SE-0002"), id(2, "SE-0002")],
                Source::User,
            )
            .unwrap();
        assert_eq!(command.description.title, "Merge 2 patients into SE-0002");
        assert_eq!(command.description.lines.len(), 2);
        assert!(command.patients.contains(&target));
    }

    #[test]
    fn a_nested_element_is_labelled_with_its_place() {
        let mut workspace = workspace(vec![("rtplan.dcm", corpus_file("good/rtplan.dcm"))]);
        let angle = ElementPath::nested(
            vec![
                PathStep {
                    sequence: 0x300A_00B0,
                    item: 1,
                },
                PathStep {
                    sequence: 0x300A_0111,
                    item: 0,
                },
            ],
            0x300A_011E,
        );
        let command = set(
            &mut workspace,
            vec![Edit::set_value(FileId(0), angle, "190")],
            Source::Agent,
        );
        assert_eq!(command.description.title, "Set Gantry Angle [beam 2, cp 1]");
        assert_eq!(
            command.description.lines[0].text,
            format!(
                "Gantry Angle [beam 2, cp 1]: {} → 190",
                test_corpus::GANTRY_ANGLES[1]
            )
        );
        // The line keeps its parts, for the change log (9.5).
        let line = &command.description.lines[0];
        assert_eq!(line.name, "Gantry Angle");
        assert_eq!(line.label, "Gantry Angle [beam 2, cp 1]");
        assert_eq!(line.old, test_corpus::GANTRY_ANGLES[1].to_string());
        assert_eq!(line.new, "190");
    }

    #[test]
    fn an_overridden_edit_is_recorded_so() {
        let mut workspace = three_files();
        let command = set(
            &mut workspace,
            vec![Edit::SetValue {
                file: FileId(0),
                path: ElementPath::top(PATIENTS_NAME),
                value: b"X".to_vec(),
                overridden: true,
            }],
            Source::User,
        );
        assert!(command.changes[0].overridden());
        assert!(command.description.lines[0].overridden);
    }

    const SOP_UID: &str = "2.25.123456789";

    fn sop(id: u64, value: &str) -> Edit {
        Edit::set_value(FileId(id), ElementPath::top(SOP_INSTANCE_UID), value)
    }

    fn media() -> ElementPath {
        ElementPath::top(MEDIA_STORAGE_SOP_INSTANCE_UID)
    }

    fn line_texts(command: &Command) -> Vec<&str> {
        command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect()
    }

    // @req-6.5 @req-4.1 @unit: Media Storage SOP Instance UID follows a
    // changed SOP Instance UID, on its own line, and undoes with it.
    #[test]
    fn media_storage_sop_instance_uid_follows_a_changed_sop_instance_uid() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        let sop_path = ElementPath::top(SOP_INSTANCE_UID);
        let old_sop = value(&workspace, 0, &sop_path);
        let old_media = value(&workspace, 0, &media());
        let command = set(&mut workspace, vec![sop(0, SOP_UID)], Source::User);
        let padded = b"2.25.123456789".to_vec();
        assert_eq!(
            command.changes,
            [
                Change::SetValue {
                    file: FileId(0),
                    path: sop_path.clone(),
                    old: old_sop,
                    new: padded.clone(),
                    overridden: false,
                },
                Change::SetValue {
                    file: FileId(0),
                    path: media(),
                    old: old_media,
                    new: padded.clone(),
                    overridden: false,
                },
            ]
        );
        assert_eq!(value(&workspace, 0, &media()), padded);
        assert_eq!(command.description.title, "Set SOP Instance UID");
        let lines = line_texts(&command);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("SOP Instance UID: "), "{lines:?}");
        assert!(lines[0].ends_with(&format!(" → {SOP_UID}")));
        assert!(lines[1].starts_with("Media Storage SOP Instance UID: "));
        assert!(lines[1].ends_with(&format!(" → {SOP_UID}")));
        assert!(workspace.is_pending(FileId(0), &media()));
        assert_eq!(workspace.pending_files(), HashSet::from([FileId(0)]));

        // One undo puts back both; one redo makes both again.
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending_files().is_empty());
        workspace.redo().unwrap();
        assert_eq!(value(&workspace, 0, &sop_path), padded);
        assert_eq!(value(&workspace, 0, &media()), padded);
        assert_eq!(workspace.pending(), [command]);
    }

    // @req-6.5 @unit: an absent (0002,0003) is not added.
    #[test]
    fn a_file_without_media_storage_sop_instance_uid_gets_none() {
        let mut ct = corpus_file("good/ct-1.dcm");
        ct.remove_element(&media()).unwrap();
        let mut workspace = workspace(vec![("ct-1.dcm", ct)]);
        let command = set(&mut workspace, vec![sop(0, SOP_UID)], Source::User);
        assert_eq!(command.changes.len(), 1);
        assert_eq!(command.description.lines.len(), 1);
        let file = &workspace.get(FileId(0)).unwrap().file;
        assert!(file.meta.get(MEDIA_STORAGE_SOP_INSTANCE_UID).is_none());
    }

    // @req-6.5 @req-4.1 @unit: the rule goes one way only.
    #[test]
    fn editing_media_storage_sop_instance_uid_changes_nothing_else() {
        let mut workspace = three_files();
        let sop_path = ElementPath::top(SOP_INSTANCE_UID);
        let old_sop = value(&workspace, 0, &sop_path);
        let command = set(
            &mut workspace,
            vec![Edit::set_value(FileId(0), media(), SOP_UID)],
            Source::User,
        );
        assert_eq!(command.changes.len(), 1);
        assert_eq!(value(&workspace, 0, &sop_path), old_sop);

        // A command that edits both by hand keeps the value it asked for.
        let command = set(
            &mut workspace,
            vec![
                sop(1, "2.25.1"),
                Edit::set_value(FileId(1), media(), "2.25.2"),
            ],
            Source::User,
        );
        assert_eq!(command.changes.len(), 2);
        assert_eq!(value(&workspace, 1, &media()), b"2.25.2");
    }

    #[test]
    fn a_media_storage_uid_already_equal_gets_no_line() {
        let mut workspace = three_files();
        set(
            &mut workspace,
            vec![Edit::set_value(FileId(0), media(), SOP_UID)],
            Source::User,
        );
        let command = set(&mut workspace, vec![sop(0, SOP_UID)], Source::User);
        assert_eq!(command.changes.len(), 1);
        assert_eq!(
            command.changes[0].path(),
            &ElementPath::top(SOP_INSTANCE_UID)
        );
    }

    #[test]
    fn an_overridden_sop_instance_uid_edit_overrides_its_follow_too() {
        let mut workspace = three_files();
        let command = set(
            &mut workspace,
            vec![Edit::SetValue {
                file: FileId(0),
                path: ElementPath::top(SOP_INSTANCE_UID),
                value: b"not a uid".to_vec(),
                overridden: true,
            }],
            Source::User,
        );
        assert_eq!(command.changes.len(), 2);
        assert!(command.changes.iter().all(Change::overridden));
        assert!(command.description.lines.iter().all(|line| line.overridden));
        assert!(workspace.is_overridden(FileId(0), &media()));
    }

    // @req-6.5 @req-4.4: every command kind gets the rule, and its title
    // still counts what was asked for.
    #[test]
    fn a_bulk_edit_or_replace_of_sop_instance_uids_follows_in_each_file() {
        let mut workspace = three_files();
        let command = workspace
            .apply(
                CommandKind::BulkEdit,
                vec![sop(0, "2.25.1"), sop(1, "2.25.2")],
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.description.title, "Set SOP Instance UID in 2 files");
        let lines = line_texts(&command);
        assert_eq!(lines.len(), 4);
        assert!(
            lines[0].starts_with("ct-1.dcm · SOP Instance UID: "),
            "{lines:?}"
        );
        assert!(lines[1].starts_with("ct-1.dcm · Media Storage SOP Instance UID: "));
        assert!(lines[2].starts_with("ct-2.dcm · SOP Instance UID: "));
        assert!(lines[3].starts_with("ct-2.dcm · Media Storage SOP Instance UID: "));
        assert_eq!(value(&workspace, 1, &media()), b"2.25.2");

        let command = workspace
            .apply(
                CommandKind::FindReplace,
                vec![sop(0, "2.25.3"), sop(1, "2.25.4")],
                Source::User,
            )
            .unwrap();
        assert_eq!(command.description.title, "Replace in 2 values");
        assert_eq!(command.changes.len(), 4);
    }

    // @req-8.6 @unit: a Transfer Syntax UID edit is one change.
    #[test]
    fn a_transfer_syntax_uid_edit_is_one_change() {
        let mut workspace = three_files();
        let path = ElementPath::top(0x0002_0010);
        let command = set(
            &mut workspace,
            vec![Edit::set_value(
                FileId(0),
                path.clone(),
                "1.2.840.10008.1.2",
            )],
            Source::User,
        );
        assert_eq!(command.changes.len(), 1);
        assert_eq!(command.changes[0].path(), &path);
        assert_eq!(command.description.title, "Set Transfer Syntax UID");
        let file = &workspace.get(FileId(0)).unwrap().file;
        let original = workspace.original(FileId(0)).unwrap();
        assert_eq!(file.transfer_syntax, original.transfer_syntax);
        assert_eq!(file.body, original.body);
    }

    #[test]
    fn a_refused_edit_part_way_leaves_the_workspace_unchanged() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        let refused = workspace.apply(
            CommandKind::SetValue,
            vec![
                name(0, "ONE"),
                name(1, "TWO"),
                Edit::set_value(FileId(2), ElementPath::top(0x7FE0_0010), "1.2"),
            ],
            Source::User,
        );
        assert_eq!(
            refused,
            Err(ApplyError::Edit {
                file: FileId(2),
                path: ElementPath::top(0x7FE0_0010),
                error: EditError::PixelData,
            })
        );
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending().is_empty());
        assert!(!workspace.can_undo());
        assert!(workspace.pending_files().is_empty());
        for id in 0..3 {
            assert!(workspace.original(FileId(id)).is_none());
        }
        // Elements that are not plain values in the file are refused too.
        for path in [ElementPath::top(0x0010_1000), ElementPath::top(0x0008_1140)] {
            let edit = Edit::set_value(FileId(0), path, "X");
            assert!(matches!(
                workspace.apply(CommandKind::SetValue, vec![edit], Source::User),
                Err(ApplyError::Edit { .. })
            ));
        }
        assert_eq!(files(&workspace), originals);
    }

    #[test]
    fn a_command_with_no_edits_or_a_file_not_open_is_refused() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        assert_eq!(
            workspace.apply(CommandKind::SetValue, Vec::new(), Source::User),
            Err(ApplyError::Empty)
        );
        assert_eq!(
            workspace.apply(
                CommandKind::SetValue,
                vec![name(0, "A"), name(9, "B")],
                Source::User
            ),
            Err(ApplyError::FileNotOpen(FileId(9)))
        );
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending().is_empty());
        assert_eq!(
            ApplyError::FileNotOpen(FileId(9)).to_string(),
            "file 9 is not open"
        );
    }

    #[test]
    fn a_refused_edit_after_an_earlier_command_keeps_that_command_and_its_copy() {
        let mut workspace = three_files();
        set(&mut workspace, vec![name(0, "FIRST")], Source::User);
        let before = files(&workspace);
        let refused = workspace.apply(
            CommandKind::SetValue,
            vec![
                name(0, "SECOND"),
                Edit::set_value(FileId(0), ElementPath::top(0x0010_1000), "X"),
            ],
            Source::User,
        );
        assert!(refused.is_err());
        assert_eq!(files(&workspace), before);
        assert_eq!(workspace.pending().len(), 1);
        assert!(workspace.original(FileId(0)).is_some());
    }

    // @req-4.3: clearing the history is the hook Save calls.
    #[test]
    fn clearing_the_history_keeps_the_files_as_they_are() {
        let mut workspace = three_files();
        set(&mut workspace, vec![name(0, "FIRST")], Source::User);
        set(&mut workspace, vec![name(1, "SECOND")], Source::User);
        workspace.undo().unwrap();
        let edited = files(&workspace);
        workspace.clear_history();
        assert!(workspace.pending().is_empty());
        assert!(!workspace.can_undo());
        assert!(!workspace.can_redo());
        assert!(workspace.pending_files().is_empty());
        assert!(workspace.original(FileId(0)).is_none());
        assert_eq!(files(&workspace), edited);
    }

    #[test]
    fn discard_puts_back_every_file_as_opened_and_empties_everything() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        set(
            &mut workspace,
            vec![name(0, "FIRST"), name(2, "PLAN")],
            Source::User,
        );
        set(&mut workspace, vec![name(1, "SECOND")], Source::Agent);
        set(&mut workspace, vec![name(0, "AGAIN")], Source::User);
        workspace.undo().unwrap();
        workspace.discard();
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending().is_empty());
        assert!(!workspace.can_undo());
        assert!(!workspace.can_redo());
        assert!(workspace.pending_files().is_empty());
        assert!(workspace.original(FileId(0)).is_none());
    }

    // Story 1046: closing files takes them and their changes out, and
    // leaves the other files' changes pending, in order.
    #[test]
    fn closing_files_keeps_the_other_files_changes_in_order() {
        let mut workspace = three_files();
        let plan_before = workspace.get(FileId(2)).unwrap().file.clone();
        set(&mut workspace, vec![name(0, "FIRST")], Source::User);
        set(&mut workspace, vec![name(2, "PLAN")], Source::User);
        set(&mut workspace, vec![name(1, "SECOND")], Source::User);
        set(&mut workspace, vec![name(2, "PLAN AGAIN")], Source::User);
        let revision = workspace.revision();
        assert_eq!(workspace.pending_in(&[FileId(0), FileId(1)]).len(), 2);

        workspace.close_files(&[FileId(0), FileId(1)]);

        let open: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        assert_eq!(open, [FileId(2)]);
        assert!(workspace.revision() > revision, "the revision rises");
        let titles: Vec<&str> = workspace
            .pending()
            .iter()
            .map(|command| command.description.title.as_str())
            .collect();
        assert_eq!(titles.len(), 2, "the plan's two edits stay: {titles:?}");
        assert_eq!(workspace.pending_files(), HashSet::from([FileId(2)]));
        assert!(workspace.original(FileId(0)).is_none());
        assert!(workspace.original(FileId(2)).is_some());
        assert!(workspace.pending_in(&[FileId(0), FileId(1)]).is_empty());
        // Undo still walks the plan's edits back, latest first.
        let path = ElementPath::top(PATIENTS_NAME);
        workspace.undo().unwrap();
        assert!(value(&workspace, 2, &path).starts_with(b"PLAN"));
        workspace.undo().unwrap();
        assert!(workspace.undo().is_none());
        assert_eq!(workspace.get(FileId(2)).unwrap().file, plan_before);
    }

    // Story 1046: a command over closed and open files keeps only its
    // changes to the open ones; one over closed files alone is dropped, from
    // the redo list too.
    #[test]
    fn closing_files_trims_a_command_that_spans_them_and_drops_one_left_empty() {
        let mut workspace = three_files();
        set(
            &mut workspace,
            vec![name(0, "BOTH"), name(2, "BOTH")],
            Source::User,
        );
        set(&mut workspace, vec![name(0, "ALONE")], Source::User);
        set(&mut workspace, vec![name(0, "UNDONE")], Source::User);
        workspace.undo().unwrap();
        assert!(workspace.can_redo());

        workspace.close_files(&[FileId(0)]);

        assert_eq!(workspace.pending().len(), 1);
        let files: Vec<FileId> = workspace.pending()[0].files().into_iter().collect();
        assert_eq!(files, [FileId(2)]);
        assert!(!workspace.can_redo(), "the redo of the closed file is gone");
        assert!(workspace.undo().is_some());
        assert!(workspace.pending().is_empty());
        // A file closed is not found again, and closing it twice does nothing.
        assert!(workspace.get(FileId(0)).is_none());
        workspace.close_files(&[FileId(0)]);
        assert_eq!(workspace.files().len(), 2);
    }

    // Story 1046: the deleted elements still marked are those of the files
    // left open, though the commands holding them moved up.
    #[test]
    fn closing_files_keeps_the_removals_of_the_files_left_open() {
        let mut workspace = three_files();
        let patient_id = ElementPath::top(PATIENT_ID);
        set(&mut workspace, vec![name(0, "FIRST")], Source::User);
        workspace
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(FileId(1), patient_id.clone())],
                Source::User,
            )
            .unwrap();
        assert_eq!(workspace.pending_removals(FileId(1)).len(), 1);

        workspace.close_files(&[FileId(0)]);

        assert_eq!(workspace.pending().len(), 1);
        let removals = workspace.pending_removals(FileId(1));
        assert_eq!(removals.len(), 1);
        assert_eq!(removals[0].0, patient_id);
        assert!(workspace.has_pending_under(FileId(1), &[]));
        assert!(workspace.pending_removals(FileId(0)).is_empty());
    }

    #[test]
    fn the_pending_index_follows_apply_undo_and_redo() {
        let mut workspace = three_files();
        let path = ElementPath::top(PATIENTS_NAME);
        set(&mut workspace, vec![name(0, "A")], Source::User);
        set(&mut workspace, vec![name(0, "B")], Source::User);
        assert!(workspace.is_pending(FileId(0), &path));
        workspace.undo().unwrap();
        // The first command still changes it.
        assert!(workspace.is_pending(FileId(0), &path));
        workspace.undo().unwrap();
        assert!(!workspace.is_pending(FileId(0), &path));
        assert!(workspace.pending_files().is_empty());
        workspace.redo().unwrap();
        assert!(workspace.is_pending(FileId(0), &path));
        assert!(!workspace.is_pending(FileId(1), &path));
        assert!(!workspace.is_pending(FileId(0), &ElementPath::top(PATIENT_ID)));
    }

    // SE-78: a pending edit anywhere in a beam's item, at any depth, marks
    // the beam; one elsewhere does not.
    #[test]
    fn pending_under_an_item_counts_every_depth_below_it() {
        // Two beams: the first with a control point holding a Gantry Angle,
        // the second with only its Beam Number.
        let mut workspace = workspace(vec![("plan.dcm", tree_file())]);
        let beam = |item| PathStep {
            sequence: 0x300A_00B0,
            item,
        };
        let point = PathStep {
            sequence: 0x300A_0111,
            item: 0,
        };
        assert!(!workspace.has_pending_under(FileId(0), &[beam(0)]));
        set(
            &mut workspace,
            vec![Edit::set_value(
                FileId(0),
                ElementPath::nested(vec![beam(0), point], 0x300A_011E),
                "10",
            )],
            Source::Agent,
        );
        assert!(workspace.has_pending_under(FileId(0), &[beam(0)]));
        assert!(workspace.has_pending_under(FileId(0), &[beam(0), point]));
        assert!(workspace.has_pending_under(FileId(0), &[]));
        assert!(!workspace.has_pending_under(FileId(0), &[beam(1)]));
        assert!(!workspace.has_pending_under(FileId(1), &[beam(0)]));
        workspace.undo().unwrap();
        assert!(!workspace.has_pending_under(FileId(0), &[beam(0)]));
        // A deletion inside the second beam counts too.
        delete(
            &mut workspace,
            vec![Edit::delete_element(
                FileId(0),
                ElementPath::nested(vec![beam(1)], 0x300A_00C0),
            )],
        );
        assert!(workspace.has_pending_under(FileId(0), &[beam(1)]));
        assert!(!workspace.has_pending_under(FileId(0), &[beam(0)]));
    }

    #[test]
    fn undo_gives_back_files_equal_to_the_originals_in_every_shape() {
        // Nested elements, an undefined-length sequence and odd values.
        let mut file = tree_file();
        file.body.elements.push(sq(
            0x0008_1115,
            vec![vec![text(0x0020_000E, b"UI", b"2.25.1")]],
        ));
        file.body
            .elements
            .insert(0, text(0x0008_0000, b"UL", &[0; 4]));
        let mut workspace = workspace(vec![("a.dcm", file.clone())]);
        let steps = vec![
            PathStep {
                sequence: 0x300A_00B0,
                item: 0,
            },
            PathStep {
                sequence: 0x300A_0111,
                item: 0,
            },
        ];
        set(
            &mut workspace,
            vec![
                Edit::set_value(FileId(0), ElementPath::nested(steps, 0x300A_011E), "9"),
                Edit::set_value(
                    FileId(0),
                    ElementPath::nested(
                        vec![PathStep {
                            sequence: 0x0008_1115,
                            item: 0,
                        }],
                        0x0020_000E,
                    ),
                    "2.25.12345",
                ),
                Edit::set_value(FileId(0), ElementPath::top(0x0008_0005), "ISO_IR 192"),
            ],
            Source::User,
        );
        assert_ne!(workspace.get(FileId(0)).unwrap().file, file);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(FileId(0)).unwrap().file, file);
    }

    const INSTITUTION: u32 = 0x0008_0080;

    fn delete(workspace: &mut Workspace, edits: Vec<Edit>) -> Command {
        workspace
            .apply(CommandKind::DeleteElement, edits, Source::User)
            .expect("the command applies")
            .clone()
    }

    // @req-4.1: an element can be deleted, as one pending change.
    #[test]
    fn a_deletion_is_a_pending_change_that_undoes_and_redoes() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        let path = ElementPath::top(INSTITUTION);
        let before = element_at(&workspace.get(FileId(0)).unwrap().file, &path)
            .unwrap()
            .clone();
        let shown = value_shown(
            &workspace.get(FileId(0)).unwrap().file,
            &path,
            workspace.private_dictionaries(),
        );
        let command = delete(
            &mut workspace,
            vec![Edit::delete_element(FileId(0), path.clone())],
        );
        assert_eq!(command.kind, CommandKind::DeleteElement);
        assert_eq!(command.description.title, "Delete Institution Name");
        assert_eq!(
            command.description.lines,
            [Line {
                text: format!("Institution Name: {shown} → {DELETED}"),
                overridden: false,
                name: "Institution Name".to_owned(),
                label: "Institution Name".to_owned(),
                old: shown.clone(),
                new: DELETED.to_owned(),
            }]
        );
        let [Change::RemoveElement { element, .. }] = command.changes.as_slice() else {
            panic!("one removal: {:?}", command.changes);
        };
        assert_eq!(*element, before);
        assert!(!command.changes[0].overridden());
        assert!(element_at(&workspace.get(FileId(0)).unwrap().file, &path).is_none());
        assert!(workspace.is_pending(FileId(0), &path));
        assert_eq!(workspace.pending_files(), HashSet::from([FileId(0)]));
        assert_eq!(
            workspace.pending_removals(FileId(0)),
            [(path.clone(), before)]
        );
        assert!(workspace.pending_removals(FileId(1)).is_empty());

        workspace.undo().unwrap();
        assert_eq!(files(&workspace), originals);
        assert!(!workspace.is_pending(FileId(0), &path));
        assert!(workspace.pending_removals(FileId(0)).is_empty());
        workspace.redo().unwrap();
        assert!(element_at(&workspace.get(FileId(0)).unwrap().file, &path).is_none());
        assert_eq!(workspace.pending_removals(FileId(0)).len(), 1);
        workspace.discard();
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending_removals(FileId(0)).is_empty());
    }

    #[test]
    fn deleting_several_elements_is_one_entry() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        let command = delete(
            &mut workspace,
            vec![
                Edit::delete_element(FileId(0), ElementPath::top(INSTITUTION)),
                Edit::delete_element(FileId(1), ElementPath::top(INSTITUTION)),
            ],
        );
        assert_eq!(command.description.title, "Delete 2 elements");
        assert!(
            command.description.lines[0]
                .text
                .starts_with("ct-1.dcm · Institution Name: ")
        );
        assert_eq!(workspace.pending().len(), 1);
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), originals);
    }

    #[test]
    fn a_sequence_can_be_deleted_and_put_back_whole() {
        let mut workspace = workspace(vec![("rtplan.dcm", corpus_file("good/rtplan.dcm"))]);
        let originals = files(&workspace);
        let beams = ElementPath::top(0x300A_00B0);
        let command = delete(
            &mut workspace,
            vec![Edit::delete_element(FileId(0), beams.clone())],
        );
        assert_eq!(command.description.title, "Delete Beam Sequence");
        assert!(command.description.lines[0].text.ends_with(" → (deleted)"));
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), originals);
    }

    #[test]
    fn a_refused_deletion_part_way_puts_back_what_was_removed() {
        let mut workspace = three_files();
        let originals = files(&workspace);
        let refused = workspace.apply(
            CommandKind::DeleteElement,
            vec![
                Edit::delete_element(FileId(0), ElementPath::top(INSTITUTION)),
                Edit::delete_element(FileId(1), ElementPath::top(0x0002_0010)),
            ],
            Source::User,
        );
        assert_eq!(
            refused,
            Err(ApplyError::Edit {
                file: FileId(1),
                path: ElementPath::top(0x0002_0010),
                error: EditError::TransferSyntax,
            })
        );
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending().is_empty());
        // An element that is not there is refused too: in a file loaded
        // header-first, it may come after Pixel Data.
        let missing = Edit::delete_element(FileId(0), ElementPath::top(0x0010_1000));
        assert!(matches!(
            workspace.apply(CommandKind::DeleteElement, vec![missing], Source::User),
            Err(ApplyError::Edit {
                error: EditError::NotLoaded,
                ..
            })
        ));
        assert_eq!(files(&workspace), originals);
    }

    // @req-8.4: the override is recorded on the change, and is the latest
    // pending change's.
    #[test]
    fn is_overridden_follows_the_latest_pending_change() {
        let mut workspace = three_files();
        let path = ElementPath::top(PATIENTS_NAME);
        assert!(!workspace.is_overridden(FileId(0), &path));
        set(
            &mut workspace,
            vec![Edit::SetValue {
                file: FileId(0),
                path: path.clone(),
                value: b"X".to_vec(),
                overridden: true,
            }],
            Source::User,
        );
        assert!(workspace.is_overridden(FileId(0), &path));
        assert!(!workspace.is_overridden(FileId(1), &path));
        set(&mut workspace, vec![name(0, "VALID")], Source::User);
        assert!(!workspace.is_overridden(FileId(0), &path));
        workspace.undo().unwrap();
        assert!(workspace.is_overridden(FileId(0), &path));
        workspace.undo().unwrap();
        assert!(!workspace.is_overridden(FileId(0), &path));
    }

    /// (0008,0005) as the switch to UTF-8 adds it.
    fn charset_element() -> Element {
        text(0x0008_0005, b"CS", b"ISO_IR 192")
    }

    // @req-8.5: an added element is a pending change that undoes and redoes
    // exactly, group length and all.
    #[test]
    fn an_added_element_goes_in_tag_order_and_undoes_and_redoes_exactly() {
        let mut file = tree_file();
        file.body.elements.remove(0);
        // A group length, which grows with the added element.
        file.body
            .elements
            .insert(0, text(0x0008_0000, b"UL", &[0; 4]));
        let mut workspace = workspace(vec![("a.dcm", file.clone())]);
        let path = ElementPath::top(0x0008_0005);
        let command = workspace
            .apply(
                CommandKind::SwitchToUtf8,
                vec![Edit::InsertElement {
                    file: FileId(0),
                    path: path.clone(),
                    element: charset_element(),
                }],
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.description.title, SWITCH_TO_UTF8_TITLE);
        assert_eq!(
            command.description.lines,
            [Line {
                text: "Specific Character Set: (absent) → ISO_IR 192".to_owned(),
                overridden: false,
                name: "Specific Character Set".to_owned(),
                label: "Specific Character Set".to_owned(),
                old: crate::diff::ABSENT.to_owned(),
                new: "ISO_IR 192".to_owned(),
            }]
        );
        assert!(matches!(
            command.changes.as_slice(),
            [Change::InsertElement { index: 1, .. }]
        ));
        let edited = workspace.get(FileId(0)).unwrap().file.clone();
        assert_eq!(edited.body.elements[1], charset_element());
        // (0008,0005) is 8 bytes of header and 10 of value.
        assert_eq!(
            edited.body.elements[0].value,
            Value::Bytes(18u32.to_le_bytes().to_vec())
        );
        assert!(workspace.is_pending(FileId(0), &path));

        workspace.undo().unwrap();
        assert_eq!(workspace.get(FileId(0)).unwrap().file, file);
        assert!(!workspace.is_pending(FileId(0), &path));
        workspace.redo().unwrap();
        assert_eq!(workspace.get(FileId(0)).unwrap().file, edited);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(FileId(0)).unwrap().file, file);
    }

    #[test]
    fn an_element_already_there_is_not_added_and_nothing_changes() {
        let mut workspace = workspace(vec![("a.dcm", tree_file())]);
        let before = files(&workspace);
        let refused = workspace.apply(
            CommandKind::SwitchToUtf8,
            vec![
                Edit::set_value(FileId(0), ElementPath::top(PATIENTS_NAME), "X^Y"),
                Edit::InsertElement {
                    file: FileId(0),
                    path: ElementPath::top(0x0008_0005),
                    element: charset_element(),
                },
            ],
            Source::User,
        );
        assert_eq!(
            refused,
            Err(ApplyError::AlreadyPresent {
                file: FileId(0),
                path: ElementPath::top(0x0008_0005),
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "(0008,0005) is already there"
        );
        assert_eq!(files(&workspace), before);
        assert!(workspace.pending().is_empty());
        assert!(workspace.original(FileId(0)).is_none());
    }

    // @req-8.5: each line's new value reads in the character set the command
    // leaves, even when the value changed before (0008,0005) did.
    #[test]
    fn new_values_are_read_once_every_edit_of_the_command_is_made() {
        let mut file = tree_file();
        file.body
            .elements
            .insert(1, text(0x0008_0080, b"LO", b"Z\xfcrich "));
        let mut workspace = workspace(vec![("a.dcm", file.clone())]);
        let command = workspace
            .apply(
                CommandKind::SwitchToUtf8,
                vec![
                    Edit::set_value(
                        FileId(0),
                        ElementPath::top(0x0008_0080),
                        "Zürich".as_bytes(),
                    ),
                    Edit::set_value(FileId(0), ElementPath::top(0x0008_0005), "ISO_IR 192"),
                ],
                Source::User,
            )
            .unwrap()
            .clone();
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "Institution Name: Zürich → Zürich",
                "Specific Character Set: ISO_IR 100 → ISO_IR 192"
            ]
        );
        assert_eq!(workspace.pending().len(), 1);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(FileId(0)).unwrap().file, file);
    }

    fn beam_sequence() -> ElementPath {
        ElementPath::top(0x300A_00B0)
    }

    // @req-4.2 @req-4.3: each item change undoes and redoes to equal files,
    // and is one line.
    #[test]
    fn item_changes_undo_and_redo_exactly_each_on_one_line() {
        let file = corpus_file("good/rtplan.dcm");
        let mut workspace = workspace(vec![("rtplan.dcm", file.clone())]);
        let beam = match &element_at(&file, &beam_sequence()).unwrap().value {
            Value::Sequence(sequence) => sequence.items[0].clone(),
            other => panic!("not a sequence: {other:?}"),
        };
        let command = workspace
            .apply(
                CommandKind::Paste,
                vec![
                    Edit::InsertItem {
                        file: FileId(0),
                        sequence: beam_sequence(),
                        index: 2,
                        item: beam.clone(),
                    },
                    Edit::MoveItem {
                        file: FileId(0),
                        sequence: beam_sequence(),
                        from: 2,
                        to: 0,
                    },
                    Edit::RemoveItem {
                        file: FileId(0),
                        sequence: beam_sequence(),
                        index: 1,
                    },
                ],
                Source::User,
            )
            .unwrap()
            .clone();
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "Beam Sequence: (absent) → item 3",
                "Beam Sequence: item 3 → item 1",
                "Beam Sequence: item 2 → (deleted)",
            ]
        );
        let parts: Vec<(&str, &str, &str)> = command
            .description
            .lines
            .iter()
            .map(|line| (line.name.as_str(), line.old.as_str(), line.new.as_str()))
            .collect();
        assert_eq!(
            parts,
            [
                ("Beam Sequence", "(absent)", "item 3"),
                ("Beam Sequence", "item 3", "item 1"),
                ("Beam Sequence", "item 2", "(deleted)"),
            ]
        );
        assert!(matches!(
            &command.changes[2],
            Change::RemoveItem { index: 1, item, .. } if *item == beam
        ));
        assert!(command.changes.iter().all(|change| !change.overridden()));
        assert!(workspace.is_pending(FileId(0), &beam_sequence()));
        let edited = files(&workspace);
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), std::slice::from_ref(&file));
        assert!(!workspace.is_pending(FileId(0), &beam_sequence()));
        workspace.redo().unwrap();
        assert_eq!(files(&workspace), edited);
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), [file]);
    }

    // The pending, overridden and deleted marks follow their element when
    // an earlier item is removed, added or moved, and go with the item
    // they were in.
    #[test]
    fn pending_marks_follow_their_item_when_items_change() {
        let mut workspace = workspace(vec![("a.dcm", tree_file())]);
        let id = FileId(0);
        // Beam Number, and the Control Point Sequence, in item `item` of
        // the Beam Sequence.
        let in_item = |item: usize, tag: u32| {
            ElementPath::nested(
                vec![PathStep {
                    sequence: 0x300A_00B0,
                    item,
                }],
                tag,
            )
        };
        let number = |item| in_item(item, 0x300A_00C0);
        let points = |item| in_item(item, 0x300A_0111);
        let removed = |workspace: &Workspace| -> Vec<ElementPath> {
            workspace
                .pending_removals(id)
                .into_iter()
                .map(|(path, _)| path)
                .collect()
        };

        // Beam Number in item 2 set against a warning; the Control Point
        // Sequence of item 1 deleted.
        set(
            &mut workspace,
            vec![Edit::SetValue {
                file: id,
                path: number(1),
                value: b"3 ".to_vec(),
                overridden: true,
            }],
            Source::User,
        );
        set(
            &mut workspace,
            vec![Edit::DeleteElement {
                file: id,
                path: points(0),
            }],
            Source::User,
        );
        assert!(workspace.is_overridden(id, &number(1)));
        assert_eq!(removed(&workspace), [points(0)]);

        // A new item before both: each mark moves down one.
        set(
            &mut workspace,
            vec![Edit::InsertItem {
                file: id,
                sequence: beam_sequence(),
                index: 0,
                item: crate::items::empty_item(),
            }],
            Source::User,
        );
        assert!(workspace.is_pending(id, &number(2)));
        assert!(workspace.is_overridden(id, &number(2)));
        assert!(!workspace.is_pending(id, &number(1)));
        assert_eq!(removed(&workspace), [points(1)]);

        // The new item moved to the end: each moves back up one.
        set(
            &mut workspace,
            vec![Edit::MoveItem {
                file: id,
                sequence: beam_sequence(),
                from: 0,
                to: 2,
            }],
            Source::User,
        );
        assert!(workspace.is_pending(id, &number(1)));
        assert!(workspace.is_overridden(id, &number(1)));
        assert_eq!(removed(&workspace), [points(0)]);

        // The first item removed: its deleted element goes with it, and
        // the edit of the next item is now item 1's.
        set(
            &mut workspace,
            vec![Edit::RemoveItem {
                file: id,
                sequence: beam_sequence(),
                index: 0,
            }],
            Source::User,
        );
        assert!(workspace.is_pending(id, &number(0)));
        assert!(workspace.is_overridden(id, &number(0)));
        assert!(!workspace.is_pending(id, &number(1)));
        assert!(removed(&workspace).is_empty());
        assert!(workspace.is_pending(id, &beam_sequence()));

        // Undo puts each mark back where it was.
        workspace.undo().unwrap();
        assert!(workspace.is_overridden(id, &number(1)));
        assert!(!workspace.is_pending(id, &number(0)));
        assert_eq!(removed(&workspace), [points(0)]);
        workspace.undo().unwrap();
        workspace.undo().unwrap();
        assert!(workspace.is_overridden(id, &number(1)));
        assert_eq!(removed(&workspace), [points(0)]);
        workspace.redo().unwrap();
        assert!(workspace.is_overridden(id, &number(2)));
        while workspace.undo().is_some() {}
        assert!(!workspace.is_pending(id, &number(1)));
        assert!(workspace.pending_files().is_empty());
        assert!(removed(&workspace).is_empty());
    }

    // A command with thousands of value changes in one file, as Find and
    // Replace can make, marks and undoes each change where it is: marking
    // touches only the changed paths, and undo takes off only that
    // command's marks, leaving an earlier command's as they were.
    #[test]
    fn a_command_with_thousands_of_changes_marks_and_undoes_them() {
        const ITEMS: usize = 5_000;
        let mut file = tree_file();
        file.body
            .elements
            .retain(|element| element.tag != 0x300A_00B0);
        file.body.elements.push(sq(
            0x300A_00B0,
            (0..ITEMS)
                .map(|item| {
                    vec![
                        text(0x0008_0016, b"UI", b"1.2 "),
                        text(0x300A_00C0, b"IS", format!("{item:<2}").as_bytes()),
                    ]
                })
                .collect(),
        ));
        let mut workspace = workspace(vec![("a.dcm", file)]);
        let id = FileId(0);
        let in_item = |item: usize, tag: u32| {
            ElementPath::nested(
                vec![PathStep {
                    sequence: 0x300A_00B0,
                    item,
                }],
                tag,
            )
        };
        let number = |item| in_item(item, 0x300A_00C0);
        let class = |item| in_item(item, 0x0008_0016);

        set(
            &mut workspace,
            vec![Edit::SetValue {
                file: id,
                path: number(7),
                value: b"X ".to_vec(),
                overridden: true,
            }],
            Source::User,
        );
        // Every Beam Number set, every other one against a warning, and
        // one element deleted.
        let mut edits: Vec<Edit> = (0..ITEMS)
            .map(|item| Edit::SetValue {
                file: id,
                path: number(item),
                value: b"9 ".to_vec(),
                overridden: item % 2 == 1,
            })
            .collect();
        edits.push(Edit::delete_element(id, class(3)));
        set(&mut workspace, edits, Source::User);
        for item in 0..ITEMS {
            assert!(workspace.is_pending(id, &number(item)));
            assert_eq!(workspace.is_overridden(id, &number(item)), item % 2 == 1);
        }
        assert_eq!(workspace.pending_removals(id).len(), 1);

        // Undo leaves the first command's mark, overridden again.
        workspace.undo().unwrap();
        assert!(workspace.is_overridden(id, &number(7)));
        assert!(!workspace.is_pending(id, &number(6)));
        assert!(!workspace.is_pending(id, &number(ITEMS - 1)));
        assert!(workspace.pending_removals(id).is_empty());
        assert_eq!(workspace.pending_files(), HashSet::from([id]));

        workspace.redo().unwrap();
        assert!(!workspace.is_overridden(id, &number(6)));
        assert!(workspace.is_overridden(id, &number(ITEMS - 1)));
        assert_eq!(workspace.pending_removals(id).len(), 1);
        workspace.undo().unwrap();
        workspace.undo().unwrap();
        assert!(!workspace.is_pending(id, &number(7)));
        assert!(workspace.pending_files().is_empty());
    }

    #[test]
    fn a_refused_item_edit_part_way_rolls_back() {
        let mut workspace = workspace(vec![("rtplan.dcm", corpus_file("good/rtplan.dcm"))]);
        let originals = files(&workspace);
        let refused = workspace.apply(
            CommandKind::ItemMove,
            vec![
                Edit::MoveItem {
                    file: FileId(0),
                    sequence: beam_sequence(),
                    from: 0,
                    to: 1,
                },
                Edit::RemoveItem {
                    file: FileId(0),
                    sequence: beam_sequence(),
                    index: 9,
                },
            ],
            Source::User,
        );
        assert_eq!(
            refused,
            Err(ApplyError::Edit {
                file: FileId(0),
                path: beam_sequence(),
                error: EditError::NotFound,
            })
        );
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending().is_empty());
        assert!(workspace.original(FileId(0)).is_none());
        // Into an element that is not a sequence.
        let refused = workspace.apply(
            CommandKind::ItemAdd,
            vec![Edit::InsertItem {
                file: FileId(0),
                sequence: ElementPath::top(PATIENTS_NAME),
                index: 0,
                item: crate::items::empty_item(),
            }],
            Source::User,
        );
        assert!(matches!(
            refused,
            Err(ApplyError::Edit {
                error: EditError::NotAValue,
                ..
            })
        ));
        assert_eq!(files(&workspace), originals);
    }

    // AC9 at unit level: commands change only the workspace's own copies.
    #[test]
    fn commands_change_only_the_workspace_model() {
        let opened = corpus_file("good/ct-1.dcm");
        let mut workspace = workspace(vec![("ct-1.dcm", opened.clone())]);
        set(&mut workspace, vec![name(0, "CHANGED")], Source::User);
        workspace.undo().unwrap();
        workspace.redo().unwrap();
        workspace.discard();
        assert_eq!(workspace.get(FileId(0)).unwrap().file, opened);
    }

    /// The structure set, the plan on it and a CT slice of the corpus.
    fn rt_files() -> Workspace {
        workspace(vec![
            ("rtstruct.dcm", corpus_file("good/rtstruct.dcm")),
            ("rtplan.dcm", corpus_file("good/rtplan.dcm")),
            ("ct-1.dcm", corpus_file("good/ct-1.dcm")),
        ])
    }

    /// The plan's Referenced SOP Instance UID of its structure set.
    fn plan_reference() -> ElementPath {
        ElementPath::nested(
            vec![PathStep {
                sequence: 0x300C_0060,
                item: 0,
            }],
            0x0008_1155,
        )
    }

    const NEW_SOP: &str = "2.25.5555";
    /// [`NEW_SOP`] as stored: padded to even length with a NUL.
    const NEW_SOP_STORED: &[u8] = b"2.25.5555\0";

    // @req-6.4 @unit: with the option off, the UID edit is staged alone.
    #[test]
    fn follow_uid_without_references_stages_the_edit_alone() {
        let mut workspace = rt_files();
        let reference = value(&workspace, 1, &plan_reference());
        let command = workspace
            .follow_uid(
                FileId(0),
                TargetKind::SopInstance,
                NEW_SOP.into(),
                false,
                false,
                true,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SetValue);
        assert_eq!(command.files(), BTreeSet::from([FileId(0)]));
        // The edit and its (0002,0003) follow.
        assert_eq!(command.changes.len(), 2);
        assert_eq!(value(&workspace, 1, &plan_reference()), reference);
        assert_eq!(workspace.pending().len(), 1);
    }

    // @req-6.4 @req-6.5 @unit: with the option on, the edit, its (0002,0003)
    // follow and every reference update are one command, undone and redone
    // together.
    #[test]
    fn follow_uid_with_references_is_one_command_that_undoes_together() {
        let mut workspace = rt_files();
        let originals = files(&workspace);
        let old = value(&workspace, 0, &ElementPath::top(SOP_INSTANCE_UID));
        assert_eq!(value(&workspace, 1, &plan_reference()), old);
        let command = workspace
            .follow_uid(
                FileId(0),
                TargetKind::SopInstance,
                NEW_SOP.into(),
                false,
                true,
                true,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::FollowUid);
        let paths: Vec<(FileId, ElementPath)> = command
            .changes
            .iter()
            .map(|c| (c.file(), c.path().clone()))
            .collect();
        assert_eq!(
            paths[..3],
            [
                (FileId(0), ElementPath::top(SOP_INSTANCE_UID)),
                (FileId(0), media()),
                (FileId(1), plan_reference()),
            ]
        );
        // Only references follow: nothing in the CT, nothing else in the
        // structure set.
        assert!(paths[2..].iter().all(|(file, _)| *file == FileId(1)));
        assert_eq!(value(&workspace, 1, &plan_reference()), NEW_SOP_STORED);
        assert_eq!(value(&workspace, 0, &media()), NEW_SOP_STORED);
        let references = paths.len() - 2;
        assert_eq!(
            command.description.title,
            format!(
                "Set SOP Instance UID and update {} in 1 file",
                count_text(references, "reference", "references")
            )
        );
        let lines = line_texts(&command);
        assert!(lines[1].starts_with("rtstruct.dcm · Media Storage SOP Instance UID: "));
        assert!(lines[2].starts_with("rtplan.dcm · Referenced SOP Instance UID ["));
        assert_eq!(workspace.pending().len(), 1);

        workspace.undo().unwrap();
        assert_eq!(files(&workspace), originals);
        assert!(workspace.pending().is_empty());
        workspace.redo().unwrap();
        assert_eq!(value(&workspace, 1, &plan_reference()), NEW_SOP_STORED);
        assert_eq!(value(&workspace, 0, &media()), NEW_SOP_STORED);
        assert_eq!(workspace.pending(), [command]);
    }

    // @req-6.4 @req-6.5 @unit: a file without (0002,0003) gets none, and
    // with nothing to follow the edit is staged alone.
    #[test]
    fn follow_uid_adds_no_media_storage_uid_and_stages_alone_with_no_references() {
        let mut set = corpus_file("good/rtstruct.dcm");
        set.remove_element(&media()).unwrap();
        let mut workspace = workspace(vec![
            ("rtstruct.dcm", set),
            ("rtplan.dcm", corpus_file("good/rtplan.dcm")),
        ]);
        let command = workspace
            .follow_uid(
                FileId(0),
                TargetKind::SopInstance,
                NEW_SOP.into(),
                false,
                true,
                true,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::FollowUid);
        assert!(command.changes.iter().all(|c| c.path() != &media()));
        assert!(
            workspace
                .get(FileId(0))
                .unwrap()
                .file
                .meta
                .get(MEDIA_STORAGE_SOP_INSTANCE_UID)
                .is_none()
        );

        // Nothing loaded references the CT slice: the edit is staged alone,
        // with its override.
        let mut workspace = workspace_with_ct_only();
        let command = workspace
            .follow_uid(
                FileId(0),
                TargetKind::SopInstance,
                NEW_SOP.into(),
                true,
                true,
                true,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SetValue);
        assert!(command.changes[0].overridden());
    }

    // @req-6.4 @req-6.5 @unit: a Frame of Reference UID edited in one CT
    // slice, with references followed: ticked, the other slice takes the
    // new UID in the same command and the structure set's references
    // follow; unticked, the edit is staged alone and nothing else changes.
    #[test]
    fn follow_uid_of_a_shared_frame_shares_it_or_stages_the_edit_alone() {
        const FRAME: u32 = 0x0020_0052;
        let (ct1, ct2) = (2, 3);
        let mut workspace = two_slices();
        let old = value(&workspace, ct1, &ElementPath::top(FRAME));
        assert_eq!(value(&workspace, ct2, &ElementPath::top(FRAME)), old);
        let command = workspace
            .follow_uid(
                FileId(ct1),
                TargetKind::FrameOfReference,
                NEW_SOP.into(),
                false,
                true,
                true,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::FollowUid);
        assert!(command.files().contains(&FileId(ct2)));
        assert!(command.files().contains(&FileId(0)), "the structure set");
        assert_eq!(
            value(&workspace, ct2, &ElementPath::top(FRAME)),
            NEW_SOP_STORED
        );
        workspace.undo().unwrap();
        assert_eq!(value(&workspace, ct2, &ElementPath::top(FRAME)), old);

        let mut workspace = two_slices();
        let originals = files(&workspace);
        let command = workspace
            .follow_uid(
                FileId(ct1),
                TargetKind::FrameOfReference,
                NEW_SOP.into(),
                false,
                true,
                false,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SetValue);
        assert_eq!(command.files(), BTreeSet::from([FileId(ct1)]));
        let now = files(&workspace);
        for (index, (now, was)) in now.iter().zip(&originals).enumerate() {
            if index as u64 != ct1 {
                assert_eq!(now, was, "file {index} changed");
            }
        }
    }

    // A ticked share box takes effect with no reference to the old UID:
    // with two CT slices of one series and nothing loaded that references
    // it, both slices get the new Series Instance UID in one command, and
    // one undo puts both back.
    #[test]
    fn sharing_a_series_uid_with_no_references_gives_every_slice_the_new_uid() {
        const SERIES: u32 = 0x0020_000E;
        let mut workspace = workspace(vec![
            ("ct-1.dcm", corpus_file("good/ct-1.dcm")),
            ("ct-2.dcm", corpus_file("good/ct-2.dcm")),
        ]);
        let old = value(&workspace, 0, &ElementPath::top(SERIES));
        assert_eq!(value(&workspace, 1, &ElementPath::top(SERIES)), old);
        let old_text = String::from_utf8_lossy(&old);
        let old_text = old_text.trim_end_matches(['\0', ' ']);
        let scan = scan_references(&workspace, TargetKind::Series, old_text, Some(FileId(0)));
        assert_eq!(scan.references(), 0, "nothing references the series");
        let command = workspace
            .follow_uid(
                FileId(0),
                TargetKind::Series,
                NEW_SOP.into(),
                false,
                false,
                true,
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::FollowUid);
        assert_eq!(command.files(), BTreeSet::from([FileId(0), FileId(1)]));
        for file in [0, 1] {
            assert_eq!(
                value(&workspace, file, &ElementPath::top(SERIES)),
                NEW_SOP_STORED
            );
        }
        workspace.undo().unwrap();
        for file in [0, 1] {
            assert_eq!(value(&workspace, file, &ElementPath::top(SERIES)), old);
        }
    }

    /// [`rt_files`] and a second CT slice on the same frame: file 3.
    fn two_slices() -> Workspace {
        workspace(vec![
            ("rtstruct.dcm", corpus_file("good/rtstruct.dcm")),
            ("rtplan.dcm", corpus_file("good/rtplan.dcm")),
            ("ct-1.dcm", corpus_file("good/ct-1.dcm")),
            ("ct-2.dcm", corpus_file("good/ct-2.dcm")),
        ])
    }

    fn workspace_with_ct_only() -> Workspace {
        workspace(vec![("ct-1.dcm", corpus_file("good/ct-1.dcm"))])
    }
}
