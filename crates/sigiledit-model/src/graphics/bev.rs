// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The beam's-eye view (requirement 11.12, SE-78): one beam seen from its
//! source, worked out without a UI so every rule has a unit test.
//!
//! - [`project_point`]: a point in patient space onto the field's plane at
//!   the isocentre, in perspective from the source: its offset across the
//!   beam's-eye view's axes ([`eye_frame`]) scaled by the Source-Axis
//!   Distance over its depth from the source. A point at or behind the
//!   source has no projection.
//! - [`project_structures`]: each structure as one outline, its projected
//!   silhouette: the convex hull ([`convex_hull`]) of every point of its
//!   contours projected, closed (bug 1034; one polyline a contour hid the
//!   MLC and jaws with dozens of structures). A contour with a point
//!   behind the source is left out, and so is a structure with no colour
//!   or nothing left to draw. The hull covers a concave structure's
//!   hollow: the outline is where the structure's shadow reaches, not its
//!   shape inside it.
//! - [`ticks`]: the crosshair's tick marks, every [`TICK_MM`] from the
//!   isocentre: the scale at the isocentre, which the overlay text states.
//! - [`Fit`]: millimetres to the viewport's pixels, centred on the
//!   isocentre and showing every control point's jaws, with a floor of
//!   ±[`FIT_FLOOR_MM`]: the same for every control point of a beam, so the
//!   view does not jump when stepping.
//! - The texts the view shows: the angles ([`angle_parts`]), the scale line
//!   ([`scale_line`]), the side panel's readouts and the pending-edit note.
//!
//! The aperture itself is [`super::aperture`]'s, shared with the 3D view.
//! Pure functions: nothing here changes a file.

use super::aperture::Aperture;
use super::beam_geometry::{BeamGeometry, PlanBeam, eye_frame};
use super::contours::StructureContours;
use super::format_number;
use super::volume::{Vec3, dot, sub};

/// A point of the beam's-eye view: X across, Y up, in mm at the
/// isocentre's plane.
pub use super::aperture::Point2;

/// How far past the source a point must be to be projected, in mm.
pub const MIN_DEPTH_MM: f64 = 1.0;

/// The spacing of the crosshair's ticks at the isocentre, in mm.
pub const TICK_MM: f64 = 10.0;

/// The least half-width the view fits, in mm at the isocentre: a beam with
/// small jaws is still shown in its surroundings.
pub const FIT_FLOOR_MM: f64 = 150.0;

/// The margin round the widest jaws a fit leaves, as a share of them.
pub const FIT_MARGIN: f64 = 0.15;

/// `point` (LPS mm) projected onto the field's plane at the isocentre of
/// `geometry`, seen from its source: see the module documentation. `None`
/// at or behind the source.
pub fn project_point(geometry: &BeamGeometry, point: Vec3) -> Option<Point2> {
    let depth = geometry.depth_of(point);
    if depth.is_nan() || depth <= MIN_DEPTH_MM {
        return None;
    }
    let frame = eye_frame(geometry);
    let offset = sub(point, geometry.isocentre);
    let scale = geometry.sad / depth;
    Some([dot(offset, frame.x) * scale, dot(offset, frame.y) * scale])
}

/// One structure as the beam's-eye view draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedStructure {
    /// Its ROI Number.
    pub roi_number: String,
    /// The legend's label: its ROI Name, else *ROI* and its number.
    pub label: String,
    /// Its ROI Display Color.
    pub color: [u8; 3],
    /// Its outline, and whether it is closed: one closed outline, its
    /// silhouette, or for a structure of one or two points, those, open.
    pub lines: Vec<(Vec<Point2>, bool)>,
}

/// `structures` projected as `geometry`'s source sees them: see the module
/// documentation.
pub fn project_structures<'a>(
    geometry: &BeamGeometry,
    structures: impl IntoIterator<Item = &'a StructureContours>,
) -> Vec<ProjectedStructure> {
    structures
        .into_iter()
        .filter_map(|structure| {
            let color = structure.color?;
            let points: Vec<Point2> = structure
                .contours
                .iter()
                .filter_map(|contour| {
                    contour
                        .points
                        .iter()
                        .map(|point| project_point(geometry, *point))
                        .collect::<Option<Vec<Point2>>>()
                })
                .flatten()
                .collect();
            let hull = convex_hull(points);
            let closed = hull.len() >= 3;
            (!hull.is_empty()).then(|| ProjectedStructure {
                roi_number: structure.roi_number.clone(),
                label: structure
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("ROI {}", structure.roi_number)),
                color,
                lines: vec![(hull, closed)],
            })
        })
        .collect()
}

