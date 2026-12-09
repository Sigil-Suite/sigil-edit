// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a row of the tag tree can be edited as (requirements 4.1 and 8.4).
//!
//! [`Workspace::edit_target`] says whether the element of a row can have
//! its value edited in place, and if so gives an [`EditTarget`]: where it is,
//! the VR and VM it is checked against, how its bytes are written, and the
//! text the edit starts from. [`EditTarget::stage`] turns what the user typed
//! into an [`Edit`] for [`Workspace::apply`], or says why it cannot be
//! stored, so a caller never builds bytes itself (12.2).
//!
//! [`Workspace::can_delete`] says whether a row's element can be deleted:
//! as for a value edit, but a sequence or a value with no text form may be.
//!
//! [`EditTarget::offers_switch`] says whether a value blocked because the
//! file's character set cannot hold it (8.5) offers *Switch file to UTF-8
//! (ISO_IR 192)…*.
//!
//! [`EditTarget::warning`] gives the warning an edit shows while it is open:
//! for (0002,0010) Transfer Syntax UID, that the edit changes only the
//! label, not how the data is encoded (8.6).

use std::fmt;

use sigiledit_dicom::{ByteOrder, DicomFile, ElementPath, Value, contents_order};
use sigiledit_standard::SpecificCharacterSet;
use sigiledit_standard::schema::Format;

use crate::commands::Edit;
use crate::tags::path::{NodePath, Part, part_of};
use crate::tags::rows::{naming, shown_vr};
use crate::tags::value::{ValueContext, is_pixel_tag};
use crate::text::charset_of;
use crate::validate::{self, Blocked, EncodeFailure, Validity};
use crate::workspace::{FileId, Workspace};

/// (0002,0010) Transfer Syntax UID.
const TRANSFER_SYNTAX_UID: u32 = 0x0002_0010;

/// The warning shown under the field while (0002,0010) Transfer Syntax UID
/// is edited (requirement 8.6): the edit changes only the tag, and the body
/// is still written in the encoding it was read in.
pub const TRANSFER_SYNTAX_WARNING: &str = "Editing this changes only the label, not how the data is encoded. The file may become unreadable if they no longer match.";

/// One element whose value can be edited in place, and what checking and
/// writing its value needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditTarget {
    /// The open file.
    pub file: FileId,
    /// The element, by tag, as the edit addresses it.
    pub path: ElementPath,
    /// The VR the value is checked and written as: the one the tag tree
    /// shows.
    pub vr: String,
    /// The VM from the dictionary, or `—` when none names the element.
    pub vm: String,
    /// The element's name.
    pub name: String,
    /// The file's Specific Character Set, which text is written in.
    pub charset: SpecificCharacterSet,
    /// The byte order binary numbers are written in.
    pub order: ByteOrder,
    /// The value as the edit starts: whole, never cut or summarized.
    pub text: String,
}

/// Why a row's value cannot be edited in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotEditable {
    /// The file is not open, or the row is not in it.
    NotFound,
    /// The row is an item, not an element.
    Item,
    /// The row is a sequence.
    Sequence,
    /// The element is not the first with its tag in its data set, or is
    /// inside one that is not, so an edit cannot address it.
    NotAddressable,
    /// The value is not held whole: Pixel Data, or encapsulated data.
    NotAValue,
    /// The top-level Pixel Data, which is passed through as it is.
    PixelData,
    /// The file's body is deflated.
    Deflated,
    /// The VR has no text form (OB, OD, OF, OL, OV, OW, UN, SQ), or the
    /// value's length is not a whole number of its binary values.
    NoTextForm,
}

impl fmt::Display for NotEditable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotEditable::NotFound => "The element is not in the file",
            NotEditable::Item => "An item has no value",
            NotEditable::Sequence => "A sequence has no value of its own",
            NotEditable::NotAddressable => {
                "Only the first element with a tag in its data set can be edited"
            }
            NotEditable::NotAValue => "The value is not held as a value",
            NotEditable::PixelData => "Pixel Data cannot be edited",
            NotEditable::Deflated => "A file with a deflated transfer syntax cannot be edited",
            NotEditable::NoTextForm => "The value has no text form",
        })
    }
}

