// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests for requirement 1.13, window layout: the `@e2e`
//! scenarios of requirement #522. They run without a file open; SE-19 adds
//! the "Given the workspace has a file open" step once files can be opened.

use std::fs;
use std::path::PathBuf;

use i_slint_backend_testing::ElementHandle;
use sigiledit::layout::{MIN_TAG_PANEL_WIDTH, RAIL_WIDTH};
use sigiledit::settings::SettingsStore;
use sigiledit::ui::AppWindow;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalPosition, LogicalSize};

fn open_window(store: Option<SettingsStore>, width: f32, height: f32) -> AppWindow {
    let window = sigiledit::build_window(store).expect("the window opens");
    window.window().set_size(LogicalSize::new(width, height));
    window.show().expect("the window shows");
    window
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("the window has an element labelled {label:?}"))
}

/// The left edge and width of each panel, left to right.
fn panel_spans(window: &AppWindow) -> [(f32, f32, f32); 3] {
    ["Patient panel", "Tag panel", "Inspector"].map(|label| {
        let panel = find(window, label);
        let position = panel.absolute_position();
        (position.x, position.y, panel.size().width)
    })
}

#[test]
#[ignore = "e2e"]
fn panels_never_wrap_at_the_minimum_window_size() {
    i_slint_backend_testing::init_no_event_loop();
    let window = open_window(None, 1440.0, 900.0);

    // When the window is resized to 1024 by 700.
    window.window().set_size(LogicalSize::new(1024.0, 700.0));

    // Then the three panels stay side by side, none below another.
    let [patient, tag, inspector] = panel_spans(&window);
    assert_eq!(patient.1, tag.1);
    assert_eq!(tag.1, inspector.1);
    assert!(patient.0 + patient.2 <= tag.0);
    assert!(tag.0 + tag.2 <= inspector.0);
    assert_eq!(inspector.0 + inspector.2, 1024.0);
    assert!(tag.2 >= MIN_TAG_PANEL_WIDTH);

    // And the panels reach down to the status bar on the window's bottom edge.
    let status = find(&window, "Status bar");
    let status_top = status.absolute_position().y;
    assert_eq!(status_top + status.size().height, 700.0);
    for label in ["Patient panel", "Tag panel", "Inspector"] {
        let panel = find(&window, label);
        let bottom = panel.absolute_position().y + panel.size().height;
        assert_eq!(bottom, status_top, "{label}");
    }
    // "And the window cannot be made smaller": the window declares a
    // 1024 × 700 minimum, which the windowing system enforces. The testing
    // backend does not, so that step is checked by hand on macOS and Windows.
}

#[test]
#[ignore = "e2e"]
fn side_panels_collapse_resize_and_are_remembered() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = TempDir::new();
    let store = SettingsStore::new(dir.0.join("SigilEdit").join("settings.json"));
    let window = open_window(Some(store.clone()), 1440.0, 900.0);
    let [_, tag_before, inspector_before] = panel_spans(&window);

    // When the user collapses the patient tree…
    find(&window, "Collapse patient panel").invoke_accessible_default_action();
    // …and drags the pending-changes panel 60 px wider.
    let splitter = find(&window, "Resize inspector");
    let start = splitter.absolute_position();
    let size = splitter.size();
    let target = LogicalPosition::new(
        start.x + size.width / 2.0 - 60.0,
        start.y + size.height / 2.0,
    );
    splitter.mock_drag(target, PointerEventButton::Left);

    // Then the tag tree fills the freed space.
    let [patient, tag, inspector] = panel_spans(&window);
    assert_eq!(patient.2, RAIL_WIDTH);
    assert_eq!(inspector.2, inspector_before.2 + 60.0);
    assert_eq!(tag.2, tag_before.2 + (268.0 - RAIL_WIDTH) - 60.0);
    assert!(store.path().exists(), "the sizes were saved");
    drop(window);

    // And the panel sizes are remembered after a restart.
    let restarted = open_window(Some(store), 1440.0, 900.0);
    assert!(restarted.get_patient_collapsed());
    assert_eq!(restarted.get_inspector_width(), inspector_before.2 + 60.0);
    let [patient, tag_after, inspector] = panel_spans(&restarted);
    assert_eq!(patient.2, RAIL_WIDTH);
    assert_eq!(inspector.2, inspector_before.2 + 60.0);
    assert_eq!(tag_after.2, tag.2);
    assert!(
        ElementHandle::find_by_accessible_label(&restarted, "Expand patient panel")
            .next()
            .is_some()
    );
}

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "sigiledit-e2e-window-layout-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the test folder is created");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
