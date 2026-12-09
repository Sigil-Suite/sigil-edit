// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading and writing text in the character sets of Specific Character Set
//! (0008,0005): every Defined Term of PS3.3 Tables C.12-2 to C.12-5, and the
//! default repertoire when (0008,0005) is absent or empty.
//!
//! The terms, and the character sets each designates, are hand-coded in
//! `rules/charsets.json`, each citing its cell in PS3.3; each set names the
//! codec in this module that reads and writes it. [`SpecificCharacterSet`]
//! is the value of (0008,0005) parsed, with [`SpecificCharacterSet::decode`]
//! and [`SpecificCharacterSet::encode`] for one value of a text element.
//!
//! - Nothing is guessed, replaced or dropped. A byte no declared set defines
//!   is a [`DecodeError`] at its offset, and a character no declared set
//!   holds is [`EncodeError::Unencodable`], naming the first such character.
//! - Every term has a codec: the single-byte sets, ISO 2022 code
//!   extensions with the 94×94 sets (JIS X 0208, JIS X 0212, KS X 1001,
//!   GB 2312), UTF-8, GB 18030 and GBK.
//! - Text read in any set is a Rust `String`, so writing it again as
//!   ISO_IR 192 (UTF-8) gives the same text.

mod iso2022;
mod multi_byte;
mod single_byte;

use std::fmt;
use std::sync::OnceLock;

use crate::schema::{CharacterSetTerm, CodeElement, Codec, Dataset, Designation};

use iso2022::{Delimiters, Sets};

/// The Defined Term of Unicode in UTF-8, which can write any text: the term
/// of the "Switch file to UTF-8 (ISO_IR 192)" command of requirement 8.5.
pub const ISO_IR_192: &str = "ISO_IR 192";

/// The term value 1 of (0008,0005) stands for when it is empty and other
/// values follow: the default repertoire with code extensions.
const ISO_2022_IR_6: &str = "ISO 2022 IR 6";

fn dataset() -> &'static Dataset<CharacterSetTerm> {
    static TERMS: OnceLock<Dataset<CharacterSetTerm>> = OnceLock::new();
    TERMS.get_or_init(|| {
        serde_json::from_str(crate::CHARSETS_JSON)
            .expect("rules/charsets.json is a charsets dataset")
    })
}

/// Every Defined Term of PS3.3 Tables C.12-2 to C.12-5, the default
/// repertoire first (its term is empty), in the tables' order.
pub fn terms() -> &'static [CharacterSetTerm] {
    &dataset().rows
}

/// The row of the Defined Term `term`, such as `ISO_IR 100`, written exactly
/// as the Standard writes it. `""` gives the default repertoire.
pub fn term(term: &str) -> Option<&'static CharacterSetTerm> {
    terms().iter().find(|t| t.term == term)
}

/// Why a value of (0008,0005) cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CharsetError {
    /// Not a Defined Term of Tables C.12-2 to C.12-5. No set is guessed for
    /// it.
    UnknownTerm(String),
    /// A term without code extensions, given with other values: only the
    /// `ISO 2022` terms can be combined.
    WithoutCodeExtensions(String),
    /// A value other than value 1 is empty.
    EmptyValue(usize),
}

impl fmt::Display for CharsetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTerm(term) => {
                write!(
                    f,
                    "{term:?} is not a Defined Term of Specific Character Set"
                )
            }
            Self::WithoutCodeExtensions(term) => write!(
                f,
                "{term} cannot be combined with other character sets: only the ISO 2022 terms can"
            ),
            Self::EmptyValue(value) => {
                write!(f, "value {value} of Specific Character Set is empty")
            }
        }
    }
}

/// What is wrong with the bytes of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeProblem {
    /// A byte no set in its code element defines.
    UndefinedByte(u8),
    /// The first byte of a two-byte character without its second.
    IncompleteCharacter,
    /// An escape sequence in a value whose character set has no code
    /// extensions.
    EscapeWithoutCodeExtensions,
    /// An escape sequence of a set (0008,0005) does not declare, or of none.
    UnknownEscape,
    /// Bytes that are not UTF-8, under ISO_IR 192.
    InvalidUtf8,
}

