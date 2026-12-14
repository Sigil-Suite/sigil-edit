// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Two-way linking between the 2D views and the tag tree (requirement
//! 11.14; Graphics page, Linked tags panel), as pure rules.
//!
//! - [`Selected`]: what is selected in the views: a structure, one of its
//!   contours, or the dose. A beam and its control point are selected apart
//!   from these ([`BeamSelection`], SE-75a).
//! - [`hit_test`]: what a click at a point of a view selects, from the
//!   lines the view drew there, in the view's mm: the nearest contour line
//!   within the hit zone, else the nearest isodose line within it, else
//!   nothing. Contours come first, as they are drawn over the dose. Only
//!   what is drawn can be hit: a hidden structure draws no line.
//! - [`clicked`]: the selection after a click: a click on the contour
//!   already selected selects its whole structure, and a click on it again
//!   its contour; a click on nothing selects nothing.
//! - [`StructureLinks`]: where a structure set's structures and contours
//!   are in its tag tree, both ways. A structure's row is its Structure Set
//!   ROI item; a contour's is its item of the ROI Contour item's Contour
//!   Sequence. Any row inside a contour's item selects that contour; any
//!   other row inside one of a structure's items (Structure Set ROI, ROI
//!   Contour, RT ROI Observations) selects the structure. The rows the
//!   Linked tags panel lists are its elements ([`StructureLinks::listed`]).
//! - The dose is its RT Dose file: its row is Dose Units (3004,0002), and
//!   any row of the file selects it ([`dose_row`], [`dose_listed`]).
//! - A beam's row is its Beam Sequence item, and a control point's its
//!   Control Point Sequence item. Any row inside a control point's item
//!   selects that control point of its beam; any other row inside a beam's
//!   item selects the beam at its first control point
//!   ([`beam_selected_by`], [`beam_row`]). The Linked tags panel lists the
//!   elements of the control point's item ([`beam_listed`], SE-77).
//!
//! Nothing here changes a file.

use sigiledit_dicom::DicomFile;

use super::beam_geometry::PlanBeam;
use super::beams::BeamSelection;
use super::contours::{ViewPath, ViewPoint};
use crate::rt::same_number;
use crate::rt::structures::{ROI_CONTOUR, ROI_DISPLAY_COLOR, structures};
use crate::tags::{NodePath, Part};

/// (3006,0040) Contour Sequence.
const CONTOUR_SEQUENCE: u32 = 0x3006_0040;
/// (3004,0002) Dose Units.
pub const DOSE_UNITS: u32 = 0x3004_0002;

/// The Linked tags panel's text when nothing on the series can be linked:
/// it has no RT object, or one of another frame of reference.
pub const IMAGE_ONLY_TEXT: &str = "Click a point in the image to see the image's own tags. \
                                   No structures or dose are linked on this series.";

/// The Linked tags panel's text while nothing is selected on a series
/// whose overlays can be linked: the status bar's hint.
pub const HINT_TEXT: &str = "Click a contour, beam or dose line to see its tags";

/// What is selected in the views.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selected {
    /// A whole structure, by its ROI Number.
    Structure {
        /// Its ROI Number.
        roi_number: String,
    },
    /// One contour of a structure.
    Contour {
        /// Its structure's ROI Number.
        roi_number: String,
        /// Its index, from 0, among its Contour Sequence's items.
        item: usize,
    },
    /// The RT Dose shown.
    Dose,
}

impl Selected {
    /// The structure it is or is in, by ROI Number; `None` for the dose.
    pub fn roi_number(&self) -> Option<&str> {
        match self {
            Selected::Structure { roi_number } | Selected::Contour { roi_number, .. } => {
                Some(roi_number)
            }
            Selected::Dose => None,
        }
    }

    /// Whether the contour `item` of structure `roi_number` is drawn
    /// highlighted: it is selected, or its structure is.
    pub fn highlights(&self, roi_number: &str, item: usize) -> bool {
        match self {
            Selected::Structure { roi_number: own } => same_number(own, roi_number),
            Selected::Contour {
                roi_number: own,
                item: own_item,
            } => same_number(own, roi_number) && *own_item == item,
            Selected::Dose => false,
        }
    }

    /// Whether it is the whole structure `roi_number`, not one of its
    /// contours.
    pub fn is_structure(&self, roi_number: &str) -> bool {
        matches!(self, Selected::Structure { roi_number: own } if same_number(own, roi_number))
    }

