// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The renderer's smoke test (requirements 1.16, 1.18): a known synthetic
//! slice, rendered offscreen on the software adapter, against a reference
//! image.
//!
//! The software adapter (WARP on Windows, lavapipe on Linux) is used so the
//! test runs on every CI agent, GPU or not, and gives the same pixels on
//! each. macOS is the exception: wgpu reaches it only through Metal, which
//! offers no software adapter, so there the test renders on the agent's own
//! Metal device (the hosted agents' paravirtual GPU) and holds it to the
//! same tolerance. A macOS machine with no Metal device at all prints
//! "not run: no Metal device on this machine" and passes without
//! rendering; elsewhere a missing software adapter still fails the test, as
//! the CI agents always have one (WARP or lavapipe). The test prints the
//! adapter and the largest difference it measured, so each platform's run
//! records it. The reference, `tests/reference/synthetic-slice-128.rgba`, is raw
//! RGBA, 128 × 128 pixels, row by row: the output of [`expected_pixels`],
//! which works the image out on the CPU by the renderer's own mapping and
//! sampling, each output pixel the value interpolated at its centre. To
//! write it again after a deliberate change, run this test with
//! `SIGILEDIT_WRITE_REFERENCE=1`.

use std::path::{Path, PathBuf};

use sigiledit_render::{
    RenderError, Renderer, RendererOptions, SliceImage, WindowLevel, sample, stretched_source,
    window_level_gray,
};

/// The slice: the 64 × 64 test pattern, values 0 to 4095.
const SLICE_SIZE: u32 = 64;
/// Drawn at twice its size, so every output pixel's centre falls a quarter
/// of a pixel from a source pixel's centre, and is interpolated.
const OUTPUT_SIZE: u32 = 128;
/// A window narrower than the values, so both clamped ends and the linear
/// part between them are drawn.
const WINDOW: WindowLevel = WindowLevel {
    center: 2048.0,
    width: 3000.0,
};

/// The largest difference allowed in any channel of any pixel, out of 255.
///
/// The CPU and the GPU work the grey out in 32-bit float and round it to 8
/// bits, so a value that falls on a rounding boundary can come out one step
/// apart; ±2 allows that with a step to spare. Linux lavapipe (Mesa
/// llvmpipe through Vulkan) matched the reference exactly, a difference of
/// 0. Windows WARP and macOS Metal are not measured yet: the test prints
/// its largest difference, and the tolerance is to be set from the Windows
/// WARP run's figure (the largest difference measured plus 1, if above 2),
/// recorded here.
const TOLERANCE: u8 = 2;

fn reference_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("reference")
        .join("synthetic-slice-128.rgba")
}

/// The image the renderer must draw, worked out on the CPU.
fn expected_pixels(slice: &SliceImage) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((OUTPUT_SIZE * OUTPUT_SIZE * 4) as usize);
    for y in 0..OUTPUT_SIZE {
        for x in 0..OUTPUT_SIZE {
            let at = [
                stretched_source(x, OUTPUT_SIZE, slice.width),
                stretched_source(y, OUTPUT_SIZE, slice.height),
            ];
            let value = sample(
                |column, row| slice.samples.value((row * slice.width + column) as usize),
                slice.width,
                slice.height,
                at,
            );
            let gray = window_level_gray(value, WINDOW);
            pixels.extend([gray, gray, gray, 255]);
        }
    }
    pixels
}

// @req-1.16 @req-1.18: the renderer draws a known slice on the software
// adapter, as it would on a remote desktop with no usable GPU.
#[test]
fn smoke_renders_a_synthetic_slice_with_the_software_adapter() {
    let slice = SliceImage::test_pattern(SLICE_SIZE, SLICE_SIZE);
    let expected = expected_pixels(&slice);
    let path = reference_path();
    if std::env::var_os("SIGILEDIT_WRITE_REFERENCE").is_some() {
        std::fs::write(&path, &expected).expect("the reference image is written");
    }
    let reference = std::fs::read(&path)
        .unwrap_or_else(|error| panic!("the reference image {} reads: {error}", path.display()));
    assert!(
        reference == expected,
        "the reference image is the CPU's output; write it again with SIGILEDIT_WRITE_REFERENCE=1"
    );

    // macOS has no software adapter in wgpu: see the module documentation.
    let software = !cfg!(target_os = "macos");
    let renderer = match Renderer::new(RendererOptions {
        prefer_software: software,
    }) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter) if software => panic!(
            "no software adapter on this machine: install one (WARP ships with Windows; \
             on Linux, Mesa's lavapipe, as in the mesa-vulkan-drivers package)"
        ),
        Err(RenderError::NoAdapter) => {
            eprintln!("not run: no Metal device on this machine");
            return;
        }
        Err(error) => panic!("the adapter gave no renderer: {error}"),
    };
    if software {
        assert!(renderer.is_software(), "{:?}", renderer.adapter());
    }

    let image = renderer
        .render_slice(&slice, WINDOW, OUTPUT_SIZE, OUTPUT_SIZE)
        .expect("the slice renders");
    assert_eq!((image.width, image.height), (OUTPUT_SIZE, OUTPUT_SIZE));
    assert_eq!(image.pixels.len(), reference.len());

    let mut worst = (0u8, 0usize);
    for (index, (&got, &want)) in image.pixels.iter().zip(&reference).enumerate() {
        let difference = got.abs_diff(want);
        if difference > worst.0 {
            worst = (difference, index);
        }
    }
    let (difference, index) = worst;
    let pixel = index / 4;
    eprintln!(
        "largest difference from the reference: {difference} (tolerance ±{TOLERANCE}), \
         on {} through {}",
        renderer.adapter().name,
        renderer.backend_name(),
    );
    assert!(
        difference <= TOLERANCE,
        "pixel ({}, {}) channel {} is {} where the reference has {}: {difference} apart, \
         more than ±{TOLERANCE}, on {} through {}",
        pixel as u32 % OUTPUT_SIZE,
        pixel as u32 / OUTPUT_SIZE,
        index % 4,
        image.pixels[index],
        reference[index],
        renderer.adapter().name,
        renderer.backend_name(),
    );
}
