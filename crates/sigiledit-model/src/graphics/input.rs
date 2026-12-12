// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one input layer of the 2D views (the Feature's 2D view controls):
//! raw pointer, wheel, pinch and key input in, [`Action`]s out. Views see
//! only actions, never raw input, so mouse, pen, trackpad and touch reach
//! them the same way, and the shortcut card is built from the same list
//! ([`ACTIONS`]).
//!
//! | Raw input | Action |
//! | --- | --- |
//! | Left- or middle-drag | [`Action::Pan`] |
//! | Right-drag (up = in) | [`Action::ZoomAbout`] the press point |
//! | Shift + drag (Ctrl slows it to a tenth) | [`Action::WindowLevel`] |
//! | Plain left-drag with the W/L tool on | [`Action::WindowLevel`] |
//! | Drag on the crosshair | [`Action::MoveCrosshair`] |
//! | Drag a tilt handle of an oblique view (Shift: 5° steps) | [`Action::TiltDrag`] |
//! | Double-click a tilt handle | [`Action::ResetTilt`] (by the view) |
//! | Ctrl+wheel or pinch | [`Action::ZoomAbout`] the cursor |
//! | Wheel (Shift = 5) | [`Action::Scroll`] |
//! | Double-click | [`Action::Fit`] |
//! | Plain left click | [`Action::Select`] at the click, within the hit zone |
//! | Ctrl/⌘ + click | [`Action::JumpCrosshair`] |
//! | Right-click | [`Action::OpenMenu`] |
//! | Hover; leaving the view | [`Action::ReadValue`] |
//! | Right-click while dragging, Esc | [`Action::Cancel`] |
//!
//! A press that moves less than [`CLICK_SLOP`] pixels is a click, never a
//! drag. A plain left click selects only what lies under it, so on empty
//! image it does nothing. Hit zones depend on the input: [`hit_zone_px`].
//!
//! Some actions have no handler yet (selection): they are produced here
//! all the same, and the views ignore them until the story that draws what
//! can be selected handles them, without changing this layer's shape. What
//! lies under a press ([`Target`]) is the view's to say
//! ([`super::viewer::Viewer::hit_target`]). The keys are read by
//! [`super::keymap`].

use super::view::{Point, drag_zoom_factor, wheel_zoom_factor};

/// How far a press may move, in pixels, and still be a click.
pub const CLICK_SLOP: f32 = 4.0;

/// What is pointing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    /// A mouse.
    Mouse,
    /// A pen or stylus.
    Pen,
    /// A trackpad.
    Trackpad,
    /// A finger on a touch screen.
    Touch,
}

/// How near, in pixels, a press must be to something to hit it: 6 for a
/// mouse, pen or trackpad, 20 for touch.
pub fn hit_zone_px(kind: PointerKind) -> f32 {
    match kind {
        PointerKind::Mouse | PointerKind::Pen | PointerKind::Trackpad => 6.0,
        PointerKind::Touch => 20.0,
    }
}

/// A pointer's button; a finger counts as the left button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// The left button, or a finger.
    Left,
    /// The middle button.
    Middle,
    /// The right button.
    Right,
    /// Any other.
    Other,
}

/// The modifier keys held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Ctrl.
    pub control: bool,
    /// Alt (Option).
    pub alt: bool,
    /// ⌘ on macOS, the Windows key elsewhere.
    pub meta: bool,
}

impl Modifiers {
    /// Shift alone.
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        control: false,
        alt: false,
        meta: false,
    };
    /// Ctrl alone.
    pub const CONTROL: Modifiers = Modifiers {
        shift: false,
        control: true,
        alt: false,
        meta: false,
    };

    /// Ctrl, or ⌘ on macOS.
    pub fn command(self) -> bool {
        self.control || self.meta
    }
}

/// One of the crosshair's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// The horizontal line.
    Horizontal,
    /// The vertical line.
    Vertical,
}

/// What lies under a press, as the view that drew it knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// The image, or nothing the view drew.
    #[default]
    Image,
    /// The crosshair's centre: dragging moves both lines.
    CrosshairCentre,
    /// One line of the crosshair: dragging moves that line.
    CrosshairLine(Axis),
    /// The tilt handle on one line of an oblique view's crosshair (11.3):
    /// dragging it round the crosshair's centre tilts the plane.
    TiltHandle(Axis),
}

/// A key the input layer reads itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Esc: cancels a drag.
    Escape,
    /// Any other key, for the key map to read.
    Other,
}

/// Raw input to one view, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RawInput {
    /// A button pressed, or a finger put down.
    Down {
        /// Where.
        at: Point,
        /// What is pointing.
        kind: PointerKind,
        /// The button.
        button: Button,
        /// The modifiers held.
        modifiers: Modifiers,
        /// What lies under it.
        target: Target,
    },
    /// The pointer moved, pressed or not.
    Move {
        /// Where to.
        at: Point,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// A button released, or a finger lifted.
    Up {
        /// Where.
        at: Point,
        /// The button.
        button: Button,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// A double-click or double-tap.
    DoubleClick {
        /// Where.
        at: Point,
    },
    /// The wheel turned, in notches: `dy` up (away) and `dx` right are
    /// positive; a trackpad gives parts of a notch.
    Wheel {
        /// Where the pointer is.
        at: Point,
        /// Rightwards.
        dx: f32,
        /// Upwards.
        dy: f32,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// A pinch, by `factor` since the last.
    Pinch {
        /// Its centre.
        at: Point,
        /// Above 1 spreads (zooms in).
        factor: f32,
    },
    /// A key pressed while the view has focus.
    Key {
        /// Which.
        key: Key,
    },
    /// The system took the pointer away mid-press.
    Interrupted,
    /// The pointer left the view.
    Leave,
}

/// What a view is asked to do: the Feature's whole 2D action table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Move the image by `dx`, `dy` screen pixels.
    Pan {
        /// Rightwards.
        dx: f32,
        /// Downwards.
        dy: f32,
    },
    /// Zoom by `factor`, keeping the image point under `anchor` fixed.
    ZoomAbout {
        /// The point that stays put.
        anchor: Point,
        /// Above 1 zooms in.
        factor: f32,
    },
    /// Fit the image in the view.
    Fit,
    /// Step `slices` slices: positive is the next.
    Scroll {
        /// How many, and which way.
        slices: i32,
    },
    /// Change window/level by a drag of `dx`, `dy` screen pixels: right is
    /// wider, up (negative `dy`) a higher level.
    WindowLevel {
        /// Rightwards.
        dx: f32,
        /// Downwards.
        dy: f32,
        /// Ctrl held: a tenth of the speed.
        slow: bool,
    },
    /// Move the crosshair by `dx`, `dy` screen pixels; only along `axis`
    /// when one line is dragged.
    MoveCrosshair {
        /// Rightwards.
        dx: f32,
        /// Downwards.
        dy: f32,
        /// The line dragged, or `None` for both.
        axis: Option<Axis>,
    },
    /// Put the crosshair at `at`.
    JumpCrosshair {
        /// Where.
        at: Point,
    },
    /// Select what lies within `radius` pixels of `at`, if anything.
    Select {
        /// Where.
        at: Point,
        /// The hit zone.
        radius: f32,
    },
    /// Show the values under `at`; `None` when the pointer left the view.
    ReadValue {
        /// Where, if in the view.
        at: Option<Point>,
    },
    /// Open the context menu at `at`.
    OpenMenu {
        /// Where.
        at: Point,
    },
    /// Undo the drag under way.
    Cancel,
    /// Make another view active: `step` views on.
    ActiveView {
        /// Forwards when positive.
        step: i32,
    },
    /// Open the shortcut card.
    ShowShortcuts,
    /// Tilt the oblique view's plane by `about_right` and `about_down`
    /// degrees more (11.3; Ctrl/⌘ + arrows). Nothing without an oblique
    /// view.
    Tilt {
        /// About the view's horizontal axis.
        about_right: f64,
        /// About its vertical axis.
        about_down: f64,
    },
    /// Set the oblique view's tilt (its angle fields).
    SetTilt {
        /// About the view's horizontal axis, in degrees.
        about_right: f64,
        /// About its vertical axis, in degrees.
        about_down: f64,
    },
    /// A tilt handle dragged from `from` to `to`, in the view's pixels: the
    /// plane tilts, from where it was at the press, by the angle the handle
    /// turned round the crosshair's centre; to whole 5° with `snap`.
    TiltDrag {
        /// The line whose handle it is: the horizontal line's tilts about
        /// the view's vertical axis, the vertical line's about its
        /// horizontal one.
        axis: Axis,
        /// Where the press was.
        from: Point,
        /// Where the pointer is.
        to: Point,
        /// Shift held: whole 5° steps.
        snap: bool,
    },
    /// Put the oblique view's plane back level: R, or a double-click on a
    /// tilt handle.
    ResetTilt,
}

/// The kinds of [`Action`], each a row of [`ACTIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// [`Action::Pan`].
    Pan,
    /// [`Action::ZoomAbout`].
    Zoom,
    /// [`Action::Fit`].
    Fit,
    /// [`Action::Scroll`].
    Scroll,
    /// [`Action::WindowLevel`].
    WindowLevel,
    /// [`Action::MoveCrosshair`].
    MoveCrosshair,
    /// [`Action::JumpCrosshair`].
    JumpCrosshair,
    /// [`Action::Select`].
    Select,
    /// [`Action::ReadValue`].
    ReadValue,
    /// [`Action::OpenMenu`].
    OpenMenu,
    /// [`Action::Cancel`].
    Cancel,
    /// [`Action::ActiveView`].
    ActiveView,
    /// [`Action::ShowShortcuts`].
    ShowShortcuts,
    /// [`Action::Tilt`], [`Action::SetTilt`] and [`Action::TiltDrag`].
    Tilt,
    /// [`Action::ResetTilt`].
    ResetTilt,
}

