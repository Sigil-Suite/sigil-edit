// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Each 2D view's plane, in the stack's own frame (requirements 11.2,
//! 11.20 to 11.22), and the reformats resampled from the slices.
//!
//! A stack has a row direction `r`, a column direction `c` and a normal `n`
//! (`r × c`), and each slice its own origin, as Image Position (Patient)
//! gives it. The three 2D views are planes of that frame:
//!
//! - View 0 is the native slice: `r` across, `c` down, from that slice's
//!   own origin, so a slice shows as it was acquired (11.20).
//! - View 1 spans `r` and `n`: the coronal reformat of an axial stack.
//! - View 2 spans `c` and `n`: the sagittal reformat of an axial stack.
//!
//! A reformat's top is the patient's superior side where the plane has
//! one, else its posterior side; its left is the patient's right, as a
//! radiologist reads it ([`reformat_axes`]). Its title is the plane its
//! normal is nearest ([`super::series::Plane::of_normal`]).
//!
//! Every point of a view is in mm from its image's top-left corner, so a
//! view is drawn in millimetres whatever the pixel spacing ([`ViewFrame`]).
//! A reformat is resampled on a grid at the in-plane pixel spacing
//! ([`StackFrame::grid`]) by trilinear interpolation between each slice
//! at its true position and from its own origin ([`resample`]): a tilted
//! stack's reformat is sheared, irregular spacing is interpolated across
//! as it is, and a missing-slice gap is a band of [`BLANK`], never
//! interpolated across.

use super::geometry::{Gap, axes};
use super::input::Axis;
use super::sample::{gap_test, trilinear};
use super::series::{Plane, SeriesInfo};
use super::volume::{Geometry, SliceValues, Vec3, Volume, add_scaled, cross, dot};

/// The value of a reformat pixel with no data: outside the stack, or in a
/// missing-slice gap. The renderer draws it black (`sigiledit_render::BLANK`
/// is the same value).
pub const BLANK: f32 = f32::MIN;

/// The most pixels a reformat has across or down; past that its grid is
/// coarser than the pixel spacing.
pub const MAX_GRID: usize = 2048;

/// How many 2D views there are: the native slice and two reformats.
pub const VIEWS: usize = 3;

/// One view's plane: its image's top-left corner in patient space, the
/// directions across and down it, and its size, in mm. A point `(u, v)` of
/// the view, in mm from that corner, is `origin + right·u + down·v`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrame {
    /// The image's top-left corner, in patient space.
    pub origin: Vec3,
    /// Across, one long.
    pub right: Vec3,
    /// Down, one long.
    pub down: Vec3,
    /// Its width, then its height, in mm.
    pub size: [f64; 2],
}

impl ViewFrame {
    /// The patient point at `u`, `v` mm from the image's top-left corner.
    pub fn point(&self, u: f64, v: f64) -> Vec3 {
        add_scaled(add_scaled(self.origin, self.right, u), self.down, v)
    }

    /// Where `point`, put onto the plane, is in the view: mm across and
    /// down from the image's top-left corner.
    pub fn to_view(&self, point: Vec3) -> (f64, f64) {
        let local = super::volume::sub(point, self.origin);
        (dot(local, self.right), dot(local, self.down))
    }

    /// The plane's normal: `right × down`.
    pub fn normal(&self) -> Vec3 {
        cross(self.right, self.down)
    }
}

/// A reformat's grid: its pixels across and down, and how far apart their
/// centres are, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Pixels across.
    pub columns: usize,
    /// Pixels down.
    pub rows: usize,
    /// Between columns, then between rows, in mm.
    pub spacing: [f64; 2],
}

impl Grid {
    /// The grid `factor` times coarser each way, over the same extent: a
    /// reformat resampled on it while the crosshair is dragged takes about
    /// `factor`² less time. Each count is rounded up and never below 1, and
    /// the spacing stretched so `columns × spacing` is the extent as before.
    /// A factor of 0 or 1 gives the grid itself.
    pub fn coarsened(self, factor: usize) -> Grid {
        if factor <= 1 {
            return self;
        }
        let count = |n: usize| n.div_ceil(factor).max(1);
        let (columns, rows) = (count(self.columns), count(self.rows));
        Grid {
            columns,
            rows,
            spacing: [
                self.spacing[0] * self.columns as f64 / columns as f64,
                self.spacing[1] * self.rows as f64 / rows as f64,
            ],
        }
    }
}

