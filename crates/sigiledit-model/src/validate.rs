// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A value as the user types it, checked against its element's VR and VM
//! (requirements 4.1 and 8.4), and turned into the bytes the file stores.
//!
//! - [`check`] gives, for each keystroke, either a [`Hint`] (the VR, its
//!   limit, the count so far and the keys) or why the value is
//!   [`Blocked`]: which value breaks the VR's rules
//!   ([`sigiledit_standard::vr::check_text`]), and whether the number of
//!   values, separated by `\`, is one the dictionary's VM allows ([`Vm`]).
//!   A blocked value can be written anyway only where it has bytes to store
//!   exactly as typed: a text VR, or numbers in the wrong count.
//! - [`encode`] turns the typed text into the value's bytes, unpadded: text
//!   in the file's Specific Character Set, never replacing a character it
//!   cannot hold, and the binary numbers in the file's byte order.
//! - [`editable_text`] is the text an edit starts from: a value whole,
//!   never cut or summarized as the tag tree shows it.
//!
//! - The character set check of 8.5 is one of [`check`]'s: a text value of
//!   a VR (0008,0005) governs ([`CHARSET_VRS`]) with a character the file's
//!   Specific Character Set cannot hold is [`Blocked`], naming the set
//!   ([`charset_label`]) and the characters, and is never overridable. The
//!   way out is the explicit *Switch file to UTF-8 (ISO_IR 192)* command
//!   (`crate::charset_switch`).

use std::fmt;

use sigiledit_dicom::{ByteOrder, Element, Value};
use sigiledit_standard::SpecificCharacterSet;
use sigiledit_standard::charset::EncodeError;
use sigiledit_standard::schema::{Format, LengthUnit, Padding, VrRule};
use sigiledit_standard::vr::{self, Problem, Reason};

use crate::tags::value::{ValueContext, full_text, has_numbers, is_text_vr, numbers};

/// The keys the hint ends with.
pub const KEYS: &str = "Enter to stage, Esc to cancel";

/// The text VRs whose values Specific Character Set (0008,0005) governs:
/// the only ones checked against it, and the only ones the switch to UTF-8
/// re-encodes.
pub const CHARSET_VRS: [&str; 7] = ["SH", "LO", "ST", "LT", "PN", "UC", "UT"];

/// The character sets the reason names by the short name people know them
/// by, by their ISO-IR registration number.
const SHORT_NAMES: [(&str, &str); 10] = [
    ("100", "Latin-1"),
    ("101", "Latin-2"),
    ("109", "Latin-3"),
    ("110", "Latin-4"),
    ("148", "Latin-5"),
    ("203", "Latin-9"),
    ("144", "Cyrillic"),
    ("127", "Arabic"),
    ("126", "Greek"),
    ("138", "Hebrew"),
];

/// How many characters the character-set reason names before it counts the
/// rest.
const NAMED_CHARACTERS: usize = 3;

/// A value multiplicity as PS3.6 writes it: how many values an element
/// takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vm {
    /// The fewest values.
    pub min: usize,
    /// The most values, or `None` for no limit (`n`).
    pub max: Option<usize>,
    /// The count is a multiple of this: 1, or 2 for `2-2n`, 3 for `3-3n`.
    pub step: usize,
}

impl Vm {
    /// `1`, `3`, `1-3`, `1-n`, `2-2n` or `1-n or 1`, the forms of PS3.6.
    /// `None` for anything else, such as the dash of an element no
    /// dictionary names: its count is not checked.
    pub fn parse(text: &str) -> Option<Vm> {
        // `1-n or 1`: the wider of the two.
        let text = text.split(" or ").next()?.trim();
        let number = |text: &str| text.parse::<usize>().ok().filter(|&n| n > 0);
        let Some((low, high)) = text.split_once('-') else {
            let n = number(text)?;
            return Some(Vm {
                min: n,
                max: Some(n),
                step: 1,
            });
        };
        let min = number(low)?;
        if high == "n" {
            return Some(Vm {
                min,
                max: None,
                step: 1,
            });
        }
        if let Some(step) = high.strip_suffix('n') {
            let step = number(step)?;
            return (step == min).then_some(Vm {
                min,
                max: None,
                step,
            });
        }
        let max = number(high)?;
        (max >= min).then_some(Vm {
            min,
            max: Some(max),
            step: 1,
        })
    }

    /// Whether `count` values are allowed.
    pub fn allows(&self, count: usize) -> bool {
        count >= self.min
            && self.max.is_none_or(|max| count <= max)
            && count.is_multiple_of(self.step)
    }

    /// The number of values when it is fixed, such as 3.
    pub fn fixed(&self) -> Option<usize> {
        (self.max == Some(self.min)).then_some(self.min)
    }

    /// Whether more than one value is allowed.
    fn many(&self) -> bool {
        self.max != Some(1)
    }

    /// What the VM requires, and how many values `count` is:
    /// `3 values are required; this has 2.`
    fn requirement(&self, count: usize) -> String {
        let values = |n: usize| if n == 1 { "value" } else { "values" };
        let wanted = match (self.fixed(), self.max) {
            (Some(n), _) => format!(
                "{n} {} {} required",
                values(n),
                if n == 1 { "is" } else { "are" }
            ),
            (None, _) if self.step > 1 => format!("A multiple of {} values is required", self.step),
            (None, Some(max)) => format!("{} to {max} values are allowed", self.min),
            (None, None) => format!(
                "At least {} {} {} required",
                self.min,
                values(self.min),
                if self.min == 1 { "is" } else { "are" }
            ),
        };
        format!("{wanted}; this has {count}.")
    }
}

