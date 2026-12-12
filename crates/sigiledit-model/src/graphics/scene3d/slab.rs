// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D view's slab (the Feature's 3D view controls): the part of the
//! volume each pixel's ray is projected through, how thick it is, where it
//! sits along the view's depth, and how the values along a ray make one.
//!
//! - [`SlabThickness`]: *Full*, 5, 10, 20 or 50 mm, set from the toolbar.
//! - [`SlabMode`]: MIP, MinIP or Average; M cycles them.
//! - [`Slab`]: the thickness, the mode and where the slab's centre is along
//!   the depth, kept inside the volume; the wheel and A / D move it, and at
//!   *Full* nothing moves it.
//! - [`slab_value`]: the value a ray gives, on the CPU: the reference the
//!   shader (`sigiledit-render`'s `scene3d.wgsl`) is checked against, and
//!   what Ctrl/⌘ + click and the hover readout use. The ray is sampled at
//!   [`ray_samples`]' depths, each value trilinear between the eight voxels
//!   around it ([`sample_grid`]), never across a blank one.
//!
//! The arithmetic is in 32-bit floats where the shader's is, so the two
//! agree.

use super::super::reformat::BLANK;
use super::super::volume::{Vec3, add_scaled};
use super::volume_grid::VolumeGrid;

/// How far one wheel notch, or A / D, moves the slab, in mm.
pub const SLAB_STEP_MM: f64 = 2.0;

/// The most samples a ray takes: a longer ray is sampled more coarsely.
pub const MAX_RAY_SAMPLES: u32 = 1024;

/// Values at or below this are blank.
const BLANK_BELOW: f32 = -1.0e38;

/// How thick the slab is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SlabThickness {
    /// The whole volume.
    #[default]
    Full,
    /// This many mm.
    Mm(u32),
}

impl SlabThickness {
    /// The toolbar's choices, in order.
    pub const ALL: [SlabThickness; 5] = [
        SlabThickness::Full,
        SlabThickness::Mm(5),
        SlabThickness::Mm(10),
        SlabThickness::Mm(20),
        SlabThickness::Mm(50),
    ];

    /// Its name on the toolbar: *Full*, *5 mm*.
    pub fn label(self) -> String {
        match self {
            SlabThickness::Full => "Full".to_owned(),
            SlabThickness::Mm(mm) => format!("{mm} mm"),
        }
    }

    /// The next choice, round from the last to the first.
    pub fn next(self) -> SlabThickness {
        let at = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

/// How a ray's values make one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SlabMode {
    /// The largest.
    #[default]
    Mip,
    /// The smallest.
    MinIp,
    /// The mean.
    Average,
}

impl SlabMode {
    /// Its name on the toolbar.
    pub fn label(self) -> &'static str {
        match self {
            SlabMode::Mip => "MIP",
            SlabMode::MinIp => "MinIP",
            SlabMode::Average => "Average",
        }
    }

    /// The next mode, as M gives it: MIP, MinIP, Average, MIP.
    pub fn next(self) -> SlabMode {
        match self {
            SlabMode::Mip => SlabMode::MinIp,
            SlabMode::MinIp => SlabMode::Average,
            SlabMode::Average => SlabMode::Mip,
        }
    }

    /// Its number in the shader: 0 MIP, 1 MinIP, 2 Average.
    pub fn index(self) -> u32 {
        match self {
            SlabMode::Mip => 0,
            SlabMode::MinIp => 1,
            SlabMode::Average => 2,
        }
    }
}

/// The slab: its thickness, its mode, and its centre's depth from the
/// volume's centre, in mm (positive away from the viewer).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slab {
    /// Its thickness.
    pub thickness: SlabThickness,
    /// Its mode.
    pub mode: SlabMode,
    /// Its centre's depth.
    pub offset: f64,
}

impl Slab {
    /// The depths it spans, near then far, in a volume spanning `depths`:
    /// the whole volume at *Full* or when the slab is thicker than it,
    /// else its thickness about its centre, kept inside the volume.
    pub fn range(&self, depths: (f64, f64)) -> (f64, f64) {
        let (near, far) = depths;
        match self.thickness {
            SlabThickness::Full => (near, far),
            SlabThickness::Mm(mm) => {
                let half = f64::from(mm) / 2.0;
                if 2.0 * half >= far - near {
                    return (near, far);
                }
                let centre = self.offset.clamp(near + half, far - half);
                (centre - half, centre + half)
            }
        }
    }

    /// Keeps its centre inside a volume spanning `depths`. Gives whether
    /// it moved.
    pub fn clamp(&mut self, depths: (f64, f64)) -> bool {
        let before = self.offset;
        self.offset = match self.thickness {
            SlabThickness::Full => 0.0,
            SlabThickness::Mm(_) => {
                let (near, far) = self.range(depths);
                (near + far) / 2.0
            }
        };
        before != self.offset
    }

