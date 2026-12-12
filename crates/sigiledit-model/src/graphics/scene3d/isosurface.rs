// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A surface where a volume's values cross a level: the RT Dose's isodose
//! surface (11.9) and a structure's surface (11.7, from its occupancy grid,
//! [`super::stacking::occupancy`]).
//!
//! Marching tetrahedra: each cell between eight neighbouring voxels is cut
//! into six tetrahedra about its long diagonal, and each tetrahedron whose
//! corners lie both above and below the level gives one or two triangles,
//! their corners linear along its edges. It needs no lookup table and
//! leaves no hole between cells. Each voxel is at its slice's true position
//! ([`Volume::point`]), so irregular spacing and a tilted stack are kept.
//! A corner with no value (blank, or not a number) puts no triangle in its
//! cell.
//!
//! A grid of more than [`MAX_CELLS`] cells is stepped evenly: every *n*th
//! voxel along each axis, the ends kept, so a large dose grid still gives
//! its surface at once.
//!
//! Each triangle's normal points from the side above the level to the side
//! below it: outwards, for a dose's high region or a structure's inside.

use super::super::volume::{SliceValues, Vec3, Volume, cross, dot, normalize, sub};

/// The most cells a surface is taken over: a larger grid is stepped.
pub const MAX_CELLS: usize = 1 << 21;

/// A triangle mesh in patient space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// The triangles, their corners in LPS mm.
    pub triangles: Vec<[Vec3; 3]>,
    /// Each triangle's normal, one long, pointing to where the values are
    /// below the level.
    pub normals: Vec<Vec3>,
}

impl Mesh {
    /// Whether it has no triangles.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }
}

/// The six tetrahedra of a cell, by its corners: corner `i` is one voxel
/// on along columns with bit 0, rows with bit 1, slices with bit 2. Each
/// shares the diagonal from corner 0 to corner 7.
const TETRAHEDRA: [[usize; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 3, 2, 7],
    [0, 2, 6, 7],
    [0, 6, 4, 7],
    [0, 4, 5, 7],
    [0, 5, 1, 7],
];

/// Values at or below this have none.
const BLANK_BELOW: f32 = -1.0e38;

/// The indexes along an axis of `count` voxels, every `step`th, the last
/// kept.
fn stepped(count: usize, step: usize) -> Vec<usize> {
    let mut out: Vec<usize> = (0..count).step_by(step.max(1)).collect();
    if count > 0 && out.last() != Some(&(count - 1)) {
        out.push(count - 1);
    }
    out
}

/// The surface where `volume`'s values cross `level`: see the module
/// description. Empty when no value is above it, or none below.
pub fn isosurface<S: SliceValues>(volume: &Volume<S>, level: f64) -> Mesh {
    isosurface_within(volume, level, MAX_CELLS)
}

/// [`isosurface`], over at most about `max_cells` cells.
pub fn isosurface_within<S: SliceValues>(volume: &Volume<S>, level: f64, max_cells: usize) -> Mesh {
    let g = &volume.geometry;
    let slices = volume.slices.len();
    let mut mesh = Mesh::default();
    if slices < 2 || g.columns < 2 || g.rows < 2 || !level.is_finite() {
        return mesh;
    }
    let cells = (g.columns - 1) * (g.rows - 1) * (slices - 1);
    let mut step = 1;
    while cells / (step * step * step) > max_cells.max(1) {
        step += 1;
    }
    let (columns, rows, planes) = (
        stepped(g.columns, step),
        stepped(g.rows, step),
        stepped(slices, step),
    );
    let corner_value = |c: usize, r: usize, s: usize| -> Option<f64> {
        let value = volume.at(s, c, r)?;
        (value > BLANK_BELOW && value.is_finite()).then_some(f64::from(value))
    };
    for pair_s in planes.windows(2) {
        for pair_r in rows.windows(2) {
            for pair_c in columns.windows(2) {
                let mut values = [0.0; 8];
                let mut points = [[0.0; 3]; 8];
                let mut usable = true;
                let (mut above, mut below) = (false, false);
                for (corner, (value, point)) in values.iter_mut().zip(&mut points).enumerate() {
                    let c = pair_c[corner & 1];
                    let r = pair_r[(corner >> 1) & 1];
                    let s = pair_s[(corner >> 2) & 1];
                    match (corner_value(c, r, s), volume.point(s, c as f64, r as f64)) {
                        (Some(v), Some(p)) => {
                            *value = v;
                            *point = p;
                            above |= v >= level;
                            below |= v < level;
                        }
                        _ => usable = false,
                    }
                }
                if !usable || !above || !below {
                    continue;
                }
                for tetrahedron in TETRAHEDRA {
                    let corners = tetrahedron.map(|i| (points[i], values[i]));
                    tetrahedron_surface(&corners, level, &mut mesh);
                }
            }
        }
    }
    mesh
}

