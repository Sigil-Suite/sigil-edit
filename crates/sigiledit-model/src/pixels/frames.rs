// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where each frame is in a Pixel Data value, so that any one frame can be
//! decoded on its own.
//!
//! - Native data: frame `n` is the `n`-th run of Rows × Columns × Samples
//!   per Pixel × Bits Allocated / 8 bytes ([`native_frame`]).
//! - Encapsulated data: the value is a Basic Offset Table and fragments
//!   ([`EncapsulatedFrames`]). A filled table gives where each frame's
//!   fragments start; with an empty one, each frame is one fragment when
//!   the counts match, and otherwise a frame starts at each fragment that
//!   starts a codestream (JPEG's SOI, JPEG 2000's SOC).

use std::borrow::Cow;
use std::ops::Range;

use sigiledit_dicom::{ByteOrder, DicomFile, Value};

use super::bits::ByteReader;
use super::codec::Codec;
use super::error::PixelError;
use super::{Frame, FrameValues, MAX_FRAME_SAMPLES};
use super::{jpeg, jpeg_lossless, jpeg_ls, jpeg2000, rle};

const SAMPLES_PER_PIXEL: u32 = 0x0028_0002;
const PHOTOMETRIC_INTERPRETATION: u32 = 0x0028_0004;
const PLANAR_CONFIGURATION: u32 = 0x0028_0006;
const NUMBER_OF_FRAMES: u32 = 0x0028_0008;
const ROWS: u32 = 0x0028_0010;
const COLUMNS: u32 = 0x0028_0011;
const BITS_ALLOCATED: u32 = 0x0028_0100;
const BITS_STORED: u32 = 0x0028_0101;
const PIXEL_REPRESENTATION: u32 = 0x0028_0103;

/// (FFFE,E000) Item, as its group and element read little endian.
const ITEM: (u16, u16) = (0xFFFE, 0xE000);
/// (FFFE,E0DD) Sequence Delimitation Item.
const SEQUENCE_DELIMITER: (u16, u16) = (0xFFFE, 0xE0DD);

/// What decoding a frame needs from the file's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelParams {
    /// Rows (0028,0010).
    pub rows: u16,
    /// Columns (0028,0011).
    pub columns: u16,
    /// Samples per Pixel (0028,0002): 1 or 3.
    pub samples_per_pixel: u16,
    /// Bits Allocated (0028,0100): 8, 16 or 32.
    pub bits_allocated: u16,
    /// Bits Stored (0028,0101); Bits Allocated when absent.
    pub bits_stored: u16,
    /// Pixel Representation (0028,0103) is 1: two's complement.
    pub signed: bool,
    /// Planar Configuration (0028,0006): 1 when a colour frame's samples
    /// are stored plane by plane; 0 when absent.
    pub planar_configuration: u16,
    /// Number of Frames (0028,0008); 1 when absent.
    pub frames: usize,
    /// Photometric Interpretation (0028,0004), without padding.
    pub photometric: String,
    /// The byte order of native pixel data: the body's.
    pub byte_order: ByteOrder,
}

