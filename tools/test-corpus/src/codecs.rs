// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reference streams for the display decoders (requirement 8.3), and
//! images that carry them.
//!
//! Each [`CodecFixture`] is one frame of [`WIDTH`] × [`HEIGHT`] pixels,
//! compressed offline by a standard encoder and checked in under
//! `data/codecs` (see its `README.md`): JPEG baseline by libjpeg-turbo,
//! JPEG-LS by CharLS, JPEG 2000 by OpenJPEG. JPEG lossless and RLE, which
//! none of those writes, were written by the generator there; its RLE
//! segments were checked with Pillow's PackBits decoder, and a unit test
//! of `sigiledit-model` checks its JPEG lossless against `jpeg-decoder`'s.
//! Every stream is a known image:
//!
//! - lossless streams, of [`gradient`] (grey) or [`rgb`] (colour), which
//!   [`CodecFixture::reference`] computes;
//! - lossy streams, of [`smooth`], whose reference is what the standard
//!   decoder that goes with the encoder gave, checked in beside it, within
//!   [`CodecFixture::tolerance`].
//!
//! [`codec_image`] wraps fixtures in a Part 10 CT image of any number of
//! frames, with or without a Basic Offset Table, one or more fragments per
//! frame, so that the pixel pipeline is tested from the file up.

use crate::CorpusFile;
use crate::encode::{Element, Encoding, Object, Value, encode};
use crate::objects::{PATIENT_ID, PATIENT_NAME, t, us};

/// The width of every fixture, in pixels.
pub const WIDTH: u16 = 24;
/// The height of every fixture, in pixels.
pub const HEIGHT: u16 = 16;

/// The Study Instance UID of every [`codec_image`].
pub const CODEC_STUDY_UID: &str = "2.25.5167140100000000000000000000000000001";

/// The reference image of the lossless grey fixtures at `bits` bits (8,
/// 12 or 16): a gradient with a crossed texture, which wraps around, and
/// three flat rows at the bottom, which JPEG-LS codes as runs.
pub fn gradient(x: u16, y: u16, bits: u8) -> u32 {
    let (a, b, c) = match bits {
        8 => (7, 13, 3),
        12 => (131, 251, 29),
        _ => (2111, 3907, 257),
    };
    if y >= HEIGHT - 3 {
        return (1u32 << bits) / 3;
    }
    let (x, y) = (u32::from(x), u32::from(y));
    (x * a + y * b + (x ^ y) * c) % (1 << bits)
}

/// The reference image of the lossless colour fixtures, R, G and B of each
/// pixel in turn.
pub fn rgb() -> Vec<u32> {
    let mut out = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            out.push(gradient(x, y, 8));
            out.push(gradient((x + 5) % WIDTH, (y + 3) % HEIGHT, 8));
            out.push(255 - gradient(x, y, 8));
        }
    }
    out
}

/// The image the lossy fixtures were made from: a smooth 8-bit ramp.
pub fn smooth(x: u16, y: u16) -> u32 {
    u32::from(x) * 7 + u32::from(y) * 5
}

/// What a fixture decodes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    /// [`gradient`] at this many bits, exactly.
    Gradient(u8),
    /// [`rgb`], exactly.
    Rgb,
    /// The standard decoder's output, 8-bit samples, within the fixture's
    /// tolerance.
    Decoded(&'static [u8]),
}

