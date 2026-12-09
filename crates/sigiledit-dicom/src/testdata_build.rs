// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Builders for the fixture files in `testdata/`, and the files themselves.
//!
//! Each committed file must equal its builder's output; the test
//! `committed_fixtures_match_their_builders` checks it, and rewrites the
//! files when `SIGILEDIT_BLESS_TESTDATA=1` is set. Every identifier is
//! synthetic.

use crate::ByteOrder;

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/", $name))
    };
}

pub(crate) const EXPLICIT_LE: &[u8] = fixture!("explicit_le.dcm");
pub(crate) const IMPLICIT_LE: &[u8] = fixture!("implicit_le.dcm");
pub(crate) const EXPLICIT_BE: &[u8] = fixture!("explicit_be.dcm");
pub(crate) const DEFLATED: &[u8] = fixture!("deflated.dcm");
pub(crate) const ENCAPSULATED_J2K: &[u8] = fixture!("encapsulated_j2k.dcm");
pub(crate) const ICON_IMAGE: &[u8] = fixture!("icon_image.dcm");
pub(crate) const RAW_DATASET: &[u8] = fixture!("raw_dataset.dcm");
pub(crate) const WRITER_CASES: &[u8] = fixture!("writer_cases.dcm");

/// Every committed fixture with its name.
pub(crate) const COMMITTED: [(&str, &[u8]); 8] = [
    ("explicit_le.dcm", EXPLICIT_LE),
    ("implicit_le.dcm", IMPLICIT_LE),
    ("explicit_be.dcm", EXPLICIT_BE),
    ("deflated.dcm", DEFLATED),
    ("encapsulated_j2k.dcm", ENCAPSULATED_J2K),
    ("icon_image.dcm", ICON_IMAGE),
    ("raw_dataset.dcm", RAW_DATASET),
    ("writer_cases.dcm", WRITER_CASES),
];

