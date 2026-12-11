// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! JPEG Lossless, Non-Hierarchical (ITU-T T.81 Annex H, Process 14): the
//! Huffman-coded difference from one of seven predictors, at 2 to 16 bits,
//! with or without a point transform and restart intervals. Written here
//! rather than taken from `jpeg-decoder`, whose lossless mode resets the
//! prediction at restarts wrongly and predicts from shifted samples when
//! there is a point transform.
//!
//! One component, or three interleaved or in a scan each, with no
//! subsampling. Hierarchical (differential) and arithmetic-coded JPEG have
//! no decoder.

use super::bits::{ByteReader, next_marker, segment};
use super::error::PixelError;
use super::frames::{Decoded, PixelParams, interleave};

const SOI: u8 = 0xD8;
const EOI: u8 = 0xD9;
const SOF3: u8 = 0xC3;
const DHT: u8 = 0xC4;
const SOS: u8 = 0xDA;
const DRI: u8 = 0xDD;
const DNL: u8 = 0xDC;
const RST0: u8 = 0xD0;
const RST7: u8 = 0xD7;

/// Whether `bytes` is a JPEG stream whose frame is Process 14 lossless
/// (SOF3).
pub fn is_lossless(bytes: &[u8]) -> bool {
    let mut reader = ByteReader::new(bytes);
    if reader.take(2) != Ok(&[0xFF, SOI][..]) {
        return false;
    }
    loop {
        match next_marker(&mut reader) {
            Ok(SOF3) => return true,
            Ok(0xC0..=0xC2 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | SOS | EOI) | Err(_) => {
                return false;
            }
            Ok(_) => {
                if segment(&mut reader).is_err() {
                    return false;
                }
            }
        }
    }
}

/// A Huffman table of DC (lossless) differences (T.81 F.2.2.3).
#[derive(Clone, Debug)]
pub(crate) struct Huffman {
    /// For each code length 1–16: the largest code, or -1 when none.
    max_code: [i32; 17],
    /// For each length: the first code's value index, and the first code.
    first: [(usize, i32); 17],
    values: Vec<u8>,
}

impl Huffman {
    pub(crate) fn new(counts: &[u8; 16], values: Vec<u8>) -> Result<Self, PixelError> {
        let mut max_code = [-1; 17];
        let mut first = [(0, 0); 17];
        let mut code = 0i32;
        let mut index = 0usize;
        for length in 1..=16 {
            let count = usize::from(counts[length - 1]);
            first[length] = (index, code);
            if count > 0 {
                index += count;
                code += count as i32;
                max_code[length] = code - 1;
            }
            if code > 1 << length {
                return Err(PixelError::corrupt("a Huffman table with too many codes"));
            }
            code <<= 1;
        }
        if index != values.len() {
            return Err(PixelError::corrupt("a Huffman table of the wrong size"));
        }
        Ok(Huffman {
            max_code,
            first,
            values,
        })
    }

    pub(crate) fn decode(&self, bits: &mut BitReader<'_>) -> Result<u8, PixelError> {
        let mut code = bits.bit()? as i32;
        for length in 1..=16 {
            if code <= self.max_code[length] {
                let (index, first) = self.first[length];
                return self
                    .values
                    .get(index + (code - first) as usize)
                    .copied()
                    .ok_or_else(|| PixelError::corrupt("a Huffman code with no value"));
            }
            code = (code << 1) | bits.bit()? as i32;
        }
        Err(PixelError::corrupt("a Huffman code that is in no table"))
    }
}