/// One compressed frame and what it decodes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodecFixture {
    /// Its name, the file's under `data/codecs` without the extension.
    pub name: &'static str,
    /// The codec, as the requirement names it: *JPEG baseline*, *JPEG
    /// lossless*, *JPEG-LS*, *JPEG 2000* or *RLE*.
    pub codec: &'static str,
    /// The Transfer Syntax UID it is stored with.
    pub transfer_syntax: &'static str,
    /// The compressed frame.
    pub bytes: &'static [u8],
    /// Bits Allocated (0028,0100).
    pub bits_allocated: u16,
    /// Bits Stored (0028,0101).
    pub bits_stored: u16,
    /// Samples per Pixel (0028,0002).
    pub samples_per_pixel: u16,
    /// Photometric Interpretation (0028,0004), as the header gives it.
    pub photometric: &'static str,
    /// The Photometric Interpretation of the decoded values: `RGB` where
    /// the codec converts the colour itself.
    pub decoded_photometric: &'static str,
    /// What it decodes to.
    pub reference: Reference,
    /// The most a decoded sample may differ from the reference: 0 for the
    /// lossless codecs and JPEG-LS near-lossless, whose decoding is exact.
    pub tolerance: u32,
}

/// The header attributes of a fixture's image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixtureParams {
    /// Rows (0028,0010).
    pub rows: u16,
    /// Columns (0028,0011).
    pub columns: u16,
    /// Samples per Pixel (0028,0002).
    pub samples_per_pixel: u16,
    /// Bits Allocated (0028,0100).
    pub bits_allocated: u16,
    /// Bits Stored (0028,0101).
    pub bits_stored: u16,
}

impl CodecFixture {
    /// Its header attributes.
    pub fn params(&self) -> FixtureParams {
        FixtureParams {
            rows: HEIGHT,
            columns: WIDTH,
            samples_per_pixel: self.samples_per_pixel,
            bits_allocated: self.bits_allocated,
            bits_stored: self.bits_stored,
        }
    }

    /// The samples it decodes to, pixel by pixel, row by row.
    pub fn reference(&self) -> Vec<u32> {
        match self.reference {
            Reference::Gradient(bits) => (0..HEIGHT)
                .flat_map(|y| (0..WIDTH).map(move |x| gradient(x, y, bits)))
                .collect(),
            Reference::Rgb => rgb(),
            Reference::Decoded(bytes) => bytes.iter().map(|&b| u32::from(b)).collect(),
        }
    }

    /// [`CodecFixture::reference`], widened.
    pub fn reference_i64(&self) -> Vec<i64> {
        self.reference().into_iter().map(i64::from).collect()
    }

    /// The largest difference between `decoded` and the reference, or
    /// `None` when their lengths differ.
    pub fn largest_difference(&self, decoded: &[i64]) -> Option<u32> {
        let reference = self.reference_i64();
        (reference.len() == decoded.len()).then(|| {
            reference
                .iter()
                .zip(decoded)
                .map(|(a, b)| a.abs_diff(*b) as u32)
                .max()
                .unwrap_or(0)
        })
    }
}

/// JPEG Baseline (Process 1).
pub const JPEG_BASELINE: &str = "1.2.840.10008.1.2.4.50";
/// JPEG Lossless, Non-Hierarchical (Process 14).
pub const JPEG_LOSSLESS: &str = "1.2.840.10008.1.2.4.57";
/// JPEG Lossless, Non-Hierarchical, First-Order Prediction (Process 14,
/// Selection Value 1).
pub const JPEG_LOSSLESS_SV1: &str = "1.2.840.10008.1.2.4.70";
/// JPEG-LS Lossless.
pub const JPEG_LS_LOSSLESS: &str = "1.2.840.10008.1.2.4.80";
/// JPEG-LS Lossy (Near-Lossless).
pub const JPEG_LS_NEAR_LOSSLESS: &str = "1.2.840.10008.1.2.4.81";
/// JPEG 2000 Image Compression (Lossless Only).
pub const JPEG_2000_LOSSLESS: &str = "1.2.840.10008.1.2.4.90";
/// JPEG 2000 Image Compression.
pub const JPEG_2000: &str = "1.2.840.10008.1.2.4.91";
/// RLE Lossless.
pub const RLE: &str = "1.2.840.10008.1.2.5";