/// What the field under a value being edited says while the value can be
/// stored: `SH · up to 16 characters · 14/16 · Enter to stage, Esc to
/// cancel`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    /// The VR.
    pub vr: String,
    /// What the VR allows: `up to 16 characters`, a range such as `0 to
    /// 65535`, `a decimal number` or `a tag (gggg,eeee)`.
    pub limit: Option<String>,
    /// The longest value's length so far and the maximum, `14/16`.
    pub count: Option<String>,
    /// How many values there are, when the element takes several: `2 of 3
    /// values`.
    pub values: Option<String>,
}

impl Hint {
    /// The hint line: its parts and the keys, joined with ` · `.
    pub fn text(&self) -> String {
        let mut parts: Vec<&str> = vec![&self.vr];
        parts.extend(
            [&self.limit, &self.count, &self.values]
                .into_iter()
                .flatten()
                .map(String::as_str),
        );
        parts.push(KEYS);
        parts.join(" · ")
    }
}

/// Why a value cannot be stored as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    /// The reason shown under the field, naming the value that fails when
    /// there are several.
    pub reason: String,
    /// Whether *Write invalid value anyway…* may store it exactly as typed
    /// (8.4): a text value, or numbers in the wrong count. Typed text that is
    /// not a number has no bytes to store in a binary VR.
    pub overridable: bool,
    /// Whether the value breaks its VR's rules, rather than only its VM.
    pub breaks_vr: bool,
    /// How many values the text has, and how many the VM wants, when the
    /// count is wrong: what the override's confirmation says.
    pub count: Option<(usize, String)>,
    /// Whether the file's character set cannot hold a character of the value
    /// (8.5). Such a value is never overridable: it has no bytes to store.
    pub charset: bool,
}

/// What [`check`] says of a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Validity {
    /// The value can be stored.
    Valid(Hint),
    /// It cannot, and why.
    Blocked(Blocked),
}

impl Validity {
    /// Whether the value can be stored.
    pub fn is_valid(&self) -> bool {
        matches!(self, Validity::Valid(_))
    }
}

/// Whether `rule` is one of the binary numbers typed as text: US, SS, UL,
/// SL, UV, SV, FL, FD and AT.
fn is_number(rule: &VrRule) -> bool {
    matches!(
        rule.format,
        Format::Unsigned(_) | Format::Signed(_) | Format::Float32 | Format::Float64 | Format::Tag
    )
}

/// The values of `text`, as `rule` reads it: split on `\` where the VR
/// allows several, one value otherwise; none for empty text.
fn values<'a>(rule: &VrRule, text: &'a str) -> Vec<&'a str> {
    if text.is_empty() {
        Vec::new()
    } else if rule.multi_valued {
        text.split('\\').collect()
    } else {
        vec![text]
    }
}

/// `value` without its trailing padding, as the VR checks it.
fn unpadded<'a>(rule: &VrRule, value: &'a str) -> &'a str {
    match rule.padding {
        Padding::Space => value.trim_end_matches(' '),
        Padding::Nul => value.trim_end_matches('\0'),
        Padding::None => value,
    }
}

/// `reason` as what a quoted value is or has: `is not a real date: month
/// 13 is out of range, …`.
fn predicate(reason: &Reason) -> String {
    match reason {
        Reason::GroupTooLong { max, found } => {
            format!("has a component group longer than {max} characters: it has {found}")
        }
        Reason::MalformedUid(_) => format!("is a {reason}"),
        Reason::Character { .. } => reason.to_string(),
        Reason::TooManyGroups { .. } | Reason::TooManyComponents { .. } => {
            format!("has {reason}")
        }
        other => format!("is {other}"),
    }
}

/// One failing value: `"4,0" is not a decimal string`, or with several
/// values `value 3 of 3, "4,0", is not a decimal string`.
fn problem_text(problem: &Problem, value: &str) -> String {
    let predicate = predicate(&problem.reason);
    if problem.values > 1 {
        format!(
            "value {} of {}, \"{value}\", {predicate}",
            problem.value, problem.values
        )
    } else {
        format!("\"{value}\" {predicate}")
    }
}

