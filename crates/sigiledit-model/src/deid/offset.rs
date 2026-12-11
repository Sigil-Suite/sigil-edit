// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The date offset the De-identify dialog's *Date offset* row takes
//! (requirements 7.2 and 7.4): a whole, signed number of days.
//!
//! - [`parse_offset`] reads what the user typed: `-42`, `-42 days`, `+7`,
//!   `1 day`, with an ASCII hyphen or a minus sign (U+2212). Empty text is
//!   no offset typed. A fraction, a word or a number too large for the
//!   engine is refused, with a reason.
//! - [`random_offset`] is the offset used when none is typed: drawn once
//!   per patient each time the dialog opens, never 0, within
//!   [`RANDOM_RANGE`] days either way.
//! - [`offset_text`] writes an offset as the dialog shows it: `-42 days`,
//!   `+1 day`.

use crate::uids::random_u128;

/// The most days either way [`random_offset`] draws.
pub const RANDOM_RANGE: i32 = 365;

/// Why typed text is not a date offset. Carries no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetError {
    /// Not a whole number of days, such as `1.5` or `abc`.
    NotWholeDays,
    /// A whole number, but too large to use.
    TooLarge,
}

impl std::fmt::Display for OffsetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            OffsetError::NotWholeDays => "Type a whole number of days, such as -42",
            OffsetError::TooLarge => "Too many days",
        })
    }
}

impl std::error::Error for OffsetError {}

/// The offset typed in `text`: `Ok(None)` when it is empty or only spaces.
/// See the [module documentation](self).
pub fn parse_offset(text: &str) -> Result<Option<i32>, OffsetError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let number = text
        .strip_suffix("days")
        .or_else(|| text.strip_suffix("day"))
        .unwrap_or(text)
        .trim_end();
    let (negative, digits) = if let Some(rest) = number.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = number.strip_prefix('\u{2212}') {
        (true, rest)
    } else if let Some(rest) = number.strip_prefix('+') {
        (false, rest)
    } else {
        (false, number)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(OffsetError::NotWholeDays);
    }
    let magnitude: i64 = digits.parse().map_err(|_| OffsetError::TooLarge)?;
    let days = if negative { -magnitude } else { magnitude };
    i32::try_from(days)
        .map(Some)
        .map_err(|_| OffsetError::TooLarge)
}

/// A new random offset: see [`offset_from`].
pub fn random_offset() -> i32 {
    offset_from(random_u128())
}

/// The offset the number `n` gives: never 0, within [`RANDOM_RANGE`] days
/// either way, every such offset as likely.
pub fn offset_from(n: u128) -> i32 {
    let span = 2 * RANDOM_RANGE as u128;
    let step = i32::try_from(n % span).expect("below 730");
    // 0..730 onto -365..=-1 and 1..=365.
    if step < RANDOM_RANGE {
        step - RANDOM_RANGE
    } else {
        step - RANDOM_RANGE + 1
    }
}

/// `days` as the dialog writes it: `-42 days`, `+7 days`, `+1 day`, `0
/// days`.
pub fn offset_text(days: i32) -> String {
    let unit = if days.unsigned_abs() == 1 {
        "day"
    } else {
        "days"
    };
    if days > 0 {
        format!("+{days} {unit}")
    } else {
        format!("{days} {unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req-7.2 @req-7.4 @unit: a whole signed number of days is read, with
    // or without its unit; empty is no offset.
    #[test]
    fn whole_signed_days_are_read() {
        assert_eq!(parse_offset("-42"), Ok(Some(-42)));
        assert_eq!(parse_offset("-42 days"), Ok(Some(-42)));
        assert_eq!(parse_offset(" -42days "), Ok(Some(-42)));
        assert_eq!(parse_offset("\u{2212}42 days"), Ok(Some(-42)));
        assert_eq!(parse_offset("+7"), Ok(Some(7)));
        assert_eq!(parse_offset("7"), Ok(Some(7)));
        assert_eq!(parse_offset("1 day"), Ok(Some(1)));
        assert_eq!(parse_offset("0"), Ok(Some(0)));
        assert_eq!(parse_offset(""), Ok(None));
        assert_eq!(parse_offset("   "), Ok(None));
    }

    // @req-7.2 @req-7.4 @unit: a fraction, a word and a number too large are
    // refused.
    #[test]
    fn fractions_words_and_overflow_are_refused() {
        assert_eq!(parse_offset("1.5"), Err(OffsetError::NotWholeDays));
        assert_eq!(parse_offset("abc"), Err(OffsetError::NotWholeDays));
        assert_eq!(parse_offset("days"), Err(OffsetError::NotWholeDays));
        assert_eq!(parse_offset("-"), Err(OffsetError::NotWholeDays));
        assert_eq!(parse_offset("--4"), Err(OffsetError::NotWholeDays));
        assert_eq!(parse_offset("4 weeks"), Err(OffsetError::NotWholeDays));
        assert_eq!(parse_offset("3000000000"), Err(OffsetError::TooLarge));
        assert_eq!(
            parse_offset("99999999999999999999999"),
            Err(OffsetError::TooLarge)
        );
        assert_eq!(parse_offset("-2147483648"), Ok(Some(i32::MIN)));
    }

    // @req-7.2 @unit: a random offset is never 0 and within the range, and
    // every value of the range can be drawn.
    #[test]
    fn a_random_offset_is_non_zero_and_in_range() {
        for _ in 0..200 {
            let days = random_offset();
            assert_ne!(days, 0);
            assert!((-RANDOM_RANGE..=RANDOM_RANGE).contains(&days), "{days}");
        }
        let all: std::collections::HashSet<i32> = (0..730u128).map(offset_from).collect();
        assert_eq!(all.len(), 730);
        assert!(!all.contains(&0));
        assert!(all.contains(&-365) && all.contains(&365));
    }

    #[test]
    fn an_offset_is_written_with_its_sign_and_unit() {
        assert_eq!(offset_text(-42), "-42 days");
        assert_eq!(offset_text(7), "+7 days");
        assert_eq!(offset_text(1), "+1 day");
        assert_eq!(offset_text(-1), "-1 day");
        assert_eq!(offset_text(0), "0 days");
    }
}
