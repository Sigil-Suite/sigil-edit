// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! New UIDs (requirement 6.1): every UID SigilEdit makes is a UUID-derived
//! UID under the `2.25` root (PS3.5 B.2), `2.25.` and the decimal form of a
//! 128-bit number, so it is at most 44 characters long and needs no
//! organisation root.
//!
//! [`new_uid`] takes its numbers from the caller, so a test can pass a
//! fixed sequence; [`random_u128`] is the source the app uses. It uses only
//! the standard library: the hasher keys the process is given at random,
//! the clock where there is one, and a counter, so two calls never give the
//! same number in one process.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// The root of a UUID-derived UID (PS3.5 B.2).
pub const UUID_ROOT: &str = "2.25";

/// A UID that is valid (dot-separated numbers without leading zeros, at
/// most 64 characters) and is not `old`: `2.25.` and the decimal form of
/// the first number `rng` gives that makes one differing from `old`.
/// Padding on `old` is ignored.
pub fn new_uid(old: &str, rng: &mut impl FnMut() -> u128) -> String {
    let old = old.trim_matches(|c| c == '\0' || c == ' ');
    loop {
        let uid = format!("{UUID_ROOT}.{}", rng());
        if uid != old {
            return uid;
        }
    }
}

/// A 128-bit number no earlier call in this process gave: two 64-bit
/// hashes, each keyed at random by a new [`RandomState`], of a counter and,
/// where there is a clock, the time.
pub fn random_u128() -> u128 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let half = |salt: u64| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u64(count);
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            hasher.write_u128(now.as_nanos());
        }
        hasher.finish()
    };
    let high = u128::from(half(0x5167_1100));
    let low = u128::from(half(0x5167_1101));
    // The counter in the low bits keeps every number of the process apart
    // even should the hashes repeat.
    (high << 64 | low) ^ u128::from(count)
}

/// A new UID for `old`: [`new_uid`] with [`random_u128`].
pub fn fresh_uid(old: &str) -> String {
    new_uid(old, &mut random_u128)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_standard::vr::is_uid;

    // @req-6.1 @unit: a new UID is valid, at most 64 characters, under 2.25.
    #[test]
    fn a_new_uid_is_valid_and_short_enough() {
        for value in [0, 1, 42, u128::MAX] {
            let uid = new_uid("1.2.3", &mut || value);
            assert!(is_uid(&uid), "{uid}");
            assert!(uid.len() <= 64);
            assert_eq!(uid, format!("2.25.{value}"));
        }
        assert_eq!(new_uid("", &mut || u128::MAX).len(), 44);
    }

    // @req-6.1 @unit: a UID equal to the old one is never given: the next
    // number is tried.
    #[test]
    fn a_new_uid_differs_from_the_old_one() {
        let mut numbers = [7, 7, 8].into_iter();
        let uid = new_uid("2.25.7\0", &mut || numbers.next().unwrap());
        assert_eq!(uid, "2.25.8");
        assert_eq!(numbers.next(), None);
    }

    // @req-6.1 @unit: the app's source never repeats in a process.
    #[test]
    fn fresh_uids_are_valid_and_distinct() {
        let uids: std::collections::HashSet<String> = (0..1000).map(|_| fresh_uid("1.2")).collect();
        assert_eq!(uids.len(), 1000);
        assert!(uids.iter().all(|uid| is_uid(uid) && uid != "1.2"));
    }
}
