// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One series' 2D views, changed only by [`Action`]s (requirement 11.1;
//! the Feature's 2D view controls).
//!
//! A [`Viewer`] holds the slice the native view shows, the window/level
//! every 2D view of the series shares, and each view's own zoom and pan.
//! Raw input goes in through [`Viewer::input`], which runs it through that
//! view's [`Recognizer`] and applies the actions, so a view never reads
//! raw input itself. Pan, zoom, fit, scroll, window/level, cancel, read
//! value, the crosshair and the active view are handled here; the context
//! menu and the shortcut card are asked for through [`Changes`], for the UI
//! to show, and so is selection: [`Action::Select`] gives the view, the
//! point and the hit zone, for the UI to hit-test against what it drew
//! (SE-73, [`super::link`]).
//! Keys come in through [`Viewer::key`], from [`super::keymap`].
//!
//! One view is active at a time: the one last pressed, or chosen with Tab,
//! Q and E. The W/L tool, on or off for every view at once, makes a plain
//! left-drag change window/level.
//!
//! Each view's image is in millimetres, so its zoom and pan are too, and a
//! slice of unequal pixel spacing shows true to size; the most it zooms in
//! is 32 screen pixels to its smallest voxel ([`super::view::max_scale`]).
//!
//! The native plane is drawn in view 0, the Axial viewport. A series whose
//! slices are a stack ([`Viewer::stacked`]) also has views 1 and 2, the
//! reformats ([`super::reformat`]), and the linked crosshair (11.2,
//! [`super::crosshair`]): moving or jumping it in any view moves the other
//! two to the same patient point, and the native view shows the slice
//! nearest it. A press on the crosshair's centre or one of its lines
//! ([`Viewer::hit_target`], within [`hit_zone_px`]) drags it. A slice step
//! (the wheel, A / D, ↑ ↓, Page Up / Down, Home / End) in the native view
//! steps its slice, and the crosshair with it; in a reformat it moves the
//! crosshair one voxel along that view's plane normal per step, kept within
//! the stack, and the other views follow. A series that is no stack (NM,
//! slices with no position) has no reformats: views 1 and 2 hold their own
//! zoom and pan and the shared window, with no image.

use super::crosshair::Crosshair;
use super::cursor::{CursorShape, cursor_shape};
use super::input::{
    Action, Axis, Button, Key, PointerKind, RawInput, Recognizer, Target, hit_zone_px,
};
use super::keymap::KeyCommand;
use super::reformat::{StackFrame, ViewFrame};
use super::view::{MAX_SCALE, Point, Size, ViewTransform, max_scale};
use super::volume::{Vec3, add_scaled, dot};
use super::window_level::LinkedWindowLevel;

/// How many 2D views a series has.
pub const VIEWS: usize = 3;

/// The view the native plane is drawn in: the Axial viewport.
pub const NATIVE: usize = 0;

/// What an input changed, or asks the UI to show, so the caller redraws
/// only what it must.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Changes {
    /// The image must be drawn again: slice, window, zoom or pan.
    pub redraw: bool,
    /// The value readout must be read again.
    pub readout: bool,
    /// The active view or the W/L tool changed.
    pub controls: bool,
    /// Open the context menu of this view, at this point.
    pub menu: Option<(usize, Point)>,
    /// Open the shortcut card.
    pub shortcuts: bool,
    /// Select what lies at this point of this view, within this many
    /// pixels: a plain click.
    pub select: Option<(usize, Point, f32)>,
}

impl Changes {
    fn merge(&mut self, other: Changes) {
        self.redraw |= other.redraw;
        self.readout |= other.readout;
        self.controls |= other.controls;
        self.menu = other.menu.or(self.menu);
        self.shortcuts |= other.shortcuts;
        self.select = other.select.or(self.select);
    }

    /// The image and the readouts must both be drawn again.
    pub const REDRAW: Changes = Changes {
        redraw: true,
        readout: true,
        controls: false,
        menu: None,
        shortcuts: false,
        select: None,
    };

    /// Only the active view or the W/L tool changed.
    const CONTROLS: Changes = Changes {
        redraw: false,
        readout: false,
        controls: true,
        menu: None,
        shortcuts: false,
        select: None,
    };

    /// Whether nothing changed and nothing is asked for.
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }
}

/// One series' 2D views: see the module's description.
#[derive(Clone, Debug)]
pub struct Viewer {
    /// The native view's slice, from 0.
    pub slice: usize,
    /// How many slices there are.
    pub slices: usize,
    /// The window/level the views share.
    pub window: LinkedWindowLevel,
    /// Each view's own zoom and pan.
    pub views: [ViewTransform; VIEWS],
    /// Each view's size.
    sizes: [Size; VIEWS],
    /// Each view's image size, in mm; `None` while it has none.
    images: [Option<Size>; VIEWS],
    /// Each view's input layer.
    recognizers: [Recognizer; VIEWS],
    /// The pointer, in a view: which, and where.
    pub cursor: Option<(usize, Point)>,
    /// What a press started from, for Cancel to go back to.
    pressed: Option<Pressed>,
    /// The active view.
    active: usize,
    /// Whether the W/L tool is on.
    wl_tool: bool,
    /// The most the views zoom in, in screen pixels per mm.
    max_scale: f32,
    /// The stack the views show, when the series is one.
    stack: Option<StackFrame>,
    /// The crosshair, with a stack.
    crosshair: Option<Crosshair>,
    /// What the pointer is over, or was pressed on, in each view.
    over: [Target; VIEWS],
}

/// What a press started from: what Cancel puts back.
#[derive(Clone, Copy, Debug)]
struct Pressed {
    window: LinkedWindowLevel,
    views: [ViewTransform; VIEWS],
    slice: usize,
    crosshair: Option<Crosshair>,
}