/// Entropy-coded bits, with `FF 00` read as `FF`, stopping at a marker.
/// Past the marker or the end it gives zeros, a few bytes' worth, as
/// T.81 allows, and then fails.
pub(crate) struct BitReader<'a> {
    bytes: &'a [u8],
    at: usize,
    byte: u8,
    left: u8,
    /// The marker found, not consumed; `Some(0)` at the end of the bytes.
    marker: Option<u8>,
    padded: usize,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(bytes: &'a [u8], at: usize) -> Self {
        BitReader {
            bytes,
            at,
            byte: 0,
            left: 0,
            marker: None,
            padded: 0,
        }
    }

    fn bit(&mut self) -> Result<u32, PixelError> {
        if self.left == 0 {
            self.byte = self.next_byte()?;
            self.left = 8;
        }
        self.left -= 1;
        Ok(u32::from(self.byte >> self.left) & 1)
    }

    pub(crate) fn bits(&mut self, count: u8) -> Result<u32, PixelError> {
        let mut value = 0;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Ok(value)
    }

    fn next_byte(&mut self) -> Result<u8, PixelError> {
        if self.marker.is_none() {
            match self.bytes.get(self.at) {
                None => self.marker = Some(0),
                Some(&0xFF) => match self.bytes.get(self.at + 1) {
                    Some(0x00) => {
                        self.at += 2;
                        return Ok(0xFF);
                    }
                    Some(&code) => self.marker = Some(code),
                    None => self.marker = Some(0),
                },
                Some(&byte) => {
                    self.at += 1;
                    return Ok(byte);
                }
            }
        }
        self.padded += 1;
        if self.padded > 4 {
            return Err(PixelError::Truncated);
        }
        Ok(0)
    }

    /// Where the next unread byte is.
    pub(crate) fn position(&self) -> usize {
        self.at
    }

    /// Whether any bit read so far came from past the data: the data ran
    /// out before what was decoded from it.
    pub(crate) fn ran_out(&self) -> bool {
        self.padded > 0
    }

    /// At the end of a restart interval: drops the bits left and reads
    /// restart marker `number`.
    pub(crate) fn restart(&mut self, number: u8) -> Result<(), PixelError> {
        self.left = 0;
        if self.marker.is_none() {
            // Skip fill bytes before the marker.
            while self.bytes.get(self.at) == Some(&0xFF)
                && self.bytes.get(self.at + 1) == Some(&0xFF)
            {
                self.at += 1;
            }
            if self.bytes.get(self.at) == Some(&0xFF) {
                self.marker = self.bytes.get(self.at + 1).copied();
            }
        }
        if self.marker != Some(RST0 + number) {
            return Err(PixelError::corrupt(format!(
                "restart marker {number} missing"
            )));
        }
        self.at += 2;
        self.marker = None;
        self.padded = 0;
        Ok(())
    }
}

/// One component of the frame.
#[derive(Clone, Copy, Debug)]
struct Component {
    id: u8,
    sampling: u8,
}

