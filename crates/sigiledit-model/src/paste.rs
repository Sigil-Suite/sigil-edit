// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copy and paste (requirements 4.2 and 4.7) of an element, a whole
//! sequence or an item, within a file and between open files, at any depth,
//! with the cross-patient warning (2.5).
//!
//! - [`Workspace::copy`] takes a deep copy of the selected row into a
//!   [`Clipboard`], the app's own: nothing goes to the system clipboard,
//!   and later edits to the source do not change it. It keeps the patient
//!   the content came from as it was when copied.
//! - [`Workspace::paste_plan`] works out what pasting it at the selected
//!   row would do, and checks it all first, changing nothing. An element
//!   or sequence goes where an added element goes
//!   ([`Workspace::add_target`]), in tag order; an item goes into a
//!   sequence with the same tag, after the selected item or at the end.
//!   A paste the target cannot take is a [`PasteRefused`], with its reason.
//!   A paste between files not known to be one patient carries a
//!   [`CrossPatient`] warning naming both.
//! - [`Workspace::paste`] applies a plan as one [`CommandKind::Paste`]
//!   command.
//!
//! Pasted content is identical to what was copied (4.1): values and VRs
//! byte for byte, no UID or reference changed, here or elsewhere. Two
//! things follow the target's encoding and nothing else: between an
//! explicit-VR and an implicit-VR file, the headers take the target's form
//! and the defined lengths inside the content the new header sizes; and a
//! private element moves into its Private Creator's block in the target,
//! reserving one when the creator has none there, as adding a private
//! element does. Text the target's character set would read otherwise is
//! refused, never converted. Nothing is written to disk.

use std::fmt;

use sigiledit_dicom::{
    ByteOrder, DataSet, DicomFile, EditError, Element, Item, Value, rewrite_header_forms,
    rewrite_item_header_forms,
};
use sigiledit_standard::SpecificCharacterSet;

use crate::adding::NotAddable;
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::items::ItemError;
use crate::private_block::{PrivateSlotError, creator_block};
use crate::tags::path::{Level, NodePath, Part};
use crate::tags::rows::{naming, tag_text};
use crate::tags::value::is_pixel_tag;
use crate::text::{charset_of, person_name};
use crate::tree::PatientKey;
use crate::tree::labels::{NO_PATIENT_ID_LABEL, patient_label, patient_right};
use crate::validate::{CHARSET_VRS, charset_label};
use crate::workspace::{FileId, Workspace};

/// (0008,0005) Specific Character Set.
const SPECIFIC_CHARACTER_SET: u32 = 0x0008_0005;
/// (0010,0010) Patient's Name.
const PATIENTS_NAME: u32 = 0x0010_0010;

/// What was copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Copied {
    /// One element, a whole sequence included.
    Element(Element),
    /// One item of the sequence with tag `sequence`.
    Item {
        /// The tag of the sequence it was copied from.
        sequence: u32,
        /// The item.
        item: Item,
    },
}

/// The app's own clipboard: a deep copy of what was copied, and where it
/// came from, as it was when copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clipboard {
    /// The content, each element's offset set to 0.
    pub content: Copied,
    /// The file it was copied from.
    pub source: FileId,
    /// The patient of that file when it was copied.
    pub patient: PatientKey,
    /// Patient's Name of that file when it was copied; empty when it has
    /// none.
    pub patient_name: String,
    /// The character set governing the place it was copied from.
    pub charset: SpecificCharacterSet,
    /// Whether that file's transfer syntax has explicit VRs.
    pub explicit_vr: bool,
    /// That file's byte order.
    pub byte_order: ByteOrder,
    /// The element's name, or for an item its sequence's name: for
    /// messages.
    pub label: String,
}

impl Clipboard {
    /// Whether an item was copied, which pastes only into a sequence.
    pub fn is_item(&self) -> bool {
        matches!(self.content, Copied::Item { .. })
    }
}

/// Why a row cannot be copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotCopyable {
    /// The file is not open, or the row is not in it.
    NotFound,
    /// The row is in the File Meta Information, which belongs to its file.
    Meta,
    /// The row is the top-level Pixel Data.
    PixelData,
    /// The row is a group length (gggg,0000), which belongs to its group.
    GroupLength,
    /// The content holds a value not loaded.
    NotLoaded,
}

impl fmt::Display for NotCopyable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotCopyable::NotFound => "The row is not in the file",
            NotCopyable::Meta => "File Meta Information elements can't be copied",
            NotCopyable::PixelData => "Pixel Data can't be copied",
            NotCopyable::GroupLength => "A group length can't be copied",
            NotCopyable::NotLoaded => "The row holds data that is not loaded",
        })
    }
}

impl std::error::Error for NotCopyable {}

/// The warning a paste between files not known to be one patient needs
/// before it is applied (2.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossPatient {
    /// The patient the content was copied from: *‹name› (‹Patient ID›)*, or
    /// *‹name› (no Patient ID)*.
    pub from: String,
    /// The patient of the file it is pasted into, named the same way.
    pub into: String,
}

/// Where a paste puts its content, for the tag tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PastePlace {
    /// An element, in tag order in the data set of `item`, or the top level
    /// when `None`.
    Element {
        /// The item, as the tag tree names it.
        item: Option<NodePath>,
    },
    /// An item, at `index` of the sequence at `sequence`.
    Item {
        /// The sequence, as the tag tree names it.
        sequence: NodePath,
        /// Where the item goes among its items.
        index: usize,
    },
}

/// What a paste would do, checked: the edits of its one command, where its
/// content goes, and the cross-patient warning, if it needs one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastePlan {
    /// The file pasted into.
    pub file: FileId,
    /// The row selected when it was planned.
    pub selected: Option<NodePath>,
    /// The edits: the content, and before a private element, its creator's
    /// reservation when the target has none.
    pub edits: Vec<Edit>,
    /// Where the content goes.
    pub place: PastePlace,
    /// Set when the files are not known to be one patient: the paste is
    /// shown with the warning first, and applied only when confirmed.
    pub cross_patient: Option<CrossPatient>,
}