impl Viewer {
    /// A viewer of `slices` slices, each an image of `image` (in mm, or in
    /// pixels for an image with no spacing), on the first slice, with
    /// `window`, zooming in up to [`MAX_SCALE`] screen pixels per unit of
    /// `image` ([`Viewer::with_max_scale`] sets another). It has no
    /// reformats and no crosshair.
    pub fn new(slices: usize, image: Size, window: LinkedWindowLevel) -> Self {
        let mut images = [None; VIEWS];
        images[NATIVE] = Some(image);
        Viewer {
            slice: 0,
            slices,
            window,
            views: [ViewTransform::default(); VIEWS],
            sizes: [Size::default(); VIEWS],
            images,
            recognizers: Default::default(),
            cursor: None,
            pressed: None,
            active: NATIVE,
            wl_tool: false,
            max_scale: MAX_SCALE,
            stack: None,
            crosshair: None,
            over: [Target::Image; VIEWS],
        }
    }

    /// The viewer with the views zooming in up to `max` screen pixels per
    /// unit of their images ([`max_scale`]).
    pub fn with_max_scale(mut self, max: f32) -> Self {
        self.max_scale = max;
        self
    }

    /// A viewer of the stack `stack`: the native slices in view 0, the
    /// reformats in views 1 and 2, every image in mm, and the crosshair at
    /// the centre of the first slice, which is shown.
    pub fn stacked(stack: StackFrame, window: LinkedWindowLevel) -> Self {
        let size = |view: usize| {
            let [width, height] = stack.image_size(view);
            Some(Size::new(width as f32, height as f32))
        };
        let voxel = stack.pixel_spacing[0].min(stack.pixel_spacing[1]);
        let mut viewer =
            Viewer::new(stack.len(), Size::default(), window).with_max_scale(max_scale(voxel));
        viewer.images = [size(0), size(1), size(2)];
        viewer.crosshair = Some(Crosshair::at(stack.centre(0)));
        viewer.stack = Some(stack);
        viewer
    }

    /// The stack the views show, if the series is one.
    pub fn stack(&self) -> Option<&StackFrame> {
        self.stack.as_ref()
    }

    /// The crosshair, if the views have one.
    pub fn crosshair(&self) -> Option<Crosshair> {
        self.crosshair
    }

    /// The most the views zoom in, in screen pixels per mm.
    pub fn max_scale(&self) -> f32 {
        self.max_scale
    }

    /// The plane view `view` shows now, with a stack: the native slice
    /// shown, or a reformat through the crosshair.
    pub fn frame(&self, view: usize) -> Option<ViewFrame> {
        let stack = self.stack.as_ref()?;
        let through = self.crosshair.map_or([0.0; 3], |c| c.point);
        (view < VIEWS).then(|| stack.frame(view, self.slice, through))
    }

    /// Where the crosshair shows in view `view`, in the view's pixels.
    pub fn crosshair_on_screen(&self, view: usize) -> Option<Point> {
        let frame = self.frame(view)?;
        let (u, v) = self.crosshair?.to_view(&frame);
        Some(self.views[view].to_screen(Point::new(u as f32, v as f32)))
    }

    /// What lies under `at` in view `view`, for a press by `kind`: the
    /// crosshair's centre where both its lines are within the hit zone
    /// ([`hit_zone_px`]), one of its lines where that one is, else the
    /// image.
    pub fn hit_target(&self, view: usize, at: Point, kind: PointerKind) -> Target {
        let Some(centre) = self.crosshair_on_screen(view) else {
            return Target::Image;
        };
        let zone = hit_zone_px(kind);
        let on_vertical = (at.x - centre.x).abs() <= zone;
        let on_horizontal = (at.y - centre.y).abs() <= zone;
        match (on_vertical, on_horizontal) {
            (true, true) => Target::CrosshairCentre,
            (true, false) => Target::CrosshairLine(Axis::Vertical),
            (false, true) => Target::CrosshairLine(Axis::Horizontal),
            (false, false) => Target::Image,
        }
    }

    /// The patient point under the pointer, with a stack, and the view it
    /// is in; `None` off the view's image.
    pub fn cursor_point(&self) -> Option<(usize, Vec3)> {
        let (view, at) = self.cursor?;
        let frame = self.frame(view)?;
        let image = self.views[view].to_image(at);
        let (u, v) = (f64::from(image.x), f64::from(image.y));
        let inside = u >= 0.0 && v >= 0.0 && u < frame.size[0] && v < frame.size[1];
        inside.then(|| (view, frame.point(u, v)))
    }

    /// Puts the crosshair at `point`, kept within the stack, and shows the
    /// slice nearest it. Gives whether anything changed.
    fn set_crosshair(&mut self, point: Vec3) -> bool {
        let Some(stack) = &self.stack else {
            return false;
        };
        let point = stack.clamp(point);
        let slice = stack.nearest_slice(point);
        let changed = self.crosshair.map(|c| c.point) != Some(point) || slice != self.slice;
        self.crosshair = Some(Crosshair::at(point));
        self.slice = slice;
        changed
    }

    /// Moves the crosshair by `du`, `dv` mm across and down view `view`.
    fn move_crosshair(&mut self, view: usize, du: f64, dv: f64) -> bool {
        let (Some(frame), Some(mut crosshair)) = (self.frame(view), self.crosshair) else {
            return false;
        };
        crosshair.move_in(&frame, du, dv);
        self.set_crosshair(crosshair.point)
    }

    /// Moves the crosshair `right` and `down` voxels across and down view
    /// `view`: Alt + arrows.
    pub fn nudge_crosshair(&mut self, view: usize, right: i32, down: i32) -> Changes {
        let (Some(frame), Some(stack)) = (self.frame(view), self.stack.as_ref()) else {
            return Changes::default();
        };
        let du = f64::from(right) * stack.voxel_along(frame.right);
        let dv = f64::from(down) * stack.voxel_along(frame.down);
        if self.move_crosshair(view, du, dv) {
            Changes::REDRAW
        } else {
            Changes::default()
        }
    }