impl Action {
    /// Its kind.
    pub fn kind(&self) -> ActionKind {
        match self {
            Action::Pan { .. } => ActionKind::Pan,
            Action::ZoomAbout { .. } => ActionKind::Zoom,
            Action::Fit => ActionKind::Fit,
            Action::Scroll { .. } => ActionKind::Scroll,
            Action::WindowLevel { .. } => ActionKind::WindowLevel,
            Action::MoveCrosshair { .. } => ActionKind::MoveCrosshair,
            Action::JumpCrosshair { .. } => ActionKind::JumpCrosshair,
            Action::Select { .. } => ActionKind::Select,
            Action::ReadValue { .. } => ActionKind::ReadValue,
            Action::OpenMenu { .. } => ActionKind::OpenMenu,
            Action::Cancel => ActionKind::Cancel,
            Action::ActiveView { .. } => ActionKind::ActiveView,
            Action::ShowShortcuts => ActionKind::ShowShortcuts,
            Action::Tilt { .. } | Action::SetTilt { .. } | Action::TiltDrag { .. } => {
                ActionKind::Tilt
            }
            Action::ResetTilt => ActionKind::ResetTilt,
        }
    }
}

/// One row of the action table: an action and how each kind of input
/// gives it. The shortcut card is built from these, never written twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionSpec {
    /// The action.
    pub kind: ActionKind,
    /// Its name, such as *Pan*.
    pub name: &'static str,
    /// With a mouse or trackpad.
    pub mouse: &'static str,
    /// With keys, or on screen.
    pub keys: &'static str,
    /// With touch.
    pub touch: &'static str,
}

/// The Feature's 2D action table, in its order.
pub const ACTIONS: &[ActionSpec] = &[
    ActionSpec {
        kind: ActionKind::Pan,
        name: "Pan",
        mouse: "Left-drag; middle-drag",
        keys: "Shift + arrows (10% of view)",
        touch: "1-finger drag",
    },
    ActionSpec {
        kind: ActionKind::Zoom,
        name: "Zoom",
        mouse: "Right-drag up = in, anchored at the press point; Ctrl+wheel or pinch, anchored at the cursor",
        keys: "Z in, X out (at the cursor, else the centre); toolbar + −",
        touch: "Pinch",
    },
    ActionSpec {
        kind: ActionKind::Fit,
        name: "Fit",
        mouse: "Double-click",
        keys: "F; toolbar Fit",
        touch: "Double-tap",
    },
    ActionSpec {
        kind: ActionKind::Scroll,
        name: "Scroll slices",
        mouse: "Wheel (Shift = 5)",
        keys: "A / D (Shift = 5); ↑ ↓, Page Up / Down, Home / End; slider",
        touch: "2-finger drag",
    },
    ActionSpec {
        kind: ActionKind::WindowLevel,
        name: "Window/level",
        mouse: "Shift + drag; drag with the W/L tool on",
        keys: "1–5 presets, 0 = from file; W = W/L tool; click the readout to type",
        touch: "Drag with the W/L tool on",
    },
    ActionSpec {
        kind: ActionKind::MoveCrosshair,
        name: "Move crosshair",
        mouse: "Drag its centre (both lines) or one line (that axis)",
        keys: "Alt + arrows (1 voxel; Shift = 10)",
        touch: "Same, larger hit zone",
    },
    ActionSpec {
        kind: ActionKind::JumpCrosshair,
        name: "Jump crosshair",
        mouse: "Ctrl/⌘ + click; context menu",
        keys: "C (to the cursor)",
        touch: "Press and hold › menu",
    },
    ActionSpec {
        kind: ActionKind::Select,
        name: "Select object",
        mouse: "Click a contour or dose line",
        keys: "[ ] cycle objects at the cursor; Linked tags",
        touch: "Tap",
    },
    ActionSpec {
        kind: ActionKind::ReadValue,
        name: "Read value",
        mouse: "Hover",
        keys: "Readout + status bar",
        touch: "Press and hold",
    },
    ActionSpec {
        kind: ActionKind::OpenMenu,
        name: "Context menu",
        mouse: "Right-click",
        keys: "⋯ toolbar button",
        touch: "Press and hold",
    },
    ActionSpec {
        kind: ActionKind::Cancel,
        name: "Cancel a drag",
        mouse: "Right-click while dragging",
        keys: "Esc",
        touch: "Second-finger tap",
    },
    ActionSpec {
        kind: ActionKind::ActiveView,
        name: "Active view",
        mouse: "Click in it",
        keys: "Tab; Q / E previous / next",
        touch: "Tap",
    },
    ActionSpec {
        kind: ActionKind::ShowShortcuts,
        name: "Shortcut card",
        mouse: "? button",
        keys: "? or H",
        touch: "? button",
    },
    ActionSpec {
        kind: ActionKind::Tilt,
        name: "Tilt oblique view",
        mouse: "Drag a handle on a crosshair line (Shift: 5° steps); angle fields",
        keys: "Ctrl/⌘ + arrows (1°; Shift: 5°); angle fields",
        touch: "Drag a handle",
    },
    ActionSpec {
        kind: ActionKind::ResetTilt,
        name: "Reset tilt",
        mouse: "Double-click a handle",
        keys: "R",
        touch: "Double-tap a handle",
    },
];

/// What a press, while it lasts, does once it moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Pan,
    Zoom,
    WindowLevel,
    Crosshair(Option<Axis>),
    Tilt(Axis),
}

