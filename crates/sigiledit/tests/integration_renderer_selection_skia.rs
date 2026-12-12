// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of the Windows build's renderer choice (story 892,
//! second review of PR 449) against Slint's real winit backend, at a first
//! start, with nothing kept: the selection of Skia required to use
//! Direct3D sets Slint's platform, so a later one is refused, and a window
//! made then gets Skia's Direct3D renderer, which Slint 1.19 refuses to
//! make for a graphics API Skia lacks on the platform. Skia makes its
//! device only when the window shows, and Slint falls back from a renderer
//! name it does not know with a message on stderr, so this does not show
//! that Skia draws, nor that the name is known:
//! `ci/windows/smoke-renderers.ps1` starts the app for both.
//! `integration_renderer_selection.rs` does the same for femtovg.
//!
//! A process sets Slint's platform once, so this file holds one test, of
//! its own, apart from femtovg's. The winit backend makes its event loop
//! on any thread on Windows, so the test runs headless.

#![cfg(windows)]

use sigiledit::windows_renderer::{DefaultRenderer, select_default_renderer};

#[test]
fn at_a_first_start_skia_on_direct3d_12_is_selected_and_the_platform_set() {
    let chosen = select_default_renderer(None, None, 0);
    assert_eq!(
        chosen.expect("the selection sets the platform"),
        Some(DefaultRenderer::SkiaD3d12)
    );
    // The window's renderer is made.
    let window = sigiledit::build_window(None);
    assert!(window.is_ok(), "{:?}", window.err());
    // The platform is set: another selection is refused.
    let again = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select();
    assert!(
        matches!(again, Err(slint::PlatformError::SetPlatformError(_))),
        "a second selection was not refused: {again:?}"
    );
}
