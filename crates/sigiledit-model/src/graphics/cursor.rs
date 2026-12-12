// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pointer's shape over a 2D view (the Feature's 2D view controls,
//! SE-69b, SE-70): an open hand, closed while panning; a W/L cursor while
//! the W/L tool is on or a window/level drag is under way; and over the
//! crosshair, move over its centre and resize over one of its lines, across
//! for the vertical line and up and down for the horizontal; over an oblique
//! view's tilt handle (11.3) and while dragging it, move. The selection's
//! shape comes with the story that draws what can be selected.

use super::input::{ActionKind, Axis, Target};

/// The pointer's shape over a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    /// An open hand: a drag pans.
    Hand,
    /// A closed hand: panning.
    HandClosed,
    /// Window/level: the W/L tool is on, or a window/level drag is under
    /// way.
    WindowLevel,
    /// Move: over the crosshair's centre, or dragging it.
    Move,
    /// Resize across: over the crosshair's vertical line, which a drag
    /// moves left and right.
    ResizeAcross,
    /// Resize up and down: over its horizontal line.
    ResizeUpDown,
}

impl CursorShape {
    /// Its number for the UI: 0 hand, 1 closed hand, 2 window/level, 3
    /// move, 4 resize across, 5 resize up and down.
    pub fn index(self) -> i32 {
        match self {
            CursorShape::Hand => 0,
            CursorShape::HandClosed => 1,
            CursorShape::WindowLevel => 2,
            CursorShape::Move => 3,
            CursorShape::ResizeAcross => 4,
            CursorShape::ResizeUpDown => 5,
        }
    }
}

/// The shape over a view with the W/L tool `tool_on`, while the drag
/// `drag` (the kind of action it gives) is under way there, if any, with
/// the pointer over `over` (or pressed on it, for a drag).
pub fn cursor_shape(tool_on: bool, drag: Option<ActionKind>, over: Target) -> CursorShape {
    let crosshair = match over {
        Target::CrosshairCentre => Some(CursorShape::Move),
        Target::CrosshairLine(Axis::Vertical) => Some(CursorShape::ResizeAcross),
        Target::CrosshairLine(Axis::Horizontal) => Some(CursorShape::ResizeUpDown),
        Target::TiltHandle(_) => Some(CursorShape::Move),
        Target::Image => None,
    };
    match drag {
        Some(ActionKind::Pan) => CursorShape::HandClosed,
        Some(ActionKind::WindowLevel) => CursorShape::WindowLevel,
        Some(ActionKind::MoveCrosshair) => crosshair.unwrap_or(CursorShape::Move),
        Some(ActionKind::Tilt) => CursorShape::Move,
        Some(_) if tool_on => CursorShape::WindowLevel,
        Some(_) => CursorShape::Hand,
        None => match crosshair {
            Some(shape) => shape,
            None if tool_on => CursorShape::WindowLevel,
            None => CursorShape::Hand,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_hand_closes_while_panning_and_the_tool_shows_window_level() {
        let image = Target::Image;
        assert_eq!(cursor_shape(false, None, image), CursorShape::Hand);
        assert_eq!(
            cursor_shape(false, Some(ActionKind::Pan), image),
            CursorShape::HandClosed
        );
        // A right-drag zoom keeps the open hand.
        assert_eq!(
            cursor_shape(false, Some(ActionKind::Zoom), image),
            CursorShape::Hand
        );
        // Shift + drag, without the tool.
        assert_eq!(
            cursor_shape(false, Some(ActionKind::WindowLevel), image),
            CursorShape::WindowLevel
        );
        assert_eq!(cursor_shape(true, None, image), CursorShape::WindowLevel);
        // With the tool on, a middle-drag still pans.
        assert_eq!(
            cursor_shape(true, Some(ActionKind::Pan), image),
            CursorShape::HandClosed
        );
        assert_eq!(
            [
                CursorShape::Hand,
                CursorShape::HandClosed,
                CursorShape::WindowLevel,
                CursorShape::Move,
                CursorShape::ResizeAcross,
                CursorShape::ResizeUpDown,
            ]
            .map(CursorShape::index),
            [0, 1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn over_the_crosshair_the_pointer_moves_or_resizes() {
        let centre = Target::CrosshairCentre;
        let vertical = Target::CrosshairLine(Axis::Vertical);
        let horizontal = Target::CrosshairLine(Axis::Horizontal);
        assert_eq!(cursor_shape(false, None, centre), CursorShape::Move);
        assert_eq!(
            cursor_shape(false, None, vertical),
            CursorShape::ResizeAcross
        );
        assert_eq!(
            cursor_shape(true, None, horizontal),
            CursorShape::ResizeUpDown,
            "over the crosshair even with the W/L tool on"
        );
        // While dragging it, the shape it was pressed on.
        assert_eq!(
            cursor_shape(false, Some(ActionKind::MoveCrosshair), vertical),
            CursorShape::ResizeAcross
        );
        assert_eq!(
            cursor_shape(false, Some(ActionKind::MoveCrosshair), Target::Image),
            CursorShape::Move
        );
        // An oblique view's tilt handle: move, over it and dragging it.
        let handle = Target::TiltHandle(Axis::Horizontal);
        assert_eq!(cursor_shape(true, None, handle), CursorShape::Move);
        assert_eq!(
            cursor_shape(false, Some(ActionKind::Tilt), handle),
            CursorShape::Move
        );
        // A pan that started on the image keeps the closed hand over it.
        assert_eq!(
            cursor_shape(false, Some(ActionKind::Pan), centre),
            CursorShape::HandClosed
        );
    }
}
