// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The patient tree (requirements 2.2, 2.4 and 2.7): the open files grouped
//! Patient → Study → Series → Instance.
//!
//! - Patients are grouped by Patient ID plus Issuer of Patient ID
//!   ([`PatientKey`]). Files with neither go under one
//!   [`PatientKey::NoPatientId`] group, which is not a patient.
//! - Studies are grouped by Study Instance UID within their patient, and
//!   series by Series Instance UID within their study. A file without one of
//!   these UIDs is grouped with the others that lack it.
//! - Every open file is one instance, even when it shares its SOP Instance
//!   UID with another: [`duplicate_sop_uids`] marks such files, and nothing
//!   is merged, hidden or changed.
//!
//! Order: patients by name, then ID, then issuer, the *(no Patient ID)*
//! group last; studies by Study Date, then UID, those without a date last;
//! series by Series Number, then UID; instances by Instance Number, then
//! file name, then load order.
//!
//! [`labels`] gives the text of each row, and [`rows`] the rows on screen,
//! with which series are open and what is selected.

pub mod labels;
pub mod rows;

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use sigiledit_dicom::DicomFile;
use sigiledit_standard::SpecificCharacterSet;

use crate::text::{charset_of, person_name, string};
use crate::workspace::{FileId, Location, OpenFile, Workspace, display_path};

use labels::DotKind;

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0008,0020) Study Date.
const STUDY_DATE: u32 = 0x0008_0020;
/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;
/// (0008,1030) Study Description.
const STUDY_DESCRIPTION: u32 = 0x0008_1030;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;
/// (0010,0010) Patient's Name.
const PATIENTS_NAME: u32 = 0x0010_0010;
/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (0010,0021) Issuer of Patient ID.
const ISSUER_OF_PATIENT_ID: u32 = 0x0010_0021;
/// (0020,000D) Study Instance UID.
const STUDY_INSTANCE_UID: u32 = 0x0020_000D;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;
/// (0020,0010) Study ID.
const STUDY_ID: u32 = 0x0020_0010;
/// (0020,0011) Series Number.
const SERIES_NUMBER: u32 = 0x0020_0011;
/// (0020,0013) Instance Number.
const INSTANCE_NUMBER: u32 = 0x0020_0013;

/// Which patient a file belongs to (requirement 2.4): its Patient ID plus
/// its Issuer of Patient ID, each without padding, an absent issuer being
/// the same as an empty one.
///
/// [`PatientKey::NoPatientId`] is a group, not a patient: the files in it
/// have no Patient ID and no issuer, and may belong to different patients.
/// Actions that work on one patient (Merge patients, Split patient, Move
/// files to patient, and the cross-patient warning on paste) must never
/// offer it as one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PatientKey {
    /// A patient. The ID may be empty when the issuer is not.
    Patient {
        /// Patient ID (0010,0020).
        id: String,
        /// Issuer of Patient ID (0010,0021); empty when absent.
        issuer: String,
    },
    /// Files with neither a Patient ID nor an issuer.
    NoPatientId,
}

impl PatientKey {
    /// The key of `file`, read in `charset`.
    pub fn of(file: &DicomFile, charset: &SpecificCharacterSet) -> Self {
        let id = string(&file.body, PATIENT_ID, charset).unwrap_or_default();
        let issuer = string(&file.body, ISSUER_OF_PATIENT_ID, charset).unwrap_or_default();
        PatientKey::from_parts(id, issuer)
    }

    /// The key of a Patient ID and an issuer, each already without padding.
    pub fn from_parts(id: String, issuer: String) -> Self {
        if id.is_empty() && issuer.is_empty() {
            PatientKey::NoPatientId
        } else {
            PatientKey::Patient { id, issuer }
        }
    }

    /// Whether this is a patient, rather than the *(no Patient ID)* group.
    pub fn is_patient(&self) -> bool {
        matches!(self, PatientKey::Patient { .. })
    }
}

/// One series, by where it is in the tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeriesKey {
    /// Its patient.
    pub patient: PatientKey,
    /// Its study's Study Instance UID; empty when absent.
    pub study_uid: String,
    /// Its Series Instance UID; empty when absent.
    pub series_uid: String,
}

