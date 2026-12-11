// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where a row is in its file, and which sequences and items are open.
//!
//! A [`NodePath`] names one element or one item by index, so repeated tags
//! are told apart. Each level also records its tag: a path that no longer
//! matches the file resolves to nothing rather than to another element.
//!
//! An edit addresses an element by tag instead, with an [`ElementPath`]:
//! [`NodePath::element_path`] gives the one for a row, where there is one.

use std::collections::HashSet;

use sigiledit_dicom::{DataSet, DicomFile, Element, ElementPath, Item, PathStep, Value};

use crate::tags::rows::tag_text;

/// Which part of the file a path is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    /// The File Meta Information group (0002).
    Meta,
    /// The data set after it.
    Body,
}

/// One step of a [`NodePath`]: an element of a data set and, except on the
/// last step of an element's path, one item of its sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Level {
    /// The element's index in its data set.
    pub element: usize,
    /// The element's tag.
    pub tag: u32,
    /// The item's index in the element's sequence.
    pub item: Option<usize>,
}

/// One element or item of a file. Every level but the last has an item. A
/// path whose last level has one names that item; otherwise it names the
/// last level's element.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NodePath {
    /// The part of the file the top-level element is in.
    pub part: Part,
    /// The steps, outermost first. Never empty.
    pub levels: Vec<Level>,
}

impl NodePath {
    /// The top-level element at `element` of `part`, with `tag`.
    pub fn top(part: Part, element: usize, tag: u32) -> Self {
        NodePath {
            part,
            levels: vec![Level {
                element,
                tag,
                item: None,
            }],
        }
    }

    /// The item at `item` of the sequence this path names. `None` when this
    /// path names an item.
    pub fn item_at(&self, item: usize) -> Option<Self> {
        if self.is_item() {
            return None;
        }
        let mut path = self.clone();
        path.levels.last_mut()?.item = Some(item);
        Some(path)
    }

    /// The element at `element`, with `tag`, of the item this path names.
    /// `None` when this path names an element.
    pub fn element_at(&self, element: usize, tag: u32) -> Option<Self> {
        if !self.is_item() {
            return None;
        }
        let mut path = self.clone();
        path.levels.push(Level {
            element,
            tag,
            item: None,
        });
        Some(path)
    }

    /// Whether the path names an item.
    pub fn is_item(&self) -> bool {
        self.levels.last().is_some_and(|level| level.item.is_some())
    }

    /// The row's depth in the tree: 0 for a top-level element, 1 for its
    /// items, 2 for their elements, and so on.
    pub fn depth(&self) -> usize {
        let levels = self.levels.len();
        if self.is_item() {
            2 * levels - 1
        } else {
            2 * levels.saturating_sub(1)
        }
    }

    /// The path of the row this one is beneath: an item's sequence, or an
    /// element's item. `None` for a top-level element.
    pub fn parent(&self) -> Option<Self> {
        let mut path = self.clone();
        if self.is_item() {
            path.levels.last_mut()?.item = None;
            return Some(path);
        }
        path.levels.pop();
        (!path.levels.is_empty()).then_some(path)
    }

    /// Whether this path is `ancestor` or lies beneath it: both are in one
    /// part, and every level of `ancestor` is the same level of this path,
    /// except that when `ancestor` names an element, any item of it counts.
    /// A path is within itself.
    pub fn is_within(&self, ancestor: &NodePath) -> bool {
        let Some((last, outer)) = ancestor.levels.split_last() else {
            return false;
        };
        let depth = outer.len();
        if self.part != ancestor.part || self.levels.len() <= depth {
            return false;
        }
        let level = &self.levels[depth];
        self.levels[..depth] == *outer
            && level.element == last.element
            && level.tag == last.tag
            && (last.item.is_none() || level.item == last.item)
    }

    /// The tags of the levels, outermost first, without item indexes: the
    /// form the Standard's module tables locate an attribute by.
    pub fn tag_path(&self) -> Vec<u32> {
        self.levels.iter().map(|level| level.tag).collect()
    }

    /// The element the last level names; for an item, its sequence.
    pub fn element<'a>(&self, file: &'a DicomFile) -> Option<&'a Element> {
        let mut data_set = part_of(file, self.part);
        let (last, outer) = self.levels.split_last()?;
        for level in outer {
            data_set = &item_of(data_set, level)?.data_set;
        }
        element_of(data_set, last)
    }

    /// The item this path names. `None` when it names an element.
    pub fn item<'a>(&self, file: &'a DicomFile) -> Option<&'a Item> {
        if !self.is_item() {
            return None;
        }
        let mut data_set = part_of(file, self.part);
        let (last, outer) = self.levels.split_last()?;
        for level in outer {
            data_set = &item_of(data_set, level)?.data_set;
        }
        item_of(data_set, last)
    }
}