/// Every fixture as its builder makes it.
pub(crate) fn built() -> [(&'static str, Vec<u8>); 8] {
    [
        ("explicit_le.dcm", explicit_le()),
        ("implicit_le.dcm", implicit_le()),
        ("explicit_be.dcm", explicit_be()),
        ("deflated.dcm", deflated()),
        ("encapsulated_j2k.dcm", encapsulated_j2k()),
        ("icon_image.dcm", icon_image()),
        ("raw_dataset.dcm", raw_dataset()),
        ("writer_cases.dcm", writer_cases()),
    ]
}

pub(crate) const CT_IMAGE_STORAGE: &str = "1.2.840.10008.5.1.4.1.1.2";
pub(crate) const MR_IMAGE_STORAGE: &str = "1.2.840.10008.5.1.4.1.1.4";
pub(crate) const JPEG_2000_LOSSLESS: &str = "1.2.840.10008.1.2.4.90";

/// A small encoder for one transfer syntax's element headers.
#[derive(Clone)]
pub(crate) struct Writer {
    pub(crate) buf: Vec<u8>,
    explicit: bool,
    order: ByteOrder,
}

const LONG: [&str; 13] = [
    "OB", "OD", "OF", "OL", "OV", "OW", "SQ", "SV", "UC", "UN", "UR", "UT", "UV",
];

impl Writer {
    pub(crate) fn explicit_le() -> Self {
        Writer {
            buf: Vec::new(),
            explicit: true,
            order: ByteOrder::Little,
        }
    }

    pub(crate) fn implicit_le() -> Self {
        Writer {
            explicit: false,
            ..Writer::explicit_le()
        }
    }

    pub(crate) fn explicit_be() -> Self {
        Writer {
            order: ByteOrder::Big,
            ..Writer::explicit_le()
        }
    }

    /// An empty writer with the same encoding.
    pub(crate) fn sub(&self) -> Self {
        Writer {
            buf: Vec::new(),
            ..*self
        }
    }

    fn u16(&mut self, v: u16) {
        match self.order {
            ByteOrder::Little => self.buf.extend(v.to_le_bytes()),
            ByteOrder::Big => self.buf.extend(v.to_be_bytes()),
        }
    }

    pub(crate) fn u32(&mut self, v: u32) {
        match self.order {
            ByteOrder::Little => self.buf.extend(v.to_le_bytes()),
            ByteOrder::Big => self.buf.extend(v.to_be_bytes()),
        }
    }

    /// A US value in this writer's byte order.
    pub(crate) fn us(&self, v: u16) -> Vec<u8> {
        match self.order {
            ByteOrder::Little => v.to_le_bytes().to_vec(),
            ByteOrder::Big => v.to_be_bytes().to_vec(),
        }
    }

    pub(crate) fn tag(&mut self, tag: u32) {
        self.u16((tag >> 16) as u16);
        self.u16(tag as u16);
    }

    /// An element header; `None` is an undefined length.
    pub(crate) fn header(&mut self, tag: u32, vr: &str, length: Option<u32>) -> &mut Self {
        self.header_reserved(tag, vr, [0, 0], length)
    }

    /// An element header whose reserved bytes, in the explicit 32-bit form,
    /// are `reserved`.
    pub(crate) fn header_reserved(
        &mut self,
        tag: u32,
        vr: &str,
        reserved: [u8; 2],
        length: Option<u32>,
    ) -> &mut Self {
        let raw = length.unwrap_or(0xFFFF_FFFF);
        self.tag(tag);
        if !self.explicit {
            self.u32(raw);
        } else if LONG.contains(&vr) {
            self.buf.extend(vr.as_bytes());
            self.buf.extend(reserved);
            self.u32(raw);
        } else {
            self.buf.extend(vr.as_bytes());
            self.u16(raw as u16);
        }
        self
    }

    /// An element with a defined length: header and `value` as given.
    pub(crate) fn el(&mut self, tag: u32, vr: &str, value: &[u8]) -> &mut Self {
        self.header(tag, vr, Some(value.len() as u32));
        self.buf.extend(value);
        self
    }

    /// A defined-length item holding `content`.
    pub(crate) fn item(&mut self, content: &[u8]) -> &mut Self {
        self.tag(0xFFFE_E000);
        self.u32(content.len() as u32);
        self.buf.extend(content);
        self
    }

    pub(crate) fn item_undefined(&mut self) -> &mut Self {
        self.tag(0xFFFE_E000);
        self.u32(0xFFFF_FFFF);
        self
    }

    pub(crate) fn item_end(&mut self) -> &mut Self {
        self.tag(0xFFFE_E00D);
        self.u32(0);
        self
    }

    pub(crate) fn sequence_end(&mut self) -> &mut Self {
        self.tag(0xFFFE_E0DD);
        self.u32(0);
        self
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.buf.extend(bytes);
        self
    }
}

/// A UI value, padded with NUL to even length.
pub(crate) fn ui(text: &str) -> Vec<u8> {
    pad(text, 0)
}

/// A text value, padded with a space to even length.
pub(crate) fn txt(text: &str) -> Vec<u8> {
    pad(text, b' ')
}

fn pad(text: &str, with: u8) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    if bytes.len() % 2 == 1 {
        bytes.push(with);
    }
    bytes
}

/// A Part 10 file: zero preamble, `DICM`, a meta group and `body` as given.
/// `transfer_syntax: None` leaves (0002,0010) out.
pub(crate) fn part10(
    transfer_syntax: Option<&str>,
    sop_class: &str,
    sop_instance: &str,
    body: &[u8],
) -> Vec<u8> {
    let mut meta = Writer::explicit_le();
    meta.el(0x0002_0001, "OB", &[0, 1]);
    meta.el(0x0002_0002, "UI", &ui(sop_class));
    meta.el(0x0002_0003, "UI", &ui(sop_instance));
    if let Some(uid) = transfer_syntax {
        meta.el(0x0002_0010, "UI", &ui(uid));
    }
    meta.el(0x0002_0012, "UI", &ui("2.25.999"));
    let mut file = vec![0; 128];
    file.extend(b"DICM");
    let mut group_length = Writer::explicit_le();
    group_length.el(0x0002_0000, "UL", &(meta.buf.len() as u32).to_le_bytes());
    file.extend(group_length.buf);
    file.extend(meta.buf);
    file.extend(body);
    file
}

/// 4 × 4 16-bit pixels.
pub(crate) fn explicit_le_pixels() -> Vec<u8> {
    (0..32).collect()
}

