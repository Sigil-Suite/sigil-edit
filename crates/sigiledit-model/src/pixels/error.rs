// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Why pixels could not be loaded, as the user reads it.

use std::fmt;

use super::codec::transfer_syntax_name;

/// Why a frame, or a file's pixels, could not be decoded. Never a panic:
/// every decoder returns one of these for bytes it cannot use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PixelError {
    /// The transfer syntax, by its UID, has no display decoder.
    UnsupportedTransferSyntax(String),
    /// The transfer syntax has a decoder, but not for this variant of it,
    /// such as 12-bit lossy JPEG; the text names the variant.
    UnsupportedEncoding(String),
    /// The pixel data does not decode; the text says where it went wrong.
    Corrupt(String),
    /// The pixel data ends before its last frame does.
    Truncated,
    /// The pixel data could not be read; the text says why, such as a
    /// deflated file, whose Pixel Data has no place to read it from.
    Unreadable(String),
    /// An attribute the pixels need is missing or not usable; the text
    /// names it, such as *Rows (0028,0010)*.
    MissingAttribute(String),
}

impl PixelError {
    /// What went wrong, without the sentence around it: *transfer syntax
    /// JPEG XL (1.2.840.10008.1.2.4.112) has no decoder*.
    pub fn reason(&self) -> String {
        match self {
            PixelError::UnsupportedTransferSyntax(uid) => match transfer_syntax_name(uid) {
                Some(name) => format!("transfer syntax {name} ({uid}) has no decoder"),
                None => format!("transfer syntax {uid} has no decoder"),
            },
            PixelError::UnsupportedEncoding(what) => format!("{what} has no decoder"),
            PixelError::Corrupt(why) => format!("the pixel data is corrupt ({why})"),
            PixelError::Truncated => "the pixel data ends before its last frame".to_owned(),
            PixelError::Unreadable(why) => format!("the pixel data could not be read ({why})"),
            PixelError::MissingAttribute(name) => format!("{name} is missing or not usable"),
        }
    }

    /// A corrupt stream, from a decoder's own words.
    pub(crate) fn corrupt(why: impl Into<String>) -> Self {
        PixelError::Corrupt(why.into())
    }
}

impl fmt::Display for PixelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Pixels can't be shown: {}. Tags stay editable.",
            self.reason()
        )
    }
}

impl std::error::Error for PixelError {}

#[cfg(test)]
mod tests {
    use super::*;

    // @req-8.3: a transfer syntax with no decoder is named.
    #[test]
    fn a_transfer_syntax_with_no_decoder_is_named_with_its_uid() {
        assert_eq!(
            PixelError::UnsupportedTransferSyntax("1.2.840.10008.1.2.4.112".into()).to_string(),
            "Pixels can't be shown: transfer syntax JPEG XL (1.2.840.10008.1.2.4.112) has no \
             decoder. Tags stay editable."
        );
        assert_eq!(
            PixelError::UnsupportedTransferSyntax("9.8.7".into()).to_string(),
            "Pixels can't be shown: transfer syntax 9.8.7 has no decoder. Tags stay editable."
        );
    }

    #[test]
    fn each_error_says_what_went_wrong() {
        for (error, text) in [
            (
                PixelError::UnsupportedEncoding("12-bit lossy JPEG".into()),
                "12-bit lossy JPEG has no decoder",
            ),
            (
                PixelError::Corrupt("no end of image".into()),
                "the pixel data is corrupt (no end of image)",
            ),
            (
                PixelError::Truncated,
                "the pixel data ends before its last frame",
            ),
            (
                PixelError::Unreadable("file not found".into()),
                "the pixel data could not be read (file not found)",
            ),
            (
                PixelError::MissingAttribute("Rows (0028,0010)".into()),
                "Rows (0028,0010) is missing or not usable",
            ),
        ] {
            assert_eq!(error.reason(), text);
            assert_eq!(
                error.to_string(),
                format!("Pixels can't be shown: {text}. Tags stay editable.")
            );
        }
    }
}
