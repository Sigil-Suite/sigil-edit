// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The text of Help › About SigilEdit.

use crate::statement::statement_text;

/// The About text: the app's name and version, the "Not for clinical use"
/// statement (1.20), its licence, and the attribution that Slint's
/// royalty-free licence requires.
pub const ABOUT_TEXT: &str = concat!(
    "SigilEdit ",
    env!("CARGO_PKG_VERSION"),
    "\n\n",
    "Not for clinical use\n\n",
    statement_text!(),
    "\n\n",
    "Licensed under the Mozilla Public License 2.0.\n\n",
    "Made with Slint (https://slint.dev), used under the Slint Royalty-free License."
);

#[cfg(test)]
mod tests {
    use super::ABOUT_TEXT;
    use crate::statement::{HEADING, STATEMENT_TEXT};

    #[test]
    fn names_the_app_and_its_version() {
        assert!(ABOUT_TEXT.starts_with(&format!("SigilEdit {}", env!("CARGO_PKG_VERSION"))));
    }

    #[test]
    fn holds_the_statement() {
        assert!(ABOUT_TEXT.contains(&format!("{HEADING}\n\n{STATEMENT_TEXT}")));
    }

    #[test]
    fn states_the_mpl_licence() {
        assert!(ABOUT_TEXT.contains("Mozilla Public License 2.0"));
    }

    #[test]
    fn attributes_slint() {
        assert!(ABOUT_TEXT.contains("Made with Slint"));
        assert!(ABOUT_TEXT.contains("https://slint.dev"));
    }
}
