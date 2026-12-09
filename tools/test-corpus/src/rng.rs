// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A seeded generator for the corpus's UIDs and pixel values.
//!
//! Everything random in the corpus comes from one [`Rng`], drawn in a fixed
//! order, so the same seed always gives the same bytes.

/// A splitmix64 generator.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// A generator started from `seed`.
    pub fn new(seed: u64) -> Self {
        Rng { state: seed }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `bound`, which must not be 0.
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }

    /// A UID under the `2.25.` root (PS3.5 §B.2): the decimal of a non-zero
    /// 128-bit number, at most 44 characters.
    pub fn uid(&mut self) -> String {
        loop {
            let n = u128::from(self.next_u64()) << 64 | u128::from(self.next_u64());
            if n != 0 {
                return format!("2.25.{n}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        assert_ne!(Rng::new(7).next_u64(), Rng::new(8).next_u64());
    }

    #[test]
    fn uids_are_valid_2_25_uids() {
        let mut rng = Rng::new(1);
        for _ in 0..1000 {
            let uid = rng.uid();
            assert!(uid.starts_with("2.25."), "{uid}");
            assert!(uid.len() <= 44, "{uid}");
            assert!(sigiledit_standard::vr::is_uid(&uid), "{uid}");
            assert!(!uid[5..].starts_with('0'), "{uid}");
        }
    }

    #[test]
    fn below_stays_below_its_bound() {
        let mut rng = Rng::new(3);
        assert!((0..1000).all(|_| rng.below(10) < 10));
    }
}
