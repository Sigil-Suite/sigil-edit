// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Dose as the dose view shows it (requirement 5.3).
//!
//! - [`dose_grid`]: the dose's own elements the view lists, its units,
//!   type, summation type, grid geometry and Dose Grid Scaling, each as
//!   the file holds it, or `None` when the element is absent or empty.
//! - [`referenced_plans`]: the plans the dose's Referenced RT Plan Sequence
//!   (300C,0002) points at, each found among the open files with its RT
//!   Plan Label, or missing. The references are resolved by
//!   [`ReferenceIndex`], the one resolver the RT views share.
//!
//! Only the file given is read, as the workspace holds it, so a file with
//! pending edits shows them. Pixel Data is never read: neither function
//! looks at (7FE0,0010), so a dose loaded header-first stays so.

use sigiledit_dicom::{DataSet, DicomFile, Value};

use super::{plain, text_value, values};
use crate::references::{ReferenceIndex, Resolved};
use crate::tags::value::numbers;
use crate::text::charset_of;
use crate::workspace::{FileId, Workspace};

/// (0028,0008) Number of Frames.
const NUMBER_OF_FRAMES: u32 = 0x0028_0008;
/// (0028,0010) Rows.
const ROWS: u32 = 0x0028_0010;
/// (0028,0011) Columns.
const COLUMNS: u32 = 0x0028_0011;
/// (0028,0030) Pixel Spacing.
const PIXEL_SPACING: u32 = 0x0028_0030;
/// (0020,0032) Image Position (Patient).
const IMAGE_POSITION: u32 = 0x0020_0032;
/// (3004,0002) Dose Units.
const DOSE_UNITS: u32 = 0x3004_0002;
/// (3004,0004) Dose Type.
const DOSE_TYPE: u32 = 0x3004_0004;
/// (3004,000A) Dose Summation Type.
const DOSE_SUMMATION_TYPE: u32 = 0x3004_000A;
/// (3004,000C) Grid Frame Offset Vector.
const GRID_FRAME_OFFSET_VECTOR: u32 = 0x3004_000C;
/// (3004,000E) Dose Grid Scaling.
const DOSE_GRID_SCALING: u32 = 0x3004_000E;
/// (300C,0002) Referenced RT Plan Sequence.
const REFERENCED_RT_PLAN: u32 = 0x300C_0002;
/// (0008,1155) Referenced SOP Instance UID.
const REFERENCED_SOP_INSTANCE_UID: u32 = 0x0008_1155;
/// (300A,0002) RT Plan Label.
const RT_PLAN_LABEL: u32 = 0x300A_0002;

/// What the dose view lists of an RT Dose's own elements. Each is `None`
/// when its element is absent, empty, or not a plain value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DoseGrid {
    /// Dose Units (3004,0002), such as `GY`.
    pub units: Option<String>,
    /// Dose Type (3004,0004), such as `PHYSICAL`.
    pub dose_type: Option<String>,
    /// Dose Summation Type (3004,000A), such as `PLAN`.
    pub summation: Option<String>,
    /// Dose Grid Scaling (3004,000E), as stored.
    pub scaling: Option<String>,
    /// Columns (0028,0011), as the tag tree shows it.
    pub columns: Option<String>,
    /// Rows (0028,0010), as the tag tree shows it.
    pub rows: Option<String>,
    /// Number of Frames (0028,0008), every value as stored.
    pub frames: Option<Vec<String>>,
    /// Pixel Spacing (0028,0030): the row spacing, then the column spacing,
    /// every value as stored.
    pub pixel_spacing: Option<Vec<String>>,
    /// Image Position (Patient) (0020,0032), every value as stored.
    pub origin: Option<Vec<String>>,
    /// Grid Frame Offset Vector (3004,000C), every value as stored.
    pub offsets: Option<Vec<String>>,
}

