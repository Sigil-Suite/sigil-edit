// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The change report of a de-identification run (requirements 7.3 and
//! 7.5): for each file written, every tag that was removed, replaced,
//! emptied, shifted or given a new UID; the files not written, each with
//! why; each UID replaced, old and new, so the user can check them; and,
//! last, the no-guarantee statement ([`NO_GUARANTEE`]).
//!
//! Its rows list the tag and the action only. They have no field for an
//! old or a new value, so no name, ID, date or other text can get into
//! them: a value, even a new one, can still identify a patient. The one
//! exception is [`DeidReport::uids`], each old UID with its new one, which
//! the user needs to check that the UIDs changed (a site's UID root can
//! still say where the data came from). It is not F6's change log
//! ([`crate::change_log`]), whose rows carry old and new values.
//!
//! - **File** is the copy's path under the output folder, its parts joined
//!   by `/`, built from the copy's new names only.
//! - **Tag** is the element's path, its sequences first:
//!   `(0008,1140) Referenced Image Sequence > (0008,1155) Referenced SOP
//!   Instance UID`.
//! - **Action** is [`action_text`]'s: *removed*, *replaced*, *emptied*,
//!   *shifted* or *new UID*. An element kept is not listed.
//! - A file refused is named by a label that holds no original text, such
//!   as *file 3 (CT)*, with its reason ([`failure_reason`]).
//! - A UID replaced is listed once, in the order first met, with the new
//!   UID it got in every copy ([`DeidReportUid`]).
//!
//! [`DeidReport::to_json`] and [`DeidReport::to_csv`] follow the change
//! log's: pretty JSON, and a CSV with the header [`DEID_CSV_HEADER`] whose
//! cells a spreadsheet would take for a formula are made safe. In the CSV
//! the UIDs follow the files not written, one row each: [`UID_ROW`], the
//! old UID, and *replaced by ‹new UID›*. The CSV's last row holds the
//! statement in its first cell.

use serde::{Deserialize, Serialize};
use sigiledit_dicom::{EditError, ElementPath};
use sigiledit_model::tags::rows::tag_text;
use sigiledit_model::text::spreadsheet_safe;
use sigiledit_model::{DeidAction, DeidFailure, NO_GUARANTEE};

/// The version of the report's JSON this build writes.
pub const DEID_REPORT_VERSION: u32 = 2;

/// The CSV's header row.
pub const DEID_CSV_HEADER: [&str; 3] = ["File", "Tag", "Action"];

/// What the CSV's *Action* says of a file not written, before its reason.
pub const NOT_WRITTEN: &str = "not written";

/// The CSV's *File* cell of a UID replaced.
pub const UID_ROW: &str = "UID";

/// What the CSV's *Action* says of a UID replaced, before its new UID.
pub const REPLACED_BY: &str = "replaced by";

/// One tag of one file, and what was done to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeidReportRow {
    /// The element's path: see [`path_text`].
    pub tag: String,
    /// What was done: see [`action_text`].
    pub action: String,
}

/// One file written, and its tags changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeidReportFile {
    /// The copy's path under the output folder, its parts joined by `/`.
    pub file: String,
    /// Each tag altered, in the order the engine met them.
    pub changes: Vec<DeidReportRow>,
}

/// One file not written, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeidRefused {
    /// A label that holds no original text: *file 3 (CT)*.
    pub label: String,
    /// Why it was not written, with no value in it.
    pub reason: String,
}

/// One UID replaced in the copies, and the UID that replaced it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeidReportUid {
    /// The UID in the originals.
    pub old: String,
    /// The UID in the copies.
    pub new: String,
}

/// A run's change report: see the [module documentation](self).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeidReport {
    /// [`DEID_REPORT_VERSION`].
    pub version: u32,
    /// When the run was made, as the app gives it.
    pub run: String,
    /// The files written, in the order written.
    pub files: Vec<DeidReportFile>,
    /// The files not written.
    pub refused: Vec<DeidRefused>,
    /// Each UID replaced, with its new UID, in the order first met. A
    /// version 1 report has none.
    #[serde(default)]
    pub uids: Vec<DeidReportUid>,
    /// [`NO_GUARANTEE`], always last.
    pub statement: String,
}

/// What the report says was done, or `None` for an element that was not
/// altered: kept, or left as it was because it could not be changed (a
/// file with such a failure is not written).
pub fn action_text(action: DeidAction) -> Option<&'static str> {
    match action {
        DeidAction::Removed => Some("removed"),
        DeidAction::Replaced => Some("replaced"),
        DeidAction::Emptied => Some("emptied"),
        DeidAction::Shifted => Some("shifted"),
        DeidAction::NewUid => Some("new UID"),
        DeidAction::Kept | DeidAction::Failed(_) => None,
    }
}