/// The point on the edge from `a` to `b` where the value is `level`.
fn on_edge(a: (Vec3, f64), b: (Vec3, f64), level: f64) -> Vec3 {
    let t = if (b.1 - a.1).abs() > 0.0 {
        ((level - a.1) / (b.1 - a.1)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    [0, 1, 2].map(|i| a.0[i] + (b.0[i] - a.0[i]) * t)
}

/// Adds to `mesh` the triangle with corners `points`, its normal turned to
/// point away from `inside`, a point above the level.
fn add_triangle(mesh: &mut Mesh, points: [Vec3; 3], inside: Vec3) {
    let normal = cross(sub(points[1], points[0]), sub(points[2], points[0]));
    if dot(normal, normal) <= 1e-24 {
        return;
    }
    let centroid = [0, 1, 2].map(|i| (points[0][i] + points[1][i] + points[2][i]) / 3.0);
    let (points, normal) = if dot(normal, sub(centroid, inside)) < 0.0 {
        ([points[0], points[2], points[1]], normal.map(|v| -v))
    } else {
        (points, normal)
    };
    mesh.triangles.push(points);
    mesh.normals.push(normalize(normal));
}

/// Adds to `mesh` the surface at `level` inside one tetrahedron.
fn tetrahedron_surface(corners: &[(Vec3, f64); 4], level: f64, mesh: &mut Mesh) {
    let (inside, outside): (Vec<usize>, Vec<usize>) = (0..4).partition(|&i| corners[i].1 >= level);
    let mean = |of: &[usize]| {
        let mut sum = [0.0; 3];
        for &i in of {
            for (axis, value) in sum.iter_mut().enumerate() {
                *value += corners[i].0[axis] / of.len() as f64;
            }
        }
        sum
    };
    match (inside.len(), outside.len()) {
        (1, 3) => {
            let a = corners[inside[0]];
            let points = [0, 1, 2].map(|k| on_edge(a, corners[outside[k]], level));
            add_triangle(mesh, points, a.0);
        }
        (3, 1) => {
            let b = corners[outside[0]];
            let points = [0, 1, 2].map(|k| on_edge(corners[inside[k]], b, level));
            add_triangle(mesh, points, mean(&inside));
        }
        (2, 2) => {
            let (a0, a1) = (corners[inside[0]], corners[inside[1]]);
            let (b0, b1) = (corners[outside[0]], corners[outside[1]]);
            let p00 = on_edge(a0, b0, level);
            let p01 = on_edge(a0, b1, level);
            let p11 = on_edge(a1, b1, level);
            let p10 = on_edge(a1, b0, level);
            let centre = mean(&inside);
            add_triangle(mesh, [p00, p01, p11], centre);
            add_triangle(mesh, [p00, p11, p10], centre);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::reformat::BLANK;
    use crate::graphics::volume::{Geometry, VolumeSlice};

    /// A volume of `n` × `n` voxels 1 mm apart on slices at `zs`, its
    /// value `value(x, y, z)` at each voxel.
    fn field(n: usize, zs: &[f64], value: impl Fn(f64, f64, f64) -> f32) -> Volume<Vec<f32>> {
        Volume {
            geometry: Geometry {
                rows: n,
                columns: n,
                row_direction: [1.0, 0.0, 0.0],
                column_direction: [0.0, 1.0, 0.0],
                pixel_spacing: [1.0, 1.0],
                half_thickness: 0.5,
            },
            slices: zs
                .iter()
                .map(|&z| VolumeSlice {
                    position: [0.0, 0.0, z],
                    values: (0..n * n)
                        .map(|i| value((i % n) as f64, (i / n) as f64, z))
                        .collect(),
                })
                .collect(),
        }
    }

    fn sphere(n: usize) -> Volume<Vec<f32>> {
        let c = (n as f64 - 1.0) / 2.0;
        let zs: Vec<f64> = (0..n).map(|z| z as f64).collect();
        field(n, &zs, |x, y, z| {
            (10.0 - ((x - c).powi(2) + (y - c).powi(2) + (z - c).powi(2)).sqrt()) as f32
        })
    }

    // @req-11.9: every corner of the surface lies at the chosen level.
    #[test]
    fn a_ramps_surface_lies_on_the_level() {
        // A linear ramp along z: the surface is the plane z = 2.5, and
        // linear interpolation finds it exactly.
        let zs = [0.0, 1.0, 2.0, 3.0, 4.0];
        let volume = field(4, &zs, |_, _, z| (10.0 * z) as f32);
        let mesh = isosurface(&volume, 25.0);
        assert!(!mesh.is_empty());
        for triangle in &mesh.triangles {
            for corner in triangle {
                assert!((corner[2] - 2.5).abs() < 1e-9, "{corner:?}");
            }
        }
        // Normals point to the lower values: down z.
        for normal in &mesh.normals {
            assert!((normal[2] + 1.0).abs() < 1e-9, "{normal:?}");
        }
        // The plane's area, 3 × 3 mm, is covered once.
        let area: f64 = mesh
            .triangles
            .iter()
            .map(|t| {
                let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                dot(n, n).sqrt() / 2.0
            })
            .sum();
        assert!((area - 9.0).abs() < 1e-6, "{area}");
    }

    #[test]
    fn a_spheres_surface_is_round_at_its_radius() {
        // Value 10 − distance from the centre: level 6 is the sphere of
        // radius 4.
        let mesh = isosurface(&sphere(12), 6.0);
        assert!(mesh.triangles.len() > 100);
        let c = 5.5;
        for corner in mesh.triangles.iter().flatten() {
            let r = ((corner[0] - c).powi(2) + (corner[1] - c).powi(2) + (corner[2] - c).powi(2))
                .sqrt();
            assert!((r - 4.0).abs() < 0.2, "{r}");
        }
        // Outwards.
        for (triangle, normal) in mesh.triangles.iter().zip(&mesh.normals) {
            let out = sub(triangle[0], [c, c, c]);
            assert!(dot(*normal, out) > 0.0);
        }
    }

    #[test]
    fn a_level_above_the_maximum_or_below_the_minimum_gives_nothing() {
        assert!(isosurface(&sphere(8), 11.0).is_empty());
        assert!(isosurface(&sphere(8), -100.0).is_empty());
        assert!(isosurface(&sphere(8), f64::NAN).is_empty());
    }

    // Irregular spacing: each voxel at its slice's true position.
    #[test]
    fn irregular_slices_keep_their_true_positions() {
        let zs = [0.0, 1.0, 4.0];
        let volume = field(3, &zs, |_, _, z| z as f32);
        let mesh = isosurface(&volume, 2.5);
        assert!(!mesh.is_empty());
        for corner in mesh.triangles.iter().flatten() {
            assert!((corner[2] - 2.5).abs() < 1e-9, "{corner:?}");
        }
    }

    #[test]
    fn a_blank_corner_puts_no_triangle_in_its_cell() {
        let zs = [0.0, 1.0, 2.0];
        let mut volume = field(2, &zs, |_, _, z| z as f32);
        let full = isosurface(&volume, 0.5);
        assert!(!full.is_empty());
        volume.slices[0].values[0] = BLANK;
        let holed = isosurface(&volume, 0.5);
        assert!(holed.is_empty(), "the only cell crossing 0.5 has a blank");
        assert!(!isosurface(&volume, 1.5).is_empty());
    }

    // The cell cap: a large grid is stepped, and still gives its surface.
    #[test]
    fn a_large_grid_is_stepped_to_the_cap() {
        let volume = sphere(16);
        let full = isosurface(&volume, 6.0);
        let capped = isosurface_within(&volume, 6.0, 500);
        assert!(!capped.is_empty());
        assert!(capped.triangles.len() < full.triangles.len() / 2);
        assert_eq!(stepped(10, 3), [0, 3, 6, 9]);
        assert_eq!(stepped(11, 3), [0, 3, 6, 9, 10]);
    }
}
