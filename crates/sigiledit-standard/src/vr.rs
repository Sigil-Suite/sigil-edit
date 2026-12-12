// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Checks of one value against its VR, by the rules of PS3.5 Table 6.2-1:
//! the maximum length, the characters allowed and the form, each where it
//! applies to the VR. The rules are hand-coded in `rules/vr.json`, one per
//! VR, each citing its cell in the table.
//!
//! [`check_text`] checks a value as a person types it, and gives a reason a
//! person can read for each value that fails, naming the failing part and
//! the form expected, such as `not a real date: month 13 is out of range,
//! as months run from 01 to 12`. [`Reason::section`] gives the section of
//! PS3.5 that holds the rule broken.
//! [`check_length`] checks the byte length of a binary value.
//!
//! - A value with several values separated by `\` is checked value by value,
//!   for the VRs that allow several; in LT, ST, UT and UR a `\` is a
//!   character of the one value.
//! - The trailing padding of each value (spaces, or NUL for UI) is not part
//!   of it: it is neither counted nor flagged.
//! - An empty value passes. Whether a value may be empty, and how many values
//!   an element takes (VM), depend on the element, not the VR, and are
//!   checked elsewhere.
//! - Lengths are counted as the table words them: in characters for LO, LT,
//!   PN, SH and ST, and in bytes for the others. A byte limit is counted on
//!   the value's UTF-8 bytes; for every VR limited in bytes other than UC, UR
//!   and UT, the characters allowed are those of the default repertoire,
//!   where a character is a byte.
//! - The VRs with no text form are checked as typed text where SigilEdit
//!   shows them as text: the binary numbers (US, SS, UL, SL, UV, SV, FL, FD)
//!   as decimal numbers in their range, and AT as a tag. OB, OD, OF, OL, OV,
//!   OW, UN and SQ have no text form; [`check_length`] checks that the
//!   length of a binary value is a multiple of its unit.
//! - Whether the characters can be written in the file's Specific Character
//!   Set is [`crate::charset`]'s check, not this one.

use std::fmt;
use std::sync::OnceLock;

use crate::schema::{Dataset, Format, LengthUnit, Padding, Repertoire, VrRule};

fn dataset() -> &'static Dataset<VrRule> {
    static RULES: OnceLock<Dataset<VrRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        serde_json::from_str(crate::VR_RULES_JSON).expect("rules/vr.json is a vr rules dataset")
    })
}

/// The rule of every VR of PS3.5 Table 6.2-1, in the table's order.
pub fn rules() -> &'static [VrRule] {
    &dataset().rows
}

/// The rule of `vr`, such as `DS`, or `None` if it is not a VR of Table
/// 6.2-1.
pub fn rule(vr: &str) -> Option<&'static VrRule> {
    rules().iter().find(|r| r.vr == vr)
}

/// A part of a date that is not on the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatePart {
    /// A month outside 01 to 12.
    Month(u32),
    /// A day outside the days of its month.
    Day {
        /// The day.
        day: u32,
        /// The month, 1 to 12.
        month: u32,
        /// The year, which decides February's days.
        year: u32,
    },
}

/// The English name of `month`, 1 to 12.
fn month_name(month: u32) -> &'static str {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    NAMES
        .get(month.wrapping_sub(1) as usize)
        .copied()
        .unwrap_or("the month")
}

/// *month 13 is out of range, as months run from 01 to 12*, or *day 31 of
/// April is out of range, as April has 30 days*; February with its year.
impl fmt::Display for DatePart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            DatePart::Month(month) => write!(
                f,
                "month {month:02} is out of range, as months run from 01 to 12"
            ),
            DatePart::Day { day, month, year } => {
                let name = if month == 2 {
                    format!("{} {year:04}", month_name(month))
                } else {
                    month_name(month).to_owned()
                };
                write!(
                    f,
                    "day {day:02} of {name} is out of range, as {name} has {} days",
                    days_in_month(year, month)
                )
            }
        }
    }
}

/// A part of a time that is not a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimePart {
    /// An hour above 23.
    Hour(u32),
    /// A minute above 59.
    Minute(u32),
    /// A second above 60 (60 is a leap second).
    Second(u32),
}

/// *hour 24 is out of range, as hours run from 00 to 23*.
impl fmt::Display for TimePart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, value, most) = match *self {
            TimePart::Hour(value) => ("hour", value, 23),
            TimePart::Minute(value) => ("minute", value, 59),
            TimePart::Second(value) => ("second", value, 60),
        };
        write!(
            f,
            "{name} {value:02} is out of range, as {name}s run from 00 to {most}"
        )
    }
}

/// What is wrong with a UID's components (PS3.5 9.1): each component that
/// starts with 0 but is not the single digit 0, each empty component, and
/// each character that is not a digit or a dot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UidFaults {
    /// The components with a leading zero, as written, in order.
    pub leading_zeros: Vec<String>,
    /// The positions, from 1, of the empty components.
    pub empty: Vec<usize>,
    /// The characters that are not a digit or a dot, each once, in order.
    pub characters: Vec<char>,
}

impl UidFaults {
    fn is_empty(&self) -> bool {
        self.leading_zeros.is_empty() && self.empty.is_empty() && self.characters.is_empty()
    }
}

/// `a`, `a and b`, or `a, b and c`.
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// A character as a reason names it: `'a'`, or `U+0009` for a control
/// character.
fn character_text(character: char) -> String {
    if character.is_control() {
        format!("U+{:04X}", u32::from(character))
    } else {
        format!("'{character}'")
    }
}

/// *components 0023 and 00 start with 0, and a component may start with 0
/// only if it is the single digit 0*, with a clause for each kind of fault,
/// `; ` between.
impl fmt::Display for UidFaults {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut clauses = Vec::new();
        match self.leading_zeros.as_slice() {
            [] => {}
            [only] => clauses.push(format!("component {only} starts with 0")),
            many => clauses.push(format!("components {} start with 0", list(many))),
        }
        if let Some(last) = clauses.last_mut() {
            last.push_str(", and a component may start with 0 only if it is the single digit 0");
        }
        if !self.empty.is_empty() {
            let positions: Vec<String> = self.empty.iter().map(ToString::to_string).collect();
            let (noun, verb) = if positions.len() == 1 {
                ("component", "is")
            } else {
                ("components", "are")
            };
            clauses.push(format!(
                "{noun} {} {verb} empty, and each component must have at least one digit, \
                 with one dot between components and none at the start or end",
                list(&positions)
            ));
        }
        if !self.characters.is_empty() {
            let characters: Vec<String> = self
                .characters
                .iter()
                .copied()
                .map(character_text)
                .collect();
            let noun = if characters.len() == 1 {
                "the character"
            } else {
                "the characters"
            };
            clauses.push(format!(
                "it holds {noun} {}, and a UID holds only the digits 0 to 9 and dots",
                list(&characters)
            ));
        }
        f.write_str(&clauses.join("; "))
    }
}