/// The body of `explicit_le.dcm`.
pub(crate) fn explicit_le_body() -> Vec<u8> {
    let mut w = Writer::explicit_le();
    let mut group8 = w.sub();
    group8
        .el(0x0008_0005, "CS", b"ISO_IR 100")
        .el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.100001"))
        .el(0x0008_0060, "CS", b"CT")
        // Odd length, kept as found.
        .el(0x0008_1030, "LO", b"ODD");
    // (0008,1140) Referenced Image Sequence, defined lengths, nested two
    // levels through (0008,9215) Derivation Code Sequence.
    let mut code = w.sub();
    code.el(0x0008_0100, "SH", b"113072")
        .el(0x0008_0102, "SH", b"DCM ")
        .el(0x0008_0104, "LO", b"Multiplanar reformatting");
    let mut derivation = w.sub();
    derivation.item(&code.buf);
    let mut reference = w.sub();
    reference
        .el(0x0008_1150, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_1155, "UI", &ui("2.25.100002"))
        .el(0x0008_9215, "SQ", &derivation.buf);
    let mut references = w.sub();
    references.item(&reference.buf);
    group8.el(0x0008_1140, "SQ", &references.buf);
    // A legacy group length.
    w.el(0x0008_0000, "UL", &(group8.buf.len() as u32).to_le_bytes())
        .raw(&group8.buf)
        .el(0x0010_0010, "PN", &txt("SYNTHETIC^PATIENT"))
        .el(0x0010_0020, "LO", &txt("SYN0001"));
    let us = |v| w.us(v);
    let (one, four, sixteen, fifteen, zero) = (us(1), us(4), us(16), us(15), us(0));
    w.el(0x0028_0002, "US", &one)
        .el(0x0028_0004, "CS", &txt("MONOCHROME2"))
        .el(0x0028_0010, "US", &four)
        .el(0x0028_0011, "US", &four)
        .el(0x0028_0100, "US", &sixteen)
        .el(0x0028_0101, "US", &sixteen)
        .el(0x0028_0102, "US", &fifteen)
        .el(0x0028_0103, "US", &zero)
        // The "ACME RT 1.0" private block.
        .el(0x0029_0010, "LO", &txt("ACME RT 1.0"))
        .el(0x0029_1001, "LO", &txt("VALUE1"))
        // Reserved bytes that are not zero, kept as found.
        .header_reserved(0x0029_1002, "UN", [0x01, 0x02], Some(4))
        .raw(&[1, 2, 3, 4])
        // A private sequence of undefined length, with an explicit SQ header.
        .header(0x0029_1003, "SQ", None)
        .item_undefined()
        .el(0x0008_0100, "SH", b"X1")
        .item_end()
        .sequence_end()
        .el(0x7FE0_0010, "OW", &explicit_le_pixels())
        // Data Set Trailing Padding, after Pixel Data.
        .el(0xFFFC_FFFC, "OB", &[0; 4]);
    w.buf
}

/// Explicit VR Little Endian; see `testdata/README.md`.
pub(crate) fn explicit_le() -> Vec<u8> {
    part10(
        Some("1.2.840.10008.1.2.1"),
        CT_IMAGE_STORAGE,
        "2.25.100001",
        &explicit_le_body(),
    )
}

