// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Filtering the tag tree by tag number, keyword or value (requirement 3.3).
//!
//! A [`TagFilter`] is the text of the *Search tags* field. A row matches it
//! when any of these holds:
//!
//! - **Tag number:** the text, without brackets, commas and spaces, is one
//!   to eight hex digits that start the row's tag, in any letter case:
//!   `300A,011E`, `(300a,011e)`, `300A011E` and `300A,01` all find (300A,011E).
//! - **Keyword:** the row's keyword or dictionary name holds the text,
//!   ignoring case, whichever of the two the tree shows.
//! - **Value:** the row's Value cell holds the text, ignoring case. Only an
//!   element's own value counts: not a summary of a large value, *(empty)*,
//!   *—*, nor a sequence's item count.
//!
//! [`filtered_rows`] lists the rows that match and every sequence and item
//! above them, opened so the matches show, in file order. It works on its
//! own fully opened view of the file and never on the user's
//! [`TagExpansion`], so clearing the filter shows the tree as it was.

use std::collections::HashSet;

use sigiledit_dicom::DicomFile;

use super::path::{NodePath, TagExpansion};
use super::private_dict::PrivateDictionaries;
use super::rows::{TagRow, TagRowKind, rows};
use super::value::ValueKind;

/// The text of the *Search tags* field, ready to match rows with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagFilter {
    /// The text, trimmed and lowercased, for keyword and value matches.
    text: String,
    /// When the text reads as the start of a tag number, its hex digits,
    /// uppercased.
    tag_key: Option<String>,
}

impl TagFilter {
    /// The filter for `text`, or `None` when it is blank: no filter.
    pub fn new(text: &str) -> Option<TagFilter> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let digits: String = text
            .chars()
            .filter(|c| !matches!(c, '(' | ')' | ',') && !c.is_whitespace())
            .collect();
        let tag_key = (!digits.is_empty()
            && digits.len() <= 8
            && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| digits.to_ascii_uppercase());
        Some(TagFilter {
            text: text.to_lowercase(),
            tag_key,
        })
    }

    /// Whether `row` matches by its tag number, keyword or name, or value.
    /// An item row never matches on its own.
    pub fn matches(&self, row: &TagRow) -> bool {
        if row.kind == TagRowKind::Item {
            return false;
        }
        let contains = |haystack: &str| haystack.to_lowercase().contains(&self.text);
        let tag = self.tag_key.as_deref().is_some_and(|key| {
            let hex: String = row.tag.chars().filter(char::is_ascii_hexdigit).collect();
            hex.starts_with(key)
        });
        let keyword = contains(&row.keyword) || contains(&row.name);
        let value = row.kind == TagRowKind::Element
            && row.value_kind == ValueKind::Plain
            && contains(&row.value);
        tag || keyword || value
    }
}

