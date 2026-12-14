// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Structure Set's contours on a 2D view's plane (requirement 11.6):
//! read from Contour Data in patient mm, then put on the native slice or
//! cut by a reformat's plane, in the view's mm, as lines and as fill.
//!
//! - [`structure_contours`] and [`contours_of`]: each structure's contours,
//!   from the Contour Data (3006,0050) of its ROI Contour › Contour
//!   Sequence items, matched as `crate::rt::structures` matches them. A
//!   contour whose data is not whole numbers of points, whose point count
//!   is not its Number of Contour Points (3006,0046), or that has too few
//!   points to draw (three closed, two open), is left out. A Contour
//!   Geometric Type (3006,0042) of `POINT` or `OPEN_…` is an open polyline:
//!   it is not closed when drawn and is never filled.
//! - [`native_section`]: on the native slice, a contour shows only where
//!   every point of it lies within [`on_slice_tolerance`] of that slice's
//!   true plane, measured along the plane's normal from the slice's own
//!   position. No contour is matched by its Referenced SOP Instance UID or
//!   by a slice's place in the list, so a tilted, irregular or gapped stack
//!   shows each contour on the slice it lies on.
//! - [`plane_section`]: on a reformat, each contour is cut by the plane:
//!   the points where its edges cross the plane, in order along the line
//!   the two planes share, paired even-odd into segments. A vertex on the
//!   plane counts once; an edge in the plane is drawn as it is, and a
//!   contour wholly in the plane is drawn as on its own slice. Filled, each
//!   segment covers its contour's slab: half a slice either side of the
//!   contour's plane, as the contour stands for its slice. Nothing is
//!   interpolated or extruded from one contour to the next, so a
//!   missing-slice band stays blank except for a contour that lies in it.
//! - [`plane_outline`]: on a reformat, one structure's cuts on neighbouring
//!   slices joined into its outline where the plane cuts it (bug 1034), in
//!   place of a stripe a slice, which with dozens of structures hid the
//!   image.
//! - [`fill_spans`]: the interior of polygons along one scanline, even-odd,
//!   so a contour inside another is a hole.
//!
//! Nothing here changes a file.

use sigiledit_dicom::{DataSet, DicomFile};

use super::geometry::{spacings, usual_spacing};
use super::reformat::ViewFrame;
use super::volume::{Vec3, add_scaled, dot, sub};
use crate::rt::structures::{CONTOUR_DATA, ROI_CONTOUR, contour_items, matching, structures};
use crate::rt::{plain, top_items, values};

/// (3006,0042) Contour Geometric Type.
const CONTOUR_GEOMETRIC_TYPE: u32 = 0x3006_0042;
/// (3006,0046) Number of Contour Points.
const NUMBER_OF_CONTOUR_POINTS: u32 = 0x3006_0046;

/// The most a contour's points may lie off a native slice's plane, in mm,
/// for it to show on that slice: see [`on_slice_tolerance`].
pub const ON_SLICE_MAX_MM: f64 = 0.5;

/// How near a point must be to a reformat's plane to lie in it, in mm.
const IN_PLANE_MM: f64 = 1e-3;

/// One contour, in patient mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    /// Its points, in order.
    pub points: Vec<Vec3>,
    /// Whether its last point joins its first: a `CLOSED_PLANAR` contour.
    /// An open one is a polyline, never filled.
    pub closed: bool,
}

/// One structure's contours and colour, as the views draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct StructureContours {
    /// Its ROI Number (3006,0022), without padding.
    pub roi_number: String,
    /// Its ROI Name (3006,0026); `None` when absent or empty.
    pub name: Option<String>,
    /// Its ROI Display Color (3006,002A); `None` draws nothing.
    pub color: Option<[u8; 3]>,
    /// Whether it is the patient's outline ([`is_external`]): drawn so that
    /// it never hides the anatomy inside it.
    pub external: bool,
    /// Its contours that can be drawn.
    pub contours: Vec<Contour>,
    /// The index, from 0, of each of `contours` among its Contour Sequence
    /// items, in the same order: a contour that cannot be drawn is left
    /// out of `contours`, so the two counts differ.
    pub items: Vec<usize>,
}

/// Every structure of `file`, in the order of its Structure Set ROI
/// Sequence, with its colour and contours. A structure with no ROI Contour
/// item has none.
pub fn structure_contours(file: &DicomFile) -> Vec<StructureContours> {
    structures(file)
        .structures
        .into_iter()
        .map(|structure| {
            let (items, contours) = contour_items_of(file, &structure.roi_number)
                .into_iter()
                .unzip();
            StructureContours {
                contours,
                items,
                external: is_external(
                    structure.interpreted_type.as_deref(),
                    structure.name.as_deref(),
                ),
                roi_number: structure.roi_number,
                name: structure.name,
                color: structure.color,
            }
        })
        .collect()
}

/// Whether a structure of RT ROI Interpreted Type (3006,00A4)
/// `interpreted_type` and ROI Name `name` is the patient's outline: its
/// type is EXTERNAL; or, with no type given, it is named *Body* or
/// *External*, in any case.
pub fn is_external(interpreted_type: Option<&str>, name: Option<&str>) -> bool {
    match interpreted_type
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
    {
        Some(kind) => kind.eq_ignore_ascii_case("EXTERNAL"),
        None => name.is_some_and(|name| {
            let name = name.trim();
            name.eq_ignore_ascii_case("body") || name.eq_ignore_ascii_case("external")
        }),
    }
}

/// The contours of the structure `roi_number` of `file` that can be drawn:
/// see the module's description. None when it has no ROI Contour item.
pub fn contours_of(file: &DicomFile, roi_number: &str) -> Vec<Contour> {
    contour_items_of(file, roi_number)
        .into_iter()
        .map(|(_, contour)| contour)
        .collect()
}

/// [`contours_of`], each with the index of its Contour Sequence item.
fn contour_items_of(file: &DicomFile, roi_number: &str) -> Vec<(usize, Contour)> {
    let items = top_items(file, ROI_CONTOUR);
    let Some((_, item)) = matching(&items, roi_number) else {
        return Vec::new();
    };
    contour_items(&item.data_set)
        .iter()
        .enumerate()
        .filter_map(|(index, contour)| Some((index, contour_of(&contour.data_set)?)))
        .collect()
}

