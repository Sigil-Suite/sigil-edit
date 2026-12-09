// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Adding standard and private elements (requirement 4.7), at the top level
//! or inside sequence items at any depth.
//!
//! - [`Workspace::add_target`] works out where an element goes from the row
//!   selected in the tag tree: the item the row is in, the item itself, or
//!   the body's top level. Never the File Meta Information.
//! - [`AddTarget::matches`] lists the elements of the bundled dictionary
//!   that match what the user typed, by keyword, name or tag, each marked
//!   when it is already at the target, and when it is retired.
//! - [`Workspace::add_element`] adds one standard element there, empty (zero
//!   length) and in tag order, with a VR the dictionary gives it, as one
//!   [`CommandKind::AddElement`] command.
//! - [`Workspace::add_private_element`] adds one empty private element of a
//!   Private Creator, reserving the creator's block first when it has none
//!   ([`crate::private_block`]), as one [`CommandKind::AddPrivateElement`]
//!   command: two lines in pending changes when it reserves.
//!
//! Adding changes no other element but the lengths of the enclosing
//! sequences and items and the group lengths (9.2), which the file keeps
//! exact. Nothing is written to disk.

use std::fmt;

use sigiledit_dicom::{
    ByteOrder, DataSet, DicomFile, Element, ElementPath, HeaderForm, Length, PathStep, Sequence,
    Value, Vr,
};
use sigiledit_standard::SpecificCharacterSet;

use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::private_block::{PrivateSlot, PrivateSlotError, creator_text, private_slot};
use crate::tags::path::{NodePath, Part, data_set_at};
use crate::tags::rows::{naming, tag_text};
use crate::tags::value::is_pixel_tag;
use crate::text::charset_of;
use crate::validate::{self, Validity};
use crate::workspace::{FileId, Workspace};

/// At most this many matches are listed.
pub const MAX_MATCHES: usize = 50;

/// What the target line says for the body's top level.
pub const TOP_LEVEL: &str = "Into: top level";

/// Where an element is added: the body's top level, or one sequence item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddTarget {
    /// The open file.
    pub file: FileId,
    /// The item, as the tag tree names it; `None` for the top level.
    pub item: Option<NodePath>,
    /// The item, as an edit addresses it; empty for the top level.
    pub steps: Vec<PathStep>,
    /// The file's Specific Character Set, which a Private Creator is
    /// written in.
    pub charset: SpecificCharacterSet,
    /// The byte order of the values there.
    pub order: ByteOrder,
    /// Whether the file's transfer syntax has explicit VRs.
    pub explicit_vr: bool,
    /// The target line: *Into: top level*, or *Into: Beam Sequence [1] ›
    /// Control Point Sequence [1]*, items numbered from 1.
    pub text: String,
}

/// Why nothing can be added at the selected place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAddable {
    /// The file is not open, or the selected row is not in it.
    NotFound,
    /// The file's body is deflated.
    Deflated,
    /// The item is in a sequence that is not the first with its tag in its
    /// data set, or inside one, so an edit cannot address it.
    NotAddressable,
    /// The item is inside a sequence whose VR is not SQ (UN read as
    /// implicit), whose elements are not written as SigilEdit writes them.
    NotASequence,
}

impl fmt::Display for NotAddable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotAddable::NotFound => "The place is not in the file",
            NotAddable::Deflated => "A file with a deflated transfer syntax cannot be edited",
            NotAddable::NotAddressable => {
                "The item is in a sequence whose tag repeats, so it can't be addressed"
            }
            NotAddable::NotASequence => "The item is in a sequence stored as UN",
        })
    }
}

/// One element of the bundled dictionary offered at a target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementMatch {
    /// The tag.
    pub tag: u32,
    /// The tag as the tag tree writes it: `(0008,0080)`.
    pub tag_text: String,
    /// The name.
    pub name: String,
    /// The keyword.
    pub keyword: String,
    /// The VRs the dictionary gives, one or more.
    pub vrs: Vec<String>,
    /// The VM.
    pub vm: String,
    /// Whether the element is retired.
    pub retired: bool,
    /// Whether the target already holds an element with the tag: it cannot
    /// be added.
    pub present: bool,
}

impl ElementMatch {
    /// The VRs as the list shows them: `LO`, or `US or SS`.
    pub fn vr_text(&self) -> String {
        self.vrs.join(" or ")
    }
}

/// A Private Creator reserved at a target, for the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReservedCreator {
    /// The creator, padding trimmed.
    pub creator: String,
    /// Its group.
    pub group: u16,
    /// Its reservation, (gggg,00xx).
    pub reservation: u32,
}

