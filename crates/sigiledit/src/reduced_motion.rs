// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether the system asks for less motion (story 1046): while it does, the
//! glow of a small confirmation dialog stays lit and does not pulse
//! (`ui/glow.slint`). Slint does not tell a `.slint` file the setting, so
//! the app reads it here and sets the `Motion` global.
//!
//! - Windows: *Show animations in Windows*, read with
//!   `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)`.
//! - The web build: the browser's `prefers-reduced-motion` media query.
//! - macOS and Linux: not read, so the glow pulses. Reading them needs the
//!   AppKit or the desktop's settings service, which the app does not link.

/// Whether the system asks for reduced motion now. `false` where it cannot
/// be read.
pub fn reduced() -> bool {
    system::reduced()
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    /// Whether *Show animations in Windows* is off.
    pub fn reduced() -> bool {
        let mut animations: windows_sys::core::BOOL = 1;
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the memory
        // given, which is `animations`, alive for the call.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animations as *mut windows_sys::core::BOOL).cast(),
                0,
            )
        };
        read != 0 && animations == 0
    }
}

#[cfg(target_arch = "wasm32")]
mod system {
    /// Whether the browser's `prefers-reduced-motion` is `reduce`.
    pub fn reduced() -> bool {
        web_sys::window()
            .and_then(|window| window.match_media("(prefers-reduced-motion: reduce)").ok())
            .flatten()
            .is_some_and(|query| query.matches())
    }
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
mod system {
    /// Not read on this platform.
    pub fn reduced() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    // Where the setting is not read, the glow pulses.
    #[cfg(not(windows))]
    #[test]
    fn where_it_is_not_read_motion_is_not_reduced() {
        assert!(!super::reduced());
    }
}
