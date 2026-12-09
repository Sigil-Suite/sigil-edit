// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sequence items (requirement 4.2): adding an empty item, removing one and
//! moving one up or down, at any depth.
//!
//! - [`Workspace::item_place`] works out which sequence the row selected in
//!   the tag tree acts on: a selected sequence, or the sequence of a
//!   selected item, and which item.
//! - [`Workspace::add_item`] adds an empty item after the selected item, or
//!   at the end of a selected sequence, as one [`CommandKind::ItemAdd`]
//!   command; [`Workspace::remove_item`] removes the selected item
//!   ([`CommandKind::ItemRemove`]); [`Workspace::move_item`] moves it one
//!   place up or down ([`CommandKind::ItemMove`]). Each is one line in
//!   pending changes, and one undo.
//! - [`Workspace::can_add_item`], [`Workspace::can_remove_item`] and
//!   [`Workspace::can_move_item`] say whether each can act, for the menus.
//!
//! An item change changes no other element but the lengths of the enclosing
//! sequences and items and the group lengths (9.2), which the file keeps
//! exact. Nothing is written to disk.

use std::fmt;

use sigiledit_dicom::{DataSet, ElementPath, Item, Length, Value, Vr};

use crate::adding::NotAddable;
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::tags::path::{NodePath, Part};
use crate::workspace::{FileId, Workspace};

/// The sequence an item command acts on, and the item selected in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemPlace {
    /// The open file.
    pub file: FileId,
    /// The sequence, as an edit addresses it.
    pub sequence: ElementPath,
    /// The sequence's row, as the tag tree names it.
    pub node: NodePath,
    /// How many items it has.
    pub count: usize,
    /// The selected item, from 0; `None` when the sequence itself is
    /// selected.
    pub selected: Option<usize>,
}

impl ItemPlace {
    /// Where a new item goes: after the selected item, or at the end when
    /// the sequence is selected.
    pub fn insert_index(&self) -> usize {
        self.selected.map_or(self.count, |index| index + 1)
    }

    /// The row of item `index` of the sequence.
    pub fn item_node(&self, index: usize) -> Option<NodePath> {
        self.node.item_at(index)
    }
}

/// Which way an item moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemDirection {
    /// One place towards the first item.
    Up,
    /// One place towards the last item.
    Down,
}

/// Why an item command does nothing. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemError {
    /// The sequence cannot be changed: the file is not open or the row is
    /// not in it, the file is deflated, the sequence cannot be addressed,
    /// or it is stored as UN.
    NotAddable(NotAddable),
    /// The selected row is neither a sequence nor an item.
    NotASequence,
    /// The command acts on an item, and a sequence is selected.
    NoItem,
    /// The item is already first (up) or last (down).
    AtEnd(ItemDirection),
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for ItemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ItemError::NotAddable(why) => write!(f, "{why}. Nothing was changed."),
            ItemError::NotASequence => {
                f.write_str("Select a sequence or one of its items. Nothing was changed.")
            }
            ItemError::NoItem => f.write_str("Select an item. Nothing was changed."),
            ItemError::AtEnd(ItemDirection::Up) => {
                f.write_str("The item is already the first. Nothing was changed.")
            }
            ItemError::AtEnd(ItemDirection::Down) => {
                f.write_str("The item is already the last. Nothing was changed.")
            }
            ItemError::Apply(error) => write!(f, "Can't be changed: {error}. Nothing was changed."),
        }
    }
}

impl std::error::Error for ItemError {}

impl From<NotAddable> for ItemError {
    fn from(why: NotAddable) -> Self {
        ItemError::NotAddable(why)
    }
}

/// A new, empty item: a defined length of zero, which is valid whatever
/// form the sequence's other items take, and the smallest change.
pub fn empty_item() -> Item {
    Item {
        length: Length::Defined(0),
        data_set: DataSet::default(),
        delimiter_length: None,
    }
}

