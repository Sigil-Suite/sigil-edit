// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The beam's-eye view's DRR (`src/drr.rs`): each output pixel's ray from
// the source, in perspective, through the point of the isocentre's plane
// under the pixel, `count` samples `step` mm of depth apart from depth
// `near`. Each sample's value is trilinear between the eight voxels around
// it (`sample_volume`, from `volume_sample.wgsl`, which comes before this
// file in the module), never across a blank one, which adds nothing. A
// sample's weight is its HU's place in the window, 0 to 1; the weights
// times the path each sample stands for make the ray's integral, in mm,
// and the grey is `1 − exp(−gain × integral)` plus the brightness's offset,
// 0 to 1. A ray that meets no value is transparent. `drr_pixel` and
// `drr_grey` in Rust work the same, the tests' reference: keep the two in
// step.

struct Params {
    // The source, in voxels.
    source: vec4<f32>,
    // The isocentre plane's point at the output's top-left corner (pixel
    // coordinates 0, 0), in voxels.
    base: vec4<f32>,
    // One output pixel to the right, and down, along the plane, in voxels.
    across: vec4<f32>,
    down: vec4<f32>,
    // The plane in its own mm from the isocentre: X at the left edge, X per
    // pixel, Y at the top edge, Y per pixel.
    plane: vec4<f32>,
    // The first sample's depth less half a step (`near`), the step, the
    // samples, and the Source-Axis Distance, in mm.
    ray: vec4<f32>,
    // The HU window's minimum and maximum, the gain per mm, the offset.
    tone: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var volume: texture_3d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let source = params.source.xyz;
    let on_plane = params.base.xyz + params.across.xyz * position.x + params.down.xyz * position.y;
    let sad = params.ray.w;
    // One mm of depth along this pixel's ray, in voxels.
    let per_mm = (on_plane - source) / sad;
    let u = params.plane.x + params.plane.y * position.x;
    let v = params.plane.z + params.plane.w * position.y;
    let path = params.ray.y * sqrt(1.0 + (u * u + v * v) / (sad * sad));
    let count = u32(params.ray.z);
    let span = params.tone.y - params.tone.x;
    var sum = 0.0;
    var taken = 0u;
    for (var k = 0u; k < count; k = k + 1u) {
        let depth = params.ray.x + (f32(k) + 0.5) * params.ray.y;
        let value = sample_volume(source + per_mm * depth);
        if value <= BLANK_BELOW {
            continue;
        }
        sum = sum + clamp((value - params.tone.x) / span, 0.0, 1.0);
        taken = taken + 1u;
    }
    if taken == 0u {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let integral = sum * path;
    let grey = clamp(1.0 - exp(-params.tone.z * integral) + params.tone.w, 0.0, 1.0);
    return vec4<f32>(grey, grey, grey, 1.0);
}
