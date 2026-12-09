// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The text of the patient tree's rows, as the Workspace page draws them.
//!
//! | Row | Label | At the right |
//! | --- | --- | --- |
//! | Patient | Patient's Name, or *(no name)* | Patient ID, then ` · ` and the issuer when there is one |
//! | *(no Patient ID)* group | *(no Patient ID)* | The *Several patients?* warning |
//! | Study | Study Description, else Study ID, else *Study*, then ` · YYYY-MM-DD` | — |
//! | Series | Series Description, else Modality, else *Series*, then ` · ` and its detail | The modality code: *RS*, *RP*, *RD*, or the modality |
//! | Instance | The file name | *n of N* |
//!
//! A series' detail is its structure count for RTSTRUCT (*14 structures*),
//! its RT Plan Label for RTPLAN, its Dose Summation Type for RTDOSE (*Plan
//! dose*), and its instance count for every other modality (*180
//! instances*). RT details come from the series' first instance.

use sigiledit_dicom::{DataSet, Value};
use sigiledit_standard::SpecificCharacterSet;

use crate::text::{group_thousands, string};

/// (3006,0020) Structure Set ROI Sequence.
const STRUCTURE_SET_ROI_SEQUENCE: u32 = 0x3006_0020;
/// (300A,0002) RT Plan Label.
const RT_PLAN_LABEL: u32 = 0x300A_0002;
/// (3004,000A) Dose Summation Type.
const DOSE_SUMMATION_TYPE: u32 = 0x3004_000A;

/// The label of the group of files with no Patient ID and no issuer.
pub const NO_PATIENT_ID_LABEL: &str = "(no Patient ID)";
/// The warning pill on the *(no Patient ID)* group.
pub const NO_PATIENT_ID_WARNING: &str = "Several patients?";
/// The warning's tooltip and accessible description.
pub const NO_PATIENT_ID_TOOLTIP: &str =
    "Files with no Patient ID. They may belong to different patients.";
/// The warning pill on each file that shares its SOP Instance UID.
pub const SAME_UID: &str = "Same UID";
/// The *Same UID* pill's accessible description.
pub const SAME_UID_TOOLTIP: &str = "Another open file has the same SOP Instance UID.";

/// What a series with a pending edit adds to its accessible label.
pub const PENDING: &str = "pending";

/// The colour of a series' dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DotKind {
    /// An image series: `muted2`.
    Image,
    /// An RT or REG series: `accent`.
    Rt,
    /// A series with a pending edit: `warn`.
    Pending,
}

/// The dot of a series of `modality`: RT objects and registrations are
/// [`DotKind::Rt`], everything else, RT Image included, [`DotKind::Image`].
pub fn dot_kind(modality: &str) -> DotKind {
    if (modality.starts_with("RT") && modality != "RTIMAGE") || modality == "REG" {
        DotKind::Rt
    } else {
        DotKind::Image
    }
}

/// `count` and the noun: *1 instance*, *1,251 instances*.
pub fn count_text(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", group_thousands(count))
    }
}

/// What a series's compliance pill says it counts, as its tooltip ends.
pub const COMPLIANCE_ISSUE: &str = "compliance issue";

/// The tooltip of a series's compliance pill: *3 compliance issues*, *1
/// compliance issue*.
pub fn compliance_issues_text(count: usize) -> String {
    count_text(count, COMPLIANCE_ISSUE, "compliance issues")
}

/// A patient row's label: the name, or *(no name)*.
pub fn patient_label(name: Option<&str>) -> String {
    match name {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => "(no name)".to_owned(),
    }
}

/// A patient row's right-hand text: the Patient ID, then ` · ` and the
/// issuer when there is one. Two patients with one ID from two issuers can
/// be told apart.
pub fn patient_right(id: &str, issuer: &str) -> String {
    match (id.is_empty(), issuer.is_empty()) {
        (_, true) => id.to_owned(),
        (true, false) => issuer.to_owned(),
        (false, false) => format!("{id} · {issuer}"),
    }
}

