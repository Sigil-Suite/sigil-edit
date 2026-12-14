// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The "Not for clinical use" statement (1.20): its one wording, which the
//! app shows on first launch, in Help › Not for Clinical Use Statement and
//! in Help › About SigilEdit, and which the README and the Instructions for
//! Use hold.

/// The statement's three paragraphs, as on the First launch design page, as
/// a string literal, so that `concat!` can take it (the app's About text
/// does).
#[macro_export]
macro_rules! statement_text {
    () => {
        "SigilEdit is a DICOM inspection and editing utility. It is not a medical device.\n\n\
         It is not intended for diagnosis or for treatment decisions.\n\n\
         Any object edited with SigilEdit must be verified in your clinical system before it is used clinically."
    };
}

/// The statement's three paragraphs, separated by blank lines.
pub const STATEMENT_TEXT: &str = statement_text!();

/// The statement's heading.
pub const HEADING: &str = "Not for clinical use";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_has_three_paragraphs() {
        let paragraphs: Vec<_> = STATEMENT_TEXT.split("\n\n").collect();
        assert_eq!(paragraphs.len(), 3);
        assert!(paragraphs.iter().all(|p| !p.contains('\n')));
        assert_eq!(
            paragraphs[0],
            "SigilEdit is a DICOM inspection and editing utility. It is not a medical device."
        );
    }
}