/// Implicit VR Little Endian; see `testdata/README.md`.
pub(crate) fn implicit_le() -> Vec<u8> {
    let mut w = Writer::implicit_le();
    w.el(0x0008_0005, "CS", b"ISO_IR 100")
        .el(0x0008_0016, "UI", &ui(MR_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.200001"))
        .el(0x0008_0060, "CS", b"MR")
        // (0008,1115) Referenced Series Sequence, undefined lengths.
        .header(0x0008_1115, "SQ", None);
    for uid in ["2.25.200002", "2.25.200003"] {
        w.item_undefined()
            .el(0x0020_000E, "UI", &ui(uid))
            .item_end();
    }
    w.sequence_end();
    let mut inner = w.sub();
    inner.el(0x0010_0020, "LO", b"IN");
    let (two, sixteen) = (w.us(2), w.us(16));
    w.el(0x0010_0010, "PN", &txt("SYNTHETIC^PATIENT"))
        .el(0x0019_0010, "LO", &txt("ACME RT 1.0"))
        .el(0x0019_1001, "UN", &[9, 8, 7, 6])
        .header(0x0019_1002, "UN", None)
        .item(&inner.buf)
        .sequence_end()
        .el(0x0028_0010, "US", &two)
        .el(0x0028_0011, "US", &two)
        .el(0x0028_0100, "US", &sixteen)
        .el(0x7FE0_0010, "OW", &[10, 11, 12, 13, 14, 15, 16, 17])
        .el(0xFFFC_FFFC, "OB", &[0; 2]);
    part10(
        Some("1.2.840.10008.1.2"),
        MR_IMAGE_STORAGE,
        "2.25.200001",
        &w.buf,
    )
}

/// Explicit VR Big Endian; see `testdata/README.md`.
pub(crate) fn explicit_be() -> Vec<u8> {
    let mut w = Writer::explicit_be();
    let mut reference = w.sub();
    reference.el(0x0008_1150, "UI", &ui(CT_IMAGE_STORAGE)).el(
        0x0008_1155,
        "UI",
        &ui("2.25.300002"),
    );
    let mut references = w.sub();
    references.item(&reference.buf);
    let (two, sixteen, private) = (w.us(2), w.us(16), w.us(0x0102));
    w.el(0x0008_0005, "CS", b"ISO_IR 100")
        .el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.300001"))
        .el(0x0008_1140, "SQ", &references.buf)
        .el(0x0011_0010, "LO", &txt("ACME RT 1.0"))
        .el(0x0011_1001, "US", &private)
        .el(0x0028_0010, "US", &two)
        .el(0x0028_0011, "US", &two)
        .el(0x0028_0100, "US", &sixteen)
        .el(0x7FE0_0010, "OW", &[0, 1, 0, 2, 0, 3, 0, 4]);
    part10(
        Some("1.2.840.10008.1.2.2"),
        CT_IMAGE_STORAGE,
        "2.25.300001",
        &w.buf,
    )
}

/// The body of `deflated.dcm` before it is deflated: Explicit VR Little
/// Endian.
pub(crate) fn deflated_body() -> Vec<u8> {
    let mut w = Writer::explicit_le();
    w.el(0x0008_0005, "CS", b"ISO_IR 100")
        .el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.400001"))
        .el(0x0010_0010, "PN", &txt("SYNTHETIC^PATIENT"))
        .el(0x0029_0010, "LO", &txt("ACME RT 1.0"))
        .el(0x0029_1001, "LO", &txt("VALUE1"))
        .el(0x7FE0_0010, "OW", &[1, 2, 3, 4, 5, 6, 7, 8])
        .el(0xFFFC_FFFC, "OB", &[0; 2]);
    w.buf
}

/// Deflated Explicit VR Little Endian; see `testdata/README.md`.
pub(crate) fn deflated() -> Vec<u8> {
    part10(
        Some("1.2.840.10008.1.2.1.99"),
        CT_IMAGE_STORAGE,
        "2.25.400001",
        &miniz_oxide::deflate::compress_to_vec(&deflated_body(), 6),
    )
}

/// The same file as `deflated.dcm`, not deflated.
pub(crate) fn deflated_twin() -> Vec<u8> {
    part10(
        Some("1.2.840.10008.1.2.1"),
        CT_IMAGE_STORAGE,
        "2.25.400001",
        &deflated_body(),
    )
}

/// The two stub codestream fragments of `encapsulated_j2k.dcm`.
pub(crate) const J2K_FRAGMENTS: [&[u8]; 2] = [
    &[0xFF, 0x4F, 0xFF, 0x51, 0x00, 0x2F, 0x00, 0x00, 0x00, 0x00],
    &[0x00, 0x00, 0x00, 0x00, 0xFF, 0xD9],
];

/// JPEG 2000 Lossless; see `testdata/README.md`.
pub(crate) fn encapsulated_j2k() -> Vec<u8> {
    let mut w = Writer::explicit_le();
    let (one, four, eight, zero) = (w.us(1), w.us(4), w.us(8), w.us(0));
    w.el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.500001"))
        .el(0x0010_0010, "PN", &txt("SYNTHETIC^PATIENT"))
        .el(0x0028_0002, "US", &one)
        .el(0x0028_0004, "CS", &txt("MONOCHROME2"))
        .el(0x0028_0010, "US", &four)
        .el(0x0028_0011, "US", &four)
        .el(0x0028_0100, "US", &eight)
        .el(0x0028_0103, "US", &zero)
        .header(0x7FE0_0010, "OB", None)
        // An empty Basic Offset Table.
        .item(&[])
        .item(J2K_FRAGMENTS[0])
        .item(J2K_FRAGMENTS[1])
        .sequence_end()
        .el(0xFFFC_FFFC, "OB", &[0; 2]);
    part10(
        Some(JPEG_2000_LOSSLESS),
        CT_IMAGE_STORAGE,
        "2.25.500001",
        &w.buf,
    )
}

/// Pixel Data in the Icon Image Sequence; see `testdata/README.md`.
pub(crate) fn icon_image() -> Vec<u8> {
    let mut w = Writer::explicit_le();
    let two = w.us(2);
    let mut icon = w.sub();
    icon.el(0x0028_0010, "US", &two)
        .el(0x0028_0011, "US", &two)
        .el(0x7FE0_0010, "OW", &[1; 8]);
    w.el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.600001"))
        .header(0x0088_0200, "SQ", None)
        .item(&icon.buf)
        .sequence_end()
        .el(0x7FE0_0010, "OW", &[2; 8]);
    part10(
        Some("1.2.840.10008.1.2.1"),
        CT_IMAGE_STORAGE,
        "2.25.600001",
        &w.buf,
    )
}

/// The writer's edit cases, Explicit VR Little Endian; see
/// `testdata/README.md`.
pub(crate) fn writer_cases() -> Vec<u8> {
    let mut w = Writer::explicit_le();
    // Item 0 of (0008,1115): its own group lengths, and (0008,1140) with a
    // defined-length item holding (0008,1155).
    let mut reference = w.sub();
    reference.el(0x0008_1155, "UI", &ui("2.25.800002"));
    let mut references = w.sub();
    references.item(&reference.buf);
    let mut group8 = w.sub();
    group8.el(0x0008_1140, "SQ", &references.buf);
    let mut group20 = w.sub();
    group20.el(0x0020_000E, "UI", &ui("2.25.800003"));
    let mut item0 = w.sub();
    item0
        .el(0x0008_0000, "UL", &(group8.buf.len() as u32).to_le_bytes())
        .raw(&group8.buf)
        .el(0x0020_0000, "UL", &(group20.buf.len() as u32).to_le_bytes())
        .raw(&group20.buf);

    let mut top8 = w.sub();
    top8.el(0x0008_0005, "CS", b"ISO_IR 100")
        .el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.800001"))
        // A public tag the dictionary does not know.
        .el(0x0008_FFF0, "LO", &txt("UNKNOWN"))
        // (0008,1115) Referenced Series Sequence, undefined length, with a
        // defined-length item and an undefined-length one.
        .header(0x0008_1115, "SQ", None)
        .item(&item0.buf)
        .item_undefined()
        .el(0x0020_000E, "UI", &ui("2.25.800004"))
        .item_end()
        .sequence_end();
    w.el(0x0008_0000, "UL", &(top8.buf.len() as u32).to_le_bytes())
        .raw(&top8.buf)
        // The "ACME RT 1.0" private block.
        .el(0x0009_0010, "LO", &txt("ACME RT 1.0"))
        .el(0x0009_1001, "LO", &txt("VALUE1"))
        .el(0x0010_0010, "PN", &txt("SYNTHETIC^PATIENT"))
        .el(0x7FE0_0010, "OB", &[5; 4])
        // Data Set Trailing Padding, after Pixel Data.
        .el(0xFFFC_FFFC, "OB", &[0; 2]);
    part10(
        Some("1.2.840.10008.1.2.1"),
        CT_IMAGE_STORAGE,
        "2.25.800001",
        &w.buf,
    )
}

/// The body of a file with no preamble, `DICM` or meta group.
pub(crate) fn raw_dataset() -> Vec<u8> {
    let mut w = Writer::explicit_le();
    w.el(0x0008_0005, "CS", b"ISO_IR 100")
        .el(0x0008_0016, "UI", &ui(CT_IMAGE_STORAGE))
        .el(0x0008_0018, "UI", &ui("2.25.700001"))
        .el(0x0010_0010, "PN", &txt("SYNTHETIC^PATIENT"));
    w.buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_fixtures_match_their_builders() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
        let bless = std::env::var("SIGILEDIT_BLESS_TESTDATA").as_deref() == Ok("1");
        for ((name, committed), (built_name, built)) in COMMITTED.iter().zip(built()) {
            assert_eq!(*name, built_name);
            if bless {
                std::fs::write(dir.join(name), &built).unwrap();
            } else {
                assert!(
                    *committed == built.as_slice(),
                    "testdata/{name} differs from its builder; \
                     rerun with SIGILEDIT_BLESS_TESTDATA=1 if the builder is right"
                );
            }
        }
    }
}
