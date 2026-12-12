// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What is drawn over a rendered view (Graphics page; Graphics edge cases
//! page): the crosshair's two dashed #DB8FDB lines through the whole view,
//! the dashed #F2B36B lines along each edge of a reformat's missing-slice
//! band, and the RT overlays: a structure's contours as lines
//! ([`Polyline`]) and as fill ([`FillSpans`]), and a dose's colour wash
//! ([`Wash`]), whose isodose lines are polylines too; and, for the beam's-
//! eye view (SE-78), filled rectangles ([`FilledRect`]), its MLC's leaves.
//!
//! Everything is drawn onto the [`RgbaImage`] the renderer read back, from
//! plain numbers in the image's pixels, so it needs no second draw on the
//! device and can be checked pixel by pixel. [`Overlay`] is one of them,
//! and [`draw_overlay`] draws any: a view draws its overlays in order, the
//! dose's wash and isodose lines first, then the fills and contours, and
//! the dashed lines over them.

use crate::offscreen::{Colormap, RgbaImage, ViewParams, is_blank, sample, view_to_source};

/// Which way a line runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineAxis {
    /// Across, at a height `at`.
    Horizontal,
    /// Down, at a distance `at` from the left.
    Vertical,
}

/// One dashed, axis-aligned line, in the image's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DashedLine {
    /// Which way it runs.
    pub axis: LineAxis,
    /// Where it is across it: the line covers the pixels whose centres are
    /// within half its `width` of `at`.
    pub at: f32,
    /// Its thickness, in pixels; at least one pixel is always drawn, a line
    /// thinner than that as faint as it is thin ([`ink`]).
    pub width: f32,
    /// A dash's length, then a gap's, in pixels. Dashes start at the
    /// image's edge, so a line's pattern does not move as it moves.
    pub dash: f32,
    /// The gap between dashes.
    pub gap: f32,
    /// Its colour: red, green, blue, alpha.
    pub colour: [u8; 4],
}

/// Whether the pixel at `along` along a line is in a dash.
fn in_dash(along: u32, dash: f32, gap: f32) -> bool {
    let period = (dash + gap).max(1.0);
    (along as f32 + 0.5).rem_euclid(period) < dash.max(1.0)
}

/// Draws `line` over `image`, blending its colour by its alpha. A line
/// outside the image draws nothing.
pub fn draw_dashed_line(image: &mut RgbaImage, line: &DashedLine) {
    if !line.at.is_finite() {
        return;
    }
    let half = line.width.max(1.0) / 2.0;
    let (across, along) = match line.axis {
        LineAxis::Horizontal => (image.height, image.width),
        LineAxis::Vertical => (image.width, image.height),
    };
    let first = (line.at - half).round().max(0.0);
    let last = (line.at + half).round().min(across as f32);
    if first >= last && !(line.at >= 0.0 && line.at < across as f32) {
        return;
    }
    // At least one pixel thick: the one under `at`.
    let (first, last) = if first >= last {
        (line.at.floor(), line.at.floor() + 1.0)
    } else {
        (first, last)
    };
    let colour = ink(line.colour, line.width);
    let alpha = f32::from(colour[3]) / 255.0;
    for a in first as u32..last as u32 {
        for b in 0..along {
            if !in_dash(b, line.dash, line.gap) {
                continue;
            }
            let (x, y) = match line.axis {
                LineAxis::Horizontal => (b, a),
                LineAxis::Vertical => (a, b),
            };
            let index = ((y * image.width + x) * 4) as usize;
            let Some(pixel) = image.pixels.get_mut(index..index + 4) else {
                continue;
            };
            blend_pixel(pixel, colour, alpha);
        }
    }
}

/// A line through points, such as a contour, in the image's pixels: a
/// pixel is on it when its centre is within half its `width` of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    /// Its points, across and down, in pixels from the image's top-left
    /// corner.
    pub points: Vec<(f32, f32)>,
    /// Whether the last point joins the first.
    pub closed: bool,
    /// Its thickness, in pixels; at least one pixel is always drawn, a line
    /// thinner than that as faint as it is thin ([`ink`]).
    pub width: f32,
    /// Its colour: red, green, blue, alpha.
    pub colour: [u8; 4],
}

/// `colour` as a line `width` pixels thick draws it: as it is, or, a line
/// thinner than a pixel being drawn one pixel thick, with its alpha times
/// its width, so that it lays as much colour as it would at its width.
pub fn ink(colour: [u8; 4], width: f32) -> [u8; 4] {
    if width >= 1.0 || width.is_nan() {
        return colour;
    }
    let alpha = (f32::from(colour[3]) * width.max(0.0)).round() as u8;
    [colour[0], colour[1], colour[2], alpha]
}