/// The convex hull of `points`, by Andrew's monotone chain: its corners
/// anticlockwise from the lowest-leftmost, none on a straight edge
/// between two others. One or two distinct points are themselves; none,
/// none. A point that is not finite is left out.
pub fn convex_hull(mut points: Vec<Point2>) -> Vec<Point2> {
    points.retain(|[x, y]| x.is_finite() && y.is_finite());
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let turn = |o: Point2, a: Point2, b: Point2| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<Point2> = Vec::with_capacity(points.len() + 1);
    for pass in [false, true] {
        let start = hull.len();
        let ordered: Box<dyn Iterator<Item = &Point2>> = if pass {
            Box::new(points.iter().rev())
        } else {
            Box::new(points.iter())
        };
        for point in ordered {
            while hull.len() >= start + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], *point) <= 0.0
            {
                hull.pop();
            }
            hull.push(*point);
        }
        // Its last point is the other chain's first.
        hull.pop();
    }
    hull
}

/// The ticks along each crosshair line out to `extent` mm from the
/// isocentre either way, every [`TICK_MM`], the isocentre itself left out.
pub fn ticks(extent: f64) -> Vec<f64> {
    if extent.is_nan() || extent < TICK_MM {
        return Vec::new();
    }
    let count = (extent / TICK_MM).floor() as i64;
    (-count..=count)
        .filter(|step| *step != 0)
        .map(|step| step as f64 * TICK_MM)
        .collect()
}

/// How millimetres of the beam's-eye view map to a viewport's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Pixels per mm.
    pub scale: f64,
    /// The viewport's width and height, in pixels.
    pub size: (f64, f64),
    /// The half-width in mm the fit shows, along its shorter side.
    pub extent: f64,
}

impl Fit {
    /// The fit of a viewport `width` × `height` pixels that shows every one
    /// of `jaws` (X1, X2, Y1, Y2) round the isocentre at its centre: see
    /// the module documentation. A view with no size has scale 0.
    pub fn of(jaws: impl IntoIterator<Item = [f64; 4]>, width: f64, height: f64) -> Fit {
        let widest = jaws
            .into_iter()
            .flat_map(|jaws| jaws.into_iter())
            .filter(|value| value.is_finite())
            .fold(0.0_f64, |most, value| most.max(value.abs()));
        let extent = (widest * (1.0 + FIT_MARGIN)).max(FIT_FLOOR_MM);
        let short = width.min(height).max(0.0);
        Fit {
            scale: short / (2.0 * extent),
            size: (width, height),
            extent,
        }
    }

    /// The fit of a viewport `width` × `height` for `beam`: its jaws at
    /// every control point, so stepping does not change it.
    pub fn for_beam(beam: &PlanBeam, width: f64, height: f64) -> Fit {
        Fit::of(
            beam.points.iter().filter_map(|point| point.jaws),
            width,
            height,
        )
    }

    /// `point` in the viewport's pixels from its top-left corner: X to the
    /// right, Y up, the isocentre at the centre.
    pub fn to_view(&self, [x, y]: Point2) -> (f64, f64) {
        (
            self.size.0 / 2.0 + x * self.scale,
            self.size.1 / 2.0 - y * self.scale,
        )
    }

    /// How far from the isocentre, in mm, the viewport reaches along X and
    /// along Y.
    pub fn reach(&self) -> (f64, f64) {
        if self.scale <= 0.0 {
            return (0.0, 0.0);
        }
        (
            self.size.0 / 2.0 / self.scale,
            self.size.1 / 2.0 / self.scale,
        )
    }
}

/// An angle as the overlay shows it, *191.0°*, or *—*.
fn degrees(value: Option<f64>) -> String {
    value.map_or_else(
        || "\u{2014}".to_owned(),
        |v| format!("{}°", format_number(v, 1)),
    )
}

