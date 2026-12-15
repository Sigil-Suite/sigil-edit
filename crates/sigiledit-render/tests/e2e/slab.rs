// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D view's slab (SE-76; 11.4) as the shader draws it, on the software
//! adapter, against the CPU's own working of the same rays (`slab_pixel`,
//! `sample_volume`, `window_level_unit`, `colormap_rgb`), so the shader and
//! the Rust stay in step: MIP, MinIP and Average, rays at an angle through
//! the volume, a PET-range value above float16's 65504 sampled exactly, and
//! no value interpolated across a blank voxel (11.22).

use sigiledit_render::{
    BLANK, Colormap, Projection, RenderError, Renderer, RendererOptions, SlabParams, VolumeData,
    WindowLevel, slab_colour, slab_pixel,
};

/// The largest difference allowed in any channel, out of 255, as in the
/// view test.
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

/// An 8 × 6 × 5 volume: a ramp across columns and planes, a blank plane in
/// the middle (a missing-slice gap), and one voxel of 250 000 Bq/ml.
fn volume() -> VolumeData {
    let size = [8u32, 6, 5];
    let mut values = Vec::new();
    for plane in 0..size[2] {
        for row in 0..size[1] {
            for column in 0..size[0] {
                values.push(if plane == 2 {
                    BLANK
                } else {
                    (column * 10 + plane * 100 + row) as f32
                });
            }
        }
    }
    values[(4 * 6 + 3) * 8 + 5] = 250_000.0;
    VolumeData { size, values }
}

/// Rays straight down the planes, the output covering the volume.
fn straight(projection: Projection) -> SlabParams {
    SlabParams {
        base: [-1.0, -1.0, 0.0],
        across: [0.25, 0.0, 0.0],
        down: [0.0, 0.25, 0.0],
        along: [0.0, 0.0, 1.0],
        near: -0.5,
        step: 0.5,
        count: 10,
        projection,
        window: WindowLevel {
            center: 250.0,
            width: 500.0,
        },
        colormap: Colormap::Gray,
        invert: false,
    }
}

fn check(renderer: &Renderer, volume: &VolumeData, params: &SlabParams, what: &str) {
    let (width, height) = (40, 32);
    let texture = renderer.upload_volume(volume).expect("uploaded");
    let image = renderer
        .render_slab(&texture, params, width, height)
        .expect("rendered");
    let mut worst = 0u8;
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let got = &image.pixels[i..i + 4];
            match slab_colour(volume, params, x, y) {
                Some(rgb) => {
                    let want = rgb.map(|c| (c * 255.0).round() as u8);
                    for channel in 0..3 {
                        worst = worst.max(got[channel].abs_diff(want[channel]));
                    }
                    assert_eq!(got[3], 255, "{what}: ({x}, {y}) drawn");
                }
                None => assert_eq!(got[3], 0, "{what}: ({x}, {y}) transparent"),
            }
        }
    }
    eprintln!("{what}: largest difference {worst}");
    assert!(worst <= TOLERANCE, "{what}: {worst}");
}

#[test]
#[ignore = "e2e"]
fn the_slab_shader_draws_as_the_cpu_works_it_out() {
    let Some(renderer) = renderer() else {
        return;
    };
    let volume = volume();
    for projection in [Projection::Mip, Projection::MinIp, Projection::Average] {
        check(
            &renderer,
            &volume,
            &straight(projection),
            &format!("{projection:?} straight"),
        );
    }
    // At an angle, through part of the volume, in the PET ramp, turned
    // round.
    let slanted = SlabParams {
        base: [-0.5, 0.5, -0.5],
        across: [0.2, 0.05, 0.0],
        down: [0.03, 0.15, 0.02],
        along: [0.3, 0.1, 0.9],
        near: -1.0,
        step: 0.4,
        count: 14,
        colormap: Colormap::Pet,
        invert: true,
        ..straight(Projection::Mip)
    };
    check(&renderer, &volume, &slanted, "slanted");
}

