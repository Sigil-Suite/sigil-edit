// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D view's orientation figure (the Feature's *Orientation figure*): an
//! original jointed figure, not an orientation cube, turned as the patient
//! is, in a ring at the view's bottom right.
//!
//! It is drawn from the Feature's description: a head with a nose, a chest
//! and a pelvis, capsule limbs with gaps between them, mitten hands and
//! forward-pointing feet, big hands and feet on thin limbs. Every part is a
//! capsule (a sphere swept along a segment), so seen from any side it is a
//! rounded bar or a disc, outlined thinly in [`OUTLINE`]. Its colours and
//! the axis colours are here and nowhere else, so the owner's model can
//! replace this file without touching anything else.
//!
//! - Dragging the figure orbits the view; dragging the ring rolls it.
//! - A click on the figure picks the standard view from the side clicked
//!   ([`FigureInset::view_at`]): its head the superior view, its middle
//!   the view nearest the one shown, and so on.
//! - A double-click on it resets the view to anterior.

use super::super::view::{Point, Size};
use super::super::volume::{Vec3, dot};
use super::camera::StandardView;

/// The trunk: deep purple.
pub const TRUNK: [u8; 3] = [0xA9, 0x60, 0xA9];
/// The head and limbs: light purple.
pub const LIMB: [u8; 3] = [0xE9, 0xB5, 0xE9];
/// The patient's left hand and foot: blue (Okabe–Ito).
pub const LEFT: [u8; 3] = [0x00, 0x72, 0xB2];
/// The patient's right hand and foot: orange (Okabe–Ito).
pub const RIGHT: [u8; 3] = [0xE6, 0x9F, 0x00];
/// The nose: red.
pub const NOSE: [u8; 3] = [0xE8, 0x20, 0x2A];
/// The thin dark outline round every part.
pub const OUTLINE: [u8; 3] = [0x1A, 0x10, 0x1E];
/// The ring round the figure, which rolls the view.
pub const RING: [u8; 3] = [0x8E, 0x8E, 0x96];

/// The L–R axis's colour, if axes are drawn: red (LPS).
pub const AXIS_LR: [u8; 3] = [0xE0, 0x3C, 0x3C];
/// The A–P axis's colour: green.
pub const AXIS_AP: [u8; 3] = [0x3C, 0xB0, 0x4C];
/// The H–F axis's colour: blue.
pub const AXIS_HF: [u8; 3] = [0x3C, 0x6E, 0xE0];

/// The ring's radius, in logical pixels.
pub const RING_RADIUS: f32 = 40.0;

/// How far the ring's centre is from the view's right and bottom edges.
const INSET_MARGIN: f32 = 12.0;

/// How far either side of the ring a press still takes it, in pixels.
const RING_HIT: f32 = 7.0;

/// One part of the figure: a capsule from `a` to `b` of `radius`, in the
/// figure's own units (its height about 1), in LPS directions: + x the
/// figure's left, − y its front, + z its head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// One end.
    pub a: Vec3,
    /// The other end; `a` again for a ball.
    pub b: Vec3,
    /// Its radius.
    pub radius: f64,
    /// Its colour.
    pub colour: [u8; 3],
}

const fn part(a: Vec3, b: Vec3, radius: f64, colour: [u8; 3]) -> Part {
    Part {
        a,
        b,
        radius,
        colour,
    }
}

