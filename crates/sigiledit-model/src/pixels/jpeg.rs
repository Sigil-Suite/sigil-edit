// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! JPEG with the DCT, Baseline (Process 1) and Extended (Process 2 & 4)
//! with 8-bit samples, through `jpeg-decoder`. Colour stored as YBR is
//! turned into RGB, as the codec defines; colour stored as RGB is kept.
//! 12-bit lossy JPEG has no decoder.
//!
//! A frame marked with a JPEG syntax but coded lossless (SOF3), as some
//! writers do, goes to [`super::jpeg_lossless`].
//!
//! Like libjpeg, `jpeg-decoder` fills in blocks whose data is missing
//! rather than failing. So a sequential frame's entropy-coded data is
//! first walked block by block ([`check_sequential`]), and one that runs
//! out before its last block, or holds a code no table has, is refused.

use jpeg_decoder::{ColorTransform, Decoder, Error, PixelFormat, UnsupportedFeature};

use super::bits::{ByteReader, next_marker, segment};
use super::error::PixelError;
use super::frames::{Decoded, PixelParams};
use super::jpeg_lossless::{self, BitReader, Huffman};

/// Decodes one JPEG frame to its samples, pixel by pixel.
pub fn decode(bytes: &[u8], params: &PixelParams) -> Result<Decoded, PixelError> {
    if jpeg_lossless::is_lossless(bytes) {
        return jpeg_lossless::decode(bytes, params);
    }
    check_sequential(bytes)?;
    let mut decoder = Decoder::new(bytes);
    decoder.read_info().map_err(error)?;
    let info = decoder
        .info()
        .ok_or_else(|| PixelError::corrupt("no JPEG frame header"))?;
    if (info.width, info.height) != (params.columns, params.rows) {
        return Err(PixelError::corrupt(format!(
            "a JPEG frame of {} × {} pixels in an image of {} × {}",
            info.width, info.height, params.columns, params.rows
        )));
    }
    let samples = match info.pixel_format {
        PixelFormat::L8 => 1,
        PixelFormat::RGB24 => 3,
        PixelFormat::L16 | PixelFormat::CMYK32 => {
            return Err(PixelError::UnsupportedEncoding(format!(
                "JPEG of pixel format {:?}",
                info.pixel_format
            )));
        }
    };
    if samples != params.samples_per_pixel {
        return Err(PixelError::corrupt(format!(
            "a JPEG frame of {samples} components in an image of {} samples per pixel",
            params.samples_per_pixel
        )));
    }
    let converts = samples == 3 && params.photometric.starts_with("YBR");
    if samples == 3 {
        decoder.set_color_transform(if converts {
            ColorTransform::YCbCr
        } else {
            ColorTransform::None
        });
    }
    decoder.set_max_decoding_buffer_size(params.samples_per_frame());
    let pixels = decoder.decode().map_err(error)?;
    Ok(Decoded {
        samples: pixels.into_iter().map(u32::from).collect(),
        photometric: converts.then_some("RGB"),
    })
}

/// One component of a sequential frame: its id and sampling factors.
#[derive(Clone, Copy, Debug)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
}

