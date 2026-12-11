// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! JPEG-LS (ITU-T T.87), lossless and near-lossless: context-modelled
//! prediction with Golomb-coded errors, and run mode for flat areas. One
//! component, or three: in a scan each, line-interleaved or
//! sample-interleaved. Written here, in safe Rust, so that the web build
//! needs no C library (requirement 1.16).
//!
//! The decoding follows T.87 Annex A, in the order CharLS, the reference
//! implementation the fixtures were made with, applies it. Mapping tables
//! (palettes), restart markers, a point transform and the extensions of
//! T.870 have no decoder.

use super::bits::{ByteReader, segment};
use super::error::PixelError;
use super::frames::{Decoded, PixelParams, interleave};

const SOI: u8 = 0xD8;
const EOI: u8 = 0xD9;
const SOF55: u8 = 0xF7;
const LSE: u8 = 0xF8;
const SOS: u8 = 0xDA;
const DRI: u8 = 0xDD;

/// The run lengths of each run index, as powers of two (T.87 A.7.1.2).
const J: [u8; 32] = [
    0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 9, 10, 11, 12, 13,
    14, 15,
];

/// Decodes one JPEG-LS frame to its samples, pixel by pixel.
pub fn decode(bytes: &[u8], params: &PixelParams) -> Result<Decoded, PixelError> {
    let mut reader = ByteReader::new(bytes);
    if reader.take(2)? != [0xFF, SOI] {
        return Err(PixelError::corrupt("no JPEG-LS start of image"));
    }
    let mut frame: Option<FrameHeader> = None;
    let mut preset = Preset::default();
    let mut planes: Vec<Option<Vec<u16>>> = Vec::new();
    let mut interleaved: Option<Vec<u16>> = None;
    loop {
        match marker(&mut reader)? {
            EOI => break,
            SOF55 => {
                if frame.is_some() {
                    return Err(PixelError::corrupt("two JPEG-LS frame headers"));
                }
                let header = FrameHeader::parse(segment(&mut reader)?, params)?;
                planes = vec![None; header.ids.len()];
                frame = Some(header);
            }
            LSE => preset = Preset::parse(segment(&mut reader)?)?,
            DRI => {
                return Err(PixelError::UnsupportedEncoding(
                    "JPEG-LS with restart markers".to_owned(),
                ));
            }
            SOS => {
                let Some(header) = &frame else {
                    return Err(PixelError::corrupt(
                        "a JPEG-LS scan before its frame header",
                    ));
                };
                let scan = ScanHeader::parse(segment(&mut reader)?, header)?;
                let coding = Coding::new(header.precision, scan.near, &preset)?;
                let mut decoder = ScanDecoder::new(
                    coding,
                    BitReader::new(bytes, reader.position()),
                    usize::from(params.columns),
                    usize::from(params.rows),
                );
                match scan.interleave {
                    0 => {
                        let [component] = scan.components[..] else {
                            return Err(PixelError::corrupt(
                                "a JPEG-LS scan of several components without interleaving",
                            ));
                        };
                        planes[component] = Some(decoder.lines(1)?);
                    }
                    1 => {
                        let lines = decoder.lines(scan.components.len())?;
                        // Line by line, each component's line in turn.
                        let width = usize::from(params.columns);
                        let count = scan.components.len();
                        for (c, &component) in scan.components.iter().enumerate() {
                            planes[component] = Some(
                                lines
                                    .chunks_exact(width)
                                    .skip(c)
                                    .step_by(count)
                                    .flatten()
                                    .copied()
                                    .collect(),
                            );
                        }
                    }
                    _ => {
                        if scan.components.len() != 3 || planes.len() != 3 {
                            return Err(PixelError::UnsupportedEncoding(
                                "JPEG-LS sample-interleaved over other than three components"
                                    .to_owned(),
                            ));
                        }
                        interleaved = Some(decoder.triplets()?);
                    }
                }
                reader.seek(decoder.bits.at)?;
            }
            0xC0..=0xCF | 0xF0..=0xF6 | 0xF9..=0xFF => {
                return Err(PixelError::UnsupportedEncoding(
                    "JPEG-LS extensions (T.870)".to_owned(),
                ));
            }
            SOI => return Err(PixelError::corrupt("a second JPEG-LS start of image")),
            _ => {
                segment(&mut reader)?;
            }
        }
    }
    if frame.is_none() {
        return Err(PixelError::corrupt("no JPEG-LS frame header"));
    }
    let samples: Vec<u16> = match interleaved {
        Some(samples) => samples,
        None => {
            let planes: Vec<Vec<u16>> = planes
                .into_iter()
                .map(|p| p.ok_or_else(|| PixelError::corrupt("a JPEG-LS component with no scan")))
                .collect::<Result<_, _>>()?;
            let count = planes.len();
            interleave(&planes.concat(), count)
        }
    };
    Ok(Decoded::stored(
        samples.into_iter().map(u32::from).collect(),
    ))
}

