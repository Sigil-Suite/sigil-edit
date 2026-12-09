// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading Pixel Data after a header-first load.

use std::io::{Read, Seek};

use crate::source::Source;
use crate::{Length, LoadError, PixelDataInfo, SkipReason};

/// Reads the raw value of the Pixel Data `info` describes from `source`, the
/// same file it was parsed from. For encapsulated data this is every byte
/// from the first item header through the sequence delimiter.
///
/// Fails with [`LoadError::NotSeekable`] for a deflated file, which has no
/// offset to read from, and with the truncation reason when the source is
/// now too short.
pub fn read_pixel_data(
    source: impl Read + Seek,
    info: &PixelDataInfo,
) -> Result<Vec<u8>, LoadError> {
    let offset = info.offset.ok_or(LoadError::NotSeekable)?;
    let length = match (info.length, info.scanned_length) {
        (Length::Defined(n), _) => u64::from(n),
        (Length::Undefined, Some(n)) => n,
        (Length::Undefined, None) => return Err(SkipReason::Truncated.into()),
    };
    let mut src = Source::new(source)?;
    src.seek_to(offset)?;
    src.read_vec(length)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn info(offset: u64, length: Length, scanned_length: Option<u64>) -> PixelDataInfo {
        PixelDataInfo {
            tag: 0x7FE0_0010,
            offset: Some(offset),
            length,
            encapsulated: length == Length::Undefined,
            scanned_length,
        }
    }

    #[test]
    fn reads_the_recorded_range() {
        let source = Cursor::new((0..10).collect::<Vec<u8>>());
        let value = read_pixel_data(source.clone(), &info(2, Length::Defined(3), None)).unwrap();
        assert_eq!(value, [2, 3, 4]);
        let value = read_pixel_data(source, &info(6, Length::Undefined, Some(4))).unwrap();
        assert_eq!(value, [6, 7, 8, 9]);
    }

    #[test]
    fn a_source_that_has_become_shorter_is_truncated() {
        let source = Cursor::new(vec![0; 10]);
        for info in [
            info(8, Length::Defined(3), None),
            info(11, Length::Defined(0), None),
            info(0, Length::Undefined, Some(11)),
            info(0, Length::Undefined, None),
        ] {
            assert_eq!(
                read_pixel_data(source.clone(), &info)
                    .unwrap_err()
                    .skip_reason(),
                Some(SkipReason::Truncated),
                "{info:?}"
            );
        }
    }
}
