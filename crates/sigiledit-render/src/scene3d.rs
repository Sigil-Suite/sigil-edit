// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D view's drawing (SE-76): the volume's slab on the GPU, and the
//! scene over it on the CPU.
//!
//! - [`VolumeTexture`]: a series' values on a regular grid
//!   ([`VolumeData`]), uploaded once as an `r32float` 3D texture, read with
//!   `textureLoad` and interpolated by hand, as the slices are
//!   ([`crate::value_format`]): it needs no filterable format, so it works
//!   on WebGPU, and no value is rounded to 16 bits, so a PET above 65504
//!   is exact. The DRR (SE-79) reuses it.
//! - [`Renderer::render_slab`]: each output pixel's orthographic ray
//!   through the texture ([`SlabParams`]), sampled trilinearly, never
//!   across a blank voxel, its largest, smallest or mean value
//!   window/levelled as a slice is (`scene3d.wgsl`). A ray that meets no
//!   value is transparent. [`slab_pixel`] works the same on the CPU, the
//!   tests' reference: keep the two in step.
//! - [`composite_scene`]: the 3D view's image: its background
//!   ([`BACKGROUND_3D`], in both themes), the slab image, if any, then the
//!   scene over it, the slab a backdrop with no part in the depth order:
//!   the translucent triangles (the slice plane, surfaces) back to front,
//!   the lines (the box, contours, beams), the isocentres, and the
//!   orientation figure in its ring. It needs no GPU, so with no adapter
//!   the 3D view still draws all but the slab.

use crate::offscreen::{
    Colormap, RenderError, Renderer, RgbaImage, WindowLevel, colormap_rgb, window_level_unit,
};
use crate::overlay::{Polyline, blend, distance_to_segment, draw_polyline, ink};

/// The 3D view's background, in both themes: #06070A.
pub const BACKGROUND_3D: [u8; 3] = [0x06, 0x07, 0x0A];

/// The largest 3D texture asked of a device: WebGPU's default.
pub const TEXTURE_3D_LIMIT: u32 = 2048;

/// Values at or below this are blank.
const BLANK_BELOW: f32 = -1.0e38;

/// A volume's values on a regular grid, column fastest, then row, then
/// plane; [`crate::BLANK`] where there is no data.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeData {
    /// Columns, rows and planes.
    pub size: [u32; 3],
    /// The values.
    pub values: Vec<f32>,
}

impl VolumeData {
    /// The value at voxel `column`, `row`, `plane`.
    fn value(&self, column: u32, row: u32, plane: u32) -> f32 {
        let [columns, rows, _] = self.size;
        self.values[((plane * rows + row) * columns + column) as usize]
    }

    /// Why it cannot be uploaded, if it cannot.
    #[cfg(test)]
    fn check(&self, limit: u32) -> Result<(), RenderError> {
        check_volume(self.size, &self.values, limit)
    }
}

/// Why `values`, a volume of `size` columns, rows and planes, cannot be
/// uploaded to a device that takes `limit` voxels a side, if they cannot.
fn check_volume(size: [u32; 3], values: &[f32], limit: u32) -> Result<(), RenderError> {
    if size.contains(&0) {
        return Err(RenderError::InvalidInput("the volume is empty".into()));
    }
    let expected = size.iter().map(|n| *n as usize).product::<usize>();
    if values.len() != expected {
        return Err(RenderError::InvalidInput(format!(
            "{} values for {:?} voxels",
            values.len(),
            size
        )));
    }
    if size.iter().any(|n| *n > limit) {
        return Err(RenderError::InvalidInput(format!(
            "larger than the device's {limit} voxels"
        )));
    }
    Ok(())
}

/// A volume uploaded to a renderer's device: see the module description.
#[derive(Debug)]
pub struct VolumeTexture {
    size: [u32; 3],
    view: wgpu::TextureView,
}

impl VolumeTexture {
    /// Its columns, rows and planes.
    pub fn size(&self) -> [u32; 3] {
        self.size
    }
}

