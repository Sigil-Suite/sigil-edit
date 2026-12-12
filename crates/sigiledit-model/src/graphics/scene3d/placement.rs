// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The volume placed in patient coordinates (11.4), and the current slice
//! drawn as a plane in it (11.5).
//!
//! - [`VolumeBox`]: the eight corners of the volume, in LPS mm, from the
//!   true positions of its first and last slices, its row and column
//!   directions and pixel spacing, each slice counting for half its
//!   thickness beyond its centre. A tilted stack gives a sheared box, as
//!   its slices are; irregular spacing changes nothing, as only the end
//!   slices place it.
//! - [`slice_plane`]: the quad slice *i* covers, its pixels' outer edges
//!   included, from [`Volume::point`], so it sits where the 2D view's slice
//!   is.
//! - [`slice_readout`]: the viewport's *Slice plane n / N*.
//! - [`VolumeBox::labels`]: where the orientation labels R, L, A, P, H and
//!   F sit: just outside the box, on its centre's line to each side of the
//!   patient.

use super::super::volume::{SliceValues, Vec3, Volume, add_scaled, dot, sub};

/// The volume's eight corners, in LPS mm: corner `i` is at the first
/// column's edge or the last's (bit 0), the first row's or the last's (bit
/// 1), and the first slice's or the last's (bit 2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeBox {
    /// The corners.
    pub corners: [Vec3; 8],
}

/// The box's twelve edges, as pairs of corners.
pub const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// How far past the box the orientation labels sit, as a share of its
/// largest half-extent.
const LABEL_MARGIN: f64 = 0.12;

impl VolumeBox {
    /// The box of `volume`; `None` with no slices.
    pub fn of<S: SliceValues>(volume: &Volume<S>) -> Option<VolumeBox> {
        let last = volume.slices.len().checked_sub(1)?;
        let g = &volume.geometry;
        let normal = g.normal();
        let (right, bottom) = (g.columns as f64 - 0.5, g.rows as f64 - 0.5);
        let mut corners = [[0.0; 3]; 8];
        for (index, corner) in corners.iter_mut().enumerate() {
            let column = if index & 1 == 0 { -0.5 } else { right };
            let row = if index & 2 == 0 { -0.5 } else { bottom };
            let (slice, side) = if index & 4 == 0 {
                (0, -1.0)
            } else {
                (last, 1.0)
            };
            let on_slice = volume.point(slice, column, row)?;
            *corner = add_scaled(on_slice, normal, side * g.half_thickness);
        }
        Some(VolumeBox { corners })
    }

    /// Its centre: the mean of its corners.
    pub fn centre(&self) -> Vec3 {
        let mut sum = [0.0; 3];
        for corner in &self.corners {
            for axis in 0..3 {
                sum[axis] += corner[axis] / 8.0;
            }
        }
        sum
    }

    /// How far it reaches from its centre along `direction` (one long).
    pub fn reach(&self, direction: Vec3) -> f64 {
        let centre = self.centre();
        self.corners
            .iter()
            .map(|corner| dot(sub(*corner, centre), direction))
            .fold(0.0, f64::max)
    }

    /// Its longest diagonal, in mm.
    pub fn diagonal(&self) -> f64 {
        let mut longest: f64 = 0.0;
        for a in &self.corners {
            for b in &self.corners {
                let d = sub(*a, *b);
                longest = longest.max(dot(d, d).sqrt());
            }
        }
        longest
    }

