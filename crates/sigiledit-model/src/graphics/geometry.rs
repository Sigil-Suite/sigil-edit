// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The geometry of a stack of slices that is not a clean, regular CT
//! (requirements 11.20, 11.21, 11.22, 11.25; Graphics edge cases page), as
//! pure functions of the slices' positions and orientations.
//!
//! - **Usual spacing** ([`usual_spacing`]): the median of the distances
//!   between neighbouring slices along the normal, so a few odd gaps do not
//!   move it.
//! - **Missing slices** ([`find_gaps`]): a spacing over 1.5 × the usual one
//!   is a gap; `round(gap / usual) − 1` slices are missing there. Nothing is
//!   interpolated across it (the reformats show a blank band).
//! - **Irregular spacing** ([`spacing_range`], [`is_irregular`]): the
//!   smallest and largest spacing, gaps left out; irregular when they are
//!   more than 1% of the usual spacing (and 0.01 mm) apart.
//! - **Gantry tilt** ([`tilt_degrees`]): Gantry/Detector Tilt (0018,1120)
//!   when it is not 0, else the angle between the line through the first
//!   and last slices' positions and the slice normal. Under
//!   [`TILT_THRESHOLD`] is no tilt.
//! - **Mixed orientations** ([`group_by_orientation`]): slices grouped by
//!   their orientation, within [`ORIENTATION_TOLERANCE`], largest group
//!   first.
//!
//! Each case has a warning chip, with the page's words: [`tilt_chip`],
//! [`irregular_chip`], [`gap_chip`] and [`orientations_chip`]. None of them
//! changes a file.

use super::format_number;
use super::series::{Chip, Plane};
use super::volume::{Vec3, cross, dot, normalize, sub};

/// A spacing over this many times the usual one is a gap.
pub const GAP_FACTOR: f64 = 1.5;

/// A tilt under this many degrees counts as none.
pub const TILT_THRESHOLD: f64 = 0.5;

/// Two orientations within this many degrees of each other, normal and row
/// direction both, are one.
pub const ORIENTATION_TOLERANCE: f64 = 1.0;

/// Spacings closer than this, in mm, are one: slices at one place count as
/// one when spacings are taken.
const SAME_PLACE: f64 = 1e-6;

/// The spacings between neighbouring slices, from their distances along
/// the normal in order: `distances[i + 1] − distances[i]`.
pub fn spacings(distances: &[f64]) -> Vec<f64> {
    distances.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// The usual spacing: the median of `spacings` that are not 0 (the mean
/// of the middle two of an even count); `None` with none.
pub fn usual_spacing(spacings: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = spacings
        .iter()
        .map(|s| s.abs())
        .filter(|s| *s > SAME_PLACE && s.is_finite())
        .collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    Some(if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    })
}

/// Missing slices between two slices that are there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// The slice before it, from 0.
    pub before: usize,
    /// The slice after it: `before + 1`.
    pub after: usize,
    /// How far the slice before is along the normal, in mm.
    pub from: f64,
    /// How far the slice after is.
    pub to: f64,
    /// How many slices are missing: `round(gap / usual) − 1`, at least 1.
    pub missing: usize,
}

/// The gaps of slices at `distances` along the normal, in order: each
/// spacing over [`GAP_FACTOR`] × the usual spacing. Exactly 1.5 × is not a
/// gap.
pub fn find_gaps(distances: &[f64]) -> Vec<Gap> {
    let spacings = spacings(distances);
    let Some(usual) = usual_spacing(&spacings) else {
        return Vec::new();
    };
    spacings
        .iter()
        .enumerate()
        .filter(|(_, spacing)| spacing.abs() > GAP_FACTOR * usual + SAME_PLACE)
        .map(|(before, spacing)| Gap {
            before,
            after: before + 1,
            from: distances[before],
            to: distances[before + 1],
            missing: ((spacing.abs() / usual).round() as usize)
                .saturating_sub(1)
                .max(1),
        })
        .collect()
}

