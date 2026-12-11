// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The isocenter shift (requirements 5.5 and 5.8) as one command.
//!
//! [`Workspace::shift_isocenter`] adds one offset, in mm in the DICOM
//! patient coordinate system, to the isocenter of every beam of a photon or
//! electron plan: every Isocenter Position (300A,012C) a control point of
//! the plan's beams holds of its own ([`crate::rt::isocenter`]) moves by
//! it, so beams with different isocenters keep their relative positions. A
//! control point that inherits its isocenter is given no element. One
//! [`CommandKind::ShiftIsocenter`] command, one line per element, undone
//! and redone together.
//!
//! Every check is made before any edit, so a refusal makes no command. It
//! takes no UI type, so the plan view's dialog and, later, an agent's tool
//! both call it. The command changes the plan's geometry
//! ([`crate::PlanEffect`]), so a loaded dose of the plan is flagged stale.
//! Nothing is written to disk.

use sigiledit_dicom::{DicomFile, ElementPath};

use crate::commands::{Command, CommandKind, Edit, Source};
use crate::rt::isocenter::{
    BeamIsocenter, ISOCENTER_POSITION, IsocenterError, distinct, isocenters, offset_text,
    position_ds, shift,
};
use crate::rt::plan::{is_editable, plan_name};
use crate::workspace::{FileId, Workspace};

/// The title of a [`CommandKind::ShiftIsocenter`] command: *Shift
/// isocenter by (10, −5, 20) mm of "PLAN"*.
pub fn shift_isocenter_title(plan: &str, offset: [f64; 3]) -> String {
    format!(
        "Shift isocenter by {} mm of \"{plan}\"",
        offset_text(offset)
    )
}

/// What the *Shift isocenter* dialog shows of a plan.
#[derive(Clone, Debug, PartialEq)]
pub struct IsocenterView {
    /// The plan as a message names it: see [`plan_name`].
    pub plan_label: String,
    /// The beams that hold an Isocenter Position of their own: the beams
    /// the shift applies to.
    pub beams: Vec<BeamIsocenter>,
    /// Their isocenters, each once, in the order of first appearance.
    pub isocenters: Vec<[f64; 3]>,
}

/// `file`, as the isocenter shift reads it; or why it cannot be shifted:
/// it is not a photon or electron plan (5.10), holds no Isocenter Position,
/// or holds one that is not three numbers. The plan view's footer asks
/// this of the file it shows.
pub fn plan_isocenters(file: &DicomFile) -> Result<IsocenterView, IsocenterError> {
    if !is_editable(file) {
        return Err(IsocenterError::NotPhotonOrElectron);
    }
    let beams: Vec<BeamIsocenter> = isocenters(file)
        .into_iter()
        .filter(|beam| !beam.points.is_empty())
        .collect();
    if beams.is_empty() {
        return Err(IsocenterError::NoIsocenter);
    }
    if let Some(beam) = beams
        .iter()
        .find(|beam| beam.points.iter().any(|point| point.position.is_none()))
    {
        return Err(IsocenterError::NotANumber(beam.label.clone()));
    }
    Ok(IsocenterView {
        plan_label: plan_name(file),
        isocenters: distinct(&beams),
        beams,
    })
}

impl Workspace {
    /// The open plan `plan`, as the isocenter shift reads it with its
    /// pending edits; or why it cannot be shifted: the plan is not open, or
    /// [`plan_isocenters`] refuses it.
    pub fn isocenter_view(&self, plan: FileId) -> Result<IsocenterView, IsocenterError> {
        let open = self.get(plan).ok_or(IsocenterError::NotOpen)?;
        plan_isocenters(&open.file)
    }