/// The failing values of `text`, a value of the VR `rule` with
/// `problems`, each quoted with its reason, `; ` between: `value 3 of 3,
/// "4,0", is not a decimal string: …`. Padding is not quoted.
fn problems_text(rule: &VrRule, text: &str, problems: &[Problem]) -> String {
    let all: Vec<&str> = if rule.multi_valued {
        text.split('\\').collect()
    } else {
        vec![text]
    };
    problems
        .iter()
        .map(|problem| {
            let value = all.get(problem.value - 1).copied().unwrap_or(text);
            problem_text(problem, unpadded(rule, value))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Why `text`, a value of `vr` as a file holds it, breaks the VR, as a
/// compliance finding says it: each failing value quoted with what is
/// wrong, and the section of PS3.5 holding the rule its first problem
/// breaks (see [`Reason::section`]). `None` when it follows the VR.
pub(crate) fn vr_fault(vr: &str, text: &str) -> Option<(String, &'static str)> {
    let rule = vr::rule(vr)?;
    let problems = vr::check_text(vr, text).err()?;
    let section = problems.first()?.reason.section(vr);
    Some((problems_text(rule, text, &problems), section))
}

/// Why the file cannot hold `text`, a value of `vr`, in `charset`, as a
/// compliance finding says it after the VR's fault: `This file's character
/// set is …, which can't store é.` In the File Meta Information (`meta`),
/// whatever `charset`, the default repertoire's. `None` when it can, or
/// `vr` is not one of the [`CHARSET_VRS`].
pub(crate) fn charset_fault(
    vr: &str,
    charset: &SpecificCharacterSet,
    text: &str,
    meta: bool,
) -> Option<String> {
    if meta {
        charset_reason(vr, &SpecificCharacterSet::default(), text, true)
    } else {
        charset_reason(vr, charset, text, false)
    }
}

/// Checks `text`, typed into an element of `vr` whose dictionary VM is
/// `vm`, as each keystroke does (4.1, 8.4): against the VR's rules, value by
/// value, and the number of values against the VM. An empty value passes
/// both. A VM that [`Vm::parse`] does not read is not checked.
///
/// A value of one of the [`CHARSET_VRS`] is also checked against
/// `charset`, the file's Specific Character Set (8.5): when it cannot hold a
/// character, the reason names the set and the characters, and the block is
/// never overridable. Its reason comes after the VR's and the VM's.
pub fn check(vr: &str, vm: &str, charset: &SpecificCharacterSet, text: &str) -> Validity {
    check_in(vr, vm, charset, text, false)
}

/// [`check`] for an element of the File Meta Information (group 0002),
/// which holds only the default repertoire whatever the body's (0008,0005):
/// a character it cannot hold is named as the File Meta Information's, not
/// the file's.
pub fn check_file_meta(vr: &str, vm: &str, text: &str) -> Validity {
    check_in(vr, vm, &SpecificCharacterSet::default(), text, true)
}

/// [`check`], in the File Meta Information when `meta`.
fn check_in(
    vr: &str,
    vm: &str,
    charset: &SpecificCharacterSet,
    text: &str,
    meta: bool,
) -> Validity {
    let Some(rule) = vr::rule(vr) else {
        return Validity::Blocked(Blocked {
            reason: format!("Can't be edited: {}.", Reason::UnknownVr(vr.to_owned())),
            overridable: false,
            breaks_vr: true,
            count: None,
            charset: false,
        });
    };
    if matches!(rule.format, Format::Binary | Format::Sequence) {
        return Validity::Blocked(Blocked {
            reason: format!("Can't be edited as {vr}: it has no text form."),
            overridable: false,
            breaks_vr: true,
            count: None,
            charset: false,
        });
    }
    let vm = Vm::parse(vm);
    let parts = values(rule, text);
    let mut reasons = Vec::new();

    let vr_problems = vr::check_text(vr, text).err().unwrap_or_default();
    let breaks_vr = !vr_problems.is_empty();
    if breaks_vr {
        let named = problems_text(rule, text, &vr_problems);
        let mut reason = format!("Can't be stored as {vr}: {named}.");
        if rule.format == Format::DecimalString {
            reason.push_str(" Use digits, sign, \".\" and \"E\"");
            match vm.and_then(|vm| vm.fixed()).filter(|&n| n > 1) {
                Some(n) => reason.push_str(&format!(", with \"\\\" between the {n} values.")),
                None => reason.push('.'),
            }
        }
        reasons.push(reason);
    }

    let wrong_count = vm.filter(|vm| !parts.is_empty() && !vm.allows(parts.len()));
    if let Some(vm) = wrong_count {
        reasons.push(vm.requirement(parts.len()));
    }

    let unencodable = charset_reason(vr, charset, text, meta);
    let charset_blocked = unencodable.is_some();
    reasons.extend(unencodable);

    if reasons.is_empty() {
        return Validity::Valid(hint(rule, vm, &parts));
    }
    Validity::Blocked(Blocked {
        reason: reasons.join(" "),
        overridable: !charset_blocked && !(breaks_vr && is_number(rule)),
        breaks_vr,
        count: wrong_count.map(|vm| (parts.len(), wanted(&vm))),
        charset: charset_blocked,
    })
}

/// The character set as the reason names it: `ISO_IR 100 (Latin-1)`,
/// `ISO_IR 13 (Japanese)`, or `the default repertoire (ASCII)` when
/// (0008,0005) is absent or empty. A value of several ISO 2022 terms is
/// named as it is written.
pub fn charset_label(charset: &SpecificCharacterSet) -> String {
    match charset.terms() {
        [only] if only.term.is_empty() => "the default repertoire (ASCII)".to_owned(),
        [only] => {
            let number = only.term.rsplit(' ').next().unwrap_or_default();
            let short = SHORT_NAMES
                .iter()
                .find(|(n, _)| *n == number)
                .map(|(_, name)| (*name).to_owned())
                .unwrap_or_else(|| only.description.clone());
            format!("{} ({short})", charset.name())
        }
        _ => charset.name().to_owned(),
    }
}

/// `李`, `李 or 华`, `a, b or c`, or `a, b, c and 2 more`.
fn characters_text(characters: &[char]) -> String {
    let shown: Vec<String> = characters
        .iter()
        .take(NAMED_CHARACTERS)
        .map(char::to_string)
        .collect();
    let more = characters.len().saturating_sub(NAMED_CHARACTERS);
    match shown.as_slice() {
        _ if more > 0 => format!("{} and {more} more", shown.join(", ")),
        [only] => only.clone(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
        [] => String::new(),
    }
}

/// Why `charset` cannot hold `text`, typed into an element of `vr`:
/// `This file's character set is ISO_IR 100 (Latin-1), which can't store 李
/// or 华.` The characters are each one it cannot hold on its own, once, in
/// the order typed, the first it meets always among them. `None` when it can
/// hold the text, or `vr` is not one of the [`CHARSET_VRS`]. In the File
/// Meta Information (`meta`): `File Meta Information holds only the default
/// repertoire (ASCII), which can't store é.`
fn charset_reason(
    vr: &str,
    charset: &SpecificCharacterSet,
    text: &str,
    meta: bool,
) -> Option<String> {
    if !CHARSET_VRS.contains(&vr) {
        return None;
    }
    let Err(EncodeError::Unencodable(first)) = charset.encode(vr, text) else {
        return None;
    };
    let mut characters = vec![first.character];
    for c in text.chars() {
        if !characters.contains(&c) && charset.encode(vr, &c.to_string()).is_err() {
            characters.push(c);
        }
    }
    // In the order typed.
    characters.sort_by_key(|c| text.find(*c).unwrap_or(usize::MAX));
    let holder = if meta {
        format!(
            "File Meta Information holds only {}",
            charset_label(charset)
        )
    } else {
        format!("This file's character set is {}", charset_label(charset))
    };
    Some(format!(
        "{holder}, which can't store {}.",
        characters_text(&characters)
    ))
}

/// What `vm` wants, as the override's confirmation says it: `3`, `1 to 3`,
/// `at least 1` or `a multiple of 2`.
fn wanted(vm: &Vm) -> String {
    match (vm.fixed(), vm.max) {
        (Some(n), _) => n.to_string(),
        (None, _) if vm.step > 1 => format!("a multiple of {}", vm.step),
        (None, Some(max)) => format!("{} to {max}", vm.min),
        (None, None) => format!("at least {}", vm.min),
    }
}

/// The hint for `parts`, the values of a text that can be stored.
fn hint(rule: &VrRule, vm: Option<Vm>, parts: &[&str]) -> Hint {
    let many = vm.is_none_or(|vm| vm.many()) && rule.multi_valued;
    let (limit, count) = if is_number(rule) {
        let limit = match rule.format {
            Format::Unsigned(bits) => format!("0 to {}", (1u128 << bits) - 1),
            Format::Signed(bits) => format!(
                "{} to {}",
                -(1i128 << (bits - 1)),
                (1i128 << (bits - 1)) - 1
            ),
            Format::Tag => "a tag (gggg,eeee)".to_owned(),
            _ => "a decimal number".to_owned(),
        };
        (Some(limit), None)
    } else if let Some(max) = rule.max_length {
        let unit = match rule.length_unit {
            LengthUnit::Characters => "characters",
            LengthUnit::Bytes => "bytes",
        };
        let per = if rule.format == Format::PersonName {
            " a group"
        } else if many {
            " a value"
        } else {
            ""
        };
        let length = |value: &str| match rule.length_unit {
            LengthUnit::Characters => value.chars().count(),
            LengthUnit::Bytes => value.len(),
        };
        let longest = parts
            .iter()
            .flat_map(|value| {
                let value = unpadded(rule, value);
                if rule.format == Format::PersonName {
                    value.split('=').collect::<Vec<_>>()
                } else {
                    vec![value]
                }
            })
            .map(length)
            .max()
            .unwrap_or(0);
        (
            Some(format!("up to {max} {unit}{per}")),
            Some(format!("{longest}/{max}")),
        )
    } else {
        (None, None)
    };
    let values = (many && parts.len() > 1).then(|| match vm.and_then(|vm| vm.fixed()) {
        Some(n) => format!("{} of {n} values", parts.len()),
        None => format!("{} values", parts.len()),
    });
    Hint {
        vr: rule.vr.clone(),
        limit,
        count,
        values,
    }
}

/// Why typed text has no bytes to store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeFailure {
    /// The file's character set cannot hold a character; it is never
    /// replaced or dropped.
    Charset(EncodeError),
    /// A value of a binary VR is not a number or a tag it can hold.
    NotANumber(String),
    /// The VR has no text form (OB, OD, OF, OL, OV, OW, UN, SQ), or is not
    /// one of PS3.5's.
    NoTextForm,
}

impl fmt::Display for EncodeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeFailure::Charset(error) => write!(f, "{error}."),
            EncodeFailure::NotANumber(value) => {
                write!(f, "\"{value}\" has no binary form in this VR.")
            }
            EncodeFailure::NoTextForm => f.write_str("This VR has no text form."),
        }
    }
}

