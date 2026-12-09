// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of editing values in place and deleting elements:
//! requirements 4.1 (#545) and 8.4 (#577), driven through the window with
//! the mouse and the keyboard, on synthetic sessions written to a temporary
//! folder.
//!
//! - `smoke_one_tag_edit_changes_only_that_tag` is the `@smoke` test of
//!   4.1's "One tag edit changes only that tag".
//! - `smoke_a_value_that_cannot_be_stored_is_not_committed` is the `@smoke`
//!   test of 8.4's "A value that cannot be stored cannot be committed".
//! - `transfer_syntax_uid_can_be_edited_with_a_warning` is the `@e2e` test
//!   of 8.6's "Transfer Syntax UID can be edited, with a warning" (#579).
//! - The others are `#[ignore = "e2e"]`; run them with
//!   `cargo test -p sigiledit --test e2e -- --include-ignored editing::`.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, TagTableRow};
use sigiledit_dicom::{ElementPath, Value};
use sigiledit_model::{Change, CommandKind, FileId};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{CorpusFile, DEFAULT_SEED, SessionSpec};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-editing-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(files, &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// The small session.
    fn small(test: &str) -> Self {
        Self::new(
            test,
            test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
        )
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

fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

/// The button labelled `label`, the first whose top is at or below `y`.
fn button_below(window: &AppWindow, label: &str, y: f32) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .find(|e| e.absolute_position().y >= y)
        .unwrap_or_else(|| panic!("a button {label:?}"))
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

/// Scrolls the tag table from its top until the row labelled `label` is
/// in view, with room under it for its editor, and returns it.
fn reveal(window: &AppWindow, label: &str) -> ElementHandle {
    scroll(window, "Tag table", 100_000.0);
    for _ in 0..200 {
        let table = find(window, "Tag table");
        let bottom = table.absolute_position().y + table.size().height;
        if let Some(row) = ElementHandle::find_by_accessible_label(window, label).next()
            && row.absolute_position().y + row.size().height + 120.0 <= bottom
        {
            return row;
        }
        scroll(window, "Tag table", -28.0);
    }
    panic!("no tag table row {label:?}");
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

/// Presses Control (Cmd on macOS) and `key` together.
fn press_ctrl(window: &AppWindow, key: char) {
    let control = SharedString::from(Key::Control);
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    press(window, key.to_string());
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    slint::platform::update_timers_and_animations();
}

/// Types `text`, one key at a time.
fn type_text(window: &AppWindow, text: &str) {
    for c in text.chars() {
        press(window, c.to_string());
    }
}

/// Clicks the tag table row labelled `label`, scrolled into view, presses
/// Enter, types `text` over the value, and presses Enter.
fn edit(window: &AppWindow, label: &str, text: &str) {
    click(&reveal(window, label));
    press(window, Key::Return);
    type_text(window, text);
    press(window, Key::Return);
}

/// The menu item titled `item`, of the menu open now.
fn menu_item(window: &AppWindow, item: &str) -> ElementHandle {
    let mut found = None;
    for row in ElementHandle::find_by_element_type_name(window, "MenuItemBase") {
        row.visit_descendants(|element| {
            if element.type_name().as_deref() == Some("Text")
                && element.accessible_label().as_deref() == Some(item)
            {
                found = Some(element);
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        if found.is_some() {
            break;
        }
    }
    found.unwrap_or_else(|| panic!("a menu item {item:?}"))
}

fn rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

fn row_of(window: &AppWindow, tag: &str) -> TagTableRow {
    rows(window)
        .into_iter()
        .find(|row| row.tag == tag)
        .unwrap_or_else(|| panic!("a {tag} row"))
}

fn file_named(session: &Session, name: &str) -> FileId {
    session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location.file_name() == name)
        .unwrap_or_else(|| panic!("{name} is open"))
        .id
}

/// @req-4.1 @smoke: One tag edit changes only that tag.
#[test]
fn smoke_one_tag_edit_changes_only_that_tag() {
    let dir = TempDir::small("one-tag");
    let session = open(&dir);
    let window = session.window();
    let before: Vec<_> = session
        .workspace()
        .files()
        .iter()
        .map(|f| (f.id, f.file.clone()))
        .collect();

    // When the user changes Patient Name in one CT instance.
    select_instance(window, "ct-001.dcm, 1 of 3");
    let ct = file_named(&session, "ct-001.dcm");
    edit(window, "(0010,0010) Patient's Name", "CHANGED^NAME");
    assert!(session.editing().is_none(), "Enter staged it");

    // Then pending changes lists exactly one element in exactly one file.
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, CommandKind::SetValue);
    assert_eq!(pending[0].changes.len(), 1);
    assert_eq!(pending[0].description.lines.len(), 1);
    assert_eq!(pending[0].files().into_iter().collect::<Vec<_>>(), [ct]);
    assert_eq!(pending[0].changes[0].path(), &ElementPath::top(0x0010_0010));
    assert_eq!(window.get_pending_count(), 1);
    let name = row_of(window, "(0010,0010)");
    assert!(name.pending);
    assert_eq!(name.value, "CHANGED^NAME");

    // And no UID, reference or other element is pending anywhere: every
    // other file is as it was opened.
    for (id, original) in &before {
        if *id != ct {
            assert_eq!(&session.workspace().get(*id).unwrap().file, original);
        }
    }
    assert_eq!(rows(window).iter().filter(|r| r.pending).count(), 1);
}

/// @req-8.4 @smoke: A value that cannot be stored cannot be committed.
#[test]
fn smoke_a_value_that_cannot_be_stored_is_not_committed() {
    let dir = TempDir::small("blocked");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "ct-001.dcm, 1 of 3");

    for (label, value, reason) in [
        (
            "(0018,0050) Slice Thickness",
            "abc",
            "is not a decimal string",
        ),
        (
            "(0020,0010) Study ID",
            "a value longer than sixteen",
            "is longer than 16 characters",
        ),
        ("(0008,0020) Study Date", "20260230", "is not a real date"),
        (
            "(0020,000D) Study Instance UID",
            "1.2..3",
            "is a malformed UID",
        ),
    ] {
        // When the user types the value and presses Enter.
        edit(window, label, value);

        // Then the value is not committed and the reason is shown.
        let (_, text, shown) = session
            .editing()
            .unwrap_or_else(|| panic!("{label}: the edit stays"));
        assert_eq!(text, value, "{label}");
        assert!(shown.contains(reason), "{label}: {shown}");
        assert!(exists(window, &shown), "{label}: the reason is on screen");
        // And pending changes is unchanged.
        assert!(session.workspace().pending().is_empty(), "{label}");
        assert_eq!(window.get_pending_count(), 0);

        // Cancel ends the edit.
        let row = find(window, label);
        click(&button_below(window, "Cancel", row.absolute_position().y));
        assert!(session.editing().is_none(), "{label}");
        assert!(session.workspace().pending().is_empty());
    }
}

/// @req-4.1 @e2e: Elements can be changed and deleted.
#[test]
#[ignore = "e2e"]
fn elements_can_be_changed_and_deleted() {
    let dir = TempDir::new("change-delete", test_corpus::editing_session(DEFAULT_SEED));
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "ct-001.dcm, 1 of 3");
    let ct = file_named(&session, "ct-001.dcm");
    let opened = session.workspace().get(ct).unwrap().file.clone();

    // When the user changes Study Description, through Edit › Edit Value.
    click(&reveal(window, "(0008,1030) Study Description"));
    click(&find(window, "Edit"));
    click(&menu_item(window, "Edit Value"));
    let (_, text, hint) = session.editing().expect("an edit started");
    assert_eq!(text, test_corpus::EDITING_STUDY_DESCRIPTION);
    assert!(
        hint.starts_with("LO · up to 64 characters · 6/64"),
        "{hint}"
    );
    type_text(window, "PROSTATE");
    press(window, Key::Return);

    // And deletes Station Name, through its context menu.
    let station = reveal(window, "(0008,1010) Station Name");
    station.mock_single_click(PointerEventButton::Right);
    slint::platform::update_timers_and_animations();
    click(&menu_item(window, "Delete Element"));

    // A deletion with Del on another row, undone with Ctrl+Z.
    click(&reveal(window, "(0008,0080) Institution Name"));
    press(window, Key::Delete);
    assert_eq!(session.workspace().pending().len(), 3);
    press_ctrl(window, 'z');

    // Then both changes appear in pending changes.
    let pending = session.workspace().pending().to_vec();
    let titles: Vec<&str> = pending
        .iter()
        .map(|c| c.description.title.as_str())
        .collect();
    assert_eq!(titles, ["Set Study Description", "Delete Station Name"]);
    assert_eq!(
        pending[1].description.lines[0].text,
        format!(
            "Station Name: {} → (deleted)",
            test_corpus::EDITING_STATION_NAME
        )
    );
    assert_eq!(window.get_pending_count(), 2);

    // And are marked in the tag tree.
    let description = row_of(window, "(0008,1030)");
    assert!(description.pending);
    assert_eq!(
        (description.old_value.as_str(), description.value.as_str()),
        (test_corpus::EDITING_STUDY_DESCRIPTION, "PROSTATE")
    );
    let station = row_of(window, "(0008,1010)");
    assert!(station.deleted);
    let marked = reveal(window, "(0008,1010) Station Name, pending, deleted");
    assert_eq!(
        marked.accessible_value().as_deref(),
        Some(format!("{} → (deleted)", test_corpus::EDITING_STATION_NAME).as_str())
    );
    let institution = row_of(window, "(0008,0080)");
    assert!(!institution.deleted && !institution.pending);

    // Undone, the file is as it was opened.
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(session.workspace().get(ct).unwrap().file, opened);
    assert!(rows(window).iter().all(|r| !r.deleted && !r.pending));
}

/// @req-8.4 @e2e: An invalid value can be forced for test data.
#[test]
#[ignore = "e2e"]
fn an_invalid_value_can_be_forced_and_is_shown_in_red() {
    let dir = TempDir::small("force");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "ct-001.dcm, 1 of 3");
    let ct = file_named(&session, "ct-001.dcm");

    // Given the user has typed "abc" into a DS element.
    edit(window, "(0018,0050) Slice Thickness", "abc");
    assert!(session.workspace().pending().is_empty());

    // When the user chooses "Write invalid value anyway": a confirmation
    // names the value and the VR, and Cancel writes nothing.
    let row = find(window, "(0018,0050) Slice Thickness");
    click(&button_below(
        window,
        "Write invalid value anyway…",
        row.absolute_position().y,
    ));
    let confirm = find(window, "Write an invalid value?");
    let text = window.get_override_text().to_string();
    assert!(text.starts_with("\"abc\" breaks the DS rules."), "{text}");
    assert!(exists(window, &text));
    click(&button_below(
        window,
        "Cancel",
        confirm.absolute_position().y,
    ));
    assert!(!exists(window, "Write an invalid value?"));
    assert!(session.workspace().pending().is_empty());
    assert!(session.editing().is_some(), "the edit stays");
    // The field has the focus again: typing goes on in it.
    press(window, Key::End);
    type_text(window, "d");
    assert_eq!(session.editing().unwrap().1, "abcd");
    press(window, Key::Backspace);
    assert_eq!(session.editing().unwrap().1, "abc");

    // Write invalid value writes it.
    let row = find(window, "(0018,0050) Slice Thickness");
    click(&button_below(
        window,
        "Write invalid value anyway…",
        row.absolute_position().y,
    ));
    click(&button_below(window, "Write invalid value", 0.0));

    // Then the value is committed exactly as typed and shown in red.
    assert!(session.editing().is_none());
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    let stored = session
        .workspace()
        .get(ct)
        .unwrap()
        .file
        .body
        .get(0x0018_0050)
        .unwrap()
        .value
        .clone();
    assert_eq!(stored, Value::Bytes(b"abc ".to_vec()));
    let thickness = row_of(window, "(0018,0050)");
    assert!(thickness.pending && thickness.overridden);
    assert_eq!(thickness.value, "abc");
    assert!(exists(
        window,
        "(0018,0050) Slice Thickness, pending, invalid value"
    ));

    // And the change log records that the override was used: the pending
    // change carries it, and pending changes shows its line in red.
    let [Change::SetValue { overridden, .. }] = pending[0].changes.as_slice() else {
        panic!("one value set: {:?}", pending[0].changes);
    };
    assert!(*overridden);
    assert!(pending[0].description.lines[0].overridden);
    let cards: Vec<_> = window.get_pending_cards().iter().collect();
    assert!(cards[0].lines.iter().all(|line| line.overridden));
}

/// Where the File Meta Information group of `file` ends: the preamble,
/// "DICM", the 12 bytes of (0002,0000), and the group's length.
fn meta_end(file: &sigiledit_dicom::DicomFile) -> usize {
    let Value::Bytes(length) = &file.meta.get(0x0002_0000).unwrap().value else {
        panic!("no meta group length");
    };
    128 + 4 + 12 + u32::from_le_bytes(length[..].try_into().unwrap()) as usize
}

/// @req-8.6 @e2e: Transfer Syntax UID can be edited, with a warning.
#[test]
#[ignore = "e2e"]
fn transfer_syntax_uid_can_be_edited_with_a_warning() {
    let dir = TempDir::small("transfer-syntax");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "ct-001.dcm, 1 of 3");
    let ct = file_named(&session, "ct-001.dcm");
    let on_disk = match &session.workspace().get(ct).unwrap().location {
        sigiledit_model::Location::Disk(path) => path.clone(),
        other => panic!("{other} is not on disk"),
    };
    let source = std::fs::read(&on_disk).unwrap();

    // When the user edits Transfer Syntax UID (0002,0010).
    click(&reveal(window, "(0002,0010) Transfer Syntax UID"));
    press(window, Key::Return);

    // Then a warning says the edit changes only this tag, not the encoding,
    // and the file may become unreadable: under the field, in the warning
    // style.
    let (_, text, shown) = session.editing().expect("an edit started");
    assert_eq!(text, "1.2.840.10008.1.2.1");
    assert_eq!(shown, sigiledit_model::TRANSFER_SYNTAX_WARNING);
    assert!(exists(window, &shown), "the warning is on screen");
    let row = row_of(window, "(0002,0010)");
    assert!(row.editing && row.warning && !row.blocked, "{row:?}");
    let entry = rows(window)
        .into_iter()
        .find(|r| r.kind == sigiledit::ui::TagRowKind::Editor)
        .expect("the editor entry");
    assert!(entry.warning && !entry.blocked);
    assert_eq!(entry.value, sigiledit_model::TRANSFER_SYNTAX_WARNING);

    // When the user confirms, with Enter.
    type_text(window, "1.2.840.10008.1.2");
    assert_eq!(
        session.editing().unwrap().2,
        sigiledit_model::TRANSFER_SYNTAX_WARNING,
        "the warning stays while the value can be stored"
    );
    press(window, Key::Return);
    assert!(session.editing().is_none(), "Enter staged it");

    // Then only that tag is pending.
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].changes.len(), 1);
    assert_eq!(pending[0].files().into_iter().collect::<Vec<_>>(), [ct]);
    assert_eq!(pending[0].changes[0].path(), &ElementPath::top(0x0002_0010));
    assert_eq!(window.get_pending_count(), 1);
    assert_eq!(rows(window).iter().filter(|r| r.pending).count(), 1);
    assert!(row_of(window, "(0002,0010)").pending);

    // And the dataset bytes are unchanged on save: written with the file on
    // disk as its source, everything after the meta group is the source's.
    let workspace = session.workspace();
    let file = &workspace.get(ct).unwrap().file;
    let original = workspace.original(ct).unwrap();
    let mut written = Vec::new();
    {
        // The source is closed at the end of this block, before the file is
        // read again (Windows).
        let mut from = std::fs::File::open(&on_disk).unwrap();
        file.write(&mut written, Some(&mut from)).unwrap();
    }
    assert!(
        written[meta_end(file)..] == source[meta_end(original)..],
        "the body bytes changed"
    );
    // Nothing was written to disk.
    assert!(std::fs::read(&on_disk).unwrap() == source);
}