/// Why an element was not added. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddError {
    /// The target's file is not open.
    FileNotOpen(FileId),
    /// The target is not in the file any more.
    NotAddable(NotAddable),
    /// The tag is not one the panel offers: not in the bundled dictionary,
    /// or in the File Meta Information, a group length, Pixel Data, or an
    /// item or delimitation tag.
    NotOffered(u32),
    /// The target already holds an element with the tag.
    AlreadyPresent(u32),
    /// The dictionary gives the element other VRs.
    WrongVr {
        /// The tag.
        tag: u32,
        /// The VR asked for.
        vr: String,
        /// The VRs the dictionary gives.
        allowed: Vec<String>,
    },
    /// The VR is not one PS3.5 defines.
    UnknownVr(String),
    /// No private element can be added.
    Slot(PrivateSlotError),
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddError::FileNotOpen(file) => {
                write!(f, "File {} is not open. Nothing was added.", file.0)
            }
            AddError::NotAddable(why) => write!(f, "{why}. Nothing was added."),
            AddError::NotOffered(tag) => {
                write!(
                    f,
                    "{} can't be added here. Nothing was added.",
                    tag_text(*tag)
                )
            }
            AddError::AlreadyPresent(tag) => write!(
                f,
                "{} is already present here. Nothing was added.",
                tag_text(*tag)
            ),
            AddError::WrongVr { tag, vr, allowed } => write!(
                f,
                "{} is {}, not {vr}. Nothing was added.",
                tag_text(*tag),
                allowed.join(" or ")
            ),
            AddError::UnknownVr(vr) => write!(f, "{vr} is not a VR. Nothing was added."),
            AddError::Slot(error) => error.fmt(f),
            AddError::Apply(error) => write!(f, "Can't be added: {error}. Nothing was added."),
        }
    }
}

impl std::error::Error for AddError {}

impl From<PrivateSlotError> for AddError {
    fn from(error: PrivateSlotError) -> Self {
        AddError::Slot(error)
    }
}

/// The tag a dictionary row names, when the panel offers it by name: one
/// tag (no `xx`), with a VR, not in the File Meta Information, not a group
/// length, and not Pixel Data.
fn offered(row: &sigiledit_standard::schema::Element) -> Option<u32> {
    let pattern = row.tag_pattern()?;
    if !pattern.is_exact() {
        return None;
    }
    offered_tag(pattern.value, row)
}

/// `tag`, when `row` (its dictionary row) may be added at it: see
/// [`offered`].
pub(crate) fn offered_tag(tag: u32, row: &sigiledit_standard::schema::Element) -> Option<u32> {
    let addable = !row.vr.is_empty()
        && !row.name.is_empty()
        && tag >> 16 != 0x0002
        && tag & 0xFFFF != 0
        && !is_pixel_tag(tag);
    addable.then_some(tag)
}

/// The tag `query` writes in full, if it is one: `00080080`, `0008,0080`
/// or `(0008,0080)`, digits in either case.
pub(crate) fn full_tag(query: &str) -> Option<u32> {
    let inner = query
        .strip_prefix('(')
        .and_then(|q| q.strip_suffix(')'))
        .unwrap_or(query);
    let digits: String = match inner.split_once(',') {
        Some((group, element)) if group.len() == 4 && element.len() == 4 => {
            format!("{group}{element}")
        }
        Some(_) => return None,
        None => inner.to_owned(),
    };
    if digits.len() != 8 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(&digits, 16).ok()
}

/// How well `row` matches the lower-cased `query`: 0 exactly, 1 by prefix,
/// 2 by containing it; `None` when it does not. Keyword, name and the tag's
/// digits are each tried; the best wins.
fn rank(tag: u32, row: &sigiledit_standard::schema::Element, query: &str) -> Option<u8> {
    let of = |field: &str| {
        let field = field.to_lowercase();
        if field == query {
            Some(0)
        } else if field.starts_with(query) {
            Some(1)
        } else if field.contains(query) {
            Some(2)
        } else {
            None
        }
    };
    let digits: String = query
        .chars()
        .filter(|c| !matches!(c, '(' | ')' | ','))
        .collect();
    let tag_rank = (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| {
            let tag_digits = format!("{tag:08x}");
            if tag_digits == digits {
                Some(0)
            } else if tag_digits.starts_with(&digits) {
                Some(1)
            } else if tag_digits.contains(&digits) {
                Some(2)
            } else {
                None
            }
        })
        .flatten();
    [of(&row.keyword), of(&row.name), tag_rank]
        .into_iter()
        .flatten()
        .min()
}