/// A DA value as `YYYY-MM-DD`, when it is eight digits.
pub fn date_text(date: &str) -> Option<String> {
    let date = date.trim();
    if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
        Some(format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]))
    } else {
        None
    }
}

/// A study's name: its description, else its Study ID, else *Study*.
pub fn study_name(description: Option<&str>, study_id: Option<&str>) -> String {
    [description, study_id]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .unwrap_or("Study")
        .to_owned()
}

/// A study row's label: its description, else its Study ID, else *Study*,
/// then ` · ` and its date when it has a full one.
pub fn study_label(
    description: Option<&str>,
    study_id: Option<&str>,
    date: Option<&str>,
) -> String {
    let name = study_name(description, study_id);
    match date.and_then(date_text) {
        Some(date) => format!("{name} · {date}"),
        None => name,
    }
}

/// The modality code at the right of a series row: *RS*, *RP* and *RD* for
/// RT Structure Sets, Plans and Doses, any other modality as it is.
pub fn modality_code(modality: &str) -> String {
    match modality {
        "RTSTRUCT" => "RS",
        "RTPLAN" => "RP",
        "RTDOSE" => "RD",
        other => other,
    }
    .to_owned()
}

/// `text` in sentence case: its first letter upper case, the rest lower.
fn sentence_case(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A series' detail, after its label: see the module documentation.
/// `count` is the series' instance count, and `first` its first instance's
/// body.
pub fn series_detail(
    modality: &str,
    count: usize,
    first: &DataSet,
    charset: &SpecificCharacterSet,
) -> Option<String> {
    match modality {
        "RTSTRUCT" => {
            let structures = match first.get(STRUCTURE_SET_ROI_SEQUENCE).map(|e| &e.value) {
                Some(Value::Sequence(sequence)) => sequence.items.len(),
                _ => 0,
            };
            Some(count_text(structures, "structure", "structures"))
        }
        "RTPLAN" => string(first, RT_PLAN_LABEL, charset).filter(|label| !label.is_empty()),
        "RTDOSE" => string(first, DOSE_SUMMATION_TYPE, charset)
            .filter(|kind| !kind.is_empty())
            .map(|kind| format!("{} dose", sentence_case(&kind))),
        _ => Some(count_text(count, "instance", "instances")),
    }
}

/// A series' name: its description, else its modality, else *Series*.
pub fn series_name(description: Option<&str>, modality: &str) -> String {
    description
        .filter(|text| !text.is_empty())
        .or(Some(modality).filter(|text| !text.is_empty()))
        .unwrap_or("Series")
        .to_owned()
}

/// A series row's label: its description, else its modality, else
/// *Series*, then ` · ` and its detail when it has one.
pub fn series_label(description: Option<&str>, modality: &str, detail: Option<&str>) -> String {
    let name = series_name(description, modality);
    match detail {
        Some(detail) => format!("{name} · {detail}"),
        None => name,
    }
}

/// An instance's place in its series: *1 of 1*.
pub fn instance_position(index: usize, total: usize) -> String {
    format!(
        "{} of {}",
        group_thousands(index + 1),
        group_thousands(total)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{PatientTree, build};
    use test_corpus::{SessionSpec, session};

    fn small_tree() -> PatientTree {
        let files = session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        build(&crate::tree::tests::workspace_of(&[("p", &files)]))
    }

    #[test]
    fn the_small_session_reads_as_the_board_does() {
        let tree = small_tree();
        let patient = &tree.patients[0];
        assert_eq!(patient.label, "SYNTHETIC^CORPUS");
        assert_eq!(patient.right, "SYN-CORPUS-0001");
        let study = &patient.studies[0];
        assert_eq!(study.label, "SYN1 · 2026-01-01");
        let rows: Vec<(&str, &str, DotKind)> = study
            .series
            .iter()
            .map(|s| (s.label.as_str(), s.code.as_str(), s.dot))
            .collect();
        assert_eq!(
            rows,
            [
                ("CT-Sim · 3 instances", "CT", DotKind::Image),
                ("CBCT Fx1 · 2 instances", "CT", DotKind::Image),
                ("CBCT Fx2 · 2 instances", "CT", DotKind::Image),
                ("RTSTRUCT · 1 structure", "RS", DotKind::Rt),
                ("RTPLAN · PLAN01", "RP", DotKind::Rt),
                ("RTDOSE · Plan dose", "RD", DotKind::Rt),
            ]
        );
        assert_eq!(study.series[4].instances[0].file_name, "rtplan-01.dcm");
    }

    #[test]
    fn patient_rows_show_the_name_and_the_id_with_its_issuer() {
        assert_eq!(patient_label(Some("ANON^PATIENT_01")), "ANON^PATIENT_01");
        assert_eq!(patient_label(Some("")), "(no name)");
        assert_eq!(patient_label(None), "(no name)");
        assert_eq!(patient_right("SE-0001", ""), "SE-0001");
        assert_eq!(patient_right("12345", "HOSP_A"), "12345 · HOSP_A");
        assert_eq!(patient_right("", "HOSP_A"), "HOSP_A");
    }

    #[test]
    fn study_rows_fall_back_from_the_description_and_show_a_full_date() {
        assert_eq!(
            study_label(Some("Planning"), Some("SYN1"), Some("20261014")),
            "Planning · 2026-10-14"
        );
        assert_eq!(study_label(None, Some("SYN1"), None), "SYN1");
        assert_eq!(study_label(Some(""), None, Some("2026")), "Study");
        assert_eq!(date_text("2026-10-14"), None);
        assert_eq!(study_name(Some("Planning"), Some("SYN1")), "Planning");
        assert_eq!(study_name(Some(""), Some("SYN1")), "SYN1");
        assert_eq!(study_name(None, None), "Study");
    }

    #[test]
    fn series_rows_fall_back_from_the_description() {
        assert_eq!(
            series_label(Some("CT-Sim"), "CT", Some("180 instances")),
            "CT-Sim · 180 instances"
        );
        assert_eq!(series_label(None, "RTPLAN", None), "RTPLAN");
        assert_eq!(series_label(Some(""), "", None), "Series");
        assert_eq!(series_name(Some("CBCT Fx1"), "CT"), "CBCT Fx1");
        assert_eq!(series_name(None, "RTPLAN"), "RTPLAN");
        assert_eq!(series_name(Some(""), ""), "Series");
    }

    #[test]
    fn series_details_count_instances_with_grouped_thousands() {
        let empty = DataSet::default();
        let charset = SpecificCharacterSet::default();
        assert_eq!(
            series_detail("CT", 1_251, &empty, &charset).as_deref(),
            Some("1,251 instances")
        );
        assert_eq!(
            series_detail("REG", 1, &empty, &charset).as_deref(),
            Some("1 instance")
        );
        assert_eq!(
            series_detail("RTSTRUCT", 1, &empty, &charset).as_deref(),
            Some("0 structures")
        );
        // An RT plan or dose without its detail shows none.
        assert_eq!(series_detail("RTPLAN", 1, &empty, &charset), None);
        assert_eq!(series_detail("RTDOSE", 1, &empty, &charset), None);
    }

    #[test]
    fn modality_codes_and_dots() {
        assert_eq!(modality_code("RTSTRUCT"), "RS");
        assert_eq!(modality_code("RTPLAN"), "RP");
        assert_eq!(modality_code("RTDOSE"), "RD");
        assert_eq!(modality_code("REG"), "REG");
        assert_eq!(modality_code("MR"), "MR");
        assert_eq!(dot_kind("REG"), DotKind::Rt);
        assert_eq!(dot_kind("RTDOSE"), DotKind::Rt);
        assert_eq!(dot_kind("RTIMAGE"), DotKind::Image);
        assert_eq!(dot_kind("CT"), DotKind::Image);
    }

    #[test]
    fn an_instance_shows_its_place_in_the_series() {
        assert_eq!(instance_position(0, 1), "1 of 1");
        assert_eq!(instance_position(1_250, 2_500), "1,251 of 2,500");
        assert_eq!(sentence_case("BEAM"), "Beam");
    }
}