/// The bytes of a value could not be read: where, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeError {
    /// The offset of the first byte that could not be read.
    pub offset: usize,
    /// Why.
    pub problem: DecodeProblem,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = self.offset;
        match self.problem {
            DecodeProblem::UndefinedByte(byte) => write!(
                f,
                "byte {byte:02X}H at offset {at} is not a character of the declared character sets"
            ),
            DecodeProblem::IncompleteCharacter => {
                write!(f, "the two-byte character at offset {at} is incomplete")
            }
            DecodeProblem::EscapeWithoutCodeExtensions => write!(
                f,
                "an escape sequence at offset {at}, but the character set has no code extensions"
            ),
            DecodeProblem::UnknownEscape => write!(
                f,
                "the escape sequence at offset {at} is not one of the declared character sets"
            ),
            DecodeProblem::InvalidUtf8 => write!(f, "the bytes at offset {at} are not UTF-8"),
        }
    }
}

/// A character the character set cannot hold: the first one in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unencodable {
    /// The character.
    pub character: char,
    /// Its position in the text, in characters from 0.
    pub position: usize,
    /// The character set, as [`SpecificCharacterSet::name`] gives it.
    pub character_set: String,
}

/// `'山' cannot be written in ISO_IR 100`.
impl fmt::Display for Unencodable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "'{}' cannot be written in {}",
            self.character, self.character_set
        )
    }
}

/// Why a text could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// No declared character set holds a character.
    Unencodable(Unencodable),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unencodable(unencodable) => unencodable.fmt(f),
        }
    }
}

/// The value of Specific Character Set (0008,0005), parsed: the terms it
/// declares, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecificCharacterSet {
    name: String,
    terms: Vec<&'static CharacterSetTerm>,
}

/// The default repertoire, as an absent or empty (0008,0005) gives.
impl Default for SpecificCharacterSet {
    fn default() -> Self {
        Self {
            name: "the default repertoire".to_owned(),
            terms: vec![term("").expect("rules/charsets.json has the default repertoire")],
        }
    }
}

/// ISO_IR 192, Unicode in UTF-8.
pub fn utf8() -> SpecificCharacterSet {
    SpecificCharacterSet::parse(ISO_IR_192).expect("rules/charsets.json has ISO_IR 192")
}

impl SpecificCharacterSet {
    /// Parses the value of (0008,0005), its values separated by `\`. An
    /// absent or empty value is the default repertoire. With several values,
    /// an empty value 1 is `ISO 2022 IR 6`, and every term must be one with
    /// code extensions. An unknown term is an error.
    pub fn parse(value: &str) -> Result<Self, CharsetError> {
        let values: Vec<&str> = value.split('\\').map(|v| v.trim_matches(' ')).collect();
        if values.iter().all(|v| v.is_empty()) {
            return Ok(Self::default());
        }
        let find = |v: &str| term(v).ok_or_else(|| CharsetError::UnknownTerm(v.to_owned()));
        let terms = if let [only] = values.as_slice() {
            vec![find(only)?]
        } else {
            let mut terms = Vec::new();
            for (index, &v) in values.iter().enumerate() {
                let v = match (index, v) {
                    (0, "") => ISO_2022_IR_6,
                    (_, "") => return Err(CharsetError::EmptyValue(index + 1)),
                    _ => v,
                };
                let found = find(v)?;
                if !found.code_extensions {
                    return Err(CharsetError::WithoutCodeExtensions(v.to_owned()));
                }
                terms.push(found);
            }
            terms
        };
        Ok(Self {
            name: values.join("\\"),
            terms,
        })
    }

    /// The value as declared, such as `ISO_IR 100` or `\ISO 2022 IR 87`, or
    /// `the default repertoire`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The terms declared, in order: value 1 first.
    pub fn terms(&self) -> &[&'static CharacterSetTerm] {
        &self.terms
    }

