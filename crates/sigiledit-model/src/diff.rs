// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Compare files (requirement 3.6): two files, or one file before and after
//! its pending edits, element by element. Read-only: nothing here changes a
//! file or writes anything.
//!
//! - **Alignment.** The File Meta Information is compared with the File Meta
//!   Information, and the body with the body. In each data set an element
//!   is known by its tag and its occurrence, so the k-th element with a tag
//!   pairs with the k-th on the other side. Items of a sequence on both
//!   sides pair by position, and each pair is compared the same way; an item
//!   beyond the shorter side is one *Added* or *Removed* item row, with its
//!   elements beneath it under the same status.
//! - **Order.** Rows are in tag order, then occurrence: for a valid file,
//!   the order the file holds its elements.
//! - **What differs.** An element on both sides is *Changed* when its shown
//!   VR differs or its value does. Text values are compared as they are
//!   shown: decoded, with each value's padding trimmed as the Value column
//!   trims it, so padding is never a change and the same bytes in two
//!   character sets differ. A text that does not decode is compared by its
//!   bytes without trailing padding instead. Other values are compared byte
//!   for byte, numbers in one byte order. A value is compared whole, even where it is shown cut or
//!   summarized. Pixel Data not read (header-first) is compared by its
//!   length, encapsulation and frame count: its bytes are never read here.
//!   When those differ it is *Changed*; when they match it is *Not
//!   compared*, not *Same*, as the pixels may still differ, and it is no
//!   difference. A file compared before and after its pending edits has
//!   its Pixel Data *Same*: no edit changes it, and both sides are read
//!   from the one file.
//!   A sequence on both sides is never a difference itself: its differences
//!   are in its items.
//! - **Group lengths** (gggg,0000), at any depth and in any group, are left
//!   out: an edit changes them as a side effect, and they are not
//!   differences the user made.
//! - **Counting.** Each *Changed* row counts as one difference, and each
//!   *Added* or *Removed* row that is not beneath another: a removed item is
//!   one difference, not one per element.
//! - **Values** are drawn by [`value_text`], as the tag tree draws them, so
//!   large values show only their summary. A side the element is absent
//!   from is `None`, and reads [`ABSENT`]; a zero-length value reads
//!   *(empty)*.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use sigiledit_dicom::{ByteOrder, DataSet, DicomFile, Element, Item, Value};

use crate::edits::EditSource;
use crate::tags::path::{NodePath, Part, part_of};
use crate::tags::private_dict::PrivateDictionaries;
use crate::tags::rows::{Naming, TagRowKind, naming, shown_vr, tag_text};
use crate::tags::value::{
    ValueContext, ValueContexts, ValueKind, full_text, is_pixel_tag, is_text_vr, value_text,
};
use crate::tree::labels::count_text;
use crate::workspace::{FileId, Workspace};

/// What a side reads when the element is not in that file.
pub const ABSENT: &str = "(absent)";

/// The short names of the sequences an element's place is written with, as
/// in *Gantry Angle [beam 1, cp 1]*. Any other sequence uses its dictionary
/// name without *Sequence*, its first letter lower-cased.
const SHORT_LABELS: [(u32, &str); 8] = [
    (0x300A_00B0, "beam"),
    (0x300A_0111, "cp"),
    (0x300A_0070, "fraction group"),
    (0x3006_0020, "ROI"),
    (0x3006_0039, "ROI contour"),
    (0x3006_0040, "contour"),
    (0x300A_03A2, "ion beam"),
    (0x300A_03A8, "ion cp"),
];

/// What a comparison needs besides the two files.
#[derive(Clone, Copy, Debug)]
pub struct DiffOptions<'a> {
    /// The private dictionaries loaded this session, which name private
    /// elements and give the VR of implicit or UN ones, as in the tag tree.
    pub dictionaries: &'a PrivateDictionaries,
}

impl<'a> DiffOptions<'a> {
    /// Options naming private elements with `dictionaries`.
    pub fn new(dictionaries: &'a PrivateDictionaries) -> Self {
        DiffOptions { dictionaries }
    }
}

/// How a row's element compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffStatus {
    /// On both sides, and the same.
    Same,
    /// On both sides, with different values.
    Changed,
    /// On both sides, but its value read from neither: Pixel Data read
    /// header-first, alike in what was read (its length, encapsulation and
    /// frame count), its bytes not compared. Not a difference.
    NotCompared,
    /// Only in the second file, or only in the edited model.
    Added,
    /// Only in the first file.
    Removed,
}

impl DiffStatus {
    /// The status as a word: *Same*, *Changed*, *Not compared*, *Added* or
    /// *Removed*.
    pub fn label(self) -> &'static str {
        match self {
            DiffStatus::Same => "Same",
            DiffStatus::Changed => "Changed",
            DiffStatus::NotCompared => "Not compared",
            DiffStatus::Added => "Added",
            DiffStatus::Removed => "Removed",
        }
    }
}

/// One side of a row: the value as the tag tree shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSide {
    /// The Value cell's text.
    pub value: String,
    /// How it is drawn.
    pub kind: ValueKind,
}

/// One row of a comparison: an element, or an item only one side has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    /// How it compares.
    pub status: DiffStatus,
    /// An element, a sequence, or an item.
    pub kind: TagRowKind,
    /// The tag, `(gggg,eeee)`; for an item, its sequence's.
    pub tag: String,
    /// The dictionary name; for an item, its sequence's.
    pub name: String,
    /// The keyword; for an item, its sequence's.
    pub keyword: String,
    /// Where it is: each enclosing sequence's short name and item number,
    /// outermost first, such as `beam 1, cp 1`; for an item, the item
    /// itself last. Empty at the top level.
    pub place: String,
    /// The first file's side; `None` when the element is absent from it.
    pub left: Option<DiffSide>,
    /// The second file's side; `None` when the element is absent from it.
    pub right: Option<DiffSide>,
    /// Where it is in the first file, when it is there.
    pub left_path: Option<NodePath>,
    /// Where it is in the second file, when it is there.
    pub right_path: Option<NodePath>,
}

