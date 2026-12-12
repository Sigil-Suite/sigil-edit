// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of the Windows build's renderer choice (story 892)
//! against Slint's real winit backend, where the last look found no GPU
//! with Direct3D 12: the selection of femtovg sets Slint's platform, so a
//! later one, such as Slint's own from `SLINT_BACKEND`, is refused, and a
//! window made then gets a renderer. Slint falls back from a renderer name
//! it does not know with a message on stderr, and femtovg makes its OpenGL
//! context only when the window shows, so this does not show that the
//! window draws with femtovg: `ci/windows/smoke-renderers.ps1` starts the
//! app for that, failing on the message.
//! `integration_renderer_selection_skia.rs` does the same for Skia on
//! Direct3D 12.
//!
//! A process sets Slint's platform once, so this file holds one test. The
//! winit backend makes its event loop on any thread on Windows, so the test
//! runs headless.

#![cfg(windows)]

use sigiledit::windows_renderer::{DefaultRenderer, NoteState, select_default_renderer};

#[test]
fn without_a_direct3d_12_gpu_femtovg_is_selected_and_the_platform_set() {
    let chosen = select_default_renderer(None, Some(NoteState::NoGpu), 0);
    assert_eq!(
        chosen.expect("the selection sets the platform"),
        Some(DefaultRenderer::Femtovg)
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