/// How much coarser a reformat is resampled while the crosshair is dragged
/// (the owner's decision on SE-70's review): 2× each way, then once at full
/// resolution on release.
pub const DRAG_COARSENING: usize = 2;

/// One frame at 60 Hz, in ms: while a drag moves a reformat's plane, it is
/// resampled at most this often.
pub const FRAME_MS: f64 = 16.0;

/// Lets the reformats be resampled at most once a frame while a drag moves
/// their planes, so a burst of pointer moves within one frame makes one
/// resample. Times are in ms from any fixed start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameGate {
    /// The shortest time between two resamples, in ms.
    pub interval: f64,
    /// When the last resample was, if any.
    pub last: Option<f64>,
}

impl Default for FrameGate {
    fn default() -> Self {
        FrameGate::new(FRAME_MS)
    }
}

impl FrameGate {
    /// A gate that opens every `interval` ms.
    pub fn new(interval: f64) -> Self {
        FrameGate {
            interval,
            last: None,
        }
    }

    /// Whether a resample may run at `now`: none ran yet, or the last was
    /// `interval` or more before it. A clock that went back opens it too,
    /// so the views are never left stale.
    pub fn should_resample(&self, now: f64) -> bool {
        self.last
            .is_none_or(|last| now < last || now - last >= self.interval)
    }

    /// Records a resample at `now`.
    pub fn resampled(&mut self, now: f64) {
        self.last = Some(now);
    }

    /// How long until it opens after `now`, in ms: 0 when it is open.
    pub fn wait(&self, now: f64) -> f64 {
        match self.last {
            Some(last) if !self.should_resample(now) => self.interval - (now - last),
            _ => 0.0,
        }
    }
}

/// The directions across and down a reformat spanning `a` and `b` (each
/// one long, at right angles): down is whichever of them points most
/// inferior (the top is superior), or, in a plane with no up and down (an
/// axial one), most posterior; across is the other, pointing to the
/// patient's left (the left of the view is the patient's right), else
/// posterior, else inferior.
pub fn reformat_axes(a: Vec3, b: Vec3) -> (Vec3, Vec3) {
    let flip = |v: Vec3| [-v[0], -v[1], -v[2]];
    // Patient space is LPS: +x left, +y posterior, +z superior.
    let (down, across) = if a[2].abs().max(b[2].abs()) > 0.1 {
        if a[2].abs() >= b[2].abs() {
            (a, b)
        } else {
            (b, a)
        }
    } else if a[1].abs() >= b[1].abs() {
        (a, b)
    } else {
        (b, a)
    };
    let down = if down[2].abs() > 0.1 {
        if down[2] > 0.0 { flip(down) } else { down }
    } else if down[1] < 0.0 {
        flip(down)
    } else {
        down
    };
    let largest = (0..3)
        .max_by(|&i, &j| across[i].abs().total_cmp(&across[j].abs()))
        .unwrap_or(0);
    let positive = match largest {
        0 | 1 => across[largest] > 0.0,
        _ => across[2] < 0.0,
    };
    (if positive { across } else { flip(across) }, down)
}

/// A range along one axis, in mm: `low` to `high`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Extent {
    low: f64,
    high: f64,
}

impl Extent {
    /// The range along `axis` turned to `towards` (the same axis or its
    /// opposite).
    fn along(self, axis: Vec3, towards: Vec3) -> Extent {
        if dot(axis, towards) >= 0.0 {
            self
        } else {
            Extent {
                low: -self.high,
                high: -self.low,
            }
        }
    }

    fn length(self) -> f64 {
        (self.high - self.low).max(0.0)
    }
}