/// One open file in the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceNode {
    /// The file.
    pub id: FileId,
    /// Its file name, the row's label.
    pub file_name: String,
    /// Its Instance Number, when it has a whole number.
    pub instance_number: Option<i64>,
}

/// One series and its instances, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesNode {
    /// Where the series is.
    pub key: SeriesKey,
    /// Its Modality, as written.
    pub modality: String,
    /// The row's label, such as *CT-Sim · 180 instances*.
    pub label: String,
    /// Its name, the label without the detail, such as *CT-Sim*.
    pub name: String,
    /// The modality code at the right, such as *RP*.
    pub code: String,
    /// The colour of its dot.
    pub dot: DotKind,
    /// Its instances, in order.
    pub instances: Vec<InstanceNode>,
}

/// One study and its series, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudyNode {
    /// Its Study Instance UID; empty when absent.
    pub uid: String,
    /// The row's label, such as *Planning · 2026-10-14*.
    pub label: String,
    /// Its name, the label without the date, such as *Planning*.
    pub name: String,
    /// Its series, in order.
    pub series: Vec<SeriesNode>,
}

/// One patient, or the *(no Patient ID)* group, and its studies, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatientNode {
    /// Who it is.
    pub key: PatientKey,
    /// The row's label: the patient's name, or *(no Patient ID)*.
    pub label: String,
    /// The text at the right: the Patient ID and issuer; empty for the
    /// group.
    pub right: String,
    /// Its studies, in order.
    pub studies: Vec<StudyNode>,
}

/// The open files, grouped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatientTree {
    /// The patients, in order, the *(no Patient ID)* group last.
    pub patients: Vec<PatientNode>,
}

impl PatientTree {
    /// Every series in the tree, in order.
    pub fn series(&self) -> impl Iterator<Item = &SeriesNode> {
        self.patients
            .iter()
            .flat_map(|patient| &patient.studies)
            .flat_map(|study| &study.series)
    }

    /// The series with `key`.
    pub fn find_series(&self, key: &SeriesKey) -> Option<&SeriesNode> {
        self.series().find(|series| &series.key == key)
    }
}

/// The key of the series `file` belongs to in the tree: its patient, Study
/// Instance UID and Series Instance UID, read as [`build`] reads them, each
/// empty when absent.
pub fn series_key(file: &DicomFile) -> SeriesKey {
    let charset = charset_of(file);
    let get = |tag| string(&file.body, tag, &charset).unwrap_or_default();
    SeriesKey {
        patient: PatientKey::of(file, &charset),
        study_uid: get(STUDY_INSTANCE_UID),
        series_uid: get(SERIES_INSTANCE_UID),
    }
}

/// What the tree needs of one file, read once.
struct Facts<'a> {
    open: &'a OpenFile,
    charset: SpecificCharacterSet,
    file_name: String,
    patient: PatientKey,
    patient_name: Option<String>,
    study_uid: String,
    study_date: Option<String>,
    study_description: Option<String>,
    study_id: Option<String>,
    series_uid: String,
    series_number: Option<i64>,
    series_description: Option<String>,
    modality: String,
    instance_number: Option<i64>,
}

/// A whole number from an IS value.
fn integer(text: Option<String>) -> Option<i64> {
    text?.trim().parse().ok()
}

/// A text value, `None` when absent or empty.
fn non_empty(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.is_empty())
}

impl<'a> Facts<'a> {
    fn read(open: &'a OpenFile) -> Self {
        let charset = charset_of(&open.file);
        let body = &open.file.body;
        let get = |tag| string(body, tag, &charset);
        Facts {
            open,
            file_name: open.location.file_name(),
            patient: PatientKey::of(&open.file, &charset),
            patient_name: non_empty(person_name(body, PATIENTS_NAME, &charset)),
            study_uid: get(STUDY_INSTANCE_UID).unwrap_or_default(),
            study_date: non_empty(get(STUDY_DATE)),
            study_description: non_empty(get(STUDY_DESCRIPTION)),
            study_id: non_empty(get(STUDY_ID)),
            series_uid: get(SERIES_INSTANCE_UID).unwrap_or_default(),
            series_number: integer(get(SERIES_NUMBER)),
            series_description: non_empty(get(SERIES_DESCRIPTION)),
            modality: get(MODALITY).unwrap_or_default(),
            instance_number: integer(get(INSTANCE_NUMBER)),
            charset,
        }
    }
}

