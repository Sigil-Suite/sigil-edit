// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Helpers for the writer's integration tests, on the public API only, so
//! that the corpus tests (SE-18) can use them too.
//!
//! An edit is checked against an expected file built here, independently of
//! the writer: the source bytes with the new value spliced in and only the
//! length fields requirement 9.2 allows patched.

#![allow(dead_code)]

use std::io::Cursor;

use sigiledit_dicom::{
    ByteOrder, DataSet, DicomFile, EditError, Element, ElementPath, HeaderForm, Length, LoadMode,
    Value, Vr, parse_bytes,
};

const BOTH: [LoadMode; 2] = [LoadMode::Full, LoadMode::HeaderFirst];

/// The first offset where `a` and `b` differ, or the shorter length.
fn first_difference(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()))
}

/// Asserts `actual == expected`, naming the first differing offset.
pub fn assert_same_bytes(what: &str, actual: &[u8], expected: &[u8]) {
    if actual != expected {
        panic!(
            "{what}: the bytes differ first at offset {} (lengths {} and {})",
            first_difference(actual, expected),
            actual.len(),
            expected.len()
        );
    }
}

/// `file` written to a `Vec`, with `source` as its source.
pub fn write(file: &DicomFile, source: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    file.write(&mut out, Some(&mut Cursor::new(source)))
        .unwrap_or_else(|e| panic!("write failed: {e}"));
    out
}

/// Asserts that `bytes` parses and writes back identical in both load modes.
pub fn assert_round_trip(name: &str, bytes: &[u8]) {
    for mode in BOTH {
        let file = parse_bytes(bytes, mode).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_same_bytes(&format!("{name} in {mode:?}"), &write(&file, bytes), bytes);
    }
}

/// `data_set` with every offset, at any depth, set to 0.
pub fn without_offsets(data_set: &DataSet) -> DataSet {
    fn clear(data_set: &mut DataSet) {
        for element in &mut data_set.elements {
            element.offset = 0;
            if let Value::Sequence(sequence) = &mut element.value {
                for item in &mut sequence.items {
                    clear(&mut item.data_set);
                }
            }
        }
    }
    let mut data_set = data_set.clone();
    clear(&mut data_set);
    data_set
}

/// The padding this check expects, from PS3.5 §6.2, written out here rather
/// than taken from the library.
fn padded(vr: Vr, value: &[u8]) -> Vec<u8> {
    let mut value = value.to_vec();
    if value.len() % 2 == 1 {
        let space = [
            "AE", "AS", "CS", "DA", "DS", "DT", "IS", "LO", "LT", "PN", "SH", "ST", "TM", "UC",
            "UR", "UT",
        ];
        // UI is padded with NUL, and every other VR with 0x00: the same byte.
        let text = vr.as_str().unwrap_or("");
        value.push(if space.contains(&text) { b' ' } else { 0 });
    }
    value
}

fn header_size(form: HeaderForm) -> u64 {
    match form {
        HeaderForm::Implicit | HeaderForm::Explicit16 => 8,
        HeaderForm::Explicit32 { .. } => 12,
    }
}

fn u32_bytes(v: u32, order: ByteOrder) -> Vec<u8> {
    match order {
        ByteOrder::Little => v.to_le_bytes().to_vec(),
        ByteOrder::Big => v.to_be_bytes().to_vec(),
    }
}

fn read_u32(bytes: &[u8], at: u64, order: ByteOrder) -> u32 {
    let at = at as usize;
    let raw: [u8; 4] = bytes[at..at + 4].try_into().unwrap();
    match order {
        ByteOrder::Little => u32::from_le_bytes(raw),
        ByteOrder::Big => u32::from_be_bytes(raw),
    }
}

fn add(n: u32, delta: i64) -> u32 {
    u32::try_from(i64::from(n) + delta).expect("a length that fits")
}

/// A patch to the element `element`'s length field.
fn length_field(element: &Element, new: u32, order: ByteOrder) -> (u64, Vec<u8>) {
    match element.form {
        HeaderForm::Implicit => (element.offset + 4, u32_bytes(new, order)),
        HeaderForm::Explicit16 => {
            let new = u16::try_from(new).expect("a 16-bit length");
            let bytes = match order {
                ByteOrder::Little => new.to_le_bytes(),
                ByteOrder::Big => new.to_be_bytes(),
            };
            (element.offset + 6, bytes.to_vec())
        }
        HeaderForm::Explicit32 { .. } => (element.offset + 8, u32_bytes(new, order)),
    }
}

/// One data set on the path, with its byte order and the element in it
/// whose size changes.
struct Level<'a> {
    data_set: &'a DataSet,
    order: ByteOrder,
    changed: &'a Element,
}

/// The data sets on `path` in `file`, outermost first, and the target.
fn resolve<'a>(file: &'a DicomFile, path: &ElementPath) -> (Vec<Level<'a>>, Vec<u64>, &'a Element) {
    let in_meta = path.steps.is_empty() && path.tag >> 16 == 0x0002;
    let (mut data_set, mut order) = if in_meta {
        (&file.meta, ByteOrder::Little)
    } else {
        (&file.body, file.transfer_syntax.byte_order)
    };
    let mut levels = Vec::new();
    // The offset of each enclosing item's length field, with its new value
    // worked out later.
    let mut items = Vec::new();
    for step in &path.steps {
        let element = data_set.get(step.sequence).expect("the path's sequence");
        let Value::Sequence(sequence) = &element.value else {
            panic!("{:08X} is not a sequence", step.sequence);
        };
        levels.push(Level {
            data_set,
            order,
            changed: element,
        });
        let item = &sequence.items[step.item];
        let inner = if element.vr == Vr::SQ {
            order
        } else {
            ByteOrder::Little
        };
        items.push(item.data_set.elements[0].offset - 4);
        data_set = &item.data_set;
        order = inner;
    }
    let target = data_set.get(path.tag).expect("the path's element");
    levels.push(Level {
        data_set,
        order,
        changed: target,
    });
    (levels, items, target)
}

