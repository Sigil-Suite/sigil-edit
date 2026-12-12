// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D view's camera (the Feature's 3D view controls): an orthographic
//! view of the patient, turned, zoomed and panned.
//!
//! Its orientation is three axes in LPS, one long and at right angles:
//! *right* and *down* across the view, and *into* it, away from the viewer
//! (right × down = into). A patient point is drawn at the view's centre,
//! plus the pan, plus its offset from the volume's centre along right and
//! down times the zoom (pixels per mm); its depth is its offset along
//! *into*, which the slab is measured in.
//!
//! - [`StandardView`]: anterior (the default and *reset*), left,
//!   posterior, right, superior and inferior; V steps through them in that
//!   order. Anterior looks at the patient's front, their Left on the view's
//!   right and their head up.
//! - [`Camera::orbit`] turns the patient about the view's down axis
//!   (across) and its right axis (up and down); [`Camera::roll`] about the
//!   view's depth. [`ORBIT_STEP`] and [`SNAP_ORBIT_STEP`] are the keys'
//!   steps, [`DRAG_DEGREES_PER_PX`] a drag's.
//! - [`Camera::fit`] centres the volume and zooms it to fill [`FIT_SHARE`]
//!   of the view.

use super::super::view::{Point, Size};
use super::super::volume::{Vec3, add_scaled, cross, dot, normalize, sub};
use super::placement::VolumeBox;
use super::slab::Ray;

/// The orbit and roll keys' step, in degrees.
pub const ORBIT_STEP: f64 = 1.0;

/// The step with Shift held, in degrees.
pub const SNAP_ORBIT_STEP: f64 = 5.0;

/// How far a drag turns the view, in degrees a pixel.
pub const DRAG_DEGREES_PER_PX: f64 = 0.5;

/// The share of the view's smaller side a fitted volume fills.
pub const FIT_SHARE: f64 = 0.8;

/// The most a view zooms in from fitted, and out.
const ZOOM_RANGE: f64 = 32.0;

/// One of the standard views, as a click on the figure or V picks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StandardView {
    /// From the patient's front.
    #[default]
    Anterior,
    /// From the patient's left side.
    Left,
    /// From behind.
    Posterior,
    /// From the patient's right side.
    Right,
    /// From above the head.
    Superior,
    /// From below the feet.
    Inferior,
}

impl StandardView {
    /// V's order.
    pub const ALL: [StandardView; 6] = [
        StandardView::Anterior,
        StandardView::Left,
        StandardView::Posterior,
        StandardView::Right,
        StandardView::Superior,
        StandardView::Inferior,
    ];

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            StandardView::Anterior => "Anterior",
            StandardView::Left => "Left",
            StandardView::Posterior => "Posterior",
            StandardView::Right => "Right",
            StandardView::Superior => "Superior",
            StandardView::Inferior => "Inferior",
        }
    }

    /// The next, as V gives it, round from the last to the first.
    pub fn next(self) -> StandardView {
        let at = Self::ALL.iter().position(|v| *v == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// Its axes: right, down and into, in LPS.
    pub fn axes(self) -> [Vec3; 3] {
        let (down, into) = match self {
            StandardView::Anterior => ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            StandardView::Posterior => ([0.0, 0.0, -1.0], [0.0, -1.0, 0.0]),
            StandardView::Left => ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]),
            StandardView::Right => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            StandardView::Superior => ([0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
            StandardView::Inferior => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        };
        [cross(down, into), down, into]
    }

    /// The view looking at the patient from `side`, a direction in LPS:
    /// the standard view whose viewer is nearest that side.
    pub fn from_side(side: Vec3) -> StandardView {
        *Self::ALL
            .iter()
            .max_by(|a, b| {
                let towards = |v: &StandardView| -dot(v.axes()[2], side);
                towards(a).total_cmp(&towards(b))
            })
            .unwrap_or(&StandardView::Anterior)
    }
}

/// `v` turned by `degrees` about `axis` (one long), by the right-hand rule.
pub fn rotate(v: Vec3, axis: Vec3, degrees: f64) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let along = dot(axis, v);
    let across = cross(axis, v);
    [0, 1, 2].map(|i| v[i] * cos + across[i] * sin + axis[i] * along * (1.0 - cos))
}

