// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Has Slint draw the menu bar in the window on Windows (bug 1035: the
//! Edit and Tools menus showed their disabled items as blank rows).
//!
//! Requirement 1.11 has the menu bar in the window on Windows and in the
//! system menu bar on macOS. Slint 1.19 does not do that on Windows: its
//! winit backend hands the menus to the `muda` crate there, which builds a
//! native Win32 menu, so Windows draws the bar and every dropdown itself,
//! in its own colours. Nothing in the app's `.slint` files, and none of the
//! UI tests (the headless backend draws the bar in the window), reaches
//! them: the dark theme's menu bar was drawn by `muda` and the dropdown
//! rows by the operating system, with the disabled items' text in the
//! system's grey rather than the app's. With `SLINT_NO_MUDA` set Slint draws
//! the menu bar and its dropdowns itself, from the theme in effect, as the
//! headless backend does: a disabled item is its title at half opacity.
//!
//! The variable is read each time a window makes its menu bar, so it is set
//! before the first window is made.

#![allow(unsafe_code)]

use std::sync::Once;

/// The variable Slint's winit backend reads to leave the native menus out.
pub const VARIABLE: &str = "SLINT_NO_MUDA";

/// Asks Slint to draw the menu bar and its menus itself. Leaves a value
/// that is already set alone, so the variable still reaches Slint from
/// outside.
pub fn draw_in_window() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if std::env::var_os(VARIABLE).is_none() {
            // SAFETY: Windows' environment functions lock the process
            // environment; nothing else here reads or writes it at the same
            // time as this, which runs before the first window is made.
            unsafe { std::env::set_var(VARIABLE, "1") };
        }
    });
}