/// Why a value does not follow its VR. Each reason names the failing part
/// and the form or range the VR expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Longer than the VR allows, in its unit.
    TooLong {
        /// The most the VR allows.
        max: u64,
        /// What the maximum counts.
        unit: LengthUnit,
        /// The length found, in the same unit.
        found: u64,
    },
    /// PN: a component group longer than the VR allows, in characters.
    GroupTooLong {
        /// The most a component group may hold.
        max: u64,
        /// The length of the longest group, in characters.
        found: u64,
    },
    /// DA, DT: the digits of a date, but not a date of the calendar.
    NotARealDate(DatePart),
    /// DA: not eight digits.
    NotADate,
    /// TM: not `HH[MM[SS[.F]]]`.
    NotATime,
    /// TM, DT: the digits of a time, but not a time of day.
    NotARealTime(TimePart),
    /// DT: not `YYYY[MM[DD[HH[MM[SS[.F]]]]]][&ZZXX]`.
    NotADateTime,
    /// DT: an offset from UTC outside -1200 to +1400, as written.
    OffsetOutOfRange(String),
    /// AS: not `nnnD`, `nnnW`, `nnnM` or `nnnY`.
    NotAnAge,
    /// DS: not a fixed or floating point number.
    NotADecimalString,
    /// IS: not an integer.
    NotAnIntegerString,
    /// UI: not dot-separated numbers without leading zeros, and what is
    /// wrong.
    MalformedUid(UidFaults),
    /// A character the VR does not allow.
    Character {
        /// The first such character.
        character: char,
        /// The VR.
        vr: String,
    },
    /// AE: only spaces.
    OnlySpaces,
    /// PN: more than three component groups.
    TooManyGroups {
        /// How many there are.
        found: usize,
    },
    /// PN: more than five components in a group.
    TooManyComponents {
        /// How many the group has.
        found: usize,
    },
    /// A binary integer typed as something other than a whole number.
    NotAWholeNumber,
    /// A number outside the range the VR can hold.
    OutOfRange {
        /// The VR.
        vr: String,
        /// The range, as a person reads it, such as `0 to 65535`.
        range: String,
    },
    /// FL, FD: not a finite number.
    NotANumber,
    /// AT: not a tag.
    NotATag,
    /// OB, OD, OF, OL, OV, OW, UN and SQ have no text form.
    NoTextForm,
    /// A binary length that is not a multiple of the VR's unit.
    NotAMultiple {
        /// The length in bytes.
        length: u64,
        /// The VR's unit in bytes.
        unit: u32,
    },
    /// Not a VR of PS3.5 Table 6.2-1.
    UnknownVr(String),
}

impl Reason {
    /// The section of PS3.5 that holds the rule a value of `vr` breaks for
    /// this reason: `9.1` for UI, `6.2.1` for PN's component groups and
    /// components, and `6.2` (Table 6.2-1) for the rest.
    pub fn section(&self, vr: &str) -> &'static str {
        match self {
            Self::GroupTooLong { .. }
            | Self::TooManyGroups { .. }
            | Self::TooManyComponents { .. } => "6.2.1",
            _ if vr == "UI" => "9.1",
            _ => "6.2",
        }
    }
}

/// The characters `vr` holds, for a reason that names one it does not:
/// `CS holds only upper-case letters, digits, spaces and underscores`.
fn repertoire_text(vr: &str) -> Option<String> {
    let text = match rule(vr)?.repertoire {
        Repertoire::ApplicationEntity => {
            "holds the default repertoire without the backslash and the control characters"
        }
        Repertoire::CodeString => "holds only upper-case letters, digits, spaces and underscores",
        Repertoire::Uri => "holds only the characters RFC 3986 allows in a URI",
        Repertoire::String => "holds no backslash and no control characters",
        Repertoire::Text => {
            "holds no control characters other than tab, line feed, form feed and carriage return"
        }
        _ => return None,
    };
    Some(format!("{vr} {text}"))
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong { max, unit, found } => {
                let unit = match unit {
                    LengthUnit::Characters => "characters",
                    LengthUnit::Bytes => "bytes",
                };
                write!(f, "longer than {max} {unit}: it has {found}")
            }
            Self::GroupTooLong { max, found } => write!(
                f,
                "a component group is longer than {max} characters: it has {found}"
            ),
            Self::NotARealDate(part) => write!(f, "not a real date: {part}"),
            Self::NotADate => f.write_str("not a date in the form YYYYMMDD"),
            Self::NotATime => f.write_str(
                "not a time in the form HH, HHMM, HHMMSS or HHMMSS.FFFFFF, \
                 with 1 to 6 digits after the point",
            ),
            Self::NotARealTime(part) => write!(f, "not a real time: {part}"),
            Self::NotADateTime => f.write_str(
                "not a date and time in the form YYYYMMDDHHMMSS.FFFFFF&ZZXX, \
                 where the parts after YYYY may be left off from the right \
                 and the offset &ZZXX, such as +0100, is optional",
            ),
            Self::OffsetOutOfRange(offset) => write!(
                f,
                "not a date and time: the offset {offset} is out of range, \
                 as offsets run from -1200 to +1400 with minutes 00 to 59"
            ),
            Self::NotAnAge => {
                f.write_str("not an age in the form nnnD, nnnW, nnnM or nnnY, such as 045Y")
            }
            Self::NotADecimalString => f.write_str(
                "not a decimal string: a fixed or floating point number such as 12.5 or -1.5E-3",
            ),
            Self::NotAnIntegerString => {
                f.write_str("not an integer string: a whole number such as 42 or -7")
            }
            Self::MalformedUid(faults) if faults.is_empty() => f.write_str("malformed UID"),
            Self::MalformedUid(faults) => write!(f, "malformed UID: {faults}"),
            Self::Character { character, vr } => {
                if character.is_control() {
                    write!(
                        f,
                        "contains the control character {}, which {vr} does not allow",
                        character_text(*character)
                    )?;
                } else {
                    write!(
                        f,
                        "contains the character {}, which {vr} does not allow",
                        character_text(*character)
                    )?;
                }
                match repertoire_text(vr) {
                    Some(text) => write!(f, ": {text}"),
                    None => Ok(()),
                }
            }
            Self::OnlySpaces => {
                f.write_str("only spaces, and AE needs a character other than a space")
            }
            Self::TooManyGroups { found } => write!(
                f,
                "{found} component groups, more than the three a name may have, separated by \"=\""
            ),
            Self::TooManyComponents { found } => write!(
                f,
                "{found} components in a group, more than the five a group may have, \
                 separated by \"^\""
            ),
            Self::NotAWholeNumber => f.write_str("not a whole number such as 42"),
            Self::OutOfRange { vr, range } => write!(f, "out of range for {vr} ({range})"),
            Self::NotANumber => f.write_str("not a number such as 12.5 or -1.5E-3"),
            Self::NotATag => f.write_str(
                "not a tag in the form (gggg,eeee), gggg,eeee or ggggeeee, in hexadecimal",
            ),
            Self::NoTextForm => f.write_str("has no text form"),
            Self::NotAMultiple { length, unit } => {
                write!(f, "length {length} is not a multiple of {unit} bytes")
            }
            Self::UnknownVr(vr) => write!(f, "unknown VR {vr:?}"),
        }
    }
}

/// One value that does not follow its VR, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The value's position, from 1, among the values separated by `\`.
    pub value: usize,
    /// How many values there are.
    pub values: usize,
    /// Why the value does not follow its VR.
    pub reason: Reason,
}

impl Problem {
    fn single(reason: Reason) -> Self {
        Self {
            value: 1,
            values: 1,
            reason,
        }
    }
}

/// `value 2 of 3: not a real date`, or only the reason when there is one
/// value.
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.values > 1 {
            write!(
                f,
                "value {} of {}: {}",
                self.value, self.values, self.reason
            )
        } else {
            self.reason.fmt(f)
        }
    }
}

/// Checks `text`, a value as a person types it, against `vr`: every value
/// of it for its length, characters and form. Gives one problem per value
/// that fails, with its first reason.
pub fn check_text(vr: &str, text: &str) -> Result<(), Vec<Problem>> {
    let Some(rule) = rule(vr) else {
        return Err(vec![Problem::single(Reason::UnknownVr(vr.to_owned()))]);
    };
    if matches!(rule.format, Format::Binary | Format::Sequence) {
        return Err(vec![Problem::single(Reason::NoTextForm)]);
    }
    let values: Vec<&str> = if rule.multi_valued {
        text.split('\\').collect()
    } else {
        vec![text]
    };
    let problems: Vec<Problem> = values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            check_value(rule, value).err().map(|reason| Problem {
                value: index + 1,
                values: values.len(),
                reason,
            })
        })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Checks the length in bytes of a binary value of `vr`: a multiple of the