/// A press under way.
#[derive(Clone, Copy, Debug)]
struct Press {
    start: Point,
    last: Point,
    kind: PointerKind,
    button: Button,
    modifiers: Modifiers,
    target: Target,
    /// `None` until it moves past [`CLICK_SLOP`]: a click so far.
    drag: Option<Drag>,
    cancelled: bool,
}

impl Drag {
    /// The kind of action it gives.
    fn kind(self) -> ActionKind {
        match self {
            Drag::Pan => ActionKind::Pan,
            Drag::Zoom => ActionKind::Zoom,
            Drag::WindowLevel => ActionKind::WindowLevel,
            Drag::Crosshair(_) => ActionKind::MoveCrosshair,
            Drag::Tilt(_) => ActionKind::Tilt,
        }
    }
}

impl Press {
    /// What this press does as a drag, with the W/L tool `wl_tool`.
    fn drag(&self, wl_tool: bool) -> Option<Drag> {
        match self.target {
            Target::CrosshairCentre => return Some(Drag::Crosshair(None)),
            Target::CrosshairLine(axis) => return Some(Drag::Crosshair(Some(axis))),
            Target::TiltHandle(axis) => return Some(Drag::Tilt(axis)),
            Target::Image => {}
        }
        if self.modifiers.shift || (wl_tool && self.button == Button::Left) {
            return Some(Drag::WindowLevel);
        }
        match self.button {
            Button::Left | Button::Middle => Some(Drag::Pan),
            Button::Right => Some(Drag::Zoom),
            Button::Other => None,
        }
    }
}

/// Turns one view's raw input into [`Action`]s, remembering the press
/// under way, the parts of a wheel notch not yet scrolled, and whether the
/// W/L tool is on.
#[derive(Clone, Debug, Default)]
pub struct Recognizer {
    press: Option<Press>,
    wheel_rest: f32,
    wl_tool: bool,
}

impl Recognizer {
    /// A recognizer with no press under way.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a drag is under way.
    pub fn dragging(&self) -> bool {
        self.drag_kind().is_some()
    }

    /// Whether a button is down, dragging or not yet.
    pub fn pressed(&self) -> bool {
        self.press.is_some()
    }

    /// The kind of action the drag under way gives, if one is.
    pub fn drag_kind(&self) -> Option<ActionKind> {
        let press = self.press.filter(|press| !press.cancelled)?;
        press.drag.map(Drag::kind)
    }

    /// Turns the W/L tool on or off: with it on, a plain left-drag on the
    /// image changes window/level in place of panning. A press under way
    /// keeps what it started as.
    pub fn set_window_level_tool(&mut self, on: bool) {
        self.wl_tool = on;
    }

    /// Whether the W/L tool is on.
    pub fn window_level_tool(&self) -> bool {
        self.wl_tool
    }

    /// The actions `input` gives, in order; often none.
    pub fn feed(&mut self, input: RawInput) -> Vec<Action> {
        match input {
            RawInput::Down {
                at,
                kind,
                button,
                modifiers,
                target,
            } => self.down(at, kind, button, modifiers, target),
            RawInput::Move { at, modifiers } => self.moved(at, modifiers),
            RawInput::Up {
                at,
                button,
                modifiers,
            } => self.up(at, button, modifiers),
            RawInput::DoubleClick { .. } => vec![Action::Fit],
            RawInput::Wheel {
                at,
                dx,
                dy,
                modifiers,
            } => self.wheel(at, dx, dy, modifiers),
            RawInput::Pinch { at, factor } if factor.is_finite() && factor > 0.0 => {
                vec![Action::ZoomAbout { anchor: at, factor }]
            }
            RawInput::Pinch { .. } => Vec::new(),
            RawInput::Key { key: Key::Escape } | RawInput::Interrupted => self.cancel(),
            RawInput::Key { key: Key::Other } => Vec::new(),
            RawInput::Leave => vec![Action::ReadValue { at: None }],
        }
    }

    fn down(
        &mut self,
        at: Point,
        kind: PointerKind,
        button: Button,
        modifiers: Modifiers,
        target: Target,
    ) -> Vec<Action> {
        if let Some(press) = &mut self.press {
            // A second button during a press: a right-click cancels a
            // drag; anything else is ignored.
            if button == Button::Right && press.drag.is_some() && !press.cancelled {
                press.cancelled = true;
                return vec![Action::Cancel];
            }
            return Vec::new();
        }
        self.press = Some(Press {
            start: at,
            last: at,
            kind,
            button,
            modifiers,
            target,
            drag: None,
            cancelled: false,
        });
        Vec::new()
    }

    fn moved(&mut self, at: Point, modifiers: Modifiers) -> Vec<Action> {
        let Some(press) = &mut self.press else {
            return vec![Action::ReadValue { at: Some(at) }];
        };
        if press.cancelled {
            return Vec::new();
        }
        let drag = match press.drag {
            Some(drag) => drag,
            None => {
                if press.start.distance(at) < CLICK_SLOP {
                    return Vec::new();
                }
                let Some(drag) = press.drag(self.wl_tool) else {
                    return Vec::new();
                };
                press.drag = Some(drag);
                drag
            }
        };
        let (dx, dy) = (at.x - press.last.x, at.y - press.last.y);
        press.last = at;
        vec![match drag {
            Drag::Pan => Action::Pan { dx, dy },
            Drag::Zoom => Action::ZoomAbout {
                anchor: press.start,
                factor: drag_zoom_factor(dy),
            },
            Drag::WindowLevel => Action::WindowLevel {
                dx,
                dy,
                slow: modifiers.control,
            },
            Drag::Crosshair(axis) => Action::MoveCrosshair { dx, dy, axis },
            Drag::Tilt(axis) => Action::TiltDrag {
                axis,
                from: press.start,
                to: at,
                snap: modifiers.shift,
            },
        }]
    }

    fn up(&mut self, at: Point, button: Button, modifiers: Modifiers) -> Vec<Action> {
        let Some(press) = self.press else {
            return Vec::new();
        };
        if press.button != button {
            return Vec::new();
        }
        self.press = None;
        if press.cancelled || press.drag.is_some() {
            return Vec::new();
        }
        match press.button {
            Button::Left if modifiers.command() || press.modifiers.command() => {
                vec![Action::JumpCrosshair { at }]
            }
            Button::Left => vec![Action::Select {
                at,
                radius: hit_zone_px(press.kind),
            }],
            Button::Right => vec![Action::OpenMenu { at }],
            Button::Middle | Button::Other => Vec::new(),
        }
    }

    fn wheel(&mut self, at: Point, dx: f32, dy: f32, modifiers: Modifiers) -> Vec<Action> {
        // Some systems turn Shift + wheel into a sideways scroll.
        let notches = if dy == 0.0 { dx } else { dy };
        if !notches.is_finite() || notches == 0.0 {
            return Vec::new();
        }
        if modifiers.command() {
            return vec![Action::ZoomAbout {
                anchor: at,
                factor: wheel_zoom_factor(notches),
            }];
        }
        // Down (towards the user) is the next slice.
        self.wheel_rest -= notches;
        let whole = self.wheel_rest.trunc();
        self.wheel_rest -= whole;
        if whole == 0.0 {
            return Vec::new();
        }
        let step = if modifiers.shift { 5 } else { 1 };
        vec![Action::Scroll {
            slices: whole as i32 * step,
        }]
    }

    fn cancel(&mut self) -> Vec<Action> {
        match &mut self.press {
            Some(press) if press.drag.is_some() && !press.cancelled => {
                press.cancelled = true;
                vec![Action::Cancel]
            }
            _ => Vec::new(),
        }
    }
}

