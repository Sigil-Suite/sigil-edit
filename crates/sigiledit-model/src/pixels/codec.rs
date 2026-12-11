// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which decoder a transfer syntax needs.
//!
//! `sigiledit_dicom::TransferSyntax` takes any UID it does not know to be
//! Explicit VR Little Endian, which is right for parsing the header, as
//! every encapsulated syntax is, but says nothing of whether its pixels can
//! be decoded. This table does.

use super::error::PixelError;

/// How a transfer syntax stores its pixels, as far as display goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    /// Uncompressed, in the Pixel Data value itself.
    Native,
    /// Uncompressed, one frame per fragment (Encapsulated Uncompressed
    /// Explicit VR Little Endian).
    EncapsulatedNative,
    /// RLE Lossless (PS3.5 Annex G).
    Rle,
    /// JPEG with the DCT: Baseline (Process 1) and Extended (Process 2 & 4).
    JpegBaseline,
    /// JPEG Lossless, Non-Hierarchical (Process 14), any predictor.
    JpegLossless,
    /// JPEG-LS, lossless or near-lossless.
    JpegLs,
    /// JPEG 2000, lossless or lossy.
    Jpeg2000,
}

/// The transfer syntaxes with a decoder, by UID.
const CODECS: [(&str, Codec); 14] = [
    ("1.2.840.10008.1.2", Codec::Native),
    ("1.2.840.10008.1.2.1", Codec::Native),
    // Deflated: native pixels, but inside the deflated body, which has no
    // offset to read them from; reading them says so.
    ("1.2.840.10008.1.2.1.99", Codec::Native),
    ("1.2.840.10008.1.2.2", Codec::Native),
    ("1.2.840.10008.1.2.1.98", Codec::EncapsulatedNative),
    ("1.2.840.10008.1.2.5", Codec::Rle),
    ("1.2.840.10008.1.2.4.50", Codec::JpegBaseline),
    ("1.2.840.10008.1.2.4.51", Codec::JpegBaseline),
    ("1.2.840.10008.1.2.4.57", Codec::JpegLossless),
    ("1.2.840.10008.1.2.4.70", Codec::JpegLossless),
    ("1.2.840.10008.1.2.4.80", Codec::JpegLs),
    ("1.2.840.10008.1.2.4.81", Codec::JpegLs),
    ("1.2.840.10008.1.2.4.90", Codec::Jpeg2000),
    ("1.2.840.10008.1.2.4.91", Codec::Jpeg2000),
];

/// The names of transfer syntaxes the message may need: those with no
/// decoder that a user may meet, so the message names them in words as
/// well as by UID.
const NAMES: [(&str, &str); 22] = [
    ("1.2.840.10008.1.2.4.52", "JPEG Extended (Process 3 & 5)"),
    ("1.2.840.10008.1.2.4.53", "JPEG Spectral Selection"),
    ("1.2.840.10008.1.2.4.55", "JPEG Full Progression"),
    (
        "1.2.840.10008.1.2.4.58",
        "JPEG Lossless, Non-Hierarchical (Process 15)",
    ),
    (
        "1.2.840.10008.1.2.4.92",
        "JPEG 2000 Part 2 Multi-component Lossless",
    ),
    ("1.2.840.10008.1.2.4.93", "JPEG 2000 Part 2 Multi-component"),
    ("1.2.840.10008.1.2.4.94", "JPIP Referenced"),
    ("1.2.840.10008.1.2.4.95", "JPIP Referenced Deflate"),
    ("1.2.840.10008.1.2.4.100", "MPEG2 Main Profile / Main Level"),
    ("1.2.840.10008.1.2.4.101", "MPEG2 Main Profile / High Level"),
    ("1.2.840.10008.1.2.4.102", "MPEG-4 AVC/H.264 High Profile"),
    (
        "1.2.840.10008.1.2.4.103",
        "MPEG-4 AVC/H.264 BD-compatible High Profile",
    ),
    (
        "1.2.840.10008.1.2.4.104",
        "MPEG-4 AVC/H.264 High Profile For 2D Video",
    ),
    (
        "1.2.840.10008.1.2.4.105",
        "MPEG-4 AVC/H.264 High Profile For 3D Video",
    ),
    (
        "1.2.840.10008.1.2.4.106",
        "MPEG-4 AVC/H.264 Stereo High Profile",
    ),
    ("1.2.840.10008.1.2.4.107", "HEVC/H.265 Main Profile"),
    ("1.2.840.10008.1.2.4.108", "HEVC/H.265 Main 10 Profile"),
    ("1.2.840.10008.1.2.4.110", "JPEG XL Lossless"),
    ("1.2.840.10008.1.2.4.111", "JPEG XL JPEG Recompression"),
    ("1.2.840.10008.1.2.4.112", "JPEG XL"),
    (
        "1.2.840.10008.1.2.4.201",
        "High-Throughput JPEG 2000 Lossless",
    ),
    ("1.2.840.10008.1.2.4.202", "High-Throughput JPEG 2000"),
];

