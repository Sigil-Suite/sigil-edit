// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The facts SigilEdit shows that its Instructions for Use (IFU) also state,
//! kept in one place without Slint so that the IFU tool (`tools/ifu`) can
//! read them: no crate may depend on the app, and only the app on Slint.
//!
//! - [`menus`]: the menu bar's table, with every item and shortcut.
//! - [`statement`]: the "Not for clinical use" statement.
//! - [`KNOWN_LIMITATIONS`]: the known limitations, which the IFU and the
//!   release note both read.
//! - [`BUILT_BY`] and [`FACTORY_URL`]: the line Help › About SigilEdit
//!   shows, and where it links.
//! - [`ifu_file_name`]: the name the IFU's HTML is shipped under.

pub mod menus;
pub mod statement;

/// The known limitations of this version, as Markdown: one `- ` bullet
/// each. The IFU's *Known limitations* section is generated from it, and
/// the release note quotes it.
pub const KNOWN_LIMITATIONS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/known-limitations.md"));

/// The line Help › About SigilEdit shows beside *Made with Slint*.
pub const BUILT_BY: &str = "Built by Sigil Factory";

/// The Sigil Factory site, which [`BUILT_BY`] links to.
pub const FACTORY_URL: &str = "https://www.sigil-suite.com/factory/";

/// The IFU's title, as Help › Instructions for Use names it.
pub const IFU_TITLE: &str = "Instructions for Use";

/// The name of the IFU's single HTML file for `version`, as the
/// installers, the disk image and the pipeline artifact carry it:
/// `SigilEdit-IFU-0.4.0.html`. The web build serves it as
/// [`WEB_IFU_FILE`] instead.
pub fn ifu_file_name(version: &str) -> String {
    format!("SigilEdit-IFU-{version}.html")
}

/// The name the web build serves the IFU under, beside its `index.html`.
pub const WEB_IFU_FILE: &str = "ifu.html";

/// The known limitations, one per bullet of [`KNOWN_LIMITATIONS`], each
/// without its `- ` and with its wrapped lines joined.
pub fn known_limitations() -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    for line in KNOWN_LIMITATIONS.lines() {
        if let Some(item) = line.strip_prefix("- ") {
            items.push(item.trim().to_owned());
        } else if let (Some(last), false) = (items.last_mut(), line.trim().is_empty()) {
            last.push(' ');
            last.push_str(line.trim());
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_limitations_are_bullets() {
        let items = known_limitations();
        assert!(!items.is_empty());
        assert!(
            items
                .iter()
                .all(|item| !item.is_empty() && !item.contains('\n'))
        );
        // Only bullets, and the header comment, which is no bullet.
        for line in KNOWN_LIMITATIONS.lines() {
            assert!(
                line.is_empty()
                    || line.starts_with("- ")
                    || line.starts_with("  ")
                    || line.starts_with("<!--")
                    || line.starts_with("#"),
                "{line:?}"
            );
        }
        assert!(!KNOWN_LIMITATIONS.contains('\r'), "LF line endings");
    }

    #[test]
    fn the_ifu_file_is_named_by_version() {
        assert_eq!(ifu_file_name("0.4.0"), "SigilEdit-IFU-0.4.0.html");
    }

    #[test]
    fn the_factory_link_is_the_sites() {
        assert_eq!(FACTORY_URL, "https://www.sigil-suite.com/factory/");
        assert!(BUILT_BY.contains("Sigil Factory"));
    }
}
