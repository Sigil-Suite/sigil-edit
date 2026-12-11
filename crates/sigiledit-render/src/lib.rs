// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The SigilEdit renderer: images, MPR, 3D and RT overlays.
//!
//! This is a core crate. It is usable on its own, outside SigilEdit, and
//! other crates reach it only through its public API. It does not depend on
//! the UI (Slint) or on any other SigilEdit crate's internals.
//!
//! It renders with wgpu (requirement 1.16): Metal on macOS, DirectX 12 or
//! Vulkan on Windows, Vulkan on Linux, and the browser's WebGPU in the web
//! build. Where there is no usable GPU, it falls back to a software adapter,
//! WARP on Windows (1.18; [`adapter`]). It renders offscreen into an
//! [`RgbaImage`], which the UI shows ([`offscreen`]).

pub mod adapter;
pub mod offscreen;
pub mod overlay;

pub use adapter::{
    AdapterCandidate, AdapterKind, AdapterPreference, Selection, adapter_order, select_adapter,
};
pub use offscreen::{
    BLANK, Colormap, RenderError, Renderer, RendererOptions, RgbaImage, Samples, SliceImage,
    ViewParams, WindowLevel, colormap_rgb, is_blank, sample, shade, stretched_source, value_format,
    view_to_source, view_to_texel, window_level_gray, window_level_unit,
};
pub use overlay::{
    DashedLine, FillSpans, LineAxis, Overlay, Polyline, Wash, draw_dashed_line, draw_fill,
    draw_overlay, draw_polyline, draw_wash,
};

// The web build must have the browser's WebGPU backend (requirement 1.16).
// Without it every browser would be told it has no WebGPU, so a build that
// lost the `webgpu` feature fails here rather than in the browser.
#[cfg(target_arch = "wasm32")]
const _: () = assert!(
    wgpu::Instance::enabled_backend_features().contains(wgpu::Backends::BROWSER_WEBGPU),
    "the web build needs wgpu's `webgpu` feature"
);

/// How long a desktop call waits on the device before it gives up: a
/// device that never answers (a lost GPU, a driver that hangs) fails the
/// call with [`RenderError::Render`] rather than holding the window for
/// ever.
#[cfg(not(target_arch = "wasm32"))]
const DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// Runs `future` to its end on this thread, for at most [`DEADLINE`]. For
/// the desktop, where wgpu's futures are ready once the device is polled;
/// the web build awaits them in the browser instead.
#[cfg(not(target_arch = "wasm32"))]
fn block_on<T>(
    future: impl std::future::Future<Output = Result<T, RenderError>>,
) -> Result<T, RenderError> {
    block_on_until(future, DEADLINE)?
}

/// Runs `future` to its end on this thread, or gives
/// [`RenderError::Render`] once `deadline` has passed with it not ready.
#[cfg(not(target_arch = "wasm32"))]
fn block_on_until<F: std::future::Future>(
    future: F,
    deadline: std::time::Duration,
) -> Result<F::Output, RenderError> {
    use std::task::{Context, Poll, Waker};

    let started = std::time::Instant::now();
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return Ok(output);
        }
        if started.elapsed() >= deadline {
            return Err(RenderError::Render(format!(
                "the graphics device did not answer within {} s",
                deadline.as_secs_f32()
            )));
        }
        std::thread::yield_now();
    }
}