/// The interior of a shape, row by row: each row of the image, from the
/// top, with the spans across it that are inside. A pixel is inside when
/// its centre is in a span: from its start, up to and not at its end.
#[derive(Clone, Debug, PartialEq)]
pub struct FillSpans {
    /// Each row and its spans, in pixels from the image's left.
    pub rows: Vec<(u32, Vec<(f32, f32)>)>,
    /// Its colour: red, green, blue, alpha. A fill is see-through, so the
    /// image shows under it.
    pub colour: [u8; 4],
}

/// See-through colours laid over the image from values on a grid of their
/// own, such as a dose's colour wash. Each output pixel takes the value at
/// its centre, mapped as the renderer maps a slice ([`ViewParams`]'s scale
/// and pan, [`view_to_source`]) and sampled as the renderer samples one
/// ([`sample`]): interpolated between the grid's values, never across a
/// [`BLANK`](crate::BLANK) one. So a wash on the image's grid sits exactly on
/// it, and is as smooth as the image under it. The value is coloured from
/// a table ([`Wash::colour`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Wash {
    /// Its values across.
    pub width: u32,
    /// Its values down.
    pub height: u32,
    /// Its values, row by row from the top left, such as a dose; `BLANK`
    /// where there is none.
    pub values: Vec<f32>,
    /// The colours of the values from `range[0]` to `range[1]`, evenly
    /// spaced, the first at `range[0]` and the last at `range[1]`: red,
    /// green, blue, alpha. A colour of alpha 0 draws nothing.
    pub colours: Vec<[u8; 4]>,
    /// The values the colours run between. A value below `range[0]` draws
    /// nothing; one above `range[1]`, the last colour.
    pub range: [f32; 2],
    /// Output pixels per value, across then down; above 0.
    pub scale: [f32; 2],
    /// Where its top-left corner is drawn: x, then y.
    pub pan: [f32; 2],
}

impl Wash {
    /// The colour `value` is drawn in: the table's nearest to it, the last
    /// above the range; `None` below it, where it is blank, or with no
    /// colours.
    pub fn colour(&self, value: f32) -> Option<[u8; 4]> {
        let [from, to] = self.range;
        if is_blank(value) || value.is_nan() || value < from || self.colours.is_empty() {
            return None;
        }
        let last = self.colours.len() - 1;
        let index = if to > from {
            (((value - from) / (to - from)) * last as f32).round() as usize
        } else {
            last
        };
        Some(self.colours[index.min(last)])
    }
}

/// One thing drawn over a view.
#[derive(Clone, Debug, PartialEq)]
pub enum Overlay {
    /// A dashed, axis-aligned line.
    Dashed(DashedLine),
    /// A line through points.
    Polyline(Polyline),
    /// A filled interior.
    Fill(FillSpans),
    /// A see-through picture, such as a colour wash.
    Wash(Wash),
}

/// Draws `overlay` over `image`.
pub fn draw_overlay(image: &mut RgbaImage, overlay: &Overlay) {
    match overlay {
        Overlay::Dashed(line) => draw_dashed_line(image, line),
        Overlay::Polyline(line) => draw_polyline(image, line),
        Overlay::Fill(fill) => draw_fill(image, fill),
        Overlay::Wash(wash) => draw_wash(image, wash),
    }
}

/// Draws `wash` over `image`, each output pixel blended with the colour of
/// the value sampled at its centre, by that colour's alpha: see [`Wash`]. A
/// wash whose values are fewer than its size says, or whose scale is not
/// above 0, draws nothing.
pub fn draw_wash(image: &mut RgbaImage, wash: &Wash) {
    if wash.width == 0
        || wash.height == 0
        || wash.values.len() < (wash.width as usize) * (wash.height as usize)
        || !(wash.scale[0] > 0.0 && wash.scale[1] > 0.0)
        || !wash.pan.iter().all(|p| p.is_finite())
    {
        return;
    }
    let params = ViewParams {
        scale: wash.scale,
        pan: wash.pan,
        colormap: Colormap::Gray,
        invert: false,
    };
    for y in 0..image.height {
        for x in 0..image.width {
            let Some(at) = view_to_source(x, y, &params, wash.width, wash.height) else {
                continue;
            };
            let value = sample(
                |column, row| wash.values[(row * wash.width + column) as usize],
                wash.width,
                wash.height,
                at,
            );
            if let Some(colour) = wash.colour(value)
                && colour[3] > 0
            {
                blend(image, x, y, colour);
            }
        }
    }
}