/// The next marker: `FF` and a byte of `80` or more, as T.87 bit stuffing
/// leaves any other byte after `FF` as data.
fn marker(reader: &mut ByteReader<'_>) -> Result<u8, PixelError> {
    loop {
        if reader.u8()? != 0xFF {
            continue;
        }
        let mut code = reader.u8()?;
        while code == 0xFF {
            code = reader.u8()?;
        }
        if code >= 0x80 {
            return Ok(code);
        }
    }
}

/// SOF55: the precision and the components.
struct FrameHeader {
    precision: u8,
    ids: Vec<u8>,
}

impl FrameHeader {
    fn parse(body: &[u8], params: &PixelParams) -> Result<Self, PixelError> {
        let mut body = ByteReader::new(body);
        let precision = body.u8()?;
        let rows = body.u16_be()?;
        let columns = body.u16_be()?;
        let count = body.u8()?;
        if !(2..=16).contains(&precision) {
            return Err(PixelError::corrupt(format!(
                "a JPEG-LS precision of {precision} bits"
            )));
        }
        if rows == 0 || columns == 0 {
            return Err(PixelError::UnsupportedEncoding(
                "JPEG-LS whose size is given elsewhere".to_owned(),
            ));
        }
        if (columns, rows) != (params.columns, params.rows)
            || u16::from(count) != params.samples_per_pixel
        {
            return Err(PixelError::corrupt(format!(
                "a JPEG-LS frame of {columns} × {rows} pixels and {count} components in an \
                 image of {} × {} and {} samples per pixel",
                params.columns, params.rows, params.samples_per_pixel
            )));
        }
        let mut ids = Vec::new();
        for _ in 0..count {
            let id = body.u8()?;
            let sampling = body.u8()?;
            body.u8()?;
            if sampling != 0x11 {
                return Err(PixelError::UnsupportedEncoding(
                    "subsampled JPEG-LS".to_owned(),
                ));
            }
            ids.push(id);
        }
        Ok(FrameHeader { precision, ids })
    }
}

/// SOS: the components, NEAR and the interleave mode.
struct ScanHeader {
    /// The frame's index of each component in the scan.
    components: Vec<usize>,
    near: i32,
    interleave: u8,
}

impl ScanHeader {
    fn parse(body: &[u8], frame: &FrameHeader) -> Result<Self, PixelError> {
        let mut body = ByteReader::new(body);
        let count = body.u8()?;
        let mut components = Vec::new();
        for _ in 0..count {
            let id = body.u8()?;
            if body.u8()? != 0 {
                return Err(PixelError::UnsupportedEncoding(
                    "JPEG-LS with a mapping table".to_owned(),
                ));
            }
            let index = frame
                .ids
                .iter()
                .position(|&known| known == id)
                .ok_or_else(|| PixelError::corrupt("a JPEG-LS scan of an unknown component"))?;
            if components.contains(&index) {
                return Err(PixelError::corrupt("a JPEG-LS scan with a component twice"));
            }
            components.push(index);
        }
        if components.is_empty() {
            return Err(PixelError::corrupt("a JPEG-LS scan of no component"));
        }
        let near = i32::from(body.u8()?);
        let interleave = body.u8()?;
        let point_transform = body.u8()? & 0x0F;
        if interleave > 2 {
            return Err(PixelError::corrupt(format!(
                "JPEG-LS interleave mode {interleave}"
            )));
        }
        if point_transform != 0 {
            return Err(PixelError::UnsupportedEncoding(
                "JPEG-LS with a point transform".to_owned(),
            ));
        }
        Ok(ScanHeader {
            components,
            near,
            interleave,
        })
    }
}