/// How a slab's values make one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Projection {
    /// The largest.
    #[default]
    Mip,
    /// The smallest.
    MinIp,
    /// The mean.
    Average,
}

impl Projection {
    fn index(self) -> f32 {
        match self {
            Projection::Mip => 0.0,
            Projection::MinIp => 1.0,
            Projection::Average => 2.0,
        }
    }
}

/// Each output pixel's ray through a [`VolumeTexture`], in its voxels
/// (centres at whole numbers): the pixel at `x`, `y` (its centre at `x +
/// ½`, `y + ½`) starts at `base + across × (x + ½) + down × (y + ½)`, and
/// takes `count` samples at depths `near + (k + ½) × step` mm, each
/// `along` per mm deeper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlabParams {
    /// The output's top-left corner, in voxels.
    pub base: [f32; 3],
    /// One output pixel right.
    pub across: [f32; 3],
    /// One output pixel down.
    pub down: [f32; 3],
    /// One mm deeper.
    pub along: [f32; 3],
    /// The near end of the slab, in mm.
    pub near: f32,
    /// The step between samples, in mm.
    pub step: f32,
    /// The samples.
    pub count: u32,
    /// How they make one value.
    pub projection: Projection,
    /// The 3D view's own window/level.
    pub window: WindowLevel,
    /// The colours.
    pub colormap: Colormap,
    /// Whether the ramp is turned round (MONOCHROME1).
    pub invert: bool,
}

/// The value at `at`, in voxels, of `volume`: see `volume_sample.wgsl`'s
/// `sample_volume`, which works the same.
pub fn sample_volume(volume: &VolumeData, at: [f32; 3]) -> f32 {
    let size = volume.size.map(|n| n as f32);
    if (0..3).any(|i| at[i] < -0.5 || at[i] >= size[i] - 0.5) {
        return crate::BLANK;
    }
    let last = volume.size.map(|n| n.saturating_sub(1));
    let nearest: [u32; 3] =
        std::array::from_fn(|i| ((at[i] + 0.5).floor().max(0.0) as u32).min(last[i]));
    let under = volume.value(nearest[0], nearest[1], nearest[2]);
    if under <= BLANK_BELOW {
        return under;
    }
    let between: [f32; 3] = std::array::from_fn(|i| at[i].clamp(0.0, last[i] as f32));
    let low: [u32; 3] = std::array::from_fn(|i| between[i].floor() as u32);
    let t: [f32; 3] = std::array::from_fn(|i| between[i] - low[i] as f32);
    let high: [u32; 3] = std::array::from_fn(|i| {
        if t[i] > 0.0 {
            (low[i] + 1).min(last[i])
        } else {
            low[i]
        }
    });
    let pick = |bit: usize, axis: usize| if bit == 0 { low[axis] } else { high[axis] };
    let corners: [f32; 8] = std::array::from_fn(|corner| {
        volume.value(
            pick(corner & 1, 0),
            pick((corner >> 1) & 1, 1),
            pick((corner >> 2) & 1, 2),
        )
    });
    if corners.iter().any(|v| *v <= BLANK_BELOW) {
        return under;
    }
    let mix = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    let front = mix(
        mix(corners[0], corners[1], t[0]),
        mix(corners[2], corners[3], t[0]),
        t[1],
    );
    let back = mix(
        mix(corners[4], corners[5], t[0]),
        mix(corners[6], corners[7], t[0]),
        t[1],
    );
    mix(front, back, t[2])
}

