// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Text for display: an element's first value decoded in its file's
//! Specific Character Set (0008,0005), without padding.
//!
//! This text is for showing only. A value that does not decode is shown as
//! lossy UTF-8 rather than not at all, and nothing here is ever written back
//! to a file.

use sigiledit_dicom::{DataSet, DicomFile, Value};
use sigiledit_standard::SpecificCharacterSet;

/// (0008,0005) Specific Character Set.
const SPECIFIC_CHARACTER_SET: u32 = 0x0008_0005;

/// The VRs whose values are not split at `\`.
const SINGLE_VALUE_VRS: [&str; 4] = ["LT", "ST", "UT", "UR"];

/// `text` without the leading and trailing padding of a text value: NUL
/// and space.
fn trim(text: &str) -> &str {
    text.trim_matches(|c| c == '\0' || c == ' ')
}

/// The character set of `file`'s body, from (0008,0005). An absent value,
/// or one with a term this app does not know, gives the default repertoire.
pub fn charset_of(file: &DicomFile) -> SpecificCharacterSet {
    let Some(Value::Bytes(bytes)) = file
        .body
        .get(SPECIFIC_CHARACTER_SET)
        .map(|element| &element.value)
    else {
        return SpecificCharacterSet::default();
    };
    // The terms are plain ASCII.
    SpecificCharacterSet::parse(trim(&String::from_utf8_lossy(bytes))).unwrap_or_default()
}

/// The first value of the element `tag` of `data_set`, decoded in
/// `charset` and without its padding. `None` when the element is absent or
/// is not a plain value (a sequence, or Pixel Data not loaded). Bytes that
/// do not decode are read as lossy UTF-8.
pub fn string(data_set: &DataSet, tag: u32, charset: &SpecificCharacterSet) -> Option<String> {
    let element = data_set.get(tag)?;
    let Value::Bytes(bytes) = &element.value else {
        return None;
    };
    let vr = element.vr.as_str().unwrap_or("UN");
    let text = charset
        .decode(vr, bytes)
        .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned());
    let first = if SINGLE_VALUE_VRS.contains(&vr) {
        text.as_str()
    } else {
        text.split('\\').next().unwrap_or_default()
    };
    Some(trim(first).to_owned())
}

/// The first value of the person name `tag`: its alphabetic group, before
/// the first `=`, with its `^` separators kept (*ANON^PATIENT_01*).
pub fn person_name(data_set: &DataSet, tag: u32, charset: &SpecificCharacterSet) -> Option<String> {
    let name = string(data_set, tag, charset)?;
    let alphabetic = name.split('=').next().unwrap_or_default();
    Some(trim(alphabetic).to_owned())
}

/// `n` with a comma between each group of three digits: `1,254`.
pub fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `cell` as a CSV cell a spreadsheet shows as text: one that starts with
/// `=`, `+`, `-`, `@`, a tab or a carriage return, which Excel and
/// LibreOffice would run as a formula, gets a `'` in front. Every CSV the
/// app exports that can hold a value from a file writes its cells through
/// this: the change log and the compliance report.
pub fn spreadsheet_safe(cell: &str) -> String {
    if cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{cell}")
    } else {
        cell.to_owned()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sigiledit_dicom::{Element, HeaderForm, Length, Vr};

    /// A top-level text element of `vr` holding `bytes`.
    pub(crate) fn element(tag: u32, vr: &[u8; 2], bytes: &[u8]) -> Element {
        Element {
            tag,
            vr: Vr(*vr),
            form: HeaderForm::Explicit16,
            length: Length::Defined(bytes.len() as u32),
            value: Value::Bytes(bytes.to_vec()),
            private_creator: None,
            offset: 0,
        }
    }

    fn data_set(elements: Vec<Element>) -> DataSet {
        DataSet { elements }
    }

    #[test]
    fn names_decode_in_the_files_character_set() {
        let latin1 = SpecificCharacterSet::parse("ISO_IR 100").unwrap();
        let set = data_set(vec![element(0x0010_0010, b"PN", b"M\xfcller^Jos\xe9 ")]);
        assert_eq!(
            person_name(&set, 0x0010_0010, &latin1).as_deref(),
            Some("Müller^José")
        );
        let utf8 = SpecificCharacterSet::parse("ISO_IR 192").unwrap();
        let set = data_set(vec![element(0x0010_0010, b"PN", "Müller^José".as_bytes())]);
        assert_eq!(
            person_name(&set, 0x0010_0010, &utf8).as_deref(),
            Some("Müller^José")
        );
    }

    #[test]
    fn bytes_that_do_not_decode_are_shown_lossily() {
        // 0xFC is not in the default repertoire.
        let set = data_set(vec![element(0x0010_0010, b"PN", b"M\xfcller")]);
        assert_eq!(
            string(&set, 0x0010_0010, &SpecificCharacterSet::default()).as_deref(),
            Some("M\u{FFFD}ller")
        );
    }

    #[test]
    fn the_charset_comes_from_the_file_and_an_unknown_one_is_the_default() {
        let corpus =
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
        let mut file =
            sigiledit_dicom::parse_bytes(&corpus[0].bytes, sigiledit_dicom::LoadMode::HeaderFirst)
                .unwrap();
        assert_eq!(charset_of(&file).name(), "ISO_IR 100");
        let index = file
            .body
            .elements
            .iter()
            .position(|e| e.tag == SPECIFIC_CHARACTER_SET)
            .unwrap();
        file.body.elements[index] = element(SPECIFIC_CHARACTER_SET, b"CS", b"ISO_IR 999");
        assert_eq!(charset_of(&file), SpecificCharacterSet::default());
        file.body.elements.remove(index);
        assert_eq!(charset_of(&file), SpecificCharacterSet::default());
    }

    #[test]
    fn padding_is_trimmed_and_the_first_value_taken() {
        let charset = SpecificCharacterSet::default();
        let set = data_set(vec![
            element(0x0020_000D, b"UI", b"1.2.3\0"),
            element(0x0008_0008, b"CS", b"ORIGINAL\\PRIMARY "),
            element(0x0008_103E, b"LO", b" CT-Sim  "),
            element(0x0008_4000, b"LT", b"a\\b "),
        ]);
        assert_eq!(
            string(&set, 0x0020_000D, &charset).as_deref(),
            Some("1.2.3")
        );
        assert_eq!(
            string(&set, 0x0008_0008, &charset).as_deref(),
            Some("ORIGINAL")
        );
        assert_eq!(
            string(&set, 0x0008_103E, &charset).as_deref(),
            Some("CT-Sim")
        );
        // Text VRs hold one value, backslashes and all.
        assert_eq!(string(&set, 0x0008_4000, &charset).as_deref(), Some("a\\b"));
        assert_eq!(string(&set, 0x0010_0020, &charset), None);
    }

    #[test]
    fn a_person_name_gives_its_alphabetic_group() {
        let charset = SpecificCharacterSet::default();
        let set = data_set(vec![element(
            0x0010_0010,
            b"PN",
            b"ANON^PATIENT_01=IDEO^GRAPHIC\\OTHER",
        )]);
        assert_eq!(
            person_name(&set, 0x0010_0010, &charset).as_deref(),
            Some("ANON^PATIENT_01")
        );
    }

    #[test]
    fn thousands_are_grouped_with_commas() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1_000), "1,000");
        assert_eq!(group_thousands(1_254), "1,254");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }
}
