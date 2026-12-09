// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of filtering the tag tree: the `@e2e` scenario of
//! requirement 3.3 (#539), on the synthetic patient's tag-tree session
//! written to a temporary folder. `#[ignore = "e2e"]`; run it with
//! `cargo test -p sigiledit --test e2e -- --include-ignored tag_filter::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, TagRowKind, TagTableRow, TagValueKind};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{DEFAULT_SEED, GANTRY_ANGLES, tag_tree_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The tag-tree session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-filter-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(tag_tree_session(DEFAULT_SEED), &dir).unwrap();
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

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// Selects the instance labelled `label` in the patient tree, scrolling
/// the tree to it as the user would.
fn select_instance(window: &AppWindow, label: &str) {
    let tree = find(window, "Patient tree");
    for _ in 0..50 {
        if let Some(row) = ElementHandle::find_by_accessible_label(window, label).next() {
            row.mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            return;
        }
        let (at, size) = (tree.absolute_position(), tree.size());
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
                delta_x: 0.0,
                delta_y: -84.0,
            });
        slint::platform::update_timers_and_animations();
    }
    panic!("no patient tree row {label:?}");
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

/// Clicks the *Search tags* field and types `text`, one key at a time.
fn type_in_search(window: &AppWindow, text: &str) {
    find(window, "Search tags").mock_single_click(PointerEventButton::Left);
    for c in text.chars() {
        press(window, c.to_string().into());
    }
}

/// Empties the *Search tags* field with Backspace.
fn clear_search(window: &AppWindow) {
    let field = find(window, "Search tags");
    field.mock_single_click(PointerEventButton::Left);
    let length = field.accessible_value().unwrap_or_default().chars().count();
    for _ in 0..length {
        press(window, Key::Backspace.into());
    }
    assert_eq!(field.accessible_value().as_deref(), Some(""));
}

fn rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

/// Whether `row` matches `text` by requirement 3.3, as the story's criteria
/// word it: the tag number with or without brackets, comma or spaces, in
/// any case and as a prefix; a case-insensitive part of the keyword or
/// name; or a case-insensitive part of the value the Value column shows,
/// summaries apart.
fn matches(row: &TagTableRow, text: &str) -> bool {
    if row.kind == TagRowKind::Item {
        return false;
    }
    let lower = text.trim().to_lowercase();
    let key: String = text
        .chars()
        .filter(|c| !"(), ".contains(*c))
        .collect::<String>()
        .to_uppercase();
    let hex: String = row.tag.chars().filter(char::is_ascii_hexdigit).collect();
    let by_tag = !key.is_empty()
        && key.len() <= 8
        && key.chars().all(|c| c.is_ascii_hexdigit())
        && hex.starts_with(&key);
    let by_name =
        row.keyword.to_lowercase().contains(&lower) || row.name.to_lowercase().contains(&lower);
    let by_value = row.kind == TagRowKind::Element
        && row.value_kind == TagValueKind::Plain
        && row.value.to_lowercase().contains(&lower);
    by_tag || by_name || by_value
}

/// The rows the tag tree lists for `text` are its matches and the
/// sequences and items above them, open, and nothing else.
fn assert_only_matches_and_parents(shown: &[TagTableRow], text: &str) {
    assert!(!shown.is_empty(), "{text:?} shows something");
    for (index, row) in shown.iter().enumerate() {
        if matches(row, text) {
            continue;
        }
        // Not a match: so a sequence or item, open, with a match beneath.
        assert!(
            row.kind != TagRowKind::Element,
            "{text:?}: {} {} is shown but does not match",
            row.tag,
            row.name
        );
        assert!(row.open, "{text:?}: {} {} is not open", row.tag, row.name);
        let beneath = shown[index + 1..]
            .iter()
            .take_while(|below| below.depth > row.depth)
            .any(|below| matches(below, text));
        assert!(
            beneath,
            "{text:?}: {} {} has no match beneath it",
            row.tag, row.name
        );
    }
    // And every match's parents are above it.
    for (index, row) in shown.iter().enumerate().filter(|(_, r)| r.depth > 0) {
        let parent = shown[..index].iter().rev().find(|r| r.depth < row.depth);
        assert_eq!(
            parent.map(|p| p.depth),
            Some(row.depth - 1),
            "{text:?}: {} {} has its parent above it",
            row.tag,
            row.name
        );
    }
}

/// @req-3.3 @e2e: The tag tree filters by tag number, keyword or value.
#[test]
#[ignore = "e2e"]
fn tag_tree_filters_by_tag_number_keyword_or_value() {
    let dir = TempDir::new("filter");
    let session = open(&dir);
    let window = session.window();

    // Given the RTPLAN instance is selected.
    select_instance(window, "rtplan-01.dcm, 1 of 1");
    let unfiltered = rows(window);

    for (text, angles) in [
        ("300A,011E", &GANTRY_ANGLES[..]),
        ("GantryAngle", &GANTRY_ANGLES[..]),
        ("180", &GANTRY_ANGLES[1..]),
    ] {
        // When the user types the text in the filter.
        type_in_search(window, text);
        assert_eq!(
            find(window, "Search tags").accessible_value().as_deref(),
            Some(text)
        );

        // Then only matching elements and their parent sequences are shown.
        let shown = rows(window);
        assert_only_matches_and_parents(&shown, text);
        let gantry: Vec<_> = shown
            .iter()
            .filter(|r| r.tag == "(300A,011E)")
            .map(|r| r.value.as_str())
            .collect();
        assert_eq!(gantry, angles, "{text:?}");
        for row in shown.iter().filter(|r| r.depth > 0) {
            assert!(
                row.depth <= 4,
                "{text:?}: nothing deeper than the control points"
            );
        }
        if text != "180" {
            // Only Gantry Angle matches these: everything else shown is a
            // Beam or Control Point Sequence, or one of their items.
            for row in &shown {
                assert!(
                    row.tag == "(300A,011E)"
                        || row.tag == "(300A,00B0)"
                        || row.tag == "(300A,0111)"
                        || row.kind == TagRowKind::Item,
                    "{text:?}: {} {}",
                    row.tag,
                    row.name
                );
            }
        }
        // The Gantry Angle row is drawn on screen.
        assert!(
            ElementHandle::find_by_accessible_label(window, "(300A,011E) Gantry Angle")
                .next()
                .is_some(),
            "{text:?}"
        );

        // Clearing the field shows the whole tree again.
        clear_search(window);
        assert_eq!(rows(window), unfiltered, "{text:?}");
    }
}
