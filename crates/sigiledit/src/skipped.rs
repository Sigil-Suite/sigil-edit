// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The texts of the Files skipped dialog (Dialogs and states page, 2.1):
//! shown after an open when some files were not opened.
//!
//! - The title is the count: *1 file skipped*, *3 files skipped*.
//! - The summary: *Opened 1,251 of 1,254 files from ~/DICOM/SE-0001. Only
//!   DICOM Part 10 files are opened.*
//! - One row per file: its name, from the folder that was opened, and its
//!   reason.
//! - *Copy list* copies every file's full location and reason, one per
//!   line, separated by a tab.

use std::path::Path;

use sigiledit_model::workspace::display_path;
use sigiledit_model::{Location, OpenReport};

/// One row of the list: the file and why it was skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The file, from the folder that was opened.
    pub name: String,
    /// Why it was skipped.
    pub reason: String,
}

/// `n` with a comma between each group of three digits: `1,254`. Kept
/// here for this module's callers; it lives in [`sigiledit_model::text`].
pub use sigiledit_model::text::group_thousands;

/// The dialog's title for `n` skipped files.
pub fn title(n: usize) -> String {
    if n == 1 {
        "1 file skipped".to_owned()
    } else {
        format!("{} files skipped", group_thousands(n))
    }
}

/// The line under the title: how many files of how many opened, from where.
pub fn summary(report: &OpenReport) -> String {
    format!(
        "Opened {} of {} files from {}. Only DICOM Part 10 files are opened.",
        group_thousands(report.opened),
        group_thousands(report.found),
        display_path(&report.root)
    )
}

/// The path a location is under: the file itself, or its zip archive.
fn disk_path(location: &Location) -> &Path {
    match location {
        Location::Disk(path) => path,
        Location::ZipEntry { archive, .. } => archive,
    }
}

/// How the list names `location`: from the folder opened, or when a file
/// was opened (a zip archive, a DICOMDIR), from the folder it is in.
/// Anything elsewhere is named in full.
pub fn name(location: &Location, root: &Path) -> String {
    let path = disk_path(location);
    if path.starts_with(root) {
        return location.relative_to(root);
    }
    match root.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && path.starts_with(parent) => {
            location.relative_to(parent)
        }
        _ => location.to_string(),
    }
}

/// The rows of the list, in the order the files were found.
pub fn rows(report: &OpenReport) -> Vec<Row> {
    report
        .skipped
        .iter()
        .map(|skipped| Row {
            name: name(&skipped.location, &report.root),
            reason: skipped.reason.to_string(),
        })
        .collect()
}

/// What *Copy list* copies: each file's full location, a tab and its
/// reason, one file per line.
pub fn list_text(report: &OpenReport) -> String {
    report
        .skipped
        .iter()
        .map(|skipped| format!("{}\t{}\n", skipped.location, skipped.reason))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::{OpenSkipReason, SkipReason, Skipped};
    use std::path::PathBuf;

    fn disk(path: &str) -> Location {
        Location::Disk(PathBuf::from(path))
    }

    fn report(root: &str, opened: usize, skipped: Vec<(Location, OpenSkipReason)>) -> OpenReport {
        OpenReport {
            opened,
            found: opened + skipped.len(),
            skipped: skipped
                .into_iter()
                .map(|(location, reason)| Skipped { location, reason })
                .collect(),
            root: PathBuf::from(root),
        }
    }

    #[test]
    fn thousands_are_grouped_with_commas() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1_000), "1,000");
        assert_eq!(group_thousands(1_254), "1,254");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn the_title_is_the_count_singular_or_plural() {
        assert_eq!(title(1), "1 file skipped");
        assert_eq!(title(3), "3 files skipped");
        assert_eq!(title(1_200), "1,200 files skipped");
    }

    #[test]
    fn the_summary_gives_the_counts_and_the_folder() {
        let report = report(
            "/DICOM/SE-0001",
            1_251,
            vec![
                (disk("/DICOM/SE-0001/a"), OpenSkipReason::CouldNotRead),
                (disk("/DICOM/SE-0001/b"), OpenSkipReason::CouldNotRead),
                (disk("/DICOM/SE-0001/c"), OpenSkipReason::CouldNotRead),
            ],
        );
        assert_eq!(
            summary(&report),
            "Opened 1,251 of 1,254 files from /DICOM/SE-0001. Only DICOM Part 10 files are opened."
        );
    }

    #[test]
    fn rows_name_files_from_the_folder_opened() {
        let report = report(
            "/DICOM/SE-0001",
            2,
            vec![
                (
                    disk("/DICOM/SE-0001/notes.txt"),
                    OpenSkipReason::Parse(SkipReason::NotPart10),
                ),
                (
                    disk("/DICOM/SE-0001/ct/CT_0045.dcm"),
                    OpenSkipReason::Parse(SkipReason::Truncated),
                ),
                (
                    Location::ZipEntry {
                        archive: PathBuf::from("/DICOM/SE-0001/plan.zip"),
                        entry: "raw_0001".to_owned(),
                    },
                    OpenSkipReason::Parse(SkipReason::NoFileMeta),
                ),
            ],
        );
        assert_eq!(
            rows(&report),
            [
                Row {
                    name: "notes.txt".to_owned(),
                    reason: "Not a DICOM Part 10 file".to_owned()
                },
                Row {
                    name: "ct/CT_0045.dcm".to_owned(),
                    reason: "File ends before its data does".to_owned()
                },
                Row {
                    name: "plan.zip › raw_0001".to_owned(),
                    reason: "No File Meta Information".to_owned()
                },
            ]
        );
    }

    #[test]
    fn rows_of_an_opened_file_are_named_from_its_folder() {
        // A DICOMDIR: its missing files are beside it.
        let dicomdir = report(
            "/media/DICOMDIR",
            0,
            vec![(disk("/media/CT/IM1"), OpenSkipReason::MissingFromDicomdir)],
        );
        assert_eq!(rows(&dicomdir)[0].name, "CT/IM1");
        // A zip archive: its entries.
        let zip = report(
            "/data/plan.zip",
            0,
            vec![(
                Location::ZipEntry {
                    archive: PathBuf::from("/data/plan.zip"),
                    entry: "inner.zip".to_owned(),
                },
                OpenSkipReason::Parse(SkipReason::NotPart10),
            )],
        );
        assert_eq!(rows(&zip)[0].name, "plan.zip › inner.zip");
        // One file given alone.
        let single = report(
            "/data/notes.txt",
            0,
            vec![(
                disk("/data/notes.txt"),
                OpenSkipReason::Parse(SkipReason::NotPart10),
            )],
        );
        assert_eq!(rows(&single)[0].name, "notes.txt");
        // Somewhere else entirely.
        assert_eq!(name(&disk("/other/x"), Path::new("/data/p")), "/other/x");
    }

    #[test]
    fn the_copied_list_has_full_locations_and_reasons() {
        let report = report(
            "/data",
            1,
            vec![
                (
                    disk("/data/notes.txt"),
                    OpenSkipReason::Parse(SkipReason::NotPart10),
                ),
                (
                    Location::ZipEntry {
                        archive: PathBuf::from("/data/a.zip"),
                        entry: "x/y.dcm".to_owned(),
                    },
                    OpenSkipReason::CouldNotReadZip,
                ),
            ],
        );
        assert_eq!(
            list_text(&report),
            "/data/notes.txt\tNot a DICOM Part 10 file\n\
             /data/a.zip › x/y.dcm\tCould not read from zip archive\n"
        );
    }
}