/// Why typed text was not staged. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageError {
    /// The value cannot be stored in its VR or VM, and was not written
    /// anyway, or cannot be.
    Blocked(Blocked),
    /// The value has no bytes to store: a number is not one, or, should
    /// the check and the encoding ever disagree, the file's character set
    /// cannot hold a character.
    Encode(EncodeFailure),
}

impl StageError {
    /// The reason shown under the field.
    pub fn reason(&self) -> String {
        match self {
            StageError::Blocked(blocked) => blocked.reason.clone(),
            StageError::Encode(failure) => format!("Can't be stored: {failure}"),
        }
    }
}

impl EditTarget {
    /// What [`validate::check`] says of `text` typed into this element; in
    /// the File Meta Information, [`validate::check_file_meta`].
    pub fn check(&self, text: &str) -> Validity {
        if self.in_meta() {
            validate::check_file_meta(&self.vr, &self.vm, text)
        } else {
            validate::check(&self.vr, &self.vm, &self.charset, text)
        }
    }

    /// Whether the element is in the File Meta Information (group 0002).
    fn in_meta(&self) -> bool {
        self.path.steps.is_empty() && self.path.tag >> 16 == 0x0002
    }

    /// The warning shown while this element is edited, if it has one: for
    /// the top-level (0002,0010) Transfer Syntax UID,
    /// [`TRANSFER_SYNTAX_WARNING`]. The edit itself is staged as any other.
    pub fn warning(&self) -> Option<&'static str> {
        (self.path == ElementPath::top(TRANSFER_SYNTAX_UID)).then_some(TRANSFER_SYNTAX_WARNING)
    }

    /// Whether `text` is blocked because the file's character set cannot
    /// hold it (8.5), in the body, where switching the file to UTF-8 would
    /// let it be stored: the block offers *Switch file to UTF-8 (ISO_IR
    /// 192)…*. The File Meta Information is always in the default
    /// repertoire, which no switch changes.
    pub fn offers_switch(&self, text: &str) -> bool {
        !self.in_meta()
            && matches!(
                self.check(text),
                Validity::Blocked(Blocked { charset: true, .. })
            )
    }

    /// The edit that sets this element's value to `text`, as one pending
    /// change once applied. A value that cannot be stored is refused unless
    /// `overridden`, and its block can be overridden: then it is stored
    /// exactly as typed and the edit records the override (8.4). A value
    /// with no bytes to store, such as one the file's character set cannot
    /// hold (8.5), is always refused.
    pub fn stage(&self, text: &str, overridden: bool) -> Result<Edit, StageError> {
        let blocked = match self.check(text) {
            Validity::Valid(_) => false,
            Validity::Blocked(blocked) if overridden && blocked.overridable => true,
            Validity::Blocked(blocked) => return Err(StageError::Blocked(blocked)),
        };
        let value = validate::encode(&self.vr, text, &self.charset, self.order)
            .map_err(StageError::Encode)?;
        Ok(Edit::SetValue {
            file: self.file,
            path: self.path.clone(),
            value,
            overridden: blocked,
        })
    }
}

/// The byte order of the values in the data set holding the element at
/// `node`: the meta group's, the body's, or inside an implicit UN sequence,
/// little endian.
fn order_at(file: &DicomFile, node: &NodePath) -> ByteOrder {
    let mut order = match node.part {
        Part::Meta => ByteOrder::Little,
        Part::Body => file.transfer_syntax.byte_order,
    };
    let mut data_set = part_of(file, node.part);
    for level in &node.levels[..node.levels.len().saturating_sub(1)] {
        let Some(element) = data_set.elements.get(level.element) else {
            break;
        };
        order = contents_order(element, order);
        match (&element.value, level.item) {
            (Value::Sequence(sequence), Some(item)) if item < sequence.items.len() => {
                data_set = &sequence.items[item].data_set;
            }
            _ => break,
        }
    }
    order
}

/// Whether `vr` has a text form an edit can type.
pub(crate) fn has_text_form(vr: &str) -> bool {
    sigiledit_standard::vr::rule(vr)
        .is_some_and(|rule| !matches!(rule.format, Format::Binary | Format::Sequence))
}