/// `tag` and the dictionary's name for it: *(0010,0020) Patient ID*, or
/// the tag alone when the dictionary has no name for it.
fn tag_and_name(tag: u32) -> String {
    match sigiledit_standard::element(tag)
        .map(|element| element.name.as_str())
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("{} {name}", tag_text(tag)),
        None => tag_text(tag),
    }
}

/// The element at `path`, each sequence it is in first, joined by ` > `:
/// `(0008,1140) Referenced Image Sequence > (0008,1155) Referenced SOP
/// Instance UID`.
pub fn path_text(path: &ElementPath) -> String {
    path.steps
        .iter()
        .map(|step| step.sequence)
        .chain(std::iter::once(path.tag))
        .map(tag_and_name)
        .collect::<Vec<_>>()
        .join(" > ")
}

/// Why an element the profile changes could not be changed, as the run
/// lists a file it did not write. It holds no value.
pub fn failure_reason(failure: DeidFailure) -> &'static str {
    match failure {
        DeidFailure::InvalidDate => "a date that cannot be shifted, as it is not a valid date",
        DeidFailure::PartialDate => "a date that cannot be shifted, as it has no day",
        DeidFailure::OutOfRange => {
            "a date that cannot be shifted, as it would fall outside the years 0001 to 9999"
        }
        DeidFailure::NoDummy => "its value representation has no dummy value",
        DeidFailure::Duplicate => "the tag appears twice in one data set",
        DeidFailure::Edit(error) => match error {
            EditError::Deflated => "the body is deflated, so it cannot be changed",
            EditError::NotAValue => "a sequence of undefined length kept as raw bytes",
            EditError::TooLong => "the new value is too long for its length field",
            EditError::NotFound => "the element could not be found",
            EditError::NotLoaded => "the element comes after Pixel Data and was not loaded",
            EditError::PixelData => "Pixel Data is never changed",
            EditError::TransferSyntax => "the Transfer Syntax UID cannot be removed",
            EditError::BadGroupLength => "a group length in the file is malformed",
        },
    }
}

impl DeidReport {
    /// An empty report of a run made at `run`.
    pub fn new(run: &str) -> Self {
        DeidReport {
            version: DEID_REPORT_VERSION,
            run: run.to_owned(),
            files: Vec::new(),
            refused: Vec::new(),
            uids: Vec::new(),
            statement: NO_GUARANTEE.to_owned(),
        }
    }

    /// Lists the file written as `file` (its path under the output folder)
    /// with `changes`, each an element's path and what was done to it. An
    /// element not altered is left out ([`action_text`]).
    pub fn add_file<'a>(
        &mut self,
        file: String,
        changes: impl IntoIterator<Item = (&'a ElementPath, DeidAction)>,
    ) {
        let changes = changes
            .into_iter()
            .filter_map(|(path, action)| {
                Some(DeidReportRow {
                    tag: path_text(path),
                    action: action_text(action)?.to_owned(),
                })
            })
            .collect();
        self.files.push(DeidReportFile { file, changes });
    }

    /// Lists a file not written, by `label`, with `reason`.
    pub fn add_refused(&mut self, label: String, reason: String) {
        self.refused.push(DeidRefused { label, reason });
    }

    /// Lists UID `old` as replaced by `new` in the copies. A UID already
    /// listed is not listed again.
    pub fn add_uid(&mut self, old: String, new: String) {
        if !self.uids.iter().any(|uid| uid.old == old) {
            self.uids.push(DeidReportUid { old, new });
        }
    }

