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
//! - [`fill_spans`]: the interior of polygons along one scanline, even-odd,
//!   so a contour inside another is a hole.
//!
//! Nothing here changes a file.

use sigiledit_dicom::{DataSet, DicomFile};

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
                roi_number: structure.roi_number,
                name: structure.name,
                color: structure.color,
            }
        })
        .collect()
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
    let normal = frame.normal();
    let mut section = Section::default();
    for contour in contours {
        let distances: Vec<f64> = contour
            .points
            .iter()
            .map(|p| dot(sub(*p, frame.origin), normal))
            .collect();
        if distances.iter().all(|d| d.abs() <= IN_PLANE_MM) {
            add_whole(&mut section, contour, frame);
            continue;
        }
        let count = contour.points.len();
        let edges = if contour.closed { count } else { count - 1 };
        let mut crossings: Vec<ViewPoint> = Vec::new();
        for i in 0..edges {
            let j = (i + 1) % count;
            let (a, b) = (contour.points[i], contour.points[j]);
            let (da, db) = (distances[i], distances[j]);
            let (a_on, b_on) = (da.abs() <= IN_PLANE_MM, db.abs() <= IN_PLANE_MM);
            if a_on && b_on {
                // An edge in the plane is drawn as it is.
                section.lines.push(ViewPath {
                    points: vec![frame.to_view(a), frame.to_view(b)],
                    closed: false,
                });
                continue;
            }
            // A point on the plane counts as below it, so a vertex on the
            // plane is crossed once, by whichever of its edges leaves it
            // to the other side.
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
            crossings.push(frame.to_view(point));
        }
        if !contour.closed || crossings.len() < 2 {
            continue;
        }
        // The crossings of a planar contour lie on one line: in order
        // along whichever axis of the view they spread along most.
        let spread = |axis: fn(&ViewPoint) -> f64| {
            let (low, high) = crossings
                .iter()
                .map(axis)
                .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            high - low
        };
        let across = spread(|p| p.0) >= spread(|p| p.1);
        crossings.sort_by(|p, q| {
            if across {
                p.0.total_cmp(&q.0)
            } else {
                p.1.total_cmp(&q.1)
            }
        });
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
}