/// The bytes of `text`, typed into an element of `vr`, as the file stores
/// them, unpadded: text in `charset`, which never replaces a character it
/// cannot hold, and the binary numbers, separated by `\`, in `order`; AT
/// as the group then the element. Empty text is an empty value.
pub fn encode(
    vr: &str,
    text: &str,
    charset: &SpecificCharacterSet,
    order: ByteOrder,
) -> Result<Vec<u8>, EncodeFailure> {
    let rule = vr::rule(vr).ok_or(EncodeFailure::NoTextForm)?;
    if !is_number(rule) {
        if matches!(rule.format, Format::Binary | Format::Sequence) {
            return Err(EncodeFailure::NoTextForm);
        }
        return charset.encode(vr, text).map_err(EncodeFailure::Charset);
    }
    let mut out = Vec::new();
    if text.is_empty() {
        return Ok(out);
    }
    for value in text.split('\\') {
        let trimmed = value.trim_matches(' ');
        let fail = || EncodeFailure::NotANumber(value.to_owned());
        let integer = |bits: u32, signed: bool| -> Result<i128, EncodeFailure> {
            let n: i128 = trimmed
                .strip_prefix('+')
                .unwrap_or(trimmed)
                .parse()
                .map_err(|_| fail())?;
            let (min, max) = if signed {
                (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
            } else {
                (0, (1i128 << bits) - 1)
            };
            (min..=max).contains(&n).then_some(n).ok_or_else(fail)
        };
        macro_rules! put {
            ($n:expr) => {
                out.extend_from_slice(&match order {
                    ByteOrder::Little => $n.to_le_bytes(),
                    ByteOrder::Big => $n.to_be_bytes(),
                })
            };
        }
        match rule.format {
            Format::Unsigned(16) => put!(integer(16, false)? as u16),
            Format::Unsigned(32) => put!(integer(32, false)? as u32),
            Format::Unsigned(_) => put!(integer(64, false)? as u64),
            Format::Signed(16) => put!(integer(16, true)? as i16),
            Format::Signed(32) => put!(integer(32, true)? as i32),
            Format::Signed(_) => put!(integer(64, true)? as i64),
            Format::Float32 => {
                let n: f32 = trimmed.parse().map_err(|_| fail())?;
                if !n.is_finite() {
                    return Err(fail());
                }
                put!(n)
            }
            Format::Float64 => {
                let n: f64 = trimmed.parse().map_err(|_| fail())?;
                if !n.is_finite() {
                    return Err(fail());
                }
                put!(n)
            }
            _ => {
                let tag = vr::parse_tag(trimmed).ok_or_else(fail)?;
                put!((tag >> 16) as u16);
                put!(tag as u16);
            }
        }
    }
    Ok(out)
}

/// Whether [`editable_text`] gives a text for `element` read as `vr`,
/// without decoding the value: cheap enough to ask for every row.
pub fn has_editable_text(element: &Element, vr: &str) -> bool {
    match &element.value {
        Value::Bytes(bytes) => is_text_vr(vr) || has_numbers(vr, bytes),
        _ => false,
    }
}

/// The text an edit of `element`, read as `vr` in `cx`, starts from: a text
/// value decoded whole, never cut at the tag tree's 256 characters; the
/// binary numbers, every one of them, never summarized. `None` for a VR with
/// no text form, a sequence, a value not loaded or encapsulated, and binary
/// numbers whose length is not a whole number of values.
pub fn editable_text(element: &Element, vr: &str, cx: &ValueContext) -> Option<String> {
    let Value::Bytes(bytes) = &element.value else {
        return None;
    };
    if is_text_vr(vr) {
        return Some(full_text(vr, bytes, &cx.charset));
    }
    numbers(vr, bytes, cx.order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::text as element;

    fn latin1() -> SpecificCharacterSet {
        SpecificCharacterSet::parse("ISO_IR 100").unwrap()
    }

    fn checked(vr: &str, vm: &str, text: &str) -> Validity {
        check(vr, vm, &SpecificCharacterSet::default(), text)
    }

    fn blocked(vr: &str, vm: &str, text: &str) -> Blocked {
        match checked(vr, vm, text) {
            Validity::Blocked(blocked) => blocked,
            Validity::Valid(hint) => panic!("{vr} {text:?} is valid: {}", hint.text()),
        }
    }

    fn valid(vr: &str, vm: &str, text: &str) -> Hint {
        match checked(vr, vm, text) {
            Validity::Valid(hint) => hint,
            Validity::Blocked(blocked) => panic!("{vr} {text:?}: {}", blocked.reason),
        }
    }

    // @req-4.1 @unit: Values are validated against VR and VM as they are
    // typed.
    #[test]
    fn the_examples_of_requirement_4_1_report_as_it_says() {
        for (vr, value, result) in [
            ("DA", "20261203", None),
            ("DA", "20261340", Some("not a real date")),
            ("DS", "12.5", None),
            ("DS", "12,5", Some("not a decimal string")),
            ("UI", "1.2.840.10008.5.1.4.1", None),
            ("UI", "1.2.840..5", Some("malformed UID")),
            (
                "SH",
                "seventeen characters!",
                Some("longer than 16 characters"),
            ),
        ] {
            match (checked(vr, "1", value), result) {
                (Validity::Valid(_), None) => {}
                (Validity::Blocked(blocked), Some(result)) => assert!(
                    blocked.reason.contains(result),
                    "{vr} {value:?}: {}",
                    blocked.reason
                ),
                (other, _) => panic!("{vr} {value:?}: {other:?}"),
            }
        }
    }

    // @req-8.4 @unit: A value that cannot be stored cannot be committed,
    // unless it is written anyway.
    #[test]
    fn the_examples_of_requirement_8_4_are_blocked_and_overridable() {
        for (vr, value) in [
            ("DS", "abc"),
            ("SH", "a value longer than sixteen"),
            ("DA", "20260230"),
            ("UI", "1.2..3"),
        ] {
            let blocked = blocked(vr, "1", value);
            assert!(blocked.overridable, "{vr} {value:?}");
            assert!(blocked.breaks_vr);
            assert!(
                blocked
                    .reason
                    .starts_with(&format!("Can't be stored as {vr}: ")),
                "{}",
                blocked.reason
            );
        }
        assert_eq!(
            blocked("SH", "1", "a value longer than sixteen").reason,
            "Can't be stored as SH: \"a value longer than sixteen\" is longer than 16 characters: \
             it has 27."
        );
    }

    // @req-4.1 @unit: Value multiplicity is checked.
    #[test]
    fn two_values_in_isocenter_position_need_three() {
        let isocenter = sigiledit_standard::element(0x300A_012C).unwrap();
        assert_eq!(isocenter.vm, "3");
        let blocked = blocked("DS", &isocenter.vm, "0.0\\-12.5");
        assert_eq!(blocked.reason, "3 values are required; this has 2.");
        assert!(blocked.overridable && !blocked.breaks_vr);
        assert_eq!(blocked.count, Some((2, "3".to_owned())));
        valid("DS", &isocenter.vm, "0.0\\-12.5\\4.0");
        // An empty value has no values, and passes.
        valid("DS", &isocenter.vm, "");
    }

    #[test]
    fn the_reason_names_the_value_that_fails_among_several() {
        let blocked = blocked("DS", "3", "0.0\\-12.5\\4,0");
        assert_eq!(
            blocked.reason,
            "Can't be stored as DS: value 3 of 3, \"4,0\", is not a decimal string: \
             a fixed or floating point number such as 12.5 or -1.5E-3. \
             Use digits, sign, \".\" and \"E\", with \"\\\" between the 3 values."
        );
        // Without a fixed count, no count in the guidance.
        assert!(blocked_reason("DS", "1-n", "x").ends_with("Use digits, sign, \".\" and \"E\"."));
        // Padding is not quoted.
        assert_eq!(
            blocked_reason("DA", "1", "2026023 "),
            "Can't be stored as DA: \"2026023\" is not a date in the form YYYYMMDD."
        );
    }

    // @unit: the edit field names what is wrong with a UID, a date and a
    // person name, as the compliance finding does.
    #[test]
    fn the_reason_names_the_failing_part() {
        assert_eq!(
            blocked_reason("UI", "1", "1.2.840.010008"),
            "Can't be stored as UI: \"1.2.840.010008\" is a malformed UID: component 010008 \
             starts with 0, and a component may start with 0 only if it is the single digit 0."
        );
        assert!(
            blocked_reason("DA", "1", "20260431")
                .contains("\"20260431\" is not a real date: day 31 of April is out of range")
        );
        assert_eq!(
            blocked_reason("PN", "1", "A=B=C=D"),
            "Can't be stored as PN: \"A=B=C=D\" has 4 component groups, more than the three \
             a name may have, separated by \"=\"."
        );
        assert_eq!(
            vr_fault("DS", "1\\x\\3"),
            Some((
                "value 2 of 3, \"x\", is not a decimal string: a fixed or floating point number \
                 such as 12.5 or -1.5E-3"
                    .to_owned(),
                "6.2"
            ))
        );
        assert_eq!(
            vr_fault("UI", "1.02").map(|(_, section)| section),
            Some("9.1")
        );
        assert_eq!(vr_fault("UI", "1.2"), None);
    }

    fn blocked_reason(vr: &str, vm: &str, text: &str) -> String {
        blocked(vr, vm, text).reason
    }

    #[test]
    fn both_the_vr_and_the_vm_reason_show_when_both_fail() {
        assert_eq!(
            blocked_reason("DA", "1", "20261340\\20261203"),
            "Can't be stored as DA: value 1 of 2, \"20261340\", is not a real date: \
             month 13 is out of range, as months run from 01 to 12. \
             1 value is required; this has 2."
        );
        let range = blocked_reason("CS", "1-3", "A\\B\\C\\D");
        assert_eq!(range, "1 to 3 values are allowed; this has 4.");
        let step = blocked_reason("DS", "2-2n", "1\\2\\3");
        assert_eq!(step, "A multiple of 2 values is required; this has 3.");
        let least = blocked_reason("FD", "2-n", "1");
        assert_eq!(least, "At least 2 values are required; this has 1.");
    }

    #[test]
    fn every_vm_form_parses() {
        let vm = |min, max, step| Some(Vm { min, max, step });
        assert_eq!(Vm::parse("1"), vm(1, Some(1), 1));
        assert_eq!(Vm::parse("3"), vm(3, Some(3), 1));
        assert_eq!(Vm::parse("1-3"), vm(1, Some(3), 1));
        assert_eq!(Vm::parse("1-32"), vm(1, Some(32), 1));
        assert_eq!(Vm::parse("1-n"), vm(1, None, 1));
        assert_eq!(Vm::parse("2-n"), vm(2, None, 1));
        assert_eq!(Vm::parse("2-2n"), vm(2, None, 2));
        assert_eq!(Vm::parse("3-3n"), vm(3, None, 3));
        assert_eq!(Vm::parse("1-n or 1"), vm(1, None, 1));
        for text in ["—", "", "n", "0", "3-1", "2-3n", "x-n"] {
            assert_eq!(Vm::parse(text), None, "{text:?}");
        }
        let pairs = Vm::parse("2-2n").unwrap();
        assert!(pairs.allows(4) && !pairs.allows(3) && !pairs.allows(0));
        // Every VM in the bundled dictionary parses, but the empty ones.
        for element in sigiledit_standard::elements() {
            assert!(
                element.vm.is_empty() || Vm::parse(&element.vm).is_some(),
                "{}: {}",
                element.tag,
                element.vm
            );
        }
        // A VM no dictionary gives is not checked.
        valid("LO", "—", "A\\B\\C");
    }

    #[test]
    fn the_hint_gives_the_vr_its_limit_the_count_and_the_keys() {
        assert_eq!(
            valid("SH", "1", "fourteen chars").text(),
            "SH · up to 16 characters · 14/16 · Enter to stage, Esc to cancel"
        );
        // A multi-valued VR: the longest value, a value at a time, and the
        // count of values.
        assert_eq!(
            valid("DS", "3", "0.0\\-12.5\\4.0").text(),
            "DS · up to 16 bytes a value · 5/16 · 3 of 3 values · Enter to stage, Esc to cancel"
        );
        assert_eq!(valid("CS", "1-n", "A\\B").values.unwrap(), "2 values");
        assert_eq!(valid("CS", "1-n", "A").values, None);
        assert_eq!(
            valid("PN", "1", "DOE^JANE").text(),
            "PN · up to 64 characters a group · 8/64 · Enter to stage, Esc to cancel"
        );
        assert_eq!(
            valid("US", "1", "512").text(),
            "US · 0 to 65535 · Enter to stage, Esc to cancel"
        );
        assert_eq!(valid("SS", "1", "-1").limit.unwrap(), "-32768 to 32767");
        assert_eq!(valid("FD", "1", "1.5").limit.unwrap(), "a decimal number");
        assert_eq!(
            valid("AT", "1", "(300A,011E)").limit.unwrap(),
            "a tag (gggg,eeee)"
        );
        // Trailing padding is not counted.
        assert_eq!(valid("SH", "1", "AB  ").count.unwrap(), "2/16");
        // Bytes are counted in UTF-8.
        let utf8 = SpecificCharacterSet::parse("ISO_IR 192").unwrap();
        let Validity::Valid(uc) = check("UC", "1", &utf8, "é") else {
            panic!("é is stored in UTF-8");
        };
        assert_eq!(uc.count.unwrap(), "2/4294967294");
    }

    #[test]
    fn a_binary_number_that_is_not_one_cannot_be_written_anyway() {
        let us = blocked("US", "1", "abc");
        assert!(!us.overridable);
        assert_eq!(
            us.reason,
            "Can't be stored as US: \"abc\" is not a whole number such as 42."
        );
        // In the wrong count, numbers can be.
        assert!(blocked("US", "1", "1\\2").overridable);
        // No text form, or no VR: never.
        let ob = blocked("OB", "1", "00");
        assert!(!ob.overridable);
        assert_eq!(ob.reason, "Can't be edited as OB: it has no text form.");
        assert!(!blocked("XX", "1", "a").overridable);
    }

    #[test]
    fn text_encodes_in_the_files_character_set_unpadded() {
        assert_eq!(
            encode("PN", "Müller", &latin1(), ByteOrder::Little).unwrap(),
            b"M\xfcller"
        );
        let utf8 = SpecificCharacterSet::parse("ISO_IR 192").unwrap();
        assert_eq!(
            encode("PN", "Müller", &utf8, ByteOrder::Little).unwrap(),
            "Müller".as_bytes()
        );
        assert_eq!(
            encode("UI", "1.2.3", &latin1(), ByteOrder::Little).unwrap(),
            b"1.2.3"
        );
        // A character the character set cannot hold is an error, never
        // replaced.
        match encode("PN", "李^华", &latin1(), ByteOrder::Little) {
            Err(EncodeFailure::Charset(error)) => {
                assert_eq!(error.to_string(), "'李' cannot be written in ISO_IR 100");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            encode("OB", "00", &latin1(), ByteOrder::Little),
            Err(EncodeFailure::NoTextForm)
        );
        assert_eq!(
            encode("SQ", "", &latin1(), ByteOrder::Little),
            Err(EncodeFailure::NoTextForm)
        );
    }

    fn charset_blocked(charset: &SpecificCharacterSet, vr: &str, text: &str) -> Blocked {
        match check(vr, "1", charset, text) {
            Validity::Blocked(blocked) => blocked,
            Validity::Valid(hint) => panic!("{vr} {text:?} is valid: {}", hint.text()),
        }
    }

    // @req-8.5 @unit: a value the file's character set cannot hold is
    // blocked, with no override.
    #[test]
    fn a_character_the_files_character_set_cannot_hold_is_blocked_as_the_design_says() {
        let blocked = charset_blocked(&latin1(), "PN", "李^华");
        assert_eq!(
            blocked.reason,
            "This file's character set is ISO_IR 100 (Latin-1), which can't store 李 or 华."
        );
        assert!(blocked.charset);
        assert!(!blocked.overridable);
        assert!(!blocked.breaks_vr);
        assert_eq!(blocked.count, None);
        // Each character once, in the order typed.
        assert!(
            charset_blocked(&latin1(), "LO", "a李b李c")
                .reason
                .ends_with("which can't store 李.")
        );
        // The same text in UTF-8 can be stored.
        let utf8 = SpecificCharacterSet::parse("ISO_IR 192").unwrap();
        assert!(check("PN", "1", &utf8, "李^华").is_valid());
        assert!(check("PN", "1", &latin1(), "Müller^José").is_valid());
    }

    #[test]
    fn every_governed_vr_is_checked_and_no_other() {
        for vr in CHARSET_VRS {
            assert!(charset_blocked(&latin1(), vr, "李").charset, "{vr}");
        }
        // CS holds only the default repertoire's upper case: its VR reason,
        // not the character set's.
        let cs = blocked("CS", "1", "é");
        assert!(!cs.charset && cs.breaks_vr);
        assert!(
            cs.reason.starts_with("Can't be stored as CS: "),
            "{}",
            cs.reason
        );
    }

    #[test]
    fn a_vr_failure_with_a_character_set_failure_is_still_not_overridable() {
        let blocked = charset_blocked(&latin1(), "SH", "李李李李李李李李李李李李李李李李李");
        assert!(blocked.breaks_vr && blocked.charset && !blocked.overridable);
        assert!(blocked.reason.starts_with("Can't be stored as SH: "));
        assert!(blocked.reason.ends_with(
            " This file's character set is ISO_IR 100 (Latin-1), which can't store 李."
        ));
    }

    #[test]
    fn the_reason_names_the_default_repertoire_and_counts_many_characters() {
        let ascii = SpecificCharacterSet::default();
        assert_eq!(
            charset_blocked(&ascii, "LO", "é").reason,
            "This file's character set is the default repertoire (ASCII), which can't store é."
        );
        assert_eq!(
            charset_blocked(&latin1(), "LO", "山田太郎").reason,
            "This file's character set is ISO_IR 100 (Latin-1), which can't store 山, 田, 太 and 1 more."
        );
        assert!(
            charset_blocked(&latin1(), "LO", "山田太")
                .reason
                .ends_with("can't store 山, 田 or 太.")
        );
    }

    #[test]
    fn character_sets_are_labelled_by_their_short_name_or_the_standards() {
        let label = |value: &str| charset_label(&SpecificCharacterSet::parse(value).unwrap());
        assert_eq!(label("ISO_IR 100"), "ISO_IR 100 (Latin-1)");
        assert_eq!(label("ISO_IR 144"), "ISO_IR 144 (Cyrillic)");
        assert_eq!(label("ISO_IR 203"), "ISO_IR 203 (Latin-9)");
        assert_eq!(label("ISO_IR 13"), "ISO_IR 13 (Japanese)");
        assert_eq!(label("ISO_IR 192"), "ISO_IR 192 (Unicode in UTF-8)");
        assert_eq!(label(""), "the default repertoire (ASCII)");
        assert_eq!(label("\\ISO 2022 IR 87"), "\\ISO 2022 IR 87");
    }

    #[test]
    fn numbers_encode_in_the_files_byte_order() {
        let cs = SpecificCharacterSet::default();
        assert_eq!(
            encode("US", "512\\1", &cs, ByteOrder::Little).unwrap(),
            [0x00, 0x02, 0x01, 0x00]
        );
        assert_eq!(
            encode("US", "512\\1", &cs, ByteOrder::Big).unwrap(),
            [0x02, 0x00, 0x00, 0x01]
        );
        assert_eq!(
            encode("SL", "-7", &cs, ByteOrder::Big).unwrap(),
            (-7i32).to_be_bytes()
        );
        assert_eq!(
            encode("FD", " -0.25 ", &cs, ByteOrder::Little).unwrap(),
            (-0.25f64).to_le_bytes()
        );
        assert_eq!(
            encode("FL", "1.5", &cs, ByteOrder::Big).unwrap(),
            1.5f32.to_be_bytes()
        );
        assert_eq!(
            encode("UV", "9", &cs, ByteOrder::Little).unwrap(),
            9u64.to_le_bytes()
        );
        assert_eq!(
            encode("SV", "-9", &cs, ByteOrder::Little).unwrap(),
            (-9i64).to_le_bytes()
        );
        // AT: the group, then the element, in each of the forms typed.
        for tag in ["(300A,011E)", "300A,011E", "300A011E"] {
            assert_eq!(
                encode("AT", tag, &cs, ByteOrder::Little).unwrap(),
                [0x0A, 0x30, 0x1E, 0x01]
            );
            assert_eq!(
                encode("AT", tag, &cs, ByteOrder::Big).unwrap(),
                [0x30, 0x0A, 0x01, 0x1E]
            );
        }
        assert_eq!(encode("US", "", &cs, ByteOrder::Little).unwrap(), b"");
        for (vr, text) in [("US", "65536"), ("US", "x"), ("AT", "nope"), ("FL", "1e40")] {
            assert!(
                matches!(
                    encode(vr, text, &cs, ByteOrder::Little),
                    Err(EncodeFailure::NotANumber(_))
                ),
                "{vr} {text}"
            );
        }
    }

    #[test]
    fn an_edit_starts_from_the_whole_value() {
        let cx = ValueContext::meta();
        // Not cut at the tag tree's 256 characters.
        let long = "A".repeat(300);
        let lt = element(0x0008_4000, b"LT", long.as_bytes());
        assert_eq!(editable_text(&lt, "LT", &cx).unwrap(), long);
        // Padding trimmed, as shown.
        let uid = element(0x0008_0016, b"UI", b"1.2.3\0");
        assert_eq!(editable_text(&uid, "UI", &cx).unwrap(), "1.2.3");
        // Binary numbers, more than 64 bytes of them, never summarized.
        let many: Vec<u8> = (0..40u16).flat_map(|n| n.to_le_bytes()).collect();
        let us = element(0x0028_1101, b"US", &many);
        let text = editable_text(&us, "US", &cx).unwrap();
        assert_eq!(text.split('\\').count(), 40);
        assert!(text.starts_with("0\\1\\2"));
        // Nothing to start from.
        let ob = element(0x0009_1001, b"OB", &[1, 2]);
        assert_eq!(editable_text(&ob, "OB", &cx), None);
        let odd = element(0x0028_0010, b"US", &[1, 2, 3]);
        assert_eq!(editable_text(&odd, "US", &cx), None);
        let sequence = crate::tags::path::tests::sq(0x300A_00B0, vec![vec![]]);
        assert_eq!(editable_text(&sequence, "SQ", &cx), None);
    }
}