/// `None` sorts after every value.
fn none_last<T: Ord>(value: &Option<T>) -> (bool, Option<&T>) {
    (value.is_none(), value.as_ref())
}

/// Groups the open files of `workspace` into the tree, by the rules in the
/// module documentation.
pub fn build(workspace: &Workspace) -> PatientTree {
    // Patient → study → series → files, each level in first-seen order
    // until sorted.
    type Series<'a> = BTreeMap<String, Vec<Facts<'a>>>;
    type Studies<'a> = BTreeMap<String, Series<'a>>;
    let mut patients: BTreeMap<PatientKey, Studies> = BTreeMap::new();
    for open in workspace.files() {
        let facts = Facts::read(open);
        patients
            .entry(facts.patient.clone())
            .or_default()
            .entry(facts.study_uid.clone())
            .or_default()
            .entry(facts.series_uid.clone())
            .or_default()
            .push(facts);
    }

    let mut nodes: Vec<(Option<String>, PatientNode)> = patients
        .into_iter()
        .map(|(key, studies)| {
            // The name of the patient's first file in load order.
            let name = studies
                .values()
                .flat_map(|series| series.values())
                .flatten()
                .min_by_key(|facts| facts.open.id)
                .and_then(|facts| facts.patient_name.clone());
            let mut studies: Vec<(Option<String>, StudyNode)> = studies
                .into_iter()
                .map(|(uid, series)| study_node(&key, uid, series))
                .collect();
            studies.sort_by(|(a_date, a), (b_date, b)| {
                none_last(a_date)
                    .cmp(&none_last(b_date))
                    .then_with(|| a.uid.cmp(&b.uid))
            });
            let node = PatientNode {
                label: match key {
                    PatientKey::Patient { .. } => labels::patient_label(name.as_deref()),
                    PatientKey::NoPatientId => labels::NO_PATIENT_ID_LABEL.to_owned(),
                },
                right: match &key {
                    PatientKey::Patient { id, issuer } => labels::patient_right(id, issuer),
                    PatientKey::NoPatientId => String::new(),
                },
                key,
                studies: studies.into_iter().map(|(_, study)| study).collect(),
            };
            (name, node)
        })
        .collect();
    nodes.sort_by(|(a_name, a), (b_name, b)| {
        (!a.key.is_patient())
            .cmp(&!b.key.is_patient())
            .then_with(|| a_name.cmp(b_name))
            .then_with(|| a.key.cmp(&b.key))
    });
    PatientTree {
        patients: nodes.into_iter().map(|(_, node)| node).collect(),
    }
}

/// One study's node, with its Study Date for sorting.
fn study_node(
    patient: &PatientKey,
    uid: String,
    series: BTreeMap<String, Vec<Facts>>,
) -> (Option<String>, StudyNode) {
    let first = series
        .values()
        .flatten()
        .min_by_key(|facts| facts.open.id)
        .expect("a study has a file");
    let date = first.study_date.clone();
    let label = labels::study_label(
        first.study_description.as_deref(),
        first.study_id.as_deref(),
        date.as_deref(),
    );
    let name = labels::study_name(
        first.study_description.as_deref(),
        first.study_id.as_deref(),
    );
    let mut nodes: Vec<(Option<i64>, SeriesNode)> = series
        .into_iter()
        .map(|(series_uid, files)| {
            let key = SeriesKey {
                patient: patient.clone(),
                study_uid: uid.clone(),
                series_uid,
            };
            series_node(key, files)
        })
        .collect();
    nodes.sort_by(|(a_number, a), (b_number, b)| {
        none_last(a_number)
            .cmp(&none_last(b_number))
            .then_with(|| a.key.series_uid.cmp(&b.key.series_uid))
    });
    let node = StudyNode {
        uid,
        label,
        name,
        series: nodes.into_iter().map(|(_, node)| node).collect(),
    };
    (date, node)
}

