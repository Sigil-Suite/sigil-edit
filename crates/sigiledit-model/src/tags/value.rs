// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An element's Value and Length as the tag tree shows them (requirements
//! 3.1 and 3.5). [`value_text`] is the one place this text is made, so the
//! tag tree, its filter, Find in all files and the diff all agree.
//!
//! | Value | Value cell | Kind |
//! | --- | --- | --- |
//! | Text VRs | Decoded in the file's Specific Character Set, padding trimmed, `\` between values, at most [`TEXT_CAP_CHARS`] characters then `…` | Plain |
//! | Binary VRs, more than [`BINARY_SUMMARY_BYTES`] bytes | `OB · 200 bytes` | Summary |
//! | Numeric VRs, up to [`BINARY_SUMMARY_BYTES`] bytes | The numbers in the file's byte order, `\` between; AT as `(gggg,eeee)` | Plain |
//! | Other binary VRs, up to [`BINARY_SUMMARY_BYTES`] bytes | Hex bytes, `00\01` | Plain |
//! | A zero-length value, or a sequence with no items | *(empty)* | Empty |
//! | A sequence | `1 item`, `N items` | Plain |
//! | Top-level Pixel Data | Its length and frame count, never its bytes, and never read from disk | Summary |
//! | Encapsulated data read whole | `Encapsulated · N fragments · F frames` | Summary |
//! | Nothing to show | `—` | Dash |
//!
//! The Length cell is the length field with thousands grouped, or `undef.`
//! for an undefined length.

use sigiledit_dicom::{ByteOrder, DicomFile, Element, Length, PixelDataInfo, Value};
use sigiledit_standard::SpecificCharacterSet;

use crate::text::{charset_of, group_thousands, string};

use super::path::Part;

/// A binary value longer than this many bytes is summarized as its VR and
/// byte count, never shown inline.
pub const BINARY_SUMMARY_BYTES: usize = 64;

/// A text value is cut after this many characters, and `…` added.
pub const TEXT_CAP_CHARS: usize = 256;

/// The VRs whose values are text.
const TEXT_VRS: [&str; 17] = [
    "AE", "AS", "CS", "DA", "DS", "DT", "IS", "LO", "LT", "PN", "SH", "ST", "TM", "UC", "UI", "UR",
    "UT",
];

/// The text VRs that hold one value, backslashes and all.
const SINGLE_VALUE_VRS: [&str; 4] = ["LT", "ST", "UT", "UR"];

/// (0028,0008) Number of Frames.
const NUMBER_OF_FRAMES: u32 = 0x0028_0008;

/// The dash a cell with nothing to show reads.
pub const DASH: &str = "—";

/// The text of a present element with no value.
pub const EMPTY: &str = "(empty)";

/// How a Value cell is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueKind {
    /// The value itself.
    Plain,
    /// *(empty)*: a present element with no value, drawn muted and italic.
    Empty,
    /// A summary in place of a large value.
    Summary,
    /// *—*: nothing to show, drawn muted and italic.
    Dash,
}

/// An element's Value and Length cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueText {
    /// The Value cell.
    pub value: String,
    /// How the Value cell is drawn.
    pub kind: ValueKind,
    /// The Length cell.
    pub length: String,
    /// For a sequence, how many items it has.
    pub items: Option<usize>,
}

/// What [`value_text`] needs of the file an element is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueContext {
    /// The file's Specific Character Set.
    pub charset: SpecificCharacterSet,
    /// The byte order of binary values.
    pub order: ByteOrder,
    /// Where the file's top-level Pixel Data is, for its summary.
    pub pixel_data: Option<PixelDataInfo>,
    /// Number of Frames (0028,0008), 1 when absent or not a number.
    pub frames: usize,
}

impl ValueContext {
    /// The context of `file`'s body.
    pub fn of(file: &DicomFile) -> Self {
        let charset = charset_of(file);
        let frames = string(&file.body, NUMBER_OF_FRAMES, &charset)
            .and_then(|text| text.trim().parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(1);
        ValueContext {
            charset,
            order: file.transfer_syntax.byte_order,
            pixel_data: file.pixel_data.clone(),
            frames,
        }
    }

    /// The context of the File Meta Information, which is always little
    /// endian in the default repertoire.
    pub fn meta() -> Self {
        ValueContext {
            charset: SpecificCharacterSet::default(),
            order: ByteOrder::Little,
            pixel_data: None,
            frames: 1,
        }
    }
}

/// The contexts of one file's values: the File Meta Information, the
/// body's top level, and the data sets nested in the body's sequences,
/// which have no Pixel Data of the file's and one frame. The tag tree and
/// the diff pick an element's context from these, so both read it alike.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValueContexts {
    meta: ValueContext,
    body: ValueContext,
    nested: ValueContext,
}