/// Decodes one JPEG lossless frame to its samples, pixel by pixel.
pub fn decode(bytes: &[u8], params: &PixelParams) -> Result<Decoded, PixelError> {
    let mut reader = ByteReader::new(bytes);
    if reader.take(2)? != [0xFF, SOI] {
        return Err(PixelError::corrupt("no JPEG start of image"));
    }
    let mut tables: [Option<Huffman>; 4] = [None, None, None, None];
    let mut restart_interval = 0usize;
    let mut frame: Option<(u8, Vec<Component>)> = None;
    let mut planes: Vec<Option<Vec<u16>>> = Vec::new();
    loop {
        match next_marker(&mut reader)? {
            EOI => break,
            DHT => {
                let mut body = ByteReader::new(segment(&mut reader)?);
                while !body.rest().is_empty() {
                    let class_and_id = body.u8()?;
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(body.take(16)?);
                    let total = counts.iter().map(|&c| usize::from(c)).sum();
                    let values = body.take(total)?.to_vec();
                    if class_and_id >> 4 != 0 {
                        continue;
                    }
                    let slot = tables
                        .get_mut(usize::from(class_and_id & 0x0F))
                        .ok_or_else(|| PixelError::corrupt("a Huffman table id above 3"))?;
                    *slot = Some(Huffman::new(&counts, values)?);
                }
            }
            DRI => {
                let mut body = ByteReader::new(segment(&mut reader)?);
                restart_interval = usize::from(body.u16_be()?);
            }
            SOF3 => {
                if frame.is_some() {
                    return Err(PixelError::corrupt("two JPEG frame headers"));
                }
                let mut body = ByteReader::new(segment(&mut reader)?);
                let precision = body.u8()?;
                let rows = body.u16_be()?;
                let columns = body.u16_be()?;
                let count = body.u8()?;
                if !(2..=16).contains(&precision) {
                    return Err(PixelError::corrupt(format!(
                        "a JPEG lossless precision of {precision} bits"
                    )));
                }
                if rows == 0 {
                    return Err(PixelError::UnsupportedEncoding(
                        "JPEG whose height is given after its data".to_owned(),
                    ));
                }
                if (columns, rows) != (params.columns, params.rows)
                    || u16::from(count) != params.samples_per_pixel
                {
                    return Err(PixelError::corrupt(format!(
                        "a JPEG frame of {columns} × {rows} pixels and {count} components in \
                         an image of {} × {} and {} samples per pixel",
                        params.columns, params.rows, params.samples_per_pixel
                    )));
                }
                let mut components = Vec::new();
                for _ in 0..count {
                    let id = body.u8()?;
                    let sampling = body.u8()?;
                    body.u8()?;
                    components.push(Component { id, sampling });
                }
                if count > 1 && components.iter().any(|c| c.sampling != 0x11) {
                    return Err(PixelError::UnsupportedEncoding(
                        "subsampled JPEG lossless".to_owned(),
                    ));
                }
                planes = vec![None; components.len()];
                frame = Some((precision, components));
            }
            0xC0..=0xC2 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err(PixelError::UnsupportedEncoding(
                    "hierarchical or arithmetic-coded JPEG".to_owned(),
                ));
            }
            SOS => {
                let Some((precision, components)) = &frame else {
                    return Err(PixelError::corrupt("a JPEG scan before its frame header"));
                };
                let body = segment(&mut reader)?;
                let scan = Scan::parse(body, components, &tables)?;
                let shape = Shape {
                    rows: usize::from(params.rows),
                    columns: usize::from(params.columns),
                    precision: *precision,
                    restart_interval,
                };
                let mut bits = BitReader::new(bytes, reader.position());
                let decoded = scan.decode(&shape, &mut bits)?;
                for (index, plane) in scan.components.iter().zip(decoded) {
                    planes[*index] = Some(plane);
                }
                reader.seek(bits.at)?;
            }
            DNL => {
                return Err(PixelError::UnsupportedEncoding(
                    "JPEG whose height is given after its data".to_owned(),
                ));
            }
            SOI => return Err(PixelError::corrupt("a second JPEG start of image")),
            RST0..=RST7 => {}
            _ => {
                segment(&mut reader)?;
            }
        }
    }
    if frame.is_none() {
        return Err(PixelError::corrupt("no JPEG lossless frame header"));
    }
    let planes: Vec<Vec<u16>> = planes
        .into_iter()
        .map(|plane| plane.ok_or_else(|| PixelError::corrupt("a JPEG component with no scan")))
        .collect::<Result<_, _>>()?;
    let joined: Vec<u32> = planes.concat().into_iter().map(u32::from).collect();
    Ok(Decoded::stored(interleave(&joined, planes.len())))
}

/// The frame's shape, as a scan needs it.
struct Shape {
    rows: usize,
    columns: usize,
    precision: u8,
    restart_interval: usize,
}

/// One scan's header: which components, with which tables, and how
/// predicted.
struct Scan<'t> {
    /// The frame's index of each component in the scan.
    components: Vec<usize>,
    tables: Vec<&'t Huffman>,
    predictor: u8,
    point_transform: u8,
}