/// One Contour Sequence item as a contour, if it can be drawn.
fn contour_of(item: &DataSet) -> Option<Contour> {
    let numbers = values(item, CONTOUR_DATA)?
        .iter()
        .map(|value| value.parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect::<Option<Vec<f64>>>()?;
    if numbers.len() % 3 != 0 {
        return None;
    }
    let points: Vec<Vec3> = numbers.chunks(3).map(|p| [p[0], p[1], p[2]]).collect();
    if let Some(count) = plain(item, NUMBER_OF_CONTOUR_POINTS).filter(|c| !c.is_empty())
        && count.parse::<usize>().ok() != Some(points.len())
    {
        return None;
    }
    let kind = plain(item, CONTOUR_GEOMETRIC_TYPE).unwrap_or_default();
    let closed = !(kind == "POINT" || kind.starts_with("OPEN"));
    let fewest = if closed { 3 } else { 2 };
    (points.len() >= fewest).then_some(Contour { points, closed })
}

/// A point of a view, in mm across and down from its image's top-left
/// corner.
pub type ViewPoint = (f64, f64);

/// A line drawn in a view: its points, joined in order, and back to the
/// first when closed.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPath {
    /// Its points, in the view's mm.
    pub points: Vec<ViewPoint>,
    /// Whether the last point joins the first.
    pub closed: bool,
}

/// What a structure's contours give one view: the lines to draw, and the
/// polygons whose interior, even-odd ([`fill_spans`]), is its fill.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    /// The lines.
    pub lines: Vec<ViewPath>,
    /// The fill's polygons.
    pub fills: Vec<Vec<ViewPoint>>,
}

impl Section {
    /// Whether it draws nothing.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.fills.is_empty()
    }
}

/// How far a contour's points may lie from slice `index`'s plane, of a
/// stack whose slices are `distances` along its normal, in order, for it
/// to show on that slice: half the smaller spacing to the slice's
/// neighbours, and never more than [`ON_SLICE_MAX_MM`]. A neighbour across
/// a missing-slice gap is further off, so the slice's other neighbour
/// decides.
pub fn on_slice_tolerance(distances: &[f64], index: usize) -> f64 {
    let at = |i: usize| distances.get(i).copied();
    let Some(here) = at(index) else {
        return ON_SLICE_MAX_MM;
    };
    let before = index.checked_sub(1).and_then(at).map(|d| (here - d).abs());
    let after = at(index + 1).map(|d| (d - here).abs());
    before
        .into_iter()
        .chain(after)
        .filter(|spacing| *spacing > 0.0)
        .fold(ON_SLICE_MAX_MM, |tolerance, spacing| {
            tolerance.min(spacing / 2.0)
        })
}

/// The contours that lie on the native slice whose plane is `frame`, each
/// within `tolerance` mm of it along its normal, in the view's mm: each
/// drawn as it is, and a closed one filled.
pub fn native_section(contours: &[Contour], frame: &ViewFrame, tolerance: f64) -> Section {
    let normal = frame.normal();
    let mut section = Section::default();
    for contour in contours {
        let on_slice = contour
            .points
            .iter()
            .all(|p| dot(sub(*p, frame.origin), normal).abs() <= tolerance);
        if on_slice {
            add_whole(&mut section, contour, frame);
        }
    }
    section
}

/// `contour` drawn whole in the view of `frame`.
fn add_whole(section: &mut Section, contour: &Contour, frame: &ViewFrame) {
    let points: Vec<ViewPoint> = contour.points.iter().map(|p| frame.to_view(*p)).collect();
    if contour.closed {
        section.fills.push(points.clone());
    }
    section.lines.push(ViewPath {
        points,
        closed: contour.closed,
    });
}

/// The contours cut by the reformat plane `frame`, in the view's mm: the
/// segments where each crosses the plane, paired even-odd along the line
/// it shares with the plane. Filled, each segment of a closed contour
/// covers `half_thickness` mm either side of the contour's plane (at most
/// four times that on a plane that cuts it at a slant). See the module's
/// description.
pub fn plane_section(contours: &[Contour], frame: &ViewFrame, half_thickness: f64) -> Section {
    let mut section = Section::default();
    for contour in contours {
        let Cut {
            whole,
            edges,
            crossings,
        } = cut(contour, frame);
        if whole {
            add_whole(&mut section, contour, frame);
            continue;
        }
        section.lines.extend(edges);
        if !contour.closed || crossings.len() < 2 {
            continue;
        }
        let slab = slab_offset(contour, frame, half_thickness);
        for &[start, end] in crossings.as_chunks::<2>().0 {
            section.lines.push(ViewPath {
                points: vec![start, end],
                closed: false,
            });
            if let Some((du, dv)) = slab {
                section.fills.push(vec![
                    (start.0 + du, start.1 + dv),
                    (end.0 + du, end.1 + dv),
                    (end.0 - du, end.1 - dv),
                    (start.0 - du, start.1 - dv),
                ]);
            }
        }
    }
    section
}

/// What a reformat's plane makes of one contour.
struct Cut {
    /// Whether the contour lies wholly in the plane: drawn as it is.
    whole: bool,
    /// Its edges that lie in the plane, each drawn as it is.
    edges: Vec<ViewPath>,
    /// Where its other edges cross the plane, in the view's mm, in order
    /// along the line the contour's plane shares with it.
    crossings: Vec<ViewPoint>,
}

/// `contour` cut by the reformat plane `frame`: see [`plane_section`].
fn cut(contour: &Contour, frame: &ViewFrame) -> Cut {
    let normal = frame.normal();
    let distances: Vec<f64> = contour
        .points
        .iter()
        .map(|p| dot(sub(*p, frame.origin), normal))
        .collect();
    let mut cut = Cut {
        whole: distances.iter().all(|d| d.abs() <= IN_PLANE_MM),
        edges: Vec::new(),
        crossings: Vec::new(),
    };
    if cut.whole {
        return cut;
    }
    let count = contour.points.len();
    let edges = if contour.closed { count } else { count - 1 };
    for i in 0..edges {
        let j = (i + 1) % count;
        let (a, b) = (contour.points[i], contour.points[j]);
        let (da, db) = (distances[i], distances[j]);
        let (a_on, b_on) = (da.abs() <= IN_PLANE_MM, db.abs() <= IN_PLANE_MM);
        if a_on && b_on {
            // An edge in the plane is drawn as it is.
            cut.edges.push(ViewPath {
                points: vec![frame.to_view(a), frame.to_view(b)],
                closed: false,
            });
            continue;
        }
        // A point on the plane counts as below it, so a vertex on the
        // plane is crossed once, by whichever of its edges leaves it to
        // the other side.
        let (a_above, b_above) = (da > IN_PLANE_MM, db > IN_PLANE_MM);
        if a_above == b_above {
            continue;
        }
        let point = if a_on {
            a
        } else if b_on {
            b
        } else {
            add_scaled(a, sub(b, a), da / (da - db))
        };
        cut.crossings.push(frame.to_view(point));
    }
    // The crossings of a planar contour lie on one line: in order along
    // whichever axis of the view they spread along most.
    let crossings = &mut cut.crossings;
    let spread = |crossings: &[ViewPoint], axis: fn(&ViewPoint) -> f64| {
        let (low, high) = crossings
            .iter()
            .map(axis)
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        high - low
    };
    let across = spread(crossings, |p| p.0) >= spread(crossings, |p| p.1);
    crossings.sort_by(|p, q| {
        if across {
            p.0.total_cmp(&q.0)
        } else {
            p.1.total_cmp(&q.1)
        }
    });
    cut
}

