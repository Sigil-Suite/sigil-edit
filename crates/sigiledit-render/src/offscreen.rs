// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Rendering a slice offscreen, into an RGBA image the UI shows
//! (requirement 1.16).
//!
//! [`Renderer`] holds a wgpu device on the adapter [`crate::adapter`]
//! chooses: a device of its own on a GPU, and on a software adapter (WARP
//! on Windows, llvmpipe on Linux) the one device every renderer in the
//! process shares, as WARP faults when several of its devices draw at once
//! (bug 993).
//! [`Renderer::render_slice_async`] uploads a [`SliceImage`] as a
//! 32-bit float texture ([`value_format`]), draws it window/levelled to
//! grayscale into an RGBA8 texture of the size asked for, and reads that
//! back as an [`RgbaImage`].
//!
//! Every output pixel shows the value at its centre interpolated between
//! the four slice pixels around it ([`sample`]; the shader's
//! `sample_values`), so a magnified slice is smooth, as the value readout
//! is, not drawn in blocks. The interpolation is written by hand in the
//! shader, from the 32-bit texture, for every series, image and dose alike
//! (the owner's decision on the Feature's review): it needs no filterable
//! format, so it works on WebGPU, and no value is rounded to 16 bits, so a
//! PET in Bq/ml cannot overflow. It never interpolates across a pixel with
//! no data ([`BLANK`]), such as a reformat's missing-slice band (11.22).
//! The renderer never draws into the UI's own surface: on the web, Slint
//! draws with WebGL and the renderer with WebGPU, so the two meet only in
//! the image.
//!
//! [`Renderer::render_view`] draws the same slice as a 2D view shows it:
//! zoomed and panned ([`ViewParams`], [`view_to_source`]), with its own scale
//! across and down so a slice of unequal pixel spacing is drawn in
//! millimetres, black outside the image and where a value is [`BLANK`], in
//! grayscale or the PET colour ramp ([`Colormap`]), the ramp turned round
//! for MONOCHROME1 ([`ViewParams::invert`], [`shade`]).
//!
//! Every step is async, as WebGPU's are. On the desktop, [`Renderer::new`],
//! [`Renderer::render_slice`] and [`Renderer::render_view`] run them to the
//! end before they return.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    TryLockError,
    atomic::{AtomicU64, Ordering},
};
use std::task::{Context, Poll, Waker};

use crate::adapter::{AdapterCandidate, AdapterKind, AdapterPreference};

/// The texture format the slice is drawn into, and the bytes per pixel of
/// an [`RgbaImage`].
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const BYTES_PER_PIXEL: u32 = 4;

