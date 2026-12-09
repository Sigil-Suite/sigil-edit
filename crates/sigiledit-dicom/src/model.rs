// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The parsed form of a Part 10 file.
//!
//! The model keeps everything a byte-faithful writer needs: each element's
//! header form and length encoding as written, values as raw bytes with
//! their padding, delimiter length fields, and element order, repeated tags
//! included. Nothing is decoded or normalized.

use std::fmt;

use crate::TransferSyntax;

/// A value representation, as the two bytes written in an explicit-VR header
/// or as looked up in the data dictionary for an implicit-VR element.
///
/// The bytes may be anything in a malformed file; they are kept as found.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Vr(pub [u8; 2]);

/// Every VR PS3.5 Table 6.2-1 defines.
const KNOWN: [&[u8; 2]; 34] = [
    b"AE", b"AS", b"AT", b"CS", b"DA", b"DS", b"DT", b"FD", b"FL", b"IS", b"LO", b"LT", b"OB",
    b"OD", b"OF", b"OL", b"OV", b"OW", b"PN", b"SH", b"SL", b"SQ", b"SS", b"ST", b"SV", b"TM",
    b"UC", b"UI", b"UL", b"UN", b"UR", b"US", b"UT", b"UV",
];

/// The VRs whose explicit header has two reserved bytes and a 32-bit length
/// (PS3.5 Table 7.1-1).
const LONG_HEADER: [&[u8; 2]; 13] = [
    b"OB", b"OD", b"OF", b"OL", b"OV", b"OW", b"SQ", b"SV", b"UC", b"UN", b"UR", b"UT", b"UV",
];

impl Vr {
    /// Unknown.
    pub const UN: Vr = Vr(*b"UN");
    /// Sequence of Items.
    pub const SQ: Vr = Vr(*b"SQ");
    /// Other Byte.
    pub const OB: Vr = Vr(*b"OB");
    /// Other Word.
    pub const OW: Vr = Vr(*b"OW");
    /// Unsigned Long.
    pub const UL: Vr = Vr(*b"UL");
    /// Long String.
    pub const LO: Vr = Vr(*b"LO");

    /// The VR as text, such as `"CS"`, when both bytes are upper-case ASCII
    /// letters.
    pub fn as_str(&self) -> Option<&str> {
        if self.0.iter().all(u8::is_ascii_uppercase) {
            std::str::from_utf8(&self.0).ok()
        } else {
            None
        }
    }

    /// Whether this is one of the VRs PS3.5 defines.
    pub fn is_known(&self) -> bool {
        KNOWN.contains(&&self.0)
    }

    /// Whether an explicit-VR header for this VR has two reserved bytes and a
    /// 32-bit length. A VR this crate does not know has the 16-bit form.
    pub fn is_long_header(&self) -> bool {
        LONG_HEADER.contains(&&self.0)
    }
}

impl fmt::Debug for Vr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_str() {
            Some(text) => write!(f, "Vr({text})"),
            None => write!(f, "Vr({:02X} {:02X})", self.0[0], self.0[1]),
        }
    }
}

/// How an element's header was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeaderForm {
    /// Tag and 32-bit length, with no VR. Item and delimitation tags met
    /// where an element was expected have this form in any transfer syntax.
    Implicit,
    /// Tag, VR and 16-bit length.
    Explicit16,
    /// Tag, VR, two reserved bytes and a 32-bit length.
    Explicit32 {
        /// The reserved bytes as written, which should be zero but are kept
        /// when they are not.
        reserved: [u8; 2],
    },
}

/// A length field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Length {
    /// A byte count.
    Defined(u32),
    /// 0xFFFFFFFF: the value ends at a delimitation item.
    Undefined,
}

impl Length {
    /// The length field's value: 0xFFFFFFFF when undefined.
    pub fn raw(&self) -> u32 {
        match self {
            Length::Defined(n) => *n,
            Length::Undefined => UNDEFINED,
        }
    }
}

/// The raw value of an undefined length field.
pub(crate) const UNDEFINED: u32 = 0xFFFF_FFFF;

/// One data element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    /// The tag, group in the high 16 bits.
    pub tag: u32,
    /// The VR written in the header, or for an implicit-VR element the one
    /// looked up in the dictionary.
    pub vr: Vr,
    /// How the header was written.
    pub form: HeaderForm,
    /// The length field as written.
    pub length: Length,
    /// The value.
    pub value: Value,
    /// For a private element (gggg,xx00–xxFF) in an odd group, the value of
    /// its Private Creator (gggg,00xx) in the same data set, without its
    /// trailing padding. `None` when the data set has no such reservation,
    /// and for every other element.
    pub private_creator: Option<String>,
    /// Where the element's header starts in the parsed stream: in the file,
    /// or for a deflated file, in its inflated body. Offsets describe the
    /// source as it was parsed; [`DicomFile::set_value`] does not update
    /// them.
    pub offset: u64,
}

/// An element's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// The value's bytes as found, padding included. For an undefined-length
    /// element kept raw (a private sequence, or a sequence nested too deep)
    /// these are all the bytes after the header up to and including the
    /// sequence delimitation item.
    Bytes(Vec<u8>),
    /// A parsed sequence.
    Sequence(Sequence),
    /// Encapsulated (compressed) data: fragments up to a sequence delimiter.
    Encapsulated {
        /// The fragments; the first is the Basic Offset Table.
        fragments: Vec<Fragment>,
        /// The length field of the sequence delimitation item, as written.
        delimiter_length: u32,
    },
    /// Not read: Pixel Data in a file loaded header-first. Its place is in
    /// [`DicomFile::pixel_data`].
    NotLoaded,
}

