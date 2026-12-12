// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The beam's-eye view's DRR background (SE-79; 11.13): a simulated X-ray
//! ray-cast on the GPU through a CT's [`VolumeTexture`], the 3D view's
//! (SE-76), so a series is uploaded once for both.
//!
//! - [`Renderer::render_drr`]: each output pixel's ray in perspective from
//!   the source ([`DrrParams`]), sampled trilinearly, never across a blank
//!   voxel, each sample weighed by its HU's place in the window, the
//!   weights times the path they stand for adding to an integral in mm, and
//!   the integral made a grey (`drr.wgsl`). A ray that meets no value is
//!   transparent, so the viewport's black shows.
//! - [`drr_pixel`] and [`drr_grey`] work the same on the CPU, the tests'
//!   reference: keep the two in step.
//!
//! The image only goes back to the caller: nothing is written anywhere.

use crate::offscreen::{RenderError, Renderer, RgbaImage};
use crate::scene3d::{VolumeData, VolumeTexture, sample_volume, volume_bind_group};

/// Values at or below this are blank.
const BLANK_BELOW: f32 = -1.0e38;

/// The most samples a ray may take: more would hold the device too long.
pub const MAX_DRR_COUNT: u32 = 4096;

/// Each output pixel's ray through a [`VolumeTexture`], in its voxels
/// (centres at whole numbers): the ray of the pixel at `x`, `y` (its centre
/// at `x + ½`, `y + ½`) runs from `source` through the isocentre plane's
/// point `base + across × (x + ½) + down × (y + ½)`, which is `sad` mm of
/// depth from it, and takes `count` samples at depths `near + (k + ½) ×
/// step` mm. Each sample stands for `step` mm of depth, more along a ray off
/// the central axis: the plane's point is `plane` mm from the isocentre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrrParams {
    /// The source.
    pub source: [f32; 3],
    /// The isocentre plane's point at the output's top-left corner.
    pub base: [f32; 3],
    /// One output pixel right, along the plane.
    pub across: [f32; 3],
    /// One output pixel down.
    pub down: [f32; 3],
    /// The plane in its own mm from the isocentre: X at the output's left
    /// edge, X per pixel, Y at its top edge, Y per pixel.
    pub plane: [f32; 4],
    /// The Source-Axis Distance, in mm.
    pub sad: f32,
    /// The depth of the first sample less half a step, in mm.
    pub near: f32,
    /// The step between samples, in mm of depth.
    pub step: f32,
    /// The samples.
    pub count: u32,
    /// Weighed 0 at and below this HU.
    pub hu_min: f32,
    /// Weighed 1 at and above this HU: above `hu_min`.
    pub hu_max: f32,
    /// The grey's gain, per mm of integral.
    pub gain: f32,
    /// What brightness adds to the grey.
    pub offset: f32,
}

impl DrrParams {
    /// Why they cannot be drawn, if they cannot.
    fn check(&self) -> Result<(), RenderError> {
        let numbers = [
            self.source.as_slice(),
            &self.base,
            &self.across,
            &self.down,
            &self.plane,
            &[
                self.sad,
                self.near,
                self.step,
                self.hu_min,
                self.hu_max,
                self.gain,
                self.offset,
            ],
        ];
        if numbers.iter().copied().flatten().any(|n| !n.is_finite()) {
            return Err(RenderError::InvalidInput(
                "the DRR's ray is not a number".into(),
            ));
        }
        if self.sad <= 0.0 {
            return Err(RenderError::InvalidInput(
                "the source-axis distance is not above 0".into(),
            ));
        }
        if self.hu_min >= self.hu_max {
            return Err(RenderError::InvalidInput(
                "the HU minimum is not below the maximum".into(),
            ));
        }
        if self.count > MAX_DRR_COUNT {
            return Err(RenderError::InvalidInput(format!(
                "{} samples a ray, more than {MAX_DRR_COUNT}",
                self.count
            )));
        }
        Ok(())
    }

    /// The uniform the shader reads (`drr.wgsl`'s `Params`).
    fn uniform(&self) -> [[f32; 4]; 7] {
        let vec4 = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
        [
            vec4(self.source),
            vec4(self.base),
            vec4(self.across),
            vec4(self.down),
            self.plane,
            [self.near, self.step, self.count as f32, self.sad],
            [self.hu_min, self.hu_max, self.gain, self.offset],
        ]
    }
}

