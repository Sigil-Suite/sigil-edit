// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The "Not for clinical use" statement (1.20): its one wording, shown on
//! first launch, in Help › Not for Clinical Use Statement, in Help › About
//! SigilEdit and in the README, and the rule for when the user must accept it
//! again.

/// The statement's three paragraphs, as on the First launch design page, as a
/// string literal, so that `concat!` can take it (see [`crate::about`]).
macro_rules! statement_text {
    () => {
        "SigilEdit is a DICOM inspection and editing utility. It is not a medical device.\n\n\
         It is not intended for diagnosis or for treatment decisions.\n\n\
         Any object edited with SigilEdit must be verified in your clinical system before it is used clinically."
    };
}
pub(crate) use statement_text;

/// The statement's three paragraphs, separated by blank lines.
pub const STATEMENT_TEXT: &str = statement_text!();

/// The statement's heading.
pub const HEADING: &str = "Not for clinical use";

/// The major number of `version`: its first dot-separated number. `None`
/// when that is not a number.
pub fn major_of(version: &str) -> Option<u64> {
    version.split('.').next()?.parse().ok()
}

/// The major number of this build's version. An acceptance covers every
/// version with the same major number.
pub fn current_major() -> u64 {
    major_of(env!("CARGO_PKG_VERSION")).expect("the crate version starts with a number")
}

/// Whether the statement must be shown, given the major version the user
/// last accepted it for, if any. An acceptance by a newer build covers an
/// older one.
pub fn needs_statement(accepted_major: Option<u64>, current_major: u64) -> bool {
    accepted_major.is_none_or(|accepted| accepted < current_major)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn major_of_reads_the_first_number() {
        assert_eq!(major_of("0.1.0"), Some(0));
        assert_eq!(major_of("2.10.3"), Some(2));
        assert_eq!(major_of("7"), Some(7));
    }

    #[test]
    fn major_of_is_none_without_a_number() {
        assert_eq!(major_of(""), None);
        assert_eq!(major_of("x.1"), None);
        assert_eq!(major_of("-1.0"), None);
    }

    #[test]
    fn current_major_is_the_crate_major() {
        let expected: u64 = env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap();
        assert_eq!(current_major(), expected);
    }

    #[test]
    fn needs_statement_without_an_acceptance() {
        assert!(needs_statement(None, 0));
        assert!(needs_statement(None, 3));
    }

    #[test]
    fn same_major_needs_no_statement() {
        assert!(!needs_statement(Some(0), 0));
        assert!(!needs_statement(Some(3), 3));
    }

    #[test]
    fn newer_build_needs_the_statement_again() {
        assert!(needs_statement(Some(0), 1));
        assert!(needs_statement(Some(2), 3));
    }

    #[test]
    fn older_build_is_covered_by_a_newer_acceptance() {
        assert!(!needs_statement(Some(4), 3));
    }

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

    fn normalised(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readme_holds_the_statement() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("the repository root");
        let readme = std::fs::read_to_string(root.join("README.md")).expect("the README is read");
        assert!(normalised(&readme).contains(&normalised(STATEMENT_TEXT)));
        assert!(readme.contains(&format!("## {HEADING}")));
    }
}