impl PixelParams {
    /// The parameters of `file`'s pixels, from its header as it is now.
    /// Fails, naming the attribute, when one the pixels need is missing or
    /// unusable, and when they are of a kind no decoder takes.
    pub fn from_file(file: &DicomFile) -> Result<Self, PixelError> {
        let order = file.transfer_syntax.byte_order;
        let us = |tag: u32| -> Option<u16> {
            let element = file.body.get(tag)?;
            let Value::Bytes(bytes) = &element.value else {
                return None;
            };
            let pair = [*bytes.first()?, *bytes.get(1)?];
            Some(match order {
                ByteOrder::Little => u16::from_le_bytes(pair),
                ByteOrder::Big => u16::from_be_bytes(pair),
            })
        };
        let text = |tag: u32| -> Option<String> {
            let Value::Bytes(bytes) = &file.body.get(tag)?.value else {
                return None;
            };
            Some(
                String::from_utf8_lossy(bytes)
                    .trim_matches(|c: char| c == '\0' || c == ' ')
                    .to_owned(),
            )
        };
        let required = |tag: u32, name: &str| {
            us(tag)
                .filter(|&value| value > 0)
                .ok_or_else(|| PixelError::MissingAttribute(name.to_owned()))
        };

        let rows = required(ROWS, "Rows (0028,0010)")?;
        let columns = required(COLUMNS, "Columns (0028,0011)")?;
        let samples_per_pixel = required(SAMPLES_PER_PIXEL, "Samples per Pixel (0028,0002)")?;
        if samples_per_pixel != 1 && samples_per_pixel != 3 {
            return Err(PixelError::UnsupportedEncoding(format!(
                "{samples_per_pixel} samples per pixel"
            )));
        }
        let bits_allocated = required(BITS_ALLOCATED, "Bits Allocated (0028,0100)")?;
        if bits_allocated == 1 {
            return Err(PixelError::UnsupportedEncoding(
                "1-bit pixel data".to_owned(),
            ));
        }
        if ![8, 16, 32].contains(&bits_allocated) {
            return Err(PixelError::MissingAttribute(
                "Bits Allocated (0028,0100)".to_owned(),
            ));
        }
        let bits_stored = us(BITS_STORED).unwrap_or(bits_allocated);
        if bits_stored == 0 || bits_stored > bits_allocated {
            return Err(PixelError::MissingAttribute(
                "Bits Stored (0028,0101)".to_owned(),
            ));
        }
        let frames = match text(NUMBER_OF_FRAMES) {
            None => 1,
            Some(text) if text.is_empty() => 1,
            Some(text) => text
                .parse::<usize>()
                .ok()
                .filter(|&frames| frames > 0)
                .ok_or_else(|| {
                    PixelError::MissingAttribute("Number of Frames (0028,0008)".to_owned())
                })?,
        };
        let params = PixelParams {
            rows,
            columns,
            samples_per_pixel,
            bits_allocated,
            bits_stored,
            signed: us(PIXEL_REPRESENTATION) == Some(1),
            planar_configuration: us(PLANAR_CONFIGURATION).unwrap_or(0),
            frames,
            photometric: text(PHOTOMETRIC_INTERPRETATION).unwrap_or_default(),
            byte_order: order,
        };
        if params.samples_per_frame() > MAX_FRAME_SAMPLES {
            return Err(PixelError::UnsupportedEncoding(format!(
                "a frame of {} × {} pixels",
                params.columns, params.rows
            )));
        }
        Ok(params)
    }

    /// Rows × Columns.
    pub fn pixels_per_frame(&self) -> usize {
        usize::from(self.rows) * usize::from(self.columns)
    }

    /// Rows × Columns × Samples per Pixel.
    pub fn samples_per_frame(&self) -> usize {
        self.pixels_per_frame() * usize::from(self.samples_per_pixel)
    }

    /// The bytes of one native frame.
    pub fn native_frame_len(&self) -> usize {
        self.samples_per_frame() * usize::from(self.bits_allocated / 8)
    }
}

/// What a decoder gives for one frame: every sample, pixel by pixel, as
/// stored but not yet masked to Bits Stored, and the Photometric
/// Interpretation when the codec converted the colour itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// Rows × Columns × Samples per Pixel samples. A signed sample is its
    /// two's complement bits.
    pub samples: Vec<u32>,
    /// `Some("RGB")` when the codec turned YBR into RGB.
    pub photometric: Option<&'static str>,
}

impl Decoded {
    /// Samples as stored, in the file's colour space.
    pub fn stored(samples: Vec<u32>) -> Self {
        Decoded {
            samples,
            photometric: None,
        }
    }
}