/// The 3D view's camera: see the module description.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Right, down and into, in LPS.
    axes: [Vec3; 3],
    /// The patient point at the view's centre, before the pan.
    centre: Vec3,
    /// Pixels per mm.
    zoom: f64,
    /// The zoom that fits the volume, which the zoom is kept near.
    fitted: f64,
    /// The pan, in pixels.
    pan: Point,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            axes: StandardView::Anterior.axes(),
            centre: [0.0; 3],
            zoom: 1.0,
            fitted: 1.0,
            pan: Point::new(0.0, 0.0),
        }
    }
}

impl Camera {
    /// From the front, centred on the origin, a pixel a mm.
    pub fn new() -> Self {
        Self::default()
    }

    /// Its axes: right, down and into, in LPS.
    pub fn axes(&self) -> [Vec3; 3] {
        self.axes
    }

    /// Pixels per mm.
    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    /// The pan, in pixels.
    pub fn pan(&self) -> Point {
        self.pan
    }

    /// The standard view it shows, if it shows one.
    pub fn standard_view(&self) -> Option<StandardView> {
        StandardView::ALL.into_iter().find(|view| {
            view.axes()
                .iter()
                .zip(&self.axes)
                .all(|(a, b)| dot(*a, *b) > 1.0 - 1e-9)
        })
    }

    /// Centres `volume` and zooms it to fill [`FIT_SHARE`] of a view of
    /// `size`, unpanned; the orientation is kept.
    pub fn fit(&mut self, volume: &VolumeBox, size: Size) {
        self.centre = volume.centre();
        self.pan = Point::new(0.0, 0.0);
        let extent = |axis: Vec3| 2.0 * volume.reach(axis).max(volume.reach(axis.map(|v| -v)));
        let (wide, high) = (extent(self.axes[0]), extent(self.axes[1]));
        let fit = (f64::from(size.width) / wide.max(1e-6))
            .min(f64::from(size.height) / high.max(1e-6))
            * FIT_SHARE;
        let fit = if fit.is_finite() && fit > 0.0 {
            fit
        } else {
            1.0
        };
        self.zoom = fit;
        self.fitted = fit;
    }

    /// Back to anterior, fitted.
    pub fn reset(&mut self, volume: &VolumeBox, size: Size) {
        self.axes = StandardView::Anterior.axes();
        self.fit(volume, size);
    }

    /// Shows `view`, keeping the zoom and pan.
    pub fn set_view(&mut self, view: StandardView) {
        self.axes = view.axes();
    }

    /// Turns the patient by `across` degrees about the view's down axis
    /// (positive: its front turns to the view's right) and `up` degrees
    /// about its right axis (positive: its front turns up).
    pub fn orbit(&mut self, across: f64, up: f64) {
        let [right, down, _] = self.axes;
        // Turning the patient one way is turning the camera the other.
        let turn = |v: Vec3| rotate(rotate(v, down, across), right, up);
        self.axes = self.axes.map(turn);
        self.tidy();
    }

    /// Turns the view by `degrees` about its depth: positive turns the
    /// patient clockwise on screen.
    pub fn roll(&mut self, degrees: f64) {
        let into = self.axes[2];
        self.axes = self.axes.map(|v| rotate(v, into, -degrees));
        self.tidy();
    }

    /// Keeps the axes one long and at right angles after many turns.
    fn tidy(&mut self) {
        let into = normalize(self.axes[2]);
        let right = normalize(sub(self.axes[0], into.map(|v| v * dot(self.axes[0], into))));
        self.axes = [right, cross(into, right), into];
    }

