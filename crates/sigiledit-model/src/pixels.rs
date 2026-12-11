// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pixel loading for the graphics view (requirements 2.3, 8.2, 8.3).
//!
//! Files open header-first: their Pixel Data is not read until a series is
//! chosen in the graphics view, and then only that series'
//! ([`series::SeriesLoad`]). Each file's raw Pixel Data is read again from
//! where it was parsed (`sigiledit_dicom::read_pixel_data`), split into
//! frames ([`frames`]), and each frame decoded on its own to its stored
//! values ([`Frame`]):
//!
//! | Transfer syntax | Decoder |
//! | --- | --- |
//! | Implicit and Explicit VR Little Endian, Explicit VR Big Endian, Encapsulated Uncompressed | [`frames::native_frame`] |
//! | RLE Lossless | [`rle`], in-house |
//! | JPEG Baseline (Process 1), JPEG Extended (Process 2 & 4) with 8-bit samples | [`jpeg`], through `jpeg-decoder` |
//! | JPEG Lossless (Process 14, and its Selection Value 1) | [`jpeg_lossless`], in-house |
//! | JPEG-LS Lossless and Near-Lossless | [`jpeg_ls`], in-house |
//! | JPEG 2000 and JPEG 2000 Lossless | [`jpeg2000`], through `hayro-jpeg2000` |
//!
//! Any other transfer syntax has no decoder ([`codec::codec_for`]): its
//! series is not drawn, with a message naming it, and its tags stay
//! editable.
//!
//! Decoded frames are for display only. Nothing here writes or changes a
//! file: the workspace keeps no decoded data, so a save copies each file's
//! Pixel Data from its source untouched, in its transfer syntax (8.2).
//!
//! Every decoder works on untrusted bytes: it checks each length against
//! what is left before it reads or allocates, and fails with a
//! [`PixelError`] rather than panicking. A frame's size comes from the
//! header (Rows, Columns, Samples per Pixel), never from the compressed
//! stream alone, and is capped at [`MAX_FRAME_SAMPLES`].
//!
//! Colour conversion (YBR, palette), MONOCHROME1 and rescale are left to
//! the views that draw the values: a frame holds what was stored, except
//! where the codec itself converts colour, which [`Frame::photometric`]
//! says.

pub mod codec;
pub mod error;
pub mod frames;
pub mod jpeg;
pub mod jpeg2000;
pub mod jpeg_lossless;
pub mod jpeg_ls;
pub mod rle;
pub mod series;

mod bits;

#[cfg(test)]
mod fuzz;

pub use codec::{Codec, codec_for};
pub use error::PixelError;
pub use frames::{EncapsulatedFrames, PixelParams, decode_frame, native_frame};
pub use series::{FilePixels, SeriesError, SeriesLoad, SeriesPixels, load_series};

/// The most samples one frame may have: 16,384 × 16,384, one sample per
/// pixel. A header that asks for more is refused before anything is
/// allocated.
pub const MAX_FRAME_SAMPLES: usize = 1 << 28;

/// One decoded frame: its stored values, row by row, the samples of each
/// pixel together (R, G, B for colour), whatever the Planar Configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Rows (0028,0010).
    pub rows: u16,
    /// Columns (0028,0011).
    pub columns: u16,
    /// Samples per Pixel (0028,0002): 1, or 3 for colour.
    pub samples_per_pixel: u16,
    /// The Photometric Interpretation of the values: the file's, or `RGB`
    /// where the codec converted the colour itself, as JPEG baseline does
    /// for YBR and JPEG 2000 for YBR_RCT and YBR_ICT.
    pub photometric: String,
    /// The values, masked to Bits Stored and, for signed data, sign
    /// extended.
    pub values: FrameValues,
}

/// The stored values of a [`Frame`]: 16 bits each when Bits Allocated is
/// 16 or less, 32 otherwise; signed when Pixel Representation is 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameValues {
    /// Unsigned, Bits Allocated 16 or less.
    U16(Vec<u16>),
    /// Signed, Bits Allocated 16 or less.
    I16(Vec<i16>),
    /// Unsigned, Bits Allocated 32.
    U32(Vec<u32>),
    /// Signed, Bits Allocated 32.
    I32(Vec<i32>),
}

impl FrameValues {
    /// How many values there are.
    pub fn len(&self) -> usize {
        match self {
            FrameValues::U16(values) => values.len(),
            FrameValues::I16(values) => values.len(),
            FrameValues::U32(values) => values.len(),
            FrameValues::I32(values) => values.len(),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The value at `index`, widened, or `None` past the end.
    pub fn get(&self, index: usize) -> Option<i64> {
        match self {
            FrameValues::U16(values) => values.get(index).map(|&v| i64::from(v)),
            FrameValues::I16(values) => values.get(index).map(|&v| i64::from(v)),
            FrameValues::U32(values) => values.get(index).map(|&v| i64::from(v)),
            FrameValues::I32(values) => values.get(index).map(|&v| i64::from(v)),
        }
    }

    /// Every value, widened, in order.
    pub fn to_i64(&self) -> Vec<i64> {
        (0..self.len())
            .filter_map(|index| self.get(index))
            .collect()
    }
}
