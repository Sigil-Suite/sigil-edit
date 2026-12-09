// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The smallest edits: set, remove and insert one element.
//!
//! [`DicomFile::set_value`] replaces one value and makes, in the model, the
//! only side effects requirement 9.2 allows: the edited element's own length
//! field, the defined lengths of the sequences and items enclosing it, and
//! the legacy group lengths (gggg,0000) of the groups that changed size,
//! (0002,0000) included. No other element changes (requirement 4.1). The
//! writer then writes the model as it is.
//!
//! [`DicomFile::restore_value`] is its exact inverse, for undo and redo:
//! it puts back a value's bytes as they were, unpadded, by the same rules.
//!
//! [`DicomFile::remove_element`] removes one element, a sequence included,
//! and [`DicomFile::insert_element`] puts it back where it was. The size it
//! occupies changes the enclosing defined lengths and group lengths by the
//! same rules, and nothing else.
//!
//! [`DicomFile::insert_item`] and [`DicomFile::remove_item`] add and take
//! away one item of a sequence, each the other's exact inverse, and change
//! the sequence's own defined length, the enclosing defined lengths and the
//! group lengths by the item's size, and nothing else.
//! [`DicomFile::move_item`] moves an item within its sequence, which
//! changes no length.
//!
//! The edit model itself (commands, undo, pending changes) is
//! `sigiledit-model`'s.

use crate::parser::{TRANSFER_SYNTAX_UID, is_pixel_tag};
use crate::private::assign_private_creators;
use crate::write::{contents_order, encoded_item_len, encoded_len, u32_bytes};
use crate::{
    ByteOrder, DataSet, DicomFile, EditError, Element, HeaderForm, Item, Length, LoadMode, Value,
    Vr,
};

/// One step into a sequence: the first element with the tag `sequence` in
/// the current data set, and its item number `item`, from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PathStep {
    /// The sequence's tag, group in the high 16 bits.
    pub sequence: u32,
    /// The item, from 0.
    pub item: usize,
}

/// Where an element is: the steps through nested sequences, then the
/// element's tag in the innermost data set. Each step and the tag address
/// the first element with that tag in its data set, as [`DataSet::get`]
/// does.
///
/// A path with no steps and a group 0002 tag addresses the File Meta
/// Information; any other path starts at the body.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ElementPath {
    /// The steps into nested sequences, outermost first.
    pub steps: Vec<PathStep>,
    /// The element's tag.
    pub tag: u32,
}

impl ElementPath {
    /// A top-level element, in the body or (for group 0002) the meta group.
    pub fn top(tag: u32) -> Self {
        ElementPath {
            steps: Vec::new(),
            tag,
        }
    }

    /// An element inside nested sequences.
    pub fn nested(steps: Vec<PathStep>, tag: u32) -> Self {
        ElementPath { steps, tag }
    }

    /// Whether the path addresses the meta group.
    fn in_meta(&self) -> bool {
        self.steps.is_empty() && self.tag >> 16 == 0x0002
    }
}

/// The VRs padded with a space (PS3.5 §6.2); UI is padded with NUL and
/// every other VR, unknown ones included, with 0x00.
const SPACE_PADDED: [&[u8; 2]; 16] = [
    b"AE", b"AS", b"CS", b"DA", b"DS", b"DT", b"IS", b"LO", b"LT", b"PN", b"SH", b"ST", b"TM",
    b"UC", b"UR", b"UT",
];

/// `value` padded to even length as `vr` requires.
pub fn pad_value(vr: Vr, mut value: Vec<u8>) -> Vec<u8> {
    if value.len() % 2 == 1 {
        value.push(if SPACE_PADDED.contains(&&vr.0) {
            b' '
        } else {
            0
        });
    }
    value
}

/// The largest value a length field of `form` can hold as a defined length.
fn max_length(form: HeaderForm) -> u64 {
    match form {
        HeaderForm::Explicit16 => 0xFFFF,
        _ => 0xFFFF_FFFE,
    }
}

/// `old + delta`, when it fits a length field of `form`.
fn adjusted(old: u32, delta: i64, form: HeaderForm) -> Result<u32, EditError> {
    let new = i64::from(old) + delta;
    if new < 0 || new as u64 > max_length(form) {
        return Err(EditError::TooLong);
    }
    Ok(new as u32)
}

fn find(data_set: &DataSet, tag: u32) -> Option<usize> {
    data_set.elements.iter().position(|e| e.tag == tag)
}

/// A path resolved in the file, changing nothing: each data set on the way
/// with its byte order, outermost first, the last being the one that holds
/// the element.
struct Route<'a> {
    /// Whether the path is in the meta group.
    in_meta: bool,
    /// The data sets, the root first.
    sets: Vec<(&'a DataSet, ByteOrder)>,
    /// At each enclosing level, the index of the sequence element and the
    /// item the path goes into.
    steps: Vec<(usize, usize)>,
    /// What an element missing from the innermost data set is.
    missing: EditError,
}

impl Route<'_> {
    /// The data set that holds the element, and its byte order.
    fn innermost(&self) -> (&DataSet, ByteOrder) {
        self.sets[self.sets.len() - 1]
    }

    /// The changes to the enclosing levels when the innermost data set
    /// changes size by `delta`, outermost first.
    fn enclosing(&self, delta: i64) -> Result<Vec<Level>, EditError> {
        let mut levels = Vec::with_capacity(self.steps.len());
        for (depth, &(changed, item)) in self.steps.iter().enumerate() {
            let (data_set, order) = self.sets[depth];
            let element = &data_set.elements[changed];
            let element_length = match element.length {
                Length::Defined(n) => Some(adjusted(n, delta, element.form)?),
                Length::Undefined => None,
            };
            let Value::Sequence(sequence) = &element.value else {
                unreachable!("each step is a sequence")
            };
            let item_length = match sequence.items[item].length {
                Length::Defined(n) => Some(adjusted(n, delta, HeaderForm::Implicit)?),
                Length::Undefined => None,
            };
            levels.push(Level {
                changed,
                item,
                element_length,
                item_length,
                group_length: group_length_change(data_set, element.tag, order, delta)?,
            });
        }
        Ok(levels)
    }
}

/// One enclosing level of a resolved path: the sequence element in it that
/// changes size and the item the path goes into.
struct Level {
    /// Index of the sequence element.
    changed: usize,
    /// The item the path goes into.
    item: usize,
    /// The sequence element's new length field, unless it is undefined.
    element_length: Option<u32>,
    /// The item's new length field, unless it is undefined.
    item_length: Option<u32>,
    /// The group length to rewrite: its index and new value bytes.
    group_length: Option<(usize, [u8; 4])>,
}

/// The new value of the first (gggg,0000) of `tag`'s group in `data_set`,
/// when it has to change because an element of that group changed size by
/// `delta`. A group length element itself changes no other group length.
fn group_length_change(
    data_set: &DataSet,
    tag: u32,
    order: ByteOrder,
    delta: i64,
) -> Result<Option<(usize, [u8; 4])>, EditError> {
    if delta == 0 || tag & 0xFFFF == 0 {
        return Ok(None);
    }
    let group = tag >> 16;
    let Some(index) = find(data_set, group << 16) else {
        return Ok(None);
    };
    let Value::Bytes(bytes) = &data_set.elements[index].value else {
        return Err(EditError::BadGroupLength);
    };
    let Ok(bytes) = <[u8; 4]>::try_from(bytes.as_slice()) else {
        return Err(EditError::BadGroupLength);
    };
    let old = match order {
        ByteOrder::Little => u32::from_le_bytes(bytes),
        ByteOrder::Big => u32::from_be_bytes(bytes),
    };
    let new = i64::from(old) + delta;
    let new = u32::try_from(new).map_err(|_| EditError::TooLong)?;
    Ok(Some((index, u32_bytes(new, order))))
}

/// Sets a group length found by [`group_length_change`].
fn set_group_length(data_set: &mut DataSet, change: Option<(usize, [u8; 4])>) {
    if let Some((index, bytes)) = change {
        data_set.elements[index].value = Value::Bytes(bytes.to_vec());
    }
}

