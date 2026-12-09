// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of Find in all files: the `@e2e` scenarios of
//! requirement 3.7 (#543), on synthetic sessions written to a temporary
//! folder. `smoke_find_searches_every_open_file` is also the `@smoke` test
//! and runs in the pull-request gate; the others are `#[ignore = "e2e"]`.
//! Run them all with
//! `cargo test -p sigiledit --test e2e -- --include-ignored find_in_all_files::`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, Opener, Picker};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, FindFilterKind, FindFilterOption, FindRow, FindRowKind};
use sigiledit_dicom::{LoadMode, parse_bytes};
use sigiledit_model::{FileId, Selection};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use test_corpus::{
    CORPUS_PATIENT, DEFAULT_SEED, SECOND_PATIENT, SessionSpec, find_session, patient_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-find-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut BTreeSet<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A picker that saves the CSV where the test says and picks nothing else.
#[derive(Default)]
struct CsvPicker {
    csv: RefCell<Option<PathBuf>>,
}

impl Picker for CsvPicker {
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
        self.csv.borrow().clone()
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `paths` open.
fn open(paths: Vec<PathBuf>, picker: Rc<CsvPicker>) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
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
    session.open_paths(paths);
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// The element labelled `label` with `role`.
fn with_role(window: &AppWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .find(|e| e.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("a {role:?} labelled {label:?}"))
}

fn click(window: &AppWindow, label: &str) {
    with_role(window, label, AccessibleRole::Button).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Presses and releases `text`, one key.
fn press(window: &AppWindow, text: SharedString) {
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// Edit › Find in All Files… by its shortcut, Ctrl+Shift+F.
fn ctrl_shift_f(window: &AppWindow) {
    let modifiers = [Key::Control, Key::Shift].map(SharedString::from);
    for modifier in &modifiers {
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: modifier.clone(),
        });
    }
    press(window, "f".into());
    for modifier in modifiers.into_iter().rev() {
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: modifier });
    }
    slint::platform::update_timers_and_animations();
}

/// Types `text` in the search field, one key at a time, and presses Enter.
fn search_all_files(window: &AppWindow, text: &str) {
    find(window, "Search all open files").mock_single_click(PointerEventButton::Left);
    for c in text.chars() {
        press(window, c.to_string().into());
    }
    press(window, Key::Return.into());
}

fn rows(window: &AppWindow) -> Vec<FindRow> {
    window.get_find_rows().iter().collect()
}

fn filters(window: &AppWindow) -> Vec<FindFilterOption> {
    window.get_find_filters().iter().collect()
}