impl DiffRow {
    /// The name with its place in square brackets: *Gantry Angle [beam 1,
    /// cp 1]*, or the name alone at the top level.
    pub fn label(&self) -> String {
        if self.place.is_empty() {
            self.name.clone()
        } else {
            format!("{} [{}]", self.name, self.place)
        }
    }
}

/// A comparison of two files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// Every row, File Meta Information first, each data set in tag order.
    pub rows: Vec<DiffRow>,
    /// How many differences: see the module documentation.
    pub differences: usize,
}

impl Diff {
    /// The rows to show: with `differences_only`, those that are not the
    /// same in both, *Not compared* among them; otherwise all of them.
    pub fn visible(&self, differences_only: bool) -> impl Iterator<Item = &DiffRow> {
        self.rows
            .iter()
            .filter(move |row| !differences_only || row.status != DiffStatus::Same)
    }
}

/// Compares `left`, the first file, with `right`, the second.
pub fn diff(left: &DicomFile, right: &DicomFile, options: &DiffOptions) -> Diff {
    diff_files(left, right, options, false)
}

/// Compares `left` with `right`; `one_file` when both are read from the one
/// file, before and after its edits, so a value read from neither is the
/// same.
fn diff_files(left: &DicomFile, right: &DicomFile, options: &DiffOptions, one_file: bool) -> Diff {
    let mut walk = Walk {
        dictionaries: options.dictionaries,
        left: ValueContexts::of(left),
        right: ValueContexts::of(right),
        one_file,
        rows: Vec::new(),
        differences: 0,
    };
    for part in [Part::Meta, Part::Body] {
        walk.pair(
            part,
            (part_of(left, part), None),
            (part_of(right, part), None),
            &[],
        );
    }
    Diff {
        rows: walk.rows,
        differences: walk.differences,
    }
}

/// Compares the open file `file` as it is on disk, before its pending
/// edits (the first side), as `edits` keeps it, with the file in
/// `workspace`, after them (the second). `None` when the file is not open
/// or has no pending edit.
pub fn diff_edits(
    workspace: &Workspace,
    file: FileId,
    edits: &dyn EditSource,
    options: &DiffOptions,
) -> Option<Diff> {
    let after = &workspace.get(file)?.file;
    let before = edits.original_file(file)?;
    Some(diff_files(before, after, options, true))
}

/// Which file a one-sided row is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// A data set and, when it is an item's, that item's path.
type At<'a> = (&'a DataSet, Option<&'a NodePath>);

/// The path of the element at `index`, with `tag`, of the data set at `at`:
/// the top level of `part`, or an item.
fn path_of(part: Part, at: Option<&NodePath>, index: usize, tag: u32) -> NodePath {
    match at {
        None => NodePath::top(part, index, tag),
        Some(item) => item.element_at(index, tag).expect("an item path"),
    }
}

/// Whether `tag` is a group length (gggg,0000).
fn is_group_length(tag: u32) -> bool {
    tag & 0xFFFF == 0
}

/// The elements of `data_set` by tag and occurrence, in that order, each
/// with its index; group lengths left out.
fn keyed(data_set: &DataSet) -> BTreeMap<(u32, usize), usize> {
    let mut seen: BTreeMap<u32, usize> = BTreeMap::new();
    let mut keyed = BTreeMap::new();
    for (index, element) in data_set.elements.iter().enumerate() {
        if is_group_length(element.tag) {
            continue;
        }
        let occurrence = seen.entry(element.tag).or_default();
        keyed.insert((element.tag, *occurrence), index);
        *occurrence += 1;
    }
    keyed
}

/// The short name of the sequence `tag`, named `name` in the dictionary.
fn short_label(tag: u32, name: &str) -> String {
    if let Some((_, label)) = SHORT_LABELS.iter().find(|(known, _)| *known == tag) {
        return (*label).to_owned();
    }
    let base = name.strip_suffix(" Sequence").unwrap_or(name);
    let mut chars = base.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `place` with item `index` (from 0) of the sequence `tag`, named `name`.
pub(crate) fn item_place(place: &[String], tag: u32, name: &str, index: usize) -> Vec<String> {
    let mut place = place.to_vec();
    place.push(format!("{} {}", short_label(tag, name), index + 1));
    place
}

/// Whether the element is in an item, rather than at its part's top level.
fn is_nested(path: &NodePath) -> bool {
    path.levels.len() > 1
}

struct Walk<'a> {
    dictionaries: &'a PrivateDictionaries,
    left: ValueContexts,
    right: ValueContexts,
    /// Whether both sides are read from the one file.
    one_file: bool,
    rows: Vec<DiffRow>,
    differences: usize,
}