/// VR's unit (1 for OB and UN, 2 for OW, US and SS, 4 for OF, OL, FL, UL,
/// SL and AT, 8 for OD, OV, FD, UV and SV), and for OB, OD, OF, OL, OV, OW
/// and UN no more than Table 6.2-1's maximum. SQ and the text VRs have no
/// rule here, and pass.
pub fn check_length(vr: &str, byte_len: u64) -> Result<(), Problem> {
    let Some(rule) = rule(vr) else {
        return Err(Problem::single(Reason::UnknownVr(vr.to_owned())));
    };
    if let Some(unit) = rule.unit_size
        && !byte_len.is_multiple_of(u64::from(unit))
    {
        return Err(Problem::single(Reason::NotAMultiple {
            length: byte_len,
            unit,
        }));
    }
    if rule.format == Format::Binary
        && let Some(max) = rule.max_length
        && byte_len > max
    {
        return Err(Problem::single(Reason::TooLong {
            max,
            unit: LengthUnit::Bytes,
            found: byte_len,
        }));
    }
    Ok(())
}

/// Whether `text` is a UID of at most 64 bytes: dot-separated numbers
/// without leading zeros (PS3.5 9.1), not empty and not padded.
pub fn is_uid(text: &str) -> bool {
    !text.is_empty() && text.len() <= 64 && uid_form(text)
}

/// Whether `text` is a Code String of at most 16 bytes, not empty:
/// upper-case letters, digits, spaces and underscores.
pub fn is_code_string(text: &str) -> bool {
    !text.is_empty() && text.len() <= 16 && text.chars().all(is_code_string_char)
}

fn is_code_string_char(c: char) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, ' ' | '_')
}

fn uid_form(text: &str) -> bool {
    uid_faults(text).is_none()
}

/// What is wrong with the components of the UID `text` (PS3.5 9.1), or
/// `None` when nothing is. A component with a character that is not a
/// digit is named by the character, not by a leading zero.
fn uid_faults(text: &str) -> Option<UidFaults> {
    let mut faults = UidFaults::default();
    for (index, component) in text.split('.').enumerate() {
        if component.is_empty() {
            faults.empty.push(index + 1);
            continue;
        }
        let mut stray = false;
        for c in component.chars().filter(|c| !c.is_ascii_digit()) {
            stray = true;
            if !faults.characters.contains(&c) {
                faults.characters.push(c);
            }
        }
        if !stray && component != "0" && component.starts_with('0') {
            faults.leading_zeros.push(component.to_owned());
        }
    }
    (!faults.is_empty()).then_some(faults)
}

/// Whether RFC 3986 Section 2 allows `c` in a URI: the unreserved and
/// reserved characters, and `%` for percent-encoding.
fn is_uri_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '-' | '.'
                | '_'
                | '~'
                | ':'
                | '/'
                | '?'
                | '#'
                | '['
                | ']'
                | '@'
                | '!'
                | '$'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | '+'
                | ','
                | ';'
                | '='
                | '%'
        )
}

/// Whether the repertoire allows `c`.
fn allows(repertoire: Repertoire, c: char) -> bool {
    match repertoire {
        Repertoire::ApplicationEntity => (' '..='~').contains(&c) && c != '\\',
        Repertoire::Age => c.is_ascii_digit() || matches!(c, 'D' | 'W' | 'M' | 'Y'),
        Repertoire::CodeString => is_code_string_char(c),
        Repertoire::Date => c.is_ascii_digit(),
        Repertoire::DecimalString => {
            c.is_ascii_digit() || matches!(c, '+' | '-' | 'E' | 'e' | '.' | ' ')
        }
        Repertoire::DateTime => c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | ' '),
        Repertoire::IntegerString => c.is_ascii_digit() || matches!(c, '+' | '-' | ' '),
        Repertoire::Time => c.is_ascii_digit() || matches!(c, '.' | ' '),
        Repertoire::Uid => c.is_ascii_digit() || c == '.',
        Repertoire::Uri => is_uri_char(c),
        Repertoire::String => !c.is_control() && c != '\\',
        Repertoire::Text => !c.is_control() || matches!(c, '\t' | '\n' | '\x0C' | '\r'),
        Repertoire::NotApplicable => true,
    }
}

/// The reason a VR with a form of its own gives for any value that does not
/// have that form, a stray character included: `abc` is not a decimal
/// string. `None` for the VRs whose stray characters are named, UI among
/// them, whose reason names each fault of its components.
fn form_reason(format: Format) -> Option<Reason> {
    match format {
        Format::Age => Some(Reason::NotAnAge),
        Format::Date => Some(Reason::NotADate),
        Format::DateTime => Some(Reason::NotADateTime),
        Format::DecimalString => Some(Reason::NotADecimalString),
        Format::IntegerString => Some(Reason::NotAnIntegerString),
        Format::Time => Some(Reason::NotATime),
        _ => None,
    }
}

/// Checks one value, without its `\` separators.
fn check_value(rule: &VrRule, raw: &str) -> Result<(), Reason> {
    if rule.format == Format::ApplicationEntity
        && !raw.is_empty()
        && raw.trim_matches(' ').is_empty()
    {
        return Err(Reason::OnlySpaces);
    }
    let value = match rule.padding {
        Padding::Space => raw.trim_end_matches(' '),
        Padding::Nul => raw.trim_end_matches('\0'),
        Padding::None => raw,
    };
    if value.is_empty() {
        return Ok(());
    }
    // A UID's stray characters are named with its other faults, below.
    if rule.format != Format::Uid
        && let Some(character) = value.chars().find(|&c| !allows(rule.repertoire, c))
    {
        return Err(form_reason(rule.format).unwrap_or(Reason::Character {
            character,
            vr: rule.vr.clone(),
        }));
    }
    if rule.format != Format::PersonName
        && let Some(max) = rule.max_length
    {
        let length = match rule.length_unit {
            LengthUnit::Characters => value.chars().count(),
            LengthUnit::Bytes => value.len(),
        };
        if length as u64 > max {
            return Err(Reason::TooLong {
                max,
                unit: rule.length_unit,
                found: length as u64,
            });
        }
    }
    check_format(rule, value)
}

fn check_format(rule: &VrRule, value: &str) -> Result<(), Reason> {
    let vr = &rule.vr;
    match rule.format {
        Format::Age => is_age(value).then_some(()).ok_or(Reason::NotAnAge),
        Format::Date => check_date(value),
        Format::DateTime => check_date_time(value),
        Format::DecimalString => is_decimal(value.trim_matches(' '))
            .then_some(())
            .ok_or(Reason::NotADecimalString),
        Format::IntegerString => check_integer(value, vr, 32, true),
        Format::Time => check_time(value),
        Format::Uid => uid_faults(value).map_or(Ok(()), |faults| Err(Reason::MalformedUid(faults))),
        Format::PersonName => check_person_name(value, rule.max_length),
        Format::Unsigned(bits) => check_integer(value, vr, bits, false),
        Format::Signed(bits) => check_integer(value, vr, bits, true),
        Format::Float32 => check_float(value, vr, true),
        Format::Float64 => check_float(value, vr, false),
        Format::Tag => parse_tag(value.trim_matches(' '))
            .map(|_| ())
            .ok_or(Reason::NotATag),
        Format::ApplicationEntity
        | Format::CodeString
        | Format::Uri
        | Format::Text
        | Format::Binary
        | Format::Sequence => Ok(()),
    }
}

