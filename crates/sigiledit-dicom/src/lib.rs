// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The SigilEdit DICOM library: parsing and writing DICOM files.
//!
//! This is a core crate. It is usable on its own, outside SigilEdit, and
//! other crates reach it only through its public API. It does not depend on
//! the UI (Slint) or on any other SigilEdit crate's internals: the data
//! dictionary comes from `sigiledit-standard`'s public API.
//!
//! It works on bytes and on readers, never on file paths, so it builds for
//! `wasm32-unknown-unknown` too.
//!
//! [`parse`] reads a DICOM Part 10 file: the 128-byte preamble, `DICM`, the
//! File Meta Information and the body, in any of the uncompressed transfer
//! syntaxes (deflated included) or an encapsulated one. A file it does not
//! open gives a [`SkipReason`]. The parsed [`DicomFile`] keeps everything
//! needed to write the file back byte for byte: header forms, length
//! encodings, padding, delimiters and element order. Each private element
//! has its Private Creator. Private elements are kept as raw bytes, except a
//! private sequence written with an explicit SQ header, whose items are
//! parsed like any other sequence's; one whose contents do not parse is kept
//! as raw bytes too.
//!
//! In [`LoadMode::HeaderFirst`] the parse stops at the top-level Pixel Data
//! without reading its value and records where it is in [`PixelDataInfo`];
//! [`read_pixel_data`] reads it later.
//!
//! [`DicomFile::set_value`] replaces one element's value, found by an
//! [`ElementPath`], padded to even length as its VR requires. In the model it
//! also updates the only side effects requirement 9.2 allows, and nothing
//! else: the element's length, the defined lengths of the sequences and items
//! enclosing it, and the legacy group lengths (gggg,0000) of the groups that
//! changed size, (0002,0000) included. It refuses, changing nothing, an edit
//! to a deflated file, to the top-level Pixel Data or to the Transfer Syntax
//! UID, and one the encoding
//! cannot hold; see [`EditError`]. [`DicomFile::remove_element`] removes one
//! element, a sequence included, and [`DicomFile::insert_element`] puts it
//! back, by the same rules; [`contents_order`] gives the byte order of a
//! sequence's items.
//!
//! [`DicomFile::write`] writes the model to an output the caller supplies,
//! exactly as it is: an unedited file writes back byte for byte. A file
//! loaded header-first is written back complete, with everything from its
//! Pixel Data value on copied from the source it was parsed from, which the
//! caller passes in; a source whose length has changed since it was loaded is
//! refused with [`WriteError::SourceChanged`].

mod edit;
mod error;
mod model;
mod parser;
mod pixel;
mod private;
mod source;
mod transfer_syntax;
mod vr;
mod write;

#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod testdata_build;

use std::io::{Cursor, Read, Seek};

pub use edit::{ElementPath, PathStep, pad_value, rewrite_header_forms, rewrite_item_header_forms};
pub use error::{EditError, LoadError, SkipReason, WriteError};
pub use model::{
    DataSet, DicomFile, Element, Fragment, HeaderForm, Item, Length, LoadMode, PixelDataInfo,
    Sequence, Value, Vr,
};
pub use parser::MAX_INFLATED_LEN;
pub use pixel::read_pixel_data;
pub use transfer_syntax::{
    ByteOrder, DEFLATED_EXPLICIT_VR_LITTLE_ENDIAN, EXPLICIT_VR_BIG_ENDIAN,
    EXPLICIT_VR_LITTLE_ENDIAN, IMPLICIT_VR_LITTLE_ENDIAN, JPIP_REFERENCED_DEFLATE, TransferSyntax,
};
pub use write::{ReadSeek, contents_order};

/// Parses the Part 10 file `reader` holds, from its start.
///
/// Fails with a [`SkipReason`] for anything that is not a complete Part 10
/// file, and with [`LoadError::Io`] when the reader fails. No declared
/// length is trusted: one larger than the data that remains gives
/// [`SkipReason::Truncated`] before anything is allocated.
///
/// A deflated body (Deflated Explicit VR Little Endian) is inflated in
/// memory to at most [`MAX_INFLATED_LEN`] bytes (256 MiB); one that would
/// inflate past it gives [`SkipReason::Truncated`], as does one that does
/// not inflate.
///
/// The reader is read exactly, with no read-ahead, so in
/// [`LoadMode::HeaderFirst`] no byte of a defined-length Pixel Data value is
/// read. Wrapping it in a buffered reader is the caller's choice.
pub fn parse(reader: impl Read + Seek, mode: LoadMode) -> Result<DicomFile, LoadError> {
    parser::parse_file(reader, mode)
}

/// Parses a Part 10 file held in memory. See [`parse`].
pub fn parse_bytes(bytes: &[u8], mode: LoadMode) -> Result<DicomFile, LoadError> {
    parse(Cursor::new(bytes), mode)
}
