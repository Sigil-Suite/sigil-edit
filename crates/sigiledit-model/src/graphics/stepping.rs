// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Control-point stepping (requirement 11.11, SE-77), as pure rules: the
//! selected beam's Previous and Next control point, and what is in force
//! there. The Graphics tab steps with it, and the beam's-eye view (SE-78)
//! reuses it.
//!
//! - [`step`]: the selection one control point back or on, in the same
//!   beam. It stops at the first and the last control point, never
//!   wrapping; a beam of fewer than two control points, or no beam
//!   selected, does not step. A control point past the beam's last counts
//!   as its last.
//! - [`Stepper`]: whether the stepper takes clicks, whether each way can
//!   step, and its label, *Control point 3 / 90*.
//! - [`values_at`] and [`readout`]: the gantry, collimator and couch angles,
//!   the jaws and the MLC in force at a control point, held there or by an
//!   earlier one ([`PointGeometry`] holds them, resolved by
//!   [`crate::rt::plan`]), and the text the stepper shows of them; *—* for
//!   one that no control point up to it holds.
//!
//! Stepping only changes what is shown and selected: nothing here changes a
//! file.

use super::beam_geometry::{PlanBeam, PointGeometry};
use super::beams::BeamSelection;
use super::format_number;

/// Which way to step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// To the control point before.
    Previous,
    /// To the control point after.
    Next,
}

/// The selection one control point from `current` in `direction`, among
/// `beams`, the plan's: see the module description. `None` when it does not
/// step.
pub fn step(
    beams: &[PlanBeam],
    current: Option<BeamSelection>,
    direction: Direction,
) -> Option<BeamSelection> {
    let current = current?;
    let count = beams.get(current.beam)?.points.len();
    if count < 2 {
        return None;
    }
    let at = current.control_point.min(count - 1);
    let control_point = match direction {
        Direction::Previous => at.checked_sub(1)?,
        Direction::Next => Some(at + 1).filter(|next| *next < count)?,
    };
    Some(BeamSelection {
        beam: current.beam,
        control_point,
    })
}

/// The stepper as it shows for a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stepper {
    /// Whether it takes clicks: a beam of two control points or more is
    /// selected.
    pub enabled: bool,
    /// Whether *Previous* steps.
    pub can_previous: bool,
    /// Whether *Next* steps.
    pub can_next: bool,
    /// The control point shown, from 0, when a beam with control points is
    /// selected.
    pub index: Option<usize>,
    /// How many control points the beam selected has.
    pub count: usize,
}

impl Stepper {
    /// The stepper for `selection` among `beams`, the plan's.
    pub fn of(beams: &[PlanBeam], selection: Option<BeamSelection>) -> Self {
        let Some((selection, beam)) =
            selection.and_then(|selection| Some((selection, beams.get(selection.beam)?)))
        else {
            return Stepper::default();
        };
        let count = beam.points.len();
        Stepper {
            enabled: count >= 2,
            can_previous: step(beams, Some(selection), Direction::Previous).is_some(),
            can_next: step(beams, Some(selection), Direction::Next).is_some(),
            index: (count > 0).then(|| selection.control_point.min(count - 1)),
            count,
        }
    }

    /// Its label: *Control point 3 / 90*; *Control point — / —* with no
    /// control point to show.
    pub fn label(&self) -> String {
        match self.index {
            Some(index) => format!("Control point {} / {}", index + 1, self.count),
            None => "Control point \u{2014} / \u{2014}".to_owned(),
        }
    }
}

/// The values in force at one control point, for display.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointValues {
    /// Gantry Angle (300A,011E), in degrees.
    pub gantry: Option<f64>,
    /// Beam Limiting Device Angle (300A,0120), in degrees.
    pub collimator: Option<f64>,
    /// Patient Support Angle (300A,0122), in degrees.
    pub couch: Option<f64>,
    /// The jaws X1, X2, Y1 and Y2, in mm; `None` unless all four are held.
    pub jaws: Option<[f64; 4]>,
    /// The MLC's leaf positions, in mm: bank A, then bank B.
    pub mlc: Option<Vec<f64>>,
}

impl From<&PointGeometry> for PointValues {
    fn from(point: &PointGeometry) -> Self {
        PointValues {
            gantry: point.held.gantry,
            collimator: point.held.collimator,
            couch: point.held.couch,
            jaws: point.jaws,
            mlc: point.mlc.clone(),
        }
    }
}

/// The values in force at control point `index` of `beam`; `None` past its
/// last.
pub fn values_at(beam: &PlanBeam, index: usize) -> Option<PointValues> {
    beam.points.get(index).map(PointValues::from)
}