// A PET value above float16's 65504 is kept exact, and the blank plane is
// never part of a value.
#[test]
#[ignore = "e2e"]
fn a_pet_range_value_is_exact_and_a_gap_is_not_interpolated_across() {
    let Some(renderer) = renderer() else {
        return;
    };
    let volume = volume();
    // MIP with a window that takes in 250 000: the ray through that voxel
    // is the brightest; one through no voxel is transparent.
    let mut params = straight(Projection::Mip);
    params.window = WindowLevel {
        center: 125_000.0,
        width: 250_000.0,
    };
    // Pixel (24, 16)'s ray runs through voxel column 5, row 3: on its
    // centres, its last sample is the 250 000 voxel itself, exactly.
    params.base = [-1.125, -1.125, 0.0];
    assert_eq!(slab_pixel(&volume, &params, 24, 16), Some(250_000.0));
    check(&renderer, &volume, &params, "PET range");
    // MinIP down the column: the blank plane between 1 and 3 is skipped,
    // not taken as a low value or mixed in.
    let mut min = straight(Projection::MinIp);
    min.base = [-1.125, -1.125, 0.0];
    let value = slab_pixel(&volume, &min, 4, 4).unwrap();
    assert_eq!(value, 0.0, "plane 0's value at voxel (0, 0)");
    check(&renderer, &volume, &min, "MinIP over a gap");
}

/// A volume of the layout of bug 1057's MR: 192 columns (not square) by
/// 256 rows by 60 planes, its values from 0 to 1945, a head in air.
fn flair_layout() -> VolumeData {
    let size = [192u32, 256, 60];
    let unit = |at: u32, count: u32| {
        (f64::from(at) - f64::from(count - 1) / 2.0) / (f64::from(count) * 0.4)
    };
    let mut values = Vec::with_capacity(size.iter().product::<u32>() as usize);
    for plane in 0..size[2] {
        for row in 0..size[1] {
            for column in 0..size[0] {
                let (x, y, z) = (
                    unit(column, size[0]),
                    unit(row, size[1]),
                    unit(plane, size[2]),
                );
                let r = x * x + y * y + z * z;
                values.push(if r >= 1.0 {
                    0.0
                } else {
                    (1945.0 - 1545.0 * r) as f32
                });
            }
        }
    }
    VolumeData { size, values }
}

// Bug 1057: a volume of the MR's layout, 192 × 256 × 60, uploads and draws
// its MIP, MinIP and Average through all its planes (Full) and through a
// slab of them, straight down the planes and at an angle, as the CPU
// works them out, with every pixel over the volume drawn.
#[test]
#[ignore = "e2e"]
fn a_volume_of_the_flair_mrs_layout_draws_its_slabs() {
    let Some(renderer) = renderer() else {
        return;
    };
    let volume = flair_layout();
    // 40 × 32 pixels over the 192 × 256 voxels; 3 mm between planes, so a
    // third of a plane a millimetre, sampled every 0.9375 mm.
    let full = |projection| SlabParams {
        base: [-0.5, -0.5, 0.0],
        across: [4.8, 0.0, 0.0],
        down: [0.0, 8.0, 0.0],
        along: [0.0, 0.0, 1.0 / 3.0],
        near: -1.5,
        step: 0.9375,
        count: 192,
        projection,
        window: WindowLevel {
            center: 554.0,
            width: 1187.0,
        },
        colormap: Colormap::Gray,
        invert: false,
    };
    for projection in [Projection::Mip, Projection::MinIp, Projection::Average] {
        check(
            &renderer,
            &volume,
            &full(projection),
            &format!("{projection:?} Full"),
        );
        // A 20 mm slab through the middle.
        let slab = SlabParams {
            near: 80.0,
            count: 22,
            ..full(projection)
        };
        check(&renderer, &volume, &slab, &format!("{projection:?} 20 mm"));
        // At an angle, as a turned camera sees it.
        let turned = SlabParams {
            along: [0.4, 0.2, 0.25],
            near: 0.0,
            count: 120,
            ..full(projection)
        };
        check(
            &renderer,
            &volume,
            &turned,
            &format!("{projection:?} at an angle"),
        );
    }
    // Every ray of the Full MIP meets the volume: the image is opaque.
    let texture = renderer.upload_volume(&volume).expect("uploaded");
    let image = renderer
        .render_slab(&texture, &full(Projection::Mip), 40, 32)
        .expect("rendered");
    assert!(image.pixels.chunks(4).all(|pixel| pixel[3] == 255));
}
