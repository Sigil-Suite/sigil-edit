// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests for requirement 1.12, themes: the `@e2e` scenarios of
//! requirement #521. The operating system's switch between light and dark is
//! played through Slint's platform colour scheme, which is what the
//! windowing backend sets; a real OS switch is checked by hand on macOS and
//! Windows. There are no image viewports yet, so "image viewports stay dark"
//! is checked on the viewport background token they will use.

use std::fs;
use std::path::PathBuf;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::ColorScheme;
use sigiledit::settings::SettingsStore;
use sigiledit::ui::{AppWindow, Tokens};
use slint::platform::PointerEventButton;
use slint::{Color, ComponentHandle, LogicalSize};

/// The dark `--bg` of the design page's Colour tokens table.
const DARK_BG: Color = Color::from_rgb_u8(0x16, 0x16, 0x17);

fn open_window(store: Option<SettingsStore>) -> AppWindow {
    let window = sigiledit::build_window(store).expect("the window opens");
    window.window().set_size(LogicalSize::new(1440.0, 900.0));
    window.show().expect("the window shows");
    window
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("the window has an element labelled {label:?}"))
}

/// Opens `menu` and clicks its item titled `item`.
fn choose(window: &AppWindow, menu: &str, item: &str) {
    slint::platform::update_timers_and_animations();
    find(window, menu).mock_single_click(PointerEventButton::Left);
    ElementHandle::find_by_accessible_label(window, item)
        .find(|element| element.type_name().as_deref() == Some("Text"))
        .unwrap_or_else(|| panic!("{menu} › {item}"))
        .mock_single_click(PointerEventButton::Left);
}

/// Sets the operating system's theme as the windowing backend does, and lets
/// the app react to it.
fn set_system_scheme(window: &AppWindow, scheme: ColorScheme) {
    i_slint_core::window::WindowInner::from_pub(window.window())
        .context()
        .set_color_scheme(scheme);
    // One pass for the scheme reader, one for the window.
    slint::platform::update_timers_and_animations();
    slint::platform::update_timers_and_animations();
}

#[test]
#[ignore = "e2e"]
fn the_theme_can_be_dark_light_or_match_the_system() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = TempDir::new();
    let store = SettingsStore::new(dir.0.join("SigilEdit").join("settings.json"));

    // Given SigilEdit is running in the dark theme.
    let window = open_window(Some(store.clone()));
    choose(&window, "View", "Dark Theme");
    let tokens = window.global::<Tokens>();
    assert!(tokens.get_dark());
    assert_eq!(tokens.get_bg(), DARK_BG);
    assert_eq!(find(&window, "Dark theme").accessible_checked(), Some(true));

    // When the user chooses the light theme.
    choose(&window, "View", "Light Theme");

    // Then every panel switches to the light Sigil palette without a restart.
    let tokens = window.global::<Tokens>();
    assert!(!tokens.get_dark());
    assert_eq!(tokens.get_bg(), Color::from_rgb_u8(0xF4, 0xF4, 0xF5));
    assert_eq!(tokens.get_panel(), Color::from_rgb_u8(0xFF, 0xFF, 0xFF));
    assert_eq!(tokens.get_fg(), Color::from_rgb_u8(0x1C, 0x1C, 0x1E));
    assert_eq!(tokens.get_accent(), Color::from_rgb_u8(0x80, 0x00, 0x80));
    assert_eq!(
        find(&window, "Dark theme").accessible_checked(),
        Some(false)
    );
    // And image viewports stay dark.
    assert_eq!(tokens.get_viewport_bg(), DARK_BG);
    drop(window);

    // And the choice is still in effect after a restart.
    let restarted = open_window(Some(store));
    assert!(!restarted.global::<Tokens>().get_dark());
    assert!(!restarted.get_dark_in_effect());
    assert_eq!(
        restarted.get_theme_choice(),
        sigiledit::ui::ThemeChoice::Light
    );
}

#[test]
#[ignore = "e2e"]
fn match_system_follows_the_operating_system() {
    i_slint_backend_testing::init_no_event_loop();

    // Given the theme is set to Match System, on a light system.
    let window = open_window(None);
    set_system_scheme(&window, ColorScheme::Light);
    choose(&window, "View", "Match System Theme");
    assert_eq!(
        window.get_theme_choice(),
        sigiledit::ui::ThemeChoice::MatchSystem
    );
    assert!(!window.global::<Tokens>().get_dark());

    // When the operating system switches from light to dark.
    set_system_scheme(&window, ColorScheme::Dark);

    // Then SigilEdit switches to the dark theme.
    assert!(window.global::<Tokens>().get_dark());
    assert_eq!(window.global::<Tokens>().get_bg(), DARK_BG);
    assert_eq!(find(&window, "Dark theme").accessible_checked(), Some(true));
}

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("sigiledit-e2e-themes-{}", std::process::id()));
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
