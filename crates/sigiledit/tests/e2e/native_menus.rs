// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test for requirement 1.11, native menus: the `@e2e` scenario
//! of requirement #520, on the platform the test runs on.
//!
//! The testing backend draws the menu bar in the window, as on Windows. That
//! the menus are in the system menu bar on macOS, where Slint hands them to
//! AppKit, is checked by hand.

use i_slint_backend_testing::ElementHandle;
use sigiledit::ui::AppWindow;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize};
use std::ops::ControlFlow;

const MENUS: [&str; 7] = ["File", "Edit", "View", "Plan", "Tools", "Window", "Help"];

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("the window has an element labelled {label:?}"))
}

/// The texts of each row of the open dropdown menu: its title and its
/// shortcut, or nothing for a separator.
fn dropdown_rows(window: &AppWindow) -> Vec<Vec<String>> {
    ElementHandle::find_by_element_type_name(window, "MenuItemBase")
        .map(|row| {
            let mut texts = Vec::new();
            row.visit_descendants(|element| {
                if element.type_name().as_deref() == Some("Text") {
                    texts.push(element.accessible_label().unwrap_or_default().to_string());
                }
                ControlFlow::<()>::Continue(())
            });
            texts
        })
        .collect()
}

#[test]
#[ignore = "e2e"]
fn commands_live_in_native_dropdown_menus() {
    // Given SigilEdit is running.
    i_slint_backend_testing::init_no_event_loop();
    let window = sigiledit::build_window(None).expect("the window opens");
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");

    // Then the seven menus appear in one menu bar, in order.
    let titles = MENUS.map(|title| find(&window, title).absolute_position());
    for pair in titles.windows(2) {
        assert_eq!(pair[0].y, pair[1].y, "the menus share one bar");
        assert!(pair[0].x < pair[1].x, "the menus run left to right");
    }
    let workspace = find(&window, "Patient panel").absolute_position();
    assert!(
        titles[0].y < workspace.y,
        "the menu bar is above the workspace"
    );

    // And each opens as a dropdown list of commands.
    let mut shortcuts = Vec::new();
    for title in MENUS {
        find(&window, title).mock_single_click(PointerEventButton::Left);
        let rows = dropdown_rows(&window);
        let commands: Vec<_> = rows.iter().filter(|texts| !texts.is_empty()).collect();
        assert!(!commands.is_empty(), "the {title} menu lists commands");
        shortcuts.extend(
            commands
                .iter()
                .filter_map(|texts| texts.last().filter(|text| !text.is_empty()).cloned()),
        );
        // Clicking the title again closes the menu.
        find(&window, title).mock_single_click(PointerEventButton::Left);
        assert!(dropdown_rows(&window).is_empty(), "the {title} menu closes");
    }

    // And shortcuts use the Cmd key on macOS and the Ctrl key elsewhere.
    assert!(shortcuts.contains(&"Ctrl+O".to_owned()) || cfg!(target_os = "macos"));
    assert!(shortcuts.contains(&"⌘O".to_owned()) || !cfg!(target_os = "macos"));
    let other = if cfg!(target_os = "macos") {
        "Ctrl+"
    } else {
        "⌘"
    };
    assert!(
        shortcuts.iter().all(|shortcut| !shortcut.contains(other)),
        "no shortcut uses {other}: {shortcuts:?}"
    );
}