impl<'t> Scan<'t> {
    fn parse(
        body: &[u8],
        components: &[Component],
        tables: &'t [Option<Huffman>; 4],
    ) -> Result<Self, PixelError> {
        let mut body = ByteReader::new(body);
        let count = body.u8()?;
        if count == 0 || usize::from(count) > components.len() {
            return Err(PixelError::corrupt(format!(
                "a JPEG scan of {count} components"
            )));
        }
        let mut indices = Vec::new();
        let mut scan_tables = Vec::new();
        for _ in 0..count {
            let id = body.u8()?;
            let table = body.u8()? >> 4;
            let index = components
                .iter()
                .position(|c| c.id == id)
                .ok_or_else(|| PixelError::corrupt("a JPEG scan of an unknown component"))?;
            if indices.contains(&index) {
                return Err(PixelError::corrupt("a JPEG scan with a component twice"));
            }
            indices.push(index);
            scan_tables.push(
                tables
                    .get(usize::from(table))
                    .and_then(Option::as_ref)
                    .ok_or_else(|| PixelError::corrupt("a JPEG scan with no Huffman table"))?,
            );
        }
        let predictor = body.u8()?;
        body.u8()?;
        let point_transform = body.u8()? & 0x0F;
        if !(1..=7).contains(&predictor) {
            return Err(PixelError::corrupt(format!(
                "JPEG lossless predictor {predictor}"
            )));
        }
        Ok(Scan {
            components: indices,
            tables: scan_tables,
            predictor,
            point_transform,
        })
    }

    /// Decodes the scan's entropy-coded data: one plane per component,
    /// each sample shifted back by the point transform.
    fn decode(&self, shape: &Shape, bits: &mut BitReader<'_>) -> Result<Vec<Vec<u16>>, PixelError> {
        let Shape {
            rows,
            columns,
            precision,
            restart_interval,
        } = *shape;
        if self.point_transform >= precision {
            return Err(PixelError::corrupt(
                "a point transform as large as the precision",
            ));
        }
        if restart_interval % columns != 0 {
            return Err(PixelError::UnsupportedEncoding(
                "JPEG lossless with restarts inside a row".to_owned(),
            ));
        }
        let rows_per_restart = restart_interval / columns;
        let initial = 1i32 << (precision - self.point_transform - 1);
        let mut planes = vec![vec![0u16; rows * columns]; self.components.len()];
        let mut restarts = 0u8;
        for y in 0..rows {
            let restarted = rows_per_restart > 0 && y > 0 && y % rows_per_restart == 0;
            if restarted {
                bits.restart(restarts)?;
                restarts = (restarts + 1) % 8;
            }
            let first_line = y == 0 || restarted;
            for x in 0..columns {
                for (c, plane) in planes.iter_mut().enumerate() {
                    let at = y * columns + x;
                    let left = || i32::from(plane[at - 1]);
                    let above = || i32::from(plane[at - columns]);
                    let prediction = if first_line {
                        if x == 0 { initial } else { left() }
                    } else if x == 0 {
                        above()
                    } else {
                        let (ra, rb, rc) = (left(), above(), i32::from(plane[at - columns - 1]));
                        match self.predictor {
                            1 => ra,
                            2 => rb,
                            3 => rc,
                            4 => ra + rb - rc,
                            5 => ra + ((rb - rc) >> 1),
                            6 => rb + ((ra - rc) >> 1),
                            _ => (ra + rb) >> 1,
                        }
                    };
                    let difference = self.difference(c, bits)?;
                    plane[at] = ((prediction + difference) & 0xFFFF) as u16;
                }
            }
        }
        if self.point_transform > 0 {
            for plane in &mut planes {
                for sample in plane.iter_mut() {
                    *sample = ((u32::from(*sample) << self.point_transform) & 0xFFFF) as u16;
                }
            }
        }
        Ok(planes)
    }