/// Frame `index` of native (uncompressed) Pixel Data `value`. Fails with
/// [`PixelError::Truncated`] when the value is too short to hold it.
pub fn native_frame(params: &PixelParams, value: &[u8], index: usize) -> Result<Frame, PixelError> {
    let len = params.native_frame_len();
    let start = index.checked_mul(len).ok_or(PixelError::Truncated)?;
    let end = start.checked_add(len).ok_or(PixelError::Truncated)?;
    let bytes = value.get(start..end).ok_or(PixelError::Truncated)?;
    finish(params, decode_native(params, bytes)?)
}

/// The samples of one native frame, from the start of `bytes`.
/// Bytes past its length, such as an encapsulated frame's padding, are
/// ignored.
fn decode_native(params: &PixelParams, bytes: &[u8]) -> Result<Decoded, PixelError> {
    let bytes = bytes
        .get(..params.native_frame_len())
        .ok_or(PixelError::Truncated)?;
    let big = params.byte_order == ByteOrder::Big;
    let samples: Vec<u32> = match params.bits_allocated {
        8 => bytes.iter().map(|&b| u32::from(b)).collect(),
        16 => bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| {
                u32::from(if big {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                })
            })
            .collect(),
        _ => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| {
                if big {
                    u32::from_be_bytes(word)
                } else {
                    u32::from_le_bytes(word)
                }
            })
            .collect(),
    };
    let samples = if params.samples_per_pixel > 1 && params.planar_configuration == 1 {
        interleave(&samples, usize::from(params.samples_per_pixel))
    } else {
        samples
    };
    Ok(Decoded::stored(samples))
}

/// Planes (all of the first sample, then all of the second…) turned into
/// pixels, the samples of each together.
pub(crate) fn interleave<T: Copy>(planes: &[T], samples_per_pixel: usize) -> Vec<T> {
    let pixels = planes.len() / samples_per_pixel.max(1);
    (0..pixels)
        .flat_map(|pixel| (0..samples_per_pixel).map(move |s| planes[s * pixels + pixel]))
        .collect()
}

/// Decodes one frame's bytes with `codec`: for native data, the frame's
/// own bytes; for encapsulated data, its fragments joined.
///
/// A JPEG, JPEG-LS or JPEG 2000 frame must end with its end marker (EOI or
/// EOC, both `FF D9`), padding aside: one that does not was cut short, and
/// is [`PixelError::Truncated`] rather than shown in part, as a JPEG 2000
/// decoder would.
pub fn decode_frame(codec: Codec, params: &PixelParams, bytes: &[u8]) -> Result<Frame, PixelError> {
    let ends = |bytes: &[u8]| {
        let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        bytes[..end].ends_with(&[0xFF, 0xD9])
    };
    if matches!(
        codec,
        Codec::JpegBaseline | Codec::JpegLossless | Codec::JpegLs | Codec::Jpeg2000
    ) && !ends(bytes)
    {
        return Err(PixelError::Truncated);
    }
    let decoded = match codec {
        Codec::Native | Codec::EncapsulatedNative => decode_native(params, bytes)?,
        Codec::Rle => rle::decode(bytes, params)?,
        Codec::JpegBaseline => jpeg::decode(bytes, params)?,
        Codec::JpegLossless => jpeg_lossless::decode(bytes, params)?,
        Codec::JpegLs => jpeg_ls::decode(bytes, params)?,
        Codec::Jpeg2000 => jpeg2000::decode(bytes, params)?,
    };
    finish(params, decoded)
}