    /// The orientation labels and where each sits, in LPS mm: R, L, A, P,
    /// H and F, each just outside the box from its centre towards that
    /// side of the patient.
    pub fn labels(&self) -> [(&'static str, Vec3); 6] {
        let centre = self.centre();
        let margin = LABEL_MARGIN
            * [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
                .iter()
                .map(|axis| self.reach(*axis))
                .fold(0.0, f64::max);
        let at = |direction: Vec3| add_scaled(centre, direction, self.reach(direction) + margin);
        [
            ("R", at([-1.0, 0.0, 0.0])),
            ("L", at([1.0, 0.0, 0.0])),
            ("A", at([0.0, -1.0, 0.0])),
            ("P", at([0.0, 1.0, 0.0])),
            ("H", at([0.0, 0.0, 1.0])),
            ("F", at([0.0, 0.0, -1.0])),
        ]
    }
}

/// The quad slice `index` of `volume` covers, its pixels' outer edges
/// included, corner by corner round it; `None` when there is no such slice.
pub fn slice_plane<S: SliceValues>(volume: &Volume<S>, index: usize) -> Option<[Vec3; 4]> {
    let g = &volume.geometry;
    let (right, bottom) = (g.columns as f64 - 0.5, g.rows as f64 - 0.5);
    Some([
        volume.point(index, -0.5, -0.5)?,
        volume.point(index, right, -0.5)?,
        volume.point(index, right, bottom)?,
        volume.point(index, -0.5, bottom)?,
    ])
}

/// The 3D viewport's readout of slice `index` (from 0) of `count`: *Slice
/// plane 88 / 180*.
pub fn slice_readout(index: usize, count: usize) -> String {
    format!("Slice plane {} / {count}", index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::volume::tests::axial;
    use crate::graphics::volume::{Geometry, VolumeSlice};

    fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    // An axial stack: 2 × 2 pixels 1 mm apart from (0, 0), slices at z 0
    // and 2, each half a millimetre thick either side.
    #[test]
    fn an_axial_box_spans_the_pixels_edges_and_the_end_slices_thickness() {
        let volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4])]);
        let placed = VolumeBox::of(&volume).unwrap();
        assert!(close(placed.corners[0], [-0.5, -0.5, -0.5]));
        assert!(close(placed.corners[1], [1.5, -0.5, -0.5]));
        assert!(close(placed.corners[2], [-0.5, 1.5, -0.5]));
        assert!(close(placed.corners[7], [1.5, 1.5, 2.5]));
        assert!(close(placed.centre(), [0.5, 0.5, 1.0]));
        assert!((placed.reach([0.0, 0.0, 1.0]) - 1.5).abs() < 1e-9);
        let empty: Volume<Vec<f32>> = Volume {
            geometry: volume.geometry,
            slices: Vec::new(),
        };
        assert_eq!(VolumeBox::of(&empty), None);
        // Every edge joins corners that differ in one bit.
        for (a, b) in EDGES {
            assert_eq!((a ^ b).count_ones(), 1, "{a} {b}");
        }
    }

    // Irregular spacing: only the end slices place the box.
    #[test]
    fn an_irregular_stack_is_placed_by_its_end_slices() {
        let volume = axial(&[(0.0, [0.0; 4]), (1.0, [0.0; 4]), (5.0, [0.0; 4])]);
        let placed = VolumeBox::of(&volume).unwrap();
        assert!(close(placed.corners[4], [-0.5, -0.5, 5.5]));
        assert!(close(placed.corners[3], [1.5, 1.5, -0.5]));
    }

    // A tilted stack: each slice 1 mm further along y as it goes 2 mm up
    // z. The box is sheared as the slices are.
    #[test]
    fn a_tilted_stack_gives_a_sheared_box() {
        let mut volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4])]);
        volume.slices[1].position = [0.0, 1.0, 2.0];
        let placed = VolumeBox::of(&volume).unwrap();
        assert!(close(placed.corners[0], [-0.5, -0.5, -0.5]));
        assert!(close(placed.corners[4], [-0.5, 0.5, 2.5]));
        assert!(close(placed.corners[6], [-0.5, 2.5, 2.5]));
    }

    // Patient coordinates: a sagittal stack's box is placed by its own
    // orientation, not as if axial.
    #[test]
    fn a_sagittal_stack_is_placed_in_patient_coordinates() {
        let volume = Volume {
            geometry: Geometry {
                rows: 4,
                columns: 2,
                // Rows run Posterior, columns down (Inferior).
                row_direction: [0.0, 1.0, 0.0],
                column_direction: [0.0, 0.0, -1.0],
                pixel_spacing: [2.0, 1.0],
                half_thickness: 1.0,
            },
            // In order along the normal, row × column = (−1, 0, 0): from
            // the patient's Left to the Right.
            slices: vec![
                VolumeSlice {
                    position: [12.0, 0.0, 0.0],
                    values: vec![0.0; 8],
                },
                VolumeSlice {
                    position: [10.0, 0.0, 0.0],
                    values: vec![0.0; 8],
                },
            ],
        };
        let placed = VolumeBox::of(&volume).unwrap();
        assert!(close(placed.corners[0], [13.0, -0.5, 1.0]));
        assert!(close(placed.corners[3], [13.0, 1.5, -7.0]));
        assert!(close(placed.corners[7], [9.0, 1.5, -7.0]));
        assert!(close(placed.centre(), [11.0, 0.5, -3.0]));
    }

    #[test]
    fn the_slice_plane_covers_the_slices_pixels_where_the_2d_view_shows_it() {
        let volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4]), (4.0, [0.0; 4])]);
        let plane = slice_plane(&volume, 1).unwrap();
        assert!(close(plane[0], [-0.5, -0.5, 2.0]));
        assert!(close(plane[1], [1.5, -0.5, 2.0]));
        assert!(close(plane[2], [1.5, 1.5, 2.0]));
        assert!(close(plane[3], [-0.5, 1.5, 2.0]));
        // Stepping a slice moves it to that slice's true position.
        assert!(close(
            slice_plane(&volume, 2).unwrap()[0],
            [-0.5, -0.5, 4.0]
        ));
        assert_eq!(slice_plane(&volume, 3), None);
        assert_eq!(slice_readout(87, 180), "Slice plane 88 / 180");
        assert_eq!(slice_readout(0, 3), "Slice plane 1 / 3");
    }

    #[test]
    fn each_label_sits_outside_the_box_on_its_side_of_the_patient() {
        let volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4])]);
        let placed = VolumeBox::of(&volume).unwrap();
        let centre = placed.centre();
        let labels = placed.labels();
        let names: Vec<&str> = labels.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["R", "L", "A", "P", "H", "F"]);
        for ((name, at), direction) in labels.iter().zip([
            [-1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ]) {
            let along = dot(sub(*at, centre), direction);
            assert!(along > placed.reach(direction), "{name} outside the box");
            // On the centre's line to that side.
            let off = sub(sub(*at, centre), direction.map(|d| d * along));
            assert!(dot(off, off) < 1e-18, "{name}");
        }
    }
}