impl Workspace {
    /// The sequence the row `node` of `file` acts on for an item command: a
    /// selected sequence, with no item selected; or the sequence of a
    /// selected item, and that item.
    ///
    /// Refused when the row is neither, in the File Meta Information, for a
    /// deflated file, a sequence an edit cannot address (one that is not
    /// the first with its tag, or inside one), and a sequence stored as UN
    /// or inside one.
    pub fn item_place(&self, file: FileId, node: &NodePath) -> Result<ItemPlace, ItemError> {
        let open = self.get(file).ok_or(NotAddable::NotFound)?;
        let dicom = &open.file;
        if dicom.transfer_syntax.deflated {
            return Err(NotAddable::Deflated.into());
        }
        if node.part != Part::Body {
            return Err(ItemError::NotASequence);
        }
        let (sequence_node, selected) = if node.is_item() {
            let index = node.levels.last().and_then(|level| level.item);
            (node.parent().ok_or(NotAddable::NotFound)?, index)
        } else {
            (node.clone(), None)
        };
        let element = sequence_node.element(dicom).ok_or(NotAddable::NotFound)?;
        let Value::Sequence(sequence) = &element.value else {
            return Err(ItemError::NotASequence);
        };
        if element.vr != Vr::SQ {
            return Err(NotAddable::NotASequence.into());
        }
        // The item the sequence is in: refused as adding an element to it is.
        if let Some(item) = sequence_node.parent() {
            self.add_target(file, Some(&item))?;
        }
        let path = sequence_node
            .element_path(dicom)
            .ok_or(NotAddable::NotAddressable)?;
        let count = sequence.items.len();
        if selected.is_some_and(|index| index >= count) {
            return Err(NotAddable::NotFound.into());
        }
        Ok(ItemPlace {
            file,
            sequence: path,
            node: sequence_node,
            count,
            selected,
        })
    }

    /// Adds an empty item to the sequence the row `node` of `file` acts on
    /// ([`Workspace::item_place`]): after the selected item, or at the end
    /// when the sequence is selected, as one [`CommandKind::ItemAdd`]
    /// command asked for by `source`. Nothing is written to disk.
    pub fn add_item(
        &mut self,
        file: FileId,
        node: &NodePath,
        source: Source,
    ) -> Result<&Command, ItemError> {
        let place = self.item_place(file, node)?;
        let edit = Edit::InsertItem {
            file,
            index: place.insert_index(),
            sequence: place.sequence,
            item: empty_item(),
        };
        self.apply(CommandKind::ItemAdd, vec![edit], source)
            .map_err(ItemError::Apply)
    }

    /// Removes the item selected at `node` of `file`, as one
    /// [`CommandKind::ItemRemove`] command asked for by `source`. The items
    /// after it keep their order. Nothing is written to disk.
    pub fn remove_item(
        &mut self,
        file: FileId,
        node: &NodePath,
        source: Source,
    ) -> Result<&Command, ItemError> {
        let place = self.item_place(file, node)?;
        let index = place.selected.ok_or(ItemError::NoItem)?;
        let edit = Edit::RemoveItem {
            file,
            sequence: place.sequence,
            index,
        };
        self.apply(CommandKind::ItemRemove, vec![edit], source)
            .map_err(ItemError::Apply)
    }

    /// Moves the item selected at `node` of `file` one place `direction`, as
    /// one [`CommandKind::ItemMove`] command asked for by `source`. Refused
    /// for the first item up and the last down. Nothing is written to disk.
    pub fn move_item(
        &mut self,
        file: FileId,
        node: &NodePath,
        direction: ItemDirection,
        source: Source,
    ) -> Result<&Command, ItemError> {
        let place = self.item_place(file, node)?;
        let to = move_target(&place, direction)?;
        let edit = Edit::MoveItem {
            file,
            sequence: place.sequence,
            from: place.selected.ok_or(ItemError::NoItem)?,
            to,
        };
        self.apply(CommandKind::ItemMove, vec![edit], source)
            .map_err(ItemError::Apply)
    }

