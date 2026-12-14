// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of a small confirmation's glow (story 1046) on a danger
//! card: the glow's ring is drawn over the card's 1 px edge, so on a card
//! whose edge is red, such as *Write an invalid value?* or the close prompt
//! that offers only *Discard*, the ring and the shadow it spreads are in
//! the error colour, and on any other card in the accent colour. The UI
//! tests cannot see a colour, so this test looks at the pixels of a
//! snapshot, drawn by Slint's software renderer on the headless testing
//! backend: nothing is shown on the screen. A process sets Slint's platform
//! once, so this file holds one test.

use sigiledit::settings::SharedSettings;
use sigiledit::theme::ThemeChoice;
use sigiledit::ui::{AppWindow, Motion, Tokens};
use slint::platform::{Key, WindowEvent};
use slint::{Color, ComponentHandle, LogicalSize, SharedString};

/// The size of the window, in logical pixels.
const WIDTH: f32 = 1200.0;
const HEIGHT: f32 = 700.0;

/// The column the cards' top edge is looked at in, the window's middle,
/// where every card is, and the rows it is looked for in.
const MIDDLE: usize = (WIDTH / 2.0) as usize;
const ROWS: std::ops::Range<usize> = 40..400;

/// How far the shadow is looked at above the edge, in pixels.
const ABOVE: usize = 4;

/// The distance between two colours, channel by channel.
fn distance([r, g, b]: [u8; 3], colour: Color) -> u32 {
    [(r, colour.red()), (g, colour.green()), (b, colour.blue())]
        .into_iter()
        .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
        .sum()
}

/// What the top edge of the card open shows, in the middle column of a
/// snapshot of the window (at scale factor 1), and the shadow just above
/// it. The edge is the row nearest the accent or the error colour: the
/// glow's ring, lit at full strength, drawn over the card's own border.
fn edge_and_shadow(window: &AppWindow) -> ([u8; 3], [u8; 3]) {
    slint::platform::update_timers_and_animations();
    let tokens = window.global::<Tokens>();
    let (err, accent) = (tokens.get_err(), tokens.get_accent());
    let shot = window.window().take_snapshot().expect("a snapshot");
    let width = shot.width() as usize;
    let rgba = shot.as_bytes();
    let at = |y: usize| {
        let at = (y * width + MIDDLE) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    };
    let edge = ROWS
        .min_by_key(|&y| distance(at(y), err).min(distance(at(y), accent)))
        .expect("rows");
    (at(edge), at(edge - ABOVE))
}

/// Whether the edge is nearer the error colour than the accent, and
/// whether the shadow above it is tinted red: the shadow is the colour
/// faded into the background, so its tint is in how far its red stands
/// above its blue, which the accent has alike.
fn red(window: &AppWindow, (edge, [r, _, b]): ([u8; 3], [u8; 3])) -> (bool, bool) {
    let tokens = window.global::<Tokens>();
    let (err, accent) = (tokens.get_err(), tokens.get_accent());
    (
        distance(edge, err) < distance(edge, accent),
        i32::from(r) - i32::from(b) > 12,
    )
}

/// Presses Escape, which closes the card open.
fn press_escape(window: &AppWindow) {
    let escape = SharedString::from(Key::Escape);
    for event in [
        WindowEvent::KeyPressed {
            text: escape.clone(),
        },
        WindowEvent::KeyReleased { text: escape },
    ] {
        window.window().dispatch_event(event);
    }
}

#[test]
fn a_danger_cards_glow_is_in_the_error_colour() {
    slint::platform::set_platform(Box::new(i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            mock_time: true,
            threading: false,
            renderer_name: Some("software".into()),
        },
    )))
    .expect("the testing backend with the software renderer");
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let settings = SharedSettings::default();
        settings.update(|settings| settings.theme = theme);
        let window = sigiledit::build_workspace(settings).expect("the window is made");
        window.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
        window.show().expect("the window shows");
        // Lit and still, so every snapshot sees the glow at full strength.
        window.global::<Motion>().set_reduced(true);

        // The close prompt that offers Save…: not a danger card.
        window.invoke_show_close_prompt();
        let seen = edge_and_shadow(&window);
        assert_eq!(
            red(&window, seen),
            (false, false),
            "{theme:?}: the close prompt with Save…: {seen:?}"
        );
        press_escape(&window);

        // The close prompt that offers only Discard: a danger card.
        window.set_close_prompt_files(true);
        window.set_close_files_can_save(false);
        window.invoke_show_close_prompt();
        let seen = edge_and_shadow(&window);
        assert_eq!(
            red(&window, seen),
            (true, true),
            "{theme:?}: the close prompt with only Discard: {seen:?}"
        );
        press_escape(&window);

        // *Write an invalid value?*: a danger card.
        window.set_override_text("The value does not match its VR.".into());
        window.invoke_show_override_confirm();
        let seen = edge_and_shadow(&window);
        assert_eq!(
            red(&window, seen),
            (true, true),
            "{theme:?}: Write an invalid value?: {seen:?}"
        );
        window.hide().expect("the window hides");
    }
}