/// LSE preset coding parameters; zero means the default.
#[derive(Clone, Copy, Debug, Default)]
struct Preset {
    max_value: i32,
    t1: i32,
    t2: i32,
    t3: i32,
    reset: i32,
}

impl Preset {
    fn parse(body: &[u8]) -> Result<Self, PixelError> {
        let mut body = ByteReader::new(body);
        let id = body.u8()?;
        if id != 1 {
            return Err(PixelError::UnsupportedEncoding(
                "JPEG-LS with a mapping table or oversize image".to_owned(),
            ));
        }
        let mut next = || body.u16_be().map(i32::from);
        Ok(Preset {
            max_value: next()?,
            t1: next()?,
            t2: next()?,
            t3: next()?,
            reset: next()?,
        })
    }
}

/// The parameters one scan is coded with (T.87 A.2, C.2.4.1.1).
#[derive(Clone, Copy, Debug)]
struct Coding {
    max_value: i32,
    near: i32,
    t1: i32,
    t2: i32,
    t3: i32,
    reset: i32,
    range: i32,
    qbpp: u32,
    limit: u32,
}

impl Coding {
    fn new(precision: u8, near: i32, preset: &Preset) -> Result<Self, PixelError> {
        let max_value = if preset.max_value > 0 {
            preset.max_value
        } else {
            (1 << precision) - 1
        };
        if near > (max_value / 2).min(255) {
            return Err(PixelError::corrupt(format!("JPEG-LS NEAR {near}")));
        }
        let clamp = |value: i32, low: i32| {
            if value > max_value || value < low {
                low
            } else {
                value
            }
        };
        let (t1, t2, t3) = if max_value >= 128 {
            let factor = (max_value.min(4095) + 128) / 256;
            let t1 = clamp(factor + 2 + 3 * near, near + 1);
            let t2 = clamp(factor * 4 + 3 + 5 * near, t1);
            let t3 = clamp(factor * 17 + 4 + 7 * near, t2);
            (t1, t2, t3)
        } else {
            let factor = 256 / (max_value + 1);
            let t1 = clamp((3 / factor + 3 * near).max(2), near + 1);
            let t2 = clamp((7 / factor + 5 * near).max(3), t1);
            let t3 = clamp((21 / factor + 7 * near).max(4), t2);
            (t1, t2, t3)
        };
        let pick = |given: i32, default: i32| if given > 0 { given } else { default };
        let (t1, t2, t3) = (
            pick(preset.t1, t1),
            pick(preset.t2, t2),
            pick(preset.t3, t3),
        );
        if !(near < t1 && t1 <= t2 && t2 <= t3 && t3 <= max_value) {
            return Err(PixelError::corrupt("JPEG-LS thresholds out of order"));
        }
        let range = (max_value + 2 * near) / (2 * near + 1) + 1;
        let bits_for = |n: i32| 32 - ((n - 1).max(1) as u32).leading_zeros();
        let qbpp = bits_for(range);
        let bpp = bits_for(max_value + 1).max(2);
        Ok(Coding {
            max_value,
            near,
            t1,
            t2,
            t3,
            reset: pick(preset.reset, 64),
            range,
            qbpp,
            limit: 2 * (bpp + bpp.max(8)),
        })
    }

    /// The quantized gradient (T.87 A.3.3).
    fn quantize(&self, d: i32) -> i32 {
        if d <= -self.t3 {
            -4
        } else if d <= -self.t2 {
            -3
        } else if d <= -self.t1 {
            -2
        } else if d < -self.near {
            -1
        } else if d <= self.near {
            0
        } else if d < self.t1 {
            1
        } else if d < self.t2 {
            2
        } else if d < self.t3 {
            3
        } else {
            4
        }
    }