/// The weighed path, in mm, of the ray of the pixel at `x`, `y` through
/// `volume` by `params`; `None` where it meets no value. The shader
/// (`drr.wgsl`) works the same.
pub fn drr_pixel(volume: &VolumeData, params: &DrrParams, x: u32, y: u32) -> Option<f32> {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let on_plane: [f32; 3] =
        std::array::from_fn(|i| params.base[i] + params.across[i] * px + params.down[i] * py);
    let per_mm: [f32; 3] = std::array::from_fn(|i| (on_plane[i] - params.source[i]) / params.sad);
    let [u0, du, v0, dv] = params.plane;
    let (u, v) = (u0 + du * px, v0 + dv * py);
    let path = params.step * (1.0 + (u * u + v * v) / (params.sad * params.sad)).sqrt();
    let span = params.hu_max - params.hu_min;
    let (mut sum, mut taken) = (0.0f32, 0u32);
    for k in 0..params.count {
        let depth = params.near + (k as f32 + 0.5) * params.step;
        let at: [f32; 3] = std::array::from_fn(|i| params.source[i] + per_mm[i] * depth);
        let value = sample_volume(volume, at);
        if value <= BLANK_BELOW {
            continue;
        }
        sum += ((value - params.hu_min) / span).clamp(0.0, 1.0);
        taken += 1;
    }
    (taken > 0).then_some(sum * path)
}

/// The grey, 0 to 1, the pixel at `x`, `y` is drawn in, as the shader
/// draws it; `None` where it is transparent.
pub fn drr_grey(volume: &VolumeData, params: &DrrParams, x: u32, y: u32) -> Option<f32> {
    let integral = drr_pixel(volume, params, x, y)?;
    Some((1.0 - (-params.gain * integral).exp() + params.offset).clamp(0.0, 1.0))
}