/// How near two contours' cuts must lie, in the view's mm across them, to
/// be on one slice.
const SAME_LEVEL_MM: f64 = 0.05;

/// One slice's cuts of a structure, for [`plane_outline`]: where they lie
/// across the cuts' direction, how far its slab reaches either side, and
/// its spans along the cuts.
struct Level {
    at: f64,
    reach: f64,
    crossings: Vec<f64>,
    spans: Vec<(f64, f64)>,
}

/// One structure's outline where the reformat plane `frame` cuts it, in
/// the view's mm: on a reformat, each contour is cut along one line, its
/// slice's, and `plane_section` draws those cuts as they are, a stripe a
/// slice. Here the cuts on neighbouring slices are joined into the
/// structure's outline instead:
///
/// - each slice's cuts, from all its contours, are spans along their line,
///   even-odd, so a contour inside another is a hole;
/// - a span joins the span of the next slice it overlaps, when each is the
///   other's only one; a run of joined spans is one closed outline, its
///   left ends down one side and its right ends up the other, each end
///   closed `half_thickness` mm out from its slice across the cuts (as far
///   as `plane_section`'s fill reaches);
/// - a slice further from its neighbour than 1.5 of the structure's usual
///   spacing starts a new run, so an outline never bridges a gap, and
///   where a span splits or two merge, each run ends there;
/// - a contour wholly in the plane, an edge in it, and a cut not parallel
///   to the rest are drawn as `plane_section` draws them.
pub fn plane_outline(
    contours: &[Contour],
    frame: &ViewFrame,
    half_thickness: f64,
) -> Vec<ViewPath> {
    let mut paths = Vec::new();
    let cuts: Vec<(&Contour, Cut)> = contours
        .iter()
        .map(|contour| (contour, cut(contour, frame)))
        .collect();
    // The cuts' direction along their line, and across it: from the first
    // cut that has a length, as one that only touches the plane at a
    // vertex has none; (1, 0) only if no cut has any.
    let chord = |crossings: &[ViewPoint]| {
        let (first, last) = (crossings[0], crossings[crossings.len() - 1]);
        let (du, dv) = (last.0 - first.0, last.1 - first.1);
        (du, dv, du.hypot(dv))
    };
    let mut along: Option<ViewPoint> = None;
    for (contour, cut) in &cuts {
        if cut.whole || !contour.closed || cut.crossings.len() < 2 {
            continue;
        }
        let (du, dv, length) = chord(&cut.crossings);
        if length > 1e-9 {
            along = Some((du / length, dv / length));
            break;
        }
        along = Some((1.0, 0.0));
    }
    let direction = along.unwrap_or((1.0, 0.0));
    let across = (-direction.1, direction.0);
    let mut levels: Vec<Level> = Vec::new();
    for (
        contour,
        Cut {
            whole,
            edges,
            crossings,
        },
    ) in cuts
    {
        if whole {
            paths.push(ViewPath {
                points: contour.points.iter().map(|p| frame.to_view(*p)).collect(),
                closed: contour.closed,
            });
            continue;
        }
        paths.extend(edges);
        if !contour.closed || crossings.len() < 2 {
            continue;
        }
        let first = crossings[0];
        let (du, dv, length) = chord(&crossings);
        if length > 1e-9 && (du * across.0 + dv * across.1).abs() > 1e-3 * length {
            // Not parallel to the others: drawn as it is.
            for &[start, end] in crossings.as_chunks::<2>().0 {
                paths.push(ViewPath {
                    points: vec![start, end],
                    closed: false,
                });
            }
            continue;
        }
        let at = first.0 * across.0 + first.1 * across.1;
        let reach = slab_offset(contour, frame, half_thickness)
            .map_or(0.0, |(u, v)| (u * across.0 + v * across.1).abs());
        let positions = crossings
            .iter()
            .map(|p| p.0 * direction.0 + p.1 * direction.1);
        match levels
            .iter_mut()
            .find(|level| (level.at - at).abs() <= SAME_LEVEL_MM)
        {
            Some(level) => {
                level.crossings.extend(positions);
                level.reach = level.reach.max(reach);
            }
            None => levels.push(Level {
                at,
                reach,
                crossings: positions.collect(),
                spans: Vec::new(),
            }),
        }
    }
    if along.is_none() {
        return paths;
    }
    levels.sort_by(|a, b| a.at.total_cmp(&b.at));
    for level in &mut levels {
        level.crossings.sort_by(f64::total_cmp);
        level.spans = level
            .crossings
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[start, end]| (start, end))
            .filter(|(start, end)| end > start)
            .collect();
    }
    let ats: Vec<f64> = levels.iter().map(|level| level.at).collect();
    let usual = usual_spacing(&spacings(&ats));
    let neighbours = |k: usize| {
        usual.is_some_and(|usual| ats[k + 1] - ats[k] <= OUTLINE_GAP_FACTOR * usual + 1e-6)
    };
    // Each span's links to the overlapping spans of the next slice and of
    // the one before it.
    let overlaps = |a: (f64, f64), b: (f64, f64)| a.0 <= b.1 && b.0 <= a.1;
    let links = |k: usize, i: usize, next: bool| -> Vec<usize> {
        let other = if next { k + 1 } else { k.wrapping_sub(1) };
        let joined = if next {
            k + 1 < levels.len() && neighbours(k)
        } else {
            k > 0 && neighbours(k - 1)
        };
        if !joined {
            return Vec::new();
        }
        let span = levels[k].spans[i];
        (0..levels[other].spans.len())
            .filter(|j| overlaps(span, levels[other].spans[*j]))
            .collect()
    };
    // The span a span carries on into, if it is each other's only one.
    let carries = |k: usize, i: usize| -> Option<usize> {
        match links(k, i, true)[..] {
            [j] if links(k + 1, j, false) == [i] => Some(j),
            _ => None,
        }
    };
    let point = |position: f64, at: f64| {
        (
            direction.0 * position + across.0 * at,
            direction.1 * position + across.1 * at,
        )
    };
    for k in 0..levels.len() {
        for i in 0..levels[k].spans.len() {
            // A run starts at a span that no span before carries on into.
            let continued = k > 0
                && match links(k, i, false)[..] {
                    [j] => carries(k - 1, j) == Some(i),
                    _ => false,
                };
            if continued {
                continue;
            }
            let mut run = vec![(k, i)];
            while let Some(&(level, span)) = run.last() {
                match carries(level, span) {
                    Some(next) => run.push((level + 1, next)),
                    None => break,
                }
            }
            let (first, last) = (run[0], run[run.len() - 1]);
            let (top, bottom) = (&levels[first.0], &levels[last.0]);
            let mut points = Vec::with_capacity(run.len() * 2 + 4);
            let start = top.spans[first.1].0;
            points.push(point(start, top.at - top.reach));
            points.extend(
                run.iter()
                    .map(|&(level, span)| point(levels[level].spans[span].0, levels[level].at)),
            );
            let end = bottom.spans[last.1].1;
            points.push(point(bottom.spans[last.1].0, bottom.at + bottom.reach));
            points.push(point(end, bottom.at + bottom.reach));
            points.extend(
                run.iter()
                    .rev()
                    .map(|&(level, span)| point(levels[level].spans[span].1, levels[level].at)),
            );
            points.push(point(top.spans[first.1].1, top.at - top.reach));
            points.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-9);
            paths.push(ViewPath {
                points,
                closed: true,
            });
        }
    }
    paths
}

