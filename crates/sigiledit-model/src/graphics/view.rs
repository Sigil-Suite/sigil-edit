// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Zoom, fit and pan of one 2D view (requirement 11.1; the Feature's 2D
//! view controls), as pure functions.
//!
//! A view shows its image at `scale` screen pixels per image unit, with
//! the image's top-left corner at `pan`, in the view's own pixels: a screen
//! point `p` shows the image point `(p − pan) / scale`. The 2D views'
//! images are in millimetres (SE-70), so a slice of unequal pixel spacing
//! is drawn true to size. Zooming keeps the image point under the anchor
//! fixed ([`zoom_about`]). The scale runs from the one that fits the image
//! in the view up to [`MAX_SCALE`] screen pixels per voxel: a view in mm
//! passes [`max_scale`] of its smallest voxel.

/// A point in a view, in its pixels from its top-left corner; or a
/// distance between two.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Rightwards.
    pub x: f32,
    /// Downwards.
    pub y: f32,
}

impl Point {
    /// The point at `x`, `y`.
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    /// How far it is from `other`.
    pub fn distance(self, other: Point) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// A width and a height, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// The width.
    pub width: f32,
    /// The height.
    pub height: f32,
}

impl Size {
    /// The size `width` × `height`.
    pub const fn new(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    /// Whether it has no area.
    pub fn is_empty(self) -> bool {
        !(self.width > 0.0 && self.height > 0.0)
    }
}

/// The most a view zooms in: one voxel is 32 screen pixels.
pub const MAX_SCALE: f32 = 32.0;

/// The most a view in mm zooms in, in screen pixels per mm, when its
/// smallest voxel is `voxel` mm: [`MAX_SCALE`] pixels for that voxel.
pub fn max_scale(voxel: f64) -> f32 {
    if voxel.is_finite() && voxel > 0.0 {
        (f64::from(MAX_SCALE) / voxel) as f32
    } else {
        MAX_SCALE
    }
}

/// How much one wheel notch, with Ctrl, zooms: ×1.15 in, ÷1.15 out.
pub const WHEEL_NOTCH_ZOOM: f32 = 1.15;

/// How far a right-drag goes to double (up) or halve (down) the zoom.
pub const DRAG_PIXELS_PER_DOUBLING: f32 = 200.0;

/// The pan that keeps the image point under `anchor` fixed when the scale
/// goes from `scale` to `new_scale`: `pan′ = a − ((a − pan) / s)·s′`.
pub fn zoom_about(anchor: Point, pan: Point, scale: f32, new_scale: f32) -> Point {
    let image = |a: f32, p: f32| (a - p) / scale;
    Point {
        x: anchor.x - image(anchor.x, pan.x) * new_scale,
        y: anchor.y - image(anchor.y, pan.y) * new_scale,
    }
}

/// The scale and pan that fit `image` whole in `view`, centred.
pub fn fit(view: Size, image: Size) -> (f32, Point) {
    if view.is_empty() || image.is_empty() {
        return (1.0, Point::default());
    }
    let scale = (view.width / image.width).min(view.height / image.height);
    let pan = Point {
        x: (view.width - image.width * scale) / 2.0,
        y: (view.height - image.height * scale) / 2.0,
    };
    (scale, pan)
}

/// `scale` kept between `fit_scale`, the scale that fits, and `max`
/// (such as [`MAX_SCALE`]); an image so small that it fits at more than
/// `max` keeps its fit.
pub fn clamp_scale(scale: f32, fit_scale: f32, max: f32) -> f32 {
    let high = max.max(fit_scale);
    if scale.is_nan() {
        return fit_scale;
    }
    scale.clamp(fit_scale, high)
}

/// `pan` moved by `dx`, `dy` screen pixels.
pub fn pan_by(pan: Point, dx: f32, dy: f32) -> Point {
    Point {
        x: pan.x + dx,
        y: pan.y + dy,
    }
}

/// The zoom factor of `notches` wheel notches with Ctrl: up (positive)
/// zooms in.
pub fn wheel_zoom_factor(notches: f32) -> f32 {
    WHEEL_NOTCH_ZOOM.powf(notches)
}

/// The zoom factor of a right-drag of `dy` screen pixels: up (negative
/// `dy`) zooms in, doubling every [`DRAG_PIXELS_PER_DOUBLING`].
pub fn drag_zoom_factor(dy: f32) -> f32 {
    2f32.powf(-dy / DRAG_PIXELS_PER_DOUBLING)
}

/// How one view shows its image: its scale and pan, and whether it is
/// fitted, so that it fits again when the view is resized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewTransform {
    /// Screen pixels per image pixel.
    pub scale: f32,
    /// Where the image's top-left corner is, in the view's pixels.
    pub pan: Point,
    /// Fitted, and not zoomed or panned since.
    pub fitted: bool,
}

impl Default for ViewTransform {
    fn default() -> Self {
        ViewTransform {
            scale: 1.0,
            pan: Point::default(),
            fitted: true,
        }
    }
}

impl ViewTransform {
    /// Fits `image` in `view`.
    pub fn fit(&mut self, view: Size, image: Size) {
        let (scale, pan) = fit(view, image);
        *self = ViewTransform {
            scale,
            pan,
            fitted: true,
        };
    }

    /// The view is now `view`: fits again if it was fitted.
    pub fn resize(&mut self, view: Size, image: Size) {
        if self.fitted {
            self.fit(view, image);
        }
    }

