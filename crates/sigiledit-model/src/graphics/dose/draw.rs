// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a dose draws on a 2D view (requirement 11.8), from its values
//! resampled to the view's plane ([`super::resample_plane`]):
//!
//! - [`isolines`]: the isodose lines of one level, traced by marching
//!   squares between the grid's pixel centres, in the view's mm. A cell
//!   with a [`BLANK`] corner (outside the dose grid, or in a missing-slice
//!   band) is left out, so no line is drawn along the dose's edge or
//!   across a band. A saddle cell is split by its centre's value.
//! - [`ramp_colour`] and [`wash_colour`]: the colour wash, one fixed ramp
//!   from blue at 0 through cyan and yellow to red at the top level,
//!   see-through ([`WASH_ALPHA`]), and nothing below the lowest level
//!   shown. The design leaves the wash's colours open; this ramp is the
//!   board's scale bar's. [`wash_table`] is the ramp as the renderer's
//!   colour table, which it colours each value it samples by, so the wash
//!   is interpolated between the grid's points as the image is.
//! - [`scale_bar_pixels`]: the scale bar, [`SCALE_BAR_WIDTH`] ×
//!   [`SCALE_BAR_HEIGHT`] pixels of the same ramp, the top level at the
//!   top and 0 at the bottom. Its labels are the view's.
//!
//! These are plain numbers, so every one has a unit test; the app turns
//! them into the renderer's overlays.

use std::collections::HashMap;

use crate::graphics::contours::ViewPoint;
use crate::graphics::reformat::{BLANK, Grid};

/// The scale bar's width, in pixels.
pub const SCALE_BAR_WIDTH: usize = 8;

/// The scale bar's height, in pixels.
pub const SCALE_BAR_HEIGHT: usize = 96;

/// The colour wash's alpha: about 40%, so the image shows through.
pub const WASH_ALPHA: u8 = 102;

/// Whether `value` is a pixel with no dose.
fn blank(value: f32) -> bool {
    value <= BLANK / 2.0 || !value.is_finite()
}

/// The ramp's stops: a place from 0 (no dose) to 1 (the top level), and
/// its colour.
const RAMP: [(f64, [u8; 3]); 4] = [
    (0.0, [0x28, 0x64, 0xFF]),
    (0.4, [0x28, 0xD2, 0xE6]),
    (0.75, [0xFA, 0xD2, 0x32]),
    (1.0, [0xF0, 0x3C, 0x3C]),
];