/// A [`Frame`] of `decoded`'s samples, masked to Bits Stored and sign
/// extended where they are signed.
fn finish(params: &PixelParams, decoded: Decoded) -> Result<Frame, PixelError> {
    if decoded.samples.len() != params.samples_per_frame() {
        return Err(PixelError::corrupt(format!(
            "{} samples decoded where the header has {}",
            decoded.samples.len(),
            params.samples_per_frame()
        )));
    }
    let bits = u32::from(params.bits_stored);
    let mask = if bits >= 32 {
        u32::MAX
    } else {
        (1u32 << bits) - 1
    };
    let signed = |raw: u32| -> i32 {
        let value = raw & mask;
        if bits < 32 && value & (1 << (bits - 1)) != 0 {
            (value | !mask) as i32
        } else {
            value as i32
        }
    };
    let samples = decoded.samples;
    let values = match (params.bits_allocated <= 16, params.signed) {
        (true, false) => FrameValues::U16(samples.iter().map(|&v| (v & mask) as u16).collect()),
        (true, true) => FrameValues::I16(samples.iter().map(|&v| signed(v) as i16).collect()),
        (false, false) => FrameValues::U32(samples.iter().map(|&v| v & mask).collect()),
        (false, true) => FrameValues::I32(samples.iter().map(|&v| signed(v)).collect()),
    };
    Ok(Frame {
        rows: params.rows,
        columns: params.columns,
        samples_per_pixel: params.samples_per_pixel,
        photometric: decoded
            .photometric
            .map(str::to_owned)
            .unwrap_or_else(|| params.photometric.clone()),
        values,
    })
}

/// The frames of an encapsulated Pixel Data value: its fragments, and
/// which of them each frame is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncapsulatedFrames<'a> {
    fragments: Vec<&'a [u8]>,
    frames: Vec<Range<usize>>,
}

impl<'a> EncapsulatedFrames<'a> {
    /// Splits `value`, the raw encapsulated value from its first item
    /// header through the sequence delimiter, into `frames` frames for
    /// `codec`.
    pub fn parse(value: &'a [u8], frames: usize, codec: Codec) -> Result<Self, PixelError> {
        let mut reader = ByteReader::new(value);
        let mut items: Vec<&'a [u8]> = Vec::new();
        loop {
            let tag = (reader.u16_le()?, reader.u16_le()?);
            let length = reader.u32_le()?;
            if tag == SEQUENCE_DELIMITER {
                break;
            }
            if tag != ITEM {
                return Err(PixelError::corrupt(format!(
                    "({:04X},{:04X}) where a fragment's item should be",
                    tag.0, tag.1
                )));
            }
            if length == u32::MAX {
                return Err(PixelError::corrupt("a fragment of undefined length"));
            }
            items.push(reader.take(length as usize)?);
        }
        let Some((&table, fragments)) = items.split_first() else {
            return Err(PixelError::corrupt("no Basic Offset Table"));
        };
        if fragments.is_empty() {
            return Err(PixelError::corrupt("no fragments"));
        }
        let fragments = fragments.to_vec();
        let ranges = if table.is_empty() {
            Self::without_table(&fragments, frames, codec)?
        } else {
            Self::from_table(table, &fragments, frames)?
        };
        Ok(EncapsulatedFrames {
            fragments,
            frames: ranges,
        })
    }

