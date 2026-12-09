// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Smoke tests for the app shell (SE-03): the workspace window opens with its
//! three panels side by side, and Help › About SigilEdit shows the app icon.

use i_slint_backend_testing::ElementHandle;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize};

fn find(window: &sigiledit::ui::AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("the window has an element labelled {label:?}"))
}

#[test]
fn smoke_window_opens_with_three_panels() {
    i_slint_backend_testing::init_no_event_loop();
    let window = sigiledit::build_window(None).expect("the window opens");
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");

    let panels = ["Patient panel", "Tag panel", "Inspector"].map(|label| find(&window, label));

    for pair in panels.windows(2) {
        let (left, right) = (pair[0].absolute_position(), pair[1].absolute_position());
        assert!(left.x < right.x, "the panels run left to right");
        assert_eq!(left.y, right.y, "the panels share one row");
    }
    for panel in &panels {
        assert!(panel.size().width > 0.0 && panel.size().height > 0.0);
    }
}

#[test]
fn smoke_about_box_shows_the_app_icon() {
    i_slint_backend_testing::init_no_event_loop();
    let window = sigiledit::build_window(None).expect("the window opens");
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    assert!(
        ElementHandle::find_by_accessible_label(&window, "SigilEdit mark")
            .next()
            .is_none(),
        "no mark before About opens"
    );

    slint::platform::update_timers_and_animations();
    find(&window, "Help").mock_single_click(PointerEventButton::Left);
    ElementHandle::find_by_accessible_label(&window, "About SigilEdit")
        .find(|element| element.type_name().as_deref() == Some("Text"))
        .expect("Help › About SigilEdit")
        .mock_single_click(PointerEventButton::Left);

    let mark = find(&window, "SigilEdit mark");
    assert_eq!((mark.size().width, mark.size().height), (36.0, 36.0));
}
