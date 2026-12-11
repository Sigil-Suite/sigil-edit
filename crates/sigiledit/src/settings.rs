// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The user's own SigilEdit settings, such as the panel sizes (1.13) and the
//! tag table's column widths, the
//! theme (1.12), the acceptance of the "Not for clinical use" statement
//! (1.20) and the IHE-RO profiles the compliance checks use (13.1), kept in
//! one small JSON file in the operating system's per-user
//! config folder.
//!
//! Outside a save, the app writes only this file and the recovery file of
//! pending edits ([`crate::recovery`]), which is kept apart, in the local
//! app-data folder, because it holds patient data. The settings file holds
//! no DICOM data, but it does remember the folder copies were last written
//! to (9.3), whose path can name a patient; nothing in either goes over the
//! network.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use sigiledit_standard::Profile;

use crate::columns::ColumnWidths;
use crate::layout::{PanelPrefs, Side};
use crate::theme::ThemeChoice;

/// The folder under the config folder that holds SigilEdit's settings.
pub const APP_FOLDER: &str = "SigilEdit";
/// The settings file's name.
pub const FILE_NAME: &str = "settings.json";

/// The settings the app remembers between runs. Fields missing from the file
/// take their defaults, and fields this build does not know are kept in
/// [`unknown`](Self::unknown) and written back unchanged, so later versions
/// can add settings to the same file without an older build dropping them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// The patient panel's width when open, in logical pixels.
    pub patient_width: f32,
    /// The inspector's width when open, in logical pixels.
    pub inspector_width: f32,
    /// Whether the patient panel is collapsed to its rail.
    pub patient_collapsed: bool,
    /// Whether the inspector is collapsed to its rail.
    pub inspector_collapsed: bool,
    /// The tag table's *Tag · Name* column's preferred width in a top-level
    /// row, in logical pixels. Value takes what the columns leave.
    pub name_column_width: f32,
    /// The tag table's VR column's preferred width, in logical pixels.
    pub vr_column_width: f32,
    /// The tag table's VM column's preferred width, in logical pixels.
    pub vm_column_width: f32,
    /// The tag table's Length column's preferred width, in logical pixels.
    pub length_column_width: f32,
    /// The theme the user chose. A value this build does not know is read as
    /// the default, Match System.
    #[serde(deserialize_with = "lenient")]
    pub theme: ThemeChoice,
    /// The major version for which the user accepted the "Not for clinical
    /// use" statement (1.20), or `None` if they have not. A value that is not
    /// a whole number of zero or more is read as `None`, and `None` is not
    /// written.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub accepted_major: Option<u64>,
    /// The folder *Write copies* last wrote to (9.3), which the *Save
    /// changes* dialog pre-selects; `None` before the first write. Its path
    /// can name a patient. A value that is not a path is read as `None`,
    /// and `None` is not written.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub copies_folder: Option<PathBuf>,
    /// The ids of the IHE-RO profiles selected in Tools › Compliance
    /// Profiles (13.1), such as `TPPC`; none on first run. A value that is
    /// not a list of text is read as none, an id this build does not offer
    /// is dropped when the file is read ([`UiSettings::corrected`]), and
    /// none is not written.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Vec::is_empty")]
    pub compliance_profiles: Vec<String>,
    /// Whether agent access (12.1) is on: whether SigilEdit listens for
    /// the `sigiledit-mcp` bridge. Off on a fresh installation, and off is
    /// not written. Desktop only.
    #[serde(
        deserialize_with = "lenient",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub agent_access: bool,
    /// The agent folders (12.10): the folders an agent's tools may read.
    /// None at first. Paths that are not absolute, and repeats, are dropped
    /// when the file is read, and none is not written. They limit agents
    /// only, never the user's own opening and saving.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Vec::is_empty")]
    pub agent_folders: Vec<PathBuf>,
    /// The folder an agent's tools may write to (12.10); `None` at first,
    /// and `None` is not written.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub agent_output_folder: Option<PathBuf>,
    /// The agent clients the user chose *Allow* for in the consent prompt,
    /// by the name each gives, which are not asked again. A client denied
    /// is not kept, so it is asked again. None at first, and none is not
    /// written.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Vec::is_empty")]
    pub agent_clients: Vec<String>,
    /// The fields of the file this build does not know, as they were read.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

