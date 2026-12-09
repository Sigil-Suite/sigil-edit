// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of Compare files: the `@e2e` scenarios of requirement
//! 3.6 (#542), on the compare session written to a temporary folder.
//!
//! - `two_files_can_be_compared`: two files, one clicked and the other
//!   Ctrl-clicked.
//! - `one_file_is_compared_before_and_after_its_edit`: one file, edited in
//!   place in the tag table, compared with itself as it is on disk.
//!
//! Both are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored compare_files::`.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{
    AppWindow, CompareRow, CompareStatus, CompareValueKind, ThemeChoice, TreeRowKind,
};
use sigiledit_model::Selection;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{
    COMPARE_GANTRY_ANGLE, COMPARE_PLAN_DESCRIPTION, DEFAULT_SEED, GANTRY_ANGLES, PATIENT_NAME,
    compare_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-compare-{test}-{}",
            std::process::id()
        ));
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

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// The tree rows labelled `label`, in order.
fn tree_rows(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_element_type_name(window, "TreeRow")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::ListItem))
        .filter(|e| {
            e.accessible_label()
                .is_some_and(|text| text.starts_with(label))
        })
        .collect()
}

/// Clicks `row` with Control held: Cmd on macOS is Slint's `meta`, and the
/// tree takes either.
fn ctrl_click(window: &AppWindow, row: &ElementHandle) {
    let control = SharedString::from(Key::Control);
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    row.mock_single_click(PointerEventButton::Left);
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    slint::platform::update_timers_and_animations();
}

/// Chooses `item` from the menu `menu`.
fn choose(window: &AppWindow, menu: &str, item: &str) {
    slint::platform::update_timers_and_animations();
    find(window, menu).mock_single_click(PointerEventButton::Left);
    find(window, item).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Closes every series but the RTPLAN ones, so that both plans are on
/// screen.
fn show_only_plans(window: &AppWindow) {
    let others: Vec<String> = window
        .get_tree_rows()
        .iter()
        .filter(|r| r.kind == TreeRowKind::Series && !r.label.starts_with("RTPLAN"))
        .map(|r| r.label.to_string())
        .collect();
    for label in others {
        find(window, &format!("Collapse {label}")).mock_single_click(PointerEventButton::Left);
    }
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

/// Clicks the tag table row labelled `label`, scrolled into view, presses
/// Enter, types `text` over the value, and presses Enter.
fn edit(window: &AppWindow, label: &str, text: &str) {
    reveal(window, label).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    press(window, Key::Return);
    for c in text.chars() {
        press(window, c.to_string());
    }
    press(window, Key::Return);
}

fn rows(window: &AppWindow) -> Vec<CompareRow> {
    window.get_compare_rows().iter().collect()
}

fn row<'a>(rows: &'a [CompareRow], name: &str) -> &'a CompareRow {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("a row {name:?} in {rows:?}"))
}

