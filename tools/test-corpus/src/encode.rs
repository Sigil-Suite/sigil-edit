// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The in-memory model of a corpus object and the small encoder that writes
//! it as a Part 10 file.
//!
//! This encoder is the corpus's own, independent of `sigiledit-dicom`'s
//! writer, so that the writer is not tested only against its own output and
//! a broken file the writer would refuse can still be made. Broken variants
//! are made by changing the model, never the bytes.

/// A transfer syntax as the encoder writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoding {
    /// Whether element headers carry their VR.
    pub explicit_vr: bool,
    /// Whether numbers, tags and lengths in the body are big endian.
    pub big_endian: bool,
    /// Whether the body is deflated.
    pub deflated: bool,
    /// The Transfer Syntax UID written in (0002,0010).
    pub transfer_syntax: &'static str,
}

/// Implicit VR Little Endian.
pub const IMPLICIT_LE: Encoding = Encoding {
    explicit_vr: false,
    big_endian: false,
    deflated: false,
    transfer_syntax: "1.2.840.10008.1.2",
};

/// Explicit VR Little Endian.
pub const EXPLICIT_LE: Encoding = Encoding {
    explicit_vr: true,
    big_endian: false,
    deflated: false,
    transfer_syntax: "1.2.840.10008.1.2.1",
};

/// Deflated Explicit VR Little Endian.
pub const DEFLATED_LE: Encoding = Encoding {
    explicit_vr: true,
    big_endian: false,
    deflated: true,
    transfer_syntax: "1.2.840.10008.1.2.1.99",
};

/// Explicit VR Big Endian (retired, but still met in the wild).
pub const EXPLICIT_BE: Encoding = Encoding {
    explicit_vr: true,
    big_endian: true,
    deflated: false,
    transfer_syntax: "1.2.840.10008.1.2.2",
};

/// RLE Lossless: Explicit VR Little Endian with encapsulated Pixel Data.
pub const RLE_LOSSLESS: Encoding = Encoding {
    explicit_vr: true,
    big_endian: false,
    deflated: false,
    transfer_syntax: "1.2.840.10008.1.2.5",
};

/// The Implementation Class UID every corpus file carries in (0002,0012).
pub const IMPLEMENTATION_CLASS_UID: &str = "2.25.141000000000000000000000000000000001";

/// The Implementation Version Name every corpus file carries in (0002,0013).
pub const IMPLEMENTATION_VERSION_NAME: &str = "SIGIL_CORPUS";

/// Whether a sequence or an item is written with a defined length or with an
/// undefined length and a delimitation item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LengthForm {
    /// A byte count, computed when the object is encoded.
    Defined,
    /// 0xFFFFFFFF, ended by a delimitation item.
    Undefined,
}

/// One item of a sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The item's elements, in the order they are written.
    pub elements: Vec<Element>,
    /// How the item's length is written.
    pub length: LengthForm,
}

/// An element's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Text, padded on encoding to even length: with a NUL for UI and a
    /// space for every other VR.
    Text(String),
    /// US values, in the file's byte order.
    U16(Vec<u16>),
    /// UL values, in the file's byte order.
    U32(Vec<u32>),
    /// AT values: each tag's group, then its element, in the file's byte
    /// order.
    Tags(Vec<u32>),
    /// OW words, in the file's byte order.
    Words(Vec<u16>),
    /// Bytes as they are written (OB, UN and private values), padded with a
    /// zero to even length.
    Bytes(Vec<u8>),
    /// A sequence of items.
    Sequence {
        /// The items, in order.
        items: Vec<Item>,
        /// How the sequence's length is written.
        length: LengthForm,
    },
    /// Encapsulated Pixel Data: the Basic Offset Table, then one item per
    /// fragment, then a sequence delimiter.
    Encapsulated {
        /// The Basic Offset Table's entries; empty for an empty table.
        offset_table: Vec<u32>,
        /// The fragments, each written as one item; each must have even
        /// length.
        fragments: Vec<Vec<u8>>,
    },
}

/// One data element.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// The tag, group in the high 16 bits.
    pub tag: u32,
    /// The VR, written in an explicit-VR header.
    pub vr: &'static str,
    /// The value.
    pub value: Value,
}

