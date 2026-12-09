// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The themes (1.12): Dark, Light and Match System, drawn from the design
//! page's Colour tokens table in `ui/tokens.slint`.
//!
//! The rules live here; the window only raises callbacks and draws from the
//! Slint `Tokens` global, which [`apply`] switches.

use serde::{Deserialize, Serialize};
use slint::Color;

use crate::ui;

/// The theme the user chose in the View menu or with the moon/sun switch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// Always dark.
    Dark,
    /// Always light.
    Light,
    /// Dark or light as the operating system is, following it while the app
    /// runs. The choice on first launch.
    #[default]
    MatchSystem,
}

/// Whether the dark theme is in effect for `choice` while the operating
/// system's theme is dark (`system_dark`) or not.
pub fn resolve(choice: ThemeChoice, system_dark: bool) -> bool {
    match choice {
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
        ThemeChoice::MatchSystem => system_dark,
    }
}

/// The choice the moon/sun switch makes when flipped while the dark theme is
/// or is not in effect: always Dark or Light, which ends Match System.
pub fn switch_choice(dark_in_effect: bool) -> ThemeChoice {
    if dark_in_effect {
        ThemeChoice::Light
    } else {
        ThemeChoice::Dark
    }
}

/// The WCAG 2.2 contrast ratio of two colours, from 1 to 21, in either
/// order. Alpha is ignored: the tokens it is used on are opaque.
pub fn contrast_ratio(a: Color, b: Color) -> f64 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    let (lighter, darker) = if a > b { (a, b) } else { (b, a) };
    (lighter + 0.05) / (darker + 0.05)
}

/// The WCAG 2.2 relative luminance of an sRGB colour.
fn relative_luminance(color: Color) -> f64 {
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.red()) + 0.7152 * channel(color.green()) + 0.0722 * channel(color.blue())
}

/// Switches a window's `Tokens` to the dark or the light palette. It takes
/// the global rather than a window, so any window can be themed.
pub fn apply(tokens: &ui::Tokens<'_>, dark: bool) {
    tokens.set_dark(dark);
}

impl From<ThemeChoice> for ui::ThemeChoice {
    fn from(choice: ThemeChoice) -> Self {
        match choice {
            ThemeChoice::Dark => Self::Dark,
            ThemeChoice::Light => Self::Light,
            ThemeChoice::MatchSystem => Self::MatchSystem,
        }
    }
}

