// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Structure Set in 3D (11.7): each structure's outline where the
//! slice plane shown cuts it, in patient space, in its colour, and its
//! optional surface.
//!
//! - [`slice_contours`]: a 3D line per contour, of each structure the
//!   Structures section draws ([`super::super::overlay::StructureOverlays::drawn`]),
//!   that lies on the slice plane the 3D view shows, as the Axial view
//!   draws it: so a structure hidden by its checkbox, or with no colour or
//!   no contours, draws nothing in 3D as in 2D. A closed contour's line is
//!   closed. Every slice's contour stacked (0.3.0) drew each structure as
//!   stripes, which with dozens of structures hid the volume and cost tens
//!   of ms a draw (bug 1034): its shape in 3D is its surface.
//! - [`occupancy`]: a structure's inside as a grid of 1 and 0 on its
//!   contours' own planes, each at its true position: each plane's contours
//!   filled even-odd ([`fill_spans`]) on a grid of cells about
//!   [`OCCUPANCY_CELL_MM`] across, with an empty plane one usual spacing
//!   beyond its first and last contours, and either side of a gap in its
//!   planes, so its surface closes there and never bridges the gap.
//!   [`super::isosurface::isosurface`] at 0.5 gives the surface.

use super::super::contours::{Contour, ViewPoint, fill_spans};
use super::super::geometry::{spacings, usual_spacing};
use super::super::overlay::Drawn;
use super::super::reformat::ViewFrame;
use super::super::volume::{Geometry, Vec3, Volume, VolumeSlice, cross, dot, normalize, sub};
use super::{CONTOUR_WIDTH, Line3};

/// The occupancy grid's cell, in mm.
pub const OCCUPANCY_CELL_MM: f64 = 1.0;

/// The most cells across an occupancy grid's plane, each way: a larger
/// structure gets larger cells.
pub const OCCUPANCY_MAX_CELLS: usize = 256;

/// Contours on planes further apart than this many usual spacings have a
/// gap between them.
const GAP_FACTOR: f64 = 1.5;

/// The contours of `drawn` that lie on the plane `frame`, each point
/// within `tolerance` mm of it along its normal, each a line in its
/// structure's colour, in order: see the module description.
pub fn slice_contours(drawn: &[Drawn], frame: &ViewFrame, tolerance: f64) -> Vec<Line3> {
    let normal = frame.normal();
    drawn
        .iter()
        .flat_map(|structure| {
            let [r, g, b] = structure.color;
            structure
                .contours
                .iter()
                .filter(move |contour| {
                    !contour.points.is_empty()
                        && contour
                            .points
                            .iter()
                            .all(|p| dot(sub(*p, frame.origin), normal).abs() <= tolerance)
                })
                .map(move |contour| Line3 {
                    points: contour.points.clone(),
                    closed: contour.closed,
                    colour: [r, g, b, 255],
                    width: CONTOUR_WIDTH,
                })
        })
        .collect()
}

/// The normal of a contour's plane: Newell's method; `None` for a contour
/// with no area.
fn plane_normal(points: &[Vec3]) -> Option<Vec3> {
    let mut normal = [0.0; 3];
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
        normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
        normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let length = dot(normal, normal).sqrt();
    (length > 1e-12).then(|| normal.map(|n| n / length))
}