impl ValueContexts {
    /// The contexts of `file`.
    pub(crate) fn of(file: &DicomFile) -> Self {
        let body = ValueContext::of(file);
        let nested = ValueContext {
            pixel_data: None,
            frames: 1,
            ..body.clone()
        };
        ValueContexts {
            meta: ValueContext::meta(),
            body,
            nested,
        }
    }

    /// The context of an element of `part`: at its top level, or `nested`
    /// in an item. The meta group has one context at every depth.
    pub(crate) fn get(&self, part: Part, nested: bool) -> &ValueContext {
        match (part, nested) {
            (Part::Meta, _) => &self.meta,
            (Part::Body, false) => &self.body,
            (Part::Body, true) => &self.nested,
        }
    }
}

/// The Length cell for `length`.
pub fn length_text(length: Length) -> String {
    match length {
        Length::Defined(n) => group_thousands(n as usize),
        Length::Undefined => "undef.".to_owned(),
    }
}

/// `n` and `one` or `many` after it: `1 item`, `2 items`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", group_thousands(n), if n == 1 { one } else { many })
}

/// The Value and Length cells of `element`, read as `vr`: its own VR, or
/// the one a private dictionary gives an implicit or UN private element.
pub fn value_text(element: &Element, vr: &str, cx: &ValueContext) -> ValueText {
    let length = length_text(element.length);
    let plain = |value: String, kind: ValueKind| ValueText {
        value,
        kind,
        length: length.clone(),
        items: None,
    };
    match &element.value {
        Value::Sequence(sequence) => {
            let n = sequence.items.len();
            ValueText {
                items: Some(n),
                ..if n == 0 {
                    plain(EMPTY.to_owned(), ValueKind::Empty)
                } else {
                    plain(count(n, "item", "items"), ValueKind::Plain)
                }
            }
        }
        Value::NotLoaded => match &cx.pixel_data {
            Some(info) if info.tag == element.tag => {
                plain(pixel_summary(info, cx.frames), ValueKind::Summary)
            }
            _ => plain(DASH.to_owned(), ValueKind::Dash),
        },
        Value::Encapsulated { fragments, .. } => plain(
            format!(
                "Encapsulated · {} · {}",
                count(fragments.len(), "fragment", "fragments"),
                count(cx.frames, "frame", "frames")
            ),
            ValueKind::Summary,
        ),
        Value::Bytes(bytes) if bytes.is_empty() => plain(EMPTY.to_owned(), ValueKind::Empty),
        Value::Bytes(bytes) if is_pixel_tag(element.tag) => plain(
            format!(
                "{} · {}",
                count(bytes.len(), "byte", "bytes"),
                count(cx.frames, "frame", "frames")
            ),
            ValueKind::Summary,
        ),
        Value::Bytes(bytes) if TEXT_VRS.contains(&vr) => {
            let text = decode_text(vr, bytes, &cx.charset);
            if text.is_empty() {
                plain(EMPTY.to_owned(), ValueKind::Empty)
            } else {
                plain(text, ValueKind::Plain)
            }
        }
        Value::Bytes(bytes) if bytes.len() > BINARY_SUMMARY_BYTES => plain(
            format!("{vr} · {}", count(bytes.len(), "byte", "bytes")),
            ValueKind::Summary,
        ),
        Value::Bytes(bytes) => plain(binary(vr, bytes, cx.order), ValueKind::Plain),
    }
}

/// (7FE0,0010) Pixel Data, (7FE0,0008) Float Pixel Data or (7FE0,0009)
/// Double Float Pixel Data.
pub(crate) fn is_pixel_tag(tag: u32) -> bool {
    matches!(tag, 0x7FE0_0010 | 0x7FE0_0008 | 0x7FE0_0009)
}

