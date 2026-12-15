// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A series' values on a regular grid, for the 3D view's volume texture
//! (the Feature's sampling decisions): what `sigiledit-render` uploads as
//! its 3D texture and samples by hand in its slab pass, and what
//! [`super::slab::slab_value`] samples on the CPU to check it.
//!
//! - A stack of evenly spaced slices is taken as it is. Its grid's third
//!   axis runs from the first slice's position to the next, so a tilted
//!   stack keeps its in-plane shear.
//! - Irregular spacing, or a missing-slice gap, is resampled to a regular
//!   grid along the slice normal, the usual spacing apart, from the true
//!   slice positions: linear between the two slices either side. A plane
//!   that falls inside a gap is [`BLANK`], and the sampling never
//!   interpolates across a blank value, so nothing is made up there
//!   (11.22).
//! - A grid larger than the device takes is decimated evenly: every *n*th
//!   column, row or plane, so it fits the 3D texture limit along each axis
//!   and a total number of values.
//!
//! [`VolumeGrid::to_voxel`] gives a patient point's place on the grid, in
//! voxels (centres at whole numbers): the affine the shader is given.

use super::super::geometry::{Gap, across_gap, spacing_range, spacings, usual_spacing};
use super::super::reformat::BLANK;
use super::super::volume::{SliceValues, Vec3, Volume, add_scaled, dot, sub};

/// The WebGPU default for a 3D texture's size along each axis.
pub const TEXTURE_LIMIT: usize = 2048;

/// The most values a grid holds: 32 Mi, 128 MiB of 32-bit floats.
pub const MAX_VALUES: usize = 1 << 25;

/// A series' values on a regular grid in patient space.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeGrid {
    /// Columns, rows and planes.
    pub size: [usize; 3],
    /// The values, column fastest, then row, then plane; [`BLANK`] where
    /// there is no data.
    pub values: Vec<f32>,
    /// The first value's place: the first plane's top-left voxel centre,
    /// in LPS mm.
    pub origin: Vec3,
    /// One step along each axis of the grid, in LPS mm: to the next
    /// column, row and plane.
    pub axes: [Vec3; 3],
}

impl VolumeGrid {
    /// The value at voxel `column`, `row`, `plane`; [`BLANK`] outside.
    pub fn value(&self, column: usize, row: usize, plane: usize) -> f32 {
        let [columns, rows, planes] = self.size;
        if column >= columns || row >= rows || plane >= planes {
            return BLANK;
        }
        self.values[(plane * rows + row) * columns + column]
    }

    /// The patient point at `voxel`, in voxels.
    pub fn to_patient(&self, voxel: [f64; 3]) -> Vec3 {
        let mut point = self.origin;
        for (axis, at) in self.axes.iter().zip(voxel) {
            point = add_scaled(point, *axis, at);
        }
        point
    }

    /// The inverse of [`VolumeGrid::to_patient`]: rows of the matrix that
    /// takes `point − origin` to voxels. `None` when the axes are flat.
    pub fn inverse(&self) -> Option<[Vec3; 3]> {
        let [a, b, c] = self.axes;
        let cross = |u: Vec3, v: Vec3| {
            [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ]
        };
        let (bc, ca, ab) = (cross(b, c), cross(c, a), cross(a, b));
        let det = dot(a, bc);
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        Some([bc, ca, ab].map(|row| row.map(|v| v / det)))
    }

    /// `point`'s place on the grid, in voxels; `None` when the axes are
    /// flat.
    pub fn to_voxel(&self, point: Vec3) -> Option<[f64; 3]> {
        let inverse = self.inverse()?;
        let local = sub(point, self.origin);
        Some(inverse.map(|row| dot(row, local)))
    }

    /// The length of the shortest step along an axis, in mm.
    pub fn smallest_step(&self) -> f64 {
        self.axes
            .iter()
            .map(|axis| dot(*axis, *axis).sqrt())
            .filter(|length| *length > 0.0)
            .fold(f64::INFINITY, f64::min)
    }
}

