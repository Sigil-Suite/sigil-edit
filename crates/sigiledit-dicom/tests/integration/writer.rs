// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The byte-faithful writer over the hand-built fixtures (requirements 8.2
//! and 9.2): every file round-trips identical, and a single-element edit
//! changes that element and only the length fields 9.2 allows.

use std::io::Cursor;

use crate::common::{assert_round_trip, assert_single_edit, without_offsets};
use sigiledit_dicom::{
    DataSet, DicomFile, EditError, Element, ElementPath, Length, LoadMode, PathStep, Value,
    WriteError, parse_bytes, read_pixel_data,
};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/", $name))
    };
}

const EXPLICIT_LE: &[u8] = fixture!("explicit_le.dcm");
const IMPLICIT_LE: &[u8] = fixture!("implicit_le.dcm");
const EXPLICIT_BE: &[u8] = fixture!("explicit_be.dcm");
const DEFLATED: &[u8] = fixture!("deflated.dcm");
const ENCAPSULATED_J2K: &[u8] = fixture!("encapsulated_j2k.dcm");
const ICON_IMAGE: &[u8] = fixture!("icon_image.dcm");
const WRITER_CASES: &[u8] = fixture!("writer_cases.dcm");

const PATIENT_NAME: u32 = 0x0010_0010;

fn step(sequence: u32, item: usize) -> PathStep {
    PathStep { sequence, item }
}

fn nested(steps: &[(u32, usize)], tag: u32) -> ElementPath {
    ElementPath::nested(steps.iter().map(|&(s, i)| step(s, i)).collect(), tag)
}

fn edit(name: &str, bytes: &[u8], path: &ElementPath, value: &[u8]) -> (DicomFile, Vec<u8>) {
    assert_single_edit(name, bytes, path, value).expect("not deflated")
}

fn el(data_set: &DataSet, tag: u32) -> &Element {
    data_set
        .get(tag)
        .unwrap_or_else(|| panic!("no element {tag:08X}"))
}

fn bytes(element: &Element) -> &[u8] {
    match &element.value {
        Value::Bytes(bytes) => bytes,
        other => panic!("{:08X} is not bytes: {other:?}", element.tag),
    }
}

fn item(element: &Element, index: usize) -> &sigiledit_dicom::Item {
    match &element.value {
        Value::Sequence(sequence) => &sequence.items[index],
        other => panic!("{:08X} is not a sequence: {other:?}", element.tag),
    }
}

#[test]
fn every_fixture_writes_back_identical() {
    for (name, bytes) in [
        ("explicit_le.dcm", EXPLICIT_LE),
        ("implicit_le.dcm", IMPLICIT_LE),
        ("explicit_be.dcm", EXPLICIT_BE),
        ("deflated.dcm", DEFLATED),
        ("encapsulated_j2k.dcm", ENCAPSULATED_J2K),
        ("icon_image.dcm", ICON_IMAGE),
        ("writer_cases.dcm", WRITER_CASES),
    ] {
        assert_round_trip(name, bytes);
    }
}

#[test]
fn explicit_vr_little_endian_edits() {
    let name = "explicit_le.dcm";
    // An odd-length value, padded with a space.
    edit(
        name,
        EXPLICIT_LE,
        &ElementPath::top(PATIENT_NAME),
        b"DOE^JANE^Q",
    );
    // A value in group 0008, under its legacy group length.
    let (file, _) = edit(
        name,
        EXPLICIT_LE,
        &ElementPath::top(0x0008_1030),
        b"A LONGER STUDY DESCRIPTION",
    );
    assert_eq!(
        bytes(el(&file.body, 0x0008_0000)),
        (245u32 + 23).to_le_bytes()
    );
    // Two levels down: two sequence lengths, two item lengths and
    // (0008,0000).
    edit(
        name,
        EXPLICIT_LE,
        &nested(&[(0x0008_1140, 0), (0x0008_9215, 0)], 0x0008_0104),
        b"MPR",
    );
    // The meta group: (0002,0000) takes the change.
    let (file, _) = edit(
        name,
        EXPLICIT_LE,
        &ElementPath::top(0x0002_0012),
        b"2.25.123456789",
    );
    assert_eq!(bytes(el(&file.meta, 0x0002_0000)), 118u32.to_le_bytes());
    // After Pixel Data: edited in full, not loaded header-first.
    edit(name, EXPLICIT_LE, &ElementPath::top(0xFFFC_FFFC), &[0; 6]);
}