/// Why the renderer could not render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// There is no usable adapter: no GPU and no software renderer, or, in
    /// the web build, no WebGPU.
    NoAdapter,
    /// The adapter gave no device.
    Device(String),
    /// The slice, or the size asked for, cannot be drawn.
    InvalidInput(String),
    /// Drawing or reading back failed on the device.
    Render(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::NoAdapter => f.write_str("no usable graphics adapter"),
            RenderError::Device(reason) => write!(f, "the graphics device failed: {reason}"),
            RenderError::InvalidInput(reason) => write!(f, "cannot draw this slice: {reason}"),
            RenderError::Render(reason) => write!(f, "rendering failed: {reason}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// One slice of stored values, row by row from the top left.
#[derive(Clone, Debug, PartialEq)]
pub struct SliceImage {
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its values, `width × height` of them.
    pub samples: Samples,
}

/// The values of a [`SliceImage`].
#[derive(Clone, Debug, PartialEq)]
pub enum Samples {
    /// Unsigned 16-bit values, as most CT and MR store them.
    U16(Vec<u16>),
    /// Values already rescaled, such as Hounsfield units or Bq/ml.
    F32(Vec<f32>),
}

impl Samples {
    /// How many values there are.
    pub fn len(&self) -> usize {
        match self {
            Samples::U16(values) => values.len(),
            Samples::F32(values) => values.len(),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The value at `index`, as the shader reads it.
    pub fn value(&self, index: usize) -> f32 {
        match self {
            Samples::U16(values) => f32::from(values[index]),
            Samples::F32(values) => values[index],
        }
    }
}

impl SliceImage {
    /// The synthetic slice shown and tested before any series' pixels are
    /// loaded: a diagonal ramp from 0 at the top left to 4095 at the bottom
    /// right, with a square of 2048 in its centre quarter. Every window
    /// between 0 and 4095 shows something.
    pub fn test_pattern(width: u32, height: u32) -> SliceImage {
        let span = (width + height).saturating_sub(2).max(1) as f32;
        let mut values = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                let in_square = (width / 4..width - width / 4).contains(&x)
                    && (height / 4..height - height / 4).contains(&y);
                let value = if in_square {
                    2048.0
                } else {
                    ((x + y) as f32 * 4095.0 / span).round()
                };
                values.push(value as u16);
            }
        }
        SliceImage {
            width,
            height,
            samples: Samples::U16(values),
        }
    }

    /// The slice `factor` times coarser, `ceil(width / factor)` ×
    /// `ceil(height / factor)` values, for a draw at fewer pixels than the
    /// slice has, as uploading it costs by its size. Each value stands for
    /// an equal share of the slice across and down, so the coarse slice
    /// spans the same source pixels as the slice, edges included, and is
    /// the mean of the pixels whose centres are in its share, so fine
    /// structure does not shimmer as the share moves; [`BLANK`] pixels are
    /// left out of it, and a share of them alone is blank. `factor` 0 is
    /// taken as 1. See [`SliceImage::decimated_view`] for the view to draw
    /// it in.
    pub fn decimated(&self, factor: u32) -> SliceImage {
        let factor = factor.max(1);
        let (width, height) = (self.width.div_ceil(factor), self.height.div_ceil(factor));
        // The source pixels of coarse pixel `coarse`'s share, along one
        // axis: never empty, as there are no more coarse pixels than
        // source ones.
        let share = |coarse: u32, coarse_size: u32, size: u32| {
            let edge =
                |at: u32| (u64::from(at) * u64::from(size) / u64::from(coarse_size)) as usize;
            edge(coarse)..edge(coarse + 1).max(edge(coarse) + 1)
        };
        let columns: Vec<_> = (0..width).map(|x| share(x, width, self.width)).collect();
        let rows: Vec<_> = (0..height).map(|y| share(y, height, self.height)).collect();
        let stride = self.width as usize;
        let samples = match &self.samples {
            Samples::U16(values) => Samples::U16(
                rows.iter()
                    .flat_map(|rows| {
                        columns.iter().map(move |columns| {
                            let (mut sum, mut count) = (0u64, 0u64);
                            for row in rows.clone() {
                                for &value in &values
                                    [row * stride + columns.start..row * stride + columns.end]
                                {
                                    sum += u64::from(value);
                                    count += 1;
                                }
                            }
                            ((sum + count / 2) / count) as u16
                        })
                    })
                    .collect(),
            ),
            Samples::F32(values) => Samples::F32(
                rows.iter()
                    .flat_map(|rows| {
                        columns.iter().map(move |columns| {
                            let (mut sum, mut count) = (0f64, 0u32);
                            for row in rows.clone() {
                                for &value in &values
                                    [row * stride + columns.start..row * stride + columns.end]
                                {
                                    if !is_blank(value) {
                                        sum += f64::from(value);
                                        count += 1;
                                    }
                                }
                            }
                            if count == 0 {
                                BLANK
                            } else {
                                (sum / f64::from(count)) as f32
                            }
                        })
                    })
                    .collect(),
            ),
        };
        SliceImage {
            width,
            height,
            samples,
        }
    }

    /// For a coarse draw of the slice in `view`: the slice as coarse as
    /// [`decimation`] lets it be, and the view that draws it over the same
    /// output pixels as `view` draws the slice, its edges where the
    /// slice's are, so that overlays drawn for `view` lie on it. None when
    /// `view` draws at least one pixel per value already.
    pub fn decimated_view(&self, view: &ViewParams) -> Option<(SliceImage, ViewParams)> {
        let factor = decimation(view);
        if factor <= 1 {
            return None;
        }
        let coarse = self.decimated(factor);
        let ratio = [
            self.width as f32 / coarse.width as f32,
            self.height as f32 / coarse.height as f32,
        ];
        let scale = [view.scale[0] * ratio[0], view.scale[1] * ratio[1]];
        Some((coarse, ViewParams { scale, ..*view }))
    }

    /// Why it cannot be drawn, if it cannot.
    fn check(&self) -> Result<(), RenderError> {
        if self.width == 0 || self.height == 0 {
            return Err(RenderError::InvalidInput("the slice is empty".into()));
        }
        let expected = self.width as usize * self.height as usize;
        if self.samples.len() != expected {
            return Err(RenderError::InvalidInput(format!(
                "{} values for {} × {} pixels",
                self.samples.len(),
                self.width,
                self.height
            )));
        }
        Ok(())
    }

    /// Its values as the bytes of a texture of [`value_format`].
    fn texture_bytes(&self) -> Vec<u8> {
        (0..self.samples.len())
            .flat_map(|index| self.samples.value(index).to_ne_bytes())
            .collect()
    }
}

/// The texture format `samples` are uploaded in: always `r32float`, for
/// image and dose alike. The Feature's Decisions allowed `r16float` with
/// the device's linear filtering where the values fit, or 32 bits with the
/// interpolation written in the shader; the owner chose the second for
/// every series, as it works on WebGPU, where 32-bit floats cannot be
/// filtered, and cannot overflow 16 bits (a PET in Bq/ml can). So the
/// shader reads each value with `textureLoad` and interpolates it itself
/// ([`sample`]).
pub fn value_format(samples: &Samples) -> wgpu::TextureFormat {
    match samples {
        Samples::U16(_) | Samples::F32(_) => wgpu::TextureFormat::R32Float,
    }
}

/// A window/level: the range of values shown from black to white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLevel {
    /// The value at mid-grey, Window Center (0028,1050).
    pub center: f32,
    /// The range from black to white, Window Width (0028,1051). Never below
    /// 1: a narrower width is drawn as 1.
    pub width: f32,
}

impl WindowLevel {
    /// The width drawn: at least 1.
    pub fn drawn_width(self) -> f32 {
        if self.width.is_nan() {
            1.0
        } else {
            self.width.max(1.0)
        }
    }
}

/// Where `value` falls in `window`, from 0 (black) to 1 (white): linear from
/// `center − width / 2` to `center + width / 2`, clamped at both ends. The
/// shader (`slice.wgsl`) draws the same.
pub fn window_level_unit(value: f32, window: WindowLevel) -> f32 {
    let width = window.drawn_width();
    let lower = window.center - width * 0.5;
    ((value - lower) / width).clamp(0.0, 1.0)
}

/// The value that marks a pixel with no data, such as a reformat's
/// missing-slice band or the space outside a sheared stack: always drawn
/// black, whatever the window, the ramp or [`ViewParams::invert`]. The
/// shader (`slice.wgsl`) tests for it the same way ([`is_blank`]).
pub const BLANK: f32 = f32::MIN;

/// Values at or below this are [`BLANK`]: no stored or rescaled value comes
/// near it.
const BLANK_BELOW: f32 = -1.0e38;

/// Whether `value` marks a pixel with no data ([`BLANK`]).
pub fn is_blank(value: f32) -> bool {
    value <= BLANK_BELOW
}

/// The colour `value` is drawn in, each channel 0 to 1: windowed by
/// `window` ([`window_level_unit`]), turned round when `invert` (a
/// MONOCHROME1 image, whose low values are white; the window stays in
/// stored-value units), and coloured by `colormap`. A [`BLANK`] value is
/// black. The shader (`slice.wgsl`) draws the same.
pub fn shade(value: f32, window: WindowLevel, colormap: Colormap, invert: bool) -> [f32; 3] {
    if is_blank(value) {
        return [0.0; 3];
    }
    let unit = window_level_unit(value, window);
    colormap_rgb(if invert { 1.0 - unit } else { unit }, colormap)
}

/// The 8-bit grey `value` is drawn as in `window`.
pub fn window_level_gray(value: f32, window: WindowLevel) -> u8 {
    (window_level_unit(value, window) * 255.0).round() as u8
}

/// Where the centre of the output pixel at `index` falls along one axis,
/// when `source_len` pixels are stretched across `output_len`, in source
/// pixels: pixel `c` covers `c` to `c + 1`, its centre at `c + 0.5`. The
/// shader (`slice.wgsl`) works the same, in 32-bit floats.
pub fn stretched_source(index: u32, output_len: u32, source_len: u32) -> f32 {
    (index as f32 + 0.5) * source_len as f32 / output_len.max(1) as f32
}

/// The value drawn at `at` on a grid of `width` × `height` values, `at` in
/// the grid's pixels (pixel `c` covering `c` to `c + 1`, as
/// [`stretched_source`] and [`view_to_source`] give it): bilinear between
/// the centres of the four pixels around `at`, and within half a pixel of
/// the edge the edge pixels' values, as the value readout's interpolation
/// is in the slice's plane. `value(column, row)` gives each value.
///
/// It never interpolates across a pixel with no data: where the pixel
/// under `at` is [`BLANK`], so is the value drawn, and where one it would
/// be interpolated from is, the value drawn is the pixel's under `at`, not
/// interpolated. A pixel weighed 0 takes no part. The shader's `sample_values` (`slice.wgsl`) works the
/// same, in 32-bit floats, for every slice; the dose's colour wash is
/// sampled by this one ([`crate::overlay::draw_wash`]).
pub fn sample(value: impl Fn(u32, u32) -> f32, width: u32, height: u32, at: [f32; 2]) -> f32 {
    let last = [width.saturating_sub(1), height.saturating_sub(1)];
    let nearest = |at: f32, last: u32| (at.floor().max(0.0) as u32).min(last);
    let under = value(nearest(at[0], last[0]), nearest(at[1], last[1]));
    if is_blank(under) {
        return under;
    }
    let between = |at: f32, last: u32| (at - 0.5).clamp(0.0, last as f32);
    let (x, y) = (between(at[0], last[0]), between(at[1], last[1]));
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    // A pixel weighed 0 takes no part, so a value on a row of centres
    // beside a blank row is still interpolated along its row.
    let next = |low: u32, t: f32, last: u32| if t > 0.0 { (low + 1).min(last) } else { low };
    let (x1, y1) = (next(x0, tx, last[0]), next(y0, ty, last[1]));
    let corners = [value(x0, y0), value(x1, y0), value(x0, y1), value(x1, y1)];
    if corners.iter().any(|corner| is_blank(*corner)) {
        return under;
    }
    // As WGSL's `mix`.
    let mix = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    mix(
        mix(corners[0], corners[1], tx),
        mix(corners[2], corners[3], tx),
        ty,
    )
}

/// How a slice's windowed values are coloured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colormap {
    /// Black to white.
    #[default]
    Gray,
    /// The PET ramp: black, #7A1F5C, #F2B36B, white, evenly spaced (Graphics
    /// edge cases page, PET in SUV). Drawn for SUV only.
    Pet,
}

