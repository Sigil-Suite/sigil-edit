// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Deterministic fuzz tests of the decoders: mutated and truncated frames
//! of every codec fail with an error and never panic.
//!
//! An ordinary unit test, so it runs in the pull-request gate. The inputs
//! come from a fixed seed, so a failure names an iteration that can be
//! reproduced exactly.

use std::panic::{AssertUnwindSafe, catch_unwind};

use test_corpus::codecs::{FIXTURES, FrameLayout, codec_image};

use super::codec::codec_for;
use super::frames::tests::fixture_params;
use super::frames::{EncapsulatedFrames, decode_frame};

/// Mutated frames per fixture.
const ITERATIONS: usize = 1000;
const SEED: u64 = 0x5167_11ED_0068_0068;

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`; `n` must not be 0.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Applies one to four random mutations to `bytes`, never removing its
/// end marker, so that the decoders, not the end check, meet them.
fn mutate(rng: &mut Rng, bytes: &mut Vec<u8>) {
    for _ in 0..=rng.below(4) {
        let body = bytes.len().saturating_sub(2).max(1);
        let at = rng.below(body);
        match rng.below(6) {
            0 => bytes[at] ^= 1 << rng.below(8),
            1 => bytes[at] = rng.next() as u8,
            // A large 16-bit value, as a size or a length.
            2 => {
                let value = [0xFF, 0xFF, 0x00, 0x00, 0x7F, 0xFF][rng.below(3) * 2..][..2].to_vec();
                let end = (at + 2).min(body);
                bytes[at..end].copy_from_slice(&value[..end - at]);
            }
            // A run of bytes removed from the middle.
            3 => {
                let end = (at + 1 + rng.below(16)).min(body);
                bytes.drain(at..end);
            }
            // A run of bytes repeated.
            4 => {
                let end = (at + 1 + rng.below(16)).min(body);
                let run = bytes[at..end].to_vec();
                bytes.splice(at..at, run);
            }
            _ => bytes[at] = [0x00, 0xFF][rng.below(2)],
        }
    }
}

#[test]
fn mutated_frames_of_every_codec_never_panic() {
    let mut rng = Rng(SEED);
    for fixture in &FIXTURES {
        let codec = codec_for(fixture.transfer_syntax).unwrap();
        let params = fixture_params(fixture);
        for iteration in 0..ITERATIONS {
            let mut bytes = fixture.bytes.to_vec();
            mutate(&mut rng, &mut bytes);
            let decoded = catch_unwind(AssertUnwindSafe(|| decode_frame(codec, &params, &bytes)));
            assert!(
                decoded.is_ok(),
                "{} iteration {iteration} panicked",
                fixture.name
            );
            if let Ok(Ok(frame)) = decoded {
                assert_eq!(frame.values.len(), params.samples_per_frame());
            }
        }
    }
}

// A corrupt or truncated frame is an error, of every codec.
#[test]
fn truncated_frames_of_every_codec_are_errors() {
    for fixture in &FIXTURES {
        let codec = codec_for(fixture.transfer_syntax).unwrap();
        let params = fixture_params(fixture);
        let len = fixture.bytes.len();
        // Not len - 1: an RLE segment's last byte may be its padding.
        for end in [0, 1, 2, 10, len / 4, len / 2, len - 3] {
            let cut = &fixture.bytes[..end];
            let decoded = catch_unwind(AssertUnwindSafe(|| decode_frame(codec, &params, cut)));
            assert!(
                matches!(decoded, Ok(Err(_))),
                "{} cut to {end} bytes",
                fixture.name
            );
        }
        // The end marker kept, the data before it cut.
        if fixture.bytes.ends_with(&[0xFF, 0xD9]) {
            let mut cut = fixture.bytes[..len / 2].to_vec();
            cut.extend([0xFF, 0xD9]);
            assert!(
                decode_frame(codec, &params, &cut).is_err(),
                "{} cut in the middle",
                fixture.name
            );
        }
    }
}

#[test]
fn corrupt_frames_of_every_codec_are_errors() {
    for fixture in &FIXTURES {
        let codec = codec_for(fixture.transfer_syntax).unwrap();
        let params = fixture_params(fixture);
        // Every byte after the first 2 zeroed, the end marker kept.
        let mut zeroed = vec![0u8; fixture.bytes.len()];
        zeroed[..2].copy_from_slice(&fixture.bytes[..2]);
        let n = zeroed.len();
        zeroed[n - 2..].copy_from_slice(&[0xFF, 0xD9]);
        let decoded = decode_frame(codec, &params, &zeroed);
        assert!(
            decoded.is_err(),
            "{}: {:?}",
            fixture.name,
            decoded.map(|_| ())
        );
    }
}

#[test]
fn mutated_item_streams_never_panic() {
    let mut rng = Rng(SEED ^ 1);
    for fixture in &FIXTURES {
        let codec = codec_for(fixture.transfer_syntax).unwrap();
        let file = codec_image(fixture, 3, FrameLayout::Fragmented { table: true });
        let parsed =
            sigiledit_dicom::parse_bytes(&file.bytes, sigiledit_dicom::LoadMode::HeaderFirst)
                .unwrap();
        let offset = parsed.pixel_data.unwrap().offset.unwrap() as usize;
        let value = &file.bytes[offset..];
        for iteration in 0..50 {
            let mut bytes = value.to_vec();
            mutate(&mut rng, &mut bytes);
            let split = catch_unwind(AssertUnwindSafe(|| {
                EncapsulatedFrames::parse(&bytes, 3, codec).map(|frames| frames.len())
            }));
            assert!(split.is_ok(), "{} iteration {iteration}", fixture.name);
        }
    }
}
