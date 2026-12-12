// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A beam's aperture at one control point (SE-78; F15's one shared
//! aperture function): the MLC's leaves and the opening they leave within
//! the jaws, in the beam's-eye view's mm at the isocentre's plane, X across
//! and Y up the field, both turned with the collimator
//! ([`super::beam_geometry::eye_frame`]). The beam's-eye view draws it, and
//! the 3D view's *Field outlines* (SE-76) draw its outline, so the two
//! always agree.
//!
//! # Rules
//!
//! - Leaf/Jaw Positions (300A,011C) of an MLC hold bank A's leaves first,
//!   then bank B's; bank A closes from the negative side, bank B from the
//!   positive, so a pair is open where B is past A.
//! - An `MLCX`'s leaves move along X: leaf pair *i* lies between Leaf
//!   Position Boundaries (300A,00BE) *i* and *i* + 1 along Y. An `MLCY` is
//!   the same turned 90°: its leaves move along Y, its boundaries are
//!   along X.
//! - The opening of a pair is clipped to the jaws, X1 to X2 and Y1 to Y2: a
//!   closed pair (B ≤ A), or one outside the jaws, opens nothing.
//! - The aperture's outline is the edge of the open pairs' union: one
//!   polygon per run of neighbouring pairs whose openings overlap, its
//!   corners in order round it, no corner repeated and none in the middle
//!   of a straight edge.
//! - With no MLC, no leaf boundaries, or positions whose count is not two
//!   per pair, the aperture is the jaws' rectangle and no leaf is drawn.
//!   Jaws that enclose nothing (X2 ≤ X1 or Y2 ≤ Y1) open nothing.
//!
//! Positions are in mm at the isocentre's plane, as DICOM gives them, so
//! nothing here scales by the Source-Axis Distance. Pure functions: nothing
//! here changes a file.

use crate::rt::plan::{MlcDevice, MlcKind};

/// The least a leaf's bar reaches back from its tip, in mm at the
/// isocentre's plane. A fit has no widest: a wide field or a wide viewport
/// shows further than this from a leaf's tip, so the beam's-eye view draws
/// each bar back to its own edge ([`Leaf::bar_to`]), and no leaf looks cut
/// off.
pub const LEAF_REACH_MM: f64 = 200.0;

/// A point of the beam's-eye view: X across, Y up, in mm.
pub type Point2 = [f64; 2];

/// An axis-aligned rectangle of the beam's-eye view, in mm: `x[0]` ≤
/// `x[1]`, `y[0]` ≤ `y[1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Its left and right.
    pub x: [f64; 2],
    /// Its bottom and top.
    pub y: [f64; 2],
}

/// The bank a leaf belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bank {
    /// Bank A: closes from the negative side.
    A,
    /// Bank B: closes from the positive side.
    B,
}

/// One leaf, drawn as a bar from its tip back [`LEAF_REACH_MM`], or to
/// the view's edge where that is further ([`Leaf::bar_to`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leaf {
    /// Its pair, from 0.
    pub pair: usize,
    /// Its bank.
    pub bank: Bank,
    /// Which way it moves: an `MLCX`'s along X, an `MLCY`'s along Y.
    pub kind: MlcKind,
    /// Its bar.
    pub bar: Rect,
}

impl Leaf {
    /// Its bar in a view that reaches `reach` mm from the isocentre along
    /// X and along Y ([`super::bev::Fit::reach`]): from its tip back to the
    /// view's edge on its bank's side, where that is further than
    /// [`LEAF_REACH_MM`], so the bar never ends inside the view.
    pub fn bar_to(&self, reach: (f64, f64)) -> Rect {
        let mut bar = self.bar;
        let (along, edge) = match self.kind {
            MlcKind::X => (&mut bar.x, reach.0),
            MlcKind::Y => (&mut bar.y, reach.1),
        };
        if edge.is_finite() && edge > 0.0 {
            match self.bank {
                Bank::A => along[0] = along[0].min(-edge),
                Bank::B => along[1] = along[1].max(edge),
            }
        }
        bar
    }
}