/// The bytes a correct writer gives for `bytes` with the element at `path`
/// set to `value`: the source with the padded value spliced in, the
/// element's length field, the defined lengths of the enclosing sequences
/// and items, and the legacy group lengths of the changed groups patched,
/// and nothing else.
pub fn expected_after_edit(bytes: &[u8], path: &ElementPath, value: &[u8]) -> Vec<u8> {
    let file = parse_bytes(bytes, LoadMode::Full).expect("the source parses");
    let (levels, items, target) = resolve(&file, path);
    let Value::Bytes(old) = &target.value else {
        panic!("{:08X} is not a value", path.tag);
    };
    let value = padded(target.vr, value);
    let delta = value.len() as i64 - old.len() as i64;

    let mut patches = Vec::new();
    let innermost = levels.len() - 1;
    for (depth, level) in levels.iter().enumerate() {
        let element = level.changed;
        if depth == innermost {
            patches.push(length_field(element, value.len() as u32, level.order));
        } else {
            if let Length::Defined(n) = element.length {
                patches.push(length_field(element, add(n, delta), level.order));
            }
            let Value::Sequence(sequence) = &element.value else {
                unreachable!();
            };
            let step = path.steps[depth];
            let inner = levels[depth + 1].order;
            if let Length::Defined(n) = sequence.items[step.item].length {
                patches.push((items[depth], u32_bytes(add(n, delta), inner)));
            }
        }
        let group_length = level.data_set.get(element.tag & 0xFFFF_0000);
        if let Some(group_length) = group_length
            && group_length.tag != element.tag
            && delta != 0
        {
            let at = group_length.offset + header_size(group_length.form);
            let old = read_u32(bytes, at, level.order);
            patches.push((at, u32_bytes(add(old, delta), level.order)));
        }
    }

    let mut expected = bytes.to_vec();
    for (at, patch) in patches {
        let at = at as usize;
        expected[at..at + patch.len()].copy_from_slice(&patch);
    }
    let start = (target.offset + header_size(target.form)) as usize;
    expected.splice(start..start + old.len(), value);
    expected
}

/// Whether the element at the top of `path` comes after the top-level Pixel
/// Data, so a header-first load does not have it.
fn after_pixel_data(file: &DicomFile, path: &ElementPath) -> bool {
    if path.steps.is_empty() && path.tag >> 16 == 0x0002 {
        return false;
    }
    let top = path.steps.first().map_or(path.tag, |step| step.sequence);
    let element = file.body.get(top).expect("the path's top element");
    let pixel = file.pixel_data.as_ref().and_then(|info| info.offset);
    pixel.is_some_and(|pixel| element.offset > pixel)
}

/// Sets the element at `path` to `value` in `bytes`, loaded in each mode,
/// writes the file and checks the output against [`expected_after_edit`],
/// and that it parses back to the edited model. A deflated file must refuse
/// the edit; a header-first file must refuse an element after Pixel Data.
///
/// Returns the edited model and the output of the full load, or `None` for
/// a deflated file.
pub fn assert_single_edit(
    name: &str,
    bytes: &[u8],
    path: &ElementPath,
    value: &[u8],
) -> Option<(DicomFile, Vec<u8>)> {
    let what = format!("{name}, {path:?}");
    let original = parse_bytes(bytes, LoadMode::Full).expect("the source parses");
    if original.transfer_syntax.deflated {
        for mode in BOTH {
            let mut file = parse_bytes(bytes, mode).unwrap();
            assert_eq!(
                file.set_value(path, value.to_vec()),
                Err(EditError::Deflated),
                "{what}"
            );
        }
        return None;
    }
    let expected = expected_after_edit(bytes, path, value);

    let mut edited = original.clone();
    edited
        .set_value(path, value.to_vec())
        .unwrap_or_else(|e| panic!("{what}: {e}"));
    let output = write(&edited, bytes);
    assert_same_bytes(&format!("{what} in Full"), &output, &expected);

    let mut header_first = parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
    let result = header_first.set_value(path, value.to_vec());
    if after_pixel_data(&original, path) {
        assert_eq!(result, Err(EditError::NotLoaded), "{what}");
    } else {
        result.unwrap_or_else(|e| panic!("{what} header-first: {e}"));
        let output = write(&header_first, bytes);
        assert_same_bytes(&format!("{what} in HeaderFirst"), &output, &expected);
    }

    // The output parses back to the edited model; only offsets differ.
    let reparsed = parse_bytes(&output, LoadMode::Full)
        .unwrap_or_else(|e| panic!("{what}: the output does not parse: {e}"));
    assert_eq!(reparsed.transfer_syntax, edited.transfer_syntax, "{what}");
    assert_eq!(
        without_offsets(&reparsed.meta),
        without_offsets(&edited.meta),
        "{what}"
    );
    assert_eq!(
        without_offsets(&reparsed.body),
        without_offsets(&edited.body),
        "{what}"
    );
    Some((reparsed, output))
}
