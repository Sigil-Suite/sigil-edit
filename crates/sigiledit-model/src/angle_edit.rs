// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Gantry, collimator and couch angle edits (requirements 5.5 and 5.9), each
//! as one command.
//!
//! - [`Workspace::set_angle`] sets one angle of one beam of a photon or
//!   electron plan to a new value, wrapped into 0 to 360, on every control
//!   point of the beam that holds its own value for it: one
//!   [`CommandKind::SetAngle`] command, one line per element. A control
//!   point that only inherits the value is given no element. The gantry
//!   angle of an arc is not set this way: it takes a change and a choice.
//! - [`Workspace::edit_arc`] makes a change to an arc beam's gantry angles,
//!   by [`ArcChoice`]: the whole arc, only its start, or only its stop
//!   ([`crate::rt::angle::arc_changes`]). One [`CommandKind::EditArc`]
//!   command. The Gantry Rotation Direction (300A,011F) is never changed.
//!
//! Every check is made before any edit, so a refusal makes no command. Both
//! take no UI type, so the plan view and, later, an agent's tool call them.
//! Their commands change the plan's geometry ([`crate::PlanEffect`]), so a
//! loaded dose of the plan is flagged stale. Nothing is written to disk.

use sigiledit_dicom::{DicomFile, ElementPath};

use crate::commands::{Command, CommandKind, Edit, Source};
use crate::ds::ds_text;
use crate::rt::angle::{Angle, AngleError, ArcChoice, arc_changes, set_changes};
use crate::rt::plan::{Beam, Held, beams, is_editable};
use crate::workspace::{FileId, Workspace};

/// A number in a command's title: its shortest text.
fn number_text(value: f64) -> String {
    format!("{value}")
}

/// A signed change in a title: *+10°*, *−20°*.
pub fn change_text(change: f64) -> String {
    if change < 0.0 {
        format!("−{}°", number_text(-change))
    } else {
        format!("+{}°", number_text(change))
    }
}

/// The title of a [`CommandKind::SetAngle`] command: *Beam "STATIC2"
/// gantry 90° → 45°*.
pub fn set_angle_title(beam: &str, angle: Angle, old: f64, new: f64) -> String {
    format!(
        "Beam \"{beam}\" {} {}° → {}°",
        angle.name(),
        number_text(old),
        number_text(new)
    )
}

/// The title of a [`CommandKind::EditArc`] command: *Beam "ARC1" arc
/// rotated +10°*, *… arc start moved +10°* or *… arc stop moved +10°*.
pub fn edit_arc_title(beam: &str, change: f64, choice: ArcChoice) -> String {
    let what = match choice {
        ArcChoice::WholeArc => "arc rotated",
        ArcChoice::Start => "arc start moved",
        ArcChoice::Stop => "arc stop moved",
    };
    format!("Beam \"{beam}\" {what} {}", change_text(change))
}

/// The elements that set `angle` to each of `changes` in `beam` of `file`,
/// each value written as DS.
fn edits(
    plan: FileId,
    file: &DicomFile,
    beam: &Beam,
    angle: Angle,
    changes: &[(usize, f64)],
) -> Result<Vec<Edit>, AngleError> {
    changes
        .iter()
        .map(|(index, value)| {
            let steps = beam.control_points[*index]
                .path
                .item_steps(file)
                .ok_or(AngleError::NoOwnValue(angle))?;
            let text = ds_text(*value).map_err(|_| AngleError::DoesNotFit(*value))?;
            Ok(Edit::set_value(
                plan,
                ElementPath::nested(steps, angle.tag()),
                text,
            ))
        })
        .collect()
}

impl Workspace {
    /// Beam `beam` (its item of the Beam Sequence, from 0) of the open plan
    /// `plan`, as the plan view reads it, with its pending edits; or why
    /// its angles cannot be edited: the plan is not open, is not a photon or
    /// electron plan (5.10), or has no such beam.
    pub fn angle_beam(&self, plan: FileId, beam: usize) -> Result<Beam, AngleError> {
        let open = self.get(plan).ok_or(AngleError::NotOpen)?;
        if !is_editable(&open.file) {
            return Err(AngleError::NotPhotonOrElectron);
        }
        let mut all = beams(&open.file).beams;
        if beam >= all.len() {
            return Err(AngleError::NoSuchBeam);
        }
        Ok(all.swap_remove(beam))
    }