    /// The codec of a term that encodes a whole value on its own (ISO_IR 192,
    /// GB18030, GBK).
    fn whole_value(&self) -> Option<Codec> {
        let first = self.terms.first()?.designations.first()?;
        first.codec.is_whole_value().then_some(first.codec)
    }

    /// The sets the ISO 2022 engine uses. Value 1's sets are in G0 and G1 at
    /// the start of a value; a term that designates only G1 (ISO 2022 IR 149
    /// or IR 58 as value 1) leaves the default repertoire in G0.
    fn sets(&self) -> Sets<'static> {
        let first = self.terms[0];
        let in_element = |element| {
            first
                .designations
                .iter()
                .find(|d| d.element == Some(element))
        };
        let mut designations: Vec<&'static Designation> =
            self.terms.iter().flat_map(|t| &t.designations).collect();
        let g0 = in_element(CodeElement::G0).unwrap_or_else(|| {
            let fallback = if first.code_extensions {
                ISO_2022_IR_6
            } else {
                ""
            };
            let g0 = &term(fallback)
                .expect("rules/charsets.json has the default repertoire")
                .designations[0];
            designations.push(g0);
            g0
        });
        Sets {
            designations,
            g0,
            g1: in_element(CodeElement::G1),
            extensions: first.code_extensions,
        }
    }

    /// Reads one value of an element of `vr` from its bytes, without the
    /// value's padding. The `vr` gives the delimiters at which ISO 2022 code
    /// extensions return to value 1's sets: `\` but in LT, ST, UT and UR, and
    /// `^` and `=` in PN.
    pub fn decode(&self, vr: &str, bytes: &[u8]) -> Result<String, DecodeError> {
        match self.whole_value() {
            Some(codec) => multi_byte::decode_whole(codec, bytes),
            None => iso2022::decode(&self.sets(), delimiters(vr), bytes),
        }
    }

    /// Writes `text`, one value of an element of `vr`, in this character
    /// set. Gives the first character no declared set holds, and never
    /// replaces or drops one.
    pub fn encode(&self, vr: &str, text: &str) -> Result<Vec<u8>, EncodeError> {
        let result = match self.whole_value() {
            Some(codec) => multi_byte::encode_whole(codec, text),
            None => iso2022::encode(&self.sets(), delimiters(vr), text),
        };
        result.map_err(|(position, character)| {
            EncodeError::Unencodable(Unencodable {
                character,
                position,
                character_set: self.name.clone(),
            })
        })
    }
}