/// Where a referenced plan leads among the open files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanLink {
    /// Open: the files with its SOP Instance UID, in load order, never
    /// none, and the RT Plan Label (300A,0002) of the first of them, when
    /// it has one.
    Found {
        /// The first file's RT Plan Label, decoded in its character set.
        label: Option<String>,
        /// The open files that have the plan's UID.
        files: Vec<FileId>,
    },
    /// No open file has its SOP Instance UID.
    Missing,
}

/// One plan an RT Dose references.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferencedPlan {
    /// The Referenced SOP Instance UID, without padding.
    pub uid: String,
    /// Where it leads.
    pub link: PlanLink,
}

/// The first value of `tag`, without padding; `None` when absent or empty.
fn first(data_set: &DataSet, tag: u32) -> Option<String> {
    plain(data_set, tag).filter(|value| !value.is_empty())
}

/// Every value of `tag`, each without padding; `None` when absent, not a
/// plain value, or every value is empty.
fn all(data_set: &DataSet, tag: u32) -> Option<Vec<String>> {
    values(data_set, tag).filter(|values| values.iter().any(|value| !value.is_empty()))
}

/// The unsigned number `tag` of `file`, as the tag tree shows it: a
/// numeric VR read in the file's byte order, every value, `\` between;
/// any other VR read as text. `None` when absent or empty.
fn number(file: &DicomFile, tag: u32) -> Option<String> {
    let element = file.body.get(tag)?;
    let Value::Bytes(bytes) = &element.value else {
        return None;
    };
    let vr = element.vr.as_str().unwrap_or("UN");
    numbers(vr, bytes, file.transfer_syntax.byte_order)
        .or_else(|| plain(&file.body, tag))
        .filter(|value| !value.is_empty())
}

/// The grid and dose values of `file`, as the workspace holds it: see
/// [`DoseGrid`]. Pixel Data is not read.
pub fn dose_grid(file: &DicomFile) -> DoseGrid {
    let body = &file.body;
    DoseGrid {
        units: first(body, DOSE_UNITS),
        dose_type: first(body, DOSE_TYPE),
        summation: first(body, DOSE_SUMMATION_TYPE),
        scaling: first(body, DOSE_GRID_SCALING),
        columns: number(file, COLUMNS),
        rows: number(file, ROWS),
        frames: all(body, NUMBER_OF_FRAMES),
        pixel_spacing: all(body, PIXEL_SPACING),
        origin: all(body, IMAGE_POSITION),
        offsets: all(body, GRID_FRAME_OFFSET_VECTOR),
    }
}