fn is_age(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 4
        && bytes[..3].iter().all(u8::is_ascii_digit)
        && matches!(bytes[3], b'D' | b'W' | b'M' | b'Y')
}

/// The number written by `digits`, all ASCII digits.
fn number(digits: &str) -> u32 {
    digits.bytes().fold(0, |n, b| n * 10 + u32::from(b - b'0'))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

/// Whether the digits `YYYY[MM[DD]]` name a date of the calendar, and if
/// not, the part that is out of range.
fn real_date(digits: &str) -> Result<(), DatePart> {
    let year = number(&digits[..4]);
    if digits.len() < 6 {
        return Ok(());
    }
    let month = number(&digits[4..6]);
    if !(1..=12).contains(&month) {
        return Err(DatePart::Month(month));
    }
    if digits.len() < 8 {
        return Ok(());
    }
    let day = number(&digits[6..8]);
    if (1..=days_in_month(year, month)).contains(&day) {
        Ok(())
    } else {
        Err(DatePart::Day { day, month, year })
    }
}

fn check_date(value: &str) -> Result<(), Reason> {
    if value.len() != 8 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Reason::NotADate);
    }
    real_date(value).map_err(Reason::NotARealDate)
}

/// Whether the digits `HH[MM[SS]]` name a time of day, and if not, the
/// part that is out of range: seconds go to 60 for a leap second.
fn real_time(digits: &str) -> Result<(), TimePart> {
    let limits = [23, 59, 60];
    for (index, (pair, limit)) in digits.as_bytes().chunks(2).zip(limits).enumerate() {
        let value = number(std::str::from_utf8(pair).unwrap_or("99"));
        if value > limit {
            return Err(match index {
                0 => TimePart::Hour(value),
                1 => TimePart::Minute(value),
                _ => TimePart::Second(value),
            });
        }
    }
    Ok(())
}

/// `HH[MM[SS[.F{1-6}]]]`.
fn check_time(value: &str) -> Result<(), Reason> {
    let (digits, fraction) = match value.split_once('.') {
        Some((digits, fraction)) => (digits, Some(fraction)),
        None => (value, None),
    };
    let digits_ok = matches!(digits.len(), 2 | 4 | 6) && digits.bytes().all(|b| b.is_ascii_digit());
    let fraction_ok = match fraction {
        None => true,
        Some(f) => {
            digits.len() == 6 && (1..=6).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit())
        }
    };
    if !(digits_ok && fraction_ok) {
        return Err(Reason::NotATime);
    }
    real_time(digits).map_err(Reason::NotARealTime)
}

/// `YYYY[MM[DD[HH[MM[SS[.F{1-6}]]]]]][&ZZXX]`, with the offset from -1200
/// to +1400.
fn check_date_time(value: &str) -> Result<(), Reason> {
    let (main, offset) = match value.find(['+', '-']) {
        Some(at) => (&value[..at], Some(&value[at..])),
        None => (value, None),
    };
    if let Some(offset) = offset {
        let sign = offset.as_bytes()[0];
        let digits = &offset[1..];
        if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Reason::NotADateTime);
        }
        let (hours, minutes) = (number(&digits[..2]), number(&digits[2..]));
        let most = if sign == b'-' { 12 } else { 14 };
        if minutes > 59 || hours * 100 + minutes > most * 100 {
            return Err(Reason::OffsetOutOfRange(offset.to_owned()));
        }
    }
    let (digits, fraction) = match main.split_once('.') {
        Some((digits, fraction)) => (digits, Some(fraction)),
        None => (main, None),
    };
    let shape = matches!(digits.len(), 4 | 6 | 8 | 10 | 12 | 14)
        && digits.bytes().all(|b| b.is_ascii_digit())
        && fraction.is_none_or(|f| {
            digits.len() == 14
                && (1..=6).contains(&f.len())
                && f.bytes().all(|b| b.is_ascii_digit())
        });
    if !shape {
        return Err(Reason::NotADateTime);
    }
    real_date(&digits[..digits.len().min(8)]).map_err(Reason::NotARealDate)?;
    if digits.len() > 8 {
        real_time(&digits[8..]).map_err(Reason::NotARealTime)?;
    }
    Ok(())
}

/// A fixed or floating point number as ANSI X3.9 writes one: a sign, digits
/// with an optional point, and an optional exponent.
fn is_decimal(text: &str) -> bool {
    let rest = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = match rest.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (rest, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok =
        digits(whole) && digits(fraction) && !(whole.is_empty() && fraction.is_empty());
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    mantissa_ok && exponent_ok
}

/// A decimal integer of `bits` bits, signed or not, with spaces around it
/// allowed. IS is a signed 32-bit integer.
fn check_integer(value: &str, vr: &str, bits: u32, signed: bool) -> Result<(), Reason> {
    let text = value.trim_matches(' ');
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let not_whole = if vr == "IS" {
        Reason::NotAnIntegerString
    } else {
        Reason::NotAWholeNumber
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(not_whole);
    }
    let (min, max): (i128, i128) = if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    };
    let out_of_range = || Reason::OutOfRange {
        vr: vr.to_owned(),
        range: format!("{min} to {max}"),
    };
    let n: i128 = text
        .strip_prefix('+')
        .unwrap_or(text)
        .parse()
        .map_err(|_| out_of_range())?;
    if (min..=max).contains(&n) {
        Ok(())
    } else {
        Err(out_of_range())
    }
}

/// A finite decimal number, in range for a single when `single` is set.
fn check_float(value: &str, vr: &str, single: bool) -> Result<(), Reason> {
    let text = value.trim_matches(' ');
    // Rust also reads `inf`, `NaN` and `infinity`, which are not numbers here.
    if !is_decimal(text) {
        return Err(Reason::NotANumber);
    }
    let n: f64 = text.parse().map_err(|_| Reason::NotANumber)?;
    let max = if single {
        f64::from(f32::MAX)
    } else {
        f64::MAX
    };
    if n.is_finite() && n.abs() <= max {
        Ok(())
    } else {
        Err(Reason::OutOfRange {
            vr: vr.to_owned(),
            range: format!("±{max:e}"),
        })
    }
}

/// A tag typed as `(gggg,eeee)`, `gggg,eeee` or `ggggeeee` in hexadecimal,
/// with the group in the high 16 bits.
pub fn parse_tag(text: &str) -> Option<u32> {
    let inner = text
        .strip_prefix('(')
        .and_then(|t| t.strip_suffix(')'))
        .unwrap_or(text);
    let (group, element) = match inner.split_once(',') {
        Some(pair) => pair,
        None if inner.len() == 8 && inner.is_char_boundary(4) => inner.split_at(4),
        None => return None,
    };
    if text.starts_with('(') && !inner.contains(',') {
        return None;
    }
    let hex = |part: &str| {
        (part.len() == 4 && part.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(part, 16).ok())
            .flatten()
    };
    Some(hex(group)? << 16 | hex(element)?)
}