/// Blends `colour`, by its alpha, over the pixel at `x`, `y` of `image`.
pub(crate) fn blend(image: &mut RgbaImage, x: u32, y: u32, colour: [u8; 4]) {
    if x >= image.width || y >= image.height {
        return;
    }
    let index = ((y * image.width + x) * 4) as usize;
    let Some(pixel) = image.pixels.get_mut(index..index + 4) else {
        return;
    };
    blend_pixel(pixel, colour, f32::from(colour[3]) / 255.0);
}

/// Lays `colour`, at `alpha`, over one RGBA `pixel`. Over an opaque pixel
/// the result is opaque; over a transparent or translucent one (the
/// beam's-eye view's picture over its DRR, SE-79) it keeps what shows
/// through: the alphas add as one layer over another.
fn blend_pixel(pixel: &mut [u8], colour: [u8; 4], alpha: f32) {
    let under_alpha = f32::from(pixel[3]) / 255.0;
    if under_alpha >= 1.0 {
        for channel in 0..3 {
            let under = f32::from(pixel[channel]);
            let over = f32::from(colour[channel]);
            pixel[channel] = (under * (1.0 - alpha) + over * alpha).round() as u8;
        }
        pixel[3] = 255;
        return;
    }
    let out = alpha + under_alpha * (1.0 - alpha);
    if out <= 0.0 {
        return;
    }
    for channel in 0..3 {
        let under = f32::from(pixel[channel]) * under_alpha * (1.0 - alpha);
        let over = f32::from(colour[channel]) * alpha;
        pixel[channel] = ((under + over) / out).round().clamp(0.0, 255.0) as u8;
    }
    pixel[3] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// How far `p` is from the segment `a`–`b`.
pub(crate) fn distance_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (a.0 + t * dx, a.1 + t * dy);
    (p.0 - x).hypot(p.1 - y)
}

/// Draws `line` over `image`, each pixel once, blending its colour by its
/// alpha; what lies outside the image is left out. A line with a point
/// that is not a number draws nothing.
pub fn draw_polyline(image: &mut RgbaImage, line: &Polyline) {
    let points = &line.points;
    if points.is_empty()
        || image.width == 0
        || image.height == 0
        || points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite())
    {
        return;
    }
    let half = line.width.max(1.0) / 2.0;
    let mut segments: Vec<((f32, f32), (f32, f32))> =
        points.windows(2).map(|pair| (pair[0], pair[1])).collect();
    if line.closed && points.len() > 2 {
        segments.push((points[points.len() - 1], points[0]));
    }
    if segments.is_empty() {
        segments.push((points[0], points[0]));
    }
    // Each segment covers only the pixels near it, so the work follows the
    // line's length, not the area it encloses. The pixels are gathered
    // first and blended once each, so a see-through line is not darker
    // where its segments meet.
    let mut covered: Vec<usize> = Vec::new();
    for (a, b) in &segments {
        segment_pixels(image.width, image.height, *a, *b, half, |x, y| {
            covered.push((y * image.width + x) as usize);
        });
    }
    covered.sort_unstable();
    covered.dedup();
    let width = image.width as usize;
    let colour = ink(line.colour, line.width);
    for index in covered {
        blend(
            image,
            (index % width) as u32,
            (index / width) as u32,
            colour,
        );
    }
}

/// Calls `on` with each pixel of a `width` × `height` image whose centre is
/// within `half` of the segment `a`–`b`. Row by row, it looks only across
/// the part of the row the segment's band can reach, so a segment costs
/// about its length times its thickness.
fn segment_pixels(
    width: u32,
    height: u32,
    a: (f32, f32),
    b: (f32, f32),
    half: f32,
    mut on: impl FnMut(u32, u32),
) {
    for (y, xs) in segment_rows(width, height, a, b, half) {
        let centre_y = y as f32 + 0.5;
        for x in xs {
            if distance_to_segment((x as f32 + 0.5, centre_y), a, b) <= half {
                on(x, y);
            }
        }
    }
}