/// A stack in its own frame: what the views' planes, the crosshair and the
/// reformats are worked out from. Made from a series of one orientation
/// whose every slice has a position ([`SeriesInfo::is_stack`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StackFrame {
    /// Rows of each slice.
    pub rows: usize,
    /// Columns of each slice.
    pub columns: usize,
    /// The row direction `r`, one long.
    pub row_direction: Vec3,
    /// The column direction `c`, one long.
    pub column_direction: Vec3,
    /// The normal `n`: `r × c`.
    pub normal: Vec3,
    /// Pixel Spacing: between rows (along `c`), then between columns
    /// (along `r`), in mm.
    pub pixel_spacing: [f64; 2],
    /// Each slice's origin: its top-left pixel's centre.
    pub positions: Vec<Vec3>,
    /// Each slice's distance along `n`, in order.
    distances: Vec<f64>,
    /// Half the thickness an end slice counts for, along `n`.
    half_thickness: f64,
    /// The stack's extent along `r`, `c` and `n`.
    extents: [Extent; 3],
}

impl StackFrame {
    /// The frame of slices of `geometry` at `positions`, in order along
    /// the normal; `None` with no slice or no pixel.
    pub fn new(geometry: &Geometry, positions: Vec<Vec3>) -> Option<StackFrame> {
        if positions.is_empty() || geometry.rows == 0 || geometry.columns == 0 {
            return None;
        }
        let orientation = [
            geometry.row_direction[0],
            geometry.row_direction[1],
            geometry.row_direction[2],
            geometry.column_direction[0],
            geometry.column_direction[1],
            geometry.column_direction[2],
        ];
        let (r, c, n) = axes(&orientation);
        let [between_rows, between_columns] = geometry.pixel_spacing;
        let distances: Vec<f64> = positions.iter().map(|p| dot(*p, n)).collect();
        let span = |axis: Vec3, count: usize, spacing: f64| {
            let (low, high) = positions.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                let at = dot(*p, axis);
                (lo.min(at), hi.max(at))
            });
            Extent {
                low: low - spacing / 2.0,
                high: high + (count as f64 - 0.5) * spacing,
            }
        };
        let half = geometry.half_thickness.max(1e-6);
        let along_n = Extent {
            low: distances.first().copied().unwrap_or(0.0) - half,
            high: distances.last().copied().unwrap_or(0.0) + half,
        };
        Some(StackFrame {
            rows: geometry.rows,
            columns: geometry.columns,
            row_direction: r,
            column_direction: c,
            normal: n,
            pixel_spacing: geometry.pixel_spacing,
            extents: [
                span(r, geometry.columns, between_columns),
                span(c, geometry.rows, between_rows),
                along_n,
            ],
            positions,
            distances,
            half_thickness: half,
        })
    }

    /// The frame of `info`'s slices, if they are a stack.
    pub fn of_series(info: &SeriesInfo) -> Option<StackFrame> {
        if !info.is_stack() {
            return None;
        }
        let positions = info.slices.iter().filter_map(|s| s.position).collect();
        StackFrame::new(&info.geometry(), positions)
    }

    /// How many slices it has.
    pub fn len(&self) -> usize {
        self.positions.len()
    }

    /// Whether it has none (never, once made).
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// How far slice `index` is along the normal.
    pub fn distance(&self, index: usize) -> f64 {
        self.distances[index.min(self.distances.len() - 1)]
    }

    /// The axes view `view` spans, and the one at right angles to it (its
    /// plane's normal, unsigned), with their extents.
    fn spans(&self, view: usize) -> [(Vec3, Extent); 3] {
        let [r, c, n] = [
            (self.row_direction, self.extents[0]),
            (self.column_direction, self.extents[1]),
            (self.normal, self.extents[2]),
        ];
        match view {
            1 => [r, n, c],
            2 => [c, n, r],
            _ => [r, c, n],
        }
    }

    /// The spacing of voxels along `axis` (one of `r`, `c` and `n`): the
    /// column spacing, the row spacing, or the smaller pixel spacing (the
    /// reformats' grid along the normal).
    fn spacing_along(&self, axis: Vec3) -> f64 {
        let [between_rows, between_columns] = self.pixel_spacing;
        if dot(axis, self.row_direction).abs() > 0.5 {
            between_columns
        } else if dot(axis, self.column_direction).abs() > 0.5 {
            between_rows
        } else {
            between_rows.min(between_columns)
        }
    }

    /// The plane of the native slice `slice`: from that slice's own
    /// origin, `r` across and `c` down.
    pub fn native(&self, slice: usize) -> ViewFrame {
        let slice = slice.min(self.len() - 1);
        let [between_rows, between_columns] = self.pixel_spacing;
        let corner = add_scaled(
            add_scaled(
                self.positions[slice],
                self.row_direction,
                -between_columns / 2.0,
            ),
            self.column_direction,
            -between_rows / 2.0,
        );
        ViewFrame {
            origin: corner,
            right: self.row_direction,
            down: self.column_direction,
            size: [
                self.columns as f64 * between_columns,
                self.rows as f64 * between_rows,
            ],
        }
    }

    /// The plane of reformat `view` (1 or 2) through `through`: the stack's
    /// whole extent across and down, oriented by [`reformat_axes`].
    pub fn reformat(&self, view: usize, through: Vec3) -> ViewFrame {
        let [(a, a_extent), (b, b_extent), (m, _)] = self.spans(view);
        let (right, down) = reformat_axes(a, b);
        let pick = |towards: Vec3| {
            if dot(towards, a).abs() > 0.5 {
                a_extent.along(a, towards)
            } else {
                b_extent.along(b, towards)
            }
        };
        let (across, along) = (pick(right), pick(down));
        let origin = add_scaled(
            add_scaled(
                [
                    m[0] * dot(through, m),
                    m[1] * dot(through, m),
                    m[2] * dot(through, m),
                ],
                right,
                across.low,
            ),
            down,
            along.low,
        );
        ViewFrame {
            origin,
            right,
            down,
            size: [across.length(), along.length()],
        }
    }

    /// View `view`'s plane: the native slice `slice`, or a reformat through
    /// `through`.
    pub fn frame(&self, view: usize, slice: usize, through: Vec3) -> ViewFrame {
        match view {
            1 | 2 => self.reformat(view, through),
            _ => self.native(slice),
        }
    }

    /// The plane view `view` shows: its title, by its normal.
    pub fn plane(&self, view: usize) -> Plane {
        let [_, _, (m, _)] = self.spans(view);
        Plane::of_normal(m)
    }

    /// The unsigned normal of view `view`'s plane: `n` for the native
    /// slice, `c` for view 1 and `r` for view 2.
    pub fn plane_normal(&self, view: usize) -> Vec3 {
        self.spans(view)[2].0
    }

    /// One voxel along view `view`'s plane normal: what a slice step moves
    /// a reformat by. The row spacing for view 1, the column spacing for
    /// view 2, and for the native view the usual slice spacing.
    pub fn step(&self, view: usize) -> f64 {
        match view {
            1 => self.pixel_spacing[0],
            2 => self.pixel_spacing[1],
            _ => {
                let spacings = super::geometry::spacings(&self.distances);
                super::geometry::usual_spacing(&spacings).unwrap_or(self.half_thickness * 2.0)
            }
        }
    }

    /// One voxel along the direction `axis` of a view, in mm: what a
    /// crosshair key moves it by.
    pub fn voxel_along(&self, axis: Vec3) -> f64 {
        if dot(axis, self.normal).abs() > 0.5 {
            self.step(0)
        } else {
            self.spacing_along(axis)
        }
    }

    /// The range of voxel centres along the unsigned axis `axis` (one of
    /// `r`, `c` and `n`), in mm: where the crosshair may go.
    fn centres_along(&self, axis: Vec3) -> (f64, f64) {
        if dot(axis, self.normal).abs() > 0.5 {
            let (first, last) = (self.distances[0], self.distances[self.len() - 1]);
            return (first.min(last), first.max(last));
        }
        let (extent, spacing) = if dot(axis, self.row_direction).abs() > 0.5 {
            (self.extents[0], self.pixel_spacing[1])
        } else {
            (self.extents[1], self.pixel_spacing[0])
        };
        let low = extent.low + spacing / 2.0;
        (low, (extent.high - spacing / 2.0).max(low))
    }

    /// `point` kept within the stack: each of its coordinates along `r`,
    /// `c` and `n` within the voxel centres.
    pub fn clamp(&self, point: Vec3) -> Vec3 {
        let mut kept = point;
        for axis in [self.row_direction, self.column_direction, self.normal] {
            let (low, high) = self.centres_along(axis);
            let at = dot(kept, axis);
            kept = add_scaled(kept, axis, at.clamp(low, high) - at);
        }
        kept
    }

    /// The slice nearest `point` along the normal, kept within the slices.
    pub fn nearest_slice(&self, point: Vec3) -> usize {
        let along = dot(point, self.normal);
        let after = self.distances.partition_point(|d| *d < along);
        if after == 0 {
            return 0;
        }
        if after >= self.len() {
            return self.len() - 1;
        }
        let before = after - 1;
        if (self.distances[after] - along).abs() < (along - self.distances[before]).abs() {
            after
        } else {
            before
        }
    }

    /// The centre of slice `slice`, in patient space.
    pub fn centre(&self, slice: usize) -> Vec3 {
        let frame = self.native(slice);
        frame.point(frame.size[0] / 2.0, frame.size[1] / 2.0)
    }

    /// Reformat `view`'s grid: at the in-plane pixel spacing across and
    /// down (the smaller of the two along the normal), at most
    /// [`MAX_GRID`] pixels either way.
    pub fn grid(&self, view: usize) -> Grid {
        let frame = self.reformat(view, [0.0; 3]);
        let count = |length: f64, spacing: f64| -> (usize, f64) {
            let count = ((length / spacing).round() as usize).clamp(1, MAX_GRID);
            (count, length / count as f64)
        };
        let (columns, across) = count(frame.size[0], self.spacing_along(frame.right));
        let (rows, down) = count(frame.size[1], self.spacing_along(frame.down));
        Grid {
            columns,
            rows,
            spacing: [across, down],
        }
    }

    /// The image size of view `view`, in mm: width, then height.
    pub fn image_size(&self, view: usize) -> [f64; 2] {
        match view {
            1 | 2 => self.reformat(view, [0.0; 3]).size,
            _ => self.native(0).size,
        }
    }

    /// Where `gaps` show in view `view` through `through`: the lines on
    /// each edge of each gap's blank band, each with the axis of the line
    /// and where it is across, in mm from the image's corner. The native
    /// view shows none.
    pub fn gap_edges(&self, view: usize, through: Vec3, gaps: &[Gap]) -> Vec<(Axis, f64)> {
        if !matches!(view, 1 | 2) {
            return Vec::new();
        }
        let frame = self.reformat(view, through);
        let corner = (
            dot(frame.origin, frame.right),
            dot(frame.origin, frame.down),
        );
        let mut edges = Vec::new();
        for gap in gaps {
            for distance in [gap.from, gap.to] {
                if dot(frame.down, self.normal).abs() > 0.5 {
                    let v = dot(frame.down, self.normal) * distance - corner.1;
                    edges.push((Axis::Horizontal, v));
                } else {
                    let u = dot(frame.right, self.normal) * distance - corner.0;
                    edges.push((Axis::Vertical, u));
                }
            }
        }
        edges
    }
}