/// Why a paste was refused. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteRefused {
    /// The place cannot be changed: the file is not open or the row is not
    /// in it, the file is deflated, the item cannot be addressed, or it is
    /// in a sequence stored as UN.
    NotAddable(NotAddable),
    /// An item was copied, and the selection is neither a sequence nor an
    /// item.
    NotASequence,
    /// An element with the tag is already there.
    AlreadyPresent {
        /// The tag.
        tag: u32,
        /// The element's name.
        label: String,
    },
    /// The element cannot go there: Pixel Data or a File Meta Information
    /// element at the top level.
    NotHere(u32),
    /// An item copied from one sequence, and a sequence with another tag
    /// selected.
    WrongSequence {
        /// The name of the sequence it was copied from.
        copied: String,
        /// The name of the selected sequence.
        target: String,
    },
    /// The target's character set would not store a copied text value as
    /// it is.
    Charset {
        /// The element.
        label: String,
        /// The target's character set, as the value editor names it.
        charset: String,
    },
    /// The files have different byte orders: the values would have to
    /// change.
    ByteOrder,
    /// The copied content does not fit the target's encoding: a length too
    /// long for a header the target writes.
    Encoding(EditError),
    /// The private element's creator has no block there and no block is
    /// free, or it cannot be stored.
    Private {
        /// The creator.
        creator: String,
        /// Why.
        error: PrivateSlotError,
    },
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for PasteRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PasteRefused::NotAddable(why) => write!(f, "{why}."),
            PasteRefused::NotASequence => f.write_str(
                "An item can only be pasted into a sequence: select the sequence or one of its \
                 items.",
            ),
            PasteRefused::AlreadyPresent { tag, label } => {
                write!(f, "{} {label} is already present here.", tag_text(*tag))
            }
            PasteRefused::NotHere(tag) => write!(f, "{} can't be pasted here.", tag_text(*tag)),
            PasteRefused::WrongSequence { copied, target } => write!(
                f,
                "An item of {copied} can only be pasted into a {copied}, not into a {target}."
            ),
            PasteRefused::Charset { label, charset } => write!(
                f,
                "{label} can't be stored as it is in this file's character set, {charset}."
            ),
            PasteRefused::ByteOrder => {
                f.write_str("The files have different byte orders, so the values would change.")
            }
            PasteRefused::Encoding(error) => {
                write!(
                    f,
                    "It can't be written in this file's transfer syntax: {error}."
                )
            }
            PasteRefused::Private { creator, error } => match error {
                PrivateSlotError::NoFreeBlock { group } => write!(
                    f,
                    "Group {group:04X} has no free private block for \"{creator}\"."
                ),
                PrivateSlotError::BadCreator { reason } => write!(
                    f,
                    "The Private Creator \"{creator}\" can't be stored here: {reason}"
                ),
                PrivateSlotError::BadGroup { group } => {
                    write!(f, "Group {group:04X} is not a private group.")
                }
                PrivateSlotError::NoFreeElement { .. } => {
                    write!(f, "The block of \"{creator}\" has no free element number.")
                }
            },
            PasteRefused::Apply(error) => write!(f, "It can't be pasted: {error}."),
        }?;
        f.write_str(" Nothing was pasted.")
    }
}

impl std::error::Error for PasteRefused {}

impl From<NotAddable> for PasteRefused {
    fn from(why: NotAddable) -> Self {
        PasteRefused::NotAddable(why)
    }
}

/// The character set `data_set` declares, if it declares one; an unknown
/// term reads as the default repertoire, as [`charset_of`] reads a file's.
fn declared(data_set: &DataSet) -> Option<SpecificCharacterSet> {
    let Value::Bytes(bytes) = &data_set.get(SPECIFIC_CHARACTER_SET)?.value else {
        return None;
    };
    let value = String::from_utf8_lossy(bytes);
    Some(
        SpecificCharacterSet::parse(value.trim_matches(|c| c == '\0' || c == ' '))
            .unwrap_or_default(),
    )
}

/// The character set governing the data set of the item `levels` lead to
/// in `file`'s body (the top level when there are none): the file's, or
/// the one the innermost item on the way declares.
fn governing(file: &DicomFile, levels: &[Level]) -> SpecificCharacterSet {
    let mut charset = charset_of(file);
    let mut data_set = &file.body;
    for level in levels {
        let item = data_set
            .elements
            .get(level.element)
            .filter(|element| element.tag == level.tag)
            .and_then(|element| match (&element.value, level.item) {
                (Value::Sequence(sequence), Some(index)) => sequence.items.get(index),
                _ => None,
            });
        let Some(item) = item else {
            break;
        };
        data_set = &item.data_set;
        if let Some(own) = declared(data_set) {
            charset = own;
        }
    }
    charset
}

/// Whether two character sets read text the same: the same terms.
fn same_charset(a: &SpecificCharacterSet, b: &SpecificCharacterSet) -> bool {
    a.terms().len() == b.terms().len()
        && a.terms()
            .iter()
            .zip(b.terms())
            .all(|(x, y)| x.term == y.term)
}

/// Sets every element's offset in `data_set`, at every depth, to 0: the
/// content no longer describes a place in a source.
fn clear_offsets(data_set: &mut DataSet) {
    for element in &mut data_set.elements {
        clear_element_offsets(element);
    }
}

fn clear_element_offsets(element: &mut Element) {
    element.offset = 0;
    if let Value::Sequence(sequence) = &mut element.value {
        for item in &mut sequence.items {
            clear_offsets(&mut item.data_set);
        }
    }
}

/// Whether `element`, or an element in its items, is not loaded.
fn element_not_loaded(element: &Element) -> bool {
    match &element.value {
        Value::NotLoaded => true,
        Value::Sequence(sequence) => sequence
            .items
            .iter()
            .any(|item| data_set_not_loaded(&item.data_set)),
        _ => false,
    }
}

fn data_set_not_loaded(data_set: &DataSet) -> bool {
    data_set.elements.iter().any(element_not_loaded)
}

