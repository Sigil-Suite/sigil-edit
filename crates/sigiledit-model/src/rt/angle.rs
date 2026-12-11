// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A beam's gantry, collimator and couch angles, as the angle edits change
//! them (requirements 5.5 and 5.9). Pure functions: the command's builder
//! ([`crate::angle_edit`]) and the plan view's dialog both use them, so
//! what the dialog shows is what the command does.
//!
//! - [`wrap_angle`]: an angle wrapped into 0 to 360, 360 written as 0, and
//!   rounded to 6 decimal places so that a sum such as 0.1 + 0.2 is written
//!   as 0.3.
//! - [`set_changes`]: a new value for one angle of a beam, set on every
//!   control point that holds its own value for it ([`Held::Own`]). A
//!   control point that only inherits the value is given no element.
//! - [`arc_changes`]: a change to an arc's gantry angles, by [`ArcChoice`]:
//!   added to every control point that holds its own gantry angle, or to
//!   the first control point only, or to the last only. Each result is
//!   wrapped. The Gantry Rotation Direction (300A,011F) is never changed,
//!   so the arc keeps its direction.
//! - [`ends_after`]: an arc's start and stop angles in force once the
//!   changes are made, for the dialog's preview.

use std::fmt;

use super::plan::{COLLIMATOR_ANGLE, COUCH_ANGLE, ControlPoint, GANTRY_ANGLE, Held};
use crate::commands::ApplyError;

/// One of a beam's three angles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Angle {
    /// Gantry Angle (300A,011E).
    Gantry,
    /// Beam Limiting Device Angle (300A,0120).
    Collimator,
    /// Patient Support Angle (300A,0122).
    Couch,
}

impl Angle {
    /// The tag of the angle in a control point.
    pub fn tag(self) -> u32 {
        match self {
            Angle::Gantry => GANTRY_ANGLE,
            Angle::Collimator => COLLIMATOR_ANGLE,
            Angle::Couch => COUCH_ANGLE,
        }
    }

    /// The angle as a title or message names it: *gantry*, *collimator* or
    /// *couch*.
    pub fn name(self) -> &'static str {
        match self {
            Angle::Gantry => "gantry",
            Angle::Collimator => "collimator",
            Angle::Couch => "couch",
        }
    }

    /// The angle at `point`: its own value, the one in force, or none.
    pub fn held(self, point: &ControlPoint) -> &Held<f64> {
        match self {
            Angle::Gantry => &point.gantry,
            Angle::Collimator => &point.collimator,
            Angle::Couch => &point.couch,
        }
    }
}

/// How a gantry change is made on an arc (5.9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ArcChoice {
    /// Rotate the whole arc: the change is added to every control point
    /// that holds its own gantry angle. The default.
    #[default]
    WholeArc,
    /// Move only the start: the first control point only.
    Start,
    /// Move only the stop: the last control point only.
    Stop,
}

/// Why an angle edit is not made. Nothing changed. Its text is the message
/// the user sees.
#[derive(Clone, Debug, PartialEq)]
pub enum AngleError {
    /// The plan is not open.
    NotOpen,
    /// The plan is not a photon or electron plan (5.10).
    NotPhotonOrElectron,
    /// The beam asked for is not one of the plan's.
    NoSuchBeam,
    /// No control point of the beam holds its own value for the angle.
    NoOwnValue(Angle),
    /// The arc's first control point holds no gantry angle of its own.
    NoOwnStart,
    /// The arc's last control point holds no gantry angle of its own.
    NoOwnStop,
    /// The new angle is not a number.
    BadAngle,
    /// The change is not a number.
    BadChange,
    /// The change is 0.
    ZeroChange,
    /// The change is a whole turn, 360°, or more, either way: it would be
    /// made wrapped, but titled as typed.
    ChangeTooLarge,
    /// Every control point that holds the angle already holds the new
    /// value.
    Unchanged(Angle),
    /// An arc choice was asked of a beam that is not an arc.
    NotAnArc,
    /// The gantry angle of an arc was asked to be set to one value: an arc
    /// takes a change and a choice (5.9).
    IsAnArc,
    /// An angle does not fit in a DS of 16 characters.
    DoesNotFit(f64),
    /// The command layer refused the edits.
    Apply(ApplyError),
}

