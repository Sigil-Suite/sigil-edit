// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The beam's-eye view's DRR (SE-79; 11.13) as the shader draws it, on the
//! software adapter, against the CPU's own working of the same rays
//! (`drr_grey`, `drr_pixel`, `sample_volume`), so the shader and the Rust
//! stay in step: rays in perspective from a source, at an angle through the
//! volume, each window weighing its own HU, and no value interpolated across
//! a blank voxel (11.22).

use sigiledit_render::{
    BLANK, DrrParams, RenderError, Renderer, RendererOptions, VolumeData, drr_grey,
};

/// The largest difference allowed in any channel, out of 255, as in the
/// slab test.
const TOLERANCE: u8 = 2;

/// The renderer on the software adapter, or on macOS the Metal device;
/// `None` (the test not run) on a Mac with none.
fn renderer() -> Option<Renderer> {
    match Renderer::new(RendererOptions {
        prefer_software: !cfg!(target_os = "macos"),
    }) {
        Ok(renderer) => Some(renderer),
        Err(RenderError::NoAdapter) if cfg!(target_os = "macos") => {
            eprintln!("not run: no Metal device on this machine");
            None
        }
        Err(error) => panic!("no renderer: {error}"),
    }
}

/// A 12 × 10 × 8 CT: soft tissue (40 HU), a bone core (1200 HU) in its
/// middle, air (−1000 HU) round the edge, and a blank plane (a missing-slice
/// gap).
fn ct() -> VolumeData {
    let size = [12u32, 10, 8];
    let mut values = Vec::new();
    for plane in 0..size[2] {
        for row in 0..size[1] {
            for column in 0..size[0] {
                let edge = column == 0 || row == 0 || column == 11 || row == 9;
                let core = (4..8).contains(&column) && (3..7).contains(&row);
                values.push(if plane == 5 {
                    BLANK
                } else if edge {
                    -1000.0
                } else if core {
                    1200.0 + (plane * 10) as f32
                } else {
                    40.0
                });
            }
        }
    }
    VolumeData { size, values }
}

/// Rays from a source 30 voxels above the volume's middle, in perspective
/// through a plane under it, the output a little wider than the volume.
fn params(hu: (f32, f32)) -> DrrParams {
    DrrParams {
        source: [5.5, 4.5, -30.0],
        base: [-2.0, -2.0, 3.5],
        across: [0.4, 0.0, 0.0],
        down: [0.0, 0.35, 0.0],
        plane: [-7.5, 0.4, 6.5, -0.35],
        sad: 33.5,
        near: 29.0,
        step: 0.5,
        count: 24,
        hu_min: hu.0,
        hu_max: hu.1,
        gain: 0.08,
        offset: 0.05,
    }
}

fn check(renderer: &Renderer, volume: &VolumeData, params: &DrrParams, what: &str) -> usize {
    let (width, height) = (40, 36);
    let texture = renderer.upload_volume(volume).expect("uploaded");
    let image = renderer
        .render_drr(&texture, params, width, height)
        .expect("rendered");
    let (mut worst, mut drawn) = (0u8, 0);
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let got = &image.pixels[i..i + 4];
            match drr_grey(volume, params, x, y) {
                Some(grey) => {
                    let want = (grey * 255.0).round() as u8;
                    for channel in &got[..3] {
                        worst = worst.max(channel.abs_diff(want));
                    }
                    assert_eq!(got[3], 255, "{what}: ({x}, {y}) drawn");
                    drawn += 1;
                }
                None => assert_eq!(got[3], 0, "{what}: ({x}, {y}) transparent"),
            }
        }
    }
    eprintln!("{what}: largest difference {worst}");
    assert!(worst <= TOLERANCE, "{what}: {worst}");
    drawn
}

// @req-11.13: the shader casts the rays the CPU works out, in each preset's
// window, straight and at an angle; a ray past the volume is transparent.
#[test]
#[ignore = "e2e"]
fn the_drr_shader_draws_as_the_cpu_works_it_out() {
    let Some(renderer) = renderer() else {
        return;
    };
    let volume = ct();
    for (hu, what) in [
        ((150.0, 3000.0), "bone"),
        ((-100.0, 300.0), "soft tissue"),
        ((-100.0, 3000.0), "both"),
    ] {
        let drawn = check(&renderer, &volume, &params(hu), what);
        assert!(drawn > 100 && drawn < 40 * 36, "{what}: {drawn}");
    }
    let slanted = DrrParams {
        source: [-20.0, 2.0, -25.0],
        across: [0.3, 0.05, 0.1],
        down: [-0.04, 0.3, 0.03],
        ..params((-100.0, 3000.0))
    };
    check(&renderer, &volume, &slanted, "slanted");
}