    /// The report as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a report always serialises")
    }

    /// The report as CSV, with [`DEID_CSV_HEADER`]: one row per tag of each
    /// file written, then one per file not written (its label, an empty
    /// tag, and *not written: ‹reason›*), then one per UID replaced
    /// ([`UID_ROW`], the old UID, and *replaced by ‹new UID›*), and last a
    /// row whose first cell is the statement. A cell a spreadsheet would take for a formula is
    /// made safe ([`spreadsheet_safe`]).
    pub fn to_csv(&self) -> String {
        let mut out = csv::Writer::from_writer(Vec::new());
        let header = DEID_CSV_HEADER.map(String::from);
        let changes = self.files.iter().flat_map(|file| {
            file.changes.iter().map(|row| {
                [file.file.as_str(), row.tag.as_str(), row.action.as_str()].map(spreadsheet_safe)
            })
        });
        let refused = self.refused.iter().map(|refused| {
            [
                refused.label.clone(),
                String::new(),
                format!("{NOT_WRITTEN}: {}", refused.reason),
            ]
            .map(|cell| spreadsheet_safe(&cell))
        });
        let uids = self.uids.iter().map(|uid| {
            [
                UID_ROW.to_owned(),
                uid.old.clone(),
                format!("{REPLACED_BY} {}", uid.new),
            ]
            .map(|cell| spreadsheet_safe(&cell))
        });
        let statement = [
            spreadsheet_safe(&self.statement),
            String::new(),
            String::new(),
        ];
        for record in std::iter::once(header)
            .chain(changes)
            .chain(refused)
            .chain(uids)
            .chain(std::iter::once(statement))
        {
            out.write_record(record)
                .expect("writing to memory cannot fail");
        }
        let bytes = out.into_inner().expect("writing to memory cannot fail");
        String::from_utf8(bytes).expect("every field is text")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_dicom::PathStep;

    fn nested() -> ElementPath {
        ElementPath::nested(
            vec![PathStep {
                sequence: 0x0008_1140,
                item: 0,
            }],
            0x0008_1155,
        )
    }

    fn report() -> DeidReport {
        let mut report = DeidReport::new("2026-12-10T09:00:00+00:00");
        let name = ElementPath::top(0x0010_0010);
        let id = ElementPath::top(0x0010_0020);
        let date = ElementPath::top(0x0008_0020);
        let comments = ElementPath::top(0x0010_4000);
        let kept = ElementPath::top(0x0008_0060);
        let reference = nested();
        report.add_file(
            "PT03/Study 1/Series 1 CT/CT_2.25.1.dcm".to_owned(),
            [
                (&name, DeidAction::Replaced),
                (&id, DeidAction::Emptied),
                (&date, DeidAction::Shifted),
                (&comments, DeidAction::Removed),
                (&kept, DeidAction::Kept),
                (&reference, DeidAction::NewUid),
            ],
        );
        report.add_refused(
            "file 2 (CT)".to_owned(),
            format!(
                "(0008,0020) Study Date: {}",
                failure_reason(DeidFailure::InvalidDate)
            ),
        );
        report.add_uid("1.2.826.0.1.7".to_owned(), "2.25.11".to_owned());
        report.add_uid("1.2.826.0.1.8".to_owned(), "2.25.12".to_owned());
        report.add_uid("1.2.826.0.1.7".to_owned(), "2.25.99".to_owned());
        report
    }

    // @req-7.3 @unit: the report lists each altered tag with its action,
    // leaves kept elements out, and ends with the statement; JSON and CSV
    // hold only file, tag and action.
    #[test]
    fn the_report_lists_tag_and_action_and_ends_with_the_statement() {
        let report = report();
        let rows = &report.files[0].changes;
        let actions: Vec<&str> = rows.iter().map(|row| row.action.as_str()).collect();
        assert_eq!(
            actions,
            ["replaced", "emptied", "shifted", "removed", "new UID"]
        );
        assert_eq!(rows[0].tag, "(0010,0010) Patient's Name");
        assert!(!rows.iter().any(|row| row.tag.starts_with("(0008,0060)")));

        let json: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
        assert_eq!(json["statement"], NO_GUARANTEE);
        assert_eq!(json["version"], DEID_REPORT_VERSION);
        let row = json["files"][0]["changes"][0].as_object().unwrap();
        let mut keys: Vec<&str> = row.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["action", "tag"], "no value field");
        assert_eq!(json["refused"][0]["label"], "file 2 (CT)");

        let csv = report.to_csv();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "File,Tag,Action");
        assert_eq!(
            lines[1],
            "PT03/Study 1/Series 1 CT/CT_2.25.1.dcm,\"(0010,0010) Patient's Name\",replaced"
        );
        assert_eq!(lines.len(), 1 + 5 + 1 + 2 + 1);
        assert!(lines[6].starts_with("file 2 (CT),,\"not written: (0008,0020) Study Date: "));
        assert_eq!(lines[7], "UID,1.2.826.0.1.7,replaced by 2.25.11");
        assert_eq!(lines[8], "UID,1.2.826.0.1.8,replaced by 2.25.12");
        assert_eq!(lines.last(), Some(&format!("{NO_GUARANTEE},,").as_str()));
    }

    // @req-7.3 @unit: each UID replaced is listed once, old and new, in
    // the order first met, in the JSON and the CSV; the statement stays
    // last, and the version is 2.
    #[test]
    fn the_report_lists_each_uid_replaced_once() {
        let report = report();
        assert_eq!(DEID_REPORT_VERSION, 2);
        assert_eq!(
            report.uids,
            [
                DeidReportUid {
                    old: "1.2.826.0.1.7".to_owned(),
                    new: "2.25.11".to_owned()
                },
                DeidReportUid {
                    old: "1.2.826.0.1.8".to_owned(),
                    new: "2.25.12".to_owned()
                },
            ],
            "the first new UID met is kept"
        );
        let json: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
        assert_eq!(json["version"], 2);
        assert_eq!(json["uids"][0]["old"], "1.2.826.0.1.7");
        assert_eq!(json["uids"][0]["new"], "2.25.11");
        assert_eq!(json["uids"].as_array().unwrap().len(), 2);
        let text = report.to_json();
        assert!(text.find("\"uids\"") < text.find("\"statement\""));
        let back: DeidReport = serde_json::from_str(&report.to_json()).unwrap();
        assert_eq!(back, report);
    }

    // @req-7.3 @unit: a version 1 report, which has no UIDs, still reads.
    #[test]
    fn a_version_1_report_still_reads() {
        let old = r#"{"version":1,"run":"now","files":[],"refused":[],"statement":"s"}"#;
        let report: DeidReport = serde_json::from_str(old).unwrap();
        assert_eq!(report.version, 1);
        assert!(report.uids.is_empty());
    }

    // @req-7.3 @unit: a tag in a sequence is named with the sequence first.
    #[test]
    fn a_nested_tag_names_its_sequence_first() {
        assert_eq!(
            path_text(&nested()),
            "(0008,1140) Referenced Image Sequence > (0008,1155) Referenced SOP Instance UID"
        );
        // A private tag has no dictionary name.
        assert_eq!(path_text(&ElementPath::top(0x0009_1001)), "(0009,1001)");
    }

    // @req-7.3 @unit: a cell a spreadsheet would take for a formula is
    // made safe in the CSV, and kept as it is in the JSON.
    #[test]
    fn formula_cells_are_made_safe_in_the_csv() {
        let mut report = DeidReport::new("now");
        let name = ElementPath::top(0x0010_0010);
        report.add_file("=cmd.dcm".to_owned(), [(&name, DeidAction::Replaced)]);
        assert!(
            report
                .to_csv()
                .lines()
                .nth(1)
                .unwrap()
                .starts_with("'=cmd.dcm,")
        );
        assert!(report.to_json().contains("\"=cmd.dcm\""));
    }

    // @req-7.3 @unit: every engine failure has a reason, and none is empty.
    #[test]
    fn every_failure_has_a_reason() {
        let edits = [
            EditError::NotFound,
            EditError::NotLoaded,
            EditError::Deflated,
            EditError::PixelData,
            EditError::TransferSyntax,
            EditError::NotAValue,
            EditError::TooLong,
            EditError::BadGroupLength,
        ];
        let failures = [
            DeidFailure::InvalidDate,
            DeidFailure::PartialDate,
            DeidFailure::OutOfRange,
            DeidFailure::NoDummy,
            DeidFailure::Duplicate,
        ]
        .into_iter()
        .chain(edits.map(DeidFailure::Edit));
        for failure in failures {
            assert!(!failure_reason(failure).is_empty(), "{failure:?}");
        }
        assert!(failure_reason(DeidFailure::Edit(EditError::Deflated)).contains("deflated"));
        assert!(failure_reason(DeidFailure::Duplicate).contains("twice"));
        assert!(
            failure_reason(DeidFailure::Edit(EditError::NotAValue)).contains("undefined length")
        );
        assert!(failure_reason(DeidFailure::InvalidDate).contains("cannot be shifted"));
    }

    // @req-7.5 @unit: the report built from known old values holds none of
    // them but the UIDs it lists as replaced: it has nowhere to put a name,
    // an ID or a date.
    #[test]
    fn a_report_never_holds_an_old_value() {
        let report = report();
        let text = format!("{}{}", report.to_json(), report.to_csv());
        for old in ["SYNTHETIC^CORPUS", "SYN-CORPUS-0001", "20260101"] {
            assert!(!text.contains(old), "{old}");
        }
        assert!(text.contains("1.2.826.0.1.7"), "the UIDs are listed");
        let without_uids = DeidReport {
            uids: Vec::new(),
            ..report
        };
        let text = format!("{}{}", without_uids.to_json(), without_uids.to_csv());
        assert!(!text.contains("1.2.826.0.1"), "no UID outside the list");
    }
}