    /// The fragments of each frame, from a filled Basic Offset Table: each
    /// offset is from the first fragment's item header, and must be where
    /// a fragment's item starts.
    fn from_table(
        table: &[u8],
        fragments: &[&[u8]],
        frames: usize,
    ) -> Result<Vec<Range<usize>>, PixelError> {
        if !table.len().is_multiple_of(4) {
            return Err(PixelError::corrupt(
                "a Basic Offset Table that is not whole offsets",
            ));
        }
        let offsets: Vec<u64> = table
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| u64::from(u32::from_le_bytes(word)))
            .collect();
        if offsets.len() != frames {
            return Err(PixelError::corrupt(format!(
                "the Basic Offset Table has {} offsets for {frames} frames",
                offsets.len()
            )));
        }
        let mut starts = Vec::with_capacity(fragments.len());
        let mut at = 0u64;
        for fragment in fragments {
            starts.push(at);
            at += 8 + fragment.len() as u64;
        }
        let mut first = Vec::with_capacity(frames);
        for offset in offsets {
            let index = starts.binary_search(&offset).map_err(|_| {
                PixelError::corrupt(format!(
                    "a Basic Offset Table offset, {offset}, that is not a fragment's start"
                ))
            })?;
            if first.last().is_some_and(|&last| index <= last) {
                return Err(PixelError::corrupt(
                    "Basic Offset Table offsets that do not increase",
                ));
            }
            first.push(index);
        }
        if first.first() != Some(&0) {
            return Err(PixelError::corrupt(
                "a Basic Offset Table whose first offset is not 0",
            ));
        }
        Ok(ranges(&first, fragments.len()))
    }

    /// The fragments of each frame with an empty Basic Offset Table.
    fn without_table(
        fragments: &[&[u8]],
        frames: usize,
        codec: Codec,
    ) -> Result<Vec<Range<usize>>, PixelError> {
        if frames == 1 {
            return Ok(std::iter::once(0..fragments.len()).collect());
        }
        if fragments.len() == frames {
            return Ok((0..frames).map(|i| i..i + 1).collect());
        }
        let starts_frame = |fragment: &[u8]| match codec {
            Codec::JpegBaseline | Codec::JpegLossless | Codec::JpegLs => {
                fragment.starts_with(&[0xFF, 0xD8])
            }
            Codec::Jpeg2000 => {
                fragment.starts_with(&[0xFF, 0x4F, 0xFF, 0x51])
                    || fragment.starts_with(b"\x00\x00\x00\x0CjP  ")
            }
            Codec::Native | Codec::EncapsulatedNative | Codec::Rle => false,
        };
        let first: Vec<usize> = fragments
            .iter()
            .enumerate()
            .filter(|(_, fragment)| starts_frame(fragment))
            .map(|(index, _)| index)
            .collect();
        if first.len() != frames || first.first() != Some(&0) {
            return Err(PixelError::corrupt(format!(
                "{} fragments, and no way to tell which of them are each of {frames} frames",
                fragments.len()
            )));
        }
        Ok(ranges(&first, fragments.len()))
    }

    /// How many frames there are.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The bytes of frame `index`: its one fragment, or its fragments
    /// joined. `None` past the last frame.
    pub fn frame(&self, index: usize) -> Option<Cow<'a, [u8]>> {
        let range = self.frames.get(index)?.clone();
        let parts = &self.fragments[range];
        Some(match parts {
            [one] => Cow::Borrowed(*one),
            _ => Cow::Owned(parts.concat()),
        })
    }
}

