// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What Find in all files looks for, and the rule a row matches it by.
//!
//! The *Match in* pills choose what the text is matched against: tag
//! numbers, keywords, values, or any of them. A row matches when any chosen
//! target matches:
//!
//! - **Tag numbers.** Without *Regular expression*, the rule of the *Search
//!   tags* field (3.3): the text, without brackets, commas and spaces, is
//!   one to eight hex digits that start the tag, in any letter case. With
//!   *Whole word*, all eight digits must be equal. With *Regular
//!   expression*, the expression runs against the tag written
//!   `(gggg,eeee)`.
//! - **Keywords.** The row's keyword or its dictionary name.
//! - **Values.** The element's own value, as the Value column shows it: not
//!   a summary of a large value, *(empty)*, *—*, nor a sequence's item
//!   count.
//!
//! An item row never matches. *Match case*, *Whole word* (the text between
//! word boundaries) and *Regular expression* apply to keywords and values.

use std::fmt;

use regex::{Regex, RegexBuilder};

use crate::tags::{TagRow, TagRowKind, ValueKind};

/// The search: its text, the *Match in* pills and the match options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindQuery {
    /// The text to find.
    pub text: String,
    /// *Tag numbers*: match the text against tag numbers.
    pub tag_numbers: bool,
    /// *Keywords*: match it against keywords and dictionary names.
    pub keywords: bool,
    /// *Values*: match it against values.
    pub values: bool,
    /// *Private tags*: search private elements too.
    pub private_tags: bool,
    /// *Match case* (*Aa*).
    pub match_case: bool,
    /// *Whole word* (*ab*).
    pub whole_word: bool,
    /// *Regular expression* (*.\**).
    pub regex: bool,
}

impl Default for FindQuery {
    /// No text; *Tag numbers*, *Keywords* and *Values* on; *Private tags*
    /// and every match option off.
    fn default() -> Self {
        FindQuery {
            text: String::new(),
            tag_numbers: true,
            keywords: true,
            values: true,
            private_tags: false,
            match_case: false,
            whole_word: false,
            regex: false,
        }
    }
}

/// Why a search could not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindError {
    /// The text is not a valid regular expression; the reason.
    InvalidRegex(String),
}

impl fmt::Display for FindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FindError::InvalidRegex(reason) => {
                write!(f, "Not a valid regular expression: {reason}")
            }
        }
    }
}

impl std::error::Error for FindError {}

/// A [`FindQuery`] ready to match rows with.
#[derive(Clone, Debug)]
pub struct Matcher {
    /// For keywords and values, and tag numbers under *Regular expression*.
    regex: Regex,
    /// Without *Regular expression*: the hex digits, uppercased, when the
    /// text reads as a tag number.
    tag_key: Option<String>,
    /// Whether tag numbers are matched by `regex` rather than `tag_key`.
    tag_by_regex: bool,
    /// *Whole word* on a tag number: all eight digits.
    whole_tag: bool,
    tag_numbers: bool,
    keywords: bool,
    values: bool,
}

impl Matcher {
    /// The matcher for `query`, or `None` when there is nothing to search
    /// for: blank text, or no *Match in* pill on but *Private tags*.
    pub fn new(query: &FindQuery) -> Result<Option<Matcher>, FindError> {
        let text = query.text.trim();
        if text.is_empty() || !(query.tag_numbers || query.keywords || query.values) {
            return Ok(None);
        }
        let regex = pattern(text, query.match_case, query.whole_word, query.regex)?;
        let digits: String = text
            .chars()
            .filter(|c| !matches!(c, '(' | ')' | ',') && !c.is_whitespace())
            .collect();
        let tag_key = (!digits.is_empty()
            && digits.len() <= 8
            && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| digits.to_ascii_uppercase());
        Ok(Some(Matcher {
            regex,
            tag_key,
            tag_by_regex: query.regex,
            whole_tag: query.whole_word,
            tag_numbers: query.tag_numbers,
            keywords: query.keywords,
            values: query.values,
        }))
    }

    /// Whether `row` matches by any target the query chose.
    pub fn matches(&self, row: &TagRow) -> bool {
        if row.kind == TagRowKind::Item {
            return false;
        }
        (self.tag_numbers && self.matches_tag(&row.tag))
            || (self.keywords
                && (self.regex.is_match(&row.keyword) || self.regex.is_match(&row.name)))
            || (self.values
                && row.kind == TagRowKind::Element
                && row.value_kind == ValueKind::Plain
                && self.regex.is_match(&row.value))
    }

