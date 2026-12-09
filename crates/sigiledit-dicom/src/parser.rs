// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Part 10 check, the meta group and the body.
//!
//! Every length is checked against the bytes that remain before anything is
//! read or allocated. Sequences nested [`MAX_DEPTH`] deep or more are kept as
//! raw bytes, and undefined-length values kept raw are walked without
//! recursion, so no input can overflow the stack.

use std::io::{Cursor, Read, Seek};

use crate::private::assign_private_creators;
use crate::source::Source;
use crate::vr::implicit_vr;
use crate::{
    ByteOrder, DataSet, DicomFile, Element, Fragment, HeaderForm, Item, Length, LoadError,
    LoadMode, PixelDataInfo, Sequence, SkipReason, TransferSyntax, Value, Vr, model::UNDEFINED,
};

pub(crate) const ITEM: u32 = 0xFFFE_E000;
pub(crate) const ITEM_DELIMITER: u32 = 0xFFFE_E00D;
pub(crate) const SEQUENCE_DELIMITER: u32 = 0xFFFE_E0DD;
pub(crate) const TRANSFER_SYNTAX_UID: u32 = 0x0002_0010;

/// Sequences at this nesting depth or deeper are kept as raw bytes.
pub(crate) const MAX_DEPTH: u32 = 32;

/// The most bytes a deflated body is inflated to: 256 MiB. A body that
/// would inflate past it is not opened, with [`SkipReason::Truncated`], so a
/// small crafted deflate stream cannot make the parser allocate without
/// bound. A deflated body holds the data set uncompressed, Pixel Data
/// included, so the cap is far above what real deflated files hold.
pub const MAX_INFLATED_LEN: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Encoding {
    explicit_vr: bool,
    order: ByteOrder,
}

const EXPLICIT_LE: Encoding = Encoding {
    explicit_vr: true,
    order: ByteOrder::Little,
};
const IMPLICIT_LE: Encoding = Encoding {
    explicit_vr: false,
    order: ByteOrder::Little,
};

fn truncated() -> LoadError {
    LoadError::Skip(SkipReason::Truncated)
}

fn group(tag: u32) -> u32 {
    tag >> 16
}

/// (7FE0,0010) Pixel Data, (7FE0,0008) Float Pixel Data or (7FE0,0009)
/// Double Float Pixel Data.
pub(crate) fn is_pixel_tag(tag: u32) -> bool {
    matches!(tag, 0x7FE0_0010 | 0x7FE0_0008 | 0x7FE0_0009)
}

/// A private data element (gggg,0100–FFFF) in an odd group. Kept as raw
/// bytes, except an explicit-VR SQ, which is parsed as a sequence.
fn is_private_data(tag: u32) -> bool {
    group(tag) % 2 == 1 && tag & 0xFFFF >= 0x0100
}

fn length(raw: u32) -> Length {
    if raw == UNDEFINED {
        Length::Undefined
    } else {
        Length::Defined(raw)
    }
}

/// Parses a Part 10 file from the start of `reader`.
pub(crate) fn parse_file<R: Read + Seek>(
    reader: R,
    mode: LoadMode,
) -> Result<DicomFile, LoadError> {
    let mut src = Source::new(reader)?;
    let source_len = src.len();
    if source_len < 132 {
        return Err(not_part10(&mut src)?);
    }
    let head = src.read_array::<132>()?;
    if &head[128..] != b"DICM" {
        return Err(not_part10(&mut src)?);
    }
    let mut preamble = [0; 128];
    preamble.copy_from_slice(&head[..128]);

    match src.remaining() {
        0 => return Err(SkipReason::NoFileMeta.into()),
        1..4 => return Err(truncated()),
        _ if group(src.peek_tag(ByteOrder::Little)?) != 0x0002 => {
            return Err(SkipReason::NoFileMeta.into());
        }
        _ => {}
    }

    let mut parser = Parser {
        mode,
        pixel_data: None,
        deflated: false,
        stopped: false,
    };
    let (meta, _) = parser.data_set(&mut src, EXPLICIT_LE, End::Meta, 0, false)?;
    let uid = match meta.get(TRANSFER_SYNTAX_UID) {
        Some(Element {
            value: Value::Bytes(bytes),
            ..
        }) => String::from_utf8_lossy(bytes)
            .trim_end_matches(['\0', ' '])
            .to_owned(),
        _ => String::new(),
    };
    if uid.is_empty() {
        return Err(SkipReason::NoFileMeta.into());
    }
    let transfer_syntax = TransferSyntax::from_uid(&uid);
    let encoding = Encoding {
        explicit_vr: transfer_syntax.explicit_vr,
        order: transfer_syntax.byte_order,
    };

    let (body, deflated_body) = if transfer_syntax.deflated {
        let raw = src.read_vec(src.remaining())?;
        let inflated = if raw.is_empty() {
            Vec::new()
        } else {
            inflate(&raw, MAX_INFLATED_LEN)?
        };
        parser.deflated = true;
        let mut inflated = Source::new(Cursor::new(inflated))?;
        let (body, _) = parser.data_set(&mut inflated, encoding, End::Stream, 0, true)?;
        (body, Some(raw))
    } else {
        let (body, _) = parser.data_set(&mut src, encoding, End::Stream, 0, true)?;
        (body, None)
    };

    Ok(DicomFile {
        preamble,
        meta,
        transfer_syntax,
        body,
        pixel_data: parser.pixel_data,
        source_len,
        deflated_body,
        mode,
    })
}

/// Inflates a raw deflate stream to at most `limit` bytes. A stream that
/// does not inflate, or would inflate past `limit`, is truncation.
fn inflate(raw: &[u8], limit: usize) -> Result<Vec<u8>, LoadError> {
    miniz_oxide::inflate::decompress_to_vec_with_limit(raw, limit).map_err(|_| truncated())
}

/// The reason for a file with no preamble or `DICM`: a raw data set (one
/// that starts with a group 0008 element, little endian, whose next bytes
/// are a VR or a length that fits) has no File Meta Information; anything
/// else is not a Part 10 file.
fn not_part10<R: Read + Seek>(src: &mut Source<R>) -> Result<LoadError, LoadError> {
    if src.len() < 8 {
        return Ok(SkipReason::NotPart10.into());
    }
    src.seek_to(0)?;
    let head = src.read_array::<8>()?;
    let first_group = u16::from_le_bytes([head[0], head[1]]);
    let explicit = Vr([head[4], head[5]]).is_known();
    let implicit_length = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let raw = first_group == 0x0008 && (explicit || u64::from(implicit_length) <= src.len() - 8);
    Ok(if raw {
        SkipReason::NoFileMeta
    } else {
        SkipReason::NotPart10
    }
    .into())
}

