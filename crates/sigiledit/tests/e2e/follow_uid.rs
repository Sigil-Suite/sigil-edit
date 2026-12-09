// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of following a UID change to its references:
//! requirement 6.4 (#565), driven through the window with the mouse and the
//! keyboard, on the small synthetic session written to a temporary folder.
//!
//! - `following_a_uid_change_is_offered_off_by_default` is the `@e2e` test
//!   of 6.4's "Following a UID change to its references is offered, off by
//!   default". It is `#[ignore = "e2e"]`; run it with
//!   `cargo test -p sigiledit --test e2e -- --include-ignored follow_uid::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit_dicom::{ElementPath, PathStep, Value};
use sigiledit_model::{CommandKind, FileId, TargetKind, scan_references};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, SharedString};
use test_corpus::{DEFAULT_SEED, SessionSpec};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The structure set's new SOP Instance UID.
const NEW_UID: &str = "2.25.987654321";

/// The small session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn small(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-follow-uid-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(
            test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
            &dir,
        )
        .unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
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

fn find(window: &sigiledit::ui::AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Scrolls the area labelled `area` by the wheel over its middle.
fn scroll(window: &sigiledit::ui::AppWindow, area: &str, dy: f32) {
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
fn select_instance(window: &sigiledit::ui::AppWindow, label: &str) {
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
fn reveal(window: &sigiledit::ui::AppWindow, label: &str) -> ElementHandle {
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
fn press(window: &sigiledit::ui::AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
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

/// The UID at `path` of `file`, without padding.
fn uid_at(session: &Session, file: FileId, path: &ElementPath) -> String {
    let workspace = session.workspace();
    let mut data_set = &workspace.get(file).unwrap().file.body;
    for step in &path.steps {
        let Some(Value::Sequence(sequence)) = data_set.get(step.sequence).map(|e| &e.value) else {
            panic!("a sequence at {:08X}", step.sequence);
        };
        data_set = &sequence.items[step.item].data_set;
    }
    match data_set.get(path.tag).map(|e| &e.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        other => panic!("no value at {path:?}: {other:?}"),
    }
}

/// @req-6.4 @e2e: Following a UID change to its references is offered, off
/// by default.
#[test]
#[ignore = "e2e"]
fn following_a_uid_change_is_offered_off_by_default() {
    let dir = TempDir::small("offered");
    let session = open(&dir);
    let window = session.window();
    let set = file_named(&session, "rtstruct-01.dcm");
    let plan = file_named(&session, "rtplan-01.dcm");
    let sop = ElementPath::top(0x0008_0018);
    let old = uid_at(&session, set, &sop);
    // RT Plan › Referenced Structure Set Sequence › Referenced SOP Instance
    // UID.
    let plan_reference = ElementPath::nested(
        vec![PathStep {
            sequence: 0x300C_0060,
            item: 0,
        }],
        0x0008_1155,
    );
    assert_eq!(uid_at(&session, plan, &plan_reference), old);
    let scan = scan_references(
        &session.workspace(),
        TargetKind::SopInstance,
        &old,
        Some(set),
    );
    assert!(scan.references() >= 1 && scan.files() >= 1);

    // When the user edits the SOP Instance UID of the RTSTRUCT
    select_instance(window, "rtstruct-01.dcm, 1 of 1");
    click(&reveal(window, "(0008,0018) SOP Instance UID"));
    press(window, Key::Return);
    for c in NEW_UID.chars() {
        press(window, c.to_string());
    }
    press(window, Key::Return);

    // Then the edit offers "Also update references", unticked
    assert!(window.get_edit_uid_open(), "Edit a UID opened");
    assert!(
        session.workspace().pending().is_empty(),
        "nothing staged yet"
    );
    find(window, "Edit a UID");
    let context = find(window, "UID edited");
    assert!(
        context
            .accessible_value()
            .unwrap()
            .starts_with("(0008,0018) SOP Instance UID · "),
        "{:?}",
        context.accessible_value()
    );
    let option =
        ElementHandle::find_by_accessible_label(window, &window.get_edit_uid_option_text())
            .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
            .expect("the Also update references checkbox");
    assert_eq!(option.accessible_checked(), Some(false));
    assert!(!window.get_edit_uid_follow());

    // And the option states how many references in how many files would
    // change
    let text = window.get_edit_uid_option_text().to_string();
    assert_eq!(
        text,
        sigiledit_model::option_text(scan.references(), scan.files())
    );
    assert!(text.starts_with("Also update "), "{text}");
    assert!(window.get_edit_uid_option_enabled());
    let notes: Vec<String> = ElementHandle::find_by_accessible_label(window, "Note")
        .filter_map(|note| note.accessible_value().map(|v| v.to_string()))
        .collect();
    assert!(
        notes
            .iter()
            .any(|n| n == sigiledit_model::UNLOADED_FILES_NOTE),
        "{notes:?}"
    );

    // Ticking it and staging gives one command that follows the UID to the
    // plan; one undo puts every value back.
    click(&option);
    assert!(window.get_edit_uid_follow());
    let stage = ElementHandle::find_by_accessible_label(window, "Stage edit")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("Stage edit");
    click(&stage);
    assert!(!window.get_edit_uid_open(), "the dialog closed");
    assert!(session.editing().is_none(), "the edit ended");
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, CommandKind::FollowUid);
    assert_eq!(window.get_pending_count(), 1);
    assert_eq!(uid_at(&session, plan, &plan_reference), NEW_UID);
    session.undo();
    assert_eq!(uid_at(&session, set, &sop), old);
    assert_eq!(uid_at(&session, plan, &plan_reference), old);
}