/// A beam's aperture at one control point: see the module documentation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aperture {
    /// Every leaf, pair by pair, bank A then bank B; none without an MLC
    /// layout.
    pub leaves: Vec<Leaf>,
    /// The outline of the opening, one polygon per separate part; the
    /// jaws' rectangle without an MLC layout; none when nothing is open.
    pub polygons: Vec<Vec<Point2>>,
    /// How many leaf pairs the MLC has; 0 without an MLC layout.
    pub pairs: usize,
    /// How many of them open within the jaws.
    pub open_pairs: usize,
}

impl Aperture {
    /// Whether the leaves were drawn: the beam has an MLC layout that its
    /// positions fit.
    pub fn has_mlc(&self) -> bool {
        self.pairs > 0
    }
}

/// The aperture of a control point with `jaws` (X1, X2, Y1, Y2) and the MLC
/// `positions` in force (bank A, then bank B), for a beam whose MLC is
/// `device`: see the module documentation.
pub fn aperture(jaws: [f64; 4], positions: Option<&[f64]>, device: Option<&MlcDevice>) -> Aperture {
    let [x1, x2, y1, y2] = jaws;
    let layout = device.and_then(|device| {
        let boundaries = device.boundaries.as_deref()?;
        let positions = positions?;
        let pairs = boundaries.len().checked_sub(1)?;
        (pairs > 0 && positions.len() == 2 * pairs).then_some((device.kind, boundaries, positions))
    });
    let Some((kind, boundaries, positions)) = layout else {
        let polygons = if x1 < x2 && y1 < y2 {
            vec![vec![[x1, y1], [x2, y1], [x2, y2], [x1, y2]]]
        } else {
            Vec::new()
        };
        return Aperture {
            polygons,
            ..Aperture::default()
        };
    };
    // Worked out with the leaves moving along u and the boundaries along v:
    // for an MLCX, u is X and v is Y; for an MLCY, the other way round.
    let (along, across) = match kind {
        MlcKind::X => ([x1, x2], [y1, y2]),
        MlcKind::Y => ([y1, y2], [x1, x2]),
    };
    let to_view = |[u, v]: Point2| match kind {
        MlcKind::X => [u, v],
        MlcKind::Y => [v, u],
    };
    let rect = |u: [f64; 2], v: [f64; 2]| match kind {
        MlcKind::X => Rect { x: u, y: v },
        MlcKind::Y => Rect { x: v, y: u },
    };
    let pairs = boundaries.len() - 1;
    let (bank_a, bank_b) = positions.split_at(pairs);
    let mut leaves = Vec::with_capacity(2 * pairs);
    let mut openings: Vec<Option<(f64, f64, f64, f64)>> = Vec::with_capacity(pairs);
    for pair in 0..pairs {
        let (a, b) = (bank_a[pair], bank_b[pair]);
        let (low, high) = (boundaries[pair], boundaries[pair + 1]);
        leaves.push(Leaf {
            pair,
            bank: Bank::A,
            kind,
            bar: rect([a - LEAF_REACH_MM, a], [low, high]),
        });
        leaves.push(Leaf {
            pair,
            bank: Bank::B,
            kind,
            bar: rect([b, b + LEAF_REACH_MM], [low, high]),
        });
        let (u0, u1) = (a.max(along[0]), b.min(along[1]));
        let (v0, v1) = (low.max(across[0]), high.min(across[1]));
        openings.push((u0 < u1 && v0 < v1).then_some((u0, u1, v0, v1)));
    }
    let open_pairs = openings.iter().flatten().count();
    let mut polygons = Vec::new();
    let mut run: Vec<(f64, f64, f64, f64)> = Vec::new();
    for opening in openings {
        match (opening, run.last()) {
            (Some(next), Some(last)) if joins(*last, next) => run.push(next),
            (Some(next), _) => {
                polygons.extend(outline(&run));
                run = vec![next];
            }
            (None, _) => {
                polygons.extend(outline(&run));
                run.clear();
            }
        }
    }
    polygons.extend(outline(&run));
    Aperture {
        leaves,
        polygons: polygons
            .into_iter()
            .map(|polygon| polygon.into_iter().map(to_view).collect())
            .collect(),
        pairs,
        open_pairs,
    }
}