impl NodePath {
    /// The element this path names in `file`, addressed by tag, as an edit
    /// addresses it. `None` when the path names an item; when an element on
    /// the way, or the element itself, is not the first with its tag in its
    /// data set, as an [`ElementPath`] addresses only the first; when the
    /// path does not resolve in `file`; and for a body element in group 0002
    /// at the top level, or a meta element that is not, which an
    /// [`ElementPath`] would read as the other part.
    pub fn element_path(&self, file: &DicomFile) -> Option<ElementPath> {
        if self.is_item() {
            return None;
        }
        let mut data_set = part_of(file, self.part);
        let (last, outer) = self.levels.split_last()?;
        let mut steps = Vec::with_capacity(outer.len());
        for level in outer {
            first_with_tag(data_set, level)?;
            steps.push(PathStep {
                sequence: level.tag,
                item: level.item?,
            });
            data_set = &item_of(data_set, level)?.data_set;
        }
        first_with_tag(data_set, last)?;
        let in_meta_group = last.tag >> 16 == 0x0002;
        match self.part {
            Part::Meta if steps.is_empty() && in_meta_group => Some(ElementPath::top(last.tag)),
            Part::Meta => None,
            Part::Body if steps.is_empty() && in_meta_group => None,
            Part::Body => Some(ElementPath::nested(steps, last.tag)),
        }
    }

    /// The steps that lead to the item this path names in `file`, as an
    /// edit addresses the elements inside it: where an element added to the
    /// item goes. `None` when the path names an element; when a sequence on
    /// the way is not the first with its tag in its data set, as an
    /// [`ElementPath`] addresses only the first; when the path does not
    /// resolve in `file`; and in the File Meta Information.
    pub fn item_steps(&self, file: &DicomFile) -> Option<Vec<PathStep>> {
        if !self.is_item() || self.part != Part::Body {
            return None;
        }
        let mut data_set = part_of(file, self.part);
        let mut steps = Vec::with_capacity(self.levels.len());
        for level in &self.levels {
            first_with_tag(data_set, level)?;
            steps.push(PathStep {
                sequence: level.tag,
                item: level.item?,
            });
            data_set = &item_of(data_set, level)?.data_set;
        }
        Some(steps)
    }
}

/// `path` as text: each element's tag, and each item's number from 1 in
/// brackets, `/` between levels: `(300A,00B0)[1]/(300A,0111)[2]/(300A,011E)`.
/// The part is not written: a top-level tag of group 0002 is in the File
/// Meta Information ([`parse_path`]).
pub fn path_text(path: &NodePath) -> String {
    path.levels
        .iter()
        .map(|level| match level.item {
            Some(item) => format!("{}[{}]", tag_text(level.tag), item + 1),
            None => tag_text(level.tag),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The row of `file` that `text`, written as [`path_text`] writes it,
/// names: an element, or an item when its last level has an item number.
/// Each tag is the first element with that tag in its data set, as an edit
/// addresses it; a top-level tag of group 0002 is in the File Meta
/// Information. A tag may be written `(0008,0080)`, `0008,0080` or
/// `00080080`.
///
/// Refused, with the reason, when the text is not a path, or names an
/// element or item that is not in `file`.
pub fn parse_path(file: &DicomFile, text: &str) -> Result<NodePath, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("The path is empty.".to_owned());
    }
    let steps: Vec<&str> = text.split('/').map(str::trim).collect();
    let mut levels = Vec::with_capacity(steps.len());
    let mut part = Part::Body;
    let mut data_set = &file.body;
    for (depth, step) in steps.iter().enumerate() {
        let last = depth + 1 == steps.len();
        let (tag_part, item) = match step.split_once('[') {
            Some((tag, rest)) => {
                let number = rest
                    .strip_suffix(']')
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .filter(|n| *n >= 1)
                    .ok_or_else(|| {
                        format!("{step} in {text}: an item number is a whole number from 1.")
                    })?;
                (tag.trim(), Some(number - 1))
            }
            None => (*step, None),
        };
        let tag = crate::adding::full_tag(tag_part)
            .ok_or_else(|| format!("{step} in {text} is not a tag such as (0008,0080)."))?;
        if !last && item.is_none() {
            return Err(format!(
                "{step} in {text} needs an item number, such as {}[1].",
                tag_text(tag)
            ));
        }
        if depth == 0 && tag >> 16 == 0x0002 && file.meta.get(tag).is_some() {
            part = Part::Meta;
            data_set = &file.meta;
        }
        let element = data_set
            .elements
            .iter()
            .position(|e| e.tag == tag)
            .ok_or_else(|| format!("{} is not in the file at {text}.", tag_text(tag)))?;
        let level = Level { element, tag, item };
        if let Some(index) = item {
            let Value::Sequence(sequence) = &data_set.elements[element].value else {
                return Err(format!("{} in {text} is not a sequence.", tag_text(tag)));
            };
            let Some(found) = sequence.items.get(index) else {
                return Err(format!(
                    "{} in {text} has {} item(s), not {}.",
                    tag_text(tag),
                    sequence.items.len(),
                    index + 1
                ));
            };
            data_set = &found.data_set;
        }
        levels.push(level);
    }
    Ok(NodePath { part, levels })
}

/// `Some` when the element `level` names is in `data_set` and is the first
/// there with its tag.
fn first_with_tag(data_set: &DataSet, level: &Level) -> Option<()> {
    element_of(data_set, level)?;
    let first = data_set.elements.iter().position(|e| e.tag == level.tag)?;
    (first == level.element).then_some(())
}

/// The element at `path` of `file`, as an edit resolves it: the first
/// element with each tag on the way. `None` when there is none.
pub fn element_at<'a>(file: &'a DicomFile, path: &ElementPath) -> Option<&'a Element> {
    data_set_at(file, path)?.get(path.tag)
}

