// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The byte-faithful writer (requirements 8.2 and 9.2).
//!
//! It writes exactly what the model holds and recomputes nothing: header
//! forms, reserved bytes, length fields, delimiters, padding and element
//! order are written as they were parsed, or as an edit left them. Every
//! side effect of an edit is made in the model by [`DicomFile::set_value`],
//! [`DicomFile::remove_element`] or [`DicomFile::insert_element`], not here.
//!
//! It writes to an output the caller supplies and has no file handling of
//! its own.

use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::parser::{ITEM, ITEM_DELIMITER, SEQUENCE_DELIMITER};
use crate::{ByteOrder, DataSet, DicomFile, Element, HeaderForm, Item, Value, Vr, WriteError};

/// A source a file can be read back from: anything that is [`Read`] and
/// [`Seek`]. It lets [`DicomFile::write`] take `None` without naming a type.
pub trait ReadSeek: Read + Seek {}

impl<T: Read + Seek + ?Sized> ReadSeek for T {}

/// The byte order of the contents of `element`'s sequence, in a data set of
/// byte order `order`: the data set's own for SQ, and little endian for an
/// undefined-length element parsed as Implicit VR Little Endian (an
/// undefined-length UN, or one whose implicit VR is not SQ). This mirrors
/// the parser's `sequence_encoding`.
pub fn contents_order(element: &Element, order: ByteOrder) -> ByteOrder {
    if element.vr == Vr::SQ {
        order
    } else {
        ByteOrder::Little
    }
}

fn u16_bytes(v: u16, order: ByteOrder) -> [u8; 2] {
    match order {
        ByteOrder::Little => v.to_le_bytes(),
        ByteOrder::Big => v.to_be_bytes(),
    }
}

pub(crate) fn u32_bytes(v: u32, order: ByteOrder) -> [u8; 4] {
    match order {
        ByteOrder::Little => v.to_le_bytes(),
        ByteOrder::Big => v.to_be_bytes(),
    }
}

/// Where the bytes from Pixel Data's value to the end of the file come
/// from, for a file loaded header-first.
struct Rest<'a> {
    source: &'a mut dyn ReadSeek,
    offset: u64,
    len: u64,
}

impl DicomFile {
    /// Writes the file to `out`, byte for byte as the model holds it.
    ///
    /// An unedited file writes back identical to its source. An edited one
    /// differs only where [`DicomFile::set_value`] changed the model. A
    /// deflated file writes back the deflated body it was loaded with.
    ///
    /// A file loaded header-first ([`crate::LoadMode::HeaderFirst`]) is
    /// written back complete: everything from its Pixel Data value to the
    /// end is copied unchanged from `source`, which must be the file it was
    /// parsed from. Without a source this fails with
    /// [`WriteError::SourceNeeded`], and with a source whose length is not
    /// the length when it was loaded, with [`WriteError::SourceChanged`].
    /// Both are found before anything is written. Otherwise `source` is not
    /// used.
    ///
    /// `out` gets many small writes; wrapping it in a buffered writer is the
    /// caller's choice.
    pub fn write<W: Write + ?Sized>(
        &self,
        out: &mut W,
        source: Option<&mut dyn ReadSeek>,
    ) -> Result<(), WriteError> {
        let mut rest = self.rest(source)?;
        out.write_all(&self.preamble)?;
        out.write_all(b"DICM")?;
        write_data_set(out, &self.meta, ByteOrder::Little, &mut rest)?;
        match &self.deflated_body {
            Some(deflated) => out.write_all(deflated)?,
            None => write_data_set(out, &self.body, self.transfer_syntax.byte_order, &mut rest)?,
        }
        Ok(())
    }

    /// Checks the source when one is needed, before anything is written.
    fn rest<'a>(
        &self,
        source: Option<&'a mut dyn ReadSeek>,
    ) -> Result<Option<Rest<'a>>, WriteError> {
        let needed = self.deflated_body.is_none()
            && self
                .body
                .elements
                .iter()
                .any(|e| e.value == Value::NotLoaded);
        if !needed {
            return Ok(None);
        }
        let source = source.ok_or(WriteError::SourceNeeded)?;
        let found = source.seek(SeekFrom::End(0))?;
        if found != self.source_len {
            return Err(WriteError::SourceChanged {
                expected: self.source_len,
                found,
            });
        }
        let offset = self
            .pixel_data
            .as_ref()
            .and_then(|info| info.offset)
            .filter(|&offset| offset <= self.source_len)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Pixel Data has no place in the source",
                )
            })?;
        Ok(Some(Rest {
            source,
            offset,
            len: self.source_len,
        }))
    }
}