    /// Shifts the isocenter of every beam of the open plan `plan` by
    /// `offset`, (x, y, z) in mm, as one [`CommandKind::ShiftIsocenter`]
    /// command asked for by `source`: see the module documentation.
    /// Refused, with no command made, by [`Workspace::isocenter_view`]; for
    /// an offset that is not three numbers or is (0, 0, 0); and when a
    /// shifted coordinate does not fit in a DS.
    pub fn shift_isocenter(
        &mut self,
        plan: FileId,
        offset: [f64; 3],
        source: Source,
    ) -> Result<&Command, IsocenterError> {
        let view = self.isocenter_view(plan)?;
        if offset.iter().any(|value| !value.is_finite()) {
            return Err(IsocenterError::BadOffset);
        }
        if offset.iter().all(|value| *value == 0.0) {
            return Err(IsocenterError::ZeroShift);
        }
        let file = &self.get(plan).ok_or(IsocenterError::NotOpen)?.file;
        let mut edits = Vec::new();
        for beam in &view.beams {
            for point in &beam.points {
                let position = point
                    .position
                    .ok_or_else(|| IsocenterError::NotANumber(beam.label.clone()))?;
                let text = position_ds(shift(position, offset)?)?;
                let steps = point
                    .point
                    .item_steps(file)
                    .ok_or(IsocenterError::NoIsocenter)?;
                edits.push(Edit::set_value(
                    plan,
                    ElementPath::nested(steps, ISOCENTER_POSITION),
                    text,
                ));
            }
        }
        let title = shift_isocenter_title(&view.plan_label, offset);
        self.apply_titled(CommandKind::ShiftIsocenter, edits, source, Some(title))
            .map_err(IsocenterError::Apply)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::angle_edit::tests::{EMPTY, Point, angle_plan, beam};
    use crate::commands::PlanEffect;
    use crate::references::tests::workspace;
    use crate::rt::tests::file_of;
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::{Element, PathStep, Value};

    const PLAN_CLASS: &[u8] = b"1.2.840.10008.5.1.4.1.1.481.5\0";

    fn ds(value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(ISOCENTER_POSITION, b"DS", &bytes)
    }

    /// A control point holding a gantry angle of 0.
    const GANTRY: Point<'static> = Point {
        gantry: Some("0"),
        ..EMPTY
    };

    /// `beam`, with `isocenters[p]` added to its control point `p` where
    /// given.
    fn with_isocenters(mut beam: Vec<Element>, isocenters: &[Option<&str>]) -> Vec<Element> {
        let points = beam
            .iter_mut()
            .find(|element| element.tag == 0x300A_0111)
            .unwrap();
        let Value::Sequence(sequence) = &mut points.value else {
            panic!("a sequence");
        };
        for (item, isocenter) in sequence.items.iter_mut().zip(isocenters) {
            if let Some(value) = isocenter {
                item.data_set.elements.push(ds(value));
            }
        }
        beam
    }

    /// Beam 1, "A", of three control points, its isocenter on the first
    /// only; beam 2, "B", of two, its isocenter on both, different from
    /// A's.
    pub(crate) fn two_beams(a: &str, b: &str) -> DicomFile {
        angle_plan(
            "1.1",
            vec![
                with_isocenters(
                    beam("1", Some("A"), &[GANTRY, EMPTY, EMPTY]),
                    &[Some(a), None, None],
                ),
                with_isocenters(beam("2", Some("B"), &[GANTRY, EMPTY]), &[Some(b), Some(b)]),
            ],
        )
    }

    fn at(beam: usize, point: usize) -> ElementPath {
        ElementPath::nested(
            vec![
                PathStep {
                    sequence: 0x300A_00B0,
                    item: beam,
                },
                PathStep {
                    sequence: 0x300A_0111,
                    item: point,
                },
            ],
            ISOCENTER_POSITION,
        )
    }