/// The data set the steps of `path` lead to in `file`, as an edit resolves
/// it: where the element at `path` is, or would go. `None` when a step is
/// not there.
pub(crate) fn data_set_at<'a>(file: &'a DicomFile, path: &ElementPath) -> Option<&'a DataSet> {
    let in_meta = path.steps.is_empty() && path.tag >> 16 == 0x0002;
    let mut data_set = if in_meta { &file.meta } else { &file.body };
    for step in &path.steps {
        let Value::Sequence(sequence) = &data_set.get(step.sequence)?.value else {
            return None;
        };
        data_set = &sequence.items.get(step.item)?.data_set;
    }
    Some(data_set)
}

/// The data set of `part`.
pub(crate) fn part_of(file: &DicomFile, part: Part) -> &DataSet {
    match part {
        Part::Meta => &file.meta,
        Part::Body => &file.body,
    }
}

fn element_of<'a>(data_set: &'a DataSet, level: &Level) -> Option<&'a Element> {
    data_set
        .elements
        .get(level.element)
        .filter(|element| element.tag == level.tag)
}

fn item_of<'a>(data_set: &'a DataSet, level: &Level) -> Option<&'a Item> {
    let Value::Sequence(sequence) = &element_of(data_set, level)?.value else {
        return None;
    };
    sequence.items.get(level.item?)
}

/// Which sequences and items of one file are open. Nothing is open at
/// first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagExpansion {
    open: HashSet<NodePath>,
}

impl TagExpansion {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the sequence or item at `path` is open.
    pub fn is_open(&self, path: &NodePath) -> bool {
        self.open.contains(path)
    }

    /// Opens the sequence or item at `path` if it is closed, and closes it
    /// if it is open. Only that one changes: what is open beneath it stays
    /// open, to show again when it opens.
    pub fn toggle(&mut self, path: &NodePath) {
        if !self.open.remove(path) {
            self.open.insert(path.clone());
        }
    }

    /// Opens every sequence and every item of `file`, at every depth.
    pub fn expand_all(&mut self, file: &DicomFile) {
        for part in [Part::Meta, Part::Body] {
            let data_set = part_of(file, part);
            let mut stack: Vec<(&DataSet, Option<NodePath>)> = vec![(data_set, None)];
            while let Some((data_set, item_path)) = stack.pop() {
                for (index, element) in data_set.elements.iter().enumerate() {
                    let Value::Sequence(sequence) = &element.value else {
                        continue;
                    };
                    let path = match &item_path {
                        None => NodePath::top(part, index, element.tag),
                        Some(item) => item.element_at(index, element.tag).expect("an item path"),
                    };
                    for (item_index, item) in sequence.items.iter().enumerate() {
                        let item_path = path.item_at(item_index).expect("an element path");
                        stack.push((&item.data_set, Some(item_path.clone())));
                        self.open.insert(item_path);
                    }
                    self.open.insert(path);
                }
            }
        }
    }

