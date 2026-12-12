// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of the 2D views' toolbar, keys and shortcut card
//! (SE-69b), driven through the window, headless, with key presses and
//! clicks as the user gives them, on the small synthetic session written to
//! a temporary folder, its planning CT shown in the Graphics tab.
//!
//! - The shortcut card opens from `?`, from H and from a toolbar's ?
//!   button, on the tab of the input just used; `?` again and ← → cycle
//!   its tabs; it closes with Esc, its × and a click outside. It is a
//!   labelled group with named tabs, and its rows are the input layer's
//!   action list's.
//! - The toolbar's buttons are named; the keys zoom, fit, choose presets,
//!   turn the W/L tool on, change the active view and cancel a drag.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use sigiledit_model::graphics::shortcuts::{Tab, rows};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{DEFAULT_SEED, SessionSpec, session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The small synthetic session in a folder of its own, removed when
/// dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-view-controls-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open and its
/// planning CT shown in the Graphics tab.
fn open_ct(dir: &TempDir) -> Session {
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
    let window = session.window();
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    assert!(window.get_graphics_native_shown());
    session
}

fn all(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(window, label).collect()
}

/// The one element labelled `label` with `role`.
fn find(window: &AppWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    all(window, label)
        .into_iter()
        .find(|element| element.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("an element labelled {label:?}, {role:?}"))
}

fn exists(window: &AppWindow, label: &str) -> bool {
    !all(window, label).is_empty()
}

fn centre(element: &ElementHandle) -> LogicalPosition {
    let (at, size) = (element.absolute_position(), element.size());
    LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
}