    /// One coded difference (T.81 H.1.2.2): its size category, then that
    /// many bits.
    fn difference(&self, component: usize, bits: &mut BitReader<'_>) -> Result<i32, PixelError> {
        let size = self.tables[component].decode(bits)?;
        Ok(match size {
            0 => 0,
            1..=15 => {
                let value = bits.bits(size)? as i32;
                if value < 1 << (size - 1) {
                    value - (1 << size) + 1
                } else {
                    value
                }
            }
            16 => 32768,
            _ => {
                return Err(PixelError::corrupt(format!(
                    "a JPEG lossless difference of size {size}"
                )));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Codec;
    use crate::pixels::frames::decode_frame;
    use crate::pixels::frames::tests::fixture_params;
    use test_corpus::codecs::fixture;

    // @req-8.3: JPEG lossless decodes to the reference image, exactly: 12
    // and 16 bit, every kind of predictor, restarts, and colour.
    #[test]
    fn lossless_frames_decode_to_their_reference_images() {
        for name in ["lossless-12", "lossless-16", "lossless-rgb"] {
            let fixture = fixture(name);
            assert!(is_lossless(fixture.bytes), "{name}");
            let frame =
                decode_frame(Codec::JpegLossless, &fixture_params(fixture), fixture.bytes).unwrap();
            assert_eq!(frame.values.to_i64(), fixture.reference_i64(), "{name}");
        }
    }

    // The fixtures come from SigilEdit's own generator: an independent
    // decoder agrees with this one where it is sound (no restarts, no
    // point transform).
    #[test]
    fn jpeg_decoder_reads_the_12_bit_fixture_the_same() {
        let fixture = fixture("lossless-12");
        let mut decoder = jpeg_decoder::Decoder::new(fixture.bytes);
        let bytes = decoder.decode().unwrap();
        let theirs: Vec<i64> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| i64::from(u16::from_ne_bytes(pair)))
            .collect();
        assert_eq!(theirs, fixture.reference_i64());
    }

    #[test]
    fn a_frame_marked_jpeg_but_coded_lossless_is_decoded_lossless() {
        let fixture = fixture("lossless-12");
        let frame =
            decode_frame(Codec::JpegBaseline, &fixture_params(fixture), fixture.bytes).unwrap();
        assert_eq!(frame.values.to_i64(), fixture.reference_i64());
        assert!(!is_lossless(
            test_corpus::codecs::fixture("baseline-gray").bytes
        ));
    }

    #[test]
    fn huffman_codes_are_canonical() {
        // Two codes of length 2 (00, 01), one of length 3 (100).
        let mut counts = [0u8; 16];
        counts[1] = 2;
        counts[2] = 1;
        let table = Huffman::new(&counts, vec![5, 6, 7]).unwrap();
        let bytes = [0b0001_1000, 0x00];
        let mut bits = BitReader::new(&bytes, 0);
        assert_eq!(table.decode(&mut bits), Ok(5));
        assert_eq!(table.decode(&mut bits), Ok(6));
        assert_eq!(table.decode(&mut bits), Ok(7));
        // Too many codes for their lengths.
        counts[0] = 3;
        assert!(Huffman::new(&counts, vec![0; 6]).is_err());
    }

    #[test]
    fn stuffed_bytes_and_markers_end_the_bits() {
        let bytes = [0xFF, 0x00, 0xFF, 0xD9];
        let mut bits = BitReader::new(&bytes, 0);
        assert_eq!(bits.bits(8), Ok(0xFF));
        // Past the marker: a few bytes of zeros, then an error.
        assert_eq!(bits.bits(16), Ok(0));
        assert_eq!(bits.bits(32), Err(PixelError::Truncated));
    }

    #[test]
    fn the_point_transform_shifts_samples_back() {
        // One 2 × 1 component at precision 8 with Pt 2: the first sample
        // predicts 2^(8-2-1) = 32; differences 0 and +1.
        let mut stream = vec![0xFF, SOI];
        // A table with sizes 0 and 1 coded 0 and 10.
        stream.extend([0xFF, DHT, 0x00, 0x15, 0x00, 0x01, 0x01]);
        stream.extend([0; 14]);
        stream.extend([0, 1]);
        stream.extend([0xFF, SOF3, 0x00, 0x0B, 8, 0, 1, 0, 2, 1, 1, 0x11, 0]);
        stream.extend([0xFF, SOS, 0x00, 0x08, 1, 1, 0x00, 1, 0, 2]);
        // 0 → size 0; 10 1 → size 1, bit 1 = +1; padded with ones.
        stream.extend([0b0101_1111]);
        stream.extend([0xFF, EOI]);
        let mut params = fixture_params(fixture("lossless-12"));
        params.rows = 1;
        params.columns = 2;
        params.bits_allocated = 8;
        params.bits_stored = 8;
        let decoded = decode(&stream, &params).unwrap();
        assert_eq!(decoded.samples, vec![128, 132]);
    }
}
