// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Plan's beams in 3D (11.10): each beam's isocentre, central axis
//! and field outline at the plan's gantry, collimator and couch angles,
//! from F15's shared helper ([`super::super::beam_geometry`]).
//!
//! - Which beams: each the beam list shows ([`BeamLayers::visible`]), and
//!   none while its *Show beams* is off ([`BeamLayers::shown`]): the 2D
//!   beam list's master switch hides the beams in 3D too. Each at
//!   the control point [`PlanBeam::drawn_point`] gives: the selected beam
//!   at its selected control point (SE-77's stepping drives it), the others
//!   at their first control point with a geometry.
//! - The central axis runs from the source through the isocentre to
//!   [`AXIS_PAST_MM`] past it.
//! - The field outline is the aperture at the control point drawn, from
//!   the beam's-eye view's own aperture function
//!   ([`super::super::aperture::aperture`], SE-78): the MLC's opening
//!   within the jaws, or the jaws' rectangle for a beam with no MLC layout,
//!   at the isocentre's plane, across the beam's-eye view's x and up its y,
//!   both turned with the collimator ([`eye_frame`]); and a line from the
//!   source to each of the four corners of the rectangle that bounds it
//!   ([`FieldOutline::bounds`]): the jaws' own corners with no MLC, and
//!   four lines however many corners an MLC's aperture has, so they never
//!   hide it. A beam with no jaws held has none.

use super::super::aperture::aperture;
use super::super::beam_geometry::{BeamGeometry, PlanBeam, eye_frame};
use super::super::beams::BeamLayers;
use super::super::volume::{Vec3, add_scaled};
use crate::rt::plan::MlcDevice;

/// How far past the isocentre a beam's central axis is drawn, in mm.
pub const AXIS_PAST_MM: f64 = 150.0;

/// A beam's field outline in patient space.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldOutline {
    /// The aperture's outline at the isocentre's plane, one closed polygon
    /// per separate part, corner by corner; for the jaws' rectangle, (X1,
    /// Y1), (X2, Y1), (X2, Y2), (X1, Y2).
    pub polygons: Vec<Vec<Vec3>>,
    /// The corners of the rectangle that bounds the aperture, across the
    /// beam's-eye view's x and up its y, at the isocentre's plane: (low x,
    /// low y), (high x, low y), (high x, high y), (low x, high y). The edge
    /// lines run to these four, never to every corner of an MLC's aperture.
    /// `None` when nothing is open.
    pub bounds: Option<[Vec3; 4]>,
    /// The source, which the edge lines run from.
    pub source: Vec3,
}

impl FieldOutline {
    /// Every corner of every polygon, in order.
    pub fn corners(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.polygons.iter().flatten().copied()
    }
}

/// One beam in 3D.
#[derive(Clone, Debug, PartialEq)]
pub struct Beam3d {
    /// Its place in the Beam Sequence, from 0.
    pub beam: usize,
    /// The control point drawn.
    pub control_point: usize,
    /// Its isocentre.
    pub isocentre: Vec3,
    /// Its central axis: from the source to [`AXIS_PAST_MM`] past the
    /// isocentre.
    pub axis: [Vec3; 2],
    /// Its field outline, when its jaws are held.
    pub outline: Option<FieldOutline>,
    /// Whether it is the beam selected.
    pub selected: bool,
}

/// The field outline of a beam of `geometry` with `jaws` (X1, X2, Y1, Y2,
/// in mm at the isocentre's plane), the MLC `positions` in force and the
/// beam's MLC layout `device`: the aperture's outline put into patient
/// space.
pub fn field_outline(
    geometry: &BeamGeometry,
    jaws: [f64; 4],
    positions: Option<&[f64]>,
    device: Option<&MlcDevice>,
) -> FieldOutline {
    let frame = eye_frame(geometry);
    let at = |[x, y]: [f64; 2]| add_scaled(add_scaled(geometry.isocentre, frame.x, x), frame.y, y);
    let polygons = aperture(jaws, positions, device).polygons;
    let bounds = polygons
        .iter()
        .flatten()
        .fold(None, |bounds: Option<[f64; 4]>, [x, y]| {
            Some(match bounds {
                Some([x0, x1, y0, y1]) => [x0.min(*x), x1.max(*x), y0.min(*y), y1.max(*y)],
                None => [*x, *x, *y, *y],
            })
        })
        .map(|[x0, x1, y0, y1]| [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(at));
    FieldOutline {
        polygons: polygons
            .into_iter()
            .map(|polygon| polygon.into_iter().map(at).collect())
            .collect(),
        bounds,
        source: geometry.source,
    }
}

/// What a beam's field outline is made from at one control point: its jaws
/// if held, the MLC positions in force, and the beam's MLC layout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Field<'a> {
    /// The jaws, X1, X2, Y1 and Y2.
    pub jaws: Option<[f64; 4]>,
    /// The MLC's leaf positions in force: bank A, then bank B.
    pub positions: Option<&'a [f64]>,
    /// The beam's MLC layout.
    pub device: Option<&'a MlcDevice>,
}