/// Whether there is a gap between neighbouring slices `a` and `b` among
/// `gaps`: the test the sampling takes ([`super::sample::trilinear`]).
pub fn across_gap(gaps: &[Gap], a: usize, b: usize) -> bool {
    let (before, after) = (a.min(b), a.max(b));
    gaps.iter()
        .any(|gap| gap.before == before && gap.after == after)
}

/// The smallest and largest spacing, leaving out `gaps` and slices at one
/// place; `None` with no spacing left.
pub fn spacing_range(distances: &[f64], gaps: &[Gap]) -> Option<(f64, f64)> {
    let spacings = spacings(distances);
    spacings
        .iter()
        .enumerate()
        .filter(|(index, _)| !gaps.iter().any(|gap| gap.before == *index))
        .map(|(_, spacing)| spacing.abs())
        .filter(|spacing| *spacing > SAME_PLACE)
        .fold(None, |range, spacing| match range {
            None => Some((spacing, spacing)),
            Some((low, high)) => Some((f64::min(low, spacing), f64::max(high, spacing))),
        })
}

/// Whether spacings over `range` are irregular for the usual spacing
/// `usual`: they are more than 1% of it, and more than 0.01 mm, apart.
pub fn is_irregular(range: (f64, f64), usual: f64) -> bool {
    range.1 - range.0 > f64::max(0.01, 0.01 * usual)
}

/// The tilt of a stack, in degrees, if it has one: `tag`, Gantry/Detector
/// Tilt (0018,1120), when it is given and not 0; else the angle between the
/// line from the first slice's position to the last's and `normal`. A tilt
/// under [`TILT_THRESHOLD`] is none.
pub fn tilt_degrees(tag: Option<f64>, positions: &[Vec3], normal: Vec3) -> Option<f64> {
    let tilt = match tag.filter(|t| t.is_finite() && *t != 0.0) {
        Some(tag) => tag.abs(),
        None => {
            let (first, last) = (positions.first()?, positions.last()?);
            let axis = sub(*last, *first);
            if dot(axis, axis).sqrt() <= SAME_PLACE {
                return None;
            }
            let cosine = dot(normalize(axis), normalize(normal)).abs().min(1.0);
            cosine.acos().to_degrees()
        }
    };
    (tilt >= TILT_THRESHOLD).then_some(tilt)
}

/// One group of slices that share an orientation.
#[derive(Clone, Debug, PartialEq)]
pub struct OrientationGroup {
    /// Its orientation: the first of its slices'.
    pub orientation: [f64; 6],
    /// The plane its normal is nearest.
    pub plane: Plane,
    /// Its slices, by their index in the list grouped, in order.
    pub members: Vec<usize>,
}

/// The row direction, column direction and normal of `orientation`, each
/// one long.
pub fn axes(orientation: &[f64; 6]) -> (Vec3, Vec3, Vec3) {
    let row = normalize([orientation[0], orientation[1], orientation[2]]);
    let column = normalize([orientation[3], orientation[4], orientation[5]]);
    (row, column, normalize(cross(row, column)))
}

/// Whether orientations `a` and `b` are one: their normals and their row
/// directions within [`ORIENTATION_TOLERANCE`].
fn same_orientation(a: &[f64; 6], b: &[f64; 6]) -> bool {
    let limit = ORIENTATION_TOLERANCE.to_radians().cos();
    let (row_a, _, normal_a) = axes(a);
    let (row_b, _, normal_b) = axes(b);
    dot(normal_a, normal_b) >= limit && dot(row_a, row_b) >= limit
}