impl Element {
    /// A text element.
    pub fn text(tag: u32, vr: &'static str, text: &str) -> Self {
        Element {
            tag,
            vr,
            value: Value::Text(text.to_owned()),
        }
    }

    /// The element's text, if it is a text element.
    pub fn as_text(&self) -> Option<&str> {
        match &self.value {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// The body of one corpus file: its top-level data set. The File Meta
/// Information is made from it when it is encoded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object {
    /// The top-level elements, in the order they are written.
    pub elements: Vec<Element>,
}

impl Object {
    /// The first top-level element with `tag`.
    pub fn get(&self, tag: u32) -> Option<&Element> {
        self.elements.iter().find(|e| e.tag == tag)
    }

    /// The text of the first top-level element with `tag`.
    pub fn text(&self, tag: u32) -> Option<&str> {
        self.get(tag).and_then(Element::as_text)
    }

    /// Sorts the top-level elements, and those of every item at any depth,
    /// by tag. The sort is stable.
    pub fn sort_by_tag(&mut self) {
        sort_elements(&mut self.elements);
    }
}

fn sort_elements(elements: &mut [Element]) {
    elements.sort_by_key(|e| e.tag);
    for element in elements {
        if let Value::Sequence { items, .. } = &mut element.value {
            for item in items {
                sort_elements(&mut item.elements);
            }
        }
    }
}

/// The VRs whose explicit header has two reserved bytes and a 32-bit length
/// (PS3.5 Table 7.1-1).
const LONG_HEADER: [&str; 13] = [
    "OB", "OD", "OF", "OL", "OV", "OW", "SQ", "SV", "UC", "UN", "UR", "UT", "UV",
];

const ITEM: u32 = 0xFFFE_E000;
const ITEM_DELIMITER: u32 = 0xFFFE_E00D;
const SEQUENCE_DELIMITER: u32 = 0xFFFE_E0DD;
const UNDEFINED: u32 = 0xFFFF_FFFF;

/// A byte buffer written in one byte order.
struct Out {
    buf: Vec<u8>,
    big_endian: bool,
}

impl Out {
    fn new(big_endian: bool) -> Self {
        Out {
            buf: Vec::new(),
            big_endian,
        }
    }

    fn u16(&mut self, v: u16) {
        if self.big_endian {
            self.buf.extend(v.to_be_bytes());
        } else {
            self.buf.extend(v.to_le_bytes());
        }
    }

    fn u32(&mut self, v: u32) {
        if self.big_endian {
            self.buf.extend(v.to_be_bytes());
        } else {
            self.buf.extend(v.to_le_bytes());
        }
    }

    fn tag(&mut self, tag: u32) {
        self.u16((tag >> 16) as u16);
        self.u16(tag as u16);
    }

    /// An item or delimitation item header: tag and 32-bit length, no VR.
    fn item_header(&mut self, tag: u32, length: u32) {
        self.tag(tag);
        self.u32(length);
    }
}

fn length_u32(len: usize) -> u32 {
    u32::try_from(len).expect("a corpus value shorter than 4 GiB")
}

/// The bytes of `value`, padded to even length, and whether it has an
/// undefined length.
fn value_bytes(vr: &str, value: &Value, encoding: &Encoding) -> (Vec<u8>, bool) {
    let mut out = Out::new(encoding.big_endian);
    let undefined = match value {
        Value::Text(text) => {
            out.buf.extend(text.as_bytes());
            if out.buf.len() % 2 == 1 {
                out.buf.push(if vr == "UI" { 0 } else { b' ' });
            }
            false
        }
        Value::U16(values) | Value::Words(values) => {
            values.iter().for_each(|&v| out.u16(v));
            false
        }
        Value::U32(values) => {
            values.iter().for_each(|&v| out.u32(v));
            false
        }
        Value::Tags(tags) => {
            tags.iter().for_each(|&t| out.tag(t));
            false
        }
        Value::Bytes(bytes) => {
            out.buf.extend(bytes);
            if out.buf.len() % 2 == 1 {
                out.buf.push(0);
            }
            false
        }
        Value::Sequence { items, length } => {
            for item in items {
                let mut contents = Vec::new();
                for element in &item.elements {
                    encode_element(element, encoding, &mut contents);
                }
                match item.length {
                    LengthForm::Defined => {
                        out.item_header(ITEM, length_u32(contents.len()));
                        out.buf.extend(contents);
                    }
                    LengthForm::Undefined => {
                        out.item_header(ITEM, UNDEFINED);
                        out.buf.extend(contents);
                        out.item_header(ITEM_DELIMITER, 0);
                    }
                }
            }
            if *length == LengthForm::Undefined {
                out.item_header(SEQUENCE_DELIMITER, 0);
            }
            *length == LengthForm::Undefined
        }
        Value::Encapsulated {
            offset_table,
            fragments,
        } => {
            out.item_header(ITEM, length_u32(offset_table.len() * 4));
            offset_table.iter().for_each(|&v| out.u32(v));
            for fragment in fragments {
                assert!(fragment.len() % 2 == 0, "a fragment of odd length");
                out.item_header(ITEM, length_u32(fragment.len()));
                out.buf.extend(fragment);
            }
            out.item_header(SEQUENCE_DELIMITER, 0);
            true
        }
    };
    (out.buf, undefined)
}

/// Appends `element`, header and value, to `buf` in `encoding`.
fn encode_element(element: &Element, encoding: &Encoding, buf: &mut Vec<u8>) {
    let (value, undefined) = value_bytes(element.vr, &element.value, encoding);
    let length = if undefined {
        UNDEFINED
    } else {
        length_u32(value.len())
    };
    let mut out = Out::new(encoding.big_endian);
    out.tag(element.tag);
    if encoding.explicit_vr {
        out.buf.extend(element.vr.as_bytes());
        if LONG_HEADER.contains(&element.vr) {
            out.buf.extend([0, 0]);
            out.u32(length);
        } else {
            out.u16(u16::try_from(length).expect("a value that fits a 16-bit length"));
        }
    } else {
        out.u32(length);
    }
    buf.extend(out.buf);
    buf.extend(value);
}

/// The encoded body of `object`: its elements in `encoding`, not deflated.
pub fn encode_body(object: &Object, encoding: &Encoding) -> Vec<u8> {
    let mut body = Vec::new();
    for element in &object.elements {
        encode_element(element, encoding, &mut body);
    }
    body
}

/// The File Meta Information group, (0002,0000) included, in Explicit VR
/// Little Endian, for a file of `class_uid` and `instance_uid`.
fn meta_group(encoding: &Encoding, class_uid: &str, instance_uid: &str) -> Vec<u8> {
    let elements = [
        Element {
            tag: 0x0002_0001,
            vr: "OB",
            value: Value::Bytes(vec![0x00, 0x01]),
        },
        Element::text(0x0002_0002, "UI", class_uid),
        Element::text(0x0002_0003, "UI", instance_uid),
        Element::text(0x0002_0010, "UI", encoding.transfer_syntax),
        Element::text(0x0002_0012, "UI", IMPLEMENTATION_CLASS_UID),
        Element::text(0x0002_0013, "SH", IMPLEMENTATION_VERSION_NAME),
    ];
    let mut rest = Vec::new();
    for element in &elements {
        encode_element(element, &EXPLICIT_LE, &mut rest);
    }
    let mut meta = Vec::new();
    let group_length = Element {
        tag: 0x0002_0000,
        vr: "UL",
        value: Value::U32(vec![length_u32(rest.len())]),
    };
    encode_element(&group_length, &EXPLICIT_LE, &mut meta);
    meta.extend(rest);
    meta
}

/// `object` as a Part 10 file in `encoding`: a zero preamble, `DICM`, the
/// File Meta Information and the body, deflated when `encoding` says so.
/// The meta group's Media Storage SOP Class and Instance UIDs are the
/// body's SOP Class UID (0008,0016) and SOP Instance UID (0008,0018).
pub fn encode(object: &Object, encoding: &Encoding) -> Vec<u8> {
    let uid = |tag| object.text(tag).unwrap_or_default();
    encode_with_media(object, encoding, uid(0x0008_0016), uid(0x0008_0018))
}

/// [`encode`] with the meta group's Media Storage SOP Class UID
/// (0002,0002) and Instance UID (0002,0003) given, for a file whose body
/// has no SOP Common attributes, such as a DICOMDIR.
pub(crate) fn encode_with_media(
    object: &Object,
    encoding: &Encoding,
    class_uid: &str,
    instance_uid: &str,
) -> Vec<u8> {
    let mut file = vec![0; 128];
    file.extend(b"DICM");
    file.extend(meta_group(encoding, class_uid, instance_uid));
    let body = encode_body(object, encoding);
    if encoding.deflated {
        file.extend(miniz_oxide::deflate::compress_to_vec(&body, 6));
    } else {
        file.extend(body);
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(element: Element, encoding: &Encoding) -> Vec<u8> {
        encode_body(
            &Object {
                elements: vec![element],
            },
            encoding,
        )
    }

    #[test]
    fn text_is_padded_with_a_space_and_uids_with_a_nul() {
        assert_eq!(
            one(Element::text(0x0008_0060, "CS", "CT "), &EXPLICIT_LE),
            [&[0x08, 0, 0x60, 0][..], b"CS", &[4, 0], b"CT  "].concat()
        );
        assert_eq!(
            one(Element::text(0x0020_000D, "UI", "1.2.3"), &EXPLICIT_LE),
            [&[0x20, 0, 0x0D, 0][..], b"UI", &[6, 0], b"1.2.3\0"].concat()
        );
        assert_eq!(
            one(Element::text(0x0010_0010, "PN", ""), &EXPLICIT_LE),
            [&[0x10, 0, 0x10, 0][..], b"PN", &[0, 0]].concat()
        );
    }

    #[test]
    fn explicit_headers_take_the_16_or_32_bit_form_by_vr() {
        let short = one(Element::text(0x0010_0020, "LO", "AB"), &EXPLICIT_LE);
        assert_eq!(
            short,
            [&[0x10, 0, 0x20, 0][..], b"LO", &[2, 0], b"AB"].concat()
        );
        let long = one(
            Element {
                tag: 0xFFFC_FFFC,
                vr: "OB",
                value: Value::Bytes(vec![0; 3]),
            },
            &EXPLICIT_LE,
        );
        assert_eq!(
            long,
            [
                &[0xFC, 0xFF, 0xFC, 0xFF][..],
                b"OB",
                &[0, 0, 4, 0, 0, 0],
                &[0; 4]
            ]
            .concat()
        );
        let implicit = one(Element::text(0x0010_0020, "LO", "AB"), &IMPLICIT_LE);
        assert_eq!(
            implicit,
            [&[0x10, 0, 0x20, 0, 2, 0, 0, 0][..], b"AB"].concat()
        );
    }

    #[test]
    fn big_endian_writes_tags_lengths_and_numbers_big_endian() {
        let us = Element {
            tag: 0x0028_0010,
            vr: "US",
            value: Value::U16(vec![0x0102]),
        };
        assert_eq!(
            one(us, &EXPLICIT_BE),
            [&[0, 0x28, 0, 0x10][..], b"US", &[0, 2, 0x01, 0x02]].concat()
        );
        let at = Element {
            tag: 0x0028_0009,
            vr: "AT",
            value: Value::Tags(vec![0x0054_0010]),
        };
        assert_eq!(
            one(at.clone(), &EXPLICIT_BE),
            [&[0, 0x28, 0, 0x09][..], b"AT", &[0, 4, 0, 0x54, 0, 0x10]].concat()
        );
        assert_eq!(
            one(at, &EXPLICIT_LE),
            [&[0x28, 0, 0x09, 0][..], b"AT", &[4, 0, 0x54, 0, 0x10, 0]].concat()
        );
    }

    #[test]
    fn undefined_lengths_end_with_their_delimiters() {
        let sequence = Element {
            tag: 0x0008_1032,
            vr: "SQ",
            value: Value::Sequence {
                items: vec![Item {
                    elements: vec![Element::text(0x0008_0104, "LO", "AB")],
                    length: LengthForm::Undefined,
                }],
                length: LengthForm::Undefined,
            },
        };
        let expected = [
            &[0x08, 0, 0x32, 0x10][..],
            b"SQ",
            &[0, 0, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0xFE, 0xFF, 0x00, 0xE0, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x08, 0, 0x04, 0x01],
            b"LO",
            &[2, 0],
            b"AB",
            &[0xFE, 0xFF, 0x0D, 0xE0, 0, 0, 0, 0],
            &[0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0],
        ]
        .concat();
        assert_eq!(one(sequence, &EXPLICIT_LE), expected);
    }

    #[test]
    fn defined_lengths_are_computed_bottom_up() {
        let sequence = Element {
            tag: 0x0008_1032,
            vr: "SQ",
            value: Value::Sequence {
                items: vec![Item {
                    elements: vec![Element::text(0x0008_0104, "LO", "AB")],
                    length: LengthForm::Defined,
                }],
                length: LengthForm::Defined,
            },
        };
        let bytes = one(sequence, &IMPLICIT_LE);
        // Sequence length: item header (8) + element (8 + 2).
        assert_eq!(&bytes[4..8], &18u32.to_le_bytes());
        assert_eq!(&bytes[8..16], &[0xFE, 0xFF, 0x00, 0xE0, 10, 0, 0, 0]);
        assert_eq!(bytes.len(), 8 + 18);
    }

    #[test]
    fn encapsulated_data_has_its_offset_table_fragments_and_delimiter() {
        let pixels = Element {
            tag: 0x7FE0_0010,
            vr: "OB",
            value: Value::Encapsulated {
                offset_table: vec![0, 10],
                fragments: vec![vec![1, 2], vec![3, 4]],
            },
        };
        let bytes = one(pixels, &RLE_LOSSLESS);
        let expected = [
            &[0xE0, 0x7F, 0x10, 0x00][..],
            b"OB",
            &[0, 0, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0xFE, 0xFF, 0x00, 0xE0, 8, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0],
            &[0xFE, 0xFF, 0x00, 0xE0, 2, 0, 0, 0, 1, 2],
            &[0xFE, 0xFF, 0x00, 0xE0, 2, 0, 0, 0, 3, 4],
            &[0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0],
        ]
        .concat();
        assert_eq!(bytes, expected);
    }

    #[test]
    fn a_file_has_a_preamble_and_an_explicit_little_endian_meta_group() {
        let object = Object {
            elements: vec![
                Element::text(0x0008_0016, "UI", "1.2.840.10008.5.1.4.1.1.2"),
                Element::text(0x0008_0018, "UI", "2.25.12"),
            ],
        };
        let file = encode(&object, &EXPLICIT_BE);
        assert_eq!(&file[..128], &[0; 128]);
        assert_eq!(&file[128..132], b"DICM");
        assert_eq!(&file[132..140], &[0x02, 0, 0, 0, b'U', b'L', 4, 0]);
        let group_length = u32::from_le_bytes(file[140..144].try_into().unwrap()) as usize;
        let body = &file[144 + group_length..];
        assert_eq!(body, encode_body(&object, &EXPLICIT_BE));
        let meta = &file[144..144 + group_length];
        let contains = |needle: &[u8]| meta.windows(needle.len()).any(|w| w == needle);
        assert!(contains(b"1.2.840.10008.1.2.2\0"));
        assert!(contains(b"2.25.12\0"));
        assert!(contains(IMPLEMENTATION_VERSION_NAME.as_bytes()));
    }

    #[test]
    fn a_deflated_body_inflates_to_the_plain_body() {
        let object = Object {
            elements: vec![Element::text(0x0010_0010, "PN", "SYNTHETIC^CORPUS")],
        };
        let deflated = encode(&object, &DEFLATED_LE);
        let body = encode_body(&object, &EXPLICIT_LE);
        let group_length = u32::from_le_bytes(deflated[140..144].try_into().unwrap()) as usize;
        let inflated = miniz_oxide::inflate::decompress_to_vec(&deflated[144 + group_length..])
            .expect("a raw deflate stream");
        assert_eq!(inflated, body);
    }

    #[test]
    fn sorting_orders_every_data_set_by_tag() {
        let mut object = Object {
            elements: vec![
                Element::text(0x0010_0020, "LO", "B"),
                Element {
                    tag: 0x0008_1032,
                    vr: "SQ",
                    value: Value::Sequence {
                        items: vec![Item {
                            elements: vec![
                                Element::text(0x0008_0104, "LO", "B"),
                                Element::text(0x0008_0100, "SH", "A"),
                            ],
                            length: LengthForm::Defined,
                        }],
                        length: LengthForm::Defined,
                    },
                },
            ],
        };
        object.sort_by_tag();
        assert_eq!(object.elements[0].tag, 0x0008_1032);
        let Value::Sequence { items, .. } = &object.elements[0].value else {
            unreachable!()
        };
        assert_eq!(items[0].elements[0].tag, 0x0008_0100);
    }
}
