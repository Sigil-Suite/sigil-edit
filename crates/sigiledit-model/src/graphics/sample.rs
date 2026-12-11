// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The value at a point, and the readouts that show it (the Feature's
//! sampling and value readout decisions).
//!
//! - [`nearest`]: the stored value of the voxel nearest a point.
//! - [`trilinear`]: the value between voxels: bilinear in each of the two
//!   slices either side, each at the point's place on that slice from its
//!   own origin (so a tilted stack keeps its shear), then linear between
//!   them by true distance along the normal. Never across a missing-slice
//!   gap: where `gap` says the two slices have one between them, there is
//!   no value. [`gap_test`] makes that test from a stack's gaps
//!   ([`super::geometry::find_gaps`]); [`no_gaps`] is the test where
//!   there are none to find, such as a single slice.
//! - [`readout`]: the viewport's bottom-right readout, *41 HU · interp.
//!   39.6 HU*; [`position_readout`], the top-right *z 31.5 mm · 88/180*;
//!   [`status_text`], the status bar's position in mm and voxel index.
//!
//! These run on the CPU, so both numbers can be checked against the GPU's
//! drawing later.

use super::format_number;
use super::geometry::{Gap, across_gap};
use super::volume::{SliceValues, Vec3, Volume, dot};

/// How near a point must be to a slice, in mm, to count as on it.
const ON_SLICE: f64 = 1e-6;

/// The voxel nearest a point, and its stored value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    /// Its column, from 0.
    pub column: usize,
    /// Its row, from 0.
    pub row: usize,
    /// Its slice, from 0.
    pub slice: usize,
    /// Its value.
    pub value: f32,
}

/// The gap test where there is no gap to find: no slices have a gap
/// between them.
pub fn no_gaps(_before: usize, _after: usize) -> bool {
    false
}

/// The gap test of a stack whose missing-slice gaps are `gaps`: whether
/// neighbouring slices `a` and `b` have a gap between them.
pub fn gap_test(gaps: &[Gap]) -> impl Fn(usize, usize) -> bool + '_ {
    move |a, b| across_gap(gaps, a, b)
}

/// The slice nearest `point` along the normal, if it is within the
/// volume's extent (the end slices count for half their thickness). The
/// slices are in order along the normal, so it is found by halving, not by
/// looking at each: a reformat asks it for every pixel.
pub fn nearest_slice<S: SliceValues>(volume: &Volume<S>, point: Vec3) -> Option<usize> {
    if volume.slices.is_empty() {
        return None;
    }
    let along = dot(point, volume.geometry.normal());
    let last = volume.slices.len() - 1;
    let half = volume.geometry.half_thickness.max(ON_SLICE);
    if along < volume.distance(0) - half || along > volume.distance(last) + half {
        return None;
    }
    // The first slice at or past the point; the nearest is it or the one
    // before (the first of those at its place). A tie goes to the earlier,
    // as looking at each did.
    let normal = volume.geometry.normal();
    let first_at = |distance: f64| {
        volume
            .slices
            .partition_point(|slice| dot(slice.position, normal) < distance)
    };
    let after = first_at(along);
    if after == 0 {
        return Some(0);
    }
    if after > last {
        return Some(first_at(volume.distance(last)));
    }
    let before = first_at(volume.distance(after - 1));
    let to_before = (along - volume.distance(before)).abs();
    let to_after = (volume.distance(after) - along).abs();
    Some(if to_after < to_before { after } else { before })
}

/// The voxel nearest `point`, or `None` outside the volume.
pub fn nearest<S: SliceValues>(volume: &Volume<S>, point: Vec3) -> Option<Nearest> {
    let slice = nearest_slice(volume, point)?;
    let (column, row) = volume.in_plane(slice, point);
    let g = &volume.geometry;
    let inside = |at: f64, count: usize| at >= -0.5 && at < count as f64 - 0.5;
    if !inside(column, g.columns) || !inside(row, g.rows) {
        return None;
    }
    let column = (column.round().max(0.0) as usize).min(g.columns - 1);
    let row = (row.round().max(0.0) as usize).min(g.rows - 1);
    Some(Nearest {
        column,
        row,
        slice,
        value: volume.at(slice, column, row)?,
    })
}