    /// Steps `steps` slices in reformat view `view`: the crosshair moves one
    /// voxel along the view's plane normal per step, kept within the stack.
    fn step_reformat(&mut self, view: usize, steps: i32) -> bool {
        let (Some(stack), Some(crosshair)) = (self.stack.as_ref(), self.crosshair) else {
            return false;
        };
        let normal = stack.plane_normal(view);
        let moved = add_scaled(crosshair.point, normal, f64::from(steps) * stack.step(view));
        self.set_crosshair(moved)
    }

    /// The active view: the one last pressed, or chosen by key.
    pub fn active(&self) -> usize {
        self.active
    }

    /// Whether the W/L tool is on.
    pub fn window_level_tool(&self) -> bool {
        self.wl_tool
    }

    /// Turns the W/L tool on or off, in every view.
    pub fn set_window_level_tool(&mut self, on: bool) -> Changes {
        if self.wl_tool == on {
            return Changes::default();
        }
        self.wl_tool = on;
        for recognizer in &mut self.recognizers {
            recognizer.set_window_level_tool(on);
        }
        Changes::CONTROLS
    }

    /// The pointer's shape over view `view`.
    pub fn cursor_shape(&self, view: usize) -> CursorShape {
        let drag = self.recognizers.get(view).and_then(Recognizer::drag_kind);
        let over = self.over.get(view).copied().unwrap_or_default();
        cursor_shape(self.wl_tool, drag, over)
    }

    /// Makes view `view` the active one.
    pub fn activate(&mut self, view: usize) -> Changes {
        if view >= VIEWS || view == self.active {
            return Changes::default();
        }
        self.active = view;
        Changes::CONTROLS
    }

    /// Whether a drag is under way in view `view`.
    pub fn dragging(&self, view: usize) -> bool {
        self.recognizers.get(view).is_some_and(Recognizer::dragging)
    }

    /// View `view`'s size.
    pub fn size(&self, view: usize) -> Size {
        self.sizes.get(view).copied().unwrap_or_default()
    }

    /// View `view`'s image size, if it shows one.
    pub fn image(&self, view: usize) -> Option<Size> {
        self.images.get(view).copied().flatten()
    }

    /// View `view` is now `size`: a fitted view fits again.
    pub fn resize(&mut self, view: usize, size: Size) -> Changes {
        if view >= VIEWS || self.sizes[view] == size {
            return Changes::default();
        }
        self.sizes[view] = size;
        if let Some(image) = self.images[view] {
            self.views[view].resize(size, image);
        }
        Changes {
            redraw: true,
            ..Changes::default()
        }
    }

    /// Shows slice `index`, kept within the slices, and puts the
    /// crosshair on it. Gives whether it changed.
    pub fn go_to(&mut self, index: usize) -> bool {
        let index = index.min(self.slices.saturating_sub(1));
        let changed = index != self.slice;
        self.slice = index;
        if let (Some(stack), Some(crosshair)) = (&self.stack, &mut self.crosshair) {
            let normal = stack.normal;
            let off = stack.distance(index) - dot(crosshair.point, normal);
            crosshair.point = add_scaled(crosshair.point, normal, off);
        }
        changed
    }

    /// Runs raw input to view `view` through its input layer and applies
    /// the actions.
    pub fn input(&mut self, view: usize, input: RawInput) -> Changes {
        if view >= VIEWS {
            return Changes::default();
        }
        let mut changes = Changes::default();
        let mut input = input;
        if let RawInput::Down {
            at,
            kind,
            button,
            modifiers,
            target,
        } = &mut input
        {
            changes.merge(self.activate(view));
            if !self.recognizers[view].dragging() {
                self.pressed = Some(Pressed {
                    window: self.window,
                    views: self.views,
                    slice: self.slice,
                    crosshair: self.crosshair,
                });
                // A plain left press on the crosshair drags it; with Shift,
                // Ctrl, ⌘ or the W/L tool, the press is the image's.
                if *target == Target::Image
                    && *button == Button::Left
                    && !modifiers.shift
                    && !modifiers.command()
                    && !self.wl_tool
                {
                    *target = self.hit_target(view, *at, *kind);
                }
                if self.over[view] != *target {
                    self.over[view] = *target;
                    changes.controls = true;
                }
            }
        }
        match input {
            RawInput::Move { at, .. } if !self.recognizers[view].dragging() => {
                let over = self.hit_target(view, at, PointerKind::Mouse);
                if self.over[view] != over && !self.pressing(view) {
                    self.over[view] = over;
                    changes.controls = true;
                }
            }
            RawInput::Leave if self.over[view] != Target::Image => {
                self.over[view] = Target::Image;
                changes.controls = true;
            }
            _ => {}
        }
        let was = self.recognizers[view].drag_kind();
        let actions = self.recognizers[view].feed(input);
        // The cursor's shape follows the drag.
        if self.recognizers[view].drag_kind() != was {
            changes.controls = true;
        }
        for action in actions {
            changes.merge(self.apply(view, action));
        }
        changes
    }

    /// Applies the key command `command`, pressed in view `view`. Esc
    /// cancels the drag under way there, and does nothing without one.
    pub fn key(&mut self, view: usize, command: KeyCommand) -> Changes {
        if view >= VIEWS {
            return Changes::default();
        }
        match command {
            KeyCommand::Action(Action::Cancel) => {
                if self.dragging(view) {
                    self.input(view, RawInput::Key { key: Key::Escape })
                } else {
                    Changes::default()
                }
            }
            KeyCommand::Action(action) => self.apply(view, action),
            KeyCommand::Preset(index) => {
                if self.window.choose_preset(index) {
                    Changes::REDRAW
                } else {
                    Changes::default()
                }
            }
            KeyCommand::FromFile => {
                if self.window.choose_from_file() {
                    Changes::REDRAW
                } else {
                    Changes::default()
                }
            }
            KeyCommand::ToggleWindowLevelTool => self.set_window_level_tool(!self.wl_tool),
            KeyCommand::NudgeCrosshair { right, down } => self.nudge_crosshair(view, right, down),
        }
    }

