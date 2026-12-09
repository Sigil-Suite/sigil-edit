// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A reader that knows how many bytes remain, so that no declared length is
//! trusted before it is checked.
//!
//! It reads exactly the bytes asked for and buffers nothing, so a
//! header-first parse never pulls in bytes of the Pixel Data value.

use std::io::{Read, Seek, SeekFrom};

use crate::{ByteOrder, LoadError, SkipReason};

pub(crate) struct Source<R> {
    inner: R,
    pos: u64,
    len: u64,
}

impl<R: Read + Seek> Source<R> {
    /// Wraps `inner`, positioned at its start.
    pub(crate) fn new(mut inner: R) -> Result<Self, LoadError> {
        let len = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(0))?;
        Ok(Source { inner, pos: 0, len })
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(crate) fn pos(&self) -> u64 {
        self.pos
    }

    pub(crate) fn remaining(&self) -> u64 {
        self.len.saturating_sub(self.pos)
    }

    fn check(&self, n: u64) -> Result<(), LoadError> {
        if n > self.remaining() {
            Err(LoadError::Skip(SkipReason::Truncated))
        } else {
            Ok(())
        }
    }

    pub(crate) fn seek_to(&mut self, pos: u64) -> Result<(), LoadError> {
        if pos > self.len {
            return Err(LoadError::Skip(SkipReason::Truncated));
        }
        self.inner.seek(SeekFrom::Start(pos))?;
        self.pos = pos;
        Ok(())
    }

    /// Skips `n` bytes without reading them.
    pub(crate) fn skip(&mut self, n: u64) -> Result<(), LoadError> {
        self.check(n)?;
        self.seek_to(self.pos + n)
    }

    pub(crate) fn read_array<const N: usize>(&mut self) -> Result<[u8; N], LoadError> {
        self.check(N as u64)?;
        let mut bytes = [0; N];
        self.inner.read_exact(&mut bytes)?;
        self.pos += N as u64;
        Ok(bytes)
    }

    /// Reads `n` bytes. A length past the end of the data is refused before
    /// anything is allocated.
    pub(crate) fn read_vec(&mut self, n: u64) -> Result<Vec<u8>, LoadError> {
        self.check(n)?;
        let n = usize::try_from(n).map_err(|_| LoadError::Skip(SkipReason::Truncated))?;
        let mut bytes = vec![0; n];
        self.inner.read_exact(&mut bytes)?;
        self.pos += n as u64;
        Ok(bytes)
    }

    pub(crate) fn read_u16(&mut self, order: ByteOrder) -> Result<u16, LoadError> {
        let bytes = self.read_array::<2>()?;
        Ok(match order {
            ByteOrder::Little => u16::from_le_bytes(bytes),
            ByteOrder::Big => u16::from_be_bytes(bytes),
        })
    }

    pub(crate) fn read_u32(&mut self, order: ByteOrder) -> Result<u32, LoadError> {
        let bytes = self.read_array::<4>()?;
        Ok(match order {
            ByteOrder::Little => u32::from_le_bytes(bytes),
            ByteOrder::Big => u32::from_be_bytes(bytes),
        })
    }

    pub(crate) fn read_tag(&mut self, order: ByteOrder) -> Result<u32, LoadError> {
        let group = self.read_u16(order)?;
        let element = self.read_u16(order)?;
        Ok(u32::from(group) << 16 | u32::from(element))
    }

    /// The next tag, without moving past it.
    pub(crate) fn peek_tag(&mut self, order: ByteOrder) -> Result<u32, LoadError> {
        let start = self.pos;
        let tag = self.read_tag(order)?;
        self.seek_to(start)?;
        Ok(tag)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn reads_track_the_position_and_respect_byte_order() {
        let mut src = Source::new(Cursor::new(vec![1, 2, 3, 4, 5, 6, 7, 8])).unwrap();
        assert_eq!(src.len(), 8);
        assert_eq!(src.read_u16(ByteOrder::Little).unwrap(), 0x0201);
        assert_eq!(src.read_u16(ByteOrder::Big).unwrap(), 0x0304);
        assert_eq!(src.peek_tag(ByteOrder::Little).unwrap(), 0x0605_0807);
        assert_eq!(src.pos(), 4);
        assert_eq!(src.read_tag(ByteOrder::Big).unwrap(), 0x0506_0708);
        assert_eq!(src.remaining(), 0);
    }

    #[test]
    fn a_length_past_the_end_is_truncation_and_moves_nothing() {
        let mut src = Source::new(Cursor::new(vec![0; 4])).unwrap();
        src.skip(1).unwrap();
        for n in [4, 0xFFFF_FFF0, u64::MAX] {
            assert_eq!(
                src.read_vec(n).unwrap_err().skip_reason(),
                Some(SkipReason::Truncated)
            );
            assert_eq!(
                src.skip(n).unwrap_err().skip_reason(),
                Some(SkipReason::Truncated)
            );
        }
        assert_eq!(src.pos(), 1);
        assert_eq!(src.read_vec(3).unwrap(), [0, 0, 0]);
        assert!(src.read_array::<1>().is_err());
    }
}