/// The summary of Pixel Data not read: its byte count when known, and its
/// frame count.
fn pixel_summary(info: &PixelDataInfo, frames: usize) -> String {
    let frames = count(frames, "frame", "frames");
    let bytes = match (info.length, info.scanned_length) {
        (Length::Defined(n), _) => Some(n as usize),
        (Length::Undefined, Some(n)) => Some(n as usize),
        (Length::Undefined, None) => None,
    };
    let bytes = bytes.map(|n| count(n, "byte", "bytes"));
    match (info.encapsulated, bytes) {
        (true, Some(bytes)) => format!("Encapsulated · {bytes} · {frames}"),
        (true, None) => format!("Encapsulated · {frames}"),
        (false, Some(bytes)) => format!("{bytes} · {frames}"),
        (false, None) => frames,
    }
}

/// A text value decoded in `charset` (lossy UTF-8 when it does not
/// decode), each value's padding trimmed, and cut at [`TEXT_CAP_CHARS`].
fn decode_text(vr: &str, bytes: &[u8], charset: &SpecificCharacterSet) -> String {
    let text = full_text(vr, bytes, charset);
    if text.chars().count() > TEXT_CAP_CHARS {
        let mut cut: String = text.chars().take(TEXT_CAP_CHARS).collect();
        cut.push('…');
        cut
    } else {
        text
    }
}

/// The whole text of `element`, read as `vr`, when [`value_text`] shows it
/// as decoded text: the same text, not cut at [`TEXT_CAP_CHARS`]. `None`
/// for any other value (sequences, binary values, summaries, an empty
/// value), whose Value cell is not cut.
pub fn full_value_text(element: &Element, vr: &str, cx: &ValueContext) -> Option<String> {
    match &element.value {
        Value::Bytes(bytes)
            if !bytes.is_empty() && !is_pixel_tag(element.tag) && TEXT_VRS.contains(&vr) =>
        {
            Some(full_text(vr, bytes, &cx.charset))
        }
        _ => None,
    }
}

/// Whether `vr` is one of the text VRs, whose values [`value_text`]
/// decodes.
pub(crate) fn is_text_vr(vr: &str) -> bool {
    TEXT_VRS.contains(&vr)
}

/// A text value decoded in `charset` (lossy UTF-8 when it does not
/// decode), each value's padding trimmed, and not cut.
pub(crate) fn full_text(vr: &str, bytes: &[u8], charset: &SpecificCharacterSet) -> String {
    let text = charset
        .decode(vr, bytes)
        .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned());
    let pad = |c: char| c == '\0' || c == ' ';
    if SINGLE_VALUE_VRS.contains(&vr) {
        text.trim_end_matches(pad).to_owned()
    } else {
        text.split('\\')
            .map(|value| value.trim_matches(pad))
            .collect::<Vec<_>>()
            .join("\\")
    }
}

/// A small binary value: numbers for the numeric VRs, in `order`, and hex
/// bytes for the others. A value whose length is not a whole number of
/// values is shown as hex bytes.
fn binary(vr: &str, bytes: &[u8], order: ByteOrder) -> String {
    numbers(vr, bytes, order).unwrap_or_else(|| {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join("\\")
    })
}

/// The size in bytes of one value of the numeric `vr`, or 0 for any other.
fn number_size(vr: &str) -> usize {
    match vr {
        "US" | "SS" => 2,
        "UL" | "SL" | "FL" | "AT" => 4,
        "FD" | "SV" | "UV" => 8,
        _ => 0,
    }
}

/// Whether [`numbers`] gives a text for `bytes` read as `vr`, without
/// building it.
pub(crate) fn has_numbers(vr: &str, bytes: &[u8]) -> bool {
    let size = number_size(vr);
    size != 0 && bytes.len().is_multiple_of(size)
}

/// Every value of the numeric `vr` in `bytes`, in `order`, `\` between,
/// however many there are; AT as `(gggg,eeee)`. `None` for another VR, or
/// a length that is not a whole number of values.
pub(crate) fn numbers(vr: &str, bytes: &[u8], order: ByteOrder) -> Option<String> {
    let size = number_size(vr);
    if size == 0 || !bytes.len().is_multiple_of(size) {
        return None;
    }
    Some(
        bytes
            .chunks_exact(size)
            .map(|chunk| number(vr, chunk, order))
            .collect::<Vec<_>>()
            .join("\\"),
    )
}