/// Where one plane of the grid takes its values from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PlaneSource {
    /// Slice `i` as it is.
    Slice(usize),
    /// Linear between slice `i` and the next, `t` of the way.
    Between(usize, f64),
    /// No data: inside a missing-slice gap.
    Blank,
}

/// How far apart two slices may be along the normal, as a share of the
/// usual spacing, and still count as at one place.
const SAME_PLACE: f64 = 1e-6;

/// The planes of a stack at `distances` along its normal, with `gaps`:
/// each slice as it is when the spacing is even and there is no gap; else
/// resampled the usual spacing apart. With them, the step from one plane to
/// the next as a share of the stack's span from first to last slice.
fn planes(distances: &[f64], gaps: &[Gap]) -> Vec<PlaneSource> {
    let count = distances.len();
    if count < 2 {
        return (0..count).map(PlaneSource::Slice).collect();
    }
    let usual = usual_spacing(&spacings(distances));
    let even = gaps.is_empty()
        && spacing_range(distances, gaps).is_none_or(|range| {
            !super::super::geometry::is_irregular(range, usual.unwrap_or(range.0))
        });
    let Some(usual) = usual.filter(|_| !even) else {
        return (0..count).map(PlaneSource::Slice).collect();
    };
    let (first, last) = (distances[0], distances[count - 1]);
    let planes = (((last - first) / usual).round() as usize).max(1) + 1;
    (0..planes)
        .map(|plane| {
            let at = first + (last - first) * plane as f64 / (planes - 1) as f64;
            // The slice at or before `at`.
            let before = distances
                .partition_point(|d| *d <= at + SAME_PLACE * usual)
                .saturating_sub(1)
                .min(count - 1);
            if (distances[before] - at).abs() <= SAME_PLACE * usual || before == count - 1 {
                return PlaneSource::Slice(before);
            }
            if across_gap(gaps, before, before + 1) {
                return PlaneSource::Blank;
            }
            let span = distances[before + 1] - distances[before];
            PlaneSource::Between(before, (at - distances[before]) / span)
        })
        .collect()
}

/// `volume`'s values on a regular grid (see the module description), its
/// missing-slice gaps `gaps`, at most `limit` voxels along each axis and
/// [`MAX_VALUES`] in all. `None` with no slices or no pixels.
pub fn volume_grid<S: SliceValues>(
    volume: &Volume<S>,
    gaps: &[Gap],
    limit: usize,
) -> Option<VolumeGrid> {
    volume_grid_within(volume, gaps, limit, MAX_VALUES)
}