impl AddTarget {
    /// The data set the target is, in `workspace`.
    pub fn data_set<'a>(&self, workspace: &'a Workspace) -> Option<&'a DataSet> {
        let open = workspace.get(self.file)?;
        if self.steps.is_empty() {
            return Some(&open.file.body);
        }
        // Any body tag: the steps lead to the item.
        data_set_at(
            &open.file,
            &ElementPath::nested(self.steps.clone(), 0xFFFF_FFFF),
        )
    }

    /// The element at `tag` of the target, as an edit addresses it.
    pub fn path(&self, tag: u32) -> ElementPath {
        ElementPath::nested(self.steps.clone(), tag)
    }

    /// Whether the target already holds an element with `tag`.
    pub fn holds(&self, workspace: &Workspace, tag: u32) -> bool {
        self.data_set(workspace)
            .is_some_and(|set| set.get(tag).is_some())
    }

    /// The elements of the bundled dictionary that match `query`, best
    /// first: an exact keyword, name or tag, then a prefix of one, then one
    /// containing the query, in tag order within each; at most
    /// [`MAX_MATCHES`]. Case is ignored. A query that writes a whole tag
    /// gives that tag alone, which is the only way to reach an element of a
    /// repeating group, such as (6000,3000). Elements the panel never adds
    /// are left out: see [`AddError::NotOffered`]. Nothing for a blank query.
    pub fn matches(&self, workspace: &Workspace, query: &str) -> Vec<ElementMatch> {
        let query = query.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let present = |tag| self.holds(workspace, tag);
        if let Some(tag) = full_tag(query) {
            return sigiledit_standard::element(tag)
                .and_then(|row| offered_tag(tag, row).map(|tag| (tag, row)))
                .map(|(tag, row)| element_match(tag, row, present(tag)))
                .into_iter()
                .collect();
        }
        let lower = query.to_lowercase();
        let mut found: Vec<(u8, u32, &sigiledit_standard::schema::Element)> =
            sigiledit_standard::elements()
                .iter()
                .filter_map(|row| {
                    let tag = offered(row)?;
                    Some((rank(tag, row, &lower)?, tag, row))
                })
                .collect();
        found.sort_by_key(|&(rank, tag, _)| (rank, tag));
        found
            .into_iter()
            .take(MAX_MATCHES)
            .map(|(_, tag, row)| element_match(tag, row, present(tag)))
            .collect()
    }

    /// The Private Creators reserved at the target, in file order.
    pub fn creators(&self, workspace: &Workspace) -> Vec<ReservedCreator> {
        let Some(set) = self.data_set(workspace) else {
            return Vec::new();
        };
        set.elements
            .iter()
            .filter_map(|element| {
                let (group, number) = ((element.tag >> 16) as u16, element.tag & 0xFFFF);
                if group % 2 == 0 || !(0x10..=0xFF).contains(&number) {
                    return None;
                }
                let Value::Bytes(bytes) = &element.value else {
                    return None;
                };
                let creator = creator_text(bytes);
                (!creator.is_empty()).then_some(ReservedCreator {
                    creator,
                    group,
                    reservation: element.tag,
                })
            })
            .collect()
    }

    /// Where a new private element of `creator` in `group` goes at the
    /// target: see [`private_slot`].
    pub fn private_slot(
        &self,
        workspace: &Workspace,
        group: u16,
        creator: &str,
    ) -> Result<PrivateSlot, PrivateSlotError> {
        let empty = DataSet::default();
        private_slot(self.data_set(workspace).unwrap_or(&empty), group, creator)
    }

    /// The reservation `tag`, (gggg,00xx), of `creator` at the target: LO,
    /// the creator's text, padding trimmed, in the file's character set and
    /// padded to even length with a space. Refused when the creator is not
    /// a valid LO value in that character set.
    pub fn reservation_element(
        &self,
        tag: u32,
        creator: &str,
    ) -> Result<Element, PrivateSlotError> {
        let creator = creator_text(creator.as_bytes());
        if let Validity::Blocked(blocked) = validate::check("LO", "1", &self.charset, &creator) {
            return Err(PrivateSlotError::BadCreator {
                reason: blocked.reason,
            });
        }
        let mut bytes =
            validate::encode("LO", &creator, &self.charset, self.order).map_err(|failure| {
                PrivateSlotError::BadCreator {
                    reason: format!("{failure}."),
                }
            })?;
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        let mut element = self.new_element(tag, "LO");
        element.length = Length::Defined(bytes.len() as u32);
        element.value = Value::Bytes(bytes);
        Ok(element)
    }

    /// A new, empty element `tag` with `vr`, as the file writes it: an
    /// implicit header in an implicit VR file, otherwise the explicit
    /// header `vr` takes. A sequence has no items.
    pub fn new_element(&self, tag: u32, vr: &str) -> Element {
        let vr = vr_of(vr);
        let form = if !self.explicit_vr {
            HeaderForm::Implicit
        } else if vr.is_long_header() {
            HeaderForm::Explicit32 { reserved: [0, 0] }
        } else {
            HeaderForm::Explicit16
        };
        let (length, value) = if vr == Vr::SQ {
            (
                Length::Defined(0),
                Value::Sequence(Sequence {
                    items: Vec::new(),
                    delimiter_length: None,
                }),
            )
        } else {
            (Length::Defined(0), Value::Bytes(Vec::new()))
        };
        Element {
            tag,
            vr,
            form,
            length,
            value,
            private_creator: None,
            offset: 0,
        }
    }
}

/// `vr` as the two bytes of a header.
fn vr_of(vr: &str) -> Vr {
    let bytes = vr.as_bytes();
    Vr([
        bytes.first().copied().unwrap_or(b'U'),
        bytes.get(1).copied().unwrap_or(b'N'),
    ])
}

fn element_match(
    tag: u32,
    row: &sigiledit_standard::schema::Element,
    present: bool,
) -> ElementMatch {
    ElementMatch {
        tag,
        tag_text: tag_text(tag),
        name: row.name.clone(),
        keyword: row.keyword.clone(),
        vrs: row.vr.clone(),
        vm: row.vm.clone(),
        retired: row.retired,
        present,
    }
}

/// The target line for the item at `item` of `file`: each sequence's name
/// and the item's number from 1, outermost first.
fn target_text(workspace: &Workspace, file: &DicomFile, item: &NodePath) -> String {
    let mut data_set = &file.body;
    let mut parts = Vec::with_capacity(item.levels.len());
    for level in &item.levels {
        let Some(element) = data_set.elements.get(level.element) else {
            break;
        };
        let name = naming(element, workspace.private_dictionaries()).name;
        let index = level.item.unwrap_or_default();
        parts.push(format!("{name} [{}]", index + 1));
        match &element.value {
            Value::Sequence(sequence) if index < sequence.items.len() => {
                data_set = &sequence.items[index].data_set;
            }
            _ => break,
        }
    }
    format!("Into: {}", parts.join(" › "))
}