impl fmt::Display for AngleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AngleError::NotOpen => f.write_str("The plan is not open."),
            AngleError::NotPhotonOrElectron => {
                f.write_str("Angle edits are offered for photon and electron plans only.")
            }
            AngleError::NoSuchBeam => f.write_str("The plan has no such beam."),
            AngleError::NoOwnValue(angle) => write!(
                f,
                "No control point of this beam holds a {} angle of its own to change.",
                angle.name()
            ),
            AngleError::NoOwnStart => {
                f.write_str("The arc's first control point holds no gantry angle of its own.")
            }
            AngleError::NoOwnStop => {
                f.write_str("The arc's last control point holds no gantry angle of its own.")
            }
            AngleError::BadAngle => f.write_str("Enter an angle in degrees."),
            AngleError::BadChange => f.write_str("Enter a change in degrees."),
            AngleError::ZeroChange => f.write_str("Enter a change other than 0°."),
            AngleError::ChangeTooLarge => {
                f.write_str("Enter a change of less than 360° either way.")
            }
            AngleError::Unchanged(angle) => {
                write!(
                    f,
                    "The beam's {} angle is already that value.",
                    angle.name()
                )
            }
            AngleError::NotAnArc => {
                f.write_str("This beam is not an arc: set its gantry angle directly.")
            }
            AngleError::IsAnArc => f.write_str(
                "This beam is an arc: rotate it, or move its start or its stop, instead.",
            ),
            AngleError::DoesNotFit(value) => write!(
                f,
                "{value}° does not fit in a Decimal String of 16 characters."
            ),
            AngleError::Apply(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AngleError {}

/// `value` wrapped into 0 to 360 (360 itself is 0), rounded to 6 decimal
/// places. Not a number stays not a number.
pub fn wrap_angle(value: f64) -> f64 {
    let wrapped = value.rem_euclid(360.0);
    let rounded = (wrapped * 1e6).round() / 1e6;
    // No 360, and no -0.
    if rounded >= 360.0 || rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// The control points of `held`, one angle of a beam in order, that hold
/// their own value, each with it.
fn own(held: &[&Held<f64>]) -> Vec<(usize, f64)> {
    held.iter()
        .enumerate()
        .filter_map(|(index, held)| match held {
            Held::Own(value) => Some((index, *value)),
            _ => None,
        })
        .collect()
}

/// The new value of `angle` at each control point that changes when it is
/// set to `value`: every control point of `held` that holds its own value,
/// with `value` wrapped. Refused when `value` is not a number, when no
/// control point holds its own value, or when every one already holds the
/// new value.
pub fn set_changes(
    held: &[&Held<f64>],
    angle: Angle,
    value: f64,
) -> Result<Vec<(usize, f64)>, AngleError> {
    if !value.is_finite() {
        return Err(AngleError::BadAngle);
    }
    let value = wrap_angle(value);
    let own = own(held);
    if own.is_empty() {
        return Err(AngleError::NoOwnValue(angle));
    }
    if own.iter().all(|(_, old)| *old == value) {
        return Err(AngleError::Unchanged(angle));
    }
    Ok(own.into_iter().map(|(index, _)| (index, value)).collect())
}

/// The new gantry angle at each control point that changes when `change`
/// is made to the arc whose gantry angles are `held`, by `choice`: see the
/// module documentation. Refused when `change` is not a number, is 360° or
/// more either way, or is 0, and when the control point or points it is
/// made to hold no gantry angle of their own.
pub fn arc_changes(
    held: &[&Held<f64>],
    change: f64,
    choice: ArcChoice,
) -> Result<Vec<(usize, f64)>, AngleError> {
    if !change.is_finite() {
        return Err(AngleError::BadChange);
    }
    if change.abs() >= 360.0 {
        return Err(AngleError::ChangeTooLarge);
    }
    if wrap_angle(change) == 0.0 {
        return Err(AngleError::ZeroChange);
    }
    let moved = |index: usize, missing: AngleError| match held.get(index) {
        Some(Held::Own(value)) => Ok(vec![(index, wrap_angle(value + change))]),
        _ => Err(missing),
    };
    match choice {
        ArcChoice::WholeArc => {
            let own = own(held);
            if own.is_empty() {
                return Err(AngleError::NoOwnValue(Angle::Gantry));
            }
            Ok(own
                .into_iter()
                .map(|(index, value)| (index, wrap_angle(value + change)))
                .collect())
        }
        ArcChoice::Start => moved(0, AngleError::NoOwnStart),
        ArcChoice::Stop => moved(held.len().saturating_sub(1), AngleError::NoOwnStop),
    }
}

/// The angles in force at the first and the last control point of `held`
/// once `changes` are made: a control point that inherits takes the value
/// of the nearest earlier one, changed or not.
pub fn ends_after(held: &[&Held<f64>], changes: &[(usize, f64)]) -> (Option<f64>, Option<f64>) {
    let mut in_force = None;
    let mut first = None;
    for (index, held) in held.iter().enumerate() {
        if let Some((_, new)) = changes.iter().find(|(at, _)| *at == index) {
            in_force = Some(*new);
        } else if let Held::Own(value) = held {
            in_force = Some(*value);
        }
        if index == 0 {
            first = in_force;
        }
    }
    (first, in_force)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs(held: &[Held<f64>]) -> Vec<&Held<f64>> {
        held.iter().collect()
    }

    /// An arc of `points` control points from `start`, each `step` degrees
    /// on, wrapped, every one holding its own gantry angle.
    fn arc(start: f64, step: f64, points: usize) -> Vec<Held<f64>> {
        (0..points)
            .map(|i| Held::Own(wrap_angle(start + step * i as f64)))
            .collect()
    }

    // @req-5.9 @unit
    #[test]
    fn angles_wrap_into_0_to_360() {
        assert_eq!(wrap_angle(0.0), 0.0);
        assert_eq!(wrap_angle(-0.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(wrap_angle(360.0), 0.0);
        assert_eq!(wrap_angle(720.0), 0.0);
        assert_eq!(wrap_angle(359.5), 359.5);
        assert_eq!(wrap_angle(361.0), 1.0);
        assert_eq!(wrap_angle(-10.0), 350.0);
        assert_eq!(wrap_angle(-370.0), 350.0);
        assert_eq!(wrap_angle(1085.25), 5.25);
        // Rounding noise is cleaned, and a value just under 360 is 0.
        assert_eq!(wrap_angle(0.1 + 0.2), 0.3);
        assert_eq!(wrap_angle(359.999_999_9), 0.0);
        assert_eq!(wrap_angle(-1e-12), 0.0);
        assert!(wrap_angle(f64::NAN).is_nan());
    }

    // @req-5.9 @unit: the three examples of 5.9, each over an arc with
    // control points between its ends.
    #[test]
    fn the_three_5_9_examples_rotate_the_whole_arc() {
        for (start, stop, step, points, change, new_start, new_stop) in [
            // 181 to 179 clockwise, +10.
            (181.0, 179.0, 2.0, 180, 10.0, 191.0, 189.0),
            // 350 to 20 clockwise, +15.
            (350.0, 20.0, 5.0, 7, 15.0, 5.0, 35.0),
            // 10 to 300 counter-clockwise, −20.
            (10.0, 300.0, -10.0, 8, -20.0, 350.0, 280.0),
        ] {
            let held = arc(start, step, points);
            assert_eq!(held.first(), Some(&Held::Own(start)));
            assert_eq!(held.last(), Some(&Held::Own(stop)));
            let changes = arc_changes(&refs(&held), change, ArcChoice::WholeArc).unwrap();
            assert_eq!(changes.len(), points, "every control point");
            assert_eq!(changes[0], (0, new_start));
            assert_eq!(changes[points - 1], (points - 1, new_stop));
            for (index, new) in &changes {
                assert_eq!(*new, wrap_angle(held[*index].value().unwrap() + change));
                assert!((0.0..360.0).contains(new));
            }
            assert_eq!(
                ends_after(&refs(&held), &changes),
                (Some(new_start), Some(new_stop))
            );
        }
    }

    // @req-5.9 @unit: both directions across 0°: clockwise up past 360,
    // counter-clockwise down past 0.
    #[test]
    fn a_rotation_wraps_across_0_in_both_directions() {
        let clockwise = arc(340.0, 10.0, 4); // 340, 350, 0, 10
        let changes = arc_changes(&refs(&clockwise), 25.0, ArcChoice::WholeArc).unwrap();
        assert_eq!(changes, [(0, 5.0), (1, 15.0), (2, 25.0), (3, 35.0)]);
        let counter = arc(20.0, -10.0, 4); // 20, 10, 0, 350
        let changes = arc_changes(&refs(&counter), -25.0, ArcChoice::WholeArc).unwrap();
        assert_eq!(changes, [(0, 355.0), (1, 345.0), (2, 335.0), (3, 325.0)]);
        // A change of just under one turn.
        let changes = arc_changes(&refs(&counter), 359.5, ArcChoice::Start).unwrap();
        assert_eq!(changes, [(0, 19.5)]);
    }

    // @req-5.9 @unit
    #[test]
    fn moving_only_the_start_or_the_stop_changes_that_control_point() {
        let held = arc(181.0, 2.0, 5);
        let start = arc_changes(&refs(&held), 10.0, ArcChoice::Start).unwrap();
        assert_eq!(start, [(0, 191.0)]);
        assert_eq!(ends_after(&refs(&held), &start), (Some(191.0), Some(189.0)));
        let stop = arc_changes(&refs(&held), -10.0, ArcChoice::Stop).unwrap();
        assert_eq!(stop, [(4, 179.0)]);
        assert_eq!(ends_after(&refs(&held), &stop), (Some(181.0), Some(179.0)));
        let held = arc(355.0, 2.0, 3);
        let stop = arc_changes(&refs(&held), 10.0, ArcChoice::Stop).unwrap();
        assert_eq!(stop, [(2, 9.0)]);
    }

    #[test]
    fn an_end_that_inherits_is_not_moved_and_inherited_points_are_skipped() {
        let held = [
            Held::Own(10.0),
            Held::Inherited(10.0),
            Held::Own(20.0),
            Held::Inherited(20.0),
        ];
        let whole = arc_changes(&refs(&held), 5.0, ArcChoice::WholeArc).unwrap();
        assert_eq!(whole, [(0, 15.0), (2, 25.0)]);
        // The last inherits the changed value.
        assert_eq!(ends_after(&refs(&held), &whole), (Some(15.0), Some(25.0)));
        assert_eq!(
            arc_changes(&refs(&held), 5.0, ArcChoice::Stop),
            Err(AngleError::NoOwnStop)
        );
        let held = [Held::Absent, Held::Own(20.0)];
        assert_eq!(
            arc_changes(&refs(&held), 5.0, ArcChoice::Start),
            Err(AngleError::NoOwnStart)
        );
        assert_eq!(
            arc_changes(&[], 5.0, ArcChoice::WholeArc),
            Err(AngleError::NoOwnValue(Angle::Gantry))
        );
    }

    #[test]
    fn a_change_of_0_or_not_a_number_is_refused() {
        let held = arc(0.0, 1.0, 2);
        for change in [0.0, -0.0, 1e-9] {
            assert_eq!(
                arc_changes(&refs(&held), change, ArcChoice::WholeArc),
                Err(AngleError::ZeroChange),
                "{change}"
            );
        }
        for change in [f64::NAN, f64::INFINITY] {
            assert_eq!(
                arc_changes(&refs(&held), change, ArcChoice::Start),
                Err(AngleError::BadChange)
            );
        }
    }

    // The owner's decision on SE-59: a change is made wrapped but titled as
    // typed, so a whole turn or more, either way, is refused rather than
    // titled +370° and made as +10°.
    #[test]
    fn a_change_of_a_whole_turn_or_more_is_refused() {
        let held = arc(0.0, 1.0, 2);
        for change in [360.0, -360.0, 370.0, -370.0, 720.0, 1e6] {
            for choice in [ArcChoice::WholeArc, ArcChoice::Start, ArcChoice::Stop] {
                assert_eq!(
                    arc_changes(&refs(&held), change, choice),
                    Err(AngleError::ChangeTooLarge),
                    "{change}"
                );
            }
        }
        for change in [359.0, -359.999] {
            assert!(arc_changes(&refs(&held), change, ArcChoice::WholeArc).is_ok());
        }
        assert_eq!(
            AngleError::ChangeTooLarge.to_string(),
            "Enter a change of less than 360° either way."
        );
    }

    // @req-5.5 @unit: a set value goes to every own control point only,
    // wrapped.
    #[test]
    fn a_set_value_goes_to_every_own_control_point_wrapped() {
        let held = [
            Held::Own(30.0),
            Held::Inherited(30.0),
            Held::Own(45.0),
            Held::Absent,
        ];
        assert_eq!(
            set_changes(&refs(&held), Angle::Collimator, 90.0).unwrap(),
            [(0, 90.0), (2, 90.0)]
        );
        assert_eq!(
            set_changes(&refs(&held), Angle::Couch, 370.0).unwrap(),
            [(0, 10.0), (2, 10.0)]
        );
        assert_eq!(
            set_changes(&refs(&held), Angle::Couch, -15.0).unwrap(),
            [(0, 345.0), (2, 345.0)]
        );
        assert_eq!(
            set_changes(&refs(&held), Angle::Gantry, 360.0).unwrap(),
            [(0, 0.0), (2, 0.0)]
        );
        // One of them already holds it: both are still set.
        assert_eq!(
            set_changes(&refs(&held), Angle::Gantry, 30.0).unwrap(),
            [(0, 30.0), (2, 30.0)]
        );
    }

    #[test]
    fn a_set_value_is_refused_when_nothing_would_change() {
        let held = [Held::Own(30.0), Held::Own(30.0)];
        assert_eq!(
            set_changes(&refs(&held), Angle::Gantry, 390.0),
            Err(AngleError::Unchanged(Angle::Gantry))
        );
        let held = [Held::Absent, Held::Absent];
        assert_eq!(
            set_changes(&refs(&held), Angle::Couch, 10.0),
            Err(AngleError::NoOwnValue(Angle::Couch))
        );
        assert_eq!(
            set_changes(&refs(&held), Angle::Couch, f64::NAN),
            Err(AngleError::BadAngle)
        );
        assert_eq!(
            AngleError::NoOwnValue(Angle::Couch).to_string(),
            "No control point of this beam holds a couch angle of its own to change."
        );
    }
}