/// Slices further apart than this many of a structure's usual spacings
/// have a gap between them, which its outline does not bridge.
const OUTLINE_GAP_FACTOR: f64 = 1.5;

/// How far, in the view's mm, the slab `half_thickness` either side of
/// `contour`'s plane reaches from the line where `frame` cuts it: along
/// the contour's normal put onto the view, at most four half thicknesses.
/// `None` for a contour with no plane, or one parallel to the view.
fn slab_offset(contour: &Contour, frame: &ViewFrame, half_thickness: f64) -> Option<ViewPoint> {
    let normal = polygon_normal(&contour.points)?;
    let (u, v) = (dot(normal, frame.right), dot(normal, frame.down));
    let length = u.hypot(v);
    if length < 1e-6 || half_thickness <= 0.0 {
        return None;
    }
    let reach = (half_thickness / length).min(4.0 * half_thickness);
    Some((u / length * reach, v / length * reach))
}

/// The normal of the polygon `points`, one long, by Newell's method;
/// `None` when they enclose no area.
fn polygon_normal(points: &[Vec3]) -> Option<Vec3> {
    let mut normal = [0.0; 3];
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
        normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
        normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let length = dot(normal, normal).sqrt();
    (length > 1e-12).then(|| normal.map(|n| n / length))
}