impl Workspace {
    /// The checks a value edit and a deletion share: the row is an element
    /// of an open file that an edit can address, and neither the top-level
    /// Pixel Data nor in a deflated file.
    fn addressable(&self, file: FileId, node: &NodePath) -> Result<ElementPath, NotEditable> {
        let open = self.get(file).ok_or(NotEditable::NotFound)?;
        if node.is_item() {
            return Err(NotEditable::Item);
        }
        let element = node.element(&open.file).ok_or(NotEditable::NotFound)?;
        let path = node
            .element_path(&open.file)
            .ok_or(NotEditable::NotAddressable)?;
        if open.file.transfer_syntax.deflated {
            return Err(NotEditable::Deflated);
        }
        if node.part == Part::Body && path.steps.is_empty() && is_pixel_tag(path.tag) {
            return Err(NotEditable::PixelData);
        }
        if element.value == Value::NotLoaded {
            return Err(NotEditable::NotAValue);
        }
        Ok(path)
    }

    /// Whether the element of the row at `node` of `file` can have its
    /// value edited in place, and if so what the edit needs: it must be an
    /// element, not an item or a sequence; the first with its tag, as an
    /// edit addresses it; hold a plain value; not be the top-level Pixel
    /// Data; not be in a deflated file; and have a VR with a text form.
    /// (0002,0010) Transfer Syntax UID is a target, with a
    /// [`EditTarget::warning`] (8.6).
    pub fn edit_target(&self, file: FileId, node: &NodePath) -> Result<EditTarget, NotEditable> {
        let path = self.addressable(file, node)?;
        let open = self.get(file).ok_or(NotEditable::NotFound)?;
        let element = node.element(&open.file).ok_or(NotEditable::NotFound)?;
        match &element.value {
            Value::Bytes(_) => {}
            Value::Sequence(_) => return Err(NotEditable::Sequence),
            _ => return Err(NotEditable::NotAValue),
        }
        let naming = naming(element, self.private_dictionaries());
        let vr = shown_vr(element, &naming);
        if !has_text_form(&vr) || !validate::has_editable_text(element, &vr) {
            return Err(NotEditable::NoTextForm);
        }
        let cx = match node.part {
            Part::Meta => ValueContext::meta(),
            Part::Body => ValueContext {
                charset: charset_of(&open.file),
                order: order_at(&open.file, node),
                pixel_data: None,
                frames: 1,
            },
        };
        let text = validate::editable_text(element, &vr, &cx).ok_or(NotEditable::NoTextForm)?;
        Ok(EditTarget {
            file,
            path,
            vr,
            vm: naming.vm,
            name: naming.name,
            charset: cx.charset,
            order: cx.order,
            text,
        })
    }

    /// Whether the element of the row at `node` of `file` can have its
    /// value edited in place: [`Workspace::edit_target`] would give a
    /// target. Unlike it, this does not decode the value, so it is cheap
    /// enough to ask for every row of the tag tree, Contour Data included.
    pub fn can_edit_value(&self, file: FileId, node: &NodePath) -> bool {
        if self.addressable(file, node).is_err() {
            return false;
        }
        let Some(element) = self.get(file).and_then(|open| node.element(&open.file)) else {
            return false;
        };
        if !matches!(element.value, Value::Bytes(_)) {
            return false;
        }
        let vr = shown_vr(element, &naming(element, self.private_dictionaries()));
        has_text_form(&vr) && validate::has_editable_text(element, &vr)
    }

    /// Whether the element of the row at `node` of `file` can be deleted:
    /// as for [`Workspace::edit_target`], but a sequence, and a value with no
    /// text form, may be. (0002,0010) Transfer Syntax UID, whose value may
    /// be edited, is never deleted.
    pub fn can_delete(&self, file: FileId, node: &NodePath) -> bool {
        self.addressable(file, node)
            .is_ok_and(|path| !(node.part == Part::Meta && path.tag == TRANSFER_SYNTAX_UID))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandKind, Source};
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::tests::{file, sq, text};
    use crate::workspace::Location;
    use sigiledit_dicom::{HeaderForm, Length, Vr};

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

    const ID: FileId = FileId(0);

    fn beams() -> NodePath {
        NodePath::top(Part::Body, 3, 0x300A_00B0)
    }