/// The patient `key`, of Patient's Name `name`, as the warning names it.
fn patient_text(name: &str, key: &PatientKey) -> String {
    let name = patient_label(Some(name));
    match key {
        PatientKey::Patient { id, issuer } => format!("{name} ({})", patient_right(id, issuer)),
        PatientKey::NoPatientId => format!("{name} {NO_PATIENT_ID_LABEL}"),
    }
}

/// Checks that every text value of `element` reads the same in `target` as
/// in `source`, and is stored by the same bytes: the first that is not is
/// refused, by name.
struct CharsetCheck<'a> {
    workspace: &'a Workspace,
    /// The target's character set, as the refusal names it.
    target_label: String,
}

impl CharsetCheck<'_> {
    fn element(
        &self,
        element: &Element,
        source: &SpecificCharacterSet,
        target: &SpecificCharacterSet,
    ) -> Result<(), PasteRefused> {
        match &element.value {
            Value::Bytes(bytes) => {
                let vr = element.vr.as_str().unwrap_or("UN");
                if !CHARSET_VRS.contains(&vr) {
                    return Ok(());
                }
                let same = source
                    .decode(vr, bytes)
                    .ok()
                    .and_then(|text| target.encode(vr, &text).ok())
                    .is_some_and(|encoded| encoded == *bytes);
                if same {
                    Ok(())
                } else {
                    Err(PasteRefused::Charset {
                        label: naming(element, self.workspace.private_dictionaries()).name,
                        charset: self.target_label.clone(),
                    })
                }
            }
            Value::Sequence(sequence) => {
                for item in &sequence.items {
                    self.data_set(&item.data_set, source, target)?;
                }
                Ok(())
            }
            Value::Encapsulated { .. } | Value::NotLoaded => Ok(()),
        }
    }

    /// A data set that declares its own character set carries it with it:
    /// its text reads the same wherever it goes.
    fn data_set(
        &self,
        data_set: &DataSet,
        source: &SpecificCharacterSet,
        target: &SpecificCharacterSet,
    ) -> Result<(), PasteRefused> {
        if declared(data_set).is_some() {
            return Ok(());
        }
        for element in &data_set.elements {
            self.element(element, source, target)?;
        }
        Ok(())
    }
}

impl Workspace {
    /// Copies the row `node` of `file` into a [`Clipboard`]: any body
    /// element, a sequence with all its items included, or any item. The
    /// copy is deep, so later edits to the file do not change it; it records
    /// the file's patient and Patient's Name as they are now.
    ///
    /// Refused for a row of the File Meta Information, the top-level Pixel
    /// Data, a group length, and content holding a value not loaded.
    pub fn copy(&self, file: FileId, node: &NodePath) -> Result<Clipboard, NotCopyable> {
        let open = self.get(file).ok_or(NotCopyable::NotFound)?;
        let dicom = &open.file;
        if node.part != Part::Body {
            return Err(NotCopyable::Meta);
        }
        let element = node.element(dicom).ok_or(NotCopyable::NotFound)?;
        let label = naming(element, self.private_dictionaries()).name;
        let (content, outer) = if node.is_item() {
            let mut item = node.item(dicom).ok_or(NotCopyable::NotFound)?.clone();
            if data_set_not_loaded(&item.data_set) {
                return Err(NotCopyable::NotLoaded);
            }
            clear_offsets(&mut item.data_set);
            let sequence = element.tag;
            (
                Copied::Item { sequence, item },
                &node.levels[..node.levels.len() - 1],
            )
        } else {
            if node.levels.len() == 1 && is_pixel_tag(element.tag) {
                return Err(NotCopyable::PixelData);
            }
            if element.tag & 0xFFFF == 0 {
                return Err(NotCopyable::GroupLength);
            }
            if element_not_loaded(element) {
                return Err(NotCopyable::NotLoaded);
            }
            let mut element = element.clone();
            clear_element_offsets(&mut element);
            (
                Copied::Element(element),
                &node.levels[..node.levels.len() - 1],
            )
        };
        let charset = charset_of(dicom);
        Ok(Clipboard {
            content,
            source: file,
            patient: PatientKey::of(dicom, &charset),
            patient_name: person_name(&dicom.body, PATIENTS_NAME, &charset).unwrap_or_default(),
            charset: governing(dicom, outer),
            explicit_vr: dicom.transfer_syntax.explicit_vr,
            byte_order: dicom.transfer_syntax.byte_order,
            label,
        })
    }

    /// Whether the row `node` of `file` can be copied: see
    /// [`Workspace::copy`].
    pub fn can_copy(&self, file: FileId, node: &NodePath) -> bool {
        self.copy(file, node).is_ok()
    }