    /// Whether a button is down in view `view`, dragging or not yet.
    fn pressing(&self, view: usize) -> bool {
        self.recognizers.get(view).is_some_and(Recognizer::pressed)
    }

    /// Applies `action` to view `view`.
    pub fn apply(&mut self, view: usize, action: Action) -> Changes {
        let redraw = Changes::REDRAW;
        let none = Changes::default();
        if view >= VIEWS {
            return none;
        }
        let (size, image) = (self.sizes[view], self.images[view]);
        match action {
            Action::Pan { dx, dy } => {
                if image.is_none() {
                    return none;
                }
                self.views[view].pan(dx, dy);
                redraw
            }
            Action::ZoomAbout { anchor, factor } => {
                let Some(image) = image else {
                    return none;
                };
                let before = self.views[view];
                self.views[view].zoom(anchor, factor, size, image, self.max_scale);
                if self.views[view] == before {
                    none
                } else {
                    redraw
                }
            }
            Action::Fit => {
                let Some(image) = image else {
                    return none;
                };
                self.views[view].fit(size, image);
                redraw
            }
            Action::Scroll { slices } => {
                if view != NATIVE {
                    return if self.step_reformat(view, slices) {
                        redraw
                    } else {
                        none
                    };
                }
                if self.slices == 0 {
                    return none;
                }
                let target = (self.slice as i64 + i64::from(slices))
                    .clamp(0, self.slices as i64 - 1) as usize;
                if self.go_to(target) { redraw } else { none }
            }
            Action::WindowLevel { dx, dy, slow } => {
                self.window.drag(f64::from(dx), f64::from(dy), slow);
                redraw
            }
            Action::Cancel => match self.pressed.take() {
                Some(pressed) => {
                    self.window = pressed.window;
                    self.views = pressed.views;
                    self.slice = pressed.slice;
                    self.crosshair = pressed.crosshair;
                    redraw
                }
                None => none,
            },
            Action::ReadValue { at } => {
                self.cursor = at.map(|at| (view, at));
                Changes {
                    readout: true,
                    ..none
                }
            }
            Action::ActiveView { step } => {
                let next = (self.active as i64 + i64::from(step)).rem_euclid(VIEWS as i64);
                self.activate(next as usize)
            }
            Action::OpenMenu { at } => Changes {
                menu: Some((view, at)),
                ..none
            },
            Action::ShowShortcuts => Changes {
                shortcuts: true,
                ..none
            },
            Action::MoveCrosshair { dx, dy, axis } => {
                let scale = f64::from(self.views[view].scale);
                let (du, dv) = (f64::from(dx) / scale, f64::from(dy) / scale);
                let (du, dv) = match axis {
                    // The vertical line moves across, the horizontal one
                    // up and down.
                    Some(Axis::Vertical) => (du, 0.0),
                    Some(Axis::Horizontal) => (0.0, dv),
                    None => (du, dv),
                };
                if self.move_crosshair(view, du, dv) {
                    redraw
                } else {
                    none
                }
            }
            Action::JumpCrosshair { at } => {
                let (Some(frame), Some(mut crosshair)) = (self.frame(view), self.crosshair) else {
                    return none;
                };
                let image = self.views[view].to_image(at);
                crosshair.set_in(&frame, f64::from(image.x), f64::from(image.y));
                if self.set_crosshair(crosshair.point) {
                    redraw
                } else {
                    none
                }
            }
            // Hit-tested by the UI against what it drew (SE-73).
            Action::Select { at, radius } => Changes {
                select: Some((view, at, radius)),
                ..none
            },
        }
    }

    /// The image point under the cursor in the native view, in image
    /// pixels, if the cursor is there.
    pub fn cursor_on_image(&self) -> Option<Point> {
        let (view, at) = self.cursor?;
        (view == NATIVE).then(|| self.views[NATIVE].to_image(at))
    }
}

#[cfg(test)]
mod tests {
    use super::super::input::Modifiers;
    use super::super::series::Modality;
    use super::super::window_level::{WindowChoice, WindowLevel};
    use super::*;

    fn viewer() -> Viewer {
        let mut viewer = Viewer::new(
            5,
            Size::new(100.0, 100.0),
            LinkedWindowLevel::new(Modality::Ct, None, &[]),
        );
        for view in 0..VIEWS {
            viewer.resize(view, Size::new(200.0, 200.0));
        }
        viewer
    }

    fn down(at: Point, button: Button, modifiers: Modifiers) -> RawInput {
        RawInput::Down {
            at,
            kind: PointerKind::Mouse,
            button,
            modifiers,
            target: Target::Image,
        }
    }

    fn drag(viewer: &mut Viewer, view: usize, modifiers: Modifiers, dx: f32, dy: f32) {
        let start = Point::new(100.0, 100.0);
        viewer.input(view, down(start, Button::Left, modifiers));
        viewer.input(
            view,
            RawInput::Move {
                at: Point::new(start.x + dx, start.y + dy),
                modifiers,
            },
        );
        viewer.input(
            view,
            RawInput::Up {
                at: Point::new(start.x + dx, start.y + dy),
                button: Button::Left,
                modifiers,
            },
        );
    }

    #[test]
    fn window_level_is_linked_and_zoom_and_pan_are_each_views_own() {
        let mut viewer = viewer();
        assert_eq!(viewer.views[0].scale, 2.0, "fitted");
        // W/L in the Sagittal view changes the window every view shows.
        drag(&mut viewer, 2, Modifiers::SHIFT, 100.0, 0.0);
        assert_eq!(viewer.window.window.width, 600.0);
        assert_eq!(viewer.window.label(), "W 600 L 40");
        // Panning and zooming the native view leaves the others alone.
        let others = (viewer.views[1], viewer.views[2]);
        drag(&mut viewer, 0, Modifiers::default(), 10.0, 0.0);
        assert_eq!(viewer.views[0].pan.x, 10.0);
        viewer.input(
            0,
            RawInput::Wheel {
                at: Point::new(50.0, 50.0),
                dx: 0.0,
                dy: 1.0,
                modifiers: Modifiers::CONTROL,
            },
        );
        assert!((viewer.views[0].scale - 2.3).abs() < 1e-5);
        assert_eq!((viewer.views[1], viewer.views[2]), others);
        // A view with no image yet neither pans nor zooms.
        drag(&mut viewer, 1, Modifiers::default(), 10.0, 0.0);
        assert_eq!(viewer.views[1], others.0);
    }