    /// Moves the image by `dx`, `dy` pixels.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.pan = Point::new(self.pan.x + dx, self.pan.y + dy);
        }
    }

    /// Zooms by `factor`, keeping the point under `anchor` in a view of
    /// `size` where it is; within [`ZOOM_RANGE`] of fitted either way.
    pub fn zoom_about(&mut self, anchor: Point, factor: f32, size: Size) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let zoom = (self.zoom * f64::from(factor))
            .clamp(self.fitted / ZOOM_RANGE, self.fitted * ZOOM_RANGE);
        let ratio = (zoom / self.zoom) as f32;
        let (cx, cy) = (
            size.width / 2.0 + self.pan.x,
            size.height / 2.0 + self.pan.y,
        );
        self.pan = Point::new(
            self.pan.x + (anchor.x - cx) * (1.0 - ratio),
            self.pan.y + (anchor.y - cy) * (1.0 - ratio),
        );
        self.zoom = zoom;
    }

    /// Where `point` is drawn in a view of `size`, in pixels, and its
    /// depth, in mm from the volume's centre, positive away from the
    /// viewer.
    pub fn project(&self, point: Vec3, size: Size) -> (f32, f32, f64) {
        let local = sub(point, self.centre);
        let [right, down, into] = self.axes;
        (
            size.width / 2.0 + self.pan.x + (dot(local, right) * self.zoom) as f32,
            size.height / 2.0 + self.pan.y + (dot(local, down) * self.zoom) as f32,
            dot(local, into),
        )
    }

    /// The patient point drawn at `at` in a view of `size`, at `depth`.
    pub fn unproject(&self, at: Point, depth: f64, size: Size) -> Vec3 {
        let [right, down, into] = self.axes;
        let x = f64::from(at.x - size.width / 2.0 - self.pan.x) / self.zoom;
        let y = f64::from(at.y - size.height / 2.0 - self.pan.y) / self.zoom;
        add_scaled(
            add_scaled(add_scaled(self.centre, right, x), down, y),
            into,
            depth,
        )
    }

    /// The ray of the pixel at `at` in a view of `size`.
    pub fn ray(&self, at: Point, size: Size) -> Ray {
        Ray {
            origin: self.unproject(at, 0.0, size),
            direction: self.axes[2],
        }
    }

    /// The depths `volume` spans, nearest first.
    pub fn depths(&self, volume: &VolumeBox) -> (f64, f64) {
        let into = self.axes[2];
        let depths = volume
            .corners
            .iter()
            .map(|corner| dot(sub(*corner, self.centre), into));
        depths.fold((f64::INFINITY, f64::NEG_INFINITY), |(near, far), d| {
            (near.min(d), far.max(d))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::volume::tests::axial;

    const SIZE: Size = Size::new(400.0, 300.0);

    fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    /// A 2 × 2 × 2 mm volume about (0.5, 0.5, 0.5).
    fn cube() -> VolumeBox {
        VolumeBox::of(&axial(&[(0.0, [0.0; 4]), (1.0, [0.0; 4])])).unwrap()
    }

    #[test]
    fn each_standard_view_is_right_handed_and_v_steps_through_them() {
        for view in StandardView::ALL {
            let [right, down, into] = view.axes();
            assert!(close(cross(right, down), into), "{view:?}");
        }
        // Anterior: the patient's Left on the right, head up, looking
        // Posterior.
        let [right, down, into] = StandardView::Anterior.axes();
        assert!(close(right, [1.0, 0.0, 0.0]));
        assert!(close(down, [0.0, 0.0, -1.0]));
        assert!(close(into, [0.0, 1.0, 0.0]));
        // From the feet: radiological, the patient's Left on the right.
        assert!(close(StandardView::Inferior.axes()[0], [1.0, 0.0, 0.0]));
        let mut view = StandardView::Anterior;
        let mut seen = Vec::new();
        for _ in 0..6 {
            view = view.next();
            seen.push(view.name());
        }
        assert_eq!(
            seen,
            [
                "Left",
                "Posterior",
                "Right",
                "Superior",
                "Inferior",
                "Anterior"
            ]
        );
        assert_eq!(
            StandardView::from_side([0.0, 0.0, 1.0]),
            StandardView::Superior
        );
        assert_eq!(
            StandardView::from_side([-1.0, 0.1, 0.0]),
            StandardView::Right
        );
    }

    #[test]
    fn fit_centres_the_volume_and_fills_most_of_the_view() {
        let mut camera = Camera::new();
        let volume = cube();
        camera.fit(&volume, SIZE);
        // 2 mm across in 300 px × 0.8.
        assert!((camera.zoom() - 120.0).abs() < 1e-9);
        let (x, y, depth) = camera.project(volume.centre(), SIZE);
        assert_eq!((x, y), (200.0, 150.0));
        assert_eq!(depth, 0.0);
        assert_eq!(camera.depths(&volume), (-1.0, 1.0));
        // The patient's Left is right of the centre, the head above it.
        let (left, _, _) = camera.project([1.5, 0.5, 0.5], SIZE);
        let (_, head, _) = camera.project([0.5, 0.5, 1.5], SIZE);
        assert!(left > 200.0 && head < 150.0);
    }

    #[test]
    fn project_and_unproject_are_inverse_through_turns_zoom_and_pan() {
        let mut camera = Camera::new();
        camera.fit(&cube(), SIZE);
        camera.orbit(30.0, -20.0);
        camera.roll(15.0);
        camera.pan_by(12.0, -7.0);
        camera.zoom_about(Point::new(50.0, 60.0), 1.5, SIZE);
        let point = [0.3, -0.7, 1.9];
        let (x, y, depth) = camera.project(point, SIZE);
        let back = camera.unproject(Point::new(x, y), depth, SIZE);
        assert!(
            back.iter().zip(&point).all(|(a, b)| (a - b).abs() < 1e-4),
            "{back:?}"
        );
        let ray = camera.ray(Point::new(x, y), SIZE);
        assert!(close(ray.direction, camera.axes()[2]));
        let on = add_scaled(ray.origin, ray.direction, depth);
        assert!(on.iter().zip(&point).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn orbit_and_roll_turn_and_turn_back() {
        let mut camera = Camera::new();
        // 90° across: the patient's front turns to the right, so the view
        // looks at their right side.
        camera.orbit(90.0, 0.0);
        assert_eq!(camera.standard_view(), Some(StandardView::Right));
        camera.orbit(-90.0, 0.0);
        assert_eq!(camera.standard_view(), Some(StandardView::Anterior));
        // 90° up: the front turns up, so the view looks from the feet.
        camera.orbit(0.0, 90.0);
        assert_eq!(camera.standard_view(), Some(StandardView::Inferior));
        camera.orbit(0.0, -90.0);
        camera.roll(90.0);
        assert_eq!(camera.standard_view(), None);
        // Rolled clockwise: the head, up before, is at the right.
        let (x, y, _) = camera.project([0.0, 0.0, 10.0], SIZE);
        assert!(x > 200.0 && (y - 150.0).abs() < 1e-3);
        camera.roll(-90.0);
        assert_eq!(camera.standard_view(), Some(StandardView::Anterior));
        // Many small steps keep the axes square.
        for _ in 0..360 {
            camera.orbit(ORBIT_STEP, SNAP_ORBIT_STEP);
        }
        let [r, d, i] = camera.axes();
        assert!(dot(r, d).abs() < 1e-9 && (dot(i, i) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn reset_is_anterior_and_fitted_and_set_view_keeps_the_zoom() {
        let volume = cube();
        let mut camera = Camera::new();
        camera.fit(&volume, SIZE);
        camera.orbit(40.0, 10.0);
        camera.zoom_about(Point::new(0.0, 0.0), 2.0, SIZE);
        camera.pan_by(5.0, 5.0);
        camera.set_view(StandardView::Superior);
        assert_eq!(camera.standard_view(), Some(StandardView::Superior));
        assert!((camera.zoom() - 240.0).abs() < 1e-9);
        camera.reset(&volume, SIZE);
        assert_eq!(camera.standard_view(), Some(StandardView::Anterior));
        assert!((camera.zoom() - 120.0).abs() < 1e-9);
        assert_eq!(camera.pan(), Point::new(0.0, 0.0));
    }

    #[test]
    fn zoom_keeps_the_anchor_and_stays_within_range() {
        let volume = cube();
        let mut camera = Camera::new();
        camera.fit(&volume, SIZE);
        let anchor = Point::new(250.0, 100.0);
        let under = camera.unproject(anchor, 0.0, SIZE);
        camera.zoom_about(anchor, 2.0, SIZE);
        let (x, y, _) = camera.project(under, SIZE);
        assert!((x - 250.0).abs() < 1e-3 && (y - 100.0).abs() < 1e-3);
        for _ in 0..100 {
            camera.zoom_about(anchor, 2.0, SIZE);
        }
        assert!((camera.zoom() - 120.0 * 32.0).abs() < 1e-6);
        camera.zoom_about(anchor, f32::NAN, SIZE);
        assert!((camera.zoom() - 120.0 * 32.0).abs() < 1e-6);
    }
}