    /// What pasting `clipboard` into `file`, with `selected` the row
    /// selected in the tag tree, would do, checked; nothing changes.
    ///
    /// An element or sequence goes where an added element goes: into the
    /// item the selection is in, the selected item, or the top level; in
    /// tag order. A private element keeps its creator and its element
    /// number in the block, and moves into the creator's block there,
    /// reserved first when it has none. An item goes into the selected
    /// sequence, or the sequence of the selected item, after it; its
    /// sequence must have the tag it was copied from.
    ///
    /// Refused, with the reason: a place that cannot be changed; an element
    /// with the tag already there; an item into a sequence with another tag,
    /// or with no sequence selected; text the target's character set would
    /// store otherwise; files of different byte orders; content too long
    /// for a header the target writes; and no block for a private
    /// element's creator.
    ///
    /// The plan carries the cross-patient warning unless the files are the
    /// same, or both are of one patient with a Patient ID: a file with no
    /// Patient ID is never known to be any patient's. The target's patient
    /// is read now; the content's is the one recorded when it was copied.
    pub fn paste_plan(
        &self,
        clipboard: &Clipboard,
        file: FileId,
        selected: Option<&NodePath>,
    ) -> Result<PastePlan, PasteRefused> {
        let open = self.get(file).ok_or(NotAddable::NotFound)?;
        let dicom = &open.file;
        if dicom.transfer_syntax.deflated {
            return Err(NotAddable::Deflated.into());
        }
        if clipboard.byte_order != dicom.transfer_syntax.byte_order {
            return Err(PasteRefused::ByteOrder);
        }
        let explicit_vr = dicom.transfer_syntax.explicit_vr;
        let reform = explicit_vr != clipboard.explicit_vr;
        let order = dicom.transfer_syntax.byte_order;
        let check = CharsetCheck {
            workspace: self,
            target_label: String::new(),
        };
        let (edits, place) = match &clipboard.content {
            Copied::Element(element) => {
                let target = self.add_target(file, selected)?;
                let target_charset =
                    governing(dicom, target.item.as_ref().map_or(&[], |i| &i.levels));
                if !same_charset(&clipboard.charset, &target_charset) {
                    CharsetCheck {
                        target_label: charset_label(&target_charset),
                        ..check
                    }
                    .element(element, &clipboard.charset, &target_charset)?;
                }
                let mut element = element.clone();
                if reform {
                    rewrite_header_forms(&mut element, explicit_vr, order)
                        .map_err(PasteRefused::Encoding)?;
                }
                let mut edits = Vec::with_capacity(2);
                let (group, number) = ((element.tag >> 16) as u16, element.tag & 0xFFFF);
                if group % 2 == 1
                    && number >= 0x1000
                    && let Some(creator) = element.private_creator.clone()
                {
                    let empty = DataSet::default();
                    let data_set = target.data_set(self).unwrap_or(&empty);
                    let (reservation, block) =
                        creator_block(data_set, group, &creator).map_err(|error| {
                            PasteRefused::Private {
                                creator: creator.clone(),
                                error,
                            }
                        })?;
                    if let Some(reservation) = reservation {
                        let reserved =
                            target
                                .reservation_element(reservation, &creator)
                                .map_err(|error| PasteRefused::Private {
                                    creator: creator.clone(),
                                    error,
                                })?;
                        edits.push(Edit::InsertElement {
                            file,
                            path: target.path(reservation),
                            element: reserved,
                        });
                    }
                    element.tag = u32::from(group) << 16 | u32::from(block) << 8 | (number & 0xFF);
                }
                let tag = element.tag;
                if target.steps.is_empty() && (is_pixel_tag(tag) || tag >> 16 == 0x0002) {
                    return Err(PasteRefused::NotHere(tag));
                }
                if target.holds(self, tag) {
                    return Err(PasteRefused::AlreadyPresent {
                        tag,
                        label: naming(&element, self.private_dictionaries()).name,
                    });
                }
                edits.push(Edit::InsertElement {
                    file,
                    path: target.path(tag),
                    element,
                });
                (edits, PastePlace::Element { item: target.item })
            }
            Copied::Item { sequence, item } => {
                let node = selected.ok_or(PasteRefused::NotASequence)?;
                let place = self.item_place(file, node).map_err(|error| match error {
                    ItemError::NotAddable(why) => PasteRefused::NotAddable(why),
                    _ => PasteRefused::NotASequence,
                })?;
                if place.sequence.tag != *sequence {
                    let target = place
                        .node
                        .element(dicom)
                        .map(|e| naming(e, self.private_dictionaries()).name)
                        .unwrap_or_else(|| tag_text(place.sequence.tag));
                    return Err(PasteRefused::WrongSequence {
                        copied: clipboard.label.clone(),
                        target,
                    });
                }
                let outer = &place.node.levels[..place.node.levels.len() - 1];
                let target_charset = governing(dicom, outer);
                if !same_charset(&clipboard.charset, &target_charset) {
                    CharsetCheck {
                        target_label: charset_label(&target_charset),
                        ..check
                    }
                    .data_set(
                        &item.data_set,
                        &clipboard.charset,
                        &target_charset,
                    )?;
                }
                let mut item = item.clone();
                if reform {
                    rewrite_item_header_forms(&mut item, explicit_vr, order)
                        .map_err(PasteRefused::Encoding)?;
                }
                let index = place.insert_index();
                (
                    vec![Edit::InsertItem {
                        file,
                        sequence: place.sequence,
                        index,
                        item,
                    }],
                    PastePlace::Item {
                        sequence: place.node,
                        index,
                    },
                )
            }
        };
        let target_key = PatientKey::of(dicom, &charset_of(dicom));
        let known_same = clipboard.source == file
            || (clipboard.patient.is_patient() && clipboard.patient == target_key);
        let cross_patient = (!known_same).then(|| {
            let target_name =
                person_name(&dicom.body, PATIENTS_NAME, &charset_of(dicom)).unwrap_or_default();
            CrossPatient {
                from: patient_text(&clipboard.patient_name, &clipboard.patient),
                into: patient_text(&target_name, &target_key),
            }
        });
        Ok(PastePlan {
            file,
            selected: selected.cloned(),
            edits,
            place,
            cross_patient,
        })
    }