/// The rows of `file` that match `filter`, and the sequences and items
/// above them, open, in file order. A matching sequence with nothing
/// matching beneath it is listed closed, without its items.
pub fn filtered_rows(
    file: &DicomFile,
    dictionaries: &PrivateDictionaries,
    filter: &TagFilter,
) -> Vec<TagRow> {
    let mut everything = TagExpansion::new();
    everything.expand_all(file);
    let all = rows(file, &everything, dictionaries);
    let matched: Vec<bool> = all.iter().map(|row| filter.matches(row)).collect();
    let mut ancestors: HashSet<NodePath> = HashSet::new();
    for (row, _) in all.iter().zip(&matched).filter(|(_, matched)| **matched) {
        let mut parent = row.path.parent();
        while let Some(path) = parent {
            parent = path.parent();
            if !ancestors.insert(path) {
                // Its own ancestors are in already.
                break;
            }
        }
    }
    all.into_iter()
        .zip(matched)
        .filter_map(|(mut row, matched)| {
            let above = ancestors.contains(&row.path);
            (matched || above).then(|| {
                row.open = above;
                row
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::{file, text};
    use crate::tags::value::BINARY_SUMMARY_BYTES;

    /// The rows `text` shows, each as its depth and its tag or item label.
    fn shown(file: &DicomFile, text: &str) -> Vec<(usize, String, bool)> {
        let filter = TagFilter::new(text).expect("a filter");
        filtered_rows(file, &PrivateDictionaries::new(), &filter)
            .into_iter()
            .map(|row| {
                let label = if row.tag.is_empty() {
                    row.name
                } else {
                    row.tag
                };
                (row.depth, label, row.open)
            })
            .collect()
    }

    fn row(depth: usize, label: &str, open: bool) -> (usize, String, bool) {
        (depth, label.to_owned(), open)
    }

    /// Beam Sequence ▸ Item 1 ▸ Control Point Sequence ▸ Item 1, open, then
    /// `last` beneath them.
    fn gantry_path(last: (usize, String, bool)) -> Vec<(usize, String, bool)> {
        vec![
            row(0, "(300A,00B0)", true),
            row(1, "Item 1", true),
            row(2, "(300A,0111)", true),
            row(3, "Item 1", true),
            last,
        ]
    }

    #[test]
    fn a_tag_number_matches_with_or_without_brackets_comma_or_spaces() {
        let file = file();
        for text in ["300A,011E", "(300a,011e)", "300A011E", " 300a 011e "] {
            assert_eq!(
                shown(&file, text),
                gantry_path(row(4, "(300A,011E)", false)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_partial_tag_number_matches_every_tag_it_starts() {
        let file = file();
        assert_eq!(
            shown(&file, "300A,01"),
            vec![
                row(0, "(300A,00B0)", true),
                row(1, "Item 1", true),
                row(2, "(300A,0111)", true),
                row(3, "Item 1", true),
                row(4, "(300A,011E)", false),
            ]
        );
        // Every body tag of the beams starts 300A.
        assert_eq!(shown(&file, "300a").len(), 8);
    }

    #[test]
    fn a_keyword_or_name_matches_in_any_case() {
        let file = file();
        let angle = gantry_path(row(4, "(300A,011E)", false));
        assert_eq!(shown(&file, "gantryang"), angle);
        assert_eq!(shown(&file, "GANTRY ANGLE"), angle);
        assert_eq!(
            shown(&file, "patientname"),
            [row(0, "(0010,0010)", false), row(0, "(0010,0010)", false)]
        );
        assert_eq!(shown(&file, "Patient's"), shown(&file, "patientname"));
    }

    #[test]
    fn a_value_matches_as_the_value_column_shows_it() {
        let file = file();
        assert_eq!(shown(&file, "a^b"), [row(0, "(0010,0010)", false)]);
        assert_eq!(
            shown(&file, "181"),
            gantry_path(row(4, "(300A,011E)", false))
        );
    }

    #[test]
    fn counts_empty_values_and_items_do_not_match_on_their_text() {
        let mut file = file();
        file.body.elements.push(text(0x0008_0050, b"SH", b""));
        assert!(shown(&file, "items").is_empty(), "a sequence's item count");
        assert!(shown(&file, "empty").is_empty(), "(empty)");
        assert!(shown(&file, "item").is_empty(), "an item row");
    }

    #[test]
    fn summarized_binary_values_do_not_match_on_their_contents() {
        let mut file = file();
        file.body.elements.push(text(
            0x0028_2000,
            b"OB",
            &[0xAB; BINARY_SUMMARY_BYTES + 136],
        ));
        file.body
            .elements
            .push(text(0x0028_1199, b"OB", &[0xCD, 0xEF]));
        let rows = filtered_rows(
            &file,
            &PrivateDictionaries::new(),
            &TagFilter::new("bytes").unwrap(),
        );
        assert!(rows.is_empty(), "{rows:?}");
        assert!(shown(&file, "ab\\ab").is_empty());
        // A short binary value is shown as hex, and matches on it.
        assert_eq!(shown(&file, "cd\\ef"), [row(0, "(0028,1199)", false)]);
    }

    #[test]
    fn a_matching_sequence_is_shown_closed_without_its_children() {
        let file = file();
        assert_eq!(
            shown(&file, "control point sequence"),
            [
                row(0, "(300A,00B0)", true),
                row(1, "Item 1", true),
                row(2, "(300A,0111)", false),
            ]
        );
        let filter = TagFilter::new("beam sequence").unwrap();
        let rows = filtered_rows(&file, &PrivateDictionaries::new(), &filter);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].has_caret && !rows[0].open);
    }

    #[test]
    fn a_blank_text_is_no_filter_and_no_match_is_no_rows() {
        assert_eq!(TagFilter::new(""), None);
        assert_eq!(TagFilter::new("  \t "), None);
        assert!(shown(&file(), "zzzz").is_empty());
    }

    #[test]
    fn only_hex_up_to_eight_digits_is_a_tag_number() {
        assert!(TagFilter::new("300A,011E").unwrap().tag_key.is_some());
        assert!(TagFilter::new("180").unwrap().tag_key.is_some());
        assert!(TagFilter::new("300A011E0").unwrap().tag_key.is_none());
        assert!(TagFilter::new("gantry").unwrap().tag_key.is_none());
        assert!(TagFilter::new("(),").unwrap().tag_key.is_none());
    }
}