/// The interior of `polygons` along the line at height `y`, even-odd: the
/// spans from left to right, each its start and end across. An edge
/// counts its lower end and not its upper one, so a vertex on the line is
/// crossed once, and a horizontal edge never.
pub fn fill_spans(polygons: &[Vec<ViewPoint>], y: f64) -> Vec<(f64, f64)> {
    let mut crossings: Vec<f64> = Vec::new();
    for polygon in polygons {
        let count = polygon.len();
        if count < 3 {
            continue;
        }
        for i in 0..count {
            let (a, b) = (polygon[i], polygon[(i + 1) % count]);
            if (a.1 > y) != (b.1 > y) {
                crossings.push(a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1));
            }
        }
    }
    crossings.sort_by(f64::total_cmp);
    crossings
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[start, end]| (start, end))
        .filter(|(start, end)| end > start)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::Element;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn close_point(a: ViewPoint, b: ViewPoint) -> bool {
        close(a.0, b.0) && close(a.1, b.1)
    }

    /// A Contour Sequence item of `kind` with `data`, and `count` points
    /// when given.
    fn item(kind: &[u8], data: &str, count: Option<&str>) -> Vec<Element> {
        let mut elements = vec![text(CONTOUR_GEOMETRIC_TYPE, b"CS", kind)];
        if let Some(count) = count {
            elements.push(text(NUMBER_OF_CONTOUR_POINTS, b"IS", count.as_bytes()));
        }
        let mut data = data.as_bytes().to_vec();
        if data.len() % 2 == 1 {
            data.push(b' ');
        }
        elements.push(text(CONTOUR_DATA, b"DS", &data));
        elements
    }

    /// A structure set of one structure, number 1, named PTV, red, whose
    /// Contour Sequence is `items`.
    fn structure_set(items: Vec<Vec<Element>>) -> DicomFile {
        file_of(vec![
            sq(
                0x3006_0020,
                vec![vec![
                    text(0x3006_0022, b"IS", b"1 "),
                    text(0x3006_0026, b"LO", b"PTV "),
                ]],
            ),
            sq(
                ROI_CONTOUR,
                vec![vec![
                    text(0x3006_002A, b"IS", b"255\\0\\0 "),
                    sq(0x3006_0040, items),
                    text(0x3006_0084, b"IS", b"1 "),
                ]],
            ),
        ])
    }

    const SQUARE: &str = "-4\\-4\\0\\4\\-4\\0\\4\\4\\0\\-4\\4\\0";

    #[test]
    fn contour_data_is_read_as_points_in_mm() {
        let file = structure_set(vec![
            item(b"CLOSED_PLANAR ", SQUARE, Some("4 ")),
            // No count: taken as it is.
            item(b"CLOSED_PLANAR ", "0\\0\\2\\1\\0\\2\\0\\1\\2", None),
        ]);
        let contours = contours_of(&file, "1");
        assert_eq!(contours.len(), 2);
        assert!(contours[0].closed);
        assert_eq!(contours[0].points[1], [4.0, -4.0, 0.0]);
        assert_eq!(contours[1].points.len(), 3);
        // Matched as numbers.
        assert_eq!(contours_of(&file, "01").len(), 2);
        assert!(contours_of(&file, "2").is_empty());

        let all = structure_contours(&file);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].roi_number, "1");
        assert_eq!(all[0].name.as_deref(), Some("PTV"));
        assert_eq!(all[0].color, Some([255, 0, 0]));
        assert_eq!(all[0].contours, contours);
        assert_eq!(all[0].items, [0, 1]);
    }

    #[test]
    fn malformed_or_miscounted_contours_are_left_out() {
        let file = structure_set(vec![
            // Not numbers.
            item(b"CLOSED_PLANAR ", "0\\0\\0\\a\\0\\0\\0\\1\\0", None),
            // Not whole points.
            item(b"CLOSED_PLANAR ", "0\\0\\0\\1\\0\\0\\0\\1", None),
            // Its count says 5.
            item(b"CLOSED_PLANAR ", SQUARE, Some("5 ")),
            // Two points cannot close.
            item(b"CLOSED_PLANAR ", "0\\0\\0\\1\\0\\0", None),
            // One point is no line.
            item(b"POINT ", "0\\0\\0", Some("1 ")),
            // Empty.
            item(b"CLOSED_PLANAR ", "", None),
            // Infinite.
            item(b"CLOSED_PLANAR ", "0\\0\\0\\inf\\0\\0\\0\\1\\0", None),
        ]);
        assert!(contours_of(&file, "1").is_empty());
        assert!(structure_contours(&file)[0].items.is_empty());
        // A structure with no ROI Contour item has none, and does not fail.
        let file = file_of(vec![sq(
            0x3006_0020,
            vec![vec![text(0x3006_0022, b"IS", b"1 ")]],
        )]);
        let all = structure_contours(&file);
        assert_eq!(all.len(), 1);
        assert!(all[0].contours.is_empty());
        assert_eq!(all[0].color, None);
    }

    #[test]
    fn open_types_are_polylines_and_closed_is_the_default() {
        let file = structure_set(vec![
            item(b"OPEN_PLANAR ", "0\\0\\0\\1\\0\\0", Some("2 ")),
            item(b"OPEN_NONPLANAR ", "0\\0\\0\\1\\0\\0\\1\\1\\1", None),
            item(b"", SQUARE, None),
        ]);
        let closed: Vec<bool> = contours_of(&file, "1").iter().map(|c| c.closed).collect();
        assert_eq!(closed, [false, false, true]);
    }

    /// An axial native slice at `z`: x across, y down, 16 mm square from
    /// (−8, −8).
    fn axial(z: f64) -> ViewFrame {
        ViewFrame {
            origin: [-8.0, -8.0, z],
            right: [1.0, 0.0, 0.0],
            down: [0.0, 1.0, 0.0],
            size: [16.0, 16.0],
        }
    }

    /// A closed square of half side `half` about `centre`, spanning `a`
    /// and `b`.
    fn square(centre: Vec3, a: Vec3, b: Vec3, half: f64) -> Contour {
        let corner = |s: f64, t: f64| add_scaled(add_scaled(centre, a, s * half), b, t * half);
        Contour {
            points: vec![
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ],
            closed: true,
        }
    }

    const X: Vec3 = [1.0, 0.0, 0.0];
    const Y: Vec3 = [0.0, 1.0, 0.0];
    const Z: Vec3 = [0.0, 0.0, 1.0];

    #[test]
    fn the_tolerance_is_half_the_smaller_spacing_at_most_half_a_mm() {
        // Regular 2 mm: capped at 0.5.
        assert_eq!(on_slice_tolerance(&[0.0, 2.0, 4.0], 1), 0.5);
        // Irregular 0.6 then 0.8: half the smaller.
        assert!(close(on_slice_tolerance(&[0.0, 0.6, 1.4], 1), 0.3));
        assert!(close(on_slice_tolerance(&[0.0, 0.6, 1.4], 2), 0.4));
        // Next to a gap: the side without it decides.
        assert!(close(on_slice_tolerance(&[0.0, 0.8, 10.0], 1), 0.4));
        // One slice, or none.
        assert_eq!(on_slice_tolerance(&[3.0], 0), 0.5);
        assert_eq!(on_slice_tolerance(&[], 0), 0.5);
    }

    #[test]
    fn a_contour_shows_only_on_the_slice_it_lies_on() {
        let on_zero = square([0.0, 0.0, 0.0], X, Y, 4.0);
        let on_two = square([0.0, 0.0, 2.0], X, Y, 2.0);
        let contours = [on_zero.clone(), on_two];
        let section = native_section(&contours, &axial(0.0), 0.5);
        assert_eq!(section.lines.len(), 1);
        assert!(section.lines[0].closed);
        assert_eq!(section.lines[0].points[0], (4.0, 4.0));
        assert_eq!(section.fills, vec![section.lines[0].points.clone()]);
        // Within the tolerance of the slice's plane, not past it.
        assert_eq!(native_section(&contours, &axial(0.4), 0.5).lines.len(), 1);
        assert!(native_section(&contours, &axial(1.0), 0.5).is_empty());
        // An open contour is drawn, not filled.
        let open = Contour {
            closed: false,
            ..on_zero
        };
        let section = native_section(&[open], &axial(0.0), 0.5);
        assert_eq!(section.lines.len(), 1);
        assert!(!section.lines[0].closed);
        assert!(section.fills.is_empty());
    }

    #[test]
    fn on_a_tilted_stack_the_contour_is_on_its_own_tilted_slice() {
        // Slices tilted 12° about x, stepping 2 mm along z: each slice's
        // plane holds x and (0, cos, sin), through (0, 0, 2i).
        let angle = 12f64.to_radians();
        let column = [0.0, angle.cos(), angle.sin()];
        let slice = |i: usize| {
            let z = i as f64 * 2.0;
            ViewFrame {
                origin: add_scaled(add_scaled([0.0, 0.0, z], X, -8.0), column, -8.0),
                right: X,
                down: column,
                size: [16.0, 16.0],
            }
        };
        // A square on slice 3's tilted plane reaches 1.25 mm above and
        // below z 6: no axial plane would hold it.
        let contour = square([0.0, 0.0, 6.0], X, column, 6.0);
        let shown: Vec<usize> = (0..6)
            .filter(|&i| !native_section(std::slice::from_ref(&contour), &slice(i), 0.5).is_empty())
            .collect();
        assert_eq!(shown, [3]);
        let section = native_section(&[contour], &slice(3), 0.5);
        assert!(close_point(section.lines[0].points[0], (2.0, 2.0)));
        assert!(close_point(section.lines[0].points[2], (14.0, 14.0)));
    }

    #[test]
    fn on_irregular_and_gapped_stacks_true_positions_decide() {
        // Irregular slices at 0, 2, 5 and 7.5; a gap from 7.5 to 17.5.
        let distances = [0.0, 2.0, 5.0, 7.5, 17.5, 20.0];
        let contours = [
            square([0.0, 0.0, 5.0], X, Y, 3.0),
            // In the gap: on no slice.
            square([0.0, 0.0, 12.5], X, Y, 3.0),
            // Just off slice 17.5, within its tolerance.
            square([0.0, 0.0, 17.7], X, Y, 3.0),
        ];
        let shown: Vec<(usize, usize)> = distances
            .iter()
            .enumerate()
            .map(|(i, z)| {
                let tolerance = on_slice_tolerance(&distances, i);
                (
                    i,
                    native_section(&contours, &axial(*z), tolerance).lines.len(),
                )
            })
            .filter(|(_, count)| *count > 0)
            .collect();
        assert_eq!(shown, [(2, 1), (4, 1)]);
    }

    /// A coronal reformat through y = `y`: x across, z down (superior at
    /// the top), 16 mm across from x −8 and 20 mm down from z 10.
    fn coronal(y: f64) -> ViewFrame {
        ViewFrame {
            origin: [-8.0, y, 10.0],
            right: X,
            down: [0.0, 0.0, -1.0],
            size: [16.0, 20.0],
        }
    }

    #[test]
    fn an_axis_aligned_cut_gives_the_segment_across_the_contour() {
        let contour = square([0.0, 0.0, 4.0], X, Y, 4.0);
        let section = plane_section(&[contour], &coronal(1.0), 1.0);
        assert_eq!(section.lines.len(), 1);
        let line = &section.lines[0];
        assert!(!line.closed);
        // x −4 to 4 is 4 to 12 across; z 4 is 6 down.
        assert!(close_point(line.points[0], (4.0, 6.0)));
        assert!(close_point(line.points[1], (12.0, 6.0)));
        // Filled, it covers its slab: 1 mm either side of z 4.
        assert_eq!(section.fills.len(), 1);
        let fill = &section.fills[0];
        let downs: Vec<f64> = fill.iter().map(|p| p.1).collect();
        assert!(close(downs.iter().copied().fold(f64::MAX, f64::min), 5.0));
        assert!(close(downs.iter().copied().fold(f64::MIN, f64::max), 7.0));
    }

    #[test]
    fn a_plane_that_misses_the_contour_cuts_nothing() {
        let contour = square([0.0, 0.0, 4.0], X, Y, 4.0);
        assert!(plane_section(&[contour], &coronal(6.0), 1.0).is_empty());
    }

    #[test]
    fn an_oblique_cut_lands_where_the_plane_meets_the_contour() {
        // The contour in the plane x + z = 4, spanning y and (1, 0, −1)/√2,
        // centred on (2, 0, 2); cut by the coronal plane y = 0.
        let slant = [1.0 / 2f64.sqrt(), 0.0, -1.0 / 2f64.sqrt()];
        let contour = square([2.0, 0.0, 2.0], slant, Y, 2.0);
        let section = plane_section(&[contour], &coronal(0.0), 1.0);
        assert_eq!(section.lines.len(), 1);
        let ends = &section.lines[0].points;
        // From (2 − √2, 0, 2 + √2) to (2 + √2, 0, 2 − √2).
        let r = 2f64.sqrt();
        assert!(close_point(ends[0], (10.0 - r, 8.0 - r)));
        assert!(close_point(ends[1], (10.0 + r, 8.0 + r)));
        // The slab reaches 1 mm either side, along the contour's normal,
        // (1, 0, 1)/√2: the plane cuts it square.
        let fill = &section.fills[0];
        let offset = (fill[0].0 - ends[0].0, fill[0].1 - ends[0].1);
        assert!(close(offset.0.hypot(offset.1), 1.0));
        assert!(close(offset.0, -offset.1));
    }

    #[test]
    fn a_slanting_cut_widens_the_slab_up_to_four_times() {
        // An axial contour cut by a plane at 60° to it: the slab's 1 mm
        // reaches 1 / cos 30° = 2 / √3 mm across the cut.
        let contour = square([0.0, 0.0, 4.0], X, Y, 4.0);
        let tilt = 30f64.to_radians();
        let frame = ViewFrame {
            origin: [-8.0, 0.0, 10.0],
            right: X,
            down: [0.0, -tilt.sin(), -tilt.cos()],
            size: [16.0, 20.0],
        };
        let section = plane_section(std::slice::from_ref(&contour), &frame, 1.0);
        let fill = &section.fills[0];
        let line = &section.lines[0].points;
        let offset = (fill[0].0 - line[0].0, fill[0].1 - line[0].1);
        assert!(close(offset.0.hypot(offset.1), 2.0 / 3f64.sqrt()));
        // Almost parallel, through the contour's centre, it stops at four.
        let flat = 89.9f64.to_radians();
        let frame = ViewFrame {
            origin: [-8.0, 0.0, 4.0],
            down: [0.0, -flat.sin(), -flat.cos()],
            ..frame
        };
        let section = plane_section(&[contour], &frame, 1.0);
        let fill = &section.fills[0];
        let line = &section.lines[0].points;
        let offset = (fill[0].0 - line[0].0, fill[0].1 - line[0].1);
        assert!(close(offset.0.hypot(offset.1), 4.0));
    }

    #[test]
    fn a_vertex_on_the_plane_counts_once() {
        // A diamond whose left and right corners lie on y = 0.
        let diamond = Contour {
            points: vec![
                [-4.0, 0.0, 4.0],
                [0.0, -4.0, 4.0],
                [4.0, 0.0, 4.0],
                [0.0, 4.0, 4.0],
            ],
            closed: true,
        };
        let section = plane_section(std::slice::from_ref(&diamond), &coronal(0.0), 1.0);
        assert_eq!(section.lines.len(), 1);
        assert!(close_point(section.lines[0].points[0], (4.0, 6.0)));
        assert!(close_point(section.lines[0].points[1], (12.0, 6.0)));
        // A corner that only touches the plane gives at most a point.
        let section = plane_section(&[diamond], &coronal(-4.0), 1.0);
        assert!(
            section
                .lines
                .iter()
                .all(|line| close_point(line.points[0], line.points[1]))
        );
    }

    #[test]
    fn a_contour_in_the_plane_is_drawn_whole() {
        // A sagittal-ish contour lying in the coronal plane y = 2.
        let contour = square([0.0, 2.0, 4.0], X, Z, 2.0);
        let section = plane_section(&[contour], &coronal(2.0), 1.0);
        assert_eq!(section.lines.len(), 1);
        assert!(section.lines[0].closed);
        assert_eq!(section.lines[0].points.len(), 4);
        assert_eq!(section.fills.len(), 1);
        // One edge in the plane, the rest off it: that edge is drawn.
        let triangle = Contour {
            points: vec![[-2.0, 0.0, 4.0], [2.0, 0.0, 4.0], [0.0, 3.0, 4.0]],
            closed: true,
        };
        let section = plane_section(&[triangle], &coronal(0.0), 1.0);
        assert!(section.lines.iter().any(|line| {
            close_point(line.points[0], (6.0, 6.0)) && close_point(line.points[1], (10.0, 6.0))
        }));
    }

    #[test]
    fn a_concave_contour_is_cut_into_two_segments() {
        // A U: two arms from x −4 to −1 and 1 to 4, joined below y = −2.
        let u = Contour {
            points: vec![
                [-4.0, -4.0, 4.0],
                [4.0, -4.0, 4.0],
                [4.0, 4.0, 4.0],
                [1.0, 4.0, 4.0],
                [1.0, -2.0, 4.0],
                [-1.0, -2.0, 4.0],
                [-1.0, 4.0, 4.0],
                [-4.0, 4.0, 4.0],
            ],
            closed: true,
        };
        let section = plane_section(&[u], &coronal(0.0), 1.0);
        let segments: Vec<(f64, f64)> = section
            .lines
            .iter()
            .map(|line| (line.points[0].0, line.points[1].0))
            .collect();
        assert_eq!(segments, [(4.0, 7.0), (9.0, 12.0)]);
        assert_eq!(section.fills.len(), 2);
    }

    #[test]
    fn an_open_contour_is_not_paired_into_segments() {
        let open = Contour {
            points: vec![[-4.0, -4.0, 4.0], [0.0, 4.0, 4.0], [4.0, -4.0, 4.0]],
            closed: false,
        };
        assert!(plane_section(&[open], &coronal(0.0), 1.0).is_empty());
    }

    #[test]
    fn fill_spans_are_even_odd() {
        let square = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert_eq!(
            fill_spans(std::slice::from_ref(&square), 5.0),
            [(0.0, 10.0)]
        );
        // Above and below: nothing.
        assert!(fill_spans(std::slice::from_ref(&square), -1.0).is_empty());
        assert!(fill_spans(std::slice::from_ref(&square), 11.0).is_empty());
        // A hole: a second polygon inside the first.
        let hole = vec![(3.0, 3.0), (7.0, 3.0), (7.0, 7.0), (3.0, 7.0)];
        assert_eq!(
            fill_spans(&[square.clone(), hole], 5.0),
            [(0.0, 3.0), (7.0, 10.0)]
        );
        // A concave U, cut through its arms.
        let u = vec![
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (7.0, 10.0),
            (7.0, 4.0),
            (3.0, 4.0),
            (3.0, 10.0),
            (0.0, 10.0),
        ];
        assert_eq!(
            fill_spans(std::slice::from_ref(&u), 6.0),
            [(0.0, 3.0), (7.0, 10.0)]
        );
        assert_eq!(fill_spans(&[u], 2.0), [(0.0, 10.0)]);
        // A vertex on the line counts once: a diamond's side corners.
        let diamond = vec![(5.0, 0.0), (10.0, 5.0), (5.0, 10.0), (0.0, 5.0)];
        assert_eq!(fill_spans(&[diamond], 5.0), [(0.0, 10.0)]);
        // Fewer than three points enclose nothing.
        assert!(fill_spans(&[vec![(0.0, 0.0), (5.0, 9.0)]], 5.0).is_empty());
    }

    /// A circle of `radius` about (`x`, `y`) on the axial plane `z`, of 32
    /// points.
    fn ring(x: f64, y: f64, z: f64, radius: f64) -> Contour {
        Contour {
            points: (0..32)
                .map(|i| {
                    let t = f64::from(i) / 32.0 * std::f64::consts::TAU;
                    [x + radius * t.cos(), y + radius * t.sin(), z]
                })
                .collect(),
            closed: true,
        }
    }

    /// A sphere of `radius` about (`x`, 0, `z0`) as a planning system
    /// contours it: a circle on each axial slice 2 mm apart that cuts it.
    fn sphere(x: f64, z0: f64, radius: f64) -> Vec<Contour> {
        (-10..=10)
            .map(|i| z0 + f64::from(i) * 2.0)
            .filter(|z| (z - z0).abs() < radius)
            .map(|z| ring(x, 0.0, z, (radius * radius - (z - z0).powi(2)).sqrt()))
            .collect()
    }

    /// A coronal reformat through y 0, wide enough for the tests' shapes:
    /// x across from −40, z down from 40.
    fn wide_coronal() -> ViewFrame {
        ViewFrame {
            origin: [-40.0, 0.0, 40.0],
            right: X,
            down: [0.0, 0.0, -1.0],
            size: [80.0, 80.0],
        }
    }

    // Bug 1034: a sphere's slices, cut by a coronal plane through it, are
    // one closed outline round it, not a stripe a slice.
    #[test]
    fn a_spheres_slices_cut_by_a_reformat_are_one_outline() {
        let contours = sphere(0.0, 0.0, 9.0);
        assert_eq!(contours.len(), 9);
        let frame = wide_coronal();
        let stripes = plane_section(&contours, &frame, 1.0);
        assert_eq!(stripes.lines.len(), 9, "a stripe a slice");
        let outline = plane_outline(&contours, &frame, 1.0);
        assert_eq!(outline.len(), 1, "{outline:?}");
        let path = &outline[0];
        assert!(path.closed);
        // Its left and right edges through each slice's cut, and its ends
        // half a slice past the first and last.
        assert_eq!(path.points.len(), 2 * 9 + 4);
        for (x, y) in &path.points {
            // In the view: x across from −40, z down from 40.
            let (px, pz) = (x - 40.0, 40.0 - y);
            assert!(px.hypot(pz) <= 9.0 + 1.0 + 1e-6, "({px}, {pz}) round it");
        }
        let widest = path
            .points
            .iter()
            .map(|(x, _)| x - 40.0)
            .fold(0.0_f64, |most, x| most.max(x.abs()));
        assert!(
            (widest - 9.0).abs() < 0.1,
            "as wide as the sphere: {widest}"
        );
        let (top, bottom) = path
            .points
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), (_, y)| {
                (lo.min(*y), hi.max(*y))
            });
        assert!(
            (top - (40.0 - 9.0)).abs() < 1e-6,
            "the top slice's slab: {top}"
        );
        assert!((bottom - (40.0 + 9.0)).abs() < 1e-6, "{bottom}");
        // A plane that misses it: nothing.
        let past = ViewFrame {
            origin: [-40.0, 20.0, 40.0],
            ..frame
        };
        assert!(plane_outline(&contours, &past, 1.0).is_empty());
    }

    // Two lobes on the same slices are an outline each; one that splits
    // into two ends where it splits, and each lobe is an outline from
    // there, so no outline bridges the space between them.
    #[test]
    fn two_lobes_are_two_outlines_and_a_split_ends_the_run() {
        let frame = wide_coronal();
        let mut lobes = sphere(-15.0, 0.0, 8.0);
        lobes.extend(sphere(15.0, 0.0, 8.0));
        let outlines = plane_outline(&lobes, &frame, 1.0);
        assert_eq!(outlines.len(), 2, "{outlines:?}");
        for outline in &outlines {
            let xs: Vec<f64> = outline.points.iter().map(|(x, _)| x - 40.0).collect();
            let all_left = xs.iter().all(|x| *x < -6.0);
            let all_right = xs.iter().all(|x| *x > 6.0);
            assert!(all_left || all_right, "one lobe each: {xs:?}");
        }
        // A trunk of three slices under the two lobes, which it joins: a
        // trunk's top slice overlaps both lobes' bottom slices.
        let mut forked: Vec<Contour> = (0..3)
            .map(|i| {
                let z = -20.0 - f64::from(i) * 2.0;
                ring(0.0, 0.0, z, 25.0)
            })
            .collect();
        for z in [-18.0, -16.0] {
            forked.push(ring(-15.0, 0.0, z, 6.0));
            forked.push(ring(15.0, 0.0, z, 6.0));
        }
        let outlines = plane_outline(&forked, &frame, 1.0);
        assert_eq!(outlines.len(), 3, "the trunk, and each lobe: {outlines:?}");
        // A hole: a ring inside another on each slice keeps its inside out.
        let holed: Vec<Contour> = (0..4)
            .flat_map(|i| {
                let z = f64::from(i) * 2.0;
                [ring(0.0, 0.0, z, 20.0), ring(0.0, 0.0, z, 8.0)]
            })
            .collect();
        let outlines = plane_outline(&holed, &frame, 1.0);
        assert_eq!(outlines.len(), 2, "either side of the hole");
        for outline in &outlines {
            assert!(
                outline
                    .points
                    .iter()
                    .all(|(x, _)| (x - 40.0).abs() >= 8.0 - 0.5),
                "nothing drawn in the hole"
            );
        }
    }

    // A gap in a structure's slices, wider than its spacing, is not
    // bridged; a contour wholly in the plane is drawn as it is.
    #[test]
    fn an_outline_never_bridges_a_gap_in_the_slices() {
        let frame = wide_coronal();
        let contours: Vec<Contour> = [0.0, 2.0, 4.0, 14.0, 16.0]
            .iter()
            .map(|z| ring(0.0, 0.0, *z, 5.0))
            .collect();
        assert_eq!(plane_outline(&contours, &frame, 1.0).len(), 2);
        // A contour on the coronal plane itself.
        let flat = Contour {
            points: vec![[-2.0, 0.0, 1.0], [2.0, 0.0, 1.0], [2.0, 0.0, 3.0]],
            closed: true,
        };
        let outline = plane_outline(std::slice::from_ref(&flat), &frame, 1.0);
        assert_eq!(outline.len(), 1);
        assert_eq!(outline[0].points.len(), 3, "as it is");
        // One slice alone: a box half a slice either side of it.
        let one = plane_outline(&[ring(0.0, 0.0, 0.0, 5.0)], &frame, 1.0);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].points.len(), 6, "{:?}", one[0].points);
    }

    // On a reformat turned in its plane, the cuts are not level in the
    // view. A first contour that only touches the plane at a vertex has a
    // cut of no length, which must not set the cuts' direction: the
    // sphere's slices are still one outline, not a stripe a slice.
    #[test]
    fn a_cut_of_no_length_does_not_set_the_direction() {
        let turn = 20f64.to_radians();
        let (c, s) = (turn.cos(), turn.sin());
        let frame = ViewFrame {
            origin: [0.0, 0.0, 0.0],
            right: [c, 0.0, s],
            down: [s, 0.0, -c],
            size: [80.0, 80.0],
        };
        // A diamond on z 30 whose one corner touches y 0, the rest beyond.
        let touching = Contour {
            points: vec![
                [0.0, 0.0, 30.0],
                [4.0, 4.0, 30.0],
                [0.0, 8.0, 30.0],
                [-4.0, 4.0, 30.0],
            ],
            closed: true,
        };
        let mut contours = vec![touching];
        contours.extend(sphere(0.0, 0.0, 9.0));
        let outline = plane_outline(&contours, &frame, 1.0);
        let closed: Vec<&ViewPath> = outline.iter().filter(|path| path.closed).collect();
        assert_eq!(closed.len(), 1, "{outline:?}");
        assert_eq!(closed[0].points.len(), 2 * 9 + 4);
        assert!(
            outline.iter().filter(|path| !path.closed).all(|path| {
                let (a, b) = (path.points[0], path.points[path.points.len() - 1]);
                close_point(a, b)
            }),
            "no stripes: {outline:?}"
        );
    }

    #[test]
    fn the_patients_outline_is_its_external_structure_or_body_by_name() {
        assert!(is_external(Some("EXTERNAL"), Some("Skin")));
        assert!(is_external(Some(" external "), None));
        assert!(
            !is_external(Some("ORGAN"), Some("Body")),
            "the type decides"
        );
        assert!(is_external(None, Some("BODY")));
        assert!(is_external(Some(""), Some(" External")));
        assert!(!is_external(None, Some("Body_PRV")));
        assert!(!is_external(None, None));
    }
}
