// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end-to-end tests of `sigiledit`, as one test binary: each module holds
//! the tests of one area, so the app is linked once, not once per area. A
//! module is added here when its file is. Each test starts Slint's testing
//! backend on its own thread, without an event loop.
//!
//! The `smoke_` tests run by default; every other test is marked
//! `#[ignore = "e2e"]` (`tools/repo-rules`). Run the full suite with
//! `cargo test -p sigiledit --test e2e -- --include-ignored`, or one area's
//! with its module's name as the filter, such as `save::`.

mod adding;
// Agent access (12.1-12.9), which the web build does not have.
#[cfg(not(target_arch = "wasm32"))]
mod agent_consent;
#[cfg(not(target_arch = "wasm32"))]
mod agent_read_tools;
#[cfg(not(target_arch = "wasm32"))]
mod agent_review_save;
#[cfg(not(target_arch = "wasm32"))]
mod agent_rt_tools;
mod app_shell;
mod arc_edit;
mod bev;
mod bulk_edit;
mod compare_files;
mod compliance;
mod compliance_report;
mod deidentify;
mod editing;
mod find_in_all_files;
mod find_replace;
mod first_launch;
mod follow_uid;
// The pilot gate's helpers, for `pilot_gate` only.
#[cfg(not(target_arch = "wasm32"))]
mod gate;
mod graphics;
// Bug 1032: Graphics loads the series it shows, on the HNC_001-shaped patient.
mod graphics_open;
// Headless mode (12.9), part of agent access.
#[cfg(not(target_arch = "wasm32"))]
mod headless_save;
mod items_paste;
mod native_menus;
mod open_session;
mod patient_commands;
// The pilot gate (SE-74) measures the desktop's renderer and adapters.
#[cfg(not(target_arch = "wasm32"))]
mod pilot_gate;
mod regenerate_uids;
mod rt_views;
mod save;
mod stale_dose;
mod tag_filter;
mod tag_info_card;
mod tag_tree;
mod themes;
mod uid_choice;
mod window_layout;
mod write_copies;