#[test]
fn implicit_vr_little_endian_edits() {
    let name = "implicit_le.dcm";
    edit(
        name,
        IMPLICIT_LE,
        &ElementPath::top(PATIENT_NAME),
        b"DOE^JANE",
    );
    // Inside undefined lengths: no other byte changes.
    let path = nested(&[(0x0008_1115, 1)], 0x0020_000E);
    let (_, output) = edit(name, IMPLICIT_LE, &path, b"2.25.20000312");
    assert_eq!(output.len(), IMPLICIT_LE.len() + 2);
}

#[test]
fn explicit_vr_big_endian_edits() {
    let name = "explicit_be.dcm";
    edit(
        name,
        EXPLICIT_BE,
        &ElementPath::top(0x0008_0018),
        b"2.25.30000112",
    );
    edit(
        name,
        EXPLICIT_BE,
        &nested(&[(0x0008_1140, 0)], 0x0008_1155),
        b"2.25.30000021",
    );
}

#[test]
fn icon_image_edits() {
    let name = "icon_image.dcm";
    edit(
        name,
        ICON_IMAGE,
        &ElementPath::top(0x0008_0018),
        b"2.25.60000112",
    );
    // A binary value in an item.
    edit(
        name,
        ICON_IMAGE,
        &nested(&[(0x0088_0200, 0)], 0x0028_0010),
        &[3, 0],
    );
}

/// Requirement 8.2: Transfer syntax and compressed pixels pass through a
/// save.
#[test]
fn a_jpeg_2000_file_keeps_its_transfer_syntax_and_pixel_data() {
    let original = parse_bytes(ENCAPSULATED_J2K, LoadMode::Full).unwrap();
    let (file, output) = edit(
        "encapsulated_j2k.dcm",
        ENCAPSULATED_J2K,
        &ElementPath::top(PATIENT_NAME),
        b"DOE^JANE",
    );
    assert_eq!(file.transfer_syntax.uid, original.transfer_syntax.uid);
    assert_eq!(
        bytes(el(&file.meta, 0x0002_0010)),
        bytes(el(&original.meta, 0x0002_0010))
    );
    let pixels = |file: &DicomFile| el(&file.body, 0x7FE0_0010).value.clone();
    assert!(matches!(pixels(&file), Value::Encapsulated { .. }));
    assert_eq!(pixels(&file), pixels(&original));
    let read = |source: &[u8], file: &DicomFile| {
        read_pixel_data(Cursor::new(source), file.pixel_data.as_ref().unwrap()).unwrap()
    };
    assert_eq!(read(&output, &file), read(ENCAPSULATED_J2K, &original));
}

