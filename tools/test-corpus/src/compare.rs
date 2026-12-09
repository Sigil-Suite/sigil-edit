// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A session for Compare files (requirement 3.6).
//!
//! [`compare_session`] is the [`session`](crate::session) of
//! [`SessionSpec::SMALL`], byte for byte, plus [`COMPARE_COPY`]: a changed
//! copy of its RT Plan, [`COMPARE_PLAN`], that keeps its UIDs, as an old
//! export of the plan would. The copy differs from the plan in exactly four
//! places, each from fixed values:
//!
//! - beam 1's first control point has Gantry Angle (300A,011E)
//!   [`COMPARE_GANTRY_ANGLE`] in place of
//!   [`GANTRY_ANGLES`](crate::GANTRY_ANGLES)`[0]`;
//! - RT Plan Time (300A,0007) is removed;
//! - RT Plan Description (300A,0004) is added, holding
//!   [`COMPARE_PLAN_DESCRIPTION`];
//! - beam 2's Control Point Sequence (300A,0111) has a third control point,
//!   holding [`COMPARE_EXTRA_CONTROL_POINT`]. Number of Control Points
//!   (300A,0110) is left as it was, so that the item is the only
//!   difference in the beam.

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Element, Object, Value, encode};
use crate::objects::t;
use crate::session::{SessionSpec, session, session_objects};

/// The RT Plan of the session, as [`session`] names it.
pub const COMPARE_PLAN: &str = "rt/rtplan-01.dcm";

/// The changed copy of [`COMPARE_PLAN`].
pub const COMPARE_COPY: &str = "exports/old/rtplan-01.dcm";

/// The copy's Gantry Angle of beam 1's first control point.
pub const COMPARE_GANTRY_ANGLE: &str = "179";

/// The copy's RT Plan Description, which the plan does not have.
pub const COMPARE_PLAN_DESCRIPTION: &str = "Old export";

/// The elements of the copy's third control point of beam 2, each a tag,
/// VR and value: Control Point Index (300A,0112) and Cumulative Meterset
/// Weight (300A,0134).
pub const COMPARE_EXTRA_CONTROL_POINT: [(u32, &str, &str); 2] =
    [(0x300A_0112, "IS", "2"), (0x300A_0134, "DS", "1")];

/// (300A,0004) RT Plan Description.
const RT_PLAN_DESCRIPTION: u32 = 0x300A_0004;
/// (300A,0007) RT Plan Time.
const RT_PLAN_TIME: u32 = 0x300A_0007;
/// (300A,00B0) Beam Sequence.
const BEAM_SEQUENCE: u32 = 0x300A_00B0;
/// (300A,0111) Control Point Sequence.
const CONTROL_POINT_SEQUENCE: u32 = 0x300A_0111;
/// (300A,011E) Gantry Angle.
const GANTRY_ANGLE: u32 = 0x300A_011E;

/// The Compare session from `seed`: see the module documentation.
pub fn compare_session(seed: u64) -> Vec<CorpusFile> {
    let mut files = session(seed, &SessionSpec::SMALL);
    let plan = session_objects(seed, &SessionSpec::SMALL)
        .find(|(name, _)| name == COMPARE_PLAN)
        .map(|(_, object)| object)
        .expect("the session has an RT Plan");
    files.push(CorpusFile {
        name: COMPARE_COPY.to_owned(),
        bytes: encode(&changed_copy(plan), &EXPLICIT_LE),
    });
    files
}