    #[test]
    fn the_wheel_scrolls_within_the_slices() {
        let mut viewer = viewer();
        let wheel = |dy: f32, modifiers: Modifiers| RawInput::Wheel {
            at: Point::new(5.0, 5.0),
            dx: 0.0,
            dy,
            modifiers,
        };
        assert!(viewer.input(0, wheel(-1.0, Modifiers::default())).redraw);
        assert_eq!(viewer.slice, 1);
        viewer.input(0, wheel(-1.0, Modifiers::SHIFT));
        assert_eq!(viewer.slice, 4, "Shift = 5, kept to the last");
        assert!(!viewer.input(0, wheel(-1.0, Modifiers::default())).redraw);
        viewer.input(0, wheel(1.0, Modifiers::SHIFT));
        assert_eq!(viewer.slice, 0);
        // With no stack, a reformat view has nothing to step.
        viewer.input(1, wheel(-1.0, Modifiers::default()));
        assert_eq!(viewer.slice, 0);
        assert!(!viewer.go_to(0));
        assert!(viewer.go_to(9));
        assert_eq!(viewer.slice, 4);
    }

    #[test]
    fn cancel_puts_back_the_window_and_view_from_before_the_press() {
        let mut viewer = viewer();
        let before = (viewer.window, viewer.views);
        let start = Point::new(100.0, 100.0);
        viewer.input(0, down(start, Button::Left, Modifiers::SHIFT));
        viewer.input(
            0,
            RawInput::Move {
                at: Point::new(150.0, 80.0),
                modifiers: Modifiers::SHIFT,
            },
        );
        assert_ne!(viewer.window, before.0);
        let changes = viewer.input(
            0,
            RawInput::Key {
                key: super::super::input::Key::Escape,
            },
        );
        assert!(changes.redraw);
        assert_eq!((viewer.window, viewer.views), before);
        viewer.input(
            0,
            RawInput::Up {
                at: start,
                button: Button::Left,
                modifiers: Modifiers::SHIFT,
            },
        );
        // A right-drag zoom: the left button joining it is ignored, and Esc
        // cancels it.
        viewer.input(0, down(start, Button::Right, Modifiers::default()));
        viewer.input(
            0,
            RawInput::Move {
                at: Point::new(100.0, 20.0),
                modifiers: Modifiers::default(),
            },
        );
        assert!(viewer.views[0].scale > 2.0);
        viewer.input(0, down(start, Button::Left, Modifiers::default()));
        assert!(viewer.views[0].scale > 2.0, "the press under way is kept");
        viewer.input(
            0,
            RawInput::Key {
                key: super::super::input::Key::Escape,
            },
        );
        assert_eq!(viewer.views, before.1);
    }

    #[test]
    fn double_click_fits_and_a_plain_click_only_asks_to_select() {
        let mut viewer = viewer();
        drag(&mut viewer, 0, Modifiers::default(), 30.0, 0.0);
        assert!(!viewer.views[0].fitted);
        viewer.input(
            0,
            RawInput::DoubleClick {
                at: Point::new(1.0, 1.0),
            },
        );
        assert!(viewer.views[0].fitted);
        let before = (viewer.window, viewer.views, viewer.slice);
        let changes = {
            let start = Point::new(40.0, 40.0);
            let mut changes = viewer.input(0, down(start, Button::Left, Modifiers::default()));
            changes.merge(viewer.input(
                0,
                RawInput::Up {
                    at: start,
                    button: Button::Left,
                    modifiers: Modifiers::default(),
                },
            ));
            changes
        };
        // The view changes nothing: it asks the UI to select what lies
        // at the click, within the mouse's 6 px hit zone.
        assert_eq!(
            changes,
            Changes {
                select: Some((0, Point::new(40.0, 40.0), 6.0)),
                ..Changes::default()
            }
        );
        assert_eq!((viewer.window, viewer.views, viewer.slice), before);
    }

    #[test]
    fn tab_q_and_e_cycle_the_active_view_and_a_press_makes_one_active() {
        let mut viewer = viewer();
        assert_eq!(viewer.active(), NATIVE);
        let step = |viewer: &mut Viewer, step: i32| {
            viewer.key(0, KeyCommand::Action(Action::ActiveView { step }))
        };
        assert!(step(&mut viewer, 1).controls);
        assert_eq!(viewer.active(), 1);
        step(&mut viewer, 1);
        step(&mut viewer, 1);
        assert_eq!(viewer.active(), 0, "round from the last to the first");
        step(&mut viewer, -1);
        assert_eq!(viewer.active(), 2, "and back");
        // A press in a view makes it active.
        let changes = viewer.input(
            1,
            down(Point::new(5.0, 5.0), Button::Left, Modifiers::default()),
        );
        assert!(changes.controls);
        assert_eq!(viewer.active(), 1);
        assert!(viewer.activate(1).is_empty(), "already active");
        assert!(viewer.activate(VIEWS).is_empty());
    }