    /// Sets `angle` of beam `beam` of the open plan `plan` to `value`, as
    /// one [`CommandKind::SetAngle`] command asked for by `source`: see the
    /// module documentation. Refused, with no command made, by
    /// [`Workspace::angle_beam`]; for the gantry angle of an arc; and by
    /// [`set_changes`].
    pub fn set_angle(
        &mut self,
        plan: FileId,
        beam: usize,
        angle: Angle,
        value: f64,
        source: Source,
    ) -> Result<&Command, AngleError> {
        let shown = self.angle_beam(plan, beam)?;
        if angle == Angle::Gantry && shown.is_arc() {
            return Err(AngleError::IsAnArc);
        }
        let held: Vec<&Held<f64>> = shown.control_points.iter().map(|p| angle.held(p)).collect();
        let changes = set_changes(&held, angle, value)?;
        let old = held
            .iter()
            .find_map(|held| match held {
                Held::Own(value) => Some(*value),
                _ => None,
            })
            .unwrap_or_default();
        let new = changes[0].1;
        let file = &self.get(plan).ok_or(AngleError::NotOpen)?.file;
        let edits = edits(plan, file, &shown, angle, &changes)?;
        let title = set_angle_title(&shown.label(), angle, old, new);
        self.apply_titled(CommandKind::SetAngle, edits, source, Some(title))
            .map_err(AngleError::Apply)
    }

