// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tags as PS3.6 writes them, `(gggg,eeee)`, including the repeating forms
//! such as `(60xx,3000)` where each `x` stands for any hexadecimal digit.

use std::fmt;

/// A tag or a repeating family of tags from the data dictionary.
///
/// A tag is held as one `u32`, group in the high 16 bits and element in the
/// low 16. `mask` has a 1 bit for every bit the pattern fixes, so a plain tag
/// has a mask of `0xFFFF_FFFF`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TagPattern {
    /// The tag, with every `x` digit as 0.
    pub value: u32,
    /// The bits `value` fixes.
    pub mask: u32,
}

impl TagPattern {
    /// Reads a tag written as in PS3.6, `(gggg,eeee)`, with hexadecimal digits
    /// in either case and `x` for a digit that may take any value.
    pub fn parse(text: &str) -> Option<Self> {
        let inner = text.strip_prefix('(')?.strip_suffix(')')?;
        let (group, element) = inner.split_once(',')?;
        if group.len() != 4 || element.len() != 4 {
            return None;
        }
        let mut value = 0u32;
        let mut mask = 0u32;
        for c in group.chars().chain(element.chars()) {
            value <<= 4;
            mask <<= 4;
            if c == 'x' || c == 'X' {
                continue;
            }
            value |= c.to_digit(16)?;
            mask |= 0xF;
        }
        Some(Self { value, mask })
    }

    /// Whether this pattern names exactly one tag.
    pub fn is_exact(&self) -> bool {
        self.mask == u32::MAX
    }

    /// Whether `tag` is this tag or one of this family.
    pub fn matches(&self, tag: u32) -> bool {
        tag & self.mask == self.value
    }

    /// How many hexadecimal digits the pattern fixes, out of 8. More fixed
    /// digits make a more specific pattern.
    pub fn fixed_digits(&self) -> u32 {
        self.mask.count_ones() / 4
    }
}

impl fmt::Display for TagPattern {
    /// Writes the pattern as PS3.6 does: `(60xx,3000)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digit = |i: u32| {
            let shift = 28 - 4 * i;
            if (self.mask >> shift) & 0xF == 0 {
                'x'
            } else {
                char::from_digit((self.value >> shift) & 0xF, 16)
                    .unwrap_or('?')
                    .to_ascii_uppercase()
            }
        };
        let group: String = (0..4).map(digit).collect();
        let element: String = (4..8).map(digit).collect();
        write!(f, "({group},{element})")
    }
}

/// The group number of `tag`.
pub fn group(tag: u32) -> u16 {
    (tag >> 16) as u16
}

/// Whether `tag` is in a private (odd-numbered) group.
pub fn is_private(tag: u32) -> bool {
    group(tag) % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_tag_is_exact() {
        let tag = TagPattern::parse("(300A,011E)").unwrap();
        assert_eq!(tag.value, 0x300A_011E);
        assert!(tag.is_exact());
        assert!(tag.matches(0x300A_011E));
        assert!(!tag.matches(0x300A_011F));
        assert_eq!(tag.fixed_digits(), 8);
    }

    #[test]
    fn lower_case_hex_digits_are_read() {
        assert_eq!(TagPattern::parse("(300a,011e)").unwrap().value, 0x300A_011E);
    }

    #[test]
    fn x_digits_match_any_value() {
        let overlay = TagPattern::parse("(60xx,3000)").unwrap();
        assert_eq!(overlay.mask, 0xFF00_FFFF);
        assert!(overlay.matches(0x6000_3000));
        assert!(overlay.matches(0x601E_3000));
        assert!(!overlay.matches(0x6000_3001));
        assert_eq!(overlay.fixed_digits(), 6);

        let element = TagPattern::parse("(1000,xxx3)").unwrap();
        assert!(element.matches(0x1000_ABC3));
        assert!(!element.matches(0x1000_ABC4));
    }

    #[test]
    fn malformed_tags_are_refused() {
        for text in [
            "",
            "0008,0005",
            "(0008,0005",
            "(0008 0005)",
            "(008,0005)",
            "(0008,00005)",
            "(000G,0005)",
        ] {
            assert_eq!(TagPattern::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_pattern_displays_as_ps3_6_writes_it() {
        for text in ["(300A,011E)", "(60xx,3000)", "(0028,04x2)", "(1000,xxx0)"] {
            assert_eq!(TagPattern::parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn odd_groups_are_private() {
        assert!(is_private(0x0019_1001));
        assert!(!is_private(0x0010_0010));
        assert_eq!(group(0x7FE0_0010), 0x7FE0);
    }
}
