// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Why a file could not be loaded, edited or written.

use std::fmt;
use std::io;

/// Why a file is not opened, as SigilEdit lists it among the skipped files
/// (requirement 2.1). The [`fmt::Display`] text is the reason shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkipReason {
    /// The 128-byte preamble or the `DICM` prefix is missing.
    NotPart10,
    /// The File Meta Information group, or its Transfer Syntax UID
    /// (0002,0010), is missing. A raw data set with no preamble, `DICM` or
    /// meta group is given this reason too.
    NoFileMeta,
    /// A declared length or a header runs past the end of the data, or the
    /// structure never ends (a deflated body that does not inflate or would
    /// inflate past [`crate::MAX_INFLATED_LEN`], a sequence with no
    /// delimiter).
    Truncated,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SkipReason::NotPart10 => "Not a DICOM Part 10 file",
            SkipReason::NoFileMeta => "No File Meta Information",
            SkipReason::Truncated => "File ends before its data does",
        })
    }
}

/// An error from loading a file or reading its Pixel Data.
#[derive(Debug)]
pub enum LoadError {
    /// The file is not one SigilEdit opens, for this reason.
    Skip(SkipReason),
    /// The reader failed for a reason other than running out of data.
    Io(io::Error),
    /// Pixel Data has no offset in the source, because the file's body is
    /// deflated. Parse the file again in [`crate::LoadMode::Full`] to get the
    /// value.
    NotSeekable,
}

impl LoadError {
    /// The skip reason, when the error is one.
    pub fn skip_reason(&self) -> Option<SkipReason> {
        match self {
            LoadError::Skip(reason) => Some(*reason),
            _ => None,
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Skip(reason) => reason.fmt(f),
            LoadError::Io(e) => write!(f, "Could not read the file: {e}"),
            LoadError::NotSeekable => f.write_str(
                "Pixel Data has no offset in a deflated file; parse the file in full mode instead",
            ),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<SkipReason> for LoadError {
    fn from(reason: SkipReason) -> Self {
        LoadError::Skip(reason)
    }
}

/// An unexpected end of data is the truncation reason; any other I/O error
/// stays one.
impl From<io::Error> for LoadError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            LoadError::Skip(SkipReason::Truncated)
        } else {
            LoadError::Io(e)
        }
    }
}

/// Why [`crate::DicomFile::set_value`] refused an edit. A refused edit
/// changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditError {
    /// No element is at the path.
    NotFound,
    /// No element is at the path in a file loaded header-first, which stops
    /// at Pixel Data: the element may come after it.
    NotLoaded,
    /// The file's body is deflated, and an edited body could not be written
    /// back the way it was compressed.
    Deflated,
    /// The path is the top-level Pixel Data, which is passed through as it is
    /// (requirement 8.2).
    PixelData,
    /// The edit would remove or add (0002,0010) Transfer Syntax UID, or
    /// treat it as a sequence. Its value may be set (requirement 8.6), but
    /// a file never loses or gains the element.
    TransferSyntax,
    /// The path leads to, or through, something that is not a plain value: a
    /// sequence, encapsulated data, Pixel Data not loaded, or an
    /// undefined-length element kept as raw bytes.
    NotAValue,
    /// The value, or a length that encloses it, would not fit its length
    /// field. The writer never changes a VR or another element to make room
    /// (requirement 4.1).
    TooLong,
    /// A group length (gggg,0000) the edit would change is not a 4-byte
    /// value.
    BadGroupLength,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EditError::NotFound => "The element is not in the file",
            EditError::NotLoaded => {
                "The element is not loaded; open the file in full to edit what comes after Pixel Data"
            }
            EditError::Deflated => "A file with a deflated transfer syntax cannot be edited",
            EditError::PixelData => "Pixel Data cannot be edited",
            EditError::TransferSyntax => {
                "The Transfer Syntax UID cannot be removed or added; only its value can be changed"
            }
            EditError::NotAValue => "The element holds a sequence or encoded data, not a value",
            EditError::TooLong => "The value is too long for the element's encoding",
            EditError::BadGroupLength => {
                "A group length in the file is malformed, so the edit cannot update it"
            }
        })
    }
}

impl std::error::Error for EditError {}

/// An error from writing a file with [`crate::DicomFile::write`]. Every
/// error but [`WriteError::Io`] is found before the first byte is written.
#[derive(Debug)]
pub enum WriteError {
    /// The output or the source failed.
    Io(io::Error),
    /// The file was loaded header-first, so the bytes from Pixel Data on
    /// must be copied from its source, and no source was given.
    SourceNeeded,
    /// The source's length is not what it was when the file was loaded.
    SourceChanged {
        /// The length when the file was loaded.
        expected: u64,
        /// The length now.
        found: u64,
    },
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Io(e) => write!(f, "Could not write the file: {e}"),
            WriteError::SourceNeeded => f.write_str(
                "The file was loaded header-first, so its original is needed to write Pixel Data",
            ),
            WriteError::SourceChanged { expected, found } => write!(
                f,
                "The file on disk has changed since it was loaded: it was {expected} bytes and is now {found}"
            ),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WriteError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(e: io::Error) -> Self {
        WriteError::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skip_reasons_read_as_requirement_2_1_words_them() {
        assert_eq!(
            SkipReason::NotPart10.to_string(),
            "Not a DICOM Part 10 file"
        );
        assert_eq!(
            SkipReason::NoFileMeta.to_string(),
            "No File Meta Information"
        );
        assert_eq!(
            SkipReason::Truncated.to_string(),
            "File ends before its data does"
        );
        assert_eq!(
            LoadError::Skip(SkipReason::NoFileMeta).to_string(),
            "No File Meta Information"
        );
    }

    #[test]
    fn an_unexpected_end_of_data_is_truncation() {
        let eof = io::Error::from(io::ErrorKind::UnexpectedEof);
        assert_eq!(
            LoadError::from(eof).skip_reason(),
            Some(SkipReason::Truncated)
        );
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert!(matches!(LoadError::from(denied), LoadError::Io(_)));
    }

    #[test]
    fn edit_errors_say_why() {
        assert_eq!(
            EditError::NotFound.to_string(),
            "The element is not in the file"
        );
        assert!(
            EditError::NotLoaded
                .to_string()
                .contains("after Pixel Data")
        );
        assert!(EditError::Deflated.to_string().contains("deflated"));
        assert_eq!(
            EditError::PixelData.to_string(),
            "Pixel Data cannot be edited"
        );
        assert_eq!(
            EditError::TransferSyntax.to_string(),
            "The Transfer Syntax UID cannot be removed or added; only its value can be changed"
        );
        assert!(EditError::NotAValue.to_string().contains("sequence"));
        assert!(EditError::TooLong.to_string().contains("too long"));
        assert!(
            EditError::BadGroupLength
                .to_string()
                .contains("group length")
        );
    }

    #[test]
    fn write_errors_say_why() {
        assert_eq!(
            WriteError::SourceChanged {
                expected: 10,
                found: 11
            }
            .to_string(),
            "The file on disk has changed since it was loaded: it was 10 bytes and is now 11"
        );
        assert!(
            WriteError::SourceNeeded
                .to_string()
                .contains("header-first")
        );
        let denied = WriteError::from(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(denied.to_string().starts_with("Could not write the file"));
        assert!(std::error::Error::source(&denied).is_some());
    }
}