fn delimiters(vr: &str) -> Delimiters {
    Delimiters {
        backslash: !matches!(vr, "LT" | "ST" | "UT" | "UR"),
        person_name: vr == "PN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A term, the value of (0008,0005) it is read under, the VR, the bytes
    /// and the text.
    type Sample = (
        &'static str,
        &'static str,
        &'static str,
        &'static [u8],
        &'static str,
    );

    /// A sample for each term. The multi-byte samples are the examples of
    /// PS3.5 Annexes H, I, J and K.
    const SAMPLES: &[Sample] = &[
        ("", "", "PN", b"Doe^John", "Doe^John"),
        ("ISO_IR 100", "ISO_IR 100", "PN", b"M\xfcller^Jos\xe9", "Müller^José"),
        ("ISO_IR 101", "ISO_IR 101", "PN", b"Dvo\xf8\xe1k^\xa3ukasz", "Dvořák^Łukasz"),
        ("ISO_IR 109", "ISO_IR 109", "PN", b"\xa1a\xf5ar^\xd5u\xbfeppi", "Ħaġar^Ġużeppi"),
        ("ISO_IR 110", "ISO_IR 110", "PN", b"\xabirts^\xd3\xbani\xf1\xb9", "Ģirts^Ķēniņš"),
        ("ISO_IR 144", "ISO_IR 144", "PN", b"\xb8\xd2\xd0\xdd\xde\xd2^\xb8\xd2\xd0\xdd", "Иванов^Иван"),
        ("ISO_IR 127", "ISO_IR 127", "PN", b"\xe5\xcd\xe5\xcf^\xd9\xe4\xea", "محمد^علي"),
        ("ISO_IR 126", "ISO_IR 126", "PN", b"\xd0\xe1\xf0\xe1\xe4\xfc\xf0\xef\xf5\xeb\xef\xf2^\xc3\xe9\xfe\xf1\xe3\xef\xf2", "Παπαδόπουλος^Γιώργος"),
        ("ISO_IR 138", "ISO_IR 138", "PN", b"\xeb\xe4\xef^\xe3\xe5\xe3", "כהן^דוד"),
        ("ISO_IR 148", "ISO_IR 148", "PN", b"Y\xfdlmaz^\xde\xfckr\xfc", "Yılmaz^Şükrü"),
        ("ISO_IR 203", "ISO_IR 203", "LO", b"\xbcuvre Zo\xeb \xa4", "Œuvre Zoë €"),
        ("ISO_IR 13", "ISO_IR 13", "PN", b"\xd4\xcf\xc0\xde^\xc0\xdb\xb3", "ﾔﾏﾀﾞ^ﾀﾛｳ"),
        ("ISO_IR 166", "ISO_IR 166", "PN", b"\xca\xc1\xaa\xd2\xc2^\xe3\xa8\xb4\xd5", "สมชาย^ใจดี"),
        ("ISO 2022 IR 6", "ISO 2022 IR 6", "PN", b"Doe^John", "Doe^John"),
        ("ISO 2022 IR 100", "ISO 2022 IR 100", "PN", b"M\xfcller^Jos\xe9", "Müller^José"),
        ("ISO 2022 IR 101", "ISO 2022 IR 101", "PN", b"Dvo\xf8\xe1k^\xa3ukasz", "Dvořák^Łukasz"),
        ("ISO 2022 IR 109", "ISO 2022 IR 109", "PN", b"\xa1a\xf5ar^\xd5u\xbfeppi", "Ħaġar^Ġużeppi"),
        ("ISO 2022 IR 110", "ISO 2022 IR 110", "PN", b"\xabirts^\xd3\xbani\xf1\xb9", "Ģirts^Ķēniņš"),
        ("ISO 2022 IR 144", "ISO 2022 IR 144", "PN", b"\xb8\xd2\xd0\xdd\xde\xd2^\xb8\xd2\xd0\xdd", "Иванов^Иван"),
        ("ISO 2022 IR 127", "ISO 2022 IR 127", "PN", b"\xe5\xcd\xe5\xcf^\xd9\xe4\xea", "محمد^علي"),
        ("ISO 2022 IR 126", "ISO 2022 IR 126", "PN", b"\xd0\xe1\xf0\xe1\xe4\xfc\xf0\xef\xf5\xeb\xef\xf2^\xc3\xe9\xfe\xf1\xe3\xef\xf2", "Παπαδόπουλος^Γιώργος"),
        ("ISO 2022 IR 138", "ISO 2022 IR 138", "PN", b"\xeb\xe4\xef^\xe3\xe5\xe3", "כהן^דוד"),
        ("ISO 2022 IR 148", "ISO 2022 IR 148", "PN", b"Y\xfdlmaz^\xde\xfckr\xfc", "Yılmaz^Şükrü"),
        ("ISO 2022 IR 203", "ISO 2022 IR 203", "LO", b"\xbcuvre Zo\xeb \xa4", "Œuvre Zoë €"),
        ("ISO 2022 IR 13", "ISO 2022 IR 13", "PN", b"\xd4\xcf\xc0\xde^\xc0\xdb\xb3", "ﾔﾏﾀﾞ^ﾀﾛｳ"),
        ("ISO 2022 IR 166", "ISO 2022 IR 166", "PN", b"\xca\xc1\xaa\xd2\xc2^\xe3\xa8\xb4\xd5", "สมชาย^ใจดี"),
        // PS3.5 H.3.1.
        (
            "ISO 2022 IR 87",
            "\\ISO 2022 IR 87",
            "PN",
            b"Yamada^Tarou=\x1b$B;3ED\x1b(B^\x1b$BB@O:\x1b(B=\x1b$B$d$^$@\x1b(B^\x1b$B$?$m$&\x1b(B",
            "Yamada^Tarou=山田^太郎=やまだ^たろう",
        ),
        // 丂, row 16 cell 1 of JIS X 0212.
        (
            "ISO 2022 IR 159",
            "\\ISO 2022 IR 159",
            "LO",
            b"\x1b$(D0!\x1b(B",
            "丂",
        ),
        // PS3.5 I.2.
        (
            "ISO 2022 IR 149",
            "\\ISO 2022 IR 149",
            "PN",
            b"Hong^Gildong=\x1b$)C\xfb\xf3^\x1b$)C\xd1\xce\xd4\xd7=\x1b$)C\xc8\xab^\x1b$)C\xb1\xe6\xb5\xbf",
            "Hong^Gildong=洪^吉洞=홍^길동",
        ),
        // PS3.5 K.2, without its trailing padding.
        (
            "ISO 2022 IR 58",
            "\\ISO 2022 IR 58",
            "PN",
            b"Zhang^XiaoDong=\x1b$)A\xd5\xc5^\x1b$)A\xd0\xa1\xb6\xab=",
            "Zhang^XiaoDong=张^小东=",
        ),
        // PS3.5 J.1.
        (
            "ISO_IR 192",
            "ISO_IR 192",
            "PN",
            b"Wang^XiaoDong=\xe7\x8e\x8b^\xe5\xb0\x8f\xe6\x9d\xb1=",
            "Wang^XiaoDong=王^小東=",
        ),
        // PS3.5 J.3.
        (
            "GB18030",
            "GB18030",
            "PN",
            b"Wang^XiaoDong=\xcd\xf5^\xd0\xa1\xb6\xab=",
            "Wang^XiaoDong=王^小东=",
        ),
        (
            "GBK",
            "GBK",
            "PN",
            b"Wang^XiaoDong=\xcd\xf5^\xd0\xa1\xb6\xab=",
            "Wang^XiaoDong=王^小东=",
        ),
    ];

    #[test]
    fn every_term_decodes_and_encodes() {
        for row in terms() {
            assert!(
                SAMPLES.iter().any(|s| s.0 == row.term),
                "{:?} has no sample",
                row.term
            );
        }
        for &(term, declared, vr, bytes, text) in SAMPLES {
            let set =
                SpecificCharacterSet::parse(declared).unwrap_or_else(|e| panic!("{term}: {e}"));
            assert_eq!(set.terms().last().unwrap().term, term);
            let decoded = set
                .decode(vr, bytes)
                .unwrap_or_else(|e| panic!("{term}: {e}"));
            assert_eq!(decoded, text, "{term}");
            assert_eq!(set.encode(vr, text).as_deref(), Ok(bytes), "{term}");
            // Requirement 8.5: the text reads the same once written as
            // ISO_IR 192.
            let utf8 = utf8();
            let written = utf8.encode(vr, &decoded).unwrap();
            assert_eq!(utf8.decode(vr, &written).unwrap(), text, "{term}");
        }
    }

    #[test]
    fn every_defined_term_of_tables_c_12_2_to_c_12_5_is_present() {
        let mut expected = vec!["".to_owned()];
        let single = [
            "100", "101", "109", "110", "144", "127", "126", "138", "148", "203", "13", "166",
        ];
        expected.extend(single.iter().map(|n| format!("ISO_IR {n}")));
        expected.push("ISO 2022 IR 6".to_owned());
        expected.extend(single.iter().map(|n| format!("ISO 2022 IR {n}")));
        expected.extend(
            ["87", "159", "149", "58"]
                .iter()
                .map(|n| format!("ISO 2022 IR {n}")),
        );
        expected.extend(["ISO_IR 192", "GB18030", "GBK"].map(str::to_owned));
        let found: Vec<&str> = terms().iter().map(|t| t.term.as_str()).collect();
        assert_eq!(found, expected);
        for row in terms() {
            let set = SpecificCharacterSet::parse(&row.term).unwrap();
            assert_eq!(set.terms(), [row]);
        }
    }

    #[test]
    fn a_japanese_name_is_blocked_under_iso_ir_100_and_written_under_iso_ir_192() {
        let latin1 = SpecificCharacterSet::parse("ISO_IR 100").unwrap();
        let error = latin1.encode("PN", "山田^太郎").unwrap_err();
        assert_eq!(
            error,
            EncodeError::Unencodable(Unencodable {
                character: '山',
                position: 0,
                character_set: "ISO_IR 100".into()
            })
        );
        assert_eq!(error.to_string(), "'山' cannot be written in ISO_IR 100");
        assert_eq!(
            utf8().encode("PN", "山田^太郎").unwrap(),
            "山田^太郎".as_bytes()
        );
        let error = latin1.encode("PN", "Yamada^山田").unwrap_err();
        assert!(
            matches!(
                error,
                EncodeError::Unencodable(Unencodable {
                    character: '山',
                    position: 7,
                    ..
                })
            ),
            "{error:?}"
        );
    }

    #[test]
    fn the_default_repertoire_is_ascii_only() {
        let default = SpecificCharacterSet::default();
        assert_eq!(
            default.encode("PN", "José").unwrap_err().to_string(),
            "'é' cannot be written in the default repertoire"
        );
        assert_eq!(
            default.encode("LO", "Plain ASCII ~").unwrap(),
            b"Plain ASCII ~"
        );
        let error = default.decode("LO", b"Jos\xe9").unwrap_err();
        assert_eq!(
            error,
            DecodeError {
                offset: 3,
                problem: DecodeProblem::UndefinedByte(0xE9)
            }
        );
    }

    #[test]
    fn an_absent_or_empty_value_is_the_default_repertoire() {
        for value in ["", " ", "\\", " \\ "] {
            let set = SpecificCharacterSet::parse(value).unwrap();
            assert_eq!(set, SpecificCharacterSet::default(), "{value:?}");
            assert_eq!(set.terms()[0].term, "");
        }
        assert_eq!(
            SpecificCharacterSet::parse("ISO_IR 100 ").unwrap().name(),
            "ISO_IR 100",
            "the padding is not part of the term"
        );
    }

    #[test]
    fn unknown_and_mixed_terms_are_errors() {
        assert_eq!(
            SpecificCharacterSet::parse("ISO_IR 999"),
            Err(CharsetError::UnknownTerm("ISO_IR 999".into()))
        );
        assert_eq!(
            SpecificCharacterSet::parse("ISO_IR 6"),
            Err(CharsetError::UnknownTerm("ISO_IR 6".into())),
            "the default repertoire has no term of its own"
        );
        assert_eq!(
            SpecificCharacterSet::parse("ISO_IR 192\\ISO 2022 IR 87"),
            Err(CharsetError::WithoutCodeExtensions("ISO_IR 192".into()))
        );
        assert_eq!(
            SpecificCharacterSet::parse("ISO_IR 100\\ISO 2022 IR 144"),
            Err(CharsetError::WithoutCodeExtensions("ISO_IR 100".into()))
        );
        assert_eq!(
            SpecificCharacterSet::parse("ISO 2022 IR 100\\\\ISO 2022 IR 144"),
            Err(CharsetError::EmptyValue(2))
        );
        assert_eq!(
            SpecificCharacterSet::parse("iso_ir 100"),
            Err(CharsetError::UnknownTerm("iso_ir 100".into()))
        );
    }

    #[test]
    fn an_empty_value_1_is_iso_2022_ir_6() {
        let set = SpecificCharacterSet::parse("\\ISO 2022 IR 87").unwrap();
        let declared: Vec<&str> = set.terms().iter().map(|t| t.term.as_str()).collect();
        assert_eq!(declared, ["ISO 2022 IR 6", "ISO 2022 IR 87"]);
        assert_eq!(set.name(), "\\ISO 2022 IR 87");
        assert_eq!(set.decode("PN", b"Yamada^Tarou").unwrap(), "Yamada^Tarou");
        assert_eq!(set.encode("PN", "Yamada^Tarou").unwrap(), b"Yamada^Tarou");
    }

    #[test]
    fn code_extensions_switch_g1_and_switch_back_at_delimiters_and_the_end() {
        let set = SpecificCharacterSet::parse("ISO 2022 IR 100\\ISO 2022 IR 144").unwrap();
        let text = "Müller^Hans=Мюллер^Ганс";
        let bytes: &[u8] =
            b"M\xfcller^Hans=\x1b-L\xbc\xee\xdb\xdb\xd5\xe0\x1b-A^\x1b-L\xb3\xd0\xdd\xe1\x1b-A";
        assert_eq!(set.encode("PN", text).unwrap(), bytes);
        assert_eq!(set.decode("PN", bytes).unwrap(), text);
        // Each value of a multi-valued element starts again in value 1's sets.
        let values = "Мюллер\\Müller";
        let encoded = set.encode("LO", values).unwrap();
        assert_eq!(encoded, b"\x1b-L\xbc\xee\xdb\xdb\xd5\xe0\x1b-A\\M\xfcller");
        assert_eq!(set.decode("LO", &encoded).unwrap(), values);
        // So does each line of a text, but a backslash in LT is a character.
        let lines = "Мюллер\r\nMüller \\ Ганс";
        let encoded = set.encode("LT", lines).unwrap();
        assert_eq!(
            encoded,
            b"\x1b-L\xbc\xee\xdb\xdb\xd5\xe0\x1b-A\r\nM\xfcller \\ \x1b-L\xb3\xd0\xdd\xe1\x1b-A"
        );
        assert_eq!(set.decode("LT", &encoded).unwrap(), lines);
    }

    #[test]
    fn the_reader_starts_each_value_and_name_group_in_value_1_s_sets() {
        // After `=`, G1 is ISO-IR 100 again, without an escape sequence.
        let set = SpecificCharacterSet::parse("ISO 2022 IR 100\\ISO 2022 IR 144").unwrap();
        assert_eq!(set.decode("PN", b"\x1b-L\xbc=\xbc").unwrap(), "М=¼");
        assert_eq!(set.decode("LO", b"\x1b-L\xbc\\\xbc").unwrap(), "М\\¼");
        assert_eq!(
            set.decode("LT", b"\x1b-L\xbc\\\xbc").unwrap(),
            "М\\М",
            "no values in LT"
        );
        // With no G1 in value 1, G1 is empty again after a delimiter.
        let set = SpecificCharacterSet::parse("\\ISO 2022 IR 100").unwrap();
        assert_eq!(
            set.decode("PN", b"\x1b-A\xe9^\xe9").unwrap_err(),
            DecodeError {
                offset: 5,
                problem: DecodeProblem::UndefinedByte(0xE9)
            }
        );
    }

    #[test]
    fn a_delimiter_inside_a_two_byte_run_is_not_one() {
        // In H.3.1, 太 is 42H 40H and the next run starts with 24H; a 5CH or
        // 3DH byte inside a JIS X 0208 run is half of a character: 3D5CH is
        // 旬, and in 3C5CH 3D21H (尺宗) neither 5CH nor 3DH is a delimiter.
        let set = SpecificCharacterSet::parse("\\ISO 2022 IR 87").unwrap();
        assert_eq!(set.decode("PN", b"A=\x1b$B\x3d\x5c\x1b(B").unwrap(), "A=旬");
        assert_eq!(
            set.decode("LO", b"\x1b$B\x3c\x5c\x3d\x21\x1b(B").unwrap(),
            "尺宗"
        );
        assert_eq!(
            set.encode("PN", "A=旬^").unwrap(),
            b"A=\x1b$B\x3d\x5c\x1b(B^"
        );
        let error = set.decode("PN", b"\x1b$B\x3d").unwrap_err();
        assert_eq!(error.problem, DecodeProblem::IncompleteCharacter);
    }

    #[test]
    fn half_width_katakana_and_romaji_follow_h_3_2() {
        // The first group of PS3.5 H.3.2, with ISO 2022 IR 13 as value 1.
        let set = SpecificCharacterSet::parse("ISO 2022 IR 13\\ISO 2022 IR 87").unwrap();
        let bytes = b"\xd4\xcf\xc0\xde^\xc0\xdb\xb3=";
        assert_eq!(set.decode("PN", bytes).unwrap(), "ﾔﾏﾀﾞ^ﾀﾛｳ=");
        assert_eq!(set.encode("PN", "ﾔﾏﾀﾞ^ﾀﾛｳ=").unwrap(), bytes);
        // The rest is JIS X 0208, after ESC $ B, and back to ISO-IR 13 at
        // the delimiters and the end: the whole of H.3.2's first two groups.
        let text = "ﾔﾏﾀﾞ^ﾀﾛｳ=山田^太郎";
        let bytes: &[u8] = b"\xd4\xcf\xc0\xde^\xc0\xdb\xb3=\x1b$B;3ED\x1b(J^\x1b$BB@O:\x1b(J";
        assert_eq!(set.encode("PN", text).unwrap(), bytes);
        assert_eq!(set.decode("PN", bytes).unwrap(), text);
        // A character neither set holds is reported, not dropped.
        let error = set.encode("PN", "山田^한").unwrap_err();
        assert_eq!(
            error.to_string(),
            "'한' cannot be written in ISO 2022 IR 13\\ISO 2022 IR 87"
        );
    }

    #[test]
    fn escape_sequences_must_be_declared_and_need_code_extensions() {
        let set = SpecificCharacterSet::parse("ISO 2022 IR 100\\ISO 2022 IR 144").unwrap();
        let error = set.decode("LO", b"ab\x1b-F\xc1").unwrap_err();
        assert_eq!(
            error,
            DecodeError {
                offset: 2,
                problem: DecodeProblem::UnknownEscape
            },
            "ESC - F designates ISO-IR 126, which is not declared"
        );
        let latin1 = SpecificCharacterSet::parse("ISO_IR 100").unwrap();
        assert_eq!(
            latin1.decode("LO", b"\x1b-L\xbc").unwrap_err().problem,
            DecodeProblem::EscapeWithoutCodeExtensions
        );
        assert!(latin1.encode("LO", "\u{1b}").is_err(), "ESC is not text");
    }

    #[test]
    fn undefined_bytes_are_errors_not_replacements() {
        let latin3 = SpecificCharacterSet::parse("ISO_IR 109").unwrap();
        assert_eq!(
            latin3.decode("LO", b"a\xa5").unwrap_err(),
            DecodeError {
                offset: 1,
                problem: DecodeProblem::UndefinedByte(0xA5)
            }
        );
        let latin1 = SpecificCharacterSet::parse("ISO_IR 100").unwrap();
        assert_eq!(
            latin1.decode("LO", b"\x85").unwrap_err().problem,
            DecodeProblem::UndefinedByte(0x85),
            "C1 controls are not text"
        );
        assert_eq!(
            utf8().decode("LO", b"ok\xc3").unwrap_err(),
            DecodeError {
                offset: 2,
                problem: DecodeProblem::InvalidUtf8
            }
        );
    }

    #[test]
    fn every_term_cites_its_cell_in_ps3_3() {
        for row in terms() {
            assert_eq!(row.source.part, "PS3.3", "{}", row.term);
            assert_eq!(row.source.edition, crate::EDITION, "{}", row.term);
            assert!(row.source.xml_id.starts_with("para_"), "{}", row.term);
        }
    }
}