/// The value the pixel at `x`, `y` draws of `volume` by `params`, before
/// it is window/levelled; `None` where its ray meets no value. The shader
/// (`scene3d.wgsl`) works the same.
pub fn slab_pixel(volume: &VolumeData, params: &SlabParams, x: u32, y: u32) -> Option<f32> {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let start: [f32; 3] =
        std::array::from_fn(|i| params.base[i] + params.across[i] * px + params.down[i] * py);
    let (mut best, mut sum, mut taken) = (0.0f32, 0.0f32, 0u32);
    for k in 0..params.count {
        let depth = params.near + (k as f32 + 0.5) * params.step;
        let at: [f32; 3] = std::array::from_fn(|i| start[i] + params.along[i] * depth);
        let value = sample_volume(volume, at);
        if value <= BLANK_BELOW {
            continue;
        }
        let better = match params.projection {
            Projection::Mip => value > best,
            Projection::MinIp => value < best,
            Projection::Average => false,
        };
        if taken == 0 || better {
            best = value;
        }
        sum += value;
        taken += 1;
    }
    match (taken, params.projection) {
        (0, _) => None,
        (_, Projection::Average) => Some(sum / taken as f32),
        _ => Some(best),
    }
}

/// The colour the pixel at `x`, `y` is drawn in, each channel 0 to 1, as
/// the shader draws it; `None` where it is transparent.
pub fn slab_colour(volume: &VolumeData, params: &SlabParams, x: u32, y: u32) -> Option<[f32; 3]> {
    let value = slab_pixel(volume, params, x, y)?;
    let unit = window_level_unit(value, params.window);
    Some(colormap_rgb(
        if params.invert { 1.0 - unit } else { unit },
        params.colormap,
    ))
}

/// The slab's pipeline and bind group layout, on `device`, drawing into
/// `format`.
pub(crate) fn slab_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    volume_pipeline(
        device,
        format,
        "slab",
        concat!(
            include_str!("volume_sample.wgsl"),
            include_str!("scene3d.wgsl")
        ),
    )
}

/// A pipeline that draws a full-screen triangle with the WGSL `source`
/// (its `vs_main` and `fs_main`) into `format`, and its bind group layout:
/// a uniform buffer at binding 0 and a [`VolumeTexture`] at binding 1, each
/// for the fragment stage. The slab's and the DRR's (`crate::drr`).
pub(crate) fn volume_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    label: &str,
    source: &str,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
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
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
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
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, layout)
}

/// A uniform buffer holding `values`, and a bind group of it and `volume`
/// for a pipeline of [`volume_pipeline`]'s with `layout`.
pub(crate) fn volume_bind_group(
    renderer: &Renderer,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    values: &[[f32; 4]],
    volume: &VolumeTexture,
) -> wgpu::BindGroup {
    let uniform: Vec<u8> = values
        .iter()
        .flatten()
        .flat_map(|value| value.to_ne_bytes())
        .collect();
    let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: uniform.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    renderer.queue.write_buffer(&buffer, 0, &uniform);
    renderer
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&volume.view),
                },
            ],
        })
}

impl Renderer {
    /// The largest 3D texture this renderer's device takes, along each
    /// axis: what a volume is decimated to fit.
    pub fn max_volume_size(&self) -> u32 {
        self.device.limits().max_texture_dimension_3d
    }