/// A reformat, resampled: its grid's values, row by row from the top left,
/// [`BLANK`] where there is no data.
#[derive(Clone, Debug, PartialEq)]
pub struct Reformat {
    /// Its grid.
    pub grid: Grid,
    /// Its values.
    pub values: Vec<f32>,
}

/// The reformat of `volume` on `frame`'s plane, sampled on `grid` at each
/// pixel's centre by trilinear interpolation ([`trilinear`]), never across
/// `gaps`: a point outside the stack, or in a gap, is [`BLANK`].
pub fn resample<S: SliceValues>(
    volume: &Volume<S>,
    frame: &ViewFrame,
    grid: Grid,
    gaps: &[Gap],
) -> Reformat {
    let gap = gap_test(gaps);
    let mut values = Vec::with_capacity(grid.columns * grid.rows);
    for row in 0..grid.rows {
        let v = (row as f64 + 0.5) * grid.spacing[1];
        for column in 0..grid.columns {
            let u = (column as f64 + 0.5) * grid.spacing[0];
            values.push(trilinear(volume, frame.point(u, v), &gap).unwrap_or(BLANK));
        }
    }
    Reformat { grid, values }
}

#[cfg(test)]
mod tests {
    use super::super::geometry::find_gaps;
    use super::super::volume::{VolumeSlice, normalize};
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| close(a[i], b[i]))
    }

    /// An axial stack of 4 columns × 3 rows, columns 1 mm apart and rows 2
    /// mm, at `z` each, every pixel the slice's z × 10.
    fn axial(zs: &[f64]) -> (StackFrame, Volume<Vec<f32>>) {
        let geometry = Geometry {
            rows: 3,
            columns: 4,
            row_direction: [1.0, 0.0, 0.0],
            column_direction: [0.0, 1.0, 0.0],
            pixel_spacing: [2.0, 1.0],
            half_thickness: 0.5,
        };
        let positions: Vec<Vec3> = zs.iter().map(|z| [0.0, 0.0, *z]).collect();
        let volume = Volume {
            geometry,
            slices: zs
                .iter()
                .map(|z| VolumeSlice {
                    position: [0.0, 0.0, *z],
                    values: vec![(*z * 10.0) as f32; 12],
                })
                .collect(),
        };
        (StackFrame::new(&geometry, positions).unwrap(), volume)
    }

    #[test]
    fn reformats_read_superior_up_and_the_patients_right_on_the_left() {
        let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let minus = |v: Vec3| [-v[0], -v[1], -v[2]];
        // Coronal: x across, inferior down.
        assert_eq!(reformat_axes(x, z), (x, minus(z)));
        assert_eq!(reformat_axes(minus(z), minus(x)), (x, minus(z)));
        // Sagittal: posterior across, inferior down.
        assert_eq!(reformat_axes(y, z), (y, minus(z)));
        // Axial: the patient's left across, posterior down.
        assert_eq!(reformat_axes(x, y), (x, y));
        assert_eq!(reformat_axes(minus(y), x), (x, y));
    }

    #[test]
    fn an_axial_stacks_views_are_axial_coronal_and_sagittal_in_millimetres() {
        let (stack, _) = axial(&[0.0, 2.0, 4.0]);
        assert_eq!(stack.plane(0), Plane::Axial);
        assert_eq!(stack.plane(1), Plane::Coronal);
        assert_eq!(stack.plane(2), Plane::Sagittal);
        // The native slice: 4 × 1 mm across, 3 × 2 mm down, from the
        // first pixel's outer corner.
        let native = stack.native(1);
        assert_eq!(native.size, [4.0, 6.0]);
        assert!(near(native.origin, [-0.5, -1.0, 2.0]));
        assert_eq!(stack.image_size(0), [4.0, 6.0]);
        // The coronal reformat: x across, the stack's 5 mm (two half
        // thicknesses) down, superior at the top.
        let coronal = stack.reformat(1, [1.0, 3.0, 2.0]);
        assert_eq!(coronal.size, [4.0, 5.0]);
        assert!(near(coronal.origin, [-0.5, 3.0, 4.5]));
        assert!(near(coronal.down, [0.0, 0.0, -1.0]));
        // The sagittal: y across, 6 mm.
        let sagittal = stack.reformat(2, [1.0, 3.0, 2.0]);
        assert_eq!(sagittal.size, [6.0, 5.0]);
        assert!(near(sagittal.origin, [1.0, -1.0, 4.5]));
        // Grids at the pixel spacing, 1 mm (the smaller) down the normal.
        assert_eq!(
            stack.grid(1),
            Grid {
                columns: 4,
                rows: 5,
                spacing: [1.0, 1.0]
            }
        );
        assert_eq!(stack.grid(2).columns, 3);
        assert_eq!(stack.grid(2).spacing, [2.0, 1.0]);
        // A slice step: the row spacing in the coronal, the column spacing
        // in the sagittal, the slice spacing natively.
        assert_eq!(
            (stack.step(0), stack.step(1), stack.step(2)),
            (2.0, 2.0, 1.0)
        );
    }

    #[test]
    fn a_frame_maps_points_both_ways() {
        let (stack, _) = axial(&[0.0, 2.0]);
        let frame = stack.reformat(2, [0.5, 1.0, 1.0]);
        for (u, v) in [(0.0, 0.0), (1.5, 2.25), (5.0, 3.0)] {
            let (back_u, back_v) = frame.to_view(frame.point(u, v));
            assert!(close(back_u, u) && close(back_v, v));
        }
        assert!(near(frame.normal(), normalize(frame.normal())));
    }

    #[test]
    fn the_nearest_slice_and_the_clamp_stay_within_the_stack() {
        let (stack, _) = axial(&[0.0, 2.0, 5.0]);
        assert_eq!(stack.nearest_slice([0.0, 0.0, -3.0]), 0);
        assert_eq!(stack.nearest_slice([0.0, 0.0, 0.9]), 0);
        assert_eq!(stack.nearest_slice([0.0, 0.0, 1.1]), 1);
        assert_eq!(stack.nearest_slice([0.0, 0.0, 3.6]), 2);
        assert_eq!(stack.nearest_slice([0.0, 0.0, 9.0]), 2);
        assert!(near(stack.clamp([-9.0, 9.0, 9.0]), [0.0, 4.0, 5.0]));
        assert!(near(stack.clamp([1.0, 1.0, 1.0]), [1.0, 1.0, 1.0]));
        assert!(near(stack.centre(1), [1.5, 2.0, 2.0]));
    }

    #[test]
    fn resampling_interpolates_between_true_positions_and_leaves_gaps_and_outside_blank() {
        // 1 mm apart, then a gap of 6, then 1 mm again.
        let zs = [0.0, 1.0, 2.0, 8.0, 9.0];
        let (stack, volume) = axial(&zs);
        let gaps = find_gaps(&zs);
        assert_eq!(gaps.len(), 1);
        let frame = stack.reformat(1, [1.0, 2.0, 0.0]);
        let grid = Grid {
            columns: 4,
            rows: frame.size[1].round() as usize * 2,
            spacing: [1.0, 0.5],
        };
        let reformat = resample(&volume, &frame, grid, &gaps);
        // Down the first column, from z 9.5 (the top) to −0.5.
        let column: Vec<f32> = (0..grid.rows)
            .map(|row| reformat.values[row * grid.columns])
            .collect();
        let z_of = |row: usize| frame.point(0.5, (row as f64 + 0.5) * 0.5)[2];
        for (row, value) in column.iter().enumerate() {
            let z = z_of(row);
            if z > 2.0 && z < 8.0 {
                assert_eq!(*value, BLANK, "z {z}: in the gap");
            } else {
                assert!(
                    (f64::from(*value) - z.clamp(0.0, 9.0) * 10.0).abs() < 1e-3,
                    "z {z}"
                );
            }
        }
        // Both edges of the band, as horizontal lines at its true place.
        let edges = stack.gap_edges(1, [1.0, 2.0, 0.0], &gaps);
        assert_eq!(edges.len(), 2);
        for ((axis, at), z) in edges.iter().zip([2.0, 8.0]) {
            assert_eq!(*axis, Axis::Horizontal);
            assert!(close(frame.point(0.0, *at)[2], z));
        }
        assert!(stack.gap_edges(0, [0.0; 3], &gaps).is_empty());
        // Outside the stack across: blank.
        let wide = Grid {
            columns: 6,
            rows: 1,
            spacing: [1.0, 1.0],
        };
        let shifted = ViewFrame {
            origin: add_scaled(frame.origin, frame.right, -1.0),
            ..frame
        };
        let row = resample(&volume, &shifted, wide, &gaps).values;
        assert_eq!(row[0], BLANK);
        assert_ne!(row[1], BLANK);
        assert_eq!(row[5], BLANK);
    }

    #[test]
    fn a_tilted_stacks_reformat_is_sheared() {
        // Slices stepping 2 mm along z, tilted 12° about x: each origin
        // moves along the column direction as the stack goes up.
        let angle = 12f64.to_radians();
        let geometry = Geometry {
            rows: 4,
            columns: 4,
            row_direction: [1.0, 0.0, 0.0],
            column_direction: [0.0, angle.cos(), angle.sin()],
            pixel_spacing: [1.0, 1.0],
            half_thickness: 0.5,
        };
        let positions: Vec<Vec3> = (0..10).map(|i| [0.0, 0.0, f64::from(i) * 2.0]).collect();
        let stack = StackFrame::new(&geometry, positions.clone()).unwrap();
        let volume = Volume {
            geometry,
            slices: positions
                .iter()
                .map(|p| VolumeSlice {
                    position: *p,
                    values: vec![100.0f32; 16],
                })
                .collect(),
        };
        // The sagittal reformat spans c and the normal: the slices' extent
        // along c moves by 2·sin 12° a slice, so the data's rows start
        // further across as the stack rises.
        let frame = stack.reformat(2, stack.centre(5));
        let grid = stack.grid(2);
        let reformat = resample(&volume, &frame, grid, &[]);
        let first_column = |row: usize| {
            (0..grid.columns).find(|&c| reformat.values[row * grid.columns + c] != BLANK)
        };
        let starts: Vec<usize> = (0..grid.rows).filter_map(first_column).collect();
        assert!(starts.len() > grid.rows / 2, "{starts:?}");
        assert!(
            starts.first() != starts.last(),
            "sheared, not a straight stack: {starts:?}"
        );
        // Not straight: the extent along c is wider than one slice's.
        assert!(frame.size[0] > 4.0 + 1.0, "{:?}", frame.size);
    }

    // The owner's decision on SE-70's review: while dragging, the reformat
    // is resampled on a grid 2× coarser, over the same extent.
    #[test]
    fn a_coarsened_grid_has_half_the_pixels_each_way_over_the_same_extent() {
        let grid = Grid {
            columns: 512,
            rows: 301,
            spacing: [0.5, 1.0],
        };
        let coarse = grid.coarsened(DRAG_COARSENING);
        assert_eq!((coarse.columns, coarse.rows), (256, 151));
        assert!(close(coarse.columns as f64 * coarse.spacing[0], 256.0));
        assert!(close(coarse.rows as f64 * coarse.spacing[1], 301.0));
        assert_eq!(grid.coarsened(1), grid);
        assert_eq!(grid.coarsened(0), grid);
        let one = Grid {
            columns: 1,
            rows: 1,
            spacing: [2.0, 3.0],
        };
        assert_eq!(one.coarsened(2), one, "never below one pixel");
    }

    // The owner's decision on SE-70's review: a burst of moves within one
    // frame makes one resample.
    #[test]
    fn the_frame_gate_opens_once_a_frame() {
        let mut gate = FrameGate::default();
        assert!(gate.should_resample(1000.0), "nothing ran yet");
        assert_eq!(gate.wait(1000.0), 0.0);
        gate.resampled(1000.0);
        for now in [1000.0, 1005.0, 1015.9] {
            assert!(!gate.should_resample(now), "{now}");
        }
        assert!(close(gate.wait(1006.0), 10.0));
        assert!(gate.should_resample(1016.0));
        assert!(gate.should_resample(900.0), "a clock that went back");
        let mut slow = FrameGate::new(50.0);
        slow.resampled(0.0);
        assert!(!slow.should_resample(49.0));
        assert!(slow.should_resample(50.0));
    }
}
