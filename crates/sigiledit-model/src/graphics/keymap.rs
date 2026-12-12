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
//! | Ctrl/⌘ + ← →; ↑ ↓ | [`Action::Tilt`] the oblique view about its vertical axis; its horizontal one, 1° (Shift: 5°) |
//! | R | [`Action::ResetTilt`]: the oblique view's plane level again |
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
//! view's but the arrows, which tilt an oblique view (no menu takes Ctrl +
//! an arrow), so the menus' shortcuts keep working; nor is one with Alt but
//! the arrows; Shift is allowed, since `?` needs it on many keyboards. The
//! tilt keys do nothing in a view that is not oblique. The rows
//! of the shortcut card come from [`super::input::ACTIONS`], not from here.
//! A slice step goes to the view with focus: the native view steps its
//! slice, a reformat moves the crosshair along its plane's normal
//! ([`super::viewer::Viewer::apply`]).

use super::input::{Action, Action3d, Modifiers};
use super::oblique::{KEY_STEP, SNAP_STEP};
use super::scene3d::camera::{ORBIT_STEP, SNAP_ORBIT_STEP};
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
        if modifiers.alt {
            return None;
        }
        let step = if modifiers.shift { SNAP_STEP } else { KEY_STEP };
        let tilt = |about_right: f64, about_down: f64| {
            Some(KeyCommand::Action(Action::Tilt {
                about_right: about_right * step,
                about_down: about_down * step,
            }))
        };
        return match key {
            KeyName::Left => tilt(0.0, -1.0),
            KeyName::Right => tilt(0.0, 1.0),
            KeyName::Up => tilt(1.0, 0.0),
            KeyName::Down => tilt(-1.0, 0.0),
            _ => None,
        };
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
            'r' => action(Action::ResetTilt),
            'q' => action(Action::ActiveView { step: -1 }),
            'e' => action(Action::ActiveView { step: 1 }),
            '?' | 'h' => action(Action::ShowShortcuts),
            '0' => Some(KeyCommand::FromFile),
            digit @ '1'..='5' => Some(KeyCommand::Preset(digit as usize - '1' as usize)),
            _ => None,
        },
    }
}

/// What a key asks of the 3D view (SE-76).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyCommand3d {
    /// One of the 3D input layer's actions.
    Action(Action3d),
    /// Preset `index` of [`super::window_level::PRESETS`], for the 3D
    /// view's own window (key 1 is 0).
    Preset(usize),
    /// The file's own window, for the 3D view's (key 0).
    FromFile,
}