/// What lies under a press in the 3D view (SE-76), as the view knows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Target3d {
    /// The scene, or nothing the view drew.
    #[default]
    Scene,
    /// The orientation figure: dragging orbits, a click picks a view, a
    /// double-click resets.
    Figure,
    /// The ring round the figure, centred at `centre`: dragging rolls.
    Ring {
        /// The ring's centre, in the view's pixels.
        centre: Point,
    },
}

/// What the 3D view is asked to do: the Feature's 3D view controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action3d {
    /// Move the scene by `dx`, `dy` pixels.
    Pan {
        /// Rightwards.
        dx: f32,
        /// Downwards.
        dy: f32,
    },
    /// Turn the patient `across` degrees about the view's down axis and
    /// `up` degrees about its right axis.
    Orbit {
        /// Its front to the right, when positive.
        across: f64,
        /// Its front upwards, when positive.
        up: f64,
    },
    /// Turn the view `degrees` about its depth: clockwise when positive.
    Roll {
        /// How far.
        degrees: f64,
    },
    /// Zoom by `factor`, keeping the point under `anchor` where it is.
    Zoom {
        /// The point that stays put.
        anchor: Point,
        /// Above 1 zooms in.
        factor: f32,
    },
    /// Move the slab `notches` steps deeper (negative: nearer).
    MoveSlab {
        /// How many steps, and which way.
        notches: i32,
    },
    /// Change the 3D view's own window/level by a drag of `dx`, `dy`.
    WindowLevel {
        /// Rightwards: wider.
        dx: f32,
        /// Downwards: a lower level.
        dy: f32,
        /// Ctrl held: a tenth of the speed.
        slow: bool,
    },
    /// Fit the volume in the view.
    Fit,
    /// Show the standard view the figure was clicked for, at `at`.
    PickView {
        /// Where the click was.
        at: Point,
    },
    /// Show the next standard view (V).
    NextView,
    /// Back to the anterior view, fitted.
    Reset,
    /// The next mode: MIP, MinIP, Average (M).
    NextMode,
    /// Put the crosshair on the voxel that gave the pixel at `at`.
    JumpCrosshair {
        /// Where.
        at: Point,
    },
    /// Show the value of the pixel under `at` and its voxel; `None` when the
    /// pointer left the view.
    ReadValue {
        /// Where, if in the view.
        at: Option<Point>,
    },
    /// Undo the drag under way, or with none, nothing.
    Cancel,
    /// Open the shortcut card.
    ShowShortcuts,
}

/// The kinds of the 3D view's actions, each a row of [`ACTIONS_3D`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKind3d {
    /// [`Action3d::Pan`].
    Pan,
    /// [`Action3d::Orbit`].
    Orbit,
    /// [`Action3d::Roll`].
    Roll,
    /// [`Action3d::Zoom`].
    Zoom,
    /// [`Action3d::MoveSlab`], and the toolbar's slab thickness.
    Slab,
    /// [`Action3d::Fit`].
    Fit,
    /// [`Action3d::PickView`] and [`Action3d::NextView`].
    StandardView,
    /// [`Action3d::Reset`].
    Reset,
    /// [`Action3d::NextMode`].
    Mode,
    /// [`Action3d::WindowLevel`].
    WindowLevel,
    /// [`Action3d::JumpCrosshair`].
    JumpCrosshair,
    /// [`Action3d::ReadValue`].
    ReadValue,
    /// [`Action3d::Cancel`].
    Cancel,
    /// [`Action3d::ShowShortcuts`].
    ShowShortcuts,
}

impl Action3d {
    /// Its kind.
    pub fn kind(&self) -> ActionKind3d {
        match self {
            Action3d::Pan { .. } => ActionKind3d::Pan,
            Action3d::Orbit { .. } => ActionKind3d::Orbit,
            Action3d::Roll { .. } => ActionKind3d::Roll,
            Action3d::Zoom { .. } => ActionKind3d::Zoom,
            Action3d::MoveSlab { .. } => ActionKind3d::Slab,
            Action3d::WindowLevel { .. } => ActionKind3d::WindowLevel,
            Action3d::Fit => ActionKind3d::Fit,
            Action3d::PickView { .. } | Action3d::NextView => ActionKind3d::StandardView,
            Action3d::Reset => ActionKind3d::Reset,
            Action3d::NextMode => ActionKind3d::Mode,
            Action3d::JumpCrosshair { .. } => ActionKind3d::JumpCrosshair,
            Action3d::ReadValue { .. } => ActionKind3d::ReadValue,
            Action3d::Cancel => ActionKind3d::Cancel,
            Action3d::ShowShortcuts => ActionKind3d::ShowShortcuts,
        }
    }
}

/// One row of the 3D view's action table: as [`ActionSpec`], for the 3D
/// view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionSpec3d {
    /// The action.
    pub kind: ActionKind3d,
    /// Its name.
    pub name: &'static str,
    /// With a mouse or trackpad.
    pub mouse: &'static str,
    /// With keys, or on screen.
    pub keys: &'static str,
    /// With touch.
    pub touch: &'static str,
}

/// The Feature's 3D action table, in its order. Every action has a
/// toolbar button or menu row, so none needs hover, a modifier key or a
/// right button alone.
pub const ACTIONS_3D: &[ActionSpec3d] = &[
    ActionSpec3d {
        kind: ActionKind3d::Pan,
        name: "Pan",
        mouse: "Left-drag; middle-drag",
        keys: "Shift + arrows (10% of view)",
        touch: "1-finger drag",
    },
    ActionSpec3d {
        kind: ActionKind3d::Orbit,
        name: "Orbit",
        mouse: "Drag the figure; Alt + left-drag",
        keys: "Ctrl/⌘ + arrows (1°; Shift: 5°); ⋯ menu",
        touch: "Drag the figure",
    },
    ActionSpec3d {
        kind: ActionKind3d::Roll,
        name: "Roll",
        mouse: "Drag the ring round the figure",
        keys: "Ctrl/⌘ + Alt + ← → (1°; Shift: 5°); ⋯ menu",
        touch: "Drag the ring",
    },
    ActionSpec3d {
        kind: ActionKind3d::Zoom,
        name: "Zoom",
        mouse: "Right-drag up = in; Ctrl+wheel or pinch",
        keys: "Z in, X out; ⋯ menu",
        touch: "Pinch",
    },
    ActionSpec3d {
        kind: ActionKind3d::Slab,
        name: "Move slab",
        mouse: "Wheel (Shift = 5); nothing at Full",
        keys: "A / D (Shift = 5); toolbar sets the thickness",
        touch: "Toolbar thickness",
    },
    ActionSpec3d {
        kind: ActionKind3d::Fit,
        name: "Fit",
        mouse: "Double-click",
        keys: "F; toolbar Fit",
        touch: "Double-tap",
    },
    ActionSpec3d {
        kind: ActionKind3d::StandardView,
        name: "Standard view",
        mouse: "Click the figure on the side to view",
        keys: "V cycles; ⋯ menu",
        touch: "Tap the figure",
    },
    ActionSpec3d {
        kind: ActionKind3d::Reset,
        name: "Reset to anterior",
        mouse: "Double-click the figure",
        keys: "R; ⋯ menu",
        touch: "Double-tap the figure",
    },
    ActionSpec3d {
        kind: ActionKind3d::Mode,
        name: "MIP / MinIP / Average",
        mouse: "Toolbar mode button",
        keys: "M cycles",
        touch: "Toolbar mode button",
    },
    ActionSpec3d {
        kind: ActionKind3d::WindowLevel,
        name: "Window/level (3D's own)",
        mouse: "Shift + drag",
        keys: "1–5 presets, 0 = from file",
        touch: "Presets",
    },
    ActionSpec3d {
        kind: ActionKind3d::JumpCrosshair,
        name: "Jump crosshair",
        mouse: "Ctrl/⌘ + click: to the voxel that gave the pixel",
        keys: "Ctrl/⌘ + click",
        touch: "—",
    },
    ActionSpec3d {
        kind: ActionKind3d::ReadValue,
        name: "Read value",
        mouse: "Hover: the pixel's value and its voxel",
        keys: "Readout",
        touch: "Press and hold",
    },
    ActionSpec3d {
        kind: ActionKind3d::Cancel,
        name: "Cancel",
        mouse: "Right-click",
        keys: "Esc",
        touch: "Second-finger tap",
    },
    ActionSpec3d {
        kind: ActionKind3d::ShowShortcuts,
        name: "Shortcut card",
        mouse: "? button",
        keys: "? or H",
        touch: "? button",
    },
];