/// One series' node, with its Series Number for sorting.
fn series_node(key: SeriesKey, mut files: Vec<Facts>) -> (Option<i64>, SeriesNode) {
    files.sort_by(|a, b| {
        none_last(&a.instance_number)
            .cmp(&none_last(&b.instance_number))
            .then_with(|| a.file_name.cmp(&b.file_name))
            .then_with(|| a.open.id.cmp(&b.open.id))
    });
    let first = &files[0];
    let detail = labels::series_detail(
        &first.modality,
        files.len(),
        &first.open.file.body,
        &first.charset,
    );
    let node = SeriesNode {
        label: labels::series_label(
            first.series_description.as_deref(),
            &first.modality,
            detail.as_deref(),
        ),
        name: labels::series_name(first.series_description.as_deref(), &first.modality),
        code: labels::modality_code(&first.modality),
        dot: labels::dot_kind(&first.modality),
        modality: first.modality.clone(),
        key,
        instances: files
            .iter()
            .map(|facts| InstanceNode {
                id: facts.open.id,
                file_name: facts.file_name.clone(),
                instance_number: facts.instance_number,
            })
            .collect(),
    };
    (first.series_number, node)
}

/// A file that shares its SOP Instance UID with another open file
/// (requirement 2.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Duplicate {
    /// For every file after the first loaded, the folder it is in, written
    /// from the deepest folder it shares with the first: *exports/old*, or
    /// *copy.zip › rt* for a zip entry. `None` for the first.
    pub location: Option<String>,
}

/// The files of `workspace` that share their SOP Instance UID with another,
/// across all patients. Files without one are never duplicates. Nothing is
/// merged, dropped or changed: this only marks them.
pub fn duplicate_sop_uids(workspace: &Workspace) -> HashMap<FileId, Duplicate> {
    let mut by_uid: HashMap<String, Vec<&OpenFile>> = HashMap::new();
    for open in workspace.files() {
        let charset = charset_of(&open.file);
        let Some(uid) = non_empty(string(&open.file.body, SOP_INSTANCE_UID, &charset)) else {
            continue;
        };
        by_uid.entry(uid).or_default().push(open);
    }
    let mut duplicates = HashMap::new();
    for files in by_uid.into_values().filter(|files| files.len() > 1) {
        // Files are in load order, as the workspace holds them.
        let first = files[0];
        duplicates.insert(first.id, Duplicate { location: None });
        for other in &files[1..] {
            let location = duplicate_location(&other.location, &first.location);
            duplicates.insert(
                other.id,
                Duplicate {
                    location: Some(location),
                },
            );
        }
    }
    duplicates
}

/// The folder a file is in: its parent on disk, or its archive's.
fn folder(location: &Location) -> &Path {
    let path = match location {
        Location::Disk(path) => path,
        Location::ZipEntry { archive, .. } => archive,
    };
    path.parent().unwrap_or(path)
}

/// The deepest folder `a` and `b` are both in.
fn common_folder(a: &Path, b: &Path) -> PathBuf {
    a.components()
        .zip(b.components())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a)
        .collect::<Vec<Component>>()
        .into_iter()
        .collect()
}