/// The PET ramp's stops, from 0 to 1, evenly spaced.
const PET_RAMP: [[u8; 3]; 4] = [
    [0x00, 0x00, 0x00],
    [0x7A, 0x1F, 0x5C],
    [0xF2, 0xB3, 0x6B],
    [0xFF, 0xFF, 0xFF],
];

/// The colour `unit` (0 to 1, from [`window_level_unit`]) is drawn in with
/// `colormap`, each channel 0 to 1. The shader (`slice.wgsl`) draws the
/// same.
pub fn colormap_rgb(unit: f32, colormap: Colormap) -> [f32; 3] {
    let unit = if unit.is_nan() {
        0.0
    } else {
        unit.clamp(0.0, 1.0)
    };
    match colormap {
        Colormap::Gray => [unit; 3],
        Colormap::Pet => {
            let at = unit * (PET_RAMP.len() - 1) as f32;
            let low = (at.floor() as usize).min(PET_RAMP.len() - 2);
            let t = at - low as f32;
            let (a, b) = (PET_RAMP[low], PET_RAMP[low + 1]);
            [0, 1, 2].map(|i| (f32::from(a[i]) * (1.0 - t) + f32::from(b[i]) * t) / 255.0)
        }
    }
}

/// How a 2D view shows a slice: `scale` output pixels per slice pixel,
/// across and down (they differ where the pixel spacing does, so the slice
/// is drawn in millimetres), with the slice's top-left corner at `pan`, in
/// output pixels, coloured by `colormap`, turned round when `invert`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewParams {
    /// Output pixels per slice pixel, across then down; above 0.
    pub scale: [f32; 2],
    /// Where the slice's top-left corner is drawn: x, then y.
    pub pan: [f32; 2],
    /// The colours.
    pub colormap: Colormap,
    /// Whether the ramp is turned round: Photometric Interpretation
    /// MONOCHROME1, whose lowest values are white.
    pub invert: bool,
}

/// The [`SliceImage::decimated`] factor a coarse draw of `view` can take
/// without drawing fewer values than pixels: how many slice pixels one
/// output pixel spans along the axis it spans fewer, at least 1.
pub fn decimation(view: &ViewParams) -> u32 {
    if !view
        .scale
        .iter()
        .all(|scale| scale.is_finite() && *scale > 0.0)
    {
        return 1;
    }
    let finest = view.scale[0].max(view.scale[1]);
    // A little over, so that a third, which 32 bits keep a hair over a
    // third, still gives 3.
    ((1.0 / finest + 1e-3).floor() as u32).max(1)
}

/// Where the centre of the output pixel at `x`, `y` falls in `view` on a
/// slice of `width` × `height`, in slice pixels (pixel `c` covering `c` to
/// `c + 1`), or `None` outside the slice, which is drawn black. The value
/// drawn there is [`sample`]'s. The shader (`slice.wgsl`) maps the same,
/// in 32-bit floats.
pub fn view_to_source(
    x: u32,
    y: u32,
    view: &ViewParams,
    width: u32,
    height: u32,
) -> Option<[f32; 2]> {
    let source = |at: u32, pan: f32, scale: f32| (at as f32 + 0.5 - pan) / scale;
    let (sx, sy) = (
        source(x, view.pan[0], view.scale[0]),
        source(y, view.pan[1], view.scale[1]),
    );
    if !(sx >= 0.0 && sy >= 0.0 && sx < width as f32 && sy < height as f32) {
        return None;
    }
    Some([sx, sy])
}

/// The slice pixel under the centre of the output pixel at `x`, `y` in
/// `view`, of a slice of `width` × `height`, or `None` outside the slice:
/// the nearest, whose value [`sample`] draws where it cannot interpolate.
pub fn view_to_texel(
    x: u32,
    y: u32,
    view: &ViewParams,
    width: u32,
    height: u32,
) -> Option<(u32, u32)> {
    let [sx, sy] = view_to_source(x, y, view, width, height)?;
    Some((sx.floor() as u32, sy.floor() as u32))
}

/// An image of 8-bit RGBA pixels, row by row from the top left, with no
/// padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its pixels, 4 bytes each: red, green, blue, alpha.
    pub pixels: Vec<u8>,
}

/// The bytes a row of `width` RGBA pixels takes in a readback buffer:
/// wgpu copies a texture to a buffer only in rows of a multiple of 256
/// bytes.
pub fn padded_bytes_per_row(width: u32) -> u32 {
    let unpadded = width * BYTES_PER_PIXEL;
    unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}

/// The pixels of `height` rows of `width` RGBA pixels, `padded_row` bytes
/// apart in `data`, with the padding taken out.
pub fn unpad_rows(data: &[u8], width: u32, height: u32, padded_row: u32) -> Vec<u8> {
    let row = (width * BYTES_PER_PIXEL) as usize;
    data.chunks(padded_row as usize)
        .take(height as usize)
        .flat_map(|chunk| &chunk[..row])
        .copied()
        .collect()
}

/// How to set up a [`Renderer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RendererOptions {
    /// Use a software adapter only, never a GPU: for tests that must give
    /// the same pixels on every machine.
    pub prefer_software: bool,
}

impl RendererOptions {
    fn preference(self) -> AdapterPreference {
        if self.prefer_software {
            AdapterPreference::Software
        } else {
            AdapterPreference::Gpu
        }
    }
}

/// A wgpu device, the pipeline that draws slices, the 3D view's slab
/// pipeline ([`crate::scene3d`]) and the beam's-eye view's DRR pipeline
/// ([`crate::drr`]).
pub struct Renderer {
    adapter: AdapterCandidate,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    pub(crate) slab_pipeline: wgpu::RenderPipeline,
    pub(crate) slab_layout: wgpu::BindGroupLayout,
    pub(crate) drr_pipeline: wgpu::RenderPipeline,
    pub(crate) drr_layout: wgpu::BindGroupLayout,
}