/// The overlay's first line, as its three label-and-value parts: *Gantry*
/// *191.0°*, *Coll* *30.0°*, *Couch* *0.0°*; *—* for an angle no control
/// point up to it holds. Joined by *·*, they read as the stepper's line
/// ([`super::stepping::readout`]).
pub fn angle_parts(
    gantry: Option<f64>,
    collimator: Option<f64>,
    couch: Option<f64>,
) -> [(&'static str, String); 3] {
    [
        ("Gantry", degrees(gantry)),
        ("Coll", degrees(collimator)),
        ("Couch", degrees(couch)),
    ]
}

/// The overlay's second line: *SAD 1000 mm · ticks 1 cm at isocenter*.
pub fn scale_line(sad: f64) -> String {
    let tick = if (TICK_MM % 10.0).abs() < 1e-9 {
        format!("{} cm", format_number(TICK_MM / 10.0, 0))
    } else {
        format!("{} mm", format_number(TICK_MM, 1))
    };
    format!(
        "SAD {} mm \u{00B7} ticks {tick} at isocenter",
        format_number(sad, 0)
    )
}

/// The side panel's *Cum. MU weight*: four decimals, *0.0000*, or *—*.
pub fn weight_text(weight: Option<f64>) -> String {
    weight.map_or_else(|| "\u{2014}".to_owned(), |w| format_number(w, 4))
}

/// The side panel's *Jaw X* or *Jaw Y*: *−50.0 / 50.0*, or *—*.
pub fn jaw_text(pair: Option<[f64; 2]>) -> String {
    pair.map_or_else(
        || "\u{2014}".to_owned(),
        |[a, b]| format!("{} / {}", format_number(a, 1), format_number(b, 1)),
    )
}

/// The side panel's *Open leaves*: *18 of 60 pairs*, open within the jaws;
/// *—* without an MLC layout.
pub fn open_leaves_text(aperture: &Aperture) -> String {
    if !aperture.has_mlc() {
        return "\u{2014}".to_owned();
    }
    let noun = if aperture.pairs == 1 { "pair" } else { "pairs" };
    format!("{} of {} {noun}", aperture.open_pairs, aperture.pairs)
}

/// The pending-edit note's first part, before its link, for the beam
/// labelled `beam` (*1 · ARC_CW*).
pub fn pending_note(beam: &str) -> String {
    format!("Beam {beam} has a pending edit. The view shows the edited plan;")
}

/// The pending-edit note's link.
pub const PENDING_LINK: &str = "review in pending changes";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::beam_geometry::{
        Angles, DEFAULT_SAD, PatientPosition, PointGeometry, beam_geometry,
    };
    use crate::graphics::contours::Contour;
    use crate::tags::NodePath;
    use crate::tags::path::Part;

    fn at(gantry: f64, collimator: f64, isocentre: Vec3, sad: f64) -> BeamGeometry {
        beam_geometry(
            Angles {
                gantry,
                collimator,
                couch: 0.0,
            },
            isocentre,
            sad,
            PatientPosition::Hfs,
        )
    }

    fn close(a: Point2, b: Point2) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn points_project_in_perspective_onto_the_isocentres_plane() {
        // Gantry 0: the source is Anterior; X is the patient's Left, Y
        // Superior.
        let geometry = at(0.0, 0.0, [0.0; 3], DEFAULT_SAD);
        // On the isocentre's plane: as it is.
        let on = project_point(&geometry, [20.0, 0.0, 30.0]).unwrap();
        assert!(close(on, [20.0, 30.0]), "{on:?}");
        // 500 mm from the source, half way: twice as far out.
        let near = project_point(&geometry, [20.0, -500.0, 30.0]).unwrap();
        assert!(close(near, [40.0, 60.0]), "{near:?}");
        // 2000 mm from the source: half as far.
        let far = project_point(&geometry, [20.0, 1000.0, 30.0]).unwrap();
        assert!(close(far, [10.0, 15.0]), "{far:?}");
        // Gantry 90: the source on the patient's Left; X is Posterior.
        let side = at(90.0, 0.0, [0.0; 3], DEFAULT_SAD);
        let point = project_point(&side, [0.0, 25.0, -10.0]).unwrap();
        assert!(close(point, [25.0, -10.0]), "{point:?}");
        // The collimator turns the view: at 90, X goes to where Y was.
        let turned = at(0.0, 90.0, [0.0; 3], DEFAULT_SAD);
        let point = project_point(&turned, [20.0, 0.0, 30.0]).unwrap();
        assert!(close(point, [30.0, -20.0]), "{point:?}");
        // An isocentre away from the origin.
        let moved = at(0.0, 0.0, [5.0, 6.0, 7.0], DEFAULT_SAD);
        assert!(close(
            project_point(&moved, [5.0, 6.0, 7.0]).unwrap(),
            [0.0, 0.0]
        ));
    }

    #[test]
    fn the_scale_at_the_isocentre_follows_the_source_axis_distance() {
        for sad in [1000.0, 800.0] {
            let geometry = at(0.0, 0.0, [0.0; 3], sad);
            // A point half way to the isocentre shows twice its size.
            let point = project_point(&geometry, [10.0, -sad / 2.0, 0.0]).unwrap();
            assert!(close(point, [20.0, 0.0]), "SAD {sad}: {point:?}");
            assert_eq!(
                scale_line(sad),
                format!("SAD {} mm \u{00B7} ticks 1 cm at isocenter", sad as i64)
            );
        }
    }

    #[test]
    fn a_point_at_or_behind_the_source_has_no_projection() {
        let geometry = at(0.0, 0.0, [0.0; 3], DEFAULT_SAD);
        assert_eq!(project_point(&geometry, geometry.source), None);
        assert_eq!(project_point(&geometry, [0.0, -1500.0, 0.0]), None);
        assert!(project_point(&geometry, [0.0, -998.0, 0.0]).is_some());
    }

    fn structure(
        name: Option<&str>,
        color: Option<[u8; 3]>,
        contours: Vec<Contour>,
    ) -> StructureContours {
        StructureContours {
            roi_number: "7".to_owned(),
            name: name.map(str::to_owned),
            color,
            external: false,
            items: (0..contours.len()).collect(),
            contours,
        }
    }

    #[test]
    fn a_structure_projects_as_one_closed_silhouette_and_leaves_out_what_cannot_show() {
        let geometry = at(0.0, 0.0, [0.0; 3], DEFAULT_SAD);
        let square = Contour {
            points: vec![
                [-10.0, 0.0, -10.0],
                [10.0, 0.0, -10.0],
                [10.0, 0.0, 10.0],
                [-10.0, 0.0, 10.0],
            ],
            closed: true,
        };
        // Its far point is behind the source: the whole contour is left
        // out, so it does not widen the silhouette.
        let behind = Contour {
            points: vec![[30.0, 0.0, 0.0], [0.0, -2000.0, 0.0]],
            closed: false,
        };
        // A point past the square's side, and one inside it.
        let open = Contour {
            points: vec![[0.0, 0.0, 0.0], [15.0, 0.0, 0.0]],
            closed: false,
        };
        let shown = project_structures(
            &geometry,
            &[
                structure(Some("PTV"), Some([255, 0, 0]), vec![square, behind, open]),
                structure(Some("NOCOLOUR"), None, vec![]),
                structure(None, Some([0, 255, 0]), vec![]),
            ],
        );
        assert_eq!(shown.len(), 1, "no colour, or nothing to draw: left out");
        assert_eq!(shown[0].label, "PTV");
        assert_eq!(shown[0].color, [255, 0, 0]);
        assert_eq!(shown[0].lines.len(), 1, "one outline, not one a contour");
        let (outline, closed) = &shown[0].lines[0];
        assert!(*closed);
        assert_eq!(
            outline.len(),
            5,
            "the square's corners and the point past its side: {outline:?}"
        );
        assert!(outline.iter().any(|p| close(*p, [15.0, 0.0])));
        assert!(outline.iter().any(|p| close(*p, [10.0, 10.0])));
        assert!(
            outline.iter().all(|p| p[0] < 20.0),
            "the contour behind the source is left out"
        );
        // Without a name, the legend says its number; one point is drawn
        // as it is, open.
        let unnamed = project_structures(
            &geometry,
            &[structure(
                None,
                Some([0, 0, 255]),
                vec![Contour {
                    points: vec![[0.0; 3]],
                    closed: false,
                }],
            )],
        );
        assert_eq!(unnamed[0].label, "ROI 7");
        assert_eq!(unnamed[0].lines, vec![(vec![[0.0, 0.0]], false)]);
    }

    // A concave structure, a C of three arms, lies inside its silhouette,
    // which spans its hollow; every corner of the silhouette is one of its
    // points, anticlockwise.
    #[test]
    fn the_silhouette_is_the_convex_hull_and_holds_a_concave_structure() {
        let c: Vec<Point2> = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 2.0],
            [2.0, 2.0],
            [2.0, 8.0],
            [10.0, 8.0],
            [10.0, 10.0],
            [0.0, 10.0],
            // On an edge of the hull, and inside it: not corners.
            [5.0, 0.0],
            [5.0, 5.0],
            [5.0, 5.0],
        ];
        let hull = convex_hull(c.clone());
        assert_eq!(
            hull,
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            "anticlockwise from the lowest-leftmost"
        );
        let inside = |p: &Point2| {
            (0..hull.len()).all(|i| {
                let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
                (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= -1e-9
            })
        };
        assert!(c.iter().all(inside), "every point inside or on it");
        assert!(convex_hull(Vec::new()).is_empty());
        assert_eq!(convex_hull(vec![[1.0, 1.0], [1.0, 1.0]]), vec![[1.0, 1.0]]);
        assert_eq!(
            convex_hull(vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]),
            vec![[0.0, 0.0], [2.0, 2.0]],
            "points on one line: its ends"
        );
        assert_eq!(
            convex_hull(vec![[0.0, 0.0], [f64::NAN, 1.0], [1.0, 0.0], [0.0, 1.0]]).len(),
            3
        );
    }

    #[test]
    fn ticks_are_every_centimetre_either_side_of_the_isocentre() {
        assert_eq!(ticks(35.0), [-30.0, -20.0, -10.0, 10.0, 20.0, 30.0]);
        assert_eq!(ticks(10.0), [-10.0, 10.0]);
        assert!(ticks(9.9).is_empty());
        assert!(ticks(f64::NAN).is_empty());
    }

    fn point(jaws: Option<[f64; 4]>) -> PointGeometry {
        PointGeometry {
            path: NodePath::top(Part::Body, 0, 0x300A_00B0),
            angles: None,
            geometry: None,
            jaws,
            held: Default::default(),
            mlc: None,
            cumulative_weight: None,
        }
    }

    #[test]
    fn the_fit_shows_every_control_points_jaws_and_stays_while_stepping() {
        // Small jaws: the floor.
        let fit = Fit::of([[-50.0, 50.0, -42.5, 42.5]], 600.0, 400.0);
        assert_eq!(fit.extent, FIT_FLOOR_MM);
        assert!((fit.scale - 400.0 / 300.0).abs() < 1e-12);
        assert_eq!(
            fit.to_view([0.0, 0.0]),
            (300.0, 200.0),
            "the isocentre centred"
        );
        // Y is up the view.
        let (x, y) = fit.to_view([15.0, 15.0]);
        assert!(x > 300.0 && y < 200.0);
        // Wide jaws: they and a margin.
        let fit = Fit::of([[-200.0, 100.0, -50.0, 50.0]], 400.0, 400.0);
        assert!((fit.extent - 200.0 * (1.0 + FIT_MARGIN)).abs() < 1e-9);
        let (left, _) = fit.to_view([-200.0, 0.0]);
        assert!(left > 0.0, "X1 is in view");
        // A beam's fit is the same at every control point: it takes all its
        // jaws, whichever is shown.
        let beam = PlanBeam {
            label: "ARC".to_owned(),
            number: None,
            path: NodePath::top(Part::Body, 0, 0x300A_00B0),
            points: vec![
                point(Some([-50.0, 50.0, -60.0, 60.0])),
                point(Some([-180.0, 50.0, -40.0, 40.0])),
                point(None),
            ],
            mlc: None,
            position: Default::default(),
        };
        let fit = Fit::for_beam(&beam, 500.0, 300.0);
        assert!((fit.extent - 180.0 * (1.0 + FIT_MARGIN)).abs() < 1e-9);
        let (reach_x, reach_y) = fit.reach();
        assert!(reach_x > reach_y && reach_y >= fit.extent - 1e-9);
        // No size: nothing.
        assert_eq!(Fit::of([], 0.0, 0.0).scale, 0.0);
        assert_eq!(Fit::of([], 0.0, 0.0).reach(), (0.0, 0.0));
    }

    #[test]
    fn the_texts_read_as_the_design_writes_them() {
        let parts = angle_parts(Some(191.0), Some(30.0), Some(0.0));
        let line: Vec<String> = parts.iter().map(|(l, v)| format!("{l} {v}")).collect();
        assert_eq!(
            line.join(" \u{00B7} "),
            "Gantry 191.0° · Coll 30.0° · Couch 0.0°"
        );
        assert_eq!(angle_parts(None, None, None)[2].1, "\u{2014}");
        // The same line as the stepper's readout.
        let values = crate::graphics::stepping::PointValues {
            gantry: Some(191.0),
            collimator: Some(30.0),
            couch: Some(0.0),
            ..Default::default()
        };
        assert_eq!(
            crate::graphics::stepping::readout(&values).angles,
            line.join(" \u{00B7} ")
        );
        assert_eq!(weight_text(Some(0.0)), "0.0000");
        assert_eq!(weight_text(Some(0.25)), "0.2500");
        assert_eq!(weight_text(None), "\u{2014}");
        assert_eq!(jaw_text(Some([-50.0, 50.0])), "\u{2212}50.0 / 50.0");
        assert_eq!(jaw_text(None), "\u{2014}");
        let aperture = Aperture {
            pairs: 60,
            open_pairs: 18,
            ..Aperture::default()
        };
        assert_eq!(open_leaves_text(&aperture), "18 of 60 pairs");
        assert_eq!(open_leaves_text(&Aperture::default()), "\u{2014}");
        assert_eq!(
            pending_note("1 · ARC1"),
            "Beam 1 · ARC1 has a pending edit. The view shows the edited plan;"
        );
    }
}