/// Walks the Huffman-coded blocks of a sequential DCT frame (SOF0, SOF1),
/// decoding each block's codes but not its coefficients, and fails when
/// the data runs out before the last block, a code is in no table, or a
/// block has more than 64 coefficients. A progressive frame is left to
/// the decoder.
pub fn check_sequential(bytes: &[u8]) -> Result<(), PixelError> {
    let mut reader = ByteReader::new(bytes);
    if reader.take(2)? != [0xFF, 0xD8] {
        return Err(PixelError::corrupt("no JPEG start of image"));
    }
    let mut dc: [Option<Huffman>; 4] = [None, None, None, None];
    let mut ac: [Option<Huffman>; 4] = [None, None, None, None];
    let mut restart_interval = 0usize;
    let mut frame: Option<(usize, usize, Vec<Component>)> = None;
    loop {
        match next_marker(&mut reader)? {
            0xD9 => return Ok(()),
            0xC4 => {
                let mut body = ByteReader::new(segment(&mut reader)?);
                while !body.rest().is_empty() {
                    let class_and_id = body.u8()?;
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(body.take(16)?);
                    let total = counts.iter().map(|&c| usize::from(c)).sum();
                    let values = body.take(total)?.to_vec();
                    let tables = if class_and_id >> 4 == 0 {
                        &mut dc
                    } else {
                        &mut ac
                    };
                    let slot = tables
                        .get_mut(usize::from(class_and_id & 0x0F))
                        .ok_or_else(|| PixelError::corrupt("a Huffman table id above 3"))?;
                    *slot = Some(Huffman::new(&counts, values)?);
                }
            }
            0xDD => {
                let mut body = ByteReader::new(segment(&mut reader)?);
                restart_interval = usize::from(body.u16_be()?);
            }
            0xC0 | 0xC1 => {
                let mut body = ByteReader::new(segment(&mut reader)?);
                body.u8()?;
                let rows = usize::from(body.u16_be()?);
                let columns = usize::from(body.u16_be()?);
                let count = body.u8()?;
                let mut components = Vec::new();
                for _ in 0..count {
                    let id = body.u8()?;
                    let sampling = body.u8()?;
                    body.u8()?;
                    let (h, v) = (usize::from(sampling >> 4), usize::from(sampling & 0x0F));
                    if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
                        return Err(PixelError::corrupt("a JPEG sampling factor out of range"));
                    }
                    components.push(Component { id, h, v });
                }
                if rows == 0 || columns == 0 || components.is_empty() {
                    // Left to the decoder, which says why.
                    return Ok(());
                }
                frame = Some((rows, columns, components));
            }
            // Progressive, or anything else: left to the decoder.
            0xC2 | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Ok(()),
            0xDA => {
                let Some((rows, columns, components)) = &frame else {
                    return Err(PixelError::corrupt("a JPEG scan before its frame header"));
                };
                let mut body = ByteReader::new(segment(&mut reader)?);
                let count = body.u8()?;
                let mut scan = Vec::new();
                for _ in 0..count {
                    let id = body.u8()?;
                    let tables = body.u8()?;
                    let component =
                        components
                            .iter()
                            .find(|c| c.id == id)
                            .copied()
                            .ok_or_else(|| {
                                PixelError::corrupt("a JPEG scan of an unknown component")
                            })?;
                    let table = |set: &[Option<Huffman>; 4], id: u8| -> Result<usize, PixelError> {
                        set.get(usize::from(id))
                            .and_then(Option::as_ref)
                            .map(|_| usize::from(id))
                            .ok_or_else(|| PixelError::corrupt("a JPEG scan with no Huffman table"))
                    };
                    scan.push((
                        component,
                        table(&dc, tables >> 4)?,
                        table(&ac, tables & 0x0F)?,
                    ));
                }
                if scan.is_empty() {
                    return Err(PixelError::corrupt("a JPEG scan of no component"));
                }
                let h_max = components.iter().map(|c| c.h).max().unwrap_or(1);
                let v_max = components.iter().map(|c| c.v).max().unwrap_or(1);
                // Each MCU's blocks: (DC table, AC table) for each.
                let (mcus, blocks): (usize, Vec<(usize, usize)>) = if let [(c, d, a)] = scan[..] {
                    let width = (columns * c.h).div_ceil(h_max).div_ceil(8);
                    let height = (rows * c.v).div_ceil(v_max).div_ceil(8);
                    (width * height, vec![(d, a)])
                } else {
                    let mcus = columns.div_ceil(8 * h_max) * rows.div_ceil(8 * v_max);
                    let blocks = scan
                        .iter()
                        .flat_map(|&(c, d, a)| std::iter::repeat_n((d, a), c.h * c.v))
                        .collect();
                    (mcus, blocks)
                };
                let mut bits = BitReader::new(bytes, reader.position());
                let mut restarts = 0u8;
                for mcu in 0..mcus {
                    if restart_interval > 0 && mcu > 0 && mcu % restart_interval == 0 {
                        bits.restart(restarts)?;
                        restarts = (restarts + 1) % 8;
                    }
                    for &(d, a) in &blocks {
                        let (Some(d), Some(a)) = (&dc[d], &ac[a]) else {
                            return Err(PixelError::corrupt("a JPEG scan with no Huffman table"));
                        };
                        block(d, a, &mut bits)?;
                    }
                }
                if bits.ran_out() {
                    return Err(PixelError::Truncated);
                }
                reader.seek(bits.position())?;
            }
            _ => {
                segment(&mut reader)?;
            }
        }
    }
}

