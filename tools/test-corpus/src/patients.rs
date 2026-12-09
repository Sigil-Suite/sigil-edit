// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sessions of other patients, for grouping files by patient (requirements
//! 2.2, 2.4 and 2.7).
//!
//! [`patient_session`] builds a [`session`](crate::session) whose files
//! carry another [`PatientIdentity`]: a second patient, two patients with
//! one Patient ID and different issuers, or files with no Patient ID.
//! [`copy_at`] puts a file's bytes under another folder: an "edited copy"
//! that shares the original's SOP Instance UID.

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Element, encode};
use crate::objects::{PATIENT_ID, PATIENT_NAME};
use crate::session::{SessionSpec, session_objects};

/// (0010,0010) Patient's Name.
const PATIENTS_NAME: u32 = 0x0010_0010;
/// (0010,0020) Patient ID.
const PATIENT_ID_TAG: u32 = 0x0010_0020;
/// (0010,0021) Issuer of Patient ID.
const ISSUER_OF_PATIENT_ID: u32 = 0x0010_0021;

/// Who a session's files belong to: (0010,0010) Patient's Name, (0010,0020)
/// Patient ID and (0010,0021) Issuer of Patient ID. `None` leaves the
/// element out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatientIdentity {
    /// Patient's Name.
    pub name: &'static str,
    /// Patient ID, or `None` for no (0010,0020).
    pub id: Option<&'static str>,
    /// Issuer of Patient ID, or `None` for no (0010,0021).
    pub issuer: Option<&'static str>,
}

/// The corpus's own patient, as [`session`](crate::session) gives it: no
/// issuer.
pub const CORPUS_PATIENT: PatientIdentity = PatientIdentity {
    name: PATIENT_NAME,
    id: Some(PATIENT_ID),
    issuer: None,
};

/// A second synthetic patient, with no issuer.
pub const SECOND_PATIENT: PatientIdentity = PatientIdentity {
    name: "SYNTHETIC^SECOND",
    id: Some("SYN-CORPUS-0002"),
    issuer: None,
};

/// Patient ID `12345` from issuer `HOSP_A`.
pub const ISSUER_A: PatientIdentity = PatientIdentity {
    name: "SYNTHETIC^HOSPITAL_A",
    id: Some("12345"),
    issuer: Some("HOSP_A"),
};

/// Patient ID `12345` from issuer `HOSP_B`: the same ID as [`ISSUER_A`],
/// another patient.
pub const ISSUER_B: PatientIdentity = PatientIdentity {
    name: "SYNTHETIC^HOSPITAL_B",
    id: Some("12345"),
    issuer: Some("HOSP_B"),
};

/// Patient ID `12345` from issuer `HOSP_A` again: the same patient as
/// [`ISSUER_A`].
pub const SAME_ISSUER: PatientIdentity = PatientIdentity {
    name: "SYNTHETIC^HOSPITAL_A",
    id: Some("12345"),
    issuer: Some("HOSP_A"),
};

/// No Patient ID and no Issuer of Patient ID.
pub const NO_PATIENT_ID: PatientIdentity = PatientIdentity {
    name: "SYNTHETIC^NO_ID",
    id: None,
    issuer: None,
};

/// Sets `tag` to `value` in `elements`, or removes it for `None`.
fn set(elements: &mut Vec<Element>, tag: u32, vr: &'static str, value: Option<&str>) {
    elements.retain(|element| element.tag != tag);
    if let Some(value) = value {
        elements.push(Element::text(tag, vr, value));
    }
}

/// The session of [`session`](crate::session) for `seed` and `spec`, its
/// files carrying `patient` in place of the corpus patient. Give each
/// patient its own seed, so their UIDs differ. With [`CORPUS_PATIENT`] the
/// files are byte for byte those of [`session`](crate::session).
pub fn patient_session(
    seed: u64,
    spec: &SessionSpec,
    patient: &PatientIdentity,
) -> Vec<CorpusFile> {
    session_objects(seed, spec)
        .map(|(name, mut object)| {
            set(
                &mut object.elements,
                PATIENTS_NAME,
                "PN",
                Some(patient.name),
            );
            set(&mut object.elements, PATIENT_ID_TAG, "LO", patient.id);
            set(
                &mut object.elements,
                ISSUER_OF_PATIENT_ID,
                "LO",
                patient.issuer,
            );
            object.sort_by_tag();
            CorpusFile {
                name,
                bytes: encode(&object, &EXPLICIT_LE),
            }
        })
        .collect()
}

/// `file`'s bytes under `<folder>/<its file name>`: a copy that shares the
/// original's SOP Instance UID, as an edited copy saved elsewhere does.
pub fn copy_at(file: &CorpusFile, folder: &str) -> CorpusFile {
    let file_name = file.name.rsplit('/').next().unwrap_or(&file.name);
    let folder = folder.trim_end_matches('/');
    CorpusFile {
        name: format!("{folder}/{file_name}"),
        bytes: file.bytes.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEFAULT_SEED, session};
    use sigiledit_dicom::{LoadMode, Value, parse_bytes};

    fn text(file: &CorpusFile, tag: u32) -> Option<String> {
        let parsed = parse_bytes(&file.bytes, LoadMode::HeaderFirst).unwrap();
        match &parsed.body.get(tag)?.value {
            Value::Bytes(bytes) => Some(
                String::from_utf8_lossy(bytes)
                    .trim_matches(|c| c == '\0' || c == ' ')
                    .to_owned(),
            ),
            _ => None,
        }
    }

    #[test]
    fn the_corpus_patient_gives_the_session_byte_for_byte() {
        assert_eq!(
            patient_session(DEFAULT_SEED, &SessionSpec::SMALL, &CORPUS_PATIENT),
            session(DEFAULT_SEED, &SessionSpec::SMALL)
        );
    }

    #[test]
    fn files_carry_the_patient_given() {
        let files = patient_session(7, &SessionSpec::SMALL, &ISSUER_B);
        assert_eq!(files.len(), SessionSpec::SMALL.file_count());
        for file in &files {
            assert_eq!(text(file, PATIENTS_NAME).as_deref(), Some(ISSUER_B.name));
            assert_eq!(text(file, PATIENT_ID_TAG).as_deref(), Some("12345"));
            assert_eq!(text(file, ISSUER_OF_PATIENT_ID).as_deref(), Some("HOSP_B"));
        }
        let second = patient_session(8, &SessionSpec::SMALL, &SECOND_PATIENT);
        assert_eq!(
            text(&second[0], PATIENT_ID_TAG).as_deref(),
            Some("SYN-CORPUS-0002")
        );
        assert_eq!(text(&second[0], ISSUER_OF_PATIENT_ID), None);
    }

    #[test]
    fn no_patient_id_files_have_neither_id_nor_issuer() {
        for file in patient_session(9, &SessionSpec::SMALL, &NO_PATIENT_ID) {
            let parsed = parse_bytes(&file.bytes, LoadMode::HeaderFirst).unwrap();
            assert!(parsed.body.get(PATIENT_ID_TAG).is_none(), "{}", file.name);
            assert!(parsed.body.get(ISSUER_OF_PATIENT_ID).is_none());
            assert!(parsed.body.get(PATIENTS_NAME).is_some());
        }
    }

    #[test]
    fn a_copy_keeps_the_bytes_under_another_folder() {
        let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
        let plan = files.iter().find(|f| f.name == "rt/rtplan-01.dcm").unwrap();
        let copy = copy_at(plan, "exports/old/");
        assert_eq!(copy.name, "exports/old/rtplan-01.dcm");
        assert_eq!(copy.bytes, plan.bytes);
    }
}