    fn context(&self, ra: i32, rb: i32, rc: i32, rd: i32) -> i32 {
        (self.quantize(rd - rb) * 9 + self.quantize(rb - rc)) * 9 + self.quantize(rc - ra)
    }

    /// A sample put back from its prediction and its error, wrapped into
    /// the range and clamped (T.87 A.4.4, A.6.3).
    fn reconstruct(&self, predicted: i32, error: i32) -> i32 {
        let step = 2 * self.near + 1;
        let mut value = predicted + error * step;
        if value < -self.near {
            value += self.range * step;
        } else if value > self.max_value + self.near {
            value -= self.range * step;
        }
        value.clamp(0, self.max_value)
    }
}

/// The median edge detector (T.87 A.4.1).
fn predict(ra: i32, rb: i32, rc: i32) -> i32 {
    if rc >= ra.max(rb) {
        ra.min(rb)
    } else if rc <= ra.min(rb) {
        ra.max(rb)
    } else {
        ra + rb - rc
    }
}

/// One regular-mode context's statistics (T.87 A.2.1).
#[derive(Clone, Copy, Debug)]
struct Context {
    a: i32,
    b: i32,
    c: i32,
    n: i32,
}

/// One run-interruption context's statistics.
#[derive(Clone, Copy, Debug)]
struct RunContext {
    a: i32,
    n: i32,
    nn: i32,
    kind: i32,
}

/// The entropy-coded bits of a scan, with T.87's stuffing: after an `FF`
/// the next byte gives only its 7 low bits. A marker ends them; past it a
/// few bytes of zeros are given, then an error.
struct BitReader<'a> {
    bytes: &'a [u8],
    at: usize,
    byte: u32,
    left: u32,
    after_ff: bool,
    ended: bool,
    padded: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8], at: usize) -> Self {
        BitReader {
            bytes,
            at,
            byte: 0,
            left: 0,
            after_ff: false,
            ended: false,
            padded: 0,
        }
    }

    fn bit(&mut self) -> Result<u32, PixelError> {
        if self.left == 0 {
            self.fill()?;
        }
        self.left -= 1;
        Ok((self.byte >> self.left) & 1)
    }

    fn fill(&mut self) -> Result<(), PixelError> {
        let next = if self.ended {
            None
        } else {
            self.bytes.get(self.at).copied()
        };
        match next {
            Some(byte) if !(self.after_ff && byte & 0x80 != 0) => {
                self.at += 1;
                self.left = if self.after_ff { 7 } else { 8 };
                self.after_ff = byte == 0xFF;
                self.byte = u32::from(byte);
            }
            _ => {
                if self.after_ff {
                    // The FF read last starts the marker.
                    self.at -= 1;
                    self.after_ff = false;
                }
                self.ended = true;
                self.padded += 1;
                if self.padded > 4 {
                    return Err(PixelError::Truncated);
                }
                self.byte = 0;
                self.left = 8;
            }
        }
        Ok(())
    }

    fn bits(&mut self, count: u32) -> Result<i32, PixelError> {
        let mut value = 0i32;
        for _ in 0..count {
            value = (value << 1) | self.bit()? as i32;
        }
        Ok(value)
    }

    /// The zero bits before the next one bit, and that one, consumed.
    /// Fails beyond `limit` zeros, which no valid code has.
    fn unary(&mut self, limit: u32) -> Result<u32, PixelError> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > limit {
                return Err(PixelError::corrupt("a JPEG-LS code longer than its limit"));
            }
        }
        Ok(zeros)
    }
}

/// Decodes one scan's lines.
struct ScanDecoder<'a> {
    coding: Coding,
    bits: BitReader<'a>,
    width: usize,
    height: usize,
    contexts: Vec<Context>,
    run_contexts: [RunContext; 2],
}

impl<'a> ScanDecoder<'a> {
    fn new(coding: Coding, bits: BitReader<'a>, width: usize, height: usize) -> Self {
        let a = ((coding.range + 32) / 64).max(2);
        let context = Context {
            a,
            b: 0,
            c: 0,
            n: 1,
        };
        let run = |kind| RunContext {
            a,
            n: 1,
            nn: 0,
            kind,
        };
        ScanDecoder {
            coding,
            bits,
            width,
            height,
            contexts: vec![context; 365],
            run_contexts: [run(0), run(1)],
        }
    }