/// The decoder for the transfer syntax `uid`, trailing NUL or space
/// padding ignored, or [`PixelError::UnsupportedTransferSyntax`] naming it.
pub fn codec_for(uid: &str) -> Result<Codec, PixelError> {
    let uid = uid.trim_end_matches(['\0', ' ']);
    CODECS
        .iter()
        .find(|(known, _)| *known == uid)
        .map(|&(_, codec)| codec)
        .ok_or_else(|| PixelError::UnsupportedTransferSyntax(uid.to_owned()))
}

/// The name of the transfer syntax `uid` has no decoder, when the message
/// knows it.
pub(crate) fn transfer_syntax_name(uid: &str) -> Option<&'static str> {
    NAMES
        .iter()
        .find(|(known, _)| *known == uid)
        .map(|&(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_family_maps_its_lossless_and_lossy_uids_to_its_decoder() {
        for (uid, codec) in [
            ("1.2.840.10008.1.2", Codec::Native),
            ("1.2.840.10008.1.2.1", Codec::Native),
            ("1.2.840.10008.1.2.2", Codec::Native),
            ("1.2.840.10008.1.2.1.98", Codec::EncapsulatedNative),
            ("1.2.840.10008.1.2.5", Codec::Rle),
            ("1.2.840.10008.1.2.4.50", Codec::JpegBaseline),
            ("1.2.840.10008.1.2.4.51", Codec::JpegBaseline),
            ("1.2.840.10008.1.2.4.57", Codec::JpegLossless),
            ("1.2.840.10008.1.2.4.70", Codec::JpegLossless),
            ("1.2.840.10008.1.2.4.80", Codec::JpegLs),
            ("1.2.840.10008.1.2.4.81", Codec::JpegLs),
            ("1.2.840.10008.1.2.4.90", Codec::Jpeg2000),
            ("1.2.840.10008.1.2.4.91", Codec::Jpeg2000),
        ] {
            assert_eq!(codec_for(uid), Ok(codec), "{uid}");
        }
    }

    #[test]
    fn padding_is_ignored() {
        assert_eq!(codec_for("1.2.840.10008.1.2.4.90\0"), Ok(Codec::Jpeg2000));
        assert_eq!(codec_for("1.2.840.10008.1.2.5 "), Ok(Codec::Rle));
    }

    // @req-8.3: video, JPEG XL and other syntaxes have no decoder, and the
    // error names the UID.
    #[test]
    fn any_other_uid_is_unsupported_by_its_uid() {
        for uid in [
            "1.2.840.10008.1.2.4.112",
            "1.2.840.10008.1.2.4.102",
            "1.2.840.10008.1.2.4.201",
            "1.2.840.10008.1.2.4.92",
            "9.9.9",
            "",
        ] {
            assert_eq!(
                codec_for(&format!("{uid}\0")),
                Err(PixelError::UnsupportedTransferSyntax(uid.to_owned())),
                "{uid}"
            );
        }
    }

    #[test]
    fn no_uid_both_has_a_decoder_and_is_named_as_having_none() {
        for (uid, _) in NAMES {
            assert!(codec_for(uid).is_err(), "{uid}");
        }
    }
}