    fn angle() -> NodePath {
        beams()
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_011E)
            .unwrap()
    }

    #[test]
    fn an_element_with_a_text_value_is_an_edit_target() {
        let workspace = workspace(file());
        let name = workspace
            .edit_target(ID, &NodePath::top(Part::Body, 1, 0x0010_0010))
            .unwrap();
        assert_eq!(name.path, ElementPath::top(0x0010_0010));
        assert_eq!(
            (
                name.vr.as_str(),
                name.vm.as_str(),
                name.name.as_str(),
                name.text.as_str()
            ),
            ("PN", "1", "Patient's Name", "A^B")
        );
        assert_eq!(name.charset.name(), "ISO_IR 100");
        let angle = workspace.edit_target(ID, &angle()).unwrap();
        assert_eq!(angle.path.steps.len(), 2);
        assert_eq!((angle.vr.as_str(), angle.text.as_str()), ("DS", "181.0"));
        // The meta group, in the default repertoire and little endian.
        let mut meta_file = file();
        meta_file
            .meta
            .elements
            .push(text(0x0002_0012, b"UI", b"2.25.9\0"));
        let meta = workspace_with(meta_file)
            .edit_target(ID, &NodePath::top(Part::Meta, 1, 0x0002_0012))
            .unwrap();
        assert_eq!(meta.text, "2.25.9");
        assert_eq!(meta.order, ByteOrder::Little);
    }

    fn workspace_with(file: DicomFile) -> Workspace {
        workspace(file)
    }

    #[test]
    fn items_sequences_repeats_and_binary_values_are_not_edited_in_place() {
        let mut with_ob = file();
        with_ob.body.elements.push(sigiledit_dicom::Element {
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            ..text(0x0009_1001, b"OB", &[1, 2])
        });
        let workspace = workspace(with_ob);
        for (node, why) in [
            (beams().item_at(0).unwrap(), NotEditable::Item),
            (beams(), NotEditable::Sequence),
            (
                NodePath::top(Part::Body, 2, 0x0010_0010),
                NotEditable::NotAddressable,
            ),
            (
                NodePath::top(Part::Body, 4, 0x0009_1001),
                NotEditable::NoTextForm,
            ),
            (
                NodePath::top(Part::Body, 9, 0x0010_0010),
                NotEditable::NotFound,
            ),
        ] {
            assert_eq!(workspace.edit_target(ID, &node), Err(why), "{node:?}");
            assert!(!workspace.can_edit_value(ID, &node), "{node:?}");
        }
        assert_eq!(
            workspace.edit_target(FileId(9), &beams()),
            Err(NotEditable::NotFound)
        );
        assert!(!workspace.can_edit_value(FileId(9), &beams()));
    }

    // The tag tree's cheap check agrees with `edit_target`, binary numbers
    // of a length that is no whole number of values included.
    #[test]
    fn can_edit_value_agrees_with_edit_target() {
        let mut more = file();
        for (tag, vr, bytes) in [
            (0x0009_1002, b"US", &[1u8, 0, 2, 0][..]),
            (0x0009_1003, b"US", &[1u8, 0, 2][..]),
            (0x0009_1004, b"FD", &[0u8; 8][..]),
        ] {
            more.body.elements.push(text(tag, vr, bytes));
        }
        let workspace = workspace(more);
        let open = workspace.get(ID).unwrap();
        let mut nodes = vec![beams(), angle(), beams().item_at(0).unwrap()];
        for (index, element) in open.file.meta.elements.iter().enumerate() {
            nodes.push(NodePath::top(Part::Meta, index, element.tag));
        }
        for (index, element) in open.file.body.elements.iter().enumerate() {
            nodes.push(NodePath::top(Part::Body, index, element.tag));
        }
        let mut editable = 0;
        for node in &nodes {
            let target = workspace.edit_target(ID, node).is_ok();
            assert_eq!(workspace.can_edit_value(ID, node), target, "{node:?}");
            editable += usize::from(target);
        }
        assert!(editable > 2, "some rows are editable");
    }

    // @req-8.6 @unit: the Transfer Syntax UID is edited in place, with its
    // warning; it is still never deleted.
    #[test]
    fn the_transfer_syntax_uid_is_an_edit_target_with_a_warning() {
        let workspace = workspace(file());
        let node = NodePath::top(Part::Meta, 0, 0x0002_0010);
        let target = workspace.edit_target(ID, &node).unwrap();
        assert_eq!(target.path, ElementPath::top(0x0002_0010));
        assert_eq!(
            (target.vr.as_str(), target.text.as_str()),
            ("UI", "1.2.840.10008.1.2.1")
        );
        assert_eq!(target.warning(), Some(TRANSFER_SYNTAX_WARNING));
        assert_eq!(
            TRANSFER_SYNTAX_WARNING,
            "Editing this changes only the label, not how the data is encoded. \
             The file may become unreadable if they no longer match."
        );
        assert!(!workspace.can_delete(ID, &node));
        // Staged, it is one value edit of that tag alone.
        assert_eq!(
            target.stage("1.2.840.10008.1.2", false),
            Ok(Edit::SetValue {
                file: ID,
                path: ElementPath::top(0x0002_0010),
                value: b"1.2.840.10008.1.2".to_vec(),
                overridden: false,
            })
        );
        // No other row warns.
        let name = workspace
            .edit_target(ID, &NodePath::top(Part::Body, 1, 0x0010_0010))
            .unwrap();
        assert_eq!(name.warning(), None);
        // In a deflated file it stays locked, as every element does.
        let mut deflated = file();
        deflated.transfer_syntax =
            sigiledit_dicom::TransferSyntax::from_uid("1.2.840.10008.1.2.1.99");
        assert_eq!(
            workspace_with(deflated).edit_target(ID, &node),
            Err(NotEditable::Deflated)
        );
    }

    #[test]
    fn a_sequence_or_binary_value_can_be_deleted_but_not_an_item_or_a_repeat() {
        let mut with_ob = file();
        with_ob.body.elements.push(sigiledit_dicom::Element {
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            ..text(0x0009_1001, b"OB", &[1, 2])
        });
        let workspace = workspace(with_ob);
        assert!(workspace.can_delete(ID, &beams()));
        assert!(workspace.can_delete(ID, &NodePath::top(Part::Body, 4, 0x0009_1001)));
        assert!(workspace.can_delete(ID, &angle()));
        assert!(!workspace.can_delete(ID, &beams().item_at(0).unwrap()));
        assert!(!workspace.can_delete(ID, &NodePath::top(Part::Body, 2, 0x0010_0010)));
        assert!(!workspace.can_delete(ID, &NodePath::top(Part::Meta, 0, 0x0002_0010)));
    }

    #[test]
    fn pixel_data_and_a_deflated_file_are_not_edited() {
        let mut pixels = file();
        pixels.body.elements.push(sigiledit_dicom::Element {
            tag: 0x7FE0_0010,
            vr: Vr::OW,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length: Length::Defined(8),
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        });
        let node = NodePath::top(Part::Body, 4, 0x7FE0_0010);
        let workspace = workspace(pixels);
        assert_eq!(
            workspace.edit_target(ID, &node),
            Err(NotEditable::PixelData)
        );
        assert!(!workspace.can_delete(ID, &node));

        let mut deflated = file();
        deflated.transfer_syntax =
            sigiledit_dicom::TransferSyntax::from_uid("1.2.840.10008.1.2.1.99");
        let workspace = workspace_with(deflated);
        let name = NodePath::top(Part::Body, 1, 0x0010_0010);
        assert_eq!(workspace.edit_target(ID, &name), Err(NotEditable::Deflated));
        assert!(!workspace.can_delete(ID, &name));
    }

    #[test]
    fn values_inside_an_implicit_un_sequence_are_little_endian() {
        let mut big = file();
        big.transfer_syntax = sigiledit_dicom::TransferSyntax::from_uid("1.2.840.10008.1.2.2");
        let mut un = sq(
            0x0008_1115,
            vec![vec![text(0x0028_0010, b"US", &[0x00, 0x02])]],
        );
        un.vr = Vr::UN;
        big.body.elements.push(un);
        big.body
            .elements
            .push(text(0x0028_0011, b"US", &[0x00, 0x02]));
        let workspace = workspace(big);
        let nested = NodePath::top(Part::Body, 4, 0x0008_1115)
            .item_at(0)
            .unwrap()
            .element_at(0, 0x0028_0010)
            .unwrap();
        let target = workspace.edit_target(ID, &nested).unwrap();
        assert_eq!(
            (target.order, target.text.as_str()),
            (ByteOrder::Little, "512")
        );
        let top = workspace
            .edit_target(ID, &NodePath::top(Part::Body, 5, 0x0028_0011))
            .unwrap();
        assert_eq!((top.order, top.text.as_str()), (ByteOrder::Big, "2"));
    }

    #[test]
    fn staging_refuses_a_blocked_value_unless_it_is_written_anyway() {
        let mut workspace = workspace(file());
        let target = workspace.edit_target(ID, &angle()).unwrap();
        assert_eq!(
            target.stage("190.5", false),
            Ok(Edit::SetValue {
                file: ID,
                path: target.path.clone(),
                value: b"190.5".to_vec(),
                overridden: false,
            })
        );
        let Err(StageError::Blocked(blocked)) = target.stage("abc", false) else {
            panic!("abc is not a decimal string");
        };
        assert!(blocked.reason.contains("not a decimal string"));
        let forced = target.stage("abc", true).unwrap();
        assert_eq!(
            forced,
            Edit::SetValue {
                file: ID,
                path: target.path.clone(),
                value: b"abc".to_vec(),
                overridden: true,
            }
        );
        // A valid value written "anyway" is not an override.
        assert!(matches!(
            target.stage("1", true),
            Ok(Edit::SetValue {
                overridden: false,
                ..
            })
        ));
        // Applied, the forced value is stored exactly as typed, padded.
        workspace
            .apply(CommandKind::SetValue, vec![forced], Source::User)
            .unwrap();
        assert!(workspace.is_overridden(ID, &target.path));
    }

    #[test]
    fn a_value_with_no_bytes_to_store_is_refused_even_written_anyway() {
        let workspace = workspace(file());
        let name = workspace
            .edit_target(ID, &NodePath::top(Part::Body, 1, 0x0010_0010))
            .unwrap();
        let refused = name.stage("李^华", true).unwrap_err();
        let StageError::Blocked(blocked) = &refused else {
            panic!("blocked by the character set: {refused:?}");
        };
        assert!(blocked.charset && !blocked.overridable);
        assert_eq!(
            refused.reason(),
            "This file's character set is ISO_IR 100 (Latin-1), which can't store 李 or 华."
        );
        let mut us = file();
        us.body
            .elements
            .push(text(0x0028_0010, b"US", &[0x00, 0x02]));
        let workspace = workspace_with(us);
        let rows = workspace
            .edit_target(ID, &NodePath::top(Part::Body, 4, 0x0028_0010))
            .unwrap();
        let Err(StageError::Blocked(blocked)) = rows.stage("abc", true) else {
            panic!("abc is not a number");
        };
        assert!(!blocked.overridable);
    }

    // @req-8.5 @unit: the character-set block offers the switch, in the body.
    #[test]
    fn a_character_set_block_offers_the_switch_in_the_body_only() {
        let mut meta_file = file();
        meta_file
            .meta
            .elements
            .push(text(0x0002_0013, b"SH", b"SIGIL "));
        let workspace = workspace(meta_file);
        let name = workspace
            .edit_target(ID, &NodePath::top(Part::Body, 1, 0x0010_0010))
            .unwrap();
        assert!(name.offers_switch("山田^太郎"));
        assert!(!name.offers_switch("Müller"));
        // A block for another reason offers nothing.
        assert!(!name.offers_switch(&"A".repeat(70)));
        let meta = workspace
            .edit_target(ID, &NodePath::top(Part::Meta, 1, 0x0002_0013))
            .unwrap();
        assert!(matches!(
            meta.check("é"),
            Validity::Blocked(Blocked { charset: true, .. })
        ));
        assert!(!meta.offers_switch("é"));
        // The reason names the File Meta Information, not the body's
        // ISO_IR 100, which could store é.
        assert_eq!(
            meta.stage("é", true).unwrap_err().reason(),
            "File Meta Information holds only the default repertoire (ASCII), which can't \
             store é."
        );
        assert!(name.check("Müller").is_valid());
    }
}
