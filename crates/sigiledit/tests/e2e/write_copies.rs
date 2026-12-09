// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of *Write copies* (requirements 9.3, #583, and 6.5,
//! #566), driven through the window, at the minimum window, 1024 × 700, on
//! synthetic sessions written to a temporary folder: both layouts, the
//! remembered output folder with the unedited files, and files opened from
//! a zip.
//!
//! Every test is `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored write_copies::`.
//! The headless backend cannot open a combo box's list, so the layout is
//! chosen through the callback the list raises.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, Opener, Picker};
use sigiledit::settings::{SettingsStore, SharedSettings};
use sigiledit::ui::AppWindow;
use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Location, Source};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-copies-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// `relative`, with `/` separators, in the folder.
    fn path(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(self.0.clone(), |path, part| path.join(part))
    }

    /// `relative` in the folder, as the app shows a path: without the
    /// `\\?\` a canonical Windows path starts with.
    fn shown(&self, relative: &str) -> String {
        let text = self.path(relative).to_string_lossy().into_owned();
        match text.strip_prefix(r"\\?\UNC\") {
            Some(rest) => format!(r"\\{rest}"),
            None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A picker whose output folder is the one the test chose, and which
/// picks nothing else.
struct OutputPicker(PathBuf);

impl Picker for OutputPicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_folder(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_csv_save(&self) -> Option<PathBuf> {
        None
    }
    fn pick_output_folder(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}

/// The copies under the output folder `dir`: every file but the change
/// logs a write exports at its top (9.5), `changelog.csv` and
/// `changelog.json`, with ` (2)` and so on for a later write.
fn copies_under(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    files_under(dir)
        .into_iter()
        .filter(|(path, _)| !(path.starts_with("changelog") && !path.contains('/')))
        .collect()
}

/// Every file under `dir`, by its path from there with `/` separators,
/// with its bytes.
fn files_under(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out
}

/// SigilEdit at its minimum window, with `settings` and `picker`, with
/// nothing open.
fn launch(settings: SharedSettings, picker: Rc<dyn Picker>) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        settings,
        Opener {
            picker,
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    session
        .window()
        .window()
        .set_size(LogicalSize::new(1024.0, 700.0));
    session.window().show().expect("the window shows");
    session
}

/// The small session written to `session/` in `dir`.
fn write_session(dir: &TempDir) {
    write_files(
        session(DEFAULT_SEED, &SessionSpec::SMALL),
        &dir.path("session"),
    )
    .unwrap();
}

/// The open file at `relative` in the session's folder.
fn file(session: &Session, dir: &TempDir, relative: &str) -> FileId {
    let path = dir.path(&format!("session/{relative}"));
    session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location == Location::Disk(path.clone()))
        .unwrap_or_else(|| panic!("{relative} is open"))
        .id
}

/// Sets Institution Name in `files` to `value`, as one command.
fn set_institution(session: &Session, files: &[FileId], value: &str) {
    let edits = files
        .iter()
        .map(|&file| Edit::set_value(file, ElementPath::top(INSTITUTION_NAME), value))
        .collect();
    session
        .apply(CommandKind::SetValue, edits, Source::User)
        .expect("the edit applies");
}

/// Presses Control (Cmd on macOS), Shift and `key` together.
fn press_ctrl_shift(window: &AppWindow, key: char) {
    let keys = [
        SharedString::from(Key::Control),
        SharedString::from(Key::Shift),
        SharedString::from(key.to_string()),
    ];
    for key in &keys {
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    }
    for key in keys.iter().rev() {
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.clone() });
    }
    slint::platform::update_timers_and_animations();
}

/// The element labelled `label` with `role`.
fn find(window: &AppWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("a {role:?} labelled {label:?}"))
}

/// Clicks the button labelled `label`.
fn click(window: &AppWindow, label: &str) {
    find(window, label, AccessibleRole::Button).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The text of the element labelled `label`.
fn shown(window: &AppWindow, label: &str) -> String {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

/// Institution Name of the DICOM file `bytes`.
fn institution(bytes: &[u8]) -> String {
    let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::Full).expect("a whole Part 10 file");
    match &file.body.get(INSTITUTION_NAME).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
        _ => panic!("a value"),
    }
}

/// Opens *Write copies* with Ctrl+Shift+S, chooses the output folder with
/// *Choose…* and the layout at `layout` in *Folder layout*, and checks
/// what the dialog shows.
fn open_write_copies(window: &AppWindow, layout: i32) {
    press_ctrl_shift(window, 's');
    assert!(window.get_save_open(), "Ctrl+Shift+S opens the dialog");
    assert!(window.get_save_copies_mode(), "in Write copies mode");
    click(window, "Choose…");
    window.invoke_save_layout_chosen(layout);
    slint::platform::update_timers_and_animations();
}