    /// Moves it `mm` deeper (negative: nearer) in a volume spanning
    /// `depths`. Gives whether it moved: never at *Full*.
    pub fn step(&mut self, mm: f64, depths: (f64, f64)) -> bool {
        if self.thickness == SlabThickness::Full || !mm.is_finite() {
            return false;
        }
        let before = self.range(depths);
        self.offset = before.0 / 2.0 + before.1 / 2.0 + mm;
        self.clamp(depths);
        self.range(depths) != before
    }

    /// Sets its thickness, keeping it inside a volume spanning `depths`.
    /// Gives whether it changed.
    pub fn set_thickness(&mut self, thickness: SlabThickness, depths: (f64, f64)) -> bool {
        let changed = self.thickness != thickness;
        self.thickness = thickness;
        self.clamp(depths);
        changed
    }
}

/// A pixel's ray: where it is at depth 0, and its direction, away from the
/// viewer, one long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    /// Its point at depth 0, in LPS mm.
    pub origin: Vec3,
    /// Its direction.
    pub direction: Vec3,
}

/// The samples a ray takes from depth `near` to `far` on `grid`: how many,
/// and the step between them, in mm. They are at `near + (k + ½) × step`.
/// One voxel's shortest step apart, at most [`MAX_RAY_SAMPLES`].
pub fn ray_samples(grid: &VolumeGrid, near: f64, far: f64) -> (u32, f64) {
    let span = far - near;
    if !span.is_finite() || span <= 0.0 {
        return (0, 0.0);
    }
    let step = grid.smallest_step().max(1e-6);
    let count = ((span / step).ceil() as u32).clamp(1, MAX_RAY_SAMPLES);
    (count, span / f64::from(count))
}

/// The value at `voxel` (in voxels, centres at whole numbers) of `grid`:
/// trilinear between the eight voxels around it; the nearest voxel's value
/// where one of them is blank; [`BLANK`] where the nearest is, or outside
/// the grid (more than half a voxel past its edge). The shader's
/// `sample_volume` works the same.
pub fn sample_grid(grid: &VolumeGrid, voxel: [f32; 3]) -> f32 {
    let size = grid.size.map(|n| n as f32);
    if (0..3).any(|axis| voxel[axis] < -0.5 || voxel[axis] >= size[axis] - 0.5) {
        return BLANK;
    }
    let last = grid.size.map(|n| n.saturating_sub(1));
    let nearest: [usize; 3] =
        std::array::from_fn(|axis| ((voxel[axis] + 0.5).floor().max(0.0) as usize).min(last[axis]));
    let under = grid.value(nearest[0], nearest[1], nearest[2]);
    if under <= BLANK_BELOW {
        return under;
    }
    let between: [f32; 3] = std::array::from_fn(|axis| voxel[axis].clamp(0.0, last[axis] as f32));
    let low: [usize; 3] = std::array::from_fn(|axis| between[axis].floor() as usize);
    let t: [f32; 3] = std::array::from_fn(|axis| between[axis] - low[axis] as f32);
    let high: [usize; 3] = std::array::from_fn(|axis| {
        if t[axis] > 0.0 {
            (low[axis] + 1).min(last[axis])
        } else {
            low[axis]
        }
    });
    let corner = |c: usize, r: usize, p: usize| {
        grid.value(
            if c == 0 { low[0] } else { high[0] },
            if r == 0 { low[1] } else { high[1] },
            if p == 0 { low[2] } else { high[2] },
        )
    };
    let values = [
        corner(0, 0, 0),
        corner(1, 0, 0),
        corner(0, 1, 0),
        corner(1, 1, 0),
        corner(0, 0, 1),
        corner(1, 0, 1),
        corner(0, 1, 1),
        corner(1, 1, 1),
    ];
    if values.iter().any(|v| *v <= BLANK_BELOW) {
        return under;
    }
    // As WGSL's `mix`.
    let mix = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    let front = mix(
        mix(values[0], values[1], t[0]),
        mix(values[2], values[3], t[0]),
        t[1],
    );
    let back = mix(
        mix(values[4], values[5], t[0]),
        mix(values[6], values[7], t[0]),
        t[1],
    );
    mix(front, back, t[2])
}

/// What a ray gives through the slab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlabSample {
    /// The value drawn.
    pub value: f32,
    /// The point that gave it: for MIP and MinIP the sample of the largest
    /// or smallest value, for Average the slab's centre on the ray.
    pub source: Vec3,
    /// The voxel nearest that point, column, row and plane, when it is on
    /// the grid.
    pub voxel: Option<[usize; 3]>,
}