impl Default for UiSettings {
    fn default() -> Self {
        let prefs = PanelPrefs::default();
        Self {
            patient_width: prefs.patient_width,
            inspector_width: prefs.inspector_width,
            patient_collapsed: prefs.patient_collapsed,
            inspector_collapsed: prefs.inspector_collapsed,
            name_column_width: prefs.columns.name,
            vr_column_width: prefs.columns.vr,
            vm_column_width: prefs.columns.vm,
            length_column_width: prefs.columns.length,
            theme: ThemeChoice::default(),
            accepted_major: None,
            copies_folder: None,
            compliance_profiles: Vec::new(),
            agent_access: false,
            agent_folders: Vec::new(),
            agent_output_folder: None,
            agent_clients: Vec::new(),
            unknown: Map::new(),
        }
    }
}

/// The ids of `profiles`, in the order of [`Profile::ALL`].
fn ids(profiles: &BTreeSet<Profile>) -> Vec<String> {
    Profile::ALL
        .into_iter()
        .filter(|profile| profiles.contains(profile))
        .map(|profile| profile.id().to_owned())
        .collect()
}

/// `items` in order, each once.
fn unique<T: PartialEq>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut kept = Vec::new();
    for item in items {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    kept
}

/// Reads a field as `T`, or as `T`'s default when the file holds a value
/// that is not a `T`, so one bad field does not throw away the whole file.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl UiSettings {
    /// These settings with any width that is not a number replaced by its
    /// default, and any panel width below its panel's minimum raised to it.
    /// A column width of zero or less is replaced by its default too; the
    /// columns' smallest widths depend on the fonts, so the table applies
    /// them when it is drawn. The compliance profiles keep only the ids of
    /// profiles this build offers, once each, in the order it lists them.
    /// The agent folders keep only absolute paths, once each, and an output
    /// folder that is not absolute is dropped; the agent clients keep each
    /// name once, trimmed, without empty ones.
    pub fn corrected(self) -> Self {
        let width = |side: Side, value: f32| {
            if value.is_finite() {
                value.max(side.min_width())
            } else {
                side.default_width()
            }
        };
        let columns = self.columns().corrected();
        Self {
            patient_width: width(Side::Patient, self.patient_width),
            inspector_width: width(Side::Inspector, self.inspector_width),
            name_column_width: columns.name,
            vr_column_width: columns.vr,
            vm_column_width: columns.vm,
            length_column_width: columns.length,
            compliance_profiles: ids(&self.profiles()),
            agent_folders: unique(
                self.agent_folders
                    .iter()
                    .filter(|path| path.is_absolute())
                    .cloned(),
            ),
            agent_output_folder: self
                .agent_output_folder
                .clone()
                .filter(|path| path.is_absolute()),
            agent_clients: unique(
                self.agent_clients
                    .iter()
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty()),
            ),
            ..self
        }
    }

    /// Whether the user chose *Allow* for the agent client `name` before.
    pub fn knows_agent(&self, name: &str) -> bool {
        self.agent_clients.iter().any(|known| known == name)
    }

    /// Remembers that the user chose *Allow* for the agent client `name`.
    pub fn remember_agent(&mut self, name: &str) {
        if !self.knows_agent(name) {
            self.agent_clients.push(name.to_owned());
        }
    }

    /// The IHE-RO profiles selected; ids this build does not offer are left
    /// out.
    pub fn profiles(&self) -> BTreeSet<Profile> {
        self.compliance_profiles
            .iter()
            .filter_map(|id| Profile::from_id(id))
            .collect()
    }

    /// Selects `profiles`, and no other, leaving every other setting as it
    /// is.
    pub fn set_profiles(&mut self, profiles: &BTreeSet<Profile>) {
        self.compliance_profiles = ids(profiles);
    }

    /// The tag table's preferred column widths.
    fn columns(&self) -> ColumnWidths {
        ColumnWidths {
            name: self.name_column_width,
            vr: self.vr_column_width,
            vm: self.vm_column_width,
            length: self.length_column_width,
        }
    }

    /// The panel sizes and column widths, for the layout rules.
    pub fn panel_prefs(&self) -> PanelPrefs {
        PanelPrefs {
            patient_width: self.patient_width,
            patient_collapsed: self.patient_collapsed,
            inspector_width: self.inspector_width,
            inspector_collapsed: self.inspector_collapsed,
            columns: self.columns(),
        }
    }

    /// Sets the panel sizes and column widths to `prefs`, leaving every
    /// other setting as it is.
    pub fn set_panel_prefs(&mut self, prefs: PanelPrefs) {
        self.patient_width = prefs.patient_width;
        self.patient_collapsed = prefs.patient_collapsed;
        self.inspector_width = prefs.inspector_width;
        self.inspector_collapsed = prefs.inspector_collapsed;
        self.name_column_width = prefs.columns.name;
        self.vr_column_width = prefs.columns.vr;
        self.vm_column_width = prefs.columns.vm;
        self.length_column_width = prefs.columns.length;
    }
}

