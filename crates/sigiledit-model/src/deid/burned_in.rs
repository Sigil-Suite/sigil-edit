// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Files that may show identifiers in their pixels (requirement 7.6).
//! SigilEdit never changes pixel data, so the De-identify dialog flags
//! them instead, and they are still written:
//!
//! - **Yes:** files whose Burned In Annotation (0028,0301) is `YES`.
//! - **May contain:** files of the SOP Classes that often carry burned-in
//!   text, Secondary Capture, Ultrasound and RT Image
//!   ([`MAY_CONTAIN_CLASSES`]), that are not already listed as yes.
//!
//! Neither list claims the other files are clean: the dialog's
//! no-guarantee statement ([`super::NO_GUARANTEE`]) covers them.

use sigiledit_dicom::DicomFile;

use crate::rt::plain;

/// (0028,0301) Burned In Annotation.
pub const BURNED_IN_ANNOTATION: u32 = 0x0028_0301;
/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;

/// The SOP Classes whose images often carry burned-in text: every
/// Secondary Capture class, every Ultrasound image class (the retired ones
/// included), and RT Image.
pub const MAY_CONTAIN_CLASSES: [&str; 10] = [
    // Secondary Capture Image Storage.
    "1.2.840.10008.5.1.4.1.1.7",
    // Multi-frame Single Bit, Grayscale Byte, Grayscale Word and True
    // Color Secondary Capture Image Storage.
    "1.2.840.10008.5.1.4.1.1.7.1",
    "1.2.840.10008.5.1.4.1.1.7.2",
    "1.2.840.10008.5.1.4.1.1.7.3",
    "1.2.840.10008.5.1.4.1.1.7.4",
    // Ultrasound Image Storage, and its retired version.
    "1.2.840.10008.5.1.4.1.1.6.1",
    "1.2.840.10008.5.1.4.1.1.6",
    // Ultrasound Multi-frame Image Storage, and its retired version.
    "1.2.840.10008.5.1.4.1.1.3.1",
    "1.2.840.10008.5.1.4.1.1.3",
    // RT Image Storage.
    "1.2.840.10008.5.1.4.1.1.481.1",
];

/// The files [`burned_in`] flags, as indexes into the files it was given,
/// in their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BurnedIn {
    /// Files whose Burned In Annotation (0028,0301) is `YES`.
    pub yes: Vec<usize>,
    /// Files of a SOP Class in [`MAY_CONTAIN_CLASSES`] that are not in
    /// `yes`.
    pub may_contain: Vec<usize>,
}

/// Whether `file`'s Burned In Annotation (0028,0301) is `YES`, ignoring
/// padding and case.
pub fn says_burned_in(file: &DicomFile) -> bool {
    plain(&file.body, BURNED_IN_ANNOTATION).is_some_and(|value| value.eq_ignore_ascii_case("YES"))
}

/// Whether `file` is of a SOP Class that often carries burned-in text
/// ([`MAY_CONTAIN_CLASSES`]).
pub fn may_contain_burned_in(file: &DicomFile) -> bool {
    plain(&file.body, SOP_CLASS_UID)
        .is_some_and(|class| MAY_CONTAIN_CLASSES.contains(&class.as_str()))
}

/// Flags `files`: see the [module documentation](self). A file in `yes` is
/// never also in `may_contain`.
pub fn burned_in<'a>(files: impl IntoIterator<Item = &'a DicomFile>) -> BurnedIn {
    let mut found = BurnedIn::default();
    for (index, file) in files.into_iter().enumerate() {
        if says_burned_in(file) {
            found.yes.push(index);
        } else if may_contain_burned_in(file) {
            found.may_contain.push(index);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::text;
    use sigiledit_dicom::{ElementPath, LoadMode, parse_bytes};

    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus.files.iter().find(|f| f.name == name).unwrap();
        parse_bytes(&file.bytes, LoadMode::Full).unwrap()
    }

    /// The corpus CT with Burned In Annotation set to `value`, or left
    /// absent for `None`.
    fn ct_with(value: Option<&[u8]>) -> DicomFile {
        let mut file = corpus_file("good/ct-1.dcm");
        if let Some(value) = value {
            let at = file
                .body
                .elements
                .iter()
                .position(|e| e.tag > BURNED_IN_ANNOTATION)
                .unwrap_or(file.body.elements.len());
            file.body
                .elements
                .insert(at, text(BURNED_IN_ANNOTATION, b"CS", value));
        }
        file
    }

    /// The corpus CT with its SOP Class UID set to `class`.
    fn of_class(class: &str) -> DicomFile {
        let mut file = corpus_file("good/ct-1.dcm");
        file.set_value(&ElementPath::top(SOP_CLASS_UID), class.as_bytes().to_vec())
            .unwrap();
        file
    }

    // @req-7.6 @unit: a file whose Burned In Annotation is YES is flagged;
    // NO and absent are not.
    #[test]
    fn yes_is_flagged_and_no_or_absent_is_not() {
        let files = [
            ct_with(Some(b"YES ")),
            ct_with(Some(b"NO")),
            ct_with(None),
            ct_with(Some(b"yes ")),
        ];
        let found = burned_in(&files);
        assert_eq!(found.yes, [0, 3]);
        assert!(
            found.may_contain.is_empty(),
            "a CT is not a may-contain class"
        );
        assert!(says_burned_in(&files[0]));
        assert!(!says_burned_in(&files[1]));
        assert!(!says_burned_in(&files[2]));
    }

    // @req-7.6 @unit: Secondary Capture, Ultrasound and RT Image files are
    // listed as may contain; a CT is not.
    #[test]
    fn secondary_capture_ultrasound_and_rt_image_may_contain() {
        let files = [
            of_class("1.2.840.10008.5.1.4.1.1.7"),
            of_class("1.2.840.10008.5.1.4.1.1.6.1"),
            of_class("1.2.840.10008.5.1.4.1.1.3.1"),
            of_class("1.2.840.10008.5.1.4.1.1.481.1"),
            of_class("1.2.840.10008.5.1.4.1.1.2"),
            of_class("1.2.840.10008.5.1.4.1.1.7.4"),
        ];
        let found = burned_in(&files);
        assert!(found.yes.is_empty());
        assert_eq!(found.may_contain, [0, 1, 2, 3, 5]);
    }

    // @req-7.6 @unit: a may-contain file whose Burned In Annotation is YES
    // is in yes only.
    #[test]
    fn a_yes_file_is_not_listed_twice() {
        let mut file = of_class("1.2.840.10008.5.1.4.1.1.481.1");
        let at = file
            .body
            .elements
            .iter()
            .position(|e| e.tag > BURNED_IN_ANNOTATION)
            .unwrap_or(file.body.elements.len());
        file.body
            .elements
            .insert(at, text(BURNED_IN_ANNOTATION, b"CS", b"YES "));
        let found = burned_in([&file, &of_class("1.2.840.10008.5.1.4.1.1.481.1")]);
        assert_eq!(found.yes, [0]);
        assert_eq!(found.may_contain, [1]);
    }
}