/// Clicks the checkbox of the filter option labelled `label`.
fn toggle_filter(window: &AppWindow, label: &str) {
    with_role(window, label, AccessibleRole::Checkbox).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Ticks the checkbox of results row `row`. The rows are built again after
/// each click, so the checkbox is found afresh.
fn tick_row(window: &AppWindow, row: usize) {
    let boxes: Vec<ElementHandle> =
        ElementHandle::find_by_accessible_label(window, "Select value").collect();
    boxes[row].mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The open files whose own body holds (0010,0010) Patient's Name, read
/// again from disk.
fn files_with_patient_name(session: &Session) -> BTreeSet<FileId> {
    session
        .workspace()
        .files()
        .iter()
        .filter(|open| {
            let sigiledit_model::Location::Disk(path) = &open.location else {
                return false;
            };
            let parsed = parse_bytes(&std::fs::read(path).unwrap(), LoadMode::HeaderFirst).unwrap();
            parsed.body.get(0x0010_0010).is_some()
        })
        .map(|open| open.id)
        .collect()
}

// @req-3.7 @e2e @smoke
// Scenario: Find searches every open file
#[test]
fn smoke_find_searches_every_open_file() {
    // Given two patients are open.
    let dir = TempDir::new("smoke");
    let spec = SessionSpec::SMALL;
    test_corpus::write_files(
        patient_session(DEFAULT_SEED, &spec, &CORPUS_PATIENT),
        &dir.path("first"),
    )
    .unwrap();
    test_corpus::write_files(
        patient_session(DEFAULT_SEED + 1, &spec, &SECOND_PATIENT),
        &dir.path("second"),
    )
    .unwrap();
    let before = dir.snapshot();
    let session = open(vec![dir.path("first"), dir.path("second")], Rc::default());
    let window = session.window();
    assert_eq!(session.workspace().files().len(), 2 * spec.file_count());

    // When the user searches all files for the keyword "PatientName".
    ctrl_shift_f(window);
    assert!(session.main_view_is_find());
    search_all_files(window, "PatientName");

    // Then the results include a match from every open file that has the
    // element.
    let results = session.find_results().expect("a search ran");
    assert_eq!(results.files_searched, 2 * spec.file_count());
    assert_eq!(results.patients, 2);
    let matched: BTreeSet<FileId> = results.matches.iter().map(|m| m.file).collect();
    let expected = files_with_patient_name(&session);
    assert_eq!(expected.len(), 2 * spec.file_count());
    assert_eq!(matched, expected);
    assert!(results.matches.iter().all(|m| m.keyword == "PatientName"));
    // One value per patient, and grouped by file, one row per file.
    let values: BTreeSet<String> = rows(window).iter().map(|r| r.value.to_string()).collect();
    assert_eq!(
        values,
        BTreeSet::from(["SYNTHETIC^CORPUS".to_owned(), "SYNTHETIC^SECOND".to_owned()])
    );
    click(window, "File");
    assert_eq!(rows(window).len(), expected.len());
    assert!(
        window
            .get_find_status()
            .starts_with("Searched 20 files across 2 patients")
    );
    // Searching wrote nothing and changed nothing.
    assert_eq!(dir.snapshot(), before);
}

// @req-3.7 @e2e
// Scenario: Results can be grouped and filtered
#[test]
#[ignore = "e2e"]
fn results_can_be_grouped_and_filtered() {
    // Given search results across CT, RTPLAN and RTSTRUCT files.
    let dir = TempDir::new("group-filter");
    test_corpus::write_files(find_session(DEFAULT_SEED), &dir.path("patient")).unwrap();
    let session = open(vec![dir.path("patient")], Rc::default());
    let window = session.window();
    ctrl_shift_f(window);
    search_all_files(window, "SeriesInstanceUID");
    let modalities: BTreeSet<String> = filters(window)
        .iter()
        .filter(|f| f.kind == FindFilterKind::Option && f.group == 0)
        .map(|f| f.label.to_string())
        .collect();
    for modality in ["CT", "RTPLAN", "RTSTRUCT"] {
        assert!(modalities.contains(modality), "{modalities:?}");
    }
    let total = session.find_results().unwrap().matches.len();

    // When the user groups by series and filters to modality RTPLAN …
    click(window, "Series");
    for modality in modalities.iter().filter(|m| *m != "RTPLAN") {
        toggle_filter(window, modality);
    }
    // Then only RTPLAN files remain, grouped under their series.
    let groups = rows(window);
    assert!(!groups.is_empty());
    assert!(groups.iter().all(|r| r.kind == FindRowKind::Group));
    assert!(groups.iter().all(|r| r.modality == "RTPLAN"), "{groups:?}");
    assert!(groups.iter().all(|r| r.series.ends_with("RTPLAN")));
    assert!(
        window
            .get_find_summary_counts()
            .contains(&format!("(filtered from {total})"))
    );

    // … and state edited: nothing in this session has a pending edit, so
    // nothing remains, and the summary says what was filtered.
    toggle_filter(window, "Only edited");
    assert!(rows(window).is_empty());
    assert!(
        window
            .get_find_summary_counts()
            .starts_with("0 matches in 0 files")
    );
    assert!(
        window
            .get_find_summary_counts()
            .contains(&format!("(filtered from {total})"))
    );
    // Each option still shows the count of matches it covers.
    let rtplan = filters(window)
        .into_iter()
        .find(|f| f.label == "RTPLAN")
        .unwrap();
    assert!(rtplan.ticked && rtplan.count != "0");

    // Clear filters shows every match again.
    click(window, "Clear filters");
    assert!(!window.get_find_summary_counts().contains("filtered from"));
    assert!(session.workspace().files().iter().all(|f| {
        let sigiledit_model::Location::Disk(path) = &f.location else {
            return false;
        };
        f.file == parse_bytes(&std::fs::read(path).unwrap(), LoadMode::HeaderFirst).unwrap()
    }));
}

// @req-3.7 @e2e
// Scenario: Selected results can be acted on
#[test]
#[ignore = "e2e"]
fn selected_results_can_be_acted_on() {
    let dir = TempDir::new("act");
    test_corpus::write_files(find_session(DEFAULT_SEED), &dir.path("patient")).unwrap();
    std::fs::create_dir_all(dir.path("out")).unwrap();
    let picker = Rc::new(CsvPicker::default());
    *picker.csv.borrow_mut() = Some(dir.path("out").join("results.csv"));
    let session = open(vec![dir.path("patient")], picker);
    let window = session.window();
    ctrl_shift_f(window);

    // Given the user has selected several search results.
    search_all_files(window, "SeriesDescription");
    let groups = rows(window);
    assert!(groups.len() >= 2);
    tick_row(window, 0);
    tick_row(window, 1);
    let results = session.find_results().unwrap();
    let selected: Vec<usize> = results
        .matches
        .iter()
        .enumerate()
        .filter(|(_, m)| m.value == groups[0].value.as_str() || m.value == groups[1].value.as_str())
        .map(|(i, _)| i)
        .collect();
    assert!(selected.len() >= 2);

    // Then the user can bulk-edit them: *Edit 2 selected values…* is
    // enabled (bulk edit itself is tested in `bulk_edit.rs`).
    let edit = with_role(window, "Edit 2 selected values…", AccessibleRole::Button);
    assert_eq!(edit.accessible_enabled(), Some(true));

    // And the user can export them as CSV, one row per selected result with
    // file, tag, keyword and value.
    click(window, "Export CSV");
    let text = std::fs::read_to_string(dir.path("out").join("results.csv")).unwrap();
    let mut reader = text.lines();
    assert_eq!(reader.next(), Some("File,Tag,Keyword,Value"));
    let lines: Vec<&str> = reader.collect();
    assert_eq!(lines.len(), selected.len());
    for (line, &index) in lines.iter().zip(&selected) {
        let m = &results.matches[index];
        let file = session
            .workspace()
            .get(m.file)
            .unwrap()
            .location
            .to_string();
        assert_eq!(
            *line,
            format!("{file},\"{}\",{},{}", m.tag, m.keyword, m.value)
        );
    }

    // And select them in the tag tree.
    click(window, "Select in tree");
    assert!(!session.main_view_is_find());
    let files: BTreeSet<FileId> = selected.iter().map(|&i| results.matches[i].file).collect();
    assert_eq!(
        session.selection(),
        Selection::Instances(files.into_iter().collect())
    );
    let first = &results.matches[selected[0]];
    assert_eq!(session.shown_file(), Some(first.file));
    assert_eq!(session.selected_tag(), Some(first.path.clone()));
    let selected_rows: Vec<_> = window
        .get_tag_rows()
        .iter()
        .filter(|r| r.selected)
        .collect();
    assert_eq!(selected_rows.len(), 1);
    assert_eq!(selected_rows[0].tag, "(0008,103E)");

    // Double-clicking a file opens it in the tag tree.
    ctrl_shift_f(window);
    assert!(session.main_view_is_find());
    click(window, &format!("Expand {}", groups[1].value));
    let child = rows(window)
        .into_iter()
        .find(|r| r.kind == FindRowKind::Child)
        .expect("a file row");
    window.invoke_find_row_double_clicked(child.index);
    assert!(!session.main_view_is_find());
    let shown = session.shown_file().unwrap();
    assert_eq!(
        session.workspace().get(shown).unwrap().location.file_name(),
        child.value.as_str()
    );
}