/// The one settings state the app's windows share. Each change is made in
/// memory and then, with a store, the whole file is saved, so a change to one
/// setting never loses another. A failed save is reported on stderr and does
/// not stop the app. Clones share the same state.
#[derive(Debug, Clone, Default)]
pub struct SharedSettings {
    settings: Rc<RefCell<UiSettings>>,
    store: Option<SettingsStore>,
}

impl SharedSettings {
    /// The settings from `store`, or the defaults without one; nothing is
    /// then ever written.
    pub fn load(store: Option<SettingsStore>) -> Self {
        let settings = store.as_ref().map(SettingsStore::load).unwrap_or_default();
        Self {
            settings: Rc::new(RefCell::new(settings)),
            store,
        }
    }

    /// The settings as they are now.
    pub fn get(&self) -> UiSettings {
        self.settings.borrow().clone()
    }

    /// Changes the settings with `change`, then saves them if there is a
    /// store.
    pub fn update(&self, change: impl FnOnce(&mut UiSettings)) {
        change(&mut self.settings.borrow_mut());
        if let Some(store) = &self.store
            && let Err(error) = store.save(&self.settings.borrow())
        {
            eprintln!(
                "SigilEdit could not save its settings to {}: {error}",
                store.path().display()
            );
        }
    }
}

/// Where the settings file is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    /// A store for the settings file at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The store at `<config folder>/SigilEdit/settings.json`, or `None`
    /// when this machine has no per-user config folder; settings are then
    /// not remembered.
    pub fn default_location() -> Option<Self> {
        config_dir(std::env::consts::OS, |name| std::env::var_os(name))
            .map(|dir| Self::new(dir.join(APP_FOLDER).join(FILE_NAME)))
    }

    /// The settings file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The stored settings, corrected. A missing, unreadable or corrupt file
    /// gives the defaults.
    pub fn load(&self) -> UiSettings {
        fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str::<UiSettings>(&text).ok())
            .unwrap_or_default()
            .corrected()
    }

    /// Writes `settings`, with their unknown fields, creating the folder if
    /// needed. The file is written to a temporary file beside it and then
    /// renamed over it, so a failed write never leaves a half-written file.
    pub fn save(&self, settings: &UiSettings) -> io::Result<()> {
        let folder = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("the settings path has no folder"))?;
        fs::create_dir_all(folder)?;
        let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
        let mut temp_name = self
            .path
            .file_name()
            .map(OsString::from)
            .unwrap_or_else(|| OsString::from(FILE_NAME));
        temp_name.push(".tmp");
        let temp = folder.join(temp_name);
        fs::write(&temp, json)?;
        fs::rename(&temp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
    }
}