/// What a 3D press, while it lasts, does once it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag3d {
    Pan,
    Orbit,
    Roll(Point),
    Zoom,
    WindowLevel,
}

/// A 3D press under way.
#[derive(Clone, Copy, Debug)]
struct Press3d {
    start: Point,
    last: Point,
    button: Button,
    modifiers: Modifiers,
    target: Target3d,
    drag: Option<Drag3d>,
    cancelled: bool,
}

impl Press3d {
    /// What this press does as a drag.
    fn drag(&self) -> Option<Drag3d> {
        match (self.target, self.button) {
            (Target3d::Figure, Button::Left) => return Some(Drag3d::Orbit),
            (Target3d::Ring { centre }, Button::Left) => return Some(Drag3d::Roll(centre)),
            _ => {}
        }
        if self.modifiers.shift {
            return Some(Drag3d::WindowLevel);
        }
        match self.button {
            Button::Left if self.modifiers.alt => Some(Drag3d::Orbit),
            Button::Left | Button::Middle => Some(Drag3d::Pan),
            Button::Right => Some(Drag3d::Zoom),
            Button::Other => None,
        }
    }
}

/// The 3D view's turn of a drag: degrees per pixel dragged.
pub const ORBIT_DEGREES_PER_PX: f64 = 0.5;

/// Turns the 3D view's raw input into [`Action3d`]s, as [`Recognizer`]
/// does for a 2D view: the press under way and the parts of a wheel notch
/// not yet used.
#[derive(Clone, Debug, Default)]
pub struct Recognizer3d {
    press: Option<Press3d>,
    wheel_rest: f32,
}

impl Recognizer3d {
    /// No press under way.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a drag is under way.
    pub fn dragging(&self) -> bool {
        self.press
            .is_some_and(|press| press.drag.is_some() && !press.cancelled)
    }

    /// The actions `input` gives, `target` being what lies under it: for a
    /// press, what it took; for a double-click, what it was on.
    pub fn feed(&mut self, input: RawInput, target: Target3d) -> Vec<Action3d> {
        match input {
            RawInput::Down {
                at,
                button,
                modifiers,
                ..
            } => {
                if let Some(press) = &mut self.press {
                    if button == Button::Right && press.drag.is_some() && !press.cancelled {
                        press.cancelled = true;
                        return vec![Action3d::Cancel];
                    }
                    return Vec::new();
                }
                self.press = Some(Press3d {
                    start: at,
                    last: at,
                    button,
                    modifiers,
                    target,
                    drag: None,
                    cancelled: false,
                });
                Vec::new()
            }
            RawInput::Move { at, modifiers } => self.moved(at, modifiers),
            RawInput::Up {
                at,
                button,
                modifiers,
            } => self.up(at, button, modifiers),
            RawInput::DoubleClick { .. } => match target {
                Target3d::Figure => vec![Action3d::Reset],
                _ => vec![Action3d::Fit],
            },
            RawInput::Wheel {
                at,
                dx,
                dy,
                modifiers,
            } => self.wheel(at, dx, dy, modifiers),
            RawInput::Pinch { at, factor } if factor.is_finite() && factor > 0.0 => {
                vec![Action3d::Zoom { anchor: at, factor }]
            }
            RawInput::Pinch { .. } | RawInput::Key { key: Key::Other } => Vec::new(),
            RawInput::Key { key: Key::Escape } | RawInput::Interrupted => self.cancel(),
            RawInput::Leave => vec![Action3d::ReadValue { at: None }],
        }
    }

    fn moved(&mut self, at: Point, modifiers: Modifiers) -> Vec<Action3d> {
        let Some(press) = &mut self.press else {
            return vec![Action3d::ReadValue { at: Some(at) }];
        };
        if press.cancelled {
            return Vec::new();
        }
        let drag = match press.drag {
            Some(drag) => drag,
            None => {
                if press.start.distance(at) < CLICK_SLOP {
                    return Vec::new();
                }
                let Some(drag) = press.drag() else {
                    return Vec::new();
                };
                press.drag = Some(drag);
                drag
            }
        };
        let last = press.last;
        let (dx, dy) = (at.x - last.x, at.y - last.y);
        press.last = at;
        vec![match drag {
            Drag3d::Pan => Action3d::Pan { dx, dy },
            Drag3d::Orbit => Action3d::Orbit {
                across: f64::from(dx) * ORBIT_DEGREES_PER_PX,
                up: -f64::from(dy) * ORBIT_DEGREES_PER_PX,
            },
            Drag3d::Roll(centre) => {
                let angle = |p: Point| f64::from(p.y - centre.y).atan2(f64::from(p.x - centre.x));
                let mut turned = (angle(at) - angle(last)).to_degrees();
                if turned > 180.0 {
                    turned -= 360.0;
                } else if turned < -180.0 {
                    turned += 360.0;
                }
                Action3d::Roll { degrees: turned }
            }
            Drag3d::Zoom => Action3d::Zoom {
                anchor: press.start,
                factor: drag_zoom_factor(dy),
            },
            Drag3d::WindowLevel => Action3d::WindowLevel {
                dx,
                dy,
                slow: modifiers.control,
            },
        }]
    }

    fn up(&mut self, at: Point, button: Button, modifiers: Modifiers) -> Vec<Action3d> {
        let Some(press) = self.press else {
            return Vec::new();
        };
        if press.button != button {
            return Vec::new();
        }
        self.press = None;
        if press.cancelled || press.drag.is_some() {
            return Vec::new();
        }
        match (press.button, press.target) {
            (Button::Left, _) if modifiers.command() || press.modifiers.command() => {
                vec![Action3d::JumpCrosshair { at }]
            }
            (Button::Left, Target3d::Figure) => vec![Action3d::PickView { at }],
            (Button::Right, _) => vec![Action3d::Cancel],
            _ => Vec::new(),
        }
    }

    fn wheel(&mut self, at: Point, dx: f32, dy: f32, modifiers: Modifiers) -> Vec<Action3d> {
        let notches = if dy == 0.0 { dx } else { dy };
        if !notches.is_finite() || notches == 0.0 {
            return Vec::new();
        }
        if modifiers.command() {
            return vec![Action3d::Zoom {
                anchor: at,
                factor: wheel_zoom_factor(notches),
            }];
        }
        // Down (towards the user) moves the slab deeper.
        self.wheel_rest -= notches;
        let whole = self.wheel_rest.trunc();
        self.wheel_rest -= whole;
        if whole == 0.0 {
            return Vec::new();
        }
        let step = if modifiers.shift { 5 } else { 1 };
        vec![Action3d::MoveSlab {
            notches: whole as i32 * step,
        }]
    }