/// Where a data set ends.
#[derive(Clone, Copy)]
enum End {
    /// At the end of the stream.
    Stream,
    /// Before the first element whose group is not 0002.
    Meta,
    /// At this position, the end of a defined-length item.
    Defined(u64),
    /// At an item delimitation item.
    ItemDelimiter,
}

struct Header {
    offset: u64,
    tag: u32,
    vr: Vr,
    form: HeaderForm,
    length: Length,
}

fn read_header<R: Read + Seek>(
    src: &mut Source<R>,
    encoding: Encoding,
) -> Result<Header, LoadError> {
    let offset = src.pos();
    let tag = src.read_tag(encoding.order)?;
    if group(tag) == 0xFFFE || !encoding.explicit_vr {
        // Item and delimitation tags have no VR in any transfer syntax.
        let raw = src.read_u32(encoding.order)?;
        let vr = if group(tag) == 0xFFFE {
            Vr::UN
        } else {
            implicit_vr(tag)
        };
        return Ok(Header {
            offset,
            tag,
            vr,
            form: HeaderForm::Implicit,
            length: length(raw),
        });
    }
    let vr = Vr(src.read_array::<2>()?);
    let (form, length) = if vr.is_long_header() {
        let reserved = src.read_array::<2>()?;
        let raw = src.read_u32(encoding.order)?;
        (HeaderForm::Explicit32 { reserved }, length(raw))
    } else {
        let raw = src.read_u16(encoding.order)?;
        (HeaderForm::Explicit16, Length::Defined(u32::from(raw)))
    };
    Ok(Header {
        offset,
        tag,
        vr,
        form,
        length,
    })
}

/// When the element holds a sequence, the encoding of the sequence's
/// contents: the data set's own for SQ, and Implicit VR Little Endian for an
/// undefined-length UN (PS3.5 §6.2.2) or an undefined-length element whose
/// implicit VR is not known.
fn sequence_encoding(header: &Header, encoding: Encoding) -> Option<Encoding> {
    if header.vr == Vr::SQ {
        Some(encoding)
    } else if header.length == Length::Undefined
        && !is_pixel_tag(header.tag)
        && (header.vr == Vr::UN || !encoding.explicit_vr)
    {
        Some(IMPLICIT_LE)
    } else {
        None
    }
}

fn split_item_header(bytes: [u8; 8], order: ByteOrder) -> (u32, u32) {
    let [g0, g1, e0, e1, l0, l1, l2, l3] = bytes;
    match order {
        ByteOrder::Little => (
            u32::from(u16::from_le_bytes([g0, g1])) << 16 | u32::from(u16::from_le_bytes([e0, e1])),
            u32::from_le_bytes([l0, l1, l2, l3]),
        ),
        ByteOrder::Big => (
            u32::from(u16::from_be_bytes([g0, g1])) << 16 | u32::from(u16::from_be_bytes([e0, e1])),
            u32::from_be_bytes([l0, l1, l2, l3]),
        ),
    }
}

fn read_item_header<R: Read + Seek>(
    src: &mut Source<R>,
    order: ByteOrder,
) -> Result<(u32, u32), LoadError> {
    Ok(split_item_header(src.read_array::<8>()?, order))
}

/// Reads the items of encapsulated data up to its sequence delimiter.
fn read_fragments<R: Read + Seek>(
    src: &mut Source<R>,
    order: ByteOrder,
) -> Result<(Vec<Fragment>, u32), LoadError> {
    let mut fragments = Vec::new();
    loop {
        match read_item_header(src, order)? {
            (SEQUENCE_DELIMITER, delimiter_length) => return Ok((fragments, delimiter_length)),
            (ITEM, length) if length != UNDEFINED => fragments.push(Fragment {
                length,
                bytes: src.read_vec(u64::from(length))?,
            }),
            _ => return Err(truncated()),
        }
    }
}

