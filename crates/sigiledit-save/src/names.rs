// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Names that clash with nothing: a file the save makes never takes the
//! name of one already there. Names are compared ignoring case on every
//! platform, as the Windows and macOS file systems compare them.

// The folder backups go in, in the deepest folder the saved files share,
// and what a temporary file's name ends with. Both are the model's, so that
// opening a folder passes over them.
pub use sigiledit_model::open::{BACKUP_FOLDER, TEMP_SUFFIX};

/// `wanted`, or, when a name in `existing` is the same ignoring case,
/// `wanted` with ` (2)`, ` (3)` and so on before its extension: the first
/// that clashes with none.
pub fn unique_name<'a>(existing: impl IntoIterator<Item = &'a str>, wanted: &str) -> String {
    let taken: Vec<String> = existing.into_iter().map(str::to_lowercase).collect();
    let free = |name: &str| !taken.contains(&name.to_lowercase());
    if free(wanted) {
        return wanted.to_owned();
    }
    // The extension starts at the last dot, unless the name starts with it.
    let (stem, extension) = match wanted.rfind('.') {
        Some(at) if at > 0 => wanted.split_at(at),
        _ => (wanted, ""),
    };
    (2..)
        .map(|number| format!("{stem} ({number}){extension}"))
        .find(|name| free(name))
        .expect("some number is free")
}

/// `‹stem›‹first›` and `‹stem›‹second›`, or when either clashes with a name
/// in `existing`, ignoring case, both with the lowest ` (2)`, ` (3)` and so
/// on that is free for both: a pair of files that belong together, such as
/// `changelog (2).csv` and `changelog (2).json`.
pub fn unique_pair<'a>(
    existing: impl IntoIterator<Item = &'a str>,
    stem: &str,
    first: &str,
    second: &str,
) -> (String, String) {
    let taken: Vec<String> = existing.into_iter().map(str::to_lowercase).collect();
    let free = |name: &str| !taken.contains(&name.to_lowercase());
    std::iter::once(stem.to_owned())
        .chain((2..).map(|number| format!("{stem} ({number})")))
        .map(|stem| (format!("{stem}{first}"), format!("{stem}{second}")))
        .find(|(a, b)| free(a) && free(b))
        .expect("some number is free")
}

/// The name of the temporary file a file named `target` is first written
/// to, in its own folder, beside the names in `existing`:
/// `.‹target›.sigiledit-tmp`, made unique.
pub fn temp_name<'a>(target: &str, existing: impl IntoIterator<Item = &'a str>) -> String {
    unique_name(existing, &format!(".{target}{TEMP_SUFFIX}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_name_is_kept() {
        assert_eq!(unique_name(["a.dcm", "b.dcm"], "c.dcm"), "c.dcm");
        assert_eq!(unique_name([], "c.dcm"), "c.dcm");
    }

    #[test]
    fn a_clash_gets_a_number_before_the_extension() {
        assert_eq!(unique_name(["ct-001.dcm"], "ct-001.dcm"), "ct-001 (2).dcm");
        assert_eq!(
            unique_name(["ct-001.dcm", "ct-001 (2).dcm"], "ct-001.dcm"),
            "ct-001 (3).dcm"
        );
        assert_eq!(unique_name(["IM1"], "IM1"), "IM1 (2)");
        assert_eq!(unique_name([".hidden"], ".hidden"), ".hidden (2)");
        assert_eq!(
            unique_name(["a.tar.gz"], "a.tar.gz"),
            "a.tar (2).gz",
            "only the last extension"
        );
    }

    #[test]
    fn names_that_differ_only_in_case_clash() {
        assert_eq!(unique_name(["CT-001.DCM"], "ct-001.dcm"), "ct-001 (2).dcm");
        assert_eq!(
            unique_name(["ct-001.dcm", "CT-001 (2).dcm"], "Ct-001.dcm"),
            "Ct-001 (3).dcm"
        );
    }

    #[test]
    fn a_pair_takes_the_lowest_number_free_for_both() {
        assert_eq!(
            unique_pair(["a.dcm"], "changelog", ".csv", ".json"),
            ("changelog.csv".to_owned(), "changelog.json".to_owned())
        );
        assert_eq!(
            unique_pair(
                ["CHANGELOG.JSON", "changelog (2).csv"],
                "changelog",
                ".csv",
                ".json"
            ),
            (
                "changelog (3).csv".to_owned(),
                "changelog (3).json".to_owned()
            )
        );
    }

    #[test]
    fn a_temporary_file_is_hidden_beside_its_target() {
        assert_eq!(temp_name("ct-001.dcm", []), ".ct-001.dcm.sigiledit-tmp");
        assert_eq!(
            temp_name("ct-001.dcm", [".CT-001.DCM.sigiledit-tmp"]),
            ".ct-001.dcm (2).sigiledit-tmp"
        );
    }
}