// @req-9.3 @e2e
// Scenario Outline: Write copies lays out the output as chosen
//   When the user writes copies with layout "Mirror source"
//   Then the output folder is organized like the source folders
#[test]
#[ignore = "e2e"]
fn write_copies_mirrors_the_source_folders() {
    let dir = TempDir::new("mirror");
    write_session(&dir);
    let session = launch(
        SharedSettings::load(None),
        Rc::new(OutputPicker(dir.path("out"))),
    );
    session.open_paths(vec![dir.path("session")]);
    let window = session.window();
    let originals = files_under(&dir.path("session"));
    // In two folders, so the copies share the session's folder.
    let edited = [
        file(&session, &dir, "ct/ct-001.dcm"),
        file(&session, &dir, "rt/rtplan-01.dcm"),
    ];
    set_institution(&session, &edited, "COPIED");

    open_write_copies(window, 1);
    assert_eq!(shown(window, "Output folder"), dir.shown("out"));
    find(
        window,
        "Also copy the 8 unedited files",
        AccessibleRole::Checkbox,
    )
    .invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert!(window.get_save_include_unedited());
    click(window, "Write 10 copies");
    assert!(!window.get_save_open(), "the dialog closes");

    let copies = copies_under(&dir.path("out"));
    assert_eq!(
        copies.keys().collect::<Vec<_>>(),
        originals.keys().collect::<Vec<_>>(),
        "each file at the same relative path"
    );
    // With the change log exported beside them (9.5).
    let all = files_under(&dir.path("out"));
    assert!(all.contains_key("changelog.csv") && all.contains_key("changelog.json"));
    for name in ["ct/ct-001.dcm", "rt/rtplan-01.dcm"] {
        assert_eq!(institution(&copies[name]), "COPIED", "{name}");
    }
    assert_eq!(copies["ct/ct-002.dcm"], originals["ct/ct-002.dcm"]);
    assert_eq!(files_under(&dir.path("session")), originals);
}

// @req-9.3 @e2e
// Scenario Outline: Write copies lays out the output as chosen
//   When the user writes copies with layout "Patient/Study/Series"
//   Then the output folder is organized by patient, study and series
#[test]
#[ignore = "e2e"]
fn write_copies_organizes_by_patient_study_and_series() {
    let dir = TempDir::new("patient-study-series");
    write_session(&dir);
    let session = launch(
        SharedSettings::load(None),
        Rc::new(OutputPicker(dir.path("out"))),
    );
    session.open_paths(vec![dir.path("session")]);
    let window = session.window();
    let edited = [
        file(&session, &dir, "ct/ct-001.dcm"),
        file(&session, &dir, "ct/ct-002.dcm"),
        file(&session, &dir, "rt/rtplan-01.dcm"),
    ];
    set_institution(&session, &edited, "COPIED");

    open_write_copies(window, 0);
    assert_eq!(
        shown(window, "File names"),
        "{Modality}_{SOPInstanceUID}.dcm"
    );
    click(window, "Write 3 copies");
    assert!(!window.get_save_open());

    let copies = copies_under(&dir.path("out"));
    assert_eq!(copies.len(), 3);
    let mut folders: Vec<&str> = Vec::new();
    for (path, bytes) in &copies {
        let parts: Vec<&str> = path.split('/').collect();
        assert_eq!(parts.len(), 4, "patient/study/series/file: {path}");
        assert_eq!(parts[0], "SYN-CORPUS-0001", "{path}");
        assert_eq!(parts[1], "20260101", "{path}");
        let modality = parts[2].split(' ').next_back().unwrap();
        assert!(
            parts[3].starts_with(&format!("{modality}_")),
            "named by the pattern: {path}"
        );
        assert_eq!(institution(bytes), "COPIED");
        if !folders.contains(&parts[2]) {
            folders.push(parts[2]);
        }
    }
    folders.sort_unstable();
    assert_eq!(folders, ["1 CT", "200 RTPLAN"]);
}