/// What the stepper shows of a control point's values, a line each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readout {
    /// *Gantry 183.0° · Coll 30.0° · Couch 0.0°*.
    pub angles: String,
    /// *Jaws X −50.0 / 50.0 · Y −60.0 / 60.0*.
    pub jaws: String,
    /// *MLC 20 pairs · 16 open · widest 12.5 mm*.
    pub mlc: String,
}

/// `value` in degrees, *183.0°*, or *—*.
fn angle(value: Option<f64>) -> String {
    value.map_or_else(
        || "\u{2014}".to_owned(),
        |v| format!("{}°", format_number(v, 1)),
    )
}

/// The text the stepper shows of `values`: see [`Readout`].
pub fn readout(values: &PointValues) -> Readout {
    let angles = format!(
        "Gantry {} \u{00B7} Coll {} \u{00B7} Couch {}",
        angle(values.gantry),
        angle(values.collimator),
        angle(values.couch)
    );
    let jaws = values.jaws.map_or_else(
        || "Jaws \u{2014}".to_owned(),
        |[x1, x2, y1, y2]| {
            let mm = |v: f64| format_number(v, 1);
            format!(
                "Jaws X {} / {} \u{00B7} Y {} / {}",
                mm(x1),
                mm(x2),
                mm(y1),
                mm(y2)
            )
        },
    );
    Readout {
        angles,
        jaws,
        mlc: mlc_text(values.mlc.as_deref()),
    }
}