impl From<ui::ThemeChoice> for ThemeChoice {
    fn from(choice: ui::ThemeChoice) -> Self {
        match choice {
            ui::ThemeChoice::Dark => Self::Dark,
            ui::ThemeChoice::Light => Self::Light,
            ui::ThemeChoice::MatchSystem => Self::MatchSystem,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{AppWindow, Tokens};
    use slint::ComponentHandle;
    use std::path::Path;

    /// The dark `--bg` of the Colour tokens table.
    const DARK_BG: Color = Color::from_rgb_u8(0x16, 0x16, 0x17);

    fn open_window() -> AppWindow {
        i_slint_backend_testing::init_no_event_loop();
        AppWindow::new().expect("the window opens")
    }

    fn theme_name(dark: bool) -> &'static str {
        if dark { "dark" } else { "light" }
    }

    #[test]
    fn resolve_gives_the_theme_in_effect() {
        for system_dark in [false, true] {
            assert!(resolve(ThemeChoice::Dark, system_dark));
            assert!(!resolve(ThemeChoice::Light, system_dark));
            assert_eq!(resolve(ThemeChoice::MatchSystem, system_dark), system_dark);
        }
    }

    #[test]
    fn the_switch_chooses_the_other_theme() {
        assert_eq!(switch_choice(true), ThemeChoice::Light);
        assert_eq!(switch_choice(false), ThemeChoice::Dark);
    }

    #[test]
    fn contrast_ratio_runs_from_1_to_21() {
        let black = Color::from_rgb_u8(0, 0, 0);
        let white = Color::from_rgb_u8(255, 255, 255);
        let purple = Color::from_rgb_u8(0x80, 0x00, 0x80);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(purple, purple) - 1.0).abs() < 1e-9);
        assert_eq!(contrast_ratio(purple, white), contrast_ratio(white, purple));
    }

    #[test]
    fn choices_convert_both_ways() {
        for choice in [
            ThemeChoice::Dark,
            ThemeChoice::Light,
            ThemeChoice::MatchSystem,
        ] {
            assert_eq!(ThemeChoice::from(ui::ThemeChoice::from(choice)), choice);
        }
    }

    #[test]
    fn apply_switches_the_tokens() {
        let window = open_window();
        let tokens = window.global::<Tokens>();
        apply(&tokens, true);
        assert!(tokens.get_dark());
        assert_eq!(tokens.get_bg(), DARK_BG);
        apply(&tokens, false);
        assert!(!tokens.get_dark());
        assert_eq!(tokens.get_bg(), Color::from_rgb_u8(0xF4, 0xF4, 0xF5));
    }

    #[test]
    fn viewport_background_is_dark_in_both_themes() {
        let window = open_window();
        let tokens = window.global::<Tokens>();
        for dark in [false, true] {
            apply(&tokens, dark);
            assert_eq!(tokens.get_viewport_bg(), DARK_BG, "{}", theme_name(dark));
        }
        apply(&tokens, true);
        assert_eq!(tokens.get_viewport_bg(), tokens.get_bg());
    }

    #[test]
    fn token_pairs_meet_wcag_aa() {
        let window = open_window();
        let tokens = window.global::<Tokens>();
        let mut failures = Vec::new();
        for dark in [false, true] {
            apply(&tokens, dark);
            let token = |name: &str| -> Color {
                match name {
                    "bg" => tokens.get_bg(),
                    "panel" => tokens.get_panel(),
                    "raised" => tokens.get_raised(),
                    "sunk" => tokens.get_sunk(),
                    "fg" => tokens.get_fg(),
                    "muted" => tokens.get_muted(),
                    "muted2" => tokens.get_muted2(),
                    "line2" => tokens.get_line2(),
                    "accent" => tokens.get_accent(),
                    "accenthover" => tokens.get_accenthover(),
                    "onaccent" => tokens.get_onaccent(),
                    "accentbg" => tokens.get_accentbg(),
                    "accentbg2" => tokens.get_accentbg2(),
                    "warn" => tokens.get_warn(),
                    "warnbg" => tokens.get_warnbg(),
                    "warnbg2" => tokens.get_warnbg2(),
                    "err" => tokens.get_err(),
                    "errbg" => tokens.get_errbg(),
                    "onerr" => tokens.get_onerr(),
                    "ok" => tokens.get_ok(),
                    other => panic!("no token {other}"),
                }
            };
            // Text at 4.5:1 on the backgrounds it is used on.
            let mut pairs: Vec<(&str, &str, f64)> = Vec::new();
            for fg in ["fg", "muted"] {
                for bg in ["bg", "panel", "raised", "sunk", "accentbg"] {
                    pairs.push((fg, bg, 4.5));
                }
            }
            pairs.push(("fg", "accentbg2", 4.5));
            for bg in ["bg", "panel", "raised", "sunk"] {
                pairs.push(("muted2", bg, 4.5));
            }
            for bg in ["bg", "panel", "raised", "accentbg"] {
                pairs.push(("accent", bg, 4.5));
            }
            pairs.extend([
                ("onaccent", "accent", 4.5),
                ("onaccent", "accenthover", 4.5),
                ("warn", "warnbg", 4.5),
                // The first-launch statement's checkbox label.
                ("fg", "warnbg", 4.5),
                ("warn", "warnbg2", 4.5),
                ("warn", "panel", 4.5),
                ("err", "errbg", 4.5),
                ("err", "panel", 4.5),
                // A value written anyway (8.4), in red in the tag table: on a
                // row, a pending row and a selected row.
                ("err", "bg", 4.5),
                ("err", "warnbg", 4.5),
                ("err", "accentbg", 4.5),
                ("onerr", "err", 4.5),
                ("ok", "bg", 4.5),
                ("ok", "panel", 4.5),
            ]);
            // Control borders at 3:1.
            for bg in ["bg", "panel", "raised"] {
                pairs.push(("line2", bg, 3.0));
            }

            for (fg, bg, needed) in pairs {
                let ratio = contrast_ratio(token(fg), token(bg));
                if ratio < needed {
                    failures.push(format!(
                        "{fg} on {bg} in the {} theme is {ratio:.2}:1, below {needed}:1",
                        theme_name(dark)
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The `.slint` files of the UI, with their `//` comments removed.
    fn slint_sources() -> Vec<(String, String)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut sources: Vec<_> = std::fs::read_dir(&dir)
            .expect("the ui folder is read")
            .map(|entry| entry.expect("a ui folder entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "slint"))
            .map(|path| {
                let text = std::fs::read_to_string(&path).expect("the file is read");
                let code = text
                    .lines()
                    .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
                    .collect::<Vec<_>>()
                    .join("\n");
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, code)
            })
            .collect();
        sources.sort();
        sources
    }

    /// Whether `code` has a colour literal: `#` and 3 to 8 hex digits, or
    /// `rgb(` / `rgba(`.
    fn has_colour_literal(code: &str) -> bool {
        let bytes = code.as_bytes();
        let hex_run = |start: usize| {
            bytes[start..]
                .iter()
                .take_while(|byte| byte.is_ascii_hexdigit())
                .count()
        };
        let hash_colour = bytes
            .iter()
            .enumerate()
            .any(|(at, byte)| *byte == b'#' && (3..=8).contains(&hex_run(at + 1)));
        hash_colour || code.contains("rgb(") || code.contains("rgba(")
    }

    #[test]
    fn has_colour_literal_finds_colours() {
        assert!(has_colour_literal("background: #fff;"));
        assert!(has_colour_literal("color: #00000026;"));
        assert!(has_colour_literal("color: rgba(0, 0, 0, 0.5);"));
        assert!(!has_colour_literal("background: Tokens.bg;"));
        assert!(!has_colour_literal("text: \"#1\";"));
    }

    #[test]
    fn only_tokens_slint_holds_colours() {
        let sources = slint_sources();
        assert!(sources.iter().any(|(name, _)| name == "app-window.slint"));
        let offenders: Vec<_> = sources
            .iter()
            .filter(|(name, code)| name != "tokens.slint" && has_colour_literal(code))
            .map(|(name, _)| name.as_str())
            .collect();
        assert!(
            offenders.is_empty(),
            "colours outside tokens.slint: {offenders:?}"
        );
    }

    /// Whether `font` names `family` in its name table, which stores
    /// Windows-platform names as UTF-16BE.
    fn names_family(font: &[u8], family: &str) -> bool {
        let utf16: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        font.windows(utf16.len()).any(|window| window == utf16)
    }

    #[test]
    fn fonts_ship_with_their_licence() {
        let window = open_window();
        let tokens = window.global::<Tokens>();
        let (sans, mono) = (tokens.get_sans_font(), tokens.get_mono_font());
        assert_eq!(sans, "IBM Plex Sans");
        assert_eq!(mono, "IBM Plex Mono");

        let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/fonts");
        let licence = std::fs::read_to_string(fonts.join("OFL.txt")).expect("OFL.txt ships");
        assert!(licence.contains("SIL OPEN FONT LICENSE Version 1.1"));

        let imports = slint_sources()
            .into_iter()
            .find(|(name, _)| name == "app-window.slint")
            .expect("app-window.slint is read")
            .1;
        for (file, family) in [
            ("IBMPlexSans-Regular.ttf", sans.as_str()),
            ("IBMPlexSans-SemiBold.ttf", sans.as_str()),
            ("IBMPlexMono-Regular.ttf", mono.as_str()),
            ("IBMPlexMono-SemiBold.ttf", mono.as_str()),
            ("IBMPlexMono-Italic.ttf", mono.as_str()),
        ] {
            let font = std::fs::read(fonts.join(file)).expect("the font file ships");
            assert!(names_family(&font, family), "{file} is not {family}");
            assert!(
                imports.contains(&format!("import \"fonts/{file}\";")),
                "app-window.slint does not import {file}"
            );
        }
    }
}
