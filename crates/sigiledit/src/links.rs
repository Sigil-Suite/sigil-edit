// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Opening the tag info card's links to the DICOM Standard (requirement
//! 3.8) in the system browser.
//!
//! A link opens only when the user clicks it, and only a link of the card
//! on screen ([`crate::session`] checks). SigilEdit itself makes no network
//! request: the browser loads the page, as for any link the user follows.
//! The web build has no system browser to hand a link to, so the card shows
//! no links there ([`CAN_OPEN_LINKS`]).

/// Opens a link the user clicked.
pub trait LinkOpener {
    /// Opens `url`.
    fn open(&self, url: &str);
}

/// Whether this build can open links: the desktop builds can, the web
/// build cannot.
pub const CAN_OPEN_LINKS: bool = cfg!(not(target_arch = "wasm32"));

/// The system browser, on the desktop.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemBrowser;

#[cfg(not(target_arch = "wasm32"))]
impl LinkOpener for SystemBrowser {
    fn open(&self, url: &str) {
        // Nothing to tell the user if no browser starts: the card stays as
        // it was.
        let _ = open::that_detached(url);
    }
}

/// Opens nothing: where there is no system browser, and for tests that
/// click no links.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLinks;

impl LinkOpener for NoLinks {
    fn open(&self, _url: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_build_opens_links() {
        assert_eq!(CAN_OPEN_LINKS, !cfg!(target_arch = "wasm32"));
        NoLinks.open("https://example.invalid/");
    }
}