/// Whether the opening `next` continues `last`'s part: it starts where
/// `last` ends across the leaves, and the two overlap along them.
fn joins(last: (f64, f64, f64, f64), next: (f64, f64, f64, f64)) -> bool {
    let (u0, u1, _, v1) = last;
    let (n0, n1, m0, _) = next;
    (m0 - v1).abs() < 1e-9 && n0 < u1 && u0 < n1
}

/// The outline of a run of neighbouring openings (u0, u1, v0, v1), in
/// order: up the open side of bank B, then back down bank A's; `None` for
/// no opening.
fn outline(run: &[(f64, f64, f64, f64)]) -> Option<Vec<Point2>> {
    if run.is_empty() {
        return None;
    }
    let mut points = Vec::with_capacity(4 * run.len());
    for &(_, u1, v0, v1) in run {
        points.push([u1, v0]);
        points.push([u1, v1]);
    }
    for &(u0, _, v0, v1) in run.iter().rev() {
        points.push([u0, v1]);
        points.push([u0, v0]);
    }
    Some(simplified(points))
}

/// `points`, a closed outline of axis-aligned edges, without repeated
/// corners or corners in the middle of a straight edge.
fn simplified(mut points: Vec<Point2>) -> Vec<Point2> {
    let same = |a: Point2, b: Point2| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
    loop {
        let count = points.len();
        if count < 3 {
            return points;
        }
        let drop = (0..count).find(|&i| {
            let (before, at, after) = (
                points[(i + count - 1) % count],
                points[i],
                points[(i + 1) % count],
            );
            same(before, at)
                || ((before[0] - at[0]).abs() < 1e-9 && (at[0] - after[0]).abs() < 1e-9)
                || ((before[1] - at[1]).abs() < 1e-9 && (at[1] - after[1]).abs() < 1e-9)
        });
        match drop {
            Some(i) => {
                points.remove(i);
            }
            None => return points,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JAWS: [f64; 4] = [-50.0, 50.0, -60.0, 60.0];

    fn device(kind: MlcKind, boundaries: &[f64]) -> MlcDevice {
        MlcDevice {
            kind,
            boundaries: Some(boundaries.to_vec()),
        }
    }

    /// Four pairs, 10 mm wide, from −20 to 20.
    fn four(kind: MlcKind) -> MlcDevice {
        device(kind, &[-20.0, -10.0, 0.0, 10.0, 20.0])
    }

    /// `polygon` turned to start at its lowest-left corner, so tests do not
    /// depend on where the outline starts.
    fn from_lowest(polygon: &[Point2]) -> Vec<Point2> {
        let start = (0..polygon.len())
            .min_by(|&a, &b| {
                let (p, q) = (polygon[a], polygon[b]);
                (p[1], p[0]).partial_cmp(&(q[1], q[0])).unwrap()
            })
            .unwrap();
        polygon[start..]
            .iter()
            .chain(&polygon[..start])
            .copied()
            .collect()
    }

    #[test]
    fn without_an_mlc_layout_the_aperture_is_the_jaws() {
        let jaws = vec![vec![
            [-50.0, -60.0],
            [50.0, -60.0],
            [50.0, 60.0],
            [-50.0, 60.0],
        ]];
        let positions = [-5.0, -5.0, -5.0, -5.0, 5.0, 5.0, 5.0, 5.0];
        // No MLC, no boundaries, or positions that do not fit them.
        for (mlc, layout) in [
            (None, None),
            (Some(&positions[..]), None),
            (
                Some(&positions[..]),
                Some(MlcDevice {
                    kind: MlcKind::X,
                    boundaries: None,
                }),
            ),
            (Some(&positions[..6]), Some(four(MlcKind::X))),
            (None, Some(four(MlcKind::X))),
        ] {
            let shown = aperture(JAWS, mlc, layout.as_ref());
            assert_eq!(shown.polygons, jaws, "{mlc:?} {layout:?}");
            assert!(shown.leaves.is_empty());
            assert!(!shown.has_mlc());
            assert_eq!((shown.pairs, shown.open_pairs), (0, 0));
        }
        // Jaws that enclose nothing open nothing.
        assert!(
            aperture([10.0, 10.0, -5.0, 5.0], None, None)
                .polygons
                .is_empty()
        );
    }

    #[test]
    fn an_mlcx_opens_between_its_banks_along_x_within_the_jaws() {
        // Pairs open 20, 10, 10 and 20 mm wide, as the stepping session's.
        let positions = [-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0];
        let shown = aperture(JAWS, Some(&positions), Some(&four(MlcKind::X)));
        assert_eq!((shown.pairs, shown.open_pairs), (4, 4));
        assert_eq!(shown.leaves.len(), 8);
        assert_eq!(
            shown.leaves[0],
            Leaf {
                pair: 0,
                bank: Bank::A,
                kind: MlcKind::X,
                bar: Rect {
                    x: [-10.0 - LEAF_REACH_MM, -10.0],
                    y: [-20.0, -10.0],
                },
            }
        );
        assert_eq!(shown.leaves[1].bank, Bank::B);
        assert_eq!(shown.leaves[1].bar.x, [10.0, 10.0 + LEAF_REACH_MM]);
        // One part: a cross of the wide pairs and the narrow middle ones.
        assert_eq!(shown.polygons.len(), 1);
        assert_eq!(
            from_lowest(&shown.polygons[0]),
            [
                [-10.0, -20.0],
                [10.0, -20.0],
                [10.0, -10.0],
                [5.0, -10.0],
                [5.0, 10.0],
                [10.0, 10.0],
                [10.0, 20.0],
                [-10.0, 20.0],
                [-10.0, 10.0],
                [-5.0, 10.0],
                [-5.0, -10.0],
                [-10.0, -10.0],
            ]
        );
    }

    #[test]
    fn leaves_are_clipped_to_the_jaws_and_closed_pairs_open_nothing() {
        // Wide open leaves: the jaws bound the opening.
        let wide = [-80.0, -80.0, -80.0, -80.0, 80.0, 80.0, 80.0, 80.0];
        let narrow_jaws = [-30.0, 40.0, -15.0, 5.0];
        let shown = aperture(narrow_jaws, Some(&wide), Some(&four(MlcKind::X)));
        assert_eq!(
            from_lowest(&shown.polygons[0]),
            [[-30.0, -15.0], [40.0, -15.0], [40.0, 5.0], [-30.0, 5.0]]
        );
        // Pairs 0 and 3 are outside Y1 to Y2: three pairs open within them.
        assert_eq!(shown.open_pairs, 3);
        // The two middle pairs closed (B ≤ A), as at the stepping session's
        // third control point: two separate parts.
        let closed = [-10.0, 0.0, 0.0, -10.0, 10.0, 0.0, 0.0, 10.0];
        let shown = aperture(JAWS, Some(&closed), Some(&four(MlcKind::X)));
        assert_eq!(shown.open_pairs, 2);
        assert_eq!(shown.polygons.len(), 2);
        assert_eq!(
            from_lowest(&shown.polygons[0]),
            [[-10.0, -20.0], [10.0, -20.0], [10.0, -10.0], [-10.0, -10.0]]
        );
        // Partly open: a pair whose bank B is past A by 1 mm opens 1 mm.
        let partly = [-10.0, 3.0, 0.0, -10.0, 10.0, 4.0, 0.0, 10.0];
        let shown = aperture(JAWS, Some(&partly), Some(&four(MlcKind::X)));
        assert_eq!(shown.open_pairs, 3);
        // Pair 1 (3 to 4) overlaps pair 0 (−10 to 10): one part; pair 3,
        // past the closed pair 2, another.
        assert_eq!(shown.polygons.len(), 2);
        // Openings in neighbouring pairs that do not overlap are apart.
        let apart = [-10.0, 20.0, -10.0, -10.0, -5.0, 30.0, -10.0, -10.0];
        let shown = aperture(JAWS, Some(&apart), Some(&four(MlcKind::X)));
        assert_eq!(shown.open_pairs, 2);
        assert_eq!(shown.polygons.len(), 2);
    }

    #[test]
    fn an_mlcy_is_an_mlcx_turned_90_degrees() {
        let positions = [-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0];
        let x = aperture(JAWS, Some(&positions), Some(&four(MlcKind::X)));
        // The same jaws, turned: X1, X2 swap places with Y1, Y2.
        let y = aperture(
            [-60.0, 60.0, -50.0, 50.0],
            Some(&positions),
            Some(&four(MlcKind::Y)),
        );
        assert_eq!(y.open_pairs, x.open_pairs);
        let turned: Vec<Point2> = x.polygons[0].iter().map(|[a, b]| [*b, *a]).collect();
        assert_eq!(from_lowest(&y.polygons[0]), from_lowest(&turned));
        // Its leaves move up and down.
        assert_eq!(y.leaves[0].bar.y, [-10.0 - LEAF_REACH_MM, -10.0]);
        assert_eq!(y.leaves[0].bar.x, [-20.0, -10.0]);
    }

    // PR 447's review: a fit has no widest, so 200 mm back from a tip can
    // end inside the view. A bar is drawn back to the view's edge on its
    // bank's side, and never shorter than it was.
    #[test]
    fn a_leafs_bar_reaches_back_to_the_views_edge() {
        let positions = [-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0];
        let x = aperture(JAWS, Some(&positions), Some(&four(MlcKind::X)));
        // A view 460 mm either way: the tips at ∓10 are 450 mm from its
        // edges, further than the 200 mm a bar is made with.
        let (a, b) = (x.leaves[0], x.leaves[1]);
        assert_eq!(a.bar_to((460.0, 300.0)).x, [-460.0, -10.0]);
        assert_eq!(b.bar_to((460.0, 300.0)).x, [10.0, 460.0]);
        assert_eq!(a.bar_to((460.0, 300.0)).y, a.bar.y, "its width is kept");
        // A view that ends nearer than the bar does keeps the bar.
        assert_eq!(a.bar_to((100.0, 100.0)), a.bar);
        assert_eq!(b.bar_to((100.0, 100.0)), b.bar);
        // An MLCY's leaves reach up and down, by the view's reach along Y.
        let y = aperture(
            [-60.0, 60.0, -50.0, 50.0],
            Some(&positions),
            Some(&four(MlcKind::Y)),
        );
        assert_eq!(y.leaves[0].bar_to((300.0, 460.0)).y, [-460.0, -10.0]);
        assert_eq!(y.leaves[1].bar_to((300.0, 460.0)).y, [10.0, 460.0]);
        assert_eq!(y.leaves[0].bar_to((300.0, 460.0)).x, y.leaves[0].bar.x);
        // A view with no size has no edge to reach.
        assert_eq!(a.bar_to((0.0, 0.0)), a.bar);
    }

    #[test]
    fn an_inherited_mlc_gives_the_same_aperture_at_each_control_point() {
        use crate::graphics::beam_geometry::plan_beams;
        use crate::graphics::beam_geometry::tests::{jaws, plan_file, point};

        let mut first = point(Some("0"), None, Some("0"), Some("0\\0\\0"));
        first.push(jaws(&[
            ("ASYMX", "-50\\50"),
            ("ASYMY", "-60\\60"),
            ("MLCX", "-10\\-5\\-5\\-10\\10\\5\\5\\10"),
        ]));
        let file = plan_file(vec![(
            "ARC",
            vec![first, point(Some("10"), None, None, None)],
        )]);
        let beam = &plan_beams(&file)[0];
        let at = |index: usize| {
            let point = &beam.points[index];
            aperture(
                point.jaws.unwrap(),
                point.mlc.as_deref(),
                Some(&four(MlcKind::X)),
            )
        };
        assert_eq!(at(1), at(0));
        assert_eq!(at(1).open_pairs, 4);
    }
}