    /// Applies `plan` as one [`CommandKind::Paste`] command asked for by
    /// `source`, and returns it: the content exactly as planned, and the
    /// reservation before it, as two lines, when it has one. Refused,
    /// changing nothing, when the file refuses it (in a file loaded
    /// header-first, a place after Pixel Data). Nothing is written to disk.
    ///
    /// Asking first, when the plan carries the cross-patient warning, is
    /// the caller's.
    pub fn paste(&mut self, plan: &PastePlan, source: Source) -> Result<&Command, PasteRefused> {
        self.apply(CommandKind::Paste, plan.edits.clone(), source)
            .map_err(PasteRefused::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Change;
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{file as tree_file, text};
    use crate::workspace::Location;
    use sigiledit_dicom::{
        ElementPath, HeaderForm, LoadMode, PathStep, TransferSyntax, parse_bytes,
    };

    const BEAMS: u32 = 0x300A_00B0;
    const BEAM_NUMBER: u32 = 0x300A_00C0;
    const CONTROL_POINTS: u32 = 0x300A_0111;
    const INSTITUTION: u32 = 0x0008_0080;
    const PATIENT_ID: u32 = 0x0010_0020;

    /// A workspace holding `files`, each at `/p/<name>`, ids from 0.
    fn workspace(files: Vec<(&str, DicomFile)>) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: files
                .into_iter()
                .map(|(name, file)| Loaded {
                    location: Location::Disk(format!("/p/{name}").into()),
                    file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus
            .files
            .iter()
            .find(|f| f.name == name)
            .expect("a corpus file");
        parse_bytes(&file.bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    fn file_of(workspace: &Workspace, id: u64) -> DicomFile {
        workspace.get(FileId(id)).unwrap().file.clone()
    }

    fn beams() -> NodePath {
        NodePath::top(Part::Body, 3, BEAMS)
    }

    /// The row of `tag` at the top level of `file`.
    fn top_row(file: &DicomFile, tag: u32) -> NodePath {
        let index = file
            .body
            .elements
            .iter()
            .position(|e| e.tag == tag)
            .unwrap();
        NodePath::top(Part::Body, index, tag)
    }

    /// The first control point of the first beam of the tree file.
    fn control_point() -> NodePath {
        beams()
            .item_at(0)
            .unwrap()
            .element_at(1, CONTROL_POINTS)
            .unwrap()
            .item_at(0)
            .unwrap()
    }

    fn step(sequence: u32, item: usize) -> PathStep {
        PathStep { sequence, item }
    }

    fn items_of(file: &DicomFile, path: &ElementPath) -> Vec<Item> {
        match &element_at(file, path).unwrap().value {
            Value::Sequence(sequence) => sequence.items.clone(),
            other => panic!("not a sequence: {other:?}"),
        }
    }

    fn with_patient(mut file: DicomFile, id: &str, name: &str) -> DicomFile {
        file.set_value(&ElementPath::top(PATIENT_ID), id.as_bytes().to_vec())
            .unwrap();
        file.set_value(&ElementPath::top(PATIENTS_NAME), name.as_bytes().to_vec())
            .unwrap();
        file
    }

    /// Asserts `clipboard` pasted into `file` at `selected` is refused with
    /// `refused`, and that nothing changed.
    fn assert_refused(
        workspace: &mut Workspace,
        clipboard: &Clipboard,
        file: u64,
        selected: Option<&NodePath>,
        refused: PasteRefused,
    ) {
        let before = file_of(workspace, file);
        assert_eq!(
            workspace.paste_plan(clipboard, FileId(file), selected),
            Err(refused.clone())
        );
        assert!(
            refused.to_string().ends_with(" Nothing was pasted."),
            "{refused}"
        );
        assert_eq!(file_of(workspace, file), before);
        assert!(workspace.pending().is_empty());
    }

    // @req-4.7 @unit: an element pasted into an item two levels down, in
    // another file, exactly as copied; nothing else changes.
    #[test]
    fn an_element_is_pasted_into_an_item_two_levels_down() {
        let mut workspace = workspace(vec![("a.dcm", tree_file()), ("b.dcm", tree_file())]);
        let original = file_of(&workspace, 1);
        let second_beam_number = beams()
            .item_at(1)
            .unwrap()
            .element_at(0, BEAM_NUMBER)
            .unwrap();
        let clipboard = workspace.copy(FileId(0), &second_beam_number).unwrap();
        assert_eq!(clipboard.label, "Beam Number");
        assert!(!clipboard.is_item());
        let Copied::Element(copied) = &clipboard.content else {
            panic!("an element");
        };
        let plan = workspace
            .paste_plan(&clipboard, FileId(1), Some(&control_point()))
            .unwrap();
        assert_eq!(
            plan.place,
            PastePlace::Element {
                item: Some(control_point())
            }
        );
        let path = ElementPath::nested(vec![step(BEAMS, 0), step(CONTROL_POINTS, 0)], BEAM_NUMBER);
        let command = workspace.paste(&plan, Source::User).unwrap().clone();
        assert_eq!(command.kind, CommandKind::Paste);
        assert_eq!(
            command.description.title,
            "Paste Beam Number [beam 1, cp 1]"
        );
        assert_eq!(
            command.description.lines[0].text,
            "Beam Number [beam 1, cp 1]: (absent) → 2"
        );
        let edited = file_of(&workspace, 1);
        assert_eq!(element_at(&edited, &path), Some(copied));
        // The file as it was but for the insertion.
        let mut back = edited.clone();
        back.remove_element(&path).unwrap();
        assert_eq!(back, original);
        workspace.undo().unwrap();
        assert_eq!(file_of(&workspace, 1), original);
    }

    // @req-4.7 @unit: a whole sequence into another file of the patient.
    #[test]
    fn a_whole_sequence_is_pasted_into_another_file() {
        let plan_file = corpus_file("good/rtplan.dcm");
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = workspace(vec![
            ("rtplan.dcm", plan_file.clone()),
            ("ct.dcm", ct.clone()),
        ]);
        let clipboard = workspace
            .copy(FileId(0), &top_row(&plan_file, BEAMS))
            .unwrap();
        assert_eq!(clipboard.label, "Beam Sequence");
        let plan = workspace.paste_plan(&clipboard, FileId(1), None).unwrap();
        // One patient: no warning.
        assert_eq!(plan.cross_patient, None);
        workspace.paste(&plan, Source::User).unwrap();
        let edited = file_of(&workspace, 1);
        // The plan and the CT differ in explicit VR: the headers take the
        // CT's form, and the values are as copied.
        let explicit = ct.transfer_syntax.explicit_vr;
        assert_ne!(plan_file.transfer_syntax.explicit_vr, explicit);
        let mut expected = plan_file.body.get(BEAMS).unwrap().clone();
        clear_element_offsets(&mut expected);
        rewrite_header_forms(&mut expected, explicit, ByteOrder::Little).unwrap();
        assert_eq!(
            element_at(&edited, &ElementPath::top(BEAMS)),
            Some(&expected)
        );
        let mut back = edited;
        back.remove_element(&ElementPath::top(BEAMS)).unwrap();
        assert_eq!(back, ct);
        // The source is unchanged.
        assert_eq!(file_of(&workspace, 0), plan_file);
    }

    // @req-4.2 @unit: a copied beam item, pasted after the selected item or
    // at the end of a selected Beam Sequence of another plan: one more item,
    // the same elements and values.
    #[test]
    fn an_item_is_pasted_after_the_selected_item_or_at_the_end() {
        let plan_file = corpus_file("good/rtplan.dcm");
        let mut workspace = workspace(vec![
            ("plan-a.dcm", plan_file.clone()),
            ("plan-b.dcm", plan_file.clone()),
        ]);
        let beams = top_row(&plan_file, BEAMS);
        let clipboard = workspace
            .copy(FileId(0), &beams.item_at(0).unwrap())
            .unwrap();
        assert!(clipboard.is_item());
        assert_eq!(clipboard.label, "Beam Sequence");
        let Copied::Item { sequence, item } = &clipboard.content else {
            panic!("an item");
        };
        assert_eq!(*sequence, BEAMS);
        let path = ElementPath::top(BEAMS);
        let count = items_of(&plan_file, &path).len();

        for (selected, index) in [(beams.item_at(0).unwrap(), 1), (beams.clone(), count)] {
            let plan = workspace
                .paste_plan(&clipboard, FileId(1), Some(&selected))
                .unwrap();
            assert_eq!(
                plan.place,
                PastePlace::Item {
                    sequence: beams.clone(),
                    index
                }
            );
            assert_eq!(plan.cross_patient, None);
            let command = workspace.paste(&plan, Source::User).unwrap().clone();
            assert_eq!(command.description.title, "Paste item into Beam Sequence");
            assert_eq!(
                command.description.lines[0].text,
                format!("Beam Sequence: (absent) → item {}", index + 1)
            );
            let edited = file_of(&workspace, 1);
            let items = items_of(&edited, &path);
            assert_eq!(items.len(), count + 1);
            assert_eq!(&items[index], item);
            let mut back = edited;
            back.remove_item(&path, index).unwrap();
            assert_eq!(back, plan_file);
            workspace.undo().unwrap();
            assert_eq!(file_of(&workspace, 1), plan_file);
        }
    }

    // @req-4.7 @unit: refused pastes change nothing, each with its reason.
    #[test]
    fn a_paste_the_target_cannot_take_is_refused_and_changes_nothing() {
        let mut workspace = workspace(vec![("a.dcm", tree_file()), ("b.dcm", tree_file())]);
        let name = workspace
            .copy(FileId(0), &NodePath::top(Part::Body, 1, PATIENTS_NAME))
            .unwrap();
        // Already present.
        assert_refused(
            &mut workspace,
            &name,
            1,
            None,
            PasteRefused::AlreadyPresent {
                tag: PATIENTS_NAME,
                label: "Patient's Name".to_owned(),
            },
        );
        assert_eq!(
            PasteRefused::AlreadyPresent {
                tag: PATIENTS_NAME,
                label: "Patient's Name".to_owned(),
            }
            .to_string(),
            "(0010,0010) Patient's Name is already present here. Nothing was pasted."
        );
        // An item into a sequence with another tag.
        let beam = workspace
            .copy(FileId(0), &beams().item_at(0).unwrap())
            .unwrap();
        let control_points = beams()
            .item_at(0)
            .unwrap()
            .element_at(1, CONTROL_POINTS)
            .unwrap();
        let wrong = PasteRefused::WrongSequence {
            copied: "Beam Sequence".to_owned(),
            target: "Control Point Sequence".to_owned(),
        };
        assert_refused(
            &mut workspace,
            &beam,
            1,
            Some(&control_points),
            wrong.clone(),
        );
        assert_eq!(
            wrong.to_string(),
            "An item of Beam Sequence can only be pasted into a Beam Sequence, not into a \
             Control Point Sequence. Nothing was pasted."
        );
        // An item with an element, or nothing, selected.
        assert_refused(
            &mut workspace,
            &beam,
            1,
            Some(&NodePath::top(Part::Body, 1, PATIENTS_NAME)),
            PasteRefused::NotASequence,
        );
        assert_refused(&mut workspace, &beam, 1, None, PasteRefused::NotASequence);
    }

    /// A tree file whose (0008,0005) is `charset`, or that has none.
    fn with_charset(charset: Option<&[u8]>) -> DicomFile {
        let mut file = tree_file();
        match charset {
            Some(value) => file.body.elements[0] = text(0x0008_0005, b"CS", value),
            None => {
                file.body.elements.remove(0);
            }
        }
        file
    }

    // @req-4.7 @req-8.5 @unit: text the target's character set would store
    // otherwise is refused; text it stores the same is pasted as it is.
    #[test]
    fn text_the_target_character_set_cannot_store_as_it_is_is_refused() {
        let mut source = tree_file();
        source
            .body
            .elements
            .insert(1, text(INSTITUTION, b"LO", b"Z\xfcrich "));
        source
            .body
            .elements
            .insert(2, text(0x0008_0081, b"ST", b"Main Street "));
        let workspace = workspace(vec![
            ("latin1.dcm", source.clone()),
            ("ascii.dcm", with_charset(None)),
            ("gb18030.dcm", with_charset(Some(b"GB18030 "))),
            ("utf8.dcm", with_charset(Some(b"ISO_IR 192"))),
        ]);
        let zurich = workspace
            .copy(FileId(0), &top_row(&source, INSTITUTION))
            .unwrap();
        for (file, charset) in [
            (1, "the default repertoire (ASCII)"),
            (2, "GB18030"),
            (3, "ISO_IR 192"),
        ] {
            let refused = workspace
                .paste_plan(&zurich, FileId(file), None)
                .unwrap_err();
            assert!(
                matches!(&refused, PasteRefused::Charset { label, .. } if label == "Institution Name"),
                "{refused:?}"
            );
            assert!(refused.to_string().contains(charset), "{refused}");
        }
        // ASCII text reads the same in each.
        let street = workspace
            .copy(FileId(0), &top_row(&source, 0x0008_0081))
            .unwrap();
        for file in 1..=3 {
            let plan = workspace.paste_plan(&street, FileId(file), None).unwrap();
            assert_eq!(plan.edits.len(), 1);
        }
        assert!(workspace.pending().is_empty());
    }

    #[test]
    fn a_deflated_target_and_another_byte_order_are_refused() {
        let mut deflated = tree_file();
        deflated.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2.1.99");
        let mut big = tree_file();
        big.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2.2");
        let mut workspace = workspace(vec![
            ("a.dcm", tree_file()),
            ("deflated.dcm", deflated),
            ("big.dcm", big),
        ]);
        let beam = workspace
            .copy(FileId(0), &beams().item_at(0).unwrap())
            .unwrap();
        assert_refused(
            &mut workspace,
            &beam,
            1,
            Some(&beams()),
            PasteRefused::NotAddable(NotAddable::Deflated),
        );
        assert_refused(
            &mut workspace,
            &beam,
            2,
            Some(&beams()),
            PasteRefused::ByteOrder,
        );
    }

    // @req-4.7 @unit: into an implicit-VR file, the headers take its form;
    // values and VRs are kept.
    #[test]
    fn an_explicit_vr_sequence_pasted_into_an_implicit_vr_file_takes_its_header_form() {
        let source = tree_file();
        let mut target = tree_file();
        target.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2");
        target.body.elements.truncate(3);
        let mut workspace = workspace(vec![("a.dcm", source.clone()), ("b.dcm", target)]);
        let clipboard = workspace.copy(FileId(0), &beams()).unwrap();
        let plan = workspace.paste_plan(&clipboard, FileId(1), None).unwrap();
        workspace.paste(&plan, Source::User).unwrap();
        let pasted = element_at(&file_of(&workspace, 1), &ElementPath::top(BEAMS))
            .unwrap()
            .clone();
        assert_eq!(pasted.form, HeaderForm::Implicit);
        let mut expected = source.body.get(BEAMS).unwrap().clone();
        rewrite_header_forms(&mut expected, false, ByteOrder::Little).unwrap();
        assert_eq!(pasted, expected);
        let Value::Sequence(sequence) = &pasted.value else {
            panic!("a sequence");
        };
        let number = sequence.items[0].data_set.get(BEAM_NUMBER).unwrap();
        assert_eq!(number.form, HeaderForm::Implicit);
        assert_eq!(number.value, Value::Bytes(b"1 ".to_vec()));
        assert_eq!(number.vr, sigiledit_dicom::Vr(*b"IS"));
    }

    /// The tree file with `creator` reserving block `block` of group 0009,
    /// and `element` (0009,`block`01) in it.
    fn private(blocks: &[(u8, &str)], with_element: bool) -> DicomFile {
        let mut file = tree_file();
        for (offset, (block, creator)) in blocks.iter().enumerate() {
            let mut bytes = creator.as_bytes().to_vec();
            if bytes.len() % 2 == 1 {
                bytes.push(b' ');
            }
            file.body.elements.insert(
                1 + offset,
                text(0x0009_0000 | u32::from(*block), b"LO", &bytes),
            );
        }
        if with_element {
            let (block, creator) = blocks[0];
            file.body.elements.insert(
                1 + blocks.len(),
                Element {
                    private_creator: Some(creator.to_owned()),
                    ..text(0x0009_0001 | u32::from(block) << 8, b"LO", b"VALUE ")
                },
            );
        }
        file
    }

    // @req-4.7 @unit: a private element keeps its creator and its number in
    // the block, and moves into the creator's block in the target, reserved
    // first when the creator has none there: two lines.
    #[test]
    fn a_private_element_moves_into_its_creators_block_in_the_target() {
        let source = private(&[(0x10, "SIGIL CORPUS 1.0")], true);
        let mut workspace = workspace(vec![
            ("source.dcm", source.clone()),
            (
                "reserved.dcm",
                private(&[(0x10, "OTHER"), (0x11, "SIGIL CORPUS 1.0")], false),
            ),
            ("other.dcm", private(&[(0x10, "OTHER")], false)),
        ]);
        let clipboard = workspace
            .copy(FileId(0), &top_row(&source, 0x0009_1001))
            .unwrap();

        // Into the creator's existing block (0009,11xx).
        let plan = workspace.paste_plan(&clipboard, FileId(1), None).unwrap();
        assert_eq!(plan.edits.len(), 1);
        let command = workspace.paste(&plan, Source::User).unwrap().clone();
        assert_eq!(command.description.lines.len(), 1);
        let pasted = file_of(&workspace, 1)
            .body
            .get(0x0009_1101)
            .unwrap()
            .clone();
        assert_eq!(pasted.private_creator.as_deref(), Some("SIGIL CORPUS 1.0"));
        assert_eq!(pasted.value, Value::Bytes(b"VALUE ".to_vec()));
        // Pasting it again finds it there.
        assert!(matches!(
            workspace.paste_plan(&clipboard, FileId(1), None),
            Err(PasteRefused::AlreadyPresent {
                tag: 0x0009_1101,
                ..
            })
        ));

        // With no block for the creator: (0009,0011) is reserved first.
        let before = file_of(&workspace, 2);
        let plan = workspace.paste_plan(&clipboard, FileId(2), None).unwrap();
        let command = workspace.paste(&plan, Source::User).unwrap().clone();
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("Private Creator: (absent) → SIGIL CORPUS 1.0"));
        assert!(matches!(
            command.changes.as_slice(),
            [
                Change::InsertElement { path: reservation, .. },
                Change::InsertElement { path: element, .. },
            ] if reservation.tag == 0x0009_0011 && element.tag == 0x0009_1101
        ));
        let edited = file_of(&workspace, 2);
        assert_eq!(
            edited
                .body
                .get(0x0009_1101)
                .unwrap()
                .private_creator
                .as_deref(),
            Some("SIGIL CORPUS 1.0")
        );
        assert_eq!(workspace.pending().len(), 2);
        workspace.undo().unwrap();
        assert_eq!(file_of(&workspace, 2), before);
    }

    // @req-2.5 @unit: the warning shows unless the files are the same, or
    // both of one patient with a Patient ID; it names both patients.
    #[test]
    fn the_cross_patient_warning_shows_unless_one_patient_is_known() {
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = workspace(vec![
            ("ct-1.dcm", ct.clone()),
            ("ct-2.dcm", corpus_file("good/ct-2.dcm")),
            (
                "other.dcm",
                with_patient(ct.clone(), "OTHER-ID", "OTHER^PATIENT"),
            ),
            ("anonymous.dcm", with_patient(ct.clone(), "", "ANON")),
        ]);
        let institution = top_row(&ct, INSTITUTION);
        let clipboard = workspace.copy(FileId(0), &institution).unwrap();
        assert_eq!(clipboard.patient_name, test_corpus::PATIENT_NAME);
        // Pasting needs the element gone from the target.
        let plan = |workspace: &Workspace, clipboard: &Clipboard, file: u64| {
            let mut probe = Workspace::new();
            let mut target = file_of(workspace, file);
            target
                .remove_element(&ElementPath::top(INSTITUTION))
                .unwrap();
            let mut files = vec![];
            for id in 0..4 {
                files.push(if id == file {
                    target.clone()
                } else {
                    file_of(workspace, id)
                });
            }
            probe.add(LoadBatch {
                loaded: files
                    .into_iter()
                    .enumerate()
                    .map(|(id, file)| Loaded {
                        location: Location::Disk(format!("/p/{id}.dcm").into()),
                        file,
                        bytes: None,
                        stamp: None,
                    })
                    .collect(),
                skipped: Vec::new(),
                root: "/p".into(),
                dicomdirs: Vec::new(),
            });
            probe
                .paste_plan(clipboard, FileId(file), None)
                .unwrap()
                .cross_patient
        };
        // The same file, and another file of the same patient.
        assert_eq!(plan(&workspace, &clipboard, 0), None);
        assert_eq!(plan(&workspace, &clipboard, 1), None);
        // Another patient: both named.
        assert_eq!(
            plan(&workspace, &clipboard, 2),
            Some(CrossPatient {
                from: format!(
                    "{} ({})",
                    test_corpus::PATIENT_NAME,
                    test_corpus::PATIENT_ID
                ),
                into: "OTHER^PATIENT (OTHER-ID)".to_owned(),
            })
        );
        // No Patient ID, on either side, is never known to be the same.
        assert_eq!(
            plan(&workspace, &clipboard, 3).map(|warning| warning.into),
            Some("ANON (no Patient ID)".to_owned())
        );
        let anonymous = workspace.copy(FileId(3), &institution).unwrap();
        assert_eq!(
            plan(&workspace, &anonymous, 1).map(|warning| warning.from),
            Some("ANON (no Patient ID)".to_owned())
        );
        // The patient is the one recorded at copy time: editing the source's
        // Patient ID afterwards does not change the warning.
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    FileId(0),
                    ElementPath::top(PATIENT_ID),
                    "OTHER-ID",
                )],
                Source::User,
            )
            .unwrap();
        assert!(plan(&workspace, &clipboard, 2).is_some());
    }

    #[test]
    fn meta_rows_pixel_data_group_lengths_and_data_not_loaded_are_not_copied() {
        let mut file = tree_file();
        file.body
            .elements
            .insert(0, text(0x0008_0000, b"UL", &[0; 4]));
        file.body.elements.push(Element {
            tag: 0x7FE0_0010,
            vr: sigiledit_dicom::Vr::OW,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length: sigiledit_dicom::Length::Defined(8),
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        });
        let workspace = workspace(vec![("a.dcm", file.clone())]);
        for (node, why) in [
            (NodePath::top(Part::Meta, 0, 0x0002_0010), NotCopyable::Meta),
            (top_row(&file, 0x7FE0_0010), NotCopyable::PixelData),
            (top_row(&file, 0x0008_0000), NotCopyable::GroupLength),
            (
                NodePath::top(Part::Body, 9, 0x0010_0010),
                NotCopyable::NotFound,
            ),
        ] {
            assert_eq!(workspace.copy(FileId(0), &node), Err(why), "{node:?}");
            assert!(!workspace.can_copy(FileId(0), &node));
        }
        assert!(workspace.can_copy(FileId(0), &top_row(&file, BEAMS)));
        assert!(workspace.can_copy(
            FileId(0),
            &NodePath::top(Part::Body, 4, BEAMS).item_at(1).unwrap()
        ));
        // Offsets are cleared in the copy.
        let mut corpus = workspace_with_corpus();
        let plan_file = file_of(&corpus, 0);
        let Copied::Element(beams) = corpus
            .copy(FileId(0), &top_row(&plan_file, BEAMS))
            .unwrap()
            .content
        else {
            panic!("an element");
        };
        assert_eq!(beams.offset, 0);
        assert_ne!(plan_file.body.get(BEAMS).unwrap().offset, 0);
        corpus.discard();
    }

    fn workspace_with_corpus() -> Workspace {
        workspace(vec![("rtplan.dcm", corpus_file("good/rtplan.dcm"))])
    }

    #[test]
    fn a_place_after_pixel_data_not_loaded_is_refused_by_the_file() {
        let mut target = tree_file();
        target.body.elements.push(Element {
            tag: 0x7FE0_0010,
            vr: sigiledit_dicom::Vr::OW,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length: sigiledit_dicom::Length::Defined(8),
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        });
        let mut source = tree_file();
        source
            .body
            .elements
            .push(text(0xFFFA_0010, b"LO", b"AFTER "));
        let mut workspace = workspace(vec![("a.dcm", source.clone()), ("b.dcm", target.clone())]);
        let clipboard = workspace
            .copy(FileId(0), &top_row(&source, 0xFFFA_0010))
            .unwrap();
        let plan = workspace.paste_plan(&clipboard, FileId(1), None).unwrap();
        let refused = workspace.paste(&plan, Source::User).unwrap_err();
        assert!(matches!(refused, PasteRefused::Apply(_)), "{refused:?}");
        assert!(refused.to_string().ends_with("Nothing was pasted."));
        assert_eq!(file_of(&workspace, 1), target);
        assert!(workspace.pending().is_empty());
    }
}