/// The figure's parts, centred about its middle. Limbs are mirrored: the
/// patient's left at + x.
pub fn parts() -> Vec<Part> {
    let mut parts = vec![
        // Head, and the nose on its front.
        part([0.0, 0.0, 0.4], [0.0, 0.0, 0.4], 0.1, LIMB),
        part([0.0, -0.1, 0.39], [0.0, -0.1, 0.39], 0.03, NOSE),
        // Chest and pelvis, apart.
        part([0.0, 0.0, 0.08], [0.0, 0.0, 0.16], 0.12, TRUNK),
        part([0.0, 0.0, -0.18], [0.0, 0.0, -0.16], 0.1, TRUNK),
    ];
    for side in [1.0, -1.0] {
        let hand_foot = if side > 0.0 { LEFT } else { RIGHT };
        parts.extend([
            // Upper arm and forearm, with a gap at the elbow.
            part([0.2 * side, 0.0, 0.2], [0.23 * side, 0.0, 0.06], 0.03, LIMB),
            part(
                [0.24 * side, 0.0, -0.01],
                [0.26 * side, 0.0, -0.13],
                0.028,
                LIMB,
            ),
            // A big mitten hand.
            part(
                [0.27 * side, -0.01, -0.21],
                [0.27 * side, -0.01, -0.23],
                0.05,
                hand_foot,
            ),
            // Thigh and shin, with a gap at the knee.
            part(
                [0.07 * side, 0.0, -0.32],
                [0.08 * side, 0.0, -0.44],
                0.035,
                LIMB,
            ),
            part(
                [0.08 * side, 0.0, -0.52],
                [0.08 * side, 0.0, -0.64],
                0.032,
                LIMB,
            ),
            // A big foot, pointing forwards.
            part(
                [0.08 * side, 0.0, -0.72],
                [0.08 * side, -0.12, -0.72],
                0.045,
                hand_foot,
            ),
        ]);
    }
    // Centred on its middle, from the head's top to the feet's bottom.
    for part in &mut parts {
        part.a[2] += FIGURE_LIFT;
        part.b[2] += FIGURE_LIFT;
    }
    parts
}

/// How far the parts are raised to centre the figure.
const FIGURE_LIFT: f64 = 0.13;

/// A part drawn: a capsule on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnPart {
    /// Its ends, in the view's pixels.
    pub a: (f32, f32),
    /// The other end.
    pub b: (f32, f32),
    /// Its radius, in pixels.
    pub radius: f32,
    /// Its depth, for drawing the nearest last: larger is further.
    pub depth: f64,
    /// Its colour.
    pub colour: [u8; 3],
}

/// Where the figure sits in a view, and what a press on it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureInset {
    /// The ring's centre, in the view's pixels.
    pub centre: Point,
    /// The ring's radius.
    pub radius: f32,
}

/// What a press on the inset takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsetHit {
    /// The figure: dragging orbits, a click picks a view.
    Figure,
    /// The ring: dragging rolls.
    Ring,
}

impl FigureInset {
    /// The inset of a view of `size`: at its bottom right.
    pub fn of(size: Size) -> FigureInset {
        FigureInset {
            centre: Point::new(
                size.width - INSET_MARGIN - RING_RADIUS,
                size.height - INSET_MARGIN - RING_RADIUS,
            ),
            radius: RING_RADIUS,
        }
    }

    /// What a press at `at` takes, if anything.
    pub fn hit(&self, at: Point) -> Option<InsetHit> {
        let distance = self.centre.distance(at);
        if (distance - self.radius).abs() <= RING_HIT {
            Some(InsetHit::Ring)
        } else if distance < self.radius {
            Some(InsetHit::Figure)
        } else {
            None
        }
    }

    /// The figure's parts as a view with `axes` (right, down, into) shows
    /// them, furthest first.
    pub fn drawn(&self, axes: [Vec3; 3]) -> Vec<DrawnPart> {
        // The figure's height about 1.3 units fills the ring.
        let scale = f64::from(self.radius) * 1.3;
        let [right, down, into] = axes;
        let place = |p: Vec3| {
            (
                self.centre.x + (dot(p, right) * scale) as f32,
                self.centre.y + (dot(p, down) * scale) as f32,
            )
        };
        let mut drawn: Vec<DrawnPart> = parts()
            .into_iter()
            .map(|part| DrawnPart {
                a: place(part.a),
                b: place(part.b),
                radius: (part.radius * scale) as f32,
                depth: (dot(part.a, into) + dot(part.b, into)) / 2.0,
                colour: part.colour,
            })
            .collect();
        drawn.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        drawn
    }