/// A software adapter's device and queue, kept with the adapter they are on
/// and the number [`NEXT_SOFTWARE_DEVICE`] gave the device.
#[cfg(not(target_arch = "wasm32"))]
struct KeptDevice {
    id: u64,
    adapter: AdapterCandidate,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

#[cfg(not(target_arch = "wasm32"))]
type SoftwareDevice = Option<KeptDevice>;

/// The device every [`Renderer`] on a software adapter (WARP on Windows,
/// llvmpipe on Linux) renders with: one for the process, made by the first
/// and kept until it is lost (bug 993). WARP faults in its own worker
/// threads (STATUS_ACCESS_VIOLATION in `d3d10warp.dll`) when several of its
/// devices draw at the same time, as the renderers of several sessions in
/// one process, each on a thread and a device of its own, did in the app's
/// tests; one device drawing for several threads at once does not. A GPU's
/// renderer has a device of its own.
#[cfg(not(target_arch = "wasm32"))]
static SOFTWARE_DEVICE: Mutex<SoftwareDevice> = Mutex::new(None);

/// The number the next device [`SOFTWARE_DEVICE`] keeps is given, from 1.
/// Numbers only rise, so the device kept has the highest given.
#[cfg(not(target_arch = "wasm32"))]
static NEXT_SOFTWARE_DEVICE: AtomicU64 = AtomicU64::new(1);

/// The highest number of a kept software device that has been lost, 0 for
/// none. Its lost callback marks it here without the lock, which it may not
/// get, and [`Renderer::device_on`] drops it if it is still kept.
#[cfg(not(target_arch = "wasm32"))]
static LOST_SOFTWARE_DEVICE: AtomicU64 = AtomicU64::new(0);

/// What a kept software device's lost callback does: marks the device
/// numbered `id` lost, and drops it from [`SOFTWARE_DEVICE`] if it is still
/// the one kept, so the next renderer is given a new one. It never waits
/// for the lock, as wgpu may call it on a thread that holds it; when the
/// lock is busy, [`Renderer::device_on`] drops the device by its mark.
#[cfg(not(target_arch = "wasm32"))]
fn forget_software_device(id: u64) {
    LOST_SOFTWARE_DEVICE.fetch_max(id, Ordering::SeqCst);
    let mut slot = match SOFTWARE_DEVICE.try_lock() {
        Ok(slot) => slot,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if slot.as_ref().is_some_and(|kept| kept.id == id) {
        *slot = None;
    }
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("adapter", &self.adapter)
            .finish_non_exhaustive()
    }
}

impl Renderer {
    /// A renderer on the adapter `options` ask for: see
    /// [`crate::adapter`]. [`RenderError::NoAdapter`] when there is none.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(options: RendererOptions) -> Result<Renderer, RenderError> {
        crate::block_on(Self::new_async(options))
    }