impl Workspace {
    /// Where an element added to `file` goes, with `selected` the row
    /// selected in the tag tree: the item a selected element is in, or a
    /// selected item itself; the body's top level when nothing is selected,
    /// a top-level element is, or the selection is in the File Meta
    /// Information. A selected sequence's element is in the data set that
    /// holds it, so adding goes beside it, not into its items.
    ///
    /// Refused for a deflated file, an item an edit cannot address, and an
    /// item inside a sequence stored as UN.
    pub fn add_target(
        &self,
        file: FileId,
        selected: Option<&NodePath>,
    ) -> Result<AddTarget, NotAddable> {
        let open = self.get(file).ok_or(NotAddable::NotFound)?;
        let dicom = &open.file;
        if dicom.transfer_syntax.deflated {
            return Err(NotAddable::Deflated);
        }
        let item = match selected {
            Some(node) if node.part == Part::Body => {
                if node.is_item() {
                    Some(node.clone())
                } else {
                    node.parent()
                }
            }
            _ => None,
        };
        let (steps, text) = match &item {
            None => (Vec::new(), TOP_LEVEL.to_owned()),
            Some(item) => {
                item.item(dicom).ok_or(NotAddable::NotFound)?;
                let mut data_set = &dicom.body;
                for level in &item.levels {
                    let element = data_set
                        .elements
                        .get(level.element)
                        .ok_or(NotAddable::NotFound)?;
                    if element.vr != Vr::SQ {
                        return Err(NotAddable::NotASequence);
                    }
                    match &element.value {
                        Value::Sequence(sequence) => {
                            data_set = &sequence.items[level.item.unwrap_or_default()].data_set;
                        }
                        _ => return Err(NotAddable::NotFound),
                    }
                }
                let steps = item.item_steps(dicom).ok_or(NotAddable::NotAddressable)?;
                (steps, target_text(self, dicom, item))
            }
        };
        Ok(AddTarget {
            file,
            item,
            steps,
            charset: charset_of(dicom),
            order: dicom.transfer_syntax.byte_order,
            explicit_vr: dicom.transfer_syntax.explicit_vr,
            text,
        })
    }

    /// Adds the standard element `tag` at `target`, empty (zero length) and
    /// in tag order, with `vr`, which must be one the bundled dictionary
    /// gives it, as one [`CommandKind::AddElement`] command asked for by
    /// `source`, and returns it. Refused, changing nothing, for a tag the
    /// panel does not offer (see [`AddError::NotOffered`]), one already at
    /// the target, another VR, and when the file refuses the element (in a
    /// file loaded header-first, after Pixel Data). Nothing is written to
    /// disk.
    pub fn add_element(
        &mut self,
        target: &AddTarget,
        tag: u32,
        vr: &str,
        source: Source,
    ) -> Result<&Command, AddError> {
        self.get(target.file)
            .ok_or(AddError::FileNotOpen(target.file))?;
        let row = sigiledit_standard::element(tag)
            .filter(|row| offered_tag(tag, row).is_some())
            .ok_or(AddError::NotOffered(tag))?;
        if !row.vr.iter().any(|allowed| allowed == vr) {
            return Err(AddError::WrongVr {
                tag,
                vr: vr.to_owned(),
                allowed: row.vr.clone(),
            });
        }
        if target.data_set(self).is_none() {
            return Err(AddError::NotAddable(NotAddable::NotFound));
        }
        if target.holds(self, tag) {
            return Err(AddError::AlreadyPresent(tag));
        }
        let edit = Edit::InsertElement {
            file: target.file,
            path: target.path(tag),
            element: target.new_element(tag, vr),
        };
        self.apply(CommandKind::AddElement, vec![edit], source)
            .map_err(AddError::Apply)
    }

