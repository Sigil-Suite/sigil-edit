// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Oblique reformats (requirement 11.3, SE-75), as pure rules: a 2D view's
//! plane tilted to any angle, and the tilt that snaps it to a beam's
//! central axis.
//!
//! - [`Tilt`]: two angles, in degrees, from the view's orthogonal plane:
//!   about the view's horizontal axis (`right`), then about its vertical
//!   axis (`down`, as turned by the first). Each is kept within ±90°.
//!   [`Tilt::plane`] is the tilted plane through a point, sized by
//!   [`StackFrame::oblique_extent`]; [`Tilt::for_normal`] is the inverse,
//!   the tilt whose plane has a given normal.
//! - [`beam_axis`]: a beam's central-axis direction, from the source to
//!   the isocentre, through the shared IEC 61217 helper
//!   ([`super::beam_geometry`]).
//! - [`plane_contains_axis`]: whether a plane holds a beam's isocentre and
//!   its central axis.
//! - [`snap_tilt`]: the tilt that makes a view's plane contain a beam's
//!   central axis: the plane holding the axis and the patient's
//!   head–foot axis (z), so gantry 0 gives the sagittal plane and gantry 40
//!   a plane turned 40° from it about z. When the axis runs along z (a
//!   couch turned 90° with gantry 90), the plane holding it and the view's
//!   own horizontal axis.
//!
//! The plane is resampled as any reformat is
//! ([`super::reformat::resample`]): trilinear between each slice at its
//! true position, never across a missing-slice gap (11.20 to 11.22).
//! Nothing here changes a file: a tilt is view state only.

use super::beam_geometry::{Angles, BeamGeometry, DEFAULT_SAD, PatientPosition, beam_geometry};
use super::reformat::{StackFrame, ViewFrame};
use super::volume::{Vec3, add_scaled, cross, dot, normalize, sub};

/// The most a plane tilts either way about each axis, in degrees.
pub const MAX_TILT: f64 = 90.0;

/// The step a tilt snaps to with Shift held, in degrees.
pub const SNAP_STEP: f64 = 5.0;

/// The step Ctrl/⌘ + an arrow tilts by, in degrees; with Shift,
/// [`SNAP_STEP`].
pub const KEY_STEP: f64 = 1.0;

/// How far along a beam's central axis from its isocentre
/// [`plane_contains_axis`] checks a second point, in mm.
pub const AXIS_CHECK_MM: f64 = 100.0;

/// How a view's plane is tilted from its orthogonal plane, in degrees:
/// see the module description.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tilt {
    /// About the view's horizontal axis: its top turns away from the
    /// viewer when positive.
    pub about_right: f64,
    /// About the view's vertical axis, after the first turn: its right side
    /// turns towards the viewer when positive.
    pub about_down: f64,
}

/// `angle`, in degrees, within ±[`MAX_TILT`]; 0 when it is not a number.
fn kept(angle: f64) -> f64 {
    if angle.is_finite() {
        angle.clamp(-MAX_TILT, MAX_TILT)
    } else {
        0.0
    }
}

impl Tilt {
    /// The tilt of `about_right` and `about_down` degrees, each kept within
    /// ±[`MAX_TILT`].
    pub fn new(about_right: f64, about_down: f64) -> Tilt {
        Tilt {
            about_right: kept(about_right),
            about_down: kept(about_down),
        }
    }

    /// This tilt turned by `about_right` and `about_down` degrees more,
    /// each kept within ±[`MAX_TILT`].
    pub fn turned(self, about_right: f64, about_down: f64) -> Tilt {
        Tilt::new(self.about_right + about_right, self.about_down + about_down)
    }

    /// This tilt with each angle at the nearest multiple of `step` degrees:
    /// what Shift gives while dragging a handle.
    pub fn snapped(self, step: f64) -> Tilt {
        if !step.is_finite() || step <= 0.0 {
            return self;
        }
        let snap = |angle: f64| (angle / step).round() * step;
        Tilt::new(snap(self.about_right), snap(self.about_down))
    }

    /// Whether it leaves the plane as it was: both angles 0.
    pub fn is_level(self) -> bool {
        self.about_right == 0.0 && self.about_down == 0.0
    }