impl Walk<'_> {
    fn contexts(&self, side: Side) -> &ValueContexts {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    /// Compares two data sets of `part` at `place`.
    fn pair(&mut self, part: Part, left: At, right: At, place: &[String]) {
        let (left_set, left_at) = left;
        let (right_set, right_at) = right;
        let left_keys = keyed(left_set);
        let right_keys = keyed(right_set);
        let keys: BTreeSet<(u32, usize)> =
            left_keys.keys().chain(right_keys.keys()).copied().collect();
        for key @ (tag, _) in keys {
            match (left_keys.get(&key), right_keys.get(&key)) {
                (Some(&l), Some(&r)) => self.both(
                    part,
                    (&left_set.elements[l], path_of(part, left_at, l, tag)),
                    (&right_set.elements[r], path_of(part, right_at, r, tag)),
                    place,
                ),
                (Some(&l), None) => self.only(
                    Side::Left,
                    part,
                    &left_set.elements[l],
                    path_of(part, left_at, l, tag),
                    place,
                    true,
                ),
                (None, Some(&r)) => self.only(
                    Side::Right,
                    part,
                    &right_set.elements[r],
                    path_of(part, right_at, r, tag),
                    place,
                    true,
                ),
                (None, None) => {}
            }
        }
    }

    /// Compares an element both sides have.
    fn both(
        &mut self,
        part: Part,
        (left, left_path): (&Element, NodePath),
        (right, right_path): (&Element, NodePath),
        place: &[String],
    ) {
        let left_naming = naming(left, self.dictionaries);
        let right_naming = naming(right, self.dictionaries);
        let left_vr = shown_vr(left, &left_naming);
        let right_vr = shown_vr(right, &right_naming);
        let left_cx = self.left.get(part, is_nested(&left_path));
        let right_cx = self.right.get(part, is_nested(&right_path));
        let left_text = value_text(left, &left_vr, left_cx);
        let right_text = value_text(right, &right_vr, right_cx);

        if let (Value::Sequence(left_seq), Value::Sequence(right_seq)) = (&left.value, &right.value)
        {
            self.rows.push(DiffRow {
                status: DiffStatus::Same,
                kind: TagRowKind::Sequence,
                tag: tag_text(left.tag),
                name: left_naming.name.clone(),
                keyword: left_naming.keyword.clone(),
                place: place.join(", "),
                left: Some(side(left_text.value, left_text.kind)),
                right: Some(side(right_text.value, right_text.kind)),
                left_path: Some(left_path.clone()),
                right_path: Some(right_path.clone()),
            });
            let items = left_seq.items.len().max(right_seq.items.len());
            for index in 0..items {
                let inner = item_place(place, left.tag, &left_naming.name, index);
                let left_item = left_path.item_at(index).expect("an element path");
                let right_item = right_path.item_at(index).expect("an element path");
                match (left_seq.items.get(index), right_seq.items.get(index)) {
                    (Some(l), Some(r)) => self.pair(
                        part,
                        (&l.data_set, Some(&left_item)),
                        (&r.data_set, Some(&right_item)),
                        &inner,
                    ),
                    (Some(l), None) => self.only_item(
                        Side::Left,
                        part,
                        left,
                        &left_naming,
                        l,
                        left_item,
                        &inner,
                        true,
                    ),
                    (None, Some(r)) => self.only_item(
                        Side::Right,
                        part,
                        left,
                        &left_naming,
                        r,
                        right_item,
                        &inner,
                        true,
                    ),
                    (None, None) => {}
                }
            }
            return;
        }

        let changed =
            left_vr != right_vr || values_differ(left, right, &left_vr, left_cx, right_cx);
        if changed {
            self.differences += 1;
        }
        let kind = match (&left.value, &right.value) {
            (Value::Sequence(_), _) | (_, Value::Sequence(_)) => TagRowKind::Sequence,
            _ => TagRowKind::Element,
        };
        let unread = matches!(
            (&left.value, &right.value),
            (Value::NotLoaded, Value::NotLoaded)
        );
        self.rows.push(DiffRow {
            status: if changed {
                DiffStatus::Changed
            } else if unread && !self.one_file {
                DiffStatus::NotCompared
            } else {
                DiffStatus::Same
            },
            kind,
            tag: tag_text(left.tag),
            name: left_naming.name,
            keyword: left_naming.keyword,
            place: place.join(", "),
            left: Some(side(left_text.value, left_text.kind)),
            right: Some(side(right_text.value, right_text.kind)),
            left_path: Some(left_path),
            right_path: Some(right_path),
        });
    }

    /// An element only `from` has, and everything beneath it: *Removed* from
    /// the first file, *Added* in the second. `counted` when it is not
    /// beneath another such row.
    fn only(
        &mut self,
        from: Side,
        part: Part,
        element: &Element,
        path: NodePath,
        place: &[String],
        counted: bool,
    ) {
        let element_naming = naming(element, self.dictionaries);
        let vr = shown_vr(element, &element_naming);
        let cx = self.contexts(from).get(part, is_nested(&path));
        let text = value_text(element, &vr, cx);
        let kind = if text.items.is_some() {
            TagRowKind::Sequence
        } else {
            TagRowKind::Element
        };
        self.push_one(
            from,
            kind,
            element.tag,
            &element_naming,
            place.join(", "),
            side(text.value, text.kind),
            path.clone(),
            counted,
        );
        let Value::Sequence(sequence) = &element.value else {
            return;
        };
        for (index, item) in sequence.items.iter().enumerate() {
            let inner = item_place(place, element.tag, &element_naming.name, index);
            let item_path = path.item_at(index).expect("an element path");
            self.only_item(
                from,
                part,
                element,
                &element_naming,
                item,
                item_path,
                &inner,
                false,
            );
        }
    }

    /// An item of `sequence` only `from` has, at `place` (which ends with
    /// the item), and its elements beneath it.
    #[allow(clippy::too_many_arguments)]
    fn only_item(
        &mut self,
        from: Side,
        part: Part,
        sequence: &Element,
        sequence_naming: &Naming,
        item: &Item,
        path: NodePath,
        place: &[String],
        counted: bool,
    ) {
        let keys = keyed(&item.data_set);
        let count = count_text(keys.len(), "element", "elements");
        self.push_one(
            from,
            TagRowKind::Item,
            sequence.tag,
            sequence_naming,
            place.join(", "),
            side(count, ValueKind::Plain),
            path.clone(),
            counted,
        );
        for ((tag, _), index) in keys {
            let element_path = path.element_at(index, tag).expect("an item path");
            self.only(
                from,
                part,
                &item.data_set.elements[index],
                element_path,
                place,
                false,
            );
        }
    }

    /// Adds a row only `from` has.
    #[allow(clippy::too_many_arguments)]
    fn push_one(
        &mut self,
        from: Side,
        kind: TagRowKind,
        tag: u32,
        naming: &Naming,
        place: String,
        value: DiffSide,
        path: NodePath,
        counted: bool,
    ) {
        if counted {
            self.differences += 1;
        }
        let (status, left, right, left_path, right_path) = match from {
            Side::Left => (DiffStatus::Removed, Some(value), None, Some(path), None),
            Side::Right => (DiffStatus::Added, None, Some(value), None, Some(path)),
        };
        self.rows.push(DiffRow {
            status,
            kind,
            tag: tag_text(tag),
            name: naming.name.clone(),
            keyword: naming.keyword.clone(),
            place,
            left,
            right,
            left_path,
            right_path,
        });
    }
}