/// The bilinear value of slice `slice` at `point`'s place on it; `None`
/// outside it. Within half a pixel of the edge, the edge pixels' values.
fn bilinear<S: SliceValues>(volume: &Volume<S>, slice: usize, point: Vec3) -> Option<f64> {
    let g = &volume.geometry;
    let (column, row) = volume.in_plane(slice, point);
    let within = |at: f64, count: usize| at >= -0.5 && at < count as f64 - 0.5;
    if !within(column, g.columns) || !within(row, g.rows) {
        return None;
    }
    let column = column.clamp(0.0, (g.columns - 1) as f64);
    let row = row.clamp(0.0, (g.rows - 1) as f64);
    let (c0, r0) = (column.floor() as usize, row.floor() as usize);
    let (c1, r1) = ((c0 + 1).min(g.columns - 1), (r0 + 1).min(g.rows - 1));
    let (fc, fr) = (column - c0 as f64, row - r0 as f64);
    let value = |c: usize, r: usize| volume.at(slice, c, r).map(f64::from);
    let top = value(c0, r0)? * (1.0 - fc) + value(c1, r0)? * fc;
    let bottom = value(c0, r1)? * (1.0 - fc) + value(c1, r1)? * fc;
    Some(top * (1.0 - fr) + bottom * fr)
}