impl DicomFile {
    /// Resolves the data set `path` leads to, changing nothing. Refuses a
    /// deflated body, the top-level Pixel Data and (0002,0010), and a path
    /// whose steps are not there or are not sequences.
    fn route(&self, path: &ElementPath) -> Result<Route<'_>, EditError> {
        self.route_for(path, false)
    }

    /// [`DicomFile::route`], for an edit of a value when `value_edit`: that
    /// may change (0002,0010) Transfer Syntax UID (requirement 8.6), since
    /// only the declared syntax changes and the body keeps the encoding it
    /// was parsed in. Removing or adding the element is still refused.
    fn route_for(&self, path: &ElementPath, value_edit: bool) -> Result<Route<'_>, EditError> {
        if self.transfer_syntax.deflated {
            return Err(EditError::Deflated);
        }
        let in_meta = path.in_meta();
        if path.steps.is_empty() && !in_meta && is_pixel_tag(path.tag) {
            return Err(EditError::PixelData);
        }
        if in_meta && path.tag == TRANSFER_SYNTAX_UID && !value_edit {
            return Err(EditError::TransferSyntax);
        }
        let (root, root_order) = if in_meta {
            (&self.meta, ByteOrder::Little)
        } else {
            (&self.body, self.transfer_syntax.byte_order)
        };
        let not_found_at_top = if self.not_all_loaded(in_meta) {
            EditError::NotLoaded
        } else {
            EditError::NotFound
        };
        let mut sets: Vec<(&DataSet, ByteOrder)> = vec![(root, root_order)];
        let mut steps = Vec::with_capacity(path.steps.len());
        for (depth, step) in path.steps.iter().enumerate() {
            let (data_set, order) = sets[depth];
            let index = find(data_set, step.sequence).ok_or(if depth == 0 {
                not_found_at_top
            } else {
                EditError::NotFound
            })?;
            let element = &data_set.elements[index];
            let Value::Sequence(sequence) = &element.value else {
                return Err(EditError::NotAValue);
            };
            let item = sequence.items.get(step.item).ok_or(EditError::NotFound)?;
            sets.push((&item.data_set, contents_order(element, order)));
            steps.push((index, step.item));
        }
        Ok(Route {
            in_meta,
            sets,
            steps,
            missing: if path.steps.is_empty() {
                not_found_at_top
            } else {
                EditError::NotFound
            },
        })
    }

    /// Whether the body's top level, unless `in_meta`, stops at Pixel Data
    /// not loaded, so an element may be missing only because it comes after.
    fn not_all_loaded(&self, in_meta: bool) -> bool {
        !in_meta
            && self.mode == LoadMode::HeaderFirst
            && self
                .body
                .elements
                .iter()
                .any(|e| e.value == Value::NotLoaded)
    }

    /// Applies `levels`, outermost first, and returns the data set the path
    /// leads to.
    fn apply_levels(&mut self, in_meta: bool, levels: Vec<Level>) -> &mut DataSet {
        let mut data_set = if in_meta {
            &mut self.meta
        } else {
            &mut self.body
        };
        for level in levels {
            set_group_length(data_set, level.group_length);
            let element: &mut Element = &mut data_set.elements[level.changed];
            if let Some(n) = level.element_length {
                element.length = Length::Defined(n);
            }
            let Value::Sequence(sequence) = &mut element.value else {
                unreachable!("checked when resolved");
            };
            let item = &mut sequence.items[level.item];
            if let Some(n) = level.item_length {
                item.length = Length::Defined(n);
            }
            data_set = &mut item.data_set;
        }
        data_set
    }

    /// Replaces the value of the element at `path` with `value`, padded to
    /// even length as the element's VR requires: a space for the text VRs,
    /// NUL for UI and 0x00 for every other VR.
    ///
    /// In the model it also updates, and nothing else: the element's length
    /// field; the defined lengths of the sequences and items enclosing it
    /// (undefined lengths stay undefined); and in each data set on the way,
    /// the first legacy group length (gggg,0000) of the group whose size
    /// changed. An edit in the meta group updates (0002,0000) by that rule.
    /// Each element's `offset` keeps describing the parsed source.
    ///
    /// (0002,0010) Transfer Syntax UID may be set like any other value
    /// (requirement 8.6). Only the declared syntax changes: the body is
    /// never re-encoded, and the writer writes it in the encoding it was
    /// parsed in, [`DicomFile::transfer_syntax`], which the edit leaves as
    /// it was. The file may then no longer parse as what it says it is.
    ///
    /// The edit is refused, and the file left unchanged, when: the body is
    /// deflated; the path is the top-level Pixel Data; no element is at the
    /// path; the element holds no plain value; the value or an enclosing
    /// length would not fit its length field; or a group length that has to
    /// change is not 4 bytes. See [`EditError`].
    pub fn set_value(&mut self, path: &ElementPath, value: Vec<u8>) -> Result<(), EditError> {
        self.replace_value(path, value, true)
    }

    /// Puts `bytes` back as the value of the element at `path`, exactly as
    /// given: unlike [`DicomFile::set_value`], an odd-length value is not
    /// padded. For undo and redo, which restore the bytes a value held
    /// before or after an edit, so the file is again equal to what it was.
    ///
    /// Everything else is as for [`DicomFile::set_value`]: the element's
    /// length field, the enclosing defined lengths and the group lengths
    /// change by the same rule, so they return to their old values too; and
    /// the same edits are refused. (0002,0010) may be restored, as it may
    /// be set.
    pub fn restore_value(&mut self, path: &ElementPath, bytes: Vec<u8>) -> Result<(), EditError> {
        self.replace_value(path, bytes, false)
    }

    /// [`DicomFile::set_value`], with the value padded to even length when
    /// `pad`, and stored as given otherwise.
    fn replace_value(
        &mut self,
        path: &ElementPath,
        value: Vec<u8>,
        pad: bool,
    ) -> Result<(), EditError> {
        // Phase 1: resolve and check, changing nothing.
        let route = self.route_for(path, true)?;
        let (target_set, order) = route.innermost();
        let target_index = find(target_set, path.tag).ok_or(route.missing)?;
        let target = &target_set.elements[target_index];
        let old_len = match (&target.value, target.length) {
            (Value::Bytes(bytes), Length::Defined(_)) => bytes.len() as u64,
            _ => return Err(EditError::NotAValue),
        };
        let value = if pad {
            pad_value(target.vr, value)
        } else {
            value
        };
        let new_len = value.len() as u64;
        if new_len > max_length(target.form) {
            return Err(EditError::TooLong);
        }
        let delta = new_len as i64 - old_len as i64;
        let levels = route.enclosing(delta)?;
        let group_length = group_length_change(target_set, path.tag, order, delta)?;
        let in_meta = route.in_meta;

        // Phase 2: apply, outermost first.
        let data_set = self.apply_levels(in_meta, levels);
        set_group_length(data_set, group_length);
        let element = &mut data_set.elements[target_index];
        element.length = Length::Defined(new_len as u32);
        element.value = Value::Bytes(value);
        assign_private_creators(data_set);
        Ok(())
    }

    /// Removes the element at `path`, the first with its tag in the data set
    /// the path's steps lead to, and returns its index there and the element
    /// as it was, sequence and all: what [`DicomFile::insert_element`] needs
    /// to put it back.
    ///
    /// In the model it also updates, and nothing else, by the size the
    /// element occupied in the file (header, value, and a sequence's items
    /// and delimiters): the defined lengths of the sequences and items
    /// enclosing it, and in each data set on the way, the first legacy group
    /// length (gggg,0000) of the group whose size changed, (0002,0000)
    /// included. Removing a Private Creator unnames the elements of its
    /// block.
    ///
    /// It refuses, changing nothing, what [`DicomFile::set_value`] refuses:
    /// a deflated body, the top-level Pixel Data, an element that is not
    /// there or not loaded, an enclosing length that would not fit, and a
    /// group length that is not 4 bytes. It also refuses (0002,0010)
    /// Transfer Syntax UID, whose value may be set but which is never
    /// removed or added ([`EditError::TransferSyntax`]). Unlike a value
    /// edit, a sequence may be removed.
    pub fn remove_element(&mut self, path: &ElementPath) -> Result<(usize, Element), EditError> {
        let route = self.route(path)?;
        let (target_set, order) = route.innermost();
        let index = find(target_set, path.tag).ok_or(route.missing)?;
        let size = encoded_len(&target_set.elements[index], order).ok_or(EditError::NotLoaded)?;
        let delta = -i64::try_from(size).map_err(|_| EditError::TooLong)?;
        let levels = route.enclosing(delta)?;
        let group_length = group_length_change(target_set, path.tag, order, delta)?;
        let in_meta = route.in_meta;

        let data_set = self.apply_levels(in_meta, levels);
        set_group_length(data_set, group_length);
        let removed = data_set.elements.remove(index);
        assign_private_creators(data_set);
        Ok((index, removed))
    }

    /// Puts `element` at `index` of the data set the steps of `path` lead
    /// to: the exact inverse of [`DicomFile::remove_element`], for undo and
    /// redo, so the file is again equal to what it was. `path`'s tag must be
    /// the element's.
    ///
    /// The enclosing defined lengths and the group lengths grow by the
    /// element's size, by the same rule as a removal shrinks them; a Private
    /// Creator names its block's elements again. It refuses what a removal
    /// refuses, an index past the end of the data set, and in a file loaded
    /// header-first, a place after Pixel Data not loaded.
    pub fn insert_element(
        &mut self,
        path: &ElementPath,
        index: usize,
        element: Element,
    ) -> Result<(), EditError> {
        let route = self.route(path)?;
        let (target_set, order) = route.innermost();
        if element.tag != path.tag || index > target_set.elements.len() {
            return Err(EditError::NotFound);
        }
        let after_not_loaded = target_set.elements[..index]
            .iter()
            .any(|e| e.value == Value::NotLoaded);
        if after_not_loaded || element.value == Value::NotLoaded {
            return Err(EditError::NotLoaded);
        }
        let size = encoded_len(&element, order).ok_or(EditError::TooLong)?;
        let delta = i64::try_from(size).map_err(|_| EditError::TooLong)?;
        let levels = route.enclosing(delta)?;
        let group_length = group_length_change(target_set, path.tag, order, delta)?;
        let in_meta = route.in_meta;

        let data_set = self.apply_levels(in_meta, levels);
        set_group_length(data_set, group_length);
        data_set.elements.insert(index, element);
        assign_private_creators(data_set);
        Ok(())
    }

    /// Resolves the sequence at `sequence` for an item edit, changing
    /// nothing: the route to the data set that holds it, its index there,
    /// the number of its items, and the byte order of its contents. Refuses
    /// what [`DicomFile::remove_element`] refuses, and an element that is
    /// not a parsed sequence.
    fn sequence_route(
        &self,
        sequence: &ElementPath,
    ) -> Result<(Route<'_>, usize, usize, ByteOrder), EditError> {
        let route = self.route(sequence)?;
        let (data_set, order) = route.innermost();
        let index = find(data_set, sequence.tag).ok_or(route.missing)?;
        let element = &data_set.elements[index];
        let Value::Sequence(items) = &element.value else {
            return Err(EditError::NotAValue);
        };
        let count = items.items.len();
        let contents = contents_order(element, order);
        Ok((route, index, count, contents))
    }

    /// Changes the size of the sequence at `sequence`, at `index` of the
    /// data set its route leads to, by `delta`, and then lets `change` edit
    /// its items. The sequence's own defined length, the enclosing defined
    /// lengths and the group lengths on the way take the change, by the
    /// rules of [`DicomFile::remove_element`]; undefined lengths stay.
    fn resize_sequence(
        &mut self,
        sequence: &ElementPath,
        index: usize,
        delta: i64,
        change: impl FnOnce(&mut Vec<Item>),
    ) -> Result<(), EditError> {
        let route = self.route(sequence)?;
        let (data_set, order) = route.innermost();
        let element = &data_set.elements[index];
        let own_length = match element.length {
            Length::Defined(n) => Some(adjusted(n, delta, element.form)?),
            Length::Undefined => None,
        };
        let levels = route.enclosing(delta)?;
        let group_length = group_length_change(data_set, sequence.tag, order, delta)?;
        let in_meta = route.in_meta;

        let data_set = self.apply_levels(in_meta, levels);
        set_group_length(data_set, group_length);
        let element = &mut data_set.elements[index];
        if let Some(n) = own_length {
            element.length = Length::Defined(n);
        }
        let Value::Sequence(items) = &mut element.value else {
            unreachable!("checked when resolved");
        };
        change(&mut items.items);
        Ok(())
    }

    /// Puts `item` at `index` of the items of the sequence at `sequence`:
    /// the first element with that tag in the data set the path's steps lead
    /// to. An `index` equal to the number of items adds it at the end. The
    /// item's data set is kept exactly as given.
    ///
    /// In the model it also updates, and nothing else, by the size the item
    /// occupies in the file (its header, its elements, and its delimiter
    /// when it has one): the sequence's own defined length, the defined
    /// lengths of the sequences and items enclosing it, and in each data set
    /// on the way, the first legacy group length (gggg,0000) of the group
    /// whose size changed. Undefined lengths stay undefined.
    ///
    /// It refuses, changing nothing, what [`DicomFile::remove_element`]
    /// refuses; an element that is not a parsed sequence
    /// ([`EditError::NotAValue`]); an index past the end
    /// ([`EditError::NotFound`]); and an item holding a value not loaded
    /// ([`EditError::NotLoaded`]).
    pub fn insert_item(
        &mut self,
        sequence: &ElementPath,
        index: usize,
        item: Item,
    ) -> Result<(), EditError> {
        let (_, element, count, contents) = self.sequence_route(sequence)?;
        if index > count {
            return Err(EditError::NotFound);
        }
        if holds_not_loaded(&item.data_set) {
            return Err(EditError::NotLoaded);
        }
        let size = encoded_item_len(&item, contents).ok_or(EditError::TooLong)?;
        let delta = i64::try_from(size).map_err(|_| EditError::TooLong)?;
        self.resize_sequence(sequence, element, delta, |items| items.insert(index, item))
    }

    /// Removes item `index` of the sequence at `sequence`, and returns it as
    /// it was: what [`DicomFile::insert_item`] needs to put it back, so the
    /// file is again equal to what it was. The lengths change as for an
    /// insert, by the item's size taken away. It refuses what
    /// [`DicomFile::insert_item`] refuses, and an index that is not an item
    /// ([`EditError::NotFound`]).
    pub fn remove_item(&mut self, sequence: &ElementPath, index: usize) -> Result<Item, EditError> {
        let (route, element, count, contents) = self.sequence_route(sequence)?;
        if index >= count {
            return Err(EditError::NotFound);
        }
        let Value::Sequence(items) = &route.innermost().0.elements[element].value else {
            unreachable!("checked when resolved");
        };
        let size = encoded_item_len(&items.items[index], contents).ok_or(EditError::NotLoaded)?;
        let delta = -i64::try_from(size).map_err(|_| EditError::TooLong)?;
        let mut removed = None;
        self.resize_sequence(sequence, element, delta, |items| {
            removed = Some(items.remove(index));
        })?;
        Ok(removed.expect("the item was removed"))
    }

    /// Moves item `from` of the sequence at `sequence` to `to`, the place it
    /// has among the items once moved. No length changes: the sequence holds
    /// the same items. `move_item(sequence, to, from)` is its exact inverse.
    /// It refuses what [`DicomFile::remove_item`] refuses, for either index.
    pub fn move_item(
        &mut self,
        sequence: &ElementPath,
        from: usize,
        to: usize,
    ) -> Result<(), EditError> {
        let (_, element, count, _) = self.sequence_route(sequence)?;
        if from >= count || to >= count {
            return Err(EditError::NotFound);
        }
        self.resize_sequence(sequence, element, 0, |items| {
            let item = items.remove(from);
            items.insert(to, item);
        })
    }
}