fn side(value: String, kind: ValueKind) -> DiffSide {
    DiffSide { value, kind }
}

/// Whether the values of `left` and `right`, both read as `vr`, differ.
fn values_differ(
    left: &Element,
    right: &Element,
    vr: &str,
    left_cx: &ValueContext,
    right_cx: &ValueContext,
) -> bool {
    match (&left.value, &right.value) {
        (Value::Bytes(a), Value::Bytes(b)) if is_text_vr(vr) && !is_pixel_tag(left.tag) => {
            let (a_text, b_text) = (
                full_text(vr, a, &left_cx.charset),
                full_text(vr, b, &right_cx.charset),
            );
            // Bytes that do not decode all read as U+FFFD: tell them apart
            // by the bytes themselves.
            let undecoded = a_text.contains(char::REPLACEMENT_CHARACTER)
                || b_text.contains(char::REPLACEMENT_CHARACTER);
            a_text != b_text || (undecoded && trim_padding(a) != trim_padding(b))
        }
        (Value::Bytes(a), Value::Bytes(b)) => {
            little_endian(vr, a, left_cx.order) != little_endian(vr, b, right_cx.order)
        }
        (Value::Encapsulated { fragments: a, .. }, Value::Encapsulated { fragments: b, .. }) => a
            .iter()
            .map(|fragment| &fragment.bytes)
            .ne(b.iter().map(|fragment| &fragment.bytes)),
        (Value::NotLoaded, Value::NotLoaded) => not_loaded_differ(left, right, left_cx, right_cx),
        (Value::Sequence(_), Value::Sequence(_)) => false,
        _ => true,
    }
}

/// Pixel Data not read: compared by where the files record it, its length,
/// encapsulation and frame count; anything else not read, by its length.
fn not_loaded_differ(
    left: &Element,
    right: &Element,
    left_cx: &ValueContext,
    right_cx: &ValueContext,
) -> bool {
    let info = |cx: &ValueContext, element: &Element| {
        cx.pixel_data.clone().filter(|info| info.tag == element.tag)
    };
    match (info(left_cx, left), info(right_cx, right)) {
        (Some(a), Some(b)) => {
            a.length != b.length
                || a.encapsulated != b.encapsulated
                || a.scanned_length != b.scanned_length
                || left_cx.frames != right_cx.frames
        }
        _ => left.length != right.length,
    }
}

/// `bytes` without trailing spaces and NULs.
fn trim_padding(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&b| b != b' ' && b != 0)
        .map_or(0, |at| at + 1);
    &bytes[..end]
}