/// `orientations` grouped: each group the slices within
/// [`ORIENTATION_TOLERANCE`] of its first, largest group first, groups of
/// one size in the order they first appear.
pub fn group_by_orientation(orientations: &[[f64; 6]]) -> Vec<OrientationGroup> {
    let mut groups: Vec<OrientationGroup> = Vec::new();
    for (index, orientation) in orientations.iter().enumerate() {
        match groups
            .iter_mut()
            .find(|group| same_orientation(&group.orientation, orientation))
        {
            Some(group) => group.members.push(index),
            None => groups.push(OrientationGroup {
                orientation: *orientation,
                plane: Plane::of_normal(axes(orientation).2),
                members: vec![index],
            }),
        }
    }
    // Stable: groups of one size keep the order they first appeared in.
    groups.sort_by_key(|group| std::cmp::Reverse(group.members.len()));
    groups
}

/// A warning chip of `text`.
fn warning(text: String) -> Chip {
    Chip {
        text,
        warning: true,
    }
}

/// *Tilted acquisition (gantry tilt 12°)*, the tilt to a whole degree.
pub fn tilt_chip(degrees: f64) -> Chip {
    warning(format!(
        "Tilted acquisition (gantry tilt {}°)",
        format_number(degrees, 0)
    ))
}

/// *Irregular spacing 2.0–3.0 mm*, smallest to largest, to a tenth.
pub fn irregular_chip(range: (f64, f64)) -> Chip {
    warning(format!(
        "Irregular spacing {}\u{2013}{} mm",
        format_number(range.0, 1),
        format_number(range.1, 1)
    ))
}

/// *3 slices missing (z 40.5–48.0 mm), not interpolated*: every gap's
/// missing slices, and the positions on `axis` of the slices either side,
/// from the first gap's start to the last gap's end (`from` and `to`, in
/// mm). *1 slice missing* for one. `None` with no gap.
pub fn gap_chip(gaps: &[Gap], axis: char, from: f64, to: f64) -> Option<Chip> {
    let missing: usize = gaps.iter().map(|gap| gap.missing).sum();
    if gaps.is_empty() {
        return None;
    }
    let (low, high) = (from.min(to), from.max(to));
    Some(warning(format!(
        "{missing} {} missing ({axis} {}\u{2013}{} mm), not interpolated",
        if missing == 1 { "slice" } else { "slices" },
        format_number(low, 1),
        format_number(high, 1)
    )))
}

/// A stack's name as the chip and the Stack select give it: *Axial (60)*.
pub fn stack_label(plane: Plane, count: usize) -> String {
    format!("{} ({count})", plane.title())
}