    /// A Golomb-coded value with parameter `k` and length limit `limit`
    /// (T.87 A.5.3).
    fn value(&mut self, k: u32, limit: u32) -> Result<i32, PixelError> {
        let qbpp = self.coding.qbpp;
        let high = self.bits.unary(limit)?;
        if high >= limit.saturating_sub(qbpp + 1) {
            return Ok(self.bits.bits(qbpp)? + 1);
        }
        if k == 0 {
            return Ok(high as i32);
        }
        if k > 24 {
            return Err(PixelError::corrupt(
                "a JPEG-LS Golomb parameter out of range",
            ));
        }
        Ok(((high as i32) << k) + self.bits.bits(k)?)
    }

    /// One sample in regular mode (T.87 A.4–A.6).
    fn regular(&mut self, qs: i32, predicted: i32) -> Result<i32, PixelError> {
        let sign = if qs < 0 { -1 } else { 1 };
        let index = qs.unsigned_abs() as usize;
        let Context { a, b, c, n } = self.contexts[index];
        let mut k = 0;
        while (n << k) < a {
            k += 1;
            if k > 24 {
                return Err(PixelError::corrupt("a JPEG-LS context out of range"));
            }
        }
        let predicted = (predicted + sign * c).clamp(0, self.coding.max_value);
        let mapped = self.value(k, self.coding.limit)?;
        let mut error = if mapped & 1 == 0 {
            mapped >> 1
        } else {
            -((mapped + 1) >> 1)
        };
        if k == 0 && self.coding.near == 0 && 2 * b + n - 1 < 0 {
            error = -error - 1;
        }
        if error.abs() > 65535 {
            return Err(PixelError::corrupt("a JPEG-LS error out of range"));
        }
        self.update(index, error);
        Ok(self.coding.reconstruct(predicted, sign * error))
    }

    /// Updates a regular context after `error` (T.87 A.6).
    fn update(&mut self, index: usize, error: i32) {
        let coding = self.coding;
        let context = &mut self.contexts[index];
        context.a += error.abs();
        context.b += error * (2 * coding.near + 1);
        if context.n == coding.reset {
            context.a >>= 1;
            context.b >>= 1;
            context.n >>= 1;
        }
        context.n += 1;
        if context.b + context.n <= 0 {
            context.b += context.n;
            if context.b <= -context.n {
                context.b = -context.n + 1;
            }
            if context.c > -128 {
                context.c -= 1;
            }
        } else if context.b > 0 {
            context.b -= context.n;
            if context.b > 0 {
                context.b = 0;
            }
            if context.c < 127 {
                context.c += 1;
            }
        }
    }

    /// The length of a run of `left` pixels at most (T.87 A.7.1).
    fn run_length(&mut self, run_index: &mut usize, left: usize) -> Result<usize, PixelError> {
        let mut length = 0;
        while self.bits.bit()? == 1 {
            let full = 1usize << J[*run_index];
            let count = full.min(left - length);
            length += count;
            if count == full {
                *run_index = (*run_index + 1).min(31);
            }
            if length == left {
                return Ok(length);
            }
        }
        if J[*run_index] > 0 {
            length += self.bits.bits(u32::from(J[*run_index]))? as usize;
        }
        if length > left {
            return Err(PixelError::corrupt(
                "a JPEG-LS run past the end of its line",
            ));
        }
        Ok(length)
    }