    /// The directions across and down the plane `base` tilted by this,
    /// each one long: `down` turned about `right` by `about_right`, then
    /// `right` turned about the new `down` by `about_down`.
    pub fn axes(self, base: &ViewFrame) -> (Vec3, Vec3) {
        let (right, down, normal) = (base.right, base.down, base.normal());
        let (sin_a, cos_a) = self.about_right.to_radians().sin_cos();
        let (sin_b, cos_b) = self.about_down.to_radians().sin_cos();
        let scaled = |v: Vec3, by: f64| [v[0] * by, v[1] * by, v[2] * by];
        let turned_down = add_scaled(scaled(down, cos_a), normal, sin_a);
        let turned_normal = add_scaled(scaled(normal, cos_a), down, -sin_a);
        let turned_right = add_scaled(scaled(right, cos_b), turned_normal, sin_b);
        (normalize(turned_right), normalize(turned_down))
    }

    /// The normal of the plane `base` tilted by this: `right × down`.
    pub fn normal(self, base: &ViewFrame) -> Vec3 {
        let (right, down) = self.axes(base);
        cross(right, down)
    }

    /// The plane from a tilt angle: `base`'s plane tilted by this, through
    /// `through`, over `stack`'s whole extent
    /// ([`StackFrame::oblique_extent`]).
    pub fn plane(self, base: &ViewFrame, stack: &StackFrame, through: Vec3) -> ViewFrame {
        let (right, down) = self.axes(base);
        stack.oblique_extent(right, down, through)
    }

    /// The tilt of `base`'s plane whose normal is along `normal` (either
    /// way): the inverse of [`Tilt::normal`]. `None` for a normal of no
    /// length.
    pub fn for_normal(base: &ViewFrame, normal: Vec3) -> Option<Tilt> {
        let length = dot(normal, normal).sqrt();
        if length.is_nan() || length <= 1e-12 {
            return None;
        }
        let unit = [normal[0] / length, normal[1] / length, normal[2] / length];
        let (mut r, mut d, mut n) = (
            dot(unit, base.right),
            dot(unit, base.down),
            dot(unit, base.normal()),
        );
        // A plane's normal points either way: take the one on the base
        // normal's side, so each angle is within ±90°.
        if n < 0.0 {
            (r, d, n) = (-r, -d, -n);
        }
        // normal = −sin b · right − sin a cos b · down + cos a cos b · n.
        let about_down = (-r).clamp(-1.0, 1.0).asin().to_degrees();
        let about_right = if d.abs() < 1e-12 && n.abs() < 1e-12 {
            0.0
        } else {
            (-d).atan2(n).to_degrees()
        };
        Some(Tilt::new(about_right, about_down))
    }
}

/// The beam's central-axis direction at `angles`, from the source to the
/// isocentre, one long, in LPS: [`beam_geometry`]'s, for a patient lying
/// head first supine.
pub fn beam_axis(angles: Angles) -> Vec3 {
    beam_geometry(angles, [0.0; 3], DEFAULT_SAD, PatientPosition::Hfs).axis
}

/// Whether `plane` contains the central axis along `axis` through
/// `isocentre`: the isocentre and the point [`AXIS_CHECK_MM`] along the
/// axis from it each lie within `tolerance` mm of the plane.
pub fn plane_contains_axis(plane: &ViewFrame, isocentre: Vec3, axis: Vec3, tolerance: f64) -> bool {
    let normal = normalize(plane.normal());
    let off = |point: Vec3| dot(sub(point, plane.origin), normal).abs();
    let length = dot(axis, axis).sqrt();
    if length.is_nan() || length <= 1e-12 {
        return false;
    }
    let along = add_scaled(isocentre, axis, AXIS_CHECK_MM / length);
    off(isocentre) <= tolerance && off(along) <= tolerance
}

/// The tilt of `base`'s plane that contains `geometry`'s central axis, and
/// the point the plane passes through, the isocentre: see the module
/// description for which plane of those that contain the axis it is.
pub fn snap_tilt(base: &ViewFrame, geometry: &BeamGeometry) -> (Tilt, Vec3) {
    let axis = geometry.axis;
    let longitudinal = [0.0, 0.0, 1.0];
    let candidates = [
        cross(axis, longitudinal),
        cross(axis, base.right),
        cross(axis, base.down),
    ];
    let normal = candidates
        .into_iter()
        .find(|normal| dot(*normal, *normal) > 1e-6)
        .unwrap_or(base.normal());
    let tilt = Tilt::for_normal(base, normal).unwrap_or_default();
    (tilt, geometry.isocentre)
}