/// *Series has 2 orientations: shown as Axial (60) and Sagittal (20). Files
/// unchanged.*, for `groups`, each a plane and its slice count, largest
/// first. `None` for one group or none.
pub fn orientations_chip(groups: &[(Plane, usize)]) -> Option<Chip> {
    if groups.len() < 2 {
        return None;
    }
    let labels: Vec<String> = groups
        .iter()
        .map(|&(plane, count)| stack_label(plane, count))
        .collect();
    let (last, rest) = labels.split_last()?;
    Some(warning(format!(
        "Series has {} orientations: shown as {} and {last}. Files unchanged.",
        groups.len(),
        rest.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AXIAL: [f64; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    const SAGITTAL: [f64; 6] = [0.0, 1.0, 0.0, 0.0, 0.0, -1.0];

    #[test]
    fn the_usual_spacing_is_the_median_not_the_mean() {
        // Spacings 2, 2, 2, 10: the mean is 4, the median 2.
        let distances = [0.0, 2.0, 4.0, 6.0, 16.0];
        assert_eq!(spacings(&distances), [2.0, 2.0, 2.0, 10.0]);
        assert_eq!(usual_spacing(&spacings(&distances)), Some(2.0));
        // An even count: the mean of the middle two.
        assert_eq!(usual_spacing(&[2.0, 3.0, 2.5, 3.0]), Some(2.75));
        // Slices at one place, and no spacing at all.
        assert_eq!(usual_spacing(&[0.0, 2.0, 0.0]), Some(2.0));
        assert_eq!(usual_spacing(&[]), None);
        assert_eq!(usual_spacing(&[0.0]), None);
    }

    #[test]
    fn a_gap_is_over_one_and_a_half_times_the_usual_spacing() {
        // Exactly 1.5 × (3 mm on 2 mm) is not a gap.
        assert!(find_gaps(&[0.0, 2.0, 4.0, 7.0, 9.0]).is_empty());
        // Just over is.
        let gaps = find_gaps(&[0.0, 2.0, 4.0, 7.1, 9.1]);
        assert_eq!(gaps.len(), 1);
        assert_eq!((gaps[0].before, gaps[0].after), (2, 3));
        assert_eq!(gaps[0].missing, 1);
        // 2.5 mm slices with 10 mm between two: 3 missing.
        let distances = [0.0, 2.5, 5.0, 7.5, 17.5, 20.0, 22.5];
        let gaps = find_gaps(&distances);
        assert_eq!(
            gaps,
            [Gap {
                before: 3,
                after: 4,
                from: 7.5,
                to: 17.5,
                missing: 3,
            }]
        );
        assert!(across_gap(&gaps, 3, 4));
        assert!(across_gap(&gaps, 4, 3));
        assert!(!across_gap(&gaps, 2, 3));
        assert!(find_gaps(&[1.0]).is_empty());
    }

    #[test]
    fn the_spacing_range_leaves_gaps_out_and_says_when_it_is_irregular() {
        let distances = [0.0, 2.0, 5.0, 7.5, 9.5, 12.5];
        let gaps = find_gaps(&distances);
        assert!(gaps.is_empty());
        assert_eq!(spacing_range(&distances, &gaps), Some((2.0, 3.0)));
        assert!(is_irregular((2.0, 3.0), 2.5));
        // A gap's spacing is not part of the range.
        let gapped = [0.0, 2.0, 4.0, 14.0, 16.0];
        let gaps = find_gaps(&gapped);
        assert_eq!(gaps.len(), 1);
        assert_eq!(spacing_range(&gapped, &gaps), Some((2.0, 2.0)));
        assert!(!is_irregular((2.0, 2.0), 2.0));
        // Under 1% of the usual spacing apart, or 0.01 mm, is regular.
        assert!(!is_irregular((2.0, 2.015), 2.0));
        assert!(is_irregular((2.0, 2.03), 2.0));
        assert!(!is_irregular((0.5, 0.509), 0.5), "0.01 mm at the least");
        assert_eq!(spacing_range(&[3.0], &[]), None);
    }

    #[test]
    fn tilt_comes_from_the_tag_else_from_the_positions_and_under_half_a_degree_is_none() {
        let positions: Vec<Vec3> = (0..5).map(|i| [0.0, 0.0, f64::from(i) * 2.0]).collect();
        let straight = [0.0, 0.0, 1.0];
        assert_eq!(tilt_degrees(Some(12.0), &positions, straight), Some(12.0));
        assert_eq!(tilt_degrees(Some(-15.0), &positions, straight), Some(15.0));
        assert_eq!(tilt_degrees(Some(0.0), &positions, straight), None);
        assert_eq!(tilt_degrees(None, &positions, straight), None);
        // Slices stepping along z with a normal 12° from it.
        let angle = 12f64.to_radians();
        let normal = [0.0, -angle.sin(), angle.cos()];
        let tilt = tilt_degrees(None, &positions, normal).unwrap();
        assert!((tilt - 12.0).abs() < 1e-9, "{tilt}");
        // 0.4°: none; and a tag under half a degree is none too.
        let slight = 0.4f64.to_radians();
        assert_eq!(
            tilt_degrees(None, &positions, [0.0, -slight.sin(), slight.cos()]),
            None
        );
        assert_eq!(tilt_degrees(Some(0.3), &positions, straight), None);
        // One slice, or none: no line to measure.
        assert_eq!(tilt_degrees(None, &positions[..1], normal), None);
        assert_eq!(tilt_degrees(None, &[], normal), None);
    }

    #[test]
    fn orientations_are_grouped_within_a_degree_largest_first() {
        let half = 0.5f64.to_radians();
        let nearly_axial = [half.cos(), half.sin(), 0.0, -half.sin(), half.cos(), 0.0];
        let two = 2f64.to_radians();
        let tilted = [1.0, 0.0, 0.0, 0.0, two.cos(), two.sin()];
        let orientations = [
            SAGITTAL,
            AXIAL,
            nearly_axial,
            AXIAL,
            SAGITTAL,
            tilted,
            AXIAL,
        ];
        let groups = group_by_orientation(&orientations);
        let summary: Vec<(Plane, Vec<usize>)> = groups
            .iter()
            .map(|group| (group.plane, group.members.clone()))
            .collect();
        assert_eq!(
            summary,
            [
                (Plane::Axial, vec![1, 2, 3, 6]),
                (Plane::Sagittal, vec![0, 4]),
                // 2° off: a group of its own.
                (Plane::Axial, vec![5]),
            ]
        );
        assert_eq!(groups[0].orientation, AXIAL, "the first slice's");
        // A tie: the one first seen first.
        let tie = group_by_orientation(&[SAGITTAL, AXIAL, AXIAL, SAGITTAL]);
        assert_eq!(tie[0].plane, Plane::Sagittal);
        assert!(group_by_orientation(&[]).is_empty());
        // A row direction turned round (rows read the other way) is another
        // orientation even with the same plane.
        let flipped = [-1.0, 0.0, 0.0, 0.0, -1.0, 0.0];
        assert_eq!(group_by_orientation(&[AXIAL, flipped]).len(), 2);
    }

    #[test]
    fn the_chips_say_what_the_page_says() {
        let chip = |chip: Chip| {
            assert!(chip.warning);
            chip.text
        };
        assert_eq!(
            chip(tilt_chip(12.0)),
            "Tilted acquisition (gantry tilt 12°)"
        );
        assert_eq!(
            chip(tilt_chip(11.6)),
            "Tilted acquisition (gantry tilt 12°)"
        );
        assert_eq!(
            chip(irregular_chip((2.0, 3.0))),
            "Irregular spacing 2.0\u{2013}3.0 mm"
        );
        let gaps = find_gaps(&[0.0, 2.5, 5.0, 7.5, 17.5, 20.0]);
        assert_eq!(
            chip(gap_chip(&gaps, 'z', 17.5, 7.5).unwrap()),
            "3 slices missing (z 7.5\u{2013}17.5 mm), not interpolated"
        );
        let one = find_gaps(&[0.0, 2.0, 4.0, 8.0]);
        assert_eq!(
            chip(gap_chip(&one, 'z', -4.0, 0.0).unwrap()),
            "1 slice missing (z \u{2212}4.0\u{2013}0.0 mm), not interpolated"
        );
        assert_eq!(gap_chip(&[], 'z', 0.0, 1.0), None);
        assert_eq!(
            chip(orientations_chip(&[(Plane::Axial, 60), (Plane::Sagittal, 20)]).unwrap()),
            "Series has 2 orientations: shown as Axial (60) and Sagittal (20). Files unchanged."
        );
        assert_eq!(
            chip(
                orientations_chip(&[
                    (Plane::Axial, 60),
                    (Plane::Sagittal, 20),
                    (Plane::Coronal, 5)
                ])
                .unwrap()
            ),
            "Series has 3 orientations: shown as Axial (60), Sagittal (20) and Coronal (5). \
             Files unchanged."
        );
        assert_eq!(orientations_chip(&[(Plane::Axial, 60)]), None);
        assert_eq!(stack_label(Plane::Sagittal, 20), "Sagittal (20)");
    }
}