/// Requirement 9.2: untouched content keeps its exact encoding.
#[test]
fn writer_cases_edits_keep_everything_else() {
    let name = "writer_cases.dcm";
    let original = parse_bytes(WRITER_CASES, LoadMode::Full).unwrap();
    edit(
        name,
        WRITER_CASES,
        &ElementPath::top(PATIENT_NAME),
        b"DOE^JANE",
    );
    edit(name, WRITER_CASES, &ElementPath::top(0xFFFC_FFFC), &[1, 2]);

    // Three levels down, through an undefined-length sequence's
    // defined-length item.
    let path = nested(&[(0x0008_1115, 0), (0x0008_1140, 0)], 0x0008_1155);
    let (file, _) = edit(name, WRITER_CASES, &path, b"2.25.80000212");
    // "2.25.800002" and its NUL (12 bytes) became "2.25.80000212" and its NUL.
    let delta = 2;

    let le = |n: u32| n.to_le_bytes().to_vec();
    let get_u32 = |element: &Element| u32::from_le_bytes(bytes(element).try_into().unwrap());
    let (series, old_series) = (el(&file.body, 0x0008_1115), el(&original.body, 0x0008_1115));
    // The outer sequence keeps its undefined length and delimiter.
    assert_eq!(series.length, Length::Undefined);
    let (item0, old_item0) = (item(series, 0), item(old_series, 0));
    let Length::Defined(old_length) = old_item0.length else {
        panic!("item 0 has a defined length");
    };
    assert_eq!(item0.length, Length::Defined(old_length + delta));
    // Item 0's (0008,0000) changes; its (0020,0000) does not.
    assert_eq!(
        bytes(el(&item0.data_set, 0x0008_0000)),
        le(get_u32(el(&old_item0.data_set, 0x0008_0000)) + delta)
    );
    assert_eq!(
        el(&item0.data_set, 0x0020_0000).value,
        el(&old_item0.data_set, 0x0020_0000).value
    );
    // The top-level (0008,0000) changes.
    assert_eq!(
        bytes(el(&file.body, 0x0008_0000)),
        le(get_u32(el(&original.body, 0x0008_0000)) + delta)
    );
    // Item 1 is untouched, with its undefined length and delimiter.
    let (item1, old_item1) = (item(series, 1), item(old_series, 1));
    assert_eq!(
        without_offsets(&item1.data_set),
        without_offsets(&old_item1.data_set)
    );
    assert_eq!(
        (item1.length, item1.delimiter_length),
        (Length::Undefined, Some(0))
    );
    let Value::Sequence(sequence) = &series.value else {
        unreachable!();
    };
    assert_eq!(sequence.delimiter_length, Some(0));

    // The unknown element, the private block and what follows Pixel Data
    // are the same raw bytes, and the element order is unchanged.
    for tag in [
        0x0008_FFF0,
        0x0009_0010,
        0x0009_1001,
        0x7FE0_0010,
        0xFFFC_FFFC,
    ] {
        let (now, was) = (el(&file.body, tag), el(&original.body, tag));
        assert_eq!(
            (now.form, now.length, &now.value, &now.private_creator),
            (was.form, was.length, &was.value, &was.private_creator),
            "{tag:08X}"
        );
    }
    let tags = |file: &DicomFile| file.body.elements.iter().map(|e| e.tag).collect::<Vec<_>>();
    assert_eq!(tags(&file), tags(&original));
    assert_eq!(
        el(&file.body, 0x0009_1001).private_creator.as_deref(),
        Some("ACME RT 1.0")
    );
}

#[test]
fn a_deflated_file_round_trips_and_refuses_edits() {
    assert_round_trip("deflated.dcm", DEFLATED);
    assert!(
        assert_single_edit(
            "deflated.dcm",
            DEFLATED,
            &ElementPath::top(PATIENT_NAME),
            b"X"
        )
        .is_none()
    );
}

#[test]
fn a_header_first_file_needs_its_unchanged_source() {
    for bytes in [EXPLICIT_LE, ENCAPSULATED_J2K, WRITER_CASES] {
        let file = parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
        let mut out = Vec::new();
        assert!(matches!(
            file.write(&mut out, None),
            Err(WriteError::SourceNeeded)
        ));
        assert!(out.is_empty());

        let mut longer = bytes.to_vec();
        longer.push(0);
        let shorter = &bytes[..bytes.len() - 1];
        for source in [&longer[..], shorter] {
            let mut out = Vec::new();
            let error = file
                .write(&mut out, Some(&mut Cursor::new(source)))
                .unwrap_err();
            assert!(
                matches!(
                    error,
                    WriteError::SourceChanged { expected, found }
                        if expected == bytes.len() as u64 && found == source.len() as u64
                ),
                "{error:?}"
            );
            assert!(error.to_string().contains("changed since it was loaded"));
            assert!(out.is_empty());
        }
    }
}

#[test]
fn edits_the_encoding_cannot_hold_are_refused() {
    let mut file = parse_bytes(EXPLICIT_LE, LoadMode::Full).unwrap();
    let before = file.clone();
    assert_eq!(
        file.set_value(&ElementPath::top(PATIENT_NAME), vec![b'A'; 0x1_0000]),
        Err(EditError::TooLong)
    );
    assert_eq!(
        file.set_value(&ElementPath::top(0x7FE0_0010), vec![0; 32]),
        Err(EditError::PixelData)
    );
    assert_eq!(file, before);
}
