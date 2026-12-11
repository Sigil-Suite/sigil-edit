// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! JPEG 2000, lossless and lossy, through `hayro-jpeg2000`: a pure-Rust,
//! memory-safe decoder that builds for the web (requirement 1.16). It
//! decodes each component at its own precision; this module checks the
//! size against the header, rounds the samples and, for a component the
//! codestream marks signed, undoes the level shift the decoder applies to
//! every component. A colour transform in the codestream (YBR_RCT,
//! YBR_ICT) is undone by the decoder, so colour comes out as RGB.

use hayro_jpeg2000::{DecodeSettings, DecoderContext, Image};

use super::error::PixelError;
use super::frames::{Decoded, PixelParams};

/// A raw codestream's start: SOC, then SIZ.
const CODESTREAM: [u8; 4] = [0xFF, 0x4F, 0xFF, 0x51];

/// Decodes one JPEG 2000 frame to its samples, pixel by pixel.
pub fn decode(bytes: &[u8], params: &PixelParams) -> Result<Decoded, PixelError> {
    let settings = DecodeSettings {
        resolve_palette_indices: false,
        strict: true,
        ..DecodeSettings::default()
    };
    let image = Image::new(bytes, &settings)
        .map_err(|error| PixelError::corrupt(format!("JPEG 2000: {error}")))?;
    if (image.width(), image.height()) != (u32::from(params.columns), u32::from(params.rows)) {
        return Err(PixelError::corrupt(format!(
            "a JPEG 2000 frame of {} × {} pixels in an image of {} × {}",
            image.width(),
            image.height(),
            params.columns,
            params.rows
        )));
    }
    let signed = signed_components(bytes);
    let mut context = DecoderContext::default();
    let decoded = image
        .decode(&mut context)
        .map_err(|error| PixelError::corrupt(format!("JPEG 2000: {error}")))?;
    let components = decoded.components();
    let count = usize::from(params.samples_per_pixel);
    if components.len() != count {
        return Err(PixelError::corrupt(format!(
            "a JPEG 2000 frame of {} components in an image of {count} samples per pixel",
            components.len()
        )));
    }
    let pixels = params.pixels_per_frame();
    let mut samples = vec![0u32; pixels * count];
    for (c, component) in components.iter().enumerate() {
        let values = component.samples();
        if values.len() != pixels {
            return Err(PixelError::UnsupportedEncoding(
                "subsampled JPEG 2000 components".to_owned(),
            ));
        }
        let depth = u32::from(component.bit_depth()).clamp(1, 32);
        let max = (1u64 << depth) - 1;
        let shift = if signed.get(c).copied().unwrap_or(false) {
            1i64 << (depth - 1)
        } else {
            0
        };
        for (pixel, &value) in values.iter().enumerate() {
            let unsigned = (value.round() as i64).clamp(0, max as i64);
            // A signed sample's two's complement bits.
            samples[pixel * count + c] = (unsigned - shift) as u32;
        }
    }
    let converts = count == 3 && params.photometric.starts_with("YBR");
    Ok(Decoded {
        samples,
        photometric: converts.then_some("RGB"),
    })
}

/// Which components a raw codestream's SIZ marks signed (the top bit of
/// each component's Ssiz). Empty when `bytes` is not a raw codestream,
/// whose components are then taken as unsigned.
fn signed_components(bytes: &[u8]) -> Vec<bool> {
    // SOC, SIZ, Lsiz, Rsiz, eight 32-bit sizes and offsets, Csiz.
    const COUNT: usize = 4 + 2 + 2 + 32;
    if !bytes.starts_with(&CODESTREAM) {
        return Vec::new();
    }
    let Some(count) = bytes.get(COUNT..COUNT + 2) else {
        return Vec::new();
    };
    let count = usize::from(u16::from_be_bytes([count[0], count[1]]));
    (0..count)
        .map_while(|c| bytes.get(COUNT + 2 + 3 * c))
        .map(|ssiz| ssiz & 0x80 != 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Codec;
    use crate::pixels::frames::decode_frame;
    use crate::pixels::frames::tests::fixture_params;
    use test_corpus::codecs::{J2K_TOLERANCE, fixture};

    // @req-8.3: JPEG 2000 decodes to the reference image: lossless 16-bit
    // grey and colour exactly, lossy within OpenJPEG's rounding.
    #[test]
    fn jpeg_2000_frames_decode_to_their_reference_images() {
        for name in ["j2k-16", "j2k-rgb", "j2k-lossy"] {
            let fixture = fixture(name);
            let frame =
                decode_frame(Codec::Jpeg2000, &fixture_params(fixture), fixture.bytes).unwrap();
            assert_eq!(frame.photometric, fixture.decoded_photometric, "{name}");
            let difference = fixture.largest_difference(&frame.values.to_i64());
            let tolerance = if fixture.tolerance > 0 {
                J2K_TOLERANCE
            } else {
                0
            };
            assert!(
                difference.is_some_and(|d| d <= tolerance),
                "{name}: {difference:?}"
            );
        }
    }

    #[test]
    fn a_signed_component_is_shifted_back() {
        let fixture = fixture("j2k-16");
        assert_eq!(signed_components(fixture.bytes), vec![false]);
        // The same codestream marked signed: each sample comes out less
        // 2^15, as its two's complement bits.
        let mut bytes = fixture.bytes.to_vec();
        bytes[42] |= 0x80;
        assert_eq!(signed_components(&bytes), vec![true]);
        let mut params = fixture_params(fixture);
        params.signed = true;
        let frame = decode_frame(Codec::Jpeg2000, &params, &bytes).unwrap();
        let expected: Vec<i64> = fixture.reference_i64().iter().map(|&v| v - 32768).collect();
        assert_eq!(frame.values.to_i64(), expected);
        assert!(signed_components(b"not a codestream").is_empty());
    }

    #[test]
    fn a_frame_of_another_size_is_corrupt() {
        let fixture = fixture("j2k-16");
        let mut params = fixture_params(fixture);
        params.rows += 1;
        assert!(matches!(
            decode(fixture.bytes, &params),
            Err(PixelError::Corrupt(_))
        ));
        let mut params = fixture_params(fixture);
        params.samples_per_pixel = 3;
        assert!(matches!(
            decode(fixture.bytes, &params),
            Err(PixelError::Corrupt(_))
        ));
    }
}
