// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading and writing a value in the character sets of PS3.3 Tables C.12-2
//! to C.12-4, with ISO 2022 code extensions where the term has them, as
//! PS3.5 6.1.2.5 describes.
//!
//! - The sets of value 1 of (0008,0005) are in G0 and G1 at the start of the
//!   value. An escape sequence designates another set to G0 or G1, and only
//!   a set that (0008,0005) declares.
//! - The sets of value 1 are designated again at each control character
//!   (CR, LF, FF, TAB and the others but ESC), at each `\` between values
//!   and, in PN, at each `^` and `=`. The writer switches back before each
//!   of them, and at the end of the value; the reader switches back after
//!   each, as the writer has.
//! - A delimiter is one only while G0 holds a single-byte set: in a run of
//!   JIS X 0208, 5CH is half of a character.
//! - The writer writes each character in the set in G0 or G1 if it can, and
//!   otherwise designates the first set (0008,0005) declares that holds it.

use crate::schema::{CodeElement, Designation};

use super::multi_byte;
use super::single_byte;
use super::{DecodeError, DecodeProblem};

/// The escape character, 1BH.
const ESC: u8 = 0x1B;

/// The character sets of a Specific Character Set, as the engine uses them.
pub(super) struct Sets<'a> {
    /// Every set declared, in the order of the values and of the tables.
    pub designations: Vec<&'a Designation>,
    /// The set in G0 at the start of a value.
    pub g0: &'a Designation,
    /// The set in G1 at the start of a value, if any.
    pub g1: Option<&'a Designation>,
    /// Whether escape sequences may switch sets.
    pub extensions: bool,
}

/// The characters that end a run of characters for a VR: the `\` between
/// values, and `^` and `=` in PN.
#[derive(Debug, Clone, Copy)]
pub(super) struct Delimiters {
    /// Whether `\` separates values.
    pub backslash: bool,
    /// Whether `^` and `=` separate name components and groups.
    pub person_name: bool,
}

impl Delimiters {
    fn contains(self, character: char) -> bool {
        (self.backslash && character == '\\')
            || (self.person_name && matches!(character, '^' | '='))
    }
}

/// Whether two designations put the same set in the same code element.
fn same(a: &Designation, b: &Designation) -> bool {
    a.element == b.element && a.codec == b.codec
}

/// Reads `bytes` in `sets`.
pub(super) fn decode(
    sets: &Sets,
    delimiters: Delimiters,
    bytes: &[u8],
) -> Result<String, DecodeError> {
    let escapes: Vec<(Vec<u8>, &Designation)> = sets
        .designations
        .iter()
        .filter_map(|d| d.escape_bytes().map(|e| (e, *d)))
        .collect();
    let error = |offset, problem| Err(DecodeError { offset, problem });
    let (mut g0, mut g1) = (sets.g0, sets.g1);
    let mut text = String::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == ESC {
            if !sets.extensions {
                return error(at, DecodeProblem::EscapeWithoutCodeExtensions);
            }
            let found = escapes
                .iter()
                .filter(|(escape, _)| bytes[at..].starts_with(escape))
                .max_by_key(|(escape, _)| escape.len());
            let Some((escape, designation)) = found else {
                return error(at, DecodeProblem::UnknownEscape);
            };
            match designation.element {
                Some(CodeElement::G0) => g0 = designation,
                Some(CodeElement::G1) => g1 = Some(designation),
                None => return error(at, DecodeProblem::UnknownEscape),
            }
            at += escape.len();
        } else if byte < 0x20 || byte == 0x7F {
            text.push(char::from(byte));
            (g0, g1) = (sets.g0, sets.g1);
            at += 1;
        } else if byte == 0x20 {
            text.push(' ');
            at += 1;
        } else if byte < 0x80 && g0.codec.is_double_byte() {
            let Some(&second) = bytes.get(at + 1).filter(|b| (0x21..=0x7E).contains(*b)) else {
                return error(at, DecodeProblem::IncompleteCharacter);
            };
            let Some(character) = multi_byte::decode_pair(g0.codec, byte, second) else {
                return error(at, DecodeProblem::UndefinedByte(byte));
            };
            text.push(character);
            at += 2;
        } else if byte < 0x80 {
            let Some(character) = single_byte::decode_g0(g0.codec, byte) else {
                return error(at, DecodeProblem::UndefinedByte(byte));
            };
            text.push(character);
            if delimiters.contains(character) {
                (g0, g1) = (sets.g0, sets.g1);
            }
            at += 1;
        } else {
            let Some(set) = g1 else {
                return error(at, DecodeProblem::UndefinedByte(byte));
            };
            if set.codec.is_double_byte() {
                let in_g1 = |b: &u8| (0xA1..=0xFE).contains(b);
                let Some(&second) = bytes.get(at + 1).filter(|b| in_g1(b) && in_g1(&byte)) else {
                    return error(at, DecodeProblem::IncompleteCharacter);
                };
                let Some(character) =
                    multi_byte::decode_pair(set.codec, byte & 0x7F, second & 0x7F)
                else {
                    return error(at, DecodeProblem::UndefinedByte(byte));
                };
                text.push(character);
                at += 2;
            } else {
                let Some(character) = single_byte::decode_g1(set.codec, byte) else {
                    return error(at, DecodeProblem::UndefinedByte(byte));
                };
                text.push(character);
                at += 1;
            }
        }
    }
    Ok(text)
}