#[cfg(test)]
mod tests {
    use super::super::volume::Geometry;
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9)
    }

    /// The angle between two directions, in degrees, either way round.
    fn between(a: Vec3, b: Vec3) -> f64 {
        let cos = dot(normalize(a), normalize(b)).abs().min(1.0);
        cos.acos().to_degrees()
    }

    /// An axial stack of 10 × 8 pixels, 1 mm apart, 6 slices 2 mm apart.
    fn stack() -> StackFrame {
        let geometry = Geometry {
            rows: 8,
            columns: 10,
            row_direction: [1.0, 0.0, 0.0],
            column_direction: [0.0, 1.0, 0.0],
            pixel_spacing: [1.0, 1.0],
            half_thickness: 1.0,
        };
        let positions = (0..6).map(|i| [0.0, 0.0, f64::from(i) * 2.0]).collect();
        StackFrame::new(&geometry, positions).unwrap()
    }

    #[test]
    fn a_level_tilt_gives_the_base_plane_through_the_point() {
        let stack = stack();
        let through = [3.0, 2.0, 4.0];
        for view in 0..3 {
            let base = stack.frame(view, 2, through);
            let plane = Tilt::default().plane(&base, &stack, through);
            assert!(near(plane.right, base.right), "view {view}");
            assert!(near(plane.down, base.down), "view {view}");
            // It passes through the point.
            let (u, v) = plane.to_view(through);
            assert!(near(plane.point(u, v), through), "view {view}");
        }
        assert!(Tilt::default().is_level());
    }

    #[test]
    fn the_plane_from_a_tilt_turns_its_normal_by_that_angle() {
        let stack = stack();
        let through = stack.centre(2);
        let base = stack.reformat(1, through);
        for (tilt, angle) in [
            (Tilt::new(30.0, 0.0), 30.0),
            (Tilt::new(0.0, 30.0), 30.0),
            (Tilt::new(-45.0, 0.0), 45.0),
            (Tilt::new(0.0, -20.0), 20.0),
        ] {
            let plane = tilt.plane(&base, &stack, through);
            assert!(
                (between(plane.normal(), base.normal()) - angle).abs() < 1e-9,
                "{tilt:?}"
            );
            // Still a frame: its axes one long and at right angles.
            assert!(close(dot(plane.right, plane.right), 1.0));
            assert!(close(dot(plane.down, plane.down), 1.0));
            assert!(close(dot(plane.right, plane.down), 0.0));
        }
        // About `right`: `right` stays; about `down`: `down` stays.
        let about_right = Tilt::new(30.0, 0.0).plane(&base, &stack, through);
        assert!(near(about_right.right, base.right));
        let about_down = Tilt::new(0.0, 30.0).plane(&base, &stack, through);
        assert!(near(about_down.down, base.down));
        // Both: the normal's turn from the base is the two together,
        // cos θ = cos a · cos b.
        let both = Tilt::new(30.0, 40.0).plane(&base, &stack, through);
        let expected = (30f64.to_radians().cos() * 40f64.to_radians().cos())
            .acos()
            .to_degrees();
        assert!((between(both.normal(), base.normal()) - expected).abs() < 1e-9);
    }

    #[test]
    fn a_tilted_planes_image_covers_the_whole_stack_whatever_the_tilt() {
        let stack = stack();
        let through = stack.centre(0);
        let base = stack.native(0);
        let sizes: Vec<[f64; 2]> = [
            Tilt::default(),
            Tilt::new(30.0, 0.0),
            Tilt::new(-60.0, 75.0),
            Tilt::new(90.0, 0.0),
        ]
        .iter()
        .map(|tilt| {
            let plane = tilt.plane(&base, &stack, through);
            // Every corner of every slice, put onto the plane, is in it.
            for corner in stack.corners() {
                let (u, v) = plane.to_view(corner);
                assert!(u >= -1e-9 && u <= plane.size[0] + 1e-9, "{tilt:?}");
                assert!(v >= -1e-9 && v <= plane.size[1] + 1e-9, "{tilt:?}");
            }
            plane.size
        })
        .collect();
        // One size for every tilt, so a tilt never zooms the view.
        assert!(sizes.windows(2).all(|pair| pair[0] == pair[1]), "{sizes:?}");
    }

    #[test]
    fn for_normal_round_trips_with_the_plane_up_to_90_degrees() {
        let stack = stack();
        let through = stack.centre(1);
        for view in 0..3 {
            let base = stack.frame(view, 1, through);
            for tilt in [
                Tilt::default(),
                Tilt::new(12.0, 0.0),
                Tilt::new(0.0, -33.0),
                Tilt::new(25.0, 50.0),
                Tilt::new(-70.0, 10.0),
                Tilt::new(90.0, 0.0),
                Tilt::new(-90.0, 0.0),
                Tilt::new(0.0, 90.0),
                Tilt::new(0.0, -90.0),
            ] {
                let back = Tilt::for_normal(&base, tilt.normal(&base)).unwrap();
                assert!(
                    close(back.about_right, tilt.about_right)
                        && close(back.about_down, tilt.about_down),
                    "view {view}: {tilt:?} gave {back:?}"
                );
                // The opposite normal is the same plane.
                let flipped = tilt.normal(&base).map(|x| -x);
                let again = Tilt::for_normal(&base, flipped).unwrap();
                assert!(
                    near(again.normal(&base), tilt.normal(&base)) || {
                        let n = again.normal(&base);
                        near(n.map(|x| -x), tilt.normal(&base))
                    }
                );
            }
        }
        assert_eq!(Tilt::for_normal(&stack.native(0), [0.0; 3]), None);
    }

    #[test]
    fn tilts_stay_within_90_degrees_and_snap_to_5() {
        assert_eq!(Tilt::new(120.0, -100.0), Tilt::new(90.0, -90.0));
        assert_eq!(Tilt::new(f64::NAN, 3.0), Tilt::new(0.0, 3.0));
        assert_eq!(
            Tilt::new(88.0, 0.0).turned(5.0, -1.0),
            Tilt::new(90.0, -1.0)
        );
        assert_eq!(
            Tilt::new(7.4, -12.6).snapped(SNAP_STEP),
            Tilt::new(5.0, -15.0)
        );
        assert_eq!(Tilt::new(2.4, 2.6).snapped(SNAP_STEP), Tilt::new(0.0, 5.0));
        assert_eq!(Tilt::new(2.4, 2.6).snapped(0.0), Tilt::new(2.4, 2.6));
    }

    // The beam central-axis direction: from the source to the isocentre,
    // as the shared helper gives it (HFS: gantry 0 from anterior).
    #[test]
    fn the_beam_axis_points_from_the_source_through_the_isocentre() {
        let at = |gantry: f64, couch: f64| Angles {
            gantry,
            collimator: 0.0,
            couch,
        };
        // Gantry 0: the source anterior, the beam going posterior (+y).
        assert!(near(beam_axis(at(0.0, 0.0)), [0.0, 1.0, 0.0]));
        // 90: from the patient's left (+x), towards the right.
        assert!(near(beam_axis(at(90.0, 0.0)), [-1.0, 0.0, 0.0]));
        assert!(near(beam_axis(at(180.0, 0.0)), [0.0, -1.0, 0.0]));
        assert!(near(beam_axis(at(270.0, 0.0)), [1.0, 0.0, 0.0]));
        // Gantry 40: between the two.
        let (sin, cos) = 40f64.to_radians().sin_cos();
        assert!(near(beam_axis(at(40.0, 0.0)), [-sin, cos, 0.0]));
        // The collimator turns the field, not the axis.
        let turned = Angles {
            collimator: 30.0,
            ..at(40.0, 0.0)
        };
        assert!(near(beam_axis(turned), beam_axis(at(40.0, 0.0))));
        // Gantry 90 with the couch at 90: along the patient, head–foot.
        let along = beam_axis(at(90.0, 90.0));
        assert!(close(along[0], 0.0) && close(along[1], 0.0) && close(along[2].abs(), 1.0));
        // Each is the shared helper's, for any isocentre.
        for angles in [at(40.0, 0.0), at(10.0, 350.0), at(200.0, 45.0)] {
            let geometry = beam_geometry(angles, [5.0, -3.0, 7.0], 900.0, PatientPosition::Hfs);
            assert!(near(beam_axis(angles), geometry.axis));
            let towards = normalize(sub(geometry.isocentre, geometry.source));
            assert!(near(beam_axis(angles), towards));
        }
    }

    // The plane-contains-axis check.
    #[test]
    fn a_plane_contains_an_axis_only_with_its_isocentre_on_it() {
        let stack = stack();
        let iso = stack.centre(2);
        let lateral = beam_axis(Angles {
            gantry: 90.0,
            collimator: 0.0,
            couch: 0.0,
        });
        // The lateral beam (along x) lies in the axial and coronal planes
        // through the isocentre, and crosses the sagittal.
        let axial = stack.native(2);
        let coronal = stack.reformat(1, iso);
        let sagittal = stack.reformat(2, iso);
        assert!(plane_contains_axis(&axial, iso, lateral, 1e-6));
        assert!(plane_contains_axis(&coronal, iso, lateral, 1e-6));
        assert!(!plane_contains_axis(&sagittal, iso, lateral, 1e-3));
        // Gantry 40 lies in none of the three.
        let g40 = beam_axis(Angles {
            gantry: 40.0,
            collimator: 0.0,
            couch: 0.0,
        });
        for plane in [axial, coronal, sagittal] {
            assert!(
                plane_contains_axis(&plane, iso, g40, 1e-3) == (plane == axial),
                "only the axial plane through it holds a coplanar beam"
            );
        }
        // A parallel plane 3 mm away holds its direction but not the
        // isocentre.
        let away = stack.reformat(1, add_scaled(iso, [0.0, 1.0, 0.0], 3.0));
        assert!(!plane_contains_axis(&away, iso, lateral, 1.0));
        assert!(plane_contains_axis(&away, iso, lateral, 3.0 + 1e-9));
        assert!(!plane_contains_axis(&coronal, iso, [0.0; 3], 1.0));
    }

    #[test]
    fn snapping_to_a_gantry_40_beam_gives_a_plane_through_its_axis() {
        let stack = stack();
        let iso = stack.centre(2);
        let geometry = beam_geometry(
            Angles {
                gantry: 40.0,
                collimator: 0.0,
                couch: 0.0,
            },
            iso,
            DEFAULT_SAD,
            PatientPosition::Hfs,
        );
        for view in 0..3 {
            let base = stack.frame(view, 2, iso);
            let (tilt, through) = snap_tilt(&base, &geometry);
            assert_eq!(through, iso, "through the isocentre");
            let plane = tilt.plane(&base, &stack, through);
            assert!(
                plane_contains_axis(&plane, iso, geometry.axis, 1e-6),
                "view {view}: {tilt:?}"
            );
            // The plane holding the axis and z: 40° from the sagittal, 50°
            // from the coronal, upright.
            assert!((between(plane.normal(), [1.0, 0.0, 0.0]) - 40.0).abs() < 1e-6);
            assert!((between(plane.normal(), [0.0, 1.0, 0.0]) - 50.0).abs() < 1e-6);
            assert!(close(plane.normal()[2], 0.0));
        }
        // From the coronal view, that is 50° about its vertical axis.
        let (tilt, _) = snap_tilt(&stack.reformat(1, iso), &geometry);
        assert!(close(tilt.about_right, 0.0) && close(tilt.about_down.abs(), 50.0));
    }

    #[test]
    fn a_beam_along_z_snaps_to_the_plane_with_the_views_own_horizontal() {
        let stack = stack();
        let iso = stack.centre(2);
        let geometry = beam_geometry(
            Angles {
                gantry: 90.0,
                collimator: 0.0,
                couch: 90.0,
            },
            iso,
            DEFAULT_SAD,
            PatientPosition::Hfs,
        );
        assert!(close(geometry.axis[2].abs(), 1.0), "{:?}", geometry.axis);
        let coronal = stack.reformat(1, iso);
        let (tilt, through) = snap_tilt(&coronal, &geometry);
        let plane = tilt.plane(&coronal, &stack, through);
        assert!(plane_contains_axis(&plane, iso, geometry.axis, 1e-6));
        // The coronal already holds z and its own horizontal: no tilt.
        assert!(
            tilt.about_right.abs() < 1e-9 && tilt.about_down.abs() < 1e-9,
            "{tilt:?}"
        );
        // From the axial view, whose horizontal is x: the coronal plane.
        let axial = stack.native(2);
        let (tilt, _) = snap_tilt(&axial, &geometry);
        let plane = tilt.plane(&axial, &stack, iso);
        assert!(plane_contains_axis(&plane, iso, geometry.axis, 1e-6));
        assert!(close(between(plane.normal(), [0.0, 1.0, 0.0]), 0.0));
    }
}