    /// The tag the Linked tags panel highlights: ROI Display Color for a
    /// structure or contour, Dose Units for the dose.
    pub fn linked_tag(&self) -> u32 {
        match self {
            Selected::Structure { .. } | Selected::Contour { .. } => ROI_DISPLAY_COLOR,
            Selected::Dose => DOSE_UNITS,
        }
    }
}

/// The lines one contour drew in a view, in the view's mm.
#[derive(Clone, Debug, PartialEq)]
pub struct ContourLines {
    /// Its structure's ROI Number.
    pub roi_number: String,
    /// Its Contour Sequence item.
    pub item: usize,
    /// Its lines.
    pub lines: Vec<ViewPath>,
}

/// How far `at` is from the line through `points`, joined in order and
/// back to the first when `closed`; a single point is its distance.
/// Infinite with no point.
pub fn distance_to_path(at: ViewPoint, points: &[ViewPoint], closed: bool) -> f64 {
    let segment = |a: ViewPoint, b: ViewPoint| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (at.0 - (a.0 + t * dx)).hypot(at.1 - (a.1 + t * dy))
    };
    match points {
        [] => f64::INFINITY,
        [one] => segment(*one, *one),
        _ => {
            let open = points
                .windows(2)
                .map(|pair| segment(pair[0], pair[1]))
                .fold(f64::INFINITY, f64::min);
            if closed {
                open.min(segment(points[points.len() - 1], points[0]))
            } else {
                open
            }
        }
    }
}

/// What a click at `at` selects, `radius` mm being the hit zone in the
/// view's mm: the contour of `contours` whose line is nearest, if within
/// it; else the dose, if one of its isodose lines `dose` is; else nothing.
pub fn hit_test(
    contours: &[ContourLines],
    dose: &[Vec<ViewPoint>],
    at: ViewPoint,
    radius: f64,
) -> Option<Selected> {
    let nearest = contours
        .iter()
        .flat_map(|contour| {
            contour
                .lines
                .iter()
                .map(move |line| (contour, distance_to_path(at, &line.points, line.closed)))
        })
        .filter(|(_, distance)| *distance <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((contour, _)) = nearest {
        return Some(Selected::Contour {
            roi_number: contour.roi_number.clone(),
            item: contour.item,
        });
    }
    dose.iter()
        .any(|line| distance_to_path(at, line, false) <= radius)
        .then_some(Selected::Dose)
}

/// The selection after a click that hit `hit`, `current` being selected
/// before: see the module's description.
pub fn clicked(current: Option<&Selected>, hit: Option<Selected>) -> Option<Selected> {
    match (current, &hit) {
        (
            Some(Selected::Contour { roi_number, item }),
            Some(Selected::Contour {
                roi_number: hit_roi,
                item: hit_item,
            }),
        ) if same_number(roi_number, hit_roi) && item == hit_item => Some(Selected::Structure {
            roi_number: roi_number.clone(),
        }),
        _ => hit,
    }
}

/// What a viewport says of the selection: *Selected in view: PTV contour,
/// slice 3*, *Selected in view: PTV*, or *Selected in view: dose*. `name`
/// is the structure's, *—* without one; `slice`, from 0, the native slice
/// a contour lies on, if known.
pub fn selection_text(selected: &Selected, name: Option<&str>, slice: Option<usize>) -> String {
    let name = name.unwrap_or("\u{2014}");
    let what = match (selected, slice) {
        (Selected::Structure { .. }, _) => name.to_owned(),
        (Selected::Contour { .. }, Some(slice)) => format!("{name} contour, slice {}", slice + 1),
        (Selected::Contour { .. }, None) => format!("{name} contour"),
        (Selected::Dose, _) => "dose".to_owned(),
    };
    format!("Selected in view: {what}")
}

/// What selecting row `node` of a plan's tag tree selects among `beams`,
/// the plan's: see the module's description. `None` for a row in no beam.
pub fn beam_selected_by(beams: &[PlanBeam], node: &NodePath) -> Option<BeamSelection> {
    let (beam, entry) = beams
        .iter()
        .enumerate()
        .find(|(_, beam)| node.is_within(&beam.path))?;
    let control_point = entry
        .points
        .iter()
        .position(|point| node.is_within(&point.path))
        .unwrap_or(0);
    Some(BeamSelection {
        beam,
        control_point,
    })
}

/// The tag-tree row of `selection` among `beams`: its control point's item,
/// else its beam's item; `None` when the plan has no such beam.
pub fn beam_row(beams: &[PlanBeam], selection: BeamSelection) -> Option<NodePath> {
    let beam = beams.get(selection.beam)?;
    Some(
        beam.points
            .get(selection.control_point)
            .map_or_else(|| beam.path.clone(), |point| point.path.clone()),
    )
}

/// The rows the Linked tags panel lists for `selection` among `beams`, the
/// plan `file`'s (SE-77): the elements of its control point's item, else of
/// its beam's item; none when the plan has no such beam.
pub fn beam_listed(
    file: &DicomFile,
    beams: &[PlanBeam],
    selection: BeamSelection,
) -> Vec<NodePath> {
    beam_row(beams, selection).map_or_else(Vec::new, |item| elements_of(file, &item))
}

/// The Linked tags panel's selection line for a beam: *Selected in view:
/// ARC1, control point 3*, `control_point` counted from 0; *Selected in
/// view: ARC1* without one.
pub fn beam_selection_text(label: &str, control_point: Option<usize>) -> String {
    match control_point {
        Some(index) => format!("Selected in view: {label}, control point {}", index + 1),
        None => format!("Selected in view: {label}"),
    }
}

/// The Linked tags panel's path line for a beam: *RTPLAN › Beam Sequence
/// [2] › Control Point Sequence [3]*, items counted from 1; only the Beam
/// Sequence item without a control point.
pub fn beam_path_text(beam: usize, control_point: Option<usize>) -> String {
    let beam = format!("RTPLAN \u{203A} Beam Sequence [{}]", beam + 1);
    match control_point {
        Some(index) => format!("{beam} \u{203A} Control Point Sequence [{}]", index + 1),
        None => beam,
    }
}

/// One structure's places in the tag tree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StructureEntry {
    /// Its ROI Number.
    roi_number: String,
    /// Its ROI Name, if any.
    name: Option<String>,
    /// Its Structure Set ROI item.
    roi_item: NodePath,
    /// Its ROI Contour item, if any.
    contour_item: Option<NodePath>,
    /// Its other items: RT ROI Observations.
    others: Vec<NodePath>,
    /// The Contour Sequence element of its ROI Contour item, if any.
    contour_sequence: Option<NodePath>,
}