/// The pixels [`segment_pixels`] looks at: each row of a `width` × `height`
/// image the band of half-width `half` around `a`–`b` can reach, with the
/// columns across it that the band can reach in that row.
fn segment_rows(
    width: u32,
    height: u32,
    a: (f32, f32),
    b: (f32, f32),
    half: f32,
) -> impl Iterator<Item = (u32, std::ops::Range<u32>)> {
    let first_y = (a.1.min(b.1) - half - 1.0).floor().max(0.0);
    let last_y = (a.1.max(b.1) + half + 1.0).ceil().min(height as f32);
    let rows = if first_y < last_y {
        first_y as u32..last_y as u32
    } else {
        0..0
    };
    let dy = b.1 - a.1;
    rows.filter_map(move |y| {
        let centre_y = y as f32 + 0.5;
        // The part of the segment within `half` of this row's centre line,
        // as a range of its parameter t in [0, 1].
        let (t0, t1) = if dy == 0.0 {
            if (a.1 - centre_y).abs() > half {
                return None;
            }
            (0.0, 1.0)
        } else {
            let p = (centre_y - half - a.1) / dy;
            let q = (centre_y + half - a.1) / dy;
            (p.min(q).max(0.0), p.max(q).min(1.0))
        };
        if t0 > t1 {
            return None;
        }
        let x0 = a.0 + t0 * (b.0 - a.0);
        let x1 = a.0 + t1 * (b.0 - a.0);
        let first_x = (x0.min(x1) - half - 1.0).floor().max(0.0);
        let last_x = (x0.max(x1) + half + 1.0).ceil().min(width as f32);
        (first_x < last_x).then_some((y, first_x as u32..last_x as u32))
    })
}

/// Fills `fill`'s spans over `image`, blending its colour by its alpha;
/// rows and spans outside the image are left out.
pub fn draw_fill(image: &mut RgbaImage, fill: &FillSpans) {
    for (row, spans) in &fill.rows {
        if *row >= image.height {
            continue;
        }
        for (start, end) in spans {
            if !start.is_finite() || !end.is_finite() {
                continue;
            }
            // Pixel x is inside when start <= x + 0.5 < end.
            let first = (start - 0.5).ceil().max(0.0);
            let last = (end - 0.5).ceil().min(image.width as f32);
            if first >= last {
                continue;
            }
            for x in first as u32..last as u32 {
                blend(image, x, *row, fill.colour);
            }
        }
    }
}

/// A filled, axis-aligned rectangle, in the image's pixels, such as one of
/// the beam's-eye view's MLC leaves: a pixel is inside when its centre is,
/// from `left` up to and not at `right`, and from `top` up to and not at
/// `bottom`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilledRect {
    /// Its left edge.
    pub left: f32,
    /// Its top edge.
    pub top: f32,
    /// Its right edge.
    pub right: f32,
    /// Its bottom edge.
    pub bottom: f32,
    /// Its colour: red, green, blue, alpha.
    pub colour: [u8; 4],
}

