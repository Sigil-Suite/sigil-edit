// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// One slice, window/levelled to grayscale or the PET ramp
// (`src/offscreen.rs`). The slice is an `r32float` texture read with
// `textureLoad`, with no sampler: 32-bit floats cannot be filtered on
// WebGPU, so each output pixel's value is interpolated here, by hand,
// between the four stored values around its centre (`sample_values`),
// never across a blank one. The mapping is `window_level_unit`,
// `stretched_source`, `view_to_source`, `sample`, `shade` and
// `colormap_rgb` in Rust, which the tests use as the reference: keep the
// two in step.

struct Params {
    // Window centre, width (at least 1), colormap (0 gray, 1 PET), and
    // invert (1 for MONOCHROME1: the ramp turned round).
    window: vec4<f32>,
    // Output width and height in pixels, the view's scale down (output
    // pixels per slice pixel, for slices of unequal pixel spacing), unused.
    output: vec4<f32>,
    // The view: scale across (output pixels per slice pixel), pan x, pan y,
    // and mode: 0 stretches the slice over the output (`render_slice`), 1
    // draws it as the view shows it (`render_view`).
    view: vec4<f32>,
}

// Values at or below this are `BLANK` (a pixel with no data): black.
const BLANK_BELOW: f32 = -1.0e38;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var slice: texture_2d<f32>;

// One triangle that covers the whole target: (-1, 1), (3, 1), (-1, -3).
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

// The PET ramp: black, #7A1F5C, #F2B36B, white, evenly spaced.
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

// The value at `at` of `values`, in its pixels (pixel c covers c to c + 1,
// its centre at c + 0.5): bilinear between the centres of the four pixels
// around it, and within half a pixel of the edge the edge pixels' values.
// Never across a pixel with no data: where the pixel under `at` is blank,
// so is the value; where one the value would be interpolated from is, the
// value is the pixel's under `at`. A pixel weighed 0 takes no part. The one
// sampling function, for every slice, image or dose; `sample` in Rust.
fn sample_values(values: texture_2d<f32>, at: vec2<f32>) -> f32 {
    let last = vec2<i32>(textureDimensions(values)) - vec2<i32>(1, 1);
    let nearest = clamp(vec2<i32>(floor(at)), vec2<i32>(0, 0), last);
    let under = textureLoad(values, nearest, 0).r;
    if under <= BLANK_BELOW {
        return under;
    }
    let between = clamp(at - vec2<f32>(0.5, 0.5), vec2<f32>(0.0, 0.0), vec2<f32>(last));
    let low = vec2<i32>(floor(between));
    let t = between - vec2<f32>(low);
    let high = select(low, min(low + vec2<i32>(1, 1), last), t > vec2<f32>(0.0, 0.0));
    let a = textureLoad(values, low, 0).r;
    let b = textureLoad(values, vec2<i32>(high.x, low.y), 0).r;
    let c = textureLoad(values, vec2<i32>(low.x, high.y), 0).r;
    let d = textureLoad(values, high, 0).r;
    if min(min(a, b), min(c, d)) <= BLANK_BELOW {
        return under;
    }
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(slice));
    var at: vec2<f32>;
    if params.view.w > 0.5 {
        // `position.xy` is the pixel's centre, such as (0.5, 0.5).
        at = (position.xy - params.view.yz) / vec2<f32>(params.view.x, params.output.z);
        if at.x < 0.0 || at.y < 0.0 || at.x >= size.x || at.y >= size.y {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    } else {
        at = position.xy * size / params.output.xy;
    }
    let value = sample_values(slice, at);
    if value <= BLANK_BELOW {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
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