/// `contours`' inside as a grid of 1 (inside) and 0 on their own planes:
/// see the module description. `None` with no closed contour of any area.
pub fn occupancy(contours: &[Contour]) -> Option<Volume<Vec<f32>>> {
    let closed: Vec<&Contour> = contours
        .iter()
        .filter(|c| c.closed && c.points.len() >= 3)
        .collect();
    let mut normal = closed.iter().find_map(|c| plane_normal(&c.points))?;
    // Point it along the patient's axis it is nearest, positive, so the
    // planes run one way.
    let largest = (0..3)
        .max_by(|a, b| normal[*a].abs().total_cmp(&normal[*b].abs()))
        .unwrap_or(2);
    if normal[largest] < 0.0 {
        normal = normal.map(|v| -v);
    }
    // In-plane axes, `u × v = normal`.
    let helper = if normal[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let towards = dot(helper, normal);
    let u = normalize([0, 1, 2].map(|i| helper[i] - normal[i] * towards));
    let v = cross(normal, u);
    // Each contour's place along the normal and its points in (u, v).
    let mut planes: Vec<(f64, Vec<Vec<ViewPoint>>)> = Vec::new();
    let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for contour in &closed {
        let along = contour.points.iter().map(|p| dot(*p, normal)).sum::<f64>()
            / contour.points.len() as f64;
        let polygon: Vec<ViewPoint> = contour
            .points
            .iter()
            .map(|p| (dot(*p, u), dot(*p, v)))
            .collect();
        for (x, y) in &polygon {
            low = [low[0].min(*x), low[1].min(*y)];
            high = [high[0].max(*x), high[1].max(*y)];
        }
        match planes.iter_mut().find(|(at, _)| (at - along).abs() < 1e-3) {
            Some((_, polygons)) => polygons.push(polygon),
            None => planes.push((along, vec![polygon])),
        }
    }
    planes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let extent = (high[0] - low[0]).max(high[1] - low[1]);
    let cell = OCCUPANCY_CELL_MM.max(extent / (OCCUPANCY_MAX_CELLS - 2) as f64);
    // One empty cell round the edge, so the surface closes there.
    let origin = [low[0] - cell, low[1] - cell];
    let columns = ((high[0] - low[0]) / cell).ceil() as usize + 3;
    let rows = ((high[1] - low[1]) / cell).ceil() as usize + 3;
    let distances: Vec<f64> = planes.iter().map(|(at, _)| *at).collect();
    let usual = usual_spacing(&spacings(&distances)).unwrap_or(2.0 * cell);
    let fill = |polygons: &[Vec<ViewPoint>]| -> Vec<f32> {
        let mut values = vec![0.0f32; columns * rows];
        for row in 0..rows {
            let y = origin[1] + row as f64 * cell;
            for (start, end) in fill_spans(polygons, y) {
                for column in 0..columns {
                    let x = origin[0] + column as f64 * cell;
                    if x >= start && x < end {
                        values[row * columns + column] = 1.0;
                    }
                }
            }
        }
        values
    };
    let empty = vec![0.0f32; columns * rows];
    let mut slices: Vec<(f64, Vec<f32>)> = Vec::new();
    for (index, (along, polygons)) in planes.iter().enumerate() {
        let gap_before = index > 0 && along - planes[index - 1].0 > GAP_FACTOR * usual + 1e-6;
        if index == 0 || gap_before {
            slices.push((along - usual, empty.clone()));
        }
        slices.push((*along, fill(polygons)));
        let gap_after = planes
            .get(index + 1)
            .is_some_and(|(next, _)| next - along > GAP_FACTOR * usual + 1e-6);
        if index + 1 == planes.len() || gap_after {
            slices.push((along + usual, empty.clone()));
        }
    }
    let place = |along: f64| -> Vec3 {
        [0, 1, 2].map(|i| normal[i] * along + u[i] * origin[0] + v[i] * origin[1])
    };
    Some(Volume {
        geometry: Geometry {
            rows,
            columns,
            row_direction: u,
            column_direction: v,
            pixel_spacing: [cell, cell],
            half_thickness: usual / 2.0,
        },
        slices: slices
            .into_iter()
            .map(|(along, values)| VolumeSlice {
                position: place(along),
                values,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::overlay::DrawStyle;
    use crate::graphics::scene3d::isosurface::isosurface;

    fn square(z: f64, half: f64) -> Contour {
        Contour {
            points: vec![
                [-half, -half, z],
                [half, -half, z],
                [half, half, z],
                [-half, half, z],
            ],
            closed: true,
        }
    }

    #[test]
    fn the_contours_on_the_slice_plane_show_in_their_structures_colour() {
        let ptv = vec![square(0.0, 4.0), square(2.0, 4.0), square(4.0, 4.0)];
        let open = vec![Contour {
            points: vec![[0.0, 0.0, 2.0], [1.0, 0.0, 2.0]],
            closed: false,
        }];
        let drawn = [
            Drawn {
                roi_number: "1",
                color: [255, 0, 0],
                external: false,
                contours: &ptv,
                items: &[0, 1, 2],
                style: DrawStyle::Line,
            },
            Drawn {
                roi_number: "2",
                color: [0, 255, 0],
                external: false,
                contours: &open,
                items: &[0],
                style: DrawStyle::Fill,
            },
        ];
        // The axial plane at z 2, a little off it within the tolerance.
        let plane = |z: f64| ViewFrame {
            origin: [-8.0, -8.0, z],
            right: [1.0, 0.0, 0.0],
            down: [0.0, 1.0, 0.0],
            size: [16.0, 16.0],
        };
        let lines = slice_contours(&drawn, &plane(2.2), 0.5);
        assert_eq!(
            lines.len(),
            2,
            "one contour each on the plane, not every slice"
        );
        assert_eq!(lines[0].colour, [255, 0, 0, 255]);
        assert_eq!(lines[0].points, ptv[1].points, "at its own z");
        assert!(lines[0].closed);
        assert_eq!(lines[1].colour, [0, 255, 0, 255]);
        assert!(!lines[1].closed, "an open contour stays open");
        // Between the slices: none.
        assert!(slice_contours(&drawn, &plane(1.0), 0.5).is_empty());
        // A hidden structure, or one with no colour, is not among those
        // drawn: nothing.
        assert!(slice_contours(&[], &plane(2.0), 0.5).is_empty());
    }

    // The occupancy of a prism: three 8 mm squares 2 mm apart.
    #[test]
    fn a_prisms_occupancy_is_its_inside_on_its_planes() {
        let prism = [square(0.0, 4.0), square(2.0, 4.0), square(4.0, 4.0)];
        let grid = occupancy(&prism).unwrap();
        // Its planes, with an empty one beyond each end, 2 mm out.
        let zs: Vec<f64> = (0..grid.slices.len()).map(|s| grid.distance(s)).collect();
        assert_eq!(zs, [-2.0, 0.0, 2.0, 4.0, 6.0]);
        assert_eq!(grid.geometry.normal(), [0.0, 0.0, 1.0]);
        let inside = |slice: usize| {
            grid.slices[slice]
                .values
                .iter()
                .filter(|v| **v == 1.0)
                .count()
        };
        assert_eq!(inside(0), 0);
        assert_eq!(inside(4), 0);
        // 8 mm across, 1 mm cells, whose centres inside: 8 × 8.
        assert_eq!(inside(2), 64);
        // A cell centre inside the square is 1, one outside is 0.
        let at = |point: Vec3| {
            let (column, row) = grid.in_plane(2, point);
            grid.at(2, column.round() as usize, row.round() as usize)
        };
        assert_eq!(at([0.0, 0.0, 2.0]), Some(1.0));
        assert_eq!(at([5.0, 0.0, 2.0]), Some(0.0));
        // Its surface at 0.5 wraps it: from z −1 to 5, about ±4 across.
        let mesh = isosurface(&grid, 0.5);
        assert!(!mesh.is_empty());
        for corner in mesh.triangles.iter().flatten() {
            assert!(corner[2] >= -1.0 - 1e-9 && corner[2] <= 5.0 + 1e-9);
            assert!(corner[0].abs() <= 5.0 && corner[1].abs() <= 5.0);
        }
    }

    // The surface does not bridge a gap in the structure's planes.
    #[test]
    fn a_gap_between_planes_is_closed_off_not_bridged() {
        let parts = [
            square(0.0, 4.0),
            square(2.0, 4.0),
            square(10.0, 4.0),
            square(12.0, 4.0),
        ];
        let grid = occupancy(&parts).unwrap();
        let zs: Vec<f64> = (0..grid.slices.len()).map(|s| grid.distance(s)).collect();
        assert_eq!(zs, [-2.0, 0.0, 2.0, 4.0, 8.0, 10.0, 12.0, 14.0]);
        let mesh = isosurface(&grid, 0.5);
        for corner in mesh.triangles.iter().flatten() {
            assert!(
                !(corner[2] > 3.0 + 1e-9 && corner[2] < 9.0 - 1e-9),
                "nothing in the gap: {corner:?}"
            );
        }
        // No closed contour of any area: nothing.
        assert!(occupancy(&[]).is_none());
        let line = Contour {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
            closed: true,
        };
        assert!(occupancy(&[line]).is_none());
    }

    #[test]
    fn a_sagittal_structure_gets_its_own_planes() {
        // Squares in the plane x = const, 3 mm apart.
        let sagittal = |x: f64| Contour {
            points: vec![
                [x, -2.0, -2.0],
                [x, 2.0, -2.0],
                [x, 2.0, 2.0],
                [x, -2.0, 2.0],
            ],
            closed: true,
        };
        let grid = occupancy(&[sagittal(0.0), sagittal(3.0)]).unwrap();
        let normal = grid.geometry.normal();
        assert!((normal[0] - 1.0).abs() < 1e-9, "{normal:?}");
        let zs: Vec<f64> = (0..grid.slices.len()).map(|s| grid.distance(s)).collect();
        assert_eq!(zs, [-3.0, 0.0, 3.0, 6.0]);
        // Its slices sit at their true x.
        let first = grid.point(1, 0.0, 0.0).unwrap();
        assert!((first[0] - 0.0).abs() < 1e-9);
        let d = sub(grid.point(2, 0.0, 0.0).unwrap(), first);
        assert!((d[0] - 3.0).abs() < 1e-9 && d[1].abs() < 1e-9 && d[2].abs() < 1e-9);
    }
}
