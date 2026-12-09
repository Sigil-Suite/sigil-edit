// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of the tag info card: the `@e2e @smoke` scenario of
//! requirement 3.8 (#544), on the synthetic patient's tag-tree session
//! written to a temporary folder. A smoke test, so it runs in the
//! pull-request gate.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, TagRowKind, TagTableRow};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, tag_tree_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The tag-tree session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-card-{test}-{}", std::process::id()));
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

/// Scrolls the element labelled `list` by `dy` with the mouse wheel.
fn scroll(window: &AppWindow, list: &str, dy: f32) {
    let list = find(window, list);
    let (at, size) = (list.absolute_position(), list.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// Scrolls the list labelled `list` until `found` finds an element, as the
/// user would, and returns it.
fn reveal(
    window: &AppWindow,
    list: &str,
    what: &str,
    found: impl Fn() -> Option<ElementHandle>,
) -> ElementHandle {
    for _ in 0..200 {
        if let Some(element) = found() {
            return element;
        }
        scroll(window, list, -84.0);
    }
    panic!("no {what:?} after scrolling {list}");
}

/// Clicks the element labelled `label` in the list labelled `list`.
fn click(window: &AppWindow, list: &str, label: &str) {
    reveal(window, list, label, || {
        ElementHandle::find_by_accessible_label(window, label).next()
    })
    .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

/// @req-3.8 @e2e @smoke: Clicking a tag opens its info card in place.
#[test]
fn smoke_info_card_opens_gantry_angle_with_type_1c() {
    let dir = TempDir::new("gantry");
    let session = open(&dir);
    let window = session.window();

    // Given the RTPLAN instance is selected.
    click(window, "Patient tree", "rtplan-01.dcm, 1 of 1");

    // When the user clicks Gantry Angle inside a control point item.
    for caret in [
        "Expand (300A,00B0) Beam Sequence",
        "Expand Item 1 of (300A,00B0)",
        "Expand (300A,0111) Control Point Sequence",
        "Expand Item 1 of (300A,0111)",
    ] {
        click(window, "Tag table", caret);
    }
    click(window, "Tag table", "(300A,011E) Gantry Angle");

    // Then an info card opens directly under that row, indented to its
    // depth.
    let listed = rows(window);
    let at = listed
        .iter()
        .position(|r| r.tag == "(300A,011E)")
        .expect("the Gantry Angle row");
    assert_eq!(listed[at + 1].kind, TagRowKind::Card);
    assert_eq!(listed[at + 1].depth, listed[at].depth);
    let table = find(window, "Tag table");
    let card = reveal(window, "Tag table", "Tag info card", || {
        ElementHandle::find_by_accessible_label(window, "Tag info card")
            .next()
            .filter(|card| {
                card.absolute_position().y + card.size().height
                    <= table.absolute_position().y + table.size().height
            })
    });
    let row = find(window, "(300A,011E) Gantry Angle");
    let (row_at, row_size, card_at) = (
        row.absolute_position(),
        row.size(),
        card.absolute_position(),
    );
    // Under the row, in an 8 px band; indented 8 px plus 18 px per level,
    // where the row's caret would be.
    assert!(
        (card_at.y - (row_at.y + row_size.height) - 8.0).abs() < 0.5,
        "the card at {card_at:?} is under the row at {row_at:?}"
    );
    assert!(
        (card_at.x - (row_at.x + 8.0 + 18.0 * listed[at].depth as f32)).abs() < 0.5,
        "the card at {card_at:?} is indented to the row's depth"
    );

    // On the card, below the row.
    let shown = |label: &str| {
        ElementHandle::find_by_accessible_label(window, label)
            .any(|e| e.absolute_position().y >= card_at.y)
    };
    // And the card shows the path IOD › module › sequence [item] ›
    // attribute.
    let path =
        "RT Plan › RT Beams Module › Beam Sequence [1] › Control Point Sequence [1] › Gantry Angle";
    assert!(shown(path), "{path}");
    // And it shows name, tag, keyword, VR, VM, module and definition.
    for label in [
        "Gantry Angle",
        "(300A,011E) · GantryAngle",
        "VR: DS · Decimal String",
        "VM: 1",
        "Module: RT Beams",
    ] {
        assert!(shown(label), "{label}");
    }
    let card_data = window.get_tag_card();
    assert!(!card_data.definition.is_empty());
    // With the Standard's text (the `standard-text` feature), the
    // definition and the condition as the Standard words them; without it,
    // where the Standard defines the attribute, as a link to its page.
    let citation = "PS3.3 C.8.8.14, Table C.8-50";
    if sigiledit_standard::has_text() {
        assert!(shown(&card_data.definition), "the definition");
        assert_eq!(card_data.definition_url, "");
    } else {
        assert_eq!(card_data.definition, citation);
        assert!(
            card_data
                .definition_url
                .ends_with("part03.html#table_C.8-50")
        );
        assert!(shown(&format!("Definition: {citation}")), "the citation");
    }
    // And it shows Type 1C with the condition that applies at that
    // location.
    assert!(shown("Type 1C here"));
    assert!(!card_data.condition.is_empty() && !card_data.condition.starts_with("None."));
    if sigiledit_standard::has_text() {
        assert!(
            card_data.condition.starts_with("Required"),
            "{}",
            card_data.condition
        );
    } else {
        assert_eq!(card_data.condition, citation);
        assert_eq!(card_data.condition_url, card_data.definition_url);
    }
    assert!(shown(&format!("Condition: {}", card_data.condition)));
    // From the bundled standard, with its edition.
    assert!(shown(&format!(
        "Bundled standard: DICOM {}",
        sigiledit_standard::EDITION
    )));
}
