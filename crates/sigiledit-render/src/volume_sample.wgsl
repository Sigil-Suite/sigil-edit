// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// A volume's value at a point, shared by the 3D view's slab
// (`scene3d.wgsl`) and the DRR (`drr.wgsl`): each shader is this file
// followed by its own, and declares the `volume` texture this reads. The
// Rust `sample_volume` (`src/scene3d.rs`) works the same, the tests'
// reference: keep the two in step.

// Values at or below this are blank.
const BLANK_BELOW: f32 = -1.0e38;

// The value at `at`, in voxels (centres at whole numbers): blank more than
// half a voxel outside the volume; trilinear between the eight voxels
// around it, the edge voxels' values within half a voxel of the edge;
// where one of the eight is blank, the nearest voxel's value; where that is
// blank, blank. A voxel weighed 0 takes no part.
fn sample_volume(at: vec3<f32>) -> f32 {
    let size = vec3<f32>(textureDimensions(volume));
    if any(at < vec3<f32>(-0.5)) || any(at >= size - vec3<f32>(0.5)) {
        return -3.4028235e38;
    }
    let last = vec3<i32>(textureDimensions(volume)) - vec3<i32>(1);
    let nearest = clamp(vec3<i32>(floor(at + vec3<f32>(0.5))), vec3<i32>(0), last);
    let under = textureLoad(volume, nearest, 0).r;
    if under <= BLANK_BELOW {
        return under;
    }
    let between = clamp(at, vec3<f32>(0.0), vec3<f32>(last));
    let low = vec3<i32>(floor(between));
    let t = between - vec3<f32>(low);
    let high = select(low, min(low + vec3<i32>(1), last), t > vec3<f32>(0.0));
    let v000 = textureLoad(volume, vec3<i32>(low.x, low.y, low.z), 0).r;
    let v100 = textureLoad(volume, vec3<i32>(high.x, low.y, low.z), 0).r;
    let v010 = textureLoad(volume, vec3<i32>(low.x, high.y, low.z), 0).r;
    let v110 = textureLoad(volume, vec3<i32>(high.x, high.y, low.z), 0).r;
    let v001 = textureLoad(volume, vec3<i32>(low.x, low.y, high.z), 0).r;
    let v101 = textureLoad(volume, vec3<i32>(high.x, low.y, high.z), 0).r;
    let v011 = textureLoad(volume, vec3<i32>(low.x, high.y, high.z), 0).r;
    let v111 = textureLoad(volume, vec3<i32>(high.x, high.y, high.z), 0).r;
    let lowest = min(min(min(v000, v100), min(v010, v110)), min(min(v001, v101), min(v011, v111)));
    if lowest <= BLANK_BELOW {
        return under;
    }
    let front = mix(mix(v000, v100, t.x), mix(v010, v110, t.x), t.y);
    let back = mix(mix(v001, v101, t.x), mix(v011, v111, t.x), t.y);
    return mix(front, back, t.z);
}