/// The header form a file of explicit VR or not writes for `vr`.
fn form_for(vr: Vr, explicit_vr: bool) -> HeaderForm {
    if !explicit_vr {
        HeaderForm::Implicit
    } else if vr.is_long_header() {
        HeaderForm::Explicit32 { reserved: [0, 0] }
    } else {
        HeaderForm::Explicit16
    }
}

/// Rewrites the headers of `element`, and of every element nested in its
/// items, in the form a data set of explicit VR or not writes, so that it
/// can go into a file of the other kind: copied between an explicit-VR and
/// an implicit-VR file. Values and VRs are kept byte for byte. As headers
/// change size, the defined lengths of the sequences and items inside the
/// element take the new sizes; undefined lengths stay. The contents of a
/// sequence whose VR is not SQ (an undefined-length UN) are implicit VR
/// little endian in any file, and keep that form.
///
/// `order` is the byte order of the data set the element goes into. Fails
/// with [`EditError::TooLong`] when a length no longer fits its field, and
/// [`EditError::NotLoaded`] for an element not loaded; `element` may then
/// be part rewritten, so call it on a copy.
pub fn rewrite_header_forms(
    element: &mut Element,
    explicit_vr: bool,
    order: ByteOrder,
) -> Result<(), EditError> {
    element.form = form_for(element.vr, explicit_vr);
    let contents = contents_order(element, order);
    match &mut element.value {
        Value::NotLoaded => return Err(EditError::NotLoaded),
        Value::Sequence(sequence) => {
            let inner_explicit = explicit_vr && element.vr == Vr::SQ;
            let mut total = 0u64;
            for item in &mut sequence.items {
                rewrite_item_header_forms(item, inner_explicit, contents)?;
                total += encoded_item_len(item, contents).ok_or(EditError::TooLong)?;
            }
            if let Length::Defined(_) = element.length {
                let total = u32::try_from(total).map_err(|_| EditError::TooLong)?;
                element.length = Length::Defined(adjusted(total, 0, element.form)?);
            }
        }
        Value::Bytes(_) | Value::Encapsulated { .. } => {}
    }
    // The writer's own check that the length fits the new header.
    encoded_len(element, order).ok_or(EditError::TooLong)?;
    Ok(())
}

