// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Deterministic fuzz tests: mutated fixtures never make the parser panic,
//! and every one that parses writes back identical.
//!
//! It is an ordinary unit test, so it runs in the pull-request gate. The
//! inputs come from a fixed seed, so a failure names an iteration that can
//! be reproduced exactly.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::testdata_build::COMMITTED;
use crate::{LoadMode, parse_bytes, read_pixel_data};

const ITERATIONS: usize = 10_000;
const SEED: u64 = 0x5167_11ED_0016_0016;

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

/// Applies one random mutation to `bytes`.
fn mutate(rng: &mut Rng, bytes: &mut Vec<u8>) {
    if bytes.is_empty() {
        bytes.push(rng.next() as u8);
        return;
    }
    let at = rng.below(bytes.len());
    match rng.below(7) {
        // A bit flip.
        0 => bytes[at] ^= 1 << rng.below(8),
        // A random byte.
        1 => bytes[at] = rng.next() as u8,
        // An "interesting" 32-bit value, such as a length.
        2 => {
            let len = bytes.len() as u32;
            let values = [0, 1, 0xFFFF_FFFF, 0xFFFF_FFF0, len, len.wrapping_add(1)];
            let value = values[rng.below(values.len())].to_le_bytes();
            let end = (at + 4).min(bytes.len());
            bytes[at..end].copy_from_slice(&value[..end - at]);
        }
        // A truncation.
        3 => bytes.truncate(at),
        // A slice inserted again elsewhere.
        4 => {
            let len = rng.below(64).min(bytes.len() - at);
            let slice = bytes[at..at + len].to_vec();
            let to = rng.below(bytes.len() + 1);
            bytes.splice(to..to, slice);
        }
        // A slice removed.
        5 => {
            let len = rng.below(16).min(bytes.len() - at);
            bytes.drain(at..at + len);
        }
        // An item or delimitation tag written over the data.
        _ => {
            let tags: [[u8; 8]; 3] = [
                [0xFE, 0xFF, 0x00, 0xE0, 0xFF, 0xFF, 0xFF, 0xFF],
                [0xFE, 0xFF, 0x0D, 0xE0, 0, 0, 0, 0],
                [0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0],
            ];
            let tag = tags[rng.below(tags.len())];
            let end = (at + 8).min(bytes.len());
            bytes[at..end].copy_from_slice(&tag[..end - at]);
        }
    }
}

/// Parses `bytes` every way there is; any outcome but a panic is fine.
fn exercise(bytes: &[u8]) {
    for mode in [LoadMode::Full, LoadMode::HeaderFirst] {
        if let Ok(file) = parse_bytes(bytes, mode)
            && let Some(info) = &file.pixel_data
        {
            let _ = read_pixel_data(Cursor::new(bytes), info);
        }
    }
}

#[test]
fn ten_thousand_mutated_inputs_never_panic() {
    let mut rng = Rng(SEED);
    for iteration in 0..ITERATIONS {
        let (name, bytes) = mutated(&mut rng);
        if catch_unwind(AssertUnwindSafe(|| exercise(&bytes))).is_err() {
            panic!("iteration {iteration}, from {name}: the parser panicked on {bytes:02X?}");
        }
    }
}

/// The next mutated input from `rng`, with its seed's name.
fn mutated(rng: &mut Rng) -> (&'static str, Vec<u8>) {
    let (name, seed) = COMMITTED[rng.below(COMMITTED.len())];
    let mut bytes = seed.to_vec();
    for _ in 0..1 + rng.below(8) {
        mutate(rng, &mut bytes);
    }
    (name, bytes)
}

#[test]
fn mutated_inputs_that_parse_write_back_identical() {
    let mut rng = Rng(SEED);
    let mut parsed = 0;
    for iteration in 0..ITERATIONS {
        let (name, bytes) = mutated(&mut rng);
        for mode in [LoadMode::Full, LoadMode::HeaderFirst] {
            let Ok(file) = parse_bytes(&bytes, mode) else {
                continue;
            };
            parsed += 1;
            let mut out = Vec::new();
            file.write(&mut out, Some(&mut Cursor::new(&bytes)))
                .unwrap_or_else(|e| panic!("iteration {iteration}, from {name}, {mode:?}: {e}"));
            if out != bytes {
                let at = out.iter().zip(&bytes).position(|(a, b)| a != b);
                panic!(
                    "iteration {iteration}, from {name}, {mode:?}: written back differently \
                     (first difference at {at:?}, lengths {} and {}): {bytes:02X?}",
                    out.len(),
                    bytes.len()
                );
            }
        }
    }
    // The property is not empty.
    assert!(parsed > ITERATIONS / 10, "only {parsed} inputs parsed");
}

#[test]
fn the_unmutated_seeds_parse_or_skip_as_expected() {
    for (name, bytes) in COMMITTED {
        let result = parse_bytes(bytes, LoadMode::Full);
        assert_eq!(result.is_ok(), name != "raw_dataset.dcm", "{name}");
    }
}

#[test]
fn the_generator_is_deterministic() {
    let draw = || {
        let mut rng = Rng(SEED);
        let mut bytes = COMMITTED[0].1.to_vec();
        for _ in 0..32 {
            mutate(&mut rng, &mut bytes);
        }
        bytes
    };
    assert_eq!(draw(), draw());
}