fn write_data_set<W: Write + ?Sized>(
    out: &mut W,
    data_set: &DataSet,
    order: ByteOrder,
    rest: &mut Option<Rest<'_>>,
) -> Result<(), WriteError> {
    for element in &data_set.elements {
        if write_element(out, element, order, rest)? == Written::Rest {
            return Ok(());
        }
    }
    Ok(())
}

/// What [`write_element`] wrote.
#[derive(PartialEq, Eq)]
enum Written {
    /// The element.
    Element,
    /// The rest of the source, from Pixel Data not loaded to its end: the
    /// data set ends there.
    Rest,
}

fn write_element<W: Write + ?Sized>(
    out: &mut W,
    element: &Element,
    order: ByteOrder,
    rest: &mut Option<Rest<'_>>,
) -> Result<Written, WriteError> {
    write_header(out, element, order)?;
    match &element.value {
        Value::Bytes(bytes) => out.write_all(bytes)?,
        Value::Sequence(sequence) => {
            let inner = contents_order(element, order);
            for item in &sequence.items {
                write_item_header(out, ITEM, item.length.raw(), inner)?;
                write_data_set(out, &item.data_set, inner, rest)?;
                if let Some(length) = item.delimiter_length {
                    write_item_header(out, ITEM_DELIMITER, length, inner)?;
                }
            }
            if let Some(length) = sequence.delimiter_length {
                write_item_header(out, SEQUENCE_DELIMITER, length, inner)?;
            }
        }
        Value::Encapsulated {
            fragments,
            delimiter_length,
        } => {
            for fragment in fragments {
                write_item_header(out, ITEM, fragment.length, order)?;
                out.write_all(&fragment.bytes)?;
            }
            write_item_header(out, SEQUENCE_DELIMITER, *delimiter_length, order)?;
        }
        Value::NotLoaded => {
            // The Pixel Data value and every element after it, which
            // the header-first parse did not read.
            let Rest {
                source,
                offset,
                len,
            } = rest.take().ok_or(WriteError::SourceNeeded)?;
            source.seek(SeekFrom::Start(offset))?;
            let copied = io::copy(&mut Read::take(source, len - offset), out)?;
            if copied != len - offset {
                return Err(WriteError::SourceChanged {
                    expected: len,
                    found: offset + copied,
                });
            }
            return Ok(Written::Rest);
        }
    }
    Ok(Written::Element)
}

/// Counts the bytes written to it.
struct Counter(u64);

impl Write for Counter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How many bytes the writer writes for `element` in a data set of byte
/// order `order`: its header, its value, and for a sequence or encapsulated
/// data, every item and delimiter. `None` for an element the model does not
/// hold whole (Pixel Data not loaded), or one whose length does not fit its
/// header. The size rules are the writer's own, so a removed or inserted
/// element changes the enclosing lengths by exactly what it occupies.
pub(crate) fn encoded_len(element: &Element, order: ByteOrder) -> Option<u64> {
    let mut counter = Counter(0);
    write_element(&mut counter, element, order, &mut None).ok()?;
    Some(counter.0)
}

/// How many bytes the writer writes for `item` in a sequence whose contents
/// have byte order `order`: the item's header, its data set, and its
/// delimiter when it has one. `None` for an item the model does not hold
/// whole, or one with an element whose length does not fit its header. As
/// for [`encoded_len`], the size rules are the writer's own.
pub(crate) fn encoded_item_len(item: &Item, order: ByteOrder) -> Option<u64> {
    let mut counter = Counter(0);
    write_item_header(&mut counter, ITEM, item.length.raw(), order).ok()?;
    for element in &item.data_set.elements {
        if element.value == Value::NotLoaded {
            return None;
        }
        write_element(&mut counter, element, order, &mut None).ok()?;
    }
    if let Some(length) = item.delimiter_length {
        write_item_header(&mut counter, ITEM_DELIMITER, length, order).ok()?;
    }
    Some(counter.0)
}

fn write_tag<W: Write + ?Sized>(out: &mut W, tag: u32, order: ByteOrder) -> io::Result<()> {
    out.write_all(&u16_bytes((tag >> 16) as u16, order))?;
    out.write_all(&u16_bytes(tag as u16, order))
}

fn write_item_header<W: Write + ?Sized>(
    out: &mut W,
    tag: u32,
    length: u32,
    order: ByteOrder,
) -> io::Result<()> {
    write_tag(out, tag, order)?;
    out.write_all(&u32_bytes(length, order))
}