    /// [`Renderer::new`], as a future: the only way in the web build.
    pub async fn new_async(options: RendererOptions) -> Result<Renderer, RenderError> {
        // A build with no backend for its target has nothing to render
        // with: wgpu would panic on the instance. (The web build always has
        // WebGPU: `lib.rs` checks it.)
        if wgpu::Instance::enabled_backend_features().is_empty() {
            return Err(RenderError::NoAdapter);
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let mut last_error = RenderError::NoAdapter;
        for adapter in Self::adapters(&instance, options.preference()).await {
            match Self::on_adapter(adapter).await {
                Ok(renderer) => return Ok(renderer),
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    /// The Direct3D 12 adapter of a GPU, if one is offered: what the app's
    /// window asks Skia to draw with on Windows (story 892). The software
    /// adapter, WARP, does not count, and none counts if wgpu does not
    /// answer within the desktop's deadline.
    #[cfg(windows)]
    pub fn direct3d_12_gpu() -> Option<AdapterCandidate> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::DX12;
        let instance = wgpu::Instance::new(descriptor);
        let adapters = crate::block_on_until(
            instance.enumerate_adapters(wgpu::Backends::DX12),
            crate::DEADLINE,
        )
        .ok()?;
        let candidates: Vec<_> = adapters
            .iter()
            .map(|adapter| AdapterCandidate::from_info(&adapter.get_info()))
            .collect();
        match crate::adapter::select_adapter(&candidates, AdapterPreference::Gpu) {
            crate::adapter::Selection::Gpu(index) => candidates.into_iter().nth(index),
            _ => None,
        }
    }

    /// The adapters to try, best first.
    #[cfg(not(target_arch = "wasm32"))]
    async fn adapters(
        instance: &wgpu::Instance,
        preference: AdapterPreference,
    ) -> Vec<wgpu::Adapter> {
        let mut adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
        let candidates: Vec<_> = adapters
            .iter()
            .map(|adapter| AdapterCandidate::from_info(&adapter.get_info()))
            .collect();
        let order = crate::adapter::adapter_order(&candidates, preference);
        if order.is_empty() {
            // Nothing usable listed: ask wgpu for its fallback adapter, in
            // case one is offered only that way.
            let fallback = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    force_fallback_adapter: true,
                    ..wgpu::RequestAdapterOptions::default()
                })
                .await;
            return fallback
                .into_iter()
                .filter(|adapter| {
                    AdapterKind::from(adapter.get_info().device_type) == AdapterKind::Software
                })
                .collect();
        }
        let mut slots: Vec<Option<wgpu::Adapter>> = adapters.drain(..).map(Some).collect();
        order
            .into_iter()
            .filter_map(|index| slots[index].take())
            .collect()
    }

    /// The adapter to try: the browser's, through WebGPU.
    #[cfg(target_arch = "wasm32")]
    async fn adapters(
        instance: &wgpu::Instance,
        preference: AdapterPreference,
    ) -> Vec<wgpu::Adapter> {
        instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: preference == AdapterPreference::Software,
                ..wgpu::RequestAdapterOptions::default()
            })
            .await
            .into_iter()
            .collect()
    }

    /// A new device on `adapter`, and its queue.
    async fn request_device(
        adapter: &wgpu::Adapter,
    ) -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
        adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("sigiledit-render"),
                required_limits: wgpu::Limits {
                    // The 3D view's volume texture (SE-76): as large as the
                    // adapter takes, up to WebGPU's default.
                    max_texture_dimension_3d: adapter
                        .limits()
                        .max_texture_dimension_3d
                        .min(crate::scene3d::TEXTURE_3D_LIMIT),
                    ..wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits())
                },
                ..wgpu::DeviceDescriptor::default()
            })
            .await
            .map_err(|error| RenderError::Device(error.to_string()))
    }

    /// The device to render with on `adapter`, and its queue: on a software
    /// adapter the one [`SOFTWARE_DEVICE`] keeps, made by the first renderer
    /// on it, or a new one if that was lost; on a GPU, and in the web build,
    /// a new one.
    async fn device_on(
        adapter: &wgpu::Adapter,
    ) -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let candidate = AdapterCandidate::from_info(&adapter.get_info());
            if candidate.kind == AdapterKind::Software {
                let kept = |slot: &mut SoftwareDevice| {
                    // A device marked lost while its callback could not
                    // take the lock.
                    let lost = LOST_SOFTWARE_DEVICE.load(Ordering::SeqCst);
                    if slot.as_ref().is_some_and(|kept| kept.id == lost) {
                        *slot = None;
                    }
                    slot.as_ref()
                        .filter(|kept| kept.adapter == candidate)
                        .map(|kept| (kept.device.clone(), kept.queue.clone()))
                };
                let shared = || {
                    SOFTWARE_DEVICE
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                };
                if let Some(device) = kept(&mut shared()) {
                    return Ok(device);
                }
                // Made with the lock let go, as it is not held across an
                // await. A renderer that started at the same time may have
                // kept its device first: that one is used, and this one
                // dropped before it has drawn anything.
                let (device, queue) = Self::request_device(adapter).await?;
                let id = {
                    let mut slot = shared();
                    if let Some(device) = kept(&mut slot) {
                        return Ok(device);
                    }
                    let id = NEXT_SOFTWARE_DEVICE.fetch_add(1, Ordering::SeqCst);
                    // Renderers on a device kept for another software
                    // adapter keep it; not expected, as a machine has one.
                    *slot = Some(KeptDevice {
                        id,
                        adapter: candidate,
                        device: device.clone(),
                        queue: queue.clone(),
                    });
                    id
                };
                // Set with the lock let go, as wgpu may call it at once.
                device.set_device_lost_callback(move |_reason, _message| {
                    forget_software_device(id);
                });
                return Ok((device, queue));
            }
        }
        Self::request_device(adapter).await
    }

    /// A renderer on `adapter`, or why it gave no device.
    async fn on_adapter(adapter: wgpu::Adapter) -> Result<Renderer, RenderError> {
        let info = adapter.get_info();
        let (device, queue) = Self::device_on(&adapter).await?;
        // Errors are caught by the error scopes around each render; one
        // outside them must not panic the app.
        device.on_uncaptured_error(Arc::new(|_error| {}));

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("slice"),
            source: wgpu::ShaderSource::Wgsl(include_str!("slice.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slice"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slice"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("slice"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: OUTPUT_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let (slab_pipeline, slab_layout) = crate::scene3d::slab_pipeline(&device, OUTPUT_FORMAT);
        let (drr_pipeline, drr_layout) = crate::scene3d::volume_pipeline(
            &device,
            OUTPUT_FORMAT,
            "drr",
            concat!(include_str!("volume_sample.wgsl"), include_str!("drr.wgsl")),
        );
        Ok(Renderer {
            adapter: AdapterCandidate::from_info(&info),
            device,
            queue,
            pipeline,
            layout,
            slab_pipeline,
            slab_layout,
            drr_pipeline,
            drr_layout,
        })
    }

    /// The adapter it renders on.
    pub fn adapter(&self) -> &AdapterCandidate {
        &self.adapter
    }

    /// The API it renders through, such as *Vulkan*, *Dx12*, *Metal* or
    /// *BrowserWebGpu*.
    pub fn backend_name(&self) -> &str {
        &self.adapter.backend
    }

    /// Whether it renders on a software adapter, not a GPU.
    pub fn is_software(&self) -> bool {
        self.adapter.kind == AdapterKind::Software
    }

    /// Destroys the device it renders with, as a lost device is, and polls
    /// it so wgpu calls its lost callback: for the tests of a lost software
    /// device (bug 993) only.
    #[doc(hidden)]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn destroy_device(&self) {
        self.device.destroy();
        // The poll that finds the device destroyed calls the callback; what
        // it returns does not matter here.
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok();
    }

    /// `slice` window/levelled to grayscale by `window`, drawn at `width` ×
    /// `height` pixels.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_slice(
        &self,
        slice: &SliceImage,
        window: WindowLevel,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        crate::block_on(self.render_slice_async(slice, window, width, height))
    }

    /// [`Renderer::render_slice`], as a future: the only way in the web
    /// build.
    pub async fn render_slice_async(
        &self,
        slice: &SliceImage,
        window: WindowLevel,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        self.render(slice, window, None, width, height).await
    }

    /// `slice` as a 2D view shows it: window/levelled by `window`, zoomed
    /// and panned by `view`, black outside the slice, drawn at `width` ×
    /// `height` pixels.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_view(
        &self,
        slice: &SliceImage,
        window: WindowLevel,
        view: ViewParams,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        crate::block_on(self.render_view_async(slice, window, view, width, height))
    }

    /// [`Renderer::render_view`], as a future: the only way in the web
    /// build.
    pub async fn render_view_async(
        &self,
        slice: &SliceImage,
        window: WindowLevel,
        view: ViewParams,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        if !view
            .scale
            .iter()
            .all(|scale| scale.is_finite() && *scale > 0.0)
            || !view.pan.iter().all(|pan| pan.is_finite())
        {
            return Err(RenderError::InvalidInput(
                "the view's scale or pan is not a number".into(),
            ));
        }
        self.render(slice, window, Some(view), width, height).await
    }

    /// Draws `slice`, stretched to the output, or as `view` shows it.
    async fn render(
        &self,
        slice: &SliceImage,
        window: WindowLevel,
        view: Option<ViewParams>,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        slice.check()?;
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidInput("the output is empty".into()));
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if width.max(height).max(slice.width).max(slice.height) > limit {
            return Err(RenderError::InvalidInput(format!(
                "larger than the device's {limit} pixels"
            )));
        }

        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let buffer = self.draw(slice, window, view, width, height);
        let out_of_memory = memory.pop().await;
        let invalid = validation.pop().await;
        if let Some(error) = out_of_memory.or(invalid) {
            return Err(RenderError::Render(error.to_string()));
        }
        self.read_back(buffer, width, height).await
    }

    /// The pixels of `buffer`, a readback of `width` × `height` RGBA pixels
    /// in padded rows, once the device has written them.
    pub(crate) async fn read_back(
        &self,
        buffer: wgpu::Buffer,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        let padded_row = padded_bytes_per_row(width);
        let (sender, receiver) = oneshot();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result);
            });
        // On the desktop this runs the copy and the mapping to the end; in
        // the browser it does nothing, and the browser maps the buffer.
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| RenderError::Render(error.to_string()))?;
        receiver
            .await
            .map_err(|error| RenderError::Render(error.to_string()))?;
        let pixels = {
            let view = buffer
                .get_mapped_range(..)
                .map_err(|error| RenderError::Render(error.to_string()))?;
            unpad_rows(&view, width, height, padded_row)
        };
        buffer.unmap();
        Ok(RgbaImage {
            width,
            height,
            pixels,
        })
    }

    /// Records and submits the draw and the copy into a readback buffer,
    /// and gives the buffer.
    fn draw(
        &self,
        slice: &SliceImage,
        window: WindowLevel,
        view: Option<ViewParams>,
        width: u32,
        height: u32,
    ) -> wgpu::Buffer {
        let source = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("slice"),
            size: wgpu::Extent3d {
                width: slice.width,
                height: slice.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: value_format(&slice.samples),
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &slice.texture_bytes(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(slice.width * 4),
                rows_per_image: Some(slice.height),
            },
            wgpu::Extent3d {
                width: slice.width,
                height: slice.height,
                depth_or_array_layers: 1,
            },
        );

        let colormap = match view.map(|view| view.colormap) {
            Some(Colormap::Pet) => 1.0,
            Some(Colormap::Gray) | None => 0.0,
        };
        let (scale, pan, mode) = match view {
            Some(view) => (view.scale, view.pan, 1.0),
            None => ([1.0, 1.0], [0.0, 0.0], 0.0),
        };
        let invert = if view.is_some_and(|view| view.invert) {
            1.0
        } else {
            0.0
        };
        let params: Vec<u8> = [
            window.center,
            window.drawn_width(),
            colormap,
            invert,
            width as f32,
            height as f32,
            scale[1],
            0.0,
            scale[0],
            pan[0],
            pan[1],
            mode,
        ]
        .iter()
        .flat_map(|value| value.to_ne_bytes())
        .collect();
        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("slice params"),
            size: params.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&uniform, 0, &params);

        let source_view = source.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slice"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&source_view),
                },
            ],
        });

        self.encode_pass(&self.pipeline, &bind_group, width, height)
    }

    /// Records and submits one full-screen pass of `pipeline` with
    /// `bind_group` into an RGBA8 target of `width` × `height`, cleared to
    /// transparent black, and its copy into a readback buffer; gives the
    /// buffer.
    pub(crate) fn encode_pass(
        &self,
        pipeline: &wgpu::RenderPipeline,
        bind_group: &wgpu::BindGroup,
        width: u32,
        height: u32,
    ) -> wgpu::Buffer {
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("slice output"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let padded_row = padded_bytes_per_row(width);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("slice readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("slice"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("slice"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            extent,
        );
        self.queue.submit([encoder.finish()]);
        readback
    }
}