/// Where `location` is, written from the deepest folder it shares with
/// `first`, without its file name. When that leaves nothing, the name of
/// the folder it is in.
pub fn duplicate_location(location: &Location, first: &Location) -> String {
    let root = common_folder(folder(location), folder(first));
    let own_folder = folder(location);
    let relative = match own_folder.strip_prefix(&root) {
        Ok(rest) => display_path(rest),
        Err(_) => display_path(own_folder),
    };
    match location {
        Location::Disk(_) if relative.is_empty() => own_folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| display_path(own_folder)),
        Location::Disk(_) => relative,
        Location::ZipEntry { archive, entry } => {
            let archive = match archive.strip_prefix(&root) {
                Ok(rest) => display_path(rest),
                Err(_) => display_path(archive),
            };
            match entry.trim_end_matches('/').rsplit_once('/') {
                Some((entry_folder, _)) if !entry_folder.is_empty() => {
                    format!("{archive} › {entry_folder}")
                }
                _ => archive,
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::open::{LoadBatch, Loaded};
    use sigiledit_dicom::{LoadMode, parse_bytes};
    use test_corpus::{
        CorpusFile, ISSUER_A, ISSUER_B, NO_PATIENT_ID, PatientIdentity, SAME_ISSUER,
        SECOND_PATIENT, SessionSpec,
    };

    /// The SMALL session for `patient`, from `seed`.
    pub(crate) fn files_of(seed: u64, patient: &PatientIdentity) -> Vec<CorpusFile> {
        test_corpus::patient_session(seed, &SessionSpec::SMALL, patient)
    }

    /// A workspace holding `files`, each at `/<folder>/<its name>`.
    pub(crate) fn workspace_of(sets: &[(&str, &[CorpusFile])]) -> Workspace {
        let mut workspace = Workspace::new();
        for (folder, files) in sets {
            let loaded = files
                .iter()
                .map(|file| Loaded {
                    location: Location::Disk(PathBuf::from(format!("/{folder}/{}", file.name))),
                    file: parse_bytes(&file.bytes, LoadMode::HeaderFirst).unwrap(),
                    bytes: None,
                    stamp: None,
                })
                .collect();
            workspace.add(LoadBatch {
                loaded,
                skipped: Vec::new(),
                root: PathBuf::from("/"),
                dicomdirs: Vec::new(),
            });
        }
        workspace
    }

    fn one(name: &str, files: &[CorpusFile]) -> CorpusFile {
        files.iter().find(|f| f.name == name).unwrap().clone()
    }

    fn keys(tree: &PatientTree) -> Vec<PatientKey> {
        tree.patients.iter().map(|p| p.key.clone()).collect()
    }

    fn patient(id: &str, issuer: &str) -> PatientKey {
        PatientKey::Patient {
            id: id.to_owned(),
            issuer: issuer.to_owned(),
        }
    }

    #[test]
    fn two_files_with_one_patient_id_and_different_issuers_are_two_patients() {
        let a = [one("ct/ct-001.dcm", &files_of(1, &ISSUER_A))];
        let b = [one("ct/ct-001.dcm", &files_of(2, &ISSUER_B))];
        let tree = build(&workspace_of(&[("a", &a), ("b", &b)]));
        assert_eq!(
            keys(&tree),
            [patient("12345", "HOSP_A"), patient("12345", "HOSP_B")]
        );
        assert_eq!(tree.patients[0].right, "12345 · HOSP_A");
        assert_eq!(rows::counts(&tree, &Workspace::new()).patients, 2);
    }

    #[test]
    fn the_same_id_and_issuer_or_no_issuer_is_one_patient() {
        let a = [one("ct/ct-001.dcm", &files_of(1, &ISSUER_A))];
        let same = [one("ct/ct-001.dcm", &files_of(2, &SAME_ISSUER))];
        let tree = build(&workspace_of(&[("a", &a), ("b", &same)]));
        assert_eq!(keys(&tree), [patient("12345", "HOSP_A")]);
        // Two seeds, two studies, under the one patient.
        assert_eq!(tree.patients[0].studies.len(), 2);

        let first = [one("ct/ct-001.dcm", &files_of(3, &SECOND_PATIENT))];
        let second = [one("ct/ct-002.dcm", &files_of(4, &SECOND_PATIENT))];
        let tree = build(&workspace_of(&[("a", &first), ("b", &second)]));
        assert_eq!(keys(&tree), [patient("SYN-CORPUS-0002", "")]);
        assert_eq!(tree.patients[0].right, "SYN-CORPUS-0002");
    }

    #[test]
    fn files_with_no_patient_id_or_issuer_go_under_one_group_that_is_not_a_patient() {
        let a = [one("ct/ct-001.dcm", &files_of(1, &NO_PATIENT_ID))];
        let b = [one("rt/rtplan-01.dcm", &files_of(2, &NO_PATIENT_ID))];
        let named = [one("ct/ct-001.dcm", &files_of(3, &SECOND_PATIENT))];
        let workspace = workspace_of(&[("a", &a), ("b", &b), ("c", &named)]);
        let tree = build(&workspace);
        assert_eq!(
            keys(&tree),
            [patient("SYN-CORPUS-0002", ""), PatientKey::NoPatientId]
        );
        let group = &tree.patients[1];
        assert!(!group.key.is_patient());
        assert_eq!(group.label, "(no Patient ID)");
        assert_eq!(group.right, "");
        assert_eq!(group.studies.len(), 2);
        let counts = rows::counts(&tree, &workspace);
        assert_eq!(counts.patients, 1);
        assert_eq!(counts.studies, 3);
        assert_eq!(counts.instances, 3);
    }

    #[test]
    fn padding_and_an_absent_issuer_do_not_split_a_patient() {
        assert_eq!(
            PatientKey::from_parts("12345".into(), String::new()),
            patient("12345", "")
        );
        assert_eq!(
            PatientKey::from_parts(String::new(), String::new()),
            PatientKey::NoPatientId
        );
    }

    #[test]
    fn an_empty_patient_id_with_an_issuer_is_a_patient() {
        let empty_id = PatientIdentity {
            name: "SYNTHETIC^ISSUER_ONLY",
            id: Some(""),
            issuer: Some("HOSP_A"),
        };
        let files = [one("ct/ct-001.dcm", &files_of(1, &empty_id))];
        let tree = build(&workspace_of(&[("a", &files)]));
        assert_eq!(keys(&tree), [patient("", "HOSP_A")]);
        assert!(tree.patients[0].key.is_patient());
    }

    #[test]
    fn studies_and_series_are_grouped_within_their_patient() {
        // The same session, and so the same study and series UIDs, under
        // two patients.
        let a = files_of(5, &ISSUER_A);
        let b = files_of(5, &ISSUER_B);
        let tree = build(&workspace_of(&[("a", &a), ("b", &b)]));
        assert_eq!(tree.patients.len(), 2);
        for patient in &tree.patients {
            assert_eq!(patient.studies.len(), 1);
            let study = &patient.studies[0];
            assert_eq!(study.series.len(), 6);
            let instances: usize = study.series.iter().map(|s| s.instances.len()).sum();
            assert_eq!(instances, SessionSpec::SMALL.file_count());
            for series in &study.series {
                assert_eq!(series.key.patient, patient.key);
            }
        }
        assert_eq!(
            tree.patients[0].studies[0].uid,
            tree.patients[1].studies[0].uid
        );
    }

    #[test]
    fn rows_are_in_order() {
        let session = files_of(6, &SECOND_PATIENT);
        // Loaded backwards, so load order is not the tree's order.
        let mut reversed = session.clone();
        reversed.reverse();
        let first = [one("ct/ct-001.dcm", &files_of(7, &ISSUER_B))];
        let tree = build(&workspace_of(&[("z", &reversed), ("y", &first)]));
        // By name: SYNTHETIC^HOSPITAL_B before SYNTHETIC^SECOND.
        assert_eq!(tree.patients[0].label, "SYNTHETIC^HOSPITAL_B");
        assert_eq!(tree.patients[1].label, "SYNTHETIC^SECOND");
        let study = &tree.patients[1].studies[0];
        // By Series Number: CT 1, CBCTs 10 and 11, RT 100, 200 and 300.
        let codes: Vec<&str> = study.series.iter().map(|s| s.code.as_str()).collect();
        assert_eq!(codes, ["CT", "CT", "CT", "RS", "RP", "RD"]);
        let names: Vec<&str> = study.series[0]
            .instances
            .iter()
            .map(|i| i.file_name.as_str())
            .collect();
        assert_eq!(names, ["ct-001.dcm", "ct-002.dcm", "ct-003.dcm"]);
        assert_eq!(study.series[1].label, "CBCT Fx1 · 2 instances");
    }

    #[test]
    fn studies_without_a_date_come_last() {
        let dated = [one("ct/ct-001.dcm", &files_of(10, &SECOND_PATIENT))];
        let undated = [one("ct/ct-001.dcm", &files_of(11, &SECOND_PATIENT))];
        // The undated study loads first.
        let mut workspace = workspace_of(&[("u", &undated), ("d", &dated)]);
        let mut files: Vec<_> = workspace.files().to_vec();
        files[0].file.body.elements.retain(|e| e.tag != STUDY_DATE);
        workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: files
                .into_iter()
                .map(|f| Loaded {
                    location: f.location,
                    file: f.file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: PathBuf::from("/"),
            dicomdirs: Vec::new(),
        });
        let tree = build(&workspace);
        let labels: Vec<&str> = tree.patients[0]
            .studies
            .iter()
            .map(|s| s.label.as_str())
            .collect();
        assert_eq!(labels, ["SYN1 · 2026-01-01", "SYN1"]);
    }

    #[test]
    fn files_sharing_a_sop_instance_uid_are_both_marked() {
        let session = files_of(8, &SECOND_PATIENT);
        let plan = one("rt/rtplan-01.dcm", &session);
        let copy = test_corpus::copy_at(&plan, "exports/old");
        let workspace = workspace_of(&[("p", &session), ("p", &[copy])]);
        assert_eq!(workspace.files().len(), session.len() + 1);
        let duplicates = duplicate_sop_uids(&workspace);
        assert_eq!(duplicates.len(), 2);
        let original = workspace
            .files()
            .iter()
            .find(|f| f.location == Location::Disk("/p/rt/rtplan-01.dcm".into()))
            .unwrap();
        let later = workspace.files().last().unwrap();
        assert_eq!(duplicates[&original.id], Duplicate { location: None });
        assert_eq!(
            duplicates[&later.id].location.as_deref(),
            Some("exports/old")
        );
        // Both stay instances of one series.
        let tree = build(&workspace);
        let series = tree
            .series()
            .find(|s| s.instances.iter().any(|i| i.id == later.id))
            .unwrap();
        assert_eq!(series.instances.len(), 2);
    }

    #[test]
    fn a_duplicates_location_is_written_from_the_folder_it_shares() {
        let disk = |path: &str| Location::Disk(PathBuf::from(path));
        let first = disk("/p/rt/a.dcm");
        assert_eq!(
            duplicate_location(&disk("/p/exports/old/a.dcm"), &first),
            "exports/old"
        );
        let entry = Location::ZipEntry {
            archive: PathBuf::from("/p/copy.zip"),
            entry: "rt/a.dcm".to_owned(),
        };
        assert_eq!(duplicate_location(&entry, &first), "copy.zip › rt");
        let flat = Location::ZipEntry {
            archive: PathBuf::from("/p/copy.zip"),
            entry: "a.dcm".to_owned(),
        };
        assert_eq!(duplicate_location(&flat, &first), "copy.zip");
        // A file in a folder above the first: that folder's name.
        assert_eq!(duplicate_location(&disk("/p/a.dcm"), &first), "p");
    }

    #[test]
    fn series_key_is_the_key_the_tree_gives_each_file() {
        let first = files_of(9, &SECOND_PATIENT);
        let second = files_of(9, &NO_PATIENT_ID);
        let workspace = workspace_of(&[("a", &first), ("b", &second)]);
        let tree = build(&workspace);
        let mut checked = 0;
        for series in tree.series() {
            for instance in &series.instances {
                let open = workspace.get(instance.id).unwrap();
                assert_eq!(series_key(&open.file), series.key, "{}", instance.file_name);
                checked += 1;
            }
        }
        assert_eq!(checked, workspace.files().len());
    }

    #[test]
    fn files_without_a_sop_instance_uid_are_never_duplicates() {
        let session = files_of(9, &SECOND_PATIENT);
        let mut workspace = workspace_of(&[("a", &session[..2])]);
        let mut parsed: Vec<_> = workspace.files().iter().map(|f| f.file.clone()).collect();
        for file in &mut parsed {
            file.body.elements.retain(|e| e.tag != SOP_INSTANCE_UID);
        }
        workspace.add(LoadBatch {
            loaded: parsed
                .into_iter()
                .enumerate()
                .map(|(index, file)| Loaded {
                    location: Location::Disk(PathBuf::from(format!("/b/{index}.dcm"))),
                    file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: PathBuf::from("/b"),
            dicomdirs: Vec::new(),
        });
        // Two files without the UID, which match each other, and two with
        // their own UIDs.
        assert!(duplicate_sop_uids(&workspace).is_empty());
    }
}