    /// Closes everything: only top-level elements show.
    pub fn collapse_all(&mut self) {
        self.open.clear();
    }

    /// How many sequences and items are open.
    pub fn open_count(&self) -> usize {
        self.open.len()
    }

    /// An element was added at `index` of the top level of `part`: what was
    /// open at or after it stays open, one place further on.
    pub fn shift_top(&mut self, part: Part, index: usize) {
        self.shift_at(part, &[], index);
    }

    /// An element was added at `index` of the data set of the item whose
    /// levels are `item` (none for the top level) in `part`: what was open
    /// at or after it in that data set stays open, one place further on.
    pub fn shift_at(&mut self, part: Part, item: &[Level], index: usize) {
        self.open = std::mem::take(&mut self.open)
            .into_iter()
            .map(|path| shifted(path, part, item, index))
            .collect();
    }

    /// The items of the sequence at `sequence` changed by `shift`: what was
    /// open in an item stays open on the same item, at its new place; what
    /// was open in a removed item is forgotten.
    pub fn shift_items(&mut self, sequence: &NodePath, shift: ItemShift) {
        self.open = std::mem::take(&mut self.open)
            .into_iter()
            .filter_map(|path| item_shifted(path, sequence, shift))
            .collect();
    }
}

/// How the items of one sequence changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemShift {
    /// An item was added at this index.
    Inserted(usize),
    /// The item at this index was removed.
    Removed(usize),
    /// The item at `from` moved to `to`, its place once moved.
    Moved {
        /// Where it was.
        from: usize,
        /// Where it is.
        to: usize,
    },
}

impl ItemShift {
    /// Where item `index` is once the items changed; `None` for the item
    /// removed.
    pub fn index(self, index: usize) -> Option<usize> {
        match self {
            ItemShift::Inserted(at) => Some(if index >= at { index + 1 } else { index }),
            ItemShift::Removed(at) if index == at => None,
            ItemShift::Removed(at) => Some(if index > at { index - 1 } else { index }),
            ItemShift::Moved { from, to } if index == from => Some(to),
            ItemShift::Moved { from, to } => {
                let removed = if index > from { index - 1 } else { index };
                Some(if removed >= to { removed + 1 } else { removed })
            }
        }
    }
}

/// `path` once the items of the sequence at `sequence` changed by `shift`:
/// a path in one of its items follows that item to its new place, and one
/// in a removed item is `None`. Other paths, the sequence's own included,
/// stay as they are.
pub fn item_shifted(mut path: NodePath, sequence: &NodePath, shift: ItemShift) -> Option<NodePath> {
    let Some((last, outer)) = sequence.levels.split_last() else {
        return Some(path);
    };
    let depth = outer.len();
    let under = path.part == sequence.part
        && path.levels.len() > depth
        && path.levels[..depth] == *outer
        && path.levels[depth].element == last.element
        && path.levels[depth].tag == last.tag;
    if !under {
        return Some(path);
    }
    let level = &mut path.levels[depth];
    if let Some(index) = level.item {
        level.item = Some(shift.index(index)?);
    }
    Some(path)
}

/// `path`, one place further on when it starts at or after `index` of the
/// top level of `part`: where it is once an element is added there.
pub fn shifted_top(path: NodePath, part: Part, index: usize) -> NodePath {
    shifted(path, part, &[], index)
}