    /// The error of a run-interruption sample (T.87 A.7.2).
    fn interruption_error(&mut self, which: usize, run_index: usize) -> Result<i32, PixelError> {
        let RunContext { a, n, nn, kind } = self.run_contexts[which];
        let target = a + (n >> 1) * kind;
        let mut k = 0;
        let mut test = n;
        while test < target {
            test <<= 1;
            k += 1;
            if k > 24 {
                return Err(PixelError::corrupt("a JPEG-LS run context out of range"));
            }
        }
        let limit = self.coding.limit - u32::from(J[run_index]) - 1;
        let mapped = self.value(k, limit)?;
        let total = mapped + kind;
        let odd = total & 1 == 1;
        let magnitude = (total + i32::from(odd)) / 2;
        let error = if (k != 0 || 2 * nn >= n) == odd {
            -magnitude
        } else {
            magnitude
        };
        let reset = self.coding.reset;
        let context = &mut self.run_contexts[which];
        if error < 0 {
            context.nn += 1;
        }
        context.a += (mapped + 1 - kind) >> 1;
        if context.n == reset {
            context.a >>= 1;
            context.n >>= 1;
            context.nn >>= 1;
        }
        context.n += 1;
        Ok(error)
    }

    /// Every line of a scan of `count` components, line-interleaved when
    /// more than one: line 0 of each component, then line 1 of each….
    fn lines(&mut self, count: usize) -> Result<Vec<u16>, PixelError> {
        let width = self.width;
        // Each line has a sample before and after it, at 0 and width + 1.
        let mut previous = vec![vec![0i32; width + 2]; count];
        let mut current = vec![vec![0i32; width + 2]; count];
        let mut run_index = vec![0usize; count];
        let mut out = Vec::with_capacity(width * self.height * count);
        for _ in 0..self.height {
            for c in 0..count {
                let (prev, cur) = (&mut previous[c], &mut current[c]);
                prev[width + 1] = prev[width];
                cur[0] = prev[1];
                self.line(prev, cur, &mut run_index[c])?;
                out.extend(cur[1..=width].iter().map(|&v| v as u16));
                std::mem::swap(prev, cur);
            }
        }
        Ok(out)
    }

    fn line(
        &mut self,
        prev: &[i32],
        cur: &mut [i32],
        run_index: &mut usize,
    ) -> Result<(), PixelError> {
        let width = self.width;
        let mut x = 1;
        let mut rb = prev[0];
        let mut rd = prev[1];
        while x <= width {
            let ra = cur[x - 1];
            let rc = rb;
            rb = rd;
            rd = prev[x + 1];
            let qs = self.coding.context(ra, rb, rc, rd);
            if qs != 0 {
                cur[x] = self.regular(qs, predict(ra, rb, rc))?;
                x += 1;
            } else {
                let length = self.run_length(run_index, width + 1 - x)?;
                cur[x..x + length].fill(ra);
                x += length;
                if x <= width {
                    let rb = prev[x];
                    cur[x] = if (ra - rb).abs() <= self.coding.near {
                        let error = self.interruption_error(1, *run_index)?;
                        self.coding.reconstruct(ra, error)
                    } else {
                        let error = self.interruption_error(0, *run_index)?;
                        self.coding
                            .reconstruct(rb, error * if rb < ra { -1 } else { 1 })
                    };
                    *run_index = run_index.saturating_sub(1);
                    x += 1;
                }
                rb = prev[x - 1];
                rd = prev[x];
            }
        }
        Ok(())
    }