// @req-3.6 @e2e
#[test]
#[ignore = "e2e"]
fn two_files_can_be_compared() {
    // Given two RTPLAN files that differ in one beam's Gantry Angle: the
    // plan of the synthetic patient, and an old export of it.
    let dir = TempDir::new("two-files");
    test_corpus::write_files(compare_session(DEFAULT_SEED), &dir.path("session")).unwrap();
    let before = dir.snapshot();
    let session = open(vec![dir.path("session")]);
    let window = session.window();

    // When the user diffs them: one clicked, the other Ctrl-clicked, then
    // View › Compare Files….
    // The other series are closed first, so both plans are on screen.
    show_only_plans(window);
    let plans = tree_rows(window, "rtplan-01.dcm");
    assert_eq!(plans.len(), 2, "both plans are in the tree");
    plans[0].mock_single_click(PointerEventButton::Left);
    // The rows are listed again after a click: find the second anew.
    ctrl_click(window, &tree_rows(window, "rtplan-01.dcm")[1]);
    let Selection::Instances(selected) = session.selection() else {
        panic!("instances are selected");
    };
    assert_eq!(selected.len(), 2);
    choose(window, "View", "Compare Files…");
    assert!(session.main_view_is_compare());

    // The header names both files with their locations, and the count. The
    // first file is the one selected first: the export.
    assert_eq!(
        window.get_compare_header(),
        format!(
            "rtplan-01.dcm ({}) vs rtplan-01.dcm (rt)",
            Path::new("exports").join("old").display()
        )
    );
    assert_eq!(window.get_compare_count(), "4 differences");
    assert!(
        ElementHandle::find_by_accessible_label(window, "Differences only")
            .any(|e| e.accessible_checked() == Some(true))
    );

    // Then Gantry Angle is marked as changed with both values.
    let shown = rows(window);
    let angle = row(&shown, "Gantry Angle [beam 1, cp 1]");
    assert_eq!(angle.status, CompareStatus::Changed);
    assert_eq!(
        (angle.left.as_str(), angle.right.as_str()),
        (COMPARE_GANTRY_ANGLE, GANTRY_ANGLES[0])
    );
    assert!(
        ElementHandle::find_by_accessible_label(
            window,
            "Changed, (300A,011E) Gantry Angle [beam 1, cp 1], 179, 0"
        )
        .next()
        .is_some()
    );

    // And elements present in only one file are marked added or removed.
    let time = row(&shown, "RT Plan Time");
    assert_eq!(time.status, CompareStatus::Added);
    assert_eq!(time.left_kind, CompareValueKind::Absent);
    let description = row(&shown, "RT Plan Description");
    assert_eq!(description.status, CompareStatus::Removed);
    assert_eq!(description.left, COMPARE_PLAN_DESCRIPTION);
    assert_eq!(description.right_kind, CompareValueKind::Absent);
    let point = row(&shown, "Control Point Sequence [beam 2, cp 3]");
    assert_eq!(point.status, CompareStatus::Removed);
    assert_eq!(point.left, "2 elements");
    for name in [
        "Control Point Index [beam 2, cp 3]",
        "Cumulative Meterset Weight [beam 2, cp 3]",
    ] {
        assert_eq!(row(&shown, name).status, CompareStatus::Removed, "{name}");
    }
    assert!(shown.iter().all(|row| row.status != CompareStatus::Same));
    assert_eq!(shown.len(), 6);

    // With *Differences only* unticked, the elements that are the same show
    // too, and only the rows on screen are built.
    ElementHandle::find_by_accessible_label(window, "Differences only")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    let all = rows(window);
    assert!(all.len() > shown.len() + 20, "{} rows", all.len());
    assert_eq!(row(&all, "Patient's Name").status, CompareStatus::Same);
    let built = ElementHandle::find_by_element_type_name(window, "CompareRowView").count();
    assert!(built > 0 && built < all.len(), "{built} rows built");

    // The view lays out at 1024 × 700 in both themes.
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        window.invoke_choose_theme(theme);
        slint::platform::update_timers_and_animations();
        for label in ["Compared elements", "Differences only", "4 differences"] {
            let element = find(window, label);
            let (at, size) = (element.absolute_position(), element.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
            assert!(at.x + size.width <= 1024.0, "{theme:?}: {label} at {at:?}");
            assert!(at.y + size.height <= 700.0, "{theme:?}: {label} at {at:?}");
        }
    }

    // Comparing wrote nothing.
    find(window, "← Tags").mock_single_click(PointerEventButton::Left);
    assert!(!session.main_view_is_compare());
    assert_eq!(dir.snapshot(), before);
}

// @req-3.6 @e2e
#[test]
#[ignore = "e2e"]
fn one_file_is_compared_before_and_after_its_edit() {
    // Given an RTPLAN whose Patient's Name the user has changed in place,
    // not yet saved.
    let dir = TempDir::new("before-after");
    test_corpus::write_files(compare_session(DEFAULT_SEED), &dir.path("session")).unwrap();
    let before = dir.snapshot();
    let session = open(vec![dir.path("session")]);
    let window = session.window();
    show_only_plans(window);
    // The first plan in the tree is the old export.
    tree_rows(window, "rtplan-01.dcm")[0].mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    edit(window, "(0010,0010) Patient's Name", "EDITED^NAME");
    assert!(session.editing().is_none(), "Enter staged it");
    assert_eq!(session.workspace().pending().len(), 1);

    // When the user chooses View › Compare Files… with that one file
    // selected.
    let Selection::Instances(selected) = session.selection() else {
        panic!("an instance is selected");
    };
    assert_eq!(selected.len(), 1);
    choose(window, "View", "Compare Files…");
    assert!(session.main_view_is_compare());

    // Then the file on disk is compared with the file as its pending edit
    // leaves it, and the edit is the one difference.
    // One file is named by its folder alone.
    assert_eq!(
        window.get_compare_header(),
        "rtplan-01.dcm (old) vs rtplan-01.dcm with pending edits"
    );
    assert_eq!(window.get_compare_count(), "1 difference");
    let shown = rows(window);
    assert_eq!(shown.len(), 1);
    let name = row(&shown, "Patient's Name");
    assert_eq!(name.status, CompareStatus::Changed);
    assert_eq!(
        (name.left.as_str(), name.right.as_str()),
        (PATIENT_NAME, "EDITED^NAME")
    );

    // Neither the edit nor the comparison wrote anything.
    find(window, "← Tags").mock_single_click(PointerEventButton::Left);
    assert!(!session.main_view_is_compare());
    assert_eq!(dir.snapshot(), before);
}