/// [`rewrite_header_forms`] for each element of `item`, whose data set has
/// byte order `order`; a defined item length takes the new size.
pub fn rewrite_item_header_forms(
    item: &mut Item,
    explicit_vr: bool,
    order: ByteOrder,
) -> Result<(), EditError> {
    let mut total = 0u64;
    for element in &mut item.data_set.elements {
        rewrite_header_forms(element, explicit_vr, order)?;
        total += encoded_len(element, order).ok_or(EditError::TooLong)?;
    }
    if let Length::Defined(_) = item.length {
        let total = u32::try_from(total).map_err(|_| EditError::TooLong)?;
        item.length = Length::Defined(adjusted(total, 0, HeaderForm::Implicit)?);
    }
    Ok(())
}

/// Whether `data_set`, or an item nested in it, holds a value not loaded.
fn holds_not_loaded(data_set: &DataSet) -> bool {
    data_set
        .elements
        .iter()
        .any(|element| match &element.value {
            Value::NotLoaded => true,
            Value::Sequence(sequence) => sequence
                .items
                .iter()
                .any(|item| holds_not_loaded(&item.data_set)),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata_build::{self as fixtures, Writer, part10, txt};
    use crate::{Sequence, parse_bytes};

    fn full(bytes: &[u8]) -> DicomFile {
        parse_bytes(bytes, LoadMode::Full).unwrap()
    }

    fn explicit_le_file(body: &[u8]) -> Vec<u8> {
        part10(
            Some("1.2.840.10008.1.2.1"),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.1",
            body,
        )
    }

    fn bytes(element: &Element) -> &[u8] {
        match &element.value {
            Value::Bytes(bytes) => bytes,
            other => panic!("{:08X} is not bytes: {other:?}", element.tag),
        }
    }

    fn sequence(element: &Element) -> &Sequence {
        match &element.value {
            Value::Sequence(sequence) => sequence,
            other => panic!("{:08X} is not a sequence: {other:?}", element.tag),
        }
    }

    fn step(sequence: u32, item: usize) -> PathStep {
        PathStep { sequence, item }
    }

    /// Asserts the edit is refused with `error` and changes nothing.
    fn assert_refused(file: &DicomFile, path: &ElementPath, value: &[u8], error: EditError) {
        let mut edited = file.clone();
        assert_eq!(edited.set_value(path, value.to_vec()), Err(error));
        assert_eq!(&edited, file);
    }

    #[test]
    fn values_are_padded_as_their_vr_requires() {
        assert_eq!(pad_value(Vr(*b"PN"), b"A^B".to_vec()), b"A^B ");
        assert_eq!(pad_value(Vr(*b"UI"), b"1.2.3".to_vec()), b"1.2.3\0");
        assert_eq!(pad_value(Vr::OB, vec![1, 2, 3]), [1, 2, 3, 0]);
        assert_eq!(pad_value(Vr::UN, vec![9]), [9, 0]);
        assert_eq!(pad_value(Vr([0, 0]), vec![9]), [9, 0]);
        // Even-length values are left alone.
        assert_eq!(pad_value(Vr(*b"PN"), b"AB".to_vec()), b"AB");
        assert_eq!(pad_value(Vr(*b"UI"), Vec::new()), b"");
    }

    #[test]
    fn an_implicit_vr_value_is_padded_by_its_dictionary_vr() {
        let mut file = full(fixtures::IMPLICIT_LE);
        // (0010,0020) Patient ID is LO.
        let mut w = Writer::implicit_le();
        w.el(0x0010_0020, "LO", b"ID");
        let mut id_file = full(&part10(
            Some("1.2.840.10008.1.2"),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.1",
            &w.buf,
        ));
        id_file
            .set_value(&ElementPath::top(0x0010_0020), b"ABC".to_vec())
            .unwrap();
        let id = id_file.body.get(0x0010_0020).unwrap();
        assert_eq!((id.vr, bytes(id)), (Vr::LO, &b"ABC "[..]));
        assert_eq!(id.length, Length::Defined(4));

        file.set_value(&ElementPath::top(0x0010_0010), b"X".to_vec())
            .unwrap();
        assert_eq!(bytes(file.body.get(0x0010_0010).unwrap()), b"X ");
    }

    #[test]
    fn a_deflated_file_is_refused() {
        let file = full(fixtures::DEFLATED);
        assert_refused(
            &file,
            &ElementPath::top(0x0010_0010),
            b"X",
            EditError::Deflated,
        );
    }

    #[test]
    fn top_level_pixel_data_is_refused_but_nested_pixel_data_is_not() {
        for tag in [0x7FE0_0010, 0x7FE0_0008, 0x7FE0_0009] {
            let file = full(fixtures::EXPLICIT_LE);
            assert_refused(
                &file,
                &ElementPath::top(tag),
                &[0; 32],
                EditError::PixelData,
            );
        }
        let mut file = full(fixtures::ICON_IMAGE);
        let icon = ElementPath::nested(vec![step(0x0088_0200, 0)], 0x7FE0_0010);
        file.set_value(&icon, vec![3; 8]).unwrap();
    }

    #[test]
    fn the_transfer_syntax_uid_value_can_be_set_and_restored() {
        let file = full(fixtures::EXPLICIT_LE);
        let path = ElementPath::top(0x0002_0010);
        let mut edited = file.clone();
        // "1.2.840.10008.1.2.1\0" (20 bytes) becomes "1.2.840.10008.1.2\0" (18).
        edited
            .set_value(&path, b"1.2.840.10008.1.2".to_vec())
            .unwrap();
        assert_eq!(
            bytes(edited.meta.get(0x0002_0010).unwrap()),
            b"1.2.840.10008.1.2\0"
        );
        assert_eq!(
            bytes(edited.meta.get(0x0002_0000).unwrap()),
            (112u32 - 2).to_le_bytes()
        );
        // Only the label changes: the body keeps the encoding it was parsed in.
        assert_eq!(edited.transfer_syntax, file.transfer_syntax);
        assert_eq!(edited.body, file.body);
        edited
            .restore_value(&path, b"1.2.840.10008.1.2.1\0".to_vec())
            .unwrap();
        assert_eq!(edited, file);
        assert_round_trip(&file, &path, b"1.2.840.10008.1.2.2");
    }

    #[test]
    fn a_missing_element_is_not_found() {
        let file = full(fixtures::EXPLICIT_LE);
        for path in [
            ElementPath::top(0x0010_0030),
            ElementPath::nested(vec![step(0x0008_1115, 0)], 0x0008_1155),
            ElementPath::nested(vec![step(0x0008_1140, 1)], 0x0008_1155),
            ElementPath::nested(vec![step(0x0008_1140, 0)], 0x0010_0010),
            ElementPath::top(0x0002_0013),
        ] {
            assert_refused(&file, &path, b"X", EditError::NotFound);
        }
    }

    #[test]
    fn an_element_after_pixel_data_in_a_header_first_file_is_not_loaded() {
        let file = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        assert_refused(
            &file,
            &ElementPath::top(0xFFFC_FFFC),
            &[0; 4],
            EditError::NotLoaded,
        );
        assert_refused(
            &file,
            &ElementPath::nested(vec![step(0x0008_1115, 0)], 0x0020_000E),
            b"1",
            EditError::NotLoaded,
        );
        // Before Pixel Data, header-first edits work.
        let mut file = file;
        file.set_value(&ElementPath::top(0x0010_0010), b"A".to_vec())
            .unwrap();
    }

    #[test]
    fn sequences_and_raw_private_sequences_are_not_values() {
        let explicit = full(fixtures::EXPLICIT_LE);
        // A sequence.
        assert_refused(
            &explicit,
            &ElementPath::top(0x0008_1140),
            b"X",
            EditError::NotAValue,
        );
        // A private sequence, which nests, is not a value either.
        assert_refused(
            &explicit,
            &ElementPath::top(0x0029_1003),
            b"X",
            EditError::NotAValue,
        );
        // A private sequence kept as raw bytes (implicit VR), on the path.
        let implicit = full(fixtures::IMPLICIT_LE);
        assert_refused(
            &implicit,
            &ElementPath::nested(vec![step(0x0019_1002, 0)], 0x0008_0100),
            b"X",
            EditError::NotAValue,
        );
        // A plain value on the path.
        assert_refused(
            &explicit,
            &ElementPath::nested(vec![step(0x0010_0010, 0)], 0x0008_0100),
            b"X",
            EditError::NotAValue,
        );
    }

    #[test]
    fn a_value_too_long_for_a_16_bit_length_is_refused() {
        let file = full(fixtures::EXPLICIT_LE);
        let path = ElementPath::top(0x0010_0020);
        assert_refused(&file, &path, &vec![b'A'; 0x1_0000], EditError::TooLong);
        // 0xFFFF pads to 0x10000, which does not fit either.
        assert_refused(&file, &path, &vec![b'A'; 0xFFFF], EditError::TooLong);
        let mut file = file;
        file.set_value(&path, vec![b'A'; 0xFFFE]).unwrap();
        assert_eq!(
            file.body.get(0x0010_0020).unwrap().length,
            Length::Defined(0xFFFE)
        );
    }

    #[test]
    fn a_group_length_that_is_not_4_bytes_is_refused() {
        let mut w = Writer::explicit_le();
        w.el(0x0010_0000, "UL", &[8, 0])
            .el(0x0010_0010, "PN", b"AB");
        let file = full(&explicit_le_file(&w.buf));
        assert_refused(
            &file,
            &ElementPath::top(0x0010_0010),
            b"ABCD",
            EditError::BadGroupLength,
        );
        // An edit that keeps the size does not touch it.
        let mut file = file;
        file.set_value(&ElementPath::top(0x0010_0010), b"CD".to_vec())
            .unwrap();
    }

    #[test]
    fn enclosing_defined_lengths_take_the_change_and_undefined_ones_stay() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let path = ElementPath::nested(
            vec![step(0x0008_1140, 0), step(0x0008_9215, 0)],
            0x0008_0104,
        );
        // 24 bytes become 4: the delta is -20.
        file.set_value(&path, b"MPR".to_vec()).unwrap();
        let references = file.body.get(0x0008_1140).unwrap();
        assert_eq!(references.length, Length::Defined(140 - 20));
        let outer = &sequence(references).items[0];
        assert_eq!(outer.length, Length::Defined(132 - 20));
        let derivation = outer.data_set.get(0x0008_9215).unwrap();
        assert_eq!(derivation.length, Length::Defined(66 - 20));
        let inner = &sequence(derivation).items[0];
        assert_eq!(inner.length, Length::Defined(58 - 20));
        let code = inner.data_set.get(0x0008_0104).unwrap();
        assert_eq!(
            (code.length, bytes(code)),
            (Length::Defined(4), &b"MPR "[..])
        );
        // The group 0008 length takes it too; nothing else changes.
        assert_eq!(
            bytes(file.body.get(0x0008_0000).unwrap()),
            (245u32 - 20).to_le_bytes()
        );

        let mut implicit = full(fixtures::IMPLICIT_LE);
        let before = implicit.clone();
        implicit
            .set_value(
                &ElementPath::nested(vec![step(0x0008_1115, 1)], 0x0020_000E),
                b"2.25.12345678".to_vec(),
            )
            .unwrap();
        let series = implicit.body.get(0x0008_1115).unwrap();
        assert_eq!(series.length, Length::Undefined);
        let items = &sequence(series).items;
        assert_eq!(items[1].length, Length::Undefined);
        assert_eq!(
            items[0],
            sequence(before.body.get(0x0008_1115).unwrap()).items[0]
        );
        assert_eq!(
            bytes(items[1].data_set.get(0x0020_000E).unwrap()),
            b"2.25.12345678\0"
        );
    }

    #[test]
    fn only_the_changed_groups_length_changes() {
        let mut w = Writer::explicit_le();
        w.el(0x0008_0000, "UL", &10u32.to_le_bytes())
            .el(0x0008_0018, "UI", b"1.2\0")
            .el(0x0010_0000, "UL", &10u32.to_le_bytes())
            .el(0x0010_0010, "PN", b"AB");
        let mut file = full(&explicit_le_file(&w.buf));
        file.set_value(&ElementPath::top(0x0010_0010), b"ABCDEF".to_vec())
            .unwrap();
        let length = |tag| bytes(file.body.get(tag).unwrap()).to_vec();
        assert_eq!(length(0x0008_0000), 10u32.to_le_bytes());
        assert_eq!(length(0x0010_0000), 14u32.to_le_bytes());
        // Editing a group length itself changes only it.
        file.set_value(&ElementPath::top(0x0010_0000), 99u32.to_le_bytes().to_vec())
            .unwrap();
        assert_eq!(
            bytes(file.body.get(0x0010_0000).unwrap()),
            99u32.to_le_bytes()
        );
        assert_eq!(
            bytes(file.body.get(0x0008_0000).unwrap()),
            10u32.to_le_bytes()
        );
    }

    #[test]
    fn a_group_length_in_a_big_endian_body_is_big_endian() {
        let mut w = Writer::explicit_be();
        w.el(0x0010_0000, "UL", &10u32.to_be_bytes())
            .el(0x0010_0010, "PN", b"AB");
        let mut file = full(&part10(
            Some("1.2.840.10008.1.2.2"),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.1",
            &w.buf,
        ));
        file.set_value(&ElementPath::top(0x0010_0010), b"ABCD".to_vec())
            .unwrap();
        assert_eq!(
            bytes(file.body.get(0x0010_0000).unwrap()),
            12u32.to_be_bytes()
        );
    }

    #[test]
    fn a_meta_edit_updates_the_meta_group_length() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let body = file.body.clone();
        file.set_value(&ElementPath::top(0x0002_0012), b"2.25.123456".to_vec())
            .unwrap();
        // "2.25.999" (8 bytes) became "2.25.123456\0" (12).
        assert_eq!(
            bytes(file.meta.get(0x0002_0000).unwrap()),
            116u32.to_le_bytes()
        );
        assert_eq!(bytes(file.meta.get(0x0002_0012).unwrap()), b"2.25.123456\0");
        assert_eq!(file.body, body);
    }

    #[test]
    fn a_shrinking_edit_works() {
        let mut file = full(fixtures::EXPLICIT_LE);
        file.set_value(&ElementPath::top(0x0010_0010), Vec::new())
            .unwrap();
        let name = file.body.get(0x0010_0010).unwrap();
        assert_eq!((name.length, bytes(name)), (Length::Defined(0), &b""[..]));
    }

    #[test]
    fn editing_a_private_creator_refreshes_its_elements() {
        let mut file = full(fixtures::EXPLICIT_LE);
        file.set_value(&ElementPath::top(0x0029_0010), b"OTHER".to_vec())
            .unwrap();
        let element = file.body.get(0x0029_1001).unwrap();
        assert_eq!(element.private_creator.as_deref(), Some("OTHER"));
    }

    /// The element at `path` of `file`, resolved as the edit resolves it.
    fn element_at<'a>(file: &'a DicomFile, path: &ElementPath) -> &'a Element {
        let mut data_set = if path.in_meta() {
            &file.meta
        } else {
            &file.body
        };
        for step in &path.steps {
            data_set = &sequence(data_set.get(step.sequence).unwrap()).items[step.item].data_set;
        }
        data_set.get(path.tag).unwrap()
    }

    /// Sets `value` at `path`, then restores the old bytes and the new
    /// ones in turn: each restore gives back a file equal to the one before.
    fn assert_round_trip(file: &DicomFile, path: &ElementPath, value: &[u8]) {
        let old = bytes(element_at(file, path)).to_vec();
        let mut edited = file.clone();
        edited.set_value(path, value.to_vec()).unwrap();
        assert_ne!(&edited, file, "{path:?} changed nothing");
        let after = edited.clone();
        let new = bytes(element_at(&edited, path)).to_vec();

        edited.restore_value(path, old).unwrap();
        assert_eq!(&edited, file, "undo of {path:?}");
        edited.restore_value(path, new).unwrap();
        assert_eq!(edited, after, "redo of {path:?}");
    }

    #[test]
    fn restoring_the_old_value_gives_back_the_same_file() {
        let explicit = full(fixtures::EXPLICIT_LE);
        // A top-level element, which also changes the group 0010 length.
        assert_round_trip(&explicit, &ElementPath::top(0x0010_0010), b"LONGER^NAME");
        // Nested, every enclosing length defined, and a group length.
        assert_round_trip(
            &explicit,
            &ElementPath::nested(
                vec![step(0x0008_1140, 0), step(0x0008_9215, 0)],
                0x0008_0104,
            ),
            b"MPR",
        );
        // The meta group, and its group length.
        assert_round_trip(&explicit, &ElementPath::top(0x0002_0012), b"2.25.123456789");
        // A private creator, which names its block's elements.
        assert_round_trip(&explicit, &ElementPath::top(0x0029_0010), b"OTHER");
        // Undefined lengths.
        let implicit = full(fixtures::IMPLICIT_LE);
        assert_round_trip(
            &implicit,
            &ElementPath::nested(vec![step(0x0008_1115, 1)], 0x0020_000E),
            b"2.25.12345678",
        );
    }

    #[test]
    fn an_odd_length_value_is_restored_unpadded() {
        let mut w = Writer::explicit_le();
        w.el(0x0010_0000, "UL", &14u32.to_le_bytes())
            .el(0x0010_0010, "PN", b"ABC");
        let file = full(&explicit_le_file(&w.buf));
        let path = ElementPath::top(0x0010_0010);
        assert_eq!(bytes(element_at(&file, &path)), b"ABC");
        assert_round_trip(&file, &path, b"DEFGH");

        // restore_value stores exactly what it is given.
        let mut edited = file.clone();
        edited.restore_value(&path, b"X".to_vec()).unwrap();
        let name = element_at(&edited, &path);
        assert_eq!((name.length, bytes(name)), (Length::Defined(1), &b"X"[..]));
        assert_eq!(
            bytes(edited.body.get(0x0010_0000).unwrap()),
            12u32.to_le_bytes()
        );
    }

    #[test]
    fn restore_value_refuses_what_set_value_refuses() {
        let file = full(fixtures::EXPLICIT_LE);
        for (path, error) in [
            (ElementPath::top(0x7FE0_0010), EditError::PixelData),
            (ElementPath::top(0x0010_0030), EditError::NotFound),
            (ElementPath::top(0x0008_1140), EditError::NotAValue),
        ] {
            let mut edited = file.clone();
            assert_eq!(edited.restore_value(&path, b"X".to_vec()), Err(error));
            assert_eq!(edited, file);
        }
        let mut deflated = full(fixtures::DEFLATED);
        assert_eq!(
            deflated.restore_value(&ElementPath::top(0x0010_0010), b"X".to_vec()),
            Err(EditError::Deflated)
        );
    }

    /// Removes the element at `path`, checks it changed the file, puts it
    /// back, and checks the file is again equal to `file`; then removes it
    /// again, as redo does, and checks that gives the same file as before.
    fn assert_remove_round_trip(file: &DicomFile, path: &ElementPath) -> DicomFile {
        let mut edited = file.clone();
        let (index, element) = edited.remove_element(path).unwrap();
        assert_ne!(&edited, file, "{path:?} removed nothing");
        assert_eq!(element.tag, path.tag);
        let removed = edited.clone();
        edited.insert_element(path, index, element.clone()).unwrap();
        assert_eq!(&edited, file, "undo of removing {path:?}");
        assert_eq!(edited.remove_element(path).unwrap(), (index, element));
        assert_eq!(edited, removed, "redo of removing {path:?}");
        removed
    }

    #[test]
    fn removing_an_element_and_inserting_it_back_gives_the_same_file() {
        let explicit = full(fixtures::EXPLICIT_LE);
        // Top-level, with the group 0010 length... and a sequence, whose
        // group 0008 length takes its whole size.
        assert_remove_round_trip(&explicit, &ElementPath::top(0x0010_0010));
        assert_remove_round_trip(&explicit, &ElementPath::top(0x0008_1140));
        // Nested, every enclosing length defined.
        assert_remove_round_trip(
            &explicit,
            &ElementPath::nested(
                vec![step(0x0008_1140, 0), step(0x0008_9215, 0)],
                0x0008_0104,
            ),
        );
        // The meta group, and its group length.
        assert_remove_round_trip(&explicit, &ElementPath::top(0x0002_0012));
        // A private creator and a private sequence.
        assert_remove_round_trip(&explicit, &ElementPath::top(0x0029_0010));
        assert_remove_round_trip(&explicit, &ElementPath::top(0x0029_1003));
        // Undefined lengths.
        let implicit = full(fixtures::IMPLICIT_LE);
        assert_remove_round_trip(
            &implicit,
            &ElementPath::nested(vec![step(0x0008_1115, 1)], 0x0020_000E),
        );
        assert_remove_round_trip(&implicit, &ElementPath::top(0x0008_1115));
        // Before Pixel Data, in a file loaded header-first.
        let header_first = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        assert_remove_round_trip(&header_first, &ElementPath::top(0x0010_0020));
    }

    #[test]
    fn a_removal_shrinks_the_enclosing_lengths_by_the_elements_size() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let path = ElementPath::nested(
            vec![step(0x0008_1140, 0), step(0x0008_9215, 0)],
            0x0008_0104,
        );
        // An 8-byte explicit header and a 24-byte value.
        let (index, removed) = file.remove_element(&path).unwrap();
        assert_eq!((index, removed.length), (2, Length::Defined(24)));
        let references = file.body.get(0x0008_1140).unwrap();
        assert_eq!(references.length, Length::Defined(140 - 32));
        let outer = &sequence(references).items[0];
        assert_eq!(outer.length, Length::Defined(132 - 32));
        let derivation = outer.data_set.get(0x0008_9215).unwrap();
        assert_eq!(derivation.length, Length::Defined(66 - 32));
        let inner = &sequence(derivation).items[0];
        assert_eq!(inner.length, Length::Defined(58 - 32));
        assert!(inner.data_set.get(0x0008_0104).is_none());
        assert_eq!(
            bytes(file.body.get(0x0008_0000).unwrap()),
            (245u32 - 32).to_le_bytes()
        );
    }

    #[test]
    fn a_meta_removal_shrinks_the_meta_group_length_and_nothing_else() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let body = file.body.clone();
        // "2.25.999" and its 8-byte header.
        file.remove_element(&ElementPath::top(0x0002_0012)).unwrap();
        assert_eq!(
            bytes(file.meta.get(0x0002_0000).unwrap()),
            (112u32 - 16).to_le_bytes()
        );
        assert_eq!(file.body, body);
    }

    #[test]
    fn removing_a_private_creator_unnames_its_block_and_inserting_it_names_it() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let creator = ElementPath::top(0x0029_0010);
        let named = |file: &DicomFile| file.body.get(0x0029_1001).unwrap().private_creator.clone();
        let before = named(&file);
        assert!(before.is_some());
        let (index, element) = file.remove_element(&creator).unwrap();
        assert_eq!(named(&file), None);
        file.insert_element(&creator, index, element).unwrap();
        assert_eq!(named(&file), before);
    }

    /// Asserts the removal is refused with `error` and changes nothing.
    fn assert_removal_refused(file: &DicomFile, path: &ElementPath, error: EditError) {
        let mut edited = file.clone();
        assert_eq!(edited.remove_element(path), Err(error), "{path:?}");
        assert_eq!(&edited, file);
    }

    #[test]
    fn a_removal_is_refused_where_a_value_edit_is_and_for_the_transfer_syntax_uid() {
        let explicit = full(fixtures::EXPLICIT_LE);
        for (path, error) in [
            (ElementPath::top(0x7FE0_0010), EditError::PixelData),
            (ElementPath::top(0x0002_0010), EditError::TransferSyntax),
            (ElementPath::top(0x0010_0030), EditError::NotFound),
            (
                ElementPath::nested(vec![step(0x0008_1140, 3)], 0x0008_1155),
                EditError::NotFound,
            ),
            (
                ElementPath::nested(vec![step(0x0010_0010, 0)], 0x0008_0100),
                EditError::NotAValue,
            ),
        ] {
            assert_removal_refused(&explicit, &path, error);
        }
        assert_removal_refused(
            &full(fixtures::DEFLATED),
            &ElementPath::top(0x0010_0010),
            EditError::Deflated,
        );
        let header_first = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        assert_removal_refused(
            &header_first,
            &ElementPath::top(0xFFFC_FFFC),
            EditError::NotLoaded,
        );
        // A group length the removal would change that is not 4 bytes.
        let mut w = Writer::explicit_le();
        w.el(0x0010_0000, "UL", &[8, 0])
            .el(0x0010_0010, "PN", b"AB");
        assert_removal_refused(
            &full(&explicit_le_file(&w.buf)),
            &ElementPath::top(0x0010_0010),
            EditError::BadGroupLength,
        );
    }

    #[test]
    fn an_insert_is_refused_where_it_cannot_go_back() {
        let file = full(fixtures::EXPLICIT_LE);
        let path = ElementPath::top(0x0010_0010);
        let mut removed = file.clone();
        let (index, element) = removed.remove_element(&path).unwrap();
        for (path, index, error) in [
            // Another tag than the element's.
            (ElementPath::top(0x0010_0020), index, EditError::NotFound),
            // Past the end of the data set.
            (
                path.clone(),
                removed.body.elements.len() + 1,
                EditError::NotFound,
            ),
            (ElementPath::top(0x0002_0010), 0, EditError::TransferSyntax),
        ] {
            let mut edited = removed.clone();
            assert_eq!(
                edited.insert_element(&path, index, element.clone()),
                Err(error),
                "{path:?} at {index}"
            );
            assert_eq!(edited, removed);
        }
        // After Pixel Data not loaded.
        let mut header_first = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        let end = header_first.body.elements.len();
        let before = header_first.clone();
        assert_eq!(
            header_first.insert_element(&path, end, element),
            Err(EditError::NotLoaded)
        );
        assert_eq!(header_first, before);
    }

    /// An empty item with a defined length: 8 bytes of header.
    fn empty_item() -> Item {
        Item {
            length: Length::Defined(0),
            data_set: DataSet::default(),
            delimiter_length: None,
        }
    }

    fn items_of<'a>(file: &'a DicomFile, path: &ElementPath) -> &'a [Item] {
        &sequence(element_at(file, path)).items
    }

    /// Inserts `item` at `index` of the sequence at `path`, removes it again
    /// and checks the file is equal to `file`; then removes item `index` of
    /// the original, puts it back, and checks the same.
    fn assert_item_round_trips(file: &DicomFile, path: &ElementPath, index: usize, item: Item) {
        let mut edited = file.clone();
        edited.insert_item(path, index, item.clone()).unwrap();
        assert_ne!(&edited, file, "{path:?}: nothing inserted");
        assert_eq!(items_of(&edited, path)[index], item);
        let inserted = edited.clone();
        assert_eq!(edited.remove_item(path, index).unwrap(), item);
        assert_eq!(&edited, file, "{path:?}: undo of the insert");
        edited.insert_item(path, index, item).unwrap();
        assert_eq!(edited, inserted, "{path:?}: redo of the insert");

        let mut edited = file.clone();
        if items_of(file, path).len() > index {
            let removed = edited.remove_item(path, index).unwrap();
            assert_eq!(removed, items_of(file, path)[index]);
            edited.insert_item(path, index, removed).unwrap();
            assert_eq!(&edited, file, "{path:?}: undo of the removal");
        }
    }

    #[test]
    fn inserting_and_removing_an_item_round_trips_in_every_shape() {
        let explicit = full(fixtures::EXPLICIT_LE);
        let references = ElementPath::top(0x0008_1140);
        let derivation = ElementPath::nested(vec![step(0x0008_1140, 0)], 0x0008_9215);
        // Defined lengths and a group length, at the top and one item down,
        // with an empty item and with a copy of one already there.
        let count = items_of(&explicit, &references).len();
        assert_item_round_trips(&explicit, &references, 0, empty_item());
        assert_item_round_trips(&explicit, &references, count, empty_item());
        let copied = items_of(&explicit, &references)[0].clone();
        assert_item_round_trips(&explicit, &references, 0, copied);
        let copied = items_of(&explicit, &derivation)[0].clone();
        assert_item_round_trips(&explicit, &derivation, 0, copied);
        // Undefined lengths, and an item with a delimiter.
        let implicit = full(fixtures::IMPLICIT_LE);
        let series = ElementPath::top(0x0008_1115);
        let copied = items_of(&implicit, &series)[1].clone();
        assert!(copied.delimiter_length.is_some());
        assert_item_round_trips(&implicit, &series, 1, copied);
        assert_item_round_trips(&implicit, &series, 0, empty_item());
        // Before Pixel Data, in a file loaded header-first.
        let header_first = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        assert_item_round_trips(&header_first, &derivation, 1, empty_item());
    }

    #[test]
    fn an_inserted_item_grows_every_enclosing_length_by_its_size() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let before = file.clone();
        let derivation = ElementPath::nested(vec![step(0x0008_1140, 0)], 0x0008_9215);
        file.insert_item(&derivation, 1, empty_item()).unwrap();
        // 8 bytes of item header.
        let references = file.body.get(0x0008_1140).unwrap();
        assert_eq!(references.length, Length::Defined(140 + 8));
        let outer = &sequence(references).items[0];
        assert_eq!(outer.length, Length::Defined(132 + 8));
        let derived = outer.data_set.get(0x0008_9215).unwrap();
        assert_eq!(derived.length, Length::Defined(66 + 8));
        assert_eq!(sequence(derived).items[1], empty_item());
        assert_eq!(
            bytes(file.body.get(0x0008_0000).unwrap()),
            (245u32 + 8).to_le_bytes()
        );
        // The first item is as it was.
        assert_eq!(
            sequence(derived).items[0],
            items_of(&before, &derivation)[0]
        );

        // An item with a delimiter counts it: 8 + 8 more, and its element.
        let mut implicit = full(fixtures::IMPLICIT_LE);
        let series = ElementPath::top(0x0008_1115);
        let item = items_of(&implicit, &series)[1].clone();
        let elements: u64 = item
            .data_set
            .elements
            .iter()
            .map(|element| encoded_len(element, ByteOrder::Little).unwrap())
            .sum();
        assert_eq!(
            encoded_item_len(&item, ByteOrder::Little),
            Some(16 + elements)
        );
        implicit.insert_item(&series, 0, item).unwrap();
        assert_eq!(
            implicit.body.get(0x0008_1115).unwrap().length,
            Length::Undefined
        );
    }

    #[test]
    fn moving_an_item_reorders_and_changes_no_length() {
        let file = full(fixtures::IMPLICIT_LE);
        let series = ElementPath::top(0x0008_1115);
        let items = items_of(&file, &series).to_vec();
        assert!(items.len() >= 2);
        let mut moved = file.clone();
        moved.move_item(&series, 1, 0).unwrap();
        let after = items_of(&moved, &series);
        assert_eq!((&after[0], &after[1]), (&items[1], &items[0]));
        // Only the order changed.
        let mut expected = file.clone();
        let Value::Sequence(s) = &mut expected
            .body
            .elements
            .iter_mut()
            .find(|e| e.tag == 0x0008_1115)
            .unwrap()
            .value
        else {
            unreachable!()
        };
        s.items.swap(0, 1);
        assert_eq!(moved, expected);
        // Its inverse gives the file back; a move to its own place changes
        // nothing.
        moved.move_item(&series, 0, 1).unwrap();
        assert_eq!(moved, file);
        moved.move_item(&series, 1, 1).unwrap();
        assert_eq!(moved, file);
    }

    #[test]
    fn item_edits_are_refused_where_an_element_edit_is_and_change_nothing() {
        let explicit = full(fixtures::EXPLICIT_LE);
        let references = ElementPath::top(0x0008_1140);
        let count = items_of(&explicit, &references).len();
        let refused = |file: &DicomFile,
                       edit: &dyn Fn(&mut DicomFile) -> Result<(), EditError>,
                       error: EditError| {
            let mut edited = file.clone();
            assert_eq!(edit(&mut edited), Err(error));
            assert_eq!(&edited, file);
        };
        // Not a sequence, not there, and indexes out of range.
        for (path, error) in [
            (ElementPath::top(0x0010_0010), EditError::NotAValue),
            (ElementPath::top(0x0010_0030), EditError::NotFound),
            (ElementPath::top(0x0002_0010), EditError::TransferSyntax),
            (ElementPath::top(0x7FE0_0010), EditError::PixelData),
        ] {
            refused(&explicit, &|f| f.insert_item(&path, 0, empty_item()), error);
            refused(&explicit, &|f| f.remove_item(&path, 0).map(|_| ()), error);
            refused(&explicit, &|f| f.move_item(&path, 0, 0), error);
        }
        refused(
            &explicit,
            &|f| f.insert_item(&references, count + 1, empty_item()),
            EditError::NotFound,
        );
        refused(
            &explicit,
            &|f| f.remove_item(&references, count).map(|_| ()),
            EditError::NotFound,
        );
        refused(
            &explicit,
            &|f| f.move_item(&references, 0, count),
            EditError::NotFound,
        );
        // An item holding Pixel Data not loaded.
        let header_first = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        let mut not_loaded = empty_item();
        not_loaded
            .data_set
            .elements
            .push(header_first.body.get(0x7FE0_0010).unwrap().clone());
        refused(
            &explicit,
            &|f| f.insert_item(&references, 0, not_loaded.clone()),
            EditError::NotLoaded,
        );
        // A deflated body.
        let deflated = full(fixtures::DEFLATED);
        refused(
            &deflated,
            &|f| f.insert_item(&references, 0, empty_item()),
            EditError::Deflated,
        );
        // A sequence after Pixel Data not loaded.
        refused(
            &header_first,
            &|f| f.insert_item(&ElementPath::top(0xFFFA_FFFA), 0, empty_item()),
            EditError::NotLoaded,
        );
    }

    #[test]
    fn header_forms_are_rewritten_with_the_lengths_they_change_and_back() {
        let file = full(fixtures::EXPLICIT_LE);
        let original = file.body.get(0x0008_1140).unwrap().clone();
        let mut implicit = original.clone();
        rewrite_header_forms(&mut implicit, false, ByteOrder::Little).unwrap();
        // The nested (0008,9215) SQ header loses 4 bytes: 12 become 8.
        assert_eq!(implicit.form, HeaderForm::Implicit);
        assert_eq!(implicit.length, Length::Defined(140 - 4));
        let item = &sequence(&implicit).items[0];
        assert_eq!(item.length, Length::Defined(132 - 4));
        let derivation = item.data_set.get(0x0008_9215).unwrap();
        assert_eq!(derivation.form, HeaderForm::Implicit);
        assert_eq!(derivation.length, Length::Defined(66));
        assert!(
            sequence(derivation).items[0]
                .data_set
                .elements
                .iter()
                .all(|e| e.form == HeaderForm::Implicit)
        );
        // Values and VRs are kept, and the lengths are what the writer
        // writes.
        assert_eq!(encoded_len(&implicit, ByteOrder::Little), Some(8 + 136));
        assert_eq!(
            bytes(
                sequence(derivation).items[0]
                    .data_set
                    .get(0x0008_0104)
                    .unwrap()
            ),
            bytes(element_at(
                &file,
                &ElementPath::nested(
                    vec![step(0x0008_1140, 0), step(0x0008_9215, 0)],
                    0x0008_0104
                )
            ))
        );
        // And back: the element as it was.
        let mut back = implicit;
        rewrite_header_forms(&mut back, true, ByteOrder::Little).unwrap();
        assert_eq!(back, original);

        // Undefined lengths stay undefined.
        let implicit_file = full(fixtures::IMPLICIT_LE);
        let mut series = implicit_file.body.get(0x0008_1115).unwrap().clone();
        rewrite_header_forms(&mut series, true, ByteOrder::Little).unwrap();
        assert_eq!(series.length, Length::Undefined);
        assert_eq!(series.form, HeaderForm::Explicit32 { reserved: [0, 0] });

        // A value too long for a 16-bit field is refused.
        let mut long = file.body.get(0x0010_0010).unwrap().clone();
        long.form = HeaderForm::Implicit;
        long.length = Length::Defined(0x1_0000);
        long.value = Value::Bytes(vec![b'A'; 0x1_0000]);
        assert_eq!(
            rewrite_header_forms(&mut long, true, ByteOrder::Little),
            Err(EditError::TooLong)
        );
    }

    #[test]
    fn offsets_keep_describing_the_source() {
        let mut file = full(fixtures::EXPLICIT_LE);
        let offset = file.body.get(0x0010_0020).unwrap().offset;
        file.set_value(
            &ElementPath::top(0x0010_0010),
            txt("A LONGER NAME THAN BEFORE"),
        )
        .unwrap();
        assert_eq!(file.body.get(0x0010_0020).unwrap().offset, offset);
    }
}