/// One value of the numeric `vr` from `chunk`, which has its size.
fn number(vr: &str, chunk: &[u8], order: ByteOrder) -> String {
    let u16_at = |at: usize| {
        let pair = [chunk[at], chunk[at + 1]];
        match order {
            ByteOrder::Little => u16::from_le_bytes(pair),
            ByteOrder::Big => u16::from_be_bytes(pair),
        }
    };
    macro_rules! read {
        ($ty:ty) => {{
            let array = chunk.try_into().expect("a chunk of the value's size");
            match order {
                ByteOrder::Little => <$ty>::from_le_bytes(array),
                ByteOrder::Big => <$ty>::from_be_bytes(array),
            }
        }};
    }
    match vr {
        "US" => read!(u16).to_string(),
        "SS" => read!(i16).to_string(),
        "UL" => read!(u32).to_string(),
        "SL" => read!(i32).to_string(),
        "FL" => read!(f32).to_string(),
        "FD" => read!(f64).to_string(),
        "SV" => read!(i64).to_string(),
        "UV" => read!(u64).to_string(),
        // AT: the group, then the element, each in the file's byte order.
        _ => format!("({:04X},{:04X})", u16_at(0), u16_at(2)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::{file, sq, text};
    use sigiledit_dicom::{Fragment, HeaderForm, Vr};

    fn cx() -> ValueContext {
        ValueContext::of(&file())
    }

    fn binary_element(vr: &[u8; 2], bytes: &[u8]) -> Element {
        Element {
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            ..text(0x0009_1001, vr, bytes)
        }
    }

    fn shown(element: &Element, cx: &ValueContext) -> (String, ValueKind, String) {
        let vr = element.vr.as_str().unwrap_or("UN");
        let text = value_text(element, vr, cx);
        (text.value, text.kind, text.length)
    }

    fn plain(value: &str, length: &str) -> (String, ValueKind, String) {
        (value.to_owned(), ValueKind::Plain, length.to_owned())
    }

    #[test]
    fn text_decodes_in_the_files_character_set() {
        // The file's (0008,0005) is ISO_IR 100: 0xFC is ü.
        let element = text(0x0010_0010, b"PN", b"M\xfcller^Jos\xe9 ");
        assert_eq!(shown(&element, &cx()), plain("Müller^José", "12"));
        // Without the term, 0xFC does not decode and is shown lossily.
        let default = ValueContext::meta();
        assert_eq!(shown(&element, &default).0, "M\u{FFFD}ller^Jos\u{FFFD}");
    }

    #[test]
    fn multiple_values_keep_their_backslashes_and_lose_their_padding() {
        let element = text(0x0008_0008, b"CS", b"ORIGINAL \\PRIMARY\\AXIAL ");
        assert_eq!(shown(&element, &cx()).0, "ORIGINAL\\PRIMARY\\AXIAL");
        let uid = text(0x0008_0016, b"UI", b"1.2.3\0");
        assert_eq!(shown(&uid, &cx()), plain("1.2.3", "6"));
        // A single-value VR keeps its backslashes and leading spaces.
        let lt = text(0x0008_4000, b"LT", b"  a\\b ");
        assert_eq!(shown(&lt, &cx()).0, "  a\\b");
    }

    #[test]
    fn long_text_is_cut() {
        let long = vec![b'A'; 300];
        let element = text(0x0008_4000, b"LT", &long);
        let (value, kind, length) = shown(&element, &cx());
        assert_eq!(value.chars().count(), TEXT_CAP_CHARS + 1);
        assert!(value.ends_with("A…"));
        assert_eq!((kind, length.as_str()), (ValueKind::Plain, "300"));
        let exact = text(0x0008_4000, b"LT", &long[..TEXT_CAP_CHARS]);
        assert!(!shown(&exact, &cx()).0.contains('…'));
    }

    #[test]
    fn full_value_text_is_not_cut() {
        let long = vec![b'A'; 300];
        let element = text(0x0008_4000, b"LT", &long);
        let full = full_value_text(&element, "LT", &cx()).unwrap();
        assert_eq!(full, "A".repeat(300));
        // Padding is trimmed as in the Value cell.
        let ds = text(0x3006_0050, b"DS", b"1.5\\-2 \\3 ");
        assert_eq!(
            full_value_text(&ds, "DS", &cx()).as_deref(),
            Some("1.5\\-2\\3")
        );
        // Binary, empty values and sequences have no full text.
        let us = binary_element(b"US", &[0x00, 0x02]);
        assert_eq!(full_value_text(&us, "US", &cx()), None);
        let empty = text(0x0008_4000, b"LT", b"");
        assert_eq!(full_value_text(&empty, "LT", &cx()), None);
    }

    #[test]
    fn numbers_read_in_the_files_byte_order() {
        let mut big = cx();
        big.order = ByteOrder::Big;
        let us = binary_element(b"US", &[0x00, 0x02, 0x01, 0x00]);
        assert_eq!(shown(&us, &cx()), plain("512\\1", "4"));
        assert_eq!(shown(&us, &big), plain("2\\256", "4"));
        let ss = binary_element(b"SS", &(-5i16).to_le_bytes());
        assert_eq!(shown(&ss, &cx()).0, "-5");
        let ul = binary_element(b"UL", &70_000u32.to_be_bytes());
        assert_eq!(shown(&ul, &big).0, "70000");
        let fl = binary_element(b"FL", &1.5f32.to_le_bytes());
        assert_eq!(shown(&fl, &cx()).0, "1.5");
        let fd = binary_element(b"FD", &(-0.25f64).to_be_bytes());
        assert_eq!(shown(&fd, &big).0, "-0.25");
        let sl = binary_element(b"SL", &(-7i32).to_le_bytes());
        assert_eq!(shown(&sl, &cx()).0, "-7");
        let sv = binary_element(b"SV", &(-9i64).to_le_bytes());
        assert_eq!(shown(&sv, &cx()).0, "-9");
        let uv = binary_element(b"UV", &9u64.to_le_bytes());
        assert_eq!(shown(&uv, &cx()).0, "9");
        // A length that is not a whole number of values shows its bytes.
        let odd = binary_element(b"US", &[1, 2, 3]);
        assert_eq!(shown(&odd, &cx()).0, "01\\02\\03");
    }

    #[test]
    fn attribute_tags_read_as_tags() {
        let little = binary_element(b"AT", &[0x0A, 0x30, 0x1E, 0x01]);
        assert_eq!(shown(&little, &cx()).0, "(300A,011E)");
        let mut big = cx();
        big.order = ByteOrder::Big;
        let big_at = binary_element(b"AT", &[0x30, 0x04, 0x00, 0x0C]);
        assert_eq!(shown(&big_at, &big).0, "(3004,000C)");
    }

    #[test]
    fn binary_values_over_64_bytes_are_summarized() {
        let at_limit = binary_element(b"OB", &[0xAB; BINARY_SUMMARY_BYTES]);
        let (value, kind, _) = shown(&at_limit, &cx());
        assert_eq!(kind, ValueKind::Plain);
        assert!(value.starts_with("AB\\AB"));
        let over = binary_element(b"OB", &[0; BINARY_SUMMARY_BYTES + 1]);
        assert_eq!(
            shown(&over, &cx()),
            (
                "OB · 65 bytes".to_owned(),
                ValueKind::Summary,
                "65".to_owned()
            )
        );
        let icc = binary_element(b"OB", &[0; 200]);
        assert_eq!(shown(&icc, &cx()).0, "OB · 200 bytes");
        let numbers = binary_element(b"FD", &[0; 1_600]);
        assert_eq!(
            shown(&numbers, &cx()),
            (
                "FD · 1,600 bytes".to_owned(),
                ValueKind::Summary,
                "1,600".to_owned()
            )
        );
        // A private element read through a dictionary takes its VR.
        let un = binary_element(b"UN", b"LEFT");
        assert_eq!(value_text(&un, "LO", &cx()).value, "LEFT");
        assert_eq!(value_text(&un, "UN", &cx()).value, "4C\\45\\46\\54");
    }

    #[test]
    fn a_value_with_nothing_in_it_is_empty() {
        let element = text(0x3006_00A6, b"PN", b"");
        assert_eq!(
            shown(&element, &cx()),
            (EMPTY.to_owned(), ValueKind::Empty, "0".to_owned())
        );
        let padding = text(0x3006_00A6, b"PN", b"  ");
        assert_eq!(
            shown(&padding, &cx()),
            (EMPTY.to_owned(), ValueKind::Empty, "2".to_owned())
        );
    }

    #[test]
    fn a_sequence_shows_its_item_count() {
        let one = sq(0x300C_0060, vec![vec![]]);
        let text = value_text(&one, "SQ", &cx());
        assert_eq!((text.value.as_str(), text.items), ("1 item", Some(1)));
        assert_eq!(text.length, "undef.");
        let two = sq(0x300A_00B0, vec![vec![], vec![]]);
        assert_eq!(value_text(&two, "SQ", &cx()).value, "2 items");
        let mut none = sq(0x300A_00B0, vec![]);
        none.length = Length::Defined(0);
        assert_eq!(
            shown(&none, &cx()),
            (EMPTY.to_owned(), ValueKind::Empty, "0".to_owned())
        );
    }

    fn pixel_cx(length: Length, encapsulated: bool, scanned: Option<u64>) -> ValueContext {
        ValueContext {
            pixel_data: Some(PixelDataInfo {
                tag: 0x7FE0_0010,
                offset: Some(1_000),
                length,
                encapsulated,
                scanned_length: scanned,
            }),
            ..cx()
        }
    }

    fn not_loaded(length: Length) -> Element {
        Element {
            tag: 0x7FE0_0010,
            vr: Vr::OW,
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length,
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        }
    }

    #[test]
    fn pixel_data_not_loaded_is_summarized_from_where_it_is() {
        let native = pixel_cx(Length::Defined(524_288), false, None);
        assert_eq!(
            shown(&not_loaded(Length::Defined(524_288)), &native),
            (
                "524,288 bytes · 1 frame".to_owned(),
                ValueKind::Summary,
                "524,288".to_owned()
            )
        );
        let mut frames = pixel_cx(Length::Undefined, true, Some(12_340));
        frames.frames = 2;
        assert_eq!(
            shown(&not_loaded(Length::Undefined), &frames),
            (
                "Encapsulated · 12,340 bytes · 2 frames".to_owned(),
                ValueKind::Summary,
                "undef.".to_owned()
            )
        );
        let unknown = pixel_cx(Length::Undefined, true, None);
        assert_eq!(
            shown(&not_loaded(Length::Undefined), &unknown).0,
            "Encapsulated · 1 frame"
        );
    }

    #[test]
    fn frames_come_from_number_of_frames() {
        let mut file = file();
        assert_eq!(ValueContext::of(&file).frames, 1);
        file.body
            .elements
            .push(text(NUMBER_OF_FRAMES, b"IS", b"12"));
        assert_eq!(ValueContext::of(&file).frames, 12);
        file.body.elements.pop();
        file.body
            .elements
            .push(text(NUMBER_OF_FRAMES, b"IS", b"x "));
        assert_eq!(ValueContext::of(&file).frames, 1);
    }

    #[test]
    fn pixel_data_read_whole_is_still_summarized() {
        let small = Element {
            tag: 0x7FE0_0010,
            ..binary_element(b"OW", &[1, 2, 3, 4])
        };
        assert_eq!(
            shown(&small, &cx()),
            (
                "4 bytes · 1 frame".to_owned(),
                ValueKind::Summary,
                "4".to_owned()
            )
        );
        let encapsulated = Element {
            tag: 0x7FE0_0010,
            length: Length::Undefined,
            value: Value::Encapsulated {
                fragments: vec![
                    Fragment {
                        length: 0,
                        bytes: Vec::new(),
                    },
                    Fragment {
                        length: 2,
                        bytes: vec![1, 2],
                    },
                ],
                delimiter_length: 0,
            },
            ..binary_element(b"OB", &[])
        };
        assert_eq!(
            shown(&encapsulated, &cx()),
            (
                "Encapsulated · 2 fragments · 1 frame".to_owned(),
                ValueKind::Summary,
                "undef.".to_owned()
            )
        );
    }

    #[test]
    fn a_value_with_nothing_to_show_is_a_dash() {
        // Not loaded, and not the Pixel Data the file records.
        let element = not_loaded(Length::Defined(8));
        assert_eq!(
            shown(&element, &cx()),
            (DASH.to_owned(), ValueKind::Dash, "8".to_owned())
        );
    }
}