/// Where an RT Structure Set's structures and contours are in its tag tree:
/// see the module's description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureLinks {
    entries: Vec<StructureEntry>,
}

impl StructureLinks {
    /// The places of `file`'s structures, as `crate::rt::structures`
    /// matches its items.
    pub fn of(file: &DicomFile) -> Self {
        let entries = structures(file)
            .structures
            .into_iter()
            .filter_map(|structure| {
                let mut paths = structure.paths.into_iter();
                let roi_item = paths.next()?;
                let (contour_items, others): (Vec<NodePath>, Vec<NodePath>) =
                    paths.partition(|path| {
                        path.levels
                            .first()
                            .is_some_and(|level| level.tag == ROI_CONTOUR)
                    });
                let contour_item = contour_items.into_iter().next();
                let contour_sequence = contour_item.as_ref().and_then(|item| {
                    let data_set = &item.item(file)?.data_set;
                    let index = data_set
                        .elements
                        .iter()
                        .position(|element| element.tag == CONTOUR_SEQUENCE)?;
                    item.element_at(index, CONTOUR_SEQUENCE)
                });
                Some(StructureEntry {
                    roi_number: structure.roi_number,
                    name: structure.name,
                    roi_item,
                    contour_item,
                    others,
                    contour_sequence,
                })
            })
            .collect();
        StructureLinks { entries }
    }

    fn entry(&self, roi_number: &str) -> Option<&StructureEntry> {
        self.entries
            .iter()
            .find(|entry| same_number(&entry.roi_number, roi_number))
    }

    /// The structure's name, if it has one.
    pub fn name(&self, roi_number: &str) -> Option<&str> {
        self.entry(roi_number)?.name.as_deref()
    }

