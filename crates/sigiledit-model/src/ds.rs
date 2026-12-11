// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Numbers written as Decimal String (DS) by the semantic RT edits
//! (requirement 5.5): angles, positions and MU.
//!
//! [`ds_text`] gives the shortest text that reads back as exactly the
//! value, with no trailing zeros and no `+`: plain where that is shortest
//! (`250`, `0.25`, `-12.5`), or with an exponent (`1e-7`) where that is
//! shorter. A DS value holds at most 16 characters; a value whose shortest
//! form is longer, or that is not a finite number, is refused, so the
//! caller makes no command.

use std::fmt;

/// The most characters a DS value holds.
pub const DS_MAX_LEN: usize = 16;

/// Why a number cannot be written as DS.
#[derive(Clone, Debug, PartialEq)]
pub enum DsError {
    /// It is infinite or not a number.
    NotFinite,
    /// Its shortest exact form is longer than 16 characters.
    TooLong(f64),
}

impl fmt::Display for DsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DsError::NotFinite => f.write_str("The value is not a number."),
            DsError::TooLong(value) => write!(
                f,
                "{value} does not fit in a Decimal String of {DS_MAX_LEN} characters."
            ),
        }
    }
}

impl std::error::Error for DsError {}

/// `value` as DS: see the module documentation. `-0` is written `0`.
pub fn ds_text(value: f64) -> Result<String, DsError> {
    if !value.is_finite() {
        return Err(DsError::NotFinite);
    }
    let value = if value == 0.0 { 0.0 } else { value };
    // Both forms are Rust's shortest round-trip text of the value.
    let plain = format!("{value}");
    let exponent = format!("{value:e}");
    let shortest = if exponent.len() < plain.len() {
        exponent
    } else {
        plain
    };
    if shortest.len() > DS_MAX_LEN {
        return Err(DsError::TooLong(value));
    }
    Ok(shortest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortest_form_has_no_trailing_zeros() {
        assert_eq!(ds_text(250.0).unwrap(), "250");
        assert_eq!(ds_text(275.0).unwrap(), "275");
        assert_eq!(ds_text(0.25).unwrap(), "0.25");
        assert_eq!(ds_text(110.0001).unwrap(), "110.0001");
        assert_eq!(ds_text(-12.5).unwrap(), "-12.5");
        assert_eq!(ds_text(1.5e-7).unwrap(), "1.5e-7");
        assert_eq!(ds_text(1e20).unwrap(), "1e20");
        assert_eq!(ds_text(0.0).unwrap(), "0");
        assert_eq!(ds_text(-0.0).unwrap(), "0");
    }

    #[test]
    fn every_form_reads_back_as_the_value() {
        for value in [250.0, 0.3, 123.4567, 1e-7, 98765.4321, -0.5] {
            let text = ds_text(value).unwrap();
            assert_eq!(text.parse::<f64>().unwrap(), value, "{text}");
        }
    }

    #[test]
    fn sixteen_characters_fit_and_seventeen_do_not() {
        assert_eq!(ds_text(12345678901.2345).unwrap(), "12345678901.2345");
        assert_eq!(
            ds_text(123456789012.3456),
            Err(DsError::TooLong(123456789012.3456))
        );
        // 0.1 + 0.2 is 0.30000000000000004: 19 characters.
        assert!(matches!(ds_text(0.1 + 0.2), Err(DsError::TooLong(_))));
    }

    #[test]
    fn a_value_that_is_not_finite_is_refused() {
        assert_eq!(ds_text(f64::NAN), Err(DsError::NotFinite));
        assert_eq!(ds_text(f64::INFINITY), Err(DsError::NotFinite));
        assert_eq!(ds_text(f64::NEG_INFINITY), Err(DsError::NotFinite));
    }
}
