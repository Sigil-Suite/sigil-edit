// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The renderer's smoke test of what SE-70 adds to a view (requirements
//! 11.2, 11.22; the owner's comments on SE-70): pixels drawn in millimetres
//! (a scale across and another down), a MONOCHROME1 slice with its ramp
//! turned round, the blank value of a reformat's missing-slice band drawn
//! black whatever the window, and the dashed crosshair and gap-edge lines
//! drawn over the result.
//!
//! It renders on the software adapter, as `smoke_slice` does (and on macOS
//! on the agent's Metal device), and checks the image against the CPU's
//! own working of the same mapping (`view_to_source`, `sample`, `shade`,
//! `draw_dashed_line`), within [`TOLERANCE`]. Beside the blank band each
//! pixel shows the value under it, never one interpolated across the
//! band.

use sigiledit_render::{
    BLANK, Colormap, DashedLine, LineAxis, RenderError, Renderer, RendererOptions, RgbaImage,
    Samples, SliceImage, ViewParams, WindowLevel, draw_dashed_line, sample, shade, view_to_source,
};

/// The largest difference allowed in any channel of any pixel, out of 255:
/// as `smoke_slice`'s, for the same rounding of a 32-bit float grey to 8
/// bits. The lines are drawn on the CPU after the read-back, so they match
/// exactly.
const TOLERANCE: u8 = 2;

/// A window wide enough that every stored value is grey, not clamped, so
/// a blank pixel drawn by the window would be white once turned round.
const WINDOW: WindowLevel = WindowLevel {
    center: 50.0,
    width: 200.0,
};

/// A 4 × 6 slice: a ramp 0 to 92 by 4, with its third row blank, as a
/// reformat's missing-slice band is.
fn slice() -> SliceImage {
    let values = (0..24u32)
        .map(|index| {
            if index / 4 == 2 {
                BLANK
            } else {
                index as f32 * 4.0
            }
        })
        .collect();
    SliceImage {
        width: 4,
        height: 6,
        samples: Samples::F32(values),
    }
}

/// What the CPU works out for `slice` drawn as `view` at `width` ×
/// `height`.
fn expected(slice: &SliceImage, view: &ViewParams, width: u32, height: u32) -> RgbaImage {
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let rgb = match view_to_source(x, y, view, slice.width, slice.height) {
                Some(at) => {
                    let value = sample(
                        |column, row| slice.samples.value((row * slice.width + column) as usize),
                        slice.width,
                        slice.height,
                        at,
                    );
                    shade(value, WINDOW, view.colormap, view.invert)
                }
                None => [0.0; 3],
            };
            pixels.extend(rgb.map(|c| (c * 255.0).round() as u8));
            pixels.push(255);
        }
    }
    RgbaImage {
        width,
        height,
        pixels,
    }
}

/// The crosshair's lines and one gap edge, as the viewports draw them.
fn marks() -> [DashedLine; 3] {
    let crosshair = DashedLine {
        axis: LineAxis::Vertical,
        at: 30.5,
        width: 1.0,
        dash: 6.0,
        gap: 4.0,
        colour: [0xDB, 0x8F, 0xDB, 255],
    };
    [
        crosshair,
        DashedLine {
            axis: LineAxis::Horizontal,
            at: 12.5,
            ..crosshair
        },
        DashedLine {
            axis: LineAxis::Horizontal,
            at: 40.0,
            colour: [0xF2, 0xB3, 0x6B, 255],
            ..crosshair
        },
    ]
}

// @req-11.22: a blank band is black and its edge dashed; MONOCHROME1 is
// turned round; unequal spacing draws each pixel taller than wide.
#[test]
fn smoke_draws_millimetres_monochrome1_a_blank_band_and_dashed_lines() {
    let software = !cfg!(target_os = "macos");
    let renderer = match Renderer::new(RendererOptions {
        prefer_software: software,
    }) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter) if !software => {
            eprintln!("not run: no Metal device on this machine");
            return;
        }
        Err(error) => panic!("no renderer: {error}"),
    };
    let slice = slice();
    let (width, height) = (64, 80);
    for invert in [false, true] {
        // Each pixel 8 px across and 12 down: rows 1.5 times as far apart
        // as columns.
        let view = ViewParams {
            scale: [8.0, 12.0],
            pan: [16.0, 4.0],
            colormap: Colormap::Gray,
            invert,
        };
        let mut image = renderer
            .render_view(&slice, WINDOW, view, width, height)
            .expect("the view renders");
        let mut want = expected(&slice, &view, width, height);
        for line in marks() {
            draw_dashed_line(&mut image, &line);
            draw_dashed_line(&mut want, &line);
        }
        let worst = image
            .pixels
            .iter()
            .zip(&want.pixels)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        eprintln!(
            "invert {invert}: largest difference {worst} (tolerance ±{TOLERANCE}) on {}",
            renderer.adapter().name
        );
        assert!(worst <= TOLERANCE, "invert {invert}: {worst} apart");
        // The blank row (output rows 28 to 39) is black away from the
        // lines, turned round or not.
        let at = |x: u32, y: u32| {
            let index = ((y * width + x) * 4) as usize;
            &image.pixels[index..index + 3]
        };
        assert_eq!(at(20, 34), [0, 0, 0], "invert {invert}");
        // The first pixel's value, 0, is a quarter of the way up the
        // window: dark grey, and light grey turned round.
        let first = at(20, 6)[0];
        assert!(
            first.abs_diff(if invert { 191 } else { 64 }) <= TOLERANCE,
            "{first}"
        );
    }
}