/// `path`, one place further on when it lies in the data set of the item
/// whose levels are `item` (none for the top level) of `part`, at or after
/// `index` there: where it is once an element is added at `index` of that
/// data set. Other paths stay as they are.
pub fn shifted(mut path: NodePath, part: Part, item: &[Level], index: usize) -> NodePath {
    if path.part == part
        && path.levels.len() > item.len()
        && path.levels[..item.len()] == *item
        && let Some(next) = path.levels.get_mut(item.len())
        && next.element >= index
    {
        next.element += 1;
    }
    path
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sigiledit_dicom::{HeaderForm, Length, Sequence, Vr};

    pub(crate) fn text(tag: u32, vr: &[u8; 2], bytes: &[u8]) -> Element {
        Element {
            tag,
            vr: Vr(*vr),
            form: HeaderForm::Explicit16,
            length: Length::Defined(bytes.len() as u32),
            value: Value::Bytes(bytes.to_vec()),
            private_creator: None,
            offset: 0,
        }
    }

    pub(crate) fn sq(tag: u32, items: Vec<Vec<Element>>) -> Element {
        Element {
            tag,
            vr: Vr::SQ,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length: Length::Undefined,
            value: Value::Sequence(Sequence {
                items: items
                    .into_iter()
                    .map(|elements| Item {
                        length: Length::Undefined,
                        data_set: DataSet { elements },
                        delimiter_length: Some(0),
                    })
                    .collect(),
                delimiter_length: Some(0),
            }),
            private_creator: None,
            offset: 0,
        }
    }

    /// A file with meta (0002,0010), and a body holding a repeated tag and a
    /// sequence of two items, the first with a nested sequence.
    pub(crate) fn file() -> DicomFile {
        let body = DataSet {
            elements: vec![
                text(0x0008_0005, b"CS", b"ISO_IR 100"),
                text(0x0010_0010, b"PN", b"A^B "),
                text(0x0010_0010, b"PN", b"C^D "),
                sq(
                    0x300A_00B0,
                    vec![
                        vec![
                            text(0x300A_00C0, b"IS", b"1 "),
                            sq(0x300A_0111, vec![vec![text(0x300A_011E, b"DS", b"181.0 ")]]),
                        ],
                        vec![text(0x300A_00C0, b"IS", b"2 ")],
                    ],
                ),
            ],
        };
        DicomFile {
            preamble: [0; 128],
            meta: DataSet {
                elements: vec![text(0x0002_0010, b"UI", b"1.2.840.10008.1.2.1\0")],
            },
            transfer_syntax: sigiledit_dicom::TransferSyntax::from_uid("1.2.840.10008.1.2.1"),
            body,
            pixel_data: None,
            source_len: 0,
            deflated_body: None,
            mode: sigiledit_dicom::LoadMode::HeaderFirst,
        }
    }

    fn beams() -> NodePath {
        NodePath::top(Part::Body, 3, 0x300A_00B0)
    }

    // @req-12.4 @unit: a path written as the agent tools write it reads
    // back as the same row, in the body and the File Meta Information;
    // each tag is the first with it, as an edit addresses it.
    #[test]
    fn a_path_text_reads_back_as_its_row() {
        let file = file();
        let gantry = beams()
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_011E)
            .unwrap();
        for path in [
            NodePath::top(Part::Meta, 0, 0x0002_0010),
            NodePath::top(Part::Body, 1, 0x0010_0010),
            beams(),
            beams().item_at(1).unwrap(),
            gantry.clone(),
        ] {
            let text = path_text(&path);
            assert_eq!(parse_path(&file, &text), Ok(path), "{text}");
        }
        assert_eq!(
            path_text(&gantry),
            "(300A,00B0)[1]/(300A,0111)[1]/(300A,011E)"
        );
        // Other ways of writing a tag, and spaces.
        assert_eq!(
            parse_path(&file, " 300A00B0[1] / 300a,0111[1] /(300A,011E) "),
            Ok(gantry)
        );
        assert_eq!(parse_path(&file, "(0002,0010)").unwrap().part, Part::Meta);
    }

    // @req-12.4 @unit: a path that does not resolve is refused, with why.
    #[test]
    fn a_path_that_does_not_resolve_is_refused() {
        let file = file();
        for (text, why) in [
            ("", "empty"),
            ("(300A,00B0)[3]", "2 item(s), not 3"),
            ("(300A,00B0)[0]", "from 1"),
            ("(300A,00B0)[x]", "from 1"),
            ("(300A,00B0)/(300A,00C0)", "needs an item number"),
            ("(0010,0010)[1]", "not a sequence"),
            ("(0008,0080)", "not in the file"),
            ("(300A,00B0)[2]/(300A,0111)", "not in the file"),
            ("Patient Name", "not a tag"),
        ] {
            let error = parse_path(&file, text).unwrap_err();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    #[test]
    fn paths_resolve_elements_and_items() {
        let file = file();
        let meta = NodePath::top(Part::Meta, 0, 0x0002_0010);
        assert_eq!(meta.element(&file).unwrap().tag, 0x0002_0010);
        // A repeated tag is told apart by index.
        let second = NodePath::top(Part::Body, 2, 0x0010_0010);
        assert_eq!(
            second.element(&file).unwrap().value,
            Value::Bytes(b"C^D ".to_vec())
        );
        // A wrong tag resolves to nothing.
        assert!(
            NodePath::top(Part::Body, 2, 0x0010_0020)
                .element(&file)
                .is_none()
        );
        assert!(
            NodePath::top(Part::Meta, 3, 0x300A_00B0)
                .element(&file)
                .is_none()
        );

        let item = beams().item_at(0).unwrap();
        assert!(item.is_item());
        assert_eq!(item.item(&file).unwrap().data_set.elements.len(), 2);
        assert_eq!(item.element(&file).unwrap().tag, 0x300A_00B0);
        let angle = item
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_011E)
            .unwrap();
        assert_eq!(
            angle.element(&file).unwrap().value,
            Value::Bytes(b"181.0 ".to_vec())
        );
        assert!(angle.item(&file).is_none());
        assert!(beams().item_at(2).unwrap().item(&file).is_none());
    }

    #[test]
    fn depth_parent_and_tag_path() {
        let item = beams().item_at(0).unwrap();
        let control_points = item.element_at(1, 0x300A_0111).unwrap();
        let cp = control_points.item_at(0).unwrap();
        let angle = cp.element_at(0, 0x300A_011E).unwrap();
        let depths: Vec<_> = [&beams(), &item, &control_points, &cp, &angle]
            .iter()
            .map(|p| p.depth())
            .collect();
        assert_eq!(depths, [0, 1, 2, 3, 4]);
        assert_eq!(angle.parent(), Some(cp.clone()));
        assert_eq!(cp.parent(), Some(control_points.clone()));
        assert_eq!(control_points.parent(), Some(item.clone()));
        assert_eq!(item.parent(), Some(beams()));
        assert_eq!(beams().parent(), None);
        assert_eq!(angle.tag_path(), [0x300A_00B0, 0x300A_0111, 0x300A_011E]);
        // An element has no element beneath it, nor an item an item.
        assert!(beams().element_at(0, 1).is_none());
        assert!(item.item_at(0).is_none());
    }

    #[test]
    fn a_path_is_within_itself_and_what_it_lies_beneath() {
        let first = beams().item_at(0).unwrap();
        let control_points = first.element_at(1, 0x300A_0111).unwrap();
        let cp = control_points.item_at(0).unwrap();
        let angle = cp.element_at(0, 0x300A_011E).unwrap();
        // Itself.
        for path in [&beams(), &first, &control_points, &cp, &angle] {
            assert!(path.is_within(path));
        }
        // An element under an item, an item under its sequence, a deep path.
        assert!(control_points.is_within(&first));
        assert!(first.is_within(&beams()));
        assert!(angle.is_within(&beams()));
        assert!(angle.is_within(&first));
        assert!(angle.is_within(&control_points));
        // A sibling item, and what is in it.
        let second = beams().item_at(1).unwrap();
        assert!(!second.is_within(&first));
        assert!(!angle.is_within(&second));
        // Another part.
        let mut meta = angle.clone();
        meta.part = Part::Meta;
        assert!(!meta.is_within(&first));
        // A shorter path is not within a longer one.
        assert!(!beams().is_within(&first));
        assert!(!first.is_within(&control_points));
        // Another element, or the same index with another tag.
        assert!(!NodePath::top(Part::Body, 2, 0x0010_0010).is_within(&beams()));
        assert!(!NodePath::top(Part::Body, 3, 0x300A_00B1).is_within(&beams()));
    }

    #[test]
    fn element_paths_address_rows_by_tag() {
        let file = file();
        // The meta group.
        let meta = NodePath::top(Part::Meta, 0, 0x0002_0010);
        assert_eq!(
            meta.element_path(&file),
            Some(ElementPath::top(0x0002_0010))
        );
        // A body element.
        let charset = NodePath::top(Part::Body, 0, 0x0008_0005);
        assert_eq!(
            charset.element_path(&file),
            Some(ElementPath::top(0x0008_0005))
        );
        // Nested two sequences deep.
        let angle = beams()
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_011E)
            .unwrap();
        let path = angle.element_path(&file).unwrap();
        assert_eq!(
            path,
            ElementPath::nested(
                vec![
                    PathStep {
                        sequence: 0x300A_00B0,
                        item: 0
                    },
                    PathStep {
                        sequence: 0x300A_0111,
                        item: 0
                    },
                ],
                0x300A_011E
            )
        );
        // Both address the same element.
        assert!(std::ptr::eq(
            element_at(&file, &path).unwrap(),
            angle.element(&file).unwrap()
        ));
        let second_beam = beams().item_at(1).unwrap().element_at(0, 0x300A_00C0);
        assert_eq!(
            second_beam.unwrap().element_path(&file).unwrap().steps[0].item,
            1
        );
        // A sequence row has one too; an item has none.
        assert_eq!(
            beams().element_path(&file),
            Some(ElementPath::top(0x300A_00B0))
        );
        assert_eq!(beams().item_at(0).unwrap().element_path(&file), None);
    }

    #[test]
    fn rows_an_element_path_cannot_address_have_none() {
        let mut file = file();
        // The second of a repeated tag: an ElementPath names the first.
        let first = NodePath::top(Part::Body, 1, 0x0010_0010);
        let second = NodePath::top(Part::Body, 2, 0x0010_0010);
        assert!(first.element_path(&file).is_some());
        assert_eq!(second.element_path(&file), None);
        // A path that does not match the file.
        assert_eq!(
            NodePath::top(Part::Body, 0, 0x0010_0020).element_path(&file),
            None
        );
        // A group 0002 element in the body would be read as the meta's.
        file.body
            .elements
            .insert(0, text(0x0002_0013, b"SH", b"BODY"));
        assert_eq!(
            NodePath::top(Part::Body, 0, 0x0002_0013).element_path(&file),
            None
        );
        // An element in a repeated sequence's second occurrence.
        file.body
            .elements
            .push(sq(0x300A_00B0, vec![vec![text(0x300A_00C0, b"IS", b"3 ")]]));
        let late = NodePath::top(Part::Body, 5, 0x300A_00B0)
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_00C0)
            .unwrap();
        assert!(late.element(&file).is_some());
        assert_eq!(late.element_path(&file), None);
    }

    #[test]
    fn expansion_toggles_one_node_and_opens_or_closes_all() {
        let file = file();
        let mut expansion = TagExpansion::new();
        assert!(!expansion.is_open(&beams()));
        expansion.toggle(&beams());
        assert!(expansion.is_open(&beams()));
        assert_eq!(expansion.open_count(), 1);
        expansion.toggle(&beams());
        assert!(!expansion.is_open(&beams()));

        expansion.expand_all(&file);
        // The beam sequence, its two items, the control point sequence and
        // its item.
        assert_eq!(expansion.open_count(), 5);
        let cp = beams()
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap();
        assert!(expansion.is_open(&cp));
        expansion.collapse_all();
        assert_eq!(expansion.open_count(), 0);
    }

    #[test]
    fn an_element_added_at_the_top_level_moves_what_is_open_after_it() {
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&file());
        let item = beams().item_at(0).unwrap();
        expansion.shift_top(Part::Body, 1);
        let moved = NodePath::top(Part::Body, 4, 0x300A_00B0);
        assert!(expansion.is_open(&moved));
        assert!(expansion.is_open(&moved.item_at(0).unwrap()));
        assert!(!expansion.is_open(&beams()));
        assert!(!expansion.is_open(&item));
        assert_eq!(expansion.open_count(), 5);
        // Before the place, or in the other part, a path stays.
        assert_eq!(shifted_top(beams(), Part::Body, 4), beams());
        assert_eq!(shifted_top(beams(), Part::Meta, 0), beams());
    }

    #[test]
    fn an_element_added_in_an_item_moves_what_is_after_it_in_that_item_only() {
        let first = beams().item_at(0).unwrap();
        let control_points = first.element_at(1, 0x300A_0111).unwrap();
        let cp = control_points.item_at(0).unwrap();
        // Added at index 1 of the first beam: the control points move on.
        let moved = shifted(cp.clone(), Part::Body, &first.levels, 1);
        assert_eq!(moved.levels[1].element, 2);
        assert_eq!(moved.levels[0], cp.levels[0]);
        assert_eq!(moved.levels[2..], cp.levels[2..]);
        // Before the place, the item itself, another item and the other
        // part stay.
        let beam_number = first.element_at(0, 0x300A_00C0).unwrap();
        assert_eq!(
            shifted(beam_number.clone(), Part::Body, &first.levels, 1),
            beam_number
        );
        assert_eq!(shifted(first.clone(), Part::Body, &first.levels, 0), first);
        let second = beams()
            .item_at(1)
            .unwrap()
            .element_at(0, 0x300A_00C0)
            .unwrap();
        assert_eq!(
            shifted(second.clone(), Part::Body, &first.levels, 0),
            second
        );
        assert_eq!(shifted(cp.clone(), Part::Meta, &first.levels, 0), cp);
        // With no item levels, a top-level shift.
        assert_eq!(shifted(beams(), Part::Body, &[], 3).levels[0].element, 4);

        let mut expansion = TagExpansion::new();
        expansion.expand_all(&file());
        expansion.shift_at(Part::Body, &first.levels, 0);
        assert!(expansion.is_open(&first));
        assert!(!expansion.is_open(&cp));
        assert!(expansion.is_open(&moved));
        assert_eq!(expansion.open_count(), 5);
    }

    #[test]
    fn paths_follow_their_items_when_items_are_added_removed_or_moved() {
        let first = beams().item_at(0).unwrap();
        let second = beams().item_at(1).unwrap();
        let inside_first = first.element_at(1, 0x300A_0111).unwrap();
        let inside_second = second.element_at(0, 0x300A_00C0).unwrap();
        let item = |path: &NodePath| path.levels[0].item;
        // Added before the second: it moves on; the first stays.
        let shift = ItemShift::Inserted(1);
        assert_eq!(
            item_shifted(first.clone(), &beams(), shift),
            Some(first.clone())
        );
        let moved = item_shifted(inside_second.clone(), &beams(), shift).unwrap();
        assert_eq!(item(&moved), Some(2));
        assert_eq!(moved.levels[1], inside_second.levels[1]);
        // Removed: its paths are gone, the later ones move back.
        let shift = ItemShift::Removed(0);
        assert_eq!(item_shifted(inside_first.clone(), &beams(), shift), None);
        assert_eq!(
            item(&item_shifted(second.clone(), &beams(), shift).unwrap()),
            Some(0)
        );
        // Moved: the item to its place, the ones between it make room.
        let shift = ItemShift::Moved { from: 1, to: 0 };
        assert_eq!(
            item(&item_shifted(second.clone(), &beams(), shift).unwrap()),
            Some(0)
        );
        assert_eq!(
            item(&item_shifted(first.clone(), &beams(), shift).unwrap()),
            Some(1)
        );
        assert_eq!(
            (0..5)
                .map(|i| ItemShift::Moved { from: 3, to: 1 }.index(i))
                .collect::<Vec<_>>(),
            [Some(0), Some(2), Some(3), Some(1), Some(4)]
        );
        assert_eq!(
            (0..5)
                .map(|i| ItemShift::Moved { from: 1, to: 3 }.index(i))
                .collect::<Vec<_>>(),
            [Some(0), Some(3), Some(1), Some(2), Some(4)]
        );
        // The sequence itself, another sequence and the other part stay.
        assert_eq!(item_shifted(beams(), &beams(), shift), Some(beams()));
        let other = NodePath::top(Part::Body, 1, 0x0010_0010);
        assert_eq!(item_shifted(other.clone(), &beams(), shift), Some(other));
        let mut meta = second.clone();
        meta.part = Part::Meta;
        assert_eq!(item_shifted(meta.clone(), &beams(), shift), Some(meta));
        // Nested: the control points of the first beam.
        let points = inside_first.clone();
        let cp = points.item_at(0).unwrap();
        assert_eq!(
            item_shifted(cp.clone(), &points, ItemShift::Inserted(0))
                .unwrap()
                .levels[1]
                .item,
            Some(1)
        );

        let mut expansion = TagExpansion::new();
        expansion.expand_all(&file());
        expansion.shift_items(&beams(), ItemShift::Removed(0));
        // The first beam and its control points and item are forgotten.
        assert_eq!(expansion.open_count(), 2);
        assert!(expansion.is_open(&beams()));
        assert!(expansion.is_open(&first));
    }

    #[test]
    fn item_steps_address_an_item_by_tag() {
        let mut file = file();
        let cp = beams()
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap();
        assert_eq!(
            cp.item_steps(&file),
            Some(vec![
                PathStep {
                    sequence: 0x300A_00B0,
                    item: 0
                },
                PathStep {
                    sequence: 0x300A_0111,
                    item: 0
                },
            ])
        );
        // An element, an item that is not there, and a meta path have none.
        assert_eq!(beams().item_steps(&file), None);
        assert_eq!(beams().item_at(2).unwrap().item_steps(&file), None);
        let mut meta = cp.clone();
        meta.part = Part::Meta;
        assert_eq!(meta.item_steps(&file), None);
        // An item of a repeated sequence's second occurrence.
        file.body
            .elements
            .push(sq(0x300A_00B0, vec![vec![text(0x300A_00C0, b"IS", b"3 ")]]));
        let late = NodePath::top(Part::Body, 4, 0x300A_00B0)
            .item_at(0)
            .unwrap();
        assert!(late.item(&file).is_some());
        assert_eq!(late.item_steps(&file), None);
    }
}