const fn grey(
    name: &'static str,
    codec: &'static str,
    transfer_syntax: &'static str,
    bytes: &'static [u8],
    bits_allocated: u16,
    bits: u8,
) -> CodecFixture {
    CodecFixture {
        name,
        codec,
        transfer_syntax,
        bytes,
        bits_allocated,
        bits_stored: bits as u16,
        samples_per_pixel: 1,
        photometric: "MONOCHROME2",
        decoded_photometric: "MONOCHROME2",
        reference: Reference::Gradient(bits),
        tolerance: 0,
    }
}

const fn colour(
    name: &'static str,
    codec: &'static str,
    transfer_syntax: &'static str,
    bytes: &'static [u8],
    photometric: &'static str,
) -> CodecFixture {
    CodecFixture {
        name,
        codec,
        transfer_syntax,
        bytes,
        bits_allocated: 8,
        bits_stored: 8,
        samples_per_pixel: 3,
        photometric,
        decoded_photometric: "RGB",
        reference: Reference::Rgb,
        tolerance: 0,
    }
}

const fn lossy(
    name: &'static str,
    codec: &'static str,
    transfer_syntax: &'static str,
    bytes: &'static [u8],
    reference: &'static [u8],
    tolerance: u32,
) -> CodecFixture {
    CodecFixture {
        name,
        codec,
        transfer_syntax,
        bytes,
        bits_allocated: 8,
        bits_stored: 8,
        samples_per_pixel: 1,
        photometric: "MONOCHROME2",
        decoded_photometric: "MONOCHROME2",
        reference: Reference::Decoded(reference),
        tolerance,
    }
}

/// Every fixture: at least one per codec, lossless and lossy, grey and
/// colour.
pub const FIXTURES: [CodecFixture; 13] = [
    // libjpeg-turbo 2.1.5 through Pillow, quality 90; its own decoding is
    // the reference. Decoders may round the inverse DCT differently, by a
    // step or two.
    lossy(
        "baseline-gray",
        "JPEG baseline",
        JPEG_BASELINE,
        include_bytes!("../data/codecs/baseline-gray.jpg"),
        include_bytes!("../data/codecs/baseline-gray.ref"),
        JPEG_TOLERANCE,
    ),
    // YCbCr, not subsampled, quality 95: decoded to RGB.
    CodecFixture {
        reference: Reference::Decoded(include_bytes!("../data/codecs/baseline-rgb.ref")),
        tolerance: JPEG_TOLERANCE,
        ..colour(
            "baseline-rgb",
            "JPEG baseline",
            JPEG_BASELINE,
            include_bytes!("../data/codecs/baseline-rgb.jpg"),
            "YBR_FULL",
        )
    },
    // Process 14, predictor 1, 12-bit precision.
    grey(
        "lossless-12",
        "JPEG lossless",
        JPEG_LOSSLESS_SV1,
        include_bytes!("../data/codecs/lossless-12.jpg"),
        16,
        12,
    ),
    // Process 14, predictor 7, 16-bit precision, a restart every 4 rows.
    grey(
        "lossless-16",
        "JPEG lossless",
        JPEG_LOSSLESS,
        include_bytes!("../data/codecs/lossless-16.jpg"),
        16,
        16,
    ),
    // Process 14, predictor 6, three interleaved components.
    colour(
        "lossless-rgb",
        "JPEG lossless",
        JPEG_LOSSLESS,
        include_bytes!("../data/codecs/lossless-rgb.jpg"),
        "RGB",
    ),
    // CharLS 2.4.5, 12-bit, lossless.
    grey(
        "ls-12",
        "JPEG-LS",
        JPEG_LS_LOSSLESS,
        include_bytes!("../data/codecs/ls-12.jls"),
        16,
        12,
    ),
    // CharLS, 8-bit colour, sample-interleaved, lossless.
    colour(
        "ls-rgb",
        "JPEG-LS",
        JPEG_LS_LOSSLESS,
        include_bytes!("../data/codecs/ls-rgb.jls"),
        "RGB",
    ),
    // CharLS, 8-bit, NEAR = 2; its own decoding is the reference, which
    // the standard makes exact.
    lossy(
        "ls-near",
        "JPEG-LS",
        JPEG_LS_NEAR_LOSSLESS,
        include_bytes!("../data/codecs/ls-near.jls"),
        include_bytes!("../data/codecs/ls-near.ref"),
        0,
    ),
    // OpenJPEG 2.5 through Pillow, 16-bit, reversible 5/3 wavelet.
    grey(
        "j2k-16",
        "JPEG 2000",
        JPEG_2000_LOSSLESS,
        include_bytes!("../data/codecs/j2k-16.j2k"),
        16,
        16,
    ),
    // OpenJPEG, 8-bit colour with the reversible colour transform.
    colour(
        "j2k-rgb",
        "JPEG 2000",
        JPEG_2000_LOSSLESS,
        include_bytes!("../data/codecs/j2k-rgb.j2k"),
        "YBR_RCT",
    ),
    // OpenJPEG, 8-bit, irreversible 9/7 wavelet at rate 8; OpenJPEG's own
    // decoding is the reference.
    lossy(
        "j2k-lossy",
        "JPEG 2000",
        JPEG_2000,
        include_bytes!("../data/codecs/j2k-lossy.j2k"),
        include_bytes!("../data/codecs/j2k-lossy.ref"),
        J2K_TOLERANCE,
    ),
    // 16-bit grey: two segments, literal and repeat runs.
    grey(
        "rle-16",
        "RLE",
        RLE,
        include_bytes!("../data/codecs/rle-16.rle"),
        16,
        16,
    ),
    // 8-bit colour: three segments.
    colour(
        "rle-rgb",
        "RLE",
        RLE,
        include_bytes!("../data/codecs/rle-rgb.rle"),
        "RGB",
    ),
];