/// The bytes of `character` in the set `designation` puts in its code
/// element, or `None` if the set does not hold it.
fn encode_in(designation: &Designation, character: char) -> Option<Vec<u8>> {
    let codec = designation.codec;
    let g1 = designation.element == Some(CodeElement::G1);
    if codec.is_double_byte() {
        let high = if g1 { 0x80 } else { 0 };
        return multi_byte::encode_pair(codec, character)
            .map(|[first, second]| vec![first | high, second | high]);
    }
    if g1 {
        single_byte::encode_g1(codec, character).map(|b| vec![b])
    } else if character == ' ' {
        Some(vec![0x20])
    } else {
        single_byte::encode_g0(codec, character).map(|b| vec![b])
    }
}

/// The escape sequence of `designation`, which a set of a term with code
/// extensions always has.
fn escape(designation: &Designation) -> Vec<u8> {
    designation.escape_bytes().unwrap_or_default()
}

/// Why a character could not be written: its position in characters, and
/// the character.
pub(super) type Unwritten = (usize, char);

/// Designates value 1's sets again, writing the escape sequences that
/// takes, before a control character or delimiter and at the end of a value.
fn back_to_initial<'a>(
    sets: &Sets<'a>,
    out: &mut Vec<u8>,
    g0: &mut &'a Designation,
    g1: &mut Option<&'a Designation>,
) {
    if !same(g0, sets.g0) {
        out.extend(escape(sets.g0));
        *g0 = sets.g0;
    }
    match sets.g1 {
        Some(initial) if g1.is_none_or(|g| !same(g, initial)) => {
            out.extend(escape(initial));
            *g1 = Some(initial);
        }
        Some(_) => {}
        // No escape takes a set out of G1: the reader forgets it at the
        // delimiter, as this writer does.
        None => *g1 = None,
    }
}

/// Writes `text` in `sets`.
pub(super) fn encode(
    sets: &Sets,
    delimiters: Delimiters,
    text: &str,
) -> Result<Vec<u8>, Unwritten> {
    let mut out = Vec::new();
    let (mut g0, mut g1) = (sets.g0, sets.g1);
    for (position, character) in text.chars().enumerate() {
        if u32::from(character) == u32::from(ESC) {
            return Err((position, character));
        }
        if character.is_ascii_control() || delimiters.contains(character) {
            back_to_initial(sets, &mut out, &mut g0, &mut g1);
            if character.is_ascii_control() {
                out.push(character as u8);
                continue;
            }
        }
        let attempt = |designation: &Designation| encode_in(designation, character);
        if let Some(bytes) = attempt(g0) {
            out.extend(bytes);
            continue;
        }
        if let Some(set) = g1
            && let Some(bytes) = attempt(set)
        {
            out.extend(bytes);
            continue;
        }
        let mut written = false;
        if sets.extensions {
            for &designation in &sets.designations {
                let active = match designation.element {
                    Some(CodeElement::G0) => same(designation, g0),
                    Some(CodeElement::G1) => g1.is_some_and(|g| same(designation, g)),
                    None => true,
                };
                if active {
                    continue;
                }
                if let Some(bytes) = attempt(designation) {
                    out.extend(escape(designation));
                    out.extend(bytes);
                    match designation.element {
                        Some(CodeElement::G0) => g0 = designation,
                        _ => g1 = Some(designation),
                    }
                    written = true;
                    break;
                }
            }
        }
        if !written {
            return Err((position, character));
        }
    }
    back_to_initial(sets, &mut out, &mut g0, &mut g1);
    Ok(out)
}