fn write_header<W: Write + ?Sized>(
    out: &mut W,
    element: &Element,
    order: ByteOrder,
) -> io::Result<()> {
    write_tag(out, element.tag, order)?;
    let raw = element.length.raw();
    match element.form {
        HeaderForm::Implicit => out.write_all(&u32_bytes(raw, order)),
        HeaderForm::Explicit16 => {
            let raw = u16::try_from(raw).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a length too long for a 16-bit length field",
                )
            })?;
            out.write_all(&element.vr.0)?;
            out.write_all(&u16_bytes(raw, order))
        }
        HeaderForm::Explicit32 { reserved } => {
            out.write_all(&element.vr.0)?;
            out.write_all(&reserved)?;
            out.write_all(&u32_bytes(raw, order))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::testdata_build::{self as fixtures, COMMITTED, Writer, part10, txt, ui};
    use crate::{LoadMode, parse_bytes};

    const BOTH: [LoadMode; 2] = [LoadMode::Full, LoadMode::HeaderFirst];

    fn written(file: &DicomFile, source: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        file.write(&mut out, Some(&mut Cursor::new(source)))
            .unwrap();
        out
    }

    fn assert_round_trips(name: &str, bytes: &[u8]) {
        for mode in BOTH {
            let file = parse_bytes(bytes, mode).unwrap();
            assert!(written(&file, bytes) == bytes, "{name} in {mode:?}");
        }
    }

    #[test]
    fn every_committed_fixture_writes_back_identical() {
        for (name, bytes) in COMMITTED {
            if name != "raw_dataset.dcm" {
                assert_round_trips(name, bytes);
            }
        }
    }

    #[test]
    fn an_implicit_un_sequence_in_a_big_endian_file_writes_back_identical() {
        let mut item = Writer::implicit_le();
        item.el(0x0020_000E, "UI", &ui("2.25.9"));
        let mut w = Writer::explicit_be();
        w.el(0x0008_0018, "UI", &ui("2.25.8"));
        // The UN's header is big endian; its contents are implicit VR little
        // endian.
        w.header(0x0008_1115, "UN", None);
        w.buf
            .extend([0xFE, 0xFF, 0x00, 0xE0, 0xFF, 0xFF, 0xFF, 0xFF]);
        w.raw(&item.buf);
        w.buf.extend([0xFE, 0xFF, 0x0D, 0xE0, 0, 0, 0, 0]);
        w.buf.extend([0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0]);
        w.el(0x0010_0010, "PN", &txt("SYNTHETIC"));
        let bytes = part10(
            Some("1.2.840.10008.1.2.2"),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.8",
            &w.buf,
        );
        let file = parse_bytes(&bytes, LoadMode::Full).unwrap();
        assert!(matches!(
            file.body.get(0x0008_1115).unwrap().value,
            Value::Sequence(_)
        ));
        assert_round_trips("UN in big endian", &bytes);
    }

    #[test]
    fn reserved_bytes_and_delimiter_lengths_are_kept() {
        let mut w = Writer::explicit_le();
        w.header_reserved(0x0008_1115, "SQ", [7, 9], None)
            .item_undefined()
            .el(0x0020_000E, "UI", &ui("2.25.9"));
        // An item delimiter and a sequence delimiter whose lengths are not
        // zero.
        w.tag(0xFFFE_E00D);
        w.u32(5);
        w.tag(0xFFFE_E0DD);
        w.u32(6);
        w.header(0x7FE0_0010, "OB", None).item(&[]).item(&[1, 2]);
        w.tag(0xFFFE_E0DD);
        w.u32(3);
        let bytes = part10(
            Some(fixtures::JPEG_2000_LOSSLESS),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.9",
            &w.buf,
        );
        let file = parse_bytes(&bytes, LoadMode::Full).unwrap();
        let Value::Sequence(sequence) = &file.body.elements[0].value else {
            panic!("not a sequence");
        };
        assert_eq!(sequence.delimiter_length, Some(6));
        assert_eq!(sequence.items[0].delimiter_length, Some(5));
        assert_round_trips("delimiter lengths", &bytes);
    }

    #[test]
    fn header_first_needs_the_source_at_its_original_length() {
        let bytes = fixtures::EXPLICIT_LE;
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
        for (source, found) in [(&longer[..], bytes.len() + 1), (shorter, bytes.len() - 1)] {
            let mut out = Vec::new();
            let error = file
                .write(&mut out, Some(&mut Cursor::new(source)))
                .unwrap_err();
            match error {
                WriteError::SourceChanged {
                    expected,
                    found: was,
                } => assert_eq!((expected, was), (bytes.len() as u64, found as u64)),
                other => panic!("unexpected {other:?}"),
            }
            assert!(out.is_empty());
        }
    }

    /// Where the meta group ends in a file whose (0002,0000) is the first
    /// meta element: the preamble, "DICM", the group length's 12 bytes, and
    /// the group's length.
    fn meta_end(file: &DicomFile) -> usize {
        let Value::Bytes(length) = &file.meta.get(0x0002_0000).unwrap().value else {
            panic!("no meta group length");
        };
        128 + 4 + 12 + u32::from_le_bytes(length[..].try_into().unwrap()) as usize
    }

    #[test]
    fn a_transfer_syntax_edit_keeps_the_body_bytes() {
        let source = fixtures::EXPLICIT_LE;
        let path = crate::ElementPath::top(0x0002_0010);
        for mode in BOTH {
            let original = parse_bytes(source, mode).unwrap();
            let mut file = original.clone();
            // "1.2.840.10008.1.2.1\0" (20 bytes) becomes 18 bytes, which
            // declares Implicit VR Little Endian over an explicit-VR body.
            file.set_value(&path, b"1.2.840.10008.1.2".to_vec())
                .unwrap();
            let out = written(&file, source);

            // The body, Pixel Data included, is byte for byte the source's.
            let (old_end, new_end) = (meta_end(&original), meta_end(&file));
            assert_eq!(new_end + 2, old_end, "{mode:?}");
            assert!(out[new_end..] == source[old_end..], "{mode:?}");

            // In the meta, only (0002,0010) and (0002,0000) differ.
            assert_eq!(original.meta.elements.len(), file.meta.elements.len());
            for (was, now) in original.meta.elements.iter().zip(&file.meta.elements) {
                let changed = (
                    was.tag,
                    was.vr,
                    was.form,
                    was.length,
                    &was.value,
                    &was.private_creator,
                ) != (
                    now.tag,
                    now.vr,
                    now.form,
                    now.length,
                    &now.value,
                    &now.private_creator,
                );
                assert_eq!(
                    changed,
                    [0x0002_0000, 0x0002_0010].contains(&was.tag),
                    "{:08X} in {mode:?}",
                    was.tag
                );
            }
            // And the written meta is the source's with those two replaced.
            let at = original.meta.get(0x0002_0010).unwrap().offset as usize;
            let mut expected = source[..140].to_vec();
            expected.extend(110u32.to_le_bytes());
            expected.extend(&source[144..at]);
            expected.extend([0x02, 0x00, 0x10, 0x00, b'U', b'I', 18, 0]);
            expected.extend(b"1.2.840.10008.1.2\0");
            expected.extend(&source[at + 8 + 20..old_end]);
            assert!(out[..new_end] == expected[..], "{mode:?}");
            // The body is still read as it was parsed.
            assert_eq!(file.transfer_syntax, original.transfer_syntax);
        }
    }

    #[test]
    fn a_full_or_deflated_file_needs_no_source() {
        for (bytes, mode) in [
            (fixtures::EXPLICIT_LE, LoadMode::Full),
            (fixtures::DEFLATED, LoadMode::HeaderFirst),
            (fixtures::DEFLATED, LoadMode::Full),
        ] {
            let file = parse_bytes(bytes, mode).unwrap();
            let mut out = Vec::new();
            file.write(&mut out, None).unwrap();
            assert!(out == bytes, "{mode:?}");
        }
    }

    #[test]
    fn the_encoded_length_of_an_element_is_what_the_writer_writes() {
        for (name, bytes) in COMMITTED {
            // The raw data set has no Part 10 header to parse.
            let Ok(file) = parse_bytes(bytes, LoadMode::Full) else {
                continue;
            };
            if file.deflated_body.is_some() {
                continue;
            }
            for (data_set, order) in [
                (&file.meta, ByteOrder::Little),
                (&file.body, file.transfer_syntax.byte_order),
            ] {
                for element in &data_set.elements {
                    let mut out = Vec::new();
                    write_element(&mut out, element, order, &mut None).unwrap();
                    assert_eq!(
                        encoded_len(element, order),
                        Some(out.len() as u64),
                        "{name}: {:08X}",
                        element.tag
                    );
                }
            }
        }
        // Pixel Data not loaded has no size the model knows.
        let file = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::HeaderFirst).unwrap();
        let pixels = file.body.get(0x7FE0_0010).unwrap();
        assert_eq!(encoded_len(pixels, ByteOrder::Little), None);
    }

    #[test]
    fn an_output_that_fails_gives_its_error() {
        struct Failing;
        impl Write for Failing {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let file = parse_bytes(fixtures::EXPLICIT_LE, LoadMode::Full).unwrap();
        assert!(matches!(
            file.write(&mut Failing, None),
            Err(WriteError::Io(e)) if e.kind() == io::ErrorKind::StorageFull
        ));
    }
}