/// How far a JPEG baseline decoding may differ from libjpeg-turbo's.
pub const JPEG_TOLERANCE: u32 = 2;
/// How far a JPEG 2000 lossy decoding may differ from OpenJPEG's.
pub const J2K_TOLERANCE: u32 = 1;

/// The fixture named `name`.
///
/// # Panics
///
/// When there is none: a test's own mistake.
pub fn fixture(name: &str) -> &'static CodecFixture {
    FIXTURES
        .iter()
        .find(|fixture| fixture.name == name)
        .unwrap_or_else(|| panic!("no codec fixture {name}"))
}

/// One RLE Lossless frame of 16-bit pixels, as the corpus's NM object
/// encodes them: literal runs only.
pub fn rle_frame(pixels: &[u16]) -> Vec<u8> {
    crate::objects::rle_frame(pixels)
}

/// How a [`codec_image`] lays its frames out in fragments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLayout {
    /// One fragment per frame, and a Basic Offset Table.
    OffsetTable,
    /// One fragment per frame, and an empty Basic Offset Table.
    EmptyTable,
    /// Two fragments per frame, each frame cut in half, with a Basic
    /// Offset Table when `table` is true.
    Fragmented {
        /// Whether the Basic Offset Table is filled.
        table: bool,
    },
}

