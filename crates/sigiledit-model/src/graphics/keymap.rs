// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 2D views' keys (the Feature's 2D view controls, SE-69b, SE-70): a
//! key pressed while a view has focus, as a [`KeyCommand`].
//!
//! | Key | Command |
//! | --- | --- |
//! | Shift + ← → ↑ ↓ | [`Action::Pan`] by a tenth of the view, the image moving the arrow's way |
//! | A, ↑; D, ↓ | [`Action::Scroll`] to the previous slice; the next (A and D with Shift: 5) |
//! | Page Up, Page Down | [`Action::Scroll`] 10 slices back, on |
//! | Home, End | [`Action::Scroll`] by [`FIRST`], [`LAST`]: the first slice, the last, as the view keeps the step within its slices |
//! | Alt + ← → ↑ ↓ | [`KeyCommand::NudgeCrosshair`] 1 voxel (Shift: 10) |
//! | C | [`Action::JumpCrosshair`] to the pointer, when it is in the view |
//! | Z, X | [`Action::ZoomAbout`] in, out, one wheel notch, at the cursor or else the view's centre |
//! | F | [`Action::Fit`] |
//! | 1–5 | [`KeyCommand::Preset`], the CT presets |
//! | 0 | [`KeyCommand::FromFile`] |
//! | W | [`KeyCommand::ToggleWindowLevelTool`] |
//! | Tab, E; Shift + Tab, Q | [`Action::ActiveView`] next; previous |
//! | Esc | [`Action::Cancel`] |
//! | ?, H | [`Action::ShowShortcuts`] |
//!
//! Letters count in either case. A key with Ctrl or ⌘ held is never a
//! view's, so the menus' shortcuts keep working, nor is one with Alt but the
//! arrows; Shift is allowed, since `?` needs it on many keyboards. The rows
//! of the shortcut card come from [`super::input::ACTIONS`], not from here.
//! A slice step goes to the view with focus: the native view steps its
//! slice, a reformat moves the crosshair along its plane's normal
//! ([`super::viewer::Viewer::apply`]).

use super::input::{Action, Modifiers};
use super::view::{Point, Size, wheel_zoom_factor};

/// How far Shift + an arrow pans: a tenth of the view's width or height.
pub const PAN_SHARE: f32 = 0.1;

/// The slice step Home gives: back past the first slice, which the view
/// keeps to.
pub const FIRST: i32 = i32::MIN;

/// The slice step End gives: on past the last slice.
pub const LAST: i32 = i32::MAX;

/// How many slices Page Up and Page Down step.
pub const PAGE: i32 = 10;

/// A key, as the key map reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyName {
    /// A key that types `char`, such as `z`, `Z`, `1` or `?`.
    Char(char),
    /// ←.
    Left,
    /// →.
    Right,
    /// ↑.
    Up,
    /// ↓.
    Down,
    /// Tab.
    Tab,
    /// Shift + Tab, as some systems give it.
    BackTab,
    /// Esc.
    Escape,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Home.
    Home,
    /// End.
    End,
}

/// What a key asks of the views.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyCommand {
    /// One of the input layer's actions, to the view with focus.
    Action(Action),
    /// Preset `index` of [`super::window_level::PRESETS`], from 0 (key 1).
    Preset(usize),
    /// The file's own window (key 0).
    FromFile,
    /// Turns the W/L tool on or off: with it on, a plain drag changes
    /// window/level.
    ToggleWindowLevelTool,
    /// Moves the crosshair `right` voxels across the view and `down` voxels
    /// down it (Alt + arrows).
    NudgeCrosshair {
        /// Voxels rightwards.
        right: i32,
        /// Voxels downwards.
        down: i32,
    },
}

