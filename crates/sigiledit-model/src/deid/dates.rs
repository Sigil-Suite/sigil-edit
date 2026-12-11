// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Date shifting by a fixed offset (requirement 7.4): a DA value, or the
//! date part of a DT value, moved by a whole number of days.
//!
//! - **DA** is `YYYYMMDD`. Each value of a multi-valued element (split on
//!   `\`) is shifted; an empty value stays empty.
//! - **DT** is `YYYYMMDD[HHMMSS[.F]][&ZZXX]`. Only the first eight
//!   characters change: the time, its fraction and the UTC offset are kept
//!   byte for byte, so time-of-day is unchanged. A DT that gives only a
//!   year, or a year and month, has no day to shift and fails.
//! - **Failures.** A value that is not a real calendar date, has the wrong
//!   length, or would move outside the years 0001 to 9999, fails with a
//!   [`DeidFailure`] and is never silently kept. A failure carries no value.
//!
//! The arithmetic is on days since 1970-01-01 in the proleptic Gregorian
//! calendar (Howard Hinnant's `days_from_civil`), so leap years and month
//! and year boundaries come out right and the interval between any two
//! dates is the same after the shift as before.
//!
//! Padding (trailing spaces or NUL) is dropped from the value; the caller
//! stores the result with [`sigiledit_dicom::DicomFile::set_value`], which
//! pads it again.

use super::DeidFailure;

/// Days from 1970-01-01 to `year`-`month`-`day`, proleptic Gregorian.
pub(crate) fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date `days` after 1970-01-01, as (year, month, day): the inverse of
/// [`days_from_civil`].
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        _ => 28,
    }
}

/// `YYYYMMDD` moved by `offset` days.
fn shift_ymd(date: &[u8], offset: i32) -> Result<[u8; 8], DeidFailure> {
    if date.len() != 8 || !date.iter().all(u8::is_ascii_digit) {
        return Err(DeidFailure::InvalidDate);
    }
    let number = |range: std::ops::Range<usize>| {
        date[range]
            .iter()
            .fold(0u32, |n, digit| n * 10 + u32::from(digit - b'0'))
    };
    let (year, month, day) = (i64::from(number(0..4)), number(4..6), number(6..8));
    if year < 1 || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(DeidFailure::InvalidDate);
    }
    let (year, month, day) = civil_from_days(days_from_civil(year, month, day) + i64::from(offset));
    if !(1..=9999).contains(&year) {
        return Err(DeidFailure::OutOfRange);
    }
    let text = format!("{year:04}{month:02}{day:02}");
    let mut out = [0u8; 8];
    out.copy_from_slice(text.as_bytes());
    Ok(out)
}

/// The value without its trailing padding.
fn unpadded(value: &[u8]) -> &[u8] {
    let end = value
        .iter()
        .rposition(|&b| b != b' ' && b != 0)
        .map_or(0, |i| i + 1);
    &value[..end]
}

/// Each `\`-separated value of `value` passed through `shift`, empty values
/// kept empty.
fn each_value(
    value: &[u8],
    mut shift: impl FnMut(&[u8]) -> Result<Vec<u8>, DeidFailure>,
) -> Result<Vec<u8>, DeidFailure> {
    let mut out = Vec::with_capacity(value.len());
    for (index, part) in unpadded(value).split(|&b| b == b'\\').enumerate() {
        if index > 0 {
            out.push(b'\\');
        }
        let part = unpadded(part);
        if !part.is_empty() {
            out.extend(shift(part)?);
        }
    }
    Ok(out)
}

/// A DA value moved by `offset` days. Multi-valued values are shifted one
/// by one; empty values stay empty.
pub fn shift_da(value: &[u8], offset: i32) -> Result<Vec<u8>, DeidFailure> {
    each_value(value, |date| Ok(shift_ymd(date, offset)?.to_vec()))
}

