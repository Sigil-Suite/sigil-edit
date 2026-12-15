// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The integration tests of `sigiledit`, as one test binary: each module holds
//! the tests of one area, so the app is linked once, not once per area. A
//! module is added here when its file is.
//!
//! `integration_compliance_background.rs` stays a binary of its own: it runs
//! Slint's event loop, which a process can start only once
//! (`i_slint_backend_testing::init_integration_test_with_system_time`), and
//! whose proxy would carry other tests' background work to its thread.
//! `integration_renderer_selection.rs` does too: it sets Slint's platform,
//! which a process can set only once. So do `integration_confirm_glow.rs`,
//! which sets the testing backend with its software renderer to look at a
//! snapshot's pixels, and `integration_windows_menu_bar.rs`.

// Agent access (12.1-12.9), which the web build does not have.
#[cfg(not(target_arch = "wasm32"))]
mod agent_access;
#[cfg(not(target_arch = "wasm32"))]
mod agent_edit_tools;
#[cfg(not(target_arch = "wasm32"))]
mod agent_read_tools;
mod angle_edit;
mod deidentify;
mod dose_views;
// The DRR (11.13) on the desktop's software adapter, which the web build
// does not start.
#[cfg(not(target_arch = "wasm32"))]
mod drr_background;
// Bug 1057's MR layout in the 3D view, on the desktop's software adapter,
// which the web build does not start.
#[cfg(not(target_arch = "wasm32"))]
mod flair_3d;
mod frame_check;
// The Windows build's note of whether a GPU offers Direct3D 12 (story 892).
#[cfg(windows)]
mod gpu_note;
mod graphics_speed;
// Headless mode (12.9), part of agent access.
#[cfg(not(target_arch = "wasm32"))]
mod headless;
// Bug 1032 on the HNC_001-shaped patient, and its DRR on the desktop's
// software adapter, which the web build does not start.
#[cfg(not(target_arch = "wasm32"))]
mod hnc_graphics;
mod plan_scope;
mod recovery;
mod reformat_views;
mod rename_recolor;
mod scale_mu;
mod shift_isocenter;
mod view_controls;
mod web_save;