/// Fills `rect` over `image`, blending its colour by its alpha; the part
/// outside the image, and a rectangle with an edge that is not a number, is
/// left out.
pub fn draw_rect(image: &mut RgbaImage, rect: &FilledRect) {
    let edges = [rect.left, rect.top, rect.right, rect.bottom];
    if edges.iter().any(|edge| !edge.is_finite()) {
        return;
    }
    // Pixel x is inside when left <= x + 0.5 < right.
    let first_x = (rect.left - 0.5).ceil().max(0.0);
    let last_x = (rect.right - 0.5).ceil().min(image.width as f32);
    let first_y = (rect.top - 0.5).ceil().max(0.0);
    let last_y = (rect.bottom - 0.5).ceil().min(image.height as f32);
    if first_x >= last_x || first_y >= last_y {
        return;
    }
    for y in first_y as u32..last_y as u32 {
        for x in first_x as u32..last_x as u32 {
            blend(image, x, y, rect.colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn black(width: u32, height: u32) -> RgbaImage {
        RgbaImage {
            width,
            height,
            pixels: [0, 0, 0, 255].repeat((width * height) as usize),
        }
    }

    fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * image.width + x) * 4) as usize;
        image.pixels[index..index + 4].try_into().unwrap()
    }

    const PINK: [u8; 4] = [0xDB, 0x8F, 0xDB, 255];

    // Second review of PR 449: a view drawn coarse draws its lines at a
    // quarter of a pixel, which used to be drawn a whole coarse pixel
    // wide, four times their width once shown. Now such a line is drawn
    // one pixel thick and a quarter as strong, as much colour as it lays
    // at full size.
    #[test]
    fn a_line_thinner_than_a_pixel_is_drawn_one_pixel_thick_and_as_faint() {
        assert_eq!(ink(PINK, 1.5), PINK);
        assert_eq!(ink(PINK, 1.0), PINK);
        assert_eq!(ink(PINK, 0.25), [0xDB, 0x8F, 0xDB, 64]);
        assert_eq!(ink([255, 255, 255, 128], 0.5), [255, 255, 255, 64]);
        assert_eq!(ink(PINK, -1.0)[3], 0);
        assert_eq!(ink(PINK, f32::NAN), PINK);
        let mut image = black(6, 6);
        draw_polyline(
            &mut image,
            &Polyline {
                points: vec![(0.0, 2.5), (6.0, 2.5)],
                closed: false,
                width: 0.25,
                colour: [200, 200, 200, 255],
            },
        );
        assert_eq!(pixel(&image, 3, 2), [50, 50, 50, 255]);
        assert_eq!(pixel(&image, 3, 1), [0, 0, 0, 255]);
        assert_eq!(pixel(&image, 3, 3), [0, 0, 0, 255]);
        let mut image = black(6, 6);
        draw_dashed_line(
            &mut image,
            &DashedLine {
                axis: LineAxis::Vertical,
                at: 2.5,
                width: 0.25,
                dash: 10.0,
                gap: 0.0,
                colour: [200, 200, 200, 255],
            },
        );
        assert_eq!(pixel(&image, 2, 3), [50, 50, 50, 255]);
        assert_eq!(pixel(&image, 1, 3), [0, 0, 0, 255]);
    }

    #[test]
    fn a_dashed_line_alternates_dash_and_gap_from_the_edge() {
        let mut image = black(10, 6);
        draw_dashed_line(
            &mut image,
            &DashedLine {
                axis: LineAxis::Horizontal,
                at: 2.5,
                width: 1.0,
                dash: 3.0,
                gap: 2.0,
                colour: PINK,
            },
        );
        let row: Vec<bool> = (0..10).map(|x| pixel(&image, x, 2) == PINK).collect();
        assert_eq!(
            row,
            [
                true, true, true, false, false, true, true, true, false, false
            ]
        );
        // Only its row.
        assert!((0..10).all(|x| pixel(&image, x, 1) == [0, 0, 0, 255]));
        assert!((0..10).all(|x| pixel(&image, x, 3) == [0, 0, 0, 255]));
    }

    #[test]
    fn a_vertical_line_runs_down_and_one_outside_draws_nothing() {
        let mut image = black(4, 8);
        let line = DashedLine {
            axis: LineAxis::Vertical,
            at: 1.2,
            width: 1.0,
            dash: 4.0,
            gap: 4.0,
            colour: PINK,
        };
        draw_dashed_line(&mut image, &line);
        assert_eq!(pixel(&image, 1, 0), PINK);
        assert_eq!(pixel(&image, 1, 3), PINK);
        assert_eq!(pixel(&image, 1, 4), [0, 0, 0, 255]);
        assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 255]);
        let before = image.clone();
        for at in [-5.0, 40.0, f32::NAN] {
            draw_dashed_line(&mut image, &DashedLine { at, ..line });
        }
        assert_eq!(image, before);
    }

    #[test]
    fn a_translucent_line_blends_with_what_is_under_it() {
        let mut image = black(2, 2);
        draw_dashed_line(
            &mut image,
            &DashedLine {
                axis: LineAxis::Horizontal,
                at: 0.5,
                width: 2.0,
                dash: 10.0,
                gap: 0.0,
                colour: [200, 100, 0, 128],
            },
        );
        assert_eq!(pixel(&image, 0, 0), [100, 50, 0, 255]);
        assert_eq!(pixel(&image, 1, 1), [100, 50, 0, 255], "two pixels thick");
    }

    // The beam's-eye view's picture over its DRR (SE-79): over a clear
    // pixel a translucent colour stays translucent, so the layer under it
    // shows through; an opaque one is opaque, and a second layer adds.
    #[test]
    fn a_colour_over_a_clear_pixel_keeps_its_alpha() {
        let mut image = RgbaImage {
            width: 2,
            height: 1,
            pixels: vec![0; 8],
        };
        blend(&mut image, 0, 0, [200, 100, 0, 128]);
        assert_eq!(pixel(&image, 0, 0), [200, 100, 0, 128]);
        blend(&mut image, 1, 0, [10, 20, 30, 255]);
        assert_eq!(pixel(&image, 1, 0), [10, 20, 30, 255]);
        blend(&mut image, 0, 0, [0, 0, 200, 128]);
        let twice = pixel(&image, 0, 0);
        assert_eq!(twice[3], 192, "{twice:?}");
        assert_eq!(twice[..3], [66, 33, 134], "{twice:?}");
        // A clear colour changes nothing.
        let mut clear = RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        };
        blend(&mut clear, 0, 0, [255, 255, 255, 0]);
        assert_eq!(pixel(&clear, 0, 0), [0, 0, 0, 0]);
    }

    const RED: [u8; 4] = [255, 0, 0, 255];

    #[test]
    fn a_polyline_draws_its_segments_and_closes_when_asked() {
        let mut image = black(10, 10);
        let square = vec![(2.5, 2.5), (7.5, 2.5), (7.5, 7.5), (2.5, 7.5)];
        draw_polyline(
            &mut image,
            &Polyline {
                points: square.clone(),
                closed: false,
                width: 1.0,
                colour: RED,
            },
        );
        // Along its top and right, and down its left only when closed.
        assert!((2..=7).all(|x| pixel(&image, x, 2) == RED));
        assert!((2..=7).all(|y| pixel(&image, 7, y) == RED));
        assert!((2..=7).all(|x| pixel(&image, x, 7) == RED));
        assert_eq!(pixel(&image, 2, 5), [0, 0, 0, 255]);
        // The inside and the outside are untouched.
        assert_eq!(pixel(&image, 5, 5), [0, 0, 0, 255]);
        assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&image, 5, 1), [0, 0, 0, 255]);
        draw_polyline(
            &mut image,
            &Polyline {
                points: square,
                closed: true,
                width: 1.0,
                colour: RED,
            },
        );
        assert!((2..=7).all(|y| pixel(&image, 2, y) == RED));
        assert_eq!(pixel(&image, 5, 5), [0, 0, 0, 255]);
    }

    #[test]
    fn a_wider_polyline_covers_more_and_a_slanted_one_stays_joined() {
        let mut image = black(12, 12);
        draw_polyline(
            &mut image,
            &Polyline {
                points: vec![(0.0, 6.0), (12.0, 6.0)],
                closed: false,
                width: 3.0,
                colour: RED,
            },
        );
        // The rows whose centres are within 1.5 of 6: 4 to 7.
        assert!((4..=7).all(|y| pixel(&image, 3, y) == RED));
        assert_eq!(pixel(&image, 3, 3), [0, 0, 0, 255]);
        assert_eq!(pixel(&image, 3, 8), [0, 0, 0, 255]);

        let mut image = black(12, 12);
        draw_polyline(
            &mut image,
            &Polyline {
                points: vec![(0.5, 0.5), (11.5, 11.5)],
                closed: false,
                width: 1.0,
                colour: RED,
            },
        );
        assert!((0..12).all(|i| pixel(&image, i, i) == RED), "no gaps");
    }

    #[test]
    fn a_polyline_is_clipped_to_the_image_and_drawn_once_per_pixel() {
        let mut image = black(6, 6);
        let translucent = [200, 100, 0, 128];
        // Far outside on three sides, crossing the image once.
        draw_polyline(
            &mut image,
            &Polyline {
                points: vec![(-100.0, 3.0), (100.0, 3.0), (100.0, -50.0)],
                closed: false,
                width: 1.0,
                colour: translucent,
            },
        );
        assert!((0..6).all(|x| pixel(&image, x, 2) == [100, 50, 0, 255]));
        assert!((0..6).all(|x| pixel(&image, x, 0) == [0, 0, 0, 255]));
        // Where two segments meet, a see-through line is blended once.
        let mut image = black(6, 6);
        draw_polyline(
            &mut image,
            &Polyline {
                points: vec![(1.5, 1.5), (4.5, 1.5), (4.5, 4.5)],
                closed: false,
                width: 1.0,
                colour: translucent,
            },
        );
        assert_eq!(pixel(&image, 4, 1), [100, 50, 0, 255]);
        assert_eq!(pixel(&image, 2, 1), [100, 50, 0, 255]);
        // Not a number: nothing.
        let before = image.clone();
        draw_polyline(
            &mut image,
            &Polyline {
                points: vec![(f32::NAN, 1.0), (3.0, 3.0)],
                closed: false,
                width: 1.0,
                colour: RED,
            },
        );
        assert_eq!(image, before);
    }

    /// Every pixel whose centre is within `half` of any segment, found the
    /// slow way: the reference `draw_polyline` must match.
    fn brute_force(image: &mut RgbaImage, line: &Polyline) {
        let half = line.width.max(1.0) / 2.0;
        let mut segments: Vec<_> = line.points.windows(2).map(|p| (p[0], p[1])).collect();
        if line.closed && line.points.len() > 2 {
            segments.push((line.points[line.points.len() - 1], line.points[0]));
        }
        for y in 0..image.height {
            for x in 0..image.width {
                let centre = (x as f32 + 0.5, y as f32 + 0.5);
                if segments
                    .iter()
                    .any(|(a, b)| distance_to_segment(centre, *a, *b) <= half)
                {
                    blend(image, x, y, line.colour);
                }
            }
        }
    }

    #[test]
    fn a_many_point_contour_draws_the_same_pixels_as_testing_every_pixel() {
        // A concave star of 300 points over most of the image, partly off
        // its edge, in a see-through colour and two widths.
        let points: Vec<(f32, f32)> = (0..300)
            .map(|i| {
                let angle = i as f32 / 300.0 * std::f32::consts::TAU;
                let radius = if i % 2 == 0 { 34.0 } else { 22.0 };
                (36.0 + radius * angle.cos(), 30.0 + radius * angle.sin())
            })
            .collect();
        for width in [1.0, 3.5] {
            let line = Polyline {
                points: points.clone(),
                closed: true,
                width,
                colour: [200, 100, 0, 128],
            };
            let mut fast = black(64, 60);
            draw_polyline(&mut fast, &line);
            let mut slow = black(64, 60);
            brute_force(&mut slow, &line);
            assert_eq!(fast, slow, "width {width}");
        }
    }

    #[test]
    fn a_segment_looks_only_at_pixels_near_it() {
        // A long diagonal across a 1000 × 1000 image: its bounding box is
        // a million pixels, but only a band along it is looked at.
        let (a, b) = ((0.0, 0.0), (1000.0, 1000.0));
        let looked: usize = segment_rows(1000, 1000, a, b, 0.5)
            .map(|(_, xs)| xs.len())
            .sum();
        let mut drawn = 0usize;
        segment_pixels(1000, 1000, a, b, 0.5, |_, _| drawn += 1);
        assert!(drawn >= 1000, "the line is drawn: {drawn}");
        assert!(looked < 10_000, "only a band is looked at: {looked}");
        // A segment wholly outside the image looks at nothing.
        let outside = segment_rows(1000, 1000, (-500.0, -5.0), (-10.0, 2000.0), 2.0).count();
        assert_eq!(outside, 0);
    }

    #[test]
    fn a_fill_blends_its_spans_and_leaves_the_rest() {
        let mut image = [200, 200, 200, 255].repeat(36);
        let mut image = RgbaImage {
            width: 6,
            height: 6,
            pixels: std::mem::take(&mut image),
        };
        draw_overlay(
            &mut image,
            &Overlay::Fill(FillSpans {
                // Row 1: centres 1.5 to 3.5 are in [1.2, 4.0). Row 9 is
                // outside the image; row 3 runs off both sides.
                rows: vec![
                    (1, vec![(1.2, 4.0)]),
                    (3, vec![(-10.0, 100.0)]),
                    (9, vec![(0.0, 6.0)]),
                ],
                colour: [255, 0, 0, 89],
            }),
        );
        // 35% red over grey.
        let red = [219, 130, 130, 255];
        let grey = [200, 200, 200, 255];
        let row1: Vec<[u8; 4]> = (0..6).map(|x| pixel(&image, x, 1)).collect();
        assert_eq!(row1, [grey, red, red, red, grey, grey]);
        assert!((0..6).all(|x| pixel(&image, x, 3) == red));
        assert!((0..6).all(|x| pixel(&image, x, 0) == grey));
        assert!((0..6).all(|x| pixel(&image, x, 5) == grey));
    }

    #[test]
    fn a_filled_rect_covers_the_pixels_whose_centres_are_inside() {
        let mut image = black(6, 5);
        let blue = [0x4A, 0x6A, 0x86, 255];
        // Columns 1 to 3 (centres 1.5 to 3.5 are in [1.2, 4.0)), rows 2
        // and 3.
        draw_rect(
            &mut image,
            &FilledRect {
                left: 1.2,
                top: 1.6,
                right: 4.0,
                bottom: 4.0,
                colour: blue,
            },
        );
        let inside: Vec<(u32, u32)> = (0..5)
            .flat_map(|y| (0..6).map(move |x| (x, y)))
            .filter(|(x, y)| pixel(&image, *x, *y) == blue)
            .collect();
        assert_eq!(inside, [(1, 2), (2, 2), (3, 2), (1, 3), (2, 3), (3, 3)]);
        // Off the image, empty, or not a number: nothing; half off: the
        // part on it, blended by its alpha.
        let before = image.clone();
        for (left, right) in [(10.0, 20.0), (3.0, 3.0), (f32::NAN, 2.0)] {
            draw_rect(
                &mut image,
                &FilledRect {
                    left,
                    top: 0.0,
                    right,
                    bottom: 5.0,
                    colour: blue,
                },
            );
        }
        assert_eq!(image, before);
        draw_rect(
            &mut image,
            &FilledRect {
                left: -4.0,
                top: -4.0,
                right: 1.0,
                bottom: 1.0,
                colour: [255, 255, 255, 51],
            },
        );
        assert_eq!(pixel(&image, 0, 0), [51, 51, 51, 255]);
        assert_eq!(pixel(&image, 1, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn an_overlay_draws_as_its_own_kind() {
        let line = DashedLine {
            axis: LineAxis::Horizontal,
            at: 1.5,
            width: 1.0,
            dash: 10.0,
            gap: 0.0,
            colour: PINK,
        };
        let mut drawn = black(4, 4);
        draw_overlay(&mut drawn, &Overlay::Dashed(line));
        let mut direct = black(4, 4);
        draw_dashed_line(&mut direct, &line);
        assert_eq!(drawn, direct);
        let polyline = Polyline {
            points: vec![(0.5, 0.5), (3.5, 3.5)],
            closed: false,
            width: 1.0,
            colour: RED,
        };
        let mut drawn = black(4, 4);
        draw_overlay(&mut drawn, &Overlay::Polyline(polyline.clone()));
        let mut direct = black(4, 4);
        draw_polyline(&mut direct, &polyline);
        assert_eq!(drawn, direct);
        let wash = Wash {
            width: 1,
            height: 1,
            values: vec![1.0],
            colours: vec![[255, 0, 0, 255]],
            range: [0.0, 1.0],
            scale: [4.0, 4.0],
            pan: [0.0, 0.0],
        };
        let mut drawn = black(4, 4);
        draw_overlay(&mut drawn, &Overlay::Wash(wash.clone()));
        let mut direct = black(4, 4);
        draw_wash(&mut direct, &wash);
        assert_eq!(drawn, direct);
    }

    #[test]
    fn a_wash_blends_each_pixel_where_the_image_maps_it() {
        // A 2 × 1 wash, each value drawn 3 output pixels wide and 2 high,
        // from x 1, y 1: a value coloured red half see-through, then none
        // (blank), so the red is not interpolated into the blank.
        let wash = Wash {
            width: 2,
            height: 1,
            values: vec![5.0, crate::BLANK],
            colours: vec![[255, 0, 0, 128]],
            range: [0.0, 10.0],
            scale: [3.0, 2.0],
            pan: [1.0, 1.0],
        };
        let mut image = RgbaImage {
            width: 8,
            height: 4,
            pixels: [100, 100, 100, 255].repeat(32),
        };
        draw_wash(&mut image, &wash);
        let grey = [100, 100, 100, 255];
        let washed = [178, 50, 50, 255];
        for y in 0..4 {
            for x in 0..8 {
                let expected = if (1..4).contains(&x) && (1..3).contains(&y) {
                    washed
                } else {
                    grey
                };
                assert_eq!(pixel(&image, x, y), expected, "({x}, {y})");
            }
        }
        // Too few values for its size, or no scale: nothing drawn.
        let mut untouched = black(4, 4);
        draw_wash(
            &mut untouched,
            &Wash {
                values: Vec::new(),
                ..wash.clone()
            },
        );
        draw_wash(
            &mut untouched,
            &Wash {
                scale: [0.0, 1.0],
                ..wash
            },
        );
        assert_eq!(untouched, black(4, 4));
    }

    // The owner's decision on the Feature's review: the wash is sampled as
    // the image is, so between the dose grid's points it is interpolated,
    // not drawn in blocks of the nearest.
    #[test]
    fn a_magnified_wash_is_coloured_by_the_value_between_its_points() {
        // Two values, 0 and 10, each drawn 4 output pixels wide; colours
        // 0 to 10 in steps of 1, the red channel 20 a step, opaque.
        let wash = Wash {
            width: 2,
            height: 1,
            values: vec![0.0, 10.0],
            colours: (0..=10).map(|step| [step * 20, 0, 0, 255]).collect(),
            range: [0.0, 10.0],
            scale: [4.0, 4.0],
            pan: [0.0, 0.0],
        };
        let mut image = black(8, 4);
        draw_wash(&mut image, &wash);
        // Centres at x 0.5 to 7.5 fall at 0.125 to 1.875 values across: the
        // edge halves take the edge values, and between the two centres
        // (2 and 6) the value runs 1.25, 3.75, 6.25, 8.75.
        let reds: Vec<u8> = (0..8).map(|x| pixel(&image, x, 1)[0]).collect();
        assert_eq!(reds, [0, 0, 20, 80, 120, 180, 200, 200]);
        // The table's nearest colour; none below the range, and the last
        // above it.
        assert_eq!(wash.colour(3.4), Some([60, 0, 0, 255]));
        assert_eq!(wash.colour(-0.1), None);
        assert_eq!(wash.colour(25.0), Some([200, 0, 0, 255]));
        assert_eq!(wash.colour(crate::BLANK), None);
    }
}