    /// The tag-tree row that `selected` selects: a structure's Structure
    /// Set ROI item, or a contour's Contour Sequence item. `None` for the
    /// dose, or what the file does not hold.
    pub fn row_of(&self, selected: &Selected) -> Option<NodePath> {
        match selected {
            Selected::Structure { roi_number } => Some(self.entry(roi_number)?.roi_item.clone()),
            Selected::Contour { roi_number, item } => self
                .entry(roi_number)?
                .contour_sequence
                .as_ref()?
                .item_at(*item),
            Selected::Dose => None,
        }
    }

    /// What selecting the tag-tree row `node` selects in the views: the
    /// contour whose item it is in, else the structure one of whose items
    /// it is in; `None` for a row in none.
    pub fn selected_by(&self, node: &NodePath) -> Option<Selected> {
        for entry in &self.entries {
            if let Some(sequence) = &entry.contour_sequence
                && node.is_within(sequence)
                && let Some(item) = node.levels[sequence.levels.len() - 1].item
            {
                return Some(Selected::Contour {
                    roi_number: entry.roi_number.clone(),
                    item,
                });
            }
        }
        self.entries
            .iter()
            .find(|entry| {
                std::iter::once(&entry.roi_item)
                    .chain(&entry.contour_item)
                    .chain(&entry.others)
                    .any(|path| node.is_within(path))
            })
            .map(|entry| Selected::Structure {
                roi_number: entry.roi_number.clone(),
            })
    }

    /// The rows the Linked tags panel lists for `selected` in `file`, in
    /// order: for a structure, the elements of its Structure Set ROI item,
    /// then those of its ROI Contour item; for a contour, its ROI Display
    /// Color, then the elements of its Contour Sequence item. None for the
    /// dose or what the file does not hold.
    pub fn listed(&self, file: &DicomFile, selected: &Selected) -> Vec<NodePath> {
        let Some(entry) = selected.roi_number().and_then(|roi| self.entry(roi)) else {
            return Vec::new();
        };
        match selected {
            Selected::Structure { .. } => std::iter::once(&entry.roi_item)
                .chain(&entry.contour_item)
                .flat_map(|item| elements_of(file, item))
                .collect(),
            Selected::Contour { .. } => {
                let colour = entry
                    .contour_item
                    .iter()
                    .flat_map(|item| elements_of(file, item))
                    .filter(|path| path.levels.last().map(|l| l.tag) == Some(ROI_DISPLAY_COLOR));
                let contour = self
                    .row_of(selected)
                    .map(|item| elements_of(file, &item))
                    .unwrap_or_default();
                colour.chain(contour).collect()
            }
            Selected::Dose => Vec::new(),
        }
    }

    /// The Linked tags panel's path line for `selected`: *RTSTRUCT ›
    /// Structure Set ROI Sequence [1]* or *RTSTRUCT › ROI Contour Sequence
    /// [1] › Contour Sequence [44]*, items counted from 1.
    pub fn path_text(&self, selected: &Selected) -> String {
        let item_of = |path: &NodePath| {
            path.levels
                .first()
                .and_then(|level| level.item)
                .map_or(0, |item| item + 1)
        };
        let Some(entry) = selected.roi_number().and_then(|roi| self.entry(roi)) else {
            return "RTDOSE".to_owned();
        };
        match selected {
            Selected::Structure { .. } => format!(
                "RTSTRUCT \u{203A} Structure Set ROI Sequence [{}]",
                item_of(&entry.roi_item)
            ),
            Selected::Contour { item, .. } => format!(
                "RTSTRUCT \u{203A} ROI Contour Sequence [{}] \u{203A} Contour Sequence [{}]",
                entry.contour_item.as_ref().map_or(0, item_of),
                item + 1
            ),
            Selected::Dose => "RTDOSE".to_owned(),
        }
    }
}

/// The paths of the elements of the item at `item` of `file`, in order.
fn elements_of(file: &DicomFile, item: &NodePath) -> Vec<NodePath> {
    item.item(file).map_or_else(Vec::new, |found| {
        found
            .data_set
            .elements
            .iter()
            .enumerate()
            .filter_map(|(index, element)| item.element_at(index, element.tag))
            .collect()
    })
}

/// The tag-tree row of an RT Dose file `file` that selecting the dose
/// selects: its Dose Units (3004,0002), else its first element.
pub fn dose_row(file: &DicomFile) -> Option<NodePath> {
    let elements = &file.body.elements;
    let index = elements
        .iter()
        .position(|element| element.tag == DOSE_UNITS)
        .or_else(|| (!elements.is_empty()).then_some(0))?;
    Some(NodePath::top(Part::Body, index, elements[index].tag))
}