/// A CT image whose Pixel Data is `frames` copies of `fixture`, laid out
/// as `layout` says, named `codecs/<name>.dcm`, in a series of its own
/// (one per fixture) of the synthetic patient. Each fragment is padded to
/// even length with a zero, as DICOM requires.
pub fn codec_image(fixture: &CodecFixture, frames: usize, layout: FrameLayout) -> CorpusFile {
    let mut frame = fixture.bytes.to_vec();
    if frame.len() % 2 == 1 {
        frame.push(0);
    }
    let mut fragments = Vec::new();
    let mut offset_table = Vec::new();
    let mut at = 0u32;
    for _ in 0..frames {
        offset_table.push(at);
        let parts: Vec<Vec<u8>> = match layout {
            FrameLayout::OffsetTable | FrameLayout::EmptyTable => vec![frame.clone()],
            FrameLayout::Fragmented { .. } => {
                let half = (frame.len() / 2) & !1;
                vec![frame[..half].to_vec(), frame[half..].to_vec()]
            }
        };
        for part in parts {
            at += 8 + part.len() as u32;
            fragments.push(part);
        }
    }
    if matches!(
        layout,
        FrameLayout::EmptyTable | FrameLayout::Fragmented { table: false }
    ) {
        offset_table.clear();
    }
    let index = FIXTURES
        .iter()
        .position(|known| known.name == fixture.name)
        .unwrap_or(FIXTURES.len());
    let series = format!("{CODEC_STUDY_UID}.{}", index + 1);
    let sop = format!("{series}.{frames}");
    let mut elements = vec![
        t(0x0008_0005, "CS", "ISO_IR 100"),
        t(0x0008_0016, "UI", "1.2.840.10008.5.1.4.1.1.2"),
        t(0x0008_0018, "UI", &sop),
        t(0x0008_0020, "DA", "20260101"),
        t(0x0008_0060, "CS", "CT"),
        t(
            0x0008_103E,
            "LO",
            &format!("{} {}", fixture.codec, fixture.name),
        ),
        t(0x0010_0010, "PN", PATIENT_NAME),
        t(0x0010_0020, "LO", PATIENT_ID),
        t(0x0020_000D, "UI", CODEC_STUDY_UID),
        t(0x0020_000E, "UI", &series),
        t(0x0020_0013, "IS", "1"),
        us(0x0028_0002, &[fixture.samples_per_pixel]),
        t(0x0028_0004, "CS", fixture.photometric),
        us(0x0028_0010, &[HEIGHT]),
        us(0x0028_0011, &[WIDTH]),
        us(0x0028_0100, &[fixture.bits_allocated]),
        us(0x0028_0101, &[fixture.bits_stored]),
        us(0x0028_0102, &[fixture.bits_stored - 1]),
        us(0x0028_0103, &[0]),
        Element {
            tag: 0x7FE0_0010,
            vr: "OB",
            value: Value::Encapsulated {
                offset_table,
                fragments,
            },
        },
    ];
    if frames > 1 {
        elements.push(t(0x0028_0008, "IS", &frames.to_string()));
    }
    if fixture.samples_per_pixel > 1 {
        elements.push(us(0x0028_0006, &[0]));
    }
    let mut object = Object { elements };
    object.sort_by_tag();
    let encoding = Encoding {
        explicit_vr: true,
        big_endian: false,
        deflated: false,
        transfer_syntax: fixture.transfer_syntax,
    };
    CorpusFile {
        name: format!("codecs/{}.dcm", fixture.name),
        bytes: encode(&object, &encoding),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixture_has_a_reference_of_its_size() {
        for fixture in &FIXTURES {
            assert_eq!(
                fixture.reference().len(),
                usize::from(WIDTH) * usize::from(HEIGHT) * usize::from(fixture.samples_per_pixel),
                "{}",
                fixture.name
            );
            assert!(!fixture.bytes.is_empty(), "{}", fixture.name);
        }
    }

    #[test]
    fn every_codec_of_the_requirement_has_a_fixture() {
        for codec in [
            "JPEG baseline",
            "JPEG lossless",
            "JPEG-LS",
            "JPEG 2000",
            "RLE",
        ] {
            assert!(FIXTURES.iter().any(|f| f.codec == codec), "{codec}");
        }
    }

    #[test]
    fn codec_images_parse_with_their_transfer_syntax() {
        for layout in [
            FrameLayout::OffsetTable,
            FrameLayout::EmptyTable,
            FrameLayout::Fragmented { table: true },
            FrameLayout::Fragmented { table: false },
        ] {
            let file = codec_image(fixture("j2k-16"), 3, layout);
            let parsed =
                sigiledit_dicom::parse_bytes(&file.bytes, sigiledit_dicom::LoadMode::HeaderFirst)
                    .unwrap();
            assert_eq!(parsed.transfer_syntax.uid, JPEG_2000_LOSSLESS);
            assert!(parsed.pixel_data.unwrap().encapsulated);
        }
    }
}