    /// Whether the tag `(gggg,eeee)` matches.
    fn matches_tag(&self, tag: &str) -> bool {
        if self.tag_by_regex {
            return self.regex.is_match(tag);
        }
        let Some(key) = &self.tag_key else {
            return false;
        };
        let hex: String = tag.chars().filter(char::is_ascii_hexdigit).collect();
        if self.whole_tag {
            hex == *key
        } else {
            hex.starts_with(key.as_str())
        }
    }
}

/// The expression Find matches keywords and values by, and Find and Replace
/// replaces by: `text` trimmed, taken as written under *Regular expression*
/// (`regex`) and as plain text otherwise; between word boundaries under
/// *Whole word*; and ignoring letter case unless *Match case*. An invalid
/// regular expression is an error, its reason on one line.
pub(crate) fn pattern(
    text: &str,
    match_case: bool,
    whole_word: bool,
    regex: bool,
) -> Result<Regex, FindError> {
    let text = text.trim();
    let pattern = if regex {
        text.to_owned()
    } else {
        regex::escape(text)
    };
    let pattern = if whole_word {
        format!(r"\b(?:{pattern})\b")
    } else {
        pattern
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!match_case)
        .build()
        .map_err(|error| FindError::InvalidRegex(reason(&error)))
}

/// The reason in a regex error, on one line: its last line without the
/// `error: ` prefix.
fn reason(error: &regex::Error) -> String {
    let text = error.to_string();
    let last = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text)
        .trim();
    last.strip_prefix("error: ").unwrap_or(last).to_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tags::{NodePath, Part};

    /// An element row of `tag` with `keyword`, `name` and a plain `value`.
    pub(crate) fn element(tag: &str, keyword: &str, name: &str, value: &str) -> TagRow {
        TagRow {
            kind: TagRowKind::Element,
            depth: 0,
            path: NodePath::top(Part::Body, 0, 0),
            tag: tag.to_owned(),
            name: name.to_owned(),
            keyword: keyword.to_owned(),
            creator: String::new(),
            vr: "LO".to_owned(),
            vm: "1".to_owned(),
            length: "2".to_owned(),
            value: value.to_owned(),
            value_kind: ValueKind::Plain,
            has_caret: false,
            open: false,
            old_value: None,
            overridden: false,
            deleted: false,
            issue: None,
            missing: false,
            inside: 0,
        }
    }

    fn roi(value: &str) -> TagRow {
        element("(3006,0026)", "ROIName", "ROI Name", value)
    }

    fn query(text: &str) -> FindQuery {
        FindQuery {
            text: text.to_owned(),
            ..FindQuery::default()
        }
    }

    fn matcher(query: &FindQuery) -> Matcher {
        Matcher::new(query).unwrap().expect("a matcher")
    }

    fn values_only(text: &str) -> FindQuery {
        FindQuery {
            tag_numbers: false,
            keywords: false,
            ..query(text)
        }
    }

    #[test]
    fn the_default_searches_tags_keywords_and_values_not_private_tags() {
        let query = FindQuery::default();
        assert!(query.tag_numbers && query.keywords && query.values);
        assert!(!query.private_tags);
        assert!(!query.match_case && !query.whole_word && !query.regex);
    }

    #[test]
    fn blank_text_or_no_pill_is_nothing_to_search() {
        assert!(Matcher::new(&query("")).unwrap().is_none());
        assert!(Matcher::new(&query("  \t")).unwrap().is_none());
        let none = FindQuery {
            tag_numbers: false,
            keywords: false,
            values: false,
            private_tags: true,
            ..query("PTV")
        };
        assert!(Matcher::new(&none).unwrap().is_none());
    }

    #[test]
    fn without_regex_metacharacters_are_plain_text() {
        let m = matcher(&values_only("a.b*"));
        assert!(m.matches(&roi("xa.b*y")));
        assert!(!m.matches(&roi("axbb")));
        let m = matcher(&values_only("(1)"));
        assert!(m.matches(&roi("ROI (1)")));
    }

    #[test]
    fn whole_word_needs_word_boundaries() {
        let m = matcher(&FindQuery {
            whole_word: true,
            ..values_only("PTV")
        });
        assert!(m.matches(&roi("PTV")));
        assert!(m.matches(&roi("CTV PTV")));
        assert!(!m.matches(&roi("PTV_1")));
        assert!(!m.matches(&roi("PTVeval")));
    }

    #[test]
    fn case_is_ignored_unless_match_case() {
        let m = matcher(&values_only("Prostate"));
        assert!(m.matches(&roi("prostate_bed")));
        assert!(m.matches(&roi("PROSTATE_LN")));
        let m = matcher(&FindQuery {
            match_case: true,
            ..values_only("Prostate")
        });
        assert!(m.matches(&roi("Prostate")));
        assert!(!m.matches(&roi("prostate_bed")));
        assert!(!m.matches(&roi("PROSTATE_LN")));
    }

    #[test]
    fn a_regular_expression_matches_as_written() {
        let m = matcher(&FindQuery {
            regex: true,
            ..values_only(r"^PTV_\d+$")
        });
        assert!(m.matches(&roi("PTV_1")));
        assert!(m.matches(&roi("PTV_12")));
        assert!(!m.matches(&roi("PTV_boost")));
        assert!(!m.matches(&roi("PTV")));
    }

    #[test]
    fn an_invalid_regular_expression_is_an_error() {
        let error = Matcher::new(&FindQuery {
            regex: true,
            ..query("PTV_(")
        })
        .unwrap_err();
        let FindError::InvalidRegex(reason) = &error;
        assert!(!reason.is_empty() && !reason.contains('\n'), "{reason:?}");
        assert!(
            error
                .to_string()
                .starts_with("Not a valid regular expression: ")
        );
        // The same text is fine when it is not a regular expression.
        assert!(Matcher::new(&query("PTV_(")).unwrap().is_some());
    }

    #[test]
    fn a_tag_number_matches_as_a_prefix_or_whole() {
        let tags_only = |text: &str| FindQuery {
            keywords: false,
            values: false,
            ..query(text)
        };
        let row = element(
            "(0008,103E)",
            "SeriesDescription",
            "Series Description",
            "x",
        );
        for text in ["0008,103E", "(0008,103e)", "0008103E", "0008", "0008,10"] {
            assert!(matcher(&tags_only(text)).matches(&row), "{text}");
        }
        assert!(!matcher(&tags_only("103E")).matches(&row));
        let whole = |text: &str| FindQuery {
            whole_word: true,
            ..tags_only(text)
        };
        assert!(matcher(&whole("0008,103E")).matches(&row));
        assert!(!matcher(&whole("0008,10")).matches(&row));
        // Under a regular expression, the tag is matched as written.
        let regex = FindQuery {
            regex: true,
            ..tags_only(r"^\(0008,")
        };
        assert!(matcher(&regex).matches(&row));
    }

    #[test]
    fn keywords_match_the_keyword_or_the_name() {
        let keywords_only = |text: &str| FindQuery {
            tag_numbers: false,
            values: false,
            ..query(text)
        };
        let row = element("(0010,0010)", "PatientName", "Patient's Name", "A^B");
        assert!(matcher(&keywords_only("patientname")).matches(&row));
        assert!(matcher(&keywords_only("Patient's")).matches(&row));
        assert!(!matcher(&keywords_only("A^B")).matches(&row));
        // Whole word on the keyword itself.
        let whole = FindQuery {
            whole_word: true,
            ..keywords_only("PatientName")
        };
        assert!(matcher(&whole).matches(&row));
    }

    #[test]
    fn summaries_empty_values_counts_and_items_never_match_as_values() {
        let m = matcher(&values_only("item"));
        let mut summary = roi("OB, 200 bytes");
        summary.value_kind = ValueKind::Summary;
        assert!(!matcher(&values_only("bytes")).matches(&summary));
        let mut empty = roi("(empty)");
        empty.value_kind = ValueKind::Empty;
        assert!(!matcher(&values_only("empty")).matches(&empty));
        let mut sequence = roi("2 items");
        sequence.kind = TagRowKind::Sequence;
        assert!(!m.matches(&sequence));
        let mut item = roi("");
        item.kind = TagRowKind::Item;
        item.name = "Item 1".to_owned();
        item.keyword = "Item 1".to_owned();
        assert!(!matcher(&query("item")).matches(&item));
    }
}