/// The toolbar button labelled `label` in the view labelled `view`.
fn button(window: &AppWindow, view: &str, label: &str) -> ElementHandle {
    let view = find(window, view, AccessibleRole::Image);
    let (v_at, v_size) = (view.absolute_position(), view.size());
    all(window, label)
        .into_iter()
        .filter(|b| b.accessible_role() == Some(AccessibleRole::Button))
        .find(|b| {
            let at = b.absolute_position();
            at.x >= v_at.x
                && at.x < v_at.x + v_size.width
                && at.y >= v_at.y
                && at.y < v_at.y + v_size.height
        })
        .unwrap_or_else(|| panic!("{label} in the view"))
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Presses and releases `text`, one key, in the element with focus.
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

/// Presses `text` with Shift held.
fn press_shifted(window: &AppWindow, text: impl Into<SharedString>) {
    let shift = SharedString::from(Key::Shift);
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press(window, text);
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
}

fn pointer(window: &AppWindow, event: WindowEvent) {
    window.window().dispatch_event(event);
    slint::platform::update_timers_and_animations();
}

fn move_to(window: &AppWindow, position: LogicalPosition) {
    pointer(window, WindowEvent::PointerMoved { position });
}

/// Clicks the middle of the Axial view, which gives it focus.
fn focus_axial(window: &AppWindow) {
    click(&find(window, "Axial view", AccessibleRole::Image));
}

/// Whether the card is shown, on the tab named `tab`.
fn card_on(window: &AppWindow, tab: &str) -> bool {
    let Some(card) = all(window, "Keyboard and mouse shortcuts")
        .into_iter()
        .next()
    else {
        return false;
    };
    assert_eq!(card.accessible_role(), Some(AccessibleRole::Groupbox));
    let selected: Vec<String> = ["Mouse", "Keys", "Touch"]
        .into_iter()
        .filter(|name| {
            find(window, name, AccessibleRole::Tab).accessible_item_selected() == Some(true)
        })
        .map(str::to_owned)
        .collect();
    selected == [tab]
}

/// The rows the card shows, as their labels, in order.
fn shown_rows(window: &AppWindow) -> Vec<String> {
    let card = all(window, "Keyboard and mouse shortcuts")
        .into_iter()
        .next()
        .expect("the card is open");
    card.query_descendants()
        .match_accessible_role(AccessibleRole::Text)
        .find_all()
        .into_iter()
        .filter_map(|row| row.accessible_label().map(|label| label.to_string()))
        .collect()
}

/// The rows of `tab`, as the card labels them.
fn expected_rows(tab: Tab) -> Vec<String> {
    rows(tab)
        .into_iter()
        .map(|row| format!("{}: {}", row.name, row.text))
        .collect()
}

/// Checks the card's rows are `tab`'s: its model holds them all, and the
/// rows in view (the card scrolls) are the first of them, in order.
fn assert_rows(window: &AppWindow, tab: Tab) {
    let expected = expected_rows(tab);
    let model: Vec<String> = window
        .get_graphics_shortcuts_rows()
        .iter()
        .map(|row| format!("{}: {}", row.name, row.text))
        .collect();
    assert_eq!(model, expected, "{tab:?}");
    let shown = shown_rows(window);
    assert!(shown.len() >= 5, "{tab:?}: {shown:?}");
    assert_eq!(shown[..], expected[..shown.len()], "{tab:?}");
}

// SE-69b: the shortcut card opens from the key and from the button, cycles
// its tabs, and closes each way.
#[test]
fn the_shortcut_card_opens_by_key_and_button_cycles_and_closes_each_way() {
    let dir = TempDir::new("card");
    let session = open_ct(&dir);
    let window = session.window();
    focus_axial(window);
    assert!(!exists(window, "Keyboard and mouse shortcuts"));

    // ?: open, on Keys, the input just used.
    press(window, "?");
    assert!(card_on(window, "Keys"));
    assert_rows(window, Tab::Keys);
    find(window, "Close shortcuts", AccessibleRole::Button);
    find(window, "Shortcut input", AccessibleRole::TabList);
    // ? again and ← → cycle.
    press(window, "?");
    assert!(card_on(window, "Touch"));
    assert_rows(window, Tab::Touch);
    press(window, Key::RightArrow);
    assert!(card_on(window, "Mouse"));
    press(window, Key::LeftArrow);
    assert!(card_on(window, "Touch"));
    // Esc closes it.
    press(window, Key::Escape);
    assert!(!exists(window, "Keyboard and mouse shortcuts"));

    // H opens it, on the tab it last showed; its × closes it.
    press(window, "h");
    assert!(card_on(window, "Touch"));
    click(&find(window, "Close shortcuts", AccessibleRole::Button));
    assert!(!exists(window, "Keyboard and mouse shortcuts"));

    // The toolbar's ? button, clicked: on Mouse.
    click(&button(window, "Axial view", "Shortcuts"));
    assert!(card_on(window, "Mouse"));
    assert_rows(window, Tab::Mouse);
    // A tab clicked shows it.
    click(&find(window, "Keys", AccessibleRole::Tab));
    assert!(card_on(window, "Keys"));
    // A click outside closes it.
    focus_axial(window);
    assert!(!exists(window, "Keyboard and mouse shortcuts"));
    // So does a click in the 3D view, above the card: a press there is a
    // click outside it (SE-76).
    press(window, "?");
    assert!(card_on(window, "Keys"));
    let three_d = find(window, "3D view", AccessibleRole::Image);
    let at = three_d.absolute_position();
    let position = LogicalPosition::new(at.x + 10.0, at.y + 10.0);
    for event in [
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        },
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        },
    ] {
        pointer(window, event);
    }
    assert!(!exists(window, "Keyboard and mouse shortcuts"));
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// SE-69b: the toolbar's buttons are named, and the keys do what the
// Feature's table says.
#[test]
fn the_toolbar_is_named_and_the_keys_zoom_fit_choose_presets_and_views() {
    let dir = TempDir::new("keys");
    let session = open_ct(&dir);
    let window = session.window();
    for label in [
        "Window/level tool",
        "Zoom in",
        "Zoom out",
        "Fit",
        "More",
        "Shortcuts",
    ] {
        let shown = button(window, "Axial view", label);
        assert_eq!(
            (shown.size().width, shown.size().height),
            (28.0, 28.0),
            "{label}"
        );
    }
    assert_eq!(
        button(window, "Axial view", "Window/level tool").accessible_checkable(),
        Some(true)
    );

    // The status bar says where the cursor is: the image point under a
    // fixed screen point tells zoom and fit apart.
    let axial = find(window, "Axial view", AccessibleRole::Image);
    let at = axial.absolute_position();
    let probe = LogicalPosition::new(at.x + 60.0, at.y + 70.0);
    let outside = LogicalPosition::new(at.x - 100.0, at.y + 70.0);
    let read = |window: &AppWindow| {
        move_to(window, probe);
        let text = window.get_graphics_cursor_text().to_string();
        move_to(window, outside);
        text
    };
    focus_axial(window);
    let fitted = read(window);
    assert!(fitted.starts_with("Cursor ("), "{fitted}");
    // Z, with the cursor outside the view, zooms about its centre.
    press(window, "z");
    let zoomed = read(window);
    assert_ne!(zoomed, fitted);
    press(window, "x");
    assert_eq!(read(window), fitted, "X zooms back out");
    press(window, "z");
    press(window, "f");
    assert_eq!(read(window), fitted, "F fits");
    // Shift + → pans.
    press_shifted(window, Key::RightArrow);
    assert_ne!(read(window), fitted);
    click(&button(window, "Axial view", "Fit"));
    assert_eq!(read(window), fitted, "the toolbar's Fit");
    click(&button(window, "Axial view", "Zoom in"));
    assert_ne!(read(window), fitted, "the toolbar's +");
    click(&button(window, "Axial view", "Zoom out"));
    assert_eq!(read(window), fitted, "the toolbar's −");

    // 1–5 choose the presets, 0 the file's window (this CT has none).
    focus_axial(window);
    for (key, text) in [
        ("3", "W 2000 L 400"),
        ("2", "W 1500 L \u{2212}600"),
        ("4", "W 80 L 40"),
        ("5", "W 350 L 50"),
        ("0", "W 350 L 50"),
        ("1", "W 400 L 40"),
    ] {
        press(window, key);
        assert_eq!(window.get_graphics_window_text(), text, "{key}");
    }

    // W, then a plain drag: window/level, with no modifier; Esc cancels it.
    press(window, "w");
    assert!(window.get_graphics_wl_tool());
    assert_eq!(
        button(window, "Axial view", "Window/level tool").accessible_checked(),
        Some(true)
    );
    let start = centre(&axial);
    let end = LogicalPosition::new(start.x + 100.0, start.y);
    move_to(window, start);
    pointer(
        window,
        WindowEvent::PointerPressed {
            position: start,
            button: PointerEventButton::Left,
        },
    );
    move_to(window, end);
    assert_eq!(window.get_graphics_window_text(), "W 600 L 40");
    press(window, Key::Escape);
    assert_eq!(window.get_graphics_window_text(), "W 400 L 40", "cancelled");
    pointer(
        window,
        WindowEvent::PointerReleased {
            position: end,
            button: PointerEventButton::Left,
        },
    );
    press(window, "w");
    assert!(!window.get_graphics_wl_tool());

    // The context menu, from ⋯: with the pointer on no image, Copy values
    // has nothing to copy; Window/level presets › lists the presets.
    click(&button(window, "Axial view", "More"));
    let copy = find(window, "Copy values", AccessibleRole::Checkbox);
    assert_eq!(copy.accessible_enabled(), Some(false));
    assert!(
        !exists(window, "Move crosshair here"),
        "comes with the crosshair"
    );
    click(&find(
        window,
        "Window/level presets \u{203A}",
        AccessibleRole::Checkbox,
    ));
    click(&find(window, "Lung", AccessibleRole::Checkbox));
    assert_eq!(window.get_graphics_window_text(), "W 1500 L \u{2212}600");
    // From a right-click on the image: Copy values copies what the status
    // bar reads there; Fit fits.
    press(window, "z");
    let right = |event: fn(LogicalPosition, PointerEventButton) -> WindowEvent| {
        pointer(window, event(probe, PointerEventButton::Right));
    };
    move_to(window, probe);
    right(|position, button| WindowEvent::PointerPressed { position, button });
    right(|position, button| WindowEvent::PointerReleased { position, button });
    slint::platform::update_timers_and_animations();
    let copy = find(window, "Copy values", AccessibleRole::Checkbox);
    assert_eq!(copy.accessible_enabled(), Some(true));
    click(&find(window, "Fit", AccessibleRole::Checkbox));
    assert_eq!(read(window), fitted, "the menu's Fit");

    // Tab, Q and E change the active view, whose toolbar shows, and move
    // keyboard focus to it: Z after Tab goes to Coronal, not to Axial.
    assert_eq!(window.get_graphics_active_view(), 0);
    move_to(window, outside);
    press(window, Key::Tab);
    assert_eq!(window.get_graphics_active_view(), 1);
    button(window, "Coronal view", "Zoom in");
    press(window, "z");
    assert_eq!(read(window), fitted, "Z after Tab leaves Axial alone");
    press(window, "q");
    assert_eq!(window.get_graphics_active_view(), 0);
    press(window, "z");
    assert_ne!(read(window), fitted, "Z after Q zooms Axial");
    press(window, "f");
    press(window, Key::Tab);
    assert_eq!(window.get_graphics_active_view(), 1);
    press(window, "e");
    assert_eq!(window.get_graphics_active_view(), 2);
    press(window, "q");
    press(window, "q");
    assert_eq!(window.get_graphics_active_view(), 0);
    // Shift + Tab from Axial is left to focus navigation: it leaves the
    // views, and the active view stays.
    press_shifted(window, Key::Tab);
    assert_eq!(window.get_graphics_active_view(), 0);
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// The owner's decision on PR 411's review: a view that takes keyboard
// focus becomes the active view, however focus came to it, so the view a
// key acts on and the view Tab steps from are one. Here Shift + Tab comes
// back into the views at Sagittal while the toolbar had made Axial active.
#[test]
fn a_view_that_takes_keyboard_focus_becomes_the_active_view() {
    let dir = TempDir::new("focus");
    let session = open_ct(&dir);
    let window = session.window();
    focus_axial(window);
    assert_eq!(window.get_graphics_active_view(), 0);
    press(window, Key::Tab);
    press(window, Key::Tab);
    assert_eq!(window.get_graphics_active_view(), 2);
    // Tab from Sagittal leaves the views; Axial's Fit makes Axial active
    // with focus left where it is.
    press(window, Key::Tab);
    window.invoke_graphics_view_fit(0);
    assert_eq!(window.get_graphics_active_view(), 0);

    press_shifted(window, Key::Tab);
    assert_eq!(
        window.get_graphics_active_view(),
        2,
        "Sagittal took focus: it is the active view"
    );
    button(window, "Sagittal view", "Zoom in");
    // So Tab from it leaves the views again, as from the last view.
    press(window, Key::Tab);
    assert_eq!(window.get_graphics_active_view(), 2);
    assert!(session.workspace().pending().is_empty());
}