/// [`volume_grid`], at most `max_values` values in all.
pub fn volume_grid_within<S: SliceValues>(
    volume: &Volume<S>,
    gaps: &[Gap],
    limit: usize,
    max_values: usize,
) -> Option<VolumeGrid> {
    let g = &volume.geometry;
    let count = volume.slices.len();
    if count == 0 || g.columns == 0 || g.rows == 0 {
        return None;
    }
    let limit = limit.max(1);
    let distances: Vec<f64> = (0..count).map(|slice| volume.distance(slice)).collect();
    let sources = planes(&distances, gaps);
    // Evenly decimated: every `in_plane`th column and row, every `across`th
    // plane.
    let across = sources.len().div_ceil(limit);
    let kept_planes = sources.len().div_ceil(across);
    let mut in_plane = g.columns.max(g.rows).div_ceil(limit);
    while g.columns.div_ceil(in_plane) * g.rows.div_ceil(in_plane) * kept_planes > max_values
        && in_plane < g.columns.max(g.rows)
    {
        in_plane += 1;
    }
    let columns = g.columns.div_ceil(in_plane);
    let rows = g.rows.div_ceil(in_plane);
    let chosen: Vec<PlaneSource> = sources.iter().step_by(across).copied().collect();
    let mut values = Vec::with_capacity(columns * rows * chosen.len());
    let read = |slice: usize, column: usize, row: usize| -> f32 {
        volume
            .at(slice, column * in_plane, row * in_plane)
            .unwrap_or(BLANK)
    };
    for source in &chosen {
        for row in 0..rows {
            for column in 0..columns {
                values.push(match *source {
                    PlaneSource::Slice(slice) => read(slice, column, row),
                    PlaneSource::Between(slice, t) => {
                        let (a, b) = (read(slice, column, row), read(slice + 1, column, row));
                        if a <= -1.0e38 || b <= -1.0e38 {
                            BLANK
                        } else {
                            (f64::from(a) * (1.0 - t) + f64::from(b) * t) as f32
                        }
                    }
                    PlaneSource::Blank => BLANK,
                });
            }
        }
    }
    let origin = volume.slices[0].position;
    let normal = g.normal();
    let step = if count > 1 && sources.len() > 1 {
        let span = sub(volume.slices[count - 1].position, origin);
        span.map(|v| v / (sources.len() - 1) as f64 * across as f64)
    } else {
        normal.map(|v| v * 2.0 * g.half_thickness.max(SAME_PLACE))
    };
    let column_step = g
        .row_direction
        .map(|v| v * g.pixel_spacing[1] * in_plane as f64);
    let row_step = g
        .column_direction
        .map(|v| v * g.pixel_spacing[0] * in_plane as f64);
    Some(VolumeGrid {
        size: [columns, rows, chosen.len()],
        values,
        origin,
        axes: [column_step, row_step, step],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::geometry::find_gaps;
    use crate::graphics::volume::tests::axial;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    fn gaps_of(volume: &Volume<Vec<f32>>) -> Vec<Gap> {
        let distances: Vec<f64> = (0..volume.slices.len())
            .map(|s| volume.distance(s))
            .collect();
        find_gaps(&distances)
    }

    #[test]
    fn an_even_stack_is_taken_as_it_is() {
        let volume = axial(&[
            (0.0, [1.0, 2.0, 3.0, 4.0]),
            (2.0, [5.0, 6.0, 7.0, 8.0]),
            (4.0, [9.0, 10.0, 11.0, 12.0]),
        ]);
        let grid = volume_grid(&volume, &[], TEXTURE_LIMIT).unwrap();
        assert_eq!(grid.size, [2, 2, 3]);
        assert_eq!(grid.values, (1..=12).map(|v| v as f32).collect::<Vec<_>>());
        assert_eq!(grid.value(1, 0, 1), 6.0);
        assert_eq!(grid.value(2, 0, 0), BLANK, "outside");
        assert!(close(grid.axes[2], [0.0, 0.0, 2.0]));
        assert!(close(grid.to_patient([1.0, 1.0, 2.0]), [1.0, 1.0, 4.0]));
        assert!(close(
            grid.to_voxel([1.0, 1.0, 4.0]).unwrap(),
            [1.0, 1.0, 2.0]
        ));
        assert_eq!(grid.smallest_step(), 1.0);
    }

    // The affine keeps a tilted stack's shear: the voxel under a slice's
    // own pixel is that pixel, though the slice is shifted in its plane.
    #[test]
    fn the_affine_keeps_a_tilted_stacks_shear() {
        let mut volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4]), (4.0, [0.0; 4])]);
        for (index, slice) in volume.slices.iter_mut().enumerate() {
            slice.position[1] = index as f64 * 0.5;
        }
        let grid = volume_grid(&volume, &[], TEXTURE_LIMIT).unwrap();
        assert!(close(grid.axes[2], [0.0, 0.5, 2.0]));
        // Slice 2's pixel (1, 1) is at (1, 2, 4).
        let at = volume.point(2, 1.0, 1.0).unwrap();
        assert!(close(at, [1.0, 2.0, 4.0]));
        assert!(close(grid.to_voxel(at).unwrap(), [1.0, 1.0, 2.0]));
    }

    // @req-11.22: a plane inside a missing-slice gap is blank, and the
    // planes are resampled the usual spacing apart from the true slices.
    #[test]
    fn gap_planes_are_blank_and_irregular_spacing_is_resampled() {
        // Slices at 0, 2, 4, then 10: a gap from 4 to 10.
        let volume = axial(&[
            (0.0, [0.0; 4]),
            (2.0, [2.0; 4]),
            (4.0, [4.0; 4]),
            (10.0, [10.0; 4]),
        ]);
        let gaps = gaps_of(&volume);
        assert_eq!(gaps.len(), 1);
        let grid = volume_grid(&volume, &gaps, TEXTURE_LIMIT).unwrap();
        // 0 to 10 every 2 mm: six planes, 6 and 8 in the gap.
        assert_eq!(grid.size[2], 6);
        let plane = |p: usize| grid.value(0, 0, p);
        assert_eq!([plane(0), plane(1), plane(2)], [0.0, 2.0, 4.0]);
        assert_eq!(plane(3), BLANK);
        assert_eq!(plane(4), BLANK);
        assert_eq!(plane(5), 10.0);
        assert!(close(grid.axes[2], [0.0, 0.0, 2.0]));

        // Irregular, no gap: 0, 1, 2.5, 3.5 is resampled 1 mm apart (the
        // usual spacing), linear between the true slices.
        let volume = axial(&[
            (0.0, [0.0; 4]),
            (1.0, [10.0; 4]),
            (2.5, [25.0; 4]),
            (3.5, [35.0; 4]),
        ]);
        let gaps = gaps_of(&volume);
        assert!(gaps.is_empty());
        let grid = volume_grid(&volume, &gaps, TEXTURE_LIMIT).unwrap();
        assert_eq!(grid.size[2], 5);
        let values: Vec<f32> = (0..5).map(|p| grid.value(1, 1, p)).collect();
        // At 0, 0.875, 1.75, 2.625 and 3.5 mm.
        let expected = [0.0, 8.75, 17.5, 26.25, 35.0];
        for (got, want) in values.iter().zip(expected) {
            assert!((got - want).abs() < 1e-4, "{values:?}");
        }
    }

    #[test]
    fn a_grid_past_the_limit_is_decimated_evenly() {
        // 4 × 4 pixels, 6 slices.
        let mut volume = axial(&[(0.0, [0.0; 4])]);
        volume.geometry.rows = 4;
        volume.geometry.columns = 4;
        volume.slices = (0..6)
            .map(|s| crate::graphics::volume::VolumeSlice {
                position: [0.0, 0.0, s as f64],
                values: (0..16).map(|v| (s * 100 + v) as f32).collect(),
            })
            .collect();
        let grid = volume_grid(&volume, &[], 3).unwrap();
        // Every 2nd column and row, every 2nd plane.
        assert_eq!(grid.size, [2, 2, 3]);
        assert_eq!(grid.value(1, 1, 1), 210.0);
        assert!(close(grid.axes[0], [2.0, 0.0, 0.0]));
        assert!(close(grid.axes[2], [0.0, 0.0, 2.0]));
        // A cap on the values decimates in plane first.
        let small = volume_grid_within(&volume, &[], TEXTURE_LIMIT, 30).unwrap();
        assert_eq!(small.size, [2, 2, 6]);
        assert!(small.values.len() <= 30);
    }

    /// Bug 1057's MR as its files give it: `test_corpus::flair_mr` read as
    /// the app reads a series' headers, 256 rows × 192 columns, turned 0.1°
    /// in plane, 60 slices 3 mm apart with Spacing Between Slices 1 mm; its
    /// values are `test_corpus::flair_value`'s. With its missing-slice gaps.
    fn flair() -> (Volume<Vec<f32>>, Vec<Gap>) {
        use crate::graphics::series::SeriesInfo;
        use crate::workspace::FileId;

        let files: Vec<_> = test_corpus::flair_mr(test_corpus::DEFAULT_SEED)
            .iter()
            .map(|file| {
                sigiledit_dicom::parse_bytes(&file.bytes, sigiledit_dicom::LoadMode::HeaderFirst)
                    .unwrap()
            })
            .collect();
        let ids: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(index, file)| (FileId(index as u64), file))
            .collect();
        let info = SeriesInfo::of_files(&ids);
        let geometry = info.geometry();
        let slices = info
            .slices
            .iter()
            .map(|slice| {
                let index = slice.file.0 as usize;
                crate::graphics::volume::VolumeSlice {
                    position: slice.position.unwrap(),
                    values: (0..geometry.rows * geometry.columns)
                        .map(|at| {
                            let (column, row) = (at % geometry.columns, at / geometry.columns);
                            f32::from(test_corpus::flair_value(column as u16, row as u16, index))
                        })
                        .collect(),
                }
            })
            .collect();
        let gaps = info.gaps();
        (Volume { geometry, slices }, gaps)
    }

    // Bug 1057: the MR that drew an empty box in the web build's 3D view.
    // Its grid is the series as it is, 192 columns (not square) by 256 rows
    // by 60 planes, its third axis the positions' 3 mm step, not Spacing
    // Between Slices' 1 mm, with no gap and so no blank plane, its in-plane
    // axes turned 0.1° as the slices are; at a device limit of 256 too.
    #[test]
    fn the_flair_mr_is_taken_as_it_is_whatever_spacing_between_slices_says() {
        let (volume, gaps) = flair();
        assert_eq!(
            (volume.geometry.columns, volume.geometry.rows),
            (192, 256),
            "columns × rows"
        );
        assert!(gaps.is_empty(), "no gap: {gaps:?}");
        for limit in [TEXTURE_LIMIT, 256] {
            let grid = volume_grid(&volume, &gaps, limit).unwrap();
            assert_eq!(grid.size, [192, 256, 60], "at {limit}");
            assert!(!grid.values.iter().any(|v| *v <= -1.0e38), "no blank");
            let lit = grid.values.iter().filter(|v| **v > 0.0).count();
            assert!(lit > grid.values.len() / 10, "a head in it: {lit}");
            assert_eq!(
                grid.values.iter().copied().fold(0.0, f32::max),
                f32::from(test_corpus::FLAIR_MAX)
            );
            let [across, down, between] = grid.axes;
            assert!(close(
                across,
                [0.9375 * 0.99999848, -0.9375 * 0.00174533, 0.0]
            ));
            assert!(close(down, [0.9375 * 0.00174533, 0.9375 * 0.99999848, 0.0]));
            assert!(
                (between[2] - 3.0).abs() < 1e-6 && between[0].abs() < 1e-9,
                "{between:?}"
            );
            assert!(close(grid.origin, [-90.0, -120.0, -67.675]));
            assert!(grid.inverse().is_some());
            // The middle voxel is the head's brightest, where its slice has
            // it.
            let middle = volume.point(30, 95.5, 127.5).unwrap();
            let voxel = grid.to_voxel(middle).unwrap();
            assert!(close(voxel, [95.5, 127.5, 30.0]), "{voxel:?}");
        }
    }

    #[test]
    fn one_slice_is_one_plane_its_thickness_deep() {
        let volume = axial(&[(3.0, [1.0, 2.0, 3.0, 4.0])]);
        let grid = volume_grid(&volume, &[], TEXTURE_LIMIT).unwrap();
        assert_eq!(grid.size, [2, 2, 1]);
        assert!(close(grid.axes[2], [0.0, 0.0, 1.0]));
        assert!(grid.inverse().is_some());
    }
}