/// A binary value of `vr` in little-endian byte order, so that two files
/// in different byte orders compare by their numbers.
fn little_endian<'a>(vr: &str, bytes: &'a [u8], order: ByteOrder) -> Cow<'a, [u8]> {
    if order == ByteOrder::Little {
        return Cow::Borrowed(bytes);
    }
    let size = match vr {
        "US" | "SS" | "OW" | "AT" => 2,
        "UL" | "SL" | "FL" | "OL" | "OF" => 4,
        "FD" | "SV" | "UV" | "OD" | "OV" => 8,
        _ => 0,
    };
    if size == 0 || !bytes.len().is_multiple_of(size) {
        return Cow::Borrowed(bytes);
    }
    Cow::Owned(
        bytes
            .chunks_exact(size)
            .flat_map(|chunk| chunk.iter().rev().copied())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::{file, sq, text};
    use crate::tags::value::{BINARY_SUMMARY_BYTES, EMPTY};
    use sigiledit_dicom::{ElementPath, Fragment, HeaderForm, Length, PixelDataInfo, Vr};

    fn compare(left: &DicomFile, right: &DicomFile) -> Diff {
        diff(left, right, &DiffOptions::new(&PrivateDictionaries::new()))
    }

    fn differing(diff: &Diff) -> Vec<(DiffStatus, String, String)> {
        diff.visible(true)
            .map(|row| (row.status, row.tag.clone(), row.label()))
            .collect()
    }

    fn row<'a>(diff: &'a Diff, tag: &str) -> &'a DiffRow {
        diff.rows
            .iter()
            .find(|row| row.tag == tag)
            .unwrap_or_else(|| panic!("a row for {tag}"))
    }

    fn value(side: &Option<DiffSide>) -> Option<&str> {
        side.as_ref().map(|side| side.value.as_str())
    }

    /// The fixture's body element at `index`, replaced by `element`.
    fn with_body(index: usize, element: Element) -> DicomFile {
        let mut file = file();
        file.body.elements[index] = element;
        file
    }

    /// The control point sequence of the fixture's first beam.
    fn first_beam_control_points(file: &mut DicomFile) -> &mut Vec<Item> {
        let Value::Sequence(beams) = &mut file.body.elements[3].value else {
            panic!("beams");
        };
        let Value::Sequence(points) = &mut beams.items[0].data_set.elements[1].value else {
            panic!("control points");
        };
        &mut points.items
    }

    #[test]
    fn identical_files_have_no_differences() {
        let diff = compare(&file(), &file());
        assert_eq!(diff.differences, 0);
        assert!(diff.rows.iter().all(|row| row.status == DiffStatus::Same));
        assert_eq!(diff.visible(true).count(), 0);
        // Meta first, then the body in tag order, nested elements beneath
        // their sequences.
        let tags: Vec<(&str, String)> = diff
            .rows
            .iter()
            .map(|row| (row.tag.as_str(), row.label()))
            .collect();
        assert_eq!(
            tags,
            [
                ("(0002,0010)", "Transfer Syntax UID".to_owned()),
                ("(0008,0005)", "Specific Character Set".to_owned()),
                ("(0010,0010)", "Patient's Name".to_owned()),
                ("(0010,0010)", "Patient's Name".to_owned()),
                ("(300A,00B0)", "Beam Sequence".to_owned()),
                ("(300A,00C0)", "Beam Number [beam 1]".to_owned()),
                ("(300A,0111)", "Control Point Sequence [beam 1]".to_owned()),
                ("(300A,011E)", "Gantry Angle [beam 1, cp 1]".to_owned()),
                ("(300A,00C0)", "Beam Number [beam 2]".to_owned()),
            ]
        );
        let beams = row(&diff, "(300A,00B0)");
        assert_eq!(beams.kind, TagRowKind::Sequence);
        assert_eq!(value(&beams.left), Some("2 items"));
    }

    #[test]
    fn a_changed_value_shows_both_sides_and_padding_is_not_a_change() {
        let mut changed = file();
        first_beam_control_points(&mut changed)[0].data_set.elements[0] =
            text(0x300A_011E, b"DS", b"179.0 ");
        let diff = compare(&file(), &changed);
        assert_eq!(diff.differences, 1);
        assert_eq!(
            differing(&diff),
            [(
                DiffStatus::Changed,
                "(300A,011E)".to_owned(),
                "Gantry Angle [beam 1, cp 1]".to_owned()
            )]
        );
        let angle = row(&diff, "(300A,011E)");
        assert_eq!(
            (value(&angle.left), value(&angle.right)),
            (Some("181.0"), Some("179.0"))
        );
        assert_eq!(angle.place, "beam 1, cp 1");
        // The paths name the element in each file.
        let path = angle.right_path.as_ref().unwrap();
        assert_eq!(
            path.element(&changed).unwrap().value,
            Value::Bytes(b"179.0 ".to_vec())
        );

        let mut padded = file();
        first_beam_control_points(&mut padded)[0].data_set.elements[0] =
            text(0x300A_011E, b"DS", b"181.0");
        assert_eq!(compare(&file(), &padded).differences, 0);
        let nul = with_body(0, text(0x0008_0005, b"CS", b"ISO_IR 100\0\0"));
        assert_eq!(compare(&file(), &nul).differences, 0);
    }

    #[test]
    fn padding_inside_or_before_text_values_is_not_a_change() {
        // Spaces around each of several values: the Value column shows both
        // sides the same, so they are the same.
        let left = with_body(1, text(0x0028_0030, b"DS", b"0.5\\0.5 "));
        let right = with_body(1, text(0x0028_0030, b"DS", b"0.5 \\ 0.5"));
        let diff = compare(&left, &right);
        assert_eq!(diff.differences, 0, "{:?}", differing(&diff));
        assert_eq!(row(&diff, "(0028,0030)").status, DiffStatus::Same);
        assert_eq!(value(&row(&diff, "(0028,0030)").left), Some("0.5\\0.5"));
        // A space before a number.
        let left = with_body(1, text(0x0020_0013, b"IS", b"7 "));
        let right = with_body(1, text(0x0020_0013, b"IS", b" 7"));
        assert_eq!(compare(&left, &right).differences, 0);
        // A real change still is one.
        let changed = with_body(1, text(0x0020_0013, b"IS", b" 8"));
        assert_eq!(compare(&left, &changed).differences, 1);
        // A UID padded with a NUL, against one with none.
        let left = with_body(1, text(0x0008_0018, b"UI", b"1.2.3\0"));
        let right = with_body(1, text(0x0008_0018, b"UI", b"1.2.3"));
        assert_eq!(compare(&left, &right).differences, 0);
    }

    #[test]
    fn text_that_does_not_decode_is_compared_by_its_bytes() {
        // Not UTF-8 in ISO_IR 192: both read as U+FFFD, but they differ.
        let mut left = with_body(1, text(0x0010_0010, b"PN", b"\xff"));
        left.body.elements[0] = text(0x0008_0005, b"CS", b"ISO_IR 192");
        let mut right = left.clone();
        right.body.elements[1] = text(0x0010_0010, b"PN", b"\xfe");
        let diff = compare(&left, &right);
        assert_eq!(row(&diff, "(0010,0010)").status, DiffStatus::Changed);
        assert_eq!(diff.differences, 1);
    }

    #[test]
    fn a_change_past_the_shown_text_is_still_a_change() {
        let long = vec![b'A'; 300];
        let mut other = long.clone();
        other[299] = b'B';
        let left = with_body(1, text(0x0010_0010, b"PN", &long));
        let right = with_body(1, text(0x0010_0010, b"PN", &other));
        let diff = compare(&left, &right);
        assert_eq!(diff.differences, 1);
        let name = &diff.rows[2];
        assert_eq!(name.status, DiffStatus::Changed);
        // Both are cut at the same place, so they show the same.
        assert_eq!(name.left, name.right);
    }

    #[test]
    fn the_same_bytes_in_another_character_set_differ() {
        let left = with_body(1, text(0x0010_0010, b"PN", b"M\xfcller"));
        let mut right = left.clone();
        right.body.elements[0] = text(0x0008_0005, b"CS", b"ISO_IR 192");
        let diff = compare(&left, &right);
        assert_eq!(row(&diff, "(0008,0005)").status, DiffStatus::Changed);
        assert_eq!(diff.rows[2].status, DiffStatus::Changed);
        assert_eq!(diff.differences, 2);
    }

    #[test]
    fn elements_on_one_side_are_added_or_removed_and_absent_is_not_empty() {
        let mut right = file();
        right.body.elements.remove(0);
        right.body.elements.insert(2, text(0x0010_0020, b"LO", b""));
        let diff = compare(&file(), &right);
        assert_eq!(diff.differences, 2);
        let charset = row(&diff, "(0008,0005)");
        assert_eq!(charset.status, DiffStatus::Removed);
        assert_eq!(value(&charset.left), Some("ISO_IR 100"));
        assert!(charset.right.is_none() && charset.right_path.is_none());
        let id = row(&diff, "(0010,0020)");
        assert_eq!(id.status, DiffStatus::Added);
        assert!(id.left.is_none());
        assert_eq!(
            id.right,
            Some(DiffSide {
                value: EMPTY.to_owned(),
                kind: ValueKind::Empty
            })
        );
        assert_ne!(EMPTY, ABSENT);

        // Zero length on both sides is the same.
        let empty = with_body(1, text(0x0010_0010, b"PN", b""));
        assert_eq!(compare(&empty, &empty).differences, 0);
        // Against a value, it is a change.
        let diff = compare(&file(), &empty);
        assert_eq!(diff.differences, 1);
        assert_eq!(value(&diff.rows[2].right), Some(EMPTY));
    }

    #[test]
    fn repeated_tags_pair_by_occurrence() {
        let changed = with_body(2, text(0x0010_0010, b"PN", b"E^F "));
        let diff = compare(&file(), &changed);
        let names: Vec<(DiffStatus, Option<&str>, Option<&str>)> = diff
            .rows
            .iter()
            .filter(|row| row.tag == "(0010,0010)")
            .map(|row| (row.status, value(&row.left), value(&row.right)))
            .collect();
        assert_eq!(
            names,
            [
                (DiffStatus::Same, Some("A^B"), Some("A^B")),
                (DiffStatus::Changed, Some("C^D"), Some("E^F")),
            ]
        );
        // A third on one side only is added.
        let mut more = file();
        more.body
            .elements
            .insert(3, text(0x0010_0010, b"PN", b"G^H "));
        let diff = compare(&file(), &more);
        assert_eq!(
            differing(&diff),
            [(
                DiffStatus::Added,
                "(0010,0010)".to_owned(),
                "Patient's Name".to_owned()
            )]
        );
        assert_eq!(
            value(&diff.visible(true).next().unwrap().right),
            Some("G^H")
        );
    }

    #[test]
    fn an_extra_item_is_one_difference_with_its_elements_beneath_it() {
        let mut right = file();
        first_beam_control_points(&mut right).push(Item {
            length: Length::Undefined,
            data_set: DataSet {
                elements: vec![
                    text(0x300A_0112, b"IS", b"1 "),
                    text(0x300A_011E, b"DS", b"190.0 "),
                ],
            },
            delimiter_length: Some(0),
        });
        let diff = compare(&file(), &right);
        assert_eq!(diff.differences, 1);
        let rows: Vec<(DiffStatus, TagRowKind, String, Option<&str>)> = diff
            .visible(true)
            .map(|row| (row.status, row.kind, row.label(), value(&row.right)))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    DiffStatus::Added,
                    TagRowKind::Item,
                    "Control Point Sequence [beam 1, cp 2]".to_owned(),
                    Some("2 elements")
                ),
                (
                    DiffStatus::Added,
                    TagRowKind::Element,
                    "Control Point Index [beam 1, cp 2]".to_owned(),
                    Some("1")
                ),
                (
                    DiffStatus::Added,
                    TagRowKind::Element,
                    "Gantry Angle [beam 1, cp 2]".to_owned(),
                    Some("190.0")
                ),
            ]
        );
        // The sequence itself is not a difference; its sides count items.
        let points = diff
            .rows
            .iter()
            .find(|row| row.tag == "(300A,0111)" && row.kind == TagRowKind::Sequence)
            .unwrap();
        assert_eq!(points.status, DiffStatus::Same);
        assert_eq!(
            (value(&points.left), value(&points.right)),
            (Some("1 item"), Some("2 items"))
        );
        // The other way round, the item is removed.
        let diff = compare(&right, &file());
        assert_eq!(diff.differences, 1);
        assert!(
            diff.visible(true)
                .all(|row| row.status == DiffStatus::Removed && row.right.is_none())
        );
    }

    #[test]
    fn a_sequence_on_one_side_is_one_difference() {
        let mut right = file();
        right.body.elements.remove(3);
        let diff = compare(&file(), &right);
        assert_eq!(diff.differences, 1);
        let removed: Vec<String> = diff.visible(true).map(DiffRow::label).collect();
        assert_eq!(
            removed,
            [
                "Beam Sequence",
                "Beam Sequence [beam 1]",
                "Beam Number [beam 1]",
                "Control Point Sequence [beam 1]",
                "Control Point Sequence [beam 1, cp 1]",
                "Gantry Angle [beam 1, cp 1]",
                "Beam Sequence [beam 2]",
                "Beam Number [beam 2]",
            ]
        );
        assert!(
            diff.visible(true)
                .all(|row| row.status == DiffStatus::Removed)
        );
    }

    #[test]
    fn places_use_short_labels_or_the_sequence_name() {
        assert_eq!(short_label(0x300A_00B0, "Beam Sequence"), "beam");
        assert_eq!(short_label(0x300A_0111, "Control Point Sequence"), "cp");
        assert_eq!(
            short_label(0x3006_0020, "Structure Set ROI Sequence"),
            "ROI"
        );
        assert_eq!(
            short_label(0x300C_0060, "Referenced Structure Set Sequence"),
            "referenced Structure Set"
        );
        assert_eq!(short_label(0x0029_1010, "Private"), "private");

        let nested = |items| {
            let mut file = file();
            file.body.elements = vec![sq(0x300C_0060, items)];
            file
        };
        let left = nested(vec![vec![text(0x0008_1155, b"UI", b"1.2\0")]]);
        let right = nested(vec![vec![text(0x0008_1155, b"UI", b"1.3\0")]]);
        let diff = compare(&left, &right);
        assert_eq!(
            row(&diff, "(0008,1155)").label(),
            "Referenced SOP Instance UID [referenced Structure Set 1]"
        );
    }

    #[test]
    fn group_lengths_are_never_rows_or_differences() {
        let length = |tag: u32, n: u32| text(tag, b"UL", &n.to_le_bytes());
        let with_lengths = |n: u32| {
            let mut file = file();
            first_beam_control_points(&mut file)[0]
                .data_set
                .elements
                .insert(0, length(0x300A_0000, 6 + n));
            file.meta.elements.insert(0, length(0x0002_0000, 100 + n));
            file.body.elements.insert(1, length(0x0010_0000, 20 + n));
            file.body.elements.push(length(0x0029_0000, 8 + n));
            file
        };
        let diff = compare(&with_lengths(0), &with_lengths(2));
        assert_eq!(diff.differences, 0);
        assert!(!diff.rows.iter().any(|row| row.tag.ends_with(",0000)")));
        // Against a file with none, still nothing.
        assert_eq!(compare(&with_lengths(0), &file()).differences, 0);
        let shown = |diff: Diff| -> Vec<(DiffStatus, String, Option<DiffSide>, Option<DiffSide>)> {
            diff.rows
                .into_iter()
                .map(|row| (row.status, row.label(), row.left, row.right))
                .collect()
        };
        assert_eq!(
            shown(compare(&file(), &with_lengths(0))),
            shown(compare(&file(), &file()))
        );
    }

    fn binary(tag: u32, bytes: &[u8]) -> Element {
        Element {
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            ..text(tag, b"OB", bytes)
        }
    }

    #[test]
    fn a_large_binary_value_is_compared_whole_and_shown_summarized() {
        let mut bytes = vec![0xAB; 200];
        let left = with_body(1, binary(0x0028_2000, &bytes));
        bytes[150] = 0;
        let right = with_body(1, binary(0x0028_2000, &bytes));
        let diff = compare(&left, &right);
        assert_eq!(diff.differences, 1);
        let icc = row(&diff, "(0028,2000)");
        assert_eq!(icc.status, DiffStatus::Changed);
        let summary = Some(DiffSide {
            value: "OB · 200 bytes".to_owned(),
            kind: ValueKind::Summary,
        });
        assert_eq!((&icc.left, &icc.right), (&summary, &summary));
        const { assert!(200 > BINARY_SUMMARY_BYTES) };
        assert_eq!(compare(&left, &left).differences, 0);
    }

    #[test]
    fn numbers_compare_across_byte_orders() {
        let us = |bytes: [u8; 4]| Element {
            vr: Vr(*b"US"),
            ..binary(0x0028_0010, &bytes)
        };
        let little = with_body(1, us([0x00, 0x02, 0x01, 0x00]));
        let mut big = with_body(1, us([0x02, 0x00, 0x00, 0x01]));
        big.transfer_syntax = sigiledit_dicom::TransferSyntax::from_uid("1.2.840.10008.1.2.2");
        // The meta group's Transfer Syntax UID differs; the numbers do not.
        let diff = compare(&little, &big);
        assert_eq!(row(&diff, "(0028,0010)").status, DiffStatus::Same);
        assert_eq!(value(&row(&diff, "(0028,0010)").right), Some("512\\1"));
    }

    fn header_first(length: Length, encapsulated: bool, scanned: Option<u64>) -> DicomFile {
        let mut file = file();
        file.body.elements.push(Element {
            tag: 0x7FE0_0010,
            vr: Vr::OW,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length,
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        });
        file.pixel_data = Some(PixelDataInfo {
            tag: 0x7FE0_0010,
            offset: Some(1_000),
            length,
            encapsulated,
            scanned_length: scanned,
        });
        file
    }

    // Pixel Data not read on either side, alike in what was read, is *Not
    // compared*, never *Same*: the pixels may still differ. It is no
    // difference, and *Differences only* still lists it.
    #[test]
    fn pixel_data_not_read_compares_by_its_length_and_frames() {
        let a = header_first(Length::Defined(512), false, None);
        let diff = compare(&a, &a);
        assert_eq!(diff.differences, 0);
        let pixels = row(&diff, "(7FE0,0010)");
        assert_eq!(pixels.status, DiffStatus::NotCompared);
        assert_eq!(pixels.status.label(), "Not compared");
        assert_eq!(value(&pixels.left), Some("512 bytes · 1 frame"));
        assert_eq!(pixels.left.as_ref().unwrap().kind, ValueKind::Summary);
        assert_eq!(
            differing(&diff),
            [(
                DiffStatus::NotCompared,
                "(7FE0,0010)".to_owned(),
                "Pixel Data".to_owned()
            )]
        );

        let longer = header_first(Length::Defined(1_024), false, None);
        assert_eq!(compare(&a, &longer).differences, 1);
        let encapsulated = header_first(Length::Undefined, true, Some(400));
        let other = header_first(Length::Undefined, true, Some(402));
        assert_eq!(compare(&encapsulated, &other).differences, 1);
        assert_eq!(compare(&a, &encapsulated).differences, 1);
        let mut frames = a.clone();
        frames
            .body
            .elements
            .insert(1, text(0x0028_0008, b"IS", b"2 "));
        let diff = compare(&a, &frames);
        assert_eq!(row(&diff, "(7FE0,0010)").status, DiffStatus::Changed);
    }

    #[test]
    fn encapsulated_values_compare_by_their_fragments() {
        let encapsulated = |bytes: Vec<u8>| Element {
            tag: 0x7FE0_0010,
            length: Length::Undefined,
            value: Value::Encapsulated {
                fragments: vec![Fragment {
                    length: bytes.len() as u32,
                    bytes,
                }],
                delimiter_length: 0,
            },
            ..binary(0x7FE0_0010, &[])
        };
        let mut a = file();
        a.body.elements.push(encapsulated(vec![1, 2]));
        let mut b = file();
        b.body.elements.push(encapsulated(vec![1, 3]));
        assert_eq!(compare(&a, &a).differences, 0);
        assert_eq!(compare(&a, &b).differences, 1);
    }

    #[test]
    fn a_different_vr_or_kind_of_value_is_a_change() {
        let left = with_body(1, text(0x0010_0010, b"PN", b"A^B "));
        let right = with_body(1, text(0x0010_0010, b"LO", b"A^B "));
        assert_eq!(compare(&left, &right).differences, 1);
        let sequence = with_body(1, sq(0x0010_0010, vec![]));
        let diff = compare(&left, &sequence);
        assert_eq!(diff.differences, 1);
        assert_eq!(diff.rows[2].kind, TagRowKind::Sequence);
    }

    #[test]
    fn differences_only_hides_the_rows_that_are_the_same() {
        let changed = with_body(1, text(0x0010_0010, b"PN", b"X^Y "));
        let diff = compare(&file(), &changed);
        assert_eq!(diff.visible(false).count(), diff.rows.len());
        assert_eq!(diff.visible(true).count(), 1);
        assert!(diff.visible(true).all(|row| row.status != DiffStatus::Same));
    }

    fn workspace_holding(file: DicomFile) -> (Workspace, FileId) {
        let mut workspace = Workspace::new();
        workspace.add(crate::open::LoadBatch {
            loaded: vec![crate::open::Loaded {
                location: crate::Location::Disk("/p/a.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        let id = workspace.files()[0].id;
        (workspace, id)
    }

    // @req-3.6: a file compared with its pending edits shows only the
    // edited element.
    #[test]
    fn a_file_before_and_after_an_edit_of_patient_name_shows_only_patient_name() {
        let mut before = file();
        before.body.elements = vec![
            text(0x0008_0005, b"CS", b"ISO_IR 100"),
            text(0x0010_0000, b"UL", &12u32.to_le_bytes()),
            text(0x0010_0010, b"PN", b"A^B "),
        ];
        let (mut workspace, id) = workspace_holding(before.clone());
        workspace
            .apply(
                crate::CommandKind::SetValue,
                vec![crate::Edit::set_value(
                    id,
                    ElementPath::top(0x0010_0010),
                    "LONGER^NAME",
                )],
                crate::Source::User,
            )
            .unwrap();
        let after = &workspace.get(id).unwrap().file;
        // The edit changed the group length too, as a side effect.
        assert_ne!(
            after.body.get(0x0010_0000).unwrap().value,
            before.body.get(0x0010_0000).unwrap().value
        );

        let dictionaries = PrivateDictionaries::new();
        let options = DiffOptions::new(&dictionaries);
        let diff = diff_edits(&workspace, id, &workspace, &options).unwrap();
        assert_eq!(diff.differences, 1);
        let rows: Vec<(DiffStatus, String, Option<&str>, Option<&str>)> = diff
            .visible(true)
            .map(|row| (row.status, row.label(), value(&row.left), value(&row.right)))
            .collect();
        assert_eq!(
            rows,
            [(
                DiffStatus::Changed,
                "Patient's Name".to_owned(),
                Some("A^B"),
                Some("LONGER^NAME")
            )]
        );
    }

    // A file read header-first, compared before and after its pending
    // edits: its Pixel Data, read from the one file and changed by no edit,
    // is the same, so only the edited element is listed.
    #[test]
    fn pixel_data_not_read_is_the_same_before_and_after_an_edit() {
        let mut before = header_first(Length::Defined(512), false, None);
        before.body.elements = vec![
            text(0x0008_0005, b"CS", b"ISO_IR 100"),
            text(0x0010_0010, b"PN", b"A^B "),
            before.body.elements.pop().expect("Pixel Data"),
        ];
        let (mut workspace, id) = workspace_holding(before);
        workspace
            .apply(
                crate::CommandKind::SetValue,
                vec![crate::Edit::set_value(
                    id,
                    ElementPath::top(0x0010_0010),
                    "C^D",
                )],
                crate::Source::User,
            )
            .unwrap();
        let dictionaries = PrivateDictionaries::new();
        let options = DiffOptions::new(&dictionaries);
        let diff = diff_edits(&workspace, id, &workspace, &options).unwrap();
        assert_eq!(row(&diff, "(7FE0,0010)").status, DiffStatus::Same);
        assert_eq!(
            differing(&diff),
            [(
                DiffStatus::Changed,
                "(0010,0010)".to_owned(),
                "Patient's Name".to_owned()
            )]
        );
    }

    #[test]
    fn without_pending_edits_there_is_nothing_to_compare() {
        let (mut workspace, id) = workspace_holding(file());
        let dictionaries = PrivateDictionaries::new();
        let options = DiffOptions::new(&dictionaries);
        assert!(diff_edits(&workspace, id, &crate::NoEdits, &options).is_none());
        assert!(diff_edits(&workspace, id, &workspace, &options).is_none());
        // Nor once the edit is undone, nor for a file that is not open.
        workspace
            .apply(
                crate::CommandKind::SetValue,
                vec![crate::Edit::set_value(
                    id,
                    ElementPath::top(0x0010_0010),
                    "X",
                )],
                crate::Source::User,
            )
            .unwrap();
        assert!(diff_edits(&workspace, id, &workspace, &options).is_some());
        workspace.undo().unwrap();
        assert!(diff_edits(&workspace, id, &workspace, &options).is_none());
        assert!(diff_edits(&workspace, FileId(9), &workspace, &options).is_none());
    }

    #[test]
    fn private_elements_are_named_and_read_through_a_dictionary() {
        let mut dictionaries = PrivateDictionaries::new();
        dictionaries.add(
            crate::tags::private_dict::PrivateDictionary::parse(
                b"creator,tag,vr,vm,name,keyword\nACME RT 1.0,\"0029,xx01\",LO,1,Acme Site,AcmeSite\n",
            )
            .unwrap(),
        );
        let private = |bytes: &[u8]| {
            let mut element = text(0x0029_1001, b"UN", bytes);
            element.form = HeaderForm::Implicit;
            element.private_creator = Some("ACME RT 1.0".to_owned());
            let mut file = file();
            file.body.elements = vec![text(0x0029_0010, b"LO", b"ACME RT 1.0 "), element];
            file
        };
        let diff = diff(
            &private(b"PELVIS"),
            &private(b"HEAD"),
            &DiffOptions::new(&dictionaries),
        );
        let site = row(&diff, "(0029,1001)");
        assert_eq!(site.name, "Acme Site");
        assert_eq!(
            (value(&site.left), value(&site.right)),
            (Some("PELVIS"), Some("HEAD"))
        );
        assert_eq!(site.status, DiffStatus::Changed);
    }
}
