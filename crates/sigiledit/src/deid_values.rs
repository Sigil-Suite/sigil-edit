// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The replacement values the De-identify dialog saves per patient
//! (requirement 7.2): what the user typed for each attribute and the date
//! offset, so the next export of the same patient can use them again.
//!
//! They link a real patient to the new identity, so they are kept only on
//! this machine, in one file in the app's data folder beside the change
//! logs ([`crate::recovery::RecoveryStore::data_dir`]), [`FILE_NAME`],
//! with the recovery file's permissions: on macOS and Linux the folder is
//! created `0700` and the file `0600`. Nothing in it goes over the network.
//! The web build and the tests without a data folder keep none.
//!
//! - Each patient's values are keyed by its Patient ID and Issuer of
//!   Patient ID, as written; the *(no Patient ID)* group has none.
//! - [`DeidValuesStore::save`] writes only when the user starts a run with
//!   *Save these values for this patient* ticked, never on a keystroke.
//! - [`DeidValuesStore::forget`] clears one patient's values, and removes
//!   the file once no patient has any.
//! - A file that cannot be read, or that a newer build wrote, is reported
//!   and treated as holding nothing. Before a run saves values,
//!   [`DeidValuesStore::move_aside`] renames it to
//!   `deid-values.json.bad` ([`BAD_SUFFIX`]), so the next save starts a
//!   fresh file and the other patients' values it held are kept there,
//!   never lost without a word.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use sigiledit_model::PatientKey;

use crate::recovery::{create_private_dir, create_private_file};

/// The file's name in the app's data folder.
pub const FILE_NAME: &str = "deid-values.json";

/// What a file that cannot be read is renamed with: `deid-values.json.bad`.
pub const BAD_SUFFIX: &str = ".bad";

/// The version of the file's layout.
const VERSION: u32 = 1;

/// One patient's saved values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedValues {
    /// The value typed for each attribute, by tag as `(0010,0020)`. Only
    /// typed values are kept: an empty field keeps the profile's default.
    /// Patient Name and Patient ID are kept empty when they were cleared,
    /// so the dialog does not fill in its pseudonym again.
    pub values: BTreeMap<String, String>,
    /// The date offset as typed, such as `-42 days`; empty when none was.
    #[serde(default)]
    pub offset: String,
}

impl SavedValues {
    /// The values by tag (group in the high 16 bits), in tag order. An
    /// entry whose tag cannot be read is left out.
    pub fn by_tag(&self) -> Vec<(u32, String)> {
        self.values
            .iter()
            .filter_map(|(tag, value)| Some((parse_tag(tag)?, value.clone())))
            .collect()
    }

    /// Sets the value of `tag`.
    pub fn insert(&mut self, tag: u32, value: impl Into<String>) {
        self.values.insert(tag_text(tag), value.into());
    }

    /// Whether nothing is saved.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.offset.trim().is_empty()
    }
}

/// `tag` as the file writes it: `(0010,0020)`.
pub fn tag_text(tag: u32) -> String {
    format!("({:04X},{:04X})", tag >> 16, tag & 0xFFFF)
}

/// The tag written as `(gggg,eeee)`.
fn parse_tag(text: &str) -> Option<u32> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let (group, element) = inner.split_once(',')?;
    if group.len() != 4 || element.len() != 4 {
        return None;
    }
    let group = u32::from_str_radix(group, 16).ok()?;
    let element = u32::from_str_radix(element, 16).ok()?;
    Some(group << 16 | element)
}

/// One patient's entry in the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    patient_id: String,
    issuer: String,
    #[serde(flatten)]
    saved: SavedValues,
}

/// The file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    version: u32,
    patients: Vec<Entry>,
}

/// The Patient ID and issuer of `key`; `None` for the *(no Patient ID)*
/// group, which has no values saved.
fn ids(key: &PatientKey) -> Option<(&str, &str)> {
    match key {
        PatientKey::Patient { id, issuer } => Some((id, issuer)),
        PatientKey::NoPatientId => None,
    }
}

