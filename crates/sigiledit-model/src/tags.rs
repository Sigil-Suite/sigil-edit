// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tag tree (requirements 3.1 to 3.5): one file's elements as rows,
//! read-only.
//!
//! - [`path`]: a [`NodePath`] names one element or item of a file by its
//!   place, and a [`TagExpansion`] holds which sequences and items are open.
//! - [`value`]: [`value_text`], the one source of an element's Value and
//!   Length text, large values summarized.
//! - [`private_dict`]: user-supplied private dictionaries, loaded from CSV
//!   and kept for the session only.
//! - [`rows`](mod@rows): the rows on screen, File Meta Information first,
//!   in file order, with the open sequences' items beneath them.
//! - [`filter`]: a [`TagFilter`] for the *Search tags* field (3.3), and
//!   [`filtered_rows`], the rows that match and the sequences above them.
//! - [`card`](mod@card): the tag info card (3.8), what the bundled DICOM
//!   Standard says of one element at its place in the file, and the state
//!   of its value, as a [`TagCard`].

pub mod card;
pub mod filter;
pub mod path;
pub mod private_dict;
pub mod rows;
pub mod value;

pub use card::{ComplianceEntry, Definitions, TagCard, card, missing_card};
pub use filter::{TagFilter, filtered_rows};
pub use path::{
    ItemShift, Level, NodePath, Part, TagExpansion, element_at, item_shifted, parse_path, path_text,
};
pub use private_dict::{
    DictionaryError, PrivateDictionaries, PrivateDictionary, PrivateEntry, load,
};
pub use rows::{
    RowIssue, TagRow, TagRowKind, mark_deleted, mark_inside, mark_issues, mark_pending, rows,
};
pub use value::{
    BINARY_SUMMARY_BYTES, ValueContext, ValueKind, ValueText, full_value_text, value_text,
};
