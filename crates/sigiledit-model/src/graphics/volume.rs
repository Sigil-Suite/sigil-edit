// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A series' slices as a volume in patient space, for reading the value
//! at a point ([`super::sample`]).
//!
//! Each slice keeps its own true position, so a volume never assumes a
//! regular grid: a tilted stack keeps its shear and irregular spacing its
//! spacing (the Feature's sampling decisions). The slices share one
//! orientation and pixel spacing, and are in order along the slice normal.
//!
//! A slice's values come through [`SliceValues`], so the volume can read
//! the decoded frames where they are, rescaled as they are read
//! ([`RescaledFrame`]), without a second copy of the series.

use crate::pixels::Frame;

/// A 3-vector in patient space, in mm.
pub type Vec3 = [f64; 3];

/// `a · b`.
pub fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `a × b`.
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `a − b`.
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a + b × s`.
pub fn add_scaled(a: Vec3, b: Vec3, s: f64) -> Vec3 {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

/// `a` made one long; `a` itself when it has no length.
pub fn normalize(a: Vec3) -> Vec3 {
    let length = dot(a, a).sqrt();
    if length > 0.0 {
        [a[0] / length, a[1] / length, a[2] / length]
    } else {
        a
    }
}

/// What the slices of a volume share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Rows per slice.
    pub rows: usize,
    /// Columns per slice.
    pub columns: usize,
    /// The direction along a row, as the column index grows: Image
    /// Orientation (Patient)'s first three values.
    pub row_direction: Vec3,
    /// The direction down a column, as the row index grows: its last
    /// three.
    pub column_direction: Vec3,
    /// Pixel Spacing: between rows, then between columns, in mm.
    pub pixel_spacing: [f64; 2],
    /// Half the thickness a lone slice, or an end slice, counts for along
    /// the normal, in mm.
    pub half_thickness: f64,
}

impl Geometry {
    /// The slice normal: the row direction × the column direction.
    pub fn normal(&self) -> Vec3 {
        normalize(cross(self.row_direction, self.column_direction))
    }
}

/// The values of one slice, by index `row × columns + column`.
pub trait SliceValues {
    /// The value at `index`, or `None` past the end.
    fn value(&self, index: usize) -> Option<f32>;
}

impl SliceValues for Vec<f32> {
    fn value(&self, index: usize) -> Option<f32> {
        self.get(index).copied()
    }
}

impl SliceValues for &[f32] {
    fn value(&self, index: usize) -> Option<f32> {
        self.get(index).copied()
    }
}

/// A decoded frame's values, rescaled as they are read: `(stored × slope
/// + intercept) × factor`. A colour frame gives each pixel's mean.
#[derive(Clone, Copy, Debug)]
pub struct RescaledFrame<'a> {
    /// The frame.
    pub frame: &'a Frame,
    /// Rescale Slope.
    pub slope: f64,
    /// Rescale Intercept.
    pub intercept: f64,
    /// The display unit's factor, such as SUVbw's.
    pub factor: f64,
}

impl SliceValues for RescaledFrame<'_> {
    fn value(&self, index: usize) -> Option<f32> {
        let spp = usize::from(self.frame.samples_per_pixel.max(1));
        let mut sum = 0i64;
        for sample in 0..spp {
            sum += self.frame.values.get(index * spp + sample)?;
        }
        let stored = sum as f64 / spp as f64;
        Some(((stored * self.slope + self.intercept) * self.factor) as f32)
    }
}

/// One slice: where its top-left pixel's centre is, and its values.
#[derive(Clone, Debug)]
pub struct VolumeSlice<S> {
    /// Image Position (Patient): the top-left pixel's centre, in mm.
    pub position: Vec3,
    /// Its values.
    pub values: S,
}

/// A series' slices in order along the normal, each at its true position.
#[derive(Clone, Debug)]
pub struct Volume<S> {
    /// What the slices share.
    pub geometry: Geometry,
    /// The slices, in order along the normal.
    pub slices: Vec<VolumeSlice<S>>,
}

impl<S: SliceValues> Volume<S> {
    /// The point in patient space at `column`, `row` of slice `slice`, in
    /// pixels, which may be fractional. `None` when there is no such slice.
    pub fn point(&self, slice: usize, column: f64, row: f64) -> Option<Vec3> {
        let origin = self.slices.get(slice)?.position;
        let g = &self.geometry;
        let along_row = add_scaled(origin, g.row_direction, column * g.pixel_spacing[1]);
        Some(add_scaled(
            along_row,
            g.column_direction,
            row * g.pixel_spacing[0],
        ))
    }

    /// How far slice `slice` is along the normal.
    pub fn distance(&self, slice: usize) -> f64 {
        dot(self.slices[slice].position, self.geometry.normal())
    }

    /// `point`'s column and row on slice `slice`, from that slice's own
    /// origin, in fractional pixels.
    pub fn in_plane(&self, slice: usize, point: Vec3) -> (f64, f64) {
        let g = &self.geometry;
        let local = sub(point, self.slices[slice].position);
        (
            dot(local, g.row_direction) / g.pixel_spacing[1],
            dot(local, g.column_direction) / g.pixel_spacing[0],
        )
    }

    /// The stored value of the pixel at `column`, `row` of `slice`.
    pub fn at(&self, slice: usize, column: usize, row: usize) -> Option<f32> {
        if column >= self.geometry.columns || row >= self.geometry.rows {
            return None;
        }
        self.slices
            .get(slice)?
            .values
            .value(row * self.geometry.columns + column)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pixels::FrameValues;

    /// An axial volume of `values` slices of 2 × 2 pixels, 1 mm apart in
    /// plane, at the `z` given for each.
    pub(crate) fn axial(slices: &[(f64, [f32; 4])]) -> Volume<Vec<f32>> {
        Volume {
            geometry: Geometry {
                rows: 2,
                columns: 2,
                row_direction: [1.0, 0.0, 0.0],
                column_direction: [0.0, 1.0, 0.0],
                pixel_spacing: [1.0, 1.0],
                half_thickness: 0.5,
            },
            slices: slices
                .iter()
                .map(|(z, values)| VolumeSlice {
                    position: [0.0, 0.0, *z],
                    values: values.to_vec(),
                })
                .collect(),
        }
    }

    #[test]
    fn points_follow_the_orientation_and_spacing() {
        let mut volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4])]);
        volume.geometry.pixel_spacing = [0.5, 2.0];
        assert_eq!(volume.point(1, 1.0, 1.0), Some([2.0, 0.5, 2.0]));
        assert_eq!(volume.point(2, 0.0, 0.0), None);
        assert_eq!(volume.geometry.normal(), [0.0, 0.0, 1.0]);
        assert_eq!(volume.distance(1), 2.0);
        assert_eq!(volume.in_plane(1, [2.0, 0.5, 2.0]), (1.0, 1.0));
        assert_eq!(volume.at(0, 2, 0), None);
    }

    #[test]
    fn a_frame_is_read_rescaled_without_a_copy() {
        let frame = Frame {
            rows: 1,
            columns: 2,
            samples_per_pixel: 1,
            photometric: "MONOCHROME2".into(),
            values: FrameValues::U16(vec![1000, 1064]),
        };
        let rescaled = RescaledFrame {
            frame: &frame,
            slope: 1.0,
            intercept: -1024.0,
            factor: 1.0,
        };
        assert_eq!(rescaled.value(1), Some(40.0));
        assert_eq!(rescaled.value(2), None);
        let suv = RescaledFrame {
            factor: 0.001,
            intercept: 0.0,
            ..rescaled
        };
        assert_eq!(suv.value(0), Some(1.0));
    }
}
