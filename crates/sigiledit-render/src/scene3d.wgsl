// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The 3D view's slab (`src/scene3d.rs`): each output pixel's orthographic
// ray through the volume, from depth `near`, `count` samples `step` mm
// apart, each sample's value trilinear between the eight voxels around it
// (`sample_volume`), never across a blank one, then the largest (MIP), the
// smallest (MinIP) or the mean (Average), window/levelled as a slice is
// (`slice.wgsl`). A ray that meets no value is transparent, so the 3D
// view's background shows. The volume is an `r32float` 3D texture read
// with `textureLoad`, with no sampler, as the slice is. The mapping is
// `slab_pixel` and `sample_volume` in Rust, which the tests use as the
// reference: keep the two in step. `sample_volume` and `BLANK_BELOW` are
// `volume_sample.wgsl`'s, which comes before this file in the module
// (`slab_pipeline`); the DRR's shader shares them.

struct Params {
    // The voxel at the output's top-left corner (pixel coordinates 0, 0).
    base: vec4<f32>,
    // One output pixel to the right, and down, in voxels.
    across: vec4<f32>,
    down: vec4<f32>,
    // One mm deeper, in voxels.
    along: vec4<f32>,
    // The first sample's depth less half a step (`near`), the step, the
    // samples, and the mode: 0 MIP, 1 MinIP, 2 Average.
    ray: vec4<f32>,
    // Window centre, width (at least 1), colormap (0 gray, 1 PET), invert.
    window: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var volume: texture_3d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

fn pet_ramp(unit: f32) -> vec3<f32> {
    let stops = array<vec3<f32>, 4>(
        vec3<f32>(0.0, 0.0, 0.0),
        vec3<f32>(122.0, 31.0, 92.0) / 255.0,
        vec3<f32>(242.0, 179.0, 107.0) / 255.0,
        vec3<f32>(1.0, 1.0, 1.0),
    );
    let at = clamp(unit, 0.0, 1.0) * 3.0;
    let low = min(u32(floor(at)), 2u);
    let t = at - f32(low);
    return mix(stops[low], stops[low + 1u], t);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let start = params.base.xyz + params.across.xyz * position.x + params.down.xyz * position.y;
    let count = u32(params.ray.z);
    let mode = u32(params.ray.w);
    var best = 0.0;
    var sum = 0.0;
    var taken = 0u;
    for (var k = 0u; k < count; k = k + 1u) {
        let depth = params.ray.x + (f32(k) + 0.5) * params.ray.y;
        let value = sample_volume(start + params.along.xyz * depth);
        if value <= BLANK_BELOW {
            continue;
        }
        if taken == 0u || (mode == 0u && value > best) || (mode == 1u && value < best) {
            best = value;
        }
        sum = sum + value;
        taken = taken + 1u;
    }
    if taken == 0u {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    var value = best;
    if mode == 2u {
        value = sum / f32(taken);
    }
    let lower = params.window.x - params.window.y * 0.5;
    var unit = clamp((value - lower) / params.window.y, 0.0, 1.0);
    if params.window.w > 0.5 {
        unit = 1.0 - unit;
    }
    if params.window.z > 0.5 {
        return vec4<f32>(pet_ramp(unit), 1.0);
    }
    return vec4<f32>(unit, unit, unit, 1.0);
}