    /// Makes `change`, in degrees, to the gantry angles of the arc beam
    /// `beam` of the open plan `plan`, by `choice`, as one
    /// [`CommandKind::EditArc`] command asked for by `source`: see the
    /// module documentation. Refused, with no command made, by
    /// [`Workspace::angle_beam`]; for a beam that is not an arc; and by
    /// [`arc_changes`].
    pub fn edit_arc(
        &mut self,
        plan: FileId,
        beam: usize,
        change: f64,
        choice: ArcChoice,
        source: Source,
    ) -> Result<&Command, AngleError> {
        let shown = self.angle_beam(plan, beam)?;
        if !shown.is_arc() {
            return Err(AngleError::NotAnArc);
        }
        let held: Vec<&Held<f64>> = shown.control_points.iter().map(|p| &p.gantry).collect();
        let changes = arc_changes(&held, change, choice)?;
        let file = &self.get(plan).ok_or(AngleError::NotOpen)?.file;
        let edits = edits(plan, file, &shown, Angle::Gantry, &changes)?;
        let title = edit_arc_title(&shown.label(), change, choice);
        self.apply_titled(CommandKind::EditArc, edits, source, Some(title))
            .map_err(AngleError::Apply)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::PlanEffect;
    use crate::references::tests::workspace;
    use crate::rt::angle::wrap_angle;
    use crate::rt::plan::{GANTRY_ANGLE, GANTRY_ROTATION_DIRECTION};
    use crate::rt::tests::file_of;
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::{Element, PathStep, Value};

    const PLAN_CLASS: &[u8] = b"1.2.840.10008.5.1.4.1.1.481.5\0";

    fn padded(tag: u32, vr: &[u8; 2], value: &str, pad: u8) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(pad);
        }
        text(tag, vr, &bytes)
    }

    fn ds(tag: u32, value: &str) -> Element {
        padded(tag, b"DS", value, b' ')
    }

    /// One control point: its index, then its gantry angle, direction,
    /// collimator and couch angles where given.
    pub(crate) struct Point<'a> {
        pub gantry: Option<&'a str>,
        pub direction: Option<&'a str>,
        pub collimator: Option<&'a str>,
        pub couch: Option<&'a str>,
    }

    pub(crate) const EMPTY: Point<'static> = Point {
        gantry: None,
        direction: None,
        collimator: None,
        couch: None,
    };

    fn point(index: usize, point: &Point) -> Vec<Element> {
        let mut elements = vec![padded(0x300A_0112, b"IS", &index.to_string(), b' ')];
        if let Some(value) = point.gantry {
            elements.push(ds(GANTRY_ANGLE, value));
        }
        if let Some(value) = point.direction {
            elements.push(padded(GANTRY_ROTATION_DIRECTION, b"CS", value, b' '));
        }
        if let Some(value) = point.collimator {
            elements.push(ds(0x300A_0120, value));
        }
        if let Some(value) = point.couch {
            elements.push(ds(0x300A_0122, value));
        }
        elements
    }

    /// A beam numbered `number`, named `name` when given, of `points`.
    pub(crate) fn beam(number: &str, name: Option<&str>, points: &[Point]) -> Vec<Element> {
        let mut elements = vec![padded(0x300A_00C0, b"IS", number, b' ')];
        if let Some(name) = name {
            elements.push(padded(0x300A_00C2, b"LO", name, b' '));
        }
        elements.push(sq(
            0x300A_0111,
            points
                .iter()
                .enumerate()
                .map(|(index, p)| point(index, p))
                .collect(),
        ));
        elements
    }

    /// A photon plan labelled PLAN, with SOP Instance UID `sop`, of
    /// `beams`.
    pub(crate) fn angle_plan(sop: &str, beams: Vec<Vec<Element>>) -> DicomFile {
        file_of(vec![
            text(0x0008_0016, b"UI", PLAN_CLASS),
            padded(0x0008_0018, b"UI", sop, 0),
            text(0x300A_0002, b"SH", b"PLAN"),
            sq(0x300A_00B0, beams),
        ])
    }

    /// An arc of `points` control points, gantry from `start` by `step`
    /// each, `direction` at the first; collimator 30 and couch 0 at the
    /// first only.
    pub(crate) fn arc(
        name: &str,
        start: f64,
        step: f64,
        points: usize,
        direction: &str,
    ) -> Vec<Element> {
        let gantry: Vec<String> = (0..points)
            .map(|i| format!("{}", wrap_angle(start + step * i as f64)))
            .collect();
        let points: Vec<Point> = gantry
            .iter()
            .enumerate()
            .map(|(i, gantry)| Point {
                gantry: Some(gantry),
                direction: (i == 0).then_some(direction),
                collimator: (i == 0).then_some("30"),
                couch: (i == 0).then_some("0"),
            })
            .collect();
        beam("1", Some(name), &points)
    }

    fn at(beam: usize, point: usize, tag: u32) -> ElementPath {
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
            tag,
        )
    }

    /// The text at `path` of the first file, without padding; `None` when
    /// there is no element.
    fn value(ws: &Workspace, path: &ElementPath) -> Option<String> {
        match &element_at(&ws.files()[0].file, path)?.value {
            Value::Bytes(bytes) => Some(
                String::from_utf8_lossy(bytes)
                    .trim_end_matches([' ', '\0'])
                    .to_owned(),
            ),
            other => panic!("not a value: {other:?}"),
        }
    }

    fn gantry(ws: &Workspace, points: usize) -> Vec<String> {
        (0..points)
            .map(|p| value(ws, &at(0, p, GANTRY_ANGLE)).unwrap())
            .collect()
    }

    // @req-5.9 @unit: the three examples of 5.9, as commands on a plan,
    // with control points between the ends; the direction is kept.
    #[test]
    fn the_three_5_9_examples_rotate_the_whole_arc_as_one_command() {
        for (start, step, points, direction, change, new_start, new_stop, title) in [
            (
                181.0,
                2.0,
                180,
                "CW",
                10.0,
                "191",
                "189",
                "Beam \"A\" arc rotated +10°",
            ),
            (
                350.0,
                5.0,
                7,
                "CW",
                15.0,
                "5",
                "35",
                "Beam \"A\" arc rotated +15°",
            ),
            (
                10.0,
                -10.0,
                8,
                "CC",
                -20.0,
                "350",
                "280",
                "Beam \"A\" arc rotated −20°",
            ),
        ] {
            let mut ws = workspace(vec![angle_plan(
                "1.1",
                vec![arc("A", start, step, points, direction)],
            )]);
            let plan = ws.files()[0].id;
            let before = ws.files()[0].file.clone();
            let direction_before =
                element_at(&before, &at(0, 0, GANTRY_ROTATION_DIRECTION)).cloned();
            let command = ws
                .edit_arc(plan, 0, change, ArcChoice::WholeArc, Source::User)
                .unwrap()
                .clone();
            assert_eq!(command.kind, CommandKind::EditArc);
            assert_eq!(command.kind.plan_effect(), PlanEffect::Geometry);
            assert_eq!(command.source, Source::User);
            assert_eq!(command.description.title, title);
            assert_eq!(command.changes.len(), points, "one line per control point");
            let shown = gantry(&ws, points);
            assert_eq!(shown[0], new_start);
            assert_eq!(shown[points - 1], new_stop);
            // The direction element is as it was, byte for byte.
            assert_eq!(
                element_at(&ws.files()[0].file, &at(0, 0, GANTRY_ROTATION_DIRECTION)).cloned(),
                direction_before
            );
            assert_eq!(ws.pending().len(), 1);
            ws.undo().unwrap();
            assert_eq!(ws.files()[0].file, before, "one undo puts every angle back");
            ws.redo().unwrap();
            assert_eq!(gantry(&ws, points)[0], new_start);
        }
    }

    // @req-5.9 @unit
    #[test]
    fn moving_only_the_start_or_stop_leaves_the_rest_as_it_was() {
        for (choice, changed, title) in [
            (ArcChoice::Start, 0, "Beam \"A\" arc start moved +10°"),
            (ArcChoice::Stop, 4, "Beam \"A\" arc stop moved +10°"),
        ] {
            let mut ws = workspace(vec![angle_plan("1.1", vec![arc("A", 181.0, 2.0, 5, "CW")])]);
            let plan = ws.files()[0].id;
            let before = gantry(&ws, 5);
            let direction =
                element_at(&ws.files()[0].file, &at(0, 0, GANTRY_ROTATION_DIRECTION)).cloned();
            let command = ws
                .edit_arc(plan, 0, 10.0, choice, Source::User)
                .unwrap()
                .clone();
            assert_eq!(command.description.title, title);
            assert_eq!(command.changes.len(), 1);
            assert_eq!(command.changes[0].path(), &at(0, changed, GANTRY_ANGLE));
            let after = gantry(&ws, 5);
            for p in 0..5 {
                if p == changed {
                    let old: f64 = before[p].parse().unwrap();
                    assert_eq!(after[p], format!("{}", old + 10.0));
                } else {
                    assert_eq!(after[p], before[p], "control point {p} is untouched");
                }
            }
            assert_eq!(
                element_at(&ws.files()[0].file, &at(0, 0, GANTRY_ROTATION_DIRECTION)).cloned(),
                direction
            );
        }
    }

    // @req-5.5 @unit: a set value goes to every control point that holds
    // its own value, and inherited control points get no element.
    #[test]
    fn a_set_angle_changes_every_own_control_point_and_adds_no_element() {
        let points = [
            Point {
                gantry: Some("90"),
                direction: Some("NONE"),
                collimator: Some("10"),
                couch: Some("350"),
            },
            EMPTY,
            Point {
                collimator: Some("15"),
                ..EMPTY
            },
        ];
        let mut ws = workspace(vec![angle_plan(
            "1.1",
            vec![beam("2", Some("STATIC2"), &points)],
        )]);
        let plan = ws.files()[0].id;
        let before = ws.files()[0].file.clone();
        let command = ws
            .set_angle(plan, 0, Angle::Collimator, 450.0, Source::Agent)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SetAngle);
        assert_eq!(command.kind.plan_effect(), PlanEffect::Geometry);
        assert_eq!(command.source, Source::Agent);
        assert_eq!(
            command.description.title,
            "Beam \"STATIC2\" collimator 10° → 90°"
        );
        let paths: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
        assert_eq!(paths, [&at(0, 0, 0x300A_0120), &at(0, 2, 0x300A_0120)]);
        assert_eq!(value(&ws, &at(0, 0, 0x300A_0120)).as_deref(), Some("90"));
        assert_eq!(value(&ws, &at(0, 2, 0x300A_0120)).as_deref(), Some("90"));
        // The inheriting control point holds no element still.
        assert_eq!(value(&ws, &at(0, 1, 0x300A_0120)), None);
        let mut expected = before.clone();
        for path in [at(0, 0, 0x300A_0120), at(0, 2, 0x300A_0120)] {
            expected.set_value(&path, b"90".to_vec()).unwrap();
        }
        assert_eq!(ws.files()[0].file, expected, "nothing else changed");
        ws.undo().unwrap();
        assert_eq!(ws.files()[0].file, before);
        assert!(ws.pending().is_empty());

        // Gantry and couch of a static beam, wrapped.
        let command = ws
            .set_angle(plan, 0, Angle::Gantry, -45.0, Source::User)
            .unwrap();
        assert_eq!(
            command.description.title,
            "Beam \"STATIC2\" gantry 90° → 315°"
        );
        assert_eq!(value(&ws, &at(0, 0, GANTRY_ANGLE)).as_deref(), Some("315"));
        let command = ws
            .set_angle(plan, 0, Angle::Couch, 360.0, Source::User)
            .unwrap();
        assert_eq!(
            command.description.title,
            "Beam \"STATIC2\" couch 350° → 0°"
        );
        assert_eq!(value(&ws, &at(0, 0, 0x300A_0122)).as_deref(), Some("0"));
        assert_eq!(ws.pending().len(), 2);
    }

    #[test]
    fn a_beam_without_a_name_is_titled_by_its_number() {
        let points = [Point {
            gantry: Some("0"),
            ..EMPTY
        }];
        let mut ws = workspace(vec![angle_plan("1.1", vec![beam("7", None, &points)])]);
        let plan = ws.files()[0].id;
        let command = ws
            .set_angle(plan, 0, Angle::Gantry, 90.5, Source::User)
            .unwrap();
        assert_eq!(command.description.title, "Beam \"7\" gantry 0° → 90.5°");
    }

    /// One try at an edit on a plan.
    type Attempt = Box<dyn Fn(&mut Workspace, FileId) -> Result<(), AngleError>>;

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
        let arc_plan = || angle_plan("1.1", vec![arc("A", 181.0, 2.0, 3, "CW")]);
        let static_plan = || {
            angle_plan(
                "1.1",
                vec![beam(
                    "1",
                    Some("S"),
                    &[
                        Point {
                            gantry: Some("90"),
                            direction: Some("NONE"),
                            ..EMPTY
                        },
                        EMPTY,
                    ],
                )],
            )
        };
        let inherits_ends = || {
            angle_plan(
                "1.1",
                vec![beam(
                    "1",
                    Some("A"),
                    &[
                        Point {
                            direction: Some("CW"),
                            ..EMPTY
                        },
                        Point {
                            gantry: Some("10"),
                            ..EMPTY
                        },
                        EMPTY,
                    ],
                )],
            )
        };
        let set = |angle: Angle, value: f64| -> Attempt {
            Box::new(move |ws: &mut Workspace, plan| {
                ws.set_angle(plan, 0, angle, value, Source::User)
                    .map(|_| ())
            })
        };
        let arc_edit = |change: f64, choice: ArcChoice| -> Attempt {
            Box::new(move |ws: &mut Workspace, plan| {
                ws.edit_arc(plan, 0, change, choice, Source::User)
                    .map(|_| ())
            })
        };
        let other_beam = |ws: &mut Workspace, plan| {
            ws.set_angle(plan, 1, Angle::Couch, 5.0, Source::User)
                .map(|_| ())
        };
        let cases: Vec<(DicomFile, Attempt, AngleError)> = vec![
            (
                ion.clone(),
                set(Angle::Collimator, 5.0),
                AngleError::NotPhotonOrElectron,
            ),
            (
                brachy.clone(),
                set(Angle::Couch, 5.0),
                AngleError::NotPhotonOrElectron,
            ),
            (
                ion,
                arc_edit(10.0, ArcChoice::WholeArc),
                AngleError::NotPhotonOrElectron,
            ),
            (
                brachy,
                arc_edit(10.0, ArcChoice::Start),
                AngleError::NotPhotonOrElectron,
            ),
            (static_plan(), Box::new(other_beam), AngleError::NoSuchBeam),
            (
                static_plan(),
                set(Angle::Gantry, f64::NAN),
                AngleError::BadAngle,
            ),
            (
                static_plan(),
                set(Angle::Gantry, f64::INFINITY),
                AngleError::BadAngle,
            ),
            (
                static_plan(),
                set(Angle::Gantry, 450.0),
                AngleError::Unchanged(Angle::Gantry),
            ),
            (
                static_plan(),
                set(Angle::Couch, 10.0),
                AngleError::NoOwnValue(Angle::Couch),
            ),
            (
                static_plan(),
                arc_edit(10.0, ArcChoice::WholeArc),
                AngleError::NotAnArc,
            ),
            (arc_plan(), set(Angle::Gantry, 10.0), AngleError::IsAnArc),
            (
                arc_plan(),
                arc_edit(0.0, ArcChoice::WholeArc),
                AngleError::ZeroChange,
            ),
            (
                arc_plan(),
                arc_edit(-360.0, ArcChoice::Stop),
                AngleError::ChangeTooLarge,
            ),
            (
                arc_plan(),
                arc_edit(370.0, ArcChoice::WholeArc),
                AngleError::ChangeTooLarge,
            ),
            (
                arc_plan(),
                arc_edit(f64::NAN, ArcChoice::Start),
                AngleError::BadChange,
            ),
            (
                inherits_ends(),
                arc_edit(5.0, ArcChoice::Start),
                AngleError::NoOwnStart,
            ),
            (
                inherits_ends(),
                arc_edit(5.0, ArcChoice::Stop),
                AngleError::NoOwnStop,
            ),
        ];
        for (file, attempt, error) in cases {
            let mut ws = workspace(vec![file]);
            let before = ws.files()[0].file.clone();
            let plan = ws.files()[0].id;
            assert_eq!(attempt(&mut ws, plan).unwrap_err(), error);
            assert!(ws.pending().is_empty(), "{error}");
            assert!(!ws.can_undo());
            assert_eq!(ws.files()[0].file, before);
        }
        let mut ws = workspace(vec![arc_plan()]);
        assert_eq!(
            ws.edit_arc(FileId(99), 0, 10.0, ArcChoice::WholeArc, Source::User)
                .unwrap_err(),
            AngleError::NotOpen
        );
        assert_eq!(
            ws.set_angle(FileId(99), 0, Angle::Couch, 10.0, Source::User)
                .unwrap_err(),
            AngleError::NotOpen
        );
        // The collimator and couch of an arc are set directly.
        let plan = ws.files()[0].id;
        assert!(
            ws.set_angle(plan, 0, Angle::Couch, 10.0, Source::User)
                .is_ok()
        );
    }

    // @req-5.7 @unit: an angle edit changes the plan's geometry, so its
    // loaded dose is flagged, and undoing it clears the flag.
    #[test]
    fn an_angle_edit_flags_the_dose_of_its_plan() {
        use crate::stale::tests::dose;
        use crate::stale::{banner_text, stale_doses};
        let mut ws = workspace(vec![
            angle_plan("3.1", vec![arc("A", 181.0, 2.0, 3, "CW")]),
            dose("4.1", &["3.1"]),
        ]);
        let plan = ws.files()[0].id;
        assert!(stale_doses(&ws).is_empty());
        ws.edit_arc(plan, 0, 10.0, ArcChoice::WholeArc, Source::User)
            .unwrap();
        let stale = stale_doses(&ws);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].plan, plan);
        assert!(stale[0].effects.geometry && !stale[0].effects.mu);
        assert_eq!(
            banner_text(&stale[0]),
            "This dose no longer matches plan \"PLAN\": its geometry has pending edits. \
             It is not recalculated."
        );
        ws.undo().unwrap();
        assert!(stale_doses(&ws).is_empty());
        ws.set_angle(plan, 0, Angle::Couch, 90.0, Source::User)
            .unwrap();
        assert_eq!(stale_doses(&ws).len(), 1);
    }

    #[test]
    fn titles_say_the_change() {
        assert_eq!(change_text(10.0), "+10°");
        assert_eq!(change_text(-20.5), "−20.5°");
        assert_eq!(
            edit_arc_title("ARC1", -5.0, ArcChoice::Stop),
            "Beam \"ARC1\" arc stop moved −5°"
        );
        assert_eq!(
            set_angle_title("B", Angle::Couch, 0.0, 90.0),
            "Beam \"B\" couch 0° → 90°"
        );
    }
}
