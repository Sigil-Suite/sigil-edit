// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A session for Find in all files (requirement 3.7).
//!
//! [`find_session`] is the [`session`](crate::session) of
//! [`SessionSpec::SMALL`] with two changes:
//!
//! - The first RT Structure Set's Structure Set ROI Sequence (3006,0020)
//!   holds one ROI per name in [`FIND_ROI_NAMES`], for the match options:
//!   *Prostate* in three letter cases, *PTV* alone, in words and inside
//!   longer names.
//! - The RT Plan holds a private block in group 0029, reserved by
//!   [`FIND_CREATOR`], whose (0029,1001) holds [`FIND_PRIVATE_VALUE`], a
//!   value found nowhere else in the session.
//!
//! [`replace_session`] is the same small session with [`REPLACE_OLD`] in
//! several files, for find and replace (requirement 4.5): every planning CT
//! file (CT-Sim) has Study Description (0008,1030)
//! [`REPLACE_STUDY_DESCRIPTION`], and the RT Structure Set's ROI is named
//! [`REPLACE_OLD`].

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Object, Value, encode};
use crate::objects::{seq, t};
use crate::session::{SessionSpec, session_objects};

/// The ROI names of the first RT Structure Set, in order.
pub const FIND_ROI_NAMES: [&str; 9] = [
    "Prostate",
    "prostate_bed",
    "PROSTATE_LN",
    "PTV",
    "PTV_1",
    "PTV_12",
    "PTV_boost",
    "PTVeval",
    "CTV PTV",
];

/// The Private Creator of the RT Plan's private block.
pub const FIND_CREATOR: &str = "SIGIL FIND 1.0";

/// The value of the RT Plan's (0029,1001), found in no other element.
pub const FIND_PRIVATE_VALUE: &str = "SIGIL-FIND-PRIVATE-ONLY";

/// The text find and replace's scenario replaces (4.5).
pub const REPLACE_OLD: &str = "PTV_OLD";

/// The Study Description of every planning CT file of [`replace_session`].
pub const REPLACE_STUDY_DESCRIPTION: &str = "PTV_OLD review";

/// (0008,1030) Study Description.
const STUDY_DESCRIPTION: u32 = 0x0008_1030;
/// (3006,0026) ROI Name.
const ROI_NAME: u32 = 0x3006_0026;

/// (3006,0020) Structure Set ROI Sequence.
const STRUCTURE_SET_ROI_SEQUENCE: u32 = 0x3006_0020;
/// (3006,0024) Referenced Frame of Reference UID.
const REFERENCED_FRAME_OF_REFERENCE_UID: u32 = 0x3006_0024;

/// The Find session from `seed`: see the module documentation. The other
/// files are byte for byte those of [`session`](crate::session) with
/// [`SessionSpec::SMALL`].
pub fn find_session(seed: u64) -> Vec<CorpusFile> {
    let mut rois_done = false;
    session_objects(seed, &SessionSpec::SMALL)
        .map(|(name, mut object)| {
            if name.starts_with("rt/rtstruct-") && !rois_done {
                set_roi_names(&mut object);
                rois_done = true;
            }
            if name.starts_with("rt/rtplan-") {
                add_private_block(&mut object);
            }
            CorpusFile {
                name,
                bytes: encode(&object, &EXPLICIT_LE),
            }
        })
        .collect()
}

/// The replace session from `seed`: see the module documentation. The
/// other files are byte for byte those of [`session`](crate::session) with
/// [`SessionSpec::SMALL`].
pub fn replace_session(seed: u64) -> Vec<CorpusFile> {
    session_objects(seed, &SessionSpec::SMALL)
        .map(|(name, mut object)| {
            if name.starts_with("ct/") {
                object
                    .elements
                    .push(t(STUDY_DESCRIPTION, "LO", REPLACE_STUDY_DESCRIPTION));
                object.sort_by_tag();
            }
            if name.starts_with("rt/rtstruct-") {
                rename_rois(&mut object);
            }
            CorpusFile {
                name,
                bytes: encode(&object, &EXPLICIT_LE),
            }
        })
        .collect()
}

/// Names every ROI of the structure set [`REPLACE_OLD`].
fn rename_rois(object: &mut Object) {
    let Some(element) = object
        .elements
        .iter_mut()
        .find(|e| e.tag == STRUCTURE_SET_ROI_SEQUENCE)
    else {
        return;
    };
    if let Value::Sequence { items, .. } = &mut element.value {
        for item in items {
            for element in &mut item.elements {
                if element.tag == ROI_NAME {
                    *element = t(ROI_NAME, "LO", REPLACE_OLD);
                }
            }
        }
    }
}

/// Gives the structure set one Structure Set ROI item per name in
/// [`FIND_ROI_NAMES`], on its first ROI's frame of reference.
fn set_roi_names(object: &mut Object) {
    let Some(element) = object
        .elements
        .iter_mut()
        .find(|e| e.tag == STRUCTURE_SET_ROI_SEQUENCE)
    else {
        return;
    };
    let frame_of_reference = match &element.value {
        Value::Sequence { items, .. } => items
            .first()
            .and_then(|item| {
                item.elements
                    .iter()
                    .find(|e| e.tag == REFERENCED_FRAME_OF_REFERENCE_UID)
            })
            .and_then(|e| e.as_text())
            .unwrap_or_default()
            .to_owned(),
        _ => String::new(),
    };
    let items = FIND_ROI_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            vec![
                t(0x3006_0022, "IS", &(index + 1).to_string()),
                t(REFERENCED_FRAME_OF_REFERENCE_UID, "UI", &frame_of_reference),
                t(ROI_NAME, "LO", name),
                t(0x3006_0036, "CS", "MANUAL"),
            ]
        })
        .collect();
    *element = seq(STRUCTURE_SET_ROI_SEQUENCE, items);
}