/// The plans the open file `dose` references through its Referenced RT
/// Plan Sequence (300C,0002) › Referenced SOP Instance UID (0008,1155), in
/// file order, one per value, each resolved by `index`, which was built
/// from `workspace` as it is now. None for a dose without the sequence, or
/// a file the reference map does not cover.
pub fn referenced_plans(
    index: &ReferenceIndex,
    workspace: &Workspace,
    dose: FileId,
) -> Vec<ReferencedPlan> {
    index
        .references_of(workspace, dose)
        .into_iter()
        .filter(|reference| {
            reference.path.tag_path() == [REFERENCED_RT_PLAN, REFERENCED_SOP_INSTANCE_UID]
        })
        .map(|reference| {
            let link = match reference.resolved {
                Resolved::Found(files) => {
                    let label = files
                        .first()
                        .and_then(|id| workspace.get(*id))
                        .and_then(|open| {
                            text_value(&open.file.body, RT_PLAN_LABEL, &charset_of(&open.file))
                        });
                    PlanLink::Found { label, files }
                }
                Resolved::Missing => PlanLink::Missing,
            };
            ReferencedPlan {
                uid: reference.uid,
                link,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandKind, Edit, Source};
    use crate::references::tests::{add, workspace};
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::{Element, ElementPath, HeaderForm, Length, PathStep, TransferSyntax, Vr};

    const RTDOSE: &str = "1.2.840.10008.5.1.4.1.1.481.2";
    const RTPLAN: &str = "1.2.840.10008.5.1.4.1.1.481.5";

    fn ui(tag: u32, uid: &str) -> Element {
        let mut bytes = uid.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(0);
        }
        text(tag, b"UI", &bytes)
    }

    /// A US element holding `value` in `order`.
    fn us(tag: u32, value: u16, big: bool) -> Element {
        let bytes = if big {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        };
        text(tag, b"US", &bytes)
    }

    /// A dose with every field the view lists, referencing `plans`.
    fn dose(sop: &str, plans: &[&str]) -> DicomFile {
        let mut elements = vec![
            ui(0x0008_0016, RTDOSE),
            ui(0x0008_0018, sop),
            text(IMAGE_POSITION, b"DS", b"-8\\-8\\0 "),
            text(NUMBER_OF_FRAMES, b"IS", b"2 "),
            us(ROWS, 12, false),
            us(COLUMNS, 16, false),
            text(PIXEL_SPACING, b"DS", b"2.5\\1.25"),
            text(DOSE_UNITS, b"CS", b"GY"),
            text(DOSE_TYPE, b"CS", b"PHYSICAL"),
            text(DOSE_SUMMATION_TYPE, b"CS", b"PLAN"),
            text(GRID_FRAME_OFFSET_VECTOR, b"DS", b"0\\2 "),
            text(DOSE_GRID_SCALING, b"DS", b"0.0001"),
        ];
        if !plans.is_empty() {
            elements.push(sq(
                REFERENCED_RT_PLAN,
                plans
                    .iter()
                    .map(|plan| {
                        vec![
                            ui(0x0008_1150, RTPLAN),
                            ui(REFERENCED_SOP_INSTANCE_UID, plan),
                        ]
                    })
                    .collect(),
            ));
        }
        file_of(elements)
    }

    /// A plan with SOP Instance UID `sop` and, when given, RT Plan Label
    /// `label`.
    fn plan(sop: &str, label: Option<&str>) -> DicomFile {
        let mut elements = vec![ui(0x0008_0016, RTPLAN), ui(0x0008_0018, sop)];
        if let Some(label) = label {
            elements.push(text(RT_PLAN_LABEL, b"SH", label.as_bytes()));
        }
        file_of(elements)
    }

    fn strings(values: &[&str]) -> Option<Vec<String>> {
        Some(values.iter().map(|v| (*v).to_owned()).collect())
    }

    #[test]
    fn every_field_is_read_as_the_file_holds_it() {
        let grid = dose_grid(&dose("4.2", &["3.2"]));
        assert_eq!(
            grid,
            DoseGrid {
                units: Some("GY".into()),
                dose_type: Some("PHYSICAL".into()),
                summation: Some("PLAN".into()),
                scaling: Some("0.0001".into()),
                columns: Some("16".into()),
                rows: Some("12".into()),
                frames: strings(&["2"]),
                pixel_spacing: strings(&["2.5", "1.25"]),
                origin: strings(&["-8", "-8", "0"]),
                offsets: strings(&["0", "2"]),
            }
        );
    }

    #[test]
    fn rows_and_columns_are_read_in_the_files_byte_order() {
        let mut file = dose("4.2", &[]);
        file.body.elements[4] = us(ROWS, 300, true);
        file.body.elements[5] = us(COLUMNS, 258, true);
        file.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2.2");
        let grid = dose_grid(&file);
        assert_eq!(grid.rows.as_deref(), Some("300"));
        assert_eq!(grid.columns.as_deref(), Some("258"));
        // Read as text when the VR is not a number's.
        file.body.elements[4] = text(ROWS, b"IS", b"64");
        assert_eq!(dose_grid(&file).rows.as_deref(), Some("64"));
    }

    #[test]
    fn absent_and_empty_elements_give_none() {
        assert_eq!(dose_grid(&file_of(Vec::new())), DoseGrid::default());
        let empty = file_of(vec![
            text(DOSE_UNITS, b"CS", b""),
            text(DOSE_GRID_SCALING, b"DS", b"  "),
            text(ROWS, b"US", b""),
            text(PIXEL_SPACING, b"DS", b"\\"),
            text(GRID_FRAME_OFFSET_VECTOR, b"DS", b""),
            sq(IMAGE_POSITION, vec![]),
        ]);
        assert_eq!(dose_grid(&empty), DoseGrid::default());
    }

    #[test]
    fn a_dose_without_a_plan_sequence_or_offsets_reads_as_none() {
        let mut file = dose("4.2", &[]);
        file.body
            .elements
            .retain(|e| e.tag != GRID_FRAME_OFFSET_VECTOR);
        assert_eq!(dose_grid(&file).offsets, None);
        let ws = workspace(vec![file]);
        let index = ReferenceIndex::build(&ws);
        assert!(referenced_plans(&index, &ws, ws.files()[0].id).is_empty());
    }

    #[test]
    fn a_referenced_plan_is_found_with_its_label_or_without_or_missing() {
        let ws = workspace(vec![
            plan("3.2", Some("PLAN_A ")),
            plan("3.3", None),
            dose("4.2", &["3.2", "3.3", "3.9"]),
        ]);
        let (a, b, d) = (ws.files()[0].id, ws.files()[1].id, ws.files()[2].id);
        let index = ReferenceIndex::build(&ws);
        assert_eq!(
            referenced_plans(&index, &ws, d),
            [
                ReferencedPlan {
                    uid: "3.2".into(),
                    link: PlanLink::Found {
                        label: Some("PLAN_A".into()),
                        files: vec![a],
                    },
                },
                ReferencedPlan {
                    uid: "3.3".into(),
                    link: PlanLink::Found {
                        label: None,
                        files: vec![b],
                    },
                },
                ReferencedPlan {
                    uid: "3.9".into(),
                    link: PlanLink::Missing,
                },
            ]
        );
    }

    #[test]
    fn a_uid_two_files_share_takes_the_first_files_label() {
        let ws = workspace(vec![
            plan("3.2", Some("FIRST")),
            plan("3.2", Some("SECOND")),
            dose("4.2", &["3.2"]),
        ]);
        let index = ReferenceIndex::build(&ws);
        let plans = referenced_plans(&index, &ws, ws.files()[2].id);
        assert_eq!(
            plans[0].link,
            PlanLink::Found {
                label: Some("FIRST".into()),
                files: vec![ws.files()[0].id, ws.files()[1].id],
            }
        );
    }

    #[test]
    fn a_pending_edit_to_the_referenced_uid_shows_missing_and_undo_found() {
        let mut ws = workspace(vec![plan("3.2", Some("PLAN_A"))]);
        add(&mut ws, vec![dose("4.2", &["3.2"])]);
        let (p, d) = (ws.files()[0].id, ws.files()[1].id);
        let link = |ws: &Workspace| {
            let index = ReferenceIndex::build(ws);
            let plans = referenced_plans(&index, ws, d);
            (plans[0].uid.clone(), plans[0].link.clone())
        };
        assert_eq!(
            link(&ws).1,
            PlanLink::Found {
                label: Some("PLAN_A".into()),
                files: vec![p],
            }
        );
        ws.apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                d,
                ElementPath::nested(
                    vec![PathStep {
                        sequence: REFERENCED_RT_PLAN,
                        item: 0,
                    }],
                    REFERENCED_SOP_INSTANCE_UID,
                ),
                "3.99",
            )],
            Source::User,
        )
        .unwrap();
        assert_eq!(link(&ws), ("3.99".to_owned(), PlanLink::Missing));
        ws.undo().unwrap();
        assert_eq!(link(&ws).0, "3.2");
        assert!(matches!(link(&ws).1, PlanLink::Found { .. }));
    }

    #[test]
    fn pixel_data_not_loaded_changes_nothing() {
        let mut file = dose("4.2", &[]);
        let before = dose_grid(&file);
        file.body.elements.push(Element {
            tag: 0x7FE0_0010,
            vr: Vr(*b"OW"),
            form: HeaderForm::Explicit32 { reserved: [0, 0] },
            length: Length::Defined(1024),
            value: Value::NotLoaded,
            private_creator: None,
            offset: 0,
        });
        assert_eq!(dose_grid(&file), before);
    }
}