    /// The standard view a click at `at` on the figure picks, the view
    /// having `axes`: the view from the side of the figure clicked, as it
    /// is turned; near the middle, the standard view nearest the one shown.
    pub fn view_at(&self, at: Point, axes: [Vec3; 3]) -> StandardView {
        let (dx, dy) = (
            f64::from((at.x - self.centre.x) / self.radius),
            f64::from((at.y - self.centre.y) / self.radius),
        );
        let [right, down, into] = axes;
        if dx.hypot(dy) < 0.3 {
            return StandardView::from_side(into.map(|v| -v));
        }
        let side = if dx.abs() >= dy.abs() {
            right.map(|v| v * dx.signum())
        } else {
            down.map(|v| v * dy.signum())
        };
        StandardView::from_side(side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size::new(300.0, 260.0);

    #[test]
    fn the_colours_are_the_features() {
        assert_eq!(TRUNK, [0xA9, 0x60, 0xA9]);
        assert_eq!(LIMB, [0xE9, 0xB5, 0xE9]);
        assert_eq!(LEFT, [0x00, 0x72, 0xB2]);
        assert_eq!(RIGHT, [0xE6, 0x9F, 0x00]);
        assert_eq!(NOSE, [0xE8, 0x20, 0x2A]);
        // Every part is one of them; the left hand and foot are blue, the
        // right orange.
        let parts = parts();
        for part in &parts {
            assert!([TRUNK, LIMB, LEFT, RIGHT, NOSE].contains(&part.colour));
        }
        let blue: Vec<&Part> = parts.iter().filter(|p| p.colour == LEFT).collect();
        let orange: Vec<&Part> = parts.iter().filter(|p| p.colour == RIGHT).collect();
        assert_eq!((blue.len(), orange.len()), (2, 2));
        assert!(
            blue.iter().all(|p| p.a[0] > 0.0),
            "the patient's left is + x"
        );
        assert!(orange.iter().all(|p| p.a[0] < 0.0));
        // The feet point forwards (− y), the nose is in front.
        assert!(blue.iter().any(|p| p.b[1] < p.a[1]));
        assert!(parts.iter().any(|p| p.colour == NOSE && p.a[1] < 0.0));
    }

    #[test]
    fn limbs_have_gaps_between_them() {
        let parts = parts();
        let gap = |a: &Part, b: &Part| {
            let d = [0, 1, 2].map(|i| a.b[i] - b.a[i]);
            dot(d, d).sqrt() - a.radius - b.radius
        };
        // Upper arm to forearm, thigh to shin: apart.
        assert!(gap(&parts[4], &parts[5]) > 0.0);
        assert!(gap(&parts[7], &parts[8]) > 0.0);
    }

    #[test]
    fn the_inset_sits_bottom_right_and_tells_the_ring_from_the_figure() {
        let inset = FigureInset::of(SIZE);
        assert_eq!(inset.centre, Point::new(248.0, 208.0));
        assert_eq!(inset.hit(inset.centre), Some(InsetHit::Figure));
        assert_eq!(
            inset.hit(Point::new(inset.centre.x + RING_RADIUS, inset.centre.y)),
            Some(InsetHit::Ring)
        );
        assert_eq!(inset.hit(Point::new(10.0, 10.0)), None);
    }

    #[test]
    fn the_figure_turns_with_the_view_and_is_drawn_back_to_front() {
        let inset = FigureInset::of(SIZE);
        let front = inset.drawn(StandardView::Anterior.axes());
        // From the front the nose is nearest: drawn last.
        assert_eq!(front.last().unwrap().colour, NOSE);
        // The patient's left hand is right of centre, the head above.
        let left = front.iter().find(|p| p.colour == LEFT).unwrap();
        assert!(left.a.0 > inset.centre.x);
        let behind = inset.drawn(StandardView::Posterior.axes());
        assert_eq!(behind.first().unwrap().colour, NOSE, "furthest from behind");
        let left = behind.iter().find(|p| p.colour == LEFT).unwrap();
        assert!(
            left.a.0 < inset.centre.x,
            "the left hand at the left from behind"
        );
    }

    #[test]
    fn a_click_on_the_figure_picks_the_view_from_that_side() {
        let inset = FigureInset::of(SIZE);
        let axes = StandardView::Anterior.axes();
        let at = |dx: f32, dy: f32| Point::new(inset.centre.x + dx, inset.centre.y + dy);
        assert_eq!(inset.view_at(at(0.0, -30.0), axes), StandardView::Superior);
        assert_eq!(inset.view_at(at(0.0, 30.0), axes), StandardView::Inferior);
        assert_eq!(inset.view_at(at(30.0, 0.0), axes), StandardView::Left);
        assert_eq!(inset.view_at(at(-30.0, 0.0), axes), StandardView::Right);
        assert_eq!(inset.view_at(at(2.0, 1.0), axes), StandardView::Anterior);
    }
}