/// Adds the [`FIND_CREATOR`] block holding [`FIND_PRIVATE_VALUE`].
fn add_private_block(object: &mut Object) {
    object.elements.extend([
        t(0x0029_0010, "LO", FIND_CREATOR),
        t(0x0029_1001, "LO", FIND_PRIVATE_VALUE),
    ]);
    object.sort_by_tag();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEFAULT_SEED, session};
    use sigiledit_dicom::{DataSet, LoadMode, Value as DicomValue, parse_bytes};

    fn parsed(files: &[CorpusFile], name: &str) -> sigiledit_dicom::DicomFile {
        let file = files.iter().find(|f| f.name == name).unwrap();
        parse_bytes(&file.bytes, LoadMode::Full).unwrap()
    }

    /// Every element of `data_set` at any depth, with its tag.
    fn every(data_set: &DataSet, out: &mut Vec<(u32, Vec<u8>)>) {
        for element in &data_set.elements {
            match &element.value {
                DicomValue::Sequence(sequence) => {
                    for item in &sequence.items {
                        every(&item.data_set, out);
                    }
                }
                DicomValue::Bytes(bytes) => out.push((element.tag, bytes.clone())),
                _ => {}
            }
        }
    }

    #[test]
    fn the_first_structure_set_holds_the_roi_names() {
        let files = find_session(DEFAULT_SEED);
        let rtstruct = parsed(&files, "rt/rtstruct-01.dcm");
        let DicomValue::Sequence(rois) =
            &rtstruct.body.get(STRUCTURE_SET_ROI_SEQUENCE).unwrap().value
        else {
            panic!("no ROI sequence");
        };
        let names: Vec<String> = rois
            .items
            .iter()
            .map(
                |item| match &item.data_set.get(0x3006_0026).unwrap().value {
                    DicomValue::Bytes(bytes) => {
                        String::from_utf8_lossy(bytes).trim_end().to_owned()
                    }
                    _ => String::new(),
                },
            )
            .collect();
        assert_eq!(names, FIND_ROI_NAMES);
    }

    #[test]
    fn the_private_value_is_only_in_the_private_element() {
        let files = find_session(DEFAULT_SEED);
        let mut holders = Vec::new();
        for file in &files {
            let parsed = parse_bytes(&file.bytes, LoadMode::Full).unwrap();
            let mut elements = Vec::new();
            every(&parsed.meta, &mut elements);
            every(&parsed.body, &mut elements);
            for (tag, bytes) in elements {
                if String::from_utf8_lossy(&bytes).contains(FIND_PRIVATE_VALUE) {
                    holders.push((file.name.clone(), tag));
                }
            }
        }
        assert_eq!(holders, [("rt/rtplan-01.dcm".to_owned(), 0x0029_1001)]);
        let plan = parsed(&files, "rt/rtplan-01.dcm");
        assert_eq!(
            plan.body
                .get(0x0029_1001)
                .unwrap()
                .private_creator
                .as_deref(),
            Some(FIND_CREATOR)
        );
    }

    #[test]
    fn the_replace_text_is_in_every_planning_ct_file_and_the_structure_set() {
        let files = replace_session(DEFAULT_SEED);
        let mut holders = Vec::new();
        for file in &files {
            let parsed = parse_bytes(&file.bytes, LoadMode::Full).unwrap();
            let mut elements = Vec::new();
            every(&parsed.body, &mut elements);
            for (tag, bytes) in elements {
                let text = String::from_utf8_lossy(&bytes).trim_end().to_owned();
                if text.contains(REPLACE_OLD) {
                    holders.push((file.name.clone(), tag, text));
                }
            }
        }
        let description = |name: &str| {
            (
                name.to_owned(),
                STUDY_DESCRIPTION,
                REPLACE_STUDY_DESCRIPTION.to_owned(),
            )
        };
        assert_eq!(
            holders,
            [
                description("ct/ct-001.dcm"),
                description("ct/ct-002.dcm"),
                description("ct/ct-003.dcm"),
                (
                    "rt/rtstruct-01.dcm".to_owned(),
                    ROI_NAME,
                    REPLACE_OLD.to_owned()
                ),
            ]
        );
        let small = session(DEFAULT_SEED, &SessionSpec::SMALL);
        for (ours, original) in files.iter().zip(&small) {
            assert_eq!(ours.name, original.name);
            let changed = ours.name.starts_with("ct/") || ours.name == "rt/rtstruct-01.dcm";
            assert_eq!(ours.bytes != original.bytes, changed, "{}", ours.name);
        }
        assert_eq!(files, replace_session(DEFAULT_SEED));
    }

    #[test]
    fn the_other_files_are_the_small_sessions() {
        let files = find_session(DEFAULT_SEED);
        let small = session(DEFAULT_SEED, &SessionSpec::SMALL);
        assert_eq!(files.len(), small.len());
        for (ours, original) in files.iter().zip(&small) {
            assert_eq!(ours.name, original.name);
            let changed = ours.name == "rt/rtstruct-01.dcm" || ours.name == "rt/rtplan-01.dcm";
            assert_eq!(ours.bytes != original.bytes, changed, "{}", ours.name);
        }
        assert_eq!(files, find_session(DEFAULT_SEED));
    }
}