    /// Whether an item can be added where `node` of `file` is.
    pub fn can_add_item(&self, file: FileId, node: &NodePath) -> bool {
        self.item_place(file, node).is_ok()
    }

    /// Whether `node` of `file` is an item that can be removed.
    pub fn can_remove_item(&self, file: FileId, node: &NodePath) -> bool {
        self.item_place(file, node)
            .is_ok_and(|place| place.selected.is_some())
    }

    /// Whether `node` of `file` is an item that can move one place
    /// `direction`.
    pub fn can_move_item(&self, file: FileId, node: &NodePath, direction: ItemDirection) -> bool {
        self.item_place(file, node)
            .is_ok_and(|place| move_target(&place, direction).is_ok())
    }
}

/// Where the selected item of `place` goes when it moves one place
/// `direction`.
fn move_target(place: &ItemPlace, direction: ItemDirection) -> Result<usize, ItemError> {
    let from = place.selected.ok_or(ItemError::NoItem)?;
    match direction {
        ItemDirection::Up if from > 0 => Ok(from - 1),
        ItemDirection::Down if from + 1 < place.count => Ok(from + 1),
        _ => Err(ItemError::AtEnd(direction)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Change, Line};
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{file as tree_file, sq, text};
    use crate::workspace::Location;
    use sigiledit_dicom::{DicomFile, Element, PathStep, Sequence, TransferSyntax};

    const ID: FileId = FileId(0);
    const BEAMS: u32 = 0x300A_00B0;
    const BEAM_NUMBER: u32 = 0x300A_00C0;
    const CONTROL_POINTS: u32 = 0x300A_0111;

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

    fn beam(index: usize) -> NodePath {
        beams().item_at(index).unwrap()
    }

    fn control_points() -> NodePath {
        beam(0).element_at(1, CONTROL_POINTS).unwrap()
    }

    fn file_of(workspace: &Workspace) -> DicomFile {
        workspace.get(ID).unwrap().file.clone()
    }

    fn items(file: &DicomFile, path: &ElementPath) -> Vec<Item> {
        match &element_at(file, path).unwrap().value {
            Value::Sequence(sequence) => sequence.items.clone(),
            other => panic!("not a sequence: {other:?}"),
        }
    }

    /// The Beam Number of each beam: a marker of each item's identity.
    fn beam_numbers(workspace: &Workspace) -> Vec<String> {
        items(&file_of(workspace), &ElementPath::top(BEAMS))
            .iter()
            .map(
                |item| match item.data_set.get(BEAM_NUMBER).map(|e| &e.value) {
                    Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes).trim().to_owned(),
                    _ => "new".to_owned(),
                },
            )
            .collect()
    }

    fn lines(command: &Command) -> Vec<&str> {
        command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect()
    }

    #[test]
    fn the_place_is_a_selected_sequence_or_the_sequence_of_a_selected_item() {
        let workspace = workspace(tree_file());
        let place = workspace.item_place(ID, &beams()).unwrap();
        assert_eq!(place.sequence, ElementPath::top(BEAMS));
        assert_eq!(place.node, beams());
        assert_eq!((place.count, place.selected), (2, None));
        assert_eq!(place.insert_index(), 2);
        let place = workspace.item_place(ID, &beam(0)).unwrap();
        assert_eq!((place.count, place.selected), (2, Some(0)));
        assert_eq!(place.insert_index(), 1);
        assert_eq!(place.item_node(1), Some(beam(1)));
        // Nested: the control points of beam 1.
        let place = workspace.item_place(ID, &control_points()).unwrap();
        assert_eq!(
            place.sequence,
            ElementPath::nested(
                vec![PathStep {
                    sequence: BEAMS,
                    item: 0
                }],
                CONTROL_POINTS
            )
        );
        // An element is not a sequence; nor is a meta row.
        for node in [
            NodePath::top(Part::Body, 1, 0x0010_0010),
            beam(0).element_at(0, BEAM_NUMBER).unwrap(),
            NodePath::top(Part::Meta, 0, 0x0002_0010),
        ] {
            assert_eq!(
                workspace.item_place(ID, &node),
                Err(ItemError::NotASequence),
                "{node:?}"
            );
        }
        assert_eq!(
            workspace.item_place(ID, &beam(5)),
            Err(ItemError::NotAddable(NotAddable::NotFound))
        );
    }

    #[test]
    fn deflated_unaddressable_and_un_sequences_are_refused() {
        let mut deflated = tree_file();
        deflated.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2.1.99");
        assert_eq!(
            workspace(deflated).item_place(ID, &beams()),
            Err(ItemError::NotAddable(NotAddable::Deflated))
        );
        // A second Beam Sequence: an ElementPath reaches only the first.
        let mut repeated = tree_file();
        repeated
            .body
            .elements
            .push(sq(BEAMS, vec![vec![text(BEAM_NUMBER, b"IS", b"3 ")]]));
        let late = NodePath::top(Part::Body, 4, BEAMS);
        let workspace_repeated = workspace(repeated);
        assert_eq!(
            workspace_repeated.item_place(ID, &late),
            Err(ItemError::NotAddable(NotAddable::NotAddressable))
        );
        assert_eq!(
            workspace_repeated.item_place(ID, &late.item_at(0).unwrap()),
            Err(ItemError::NotAddable(NotAddable::NotAddressable))
        );
        // A sequence stored as UN.
        let mut un = tree_file();
        let mut unknown = sq(0x0009_1010, vec![vec![text(0x0028_0010, b"US", &[0, 2])]]);
        unknown.vr = Vr::UN;
        un.body.elements.push(unknown);
        assert_eq!(
            workspace(un).item_place(ID, &NodePath::top(Part::Body, 4, 0x0009_1010)),
            Err(ItemError::NotAddable(NotAddable::NotASequence))
        );
    }

    // @req-4.2 @unit: an empty item is added at the end of a top-level
    // sequence, as one command of one line, and undo removes it.
    #[test]
    fn an_empty_item_is_added_at_the_end_of_a_selected_sequence() {
        let file = tree_file();
        let mut workspace = workspace(file.clone());
        let command = workspace
            .add_item(ID, &beams(), Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::ItemAdd);
        assert_eq!(command.description.title, "Add item to Beam Sequence");
        assert_eq!(lines(&command), ["Beam Sequence: (absent) → item 3"]);
        assert_eq!(
            command.changes,
            [Change::InsertItem {
                file: ID,
                path: ElementPath::top(BEAMS),
                index: 2,
                item: empty_item(),
            }]
        );
        assert_eq!(beam_numbers(&workspace), ["1", "2", "new"]);
        assert!(workspace.is_pending(ID, &ElementPath::top(BEAMS)));
        workspace.undo().unwrap();
        assert_eq!(file_of(&workspace), file);
        workspace.redo().unwrap();
        assert_eq!(beam_numbers(&workspace), ["1", "2", "new"]);
    }

    // @req-4.2 @unit: in the control point sequence of beam 1, two levels
    // down, after the selected item; the enclosing defined lengths take
    // its 8 bytes.
    #[test]
    fn an_item_is_added_two_levels_down_after_the_selected_item() {
        let mut file = tree_file();
        // Defined lengths on the way, which the file keeps exact.
        let Value::Sequence(beams_sq) = &mut file.body.elements[3].value else {
            panic!("the beam sequence");
        };
        beams_sq.items[0].length = Length::Defined(100);
        let Value::Sequence(points) = &mut beams_sq.items[0].data_set.elements[1].value else {
            panic!("the control points");
        };
        points.items[0].length = Length::Defined(14);
        beams_sq.items[0].data_set.elements[1].length = Length::Defined(30);
        let mut workspace = workspace(file.clone());
        let selected = control_points().item_at(0).unwrap();
        let command = workspace
            .add_item(ID, &selected, Source::Agent)
            .unwrap()
            .clone();
        assert_eq!(
            command.description.title,
            "Add item to Control Point Sequence [beam 1]"
        );
        assert_eq!(
            lines(&command),
            ["Control Point Sequence [beam 1]: (absent) → item 2"]
        );
        let edited = file_of(&workspace);
        let Value::Sequence(beams_sq) = &edited.body.elements[3].value else {
            panic!("the beam sequence");
        };
        assert_eq!(beams_sq.items[0].length, Length::Defined(108));
        let points = &beams_sq.items[0].data_set.elements[1];
        assert_eq!(points.length, Length::Defined(38));
        let Value::Sequence(sequence) = &points.value else {
            panic!("the control points");
        };
        assert_eq!(sequence.items.len(), 2);
        assert_eq!(sequence.items[1], empty_item());
        workspace.undo().unwrap();
        assert_eq!(file_of(&workspace), file);
    }

    // @req-4.2 @unit: removing an item keeps the others in their order.
    #[test]
    fn removing_an_item_keeps_the_order_of_the_others() {
        let mut file = tree_file();
        let Value::Sequence(sequence) = &mut file.body.elements[3].value else {
            panic!("the beam sequence");
        };
        sequence.items.push(Item {
            length: Length::Undefined,
            data_set: DataSet {
                elements: vec![text(BEAM_NUMBER, b"IS", b"3 ")],
            },
            delimiter_length: Some(0),
        });
        let mut workspace = workspace(file.clone());
        let command = workspace
            .remove_item(ID, &beam(1), Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.description.title, "Remove item 2 of Beam Sequence");
        assert_eq!(lines(&command), ["Beam Sequence: item 2 → (deleted)"]);
        assert_eq!(beam_numbers(&workspace), ["1", "3"]);
        workspace.undo().unwrap();
        assert_eq!(file_of(&workspace), file);
        // A sequence selected has no item to remove.
        assert_eq!(
            workspace.remove_item(ID, &beams(), Source::User),
            Err(ItemError::NoItem)
        );
    }

    // @req-4.2 @unit: the 4.2 scenario. Given three items, adding one,
    // removing the first and moving the last to the top gives the expected
    // order; each step is its own command and line, and three undos give
    // the file back.
    #[test]
    fn add_remove_first_and_move_last_to_the_top_gives_the_expected_order() {
        let mut file = tree_file();
        let Value::Sequence(sequence) = &mut file.body.elements[3].value else {
            panic!("the beam sequence");
        };
        sequence.items.push(Item {
            length: Length::Undefined,
            data_set: DataSet {
                elements: vec![text(BEAM_NUMBER, b"IS", b"3 ")],
            },
            delimiter_length: Some(0),
        });
        let mut workspace = workspace(file.clone());
        assert_eq!(beam_numbers(&workspace), ["1", "2", "3"]);

        workspace.add_item(ID, &beams(), Source::User).unwrap();
        assert_eq!(beam_numbers(&workspace), ["1", "2", "3", "new"]);
        workspace.remove_item(ID, &beam(0), Source::User).unwrap();
        assert_eq!(beam_numbers(&workspace), ["2", "3", "new"]);
        // The last, moved up twice to the top.
        workspace
            .move_item(ID, &beam(2), ItemDirection::Up, Source::User)
            .unwrap();
        workspace
            .move_item(ID, &beam(1), ItemDirection::Up, Source::User)
            .unwrap();
        assert_eq!(beam_numbers(&workspace), ["new", "2", "3"]);

        let pending: Vec<Vec<Line>> = workspace
            .pending()
            .iter()
            .map(|command| command.description.lines.clone())
            .collect();
        let texts: Vec<Vec<&str>> = pending
            .iter()
            .map(|lines| lines.iter().map(|l| l.text.as_str()).collect())
            .collect();
        assert_eq!(
            texts,
            [
                vec!["Beam Sequence: (absent) → item 4"],
                vec!["Beam Sequence: item 1 → (deleted)"],
                vec!["Beam Sequence: item 3 → item 2"],
                vec!["Beam Sequence: item 2 → item 1"],
            ]
        );
        let kinds: Vec<CommandKind> = workspace.pending().iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [
                CommandKind::ItemAdd,
                CommandKind::ItemRemove,
                CommandKind::ItemMove,
                CommandKind::ItemMove
            ]
        );
        assert_eq!(
            workspace.pending()[2].description.title,
            "Move item 3 of Beam Sequence"
        );
        while workspace.undo().is_some() {}
        assert_eq!(file_of(&workspace), file);
        for _ in 0..4 {
            workspace.redo().unwrap();
        }
        assert_eq!(beam_numbers(&workspace), ["new", "2", "3"]);
    }

    #[test]
    fn the_first_item_does_not_move_up_nor_the_last_down() {
        let file = tree_file();
        let mut workspace = workspace(file.clone());
        assert_eq!(
            workspace.move_item(ID, &beam(0), ItemDirection::Up, Source::User),
            Err(ItemError::AtEnd(ItemDirection::Up))
        );
        assert_eq!(
            workspace.move_item(ID, &beam(1), ItemDirection::Down, Source::User),
            Err(ItemError::AtEnd(ItemDirection::Down))
        );
        assert_eq!(
            workspace.move_item(ID, &beams(), ItemDirection::Down, Source::User),
            Err(ItemError::NoItem)
        );
        assert_eq!(file_of(&workspace), file);
        assert!(workspace.pending().is_empty());
        assert_eq!(
            ItemError::AtEnd(ItemDirection::Up).to_string(),
            "The item is already the first. Nothing was changed."
        );
        let moved = workspace
            .move_item(ID, &beam(0), ItemDirection::Down, Source::User)
            .unwrap()
            .clone();
        assert_eq!(moved.description.title, "Move item 1 of Beam Sequence");
        assert_eq!(beam_numbers(&workspace), ["2", "1"]);
    }

    #[test]
    fn the_menu_flags_follow_the_selection() {
        let mut file = tree_file();
        // An empty sequence: an item can be added, nothing removed.
        file.body.elements.push(sq(0x300E_0002, Vec::new()));
        let workspace = workspace(file);
        let empty = NodePath::top(Part::Body, 4, 0x300E_0002);
        let name = NodePath::top(Part::Body, 1, 0x0010_0010);
        let flags = |node: &NodePath| {
            (
                workspace.can_add_item(ID, node),
                workspace.can_remove_item(ID, node),
                workspace.can_move_item(ID, node, ItemDirection::Up),
                workspace.can_move_item(ID, node, ItemDirection::Down),
            )
        };
        assert_eq!(flags(&beams()), (true, false, false, false));
        assert_eq!(flags(&empty), (true, false, false, false));
        assert_eq!(flags(&beam(0)), (true, true, false, true));
        assert_eq!(flags(&beam(1)), (true, true, true, false));
        assert_eq!(flags(&name), (false, false, false, false));
        // The one control point of beam 1 can't move either way.
        let only = control_points().item_at(0).unwrap();
        assert_eq!(flags(&only), (true, true, false, false));
    }

    #[test]
    fn an_item_added_to_an_empty_sequence_is_its_first() {
        let mut file = tree_file();
        // A defined length of zero, as SE-29 adds a sequence.
        file.body.elements.push(Element {
            length: Length::Defined(0),
            value: Value::Sequence(Sequence {
                items: Vec::new(),
                delimiter_length: None,
            }),
            ..sq(0x300E_0002, Vec::new())
        });
        let mut workspace = workspace(file);
        let empty = NodePath::top(Part::Body, 4, 0x300E_0002);
        let command = workspace.add_item(ID, &empty, Source::User).unwrap();
        assert!(
            command.description.lines[0]
                .text
                .ends_with("(absent) → item 1")
        );
        let element = element_at(&file_of(&workspace), &ElementPath::top(0x300E_0002))
            .unwrap()
            .clone();
        assert_eq!(element.length, Length::Defined(8));
    }
}