/// A DT value moved by `offset` days: its first eight characters, the date,
/// shifted, and the rest (time, fraction and UTC offset) kept byte for byte.
/// A DT without a day fails with [`DeidFailure::PartialDate`].
pub fn shift_dt(value: &[u8], offset: i32) -> Result<Vec<u8>, DeidFailure> {
    each_value(value, |dt| {
        let digits = dt.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits < 8 {
            // `YYYY`, `YYYYMM` or either with a UTC offset: no day to shift.
            return Err(if (4..8).contains(&digits) {
                DeidFailure::PartialDate
            } else {
                DeidFailure::InvalidDate
            });
        }
        let rest = &dt[8..];
        if !rest
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-'))
        {
            return Err(DeidFailure::InvalidDate);
        }
        let mut out = shift_ymd(&dt[..8], offset)?.to_vec();
        out.extend_from_slice(rest);
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn da(value: &str, offset: i32) -> Result<String, DeidFailure> {
        shift_da(value.as_bytes(), offset).map(|v| String::from_utf8(v).unwrap())
    }

    fn dt(value: &str, offset: i32) -> Result<String, DeidFailure> {
        shift_dt(value.as_bytes(), offset).map(|v| String::from_utf8(v).unwrap())
    }

    // @req-7.4 @unit: the day count round-trips and starts at the epoch.
    #[test]
    fn days_and_dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(1, 1, 1), -719_162);
        for days in (-719_162..=2_932_896).step_by(997) {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{y}-{m}-{d}");
        }
    }

    // @req-7.4 @unit: positive and negative offsets, across month and year
    // boundaries.
    #[test]
    fn dates_move_by_whole_days_across_boundaries() {
        assert_eq!(da("20240115", -30).unwrap(), "20231216");
        assert_eq!(da("20231216", 30).unwrap(), "20240115");
        assert_eq!(da("20241231", 1).unwrap(), "20250101");
        assert_eq!(da("20250101", -1).unwrap(), "20241231");
        assert_eq!(da("20240430", 1).unwrap(), "20240501");
        assert_eq!(da("20240101", 0).unwrap(), "20240101");
        assert_eq!(da("20240101", 366).unwrap(), "20250101");
    }

    // @req-7.4 @unit: leap days, and the century rules at 1900, 2000 and 2100.
    #[test]
    fn leap_years_follow_the_gregorian_rules() {
        assert_eq!(da("20240228", 1).unwrap(), "20240229");
        assert_eq!(da("20240229", 1).unwrap(), "20240301");
        assert_eq!(da("20230228", 1).unwrap(), "20230301");
        assert_eq!(da("20000228", 1).unwrap(), "20000229");
        // 1900 and 2100 are not leap years.
        assert_eq!(da("19000228", 1).unwrap(), "19000301");
        assert_eq!(da("21000228", 1).unwrap(), "21000301");
        assert_eq!(da("19000101", -1).unwrap(), "18991231");
        assert_eq!(da("21000101", -1).unwrap(), "20991231");
        assert_eq!(da("20240229", -365).unwrap(), "20230301");
        assert_eq!(da("19000229", 0), Err(DeidFailure::InvalidDate));
        assert_eq!(da("20240229", 0).unwrap(), "20240229");
    }

    // @req-7.4 @unit: the interval between two dates is unchanged by any
    // offset.
    #[test]
    fn intervals_between_dates_are_kept() {
        let pairs = [
            ("19000101", "21001231"),
            ("20240229", "20250301"),
            ("19700101", "19691231"),
            ("20231216", "20240115"),
        ];
        let day = |text: &str| {
            let n = |r: std::ops::Range<usize>| text[r].parse::<u32>().unwrap();
            days_from_civil(i64::from(n(0..4)), n(4..6), n(6..8))
        };
        for offset in [-36_500, -365, -42, -30, -1, 0, 1, 29, 400, 36_500] {
            for (a, b) in pairs {
                let (sa, sb) = (da(a, offset).unwrap(), da(b, offset).unwrap());
                assert_eq!(day(&sb) - day(&sa), day(b) - day(a), "{a} {b} {offset}");
                assert_eq!(day(&sa) - day(a), i64::from(offset));
            }
        }
    }

    // @req-7.4 @unit: every value of a multi-valued DA moves; padding is
    // dropped, empty values stay empty.
    #[test]
    fn multi_valued_dates_shift_each_value() {
        assert_eq!(da("20240101\\20240201 ", -1).unwrap(), "20231231\\20240131");
        assert_eq!(
            da("20240101\\\\20240103", 1).unwrap(),
            "20240102\\\\20240104"
        );
        assert_eq!(da("", 5).unwrap(), "");
        assert_eq!(da("20240101\0", 1).unwrap(), "20240102");
    }

    // @req-7.4 @unit: a value that cannot be shifted fails, never kept.
    #[test]
    fn bad_dates_fail() {
        for bad in [
            "2024011",
            "202401011",
            "2024.01.01",
            "20241301",
            "20240100",
            "00000101",
            "abcdefgh",
            "20240101-20240201",
        ] {
            assert!(da(bad, 1).is_err(), "{bad}");
        }
        assert_eq!(da("99991231", 1), Err(DeidFailure::OutOfRange));
        assert_eq!(da("00010101", -1), Err(DeidFailure::OutOfRange));
        assert_eq!(da("20240101\\bad", 1), Err(DeidFailure::InvalidDate));
    }

    // @req-7.4 @unit: a DT's date moves and its time, fraction and UTC
    // offset stay byte for byte.
    #[test]
    fn date_times_keep_their_time_of_day() {
        assert_eq!(dt("20240115", -30).unwrap(), "20231216");
        assert_eq!(dt("20240115093000", -30).unwrap(), "20231216093000");
        assert_eq!(
            dt("20240115093000.123456", -30).unwrap(),
            "20231216093000.123456"
        );
        assert_eq!(
            dt("20240115093000.1+0100 ", -30).unwrap(),
            "20231216093000.1+0100"
        );
        assert_eq!(dt("2024011523-0500", 1).unwrap(), "2024011623-0500");
        assert_eq!(dt("20241231235959", 1).unwrap(), "20250101235959");
    }

    // @req-7.4 @unit: a DT without a day cannot move by whole days.
    #[test]
    fn partial_date_times_fail() {
        assert_eq!(dt("2024", 1), Err(DeidFailure::PartialDate));
        assert_eq!(dt("202401", 1), Err(DeidFailure::PartialDate));
        assert_eq!(dt("202401+0100", 1), Err(DeidFailure::PartialDate));
        assert_eq!(dt("20", 1), Err(DeidFailure::InvalidDate));
        assert_eq!(dt("20240101T1200", 1), Err(DeidFailure::InvalidDate));
        assert_eq!(dt("20241301120000", 1), Err(DeidFailure::InvalidDate));
    }
}
