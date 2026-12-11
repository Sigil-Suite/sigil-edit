// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! RLE Lossless (PS3.5 Annex G): a 64-byte header of segment offsets, then
//! one PackBits segment per byte of each sample, most significant byte
//! first, the samples of a colour pixel in turn (all of R's bytes, then
//! G's, then B's).

use super::bits::ByteReader;
use super::error::PixelError;
use super::frames::{Decoded, PixelParams};

/// The most segments a header may list.
const MAX_SEGMENTS: usize = 15;
/// The header's size: its segment count and fifteen offsets.
const HEADER_LEN: usize = 64;

/// Decodes one RLE frame to its samples, pixel by pixel.
pub fn decode(bytes: &[u8], params: &PixelParams) -> Result<Decoded, PixelError> {
    let pixels = params.pixels_per_frame();
    let samples = usize::from(params.samples_per_pixel);
    let bytes_per_sample = usize::from(params.bits_allocated / 8);
    let expected = samples * bytes_per_sample;

    let mut header = ByteReader::new(bytes);
    let count = header.u32_le()? as usize;
    if count != expected {
        return Err(PixelError::corrupt(format!(
            "{count} RLE segments where the header needs {expected}"
        )));
    }
    if count == 0 || count > MAX_SEGMENTS {
        return Err(PixelError::corrupt(format!("{count} RLE segments")));
    }
    let mut offsets = Vec::with_capacity(count);
    for _ in 0..MAX_SEGMENTS {
        offsets.push(header.u32_le()? as usize);
    }
    offsets.truncate(count);
    if offsets[0] != HEADER_LEN {
        return Err(PixelError::corrupt(
            "the first RLE segment does not follow the header",
        ));
    }

    let mut samples_out = vec![0u32; pixels * samples];
    for (index, &start) in offsets.iter().enumerate() {
        let end = offsets.get(index + 1).copied().unwrap_or(bytes.len());
        if start > end || end > bytes.len() {
            return Err(PixelError::corrupt("RLE segment offsets out of order"));
        }
        let segment = unpack(&bytes[start..end], pixels)?;
        let sample = index / bytes_per_sample;
        let shift = 8 * (bytes_per_sample - 1 - index % bytes_per_sample);
        for (pixel, &byte) in segment.iter().enumerate() {
            samples_out[pixel * samples + sample] |= u32::from(byte) << shift;
        }
    }
    Ok(Decoded::stored(samples_out))
}

/// One PackBits segment, decoded to exactly `len` bytes. Bytes after
/// those, such as the padding to even length, are ignored; a segment that
/// gives fewer is corrupt.
fn unpack(segment: &[u8], len: usize) -> Result<Vec<u8>, PixelError> {
    let mut out = Vec::with_capacity(len);
    let mut at = 0;
    while out.len() < len {
        let Some(&header) = segment.get(at) else {
            return Err(PixelError::corrupt(
                "an RLE segment ends before its frame does",
            ));
        };
        at += 1;
        let n = header as i8;
        if n >= 0 {
            let run = usize::from(header) + 1;
            let literal = segment.get(at..at + run).ok_or_else(|| {
                PixelError::corrupt("an RLE literal run past the end of its segment")
            })?;
            at += run;
            let room = len - out.len();
            out.extend_from_slice(&literal[..run.min(room)]);
        } else if n != -128 {
            let run = (1 - isize::from(n)) as usize;
            let &byte = segment.get(at).ok_or_else(|| {
                PixelError::corrupt("an RLE repeat run past the end of its segment")
            })?;
            at += 1;
            let room = len - out.len();
            out.resize(out.len() + run.min(room), byte);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Codec;
    use crate::pixels::FrameValues;
    use crate::pixels::frames::decode_frame;
    use crate::pixels::frames::tests::{fixture_params, params};
    use test_corpus::codecs::fixture;

    #[test]
    fn packbits_literal_repeat_and_no_op_runs() {
        // 2 literal bytes, a repeat of 3, a no-op, 1 literal.
        let segment = [1, 10, 11, 0xFE, 7, 0x80, 0, 9];
        assert_eq!(unpack(&segment, 6), Ok(vec![10, 11, 7, 7, 7, 9]));
        // Fewer bytes are enough; more are cut.
        assert_eq!(unpack(&segment, 3), Ok(vec![10, 11, 7]));
        assert!(matches!(unpack(&segment, 7), Err(PixelError::Corrupt(_))));
        assert!(matches!(unpack(&[5, 1], 6), Err(PixelError::Corrupt(_))));
        assert!(matches!(unpack(&[0xFE], 3), Err(PixelError::Corrupt(_))));
    }

    // @req-8.3: RLE decodes to the reference image, exactly.
    #[test]
    fn rle_frames_decode_to_their_reference_images() {
        for name in ["rle-16", "rle-rgb"] {
            let fixture = fixture(name);
            let frame = decode_frame(Codec::Rle, &fixture_params(fixture), fixture.bytes).unwrap();
            assert_eq!(frame.values.to_i64(), fixture.reference_i64(), "{name}");
            assert_eq!(frame.photometric, fixture.decoded_photometric, "{name}");
        }
    }

    // @req-8.3: the corpus's NM object, RLE with a Basic Offset Table,
    // decodes to the pixels the corpus encoded.
    #[test]
    fn the_corpus_nm_frames_decode_to_the_pixels_encoded() {
        let pixels: Vec<u16> = (0..256u32).map(|v| (v * 257) as u16).collect();
        let frame = test_corpus::codecs::rle_frame(&pixels);
        let decoded = decode_frame(Codec::Rle, &params(16, 16, 1, 16), &frame).unwrap();
        assert_eq!(decoded.values, FrameValues::U16(pixels));
    }

    #[test]
    fn a_header_that_does_not_fit_is_corrupt() {
        let fixture = fixture("rle-16");
        let p = fixture_params(fixture);
        // The wrong number of segments for 16-bit grey.
        let mut wrong = fixture.bytes.to_vec();
        wrong[0] = 3;
        assert!(matches!(decode(&wrong, &p), Err(PixelError::Corrupt(_))));
        // A first segment that is not at 64.
        let mut wrong = fixture.bytes.to_vec();
        wrong[4] = 60;
        assert!(matches!(decode(&wrong, &p), Err(PixelError::Corrupt(_))));
        // A second segment past the end.
        let mut wrong = fixture.bytes.to_vec();
        wrong[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(decode(&wrong, &p), Err(PixelError::Corrupt(_))));
        // A header cut short.
        assert_eq!(decode(&fixture.bytes[..10], &p), Err(PixelError::Truncated));
    }
}
