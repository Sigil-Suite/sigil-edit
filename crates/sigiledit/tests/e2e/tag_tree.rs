// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the tag tree: the `@e2e` scenarios of requirements
//! 3.1 (#537), 3.2 (#538) and 3.5 (#541), on the synthetic patient's
//! tag-tree session written to a temporary folder.
//!
//! `smoke_tag_tree_lists_every_element` is also the smoke test for 3.1 and
//! runs in the pull-request gate. The others are `#[ignore = "e2e"]`; run
//! them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored tag_tree::`.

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
use sigiledit::ui::{AppWindow, TagRowKind, TagTableRow, TagValueKind};
use sigiledit_dicom::{DataSet, DicomFile, LoadMode, Value};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{ACME_FILE, DEFAULT_SEED, tag_tree_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The tag-tree session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-tags-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(tag_tree_session(DEFAULT_SEED), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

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

fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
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
        scroll_over(window, &tree, -84.0);
    }
    panic!("no patient tree row {label:?}");
}

fn scroll_over(window: &AppWindow, element: &ElementHandle, dy: f32) {
    let (at, size) = (element.absolute_position(), element.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// Scrolls the tag table until an element labelled `label` is built.
fn reveal(window: &AppWindow, label: &str) -> ElementHandle {
    let table = find(window, "Tag table");
    for _ in 0..200 {
        if let Some(element) = ElementHandle::find_by_accessible_label(window, label).next() {
            return element;
        }
        scroll_over(window, &table, -84.0);
    }
    panic!("no element labelled {label:?} in the tag table");
}

/// Opens `menu` in the menu bar and clicks its item `item`.
fn choose(window: &AppWindow, menu: &str, item: &str) {
    slint::platform::update_timers_and_animations();
    find(window, menu).mock_single_click(PointerEventButton::Left);
    let mut title = None;
    for row in ElementHandle::find_by_element_type_name(window, "MenuItemBase") {
        row.visit_descendants(|element| {
            if element.type_name().as_deref() == Some("Text")
                && element.accessible_label().as_deref() == Some(item)
            {
                title = Some(element);
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        if title.is_some() {
            break;
        }
    }
    title
        .unwrap_or_else(|| panic!("{menu} › {item}"))
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

fn parse(dir: &TempDir, name: &str) -> DicomFile {
    let bytes = std::fs::read(dir.path(name)).unwrap();
    sigiledit_dicom::parse_bytes(&bytes, LoadMode::HeaderFirst).unwrap()
}

fn tag_text(tag: u32) -> String {
    format!("({:04X},{:04X})", tag >> 16, tag & 0xFFFF)
}

/// How many rows every element, sequence and item of `data_set` takes when
/// all are open.
fn all_rows(data_set: &DataSet) -> usize {
    data_set
        .elements
        .iter()
        .map(|element| {
            1 + match &element.value {
                Value::Sequence(sequence) => sequence
                    .items
                    .iter()
                    .map(|item| 1 + all_rows(&item.data_set))
                    .sum(),
                _ => 0,
            }
        })
        .sum()
}

/// @req-3.1 @e2e @smoke: The tag tree shows every element with its columns.
#[test]
fn smoke_tag_tree_lists_every_element() {
    let dir = TempDir::new("smoke");
    let session = open(&dir);
    let window = session.window();

    // When the user selects the RTPLAN instance.
    select_instance(window, "rtplan-01.dcm, 1 of 1");

    // Then the tag tree lists every element of the file in order, File Meta
    // Information first.
    let file = parse(&dir, "rt/rtplan-01.dcm");
    let expected: Vec<String> = file
        .meta
        .elements
        .iter()
        .chain(&file.body.elements)
        .map(|element| tag_text(element.tag))
        .collect();
    let shown = rows(window);
    let top: Vec<String> = shown
        .iter()
        .filter(|row| row.depth == 0)
        .map(|row| row.tag.to_string())
        .collect();
    assert_eq!(top, expected);
    assert!(
        shown.iter().all(|row| row.depth == 0),
        "sequences start closed"
    );

    // And each row shows tag, name, VR, VM, length and value.
    for row in &shown {
        for (column, text) in [
            ("name", &row.name),
            ("VR", &row.vr),
            ("VM", &row.vm),
            ("length", &row.length),
            ("value", &row.value),
        ] {
            assert!(!text.is_empty(), "{} has no {column}", row.tag);
        }
    }
    let label = shown.iter().find(|row| row.tag == "(300A,0002)").unwrap();
    assert_eq!(
        (
            label.name.as_str(),
            label.vr.as_str(),
            label.vm.as_str(),
            label.length.as_str(),
            label.value.as_str()
        ),
        ("RT Plan Label", "SH", "1", "6", "PLAN01")
    );
    let referring = shown.iter().find(|row| row.tag == "(0008,0090)").unwrap();
    assert_eq!(
        (
            referring.value.as_str(),
            referring.value_kind,
            referring.length.as_str()
        ),
        ("(empty)", TagValueKind::Empty, "0")
    );
    // The header row and the first rows are drawn.
    for label in [
        "Tag · Name",
        "VR",
        "VM",
        "Length",
        "Value",
        "(0002,0000) File Meta Information Group Length",
    ] {
        assert!(exists(window, label), "{label}");
    }

    // And sequences show their items nested beneath them.
    let sequence = "(300C,0060) Referenced Structure Set Sequence";
    reveal(window, &format!("Expand {sequence}")).mock_single_click(PointerEventButton::Left);
    reveal(window, "Expand Item 1 of (300C,0060)").mock_single_click(PointerEventButton::Left);
    let nested = rows(window);
    let at = nested
        .iter()
        .position(|row| row.tag == "(300C,0060)")
        .unwrap();
    let beneath: Vec<(i32, TagRowKind, String)> = nested[at + 1..at + 4]
        .iter()
        .map(|row| (row.depth, row.kind, row.name.to_string()))
        .collect();
    assert_eq!(
        beneath,
        [
            (1, TagRowKind::Item, "Item 1".to_owned()),
            (
                2,
                TagRowKind::Element,
                "Referenced SOP Class UID".to_owned()
            ),
            (
                2,
                TagRowKind::Element,
                "Referenced SOP Instance UID".to_owned()
            ),
        ]
    );
    assert_eq!(nested[at].value, "1 item");

    // The Names / Keywords switch, in the overflow menu at this width.
    find(window, "More view options").mock_single_click(PointerEventButton::Left);
    find(window, "Show keywords").mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert!(exists(window, "Tag · Keyword"));
    assert!(!exists(window, "Tag · Name"));
    assert!(exists(window, "(300C,0060) ReferencedStructureSetSequence"));
}

/// @req-3.2 @e2e: Expand all and collapse all.
#[test]
#[ignore = "e2e"]
fn expand_all_and_collapse_all() {
    let dir = TempDir::new("expand");
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "rtstruct-01.dcm, 1 of 1");
    let file = parse(&dir, "rt/rtstruct-01.dcm");

    // When the user chooses Expand All, then every sequence and item is open.
    choose(window, "View", "Expand All Sequences");
    let all = rows(window);
    assert_eq!(all.len(), all_rows(&file.meta) + all_rows(&file.body));
    assert!(all.iter().any(|row| row.depth >= 4), "nested four deep");
    for row in all.iter().filter(|row| row.has_caret) {
        assert!(row.open, "{} {} is open", row.tag, row.name);
    }

    // When the user chooses Collapse All, then only top-level elements are
    // visible.
    choose(window, "View", "Collapse All Sequences");
    let top = rows(window);
    assert_eq!(
        top.len(),
        file.meta.elements.len() + file.body.elements.len()
    );
    assert!(top.iter().all(|row| row.depth == 0 && !row.open));
}

/// @req-3.5 @e2e: Large values are summarized.
#[test]
#[ignore = "e2e"]
fn large_values_are_summarized() {
    let dir = TempDir::new("large");
    let session = open(&dir);
    let window = session.window();
    // Cut the file on disk after it was opened: showing its tags must not
    // read the pixel data, or anything else, from disk.
    let path = dir.path(ACME_FILE);
    let length = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(length / 2)
        .unwrap();

    // When the user selects a CT instance.
    select_instance(window, "ct-001.dcm, 1 of 3");

    // Then the Pixel Data row shows a summary, its length and frame count,
    // and its bytes are not shown inline.
    let shown = rows(window);
    let pixels = shown.iter().find(|row| row.tag == "(7FE0,0010)").unwrap();
    assert_eq!(pixels.value, "512 bytes · 1 frame");
    assert_eq!(pixels.value_kind, TagValueKind::Summary);
    assert_eq!(pixels.length, "512");
    let drawn = reveal(window, "(7FE0,0010) Pixel Data");
    assert_eq!(
        drawn.accessible_value().as_deref(),
        Some("512 bytes · 1 frame")
    );
    assert_eq!(drawn.accessible_role(), Some(AccessibleRole::ListItem));
    // Other binary values over 64 bytes show their VR and byte count.
    let icc = shown.iter().find(|row| row.tag == "(0028,2000)").unwrap();
    assert_eq!(
        (icc.value.as_str(), icc.value_kind),
        ("OB · 200 bytes", TagValueKind::Summary)
    );
    // And neither shows bytes.
    for row in [pixels, icc] {
        assert!(!row.value.contains('\\'), "{}: {}", row.tag, row.value);
    }
}