/// Where the saved values are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeidValuesStore {
    path: PathBuf,
}

impl DeidValuesStore {
    /// A store for the file at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The store in the app's data folder `dir`: `<dir>/deid-values.json`.
    pub fn in_data_dir(dir: &Path) -> Self {
        Self::new(dir.join(FILE_NAME))
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether values can be saved for `key`: not for the *(no Patient ID)*
    /// group.
    pub fn can_save(key: &PatientKey) -> bool {
        ids(key).is_some()
    }

    /// Every entry in the file: none when there is no file. An error, with
    /// its reason, when it cannot be read.
    fn read(&self) -> Result<Stored, String> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Stored::default()),
            Err(error) => return Err(format!("the file could not be read: {error}")),
        };
        let stored: Stored = serde_json::from_str(&text)
            .map_err(|error| format!("the file could not be used: {error}"))?;
        if stored.version != VERSION {
            return Err(format!(
                "the file's version {} is not one this build reads",
                stored.version
            ));
        }
        Ok(stored)
    }

    /// The values saved for `key`: `Ok(None)` when there are none. A file
    /// that cannot be read gives its reason, and holds nothing usable.
    pub fn load(&self, key: &PatientKey) -> Result<Option<SavedValues>, String> {
        let Some((id, issuer)) = ids(key) else {
            return Ok(None);
        };
        Ok(self
            .read()?
            .patients
            .into_iter()
            .find(|entry| entry.patient_id == id && entry.issuer == issuer)
            .map(|entry| entry.saved))
    }

    /// Saves `saved` for `key`, replacing what was saved for it. Other
    /// patients' values are kept; a file that cannot be read is replaced.
    pub fn save(&self, key: &PatientKey, saved: &SavedValues) -> io::Result<()> {
        let Some((id, issuer)) = ids(key) else {
            return Err(io::Error::other(
                "a patient with no Patient ID has no saved values",
            ));
        };
        let mut stored = self.read().unwrap_or_default();
        stored.version = VERSION;
        stored
            .patients
            .retain(|entry| !(entry.patient_id == id && entry.issuer == issuer));
        stored.patients.push(Entry {
            patient_id: id.to_owned(),
            issuer: issuer.to_owned(),
            saved: saved.clone(),
        });
        self.write(&stored)
    }

    /// Before a run: when the file is there but cannot be read, or was
    /// written by a build whose version this one does not read, renames it
    /// to `deid-values.json.bad`, or `deid-values (2).json.bad` and so on
    /// when that is taken, so saving starts a fresh file and nothing in it
    /// is lost. Returns the new path, or `None` when nothing was moved: no
    /// file, or one that reads.
    pub fn move_aside(&self) -> io::Result<Option<PathBuf>> {
        if !self.path.exists() || self.read().is_ok() {
            return Ok(None);
        }
        let folder = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("the saved values' path has no folder"))?;
        // Compared ignoring case, as the Windows and macOS file systems do.
        let taken: Vec<String> = fs::read_dir(folder)?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
            .collect();
        let stem = FILE_NAME.trim_end_matches(".json");
        let name = std::iter::once(format!("{FILE_NAME}{BAD_SUFFIX}"))
            .chain((2..).map(|number| format!("{stem} ({number}).json{BAD_SUFFIX}")))
            .find(|name| !taken.contains(&name.to_lowercase()))
            .expect("some number is free");
        let bad = folder.join(name);
        fs::rename(&self.path, &bad)?;
        Ok(Some(bad))
    }

    /// Clears the values saved for `key` (*Forget saved values*). The file
    /// is removed once no patient has values in it.
    pub fn forget(&self, key: &PatientKey) -> io::Result<()> {
        let Some((id, issuer)) = ids(key) else {
            return Ok(());
        };
        // A file that cannot be read keeps nothing.
        let mut stored = self.read().unwrap_or_default();
        stored
            .patients
            .retain(|entry| !(entry.patient_id == id && entry.issuer == issuer));
        if stored.patients.is_empty() {
            return match fs::remove_file(&self.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        self.write(&stored)
    }

    /// Writes `stored`, readable only by the user, through a temporary
    /// file renamed over it, so a failed write never leaves half a file.
    fn write(&self, stored: &Stored) -> io::Result<()> {
        let folder = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("the saved values' path has no folder"))?;
        create_private_dir(folder)?;
        let json = serde_json::to_string_pretty(stored).map_err(io::Error::other)?;
        let temp = folder.join(format!("{FILE_NAME}.tmp"));
        let written = (|| {
            let mut file = create_private_file(&temp)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()
            // The handle is dropped here, before the rename: Windows cannot
            // rename an open file.
        })();
        written
            .and_then(|()| fs::rename(&temp, &self.path))
            .inspect_err(|_| {
                let _ = fs::remove_file(&temp);
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::APP_FOLDER;

    /// A temporary folder, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sigiledit-deid-values-{test}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn patient(id: &str) -> PatientKey {
        PatientKey::from_parts(id.to_owned(), String::new())
    }

    fn pt03() -> SavedValues {
        let mut saved = SavedValues {
            offset: "-42 days".into(),
            ..SavedValues::default()
        };
        saved.insert(0x0010_0010, "STUDY01^PT03");
        saved.insert(0x0010_0020, "PT03");
        saved
    }

    // @req-7.2 @unit: values saved for a patient come back for that
    // patient, and not for another.
    #[test]
    fn values_round_trip_for_one_patient_only() {
        let dir = TempDir::new("round-trip");
        let store = DeidValuesStore::in_data_dir(&dir.0.join(APP_FOLDER));
        let first = patient("SYN-0001");
        let second = patient("SYN-0002");
        assert_eq!(store.load(&first), Ok(None), "no file yet");
        store.save(&first, &pt03()).unwrap();
        assert_eq!(store.load(&first), Ok(Some(pt03())));
        assert_eq!(store.load(&second), Ok(None), "no leak to another patient");
        assert_eq!(
            store.load(&first).unwrap().unwrap().by_tag(),
            [
                (0x0010_0010, "STUDY01^PT03".to_owned()),
                (0x0010_0020, "PT03".to_owned())
            ]
        );
        // The same ID from another issuer is another patient.
        let issued = PatientKey::from_parts("SYN-0001".into(), "HOSP".into());
        assert_eq!(store.load(&issued), Ok(None));

        // Saving again replaces that patient's values and keeps the other's.
        let mut other = SavedValues::default();
        other.insert(0x0010_0020, "PT04");
        store.save(&second, &other).unwrap();
        let mut changed = pt03();
        changed.insert(0x0010_0020, "PT05");
        store.save(&first, &changed).unwrap();
        assert_eq!(store.load(&first), Ok(Some(changed)));
        assert_eq!(store.load(&second), Ok(Some(other)));
    }

    // @req-7.2 @unit: Forget saved values clears that patient's entry, and
    // the file goes with the last one.
    #[test]
    fn forget_clears_the_patients_entry() {
        let dir = TempDir::new("forget");
        let store = DeidValuesStore::in_data_dir(&dir.0);
        let first = patient("SYN-0001");
        let second = patient("SYN-0002");
        store.save(&first, &pt03()).unwrap();
        store.save(&second, &pt03()).unwrap();
        store.forget(&first).unwrap();
        assert_eq!(store.load(&first), Ok(None));
        assert_eq!(store.load(&second), Ok(Some(pt03())));
        store.forget(&second).unwrap();
        assert!(!store.path().exists(), "no patient left, no file");
        store.forget(&second).unwrap();
    }

    // @req-7.2 @unit: a file that cannot be read is reported and holds
    // nothing; the next save replaces it.
    #[test]
    fn an_unreadable_file_is_reported_and_ignored() {
        let dir = TempDir::new("unreadable");
        fs::create_dir_all(&dir.0).unwrap();
        let store = DeidValuesStore::in_data_dir(&dir.0);
        fs::write(store.path(), "not json").unwrap();
        let reason = store.load(&patient("SYN-0001")).unwrap_err();
        assert!(reason.starts_with("the file could not be used"), "{reason}");
        store.save(&patient("SYN-0001"), &pt03()).unwrap();
        assert_eq!(store.load(&patient("SYN-0001")), Ok(Some(pt03())));

        fs::write(store.path(), r#"{"version":99,"patients":[]}"#).unwrap();
        assert!(store.load(&patient("SYN-0001")).is_err());
    }

    // @req-7.2 @unit: before a run, an unreadable file and one of a newer
    // version are moved to deid-values.json.bad, keeping what they held,
    // and the next save starts afresh; a good file is left alone, with
    // every patient's values.
    #[test]
    fn an_unreadable_or_newer_file_is_moved_aside_before_a_run() {
        let dir = TempDir::new("move-aside");
        fs::create_dir_all(&dir.0).unwrap();
        let store = DeidValuesStore::in_data_dir(&dir.0);
        assert_eq!(store.move_aside().unwrap(), None, "no file");

        store.save(&patient("SYN-0001"), &pt03()).unwrap();
        store.save(&patient("SYN-0002"), &pt03()).unwrap();
        let good = fs::read(store.path()).unwrap();
        assert_eq!(store.move_aside().unwrap(), None, "a good file stays");
        assert_eq!(fs::read(store.path()).unwrap(), good);
        assert_eq!(store.load(&patient("SYN-0002")), Ok(Some(pt03())));

        fs::write(store.path(), "not json").unwrap();
        let bad = store.move_aside().unwrap().expect("moved");
        assert_eq!(bad, dir.0.join("deid-values.json.bad"));
        assert_eq!(fs::read_to_string(&bad).unwrap(), "not json");
        assert!(!store.path().exists());
        store.save(&patient("SYN-0001"), &pt03()).unwrap();
        assert_eq!(store.load(&patient("SYN-0001")), Ok(Some(pt03())));

        let newer =
            r#"{"version":99,"patients":[{"patient_id":"SYN-0002","issuer":"","values":{}}]}"#;
        fs::write(store.path(), newer).unwrap();
        let second = store.move_aside().unwrap().expect("moved");
        assert_eq!(
            second,
            dir.0.join("deid-values (2).json.bad"),
            "never over the first"
        );
        assert_eq!(fs::read_to_string(&second).unwrap(), newer);
        assert_eq!(fs::read_to_string(&bad).unwrap(), "not json");
    }

    // @req-7.2 @unit: the (no Patient ID) group has no saved values.
    #[test]
    fn no_patient_id_has_no_saved_values() {
        let dir = TempDir::new("no-id");
        let store = DeidValuesStore::in_data_dir(&dir.0);
        assert!(!DeidValuesStore::can_save(&PatientKey::NoPatientId));
        assert!(DeidValuesStore::can_save(&patient("SYN-0001")));
        assert!(store.save(&PatientKey::NoPatientId, &pt03()).is_err());
        assert_eq!(store.load(&PatientKey::NoPatientId), Ok(None));
        assert!(!dir.0.exists(), "nothing written");
    }

    // @req-7.2 @unit: only the user can read the file and its folder.
    #[cfg(unix)]
    #[test]
    fn the_file_and_its_folder_are_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("private");
        let folder = dir.0.join(APP_FOLDER);
        let store = DeidValuesStore::in_data_dir(&folder);
        store.save(&patient("SYN-0001"), &pt03()).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(store.path()), 0o600);
        assert_eq!(mode(&folder), 0o700);
    }

    #[test]
    fn tags_are_written_and_read_as_the_standard_writes_them() {
        assert_eq!(tag_text(0x0010_0020), "(0010,0020)");
        assert_eq!(parse_tag("(0010,0020)"), Some(0x0010_0020));
        assert_eq!(parse_tag("(0008,103E)"), Some(0x0008_103E));
        assert_eq!(parse_tag("0010,0020"), None);
        assert_eq!(parse_tag("(10,20)"), None);
    }
}
