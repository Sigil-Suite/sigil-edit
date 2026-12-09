// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of sequence items and copy and paste: requirements 4.2
//! (#546), 4.7 (#551) and 2.5 (#534), driven through the window with the
//! mouse and the Edit menu's shortcuts, on sessions written to a temporary
//! folder, at the minimum window, 1024 × 700.
//!
//! The tests are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored items_paste::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use sigiledit_dicom::{DicomFile, Item, Value};
use sigiledit_model::{CommandKind, FileId};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{
    COMPARE_COPY, CORPUS_PATIENT, CorpusFile, DEFAULT_SEED, SECOND_PATIENT, SessionSpec,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// (300A,00B0) Beam Sequence.
const BEAMS: u32 = 0x300A_00B0;
/// (300A,0111) Control Point Sequence.
const CONTROL_POINTS: u32 = 0x300A_0111;
/// (300A,0112) Control Point Index.
const CONTROL_POINT_INDEX: u32 = 0x300A_0112;

/// Sessions in a folder of their own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, folders: Vec<(&str, Vec<CorpusFile>)>) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-items-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (folder, files) in folders {
            test_corpus::write_files(files, &dir.join(folder)).unwrap();
        }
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

/// SigilEdit at its minimum window, 1024 × 700, with `paths` open.
fn open(paths: Vec<PathBuf>) -> Session {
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
    session.open_paths(paths);
    session
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Scrolls the area labelled `area` by the wheel over its middle.
fn scroll(window: &AppWindow, area: &str, dy: f32) {
    let area = ElementHandle::find_by_accessible_label(window, area)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {area:?}"));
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

/// The `nth` element labelled `label`, scrolling `area` down from its top
/// until the element is wholly in view, as the user would.
fn find_in(window: &AppWindow, area: &str, label: &str, nth: usize) -> ElementHandle {
    scroll(window, area, 100_000.0);
    for _ in 0..80 {
        let bounds = ElementHandle::find_by_accessible_label(window, area)
            .next()
            .unwrap_or_else(|| panic!("an element labelled {area:?}"));
        let (top, height) = (bounds.absolute_position().y, bounds.size().height);
        if let Some(element) = ElementHandle::find_by_accessible_label(window, label).nth(nth) {
            let (at, size) = (element.absolute_position(), element.size());
            if at.y >= top && at.y + size.height <= top + height {
                return element;
            }
        }
        scroll(window, area, -84.0);
    }
    panic!("no element labelled {label:?} in view in {area}");
}

/// Clicks the `nth` element labelled `label` in `area`.
fn click_in(window: &AppWindow, area: &str, label: &str, nth: usize) {
    click(&find_in(window, area, label, nth));
}

/// Opens the sequence or item labelled `label` with its caret.
fn expand(window: &AppWindow, label: &str) {
    find_in(window, "Tag table", &format!("Expand {label}"), 0).invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
}

/// Selects the series or instance whose patient tree row starts with
/// `label`, the `nth` such, as listed, as a click on it does. Rows of two
/// patients may read the same, so the row is clicked by its place in the
/// tree rather than found by its label.
fn select_in_tree(window: &AppWindow, label: &str, nth: usize) {
    let index = window
        .get_tree_rows()
        .iter()
        .filter(|row| row.accessible.starts_with(label))
        .nth(nth)
        .unwrap_or_else(|| panic!("a tree row {label:?}"))
        .index;
    window.invoke_tree_row_clicked(index);
    slint::platform::update_timers_and_animations();
}

/// Presses `keys` together, then releases them.
fn chord(window: &AppWindow, keys: &[SharedString]) {
    for key in keys {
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

fn ctrl(window: &AppWindow, key: char) {
    chord(
        window,
        &[Key::Control.into(), SharedString::from(key.to_string())],
    );
}

fn add_item(window: &AppWindow) {
    chord(
        window,
        &[Key::Control.into(), Key::Shift.into(), Key::Insert.into()],
    );
}

fn remove_item(window: &AppWindow) {
    chord(
        window,
        &[Key::Control.into(), Key::Shift.into(), Key::Delete.into()],
    );
}

fn move_item_up(window: &AppWindow) {
    chord(window, &[Key::Alt.into(), Key::UpArrow.into()]);
}

fn file(session: &Session, id: FileId) -> DicomFile {
    session.workspace().get(id).unwrap().file.clone()
}

fn shown(session: &Session) -> FileId {
    session.shown_file().expect("a file is shown")
}

fn items_of(data_set: &sigiledit_dicom::DataSet, tag: u32) -> Vec<Item> {
    match &data_set.get(tag).expect("the sequence").value {
        Value::Sequence(sequence) => sequence.items.clone(),
        other => panic!("not a sequence: {other:?}"),
    }
}

/// `item` with every element's offset 0, as a copy holds it.
fn without_offsets(mut item: Item) -> Item {
    fn clear(data_set: &mut sigiledit_dicom::DataSet) {
        for element in &mut data_set.elements {
            element.offset = 0;
            if let Value::Sequence(sequence) = &mut element.value {
                for item in &mut sequence.items {
                    clear(&mut item.data_set);
                }
            }
        }
    }
    clear(&mut item.data_set);
    item
}

/// The Control Point Index of each control point of beam 2, or `new` for
/// an item without one.
fn control_points_of_beam_2(file: &DicomFile) -> Vec<String> {
    let beam = &items_of(&file.body, BEAMS)[1];
    items_of(&beam.data_set, CONTROL_POINTS)
        .iter()
        .map(
            |item| match item.data_set.get(CONTROL_POINT_INDEX).map(|e| &e.value) {
                Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes).trim().to_owned(),
                _ => "new".to_owned(),
            },
        )
        .collect()
}

/// @req-4.2 @e2e: Sequence items can be added, removed and reordered.
#[test]
#[ignore = "e2e"]
fn sequence_items_are_added_removed_and_reordered() {
    // Given a sequence with three items: the control points of beam 2 in
    // the copy of the plan Compare files uses.
    let dir = TempDir::new(
        "reorder",
        vec![("data", test_corpus::compare_session(DEFAULT_SEED))],
    );
    let copy = dir.path(&format!("data/{COMPARE_COPY}"));
    let on_disk = std::fs::read(&copy).unwrap();
    let session = open(vec![copy.clone()]);
    let window = session.window();
    select_in_tree(window, "RTPLAN", 0);
    let plan = shown(&session);
    let original = file(&session, plan);
    assert_eq!(control_points_of_beam_2(&original), ["0", "1", "2"]);
    expand(window, "(300A,00B0) Beam Sequence");
    expand(window, "Item 2 of (300A,00B0)");
    expand(window, "(300A,0111) Control Point Sequence");

    // When the user adds an item, removes the first and moves the last to
    // the top.
    click_in(window, "Tag table", "(300A,0111) Control Point Sequence", 0);
    assert!(window.get_can_add_item());
    add_item(window);
    assert_eq!(
        control_points_of_beam_2(&file(&session, plan)),
        ["0", "1", "2", "new"]
    );
    click_in(window, "Tag table", "Item 1 of (300A,0111)", 0);
    assert!(window.get_can_remove_item());
    remove_item(window);
    assert_eq!(
        control_points_of_beam_2(&file(&session, plan)),
        ["1", "2", "new"]
    );
    click_in(window, "Tag table", "Item 3 of (300A,0111)", 0);
    move_item_up(window);
    // The moved item stays selected, so the shortcut moves it again.
    move_item_up(window);
    assert!(!window.get_can_move_item_up());

    // Then the tag tree shows the new item order.
    assert_eq!(
        control_points_of_beam_2(&file(&session, plan)),
        ["new", "1", "2"]
    );
    let item_rows: Vec<String> = window
        .get_tag_rows()
        .iter()
        .filter(|row| row.item_label.ends_with("of (300A,0111)"))
        .map(|row| row.item_label.to_string())
        .collect();
    assert_eq!(
        item_rows,
        [
            "Item 1 of (300A,0111)",
            "Item 2 of (300A,0111)",
            "Item 3 of (300A,0111)"
        ]
    );
    // The items that hold control points, opened, show them in order; the
    // new one, first, is empty.
    expand(window, "Item 2 of (300A,0111)");
    expand(window, "Item 3 of (300A,0111)");
    let indexes: Vec<String> = window
        .get_tag_rows()
        .iter()
        .filter(|row| row.tag == "(300A,0112)" && row.depth == 4)
        .map(|row| row.value.to_string())
        .collect();
    assert_eq!(indexes, ["1", "2"]);
    assert!(
        !window
            .get_tag_rows()
            .iter()
            .any(|row| row.item_label == "Item 1 of (300A,0111)" && row.has_caret)
    );

    // And each change is listed in pending changes.
    let kinds: Vec<CommandKind> = session
        .workspace()
        .pending()
        .iter()
        .map(|c| c.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            CommandKind::ItemAdd,
            CommandKind::ItemRemove,
            CommandKind::ItemMove,
            CommandKind::ItemMove
        ]
    );
    assert_eq!(window.get_pending_cards().row_count(), 4);
    assert_eq!(std::fs::read(&copy).unwrap(), on_disk);
}

/// @req-4.2 @e2e: A sequence item can be copied and pasted.
#[test]
#[ignore = "e2e"]
fn a_beam_item_is_copied_into_another_plan_of_the_same_patient() {
    let spec = SessionSpec {
        rtplans: 2,
        ..SessionSpec::SMALL
    };
    let dir = TempDir::new(
        "beam",
        vec![("patient", test_corpus::session(DEFAULT_SEED, &spec))],
    );
    let session = open(vec![dir.path("patient")]);
    let window = session.window();

    // When the user copies a beam item.
    select_in_tree(window, "RTPLAN · PLAN01", 0);
    let first = shown(&session);
    expand(window, "(300A,00B0) Beam Sequence");
    click_in(window, "Tag table", "Item 1 of (300A,00B0)", 0);
    assert!(window.get_can_copy());
    ctrl(window, 'c');
    let copied = without_offsets(items_of(&file(&session, first).body, BEAMS)[0].clone());

    // And pastes it into the same sequence of another plan of the patient.
    select_in_tree(window, "RTPLAN · PLAN02", 0);
    let second = shown(&session);
    assert_ne!(first, second);
    let before = items_of(&file(&session, second).body, BEAMS);
    click_in(window, "Tag table", "(300A,00B0) Beam Sequence", 0);
    assert!(window.get_can_paste());
    ctrl(window, 'v');

    // Then the target sequence has one more item with the same elements and
    // values, with no warning.
    assert!(
        ElementHandle::find_by_accessible_label(window, "Paste into another patient?")
            .next()
            .is_none()
    );
    let after = items_of(&file(&session, second).body, BEAMS);
    assert_eq!(after.len(), before.len() + 1);
    // As copied: the copy keeps no offsets into its source file.
    assert_eq!(after[before.len()], copied);
    let pending = session.workspace().pending().to_vec();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, CommandKind::Paste);
    assert_eq!(
        session.selected_tag().and_then(|node| node.levels[0].item),
        Some(before.len())
    );
}

/// @req-2.5 @req-4.7 @e2e: Pasting between files of different patients
/// warns first, naming both, and nothing is pasted unless the user
/// confirms.
#[test]
#[ignore = "e2e"]
fn a_sequence_pasted_into_another_patients_file_warns_first() {
    let dir = TempDir::new(
        "patients",
        vec![
            (
                "a",
                test_corpus::patient_session(1, &SessionSpec::SMALL, &CORPUS_PATIENT),
            ),
            (
                "b",
                test_corpus::patient_session(2, &SessionSpec::SMALL, &SECOND_PATIENT),
            ),
        ],
    );
    let session = open(vec![dir.path("a"), dir.path("b")]);
    let window = session.window();

    // Given a sequence copied from a file of patient A: the Referenced
    // Structure Set Sequence of the plan.
    select_in_tree(window, "RTPLAN · PLAN01", 0);
    let ours = shown(&session);
    click_in(
        window,
        "Tag table",
        "(300C,0060) Referenced Structure Set Sequence",
        0,
    );
    ctrl(window, 'c');
    // When the user pastes it into a file of patient B that lacks it: the
    // dose.
    select_in_tree(window, "RTDOSE", 1);
    let theirs = shown(&session);
    assert_ne!(ours, theirs);
    let before = file(&session, theirs);
    assert!(before.body.get(0x300C_0060).is_none());
    ctrl(window, 'v');

    // Then the cross-patient warning appears before anything is pasted,
    // naming both patients.
    let warning = window.get_paste_warning_text().to_string();
    assert!(warning.contains(CORPUS_PATIENT.name), "{warning}");
    assert!(warning.contains(SECOND_PATIENT.name), "{warning}");
    assert!(
        ElementHandle::find_by_accessible_label(window, "Paste into another patient?")
            .next()
            .is_some()
    );
    assert_eq!(file(&session, theirs), before);
    assert!(session.workspace().pending().is_empty());

    // And nothing is pasted unless the user confirms: Cancel pastes
    // nothing; Paste anyway pastes it.
    click(
        &ElementHandle::find_by_accessible_label(window, "Cancel")
            .next()
            .expect("Cancel"),
    );
    assert_eq!(file(&session, theirs), before);
    assert!(session.workspace().pending().is_empty());
    ctrl(window, 'v');
    click(
        &ElementHandle::find_by_accessible_label(window, "Paste anyway")
            .next()
            .expect("Paste anyway"),
    );
    assert_eq!(session.workspace().pending().len(), 1);
    assert_ne!(file(&session, theirs), before);
}
