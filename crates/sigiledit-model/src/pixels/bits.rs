// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading untrusted bytes: every read checks what is left first.

use super::error::PixelError;

/// A cursor over bytes whose reads fail with [`PixelError::Truncated`] at
/// the end, never panicking.
pub(crate) struct ByteReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> ByteReader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        ByteReader { bytes, at: 0 }
    }

    /// Where the cursor is.
    pub(crate) fn position(&self) -> usize {
        self.at
    }

    /// The bytes not read yet.
    pub(crate) fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }

    /// Moves the cursor to `at`, which may be the end.
    pub(crate) fn seek(&mut self, at: usize) -> Result<(), PixelError> {
        if at > self.bytes.len() {
            return Err(PixelError::Truncated);
        }
        self.at = at;
        Ok(())
    }

    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8], PixelError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|&end| end <= self.bytes.len())
            .ok_or(PixelError::Truncated)?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, PixelError> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u16_be(&mut self) -> Result<u16, PixelError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub(crate) fn u16_le(&mut self) -> Result<u16, PixelError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub(crate) fn u32_le(&mut self) -> Result<u32, PixelError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

/// A JPEG marker segment's body: its two-byte length, which counts
/// itself, then that many bytes less two.
pub(crate) fn segment<'a>(reader: &mut ByteReader<'a>) -> Result<&'a [u8], PixelError> {
    let length = usize::from(reader.u16_be()?);
    if length < 2 {
        return Err(PixelError::corrupt(
            "a marker segment shorter than its length",
        ));
    }
    reader.take(length - 2)
}

/// Skips to the next JPEG marker from where `reader` is, past any fill
/// bytes, and returns its code (the byte after `FF`).
pub(crate) fn next_marker(reader: &mut ByteReader<'_>) -> Result<u8, PixelError> {
    loop {
        if reader.u8()? != 0xFF {
            continue;
        }
        let mut code = reader.u8()?;
        while code == 0xFF {
            code = reader.u8()?;
        }
        if code != 0x00 {
            return Ok(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stop_at_the_end_without_moving() {
        let mut reader = ByteReader::new(&[1, 2, 3]);
        assert_eq!(reader.u16_be(), Ok(0x0102));
        assert_eq!(reader.u16_be(), Err(PixelError::Truncated));
        assert_eq!(reader.position(), 2);
        assert_eq!(reader.u8(), Ok(3));
        assert_eq!(reader.take(usize::MAX), Err(PixelError::Truncated));
        assert_eq!(reader.seek(4), Err(PixelError::Truncated));
    }

    #[test]
    fn markers_are_found_past_fill_and_stuffed_bytes() {
        let mut reader = ByteReader::new(&[0x12, 0xFF, 0x00, 0xFF, 0xFF, 0xD9]);
        assert_eq!(next_marker(&mut reader), Ok(0xD9));
        let mut reader = ByteReader::new(&[0x00, 0x03, 0xAA, 0xBB]);
        assert_eq!(segment(&mut reader), Ok(&[0xAA][..]));
        let mut reader = ByteReader::new(&[0x00, 0x01]);
        assert!(matches!(segment(&mut reader), Err(PixelError::Corrupt(_))));
    }
}