    /// Uploads `volume` as a 3D texture for [`Renderer::render_slab`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn upload_volume(&self, volume: &VolumeData) -> Result<VolumeTexture, RenderError> {
        self.upload_volume_values(volume.size, &volume.values)
    }

    /// [`Renderer::upload_volume`] of `values` where the caller keeps them,
    /// `size` columns, rows and planes of them, column fastest, then row,
    /// then plane: a large volume is uploaded without a copy of its values
    /// made to hand it over.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn upload_volume_values(
        &self,
        size: [u32; 3],
        values: &[f32],
    ) -> Result<VolumeTexture, RenderError> {
        crate::block_on(self.upload_volume_values_async(size, values))
    }

    /// [`Renderer::upload_volume_values`], as a future: the only way in the
    /// web build. The texture is made and written inside error scopes, so a
    /// device that refuses it gives its reason here (bug 1057) rather than
    /// to the uncaptured-error handler, which drops it, and a slab drawn
    /// from it later failing with no word of why.
    pub async fn upload_volume_values_async(
        &self,
        size: [u32; 3],
        values: &[f32],
    ) -> Result<VolumeTexture, RenderError> {
        check_volume(size, values, self.max_volume_size())?;
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let texture = self.write_volume(size, values);
        let out_of_memory = memory.pop().await;
        let invalid = validation.pop().await;
        match out_of_memory.or(invalid) {
            Some(error) => Err(RenderError::Render(error.to_string())),
            None => Ok(texture),
        }
    }

    /// Makes the 3D texture of `values`, `size` columns, rows and planes of
    /// them, and writes them to it.
    fn write_volume(&self, size: [u32; 3], values: &[f32]) -> VolumeTexture {
        let [width, height, depth] = size;
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: depth,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("volume"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            extent,
        );
        VolumeTexture {
            size,
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        }
    }

    /// The slab of `volume` as `params` say, drawn at `width` × `height`:
    /// see the module description.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_slab(
        &self,
        volume: &VolumeTexture,
        params: &SlabParams,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        crate::block_on(self.render_slab_async(volume, params, width, height))
    }

    /// [`Renderer::render_slab`], as a future: the only way in the web
    /// build.
    pub async fn render_slab_async(
        &self,
        volume: &VolumeTexture,
        params: &SlabParams,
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
        let numbers = [
            params.base,
            params.across,
            params.down,
            params.along,
            [params.near, params.step, params.count as f32],
        ];
        if numbers.iter().flatten().any(|n| !n.is_finite()) {
            return Err(RenderError::InvalidInput(
                "the slab's ray is not a number".into(),
            ));
        }
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let buffer = self.draw_slab(volume, params, width, height);
        let out_of_memory = memory.pop().await;
        let invalid = validation.pop().await;
        if let Some(error) = out_of_memory.or(invalid) {
            return Err(RenderError::Render(error.to_string()));
        }
        self.read_back(buffer, width, height).await
    }

    fn draw_slab(
        &self,
        volume: &VolumeTexture,
        params: &SlabParams,
        width: u32,
        height: u32,
    ) -> wgpu::Buffer {
        let vec4 = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
        let colormap = match params.colormap {
            Colormap::Gray => 0.0,
            Colormap::Pet => 1.0,
        };
        let values = [
            vec4(params.base),
            vec4(params.across),
            vec4(params.down),
            vec4(params.along),
            [
                params.near,
                params.step,
                params.count as f32,
                params.projection.index(),
            ],
            [
                params.window.center,
                params.window.drawn_width(),
                colormap,
                if params.invert { 1.0 } else { 0.0 },
            ],
        ];
        let bind_group = volume_bind_group(self, &self.slab_layout, "slab", &values, volume);
        self.encode_pass(&self.slab_pipeline, &bind_group, width, height)
    }
}

/// A triangle of the 3D scene, on screen, in pixels: a surface's, or the
/// slice plane's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    /// Its corners.
    pub corners: [(f32, f32); 3],
    /// Its depth: larger is further.
    pub depth: f32,
    /// Its colour, already lit, and its alpha.
    pub colour: [u8; 4],
}

/// A disc swept from `a` to `b`, on screen, in pixels: an isocentre's dot,
/// or a part of the orientation figure. A pixel is in it when its centre is
/// within `radius` of the segment; the outer `outline_width` of it takes
/// the outline colour, an outline thinner than a pixel drawn a pixel wide
/// over the fill, as faint as it is thin ([`ink`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    /// One end.
    pub a: (f32, f32),
    /// The other.
    pub b: (f32, f32),
    /// Its radius.
    pub radius: f32,
    /// Its depth: larger is further.
    pub depth: f32,
    /// Its fill.
    pub fill: [u8; 4],
    /// Its outline; alpha 0 draws none.
    pub outline: [u8; 4],
    /// The outline's width.
    pub outline_width: f32,
}