// @req-9.3 @e2e
// Scenario: Output folder and unedited files
//   Given the user wrote copies to a folder earlier
//   When the user opens Write copies again
//   Then that folder is pre-selected
//   And ticking "Include unedited files" adds the unedited files to the output
#[test]
#[ignore = "e2e"]
fn the_output_folder_is_remembered_and_unedited_files_can_be_added() {
    let dir = TempDir::new("remembered");
    write_session(&dir);
    let store = SettingsStore::new(dir.path("config/settings.json"));
    let originals = files_under(&dir.path("session"));

    // The first write, which only copies the edited file.
    {
        let session = launch(
            SharedSettings::load(Some(store.clone())),
            Rc::new(OutputPicker(dir.path("first"))),
        );
        session.open_paths(vec![dir.path("session")]);
        let window = session.window();
        let ct = file(&session, &dir, "ct/ct-001.dcm");
        set_institution(&session, &[ct], "COPIED");
        press_ctrl_shift(window, 's');
        assert_eq!(shown(window, "Output folder"), "", "nothing remembered yet");
        assert_eq!(window.get_save_blocked(), "Choose an output folder.");
        click(window, "Choose…");
        click(window, "Write 1 copy");
        assert!(!window.get_save_open());
        assert_eq!(copies_under(&dir.path("first")).len(), 1);
        // The edits are gone, and the workspace shows the originals.
        assert!(session.workspace().pending().is_empty());
        assert!(!window.get_can_save());
        let shown_file = session.workspace().get(ct).unwrap().file.clone();
        let original =
            sigiledit_dicom::parse_bytes(&originals["ct/ct-001.dcm"], LoadMode::HeaderFirst)
                .unwrap();
        assert_eq!(
            shown_file.body.get(INSTITUTION_NAME).map(|e| &e.value),
            original.body.get(INSTITUTION_NAME).map(|e| &e.value),
            "the original value"
        );
    }
    assert_eq!(store.load().copies_folder, Some(dir.path("first")));

    // After a restart, the folder is pre-selected.
    let session = launch(
        SharedSettings::load(Some(store.clone())),
        Rc::new(OutputPicker(dir.path("elsewhere"))),
    );
    session.open_paths(vec![dir.path("session")]);
    let window = session.window();
    let ct = file(&session, &dir, "ct/ct-002.dcm");
    set_institution(&session, &[ct], "AGAIN");
    press_ctrl_shift(window, 's');
    assert!(window.get_save_copies_mode());
    assert_eq!(shown(window, "Output folder"), dir.shown("first"));
    let unedited = find(
        window,
        "Also copy the 9 unedited files",
        AccessibleRole::Checkbox,
    );
    assert_eq!(unedited.accessible_checked(), Some(false), "off by default");
    unedited.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    // The first copy is in the way: it gets a name of its own.
    assert_eq!(shown(window, "Copies note"), "1 copy gets a new name.");
    click(window, "Write 10 copies");
    assert!(!window.get_save_open());

    let copies = copies_under(&dir.path("first"));
    assert_eq!(copies.len(), 11, "the first copy and ten more");
    // Each unedited file is copied unchanged.
    let mut unchanged = 0;
    for bytes in originals.values() {
        unchanged += copies.values().filter(|copy| *copy == bytes).count();
    }
    assert_eq!(
        unchanged, 9,
        "the nine files not edited in the second write"
    );
    assert_eq!(
        copies
            .values()
            .filter(|bytes| institution(bytes) == "AGAIN")
            .count(),
        1
    );
    assert_eq!(files_under(&dir.path("session")), originals);
    assert!(session.workspace().pending().is_empty());
}

// @req-6.5 @e2e
// Scenario: Files opened from a zip are written as copies only
//   Given the patient was opened from a zip archive and has pending edits
//   When the user saves
//   Then Save in place is unavailable with the reason shown
//   And Write copies to a folder is available
#[test]
#[ignore = "e2e"]
fn files_opened_from_a_zip_are_written_as_copies_only() {
    let dir = TempDir::new("zip");
    let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
    let zip = dir.path("session.zip");
    std::fs::write(&zip, test_corpus::zip_of(&files)).unwrap();
    let zip_bytes = std::fs::read(&zip).unwrap();
    let session = launch(
        SharedSettings::load(None),
        Rc::new(OutputPicker(dir.path("out"))),
    );
    session.open_paths(vec![zip.clone()]);
    let window = session.window();
    let ct = session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location.file_name() == "ct-001.dcm")
        .unwrap()
        .id;
    set_institution(&session, &[ct], "COPIED");

    // File › Save, Ctrl+S: Save in place is unavailable, with the reason.
    let modifiers = [SharedString::from(Key::Control), SharedString::from("s")];
    for key in &modifiers {
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    }
    for key in modifiers.iter().rev() {
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.clone() });
    }
    slint::platform::update_timers_and_animations();
    assert!(window.get_save_open());
    assert_eq!(
        shown(window, "Save mode unavailable"),
        "Files opened from a zip can't be saved in place."
    );
    let in_place = find(window, "Save in place", AccessibleRole::RadioButton);
    assert_eq!(in_place.accessible_enabled(), Some(false));
    let copies = find(window, "Write copies", AccessibleRole::RadioButton);
    assert_eq!(
        copies.accessible_checked(),
        Some(true),
        "Write copies chosen"
    );
    in_place.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert!(
        window.get_save_copies_mode(),
        "Save in place cannot be chosen"
    );

    // Written as copies, under the archive's name.
    click(window, "Choose…");
    window.invoke_save_layout_chosen(1);
    slint::platform::update_timers_and_animations();
    click(window, "Write 1 copy");
    assert!(!window.get_save_open());
    let written = copies_under(&dir.path("out"));
    assert_eq!(
        written.keys().collect::<Vec<_>>(),
        ["session/ct/ct-001.dcm"]
    );
    assert_eq!(institution(&written["session/ct/ct-001.dcm"]), "COPIED");
    assert_eq!(std::fs::read(&zip).unwrap(), zip_bytes, "the zip unchanged");
}