/// Moves past the contents of an undefined-length element, whose header has
/// just been read, through its sequence delimiter. `encoding` is that of
/// its items' contents. Iterative: nesting costs heap, not stack.
fn walk_undefined<R: Read + Seek>(
    src: &mut Source<R>,
    encoding: Encoding,
) -> Result<(), LoadError> {
    #[derive(Clone, Copy)]
    enum Level {
        Items,
        Elements,
    }
    let mut stack = vec![(Level::Items, encoding)];
    while let Some(&(level, encoding)) = stack.last() {
        match level {
            Level::Items => match read_item_header(src, encoding.order)? {
                (SEQUENCE_DELIMITER, _) => {
                    stack.pop();
                }
                (ITEM, UNDEFINED) => stack.push((Level::Elements, encoding)),
                (ITEM, length) => src.skip(u64::from(length))?,
                _ => return Err(truncated()),
            },
            Level::Elements => {
                let header = read_header(src, encoding)?;
                if header.tag == ITEM_DELIMITER {
                    stack.pop();
                    continue;
                }
                match header.length {
                    Length::Defined(n) => src.skip(u64::from(n))?,
                    Length::Undefined if group(header.tag) == 0xFFFE => return Err(truncated()),
                    Length::Undefined => {
                        let inner = sequence_encoding(&header, encoding).unwrap_or(encoding);
                        stack.push((Level::Items, inner));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Reads an undefined-length value whole, from just after its header
/// through its sequence delimiter, as raw bytes.
fn read_undefined_raw<R: Read + Seek>(
    src: &mut Source<R>,
    encoding: Encoding,
) -> Result<Value, LoadError> {
    let start = src.pos();
    walk_undefined(src, encoding)?;
    let end = src.pos();
    src.seek_to(start)?;
    Ok(Value::Bytes(src.read_vec(end - start)?))
}

struct Parser {
    mode: LoadMode,
    pixel_data: Option<PixelDataInfo>,
    /// Whether the body is an inflated stream, so that offsets in it are not
    /// offsets in the source.
    deflated: bool,
    /// Set when a header-first parse reaches Pixel Data.
    stopped: bool,
}

impl Parser {
    /// Parses elements up to `end`. Returns the data set and, for an item
    /// ended by an item delimiter, the delimiter's length field.
    fn data_set<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        end: End,
        depth: u32,
        top_level: bool,
    ) -> Result<(DataSet, Option<u32>), LoadError> {
        let mut data_set = DataSet::default();
        let mut delimiter_length = None;
        loop {
            match end {
                End::Stream => {
                    if src.remaining() == 0 {
                        break;
                    }
                }
                End::Meta => {
                    if src.remaining() == 0
                        || (src.remaining() >= 4
                            && group(src.peek_tag(ByteOrder::Little)?) != 0x0002)
                    {
                        break;
                    }
                }
                End::Defined(at) => {
                    if src.pos() == at {
                        break;
                    }
                    if src.pos() > at {
                        return Err(truncated());
                    }
                }
                End::ItemDelimiter => {
                    if src.peek_tag(encoding.order)? == ITEM_DELIMITER {
                        src.skip(4)?;
                        delimiter_length = Some(src.read_u32(encoding.order)?);
                        break;
                    }
                }
            }
            let element = self.element(src, encoding, depth, top_level)?;
            data_set.elements.push(element);
            if self.stopped {
                break;
            }
        }
        assign_private_creators(&mut data_set);
        Ok((data_set, delimiter_length))
    }

    fn element<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        depth: u32,
        top_level: bool,
    ) -> Result<Element, LoadError> {
        let header = read_header(src, encoding)?;
        let value = if top_level && is_pixel_tag(header.tag) {
            self.pixel_data(src, encoding, &header)?
        } else {
            self.value(src, encoding, &header, depth)?
        };
        Ok(Element {
            tag: header.tag,
            vr: header.vr,
            form: header.form,
            length: header.length,
            value,
            private_creator: None,
            offset: header.offset,
        })
    }

    fn value<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        header: &Header,
        depth: u32,
    ) -> Result<Value, LoadError> {
        let sequence = sequence_encoding(header, encoding);
        let defined = match header.length {
            Length::Defined(n) => Some(u64::from(n)),
            Length::Undefined => None,
        };
        if group(header.tag) == 0xFFFE {
            // A stray item or delimiter where an element belongs: kept as it
            // is when it has a defined length.
            return match defined {
                Some(n) => Ok(Value::Bytes(src.read_vec(n)?)),
                None => Err(truncated()),
            };
        }
        if is_private_data(header.tag)
            && sequence.is_some()
            && depth < MAX_DEPTH
            && let Some(value) = self.private_sequence(src, encoding, header, depth)?
        {
            return Ok(value);
        }
        if is_private_data(header.tag) || (sequence.is_some() && depth >= MAX_DEPTH) {
            return match defined {
                Some(n) => Ok(Value::Bytes(src.read_vec(n)?)),
                None => read_undefined_raw(src, sequence.unwrap_or(encoding)),
            };
        }
        if let Some(sequence) = sequence {
            return Ok(Value::Sequence(self.sequence(
                src,
                sequence,
                header.length,
                depth,
            )?));
        }
        match defined {
            Some(n) => Ok(Value::Bytes(src.read_vec(n)?)),
            None => {
                let (fragments, delimiter_length) = read_fragments(src, encoding.order)?;
                Ok(Value::Encapsulated {
                    fragments,
                    delimiter_length,
                })
            }
        }
    }

    /// A private data element written with an explicit SQ header, parsed as
    /// a sequence. `None`, with the source back at the value's start, when
    /// the element is not one, or when its contents do not parse as a
    /// sequence: a vendor's malformed private sequence is then kept as raw
    /// bytes, as every private element was before. Only truncation falls
    /// back; a failing reader still fails.
    fn private_sequence<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        header: &Header,
        depth: u32,
    ) -> Result<Option<Value>, LoadError> {
        if header.vr != Vr::SQ || header.form == HeaderForm::Implicit {
            return Ok(None);
        }
        let start = src.pos();
        match self.sequence(src, encoding, header.length, depth) {
            Ok(sequence) => Ok(Some(Value::Sequence(sequence))),
            Err(LoadError::Skip(SkipReason::Truncated)) => {
                src.seek_to(start)?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn sequence<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        length: Length,
        depth: u32,
    ) -> Result<Sequence, LoadError> {
        let mut items = Vec::new();
        match length {
            Length::Defined(n) => {
                let n = u64::from(n);
                if n > src.remaining() {
                    return Err(truncated());
                }
                let end = src.pos() + n;
                while src.pos() < end {
                    items.push(self.item(src, encoding, depth)?);
                }
                if src.pos() > end {
                    return Err(truncated());
                }
                Ok(Sequence {
                    items,
                    delimiter_length: None,
                })
            }
            Length::Undefined => loop {
                if src.peek_tag(encoding.order)? == SEQUENCE_DELIMITER {
                    src.skip(4)?;
                    let delimiter_length = Some(src.read_u32(encoding.order)?);
                    return Ok(Sequence {
                        items,
                        delimiter_length,
                    });
                }
                items.push(self.item(src, encoding, depth)?);
            },
        }
    }

    fn item<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        depth: u32,
    ) -> Result<Item, LoadError> {
        let (tag, raw) = read_item_header(src, encoding.order)?;
        if tag != ITEM {
            return Err(truncated());
        }
        if raw == UNDEFINED {
            let (data_set, delimiter_length) =
                self.data_set(src, encoding, End::ItemDelimiter, depth + 1, false)?;
            return Ok(Item {
                length: Length::Undefined,
                data_set,
                delimiter_length,
            });
        }
        if u64::from(raw) > src.remaining() {
            return Err(truncated());
        }
        let end = End::Defined(src.pos() + u64::from(raw));
        let (data_set, _) = self.data_set(src, encoding, end, depth + 1, false)?;
        Ok(Item {
            length: Length::Defined(raw),
            data_set,
            delimiter_length: None,
        })
    }

    /// Top-level Pixel Data. Header-first, its value is not read: a defined
    /// length is checked against the data that remains, encapsulated data is
    /// scanned by its item headers only, and the parse stops.
    fn pixel_data<R: Read + Seek>(
        &mut self,
        src: &mut Source<R>,
        encoding: Encoding,
        header: &Header,
    ) -> Result<Value, LoadError> {
        let start = src.pos();
        let mut info = PixelDataInfo {
            tag: header.tag,
            offset: (!self.deflated).then_some(start),
            length: header.length,
            encapsulated: header.length == Length::Undefined,
            scanned_length: None,
        };
        let header_first = self.mode == LoadMode::HeaderFirst;
        let value = match header.length {
            Length::Defined(n) => {
                let n = u64::from(n);
                if n > src.remaining() {
                    return Err(truncated());
                }
                if header_first {
                    Value::NotLoaded
                } else {
                    Value::Bytes(src.read_vec(n)?)
                }
            }
            Length::Undefined if header_first => {
                loop {
                    match read_item_header(src, encoding.order)? {
                        (SEQUENCE_DELIMITER, _) => break,
                        (ITEM, length) if length != UNDEFINED => src.skip(u64::from(length))?,
                        _ => return Err(truncated()),
                    }
                }
                info.scanned_length = Some(src.pos() - start);
                Value::NotLoaded
            }
            Length::Undefined => {
                let (fragments, delimiter_length) = read_fragments(src, encoding.order)?;
                info.scanned_length = Some(src.pos() - start);
                Value::Encapsulated {
                    fragments,
                    delimiter_length,
                }
            }
        };
        if self.pixel_data.is_none() {
            self.pixel_data = Some(info);
        }
        self.stopped = header_first;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::{self, SeekFrom};
    use std::rc::Rc;

    use super::*;
    use crate::testdata_build::{self as fixtures, Writer, part10, txt, ui};
    use crate::{parse_bytes, read_pixel_data};

    const BOTH: [LoadMode; 2] = [LoadMode::Full, LoadMode::HeaderFirst];

    fn full(bytes: &[u8]) -> DicomFile {
        parse_bytes(bytes, LoadMode::Full).unwrap()
    }

    fn skip(bytes: &[u8], mode: LoadMode) -> Option<SkipReason> {
        parse_bytes(bytes, mode).unwrap_err().skip_reason()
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

    fn sequence(element: &Element) -> &Sequence {
        match &element.value {
            Value::Sequence(sequence) => sequence,
            other => panic!("{:08X} is not a sequence: {other:?}", element.tag),
        }
    }

    fn tags(data_set: &DataSet) -> Vec<u32> {
        data_set.elements.iter().map(|e| e.tag).collect()
    }

    /// `data_set` with every offset, at any depth, set to 0.
    fn without_offsets(data_set: &DataSet) -> DataSet {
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

    fn patch_u32(bytes: &[u8], at: u64, value: u32) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        let at = at as usize;
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        bytes
    }

    fn explicit_le_file(body: &[u8]) -> Vec<u8> {
        part10(
            Some("1.2.840.10008.1.2.1"),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.1",
            body,
        )
    }

    // --- The Part 10 check (AC 1, requirement 2.1) ---

    #[test]
    fn text_and_short_files_are_not_part_10() {
        let text = "Not DICOM at all. ".repeat(20);
        for bytes in [text.as_bytes(), b"", b"DICM", &[0; 131]] {
            for mode in BOTH {
                assert_eq!(skip(bytes, mode), Some(SkipReason::NotPart10));
            }
        }
    }

    #[test]
    fn a_file_without_dicm_is_not_part_10() {
        let mut bytes = fixtures::EXPLICIT_LE.to_vec();
        bytes[128..132].copy_from_slice(b"DICN");
        assert_eq!(skip(&bytes, LoadMode::Full), Some(SkipReason::NotPart10));
    }

    #[test]
    fn a_raw_data_set_has_no_file_meta() {
        assert_eq!(
            skip(fixtures::RAW_DATASET, LoadMode::Full),
            Some(SkipReason::NoFileMeta)
        );
        // An implicit-VR raw data set, recognized by a length that fits.
        let mut implicit = Writer::implicit_le();
        implicit.el(0x0008_0005, "CS", b"ISO_IR 100");
        implicit.el(0x0008_0016, "UI", &ui(fixtures::CT_IMAGE_STORAGE));
        assert_eq!(
            skip(&implicit.buf, LoadMode::HeaderFirst),
            Some(SkipReason::NoFileMeta)
        );
    }

    #[test]
    fn a_meta_group_without_a_transfer_syntax_has_no_file_meta() {
        let bytes = part10(None, fixtures::CT_IMAGE_STORAGE, "2.25.1", &[]);
        assert_eq!(skip(&bytes, LoadMode::Full), Some(SkipReason::NoFileMeta));
        let empty = part10(Some(""), fixtures::CT_IMAGE_STORAGE, "2.25.1", &[]);
        assert_eq!(skip(&empty, LoadMode::Full), Some(SkipReason::NoFileMeta));
    }

    #[test]
    fn a_body_straight_after_dicm_has_no_file_meta() {
        let mut bytes = vec![0; 128];
        bytes.extend(b"DICM");
        assert_eq!(skip(&bytes, LoadMode::Full), Some(SkipReason::NoFileMeta));
        bytes.extend(fixtures::RAW_DATASET);
        assert_eq!(skip(&bytes, LoadMode::Full), Some(SkipReason::NoFileMeta));
    }

    #[test]
    fn a_file_cut_inside_an_element_is_truncated() {
        // Byte 300 is inside (0008,0016), which runs from 286 to 320.
        for cut in [134, 140, 300, 600] {
            for mode in BOTH {
                assert_eq!(
                    skip(&fixtures::EXPLICIT_LE[..cut], mode),
                    Some(SkipReason::Truncated),
                    "cut at {cut}"
                );
            }
        }
    }

    // --- Encodings (AC 2) ---

    #[test]
    fn explicit_vr_little_endian() {
        let file = full(fixtures::EXPLICIT_LE);
        assert_eq!(file.transfer_syntax.uid, "1.2.840.10008.1.2.1");
        assert_eq!(file.preamble, [0; 128]);
        assert_eq!(file.source_len, fixtures::EXPLICIT_LE.len() as u64);
        assert_eq!(bytes(el(&file.meta, 0x0002_0010)), b"1.2.840.10008.1.2.1\0");
        assert_eq!(bytes(el(&file.meta, 0x0002_0000)), 112u32.to_le_bytes());

        // The body starts after the 132-byte prefix and the 124-byte meta
        // group, with the legacy group length of group 0008.
        let body = &file.body;
        let group_length = &body.elements[0];
        assert_eq!((group_length.tag, group_length.offset), (0x0008_0000, 256));
        assert_eq!(group_length.form, HeaderForm::Explicit16);
        assert_eq!(bytes(group_length), 245u32.to_le_bytes());
        assert_eq!(bytes(el(body, 0x0008_0005)), b"ISO_IR 100");
        let odd = el(body, 0x0008_1030);
        assert_eq!((odd.length, bytes(odd)), (Length::Defined(3), &b"ODD"[..]));

        // A defined-length sequence nested two levels.
        let references = el(body, 0x0008_1140);
        assert_eq!(references.vr, Vr::SQ);
        assert_eq!(references.form, HeaderForm::Explicit32 { reserved: [0, 0] });
        assert_eq!(references.length, Length::Defined(140));
        let outer = sequence(references);
        assert_eq!(outer.delimiter_length, None);
        assert_eq!(outer.items.len(), 1);
        assert_eq!(outer.items[0].length, Length::Defined(132));
        assert_eq!(outer.items[0].delimiter_length, None);
        let item = &outer.items[0].data_set;
        assert_eq!(tags(item), [0x0008_1150, 0x0008_1155, 0x0008_9215]);
        let derivation = el(item, 0x0008_9215);
        assert_eq!(derivation.length, Length::Defined(66));
        let inner = &sequence(derivation).items[0];
        assert_eq!(inner.length, Length::Defined(58));
        assert_eq!(
            bytes(el(&inner.data_set, 0x0008_0104)),
            b"Multiplanar reformatting"
        );

        // Reserved bytes that are not zero are kept.
        let un = el(body, 0x0029_1002);
        assert_eq!(un.form, HeaderForm::Explicit32 { reserved: [1, 2] });
        assert_eq!(bytes(un), [1, 2, 3, 4]);

        // The undefined-length private sequence, written with an explicit
        // SQ header, nests: one undefined-length item holding (0008,0100).
        let private_sq = el(body, 0x0029_1003);
        assert_eq!(private_sq.length, Length::Undefined);
        assert_eq!(private_sq.private_creator.as_deref(), Some("ACME RT 1.0"));
        let private_items = sequence(private_sq);
        assert_eq!(private_items.delimiter_length, Some(0));
        assert_eq!(private_items.items.len(), 1);
        let private_item = &private_items.items[0];
        assert_eq!(private_item.length, Length::Undefined);
        assert_eq!(private_item.delimiter_length, Some(0));
        assert_eq!(tags(&private_item.data_set), [0x0008_0100]);
        assert_eq!(bytes(el(&private_item.data_set, 0x0008_0100)), b"X1");

        let pixel = el(body, 0x7FE0_0010);
        assert_eq!(bytes(pixel), fixtures::explicit_le_pixels());
        assert_eq!(body.elements.last().unwrap().tag, 0xFFFC_FFFC);
    }

    #[test]
    fn implicit_vr_little_endian() {
        let file = full(fixtures::IMPLICIT_LE);
        assert_eq!(file.transfer_syntax.uid, "1.2.840.10008.1.2");
        assert!(!file.transfer_syntax.explicit_vr);
        let body = &file.body;
        // VRs come from the dictionary.
        for (tag, vr) in [
            (0x0008_0060, *b"CS"),
            (0x0008_1115, *b"SQ"),
            (0x0028_0010, *b"US"),
            (0x7FE0_0010, *b"OW"),
            (0x0019_0010, *b"LO"),
            (0x0019_1001, *b"UN"),
        ] {
            let element = el(body, tag);
            assert_eq!((element.vr, element.form), (Vr(vr), HeaderForm::Implicit));
        }
        // An undefined-length sequence with undefined-length items.
        let series = el(body, 0x0008_1115);
        assert_eq!(series.length, Length::Undefined);
        let series = sequence(series);
        assert_eq!(series.delimiter_length, Some(0));
        assert_eq!(series.items.len(), 2);
        for (item, uid) in series.items.iter().zip(["2.25.200002", "2.25.200003"]) {
            assert_eq!(item.length, Length::Undefined);
            assert_eq!(item.delimiter_length, Some(0));
            assert_eq!(bytes(el(&item.data_set, 0x0020_000E)), ui(uid));
        }
        // The undefined-length private element is raw bytes: a 18-byte item
        // and the sequence delimiter.
        assert_eq!(bytes(el(body, 0x0019_1002)).len(), 18 + 8);
        assert_eq!(
            bytes(el(body, 0x7FE0_0010)),
            [10, 11, 12, 13, 14, 15, 16, 17]
        );
        assert_eq!(body.elements.last().unwrap().tag, 0xFFFC_FFFC);
    }

    #[test]
    fn explicit_vr_big_endian() {
        let file = full(fixtures::EXPLICIT_BE);
        assert_eq!(file.transfer_syntax.byte_order, ByteOrder::Big);
        let body = &file.body;
        // The meta group stays little endian.
        assert_eq!(bytes(el(&file.meta, 0x0002_0000)).len(), 4);
        assert_eq!(
            tags(body),
            [
                0x0008_0005,
                0x0008_0016,
                0x0008_0018,
                0x0008_1140,
                0x0011_0010,
                0x0011_1001,
                0x0028_0010,
                0x0028_0011,
                0x0028_0100,
                0x7FE0_0010,
            ]
        );
        let references = sequence(el(body, 0x0008_1140));
        assert_eq!(references.items[0].length, Length::Defined(54));
        assert_eq!(
            bytes(el(&references.items[0].data_set, 0x0008_1155)),
            ui("2.25.300002")
        );
        // Values stay in the file's byte order.
        assert_eq!(bytes(el(body, 0x0011_1001)), [0x01, 0x02]);
        assert_eq!(bytes(el(body, 0x0028_0010)), [0x00, 0x02]);
    }

    #[test]
    fn encapsulated_pixel_data() {
        let file = full(fixtures::ENCAPSULATED_J2K);
        assert_eq!(file.transfer_syntax.uid, fixtures::JPEG_2000_LOSSLESS);
        let pixel = el(&file.body, 0x7FE0_0010);
        assert_eq!(pixel.length, Length::Undefined);
        let Value::Encapsulated {
            fragments,
            delimiter_length,
        } = &pixel.value
        else {
            panic!("not encapsulated: {:?}", pixel.value);
        };
        assert_eq!(*delimiter_length, 0);
        assert_eq!(fragments.len(), 3);
        assert_eq!((fragments[0].length, fragments[0].bytes.len()), (0, 0));
        for (fragment, stub) in fragments[1..].iter().zip(fixtures::J2K_FRAGMENTS) {
            assert_eq!(fragment.length as usize, stub.len());
            assert_eq!(fragment.bytes, stub);
        }
        assert_eq!(file.body.elements.last().unwrap().tag, 0xFFFC_FFFC);
        let info = file.pixel_data.unwrap();
        assert!(info.encapsulated);
        assert_eq!(info.scanned_length, Some(8 + 18 + 14 + 8));
    }

    #[test]
    fn an_unknown_transfer_syntax_parses_as_explicit_vr_little_endian() {
        let body = fixtures::explicit_le_body();
        let unknown = part10(
            Some("1.2.3.4.5"),
            fixtures::CT_IMAGE_STORAGE,
            "2.25.1",
            &body,
        );
        let known = explicit_le_file(&body);
        // The meta groups differ in length, so offsets do too.
        assert_eq!(
            without_offsets(&full(&unknown).body),
            without_offsets(&full(&known).body)
        );
    }

    #[test]
    fn an_undefined_length_un_is_a_sequence_in_implicit_vr_little_endian() {
        let mut item = Writer::implicit_le();
        item.el(0x0020_000E, "UI", &ui("2.25.9"));
        let mut w = Writer::explicit_le();
        w.header(0x0008_1115, "UN", None)
            .item_undefined()
            .raw(&item.buf)
            .item_end()
            .sequence_end()
            .el(0x0010_0010, "PN", &txt("SYNTHETIC"));
        let file = full(&explicit_le_file(&w.buf));
        let un = el(&file.body, 0x0008_1115);
        assert_eq!(un.vr, Vr::UN);
        let inner = &sequence(un).items[0].data_set.elements[0];
        assert_eq!((inner.tag, inner.form), (0x0020_000E, HeaderForm::Implicit));
        assert_eq!(inner.vr, Vr(*b"UI"));
        assert_eq!(tags(&file.body), [0x0008_1115, 0x0010_0010]);
    }

    #[test]
    fn the_deflated_body_parses_like_its_explicit_twin() {
        let deflated = full(fixtures::DEFLATED);
        let twin = full(&fixtures::deflated_twin());
        assert!(deflated.transfer_syntax.deflated);
        assert_eq!(without_offsets(&deflated.body), without_offsets(&twin.body));
        assert_eq!(deflated.body.elements.len(), 8);

        let kept = deflated.deflated_body.unwrap();
        assert!(fixtures::DEFLATED.ends_with(&kept));
        assert_eq!(
            miniz_oxide::inflate::decompress_to_vec(&kept).unwrap(),
            fixtures::deflated_body()
        );
        let info = deflated.pixel_data.unwrap();
        assert_eq!(info.offset, None);
        assert!(matches!(
            read_pixel_data(Cursor::new(fixtures::DEFLATED), &info),
            Err(LoadError::NotSeekable)
        ));
    }

    #[test]
    fn a_deflated_body_that_does_not_inflate_is_truncated() {
        let cut = &fixtures::DEFLATED[..fixtures::DEFLATED.len() - 10];
        assert_eq!(skip(cut, LoadMode::Full), Some(SkipReason::Truncated));
    }

    #[test]
    fn a_deflated_body_that_inflates_past_the_cap_is_truncated() {
        // 64 KiB of zeros deflates to a few hundred bytes.
        let zeros = vec![0u8; 64 * 1024];
        let raw = miniz_oxide::deflate::compress_to_vec(&zeros, 9);
        assert!(raw.len() < 1024);
        assert_eq!(inflate(&raw, zeros.len()).unwrap(), zeros);
        assert_eq!(
            inflate(&raw, zeros.len() - 1).unwrap_err().skip_reason(),
            Some(SkipReason::Truncated)
        );
        assert_eq!(
            inflate(&raw, 1024).unwrap_err().skip_reason(),
            Some(SkipReason::Truncated)
        );
    }

    // --- Private Creators (AC 3, requirement 3.4) ---

    fn private_elements(data_set: &DataSet) -> Vec<&Element> {
        data_set
            .elements
            .iter()
            .filter(|e| (e.tag >> 16) % 2 == 1 && e.tag & 0xFFFF >= 0x1000)
            .collect()
    }

    #[test]
    fn each_private_element_has_its_creator() {
        for (bytes, count) in [
            (fixtures::EXPLICIT_LE, 3),
            (fixtures::IMPLICIT_LE, 2),
            (fixtures::EXPLICIT_BE, 1),
            (fixtures::DEFLATED, 1),
        ] {
            for mode in BOTH {
                let file = parse_bytes(bytes, mode).unwrap();
                let private = private_elements(&file.body);
                assert_eq!(private.len(), count);
                for element in private {
                    assert_eq!(element.private_creator.as_deref(), Some("ACME RT 1.0"));
                    // Only an explicit-VR SQ nests; every other private
                    // element is raw bytes.
                    let explicit_sq = element.vr == Vr::SQ && element.form != HeaderForm::Implicit;
                    if explicit_sq {
                        assert!(matches!(element.value, Value::Sequence(_)));
                    } else {
                        assert!(matches!(element.value, Value::Bytes(_)));
                    }
                }
                assert!(
                    file.body
                        .elements
                        .iter()
                        .all(|e| (e.tag >> 16) % 2 == 1 || e.private_creator.is_none())
                );
            }
        }
    }

    #[test]
    fn an_explicit_private_sequence_nests_and_writes_back_identical() {
        for mode in BOTH {
            let file = parse_bytes(fixtures::EXPLICIT_LE, mode).unwrap();
            let private_sq = el(&file.body, 0x0029_1003);
            assert_eq!(sequence(private_sq).items.len(), 1);
            let mut out = Vec::new();
            file.write(&mut out, Some(&mut Cursor::new(fixtures::EXPLICIT_LE)))
                .unwrap();
            assert_eq!(out, fixtures::EXPLICIT_LE);
        }
    }

    #[test]
    fn a_private_sequence_with_items_inside_has_their_creators() {
        let mut item = Writer::explicit_le();
        item.el(0x0029_0010, "LO", &txt("INNER"))
            .el(0x0029_1001, "LO", &txt("A"));
        let mut items = Writer::explicit_le();
        items.item(&item.buf);
        let mut w = Writer::explicit_le();
        w.el(0x0029_0010, "LO", &txt("ACME RT 1.0"))
            .el(0x0029_1010, "SQ", &items.buf);
        let file = full(&explicit_le_file(&w.buf));
        let private_sq = el(&file.body, 0x0029_1010);
        assert_eq!(private_sq.private_creator.as_deref(), Some("ACME RT 1.0"));
        let inner = &sequence(private_sq).items[0].data_set;
        assert_eq!(
            el(inner, 0x0029_1001).private_creator.as_deref(),
            Some("INNER")
        );
    }

    #[test]
    fn a_malformed_private_sequence_is_kept_as_raw_bytes() {
        // A defined-length private SQ whose contents are not items.
        let junk = b"NOT AN ITEM AT ALL!!";
        let mut w = Writer::explicit_le();
        w.el(0x0029_0010, "LO", &txt("ACME RT 1.0"))
            .el(0x0029_1010, "SQ", junk)
            .el(0x0010_0010, "PN", &txt("SYNTHETIC"));
        let bytes_in = explicit_le_file(&w.buf);
        for mode in BOTH {
            let file = parse_bytes(&bytes_in, mode).unwrap();
            let private_sq = el(&file.body, 0x0029_1010);
            assert_eq!(bytes(private_sq), junk);
            assert_eq!(tags(&file.body), [0x0029_0010, 0x0029_1010, 0x0010_0010]);
            let mut out = Vec::new();
            file.write(&mut out, Some(&mut Cursor::new(&bytes_in[..])))
                .unwrap();
            assert_eq!(out, bytes_in);
        }
    }

    #[test]
    fn an_implicit_private_element_stays_raw_bytes() {
        let file = full(fixtures::IMPLICIT_LE);
        let private = el(&file.body, 0x0019_1002);
        assert_eq!(private.form, HeaderForm::Implicit);
        assert!(matches!(private.value, Value::Bytes(_)));
    }

    #[test]
    fn creators_resolve_within_their_own_data_set() {
        let mut item = Writer::explicit_le();
        item.el(0x0031_0010, "LO", &txt("INNER"))
            .el(0x0031_1001, "LO", &txt("A"));
        let mut items = Writer::explicit_le();
        items.item(&item.buf);
        let mut w = Writer::explicit_le();
        w.el(0x0008_1140, "SQ", &items.buf)
            // No reservation for block 10 of group 0033.
            .el(0x0033_1001, "LO", &txt("B"))
            // A reservation after its element.
            .el(0x0035_1001, "LO", &txt("C"))
            .el(0x0035_0010, "LO", &txt("LATE"))
            .el(0x0031_0010, "LO", &txt("OUTER"));
        let file = full(&explicit_le_file(&w.buf));
        let creator = |data_set: &DataSet, tag| el(data_set, tag).private_creator.clone();
        let inner = &sequence(el(&file.body, 0x0008_1140)).items[0].data_set;
        assert_eq!(creator(inner, 0x0031_1001).as_deref(), Some("INNER"));
        assert_eq!(creator(&file.body, 0x0033_1001), None);
        assert_eq!(creator(&file.body, 0x0035_1001).as_deref(), Some("LATE"));
    }

    // --- Header-first (AC 4, requirements 2.3 and 3.5) ---

    /// A reader that records every byte range read from it.
    struct Recorder {
        inner: Cursor<Vec<u8>>,
        reads: Rc<RefCell<Vec<(u64, u64)>>>,
    }

    impl Read for Recorder {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let start = self.inner.position();
            let n = self.inner.read(buf)?;
            self.reads.borrow_mut().push((start, start + n as u64));
            Ok(n)
        }
    }

    impl Seek for Recorder {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    fn header_first_recorded(bytes: &[u8]) -> (DicomFile, Vec<(u64, u64)>) {
        let reads = Rc::new(RefCell::new(Vec::new()));
        let recorder = Recorder {
            inner: Cursor::new(bytes.to_vec()),
            reads: reads.clone(),
        };
        let file = crate::parse(recorder, LoadMode::HeaderFirst).unwrap();
        let reads = reads.borrow().clone();
        (file, reads)
    }

    fn overlap(reads: &[(u64, u64)], from: u64, to: u64) -> u64 {
        reads
            .iter()
            .map(|&(a, b)| b.min(to).saturating_sub(a.max(from)))
            .sum()
    }

    #[test]
    fn header_first_reads_no_pixel_data_byte() {
        for bytes in [
            fixtures::EXPLICIT_LE,
            fixtures::IMPLICIT_LE,
            fixtures::EXPLICIT_BE,
            fixtures::ICON_IMAGE,
        ] {
            let (file, reads) = header_first_recorded(bytes);
            let info = file.pixel_data.clone().unwrap();
            let offset = info.offset.unwrap();
            let Length::Defined(length) = info.length else {
                panic!("undefined length");
            };
            assert_eq!(overlap(&reads, offset, offset + u64::from(length)), 0);
            assert!(!info.encapsulated);
            assert_eq!(info.scanned_length, None);

            let last = file.body.elements.last().unwrap();
            assert_eq!((last.tag, &last.value), (0x7FE0_0010, &Value::NotLoaded));
            let header = match last.form {
                HeaderForm::Implicit => 8,
                _ => 12,
            };
            assert_eq!(offset, last.offset + header);
            let value = read_pixel_data(Cursor::new(bytes), &info).unwrap();
            assert_eq!(
                value,
                bytes[offset as usize..offset as usize + length as usize]
            );
        }
    }

    #[test]
    fn header_first_records_where_pixel_data_is() {
        let (file, _) = header_first_recorded(fixtures::EXPLICIT_LE);
        let len = fixtures::EXPLICIT_LE.len() as u64;
        // The value ends where the 16-byte trailing padding element starts.
        let info = file.pixel_data.unwrap();
        assert_eq!(info.tag, 0x7FE0_0010);
        assert_eq!(info.offset, Some(len - 16 - 32));
        assert_eq!(info.length, Length::Defined(32));
        assert_eq!(
            read_pixel_data(Cursor::new(fixtures::EXPLICIT_LE), &info).unwrap(),
            fixtures::explicit_le_pixels()
        );
        assert_eq!(file.mode, LoadMode::HeaderFirst);
    }

    #[test]
    fn header_first_scans_only_the_item_headers_of_encapsulated_data() {
        let (file, reads) = header_first_recorded(fixtures::ENCAPSULATED_J2K);
        let info = file.pixel_data.unwrap();
        assert_eq!(info.length, Length::Undefined);
        assert!(info.encapsulated);
        let scanned = info.scanned_length.unwrap();
        assert_eq!(scanned, 48);
        let offset = info.offset.unwrap();
        // Three item headers and the delimiter, 8 bytes each, and nothing else.
        assert_eq!(overlap(&reads, offset, offset + scanned), 4 * 8);
        let value = read_pixel_data(Cursor::new(fixtures::ENCAPSULATED_J2K), &info).unwrap();
        assert_eq!(
            value,
            fixtures::ENCAPSULATED_J2K[offset as usize..(offset + scanned) as usize]
        );
        assert!(value.ends_with(&[0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0]));
        assert_eq!(file.body.elements.last().unwrap().value, Value::NotLoaded);
    }

    #[test]
    fn header_first_does_not_stop_at_pixel_data_in_an_item() {
        let file = parse_bytes(fixtures::ICON_IMAGE, LoadMode::HeaderFirst).unwrap();
        assert_eq!(
            tags(&file.body),
            [0x0008_0016, 0x0008_0018, 0x0088_0200, 0x7FE0_0010]
        );
        let icon = &sequence(el(&file.body, 0x0088_0200)).items[0].data_set;
        assert_eq!(bytes(el(icon, 0x7FE0_0010)), [1; 8]);
        let top = el(&file.body, 0x7FE0_0010);
        assert_eq!(top.value, Value::NotLoaded);
        assert_eq!(file.pixel_data.unwrap().offset, Some(top.offset + 12));
    }

    #[test]
    fn header_first_stops_at_pixel_data_in_a_deflated_body() {
        let file = parse_bytes(fixtures::DEFLATED, LoadMode::HeaderFirst).unwrap();
        assert_eq!(file.body.elements.last().unwrap().value, Value::NotLoaded);
        assert_eq!(file.body.elements.len(), 7);
        assert_eq!(file.pixel_data.unwrap().offset, None);
    }

    // --- Full mode (AC 5) ---

    #[test]
    fn full_mode_keeps_everything_after_pixel_data_in_order() {
        for bytes in [
            fixtures::EXPLICIT_LE,
            fixtures::IMPLICIT_LE,
            fixtures::ENCAPSULATED_J2K,
            fixtures::DEFLATED,
        ] {
            let header_first = parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
            let full = full(bytes);
            let n = header_first.body.elements.len();
            assert_eq!(full.body.elements.len(), n + 1);
            assert_eq!(
                full.body.elements[..n - 1],
                header_first.body.elements[..n - 1]
            );
            assert_eq!(full.body.elements[n].tag, 0xFFFC_FFFC);
            assert!(matches!(full.body.elements[n].value, Value::Bytes(_)));
            assert_eq!(full.pixel_data, header_first.pixel_data);
        }
        let file = full(fixtures::IMPLICIT_LE);
        assert_eq!(bytes(file.body.elements.last().unwrap()), [0, 0]);
    }

    // --- Lengths past the end (AC 6) ---

    fn assert_truncated(bytes: &[u8], what: &str) {
        for mode in BOTH {
            assert_eq!(
                skip(bytes, mode),
                Some(SkipReason::Truncated),
                "{what} in {mode:?}"
            );
        }
    }

    /// For a 32-bit length field at `at`, which ends the header, patches it
    /// to 0xFFFF_FFF0 and to one more than the bytes after it.
    fn assert_too_long_truncates(bytes: &[u8], at: u64, what: &str) {
        let remaining = (bytes.len() as u64 - (at + 4)) as u32;
        assert_truncated(&patch_u32(bytes, at, 0xFFFF_FFF0), what);
        assert_truncated(&patch_u32(bytes, at, remaining + 1), what);
    }

    #[test]
    fn a_length_past_the_end_is_truncated() {
        let file = full(fixtures::EXPLICIT_LE);
        let body = &file.body;
        assert_too_long_truncates(
            fixtures::EXPLICIT_LE,
            el(body, 0x0029_1002).offset + 8,
            "a plain element",
        );
        assert_too_long_truncates(
            fixtures::EXPLICIT_LE,
            el(body, 0x7FE0_0010).offset + 8,
            "Pixel Data",
        );
        let references = el(body, 0x0008_1140).offset;
        assert_too_long_truncates(fixtures::EXPLICIT_LE, references + 8, "a sequence");
        assert_too_long_truncates(fixtures::EXPLICIT_LE, references + 12 + 4, "an item");
        // A 16-bit length.
        let mut short = fixtures::EXPLICIT_LE.to_vec();
        let at = el(body, 0x0010_0010).offset as usize + 6;
        short[at..at + 2].copy_from_slice(&[0xFF, 0xFF]);
        assert_truncated(&short, "a 16-bit length");

        let j2k = full(fixtures::ENCAPSULATED_J2K);
        let pixel = el(&j2k.body, 0x7FE0_0010).offset;
        // The second fragment's length field.
        assert_too_long_truncates(fixtures::ENCAPSULATED_J2K, pixel + 12 + 8 + 4, "a fragment");

        let implicit = full(fixtures::IMPLICIT_LE);
        let series = el(&implicit.body, 0x0008_1115).offset;
        assert_too_long_truncates(fixtures::IMPLICIT_LE, series + 4, "an implicit sequence");
    }

    #[test]
    fn a_sequence_without_its_delimiter_is_truncated() {
        let mut w = Writer::explicit_le();
        w.header(0x0008_1115, "SQ", None)
            .item_undefined()
            .el(0x0020_000E, "UI", &ui("2.25.9"));
        assert_truncated(&explicit_le_file(&w.buf), "an open item");
        w.item_end();
        assert_truncated(&explicit_le_file(&w.buf), "an open sequence");
        let mut private = Writer::explicit_le();
        private.header(0x0029_1003, "SQ", None).item_undefined();
        assert_truncated(&explicit_le_file(&private.buf), "an open private sequence");
    }

    #[test]
    fn an_element_running_past_its_item_is_truncated() {
        let mut item = Writer::explicit_le();
        item.el(0x0020_000E, "UI", &ui("2.25.9"));
        let mut w = Writer::explicit_le();
        // The item claims 4 bytes fewer than its element takes.
        w.header(0x0008_1115, "SQ", None);
        w.tag(0xFFFE_E000);
        w.u32(item.buf.len() as u32 - 4);
        w.raw(&item.buf).sequence_end();
        assert_truncated(&explicit_le_file(&w.buf), "an overlong element");
    }

    // --- Depth ---

    fn nested(levels: usize) -> Vec<u8> {
        let mut w = Writer::explicit_le();
        for _ in 0..levels {
            w.header(0x0008_1115, "SQ", None).item_undefined();
        }
        w.el(0x0020_000E, "UI", &ui("2.25.9"));
        for _ in 0..levels {
            w.item_end().sequence_end();
        }
        w.el(0x0010_0010, "PN", &txt("AFTER"));
        explicit_le_file(&w.buf)
    }

    #[test]
    fn deep_nesting_is_kept_as_raw_bytes_below_the_limit() {
        let file = full(&nested(100));
        let mut data_set = &file.body;
        let mut levels = 0;
        loop {
            let element = &data_set.elements[0];
            match &element.value {
                Value::Sequence(sequence) => {
                    data_set = &sequence.items[0].data_set;
                    levels += 1;
                }
                Value::Bytes(raw) => {
                    assert_eq!(element.length, Length::Undefined);
                    assert!(raw.ends_with(&[0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0]));
                    break;
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(levels, MAX_DEPTH);
        assert_eq!(tags(&file.body), [0x0008_1115, 0x0010_0010]);
    }

    #[test]
    fn very_deep_nesting_does_not_overflow_the_stack() {
        let file = full(&nested(20_000));
        assert_eq!(tags(&file.body), [0x0008_1115, 0x0010_0010]);
    }

    #[test]
    fn a_stray_delimiter_at_top_level_is_kept() {
        let mut w = Writer::explicit_le();
        w.el(0x0010_0010, "PN", &txt("A")).sequence_end();
        let file = full(&explicit_le_file(&w.buf));
        let stray = el(&file.body, SEQUENCE_DELIMITER);
        assert_eq!(stray.form, HeaderForm::Implicit);
        assert_eq!(bytes(stray), b"");
    }
}