/// One beam at `geometry`, with its field outline from `field` when its
/// jaws are held.
pub fn beam_3d(
    beam: usize,
    control_point: usize,
    geometry: &BeamGeometry,
    field: Field<'_>,
    selected: bool,
) -> Beam3d {
    Beam3d {
        beam,
        control_point,
        isocentre: geometry.isocentre,
        axis: [geometry.source, geometry.along(geometry.sad + AXIS_PAST_MM)],
        outline: field
            .jaws
            .map(|jaws| field_outline(geometry, jaws, field.positions, field.device)),
        selected,
    }
}

/// The beams of `beams`, the plan's as it is now, that 3D draws with
/// `layers`' choices: see the module description. None while the plan is
/// not enabled (another Frame of Reference), or while the beam list's
/// *Show beams* is off.
pub fn beams_3d(beams: &[PlanBeam], layers: &BeamLayers) -> Vec<Beam3d> {
    if !layers.enabled() || !layers.shown() {
        return Vec::new();
    }
    let selection = layers.selection();
    beams
        .iter()
        .enumerate()
        .filter(|(index, _)| layers.visible(*index))
        .filter_map(|(index, beam)| {
            let selected = selection.filter(|s| s.beam == index);
            let (point, geometry) = beam.drawn_point(selected.map(|s| s.control_point))?;
            let shown = beam.points.get(point);
            let field = Field {
                jaws: shown.and_then(|p| p.jaws),
                positions: shown.and_then(|p| p.mlc.as_deref()),
                device: beam.mlc.as_ref(),
            };
            Some(beam_3d(index, point, geometry, field, selected.is_some()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FileId;
    use crate::graphics::beam_geometry::{
        Angles, DEFAULT_SAD, PatientPosition, PointGeometry, beam_geometry,
    };
    use crate::graphics::beams::BeamSelection;
    use crate::tags::NodePath;
    use crate::tags::path::Part;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    fn at(gantry: f64, collimator: f64, couch: f64) -> BeamGeometry {
        beam_geometry(
            Angles {
                gantry,
                collimator,
                couch,
            },
            [0.0; 3],
            DEFAULT_SAD,
            PatientPosition::Hfs,
        )
    }

    // @req-11.10: the central axis at gantry 0, 90, 180 and 270, and with
    // a couch angle.
    #[test]
    fn the_axis_runs_from_the_source_through_the_isocentre_at_the_plans_angles() {
        for (gantry, source) in [
            (0.0, [0.0, -1000.0, 0.0]),
            (90.0, [1000.0, 0.0, 0.0]),
            (180.0, [0.0, 1000.0, 0.0]),
            (270.0, [-1000.0, 0.0, 0.0]),
        ] {
            let drawn = beam_3d(0, 0, &at(gantry, 0.0, 0.0), Field::default(), false);
            assert!(close(drawn.axis[0], source), "gantry {gantry}");
            let past = source.map(|v| -v * AXIS_PAST_MM / 1000.0);
            assert!(
                close(drawn.axis[1], past),
                "gantry {gantry}: past the isocentre"
            );
            assert!(close(drawn.isocentre, [0.0; 3]));
            assert_eq!(drawn.outline, None, "no jaws, no outline");
        }
        // Gantry 90 with the couch at 90: the source at the patient's feet.
        let turned = beam_3d(0, 0, &at(90.0, 0.0, 90.0), Field::default(), false);
        assert!(close(turned.axis[0], [0.0, 0.0, -1000.0]));
    }

    #[test]
    fn the_field_outline_is_the_jaws_turned_with_the_collimator() {
        // Gantry 0: x the patient's Left, y Superior at collimator 0.
        let jaws = [-50.0, 40.0, -30.0, 60.0];
        let outline = field_outline(&at(0.0, 0.0, 0.0), jaws, None, None);
        let corners = &outline.polygons[0];
        assert_eq!(outline.polygons.len(), 1);
        assert!(close(corners[0], [-50.0, 0.0, -30.0]));
        assert!(close(corners[1], [40.0, 0.0, -30.0]));
        assert!(close(corners[2], [40.0, 0.0, 60.0]));
        assert!(close(corners[3], [-50.0, 0.0, 60.0]));
        assert!(close(outline.source, [0.0, -1000.0, 0.0]));
        // Collimator 90: x goes to where y was (Superior), y to −x.
        let turned = field_outline(&at(0.0, 90.0, 0.0), jaws, None, None);
        assert!(close(turned.polygons[0][0], [30.0, 0.0, -50.0]));
        assert!(close(turned.polygons[0][2], [-60.0, 0.0, 40.0]));
        // Gantry 90: the field lies in the sagittal plane through the
        // isocentre.
        let side = field_outline(&at(90.0, 0.0, 0.0), jaws, None, None);
        for corner in side.corners() {
            assert!(corner[0].abs() < 1e-9, "{corner:?}");
        }
    }

    fn mlcx() -> MlcDevice {
        MlcDevice {
            kind: crate::rt::plan::MlcKind::X,
            boundaries: Some(vec![-20.0, -10.0, 0.0, 10.0, 20.0]),
        }
    }

    // The owner's request of 11 December 2026: with an MLC, the outline is
    // the MLC's aperture within the jaws, the beam's-eye view's own, put
    // into patient space.
    #[test]
    fn the_field_outline_is_the_shared_aperture_in_patient_space() {
        let jaws = [-50.0, 50.0, -60.0, 60.0];
        let positions = [-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0];
        let geometry = at(0.0, 0.0, 0.0);
        let outline = field_outline(&geometry, jaws, Some(&positions), Some(&mlcx()));
        let shared = crate::graphics::aperture::aperture(jaws, Some(&positions), Some(&mlcx()));
        assert_eq!(outline.polygons.len(), shared.polygons.len());
        for (drawn, flat) in outline.polygons.iter().zip(&shared.polygons) {
            assert_eq!(drawn.len(), flat.len());
            for (corner, [x, y]) in drawn.iter().zip(flat) {
                // At gantry 0, x is the patient's Left and y Superior.
                assert!(close(*corner, [*x, 0.0, *y]), "{corner:?} vs ({x}, {y})");
            }
        }
        assert_eq!(outline.polygons[0].len(), 12, "the cross of the four pairs");
    }

    // PR 447's review: the lines from the source run to the four corners of
    // the rectangle that bounds the aperture, not to each of its corners.
    #[test]
    fn the_outlines_bounds_are_the_four_corners_round_the_aperture() {
        let geometry = at(0.0, 0.0, 0.0);
        // No MLC: the jaws' own corners, in the polygon's order.
        let jaws = [-50.0, 40.0, -30.0, 60.0];
        let open = field_outline(&geometry, jaws, None, None);
        assert_eq!(
            open.bounds.map(|b| b.to_vec()),
            Some(open.polygons[0].clone())
        );
        // An MLC inside wider jaws: the box round the cross of its four
        // pairs, x −10 to 10 and y −20 to 20, not the jaws'.
        let jaws = [-50.0, 50.0, -60.0, 60.0];
        let positions = [-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0];
        let cross = field_outline(&geometry, jaws, Some(&positions), Some(&mlcx()));
        let bounds = cross.bounds.expect("an open aperture");
        // At gantry 0, x is the patient's Left and y Superior.
        for (corner, expected) in bounds.iter().zip([
            [-10.0, 0.0, -20.0],
            [10.0, 0.0, -20.0],
            [10.0, 0.0, 20.0],
            [-10.0, 0.0, 20.0],
        ]) {
            assert!(close(*corner, expected), "{corner:?} vs {expected:?}");
        }
        // Two separate parts: one box round both.
        let split = [-10.0, 0.0, 0.0, -10.0, 10.0, 0.0, 0.0, 10.0];
        let parts = field_outline(&geometry, jaws, Some(&split), Some(&mlcx()));
        assert_eq!(parts.polygons.len(), 2);
        let bounds = parts.bounds.expect("two open parts");
        assert!(close(bounds[0], [-10.0, 0.0, -20.0]) && close(bounds[2], [10.0, 0.0, 20.0]));
        // Every pair closed: nothing is open, so no box.
        let closed = field_outline(&geometry, jaws, Some(&[0.0; 8]), Some(&mlcx()));
        assert!(closed.polygons.is_empty());
        assert_eq!(closed.bounds, None);
    }

    fn plan_beam(name: &str, points: Vec<(BeamGeometry, Option<[f64; 4]>)>) -> PlanBeam {
        PlanBeam {
            label: name.to_owned(),
            number: None,
            path: NodePath::top(Part::Body, 0, 0x300A_00B0),
            points: points
                .into_iter()
                .map(|(geometry, jaws)| PointGeometry {
                    path: NodePath::top(Part::Body, 0, 0x300A_00B0),
                    angles: None,
                    geometry: Some(geometry),
                    jaws,
                    held: Default::default(),
                    mlc: None,
                    cumulative_weight: None,
                })
                .collect(),
            mlc: None,
            position: Default::default(),
        }
    }

    #[test]
    fn the_selected_beam_draws_at_its_control_point_and_hidden_beams_not_at_all() {
        let beams = vec![
            plan_beam(
                "ARC",
                vec![
                    (at(0.0, 0.0, 0.0), Some([-10.0, 10.0, -10.0, 10.0])),
                    (at(90.0, 0.0, 0.0), None),
                ],
            ),
            plan_beam("B2", vec![(at(180.0, 0.0, 0.0), None)]),
        ];
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), 2, true);
        let drawn = beams_3d(&beams, &layers);
        assert_eq!(drawn.len(), 2);
        assert_eq!(drawn[0].control_point, 0, "the first control point");
        assert!(drawn[0].outline.is_some());
        assert_eq!(drawn[0].outline.as_ref().unwrap().polygons[0].len(), 4);
        assert!(!drawn[0].selected);
        layers.select(Some(BeamSelection {
            beam: 0,
            control_point: 1,
        }));
        let drawn = beams_3d(&beams, &layers);
        assert_eq!(drawn[0].control_point, 1);
        assert!(drawn[0].selected);
        assert!(close(drawn[0].axis[0], [1000.0, 0.0, 0.0]), "at gantry 90");
        assert!(drawn[0].outline.is_none(), "no jaws held there");
        layers.toggle_visible(1);
        assert_eq!(beams_3d(&beams, &layers).len(), 1);

        // With an MLC that moves: the outline follows the control point
        // selected, as the beam's-eye view does.
        let mut arc = plan_beam(
            "MLC",
            vec![
                (at(0.0, 0.0, 0.0), Some([-50.0, 50.0, -60.0, 60.0])),
                (at(10.0, 0.0, 0.0), Some([-50.0, 50.0, -60.0, 60.0])),
            ],
        );
        arc.mlc = Some(mlcx());
        arc.points[0].mlc = Some(vec![-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0]);
        arc.points[1].mlc = Some(vec![-10.0, 0.0, 0.0, -10.0, 10.0, 0.0, 0.0, 10.0]);
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), 1, true);
        let parts = |layers: &BeamLayers| {
            beams_3d(std::slice::from_ref(&arc), layers)[0]
                .outline
                .as_ref()
                .map(|outline| outline.polygons.len())
        };
        assert_eq!(parts(&layers), Some(1));
        layers.select(Some(BeamSelection {
            beam: 0,
            control_point: 1,
        }));
        assert_eq!(parts(&layers), Some(2), "the middle pairs closed");
        // Another Frame of Reference: nothing.
        layers.show(FileId(1), 2, false);
        assert!(beams_3d(&beams, &layers).is_empty());
    }

    // The owner's decision on PR 447: the 2D beam list's master switch,
    // *Show beams*, hides the beams in the 3D view too, and shows them
    // again as each beam's own checkbox has it.
    #[test]
    fn show_beams_off_hides_every_beam_in_3d() {
        let beams = vec![
            plan_beam("B1", vec![(at(0.0, 0.0, 0.0), None)]),
            plan_beam("B2", vec![(at(180.0, 0.0, 0.0), None)]),
        ];
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), 2, true);
        layers.toggle_visible(1);
        assert_eq!(beams_3d(&beams, &layers).len(), 1);
        assert!(layers.toggle_shown());
        assert!(!layers.shown(), "Show beams off");
        assert!(beams_3d(&beams, &layers).is_empty());
        assert!(layers.toggle_shown());
        assert!(layers.shown(), "and on again");
        let drawn = beams_3d(&beams, &layers);
        assert_eq!(drawn.len(), 1, "the hidden beam stays hidden");
        assert_eq!(drawn[0].beam, 0);
    }
}