/// What the 3D view draws over the slab, on screen: see
/// [`composite_scene`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// The translucent triangles: the slice plane and surfaces.
    pub triangles: Vec<Triangle>,
    /// The lines, in drawing order: the box, the plane's outline, contours,
    /// beams.
    pub lines: Vec<Polyline>,
    /// The isocentres.
    pub dots: Vec<Capsule>,
    /// The orientation figure's ring.
    pub ring: Option<Polyline>,
    /// The orientation figure's parts.
    pub figure: Vec<Capsule>,
}

/// The 3D view's image of `width` × `height`: see the module description.
/// `slab`, when given, is laid on the background where it is not
/// transparent; an image of another size is left out.
pub fn composite_scene(
    width: u32,
    height: u32,
    slab: Option<&RgbaImage>,
    scene: &Scene,
) -> RgbaImage {
    let [r, g, b] = BACKGROUND_3D;
    let mut image = RgbaImage {
        width,
        height,
        pixels: [r, g, b, 255].repeat(width as usize * height as usize),
    };
    if let Some(slab) = slab.filter(|slab| slab.width == width && slab.height == height) {
        for (out, from) in image.pixels.chunks_mut(4).zip(slab.pixels.chunks(4)) {
            if from[3] > 0 {
                blend_pixel(out, [from[0], from[1], from[2], from[3]]);
            }
        }
    }
    let mut triangles: Vec<&Triangle> = scene.triangles.iter().collect();
    triangles.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    for triangle in triangles {
        fill_triangle(&mut image, triangle);
    }
    draw_marks(&mut image, scene);
    image
}

/// Draws over `image` what `scene` draws after its triangles: the lines,
/// the isocentres, and the orientation figure in its ring. Over a
/// see-through image, they are laid apart from the rest: a coarse draw of
/// a resize draws them at full size over its stretched image, so that they
/// stay as thin and as solid as at full size (story 937).
pub fn draw_marks(image: &mut RgbaImage, scene: &Scene) {
    for line in &scene.lines {
        draw_polyline(image, line);
    }
    let mut dots: Vec<&Capsule> = scene.dots.iter().collect();
    dots.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    for dot in dots {
        fill_capsule(image, dot);
    }
    if let Some(ring) = &scene.ring {
        draw_polyline(image, ring);
    }
    let mut parts: Vec<&Capsule> = scene.figure.iter().collect();
    parts.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    for part in parts {
        fill_capsule(image, part);
    }
}

/// Blends `colour` over one pixel by its alpha.
fn blend_pixel(pixel: &mut [u8], colour: [u8; 4]) {
    let alpha = u32::from(colour[3]);
    for channel in 0..3 {
        let over = u32::from(colour[channel]);
        let under = u32::from(pixel[channel]);
        pixel[channel] = ((over * alpha + under * (255 - alpha) + 127) / 255) as u8;
    }
    pixel[3] = 255;
}

/// Fills `triangle` over `image`, each pixel whose centre is inside it
/// once, blended by its alpha; what lies outside the image is left out. A
/// centre on an edge two triangles share is in one of them only, so a
/// translucent fill is not darker along it.
fn fill_triangle(image: &mut RgbaImage, triangle: &Triangle) {
    let [a, mut b, mut c] = triangle.corners;
    if [a, b, c]
        .iter()
        .any(|(x, y)| !x.is_finite() || !y.is_finite())
    {
        return;
    }
    let edge = |p: (f32, f32), q: (f32, f32), x: f32, y: f32| {
        (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0)
    };
    let mut area = edge(a, b, c.0, c.1);
    if area == 0.0 {
        return;
    }
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        area = -area;
    }
    debug_assert!(area > 0.0);
    // Which edges own the centres on them: one way along a shared edge.
    let owns = |p: (f32, f32), q: (f32, f32)| {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        dy > 0.0 || (dy == 0.0 && dx < 0.0)
    };
    let edges = [(b, c), (c, a), (a, b)];
    let low_x = a.0.min(b.0).min(c.0).floor().max(0.0);
    let high_x = a.0.max(b.0).max(c.0).ceil().min(image.width as f32);
    let low_y = a.1.min(b.1).min(c.1).floor().max(0.0);
    let high_y = a.1.max(b.1).max(c.1).ceil().min(image.height as f32);
    if low_x >= high_x || low_y >= high_y {
        return;
    }
    for y in low_y as u32..high_y as u32 {
        for x in low_x as u32..high_x as u32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let inside = edges.iter().all(|(p, q)| {
                let w = edge(*p, *q, px, py);
                w > 0.0 || (w == 0.0 && owns(*p, *q))
            });
            if inside {
                blend(image, x, y, triangle.colour);
            }
        }
    }
}