/// The fragment ranges of frames whose first fragments are `first`, in
/// order, out of `count` fragments.
fn ranges(first: &[usize], count: usize) -> Vec<Range<usize>> {
    first
        .iter()
        .enumerate()
        .map(|(i, &start)| start..first.get(i + 1).copied().unwrap_or(count))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sigiledit_dicom::{LoadMode, parse_bytes};

    pub(crate) fn params(rows: u16, columns: u16, spp: u16, bits: u16) -> PixelParams {
        PixelParams {
            rows,
            columns,
            samples_per_pixel: spp,
            bits_allocated: bits,
            bits_stored: bits,
            signed: false,
            planar_configuration: 0,
            frames: 1,
            photometric: if spp == 1 { "MONOCHROME2" } else { "RGB" }.to_owned(),
            byte_order: ByteOrder::Little,
        }
    }

    /// The header of `fixture`'s image.
    pub(crate) fn fixture_params(fixture: &test_corpus::codecs::CodecFixture) -> PixelParams {
        let p = fixture.params();
        PixelParams {
            bits_stored: p.bits_stored,
            photometric: fixture.photometric.to_owned(),
            ..params(p.rows, p.columns, p.samples_per_pixel, p.bits_allocated)
        }
    }

    #[test]
    fn native_frames_are_found_by_their_size() {
        // 8 bit: 2 × 2, three frames.
        let p = params(2, 2, 1, 8);
        let value: Vec<u8> = (0..12).collect();
        assert_eq!(
            native_frame(&p, &value, 2).unwrap().values,
            FrameValues::U16(vec![8, 9, 10, 11])
        );
        // 16 bit, little and big endian.
        let p = params(1, 2, 1, 16);
        let value = [1, 0, 2, 0, 3, 0, 0, 4];
        assert_eq!(
            native_frame(&p, &value, 1).unwrap().values,
            FrameValues::U16(vec![3, 0x0400])
        );
        let big = PixelParams {
            byte_order: ByteOrder::Big,
            ..p.clone()
        };
        assert_eq!(
            native_frame(&big, &value, 1).unwrap().values,
            FrameValues::U16(vec![0x0300, 4])
        );
        // 32 bit, as RT Dose stores it.
        let p = params(1, 1, 1, 32);
        let value = [0, 0, 0, 0, 0x78, 0x56, 0x34, 0x12];
        assert_eq!(
            native_frame(&p, &value, 1).unwrap().values,
            FrameValues::U32(vec![0x1234_5678])
        );
    }

    #[test]
    fn colour_frames_come_out_pixel_by_pixel_whatever_the_planar_configuration() {
        let p = params(1, 2, 3, 8);
        let pixels = [1, 2, 3, 4, 5, 6];
        let frame = native_frame(&p, &pixels, 0).unwrap();
        assert_eq!(frame.values, FrameValues::U16(vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(frame.photometric, "RGB");
        let planar = PixelParams {
            planar_configuration: 1,
            ..p
        };
        let planes = [1, 4, 2, 5, 3, 6];
        assert_eq!(
            native_frame(&planar, &planes, 0).unwrap().values,
            FrameValues::U16(vec![1, 2, 3, 4, 5, 6])
        );
    }

    #[test]
    fn values_are_masked_to_bits_stored_and_sign_extended() {
        let p = PixelParams {
            bits_stored: 12,
            ..params(1, 3, 1, 16)
        };
        // An overlay bit above bit 11 is dropped.
        let value = [0xFF, 0xFF, 0x00, 0x08, 0x01, 0x00];
        assert_eq!(
            native_frame(&p, &value, 0).unwrap().values,
            FrameValues::U16(vec![0x0FFF, 0x0800, 1])
        );
        let signed = PixelParams { signed: true, ..p };
        assert_eq!(
            native_frame(&signed, &value, 0).unwrap().values,
            FrameValues::I16(vec![-1, -2048, 1])
        );
        let p = PixelParams {
            signed: true,
            ..params(1, 1, 1, 32)
        };
        assert_eq!(
            native_frame(&p, &[0xFE, 0xFF, 0xFF, 0xFF], 0)
                .unwrap()
                .values,
            FrameValues::I32(vec![-2])
        );
    }

    #[test]
    fn a_short_native_value_is_truncated() {
        // 2 × 2 at 16 bits: 8 bytes a frame.
        let p = params(2, 2, 1, 16);
        let value = vec![0; 7];
        assert_eq!(native_frame(&p, &value, 0), Err(PixelError::Truncated));
        let value = vec![0; 15];
        assert!(native_frame(&p, &value, 0).is_ok());
        assert_eq!(native_frame(&p, &value, 1), Err(PixelError::Truncated));
        assert_eq!(
            native_frame(&p, &value, usize::MAX),
            Err(PixelError::Truncated)
        );
    }

    /// An encapsulated value: the table's offsets, then each fragment.
    pub(crate) fn encapsulated(table: &[u32], fragments: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0xFE, 0xFF, 0x00, 0xE0];
        out.extend(((table.len() * 4) as u32).to_le_bytes());
        table.iter().for_each(|o| out.extend(o.to_le_bytes()));
        for fragment in fragments {
            out.extend([0xFE, 0xFF, 0x00, 0xE0]);
            out.extend((fragment.len() as u32).to_le_bytes());
            out.extend(*fragment);
        }
        out.extend([0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0]);
        out
    }

    fn frames_of(value: &[u8], frames: usize, codec: Codec) -> Vec<Vec<u8>> {
        let split = EncapsulatedFrames::parse(value, frames, codec).unwrap();
        (0..split.len())
            .map(|i| split.frame(i).unwrap().into_owned())
            .collect()
    }

    #[test]
    fn a_filled_offset_table_gives_each_frames_fragments() {
        let a: &[u8] = &[0xFF, 0xD8, 1, 2];
        let b: &[u8] = &[3, 4];
        let c: &[u8] = &[0xFF, 0xD8, 5, 6];
        // Frame 0 is fragments a and b; frame 1 is c.
        let value = encapsulated(&[0, 8 + 4 + 8 + 2], &[a, b, c]);
        assert_eq!(
            frames_of(&value, 2, Codec::JpegBaseline),
            vec![vec![0xFF, 0xD8, 1, 2, 3, 4], vec![0xFF, 0xD8, 5, 6]]
        );
        let split = EncapsulatedFrames::parse(&value, 2, Codec::JpegBaseline).unwrap();
        assert!(matches!(split.frame(1), Some(Cow::Borrowed(_))));
        assert_eq!(split.frame(2), None);
    }

    #[test]
    fn an_offset_table_that_does_not_fit_is_corrupt() {
        let a: &[u8] = &[1, 2];
        for (table, frames) in [
            (vec![0, 5], 2),   // not a fragment's start
            (vec![0], 2),      // too few offsets
            (vec![10, 0], 2),  // not increasing
            (vec![10, 10], 2), // the same fragment twice
            (vec![10], 1),     // not starting at 0
        ] {
            let value = encapsulated(&table, &[a, a]);
            assert!(
                matches!(
                    EncapsulatedFrames::parse(&value, frames, Codec::Rle),
                    Err(PixelError::Corrupt(_))
                ),
                "{table:?}"
            );
        }
    }

    #[test]
    fn with_an_empty_table_fragments_are_frames_or_split_at_each_codestream() {
        let a: &[u8] = &[0xFF, 0xD8, 1, 2];
        let b: &[u8] = &[3, 4];
        let c: &[u8] = &[0xFF, 0xD8, 5, 6];
        // One frame: every fragment.
        let value = encapsulated(&[], &[a, b, c]);
        assert_eq!(
            frames_of(&value, 1, Codec::JpegLs),
            vec![[a, b, c].concat()]
        );
        // As many fragments as frames: one each.
        assert_eq!(frames_of(&value, 3, Codec::Rle).len(), 3);
        // Two frames in three fragments: split at each SOI.
        assert_eq!(
            frames_of(&value, 2, Codec::JpegLossless),
            vec![[a, b].concat(), c.to_vec()]
        );
        // JPEG 2000 starts with SOC and SIZ.
        let j: &[u8] = &[0xFF, 0x4F, 0xFF, 0x51];
        let value = encapsulated(&[], &[j, b, j]);
        assert_eq!(frames_of(&value, 2, Codec::Jpeg2000).len(), 2);
        // RLE has no marker to split at.
        assert!(matches!(
            EncapsulatedFrames::parse(&value, 2, Codec::Rle),
            Err(PixelError::Corrupt(_))
        ));
    }

    #[test]
    fn a_broken_item_stream_fails_without_panicking() {
        let value = encapsulated(&[], &[&[1, 2]]);
        for end in 0..value.len() {
            assert!(
                EncapsulatedFrames::parse(&value[..end], 1, Codec::Rle).is_err(),
                "{end}"
            );
        }
        let mut wrong_tag = value.clone();
        wrong_tag[8] = 0;
        assert!(matches!(
            EncapsulatedFrames::parse(&wrong_tag, 1, Codec::Rle),
            Err(PixelError::Corrupt(_))
        ));
        let mut huge = value.clone();
        huge[12..16].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert_eq!(
            EncapsulatedFrames::parse(&huge, 1, Codec::Rle),
            Err(PixelError::Truncated)
        );
        let empty = encapsulated(&[], &[]);
        assert!(EncapsulatedFrames::parse(&empty, 1, Codec::Rle).is_err());
    }

    #[test]
    fn params_come_from_the_header() {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = |name: &str| {
            let bytes = &corpus.files.iter().find(|f| f.name == name).unwrap().bytes;
            parse_bytes(bytes, LoadMode::HeaderFirst).unwrap()
        };
        let ct = PixelParams::from_file(&file("good/ct-1.dcm")).unwrap();
        assert_eq!((ct.rows, ct.columns, ct.frames), (16, 16, 1));
        assert_eq!(
            (ct.bits_allocated, ct.bits_stored, ct.signed),
            (16, 12, false)
        );
        assert_eq!(ct.photometric, "MONOCHROME2");
        let pet = PixelParams::from_file(&file("good/pet-1.dcm")).unwrap();
        assert_eq!(pet.byte_order, ByteOrder::Big);
        let nm = PixelParams::from_file(&file("good/nm.dcm")).unwrap();
        assert_eq!(nm.frames, 2);
        let dose = PixelParams::from_file(&file("good/rtdose.dcm")).unwrap();
        assert_eq!(dose.frames, 2);
    }

    #[test]
    fn a_missing_or_unusable_attribute_is_named() {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let bytes = &corpus
            .files
            .iter()
            .find(|f| f.name == "good/ct-1.dcm")
            .unwrap()
            .bytes;
        let good = parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
        let without = |tag: u32| {
            let mut file = good.clone();
            file.body.elements.retain(|e| e.tag != tag);
            PixelParams::from_file(&file)
        };
        assert_eq!(
            without(ROWS),
            Err(PixelError::MissingAttribute("Rows (0028,0010)".into()))
        );
        assert_eq!(
            without(BITS_ALLOCATED),
            Err(PixelError::MissingAttribute(
                "Bits Allocated (0028,0100)".into()
            ))
        );
        // Bits Stored defaults to Bits Allocated.
        assert_eq!(without(BITS_STORED).unwrap().bits_stored, 16);

        let with = |tag: u32, bytes: &[u8]| {
            let mut file = good.clone();
            let element = file
                .body
                .elements
                .iter_mut()
                .find(|e| e.tag == tag)
                .unwrap();
            element.value = Value::Bytes(bytes.to_vec());
            PixelParams::from_file(&file)
        };
        assert_eq!(
            with(BITS_ALLOCATED, &[1, 0]),
            Err(PixelError::UnsupportedEncoding("1-bit pixel data".into()))
        );
        assert_eq!(
            with(SAMPLES_PER_PIXEL, &[4, 0]),
            Err(PixelError::UnsupportedEncoding(
                "4 samples per pixel".into()
            ))
        );
        assert_eq!(
            with(BITS_STORED, &[17, 0]),
            Err(PixelError::MissingAttribute(
                "Bits Stored (0028,0101)".into()
            ))
        );
        assert_eq!(
            with(ROWS, &[0, 0]),
            Err(PixelError::MissingAttribute("Rows (0028,0010)".into()))
        );
        let huge = {
            let mut file = good.clone();
            for e in file.body.elements.iter_mut() {
                if e.tag == ROWS || e.tag == COLUMNS {
                    e.value = Value::Bytes(vec![0xFF, 0xFF]);
                }
            }
            PixelParams::from_file(&file)
        };
        assert!(matches!(huge, Err(PixelError::UnsupportedEncoding(_))));
    }
}
