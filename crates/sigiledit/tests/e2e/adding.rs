// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of adding elements: requirement 4.7 (#551), driven
//! through the window with the keyboard, on the adding session written to a
//! temporary folder at the minimum window, 1024 × 700.
//!
//! The test is `#[ignore = "e2e"]`; run it with
//! `cargo test -p sigiledit --test e2e -- --include-ignored adding::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, TagTableRow};
use sigiledit_model::{ABSENT, CommandKind};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{CorpusFile, DEFAULT_SEED, EDITING_FILE, INSTITUTION_NAME};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-adding-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(files, &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// `relative`, with `/` separators, in the folder.
    fn path(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(self.0.clone(), |path, part| path.join(part))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open.
fn open(dir: &TempDir) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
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
    session.open_paths(vec![dir.0.clone()]);
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Scrolls the area labelled `area` by the wheel over its middle.
fn scroll(window: &AppWindow, area: &str, dy: f32) {
    let area = find(window, area);
    let (at, size) = (area.absolute_position(), area.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// Selects the instance labelled `label` in the patient tree, scrolling
/// the tree to it as the user would.
fn select_instance(window: &AppWindow, label: &str) {
    for _ in 0..50 {
        if let Some(row) = ElementHandle::find_by_accessible_label(window, label).next() {
            click(&row);
            return;
        }
        scroll(window, "Patient tree", -84.0);
    }
    panic!("no patient tree row {label:?}");
}

/// Presses and releases `text`, one key.
fn press(window: &AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// Types `text`, one key at a time.
fn type_text(window: &AppWindow, text: &str) {
    for c in text.chars() {
        press(window, c.to_string());
    }
}

fn rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

/// @req-4.7 @e2e: A standard element is added by tag or keyword.
#[test]
#[ignore = "e2e"]
fn a_standard_element_is_added_by_typing_part_of_its_keyword() {
    let dir = TempDir::new("insti", test_corpus::adding_session(DEFAULT_SEED));
    let on_disk = dir.path(EDITING_FILE);
    let bytes_before = std::fs::read(&on_disk).unwrap();
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "ct-001.dcm, 1 of 3");
    assert!(rows(window).iter().all(|row| row.tag != "(0008,0080)"));

    // When the user adds an element and types "Insti".
    press(window, Key::Insert);
    assert!(window.get_add_open());
    assert_eq!(
        find(window, "Target").accessible_value().as_deref(),
        Some("Into: top level")
    );
    type_text(window, "Insti");
    assert_eq!(
        find(window, "Tag or keyword").accessible_value().as_deref(),
        Some("Insti")
    );

    // Then autocomplete offers Institution Name from the bundled dictionary,
    // with its VR.
    let offered = find(window, "(0008,0080) Institution Name");
    assert_eq!(offered.accessible_value().as_deref(), Some("LO"));
    assert_eq!(offered.accessible_description().as_deref(), Some(""));
    assert_eq!(
        find(window, "Add Institution Name")
            .accessible_label()
            .as_deref(),
        Some("Add Institution Name")
    );

    // When the user picks it and enters a value.
    press(window, Key::Return);
    assert!(!window.get_add_open());
    let (_, text, hint) = session.editing().expect("its value is edited");
    assert_eq!(text, "");
    assert!(hint.starts_with("LO · up to 64 characters"), "{hint}");
    type_text(window, "CLINIC");
    press(window, Key::Return);
    assert!(session.editing().is_none());

    // Then the element is added with VR LO in its place in tag order.
    let rows = rows(window);
    let at = rows
        .iter()
        .position(|row| row.tag == "(0008,0080)")
        .expect("the added row");
    let added = &rows[at];
    assert_eq!(added.vr, "LO");
    assert_eq!(added.value, "CLINIC");
    assert!(added.pending);
    assert_eq!(added.old_value, ABSENT);
    let top: Vec<&str> = rows
        .iter()
        .filter(|row| row.depth == 0)
        .map(|row| row.tag.as_str())
        .collect();
    let place = top.iter().position(|tag| *tag == "(0008,0080)").unwrap();
    assert!(top[place - 1] < "(0008,0080)", "{top:?}");
    assert!(top[place + 1] > "(0008,0080)", "{top:?}");
    let file = session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location.file_name() == "ct-001.dcm")
        .unwrap()
        .file
        .clone();
    let tags: Vec<u32> = file.body.elements.iter().map(|e| e.tag).collect();
    let mut sorted = tags.clone();
    sorted.sort_unstable();
    assert_eq!(tags, sorted);
    assert!(file.body.get(INSTITUTION_NAME).is_some());

    // And pending changes lists the add, then the value.
    let pending = session.workspace().pending().to_vec();
    let kinds: Vec<CommandKind> = pending.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [CommandKind::AddElement, CommandKind::SetValue]);
    let titles: Vec<String> = window
        .get_pending_cards()
        .iter()
        .map(|card| card.title.to_string())
        .collect();
    assert!(
        titles.iter().any(|title| title == "Add Institution Name"),
        "{titles:?}"
    );

    // And nothing was written.
    assert_eq!(std::fs::read(&on_disk).unwrap(), bytes_before);
}