/// PN: at most three component groups separated by `=`, each of at most
/// five components separated by `^` and at most `max` characters.
fn check_person_name(value: &str, max: Option<u64>) -> Result<(), Reason> {
    let groups: Vec<&str> = value.split('=').collect();
    if groups.len() > 3 {
        return Err(Reason::TooManyGroups {
            found: groups.len(),
        });
    }
    for group in groups {
        let components = group.split('^').count();
        if components > 5 {
            return Err(Reason::TooManyComponents { found: components });
        }
        let length = group.chars().count() as u64;
        if let Some(max) = max
            && length > max
        {
            return Err(Reason::GroupTooLong { max, found: length });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::VRS;

    /// What a case expects: valid, or the reason the one value fails.
    #[derive(Debug, Clone, Copy)]
    enum Expect {
        Valid,
        Fails(&'static str),
    }
    use Expect::{Fails, Valid};

    const AGE: &str = "not an age in the form nnnD, nnnW, nnnM or nnnY, such as 045Y";
    const TAG: &str = "not a tag in the form (gggg,eeee), gggg,eeee or ggggeeee, in hexadecimal";
    const MONTH_13: &str = "not a real date: month 13 is out of range, as months run from 01 to 12";
    const DECIMAL: &str =
        "not a decimal string: a fixed or floating point number such as 12.5 or -1.5E-3";
    const INTEGER: &str = "not an integer string: a whole number such as 42 or -7";
    const DATE_TIME: &str = "not a date and time in the form YYYYMMDDHHMMSS.FFFFFF&ZZXX, \
         where the parts after YYYY may be left off from the right \
         and the offset &ZZXX, such as +0100, is optional";
    const TIME: &str = "not a time in the form HH, HHMM, HHMMSS or HHMMSS.FFFFFF, \
         with 1 to 6 digits after the point";
    const NUMBER: &str = "not a number such as 12.5 or -1.5E-3";
    const WHOLE: &str = "not a whole number such as 42";

    /// Each VR with values that pass and fail, and the reason each failing
    /// one gives.
    const CASES: &[(&str, &str, Expect)] = &[
        ("AE", "STORESCP", Valid),
        ("AE", " ARCHIVE  ", Valid),
        (
            "AE",
            "SEVENTEEN_LETTERS",
            Fails("longer than 16 bytes: it has 17"),
        ),
        (
            "AE",
            "    ",
            Fails("only spaces, and AE needs a character other than a space"),
        ),
        (
            "AE",
            "CAFÉ",
            Fails(
                "contains the character 'É', which AE does not allow: AE holds the default repertoire without the backslash and the control characters",
            ),
        ),
        (
            "AE",
            "A\tB",
            Fails(
                "contains the control character U+0009, which AE does not allow\
                 : AE holds the default repertoire without the backslash and the control characters",
            ),
        ),
        ("AS", "045Y", Valid),
        ("AS", "018M", Valid),
        ("AS", "45Y", Fails(AGE)),
        ("AS", "045", Fails(AGE)),
        ("AS", "045y", Fails(AGE)),
        ("AT", "(300A,011E)", Valid),
        ("AT", "300a,011e", Valid),
        ("AT", "300A011E", Valid),
        ("AT", "(300A,011)", Fails(TAG)),
        ("AT", "GantryAngle", Fails(TAG)),
        ("CS", "RTPLAN", Valid),
        ("CS", "WHOLE BODY", Valid),
        (
            "CS",
            "rtplan",
            Fails(
                "contains the character 'r', which CS does not allow: CS holds only upper-case letters, digits, spaces and underscores",
            ),
        ),
        (
            "CS",
            "RT-PLAN",
            Fails(
                "contains the character '-', which CS does not allow: CS holds only upper-case letters, digits, spaces and underscores",
            ),
        ),
        (
            "CS",
            "SEVENTEEN_LETTERS",
            Fails("longer than 16 bytes: it has 17"),
        ),
        ("DA", "20261203", Valid),
        ("DA", "20240229", Valid),
        ("DA", "20261340", Fails(MONTH_13)),
        (
            "DA",
            "20260230",
            Fails(
                "not a real date: day 30 of February 2026 is out of range, as February 2026 has 28 days",
            ),
        ),
        (
            "DA",
            "21000229",
            Fails(
                "not a real date: day 29 of February 2100 is out of range, as February 2100 has 28 days",
            ),
        ),
        (
            "DA",
            "20261200",
            Fails("not a real date: day 00 of December is out of range, as December has 31 days"),
        ),
        ("DA", "2026123", Fails("not a date in the form YYYYMMDD")),
        ("DA", "2026-12-03", Fails("not a date in the form YYYYMMDD")),
        ("DS", "12.5", Valid),
        ("DS", " -1.5e-3 ", Valid),
        ("DS", "+.5", Valid),
        ("DS", "7.", Valid),
        ("DS", "12,5", Fails(DECIMAL)),
        ("DS", "abc", Fails(DECIMAL)),
        ("DS", "1.2.3", Fails(DECIMAL)),
        ("DS", "1 2", Fails(DECIMAL)),
        ("DS", "e5", Fails(DECIMAL)),
        (
            "DS",
            "1.23456789012345678",
            Fails("longer than 16 bytes: it has 19"),
        ),
        ("DT", "20261203142530.123456+0100", Valid),
        ("DT", "2026", Valid),
        ("DT", "202612", Valid),
        ("DT", "20261203-1200", Valid),
        ("DT", "20261203+1400", Valid),
        (
            "DT",
            "20261203+1500",
            Fails(
                "not a date and time: the offset +1500 is out of range, as offsets run from -1200 to +1400 with minutes 00 to 59",
            ),
        ),
        (
            "DT",
            "20261203-1300",
            Fails(
                "not a date and time: the offset -1300 is out of range, as offsets run from -1200 to +1400 with minutes 00 to 59",
            ),
        ),
        ("DT", "2026120314253.1", Fails(DATE_TIME)),
        ("DT", "202612031", Fails(DATE_TIME)),
        (
            "DT",
            "20261203250000",
            Fails("not a real time: hour 25 is out of range, as hours run from 00 to 23"),
        ),
        (
            "DT",
            "20260230",
            Fails(
                "not a real date: day 30 of February 2026 is out of range, as February 2026 has 28 days",
            ),
        ),
        ("FD", "-1.5e300", Valid),
        ("FD", "0", Valid),
        ("FD", "NaN", Fails(NUMBER)),
        ("FD", "inf", Fails(NUMBER)),
        (
            "FD",
            "1e999",
            Fails("out of range for FD (±1.7976931348623157e308)"),
        ),
        ("FL", "3.25", Valid),
        ("FL", "-1e38", Valid),
        (
            "FL",
            "1e39",
            Fails("out of range for FL (±3.4028234663852886e38)"),
        ),
        ("FL", "infinity", Fails(NUMBER)),
        ("FL", "1,5", Fails(NUMBER)),
        ("IS", "-2147483648", Valid),
        ("IS", " +42 ", Valid),
        (
            "IS",
            "2147483648",
            Fails("out of range for IS (-2147483648 to 2147483647)"),
        ),
        ("IS", "4.0", Fails(INTEGER)),
        ("IS", "1-2", Fails(INTEGER)),
        (
            "IS",
            "1234567890123",
            Fails("longer than 12 bytes: it has 13"),
        ),
        ("LO", "Institution of Radiation Oncology", Valid),
        ("LO", "Straße 山田", Valid),
        (
            "LO",
            "line\nbreak",
            Fails(
                "contains the control character U+000A, which LO does not allow: LO holds no backslash and no control characters",
            ),
        ),
        (
            "LT",
            "First line.\r\nSecond line\twith a tab and a \\ backslash.",
            Valid,
        ),
        (
            "LT",
            "bell\u{7}",
            Fails(
                "contains the control character U+0007, which LT does not allow: LT holds no control characters other than tab, line feed, form feed and carriage return",
            ),
        ),
        ("PN", "Yamada^Tarou=山田^太郎=やまだ^たろう", Valid),
        ("PN", "Doe^John^^Dr.^Jr.", Valid),
        (
            "PN",
            "A=B=C=D",
            Fails("4 component groups, more than the three a name may have, separated by \"=\""),
        ),
        (
            "PN",
            "A^B^C^D^E^F",
            Fails(
                "6 components in a group, more than the five a group may have, separated by \"^\"",
            ),
        ),
        ("SH", "seventeen chars!", Valid),
        (
            "SH",
            "seventeen characters!",
            Fails("longer than 16 characters: it has 21"),
        ),
        (
            "SH",
            "a value longer than sixteen",
            Fails("longer than 16 characters: it has 27"),
        ),
        (
            "SH",
            "tab\there",
            Fails(
                "contains the control character U+0009, which SH does not allow: SH holds no backslash and no control characters",
            ),
        ),
        ("SL", "-2147483648", Valid),
        (
            "SL",
            "2147483648",
            Fails("out of range for SL (-2147483648 to 2147483647)"),
        ),
        ("SL", "1.5", Fails(WHOLE)),
        ("SS", "-32768", Valid),
        (
            "SS",
            "32768",
            Fails("out of range for SS (-32768 to 32767)"),
        ),
        ("ST", "A short text with a \\ in it.", Valid),
        ("SV", "-9223372036854775808", Valid),
        (
            "SV",
            "9223372036854775808",
            Fails("out of range for SV (-9223372036854775808 to 9223372036854775807)"),
        ),
        ("TM", "142530.123456", Valid),
        ("TM", "14", Valid),
        ("TM", "1425", Valid),
        ("TM", "235960", Valid),
        (
            "TM",
            "240000",
            Fails("not a real time: hour 24 is out of range, as hours run from 00 to 23"),
        ),
        (
            "TM",
            "146000",
            Fails("not a real time: minute 60 is out of range, as minutes run from 00 to 59"),
        ),
        ("TM", "14:25:30", Fails(TIME)),
        ("TM", "1425.5", Fails(TIME)),
        ("TM", "142530.1234567", Fails(TIME)),
        ("UC", "Unlimited characters, ünïcödé included", Valid),
        (
            "UC",
            "no\rreturns",
            Fails(
                "contains the control character U+000D, which UC does not allow: UC holds no backslash and no control characters",
            ),
        ),
        ("UI", "1.2.840.10008.5.1.4.1", Valid),
        ("UI", "1.2.0.3", Valid),
        (
            "UI",
            "1.2.840..5",
            Fails(
                "malformed UID: component 4 is empty, and each component must have at least one digit, with one dot between components and none at the start or end",
            ),
        ),
        (
            "UI",
            "1.2..3",
            Fails(
                "malformed UID: component 3 is empty, and each component must have at least one digit, with one dot between components and none at the start or end",
            ),
        ),
        (
            "UI",
            "1.2.840.010008",
            Fails(
                "malformed UID: component 010008 starts with 0, and a component may start with 0 only if it is the single digit 0",
            ),
        ),
        (
            "UI",
            "1.2.840.10008.",
            Fails(
                "malformed UID: component 5 is empty, and each component must have at least one digit, with one dot between components and none at the start or end",
            ),
        ),
        (
            "UI",
            "1.2.3a",
            Fails(
                "malformed UID: it holds the character 'a', and a UID holds only the digits 0 to 9 and dots",
            ),
        ),
        (
            "UI",
            "1.2.3 ",
            Fails(
                "malformed UID: it holds the character ' ', and a UID holds only the digits 0 to 9 and dots",
            ),
        ),
        ("UL", "4294967295", Valid),
        ("UL", "-1", Fails("out of range for UL (0 to 4294967295)")),
        ("UR", "https://example.org/a%20b?c=d#e", Valid),
        ("UR", "http://example.org/ ", Valid),
        (
            "UR",
            " http://example.org/",
            Fails(
                "contains the character ' ', which UR does not allow: UR holds only the characters RFC 3986 allows in a URI",
            ),
        ),
        (
            "UR",
            "file:\\\\share",
            Fails(
                "contains the character '\\', which UR does not allow: UR holds only the characters RFC 3986 allows in a URI",
            ),
        ),
        ("US", "65535", Valid),
        ("US", "+0", Valid),
        ("US", "65536", Fails("out of range for US (0 to 65535)")),
        ("US", "12a", Fails(WHOLE)),
        ("UT", "Unlimited text\twith\ttabs and a \\.", Valid),
        (
            "UT",
            "escape \u{1b}",
            Fails(
                "contains the control character U+001B, which UT does not allow: UT holds no control characters other than tab, line feed, form feed and carriage return",
            ),
        ),
        ("UV", "18446744073709551615", Valid),
        (
            "UV",
            "18446744073709551616",
            Fails("out of range for UV (0 to 18446744073709551615)"),
        ),
        ("OB", "00 01", Fails("has no text form")),
        ("OD", "1.5", Fails("has no text form")),
        ("OF", "1.5", Fails("has no text form")),
        ("OL", "1", Fails("has no text form")),
        ("OV", "1", Fails("has no text form")),
        ("OW", "1", Fails("has no text form")),
        ("UN", "1", Fails("has no text form")),
        ("SQ", "1", Fails("has no text form")),
    ];

    /// The binary VRs' lengths, and whether each passes.
    const LENGTHS: &[(&str, u64, bool)] = &[
        ("OB", 3, true),
        ("OB", 0, true),
        ("OB", 4_294_967_294, true),
        ("OB", 4_294_967_295, false),
        ("UN", 7, true),
        ("UN", 4_294_967_295, false),
        ("OW", 4, true),
        ("OW", 3, false),
        ("OF", 8, true),
        ("OF", 6, false),
        ("OL", 12, true),
        ("OL", 2, false),
        ("OD", 16, true),
        ("OD", 12, false),
        ("OV", 8, true),
        ("OV", 4, false),
        ("US", 6, true),
        ("US", 5, false),
        ("SS", 2, true),
        ("SS", 1, false),
        ("UL", 8, true),
        ("UL", 6, false),
        ("SL", 4, true),
        ("SL", 3, false),
        ("FL", 4, true),
        ("FL", 2, false),
        ("FD", 16, true),
        ("FD", 4, false),
        ("UV", 8, true),
        ("UV", 12, false),
        ("SV", 8, true),
        ("SV", 9, false),
        ("AT", 8, true),
        ("AT", 6, false),
        ("SQ", 7, true),
        ("SQ", 0, true),
    ];

    /// The cases too long to write out: a VR, a length of `x`, and the reason.
    const LONG_CASES: &[(&str, usize, &str)] = &[
        ("LO", 65, "longer than 64 characters: it has 65"),
        (
            "PN",
            65,
            "a component group is longer than 64 characters: it has 65",
        ),
        ("ST", 1025, "longer than 1024 characters: it has 1025"),
    ];

    fn outcome(vr: &str, value: &str) -> Result<(), String> {
        check_text(vr, value).map_err(|problems| {
            problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    #[test]
    fn every_case_gives_its_result() {
        for &(vr, value, expect) in CASES {
            match expect {
                Valid => assert_eq!(outcome(vr, value), Ok(()), "{vr} {value:?}"),
                Fails(reason) => {
                    assert_eq!(outcome(vr, value), Err(reason.to_owned()), "{vr} {value:?}")
                }
            }
        }
        for &(vr, length, reason) in LONG_CASES {
            assert_eq!(
                outcome(vr, &"x".repeat(length)),
                Err(reason.to_owned()),
                "{vr}"
            );
            assert_eq!(outcome(vr, &"x".repeat(length - 1)), Ok(()), "{vr}");
        }
        for &(vr, length, passes) in LENGTHS {
            assert_eq!(check_length(vr, length).is_ok(), passes, "{vr} {length}");
        }
    }

    #[test]
    fn every_vr_has_a_passing_and_a_failing_case() {
        for vr in VRS {
            // Each long case also passes one character shorter.
            let text = |valid: bool| {
                CASES
                    .iter()
                    .any(|(v, _, e)| *v == vr && matches!(e, Valid) == valid)
                    || LONG_CASES.iter().any(|(v, _, _)| *v == vr)
            };
            let length = |passes: bool| LENGTHS.iter().any(|(v, _, p)| *v == vr && *p == passes);
            let has_text_form =
                !matches!(rule(vr).unwrap().format, Format::Binary | Format::Sequence);
            if has_text_form {
                assert!(
                    text(true) && text(false),
                    "{vr} needs a passing and a failing value"
                );
            } else {
                assert!(text(false), "{vr} needs a case without a text form");
                if vr == "SQ" {
                    assert!(length(true), "SQ needs a length case");
                } else {
                    assert!(length(true) && length(false), "{vr} needs length cases");
                }
            }
        }
    }

    #[test]
    fn the_examples_of_requirements_4_1_and_8_4_give_their_results() {
        assert_eq!(outcome("DA", "20261203"), Ok(()));
        assert_eq!(outcome("DA", "20261340"), Err(MONTH_13.into()));
        assert!(
            outcome("DA", "20260230")
                .unwrap_err()
                .starts_with("not a real date: ")
        );
        assert_eq!(outcome("DS", "12.5"), Ok(()));
        assert_eq!(outcome("DS", "12,5"), Err(DECIMAL.into()));
        assert_eq!(outcome("DS", "abc"), Err(DECIMAL.into()));
        assert_eq!(outcome("UI", "1.2.840.10008.5.1.4.1"), Ok(()));
        assert!(
            outcome("UI", "1.2.840..5")
                .unwrap_err()
                .starts_with("malformed UID: ")
        );
        assert!(
            outcome("UI", "1.2..3")
                .unwrap_err()
                .starts_with("malformed UID: ")
        );
        assert_eq!(
            outcome("SH", "seventeen characters!"),
            Err("longer than 16 characters: it has 21".into())
        );
        assert_eq!(
            outcome("SH", "a value longer than sixteen"),
            Err("longer than 16 characters: it has 27".into())
        );
    }

    #[test]
    fn several_values_are_checked_one_by_one_and_the_failing_one_is_named() {
        let problems = check_text("DA", "20261203\\20261340").unwrap_err();
        assert_eq!(
            problems,
            [Problem {
                value: 2,
                values: 2,
                reason: Reason::NotARealDate(DatePart::Month(13))
            }]
        );
        assert_eq!(problems[0].to_string(), format!("value 2 of 2: {MONTH_13}"));
        assert_eq!(
            outcome("DS", "1\\x\\3\\y"),
            Err(format!("value 2 of 4: {DECIMAL}; value 4 of 4: {DECIMAL}"))
        );
        assert_eq!(outcome("DS", "0.5\\-1\\2E3"), Ok(()));
        assert_eq!(
            outcome("US", "1\\2\\65536"),
            Err("value 3 of 3: out of range for US (0 to 65535)".into())
        );
    }

    #[test]
    fn padding_is_neither_counted_nor_flagged() {
        assert_eq!(outcome("DS", "12.5 "), Ok(()));
        assert_eq!(outcome("CS", "ABC "), Ok(()));
        assert_eq!(outcome("UI", "1.2.3\0"), Ok(()));
        assert_eq!(outcome("DA", "20261203 "), Ok(()));
        assert_eq!(outcome("SH", "sixteen chars!!! "), Ok(()));
        assert_eq!(outcome("CS", "SIXTEEN_LETTERS_ "), Ok(()));
        assert_eq!(outcome("UI", "1.2.3\\4.5\0"), Ok(()));
        assert_eq!(outcome("UI", "1.2.3\0\0"), Ok(()));
    }

    #[test]
    fn a_backslash_splits_values_only_where_the_vr_has_several() {
        assert_eq!(outcome("LT", "a\\b"), Ok(()));
        assert_eq!(
            outcome("ST", &format!("{}\\{}", "x".repeat(600), "x".repeat(423))),
            Ok(())
        );
        assert_eq!(
            outcome("ST", &format!("{}\\{}", "x".repeat(600), "x".repeat(424))),
            Err("longer than 1024 characters: it has 1025".into()),
            "the backslash counts"
        );
        assert_eq!(outcome("SH", "a\\b"), Ok(()), "two values of SH");
    }

    #[test]
    fn empty_values_pass() {
        for vr in VRS {
            let rule = rule(vr).unwrap();
            if !matches!(rule.format, Format::Binary | Format::Sequence) {
                assert_eq!(check_text(vr, ""), Ok(()), "{vr}");
            }
        }
        assert_eq!(outcome("DA", "20261203\\"), Ok(()));
    }

    #[test]
    fn lengths_count_characters_or_bytes_as_the_table_says() {
        let japanese = "山".repeat(64);
        assert_eq!(outcome("LO", &japanese), Ok(()), "64 characters of LO");
        assert_eq!(outcome("SH", &"é".repeat(16)), Ok(()));
        assert_eq!(rule("UI").unwrap().length_unit, LengthUnit::Bytes);
        assert_eq!(rule("PN").unwrap().length_unit, LengthUnit::Characters);
    }

    #[test]
    fn binary_lengths_are_checked_against_their_unit() {
        assert_eq!(
            check_length("OW", 3).unwrap_err().to_string(),
            "length 3 is not a multiple of 2 bytes"
        );
        assert_eq!(check_length("OW", 4), Ok(()));
        assert!(check_length("OD", 12).is_err());
        assert_eq!(check_length("OB", 3), Ok(()));
        assert_eq!(check_length("SQ", 7), Ok(()));
        assert_eq!(
            check_length("SH", 7),
            Ok(()),
            "a text VR has no length rule here"
        );
        assert_eq!(
            check_length("OB", 1 << 32).unwrap_err().to_string(),
            "longer than 4294967294 bytes: it has 4294967296"
        );
    }

    #[test]
    fn an_unknown_vr_is_reported() {
        assert_eq!(outcome("XX", "1"), Err("unknown VR \"XX\"".into()));
        assert!(check_length("ox", 2).is_err());
        assert_eq!(rule("ds"), None);
    }

    #[test]
    fn tags_are_read_in_three_spellings() {
        assert_eq!(parse_tag("(300A,011E)"), Some(0x300A_011E));
        assert_eq!(parse_tag("300a,011e"), Some(0x300A_011E));
        assert_eq!(parse_tag("7FE00010"), Some(0x7FE0_0010));
        for bad in [
            "(300A011E)",
            "300A,011E)",
            "(300A,011E",
            "300A-011E",
            "300A011",
            "",
            "(,)",
        ] {
            assert_eq!(parse_tag(bad), None, "{bad}");
        }
    }

    #[test]
    fn schema_and_vr_agree_on_uids_and_code_strings() {
        for uid in [
            "1.2.840.10008.5.1.4.1.1.481.5",
            "0",
            "1.0.2",
            "1.2.840.010008",
            "1.2..3",
            "",
            ".1",
            "1.2.3\0",
            &"1.".repeat(32),
            &format!("{}1", "1.".repeat(31)),
        ] {
            assert_eq!(crate::schema::is_uid(uid), is_uid(uid), "{uid:?}");
            let valid = check_text("UI", uid).is_ok() && !uid.is_empty() && !uid.ends_with('\0');
            assert_eq!(is_uid(uid), valid, "{uid:?}");
        }
        for cs in ["RTPLAN", "OT_2", "", "rt", "SEVENTEEN_LETTERS"] {
            assert_eq!(
                crate::schema::is_code_string(cs),
                is_code_string(cs),
                "{cs:?}"
            );
        }
    }

    #[test]
    fn every_rule_cites_its_vr_in_table_6_2_1() {
        assert_eq!(rules().len(), 34);
        for rule in rules() {
            assert_eq!(rule.table, "6.2-1");
            assert_eq!(rule.source.part, "PS3.5");
            assert_eq!(rule.source.edition, crate::EDITION);
            assert!(rule.source.xml_id.starts_with("para_"), "{}", rule.vr);
        }
    }

    /// The one reason `value` of `vr` fails for.
    fn reason(vr: &str, value: &str) -> Reason {
        let problems = check_text(vr, value).unwrap_err();
        assert_eq!(problems.len(), 1, "{vr} {value:?}");
        problems[0].reason.clone()
    }

    // @unit: a UID's reason names each component with a leading zero, and
    // the rule, as the SOP Instance UID of the work item's CT file shows.
    #[test]
    fn a_uid_names_each_component_with_a_leading_zero() {
        let uid = "1.3.6.1.4.1.25111.0023.20160219.144712.00.1.00.0001";
        let reason = reason("UI", uid);
        assert_eq!(
            reason,
            Reason::MalformedUid(UidFaults {
                leading_zeros: vec!["0023".into(), "00".into(), "00".into(), "0001".into()],
                empty: Vec::new(),
                characters: Vec::new(),
            })
        );
        assert_eq!(
            reason.to_string(),
            "malformed UID: components 0023, 00, 00 and 0001 start with 0, \
             and a component may start with 0 only if it is the single digit 0"
        );
        assert_eq!(reason.section("UI"), "9.1");
        // 0 alone is a component.
        assert_eq!(outcome("UI", "1.0.2.0"), Ok(()));
        assert_eq!(outcome("UI", "0"), Ok(()));
    }

    // @unit: a UID's empty components and stray characters are named with
    // its leading zeros, each kind with its rule.
    #[test]
    fn a_uid_names_its_empty_components_and_stray_characters() {
        assert_eq!(
            reason("UI", ".1..2.").to_string(),
            "malformed UID: components 1, 3 and 5 are empty, and each component must have at \
             least one digit, with one dot between components and none at the start or end"
        );
        assert_eq!(
            reason("UI", "1.02.3a.x\t").to_string(),
            "malformed UID: component 02 starts with 0, and a component may start with 0 only \
             if it is the single digit 0; it holds the characters 'a', 'x' and U+0009, and a \
             UID holds only the digits 0 to 9 and dots"
        );
        assert_eq!(
            reason("UI", "1..01").to_string(),
            "malformed UID: component 01 starts with 0, and a component may start with 0 only \
             if it is the single digit 0; component 2 is empty, and each component must have \
             at least one digit, with one dot between components and none at the start or end"
        );
    }

    // @unit: a date not on the calendar names the part out of range.
    #[test]
    fn a_date_names_the_part_out_of_range() {
        assert_eq!(
            reason("DA", "20261340"),
            Reason::NotARealDate(DatePart::Month(13))
        );
        assert!(reason("DA", "20261340").to_string().contains("month 13"));
        assert_eq!(
            reason("DA", "20260431").to_string(),
            "not a real date: day 31 of April is out of range, as April has 30 days"
        );
        assert_eq!(
            reason("DA", "20230229"),
            Reason::NotARealDate(DatePart::Day {
                day: 29,
                month: 2,
                year: 2023
            })
        );
        assert!(
            reason("DA", "20230229")
                .to_string()
                .contains("day 29 of February 2023")
        );
        assert_eq!(outcome("DA", "20240229"), Ok(()));
        assert_eq!(
            reason("DA", "2026-12-03").to_string(),
            "not a date in the form YYYYMMDD"
        );
        // DT's date part too.
        assert_eq!(
            reason("DT", "202600"),
            Reason::NotARealDate(DatePart::Month(0))
        );
    }

    // @unit: a time not of the day names the part out of range, in TM and
    // in DT, and DT's offset names itself.
    #[test]
    fn a_time_and_an_offset_name_the_part_out_of_range() {
        assert_eq!(
            reason("TM", "2400"),
            Reason::NotARealTime(TimePart::Hour(24))
        );
        assert_eq!(
            reason("TM", "235961").to_string(),
            "not a real time: second 61 is out of range, as seconds run from 00 to 60"
        );
        assert_eq!(
            reason("DT", "202612031260"),
            Reason::NotARealTime(TimePart::Minute(60))
        );
        assert_eq!(
            reason("DT", "20261203+0160"),
            Reason::OffsetOutOfRange("+0160".into())
        );
        assert!(reason("TM", "14:25").to_string().contains("HHMMSS.FFFFFF"));
        assert!(
            reason("DT", "2026-12")
                .to_string()
                .contains("YYYYMMDDHHMMSS.FFFFFF&ZZXX")
        );
        assert!(
            reason("AS", "45Y")
                .to_string()
                .contains("nnnD, nnnW, nnnM or nnnY")
        );
    }

    // @unit: the reasons of DS and IS give the form or range, and a value of
    // several is named by its position.
    #[test]
    fn decimal_and_integer_strings_give_the_form_and_the_value() {
        let problems = check_text("DS", "1.5\\1,5\\2.5").unwrap_err();
        assert_eq!(problems[0].to_string(), format!("value 2 of 3: {DECIMAL}"));
        let problems = check_text("IS", "1\\x\\3").unwrap_err();
        assert_eq!(problems[0].to_string(), format!("value 2 of 3: {INTEGER}"));
        assert_eq!(
            check_text("IS", "1\\2147483648\\3").unwrap_err()[0].to_string(),
            "value 2 of 3: out of range for IS (-2147483648 to 2147483647)"
        );
    }

    // @unit: a value too long gives the length found and the maximum.
    #[test]
    fn too_long_gives_the_length_found() {
        assert_eq!(
            reason("LO", &"x".repeat(65)),
            Reason::TooLong {
                max: 64,
                unit: LengthUnit::Characters,
                found: 65
            }
        );
        assert_eq!(
            reason("UI", &format!("{}1", "1.".repeat(32))).to_string(),
            "longer than 64 bytes: it has 65"
        );
        assert_eq!(
            reason("PN", &"x".repeat(70)).to_string(),
            "a component group is longer than 64 characters: it has 70"
        );
    }

    // @unit: every other reason says what the VR expects.
    #[test]
    fn the_other_reasons_say_what_is_expected() {
        assert_eq!(
            reason("CS", "rt").to_string(),
            "contains the character 'r', which CS does not allow: \
             CS holds only upper-case letters, digits, spaces and underscores"
        );
        assert!(
            reason("AE", "  ")
                .to_string()
                .contains("a character other than a space")
        );
        assert_eq!(reason("PN", "A=B=C=D"), Reason::TooManyGroups { found: 4 });
        assert_eq!(
            reason("PN", "A^B^C^D^E^F"),
            Reason::TooManyComponents { found: 6 }
        );
        assert!(reason("AT", "x").to_string().contains("(gggg,eeee)"));
        assert!(reason("US", "x").to_string().contains("such as 42"));
        assert!(reason("FD", "x").to_string().contains("such as 12.5"));
    }

    // @unit: each reason gives the PS3.5 section of the rule it breaks.
    #[test]
    fn each_reason_gives_its_ps3_5_section() {
        assert_eq!(reason("UI", "1.02").section("UI"), "9.1");
        assert_eq!(reason("UI", &"1".repeat(65)).section("UI"), "9.1");
        assert_eq!(reason("PN", "A=B=C=D").section("PN"), "6.2.1");
        assert_eq!(reason("PN", "A^B^C^D^E^F").section("PN"), "6.2.1");
        assert_eq!(reason("PN", &"x".repeat(65)).section("PN"), "6.2.1");
        assert_eq!(reason("PN", "a\tb").section("PN"), "6.2");
        assert_eq!(reason("DA", "20261340").section("DA"), "6.2");
        assert_eq!(reason("DS", "x").section("DS"), "6.2");
    }
}
