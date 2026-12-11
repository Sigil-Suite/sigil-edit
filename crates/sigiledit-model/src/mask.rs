// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which values an agent gets masked (requirement 12.3): the identifying
//! attributes of PS3.15 Annex E, from the one bundled list, Table E.1-1
//! ([`sigiledit_standard::deid`]), with no second list of our own.
//!
//! - An attribute is **identifying** when the table has a row for it
//!   ([`crate::deid::row_for`]: its own, its repeating group's, or for a
//!   private tag the row of private attributes), unless the dictionary
//!   gives it the VR `UI`. UIDs stay visible, as 12.3 says, so an agent can
//!   follow references; so does every RT and technical value the table does
//!   not list (gantry angles, MU, geometry).
//! - An element is **masked** when it, or any sequence it sits in, is
//!   identifying, unless it is a standard (even-group) UID. So the codes and
//!   text inside such a sequence (Admitting Diagnoses Code Sequence, Content
//!   Sequence) are masked, and the UIDs inside one (Referenced Image
//!   Sequence, Source Image Sequence) stay visible. A private element is
//!   always masked, whatever its VR.
//!
//! The table lists no RT or geometry attribute an RT edit needs, so no
//! attribute it lists is kept visible on purpose: the unit tests check that
//! Gantry Angle, Beam Meterset, Isocenter Position, Image Position
//! (Patient) and Pixel Spacing have no row.

use sigiledit_standard::tag::is_private;

use crate::deid::row_for;

/// Whether the dictionary gives `tag` the VR `UI`.
fn is_uid(tag: u32) -> bool {
    !is_private(tag)
        && sigiledit_standard::element(tag)
            .is_some_and(|element| element.vr.iter().any(|vr| vr == "UI"))
}

/// Whether the attribute `tag` is identifying: see the module
/// documentation.
pub fn is_identifying(tag: u32) -> bool {
    if is_private(tag) {
        return true;
    }
    row_for(tag).is_some() && !is_uid(tag)
}

/// Whether the element at `path`, the tags from the top level down to it,
/// is masked: see the module documentation. An empty path names no
/// element, and is not masked.
pub fn is_masked(path: &[u32]) -> bool {
    let Some(&tag) = path.last() else {
        return false;
    };
    if is_uid(tag) {
        return false;
    }
    path.iter().any(|&tag| is_identifying(tag))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_standard::TagPattern;

    const PATIENT_NAME: u32 = 0x0010_0010;
    const PATIENT_ID: u32 = 0x0010_0020;
    const BIRTH_DATE: u32 = 0x0010_0030;
    const STUDY_DESCRIPTION: u32 = 0x0008_1030;
    const ROI_NAME: u32 = 0x3006_0026;
    const GANTRY_ANGLE: u32 = 0x300A_011E;
    const BEAM_METERSET: u32 = 0x300A_0086;
    const ISOCENTER: u32 = 0x300A_012C;
    const IMAGE_POSITION: u32 = 0x0020_0032;
    const IMAGE_ORIENTATION: u32 = 0x0020_0037;
    const PIXEL_SPACING: u32 = 0x0028_0030;
    const SLICE_THICKNESS: u32 = 0x0018_0050;
    const SOP_INSTANCE_UID: u32 = 0x0008_0018;
    const STUDY_UID: u32 = 0x0020_000D;
    const FRAME_OF_REFERENCE_UID: u32 = 0x0020_0052;
    const REFERENCED_SOP_INSTANCE_UID: u32 = 0x0008_1155;
    const REFERENCED_IMAGE_SEQUENCE: u32 = 0x0008_1140;
    const OTHER_PATIENT_IDS: u32 = 0x0010_1002;
    const CODE_VALUE: u32 = 0x0008_0100;
    const BEAM_SEQUENCE: u32 = 0x300A_00B0;
    const CONTROL_POINTS: u32 = 0x300A_0111;

    // @req-12.3 @unit: Patient Name, Patient ID, Patient Birth Date, Study
    // Description, a structure's ROI Name and private tags are masked, at
    // the top level and nested.
    #[test]
    fn annex_e_attributes_are_masked() {
        for tag in [
            PATIENT_NAME,
            PATIENT_ID,
            BIRTH_DATE,
            STUDY_DESCRIPTION,
            ROI_NAME,
            0x0009_1001,
            0x0011_0010,
        ] {
            assert!(is_identifying(tag), "{tag:08X}");
            assert!(is_masked(&[tag]), "{tag:08X}");
        }
        // Nested: Patient ID inside Other Patient IDs Sequence, and any
        // value inside an identifying sequence, though not itself listed.
        assert!(is_masked(&[OTHER_PATIENT_IDS, PATIENT_ID]));
        assert!(is_masked(&[0x0008_1084, CODE_VALUE]));
        assert!(!is_masked(&[CODE_VALUE]));
        // An Annex E attribute deep in an RT sequence.
        assert!(is_masked(&[BEAM_SEQUENCE, 0x300A_00C3]));
        // Anything inside a private sequence.
        assert!(is_masked(&[0x0009_1010, GANTRY_ANGLE]));
    }

    // @req-12.3 @unit: gantry angle, MU, isocenter, image position and
    // orientation, pixel spacing, slice thickness and UIDs stay visible,
    // also inside a sequence the table lists.
    #[test]
    fn rt_technical_values_and_uids_stay_visible() {
        for tag in [
            GANTRY_ANGLE,
            BEAM_METERSET,
            ISOCENTER,
            IMAGE_POSITION,
            IMAGE_ORIENTATION,
            PIXEL_SPACING,
            SLICE_THICKNESS,
        ] {
            assert!(row_for(tag).is_none(), "{tag:08X} has a Table E.1-1 row");
            assert!(!is_identifying(tag), "{tag:08X}");
            assert!(!is_masked(&[tag]), "{tag:08X}");
        }
        assert!(!is_masked(&[BEAM_SEQUENCE, CONTROL_POINTS, GANTRY_ANGLE]));
        for uid in [SOP_INSTANCE_UID, STUDY_UID, FRAME_OF_REFERENCE_UID] {
            assert!(row_for(uid).is_some(), "{uid:08X} is in Table E.1-1");
            assert!(!is_identifying(uid));
            assert!(!is_masked(&[uid]));
        }
        assert!(is_identifying(REFERENCED_IMAGE_SEQUENCE));
        assert!(!is_masked(&[
            REFERENCED_IMAGE_SEQUENCE,
            REFERENCED_SOP_INSTANCE_UID
        ]));
        assert!(is_masked(&[REFERENCED_IMAGE_SEQUENCE, 0x0008_1160]));
        assert!(!is_masked(&[]));
    }

    // @req-12.3 @unit: every exact-tag row of Table E.1-1 whose attribute
    // is not a UID is masked; every UID row stays visible.
    #[test]
    fn every_non_uid_row_of_the_table_is_masked() {
        let mut checked = 0;
        for row in sigiledit_standard::deid() {
            let Some(pattern) = TagPattern::parse(&row.tag) else {
                continue;
            };
            if !pattern.is_exact() {
                continue;
            }
            let tag = pattern.value;
            assert_eq!(is_masked(&[tag]), !is_uid(tag), "{} {}", row.tag, row.name);
            checked += 1;
        }
        assert!(checked > 500, "the table is read: {checked} rows");
    }
}