    /// Every line of a sample-interleaved scan of three components, the
    /// three samples of each pixel together.
    fn triplets(&mut self) -> Result<Vec<u16>, PixelError> {
        let width = self.width;
        let mut prev = vec![[0i32; 3]; width + 2];
        let mut cur = vec![[0i32; 3]; width + 2];
        let mut run_index = 0usize;
        let mut out = Vec::with_capacity(width * self.height * 3);
        for _ in 0..self.height {
            prev[width + 1] = prev[width];
            cur[0] = prev[1];
            let mut x = 1;
            let mut rb = prev[0];
            let mut rd = prev[1];
            while x <= width {
                let ra = cur[x - 1];
                let rc = rb;
                rb = rd;
                rd = prev[x + 1];
                let qs: [i32; 3] =
                    std::array::from_fn(|i| self.coding.context(ra[i], rb[i], rc[i], rd[i]));
                if qs != [0; 3] {
                    let mut pixel = [0; 3];
                    for i in 0..3 {
                        pixel[i] = self.regular(qs[i], predict(ra[i], rb[i], rc[i]))?;
                    }
                    cur[x] = pixel;
                    x += 1;
                } else {
                    let length = self.run_length(&mut run_index, width + 1 - x)?;
                    cur[x..x + length].fill(ra);
                    x += length;
                    if x <= width {
                        let rb = prev[x];
                        let mut pixel = [0; 3];
                        for i in 0..3 {
                            let error = self.interruption_error(0, run_index)?;
                            let sign = if rb[i] < ra[i] { -1 } else { 1 };
                            pixel[i] = self.coding.reconstruct(rb[i], error * sign);
                        }
                        cur[x] = pixel;
                        run_index = run_index.saturating_sub(1);
                        x += 1;
                    }
                    rb = prev[x - 1];
                    rd = prev[x];
                }
            }
            out.extend(cur[1..=width].iter().flatten().map(|&v| v as u16));
            std::mem::swap(&mut prev, &mut cur);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Codec;
    use crate::pixels::frames::decode_frame;
    use crate::pixels::frames::tests::{fixture_params, params};
    use test_corpus::codecs::fixture;

    // @req-8.3: JPEG-LS decodes to the reference image, exactly: lossless
    // grey and colour, and near-lossless to CharLS's own decoding.
    #[test]
    fn jpeg_ls_frames_decode_to_their_reference_images() {
        for name in ["ls-12", "ls-rgb", "ls-near"] {
            let fixture = fixture(name);
            let frame =
                decode_frame(Codec::JpegLs, &fixture_params(fixture), fixture.bytes).unwrap();
            assert_eq!(frame.values.to_i64(), fixture.reference_i64(), "{name}");
        }
    }

    // T.87 Annex H.3: the 4 × 4 example image and its coded bytes.
    #[test]
    fn the_standards_example_decodes_to_its_image() {
        let coded = [
            0xFF, 0xD8, 0xFF, 0xF7, 0x00, 0x0B, 0x08, 0x00, 0x04, 0x00, 0x04, 0x01, 0x01, 0x11,
            0x00, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00,
            0x6C, 0x80, 0x20, 0x8E, 0x01, 0xC0, 0x00, 0x00, 0x57, 0x40, 0x00, 0x00, 0x6E, 0xE6,
            0x00, 0x00, 0x01, 0xBC, 0x18, 0x00, 0x00, 0x05, 0xD8, 0x00, 0x00, 0x91, 0x60, 0xFF,
            0xD9,
        ];
        let image: [u8; 16] = [
            0, 0, 90, 74, 68, 50, 43, 205, 64, 145, 145, 145, 100, 145, 145, 145,
        ];
        let decoded = decode(&coded, &params(4, 4, 1, 8)).unwrap();
        assert_eq!(decoded.samples, image.map(u32::from).to_vec());
    }

    #[test]
    fn default_thresholds_follow_the_standard() {
        let eight = Coding::new(8, 0, &Preset::default()).unwrap();
        assert_eq!((eight.t1, eight.t2, eight.t3), (3, 7, 21));
        assert_eq!((eight.range, eight.qbpp, eight.limit), (256, 8, 32));
        let twelve = Coding::new(12, 0, &Preset::default()).unwrap();
        assert_eq!((twelve.t1, twelve.t2, twelve.t3), (18, 67, 276));
        let near = Coding::new(8, 2, &Preset::default()).unwrap();
        assert_eq!((near.t1, near.t2, near.t3), (9, 17, 35));
        assert_eq!(near.range, 52);
    }

    #[test]
    fn a_frame_of_another_size_or_an_unsupported_scan_is_refused() {
        let fixture = fixture("ls-12");
        let mut p = fixture_params(fixture);
        p.columns += 1;
        assert!(matches!(
            decode(fixture.bytes, &p),
            Err(PixelError::Corrupt(_))
        ));
        // A mapping table in the scan header.
        let mut bytes = fixture.bytes.to_vec();
        let sos = bytes.windows(2).position(|w| w == [0xFF, SOS]).unwrap();
        bytes[sos + 6] = 1;
        assert!(matches!(
            decode(&bytes, &fixture_params(fixture)),
            Err(PixelError::UnsupportedEncoding(_))
        ));
    }
}