/// The ramp's colour at `place`, 0 at no dose and 1 at the top level;
/// kept within those.
pub fn ramp_colour(place: f64) -> [u8; 3] {
    let place = if place.is_finite() {
        place.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let after = RAMP
        .iter()
        .position(|(at, _)| *at >= place)
        .unwrap_or(RAMP.len() - 1)
        .max(1);
    let ((a, from), (b, to)) = (RAMP[after - 1], RAMP[after]);
    let t = if b > a { (place - a) / (b - a) } else { 1.0 };
    std::array::from_fn(|i| {
        (f64::from(from[i]) + (f64::from(to[i]) - f64::from(from[i])) * t).round() as u8
    })
}

/// The wash's colour for a dose of `percent` (of the reference), with the
/// top level at `top`% and the lowest level shown at `lowest`%: the ramp
/// at `percent / top`, see-through; none below `lowest`.
pub fn wash_colour(percent: f64, lowest: f64, top: f64) -> Option<[u8; 4]> {
    if !percent.is_finite() || percent < lowest || top <= 0.0 {
        return None;
    }
    let [r, g, b] = ramp_colour(percent / top);
    Some([r, g, b, WASH_ALPHA])
}

/// How many colours [`wash_table`] holds: enough that each is within one
/// step, in every channel, of the ramp's colour at any dose it stands for.
pub const WASH_TABLE_LEN: usize = 1024;

/// The wash's colours as a table of [`WASH_TABLE_LEN`] for the renderer's
/// wash (`sigiledit_render::Wash`), with the top level at `top`% and the
/// lowest level shown at `lowest`%: the colours ([`wash_colour`]) of doses
/// evenly spaced from the first % to the second, the range given with
/// them. Below the range there is no colour, and above it the last, which
/// is the top level's (the ramp stops there); a range of one dose has one
/// colour. Transparent where [`wash_colour`] gives none.
pub fn wash_table(lowest: f64, top: f64) -> (Vec<[u8; 4]>, [f64; 2]) {
    let range = [lowest, lowest.max(top)];
    let step = (range[1] - range[0]) / (WASH_TABLE_LEN - 1) as f64;
    let colours = (0..WASH_TABLE_LEN)
        .map(|index| {
            let percent = if index + 1 == WASH_TABLE_LEN {
                range[1]
            } else {
                range[0] + step * index as f64
            };
            wash_colour(percent, lowest, top).unwrap_or([0; 4])
        })
        .collect();
    (colours, range)
}

/// The scale bar's pixels, row by row from the top: the ramp from the top
/// level at the top row to 0 at the bottom, opaque, the same across each
/// row.
pub fn scale_bar_pixels() -> Vec<[u8; 4]> {
    let mut pixels = Vec::with_capacity(SCALE_BAR_WIDTH * SCALE_BAR_HEIGHT);
    for row in 0..SCALE_BAR_HEIGHT {
        let place = 1.0 - (row as f64 + 0.5) / SCALE_BAR_HEIGHT as f64;
        let [r, g, b] = ramp_colour(place);
        pixels.extend(std::iter::repeat_n([r, g, b, 255], SCALE_BAR_WIDTH));
    }
    pixels
}

/// A cell edge a line crosses, so lines can be joined at it: named as the
/// top edge (`true`) or the left edge (`false`) of the cell at a column
/// and row, so the two cells either side of it name it alike.
type EdgeKey = (usize, usize, bool);

/// The key of edge `side` of cell `column`, `row`: a bottom edge is the
/// next row's top, a right edge the next column's left.
fn edge_key(column: usize, row: usize, side: u8) -> EdgeKey {
    match side {
        0 => (column, row, true),
        1 => (column + 1, row, false),
        2 => (column, row + 1, true),
        _ => (column, row, false),
    }
}

/// The isodose lines of `level` in `values`, doses on `grid` (row by row
/// from the top left, [`BLANK`] where there is none), each a polyline in
/// the view's mm from the image's top-left corner: see the module's
/// description. A line that closes on itself has its first point again at
/// its end.
pub fn isolines(values: &[f32], grid: Grid, level: f64) -> Vec<Vec<ViewPoint>> {
    let (columns, rows) = (grid.columns, grid.rows);
    if columns < 2 || rows < 2 || values.len() < columns * rows {
        return Vec::new();
    }
    let at = |column: usize, row: usize| f64::from(values[row * columns + column]);
    let centre = |column: usize, row: usize| -> ViewPoint {
        (
            (column as f64 + 0.5) * grid.spacing[0],
            (row as f64 + 0.5) * grid.spacing[1],
        )
    };
    // Where `level` crosses between two grid points: worked out from the
    // same end whichever cell asks, so the two cells of an edge give the
    // very same point and their lines join exactly.
    let crossing = |a: (usize, usize), b: (usize, usize)| -> ViewPoint {
        let (a, b) = if (a.1, a.0) <= (b.1, b.0) {
            (a, b)
        } else {
            (b, a)
        };
        let (va, vb) = (at(a.0, a.1), at(b.0, b.1));
        let t = if vb != va {
            ((level - va) / (vb - va)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let (pa, pb) = (centre(a.0, a.1), centre(b.0, b.1));
        (pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t)
    };
    let mut segments: Vec<[(EdgeKey, ViewPoint); 2]> = Vec::new();
    for row in 0..rows - 1 {
        for column in 0..columns - 1 {
            let corners = [
                (column, row),
                (column + 1, row),
                (column + 1, row + 1),
                (column, row + 1),
            ];
            if corners.iter().any(|&(c, r)| blank(values[r * columns + c])) {
                continue;
            }
            let inside = corners.map(|(c, r)| at(c, r) >= level);
            let case = inside
                .iter()
                .enumerate()
                .fold(0u8, |case, (i, inside)| case | (u8::from(*inside) << i));
            if case == 0 || case == 15 {
                continue;
            }
            // Edge `side` runs from corner `side` to corner `side + 1`.
            let point = |side: u8| -> (EdgeKey, ViewPoint) {
                let a = corners[usize::from(side)];
                let b = corners[usize::from((side + 1) % 4)];
                (edge_key(column, row, side), crossing(a, b))
            };
            let crossed: Vec<u8> = (0..4u8)
                .filter(|&side| inside[usize::from(side)] != inside[usize::from((side + 1) % 4)])
                .collect();
            if crossed.len() == 2 {
                segments.push([point(crossed[0]), point(crossed[1])]);
                continue;
            }
            // A saddle: corners 0 and 2 on one side, 1 and 3 on the other.
            // The centre's value says whether the inside corners join.
            let middle = corners.iter().map(|&(c, r)| at(c, r)).sum::<f64>() / 4.0;
            let joined = (middle >= level) == inside[0];
            if joined {
                // Corners 0 and 2 join through the middle: cut off 1 and 3.
                segments.push([point(0), point(1)]);
                segments.push([point(2), point(3)]);
            } else {
                // Cut off 0 and 2.
                segments.push([point(3), point(0)]);
                segments.push([point(1), point(2)]);
            }
        }
    }
    join(segments)
}

/// `segments` joined end to end where they meet at an edge, into
/// polylines.
fn join(segments: Vec<[(EdgeKey, ViewPoint); 2]>) -> Vec<Vec<ViewPoint>> {
    let mut at_edge: HashMap<EdgeKey, Vec<usize>> = HashMap::new();
    for (index, segment) in segments.iter().enumerate() {
        for (key, _) in segment {
            at_edge.entry(*key).or_default().push(index);
        }
    }
    let mut used = vec![false; segments.len()];
    let mut lines = Vec::new();
    // The next segment at `key`, not yet used.
    let next = |key: &EdgeKey, used: &[bool]| -> Option<usize> {
        at_edge
            .get(key)
            .and_then(|indexes| indexes.iter().copied().find(|i| !used[*i]))
    };
    for start in 0..segments.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let [first, second] = segments[start];
        let mut keys = std::collections::VecDeque::from([first.0, second.0]);
        let mut points = std::collections::VecDeque::from([first.1, second.1]);
        // Forwards from the end, then backwards from the start.
        for forwards in [true, false] {
            loop {
                let key = if forwards {
                    *keys.back().unwrap_or(&first.0)
                } else {
                    *keys.front().unwrap_or(&first.0)
                };
                let Some(index) = next(&key, &used) else {
                    break;
                };
                used[index] = true;
                let [a, b] = segments[index];
                let far = if a.0 == key { b } else { a };
                if forwards {
                    keys.push_back(far.0);
                    points.push_back(far.1);
                } else {
                    keys.push_front(far.0);
                    points.push_front(far.1);
                }
            }
        }
        lines.push(points.into_iter().collect());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(columns: usize, rows: usize) -> Grid {
        Grid {
            columns,
            rows,
            spacing: [1.0, 2.0],
        }
    }

    /// `f(u, v)` at each pixel centre of `grid`, in mm.
    fn sampled(grid: Grid, f: impl Fn(f64, f64) -> f64) -> Vec<f32> {
        let mut values = Vec::new();
        for row in 0..grid.rows {
            for column in 0..grid.columns {
                let u = (column as f64 + 0.5) * grid.spacing[0];
                let v = (row as f64 + 0.5) * grid.spacing[1];
                values.push(f(u, v) as f32);
            }
        }
        values
    }

    #[test]
    fn an_isoline_of_a_linear_field_lies_where_the_field_has_the_level() {
        let g = grid(10, 8);
        let f = |u: f64, v: f64| 40.0 + 3.0 * u + 1.5 * v;
        let values = sampled(g, f);
        let lines = isolines(&values, g, 55.0);
        assert_eq!(lines.len(), 1, "one line across the grid");
        let line = &lines[0];
        assert!(line.len() > 4);
        for (u, v) in line {
            assert!((f(*u, *v) - 55.0).abs() < 1e-3, "({u}, {v})");
        }
        // A level the field never reaches has none.
        assert!(isolines(&values, g, 500.0).is_empty());
        assert!(isolines(&values, g, 1.0).is_empty());
    }

    #[test]
    fn a_peak_gives_a_closed_line_around_it() {
        let g = grid(12, 12);
        let f = |u: f64, v: f64| 100.0 - (u - 6.0).powi(2) - ((v - 12.0) / 2.0).powi(2);
        let lines = isolines(&sampled(g, f), g, 90.0);
        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        assert_eq!(line.first(), line.last(), "it closes on itself");
        for (u, v) in line {
            let radius = ((u - 6.0).powi(2) + ((v - 12.0) / 2.0).powi(2)).sqrt();
            assert!((radius - 10f64.sqrt()).abs() < 0.3, "({u}, {v}): {radius}");
        }
    }

    #[test]
    fn no_line_is_drawn_across_blank_pixels() {
        let g = grid(10, 4);
        let mut values = sampled(g, |u, _| u * 10.0);
        // A blank column at pixel 5, where the 55 line would be.
        for row in 0..4 {
            values[row * 10 + 5] = BLANK;
        }
        assert!(isolines(&values, g, 55.0).is_empty());
        // The 25 line, away from it, is still drawn, down the whole grid.
        let lines = isolines(&values, g, 25.0);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].iter().all(|(u, _)| (u - 2.5).abs() < 1e-6));
        assert_eq!(lines[0].len(), 4);
        // A grid all blank, or too small, has none.
        assert!(isolines(&[BLANK; 4], grid(2, 2), 1.0).is_empty());
        assert!(isolines(&[1.0, 2.0], grid(2, 1), 1.5).is_empty());
    }

    #[test]
    fn a_saddle_is_split_by_its_centre() {
        // 1 0 / 0 1 in each cell: the centre (0.5) is under 0.6, so the
        // high corners do not join: two separate corners cut off.
        let g = grid(2, 2);
        let values = [1.0, 0.0, 0.0, 1.0];
        let lines = isolines(&values, g, 0.6);
        assert_eq!(lines.len(), 2);
        let lines = isolines(&values, g, 0.4);
        assert_eq!(lines.len(), 2, "joined across the middle: still two");
    }

    #[test]
    fn the_ramp_runs_blue_to_red_and_the_wash_starts_at_the_lowest_level() {
        assert_eq!(ramp_colour(0.0), RAMP[0].1);
        assert_eq!(ramp_colour(1.0), RAMP[3].1);
        assert_eq!(ramp_colour(2.0), RAMP[3].1, "above the top: red");
        assert_eq!(ramp_colour(-1.0), RAMP[0].1);
        assert_eq!(ramp_colour(0.4), RAMP[1].1);
        let blue = ramp_colour(0.1);
        assert!(blue[2] > blue[0], "low is blue: {blue:?}");
        let red = ramp_colour(0.95);
        assert!(red[0] > red[2], "high is red: {red:?}");

        assert_eq!(wash_colour(40.0, 50.0, 105.0), None, "below the lowest");
        let [r, g, b, a] = wash_colour(105.0, 50.0, 105.0).unwrap();
        assert_eq!([r, g, b], RAMP[3].1);
        assert_eq!(a, WASH_ALPHA);
    }

    #[test]
    fn the_wash_table_runs_from_the_lowest_level_to_the_top() {
        let (colours, range) = wash_table(20.0, 105.0);
        assert_eq!(colours.len(), WASH_TABLE_LEN);
        assert_eq!(range, [20.0, 105.0]);
        assert_eq!(colours[0], wash_colour(20.0, 20.0, 105.0).unwrap());
        assert_eq!(
            colours[WASH_TABLE_LEN - 1],
            wash_colour(105.0, 20.0, 105.0).unwrap()
        );
        // Each entry within one step of the ramp at any dose it stands
        // for: the colour at a dose half way to the next entry.
        let step = (range[1] - range[0]) / (WASH_TABLE_LEN - 1) as f64;
        for (index, colour) in colours.iter().enumerate().take(WASH_TABLE_LEN - 1) {
            let half_way = range[0] + step * (index as f64 + 0.5);
            let exact = wash_colour(half_way, 20.0, 105.0).unwrap();
            for channel in 0..4 {
                assert!(
                    colour[channel].abs_diff(exact[channel]) <= 1,
                    "{half_way}%: {colour:?} for {exact:?}"
                );
            }
        }
        // A lowest level at the top: one dose, the top's colour.
        let (colours, range) = wash_table(105.0, 105.0);
        assert_eq!(range, [105.0, 105.0]);
        assert!(
            colours
                .iter()
                .all(|c| *c == wash_colour(105.0, 105.0, 105.0).unwrap())
        );
        // No top level: no colour.
        let (colours, _) = wash_table(0.0, 0.0);
        assert!(colours.iter().all(|c| *c == [0; 4]));
    }

    #[test]
    fn the_scale_bar_is_8_by_96_with_the_top_level_at_the_top() {
        let pixels = scale_bar_pixels();
        assert_eq!(pixels.len(), SCALE_BAR_WIDTH * SCALE_BAR_HEIGHT);
        assert_eq!((SCALE_BAR_WIDTH, SCALE_BAR_HEIGHT), (8, 96));
        let row = |r: usize| &pixels[r * SCALE_BAR_WIDTH..(r + 1) * SCALE_BAR_WIDTH];
        assert!(row(0).iter().all(|p| *p == row(0)[0]), "even across");
        let (top, bottom) = (row(0)[0], row(SCALE_BAR_HEIGHT - 1)[0]);
        assert!(top[0] > top[2], "red at the top: {top:?}");
        assert!(bottom[2] > bottom[0], "blue at the bottom: {bottom:?}");
        assert!(pixels.iter().all(|p| p[3] == 255), "opaque");
    }
}