    /// Zooms by `factor` about `anchor`, within the range from fit to
    /// `max` ([`max_scale`]).
    pub fn zoom(&mut self, anchor: Point, factor: f32, view: Size, image: Size, max: f32) {
        let (fit_scale, _) = fit(view, image);
        let scale = clamp_scale(self.scale * factor, fit_scale, max);
        if scale == self.scale {
            return;
        }
        self.pan = zoom_about(anchor, self.pan, self.scale, scale);
        self.scale = scale;
        self.fitted = false;
    }

    /// Pans by `dx`, `dy` screen pixels.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.pan = pan_by(self.pan, dx, dy);
        self.fitted = false;
    }

    /// The image point, in image pixels from its top-left corner, shown at
    /// the screen point `at`.
    pub fn to_image(&self, at: Point) -> Point {
        Point {
            x: (at.x - self.pan.x) / self.scale,
            y: (at.y - self.pan.y) / self.scale,
        }
    }

    /// The screen point that shows the image point `at`.
    pub fn to_screen(&self, at: Point) -> Point {
        Point {
            x: at.x * self.scale + self.pan.x,
            y: at.y * self.scale + self.pan.y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Point, b: Point) -> bool {
        a.distance(b) < 1e-3
    }

    #[test]
    fn zoom_keeps_the_image_point_under_the_anchor_fixed() {
        let pan = Point::new(10.0, 20.0);
        let anchor = Point::new(110.0, 70.0);
        for (scale, new_scale) in [(1.0, 2.0), (2.0, 1.15), (3.0, 0.5)] {
            let before = ViewTransform {
                scale,
                pan,
                fitted: false,
            };
            let after = ViewTransform {
                scale: new_scale,
                pan: zoom_about(anchor, pan, scale, new_scale),
                fitted: false,
            };
            assert!(close(after.to_image(anchor), before.to_image(anchor)));
        }
        // By the formula: a − ((a − pan) / s)·s′.
        assert_eq!(
            zoom_about(anchor, pan, 1.0, 2.0),
            Point::new(110.0 - 100.0 * 2.0, 70.0 - 50.0 * 2.0)
        );
        // Zooming by 1 changes nothing.
        assert_eq!(zoom_about(anchor, pan, 2.0, 2.0), pan);
    }

    #[test]
    fn fit_centres_the_whole_image() {
        let (scale, pan) = fit(Size::new(400.0, 300.0), Size::new(100.0, 100.0));
        assert_eq!(scale, 3.0);
        assert_eq!(pan, Point::new(50.0, 0.0));
        assert_eq!(
            fit(Size::new(0.0, 300.0), Size::new(100.0, 100.0)),
            (1.0, Point::default())
        );
    }

    #[test]
    fn the_scale_runs_from_fit_to_32_pixels_a_voxel() {
        assert_eq!(clamp_scale(0.5, 0.75, MAX_SCALE), 0.75);
        assert_eq!(clamp_scale(10.0, 0.75, MAX_SCALE), 10.0);
        assert_eq!(clamp_scale(40.0, 0.75, MAX_SCALE), 32.0);
        // A tiny image that fits at more than 32 keeps its fit.
        assert_eq!(clamp_scale(40.0, 50.0, MAX_SCALE), 50.0);
        assert_eq!(clamp_scale(f32::NAN, 0.75, MAX_SCALE), 0.75);
        // In mm, with 0.5 mm voxels: 32 pixels a voxel is 64 a mm.
        assert_eq!(max_scale(0.5), 64.0);
        assert_eq!(clamp_scale(100.0, 0.75, max_scale(0.5)), 64.0);
        assert_eq!(max_scale(2.0), 16.0);
        assert_eq!(max_scale(0.0), MAX_SCALE);
    }

    #[test]
    fn steps_are_115_a_notch_and_double_a_200_pixel_drag() {
        assert!((wheel_zoom_factor(1.0) - 1.15).abs() < 1e-6);
        assert!((wheel_zoom_factor(-2.0) - 1.0 / (1.15 * 1.15)).abs() < 1e-6);
        assert!((drag_zoom_factor(-200.0) - 2.0).abs() < 1e-6);
        assert!((drag_zoom_factor(200.0) - 0.5).abs() < 1e-6);
        assert_eq!(drag_zoom_factor(0.0), 1.0);
    }

    #[test]
    fn a_transform_zooms_within_range_pans_and_refits_only_while_fitted() {
        let view = Size::new(200.0, 200.0);
        let image = Size::new(100.0, 100.0);
        let mut transform = ViewTransform::default();
        transform.fit(view, image);
        assert_eq!(transform.scale, 2.0);
        // Zooming out past fit stays at fit, and still counts as fitted.
        transform.zoom(Point::new(10.0, 10.0), 0.5, view, image, MAX_SCALE);
        assert_eq!(transform.scale, 2.0);
        assert!(transform.fitted);
        let anchor = Point::new(50.0, 150.0);
        let under = transform.to_image(anchor);
        transform.zoom(anchor, 4.0, view, image, MAX_SCALE);
        assert_eq!(transform.scale, 8.0);
        assert!(close(transform.to_image(anchor), under));
        assert!(!transform.fitted);
        transform.zoom(anchor, 100.0, view, image, MAX_SCALE);
        assert_eq!(transform.scale, MAX_SCALE);
        transform.pan(5.0, -5.0);
        let pan = transform.pan;
        // Resized, a zoomed view keeps its zoom; a fitted one fits again.
        transform.resize(Size::new(400.0, 400.0), image);
        assert_eq!((transform.scale, transform.pan), (MAX_SCALE, pan));
        transform.fit(view, image);
        transform.resize(Size::new(400.0, 400.0), image);
        assert_eq!(transform.scale, 4.0);
        assert!(close(
            transform.to_screen(transform.to_image(anchor)),
            anchor
        ));
    }
}