/// The rows the Linked tags panel lists for the dose `file`: its RT Dose
/// module's top-level elements, group 3004, in order.
pub fn dose_listed(file: &DicomFile) -> Vec<NodePath> {
    file.body
        .elements
        .iter()
        .enumerate()
        .filter(|(_, element)| element.tag >> 16 == 0x3004)
        .map(|(index, element)| NodePath::top(Part::Body, index, element.tag))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};

    fn square(centre: (f64, f64), half: f64) -> ViewPath {
        let (x, y) = centre;
        ViewPath {
            points: vec![
                (x - half, y - half),
                (x + half, y - half),
                (x + half, y + half),
                (x - half, y + half),
            ],
            closed: true,
        }
    }

    fn lines(roi: &str, item: usize, line: ViewPath) -> ContourLines {
        ContourLines {
            roi_number: roi.to_owned(),
            item,
            lines: vec![line],
        }
    }

    fn contour(roi: &str, item: usize) -> Selected {
        Selected::Contour {
            roi_number: roi.to_owned(),
            item,
        }
    }

    #[test]
    fn the_distance_to_a_line_is_to_its_nearest_segment() {
        let line = square((0.0, 0.0), 4.0);
        assert_eq!(distance_to_path((0.0, -6.0), &line.points, true), 2.0);
        // Closed: the edge back to the first point counts; open, not.
        assert_eq!(distance_to_path((-6.0, 0.0), &line.points, true), 2.0);
        assert!(distance_to_path((-6.0, 0.0), &line.points, false) > 2.0);
        assert_eq!(distance_to_path((3.0, 4.0), &[(0.0, 0.0)], false), 5.0);
        assert!(distance_to_path((0.0, 0.0), &[], false).is_infinite());
    }

    #[test]
    fn a_click_within_the_hit_zone_selects_the_nearest_line() {
        let contours = [
            lines("1", 0, square((0.0, 0.0), 4.0)),
            lines("2", 3, square((0.0, 0.0), 5.0)),
        ];
        // 0.4 mm off the inner square, 0.6 mm off the outer: the inner.
        assert_eq!(
            hit_test(&contours, &[], (0.0, 4.4), 1.0),
            Some(contour("1", 0))
        );
        assert_eq!(
            hit_test(&contours, &[], (0.0, 4.8), 1.0),
            Some(contour("2", 3))
        );
        // Outside the hit zone of both: nothing.
        assert_eq!(hit_test(&contours, &[], (0.0, 7.0), 1.0), None);
        // A wider zone reaches it.
        assert_eq!(
            hit_test(&contours, &[], (0.0, 7.0), 2.5),
            Some(contour("2", 3))
        );
        // Inside, far from every line: nothing; nothing drawn, nothing.
        assert_eq!(hit_test(&contours, &[], (0.0, 0.0), 1.0), None);
        assert_eq!(hit_test(&[], &[], (0.0, 4.0), 1.0), None);
    }

    #[test]
    fn a_contour_comes_before_a_dose_line_and_the_dose_is_hit_alone() {
        let contours = [lines("1", 0, square((0.0, 0.0), 4.0))];
        let dose = [vec![(-10.0, 4.2), (10.0, 4.2)]];
        // Nearer the dose line, but a contour is within the zone too.
        assert_eq!(
            hit_test(&contours, &dose, (0.0, 4.3), 1.0),
            Some(contour("1", 0))
        );
        // Only the dose line within it.
        assert_eq!(
            hit_test(&contours, &dose, (8.0, 4.0), 1.0),
            Some(Selected::Dose)
        );
        assert_eq!(hit_test(&[], &dose, (0.0, 9.0), 1.0), None);
    }

    #[test]
    fn clicking_the_selected_contour_again_selects_its_structure() {
        let hit = contour("1", 2);
        assert_eq!(clicked(None, Some(hit.clone())), Some(hit.clone()));
        let structure = Selected::Structure {
            roi_number: "1".to_owned(),
        };
        assert_eq!(
            clicked(Some(&hit), Some(contour("01", 2))),
            Some(structure.clone())
        );
        // And again, the contour.
        assert_eq!(clicked(Some(&structure), Some(hit.clone())), Some(hit));
        // Another contour, or the dose: that.
        assert_eq!(
            clicked(Some(&contour("1", 2)), Some(contour("1", 3))),
            Some(contour("1", 3))
        );
        assert_eq!(
            clicked(Some(&structure), Some(Selected::Dose)),
            Some(Selected::Dose)
        );
        // A click on nothing selects nothing.
        assert_eq!(clicked(Some(&structure), None), None);
    }

    #[test]
    fn what_is_highlighted_and_which_tag_is_linked() {
        let structure = Selected::Structure {
            roi_number: "2".to_owned(),
        };
        assert!(structure.highlights("02", 0) && structure.highlights("2", 7));
        assert!(!structure.highlights("1", 0));
        let one = contour("2", 1);
        assert!(one.highlights("2", 1) && !one.highlights("2", 0));
        assert!(!Selected::Dose.highlights("2", 1));
        // The whole structure, not one of its contours.
        assert!(structure.is_structure("02") && !structure.is_structure("1"));
        assert!(!one.is_structure("2") && !Selected::Dose.is_structure("2"));
        assert_eq!(one.roi_number(), Some("2"));
        assert_eq!(Selected::Dose.roi_number(), None);
        assert_eq!(one.linked_tag(), 0x3006_002A);
        assert_eq!(structure.linked_tag(), 0x3006_002A);
        assert_eq!(Selected::Dose.linked_tag(), 0x3004_0002);
    }

    #[test]
    fn the_selection_line_names_what_is_selected() {
        assert_eq!(
            selection_text(&contour("1", 43), Some("PTV_7000"), Some(87)),
            "Selected in view: PTV_7000 contour, slice 88"
        );
        assert_eq!(
            selection_text(&contour("1", 0), None, None),
            "Selected in view: \u{2014} contour"
        );
        assert_eq!(
            selection_text(
                &Selected::Structure {
                    roi_number: "1".to_owned()
                },
                Some("PTV"),
                None
            ),
            "Selected in view: PTV"
        );
        assert_eq!(
            selection_text(&Selected::Dose, None, None),
            "Selected in view: dose"
        );
    }

    /// A structure set: Structure Set ROI items for ROI 1 (PTV) and 2
    /// (BLADDER), and ROI Contour items in the other order, ROI 2's first;
    /// ROI 1's holds two contours, and an RT ROI Observations item for 1.
    fn structure_set() -> DicomFile {
        let contour = |z: &[u8]| {
            vec![
                text(0x3006_0042, b"CS", b"CLOSED_PLANAR "),
                text(0x3006_0050, b"DS", z),
            ]
        };
        file_of(vec![
            text(0x0008_0016, b"UI", b"1.2.840.10008.5.1.4.1.1.481.3\0"),
            sq(
                0x3006_0020,
                vec![
                    vec![
                        text(0x3006_0022, b"IS", b"1 "),
                        text(0x3006_0026, b"LO", b"PTV "),
                    ],
                    vec![
                        text(0x3006_0022, b"IS", b"2 "),
                        text(0x3006_0026, b"LO", b"BLADDER "),
                    ],
                ],
            ),
            sq(
                ROI_CONTOUR,
                vec![
                    vec![
                        text(ROI_DISPLAY_COLOR, b"IS", b"0\\0\\255 "),
                        text(0x3006_0084, b"IS", b"2 "),
                    ],
                    vec![
                        text(ROI_DISPLAY_COLOR, b"IS", b"255\\0\\0 "),
                        sq(
                            CONTOUR_SEQUENCE,
                            vec![contour(b"0\\0\\0 "), contour(b"0\\0\\2 ")],
                        ),
                        text(0x3006_0084, b"IS", b"1 "),
                    ],
                ],
            ),
            sq(
                0x3006_0080,
                vec![vec![
                    text(0x3006_0082, b"IS", b"1 "),
                    text(0x3006_0084, b"IS", b"1 "),
                ]],
            ),
        ])
    }

    fn item(element: usize, tag: u32, index: usize) -> NodePath {
        NodePath::top(Part::Body, element, tag)
            .item_at(index)
            .unwrap()
    }

    #[test]
    fn a_structure_and_a_contour_map_to_their_items() {
        let file = structure_set();
        let links = StructureLinks::of(&file);
        assert_eq!(links.name("1"), Some("PTV"));
        let ptv = Selected::Structure {
            roi_number: "1".to_owned(),
        };
        assert_eq!(links.row_of(&ptv), Some(item(1, 0x3006_0020, 0)));
        // Contour 2 of PTV: ROI Contour item 2 › Contour Sequence item 2.
        let second = item(2, ROI_CONTOUR, 1)
            .element_at(1, CONTOUR_SEQUENCE)
            .unwrap()
            .item_at(1)
            .unwrap();
        assert_eq!(links.row_of(&contour("1", 1)), Some(second.clone()));
        // A structure with no contours has no contour rows.
        assert_eq!(links.row_of(&contour("2", 0)), None);
        assert_eq!(links.row_of(&contour("9", 0)), None);
        assert_eq!(links.row_of(&Selected::Dose), None);

        // And back: the contour's item, or a row deep inside it.
        assert_eq!(links.selected_by(&second), Some(contour("1", 1)));
        let deep = second.element_at(1, 0x3006_0050).unwrap();
        assert_eq!(links.selected_by(&deep), Some(contour("1", 1)));
        // Any other row of the structure's items: the structure.
        assert_eq!(
            links.selected_by(&item(1, 0x3006_0020, 0)),
            Some(ptv.clone())
        );
        let colour = item(2, ROI_CONTOUR, 1)
            .element_at(0, ROI_DISPLAY_COLOR)
            .unwrap();
        assert_eq!(links.selected_by(&colour), Some(ptv.clone()));
        // The Contour Sequence row itself is the structure's.
        let sequence = item(2, ROI_CONTOUR, 1)
            .element_at(1, CONTOUR_SEQUENCE)
            .unwrap();
        assert_eq!(links.selected_by(&sequence), Some(ptv.clone()));
        assert_eq!(
            links.selected_by(&item(3, 0x3006_0080, 0)),
            Some(ptv),
            "its RT ROI Observations item"
        );
        assert_eq!(
            links.selected_by(&item(2, ROI_CONTOUR, 0)),
            Some(Selected::Structure {
                roi_number: "2".to_owned()
            })
        );
        // A row outside every structure: nothing.
        assert_eq!(
            links.selected_by(&NodePath::top(Part::Body, 0, 0x0008_0016)),
            None
        );
        assert_eq!(
            links.selected_by(&NodePath::top(Part::Body, 1, 0x3006_0020)),
            None,
            "the sequence row above the items"
        );
    }

    #[test]
    fn the_panel_lists_the_items_elements_and_names_their_path() {
        let file = structure_set();
        let links = StructureLinks::of(&file);
        let tags = |paths: Vec<NodePath>| -> Vec<u32> {
            paths
                .iter()
                .map(|path| path.levels.last().unwrap().tag)
                .collect()
        };
        let ptv = Selected::Structure {
            roi_number: "1".to_owned(),
        };
        assert_eq!(
            tags(links.listed(&file, &ptv)),
            [
                0x3006_0022,
                0x3006_0026,
                ROI_DISPLAY_COLOR,
                CONTOUR_SEQUENCE,
                0x3006_0084
            ]
        );
        assert_eq!(
            tags(links.listed(&file, &contour("1", 0))),
            [ROI_DISPLAY_COLOR, 0x3006_0042, 0x3006_0050]
        );
        assert!(links.listed(&file, &Selected::Dose).is_empty());
        assert_eq!(
            links.path_text(&ptv),
            "RTSTRUCT \u{203A} Structure Set ROI Sequence [1]"
        );
        assert_eq!(
            links.path_text(&contour("1", 1)),
            "RTSTRUCT \u{203A} ROI Contour Sequence [2] \u{203A} Contour Sequence [2]"
        );
        assert_eq!(links.path_text(&Selected::Dose), "RTDOSE");
    }

    #[test]
    fn the_dose_maps_to_dose_units_and_lists_its_module() {
        let file = file_of(vec![
            text(0x0008_0016, b"UI", b"1.2.840.10008.5.1.4.1.1.481.2\0"),
            text(0x0020_0052, b"UI", b"1.2.3\0"),
            text(DOSE_UNITS, b"CS", b"GY"),
            text(0x3004_0004, b"CS", b"PHYSICAL"),
            text(0x3004_000E, b"DS", b"0.001 "),
        ]);
        assert_eq!(
            dose_row(&file),
            Some(NodePath::top(Part::Body, 2, DOSE_UNITS))
        );
        let listed: Vec<u32> = dose_listed(&file)
            .iter()
            .map(|path| path.levels[0].tag)
            .collect();
        assert_eq!(listed, [DOSE_UNITS, 0x3004_0004, 0x3004_000E]);
        // Without Dose Units: the first element.
        let bare = file_of(vec![text(0x0008_0016, b"UI", b"1.2\0")]);
        assert_eq!(
            dose_row(&bare),
            Some(NodePath::top(Part::Body, 0, 0x0008_0016))
        );
        assert_eq!(dose_row(&file_of(Vec::new())), None);
    }

    #[test]
    fn a_beam_or_control_point_row_selects_it_and_back() {
        use crate::graphics::beam_geometry::plan_beams;
        use crate::graphics::beam_geometry::tests::{plan_file, point};

        let file = plan_file(vec![
            ("A", vec![point(Some("0"), None, Some("0"), None)]),
            (
                "B",
                vec![
                    point(Some("0"), None, Some("0"), None),
                    point(Some("90"), None, None, None),
                ],
            ),
        ]);
        let beams = plan_beams(&file);
        let second = BeamSelection {
            beam: 1,
            control_point: 1,
        };
        let row = beam_row(&beams, second).expect("a row");
        assert_eq!(row, beams[1].points[1].path);
        assert_eq!(beam_selected_by(&beams, &row), Some(second));
        // An element inside the control point's item selects it too.
        let gantry = row.element_at(0, 0x300A_011E).unwrap();
        assert_eq!(beam_selected_by(&beams, &gantry), Some(second));
        // The beam's own item, or an element of it: its first control point.
        let first = BeamSelection {
            beam: 1,
            control_point: 0,
        };
        assert_eq!(beam_selected_by(&beams, &beams[1].path), Some(first));
        let name = beams[1].path.element_at(1, 0x300A_00C2).unwrap();
        assert_eq!(beam_selected_by(&beams, &name), Some(first));
        // A control point the beam does not have: the beam's row.
        let past = BeamSelection {
            beam: 0,
            control_point: 4,
        };
        assert_eq!(beam_row(&beams, past), Some(beams[0].path.clone()));
        // Outside every beam, or no such beam.
        let class = NodePath::top(Part::Body, 0, 0x0008_0016);
        assert_eq!(beam_selected_by(&beams, &class), None);
        assert_eq!(
            beam_row(
                &beams,
                BeamSelection {
                    beam: 2,
                    control_point: 0
                }
            ),
            None
        );
    }

    // SE-77: the Linked tags panel for a beam's control point.
    #[test]
    fn a_control_point_lists_its_items_elements_and_names_its_path() {
        use crate::graphics::beam_geometry::plan_beams;
        use crate::graphics::beam_geometry::tests::{plan_file, point};

        let file = plan_file(vec![(
            "ARC",
            vec![
                point(Some("0"), Some("30"), Some("0"), None),
                point(Some("90"), None, None, None),
            ],
        )]);
        let beams = plan_beams(&file);
        let tags = |paths: Vec<NodePath>| -> Vec<u32> {
            paths
                .iter()
                .map(|path| path.levels.last().unwrap().tag)
                .collect()
        };
        let second = BeamSelection {
            beam: 0,
            control_point: 1,
        };
        let listed = beam_listed(&file, &beams, second);
        assert_eq!(tags(listed.clone()), [0x300A_011E]);
        assert!(
            listed
                .iter()
                .all(|path| path.is_within(&beams[0].points[1].path))
        );
        assert_eq!(
            tags(beam_listed(&file, &beams, BeamSelection::default())),
            [0x300A_011E, 0x300A_0120, 0x300A_0122]
        );
        let none = BeamSelection {
            beam: 3,
            control_point: 0,
        };
        assert!(beam_listed(&file, &beams, none).is_empty());
        assert_eq!(
            beam_selection_text("ARC1", Some(2)),
            "Selected in view: ARC1, control point 3"
        );
        assert_eq!(beam_selection_text("ARC1", None), "Selected in view: ARC1");
        assert_eq!(
            beam_path_text(1, Some(2)),
            "RTPLAN \u{203A} Beam Sequence [2] \u{203A} Control Point Sequence [3]"
        );
        assert_eq!(beam_path_text(0, None), "RTPLAN \u{203A} Beam Sequence [1]");
    }
}