/// The per-user config folder on the operating system `os` (as in
/// [`std::env::consts::OS`]), read from the environment through `var`:
///
/// - Windows: `%APPDATA%`;
/// - macOS: `$HOME/Library/Application Support`;
/// - elsewhere: `$XDG_CONFIG_HOME`, or else `$HOME/.config`.
///
/// `None` when the variables it needs are not set or are empty.
pub fn config_dir(os: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    match os {
        "windows" => var("APPDATA"),
        "macos" => var("HOME").map(|home| home.join("Library").join("Application Support")),
        _ => var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{MIN_INSPECTOR_WIDTH, MIN_PATIENT_WIDTH};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A new, empty folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "sigiledit-settings-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("the test folder is created");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn saved_settings_load_back() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join("SigilEdit").join(FILE_NAME));
        let settings = UiSettings {
            patient_width: 312.0,
            inspector_width: 401.5,
            patient_collapsed: true,
            inspector_collapsed: false,
            name_column_width: 250.5,
            vr_column_width: 52.0,
            vm_column_width: 36.0,
            length_column_width: 90.0,
            theme: ThemeChoice::Dark,
            accepted_major: Some(0),
            copies_folder: Some(dir.0.join("exports")),
            compliance_profiles: vec!["BRTO-II".to_owned(), "TPPC".to_owned()],
            agent_access: true,
            agent_folders: vec![dir.0.join("agent-in"), dir.0.join("agent-out")],
            agent_output_folder: Some(dir.0.join("agent-out")),
            agent_clients: vec!["Test Agent".to_owned()],
            unknown: Map::new(),
        };
        store.save(&settings).expect("the settings are saved");
        assert_eq!(store.load(), settings);
        assert!(!dir.0.join("SigilEdit").join("settings.json.tmp").exists());

        let changed = UiSettings {
            inspector_collapsed: true,
            ..settings
        };
        store.save(&changed).expect("the settings are saved again");
        assert_eq!(store.load(), changed);
    }

    #[test]
    fn missing_file_gives_the_defaults() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        assert_eq!(store.load(), UiSettings::default());
    }

    #[test]
    fn corrupt_file_gives_the_defaults() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), "{ not json").unwrap();
        assert_eq!(store.load(), UiSettings::default());
    }

    #[test]
    fn corrupt_file_is_left_alone_until_a_save() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), "{ not json").unwrap();
        let loaded = store.load();
        assert_eq!(fs::read_to_string(store.path()).unwrap(), "{ not json");

        store.save(&loaded).expect("the settings are saved");
        assert_eq!(store.load(), UiSettings::default());
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(
            store.path(),
            r#"{ "inspector_width": 420.0, "future_setting": "dark", "accepted": 1 }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(
            loaded,
            UiSettings {
                inspector_width: 420.0,
                unknown: Map::from_iter([
                    ("future_setting".to_owned(), Value::from("dark")),
                    ("accepted".to_owned(), Value::from(1)),
                ]),
                ..UiSettings::default()
            }
        );
    }

    #[test]
    fn unknown_fields_are_kept_by_a_save() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        let future = serde_json::json!({ "name": "light", "follow_system": [true, null] });
        let file = serde_json::json!({
            "patient_width": 300.0,
            "future_setting": future,
            "future_count": 2,
        });
        fs::write(store.path(), file.to_string()).unwrap();

        let changed = UiSettings {
            inspector_collapsed: true,
            ..store.load()
        };
        store.save(&changed).expect("the settings are saved");

        let saved: Map<String, Value> =
            serde_json::from_str(&fs::read_to_string(store.path()).unwrap()).unwrap();
        assert_eq!(saved["future_setting"], future);
        assert_eq!(saved["future_count"], Value::from(2));
        assert_eq!(saved["patient_width"], Value::from(300.0));
        assert_eq!(saved["inspector_collapsed"], Value::from(true));
        assert!(!dir.0.join("settings.json.tmp").exists());
    }

    #[test]
    fn theme_round_trips() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        for (theme, saved) in [
            (ThemeChoice::Dark, "dark"),
            (ThemeChoice::Light, "light"),
            (ThemeChoice::MatchSystem, "match_system"),
        ] {
            let settings = UiSettings {
                theme,
                ..UiSettings::default()
            };
            store.save(&settings).expect("the settings are saved");
            let file: Map<String, Value> =
                serde_json::from_str(&fs::read_to_string(store.path()).unwrap()).unwrap();
            assert_eq!(file["theme"], Value::from(saved));
            assert_eq!(store.load().theme, theme);
        }
    }

    #[test]
    fn missing_theme_is_match_system() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), r#"{ "patient_width": 300.0 }"#).unwrap();
        assert_eq!(store.load().theme, ThemeChoice::MatchSystem);
        assert_eq!(UiSettings::default().theme, ThemeChoice::MatchSystem);
    }

    #[test]
    fn unknown_theme_is_match_system_and_keeps_the_rest() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        for file in [
            r#"{ "theme": "purple", "patient_width": 300.0 }"#,
            r#"{ "theme": 3, "patient_width": 300.0 }"#,
            r#"{ "theme": null, "patient_width": 300.0 }"#,
        ] {
            fs::write(store.path(), file).unwrap();
            let loaded = store.load();
            assert_eq!(loaded.theme, ThemeChoice::MatchSystem, "{file}");
            assert_eq!(loaded.patient_width, 300.0, "{file}");
        }
    }

    fn read_file(store: &SettingsStore) -> Map<String, Value> {
        serde_json::from_str(&fs::read_to_string(store.path()).unwrap()).unwrap()
    }

    #[test]
    fn accepted_major_round_trips() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        let settings = UiSettings {
            accepted_major: Some(0),
            ..UiSettings::default()
        };
        store.save(&settings).expect("the settings are saved");
        assert_eq!(read_file(&store)["accepted_major"], Value::from(0));
        assert_eq!(store.load().accepted_major, Some(0));
    }

    #[test]
    fn missing_acceptance_is_none() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), r#"{ "patient_width": 300.0 }"#).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.accepted_major, None);

        store.save(&loaded).expect("the settings are saved");
        assert!(!read_file(&store).contains_key("accepted_major"));
    }

    #[test]
    fn bad_acceptance_is_none_and_keeps_the_rest() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        for value in [r#""x""#, "-1", "1.5", "null", "[0]"] {
            let file = format!(r#"{{ "accepted_major": {value}, "patient_width": 300.0 }}"#);
            fs::write(store.path(), &file).unwrap();
            let loaded = store.load();
            assert_eq!(loaded.accepted_major, None, "{file}");
            assert_eq!(loaded.patient_width, 300.0, "{file}");
        }
    }

    // @req-9.3 @unit: the output folder of the last write is remembered.
    #[test]
    fn copies_folder_round_trips() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        let folder = dir.0.join("exports").join("SE-0001");
        let settings = UiSettings {
            copies_folder: Some(folder.clone()),
            ..UiSettings::default()
        };
        store.save(&settings).expect("the settings are saved");
        assert!(read_file(&store).contains_key("copies_folder"));
        assert_eq!(store.load().copies_folder, Some(folder));
    }

    #[test]
    fn missing_copies_folder_is_none_and_not_written() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), r#"{ "patient_width": 300.0 }"#).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.copies_folder, None);
        store.save(&loaded).expect("the settings are saved");
        assert!(!read_file(&store).contains_key("copies_folder"));
    }

    #[test]
    fn bad_copies_folder_is_none_and_keeps_the_rest() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        for value in ["7", "null", "[1]", "{}"] {
            let file = format!(r#"{{ "copies_folder": {value}, "patient_width": 300.0 }}"#);
            fs::write(store.path(), &file).unwrap();
            let loaded = store.load();
            assert_eq!(loaded.copies_folder, None, "{file}");
            assert_eq!(loaded.patient_width, 300.0, "{file}");
        }
    }

    // @req-13.1 @unit: no profile is selected on first run.
    #[test]
    fn no_compliance_profile_is_selected_by_default() {
        assert!(UiSettings::default().profiles().is_empty());
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), r#"{ "patient_width": 300.0 }"#).unwrap();
        assert!(store.load().profiles().is_empty());
        assert!(store.load().compliance_profiles.is_empty());
    }

    // @req-13.1 @unit: the profile selection is kept between runs.
    #[test]
    fn compliance_profiles_round_trip() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        let mut settings = UiSettings::default();
        settings.set_profiles(&BTreeSet::from([Profile::Tppc, Profile::MmroIii]));
        assert_eq!(settings.compliance_profiles, ["MMRO-III", "TPPC"]);
        store.save(&settings).expect("the settings are saved");
        assert_eq!(
            read_file(&store)["compliance_profiles"],
            serde_json::json!(["MMRO-III", "TPPC"])
        );
        let loaded = store.load();
        assert_eq!(loaded, settings);
        assert_eq!(
            loaded.profiles(),
            BTreeSet::from([Profile::MmroIii, Profile::Tppc])
        );
        // None selected is not written, and read back as none.
        settings.set_profiles(&BTreeSet::new());
        store.save(&settings).expect("the settings are saved");
        assert!(!read_file(&store).contains_key("compliance_profiles"));
        assert!(store.load().profiles().is_empty());
    }

    // @req-13.1 @unit: a bad value or an id this build does not offer is
    // dropped, and the rest of the file is kept.
    #[test]
    fn bad_compliance_profiles_are_read_leniently() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        for (value, expected) in [
            (r#""TPPC""#, vec![]),
            ("7", vec![]),
            ("null", vec![]),
            ("{}", vec![]),
            (r#"["TPPC", 3]"#, vec![]),
            (r#"["CDEB", "TPPC", "TDW-II", "TPPC"]"#, vec!["TPPC"]),
            (r#"["TPPC", "BRTO-II"]"#, vec!["BRTO-II", "TPPC"]),
        ] {
            let file = format!(
                r#"{{ "compliance_profiles": {value}, "patient_width": 300.0, "future": 1 }}"#
            );
            fs::write(store.path(), &file).unwrap();
            let loaded = store.load();
            assert_eq!(loaded.compliance_profiles, expected, "{file}");
            assert_eq!(loaded.patient_width, 300.0, "{file}");
            assert_eq!(loaded.unknown["future"], Value::from(1), "{file}");
            // What is written back holds only the profiles offered.
            store.save(&loaded).expect("the settings are saved");
            assert_eq!(
                read_file(&store).get("compliance_profiles"),
                (!expected.is_empty())
                    .then(|| serde_json::json!(expected))
                    .as_ref(),
                "{file}"
            );
        }
    }

    #[test]
    fn set_profiles_changes_only_the_profiles() {
        let mut settings = UiSettings {
            theme: ThemeChoice::Light,
            unknown: Map::from_iter([("future_setting".to_owned(), Value::from(1))]),
            ..UiSettings::default()
        };
        settings.set_profiles(&BTreeSet::from([Profile::BrtoIi]));
        assert_eq!(settings.profiles(), BTreeSet::from([Profile::BrtoIi]));
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(settings.unknown["future_setting"], Value::from(1));
    }

    #[test]
    fn set_panel_prefs_changes_only_the_panels() {
        let mut settings = UiSettings {
            theme: ThemeChoice::Light,
            accepted_major: Some(0),
            unknown: Map::from_iter([("future_setting".to_owned(), Value::from(1))]),
            ..UiSettings::default()
        };
        let prefs = PanelPrefs {
            patient_width: 300.0,
            patient_collapsed: true,
            inspector_width: 410.0,
            inspector_collapsed: true,
            columns: ColumnWidths {
                name: 260.0,
                vr: 50.0,
                vm: 40.0,
                length: 80.0,
            },
        };
        settings.set_panel_prefs(prefs);
        assert_eq!(settings.panel_prefs(), prefs);
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(settings.accepted_major, Some(0));
        assert_eq!(settings.unknown["future_setting"], Value::from(1));
    }

    #[test]
    fn shared_settings_save_the_whole_file_on_each_change() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), r#"{ "future_setting": 7, "theme": "dark" }"#).unwrap();

        let shared = SharedSettings::load(Some(store.clone()));
        let other = shared.clone();
        assert_eq!(shared.get().theme, ThemeChoice::Dark);

        shared.update(|settings| settings.patient_collapsed = true);
        assert!(other.get().patient_collapsed);
        let saved = store.load();
        assert!(saved.patient_collapsed);
        assert_eq!(saved.theme, ThemeChoice::Dark);
        assert_eq!(saved.unknown["future_setting"], Value::from(7));
    }

    #[test]
    fn shared_settings_without_a_store_write_nothing() {
        let shared = SharedSettings::load(None);
        assert_eq!(shared.get(), UiSettings::default());
        shared.update(|settings| settings.theme = ThemeChoice::Light);
        assert_eq!(shared.get().theme, ThemeChoice::Light);
    }

    #[test]
    fn widths_below_the_minimums_are_corrected() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(
            store.path(),
            r#"{ "patient_width": 12.0, "inspector_width": -40.0 }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.patient_width, MIN_PATIENT_WIDTH);
        assert_eq!(loaded.inspector_width, MIN_INSPECTOR_WIDTH);
    }

    #[test]
    fn widths_that_are_not_numbers_are_corrected() {
        let settings = UiSettings {
            patient_width: f32::NAN,
            inspector_width: f32::INFINITY,
            ..UiSettings::default()
        }
        .corrected();
        assert_eq!(settings, UiSettings::default());
    }

    #[test]
    fn missing_column_widths_are_the_defaults() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(
            store.path(),
            r#"{ "patient_width": 300.0, "vr_column_width": 60.0 }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(
            loaded.panel_prefs().columns,
            ColumnWidths {
                vr: 60.0,
                ..ColumnWidths::default()
            }
        );
        assert_eq!(
            UiSettings::default().panel_prefs().columns,
            ColumnWidths::default()
        );
    }

    #[test]
    fn column_widths_that_are_not_numbers_or_not_positive_are_corrected() {
        let settings = UiSettings {
            name_column_width: f32::NAN,
            vr_column_width: f32::INFINITY,
            vm_column_width: -12.0,
            length_column_width: 0.0,
            ..UiSettings::default()
        }
        .corrected();
        assert_eq!(settings, UiSettings::default());

        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        fs::write(
            store.path(),
            r#"{ "name_column_width": -40.0, "length_column_width": 8.0 }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.name_column_width, ColumnWidths::default().name);
        // Above zero, a width is kept: the table raises it to the column's
        // smallest width when it is drawn.
        assert_eq!(loaded.length_column_width, 8.0);
    }

    #[test]
    fn config_dir_on_windows_is_appdata() {
        let vars = [("APPDATA", r"C:\Users\u\AppData\Roaming"), ("HOME", "/h")];
        assert_eq!(
            config_dir("windows", env(&vars)),
            Some(PathBuf::from(r"C:\Users\u\AppData\Roaming"))
        );
        assert_eq!(config_dir("windows", env(&[("HOME", "/h")])), None);
    }

    #[test]
    fn config_dir_on_macos_is_application_support() {
        let vars = [("HOME", "/Users/u"), ("XDG_CONFIG_HOME", "/x")];
        assert_eq!(
            config_dir("macos", env(&vars)),
            Some(PathBuf::from("/Users/u/Library/Application Support"))
        );
    }

    #[test]
    fn config_dir_elsewhere_prefers_xdg_config_home() {
        let vars = [("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/home/u/cfg")];
        assert_eq!(
            config_dir("linux", env(&vars)),
            Some(PathBuf::from("/home/u/cfg"))
        );
        assert_eq!(
            config_dir(
                "linux",
                env(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "")])
            ),
            Some(PathBuf::from("/home/u/.config"))
        );
    }

    #[test]
    fn config_dir_is_none_without_the_variables() {
        for os in ["windows", "macos", "linux"] {
            assert_eq!(config_dir(os, env(&[])), None, "{os}");
        }
    }

    // @req-12.1 @unit: a fresh installation has agent access off, with no
    // agent folders and no client allowed, and writes none of them.
    #[test]
    fn agent_access_is_off_on_a_fresh_file() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        let fresh = store.load();
        assert!(!fresh.agent_access);
        assert!(fresh.agent_folders.is_empty());
        assert_eq!(fresh.agent_output_folder, None);
        assert!(fresh.agent_clients.is_empty());
        store.save(&fresh).unwrap();
        let file = fs::read_to_string(store.path()).unwrap();
        assert!(!file.contains("agent"), "{file}");
    }

    // @req-12.1 @req-12.10 @unit: the agent settings are read leniently
    // and corrected: folders that are not absolute and repeats are
    // dropped, and so are empty client names, while other fields keep.
    #[test]
    fn agent_settings_are_corrected_when_read() {
        let dir = TempDir::new();
        let store = SettingsStore::new(dir.0.join(FILE_NAME));
        let folder = dir.0.join("agent-in");
        let file = serde_json::json!({
            "agent_access": true,
            "agent_folders": [folder, "relative/folder", folder],
            "agent_output_folder": "relative",
            "agent_clients": [" Test Agent ", "", "Test Agent", "Other"],
            "future_agent_setting": 1,
        });
        fs::write(store.path(), file.to_string()).unwrap();
        let loaded = store.load();
        assert!(loaded.agent_access);
        assert_eq!(loaded.agent_folders, std::slice::from_ref(&folder));
        assert_eq!(loaded.agent_output_folder, None);
        assert_eq!(loaded.agent_clients, ["Test Agent", "Other"]);
        assert_eq!(loaded.unknown["future_agent_setting"], Value::from(1));
        assert!(loaded.knows_agent("Test Agent"));
        assert!(!loaded.knows_agent("test agent"));

        // A value of the wrong kind is read as the default.
        fs::write(
            store.path(),
            r#"{ "agent_access": "yes", "agent_folders": 3, "agent_clients": [1] }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(!loaded.agent_access);
        assert!(loaded.agent_folders.is_empty());
        assert!(loaded.agent_clients.is_empty());

        let mut settings = UiSettings::default();
        settings.remember_agent("Test Agent");
        settings.remember_agent("Test Agent");
        assert_eq!(settings.agent_clients, ["Test Agent"]);
    }
}