    #[test]
    fn the_wl_tool_makes_a_plain_drag_change_the_window_in_every_view() {
        let mut viewer = viewer();
        assert!(!viewer.window_level_tool());
        assert_eq!(viewer.cursor_shape(0), CursorShape::Hand);
        let changes = viewer.key(0, KeyCommand::ToggleWindowLevelTool);
        assert!(changes.controls && !changes.redraw);
        assert!(viewer.window_level_tool());
        for view in 0..VIEWS {
            assert_eq!(viewer.cursor_shape(view), CursorShape::WindowLevel);
        }
        // A plain drag in the Coronal view: W/L, not pan.
        let views = viewer.views;
        drag(&mut viewer, 1, Modifiers::default(), 100.0, 0.0);
        assert_eq!(viewer.window.label(), "W 600 L 40");
        assert_eq!(viewer.views, views);
        // Off again: a plain drag pans the native view, with a closed hand
        // while it does.
        viewer.key(2, KeyCommand::ToggleWindowLevelTool);
        assert!(!viewer.window_level_tool());
        let start = Point::new(100.0, 100.0);
        viewer.input(0, down(start, Button::Left, Modifiers::default()));
        let changes = viewer.input(
            0,
            RawInput::Move {
                at: Point::new(120.0, 100.0),
                modifiers: Modifiers::default(),
            },
        );
        assert!(changes.controls, "the cursor closes");
        assert_eq!(viewer.cursor_shape(0), CursorShape::HandClosed);
        assert_eq!(viewer.views[0].pan.x, views[0].pan.x + 20.0);
        assert_eq!(viewer.window.label(), "W 600 L 40");
        // Esc by key cancels the pan.
        assert!(viewer.key(0, KeyCommand::Action(Action::Cancel)).redraw);
        assert_eq!(viewer.views, views);
        assert_eq!(viewer.cursor_shape(0), CursorShape::Hand);
        assert!(
            viewer.key(0, KeyCommand::Action(Action::Cancel)).is_empty(),
            "no drag: Esc does nothing"
        );
    }

    #[test]
    fn presets_and_the_files_window_by_key_are_linked_across_views() {
        let mut viewer = viewer();
        assert!(viewer.key(2, KeyCommand::Preset(2)).redraw);
        assert_eq!(viewer.window.label(), "W 2000 L 400");
        assert_eq!(viewer.window.choice, WindowChoice::Preset(2));
        assert!(viewer.key(0, KeyCommand::Preset(5)).is_empty(), "no 6th");
        assert!(
            viewer.key(0, KeyCommand::FromFile).is_empty(),
            "the series has no window of its own"
        );
        let mut with_file = Viewer::new(
            1,
            Size::new(10.0, 10.0),
            LinkedWindowLevel::new(Modality::Mr, Some(WindowLevel::new(300.0, 600.0)), &[]),
        );
        with_file.key(1, KeyCommand::Preset(0));
        assert!(with_file.key(1, KeyCommand::FromFile).redraw);
        assert_eq!(with_file.window.label(), "W 600 L 300");
    }

    #[test]
    fn keys_pan_zoom_and_fit_the_view_they_are_pressed_in() {
        let mut viewer = viewer();
        viewer.key(0, KeyCommand::Action(Action::Pan { dx: 20.0, dy: 0.0 }));
        assert_eq!(viewer.views[0].pan.x, 20.0);
        viewer.key(
            0,
            KeyCommand::Action(Action::ZoomAbout {
                anchor: Point::new(100.0, 100.0),
                factor: 1.15,
            }),
        );
        assert!((viewer.views[0].scale - 2.3).abs() < 1e-5);
        assert!(viewer.key(0, KeyCommand::Action(Action::Fit)).redraw);
        assert!(viewer.views[0].fitted);
    }

    #[test]
    fn the_menu_and_the_shortcut_card_are_asked_of_the_ui() {
        let mut viewer = viewer();
        let at = Point::new(30.0, 40.0);
        viewer.input(0, down(at, Button::Right, Modifiers::default()));
        let changes = viewer.input(
            0,
            RawInput::Up {
                at,
                button: Button::Right,
                modifiers: Modifiers::default(),
            },
        );
        assert_eq!(changes.menu, Some((0, at)));
        assert!(!changes.redraw);
        let changes = viewer.key(1, KeyCommand::Action(Action::ShowShortcuts));
        assert!(changes.shortcuts && !changes.redraw);
    }

    #[test]
    fn hovering_reads_the_value_under_the_cursor() {
        let mut viewer = viewer();
        let changes = viewer.input(
            0,
            RawInput::Move {
                at: Point::new(100.0, 50.0),
                modifiers: Modifiers::default(),
            },
        );
        assert!(changes.readout && !changes.redraw);
        assert_eq!(viewer.cursor_on_image(), Some(Point::new(50.0, 25.0)));
        viewer.input(0, RawInput::Leave);
        assert_eq!(viewer.cursor, None);
        viewer.input(
            1,
            RawInput::Move {
                at: Point::new(1.0, 1.0),
                modifiers: Modifiers::default(),
            },
        );
        assert_eq!(viewer.cursor_on_image(), None, "not the native view");
    }