/// The sending half of [`oneshot`].
struct Sender<T>(Arc<Mutex<OneshotState<T>>>);

/// The receiving half of [`oneshot`]: a future of the value sent.
struct Receiver<T>(Arc<Mutex<OneshotState<T>>>);

struct OneshotState<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

/// A channel for one value, from a wgpu callback to the future awaiting it.
fn oneshot<T>() -> (Sender<T>, Receiver<T>) {
    let state = Arc::new(Mutex::new(OneshotState {
        value: None,
        waker: None,
    }));
    (Sender(state.clone()), Receiver(state))
}

impl<T> Sender<T> {
    fn send(self, value: T) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.value = Some(value);
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    }
}

impl<T> Future for Receiver<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match state.value.take() {
            Some(value) => Poll::Ready(value),
            None => {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOFT_TISSUE: WindowLevel = WindowLevel {
        center: 40.0,
        width: 400.0,
    };

    fn ramp(width: u32, height: u32) -> SliceImage {
        SliceImage {
            width,
            height,
            samples: Samples::F32((0..width * height).map(|i| i as f32).collect()),
        }
    }

    fn view_at(scale: [f32; 2]) -> ViewParams {
        ViewParams {
            scale,
            pan: [0.0, 0.0],
            colormap: Colormap::Gray,
            invert: false,
        }
    }

    // Story 937: a coarse draw uploads a slice a quarter as wide, one value
    // of each block, the one nearest the block's middle.
    #[test]
    fn a_decimated_slice_is_the_mean_of_each_block() {
        let coarse = ramp(8, 4).decimated(4);
        assert_eq!((coarse.width, coarse.height), (2, 1));
        // Rows of 8: the first block is columns 0 to 3 of rows 0 to 3,
        // whose mean is 13.5; the second, 4 to 7, 17.5.
        assert_eq!(coarse.samples, Samples::F32(vec![13.5, 17.5]));
    }

    // Second review of PR 449: blank pixels are left out of the mean, and a
    // block of them alone stays blank.
    #[test]
    fn blank_pixels_are_left_out_of_the_mean() {
        let mut values = vec![BLANK; 8];
        values[1] = 10.0;
        values[4] = 20.0;
        let slice = SliceImage {
            width: 4,
            height: 2,
            samples: Samples::F32(values),
        };
        assert_eq!(slice.decimated(2).samples, Samples::F32(vec![15.0, BLANK]));
    }

    // Second review of PR 449: a slice that is not a multiple of the
    // factor is shared out equally, 5 pixels as two shares, of the pixels
    // whose centres are in 0 to 2.5 and 2.5 to 5: columns and rows 0 to 1,
    // and 2 to 4. So the coarse slice ends where the slice does.
    #[test]
    fn a_slice_not_a_multiple_of_the_factor_is_shared_out_equally() {
        let coarse = ramp(5, 5).decimated(4);
        assert_eq!((coarse.width, coarse.height), (2, 2));
        // Rows of 5: (0+1+5+6)/4, (2+3+4+7+8+9)/6, and so on.
        assert_eq!(coarse.samples, Samples::F32(vec![3.0, 5.5, 15.5, 18.0]));
        let u16s = SliceImage {
            width: 3,
            height: 1,
            samples: Samples::U16(vec![1, 2, 4]),
        };
        // Shares of 1.5: column 0, then 1 and 2, whose mean 3 is kept.
        assert_eq!(u16s.decimated(2).samples, Samples::U16(vec![1, 3]));
    }

    #[test]
    fn a_factor_of_one_or_none_keeps_the_slice() {
        assert_eq!(ramp(3, 2).decimated(1), ramp(3, 2));
        assert_eq!(ramp(3, 2).decimated(0), ramp(3, 2));
    }

    // As many values as pixels, by the axis drawn finer: a slice drawn at
    // a quarter of a pixel across and a third down keeps every third.
    #[test]
    fn the_decimation_keeps_a_value_for_each_pixel_drawn() {
        assert_eq!(decimation(&view_at([0.25, 1.0 / 3.0])), 3);
        assert_eq!(decimation(&view_at([0.26, 0.26])), 3);
        assert_eq!(decimation(&view_at([0.25, 0.25])), 4);
        assert_eq!(decimation(&view_at([1.0, 0.1])), 1);
        assert_eq!(decimation(&view_at([4.0, 4.0])), 1);
        assert_eq!(decimation(&view_at([f32::NAN, 0.5])), 1);
    }

    // Second review of PR 449: the coarse slice is drawn over the same
    // output pixels as the slice, its right and bottom edges where the
    // slice's are, whether or not the slice is a multiple of the factor,
    // so that overlays, drawn from the slice's geometry, lie on it.
    #[test]
    fn the_decimated_view_draws_the_coarse_slice_edge_to_edge_over_the_slice() {
        for (width, height) in [(64, 64), (65, 63), (510, 300)] {
            let slice = ramp(width, height);
            let view = ViewParams {
                pan: [3.0, -5.0],
                ..view_at([0.25, 0.3])
            };
            let (coarse, coarse_view) = slice.decimated_view(&view).expect("coarser");
            for axis in 0..2 {
                let (size, coarse_size) = [(width, coarse.width), (height, coarse.height)][axis];
                let edge = view.pan[axis] + size as f32 * view.scale[axis];
                let coarse_edge =
                    coarse_view.pan[axis] + coarse_size as f32 * coarse_view.scale[axis];
                assert!(
                    (edge - coarse_edge).abs() < 1e-3,
                    "{width} × {height}, axis {axis}: {coarse_edge}, not {edge}"
                );
            }
        }
    }

    // Each output pixel of the coarse draw shows the value of the share
    // holding the slice pixel the full draw shows there.
    #[test]
    fn the_decimated_view_shows_at_each_pixel_the_share_holding_the_slices() {
        let slice = ramp(65, 63);
        let view = ViewParams {
            pan: [3.0, -5.0],
            ..view_at([0.25, 0.25])
        };
        let (coarse, coarse_view) = slice.decimated_view(&view).expect("coarser");
        assert_eq!((coarse.width, coarse.height), (17, 16));
        for (x, y) in [(3u32, 0u32), (5, 7), (14, 9), (18, 9)] {
            let (cx, cy) = view_to_texel(x, y, &coarse_view, coarse.width, coarse.height)
                .expect("on the coarse slice");
            let (sx, sy) =
                view_to_texel(x, y, &view, slice.width, slice.height).expect("on the slice");
            assert_eq!(
                (cx, cy),
                (
                    sx * coarse.width / slice.width,
                    sy * coarse.height / slice.height
                ),
                "at {x}, {y}"
            );
        }
    }

    #[test]
    fn a_view_with_a_pixel_per_value_is_not_decimated() {
        assert!(ramp(8, 8).decimated_view(&view_at([0.6, 2.0])).is_none());
    }

    #[test]
    fn window_level_maps_the_window_linearly_from_black_to_white() {
        assert_eq!(window_level_unit(-160.0, SOFT_TISSUE), 0.0);
        assert_eq!(window_level_unit(40.0, SOFT_TISSUE), 0.5);
        assert_eq!(window_level_unit(240.0, SOFT_TISSUE), 1.0);
        assert_eq!(window_level_gray(140.0, SOFT_TISSUE), 191);
    }

    #[test]
    fn window_level_is_clamped_at_both_ends() {
        assert_eq!(window_level_unit(-1000.0, SOFT_TISSUE), 0.0);
        assert_eq!(window_level_gray(-1000.0, SOFT_TISSUE), 0);
        assert_eq!(window_level_unit(3000.0, SOFT_TISSUE), 1.0);
        assert_eq!(window_level_gray(3000.0, SOFT_TISSUE), 255);
    }

    #[test]
    fn a_width_below_one_is_drawn_as_one() {
        let narrow = WindowLevel {
            center: 100.0,
            width: 0.0,
        };
        assert_eq!(narrow.drawn_width(), 1.0);
        assert_eq!(window_level_unit(99.0, narrow), 0.0);
        assert_eq!(window_level_unit(100.0, narrow), 0.5);
        assert_eq!(window_level_unit(101.0, narrow), 1.0);
        let nan = WindowLevel {
            center: 0.0,
            width: f32::NAN,
        };
        assert_eq!(nan.drawn_width(), 1.0);
    }

    #[test]
    fn readback_rows_are_padded_to_256_bytes() {
        assert_eq!(padded_bytes_per_row(1), 256);
        assert_eq!(padded_bytes_per_row(64), 256);
        assert_eq!(padded_bytes_per_row(65), 512);
        assert_eq!(padded_bytes_per_row(100), 512);
        assert_eq!(padded_bytes_per_row(128), 512);
    }

    #[test]
    fn unpadding_keeps_each_rows_pixels_and_drops_the_rest() {
        // Two rows of 3 pixels (12 bytes) in rows of 16 bytes.
        let mut data = Vec::new();
        for row in 0..2u8 {
            data.extend((0..12).map(|byte| row * 100 + byte));
            data.extend([0xEE; 4]);
        }
        let pixels = unpad_rows(&data, 3, 2, 16);
        assert_eq!(pixels.len(), 24);
        assert_eq!(&pixels[..12], &(0..12).collect::<Vec<u8>>()[..]);
        assert_eq!(&pixels[12..], &(100..112).collect::<Vec<u8>>()[..]);
        assert!(!pixels.contains(&0xEE));
    }

    #[test]
    fn a_stretched_output_pixel_falls_where_its_centre_maps() {
        // Same size: on each source pixel's centre.
        assert_eq!(
            (0..4)
                .map(|i| stretched_source(i, 4, 4))
                .collect::<Vec<_>>(),
            [0.5, 1.5, 2.5, 3.5]
        );
        // Twice the size: a quarter of a pixel either side of each centre.
        assert_eq!(
            (0..4)
                .map(|i| stretched_source(i, 4, 2))
                .collect::<Vec<_>>(),
            [0.25, 0.75, 1.25, 1.75]
        );
        // Half the size: between every other pair.
        assert_eq!(
            (0..2)
                .map(|i| stretched_source(i, 2, 4))
                .collect::<Vec<_>>(),
            [1.0, 3.0]
        );
    }

    /// [`sample`] of the `width`-wide `values`, row by row.
    fn sample_of(values: &[f32], width: u32, at: [f32; 2]) -> f32 {
        let height = values.len() as u32 / width;
        sample(
            |column, row| values[(row * width + column) as usize],
            width,
            height,
            at,
        )
    }

    // The owner's decision on the Feature's review: a value between pixel
    // centres is interpolated, as the readout's is, never the nearest.
    #[test]
    fn a_value_between_pixel_centres_is_bilinear() {
        // 0 10
        // 20 30
        let values = [0.0, 10.0, 20.0, 30.0];
        // On a centre: its value.
        assert_eq!(sample_of(&values, 2, [0.5, 0.5]), 0.0);
        assert_eq!(sample_of(&values, 2, [1.5, 1.5]), 30.0);
        // Half way between all four centres; a quarter along the top row;
        // three quarters down the left column.
        assert_eq!(sample_of(&values, 2, [1.0, 1.0]), 15.0);
        assert_eq!(sample_of(&values, 2, [0.75, 0.5]), 2.5);
        assert_eq!(sample_of(&values, 2, [0.5, 1.25]), 15.0);
        // Within half a pixel of the edge: the edge pixels' values, as
        // the readout's interpolation takes them.
        assert_eq!(sample_of(&values, 2, [0.1, 0.2]), 0.0);
        assert_eq!(sample_of(&values, 2, [1.9, 0.5]), 10.0);
        assert_eq!(sample_of(&values, 2, [1.0, 1.9]), 25.0);
        // One pixel: its value everywhere.
        assert_eq!(sample_of(&[7.0], 1, [0.9, 0.1]), 7.0);
    }

    // @req-11.22: no value is interpolated across a missing-slice band.
    #[test]
    fn no_value_is_interpolated_across_a_pixel_with_no_data() {
        // A blank middle row, as a reformat's missing-slice band.
        let values = [0.0, 10.0, BLANK, BLANK, 40.0, 50.0];
        // Under a blank pixel: blank, drawn black.
        assert!(is_blank(sample_of(&values, 2, [0.5, 1.5])));
        assert!(is_blank(sample_of(&values, 2, [1.2, 1.9])));
        // Beside one: the pixel under it, not a mix with the band.
        assert_eq!(sample_of(&values, 2, [0.9, 0.9]), 0.0);
        assert_eq!(sample_of(&values, 2, [1.2, 2.1]), 50.0);
        // Away from it: interpolated.
        assert_eq!(sample_of(&values, 2, [1.0, 0.5]), 5.0);
        assert_eq!(sample_of(&values, 2, [1.0, 2.5]), 45.0);
    }

    #[test]
    fn every_series_is_uploaded_as_32_bit_floats() {
        // Image and dose alike, a PET in Bq/ml above float16's 65504
        // included.
        for samples in [
            Samples::U16(vec![0, 4095]),
            Samples::F32(vec![-1024.0, 3071.0]),
            Samples::F32(vec![0.0, 250_000.0]),
            Samples::F32(vec![BLANK, 68.4]),
        ] {
            let format = value_format(&samples);
            assert_eq!(format, wgpu::TextureFormat::R32Float);
            let slice = SliceImage {
                width: 2,
                height: 1,
                samples,
            };
            assert_eq!(
                format.block_copy_size(None),
                Some((slice.texture_bytes().len() / 2) as u32),
                "the bytes uploaded are the format's"
            );
        }
    }

    #[test]
    fn a_view_shows_each_output_pixel_the_slice_pixel_under_it() {
        let view = |scale: f32, pan: [f32; 2]| ViewParams {
            scale: [scale, scale],
            pan,
            colormap: Colormap::Gray,
            invert: false,
        };
        // One to one, not panned: the same pixel.
        let same = view(1.0, [0.0, 0.0]);
        assert_eq!(view_to_texel(3, 2, &same, 4, 4), Some((3, 2)));
        assert_eq!(view_to_texel(4, 0, &same, 4, 4), None, "past the edge");
        // Zoomed 4×, panned 8 px right and 4 down: output pixels 8 to 11
        // show column 0, and those left of 8 and above 4 nothing.
        let zoomed = view(4.0, [8.0, 4.0]);
        assert_eq!(
            (6..14)
                .map(|x| view_to_texel(x, 4, &zoomed, 2, 2).map(|t| t.0))
                .collect::<Vec<_>>(),
            [
                None,
                None,
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                Some(1),
                Some(1)
            ]
        );
        assert_eq!(view_to_texel(8, 3, &zoomed, 2, 2), None);
        assert_eq!(view_to_texel(15, 11, &zoomed, 2, 2), Some((1, 1)));
        assert_eq!(view_to_texel(16, 11, &zoomed, 2, 2), None);
        // Zoomed out: every other pixel.
        let half = view(0.5, [0.0, 0.0]);
        assert_eq!(view_to_texel(1, 0, &half, 8, 8), Some((3, 1)));
        // Pixels twice as tall as wide (rows 2 mm apart, columns 1 mm):
        // drawn at 4 px a millimetre, each pixel is 4 px across and 8 down.
        let millimetres = ViewParams {
            scale: [4.0, 8.0],
            ..view(1.0, [0.0, 0.0])
        };
        assert_eq!(view_to_texel(3, 7, &millimetres, 4, 4), Some((0, 0)));
        assert_eq!(view_to_texel(4, 8, &millimetres, 4, 4), Some((1, 1)));
        assert_eq!(view_to_texel(15, 31, &millimetres, 4, 4), Some((3, 3)));
        assert_eq!(view_to_texel(15, 32, &millimetres, 4, 4), None);
    }

    #[test]
    fn monochrome1_turns_the_ramp_round_and_blank_is_always_black() {
        // MONOCHROME1: the window is the same, in stored values, but its
        // low end is white.
        assert_eq!(shade(-160.0, SOFT_TISSUE, Colormap::Gray, false), [0.0; 3]);
        assert_eq!(shade(-160.0, SOFT_TISSUE, Colormap::Gray, true), [1.0; 3]);
        assert_eq!(shade(240.0, SOFT_TISSUE, Colormap::Gray, true), [0.0; 3]);
        assert_eq!(shade(140.0, SOFT_TISSUE, Colormap::Gray, true), [0.25; 3]);
        // Blank is black in every ramp, turned round or not, even with a
        // window that takes in every value.
        let wide = WindowLevel {
            center: 0.0,
            width: f32::MAX,
        };
        for colormap in [Colormap::Gray, Colormap::Pet] {
            for invert in [false, true] {
                assert_eq!(shade(BLANK, wide, colormap, invert), [0.0; 3]);
            }
        }
        assert!(is_blank(BLANK));
        assert!(!is_blank(-1.0e9));
    }

    #[test]
    fn the_pet_ramp_runs_black_purple_amber_white() {
        let rgb = |unit: f32| colormap_rgb(unit, Colormap::Pet).map(|c| (c * 255.0).round() as u8);
        assert_eq!(rgb(0.0), [0, 0, 0]);
        assert_eq!(rgb(1.0 / 3.0), [0x7A, 0x1F, 0x5C]);
        assert_eq!(rgb(2.0 / 3.0), [0xF2, 0xB3, 0x6B]);
        assert_eq!(rgb(1.0), [255, 255, 255]);
        assert_eq!(rgb(2.0), [255, 255, 255]);
        assert_eq!(rgb(f32::NAN), [0, 0, 0]);
        assert_eq!(colormap_rgb(0.25, Colormap::Gray), [0.25; 3]);
    }

    #[test]
    fn the_test_pattern_ramps_with_a_square_in_the_middle() {
        let slice = SliceImage::test_pattern(64, 64);
        assert_eq!(slice.samples.len(), 64 * 64);
        assert_eq!(slice.samples.value(0), 0.0);
        assert_eq!(slice.samples.value(64 * 64 - 1), 4095.0);
        assert_eq!(slice.samples.value(32 * 64 + 32), 2048.0);
        assert!(slice.check().is_ok());
    }

    #[test]
    fn a_slice_whose_values_do_not_fill_it_is_refused() {
        let slice = SliceImage {
            width: 2,
            height: 2,
            samples: Samples::F32(vec![0.0; 3]),
        };
        assert!(matches!(slice.check(), Err(RenderError::InvalidInput(_))));
        let empty = SliceImage {
            width: 0,
            height: 2,
            samples: Samples::F32(Vec::new()),
        };
        assert!(matches!(empty.check(), Err(RenderError::InvalidInput(_))));
    }

    #[test]
    fn texture_bytes_are_the_values_as_32_bit_floats() {
        let slice = SliceImage {
            width: 2,
            height: 1,
            samples: Samples::U16(vec![1, 65535]),
        };
        let bytes = slice.texture_bytes();
        assert_eq!(&bytes[..4], &1.0f32.to_ne_bytes());
        assert_eq!(&bytes[4..], &65535.0f32.to_ne_bytes());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_oneshot_gives_the_value_sent() {
        let (sender, receiver) = oneshot();
        sender.send(7);
        assert_eq!(crate::block_on_until(receiver, crate::DEADLINE), Ok(7));
    }

    /// A future that counts its polls, and is ready once `ready` is set.
    #[cfg(not(target_arch = "wasm32"))]
    struct Counted {
        polls: Arc<std::sync::atomic::AtomicU32>,
        ready: Arc<Mutex<OneshotState<()>>>,
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl Future for Counted {
        type Output = ();

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            self.polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Pin::new(&mut Receiver(self.ready.clone())).poll(cx)
        }
    }

    // Second review of PR 449: blocking on a device's answer sleeps until
    // the answer wakes it, rather than polling in a loop; a future that
    // never wakes it is polled every REPOLL, not thousands of times.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn blocking_on_a_future_sleeps_until_it_is_woken() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let polls = Arc::new(AtomicU32::new(0));
        let (sender, receiver) = oneshot::<()>();
        let answer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            sender.send(());
        });
        let future = Counted {
            polls: polls.clone(),
            ready: receiver.0,
        };
        assert_eq!(crate::block_on_until(future, crate::DEADLINE), Ok(()));
        answer.join().expect("the answer is sent");
        // Once, then every 10 ms at most until woken at 100 ms.
        let woken = polls.load(Ordering::SeqCst);
        assert!((2..=13).contains(&woken), "{woken} polls");
        polls.store(0, Ordering::SeqCst);
        let never = Counted {
            polls: polls.clone(),
            ready: oneshot::<()>().1.0,
        };
        let deadline = std::time::Duration::from_millis(50);
        assert!(crate::block_on_until(never, deadline).is_err());
        let polled = polls.load(Ordering::SeqCst);
        assert!((2..=7).contains(&polled), "{polled} polls");
    }

    // PR 411's review: a device that never answers fails the call once the
    // deadline has passed, rather than holding the window for ever.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_future_that_is_never_ready_fails_at_the_deadline() {
        let deadline = std::time::Duration::from_millis(50);
        let started = std::time::Instant::now();
        let result = crate::block_on_until(std::future::pending::<()>(), deadline);
        assert!(matches!(result, Err(RenderError::Render(_))), "{result:?}");
        assert!(started.elapsed() >= deadline);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let failed: Result<(), RenderError> =
            crate::block_on(async { Err(RenderError::Render("lost".into())) });
        assert_eq!(failed, Err(RenderError::Render("lost".into())));
    }
}