/// An MLC's summary: its leaf pairs, how many are open (bank B's leaf past
/// bank A's), and the widest opening; *MLC —* without one.
fn mlc_text(leaves: Option<&[f64]>) -> String {
    let Some(leaves) = leaves.filter(|leaves| leaves.len() >= 2) else {
        return "MLC \u{2014}".to_owned();
    };
    let pairs = leaves.len() / 2;
    let (a, b) = leaves.split_at(pairs);
    let gaps: Vec<f64> = a.iter().zip(b).map(|(a, b)| b - a).collect();
    let open = gaps.iter().filter(|gap| **gap > 0.0).count();
    let widest = gaps.iter().copied().fold(0.0_f64, f64::max);
    let noun = if pairs == 1 { "pair" } else { "pairs" };
    if open == 0 {
        format!("MLC {pairs} {noun} \u{00B7} all closed")
    } else {
        format!(
            "MLC {pairs} {noun} \u{00B7} {open} open \u{00B7} widest {} mm",
            format_number(widest, 1)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::beam_geometry::plan_beams;
    use crate::graphics::beam_geometry::tests::{jaws, plan_file, point};

    /// A plan of `counts.len()` beams, beam `i` of `counts[i]` control
    /// points at gantry 0, 10, 20…
    fn beams_of(counts: &[usize]) -> Vec<PlanBeam> {
        let gantry: Vec<String> = (0..10).map(|i| (10 * i).to_string()).collect();
        plan_beams(&plan_file(
            counts
                .iter()
                .map(|count| {
                    (
                        "B",
                        (0..*count)
                            .map(|i| point(Some(gantry[i].as_str()), None, Some("0"), None))
                            .collect(),
                    )
                })
                .collect(),
        ))
    }

    fn at(beam: usize, control_point: usize) -> Option<BeamSelection> {
        Some(BeamSelection {
            beam,
            control_point,
        })
    }

    #[test]
    fn next_and_previous_move_by_one_in_the_same_beam() {
        let beams = beams_of(&[2, 4]);
        assert_eq!(step(&beams, at(1, 1), Direction::Next), at(1, 2));
        assert_eq!(step(&beams, at(1, 1), Direction::Previous), at(1, 0));
        assert_eq!(step(&beams, at(0, 0), Direction::Next), at(0, 1));
    }

    #[test]
    fn stepping_stops_at_the_first_and_last_control_point() {
        let beams = beams_of(&[4]);
        assert_eq!(step(&beams, at(0, 0), Direction::Previous), None);
        assert_eq!(step(&beams, at(0, 3), Direction::Next), None, "no wrap");
        let first = Stepper::of(&beams, at(0, 0));
        assert!(first.enabled && !first.can_previous && first.can_next);
        let last = Stepper::of(&beams, at(0, 3));
        assert!(last.enabled && last.can_previous && !last.can_next);
        let middle = Stepper::of(&beams, at(0, 1));
        assert!(middle.can_previous && middle.can_next);
    }

    #[test]
    fn one_point_no_points_no_beam_or_no_selection_is_disabled() {
        let beams = beams_of(&[1, 0, 3]);
        for selection in [at(0, 0), at(1, 0), at(7, 0), None] {
            let stepper = Stepper::of(&beams, selection);
            assert!(
                !stepper.enabled && !stepper.can_previous && !stepper.can_next,
                "{selection:?}"
            );
            for direction in [Direction::Previous, Direction::Next] {
                assert_eq!(step(&beams, selection, direction), None);
            }
        }
        assert_eq!(Stepper::of(&beams, at(0, 0)).label(), "Control point 1 / 1");
        assert_eq!(
            Stepper::of(&beams, at(1, 0)).label(),
            "Control point \u{2014} / \u{2014}"
        );
        assert_eq!(
            Stepper::of(&beams, None).label(),
            "Control point \u{2014} / \u{2014}"
        );
    }

    #[test]
    fn a_selection_past_the_end_counts_as_the_last() {
        let beams = beams_of(&[3]);
        assert_eq!(step(&beams, at(0, 9), Direction::Previous), at(0, 1));
        assert_eq!(step(&beams, at(0, 9), Direction::Next), None);
        let stepper = Stepper::of(&beams, at(0, 9));
        assert_eq!(stepper.index, Some(2));
        assert!(stepper.can_previous && !stepper.can_next);
    }

    #[test]
    fn the_label_counts_from_one() {
        let stepper = Stepper {
            enabled: true,
            can_previous: true,
            can_next: true,
            index: Some(2),
            count: 90,
        };
        assert_eq!(stepper.label(), "Control point 3 / 90");
        assert_eq!(
            Stepper::of(&beams_of(&[4]), at(0, 0)).label(),
            "Control point 1 / 4"
        );
    }

    // The values in force: held at a control point, or inherited from an
    // earlier one, as the plan resolves them.
    #[test]
    fn a_control_point_that_holds_nothing_shows_the_earlier_values() {
        let mut first = point(Some("181"), Some("30"), Some("0"), Some("0\\0\\0"));
        first.push(jaws(&[
            ("ASYMX", "-50\\50"),
            ("ASYMY", "-60\\60"),
            ("MLCX", "-5\\0\\0\\5\\12.5\\0"),
        ]));
        let mut third = point(Some("185"), None, None, None);
        third.push(jaws(&[("ASYMY", "-40\\40")]));
        let beams = plan_beams(&plan_file(vec![(
            "ARC",
            vec![first, point(None, None, None, None), third],
        )]));
        let beam = &beams[0];
        let held = PointValues {
            gantry: Some(181.0),
            collimator: Some(30.0),
            couch: Some(0.0),
            jaws: Some([-50.0, 50.0, -60.0, 60.0]),
            mlc: Some(vec![-5.0, 0.0, 0.0, 5.0, 12.5, 0.0]),
        };
        assert_eq!(values_at(beam, 0), Some(held.clone()));
        // The second holds nothing: every value is the first's.
        assert_eq!(values_at(beam, 1), Some(held.clone()));
        // The third holds its gantry and Y jaws; X, the MLC and the other
        // angles are inherited.
        assert_eq!(
            values_at(beam, 2),
            Some(PointValues {
                gantry: Some(185.0),
                jaws: Some([-50.0, 50.0, -40.0, 40.0]),
                ..held.clone()
            })
        );
        assert_eq!(values_at(beam, 3), None);
        let text = readout(&values_at(beam, 2).unwrap());
        assert_eq!(
            text.angles,
            "Gantry 185.0° \u{00B7} Coll 30.0° \u{00B7} Couch 0.0°"
        );
        assert_eq!(
            text.jaws,
            "Jaws X \u{2212}50.0 / 50.0 \u{00B7} Y \u{2212}40.0 / 40.0"
        );
        // Pairs (−5, 5) and (0, 12.5) open, (0, 0) closed.
        assert_eq!(
            text.mlc,
            "MLC 3 pairs \u{00B7} 2 open \u{00B7} widest 12.5 mm"
        );
    }

    #[test]
    fn a_value_no_control_point_holds_shows_a_dash() {
        let text = readout(&PointValues::default());
        assert_eq!(
            text.angles,
            "Gantry \u{2014} \u{00B7} Coll \u{2014} \u{00B7} Couch \u{2014}"
        );
        assert_eq!(text.jaws, "Jaws \u{2014}");
        assert_eq!(text.mlc, "MLC \u{2014}");
        let closed = readout(&PointValues {
            mlc: Some(vec![1.0, 1.0]),
            ..PointValues::default()
        });
        assert_eq!(closed.mlc, "MLC 1 pair \u{00B7} all closed");
    }
}