    /// Adds an empty private element of `creator` in the odd `group` at
    /// `target`, with `vr`, at the place [`private_slot`] gives: when the
    /// creator has no block there, its reservation (LO, the creator's text
    /// in the file's character set) is added first. Both are one
    /// [`CommandKind::AddPrivateElement`] command asked for by `source`,
    /// listed as two lines, and one undo. Refused, changing nothing, when
    /// there is no free block or number, the group is not private, the
    /// creator cannot be stored, or the VR is not one PS3.5 defines. Nothing
    /// is written to disk.
    pub fn add_private_element(
        &mut self,
        target: &AddTarget,
        group: u16,
        creator: &str,
        vr: &str,
        source: Source,
    ) -> Result<&Command, AddError> {
        self.get(target.file)
            .ok_or(AddError::FileNotOpen(target.file))?;
        if sigiledit_standard::vr::rule(vr).is_none() {
            return Err(AddError::UnknownVr(vr.to_owned()));
        }
        if target.data_set(self).is_none() {
            return Err(AddError::NotAddable(NotAddable::NotFound));
        }
        let slot = target.private_slot(self, group, creator)?;
        let mut edits = Vec::with_capacity(2);
        if let Some(reservation) = slot.reservation {
            edits.push(Edit::InsertElement {
                file: target.file,
                path: target.path(reservation),
                element: target.reservation_element(reservation, creator)?,
            });
        }
        edits.push(Edit::InsertElement {
            file: target.file,
            path: target.path(slot.element),
            element: target.new_element(slot.element, vr),
        });
        self.apply(CommandKind::AddPrivateElement, edits, source)
            .map_err(AddError::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Change;
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{file as tree_file, sq, text};
    use crate::workspace::Location;
    use sigiledit_dicom::TransferSyntax;

    const ID: FileId = FileId(0);
    const INSTITUTION: u32 = 0x0008_0080;
    const BEAMS: u32 = 0x300A_00B0;
    const CONTROL_POINTS: u32 = 0x300A_0111;
    const GANTRY_ANGLE: u32 = 0x300A_011E;

    fn workspace(file: DicomFile) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: vec![Loaded {
                location: Location::Disk("/p/a.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    fn beams() -> NodePath {
        NodePath::top(Part::Body, 3, BEAMS)
    }

    /// The first control point of the first beam.
    fn control_point() -> NodePath {
        beams()
            .item_at(0)
            .unwrap()
            .element_at(1, CONTROL_POINTS)
            .unwrap()
            .item_at(0)
            .unwrap()
    }

    fn top(workspace: &Workspace) -> AddTarget {
        workspace.add_target(ID, None).unwrap()
    }

    fn names(matches: &[ElementMatch]) -> Vec<&str> {
        matches.iter().map(|m| m.name.as_str()).collect()
    }

    // @req-4.7 @unit: "Insti" offers Institution Name (0008,0080), LO.
    #[test]
    fn insti_offers_institution_name_with_its_tag_and_vr() {
        let workspace = workspace(tree_file());
        let matches = top(&workspace).matches(&workspace, "Insti");
        let institution = matches
            .iter()
            .find(|m| m.tag == INSTITUTION)
            .expect("Institution Name is offered");
        assert_eq!(institution.tag_text, "(0008,0080)");
        assert_eq!(institution.name, "Institution Name");
        assert_eq!(institution.vr_text(), "LO");
        assert!(!institution.present && !institution.retired);
        // Prefixes first, in tag order: Institution Name is the first.
        assert_eq!(matches[0].tag, INSTITUTION);
        assert!(matches.len() <= MAX_MATCHES);
        // Case is ignored; a blank query lists nothing.
        assert_eq!(
            top(&workspace).matches(&workspace, "INSTITUTIONNAME")[0].tag,
            INSTITUTION
        );
        assert!(top(&workspace).matches(&workspace, "  ").is_empty());
    }

    #[test]
    fn an_exact_match_comes_before_prefixes_and_contained_ones() {
        let workspace = workspace(tree_file());
        let matches = top(&workspace).matches(&workspace, "gantry angle");
        assert_eq!(matches[0].name, "Gantry Angle");
        let ranks: Vec<bool> = matches
            .iter()
            .map(|m| m.name.to_lowercase().starts_with("gantry angle"))
            .collect();
        // Every prefix match comes before any match that only contains it.
        let first_contained = ranks.iter().position(|p| !p).unwrap_or(ranks.len());
        assert!(ranks[first_contained..].iter().all(|p| !p), "{matches:?}");
    }

    // @req-4.7 @unit: a whole tag, a repeating group's and a retired one.
    #[test]
    fn a_typed_tag_a_repeating_group_and_a_retired_element_are_offered() {
        let workspace = workspace(tree_file());
        let target = top(&workspace);
        for query in ["00080080", "0008,0080", "(0008,0080)", "(0008,0080"] {
            let matches = target.matches(&workspace, query);
            assert_eq!(matches[0].tag, INSTITUTION, "{query}");
        }
        assert_eq!(target.matches(&workspace, "00080080").len(), 1);
        // (60xx,3000) Overlay Data, reached only by its whole tag.
        let overlay = target.matches(&workspace, "(6000,3000)");
        assert_eq!(names(&overlay), ["Overlay Data"]);
        assert_eq!(overlay[0].tag_text, "(6000,3000)");
        assert!(
            target
                .matches(&workspace, "overlay data")
                .iter()
                .all(|m| m.tag != 0x6000_3000)
        );
        // (0008,0010) Recognition Code is retired.
        let retired = target.matches(&workspace, "(0008,0010)");
        assert_eq!(names(&retired), ["Recognition Code"]);
        assert!(retired[0].retired);
    }

    // @req-4.7 @unit: File Meta, group lengths, items and Pixel Data are
    // never offered.
    #[test]
    fn meta_group_lengths_items_and_pixel_data_are_never_offered() {
        let workspace = workspace(tree_file());
        let target = top(&workspace);
        for tag in [
            "(0002,0010)",
            "(0008,0000)",
            "(FFFE,E000)",
            "(7FE0,0010)",
            "(7FE0,0008)",
        ] {
            assert!(target.matches(&workspace, tag).is_empty(), "{tag}");
        }
        for query in [
            "transfer syntax uid",
            "pixel data",
            "item delimitation",
            "0002",
        ] {
            let matches = target.matches(&workspace, query);
            assert!(
                matches.iter().all(|m| m.tag >> 16 != 0x0002
                    && m.tag & 0xFFFF != 0
                    && !is_pixel_tag(m.tag)
                    && !m.vrs.is_empty()),
                "{query}: {matches:?}"
            );
        }
        // Nor can they be added by tag.
        let mut workspace = workspace;
        for (tag, vr) in [(0x0002_0013, "SH"), (0x7FE0_0010, "OW"), (0xFFFE_E000, "")] {
            assert_eq!(
                workspace.add_element(&target, tag, vr, Source::User),
                Err(AddError::NotOffered(tag))
            );
        }
    }

    // @req-4.7 @unit: an element already there is present, at the top level
    // and two items down; the same tag elsewhere is not.
    #[test]
    fn an_element_already_at_the_target_is_present_and_elsewhere_is_not() {
        let workspace = workspace(tree_file());
        let top = top(&workspace);
        let name = top.matches(&workspace, "(0010,0010)");
        assert!(name[0].present);
        let deep = workspace.add_target(ID, Some(&control_point())).unwrap();
        assert!(deep.matches(&workspace, "(300A,011E)")[0].present);
        assert!(!deep.matches(&workspace, "(0010,0010)")[0].present);
        assert!(!top.matches(&workspace, "(300A,011E)")[0].present);
        // The second beam has no control points: Gantry Angle is not there.
        let second = workspace
            .add_target(ID, Some(&beams().item_at(1).unwrap()))
            .unwrap();
        assert!(!second.matches(&workspace, "(300A,011E)")[0].present);
    }

    // @req-4.7 @unit: a row with two VRs lists both, and another is refused.
    #[test]
    fn a_row_with_several_vrs_lists_them_and_refuses_another() {
        let mut workspace = workspace(tree_file());
        let target = top(&workspace);
        // (0028,0106) Smallest Image Pixel Value.
        let smallest = target.matches(&workspace, "(0028,0106)");
        assert_eq!(smallest[0].vrs, ["US", "SS"]);
        assert_eq!(smallest[0].vr_text(), "US or SS");
        let before = workspace.get(ID).unwrap().file.clone();
        let refused = workspace
            .add_element(&target, 0x0028_0106, "OB", Source::User)
            .unwrap_err();
        assert_eq!(
            refused.to_string(),
            "(0028,0106) is US or SS, not OB. Nothing was added."
        );
        assert_eq!(workspace.get(ID).unwrap().file, before);
        let command = workspace
            .add_element(&target, 0x0028_0106, "SS", Source::User)
            .unwrap();
        let [Change::InsertElement { element, .. }] = command.changes.as_slice() else {
            panic!("one insertion");
        };
        assert_eq!(element.vr, Vr(*b"SS"));
    }

    // @req-4.7 @unit: the target line names the place.
    #[test]
    fn the_target_line_names_the_top_level_or_the_items() {
        let workspace = workspace(tree_file());
        assert_eq!(top(&workspace).text, "Into: top level");
        let deep = workspace.add_target(ID, Some(&control_point())).unwrap();
        assert_eq!(
            deep.text,
            "Into: Beam Sequence [1] › Control Point Sequence [1]"
        );
        assert_eq!(
            deep.steps,
            [
                PathStep {
                    sequence: BEAMS,
                    item: 0
                },
                PathStep {
                    sequence: CONTROL_POINTS,
                    item: 0
                },
            ]
        );
        // An element in the item names the same item.
        let angle = control_point().element_at(0, GANTRY_ANGLE).unwrap();
        assert_eq!(workspace.add_target(ID, Some(&angle)).unwrap(), deep);
        // The second beam.
        let second = workspace
            .add_target(ID, Some(&beams().item_at(1).unwrap()))
            .unwrap();
        assert_eq!(second.text, "Into: Beam Sequence [2]");
        // A top-level element, a sequence and a meta row go to the top level.
        for node in [
            NodePath::top(Part::Body, 1, 0x0010_0010),
            beams(),
            NodePath::top(Part::Meta, 0, 0x0002_0010),
        ] {
            let target = workspace.add_target(ID, Some(&node)).unwrap();
            assert_eq!(target.item, None, "{node:?}");
            assert!(target.steps.is_empty());
        }
    }

    #[test]
    fn deflated_unaddressable_un_and_missing_places_are_refused() {
        let mut deflated = tree_file();
        deflated.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2.1.99");
        assert_eq!(
            workspace(deflated).add_target(ID, None),
            Err(NotAddable::Deflated)
        );

        // A second Beam Sequence: an ElementPath reaches only the first.
        let mut repeated = tree_file();
        repeated
            .body
            .elements
            .push(sq(BEAMS, vec![vec![text(0x300A_00C0, b"IS", b"3 ")]]));
        let late = NodePath::top(Part::Body, 4, BEAMS).item_at(0).unwrap();
        assert_eq!(
            workspace(repeated).add_target(ID, Some(&late)),
            Err(NotAddable::NotAddressable)
        );

        // Inside a sequence stored as UN.
        let mut un = tree_file();
        let mut unknown = sq(0x0009_1010, vec![vec![text(0x0028_0010, b"US", &[0, 2])]]);
        unknown.vr = Vr::UN;
        un.body.elements.push(unknown);
        let inside = NodePath::top(Part::Body, 4, 0x0009_1010)
            .item_at(0)
            .unwrap();
        assert_eq!(
            workspace(un).add_target(ID, Some(&inside)),
            Err(NotAddable::NotASequence)
        );

        let workspace = workspace(tree_file());
        assert_eq!(
            workspace.add_target(ID, Some(&beams().item_at(5).unwrap())),
            Err(NotAddable::NotFound)
        );
        assert_eq!(
            workspace.add_target(FileId(9), None),
            Err(NotAddable::NotFound)
        );
    }

    #[test]
    fn a_new_element_has_the_header_its_file_writes_and_no_value() {
        let workspace = workspace(tree_file());
        let target = top(&workspace);
        let lo = target.new_element(INSTITUTION, "LO");
        assert_eq!(lo.form, HeaderForm::Explicit16);
        assert_eq!(lo.length, Length::Defined(0));
        assert_eq!(lo.value, Value::Bytes(Vec::new()));
        assert_eq!(
            target.new_element(0x0009_1000, "UN").form,
            HeaderForm::Explicit32 { reserved: [0, 0] }
        );
        let sequence = target.new_element(0x0008_1115, "SQ");
        assert_eq!(sequence.form, HeaderForm::Explicit32 { reserved: [0, 0] });
        assert_eq!(
            sequence.value,
            Value::Sequence(Sequence {
                items: Vec::new(),
                delimiter_length: None
            })
        );
        let mut implicit = tree_file();
        implicit.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2");
        let implicit = workspace_with(implicit);
        let target = implicit.add_target(ID, None).unwrap();
        assert_eq!(
            target.new_element(INSTITUTION, "LO").form,
            HeaderForm::Implicit
        );
    }

    fn workspace_with(file: DicomFile) -> Workspace {
        workspace(file)
    }

    // @req-4.7 @unit: added empty in tag order at the top level; only the
    // group length changes besides; undo gives the file back.
    #[test]
    fn an_element_is_added_empty_in_tag_order_and_undo_removes_it() {
        let mut file = tree_file();
        // A group length, which grows with the added element.
        file.body
            .elements
            .insert(0, text(0x0008_0000, b"UL", &[10, 0, 0, 0]));
        let mut workspace = workspace(file.clone());
        let target = top(&workspace);
        let command = workspace
            .add_element(&target, INSTITUTION, "LO", Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddElement);
        assert_eq!(command.description.title, "Add Institution Name");
        assert_eq!(command.description.lines.len(), 1);
        assert!(
            command.description.lines[0]
                .text
                .starts_with("Institution Name: (absent) → "),
            "{:?}",
            command.description.lines
        );
        let edited = workspace.get(ID).unwrap().file.clone();
        let tags: Vec<u32> = edited.body.elements.iter().map(|e| e.tag).collect();
        assert_eq!(
            tags,
            [
                0x0008_0000,
                0x0008_0005,
                INSTITUTION,
                0x0010_0010,
                0x0010_0010,
                BEAMS
            ]
        );
        // 8 bytes of header, no value.
        assert_eq!(
            edited.body.elements[0].value,
            Value::Bytes(18u32.to_le_bytes().to_vec())
        );
        // Nothing else changed.
        let mut expected = file.clone();
        expected.body.elements[0] = edited.body.elements[0].clone();
        expected
            .body
            .elements
            .insert(2, target.new_element(INSTITUTION, "LO"));
        assert_eq!(edited, expected);
        assert!(workspace.is_pending(ID, &ElementPath::top(INSTITUTION)));

        // Already there now.
        assert_eq!(
            workspace.add_element(&target, INSTITUTION, "LO", Source::User),
            Err(AddError::AlreadyPresent(INSTITUTION))
        );
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);
        workspace.redo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, edited);
    }

    // @req-4.7 @unit: two items down, in tag order; the enclosing lengths
    // follow, and undo gives the file back.
    #[test]
    fn an_element_is_added_two_items_down_and_undone() {
        let mut file = tree_file();
        // Defined lengths on the way, which the file keeps exact.
        let Value::Sequence(beams) = &mut file.body.elements[3].value else {
            panic!("the beam sequence");
        };
        let Value::Sequence(points) = &mut beams.items[0].data_set.elements[1].value else {
            panic!("the control points");
        };
        // 8 + 6 bytes of Gantry Angle.
        points.items[0].length = Length::Defined(14);
        let mut workspace = workspace(file.clone());
        let target = workspace.add_target(ID, Some(&control_point())).unwrap();
        // (300A,0112) Control Point Index goes before Gantry Angle.
        let command = workspace
            .add_element(&target, 0x300A_0112, "IS", Source::Agent)
            .unwrap()
            .clone();
        assert_eq!(command.source, Source::Agent);
        assert_eq!(
            command.description.title,
            "Add Control Point Index [beam 1, cp 1]"
        );
        let [Change::InsertElement { index, path, .. }] = command.changes.as_slice() else {
            panic!("one insertion");
        };
        assert_eq!(*index, 0);
        assert_eq!(*path, target.path(0x300A_0112));
        let edited = workspace.get(ID).unwrap().file.clone();
        let Value::Sequence(beams) = &edited.body.elements[3].value else {
            panic!("the beam sequence");
        };
        let Value::Sequence(points) = &beams.items[0].data_set.elements[1].value else {
            panic!("the control points");
        };
        let item = &points.items[0];
        assert_eq!(item.length, Length::Defined(22));
        let tags: Vec<u32> = item.data_set.elements.iter().map(|e| e.tag).collect();
        assert_eq!(tags, [0x300A_0112, GANTRY_ANGLE]);
        assert!(element_at(&edited, &target.path(0x300A_0112)).is_some());
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);
    }

    #[test]
    fn an_empty_sequence_can_be_added() {
        let mut workspace = workspace(tree_file());
        let target = top(&workspace);
        let command = workspace
            .add_element(&target, 0x0008_1115, "SQ", Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.description.title, "Add Referenced Series Sequence");
        let element = element_at(
            &workspace.get(ID).unwrap().file,
            &ElementPath::top(0x0008_1115),
        )
        .unwrap();
        assert!(matches!(&element.value, Value::Sequence(s) if s.items.is_empty()));
    }

    /// The tree file with "SIGIL CORPUS 1.0" reserving block 0x10 of group
    /// 0009, and one element in it, named by it as the parser names it.
    fn with_private_block() -> DicomFile {
        let mut file = tree_file();
        file.body
            .elements
            .insert(1, text(0x0009_0010, b"LO", b"SIGIL CORPUS 1.0"));
        file.body.elements.insert(
            2,
            Element {
                private_creator: Some("SIGIL CORPUS 1.0".to_owned()),
                ..text(0x0009_1001, b"LO", b"VALUE ")
            },
        );
        file
    }

    // @req-4.7 @unit: a new creator's reservation and its element are one
    // command, two lines, one undo.
    #[test]
    fn a_new_creator_and_its_element_are_one_command_of_two_lines() {
        let file = with_private_block();
        let mut workspace = workspace(file.clone());
        let target = top(&workspace);
        assert_eq!(
            target.creators(&workspace),
            [ReservedCreator {
                creator: "SIGIL CORPUS 1.0".to_owned(),
                group: 0x0009,
                reservation: 0x0009_0010,
            }]
        );
        let command = workspace
            .add_private_element(&target, 0x0009, "SIGIL TEST", "UN", Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddPrivateElement);
        assert_eq!(command.description.title, "Add private element (0009,1100)");
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "Private Creator: (absent) → SIGIL TEST",
                "Private: (absent) → (empty)"
            ]
        );
        let edited = workspace.get(ID).unwrap().file.clone();
        let reservation = edited.body.get(0x0009_0011).unwrap();
        assert_eq!(reservation.value, Value::Bytes(b"SIGIL TEST".to_vec()));
        assert_eq!(reservation.vr, Vr::LO);
        let element = edited.body.get(0x0009_1100).unwrap();
        assert_eq!(element.private_creator.as_deref(), Some("SIGIL TEST"));
        assert_eq!(element.vr, Vr::UN);
        let tags: Vec<u32> = edited.body.elements.iter().map(|e| e.tag).collect();
        assert_eq!(
            tags,
            [
                0x0008_0005,
                0x0009_0010,
                0x0009_0011,
                0x0009_1001,
                0x0009_1100,
                0x0010_0010,
                0x0010_0010,
                BEAMS
            ]
        );
        assert_eq!(workspace.pending().len(), 1);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);
        assert!(workspace.pending().is_empty());

        // An existing creator adds one element in its block, one line.
        let command = workspace
            .add_private_element(&target, 0x0009, "SIGIL CORPUS 1.0", "LO", Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.description.lines.len(), 1);
        assert_eq!(command.description.title, "Add private element (0009,1000)");
        let added = workspace
            .get(ID)
            .unwrap()
            .file
            .body
            .get(0x0009_1000)
            .unwrap()
            .clone();
        assert_eq!(added.private_creator.as_deref(), Some("SIGIL CORPUS 1.0"));
    }

    #[test]
    fn an_odd_length_creator_is_padded_and_a_private_element_goes_into_an_item() {
        let mut workspace = workspace(tree_file());
        let target = workspace.add_target(ID, Some(&control_point())).unwrap();
        workspace
            .add_private_element(&target, 0x3007, "ODD", "DS", Source::User)
            .unwrap();
        let file = &workspace.get(ID).unwrap().file;
        let reservation = element_at(file, &target.path(0x3007_0010)).unwrap();
        assert_eq!(reservation.value, Value::Bytes(b"ODD ".to_vec()));
        let element = element_at(file, &target.path(0x3007_1000)).unwrap();
        assert_eq!(element.private_creator.as_deref(), Some("ODD"));
    }

    // @req-4.7 @unit: a refused private add changes nothing.
    #[test]
    fn a_refused_private_add_leaves_the_workspace_unchanged() {
        let mut file = tree_file();
        for block in 0x10..=0xFFu32 {
            file.body.elements.push(text(
                0x0009_0000 | block,
                b"LO",
                format!("C{block:02X}").as_bytes(),
            ));
        }
        file.body.elements.sort_by_key(|e| e.tag);
        let mut workspace = workspace(file.clone());
        let target = top(&workspace);
        for (group, creator, vr, error) in [
            (
                0x0009,
                "NEW",
                "UN",
                AddError::Slot(PrivateSlotError::NoFreeBlock { group: 0x0009 }),
            ),
            (
                0x0008,
                "NEW",
                "UN",
                AddError::Slot(PrivateSlotError::BadGroup { group: 0x0008 }),
            ),
            (0x0011, "NEW", "XX", AddError::UnknownVr("XX".to_owned())),
        ] {
            assert_eq!(
                workspace.add_private_element(&target, group, creator, vr, Source::User),
                Err(error)
            );
        }
        // A creator the character set cannot hold, or too long for LO.
        for creator in ["山田", &"A".repeat(65)] {
            assert!(matches!(
                workspace.add_private_element(&target, 0x0011, creator, "UN", Source::User),
                Err(AddError::Slot(PrivateSlotError::BadCreator { .. }))
            ));
        }
        assert_eq!(workspace.get(ID).unwrap().file, file);
        assert!(workspace.pending().is_empty());
        assert!(workspace.original(ID).is_none());
    }

    #[test]
    fn a_tag_after_pixel_data_not_loaded_is_refused_by_the_file() {
        let mut file = tree_file();
        file.body.elements.push(Element {
            tag: 0x7FE0_0010,
            vr: Vr::OW,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length: Length::Defined(8),
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        });
        let mut workspace = workspace(file.clone());
        let target = top(&workspace);
        // (FFFA,FFFA) Digital Signatures Sequence sorts after Pixel Data.
        let refused = workspace
            .add_element(&target, 0xFFFA_FFFA, "SQ", Source::User)
            .unwrap_err();
        assert!(matches!(refused, AddError::Apply(_)), "{refused:?}");
        assert!(refused.to_string().ends_with("Nothing was added."));
        assert_eq!(workspace.get(ID).unwrap().file, file);
    }
}