    fn cancel(&mut self) -> Vec<Action3d> {
        match &mut self.press {
            Some(press) if press.drag.is_some() && !press.cancelled => {
                press.cancelled = true;
                vec![Action3d::Cancel]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: Point = Point::new(100.0, 100.0);

    fn down(button: Button, modifiers: Modifiers) -> RawInput {
        RawInput::Down {
            at: ORIGIN,
            kind: PointerKind::Mouse,
            button,
            modifiers,
            target: Target::Image,
        }
    }

    fn to(x: f32, y: f32) -> RawInput {
        RawInput::Move {
            at: Point::new(x, y),
            modifiers: Modifiers::default(),
        }
    }

    fn up(button: Button, x: f32, y: f32) -> RawInput {
        RawInput::Up {
            at: Point::new(x, y),
            button,
            modifiers: Modifiers::default(),
        }
    }

    /// Every action a press of `button`, moves to each point, and the
    /// release at the last give.
    fn gesture(button: Button, modifiers: Modifiers, path: &[(f32, f32)]) -> Vec<Action> {
        let mut recognizer = Recognizer::new();
        let mut actions = recognizer.feed(down(button, modifiers));
        for &(x, y) in path {
            actions.extend(recognizer.feed(to(x, y)));
        }
        let (x, y) = path.last().copied().unwrap_or((ORIGIN.x, ORIGIN.y));
        actions.extend(recognizer.feed(up(button, x, y)));
        actions
    }

    #[test]
    fn left_and_middle_drags_pan_from_where_the_press_started() {
        for button in [Button::Left, Button::Middle] {
            assert_eq!(
                gesture(
                    button,
                    Modifiers::default(),
                    &[(110.0, 100.0), (115.0, 90.0)]
                ),
                [
                    Action::Pan { dx: 10.0, dy: 0.0 },
                    Action::Pan { dx: 5.0, dy: -10.0 }
                ]
            );
        }
    }

    #[test]
    fn under_4_pixels_is_a_click_and_a_plain_left_click_only_selects() {
        // 3.9 px: a click, which selects at the point (on empty image the
        // view finds nothing, so nothing happens).
        assert_eq!(
            gesture(Button::Left, Modifiers::default(), &[(103.9, 100.0)]),
            [Action::Select {
                at: Point::new(103.9, 100.0),
                radius: 6.0
            }]
        );
        // 4 px: a drag, and no click.
        assert_eq!(
            gesture(Button::Left, Modifiers::default(), &[(104.0, 100.0)]),
            [Action::Pan { dx: 4.0, dy: 0.0 }]
        );
        // Back and forth within the slop stays a click.
        let actions = gesture(
            Button::Left,
            Modifiers::default(),
            &[(102.0, 102.0), (99.0, 98.0)],
        );
        assert!(matches!(actions[..], [Action::Select { .. }]));
    }

    #[test]
    fn hit_zones_are_6_pixels_for_pointers_and_20_for_touch() {
        assert_eq!(hit_zone_px(PointerKind::Mouse), 6.0);
        assert_eq!(hit_zone_px(PointerKind::Pen), 6.0);
        assert_eq!(hit_zone_px(PointerKind::Trackpad), 6.0);
        assert_eq!(hit_zone_px(PointerKind::Touch), 20.0);
        let mut recognizer = Recognizer::new();
        recognizer.feed(RawInput::Down {
            at: ORIGIN,
            kind: PointerKind::Touch,
            button: Button::Left,
            modifiers: Modifiers::default(),
            target: Target::Image,
        });
        assert_eq!(
            recognizer.feed(up(Button::Left, 100.0, 100.0)),
            [Action::Select {
                at: ORIGIN,
                radius: 20.0
            }]
        );
    }

    #[test]
    fn right_drag_zooms_about_the_press_point_up_is_in() {
        let actions = gesture(Button::Right, Modifiers::default(), &[(100.0, -100.0)]);
        let [Action::ZoomAbout { anchor, factor }] = actions[..] else {
            panic!("{actions:?}");
        };
        assert_eq!(anchor, ORIGIN);
        assert!((factor - 2.0).abs() < 1e-5, "200 px up doubles");
        let actions = gesture(Button::Right, Modifiers::default(), &[(100.0, 300.0)]);
        let [Action::ZoomAbout { factor, .. }] = actions[..] else {
            panic!("{actions:?}");
        };
        assert!((factor - 0.5).abs() < 1e-5, "200 px down halves");
    }

    #[test]
    fn shift_drag_changes_window_level_and_ctrl_slows_it() {
        assert_eq!(
            gesture(Button::Left, Modifiers::SHIFT, &[(120.0, 90.0)]),
            [Action::WindowLevel {
                dx: 20.0,
                dy: -10.0,
                slow: false
            }]
        );
        let mut recognizer = Recognizer::new();
        recognizer.feed(down(Button::Left, Modifiers::SHIFT));
        let slow = recognizer.feed(RawInput::Move {
            at: Point::new(110.0, 100.0),
            modifiers: Modifiers {
                shift: true,
                control: true,
                ..Modifiers::default()
            },
        });
        assert_eq!(
            slow,
            [Action::WindowLevel {
                dx: 10.0,
                dy: 0.0,
                slow: true
            }]
        );
    }

    #[test]
    fn with_the_wl_tool_on_a_plain_drag_changes_window_level_and_esc_cancels_it() {
        let mut recognizer = Recognizer::new();
        recognizer.set_window_level_tool(true);
        assert!(recognizer.window_level_tool());
        recognizer.feed(down(Button::Left, Modifiers::default()));
        assert_eq!(recognizer.drag_kind(), None, "a click so far");
        assert_eq!(
            recognizer.feed(to(120.0, 90.0)),
            [Action::WindowLevel {
                dx: 20.0,
                dy: -10.0,
                slow: false
            }]
        );
        assert_eq!(recognizer.drag_kind(), Some(ActionKind::WindowLevel));
        assert_eq!(
            recognizer.feed(RawInput::Key { key: Key::Escape }),
            [Action::Cancel]
        );
        assert_eq!(recognizer.drag_kind(), None);
        recognizer.feed(up(Button::Left, 120.0, 90.0));
        // Middle-drag still pans and right-drag still zooms.
        recognizer.feed(down(Button::Middle, Modifiers::default()));
        assert_eq!(
            recognizer.feed(to(110.0, 100.0)),
            [Action::Pan { dx: 10.0, dy: 0.0 }]
        );
        assert_eq!(recognizer.drag_kind(), Some(ActionKind::Pan));
        recognizer.feed(up(Button::Middle, 110.0, 100.0));
        recognizer.feed(down(Button::Right, Modifiers::default()));
        assert!(matches!(
            recognizer.feed(to(100.0, 50.0))[..],
            [Action::ZoomAbout { .. }]
        ));
        recognizer.feed(up(Button::Right, 100.0, 50.0));
        // A click with the tool on still only selects.
        recognizer.feed(down(Button::Left, Modifiers::default()));
        assert!(matches!(
            recognizer.feed(up(Button::Left, 100.0, 100.0))[..],
            [Action::Select { .. }]
        ));
        // Tool off: a plain drag pans again.
        recognizer.set_window_level_tool(false);
        recognizer.feed(down(Button::Left, Modifiers::default()));
        assert_eq!(
            recognizer.feed(to(110.0, 100.0)),
            [Action::Pan { dx: 10.0, dy: 0.0 }]
        );
    }

    #[test]
    fn the_wheel_scrolls_shift_by_five_and_ctrl_zooms_at_the_cursor() {
        let at = Point::new(30.0, 40.0);
        let wheel = |dy: f32, modifiers: Modifiers| RawInput::Wheel {
            at,
            dx: 0.0,
            dy,
            modifiers,
        };
        let mut recognizer = Recognizer::new();
        // Down (towards the user) is the next slice.
        assert_eq!(
            recognizer.feed(wheel(-1.0, Modifiers::default())),
            [Action::Scroll { slices: 1 }]
        );
        assert_eq!(
            recognizer.feed(wheel(1.0, Modifiers::default())),
            [Action::Scroll { slices: -1 }]
        );
        assert_eq!(
            recognizer.feed(wheel(-1.0, Modifiers::SHIFT)),
            [Action::Scroll { slices: 5 }]
        );
        // Shift + wheel that arrives sideways scrolls all the same.
        assert_eq!(
            recognizer.feed(RawInput::Wheel {
                at,
                dx: -1.0,
                dy: 0.0,
                modifiers: Modifiers::SHIFT
            }),
            [Action::Scroll { slices: 5 }]
        );
        // A trackpad's parts of a notch add up.
        assert!(
            recognizer
                .feed(wheel(-0.6, Modifiers::default()))
                .is_empty()
        );
        assert_eq!(
            recognizer.feed(wheel(-0.6, Modifiers::default())),
            [Action::Scroll { slices: 1 }]
        );
        let zoom = recognizer.feed(wheel(1.0, Modifiers::CONTROL));
        let [Action::ZoomAbout { anchor, factor }] = zoom[..] else {
            panic!("{zoom:?}");
        };
        assert_eq!(anchor, at);
        assert!((factor - 1.15).abs() < 1e-6);
        assert_eq!(
            recognizer.feed(RawInput::Pinch { at, factor: 1.5 }),
            [Action::ZoomAbout {
                anchor: at,
                factor: 1.5
            }]
        );
        assert!(
            recognizer
                .feed(RawInput::Pinch { at, factor: 0.0 })
                .is_empty()
        );
    }

    #[test]
    fn double_click_fits_hover_reads_values_and_leaving_clears_them() {
        let mut recognizer = Recognizer::new();
        assert_eq!(
            recognizer.feed(RawInput::DoubleClick { at: ORIGIN }),
            [Action::Fit]
        );
        assert_eq!(
            recognizer.feed(to(12.0, 13.0)),
            [Action::ReadValue {
                at: Some(Point::new(12.0, 13.0))
            }]
        );
        assert_eq!(
            recognizer.feed(RawInput::Leave),
            [Action::ReadValue { at: None }]
        );
    }

    #[test]
    fn right_click_during_a_drag_or_esc_cancels_it_and_the_rest_is_ignored() {
        let mut recognizer = Recognizer::new();
        recognizer.feed(down(Button::Left, Modifiers::default()));
        recognizer.feed(to(120.0, 100.0));
        assert!(recognizer.dragging());
        assert_eq!(
            recognizer.feed(RawInput::Down {
                at: ORIGIN,
                kind: PointerKind::Mouse,
                button: Button::Right,
                modifiers: Modifiers::default(),
                target: Target::Image,
            }),
            [Action::Cancel]
        );
        assert!(!recognizer.dragging());
        assert!(recognizer.feed(to(140.0, 100.0)).is_empty());
        assert!(recognizer.feed(up(Button::Right, 140.0, 100.0)).is_empty());
        assert!(recognizer.feed(up(Button::Left, 140.0, 100.0)).is_empty());
        // Esc, then a fresh press works again.
        recognizer.feed(down(Button::Left, Modifiers::SHIFT));
        recognizer.feed(to(120.0, 100.0));
        assert_eq!(
            recognizer.feed(RawInput::Key { key: Key::Escape }),
            [Action::Cancel]
        );
        assert!(
            recognizer
                .feed(RawInput::Key { key: Key::Escape })
                .is_empty()
        );
        recognizer.feed(up(Button::Left, 120.0, 100.0));
        // Esc with no drag cancels nothing.
        assert!(
            recognizer
                .feed(RawInput::Key { key: Key::Escape })
                .is_empty()
        );
        recognizer.feed(down(Button::Left, Modifiers::default()));
        recognizer.feed(to(120.0, 100.0));
        assert_eq!(recognizer.feed(RawInput::Interrupted), [Action::Cancel]);
    }

    #[test]
    fn actions_with_no_handler_yet_are_produced_all_the_same() {
        // Ctrl + click jumps the crosshair; a right-click opens the menu.
        assert_eq!(
            gesture(Button::Left, Modifiers::CONTROL, &[]),
            [Action::JumpCrosshair { at: ORIGIN }]
        );
        assert_eq!(
            gesture(Button::Right, Modifiers::default(), &[]),
            [Action::OpenMenu { at: ORIGIN }]
        );
        assert!(gesture(Button::Middle, Modifiers::default(), &[]).is_empty());
        // A press on the crosshair moves it, both lines or one.
        for (target, axis) in [
            (Target::CrosshairCentre, None),
            (Target::CrosshairLine(Axis::Vertical), Some(Axis::Vertical)),
        ] {
            let mut recognizer = Recognizer::new();
            recognizer.feed(RawInput::Down {
                at: ORIGIN,
                kind: PointerKind::Pen,
                button: Button::Left,
                modifiers: Modifiers::default(),
                target,
            });
            assert_eq!(
                recognizer.feed(to(110.0, 105.0)),
                [Action::MoveCrosshair {
                    dx: 10.0,
                    dy: 5.0,
                    axis
                }]
            );
        }
    }

    // SE-75: a drag on an oblique view's tilt handle gives where it
    // started and where it is, with Shift for 5° steps.
    #[test]
    fn a_drag_on_a_tilt_handle_tilts_from_where_it_started() {
        let mut recognizer = Recognizer::new();
        recognizer.feed(RawInput::Down {
            at: ORIGIN,
            kind: PointerKind::Touch,
            button: Button::Left,
            modifiers: Modifiers::default(),
            target: Target::TiltHandle(Axis::Horizontal),
        });
        assert_eq!(
            recognizer.feed(to(100.0, 110.0)),
            [Action::TiltDrag {
                axis: Axis::Horizontal,
                from: ORIGIN,
                to: Point::new(100.0, 110.0),
                snap: false,
            }]
        );
        assert_eq!(recognizer.drag_kind(), Some(ActionKind::Tilt));
        assert_eq!(
            recognizer.feed(RawInput::Move {
                at: Point::new(100.0, 130.0),
                modifiers: Modifiers::SHIFT,
            }),
            [Action::TiltDrag {
                axis: Axis::Horizontal,
                from: ORIGIN,
                to: Point::new(100.0, 130.0),
                snap: true,
            }],
            "from the press, not the last move"
        );
        // Esc cancels it, as any drag.
        assert_eq!(
            recognizer.feed(RawInput::Key { key: Key::Escape }),
            [Action::Cancel]
        );
    }

    #[test]
    fn the_action_list_has_one_row_per_kind_with_every_input_described() {
        let kinds = [
            Action::Pan { dx: 0.0, dy: 0.0 },
            Action::ZoomAbout {
                anchor: ORIGIN,
                factor: 1.0,
            },
            Action::Fit,
            Action::Scroll { slices: 1 },
            Action::WindowLevel {
                dx: 0.0,
                dy: 0.0,
                slow: false,
            },
            Action::MoveCrosshair {
                dx: 0.0,
                dy: 0.0,
                axis: None,
            },
            Action::JumpCrosshair { at: ORIGIN },
            Action::Select {
                at: ORIGIN,
                radius: 6.0,
            },
            Action::ReadValue { at: None },
            Action::OpenMenu { at: ORIGIN },
            Action::Cancel,
            Action::ActiveView { step: 1 },
            Action::ShowShortcuts,
            Action::Tilt {
                about_right: 1.0,
                about_down: 0.0,
            },
            Action::ResetTilt,
        ]
        .map(|action| action.kind());
        assert_eq!(ACTIONS.len(), kinds.len());
        for kind in kinds {
            let rows: Vec<_> = ACTIONS.iter().filter(|row| row.kind == kind).collect();
            assert_eq!(rows.len(), 1, "{kind:?}");
            let row = rows[0];
            for text in [row.name, row.mouse, row.keys, row.touch] {
                assert!(!text.is_empty(), "{kind:?}");
            }
        }
        // The Feature's words for window/level.
        let wl = ACTIONS
            .iter()
            .find(|row| row.kind == ActionKind::WindowLevel)
            .unwrap();
        assert_eq!(wl.mouse, "Shift + drag; drag with the W/L tool on");
    }

    fn down3d(button: Button, modifiers: Modifiers) -> RawInput {
        RawInput::Down {
            at: ORIGIN,
            kind: PointerKind::Mouse,
            button,
            modifiers,
            target: Target::Image,
        }
    }

    fn up3d(button: Button, x: f32, y: f32) -> RawInput {
        RawInput::Up {
            at: Point::new(x, y),
            button,
            modifiers: Modifiers::default(),
        }
    }

    // SE-76: the Feature's 3D view controls.
    #[test]
    fn three_d_drags_pan_orbit_roll_zoom_and_window() {
        let mut r = Recognizer3d::new();
        // Left-drag pans; middle-drag too.
        for button in [Button::Left, Button::Middle] {
            r.feed(down3d(button, Modifiers::default()), Target3d::Scene);
            assert!(
                r.feed(to(102.0, 100.0), Target3d::Scene).is_empty(),
                "a click so far"
            );
            assert_eq!(
                r.feed(to(110.0, 104.0), Target3d::Scene),
                [Action3d::Pan { dx: 10.0, dy: 4.0 }]
            );
            assert!(r.dragging());
            assert!(
                r.feed(up3d(button, 110.0, 104.0), Target3d::Scene)
                    .is_empty()
            );
            assert!(!r.dragging());
        }
        // Alt + left-drag orbits, as dragging the figure does.
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        for (modifiers, target) in [
            (alt, Target3d::Scene),
            (Modifiers::default(), Target3d::Figure),
        ] {
            r.feed(down3d(Button::Left, modifiers), target);
            assert_eq!(
                r.feed(to(110.0, 96.0), target),
                [Action3d::Orbit {
                    across: 5.0,
                    up: 2.0
                }]
            );
            r.feed(up3d(Button::Left, 110.0, 96.0), target);
        }
        // Dragging the ring rolls about its centre: a quarter turn.
        let ring = Target3d::Ring {
            centre: Point::new(100.0, 110.0),
        };
        r.feed(down3d(Button::Left, Modifiers::default()), ring);
        let rolled = r.feed(to(110.0, 110.0), ring);
        match rolled[..] {
            [Action3d::Roll { degrees }] => assert!((degrees - 90.0).abs() < 1e-4),
            _ => panic!("{rolled:?}"),
        }
        r.feed(up3d(Button::Left, 110.0, 110.0), ring);
        // Right-drag zooms; Shift + drag is the 3D window/level.
        r.feed(down3d(Button::Right, Modifiers::default()), Target3d::Scene);
        let zoomed = r.feed(to(100.0, 90.0), Target3d::Scene);
        assert!(matches!(zoomed[..], [Action3d::Zoom { factor, .. }] if factor > 1.0));
        r.feed(up3d(Button::Right, 100.0, 90.0), Target3d::Scene);
        r.feed(down3d(Button::Left, Modifiers::SHIFT), Target3d::Scene);
        assert!(matches!(
            r.feed(to(120.0, 100.0), Target3d::Scene)[..],
            [Action3d::WindowLevel { dx, .. }] if dx == 20.0
        ));
        // Esc cancels the drag under way.
        assert_eq!(
            r.feed(RawInput::Key { key: Key::Escape }, Target3d::Scene),
            [Action3d::Cancel]
        );
        assert!(r.feed(to(130.0, 100.0), Target3d::Scene).is_empty());
        r.feed(up3d(Button::Left, 130.0, 100.0), Target3d::Scene);
    }

    #[test]
    fn three_d_clicks_wheel_and_pinch() {
        let mut r = Recognizer3d::new();
        // A click on the figure picks a view; Ctrl + click jumps the
        // crosshair; a plain click on the scene does nothing; a
        // right-click cancels.
        r.feed(down3d(Button::Left, Modifiers::default()), Target3d::Figure);
        assert_eq!(
            r.feed(up3d(Button::Left, 100.0, 100.0), Target3d::Figure),
            [Action3d::PickView { at: ORIGIN }]
        );
        r.feed(down3d(Button::Left, Modifiers::CONTROL), Target3d::Scene);
        assert_eq!(
            r.feed(up3d(Button::Left, 100.0, 100.0), Target3d::Scene),
            [Action3d::JumpCrosshair { at: ORIGIN }]
        );
        r.feed(down3d(Button::Left, Modifiers::default()), Target3d::Scene);
        assert!(
            r.feed(up3d(Button::Left, 100.0, 100.0), Target3d::Scene)
                .is_empty()
        );
        r.feed(down3d(Button::Right, Modifiers::default()), Target3d::Scene);
        assert_eq!(
            r.feed(up3d(Button::Right, 100.0, 100.0), Target3d::Scene),
            [Action3d::Cancel]
        );
        // Double-click fits; on the figure, resets.
        let double = RawInput::DoubleClick { at: ORIGIN };
        assert_eq!(r.feed(double, Target3d::Scene), [Action3d::Fit]);
        assert_eq!(r.feed(double, Target3d::Figure), [Action3d::Reset]);
        // The wheel moves the slab (towards the user: deeper); Ctrl+wheel
        // and pinch zoom.
        let wheel = |dy: f32, modifiers: Modifiers| RawInput::Wheel {
            at: ORIGIN,
            dx: 0.0,
            dy,
            modifiers,
        };
        assert_eq!(
            r.feed(wheel(-1.0, Modifiers::default()), Target3d::Scene),
            [Action3d::MoveSlab { notches: 1 }]
        );
        assert_eq!(
            r.feed(wheel(1.0, Modifiers::SHIFT), Target3d::Scene),
            [Action3d::MoveSlab { notches: -5 }]
        );
        assert!(matches!(
            r.feed(wheel(1.0, Modifiers::CONTROL), Target3d::Scene)[..],
            [Action3d::Zoom { factor, .. }] if factor > 1.0
        ));
        assert!(matches!(
            r.feed(RawInput::Pinch { at: ORIGIN, factor: 1.2 }, Target3d::Scene)[..],
            [Action3d::Zoom { factor, .. }] if factor == 1.2
        ));
        // Hover reads the value; leaving clears it.
        assert_eq!(
            r.feed(to(5.0, 6.0), Target3d::Scene),
            [Action3d::ReadValue {
                at: Some(Point::new(5.0, 6.0))
            }]
        );
        assert_eq!(
            r.feed(RawInput::Leave, Target3d::Scene),
            [Action3d::ReadValue { at: None }]
        );
    }

    #[test]
    fn every_3d_action_has_one_row_with_text_for_each_input() {
        for spec in ACTIONS_3D {
            assert_eq!(
                ACTIONS_3D.iter().filter(|s| s.kind == spec.kind).count(),
                1,
                "{}",
                spec.name
            );
            for text in [spec.mouse, spec.keys, spec.touch] {
                assert!(!text.is_empty(), "{}", spec.name);
            }
        }
        assert_eq!(Action3d::NextView.kind(), ActionKind3d::StandardView);
        assert_eq!(Action3d::MoveSlab { notches: 1 }.kind(), ActionKind3d::Slab);
    }
}
