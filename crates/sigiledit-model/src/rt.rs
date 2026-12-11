// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! RT objects read for the RT views (section 5): which kind of RT object a
//! file is, and what the views list of it. Nothing here changes a file.
//!
//! - [`kind`]: the [`RtKind`] of a file, by its SOP Class UID alone.
//! - [`structures`]: an RT Structure Set's structures (5.1), each matched
//!   across its three ROI sequences, with its contour and slice counts.
//! - [`plan`]: an RT Plan's scope (5.10), and its beams and control points
//!   with the values in force at each (5.2); or, for an RT Ion Plan or a
//!   brachytherapy plan, a summary.
//! - [`dose`]: an RT Dose's units, type, summation type, grid geometry and
//!   Dose Grid Scaling (5.3), and the plans it references, each found
//!   among the open files or missing.
//! - [`mu`]: an RT Plan's Fraction Groups and their Beam Metersets, and
//!   the rule MU scaling (5.5) scales them by.
//! - [`angle`]: the rules the gantry, collimator and couch angle edits
//!   (5.5, 5.9) change a beam's angles by.
//! - [`isocenter`]: a plan's Isocenter Positions, and the rule the
//!   isocenter shift (5.5, 5.8) moves them by, in the DICOM patient
//!   coordinate system.

pub mod angle;
pub mod dose;
pub mod isocenter;
pub mod mu;
pub mod plan;
pub mod structures;

use sigiledit_dicom::{DataSet, DicomFile, Element, Item, Value};
use sigiledit_standard::SpecificCharacterSet;

use crate::tags::{NodePath, Part};
use crate::text;

/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;

/// The kinds of RT object the RT views know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RtKind {
    /// RT Structure Set Storage.
    StructureSet,
    /// RT Plan Storage.
    Plan,
    /// RT Ion Plan Storage.
    IonPlan,
    /// RT Dose Storage.
    Dose,
    /// Spatial Registration or Deformable Spatial Registration Storage.
    Registration,
}

/// The SOP Class UIDs of each kind.
const KINDS: [(&str, RtKind); 6] = [
    ("1.2.840.10008.5.1.4.1.1.481.3", RtKind::StructureSet),
    ("1.2.840.10008.5.1.4.1.1.481.5", RtKind::Plan),
    ("1.2.840.10008.5.1.4.1.1.481.8", RtKind::IonPlan),
    ("1.2.840.10008.5.1.4.1.1.481.2", RtKind::Dose),
    ("1.2.840.10008.5.1.4.1.1.66.1", RtKind::Registration),
    ("1.2.840.10008.5.1.4.1.1.66.3", RtKind::Registration),
];

/// The kind of RT object `file` is, by its SOP Class UID (0008,0016), its
/// padding ignored. `None` for any other class, or none. Modality and the
/// file's name are never looked at.
pub fn kind(file: &DicomFile) -> Option<RtKind> {
    let uid = text::string(&file.body, SOP_CLASS_UID, &SpecificCharacterSet::default())?;
    KINDS
        .iter()
        .find(|(class, _)| *class == uid)
        .map(|(_, kind)| *kind)
}

/// The items of the first top-level sequence `tag` of `file`'s body, each
/// with its path. None when there is no such sequence.
pub(crate) fn top_items(file: &DicomFile, tag: u32) -> Vec<(NodePath, &Item)> {
    let Some((index, element)) = file
        .body
        .elements
        .iter()
        .enumerate()
        .find(|(_, element)| element.tag == tag)
    else {
        return Vec::new();
    };
    let sequence = NodePath::top(Part::Body, index, tag);
    sequence_items(element)
        .iter()
        .enumerate()
        .filter_map(|(i, item)| Some((sequence.item_at(i)?, item)))
        .collect()
}

/// The items of `element`; none when it is not a sequence.
pub(crate) fn sequence_items(element: &Element) -> &[Item] {
    match &element.value {
        Value::Sequence(sequence) => &sequence.items,
        _ => &[],
    }
}

/// Whether two numbers that identify something, such as ROI or beam
/// numbers, are one: equal as whole numbers once trimmed, or, where either
/// is not one, equal as text. An empty number is no number, and equals
/// none.
pub(crate) fn same_number(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() {
        return false;
    }
    match (a.parse::<i64>(), b.parse::<i64>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The first value of `tag` in `data_set`, without padding, read as ASCII:
/// a number or a UID.
pub(crate) fn plain(data_set: &DataSet, tag: u32) -> Option<String> {
    text::string(data_set, tag, &SpecificCharacterSet::default())
}

/// The first value of `tag` in `data_set`, decoded in `charset`; `None`
/// when absent or empty.
pub(crate) fn text_value(
    data_set: &DataSet,
    tag: u32,
    charset: &SpecificCharacterSet,
) -> Option<String> {
    text::string(data_set, tag, charset).filter(|value| !value.is_empty())
}

/// Every value of the element `tag` of `data_set`, each without padding.
/// `None` when it is absent or is not a plain value.
pub(crate) fn values(data_set: &DataSet, tag: u32) -> Option<Vec<String>> {
    let Value::Bytes(bytes) = &data_set.get(tag)?.value else {
        return None;
    };
    Some(
        String::from_utf8_lossy(bytes)
            .split('\\')
            .map(|value| value.trim_matches(|c| c == '\0' || c == ' ').to_owned())
            .collect(),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tags::path::tests::{file, text};
    use sigiledit_dicom::Element;

    /// A file whose body is `elements`.
    pub(crate) fn file_of(elements: Vec<Element>) -> DicomFile {
        let mut file = file();
        file.body.elements = elements;
        file
    }

    fn class(uid: &[u8], modality: &[u8]) -> DicomFile {
        file_of(vec![
            text(SOP_CLASS_UID, b"UI", uid),
            text(0x0008_0060, b"CS", modality),
        ])
    }

    #[test]
    fn each_sop_class_maps_to_its_kind() {
        for (uid, kind) in KINDS {
            let mut bytes = uid.as_bytes().to_vec();
            if bytes.len() % 2 == 1 {
                bytes.push(0);
            }
            assert_eq!(super::kind(&class(&bytes, b"RT")), Some(kind), "{uid}");
        }
    }

    #[test]
    fn only_the_sop_class_decides() {
        // A CT class with Modality RTSTRUCT is not a structure set.
        assert_eq!(
            kind(&class(b"1.2.840.10008.5.1.4.1.1.2\0", b"RTSTRUCT")),
            None
        );
        // An RTSTRUCT class with Modality CT is.
        assert_eq!(
            kind(&class(b"1.2.840.10008.5.1.4.1.1.481.3\0", b"CT")),
            Some(RtKind::StructureSet)
        );
        // No SOP Class UID.
        assert_eq!(
            kind(&file_of(vec![text(0x0008_0060, b"CS", b"RTSTRUCT")])),
            None
        );
        // Padded with NUL or a space, it still matches.
        assert_eq!(
            kind(&class(b"1.2.840.10008.5.1.4.1.1.481.5\0", b"RTPLAN")),
            Some(RtKind::Plan)
        );
        assert_eq!(
            kind(&class(b"1.2.840.10008.5.1.4.1.1.481.5 ", b"RTPLAN")),
            Some(RtKind::Plan)
        );
    }
}