/// The trilinear value at `point`, or `None` outside the volume or across
/// a gap: see the module's description. `gap(a, b)` says whether slices
/// `a` and `b`, next to each other, have a missing-slice gap between them.
pub fn trilinear<S: SliceValues>(
    volume: &Volume<S>,
    point: Vec3,
    gap: impl Fn(usize, usize) -> bool,
) -> Option<f32> {
    let slice = nearest_slice(volume, point)?;
    let along = dot(point, volume.geometry.normal());
    let here = volume.distance(slice);
    if (along - here).abs() <= ON_SLICE {
        return bilinear(volume, slice, point).map(|v| v as f32);
    }
    let (before, after) = if along < here {
        if slice == 0 {
            return bilinear(volume, slice, point).map(|v| v as f32);
        }
        (slice - 1, slice)
    } else {
        if slice + 1 == volume.slices.len() {
            return bilinear(volume, slice, point).map(|v| v as f32);
        }
        (slice, slice + 1)
    };
    if gap(before, after) {
        return None;
    }
    let (d0, d1) = (volume.distance(before), volume.distance(after));
    let t = if d1 > d0 {
        ((along - d0) / (d1 - d0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let a = bilinear(volume, before, point)?;
    let b = bilinear(volume, after, point)?;
    Some((a * (1.0 - t) + b * t) as f32)
}

/// The decimals a unit's readout shows: the nearest stored value, then the
/// interpolated one. HU and plain stored values as whole numbers and one
/// decimal; SUV, or anything rescaled by a fraction, to two.
pub fn readout_decimals(whole_numbers: bool) -> (usize, usize) {
    if whole_numbers { (0, 1) } else { (2, 2) }
}

/// `value` with its unit, if it has one: *41 HU*, or *41*.
fn with_unit(value: f64, decimals: usize, unit: &str) -> String {
    let number = format_number(value, decimals);
    if unit.is_empty() {
        number
    } else {
        format!("{number} {unit}")
    }
}

/// The value readout: *41 HU · interp. 39.6 HU*, the nearest voxel's
/// value then the trilinear one; the nearest alone where there is no
/// trilinear value.
pub fn readout(
    nearest: f32,
    interpolated: Option<f32>,
    unit: &str,
    decimals: (usize, usize),
) -> String {
    let near = with_unit(f64::from(nearest), decimals.0, unit);
    match interpolated {
        Some(value) => format!(
            "{near} · interp. {}",
            with_unit(f64::from(value), decimals.1, unit)
        ),
        None => near,
    }
}

/// The position readout: *z 31.5 mm · 88/180*, the slice's position on
/// `axis` and its index of `count`, from 1. Without a position, the index
/// alone.
pub fn position_readout(axis: char, position: Option<f64>, index: usize, count: usize) -> String {
    let index = format!("{}/{count}", index + 1);
    match position {
        Some(mm) => format!("{axis} {} mm · {index}", format_number(mm, 1)),
        None => index,
    }
}

/// The status bar's cursor readout: *Cursor (12.4, −8.0, 31.5) mm · voxel
/// (12, 8, 88) · 41 HU*, the point in mm, the voxel's column and row from
/// 0 and its slice from 1 (as the position readout counts it), and the
/// value readout.
pub fn status_text(point: Vec3, voxel: &Nearest, value: &str) -> String {
    format!(
        "Cursor ({}, {}, {}) mm · voxel ({}, {}, {}) · {value}",
        format_number(point[0], 1),
        format_number(point[1], 1),
        format_number(point[2], 1),
        voxel.column,
        voxel.row,
        voxel.slice + 1
    )
}

#[cfg(test)]
mod tests {
    use super::super::volume::tests::axial;
    use super::*;

    #[test]
    fn nearest_reads_the_voxel_under_the_point() {
        let volume = axial(&[(0.0, [1.0, 2.0, 3.0, 4.0]), (2.0, [10.0, 20.0, 30.0, 40.0])]);
        assert_eq!(
            nearest(&volume, [0.6, 0.2, 1.2]),
            Some(Nearest {
                column: 1,
                row: 0,
                slice: 1,
                value: 20.0
            })
        );
        assert_eq!(nearest(&volume, [0.0, 0.0, 0.4]).unwrap().slice, 0);
        // Past the edges, in plane or along the normal: none.
        assert_eq!(nearest(&volume, [1.6, 0.0, 0.0]), None);
        assert_eq!(nearest(&volume, [0.0, -0.6, 0.0]), None);
        assert_eq!(nearest(&volume, [0.0, 0.0, 2.6]), None);
        assert_eq!(nearest(&volume, [0.0, 0.0, -0.6]), None);
    }

    #[test]
    fn trilinear_interpolates_in_plane_then_between_slices() {
        let volume = axial(&[
            (0.0, [0.0, 10.0, 20.0, 30.0]),
            (2.0, [100.0, 110.0, 120.0, 130.0]),
        ]);
        // On a slice: bilinear in it.
        assert_eq!(trilinear(&volume, [0.5, 0.5, 0.0], no_gaps), Some(15.0));
        assert_eq!(trilinear(&volume, [0.25, 0.0, 2.0], no_gaps), Some(102.5));
        // A quarter of the way to the next slice.
        assert_eq!(trilinear(&volume, [0.5, 0.5, 0.5], no_gaps), Some(40.0));
        // At a corner pixel's centre: its value.
        assert_eq!(trilinear(&volume, [1.0, 1.0, 2.0], no_gaps), Some(130.0));
        // Past the last slice's centre, within its half thickness: that
        // slice's value, not extrapolated.
        assert_eq!(trilinear(&volume, [0.0, 0.0, 2.4], no_gaps), Some(100.0));
        assert_eq!(trilinear(&volume, [0.0, 0.0, 9.0], no_gaps), None);
    }

    #[test]
    fn trilinear_uses_true_positions_and_each_slices_own_origin() {
        // Irregular spacing: slices at 0, 1 and 4 mm.
        let volume = axial(&[(0.0, [0.0; 4]), (1.0, [10.0; 4]), (4.0, [40.0; 4])]);
        assert_eq!(trilinear(&volume, [0.0, 0.0, 2.5], no_gaps), Some(25.0));
        // A shear: the second slice is moved 1 mm along x, so the same
        // point is one column further left on it.
        let mut sheared = axial(&[(0.0, [0.0, 10.0, 0.0, 10.0]), (2.0, [0.0, 10.0, 0.0, 10.0])]);
        sheared.slices[1].position = [-1.0, 0.0, 2.0];
        // x = 0: column 0 on the first slice (0), column 1 on the
        // second (10); halfway between them, 5.
        assert_eq!(trilinear(&sheared, [0.0, 0.0, 1.0], no_gaps), Some(5.0));
    }

    #[test]
    fn trilinear_never_interpolates_across_a_gap() {
        let volume = axial(&[(0.0, [0.0; 4]), (2.0, [20.0; 4]), (10.0, [100.0; 4])]);
        let gap = |a: usize, b: usize| (a, b) == (1, 2);
        assert_eq!(trilinear(&volume, [0.0, 0.0, 1.0], gap), Some(10.0));
        assert_eq!(trilinear(&volume, [0.0, 0.0, 5.0], gap), None);
        // On the slices either side, still a value.
        assert_eq!(trilinear(&volume, [0.0, 0.0, 2.0], gap), Some(20.0));
        assert_eq!(trilinear(&volume, [0.0, 0.0, 10.0], gap), Some(100.0));
        assert_eq!(trilinear(&volume, [0.0, 0.0, 5.0], no_gaps), Some(50.0));
    }

    /// The old search: every slice looked at, the first nearest kept.
    fn nearest_by_looking_at_each(volume: &Volume<Vec<f32>>, point: Vec3) -> Option<usize> {
        let along = dot(point, volume.geometry.normal());
        let last = volume.slices.len().checked_sub(1)?;
        let half = volume.geometry.half_thickness.max(ON_SLICE);
        if along < volume.distance(0) - half || along > volume.distance(last) + half {
            return None;
        }
        (0..=last).min_by(|&a, &b| {
            (volume.distance(a) - along)
                .abs()
                .total_cmp(&(volume.distance(b) - along).abs())
        })
    }

    #[test]
    fn the_nearest_slice_by_halving_is_the_one_looking_at_each_finds() {
        // Irregular, with two slices at one place and a gap.
        let volume = axial(&[
            (0.0, [0.0; 4]),
            (1.0, [0.0; 4]),
            (1.0, [0.0; 4]),
            (4.0, [0.0; 4]),
            (4.5, [0.0; 4]),
            (12.0, [0.0; 4]),
        ]);
        let mut z = -1.0;
        while z <= 13.0 {
            let point = [0.0, 0.0, z];
            assert_eq!(
                nearest_slice(&volume, point),
                nearest_by_looking_at_each(&volume, point),
                "z {z}"
            );
            z += 0.125;
        }
        assert_eq!(nearest_slice(&axial(&[]), [0.0; 3]), None);
    }

    #[test]
    fn the_gap_test_comes_from_the_stacks_gaps() {
        let volume = axial(&[
            (0.0, [0.0; 4]),
            (2.0, [20.0; 4]),
            (4.0, [40.0; 4]),
            (12.0, [120.0; 4]),
        ]);
        let gaps = super::super::geometry::find_gaps(&[0.0, 2.0, 4.0, 12.0]);
        let test = gap_test(&gaps);
        assert!(test(2, 3) && !test(1, 2));
        assert_eq!(trilinear(&volume, [0.0, 0.0, 3.0], &test), Some(30.0));
        assert_eq!(trilinear(&volume, [0.0, 0.0, 8.0], &test), None);
    }

    #[test]
    fn the_readouts_say_what_the_design_shows() {
        assert_eq!(
            readout(41.0, Some(39.62), "HU", readout_decimals(true)),
            "41 HU · interp. 39.6 HU"
        );
        assert_eq!(
            readout(-1000.0, None, "HU", readout_decimals(true)),
            "\u{2212}1000 HU"
        );
        assert_eq!(
            readout(7.4, Some(7.351), "SUVbw", readout_decimals(false)),
            "7.40 SUVbw · interp. 7.35 SUVbw"
        );
        assert_eq!(
            readout(412.0, Some(410.26), "", (0, 1)),
            "412 · interp. 410.3"
        );
        assert_eq!(
            position_readout('z', Some(31.5), 87, 180),
            "z 31.5 mm · 88/180"
        );
        assert_eq!(
            position_readout('x', Some(-8.0), 0, 2),
            "x \u{2212}8.0 mm · 1/2"
        );
        assert_eq!(position_readout('z', None, 11, 64), "12/64");
        let voxel = Nearest {
            column: 12,
            row: 8,
            slice: 87,
            value: 41.0,
        };
        assert_eq!(
            status_text([12.4, -8.0, 31.5], &voxel, "41 HU"),
            "Cursor (12.4, \u{2212}8.0, 31.5) mm · voxel (12, 8, 88) · 41 HU"
        );
    }
}