/// The command of `key` pressed with `modifiers` in the 3D view of `size`.
/// `None` for a key the 3D view does not take. The 3D view has a key map
/// of its own, apart from the 2D views': Ctrl/⌘ + arrows orbit it (they
/// tilt an oblique 2D view), Ctrl/⌘ + Alt + ← → roll it, and A / D move its
/// slab (they step a 2D view's slices).
///
/// | Key | Command |
/// | --- | --- |
/// | Ctrl/⌘ + ← → ↑ ↓ | [`Action3d::Orbit`] 1° (Shift: 5°) |
/// | Ctrl/⌘ + Alt + ← → | [`Action3d::Roll`] 1° (Shift: 5°) |
/// | Shift + ← → ↑ ↓ | [`Action3d::Pan`] a tenth of the view |
/// | A, D | [`Action3d::MoveSlab`] nearer, deeper (Shift: 5) |
/// | Z, X | [`Action3d::Zoom`] in, out about the view's centre |
/// | F | [`Action3d::Fit`] |
/// | V | [`Action3d::NextView`] |
/// | R | [`Action3d::Reset`] |
/// | M | [`Action3d::NextMode`] |
/// | 1–5, 0 | [`KeyCommand3d::Preset`], [`KeyCommand3d::FromFile`] |
/// | Esc | [`Action3d::Cancel`] |
/// | ?, H | [`Action3d::ShowShortcuts`] |
pub fn command_3d(key: KeyName, modifiers: Modifiers, size: Size) -> Option<KeyCommand3d> {
    let action = |action: Action3d| Some(KeyCommand3d::Action(action));
    if modifiers.control || modifiers.meta {
        let step = if modifiers.shift {
            SNAP_ORBIT_STEP
        } else {
            ORBIT_STEP
        };
        if modifiers.alt {
            return match key {
                KeyName::Left => action(Action3d::Roll { degrees: -step }),
                KeyName::Right => action(Action3d::Roll { degrees: step }),
                _ => None,
            };
        }
        let orbit = |across: f64, up: f64| {
            action(Action3d::Orbit {
                across: across * step,
                up: up * step,
            })
        };
        return match key {
            KeyName::Left => orbit(-1.0, 0.0),
            KeyName::Right => orbit(1.0, 0.0),
            KeyName::Up => orbit(0.0, 1.0),
            KeyName::Down => orbit(0.0, -1.0),
            _ => None,
        };
    }
    if modifiers.alt {
        return None;
    }
    let pan = |dx: f32, dy: f32| {
        action(Action3d::Pan {
            dx: dx * size.width * PAN_SHARE,
            dy: dy * size.height * PAN_SHARE,
        })
    };
    let zoom = |notches: f32| {
        action(Action3d::Zoom {
            anchor: Point::new(size.width / 2.0, size.height / 2.0),
            factor: wheel_zoom_factor(notches),
        })
    };
    let slab = if modifiers.shift { 5 } else { 1 };
    match key {
        KeyName::Left if modifiers.shift => pan(-1.0, 0.0),
        KeyName::Right if modifiers.shift => pan(1.0, 0.0),
        KeyName::Up if modifiers.shift => pan(0.0, -1.0),
        KeyName::Down if modifiers.shift => pan(0.0, 1.0),
        KeyName::Escape => action(Action3d::Cancel),
        KeyName::Char(c) => match c.to_ascii_lowercase() {
            'a' => action(Action3d::MoveSlab { notches: -slab }),
            'd' => action(Action3d::MoveSlab { notches: slab }),
            'z' => zoom(1.0),
            'x' => zoom(-1.0),
            'f' => action(Action3d::Fit),
            'v' => action(Action3d::NextView),
            'r' => action(Action3d::Reset),
            'm' => action(Action3d::NextMode),
            '?' | 'h' => action(Action3d::ShowShortcuts),
            '0' => Some(KeyCommand3d::FromFile),
            digit @ '1'..='5' => Some(KeyCommand3d::Preset(digit as usize - '1' as usize)),
            _ => None,
        },
        _ => None,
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
            ('r', action(Action::ResetTilt)),
            ('R', action(Action::ResetTilt)),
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

    // SE-75: Ctrl/⌘ + arrows tilt the oblique view 1°, 5° with Shift.
    #[test]
    fn ctrl_or_command_arrows_tilt_one_degree_and_five_with_shift() {
        let tilt = |about_right: f64, about_down: f64| {
            Some(KeyCommand::Action(Action::Tilt {
                about_right,
                about_down,
            }))
        };
        let meta = Modifiers {
            meta: true,
            ..Modifiers::default()
        };
        for held in [Modifiers::CONTROL, meta] {
            assert_eq!(command(KeyName::Left, held, SIZE, None), tilt(0.0, -1.0));
            assert_eq!(command(KeyName::Right, held, SIZE, None), tilt(0.0, 1.0));
            assert_eq!(command(KeyName::Up, held, SIZE, None), tilt(1.0, 0.0));
            assert_eq!(command(KeyName::Down, held, SIZE, None), tilt(-1.0, 0.0));
        }
        let shifted = Modifiers {
            shift: true,
            control: true,
            ..Modifiers::default()
        };
        assert_eq!(command(KeyName::Up, shifted, SIZE, None), tilt(5.0, 0.0));
        assert_eq!(command(KeyName::Left, shifted, SIZE, None), tilt(0.0, -5.0));
        // Shift, Alt and plain arrows keep what they did.
        assert!(matches!(
            shift(KeyName::Left),
            Some(KeyCommand::Action(Action::Pan { .. }))
        ));
        assert_eq!(plain(KeyName::Up), scroll(-1));
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            command(KeyName::Left, alt, SIZE, None),
            Some(KeyCommand::NudgeCrosshair { right: -1, down: 0 })
        );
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
                KeyName::Char('r'),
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
        // Ctrl + Alt + an arrow is not the view's either.
        let control_alt = Modifiers {
            alt: true,
            control: true,
            ..Modifiers::default()
        };
        for key in [KeyName::Left, KeyName::Up] {
            assert_eq!(command(key, control_alt, SIZE, None), None);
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

    // SE-76: the 3D view's keys, a key map of its own.
    #[test]
    fn the_3d_keys_orbit_roll_pan_and_move_the_slab() {
        let at = |key: KeyName, modifiers: Modifiers| command_3d(key, modifiers, SIZE);
        let act = |action: Action3d| Some(KeyCommand3d::Action(action));
        let ctrl_shift = Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(
            at(KeyName::Right, Modifiers::CONTROL),
            act(Action3d::Orbit {
                across: 1.0,
                up: 0.0
            })
        );
        assert_eq!(
            at(KeyName::Up, ctrl_shift),
            act(Action3d::Orbit {
                across: 0.0,
                up: 5.0
            })
        );
        let ctrl_alt = Modifiers {
            control: true,
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            at(KeyName::Left, ctrl_alt),
            act(Action3d::Roll { degrees: -1.0 })
        );
        assert_eq!(at(KeyName::Up, ctrl_alt), None);
        assert_eq!(
            at(KeyName::Left, Modifiers::SHIFT),
            act(Action3d::Pan { dx: -40.0, dy: 0.0 })
        );
        assert_eq!(
            at(KeyName::Char('d'), Modifiers::default()),
            act(Action3d::MoveSlab { notches: 1 })
        );
        assert_eq!(
            at(KeyName::Char('A'), Modifiers::SHIFT),
            act(Action3d::MoveSlab { notches: -5 })
        );
        for (key, action) in [
            ('f', Action3d::Fit),
            ('V', Action3d::NextView),
            ('r', Action3d::Reset),
            ('m', Action3d::NextMode),
            ('?', Action3d::ShowShortcuts),
            ('h', Action3d::ShowShortcuts),
        ] {
            assert_eq!(
                at(KeyName::Char(key), Modifiers::default()),
                act(action),
                "{key}"
            );
        }
        assert!(matches!(
            at(KeyName::Char('z'), Modifiers::default()),
            Some(KeyCommand3d::Action(Action3d::Zoom { factor, .. })) if factor > 1.0
        ));
        assert_eq!(
            at(KeyName::Char('3'), Modifiers::default()),
            Some(KeyCommand3d::Preset(2))
        );
        assert_eq!(
            at(KeyName::Escape, Modifiers::default()),
            act(Action3d::Cancel)
        );
        // Alt alone, and plain arrows, are not the 3D view's.
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(at(KeyName::Left, alt), None);
        assert_eq!(at(KeyName::Up, Modifiers::default()), None);
    }

    // No clash: the keys the 3D view takes mean something else, or
    // nothing, in the 2D views' map, and each view reads only its own.
    #[test]
    fn the_3d_keys_do_not_change_the_2d_keys() {
        // Ctrl + arrows still tilt a 2D oblique view; A / D still step its
        // slices; Shift + arrows still pan it; Alt + arrows still move its
        // crosshair.
        assert!(matches!(
            command(KeyName::Left, Modifiers::CONTROL, SIZE, None),
            Some(KeyCommand::Action(Action::Tilt { .. }))
        ));
        assert_eq!(plain(KeyName::Char('a')), scroll(-1));
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert!(matches!(
            command(KeyName::Left, alt, SIZE, None),
            Some(KeyCommand::NudgeCrosshair { .. })
        ));
        // V and M are not 2D keys.
        assert_eq!(plain(KeyName::Char('v')), None);
        assert_eq!(plain(KeyName::Char('m')), None);
    }
}