/// One block's codes: its DC difference, then its AC runs to the end of
/// block or the 64th coefficient.
fn block(dc: &Huffman, ac: &Huffman, bits: &mut BitReader<'_>) -> Result<(), PixelError> {
    let size = dc.decode(bits)?;
    if size > 11 {
        return Err(PixelError::corrupt(format!(
            "a JPEG DC difference of size {size}"
        )));
    }
    bits.bits(size)?;
    let mut k = 1;
    while k < 64 {
        let symbol = ac.decode(bits)?;
        let (run, size) = (usize::from(symbol >> 4), symbol & 0x0F);
        if size == 0 {
            if run != 15 {
                return Ok(());
            }
            k += 16;
        } else {
            if size > 10 {
                return Err(PixelError::corrupt(format!(
                    "a JPEG AC coefficient of size {size}"
                )));
            }
            k += run;
            bits.bits(size)?;
            k += 1;
        }
    }
    if k > 64 {
        return Err(PixelError::corrupt(
            "a JPEG block of more than 64 coefficients",
        ));
    }
    Ok(())
}

/// `jpeg-decoder`'s error as the user reads it.
fn error(error: Error) -> PixelError {
    match error {
        Error::Unsupported(UnsupportedFeature::SamplePrecision(bits)) => {
            PixelError::UnsupportedEncoding(format!("{bits}-bit lossy JPEG"))
        }
        Error::Unsupported(feature) => {
            PixelError::UnsupportedEncoding(format!("JPEG with {feature:?}"))
        }
        Error::Io(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
            PixelError::Truncated
        }
        Error::Io(error) => PixelError::corrupt(error.to_string()),
        Error::Format(why) => PixelError::corrupt(why),
        Error::Internal(error) => PixelError::corrupt(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Codec;
    use crate::pixels::frames::decode_frame;
    use crate::pixels::frames::tests::fixture_params;
    use test_corpus::codecs::{JPEG_TOLERANCE, fixture};

    // @req-8.3: JPEG baseline decodes to libjpeg-turbo's reference, within
    // two steps of its inverse DCT, grey and colour.
    #[test]
    fn baseline_frames_decode_to_their_reference_images() {
        for name in ["baseline-gray", "baseline-rgb"] {
            let fixture = fixture(name);
            let frame =
                decode_frame(Codec::JpegBaseline, &fixture_params(fixture), fixture.bytes).unwrap();
            assert_eq!(frame.photometric, fixture.decoded_photometric, "{name}");
            let difference = fixture.largest_difference(&frame.values.to_i64());
            assert!(
                difference.is_some_and(|d| d <= JPEG_TOLERANCE),
                "{name}: {difference:?}"
            );
        }
    }

    #[test]
    fn a_frame_of_another_size_or_shape_is_corrupt() {
        let fixture = fixture("baseline-gray");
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

    #[test]
    fn twelve_bit_lossy_jpeg_has_no_decoder() {
        let fixture = fixture("baseline-gray");
        // SOF0's precision byte follows its marker and length.
        let mut bytes = fixture.bytes.to_vec();
        let sof = bytes.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        bytes[sof + 1] = 0xC1;
        bytes[sof + 4] = 12;
        assert_eq!(
            decode(&bytes, &fixture_params(fixture)),
            Err(PixelError::UnsupportedEncoding("12-bit lossy JPEG".into()))
        );
    }
}