/// The value `ray` gives through the slab from depth `near` to `far` on
/// `grid` in `mode`, and where it came from; `None` when no sample along it
/// has a value (it misses the volume, or meets only blanks).
pub fn slab_value(
    grid: &VolumeGrid,
    ray: Ray,
    near: f64,
    far: f64,
    mode: SlabMode,
) -> Option<SlabSample> {
    let inverse = grid.inverse()?;
    let (count, step) = ray_samples(grid, near, far);
    // As the shader has them: the ray's start and step in voxels.
    let local = super::super::volume::sub(ray.origin, grid.origin);
    let start: [f32; 3] = std::array::from_fn(|i| {
        (inverse[i][0] * local[0] + inverse[i][1] * local[1] + inverse[i][2] * local[2]) as f32
    });
    let along: [f32; 3] = std::array::from_fn(|i| {
        (inverse[i][0] * ray.direction[0]
            + inverse[i][1] * ray.direction[1]
            + inverse[i][2] * ray.direction[2]) as f32
    });
    let (near_f, step_f) = (near as f32, step as f32);
    let mut best: Option<(f32, f32)> = None;
    let (mut sum, mut taken) = (0.0f32, 0u32);
    for k in 0..count {
        let depth = near_f + (k as f32 + 0.5) * step_f;
        let voxel: [f32; 3] = std::array::from_fn(|i| start[i] + along[i] * depth);
        let value = sample_grid(grid, voxel);
        if value <= BLANK_BELOW {
            continue;
        }
        taken += 1;
        sum += value;
        let better = match (best, mode) {
            (None, _) => true,
            (Some((v, _)), SlabMode::Mip) => value > v,
            (Some((v, _)), SlabMode::MinIp) => value < v,
            (Some(_), SlabMode::Average) => false,
        };
        if better {
            best = Some((value, depth));
        }
    }
    let (extreme, depth) = best?;
    let (value, depth) = match mode {
        SlabMode::Mip | SlabMode::MinIp => (extreme, f64::from(depth)),
        SlabMode::Average => (sum / taken as f32, (near + far) / 2.0),
    };
    let source = add_scaled(ray.origin, ray.direction, depth);
    let voxel = grid.to_voxel(source).and_then(|at| {
        let index: Vec<usize> = (0..3)
            .filter_map(|axis| {
                let at = at[axis].round();
                (at >= 0.0 && (at as usize) < grid.size[axis]).then_some(at as usize)
            })
            .collect();
        (index.len() == 3).then(|| [index[0], index[1], index[2]])
    });
    Some(SlabSample {
        value,
        source,
        voxel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid of 3 × 1 × 4 voxels 1 mm apart from the origin, its value
    /// along z a ramp: plane `p` holds `10 p` (or `values` when given).
    fn ramp(values: Option<[f32; 4]>) -> VolumeGrid {
        let planes = values.unwrap_or([0.0, 10.0, 20.0, 30.0]);
        VolumeGrid {
            size: [3, 1, 4],
            values: planes.iter().flat_map(|v| [*v; 3]).collect(),
            origin: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        }
    }

    /// The ray along z through column 1, depth measured from z = 0.
    fn along_z() -> Ray {
        Ray {
            origin: [1.0, 0.0, 0.0],
            direction: [0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn thickness_and_mode_cycle_and_name_themselves() {
        let labels: Vec<String> = SlabThickness::ALL.iter().map(|t| t.label()).collect();
        assert_eq!(labels, ["Full", "5 mm", "10 mm", "20 mm", "50 mm"]);
        assert_eq!(SlabThickness::Mm(50).next(), SlabThickness::Full);
        assert_eq!(SlabThickness::Full.next(), SlabThickness::Mm(5));
        assert_eq!(SlabMode::default(), SlabMode::Mip);
        assert_eq!(SlabMode::Mip.next(), SlabMode::MinIp);
        assert_eq!(SlabMode::MinIp.next(), SlabMode::Average);
        assert_eq!(SlabMode::Average.next(), SlabMode::Mip);
        assert_eq!(
            [SlabMode::Mip, SlabMode::MinIp, SlabMode::Average].map(SlabMode::label),
            ["MIP", "MinIP", "Average"]
        );
    }

    #[test]
    fn the_slab_is_kept_inside_the_volume_and_full_never_moves() {
        let depths = (-100.0, 100.0);
        let mut slab = Slab::default();
        assert_eq!(slab.range(depths), depths);
        assert!(!slab.step(10.0, depths), "at Full the wheel does nothing");
        assert_eq!(slab.range(depths), depths);

        assert!(slab.set_thickness(SlabThickness::Mm(20), depths));
        assert_eq!(slab.range(depths), (-10.0, 10.0));
        assert!(slab.step(SLAB_STEP_MM, depths));
        assert_eq!(slab.range(depths), (-8.0, 12.0));
        // Pushed past the far side: it stops there.
        assert!(slab.step(500.0, depths));
        assert_eq!(slab.range(depths), (80.0, 100.0));
        assert!(!slab.step(1.0, depths), "already at the far side");
        assert!(slab.step(-1000.0, depths));
        assert_eq!(slab.range(depths), (-100.0, -80.0));
        // Thicker than the volume: the whole volume.
        slab.set_thickness(SlabThickness::Mm(50), (-10.0, 10.0));
        assert_eq!(slab.range((-10.0, 10.0)), (-10.0, 10.0));
        // Back to Full: centred again.
        slab.set_thickness(SlabThickness::Full, depths);
        assert_eq!(slab.offset, 0.0);
    }

    #[test]
    fn mip_minip_and_average_of_a_ramp() {
        let grid = ramp(None);
        let (count, step) = ray_samples(&grid, -0.5, 3.5);
        assert_eq!((count, step), (4, 1.0));
        let mip = slab_value(&grid, along_z(), -0.5, 3.5, SlabMode::Mip).unwrap();
        assert_eq!(mip.value, 30.0);
        assert_eq!(mip.voxel, Some([1, 0, 3]));
        assert_eq!(mip.source, [1.0, 0.0, 3.0]);
        let min = slab_value(&grid, along_z(), -0.5, 3.5, SlabMode::MinIp).unwrap();
        assert_eq!(min.value, 0.0);
        assert_eq!(min.voxel, Some([1, 0, 0]));
        let mean = slab_value(&grid, along_z(), -0.5, 3.5, SlabMode::Average).unwrap();
        assert_eq!(mean.value, 15.0);
        assert_eq!(mean.source, [1.0, 0.0, 1.5], "the slab's centre");
        // A thinner slab sees only its part: 1 to 2 mm is one voxel deep,
        // so one sample, at 1.5 mm, half way up the ramp.
        let part = slab_value(&grid, along_z(), 1.0, 2.0, SlabMode::Mip).unwrap();
        assert!((part.value - 15.0).abs() < 1e-5, "{}", part.value);
        // A ray that misses the volume gives nothing.
        let miss = Ray {
            origin: [10.0, 0.0, 0.0],
            ..along_z()
        };
        assert_eq!(slab_value(&grid, miss, -0.5, 3.5, SlabMode::Mip), None);
    }

    // @req-11.22: no value is interpolated across a blank voxel.
    #[test]
    fn nothing_is_interpolated_across_a_blank() {
        let grid = ramp(Some([0.0, 10.0, BLANK, 30.0]));
        // Between planes 1 and 2: the nearest, plane 1's 10, not a mix.
        assert_eq!(sample_grid(&grid, [1.0, 0.0, 1.4]), 10.0);
        // On the blank: blank.
        assert_eq!(sample_grid(&grid, [1.0, 0.0, 1.6]), BLANK);
        // Away from it: trilinear.
        assert_eq!(sample_grid(&grid, [1.0, 0.0, 0.5]), 5.0);
        // MinIP skips the blank rather than taking it as a low value.
        let min = slab_value(&grid, along_z(), -0.5, 3.5, SlabMode::MinIp).unwrap();
        assert_eq!(min.value, 0.0);
        let mean = slab_value(&grid, along_z(), -0.5, 3.5, SlabMode::Average).unwrap();
        assert!((mean.value - 40.0 / 3.0).abs() < 1e-5);
        // Outside the grid, more than half a voxel past its edge: blank.
        assert_eq!(sample_grid(&grid, [1.0, 0.0, -0.6]), BLANK);
        assert_eq!(sample_grid(&grid, [1.0, 0.0, -0.4]), 0.0);
    }

    // A PET value above float16's 65504 is sampled exactly.
    #[test]
    fn a_pet_range_value_is_exact() {
        let grid = ramp(Some([70_000.0, 250_000.0, 1.0, 2.0]));
        let mip = slab_value(&grid, along_z(), -0.5, 3.5, SlabMode::Mip).unwrap();
        assert_eq!(mip.value, 250_000.0);
        assert_eq!(sample_grid(&grid, [0.0, 0.0, 0.0]), 70_000.0);
    }

    #[test]
    fn a_long_ray_takes_at_most_the_cap() {
        let grid = ramp(None);
        let (count, step) = ray_samples(&grid, 0.0, 5000.0);
        assert_eq!(count, MAX_RAY_SAMPLES);
        assert!((step - 5000.0 / f64::from(MAX_RAY_SAMPLES)).abs() < 1e-9);
        assert_eq!(ray_samples(&grid, 1.0, 1.0), (0, 0.0));
    }
}