/// Fills `capsule` over `image`, its outline over its outer edge.
fn fill_capsule(image: &mut RgbaImage, capsule: &Capsule) {
    let Capsule {
        a,
        b,
        radius,
        fill,
        outline,
        outline_width,
        ..
    } = *capsule;
    if !radius.is_finite() || radius <= 0.0 || [a.0, a.1, b.0, b.1].iter().any(|v| !v.is_finite()) {
        return;
    }
    // An outline thinner than a pixel is a pixel wide and faint, over the
    // fill.
    let (band, faint) = if outline_width > 0.0 && outline_width < 1.0 {
        (1.0, Some(ink(outline, outline_width)))
    } else {
        (outline_width.max(0.0), None)
    };
    let low_x = (a.0.min(b.0) - radius - 1.0).floor().max(0.0);
    let high_x = (a.0.max(b.0) + radius + 1.0).ceil().min(image.width as f32);
    let low_y = (a.1.min(b.1) - radius - 1.0).floor().max(0.0);
    let high_y = (a.1.max(b.1) + radius + 1.0)
        .ceil()
        .min(image.height as f32);
    if low_x >= high_x || low_y >= high_y {
        return;
    }
    for y in low_y as u32..high_y as u32 {
        for x in low_x as u32..high_x as u32 {
            let distance = distance_to_segment((x as f32 + 0.5, y as f32 + 0.5), a, b);
            if distance > radius {
                continue;
            }
            if outline[3] > 0 && distance > radius - band {
                match faint {
                    Some(faint) => {
                        blend(image, x, y, fill);
                        blend(image, x, y, faint);
                    }
                    None => blend(image, x, y, outline),
                }
            } else {
                blend(image, x, y, fill);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * image.width + x) * 4) as usize;
        image.pixels[i..i + 4].try_into().unwrap()
    }

    fn square(depth: f32, colour: [u8; 4]) -> [Triangle; 2] {
        let (a, b, c, d) = ((2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0));
        [
            Triangle {
                corners: [a, b, c],
                depth,
                colour,
            },
            Triangle {
                corners: [a, c, d],
                depth,
                colour,
            },
        ]
    }

    #[test]
    fn the_background_is_the_3d_viewports_and_the_slab_lies_on_it() {
        let image = composite_scene(4, 3, None, &Scene::default());
        assert_eq!(at(&image, 0, 0), [0x06, 0x07, 0x0A, 255]);
        // A transparent slab pixel shows the background; an opaque one is
        // laid on it.
        let mut slab = RgbaImage {
            width: 4,
            height: 3,
            pixels: vec![0; 48],
        };
        slab.pixels[0..4].copy_from_slice(&[200, 200, 200, 255]);
        let image = composite_scene(4, 3, Some(&slab), &Scene::default());
        assert_eq!(at(&image, 0, 0), [200, 200, 200, 255]);
        assert_eq!(at(&image, 1, 0), [0x06, 0x07, 0x0A, 255]);
        // A slab of another size is left out.
        let image = composite_scene(5, 3, Some(&slab), &Scene::default());
        assert_eq!(at(&image, 0, 0), [0x06, 0x07, 0x0A, 255]);
    }

    // Z-order: the nearer triangle is drawn over the further, whatever
    // their order in the scene.
    #[test]
    fn triangles_are_drawn_back_to_front() {
        let near = square(-1.0, [255, 0, 0, 255]);
        let far = square(5.0, [0, 0, 255, 255]);
        for triangles in [[near, far].concat(), [far, near].concat()] {
            let scene = Scene {
                triangles,
                ..Scene::default()
            };
            let image = composite_scene(10, 10, None, &scene);
            assert_eq!(at(&image, 5, 5), [255, 0, 0, 255]);
            assert_eq!(at(&image, 0, 0)[..3], BACKGROUND_3D);
        }
    }

    #[test]
    fn a_translucent_triangle_blends_with_what_is_under_it() {
        let mut slab = RgbaImage {
            width: 10,
            height: 10,
            pixels: [100, 100, 100, 255].repeat(100),
        };
        slab.pixels[0] = 100;
        let scene = Scene {
            triangles: square(0.0, [200, 0, 0, 128]).to_vec(),
            ..Scene::default()
        };
        let image = composite_scene(10, 10, Some(&slab), &scene);
        let pixel = at(&image, 5, 5);
        assert!((149..=151).contains(&pixel[0]), "{pixel:?}");
        assert!((49..=51).contains(&pixel[1]), "{pixel:?}");
        // Each pixel once: the two halves' shared edge is not darker.
        assert_eq!(at(&image, 5, 5), at(&image, 4, 6));
    }

    #[test]
    fn what_lies_outside_the_image_is_clipped() {
        let scene = Scene {
            triangles: vec![Triangle {
                corners: [(-50.0, -50.0), (60.0, -50.0), (-50.0, 60.0)],
                depth: 0.0,
                colour: [0, 255, 0, 255],
            }],
            dots: vec![Capsule {
                a: (100.0, 100.0),
                b: (100.0, 100.0),
                radius: 5.0,
                depth: 0.0,
                fill: [255, 255, 255, 255],
                outline: [0; 4],
                outline_width: 0.0,
            }],
            lines: vec![Polyline {
                points: vec![(-100.0, 5.0), (100.0, 5.0)],
                closed: false,
                width: 1.0,
                colour: [255, 0, 255, 255],
            }],
            ..Scene::default()
        };
        let image = composite_scene(10, 10, None, &scene);
        assert_eq!(at(&image, 0, 0), [0, 255, 0, 255]);
        assert_eq!(at(&image, 9, 5), [255, 0, 255, 255]);
        assert_eq!(at(&image, 9, 9)[..3], BACKGROUND_3D);
        // A triangle with a corner that is not a number draws nothing.
        let broken = Scene {
            triangles: vec![Triangle {
                corners: [(f32::NAN, 0.0), (5.0, 0.0), (0.0, 5.0)],
                depth: 0.0,
                colour: [0, 255, 0, 255],
            }],
            ..Scene::default()
        };
        assert_eq!(
            at(&composite_scene(10, 10, None, &broken), 1, 1)[..3],
            BACKGROUND_3D
        );
    }

    #[test]
    fn a_capsule_is_filled_and_outlined_and_the_figure_is_on_top() {
        let part = Capsule {
            a: (10.0, 10.0),
            b: (20.0, 10.0),
            radius: 4.0,
            depth: 0.0,
            fill: [0xA9, 0x60, 0xA9, 255],
            outline: [0x1A, 0x10, 0x1E, 255],
            outline_width: 1.0,
        };
        let scene = Scene {
            lines: vec![Polyline {
                points: vec![(0.0, 10.5), (30.0, 10.5)],
                closed: false,
                width: 1.0,
                colour: [255, 0, 0, 255],
            }],
            figure: vec![part],
            ..Scene::default()
        };
        let image = composite_scene(30, 20, None, &scene);
        assert_eq!(at(&image, 15, 10), [0xA9, 0x60, 0xA9, 255], "over the line");
        assert_eq!(at(&image, 15, 13), [0x1A, 0x10, 0x1E, 255], "its outline");
        assert_eq!(at(&image, 15, 16)[..3], BACKGROUND_3D);
        assert_eq!(at(&image, 2, 10), [255, 0, 0, 255]);
    }

    // Second review of PR 449: the figure drawn coarse, at a quarter of its
    // pixels, has an outline a quarter of a pixel wide, which fell between
    // the pixels' centres and was not drawn. It is drawn a pixel wide, a
    // quarter as strong, over the fill.
    #[test]
    fn an_outline_thinner_than_a_pixel_is_drawn_faint_over_the_fill() {
        let part = Capsule {
            a: (10.0, 10.0),
            b: (20.0, 10.0),
            radius: 4.0,
            depth: 0.0,
            fill: [200, 200, 200, 255],
            outline: [0, 0, 0, 255],
            outline_width: 0.25,
        };
        let scene = Scene {
            figure: vec![part],
            ..Scene::default()
        };
        let image = composite_scene(30, 20, None, &scene);
        // Row 13's centre is 3.5 from the axis: in the outer pixel.
        assert_eq!(
            at(&image, 15, 13),
            [150, 150, 150, 255],
            "its faint outline"
        );
        assert_eq!(at(&image, 15, 12), [200, 200, 200, 255], "its fill");
    }

    fn ramp() -> VolumeData {
        VolumeData {
            size: [2, 1, 4],
            values: [0.0, 10.0, crate::BLANK, 70_000.0]
                .iter()
                .flat_map(|v| [*v; 2])
                .collect(),
        }
    }

    fn params(projection: Projection) -> SlabParams {
        // A 1 × 1 output whose pixel looks down the planes at column 0.5.
        SlabParams {
            base: [0.0, 0.0, 0.0],
            across: [0.0; 3],
            down: [0.0; 3],
            along: [0.0, 0.0, 1.0],
            near: -0.5,
            step: 1.0,
            count: 4,
            projection,
            window: WindowLevel {
                center: 0.0,
                width: 20.0,
            },
            colormap: Colormap::Gray,
            invert: false,
        }
    }

    // The shader's reference: MIP, MinIP and Average skip a blank, and a
    // PET-range value is kept exact.
    #[test]
    fn the_cpu_slab_takes_the_largest_smallest_or_mean_never_a_blank() {
        let volume = ramp();
        assert_eq!(
            slab_pixel(&volume, &params(Projection::Mip), 0, 0),
            Some(70_000.0)
        );
        assert_eq!(
            slab_pixel(&volume, &params(Projection::MinIp), 0, 0),
            Some(0.0)
        );
        let mean = slab_pixel(&volume, &params(Projection::Average), 0, 0).unwrap();
        assert!((mean - 70_010.0 / 3.0).abs() < 0.01);
        // Between two planes beside the blank: the nearest voxel's value.
        assert_eq!(sample_volume(&volume, [0.5, 0.0, 1.4]), 10.0);
        assert!(sample_volume(&volume, [0.5, 0.0, 1.6]) <= BLANK_BELOW);
        // Missing the volume: transparent.
        let mut away = params(Projection::Mip);
        away.base = [10.0, 0.0, 0.0];
        assert_eq!(slab_pixel(&volume, &away, 0, 0), None);
        assert_eq!(slab_colour(&volume, &away, 0, 0), None);
        // Window/levelled as a slice is: MinIP's 0 is mid-grey.
        assert_eq!(
            slab_colour(&volume, &params(Projection::MinIp), 0, 0),
            Some([0.5; 3])
        );
    }

    #[test]
    fn a_volume_that_does_not_fill_its_size_is_refused() {
        let mut volume = ramp();
        assert!(volume.check(2048).is_ok());
        assert!(volume.check(3).is_err(), "past the device's limit");
        volume.values.pop();
        assert!(volume.check(2048).is_err());
        volume.size = [0, 1, 1];
        assert!(volume.check(2048).is_err());
    }
}
