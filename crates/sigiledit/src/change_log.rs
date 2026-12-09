// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The change logs the app keeps (requirement 9.5): every save writes one,
//! as JSON, to the app's data folder, beside the recovery file and as
//! private as it, named for when the save was made, in UTC:
//! `changelog-20261207-140200.json`. File › Export Change Log… writes the
//! newest as `changelog.csv` and `changelog.json` to a folder the user
//! picks. The save engine works out the rows and writes them
//! ([`sigiledit_save::change_log`]); this module names and finds the files.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use sigiledit_model::workspace::display_path;
use sigiledit_save::{ChangeLog, SaveFs, unique_name, unique_pair};

/// What a kept change log's name starts with.
pub const PREFIX: &str = "changelog-";
/// What it ends with.
pub const EXTENSION: &str = ".json";

/// The line above *Also export it as CSV and JSON* (Save page).
pub const WRITTEN_WITH_EVERY_SAVE: &str = "A change log is written with every save.";

/// When a save is made: as the log records it, in local time, such as
/// `2026-12-07T14:02:00+01:00`, and as its file is named, in UTC, such as
/// `20261207-130200`. The name is in UTC, which never goes back as local
/// time can (a daylight-saving change, a new time zone), so the newest log
/// is the last by name. In the web build, from the browser's clock.
pub fn now() -> (String, String) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let now = chrono::Local::now();
        (
            now.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            now.with_timezone(&chrono::Utc)
                .format("%Y%m%d-%H%M%S")
                .to_string(),
        )
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::change_log_now()
    }
}

/// Where the change log of a save made at `stamp` goes in the data folder
/// `dir`: `changelog-‹stamp›.json`, or with ` (2)` and so on when that is
/// taken, so no log is ever overwritten.
pub fn data_file(dir: &Path, stamp: &str, fs: &dyn SaveFs) -> PathBuf {
    let listing = fs.list(dir).unwrap_or_default();
    let name = unique_name(
        listing.iter().map(String::as_str),
        &format!("{PREFIX}{stamp}{EXTENSION}"),
    );
    dir.join(name)
}

/// The newest change log kept in `dir`: the last by name, as the names
/// sort by when the save was made. `None` when there is none.
pub fn newest(dir: &Path, fs: &dyn SaveFs) -> Option<PathBuf> {
    fs.list(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name.starts_with(PREFIX) && name.ends_with(EXTENSION))
        .max_by(|a, b| sort_key(a).cmp(&sort_key(b)))
        .map(|name| dir.join(name))
}

/// A kept log's name, sorting by its stamp, then by the number a clash
/// gave it: `changelog-x (10).json` after `changelog-x (9).json`.
fn sort_key(name: &str) -> (String, u32) {
    let stem = &name[PREFIX.len()..name.len() - EXTENSION.len()];
    match stem.rsplit_once(" (") {
        Some((stamp, number)) => (
            stamp.to_owned(),
            number.trim_end_matches(')').parse().unwrap_or(0),
        ),
        None => (stem.to_owned(), 1),
    }
}

/// File › Export Change Log…: writes the newest change log kept in `dir`
/// to `folder` as `changelog.csv` and `changelog.json`, with ` (2)` and so
/// on when either is taken there. Returns the files written, or what went
/// wrong.
pub fn export_newest(
    dir: &Path,
    folder: &Path,
    fs: &dyn SaveFs,
) -> Result<(PathBuf, PathBuf), String> {
    let newest = newest(dir, fs).ok_or_else(|| "No change log has been written yet.".to_owned())?;
    let mut text = String::new();
    fs.read_back(&newest)
        .and_then(|mut read| read.read_to_string(&mut text))
        .map_err(|error| format!("{}: {error}", display_path(&newest)))?;
    let log = ChangeLog::from_json(&text)
        .map_err(|error| format!("{}: {error}", display_path(&newest)))?;
    let listing = fs.list(folder).unwrap_or_default();
    let (csv, json) = unique_pair(
        listing.iter().map(String::as_str),
        "changelog",
        ".csv",
        ".json",
    );
    let (csv, json) = (folder.join(csv), folder.join(json));
    log.export(&csv, &json, fs)?;
    Ok((csv, json))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_save::StdSaveFs;

    /// A folder of its own under the system's temporary folder.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sigiledit-change-logs-{test}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn log(saved: &str) -> ChangeLog {
        ChangeLog {
            version: sigiledit_save::CHANGE_LOG_VERSION,
            saved: saved.to_owned(),
            mode: "in place".to_owned(),
            rows: Vec::new(),
        }
    }

    #[test]
    fn each_save_gets_a_file_of_its_own_and_the_newest_is_found() {
        let dir = Dir::new("names");
        assert_eq!(newest(&dir.0, &StdSaveFs), None);
        let first = data_file(&dir.0, "20261207-140200", &StdSaveFs);
        assert_eq!(first, dir.0.join("changelog-20261207-140200.json"));
        std::fs::write(&first, log("first").to_json()).unwrap();
        // The same second again: a name of its own.
        let again = data_file(&dir.0, "20261207-140200", &StdSaveFs);
        assert_eq!(again, dir.0.join("changelog-20261207-140200 (2).json"));
        std::fs::write(&again, log("again").to_json()).unwrap();
        std::fs::write(dir.0.join("changelog-20261206-235959.json"), "{}").unwrap();
        std::fs::write(dir.0.join("recovery.json"), "{}").unwrap();
        assert_eq!(newest(&dir.0, &StdSaveFs), Some(again));
    }

    #[test]
    fn the_newest_log_is_exported_as_csv_and_json_beside_what_is_there() {
        let dir = Dir::new("export");
        let data = dir.0.join("data");
        let out = dir.0.join("out");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        assert_eq!(
            export_newest(&data, &out, &StdSaveFs),
            Err("No change log has been written yet.".to_owned())
        );
        std::fs::write(
            data.join("changelog-20261206-100000.json"),
            log("old").to_json(),
        )
        .unwrap();
        std::fs::write(
            data.join("changelog-20261207-100000.json"),
            log("new").to_json(),
        )
        .unwrap();
        std::fs::write(out.join("CHANGELOG.CSV"), "taken").unwrap();
        let (csv, json) = export_newest(&data, &out, &StdSaveFs).unwrap();
        assert_eq!(csv, out.join("changelog (2).csv"));
        assert_eq!(json, out.join("changelog (2).json"));
        let read = ChangeLog::from_json(&std::fs::read_to_string(&json).unwrap()).unwrap();
        assert_eq!(read.saved, "new");
        assert!(
            std::fs::read_to_string(&csv)
                .unwrap()
                .starts_with("File,Tag,Old value,New value,Source,Action,Override")
        );

        std::fs::write(data.join("changelog-20261208-100000.json"), "not a log").unwrap();
        let error = export_newest(&data, &out, &StdSaveFs).unwrap_err();
        assert!(error.contains("changelog-20261208-100000.json"), "{error}");
    }
}