    /// A stack of 6 axial slices 2 mm apart, 10 columns 1 mm apart and 8
    /// rows 0.5 mm apart, in views of 200 × 200.
    fn stacked() -> Viewer {
        use super::super::volume::Geometry;
        let geometry = Geometry {
            rows: 8,
            columns: 10,
            row_direction: [1.0, 0.0, 0.0],
            column_direction: [0.0, 1.0, 0.0],
            pixel_spacing: [0.5, 1.0],
            half_thickness: 1.0,
        };
        let positions = (0..6).map(|i| [0.0, 0.0, f64::from(i) * 2.0]).collect();
        let stack = StackFrame::new(&geometry, positions).unwrap();
        let mut viewer = Viewer::stacked(stack, LinkedWindowLevel::new(Modality::Ct, None, &[]));
        for view in 0..VIEWS {
            viewer.resize(view, Size::new(200.0, 200.0));
        }
        viewer
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    // The owner's comment on SE-69: every view is drawn in millimetres.
    #[test]
    fn a_stack_is_shown_in_millimetres_with_the_zoom_limit_of_its_smallest_voxel() {
        let viewer = stacked();
        // 10 × 1 mm by 8 × 0.5 mm: 10 × 4 mm, not 10 × 8 pixels.
        assert_eq!(viewer.image(NATIVE), Some(Size::new(10.0, 4.0)));
        // The coronal: 10 mm across, 12 mm (six 2 mm slices) down.
        assert_eq!(viewer.image(1), Some(Size::new(10.0, 12.0)));
        assert_eq!(viewer.image(2), Some(Size::new(4.0, 12.0)));
        // 32 pixels to the 0.5 mm voxel: 64 a mm.
        assert_eq!(viewer.max_scale(), 64.0);
        assert_eq!(viewer.views[NATIVE].scale, 20.0, "fitted: 200 px for 10 mm");
        let mut zoomed = viewer.clone();
        zoomed.apply(
            NATIVE,
            Action::ZoomAbout {
                anchor: Point::new(100.0, 100.0),
                factor: 100.0,
            },
        );
        assert_eq!(zoomed.views[NATIVE].scale, 64.0);
        // It starts on the first slice, the crosshair at its centre.
        assert_eq!(viewer.slice, 0);
        assert_eq!(viewer.crosshair().unwrap().point, [4.5, 1.75, 0.0]);
    }

    // @req-11.2: moving the crosshair in any one view moves the other two
    // to the same patient point.
    #[test]
    fn jumping_the_crosshair_in_one_view_moves_the_others_to_the_same_point() {
        let mut viewer = stacked();
        // Ctrl + click in the coronal view, at 3 mm across and 5 mm down
        // (z 11 − 5 = 6 mm, from the top at 11).
        let at = viewer.views[1].to_screen(Point::new(3.0, 5.0));
        let changes = viewer.apply(1, Action::JumpCrosshair { at });
        assert!(changes.redraw);
        let point = viewer.crosshair().unwrap().point;
        assert!(close(point[0], 2.5) && close(point[1], 1.75) && close(point[2], 6.0));
        assert_eq!(viewer.slice, 3, "the native view shows the slice at z 6");
        // Every view shows the crosshair where its plane meets the point.
        for view in 0..VIEWS {
            let frame = viewer.frame(view).unwrap();
            let screen = viewer.crosshair_on_screen(view).unwrap();
            let image = viewer.views[view].to_image(screen);
            let shown = frame.point(f64::from(image.x), f64::from(image.y));
            for axis in 0..3 {
                assert!(close(shown[axis], point[axis]), "view {view} axis {axis}");
            }
        }
        // In the native view: only x and y change; z stays.
        let at = viewer.views[NATIVE].to_screen(Point::new(7.0, 1.0));
        viewer.apply(NATIVE, Action::JumpCrosshair { at });
        let point = viewer.crosshair().unwrap().point;
        assert!(close(point[0], 6.5) && close(point[1], 0.75) && close(point[2], 6.0));
        // Outside the stack: kept to its edge.
        let at = viewer.views[2].to_screen(Point::new(-50.0, -50.0));
        viewer.apply(2, Action::JumpCrosshair { at });
        let point = viewer.crosshair().unwrap().point;
        assert!(close(point[1], 0.0) && close(point[2], 10.0));
        assert_eq!(viewer.slice, 5);
    }

    #[test]
    fn dragging_the_crosshairs_centre_or_one_line_moves_it() {
        let mut viewer = stacked();
        let centre = viewer.crosshair_on_screen(1).unwrap();
        assert_eq!(
            viewer.hit_target(1, centre, PointerKind::Mouse),
            Target::CrosshairCentre
        );
        let line = Point::new(centre.x + 3.0, centre.y + 40.0);
        assert_eq!(
            viewer.hit_target(1, line, PointerKind::Mouse),
            Target::CrosshairLine(Axis::Vertical)
        );
        assert_eq!(
            viewer.hit_target(
                1,
                Point::new(centre.x + 15.0, centre.y + 40.0),
                PointerKind::Touch
            ),
            Target::CrosshairLine(Axis::Vertical),
            "20 px for touch"
        );
        assert_eq!(
            viewer.hit_target(
                1,
                Point::new(centre.x + 40.0, centre.y + 40.0),
                PointerKind::Mouse
            ),
            Target::Image
        );
        // Hovering over the line shows the resize pointer.
        let changes = viewer.input(
            1,
            RawInput::Move {
                at: line,
                modifiers: Modifiers::default(),
            },
        );
        assert!(changes.controls);
        assert_eq!(viewer.cursor_shape(1), CursorShape::ResizeAcross);
        // Dragging the vertical line moves the crosshair across only.
        let before = viewer.crosshair().unwrap().point;
        viewer.input(1, down(line, Button::Left, Modifiers::default()));
        let moved = Point::new(line.x + 40.0, line.y + 30.0);
        viewer.input(
            1,
            RawInput::Move {
                at: moved,
                modifiers: Modifiers::default(),
            },
        );
        let after = viewer.crosshair().unwrap().point;
        let scale = f64::from(viewer.views[1].scale);
        assert!(close(after[0] - before[0], 40.0 / scale));
        assert!(close(after[2], before[2]), "not up or down");
        assert_eq!(viewer.cursor_shape(1), CursorShape::ResizeAcross);
        // Esc puts it back.
        viewer.input(1, RawInput::Key { key: Key::Escape });
        assert_eq!(viewer.crosshair().unwrap().point, before);
        viewer.input(
            1,
            RawInput::Up {
                at: moved,
                button: Button::Left,
                modifiers: Modifiers::default(),
            },
        );
        // Dragging the centre moves both ways; in the coronal view, up is
        // superior, so the native slice follows.
        let centre = viewer.crosshair_on_screen(1).unwrap();
        viewer.input(1, down(centre, Button::Left, Modifiers::default()));
        viewer.input(
            1,
            RawInput::Move {
                at: Point::new(centre.x, centre.y - 6.0 * scale as f32),
                modifiers: Modifiers::default(),
            },
        );
        assert_eq!(viewer.cursor_shape(1), CursorShape::Move);
        assert!(close(viewer.crosshair().unwrap().point[2], 6.0));
        assert_eq!(viewer.slice, 3);
        // With Shift, a press on the crosshair is the image's: W/L.
        let mut shifted = stacked();
        let centre = shifted.crosshair_on_screen(1).unwrap();
        drag_from(&mut shifted, 1, centre, Modifiers::SHIFT, 100.0, 0.0);
        assert_eq!(shifted.crosshair(), stacked().crosshair());
        assert_eq!(shifted.window.label(), "W 600 L 40");
    }

    // The owner's comment on SE-70: slice steps in every view.
    #[test]
    fn a_step_moves_the_native_slice_or_a_reformats_plane_within_the_stack() {
        let mut viewer = stacked();
        let scroll = |viewer: &mut Viewer, view: usize, slices: i32| {
            viewer.apply(view, Action::Scroll { slices })
        };
        // Native: the slice, and the crosshair's z with it.
        assert!(scroll(&mut viewer, NATIVE, 1).redraw);
        assert_eq!(viewer.slice, 1);
        assert!(close(viewer.crosshair().unwrap().point[2], 2.0));
        assert!(scroll(&mut viewer, NATIVE, i32::MAX).redraw);
        assert_eq!(viewer.slice, 5, "End: the last");
        assert!(close(viewer.crosshair().unwrap().point[2], 10.0));
        assert!(!scroll(&mut viewer, NATIVE, 1).redraw, "kept to the last");
        scroll(&mut viewer, NATIVE, i32::MIN);
        assert_eq!(viewer.slice, 0, "Home: the first");
        // Coronal: one row (0.5 mm) along y a step; the slice stays.
        let start = viewer.crosshair().unwrap().point;
        let coronal_before = viewer.frame(1).unwrap();
        assert!(scroll(&mut viewer, 1, 2).redraw);
        let point = viewer.crosshair().unwrap().point;
        assert!(close(point[1] - start[1], 1.0));
        assert!(close(point[0], start[0]) && close(point[2], start[2]));
        assert_eq!(viewer.slice, 0);
        assert_ne!(viewer.frame(1), Some(coronal_before), "its plane moved");
        // The other two views follow: both show the crosshair at its point.
        for view in [NATIVE, 2] {
            let frame = viewer.frame(view).unwrap();
            let (u, v) = viewer.crosshair().unwrap().to_view(&frame);
            let shown = frame.point(u, v);
            assert!(close(shown[1], point[1]), "view {view}");
        }
        // End and Home: the last row and the first.
        scroll(&mut viewer, 1, i32::MAX);
        assert!(close(viewer.crosshair().unwrap().point[1], 3.5));
        assert!(!scroll(&mut viewer, 1, 1).redraw, "kept within the stack");
        scroll(&mut viewer, 1, i32::MIN);
        assert!(close(viewer.crosshair().unwrap().point[1], 0.0));
        // Sagittal: one column (1 mm) along x a step.
        let x = viewer.crosshair().unwrap().point[0];
        scroll(&mut viewer, 2, -3);
        assert!(close(viewer.crosshair().unwrap().point[0], x - 3.0));
        // The wheel in a reformat steps it too.
        let before = viewer.crosshair().unwrap().point;
        viewer.input(
            2,
            RawInput::Wheel {
                at: Point::new(5.0, 5.0),
                dx: 0.0,
                dy: -1.0,
                modifiers: Modifiers::default(),
            },
        );
        assert!(close(viewer.crosshair().unwrap().point[0], before[0] + 1.0));
    }

    #[test]
    fn alt_arrows_nudge_the_crosshair_a_voxel_of_the_view() {
        let mut viewer = stacked();
        let start = viewer.crosshair().unwrap().point;
        // Native: across is a column (1 mm), down a row (0.5 mm).
        viewer.key(NATIVE, KeyCommand::NudgeCrosshair { right: 1, down: 2 });
        let point = viewer.crosshair().unwrap().point;
        assert!(close(point[0] - start[0], 1.0) && close(point[1] - start[1], 1.0));
        // Coronal: up one voxel along the normal, one slice (2 mm).
        viewer.key(1, KeyCommand::NudgeCrosshair { right: 0, down: -1 });
        assert!(close(viewer.crosshair().unwrap().point[2], 2.0));
        assert_eq!(viewer.slice, 1);
        // A viewer with no stack has no crosshair to move.
        let mut plain = viewer_without_stack();
        assert!(
            plain
                .key(NATIVE, KeyCommand::NudgeCrosshair { right: 1, down: 0 })
                .is_empty()
        );
        assert_eq!(plain.crosshair(), None);
        assert!(
            plain
                .apply(
                    NATIVE,
                    Action::JumpCrosshair {
                        at: Point::new(5.0, 5.0)
                    }
                )
                .is_empty()
        );
    }

    #[test]
    fn the_cursor_reads_the_patient_point_under_it_in_any_view() {
        let mut viewer = stacked();
        let at = viewer.views[2].to_screen(Point::new(1.0, 3.0));
        viewer.input(
            2,
            RawInput::Move {
                at,
                modifiers: Modifiers::default(),
            },
        );
        let (view, point) = viewer.cursor_point().unwrap();
        assert_eq!(view, 2);
        // Sagittal: y across from −0.25, z down from 11.
        assert!(close(point[1], 0.75) && close(point[2], 8.0));
        viewer.input(
            2,
            RawInput::Move {
                at: Point::new(1.0, 1.0),
                modifiers: Modifiers::default(),
            },
        );
        assert_eq!(viewer.cursor_point(), None, "off the image");
    }

    fn viewer_without_stack() -> Viewer {
        viewer()
    }

    fn drag_from(
        viewer: &mut Viewer,
        view: usize,
        start: Point,
        modifiers: Modifiers,
        dx: f32,
        dy: f32,
    ) {
        viewer.input(view, down(start, Button::Left, modifiers));
        let end = Point::new(start.x + dx, start.y + dy);
        viewer.input(view, RawInput::Move { at: end, modifiers });
        viewer.input(
            view,
            RawInput::Up {
                at: end,
                button: Button::Left,
                modifiers,
            },
        );
    }
}