/// The items of a sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence {
    /// The items, in order.
    pub items: Vec<Item>,
    /// The length field of the sequence delimitation item (FFFE,E0DD) as
    /// written; `None` when the sequence has a defined length.
    pub delimiter_length: Option<u32>,
}

/// One item of a sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The item's length field.
    pub length: Length,
    /// The item's elements.
    pub data_set: DataSet,
    /// The length field of the item delimitation item (FFFE,E00D) as
    /// written; `None` when the item has a defined length.
    pub delimiter_length: Option<u32>,
}

/// One item of encapsulated data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fragment {
    /// The item's length field.
    pub length: u32,
    /// The item's bytes.
    pub bytes: Vec<u8>,
}

/// An ordered list of elements, as found. Repeated tags are kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataSet {
    /// The elements, in the order they were written.
    pub elements: Vec<Element>,
}

impl DataSet {
    /// The first element with `tag`.
    pub fn get(&self, tag: u32) -> Option<&Element> {
        self.elements.iter().find(|e| e.tag == tag)
    }
}

/// How much of a file to parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoadMode {
    /// Every element, Pixel Data and everything after it included.
    Full,
    /// Stop at the top-level Pixel Data element without reading its value
    /// (requirement 2.3). Elements after it are not in the model.
    HeaderFirst,
}

/// Where a file's top-level Pixel Data is, so that it can be summarized
/// without being read, and read later with [`crate::read_pixel_data`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelDataInfo {
    /// The tag: (7FE0,0010) Pixel Data, (7FE0,0008) Float Pixel Data or
    /// (7FE0,0009) Double Float Pixel Data.
    pub tag: u32,
    /// Where the value starts in the source, just after the element's
    /// header. `None` for a deflated file, whose value has no place in the
    /// source.
    pub offset: Option<u64>,
    /// The length field.
    pub length: Length,
    /// Whether the value is encapsulated (undefined length).
    pub encapsulated: bool,
    /// For encapsulated data, the number of bytes from `offset` through the
    /// sequence delimitation item, inclusive, found by scanning the item
    /// headers.
    pub scanned_length: Option<u64>,
}

/// A parsed Part 10 file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DicomFile {
    /// The 128-byte preamble, as found.
    pub preamble: [u8; 128],
    /// The File Meta Information group (0002), always Explicit VR Little
    /// Endian.
    pub meta: DataSet,
    /// The transfer syntax from (0002,0010), as parsed at load: the body's
    /// encoding. An edit of (0002,0010) does not change it.
    pub transfer_syntax: TransferSyntax,
    /// The body. Loaded header-first, it ends at Pixel Data, whose value is
    /// [`Value::NotLoaded`].
    pub body: DataSet,
    /// Where the top-level Pixel Data is, when the body has one.
    pub pixel_data: Option<PixelDataInfo>,
    /// The length of the source in bytes when it was parsed.
    pub source_len: u64,
    /// For a deflated file, the source bytes after the meta group, kept as
    /// found so that an unedited file can be written back identical.
    pub deflated_body: Option<Vec<u8>>,
    /// How the file was loaded.
    pub mode: LoadMode,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_long_header_vrs_are_those_of_ps3_5_table_7_1_1() {
        for vr in [
            "OB", "OD", "OF", "OL", "OV", "OW", "SQ", "SV", "UC", "UN", "UR", "UT", "UV",
        ] {
            let bytes: [u8; 2] = vr.as_bytes().try_into().unwrap();
            assert!(Vr(bytes).is_long_header(), "{vr}");
            assert!(Vr(bytes).is_known(), "{vr}");
        }
        for vr in ["CS", "US", "UL", "LO", "UI", "AT", "XX"] {
            let bytes: [u8; 2] = vr.as_bytes().try_into().unwrap();
            assert!(!Vr(bytes).is_long_header(), "{vr}");
        }
        assert!(!Vr(*b"XX").is_known());
    }

    #[test]
    fn a_vr_reads_as_text_only_when_it_is_letters() {
        assert_eq!(Vr(*b"CS").as_str(), Some("CS"));
        assert_eq!(Vr([0x00, 0xFF]).as_str(), None);
        assert_eq!(format!("{:?}", Vr([0x00, 0xFF])), "Vr(00 FF)");
        assert_eq!(format!("{:?}", Vr::SQ), "Vr(SQ)");
    }

    #[test]
    fn get_finds_the_first_element_with_a_tag() {
        let element = |tag, byte| Element {
            tag,
            vr: Vr::OB,
            form: HeaderForm::Implicit,
            length: Length::Defined(1),
            value: Value::Bytes(vec![byte]),
            private_creator: None,
            offset: 0,
        };
        let data_set = DataSet {
            elements: vec![element(1, 1), element(2, 2), element(2, 3)],
        };
        assert_eq!(data_set.get(2).unwrap().value, Value::Bytes(vec![2]));
        assert!(data_set.get(3).is_none());
    }

    #[test]
    fn an_undefined_length_is_all_ones() {
        assert_eq!(Length::Undefined.raw(), 0xFFFF_FFFF);
        assert_eq!(Length::Defined(6).raw(), 6);
    }
}
