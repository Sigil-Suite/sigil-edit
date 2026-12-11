// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A 2D view as the native viewport draws it (requirement 11.1): a slice
//! zoomed and panned, black outside it, in grayscale and in the PET ramp,
//! on the software adapter, against the CPU's own working of the same
//! mapping (`view_to_source`, `sample`, `window_level_unit`,
//! `colormap_rgb`), so the shader and the Rust stay in step. Each output
//! pixel is the value interpolated at its centre (the owner's decision on
//! the Feature's review), so zoomed in the slice is smooth.

use sigiledit_render::{
    Colormap, RenderError, Renderer, RendererOptions, SliceImage, ViewParams, WindowLevel, sample,
    shade, view_to_source,
};

const WINDOW: WindowLevel = WindowLevel {
    center: 2048.0,
    width: 3000.0,
};

/// The largest difference allowed in any channel, out of 255, as in the
/// smoke test.
const TOLERANCE: u8 = 2;

fn expected(slice: &SliceImage, view: &ViewParams, width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            match view_to_source(x, y, view, slice.width, slice.height) {
                Some(at) => {
                    let value = sample(
                        |column, row| slice.samples.value((row * slice.width + column) as usize),
                        slice.width,
                        slice.height,
                        at,
                    );
                    let rgb = shade(value, WINDOW, view.colormap, view.invert);
                    pixels.extend(rgb.map(|c| (c * 255.0).round() as u8));
                    pixels.push(255);
                }
                None => pixels.extend([0, 0, 0, 255]),
            }
        }
    }
    pixels
}

#[test]
#[ignore = "e2e"]
fn a_zoomed_and_panned_view_draws_as_the_cpu_maps_it() {
    let renderer = match Renderer::new(RendererOptions {
        prefer_software: !cfg!(target_os = "macos"),
    }) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter) if cfg!(target_os = "macos") => {
            eprintln!("not run: no Metal device on this machine");
            return;
        }
        Err(error) => panic!("no renderer: {error}"),
    };
    let slice = SliceImage::test_pattern(32, 32);
    for view in [
        ViewParams {
            scale: [4.0, 4.0],
            pan: [-20.0, 12.0],
            colormap: Colormap::Gray,
            invert: false,
        },
        ViewParams {
            scale: [2.0, 2.0],
            pan: [30.0, 8.0],
            colormap: Colormap::Pet,
            invert: false,
        },
        // Unequal pixel spacing: each pixel 2 px across and 6 down.
        ViewParams {
            scale: [2.0, 6.0],
            pan: [10.0, -4.0],
            colormap: Colormap::Gray,
            invert: true,
        },
    ] {
        let (width, height) = (120, 90);
        let image = renderer
            .render_view(&slice, WINDOW, view, width, height)
            .expect("the view renders");
        let want = expected(&slice, &view, width, height);
        let worst = image
            .pixels
            .iter()
            .zip(&want)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(worst <= TOLERANCE, "{view:?}: {worst} apart");
    }
}