/// The command of `key` pressed with `modifiers` in a view of `size`, with
/// the pointer at `cursor` in that view, if it is there. `None` for a key
/// the views do not take.
pub fn command(
    key: KeyName,
    modifiers: Modifiers,
    size: Size,
    cursor: Option<Point>,
) -> Option<KeyCommand> {
    if modifiers.control || modifiers.meta {
        return None;
    }
    if modifiers.alt {
        let voxels = if modifiers.shift { 10 } else { 1 };
        let nudge = |right: i32, down: i32| {
            Some(KeyCommand::NudgeCrosshair {
                right: right * voxels,
                down: down * voxels,
            })
        };
        return match key {
            KeyName::Left => nudge(-1, 0),
            KeyName::Right => nudge(1, 0),
            KeyName::Up => nudge(0, -1),
            KeyName::Down => nudge(0, 1),
            _ => None,
        };
    }
    let action = |action: Action| Some(KeyCommand::Action(action));
    let scroll = |slices: i32| action(Action::Scroll { slices });
    let letter_step = if modifiers.shift { 5 } else { 1 };
    let pan = |dx: f32, dy: f32| {
        action(Action::Pan {
            dx: dx * size.width * PAN_SHARE,
            dy: dy * size.height * PAN_SHARE,
        })
    };
    let zoom = |notches: f32| {
        action(Action::ZoomAbout {
            anchor: cursor.unwrap_or(Point::new(size.width / 2.0, size.height / 2.0)),
            factor: wheel_zoom_factor(notches),
        })
    };
    match key {
        KeyName::Left if modifiers.shift => pan(-1.0, 0.0),
        KeyName::Right if modifiers.shift => pan(1.0, 0.0),
        KeyName::Up if modifiers.shift => pan(0.0, -1.0),
        KeyName::Down if modifiers.shift => pan(0.0, 1.0),
        KeyName::Up => scroll(-1),
        KeyName::Down => scroll(1),
        KeyName::Left | KeyName::Right => None,
        KeyName::PageUp => scroll(-PAGE),
        KeyName::PageDown => scroll(PAGE),
        KeyName::Home => scroll(FIRST),
        KeyName::End => scroll(LAST),
        KeyName::Tab if modifiers.shift => action(Action::ActiveView { step: -1 }),
        KeyName::Tab => action(Action::ActiveView { step: 1 }),
        KeyName::BackTab => action(Action::ActiveView { step: -1 }),
        KeyName::Escape => action(Action::Cancel),
        KeyName::Char(c) => match c.to_ascii_lowercase() {
            'z' => zoom(1.0),
            'x' => zoom(-1.0),
            'f' => action(Action::Fit),
            'a' => scroll(-letter_step),
            'd' => scroll(letter_step),
            'c' => cursor.and_then(|at| action(Action::JumpCrosshair { at })),
            'w' => Some(KeyCommand::ToggleWindowLevelTool),
            'q' => action(Action::ActiveView { step: -1 }),
            'e' => action(Action::ActiveView { step: 1 }),
            '?' | 'h' => action(Action::ShowShortcuts),
            '0' => Some(KeyCommand::FromFile),
            digit @ '1'..='5' => Some(KeyCommand::Preset(digit as usize - '1' as usize)),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size::new(400.0, 300.0);

    fn plain(key: KeyName) -> Option<KeyCommand> {
        command(key, Modifiers::default(), SIZE, None)
    }

    fn shift(key: KeyName) -> Option<KeyCommand> {
        command(key, Modifiers::SHIFT, SIZE, None)
    }

    fn scroll(slices: i32) -> Option<KeyCommand> {
        Some(KeyCommand::Action(Action::Scroll { slices }))
    }

    #[test]
    fn shift_arrows_pan_a_tenth_of_the_view_and_plain_up_and_down_step_slices() {
        let pan = |dx: f32, dy: f32| Some(KeyCommand::Action(Action::Pan { dx, dy }));
        assert_eq!(shift(KeyName::Left), pan(-40.0, 0.0));
        assert_eq!(shift(KeyName::Right), pan(40.0, 0.0));
        assert_eq!(shift(KeyName::Up), pan(0.0, -30.0));
        assert_eq!(shift(KeyName::Down), pan(0.0, 30.0));
        // ↑ the previous slice, ↓ the next, as the wheel turned away and
        // towards the user; ← and → are not taken.
        assert_eq!(plain(KeyName::Up), scroll(-1));
        assert_eq!(plain(KeyName::Down), scroll(1));
        for key in [KeyName::Left, KeyName::Right] {
            assert_eq!(plain(key), None, "{key:?}");
        }
    }

    // The owner's comment on SE-70: the slice keys the card lists step the
    // slice in the view with focus.
    #[test]
    fn a_d_page_up_page_down_home_and_end_step_slices_in_either_case() {
        for (key, slices) in [('a', -1), ('A', -1), ('d', 1), ('D', 1)] {
            assert_eq!(plain(KeyName::Char(key)), scroll(slices), "{key}");
        }
        // With Shift (which types the capital): 5.
        assert_eq!(shift(KeyName::Char('A')), scroll(-5));
        assert_eq!(shift(KeyName::Char('d')), scroll(5));
        assert_eq!(plain(KeyName::PageUp), scroll(-10));
        assert_eq!(plain(KeyName::PageDown), scroll(10));
        assert_eq!(plain(KeyName::Home), scroll(i32::MIN));
        assert_eq!(plain(KeyName::End), scroll(i32::MAX));
        assert_eq!(shift(KeyName::End), scroll(LAST));
    }

    #[test]
    fn alt_arrows_move_the_crosshair_a_voxel_and_c_jumps_it_to_the_pointer() {
        let alt = |shift: bool| Modifiers {
            alt: true,
            shift,
            ..Modifiers::default()
        };
        let nudge = |right: i32, down: i32| Some(KeyCommand::NudgeCrosshair { right, down });
        for (key, one) in [
            (KeyName::Left, nudge(-1, 0)),
            (KeyName::Right, nudge(1, 0)),
            (KeyName::Up, nudge(0, -1)),
            (KeyName::Down, nudge(0, 1)),
        ] {
            assert_eq!(command(key, alt(false), SIZE, None), one, "{key:?}");
        }
        assert_eq!(command(KeyName::Up, alt(true), SIZE, None), nudge(0, -10));
        assert_eq!(command(KeyName::Right, alt(true), SIZE, None), nudge(10, 0));
        // Alt with any other key is not the view's.
        for key in [KeyName::Char('z'), KeyName::Home, KeyName::Tab] {
            assert_eq!(command(key, alt(false), SIZE, None), None, "{key:?}");
        }
        let at = Point::new(12.0, 34.0);
        let jump = Some(KeyCommand::Action(Action::JumpCrosshair { at }));
        assert_eq!(
            command(KeyName::Char('c'), Modifiers::default(), SIZE, Some(at)),
            jump
        );
        assert_eq!(
            command(KeyName::Char('C'), Modifiers::default(), SIZE, Some(at)),
            jump
        );
        assert_eq!(plain(KeyName::Char('c')), None, "no pointer in the view");
    }

    #[test]
    fn z_and_x_zoom_one_notch_at_the_cursor_or_else_the_centre() {
        let zoom = |key: char, cursor: Option<Point>| {
            let Some(KeyCommand::Action(Action::ZoomAbout { anchor, factor })) =
                command(KeyName::Char(key), Modifiers::default(), SIZE, cursor)
            else {
                panic!("{key} zooms");
            };
            (anchor, factor)
        };
        let (anchor, factor) = zoom('z', None);
        assert_eq!(anchor, Point::new(200.0, 150.0), "the centre");
        assert!((factor - 1.15).abs() < 1e-6);
        let at = Point::new(12.0, 34.0);
        let (anchor, factor) = zoom('x', Some(at));
        assert_eq!(anchor, at, "the cursor");
        assert!((factor - 1.0 / 1.15).abs() < 1e-6);
        assert_eq!(zoom('Z', None).1, zoom('z', None).1, "either case");
    }

    #[test]
    fn every_other_key_gives_its_command_in_either_case() {
        let action = |action: Action| Some(KeyCommand::Action(action));
        for (key, expected) in [
            ('f', action(Action::Fit)),
            ('F', action(Action::Fit)),
            ('w', Some(KeyCommand::ToggleWindowLevelTool)),
            ('W', Some(KeyCommand::ToggleWindowLevelTool)),
            ('q', action(Action::ActiveView { step: -1 })),
            ('E', action(Action::ActiveView { step: 1 })),
            ('?', action(Action::ShowShortcuts)),
            ('h', action(Action::ShowShortcuts)),
            ('H', action(Action::ShowShortcuts)),
            ('0', Some(KeyCommand::FromFile)),
            ('1', Some(KeyCommand::Preset(0))),
            ('3', Some(KeyCommand::Preset(2))),
            ('5', Some(KeyCommand::Preset(4))),
            ('6', None),
            ('b', None),
            (' ', None),
        ] {
            assert_eq!(plain(KeyName::Char(key)), expected, "{key:?}");
        }
        assert_eq!(plain(KeyName::Tab), action(Action::ActiveView { step: 1 }));
        assert_eq!(shift(KeyName::Tab), action(Action::ActiveView { step: -1 }));
        assert_eq!(
            plain(KeyName::BackTab),
            action(Action::ActiveView { step: -1 })
        );
        assert_eq!(plain(KeyName::Escape), action(Action::Cancel));
        // `?` is typed with Shift on many keyboards.
        assert_eq!(shift(KeyName::Char('?')), action(Action::ShowShortcuts));
    }

    #[test]
    fn ctrl_or_command_leaves_every_key_to_the_menus_and_alt_all_but_the_arrows() {
        let held = [
            Modifiers::CONTROL,
            Modifiers {
                meta: true,
                ..Modifiers::default()
            },
            Modifiers {
                alt: true,
                control: true,
                ..Modifiers::default()
            },
            Modifiers {
                shift: true,
                control: true,
                ..Modifiers::default()
            },
        ];
        for modifiers in held {
            for key in [
                KeyName::Char('z'),
                KeyName::Char('1'),
                KeyName::Char('w'),
                KeyName::Char('?'),
                KeyName::Char('a'),
                KeyName::Left,
                KeyName::Up,
                KeyName::PageDown,
                KeyName::End,
                KeyName::Tab,
                KeyName::Escape,
            ] {
                assert_eq!(
                    command(key, modifiers, SIZE, None),
                    None,
                    "{key:?} with {modifiers:?}"
                );
            }
        }
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        for key in [
            KeyName::Char('z'),
            KeyName::Char('1'),
            KeyName::Char('?'),
            KeyName::Tab,
            KeyName::Escape,
            KeyName::PageUp,
        ] {
            assert_eq!(command(key, alt, SIZE, None), None, "{key:?} with Alt");
        }
    }
}