/// `plan` with the four changes of the module documentation.
fn changed_copy(mut plan: Object) -> Object {
    plan.elements.retain(|e| e.tag != RT_PLAN_TIME);
    plan.elements
        .push(t(RT_PLAN_DESCRIPTION, "ST", COMPARE_PLAN_DESCRIPTION));
    let beams = plan
        .elements
        .iter_mut()
        .find(|e| e.tag == BEAM_SEQUENCE)
        .expect("the plan has beams");
    let Value::Sequence { items: beams, .. } = &mut beams.value else {
        panic!("the Beam Sequence is a sequence");
    };
    for (index, beam) in beams.iter_mut().enumerate() {
        let Some(Value::Sequence { items: points, .. }) = beam
            .elements
            .iter_mut()
            .find(|e| e.tag == CONTROL_POINT_SEQUENCE)
            .map(|e| &mut e.value)
        else {
            panic!("each beam has control points");
        };
        if index == 0 {
            let angle: &mut Element = points[0]
                .elements
                .iter_mut()
                .find(|e| e.tag == GANTRY_ANGLE)
                .expect("the first control point has a Gantry Angle");
            *angle = t(GANTRY_ANGLE, "DS", COMPARE_GANTRY_ANGLE);
        }
        if index == 1 {
            let mut extra = points[0].clone();
            extra.elements = COMPARE_EXTRA_CONTROL_POINT
                .iter()
                .map(|(tag, vr, value)| t(*tag, vr, value))
                .collect();
            points.push(extra);
        }
    }
    plan.sort_by_tag();
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEFAULT_SEED, GANTRY_ANGLES};
    use sigiledit_dicom::{DataSet, DicomFile, LoadMode, Value as DicomValue, parse_bytes};

    fn parsed(files: &[CorpusFile], name: &str) -> DicomFile {
        let file = files.iter().find(|f| f.name == name).unwrap();
        parse_bytes(&file.bytes, LoadMode::Full).unwrap()
    }

    fn text(data_set: &DataSet, tag: u32) -> Option<String> {
        match &data_set.get(tag)?.value {
            DicomValue::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).trim_end().to_owned()),
            _ => None,
        }
    }

    fn items(data_set: &DataSet, tag: u32) -> Vec<DataSet> {
        match data_set.get(tag).map(|e| &e.value) {
            Some(DicomValue::Sequence(sequence)) => sequence
                .items
                .iter()
                .map(|item| item.data_set.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn the_copy_differs_from_the_plan_in_four_places() {
        let files = compare_session(DEFAULT_SEED);
        let plan = parsed(&files, COMPARE_PLAN);
        let copy = parsed(&files, COMPARE_COPY);

        assert!(text(&plan.body, RT_PLAN_TIME).is_some());
        assert!(text(&copy.body, RT_PLAN_TIME).is_none());
        assert!(text(&plan.body, RT_PLAN_DESCRIPTION).is_none());
        assert_eq!(
            text(&copy.body, RT_PLAN_DESCRIPTION).as_deref(),
            Some(COMPARE_PLAN_DESCRIPTION)
        );

        let angle = |file: &DicomFile| {
            let beams = items(&file.body, BEAM_SEQUENCE);
            text(&items(&beams[0], CONTROL_POINT_SEQUENCE)[0], GANTRY_ANGLE)
        };
        assert_eq!(angle(&plan).as_deref(), Some(GANTRY_ANGLES[0]));
        assert_eq!(angle(&copy).as_deref(), Some(COMPARE_GANTRY_ANGLE));

        let points = |file: &DicomFile| {
            let beams = items(&file.body, BEAM_SEQUENCE);
            items(&beams[1], CONTROL_POINT_SEQUENCE)
        };
        assert_eq!(points(&plan).len(), 2);
        let copy_points = points(&copy);
        assert_eq!(copy_points.len(), 3);
        assert_eq!(text(&copy_points[2], 0x300A_0112).as_deref(), Some("2"));
        assert_eq!(text(&copy_points[2], 0x300A_0134).as_deref(), Some("1"));

        // Everything else is the same: the UIDs, and every other top-level
        // value.
        let others = |file: &DicomFile| -> Vec<(u32, Option<String>)> {
            file.body
                .elements
                .iter()
                .filter(|e| ![RT_PLAN_TIME, RT_PLAN_DESCRIPTION].contains(&e.tag))
                .map(|e| (e.tag, text(&file.body, e.tag)))
                .collect()
        };
        assert_eq!(others(&plan), others(&copy));
    }

    #[test]
    fn the_other_files_are_the_small_session() {
        let files = compare_session(DEFAULT_SEED);
        let small = session(DEFAULT_SEED, &SessionSpec::SMALL);
        assert_eq!(files.len(), small.len() + 1);
        assert_eq!(files[..small.len()], small[..]);
        assert_eq!(files.last().unwrap().name, COMPARE_COPY);
        assert_eq!(files, compare_session(DEFAULT_SEED));
    }
}