    /// The text at `path` of the first file, without padding.
    fn value(ws: &Workspace, path: &ElementPath) -> Option<String> {
        match &element_at(&ws.files()[0].file, path)?.value {
            Value::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).trim_end().to_owned()),
            other => panic!("not a value: {other:?}"),
        }
    }

    // @req-5.5 @req-5.8 @unit: every own Isocenter Position of every beam
    // moves by the offset, as one command; inherited control points get no
    // element.
    #[test]
    fn a_shift_moves_every_own_isocenter_as_one_command() {
        let mut ws = workspace(vec![two_beams("0\\0\\0", "-10\\25.5\\4")]);
        let plan = ws.files()[0].id;
        let before = ws.files()[0].file.clone();
        let command = ws
            .shift_isocenter(plan, [10.0, -5.0, 20.0], Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::ShiftIsocenter);
        assert_eq!(command.kind.plan_effect(), PlanEffect::Geometry);
        assert_eq!(command.source, Source::User);
        assert_eq!(
            command.description.title,
            "Shift isocenter by (10, −5, 20) mm of \"PLAN\""
        );
        let paths: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
        assert_eq!(paths, [&at(0, 0), &at(1, 0), &at(1, 1)]);
        // The 5.8 scenario: (0, 0, 0) becomes (10, −5, 20).
        assert_eq!(value(&ws, &at(0, 0)).as_deref(), Some("10\\-5\\20"));
        // The second beam keeps its place relative to the first.
        assert_eq!(value(&ws, &at(1, 0)).as_deref(), Some("0\\20.5\\24"));
        assert_eq!(value(&ws, &at(1, 1)).as_deref(), Some("0\\20.5\\24"));
        // The inheriting control points hold no element still.
        assert_eq!(value(&ws, &at(0, 1)), None);
        assert_eq!(value(&ws, &at(0, 2)), None);
        let mut expected = before.clone();
        for (path, text) in [
            (at(0, 0), "10\\-5\\20"),
            (at(1, 0), "0\\20.5\\24"),
            (at(1, 1), "0\\20.5\\24"),
        ] {
            expected.set_value(&path, text.as_bytes().to_vec()).unwrap();
        }
        assert_eq!(ws.files()[0].file, expected, "nothing else changed");
        assert_eq!(ws.pending().len(), 1);
        // One undo puts every isocenter back, byte for byte; redo again.
        ws.undo().unwrap();
        assert_eq!(ws.files()[0].file, before);
        assert!(ws.pending().is_empty());
        ws.redo().unwrap();
        assert_eq!(ws.files()[0].file, expected);
    }

    #[test]
    fn the_view_lists_the_beams_and_each_isocenter_once() {
        let ws = workspace(vec![two_beams("0\\0\\0", "0\\0\\0")]);
        let plan = ws.files()[0].id;
        let view = ws.isocenter_view(plan).unwrap();
        assert_eq!(view.plan_label, "PLAN");
        let labels: Vec<&str> = view.beams.iter().map(|beam| beam.label.as_str()).collect();
        assert_eq!(labels, ["A", "B"]);
        assert_eq!(view.isocenters, [[0.0, 0.0, 0.0]]);
        let ws = workspace(vec![two_beams("1\\2\\3", "-1\\0\\0")]);
        let plan = ws.files()[0].id;
        assert_eq!(
            ws.isocenter_view(plan).unwrap().isocenters,
            [[1.0, 2.0, 3.0], [-1.0, 0.0, 0.0]]
        );
        // A beam with no isocenter of its own is not one the shift applies
        // to; an empty value is no isocenter.
        let ws = workspace(vec![angle_plan(
            "1.1",
            vec![
                beam("1", Some("A"), &[GANTRY]),
                with_isocenters(
                    beam("2", Some("B"), &[GANTRY, EMPTY]),
                    &[Some("5\\5\\5"), Some("")],
                ),
            ],
        )]);
        let view = ws.isocenter_view(ws.files()[0].id).unwrap();
        assert_eq!(view.beams.len(), 1);
        assert_eq!(view.beams[0].label, "B");
        assert_eq!(view.beams[0].points.len(), 1);
    }

    // @req-5.5 @req-5.10 @unit: every refusal leaves nothing pending and
    // the file as it was.
    #[test]
    fn every_refusal_makes_no_command() {
        let ion = file_of(vec![text(
            0x0008_0016,
            b"UI",
            b"1.2.840.10008.5.1.4.1.1.481.8\0",
        )]);
        let brachy = file_of(vec![
            text(0x0008_0016, b"UI", PLAN_CLASS),
            sq(0x300A_0230, vec![vec![]]),
        ]);
        let no_isocenter = angle_plan(
            "1.1",
            vec![beam(
                "1",
                Some("A"),
                &[Point {
                    gantry: Some("0"),
                    ..EMPTY
                }],
            )],
        );
        let shift = [1.0, 0.0, 0.0];
        let cases: Vec<(DicomFile, [f64; 3], IsocenterError)> = vec![
            (ion, shift, IsocenterError::NotPhotonOrElectron),
            (brachy, shift, IsocenterError::NotPhotonOrElectron),
            (no_isocenter, shift, IsocenterError::NoIsocenter),
            (
                two_beams("0\\0\\0", "1\\2"),
                shift,
                IsocenterError::NotANumber("B".to_owned()),
            ),
            (
                two_beams("0\\0\\x", "0\\0\\0"),
                shift,
                IsocenterError::NotANumber("A".to_owned()),
            ),
            (
                two_beams("0\\0\\0", "0\\0\\0"),
                [0.0, -0.0, 0.0],
                IsocenterError::ZeroShift,
            ),
            (
                two_beams("0\\0\\0", "0\\0\\0"),
                [f64::NAN, 1.0, 0.0],
                IsocenterError::BadOffset,
            ),
            (
                two_beams("0\\0\\0", "0\\0\\1234567890123456"),
                [0.0, 0.0, 0.5],
                IsocenterError::DoesNotFit(1234567890123456.5),
            ),
        ];
        for (file, offset, error) in cases {
            let mut ws = workspace(vec![file]);
            let before = ws.files()[0].file.clone();
            let plan = ws.files()[0].id;
            assert_eq!(
                ws.shift_isocenter(plan, offset, Source::User).unwrap_err(),
                error
            );
            assert!(ws.pending().is_empty(), "{error}");
            assert!(!ws.can_undo());
            assert_eq!(ws.files()[0].file, before);
        }
        let mut ws = workspace(vec![two_beams("0\\0\\0", "0\\0\\0")]);
        assert_eq!(
            ws.shift_isocenter(FileId(99), shift, Source::User)
                .unwrap_err(),
            IsocenterError::NotOpen
        );
        assert!(ws.pending().is_empty());
    }

    // @req-5.7 @unit: a shift changes the plan's geometry, so its loaded
    // dose is flagged, and undoing it clears the flag.
    #[test]
    fn a_shift_flags_the_dose_of_its_plan() {
        use crate::stale::tests::dose;
        use crate::stale::{banner_text, stale_doses};
        let mut file = two_beams("0\\0\\0", "0\\0\\0");
        // SOP Instance UID 3.1.
        file.body.elements[1] = text(0x0008_0018, b"UI", b"3.1\0");
        let mut ws = workspace(vec![file, dose("4.1", &["3.1"]), dose("4.2", &["3.2"])]);
        let plan = ws.files()[0].id;
        ws.shift_isocenter(plan, [0.0, 0.0, 2.5], Source::User)
            .unwrap();
        let stale = stale_doses(&ws);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].dose, ws.files()[1].id);
        assert!(stale[0].effects.geometry && !stale[0].effects.mu);
        assert_eq!(
            banner_text(&stale[0]),
            "This dose no longer matches plan \"PLAN\": its geometry has pending edits. \
             It is not recalculated."
        );
        ws.undo().unwrap();
        assert!(stale_doses(&ws).is_empty());
    }

    #[test]
    fn the_title_names_the_offset_and_the_plan() {
        assert_eq!(
            shift_isocenter_title("PELVIS", [2.0, 0.0, -1.5]),
            "Shift isocenter by (2, 0, −1.5) mm of \"PELVIS\""
        );
    }
}