impl Renderer {
    /// The DRR of `volume` as `params` say, drawn at `width` × `height`:
    /// see the module description.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_drr(
        &self,
        volume: &VolumeTexture,
        params: &DrrParams,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        crate::block_on(self.render_drr_async(volume, params, width, height))
    }

    /// [`Renderer::render_drr`], as a future: the only way in the web
    /// build.
    pub async fn render_drr_async(
        &self,
        volume: &VolumeTexture,
        params: &DrrParams,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidInput("the output is empty".into()));
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if width.max(height) > limit {
            return Err(RenderError::InvalidInput(format!(
                "larger than the device's {limit} pixels"
            )));
        }
        params.check()?;
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let bind_group =
            volume_bind_group(self, &self.drr_layout, "drr", &params.uniform(), volume);
        let buffer = self.encode_pass(&self.drr_pipeline, &bind_group, width, height);
        let out_of_memory = memory.pop().await;
        let invalid = validation.pop().await;
        if let Some(error) = out_of_memory.or(invalid) {
            return Err(RenderError::Render(error.to_string()));
        }
        self.read_back(buffer, width, height).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1 × 1 × 6 column of voxels, 1 mm apart, of `values`.
    fn column(values: [f32; 6]) -> VolumeData {
        VolumeData {
            size: [1, 1, 6],
            values: values.to_vec(),
        }
    }

    /// One pixel looking straight down the column from 10 voxels above
    /// it, the plane at its far end, every voxel sampled at its centre.
    fn straight() -> DrrParams {
        DrrParams {
            source: [0.0, 0.0, -10.0],
            base: [0.0, 0.0, 6.0],
            across: [0.0; 3],
            down: [0.0; 3],
            plane: [0.0; 4],
            sad: 16.0,
            near: 9.5,
            step: 1.0,
            count: 6,
            hu_min: 0.0,
            hu_max: 1000.0,
            gain: 0.1,
            offset: 0.0,
        }
    }

    // The CPU reference: each voxel weighed by its place in the window,
    // times the mm it stands for.
    #[test]
    fn the_cpu_drr_adds_each_samples_weight_times_its_path() {
        let volume = column([0.0, 500.0, 1000.0, 2000.0, -500.0, 250.0]);
        let integral = drr_pixel(&volume, &straight(), 0, 0).unwrap();
        // 0 + 0.5 + 1 + 1 + 0 + 0.25.
        assert!((integral - 2.75).abs() < 1e-5, "{integral}");
        let grey = drr_grey(&volume, &straight(), 0, 0).unwrap();
        assert!((grey - (1.0 - (-0.275f32).exp())).abs() < 1e-6);
        // Brightness adds to it, and it is kept within 0 to 1.
        let mut brighter = straight();
        brighter.offset = 0.9;
        assert_eq!(drr_grey(&volume, &brighter, 0, 0), Some(1.0));
        // A longer step stands for more mm.
        let mut coarse = straight();
        coarse.step = 2.0;
        coarse.near = 9.0;
        coarse.count = 3;
        // The samples at 0, 2 and 4 mm weigh 0, 1 and 0, each 2 mm.
        let coarse = drr_pixel(&volume, &coarse, 0, 0).unwrap();
        assert!((coarse - 2.0).abs() < 1e-5, "{coarse}");
    }

    // @req-11.13: a bone window weighs soft tissue nothing.
    #[test]
    fn a_bone_window_ignores_soft_tissue() {
        let soft = column([40.0; 6]);
        let mut bone = straight();
        bone.hu_min = 150.0;
        bone.hu_max = 3000.0;
        assert_eq!(drr_pixel(&soft, &bone, 0, 0), Some(0.0));
        assert_eq!(drr_grey(&soft, &bone, 0, 0), Some(0.0), "black, not clear");
        let mut tissue = straight();
        tissue.hu_min = -100.0;
        tissue.hu_max = 300.0;
        assert!(drr_pixel(&soft, &tissue, 0, 0).unwrap() > 1.0);
    }

    // @req-11.22: a blank voxel adds nothing and is never interpolated
    // across; a ray that meets only blanks, or misses, is transparent.
    #[test]
    fn a_blank_voxel_adds_nothing() {
        let gap = column([1000.0, 1000.0, crate::BLANK, crate::BLANK, 1000.0, 1000.0]);
        let integral = drr_pixel(&gap, &straight(), 0, 0).unwrap();
        assert!((integral - 4.0).abs() < 1e-5, "{integral}");
        // Half way between a value and a blank: the nearest voxel's value,
        // not a mix with the blank.
        let mut between = straight();
        between.near = 10.0;
        between.count = 5;
        let shifted = drr_pixel(&gap, &between, 0, 0).unwrap();
        assert!((shifted - 3.0).abs() < 1e-5, "{shifted}");
        assert_eq!(
            drr_pixel(&column([crate::BLANK; 6]), &straight(), 0, 0),
            None
        );
        let mut away = straight();
        away.base = [20.0, 0.0, 6.0];
        assert_eq!(drr_pixel(&gap, &away, 0, 0), None);
        assert_eq!(drr_grey(&gap, &away, 0, 0), None);
    }

    // Off the central axis a mm of depth is more than a mm of ray.
    #[test]
    fn a_ray_off_the_axis_stands_for_more_path() {
        let volume = column([1000.0; 6]);
        let mut off = straight();
        // 16 mm from the isocentre at an SAD of 16: √2 mm a mm of depth.
        off.plane = [9.6, 0.0, 12.8, 0.0];
        let on = drr_pixel(&volume, &straight(), 0, 0).unwrap();
        let slanted = drr_pixel(&volume, &off, 0, 0).unwrap();
        assert!((slanted - on * 2f32.sqrt()).abs() < 1e-4, "{slanted}");
    }

    #[test]
    fn params_that_cannot_be_drawn_are_refused() {
        let mut nan = straight();
        nan.source[1] = f32::NAN;
        assert!(nan.check().is_err());
        let mut flat = straight();
        flat.hu_max = flat.hu_min;
        assert!(flat.check().is_err());
        let mut no_sad = straight();
        no_sad.sad = 0.0;
        assert!(no_sad.check().is_err());
        let mut long = straight();
        long.count = MAX_DRR_COUNT + 1;
        assert!(long.check().is_err());
        assert!(straight().check().is_ok());
        assert_eq!(straight().uniform()[5], [9.5, 1.0, 6.0, 16.0]);
    }
}
