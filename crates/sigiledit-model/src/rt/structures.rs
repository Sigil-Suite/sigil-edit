// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Structure Set's structures (requirement 5.1), as the structure set
//! view lists them.
//!
//! A structure is one ROI Number across three sequences: its Structure Set
//! ROI item (3006,0020), which names it; its ROI Contour item (3006,0039),
//! which holds its colour and contours; and its RT ROI Observations item
//! (3006,0080), which holds its type. The last two refer to it by Referenced
//! ROI Number (3006,0084).
//!
//! - *Contours* is the number of items in its Contour Sequence (3006,0040).
//! - *Slices* is the number of distinct image instances its contours
//!   reference in their Contour Image Sequences (3006,0016). A contour that
//!   references none counts its plane instead: the z of its first Contour
//!   Data (3006,0050) point, to 0.01 mm.
//!
//! Only the file given is read, so a file with pending edits shows them.
//!
//! [`edit_targets`] finds the elements a rename or recolour of one
//! structure changes (requirement 5.5): its ROI Name, the ROI Observation
//! Label that repeats that name, and its ROI Display Color. Nothing else
//! holds a structure's name or colour: RTPLAN, RTDOSE and the other
//! sequences refer to a structure by its ROI Number.

use std::collections::HashSet;

use sigiledit_dicom::{DataSet, DicomFile, ElementPath, Item};

use super::{plain, same_number, sequence_items, text_value, top_items, values};
use crate::tags::NodePath;
use crate::text;

/// (3006,0010) Referenced Frame of Reference Sequence.
const REFERENCED_FRAME_OF_REFERENCE: u32 = 0x3006_0010;
/// (3006,0012) RT Referenced Study Sequence.
const RT_REFERENCED_STUDY: u32 = 0x3006_0012;
/// (3006,0014) RT Referenced Series Sequence.
const RT_REFERENCED_SERIES: u32 = 0x3006_0014;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;
/// (3006,0020) Structure Set ROI Sequence.
const STRUCTURE_SET_ROI: u32 = 0x3006_0020;
/// (3006,0022) ROI Number.
const ROI_NUMBER: u32 = 0x3006_0022;
/// (3006,0026) ROI Name.
pub const ROI_NAME: u32 = 0x3006_0026;
/// (3006,0039) ROI Contour Sequence.
pub(crate) const ROI_CONTOUR: u32 = 0x3006_0039;
/// (3006,002A) ROI Display Color.
pub const ROI_DISPLAY_COLOR: u32 = 0x3006_002A;
/// (3006,0040) Contour Sequence.
const CONTOUR_SEQUENCE: u32 = 0x3006_0040;
/// (3006,0016) Contour Image Sequence.
const CONTOUR_IMAGE: u32 = 0x3006_0016;
/// (0008,1155) Referenced SOP Instance UID.
const REFERENCED_SOP_INSTANCE_UID: u32 = 0x0008_1155;
/// (3006,0050) Contour Data.
pub(crate) const CONTOUR_DATA: u32 = 0x3006_0050;
/// (3006,0085) ROI Observation Label.
pub const ROI_OBSERVATION_LABEL: u32 = 0x3006_0085;
/// (3006,0080) RT ROI Observations Sequence.
const RT_ROI_OBSERVATIONS: u32 = 0x3006_0080;
/// (3006,0084) Referenced ROI Number.
const REFERENCED_ROI_NUMBER: u32 = 0x3006_0084;
/// (3006,00A4) RT ROI Interpreted Type.
const RT_ROI_INTERPRETED_TYPE: u32 = 0x3006_00A4;

/// One structure: one ROI Number across the three ROI sequences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Structure {
    /// Its ROI Number (3006,0022), without padding; empty when absent.
    pub roi_number: String,
    /// Its ROI Name (3006,0026); `None` when absent or empty.
    pub name: Option<String>,
    /// The RT ROI Interpreted Type (3006,00A4) of its RT ROI Observations
    /// item; `None` when absent or empty.
    pub interpreted_type: Option<String>,
    /// The ROI Display Color (3006,002A) of its ROI Contour item; `None`
    /// when absent or not exactly three whole numbers from 0 to 255.
    pub color: Option<[u8; 3]>,
    /// The items of its Contour Sequence (3006,0040); 0 with no ROI Contour
    /// item.
    pub contours: usize,
    /// The slices its contours cover: see the module documentation.
    pub slices: usize,
    /// Where it is in the tag tree: its Structure Set ROI item first, then
    /// its ROI Contour item and its RT ROI Observations item where it has
    /// them.
    pub paths: Vec<NodePath>,
}

/// An RT Structure Set's structures and the image series it is drawn on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureSet {
    /// One per Structure Set ROI item, in its order.
    pub structures: Vec<Structure>,
    /// The first Series Instance UID (0020,000E) under Referenced Frame of
    /// Reference › RT Referenced Study › RT Referenced Series; `None` when
    /// there is none.
    pub referenced_series: Option<String>,
}

/// The structures of `file`, in the order of its Structure Set ROI Sequence.
///
/// Each is matched to the ROI Contour and RT ROI Observations items whose
/// Referenced ROI Number equals its ROI Number, compared as whole numbers,
/// or as text where either is not one. Where several items carry one
/// number, the first is taken; items that match no structure are left out.
/// Each sequence is the first top-level element with its tag.
pub fn structures(file: &DicomFile) -> StructureSet {
    let charset = text::charset_of(file);
    let rois = top_items(file, STRUCTURE_SET_ROI);
    let contours = top_items(file, ROI_CONTOUR);
    let observations = top_items(file, RT_ROI_OBSERVATIONS);
    let structures = rois
        .iter()
        .map(|(path, item)| {
            let roi_number = plain(&item.data_set, ROI_NUMBER).unwrap_or_default();
            let contour = matching(&contours, &roi_number);
            let observation = matching(&observations, &roi_number);
            let mut paths = vec![path.clone()];
            paths.extend(contour.map(|(path, _)| path.clone()));
            paths.extend(observation.map(|(path, _)| path.clone()));
            let contour_items = contour.map(|(_, item)| contour_items(&item.data_set));
            Structure {
                name: text_value(&item.data_set, ROI_NAME, &charset),
                interpreted_type: observation.and_then(|(_, item)| {
                    text_value(&item.data_set, RT_ROI_INTERPRETED_TYPE, &charset)
                }),
                color: contour.and_then(|(_, item)| color(&item.data_set)),
                contours: contour_items.map_or(0, <[Item]>::len),
                slices: contour_items.map_or(0, slices),
                paths,
                roi_number,
            }
        })
        .collect();
    StructureSet {
        structures,
        referenced_series: referenced_series(file),
    }
}

/// The elements a rename or recolour of one structure changes, found by
/// [`edit_targets`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditTargets {
    /// The structure, as [`structures`] lists it.
    pub structure: Structure,
    /// Its ROI Name (3006,0026), in its Structure Set ROI item; `None` when
    /// the item has no ROI Name element.
    pub name: Option<ElementPath>,
    /// The ROI Observation Label (3006,0085) of its RT ROI Observations
    /// item, only where that label is exactly its name, each without its
    /// padding: a rename sets it too.
    pub label: Option<ElementPath>,
    /// Its ROI Display Color (3006,002A), in its ROI Contour item; `None`
    /// when it has no ROI Contour item.
    pub color: Option<ElementPath>,
    /// Whether its ROI Contour item holds a ROI Display Color element.
    pub color_held: bool,
}

/// The elements a rename or recolour of the structure `roi_number` of
/// `file` changes: see [`EditTargets`]. The structure is the first
/// Structure Set ROI item with that ROI Number, compared as [`structures`]
/// compares it, and its other items are matched as there. `None` when no
/// item has that number. Nothing outside the structure's own items is ever
/// given.
pub fn edit_targets(file: &DicomFile, roi_number: &str) -> Option<EditTargets> {
    let charset = text::charset_of(file);
    let set = structures(file);
    let rois = top_items(file, STRUCTURE_SET_ROI);
    let index = rois.iter().position(|(_, item)| {
        plain(&item.data_set, ROI_NUMBER).is_some_and(|number| same_number(&number, roi_number))
    })?;
    let structure = set.structures.get(index)?.clone();
    let (roi_path, roi_item) = &rois[index];
    let at = |path: &NodePath, tag: u32| {
        path.item_steps(file)
            .map(|steps| ElementPath::nested(steps, tag))
    };
    let name = roi_item
        .data_set
        .get(ROI_NAME)
        .and_then(|_| at(roi_path, ROI_NAME));
    let observations = top_items(file, RT_ROI_OBSERVATIONS);
    let label = structure.name.as_deref().and_then(|old| {
        let (path, item) = matching(&observations, &structure.roi_number)?;
        let label = text_value(&item.data_set, ROI_OBSERVATION_LABEL, &charset)?;
        (label == old).then(|| at(path, ROI_OBSERVATION_LABEL))?
    });
    let contours = top_items(file, ROI_CONTOUR);
    let contour = matching(&contours, &structure.roi_number);
    let color = contour.and_then(|(path, _)| at(path, ROI_DISPLAY_COLOR));
    let color_held =
        contour.is_some_and(|(_, item)| item.data_set.get(ROI_DISPLAY_COLOR).is_some());
    Some(EditTargets {
        structure,
        name,
        label,
        color,
        color_held,
    })
}

/// The first of `items` whose Referenced ROI Number is `roi_number`.
pub(crate) fn matching<'a, 'f>(
    items: &'a [(NodePath, &'f Item)],
    roi_number: &str,
) -> Option<&'a (NodePath, &'f Item)> {
    items.iter().find(|(_, item)| {
        plain(&item.data_set, REFERENCED_ROI_NUMBER)
            .is_some_and(|number| same_number(&number, roi_number))
    })
}

/// The ROI Display Color of a ROI Contour item: exactly three whole numbers
/// from 0 to 255, or `None`.
fn color(data_set: &DataSet) -> Option<[u8; 3]> {
    let values = values(data_set, ROI_DISPLAY_COLOR)?;
    let [r, g, b] = values.as_slice() else {
        return None;
    };
    Some([r.parse().ok()?, g.parse().ok()?, b.parse().ok()?])
}

/// The items of a ROI Contour item's Contour Sequence; none without one.
pub(crate) fn contour_items(data_set: &DataSet) -> &[Item] {
    data_set.get(CONTOUR_SEQUENCE).map_or(&[], sequence_items)
}

/// What one contour covers: an image instance, or a plane.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SliceKey {
    /// A Referenced SOP Instance UID.
    Image(String),
    /// A z position, in hundredths of a millimetre.
    Plane(i64),
}

/// The number of distinct slices `contours` cover.
fn slices(contours: &[Item]) -> usize {
    contours
        .iter()
        .flat_map(|contour| slice_keys(&contour.data_set))
        .collect::<HashSet<_>>()
        .len()
}

/// What one contour covers: each image instance its Contour Image Sequence
/// references; with none, the plane of its first Contour Data point; with
/// neither, nothing.
fn slice_keys(contour: &DataSet) -> Vec<SliceKey> {
    let images: Vec<SliceKey> = contour
        .get(CONTOUR_IMAGE)
        .map_or(&[][..], sequence_items)
        .iter()
        .filter_map(|image| plain(&image.data_set, REFERENCED_SOP_INSTANCE_UID))
        .filter(|uid| !uid.is_empty())
        .map(SliceKey::Image)
        .collect();
    if !images.is_empty() {
        return images;
    }
    plane(contour).map(SliceKey::Plane).into_iter().collect()
}

/// The z of the first Contour Data point, in hundredths of a millimetre.
fn plane(contour: &DataSet) -> Option<i64> {
    let values = values(contour, CONTOUR_DATA)?;
    let z: f64 = values.get(2)?.parse().ok()?;
    z.is_finite().then(|| (z * 100.0).round() as i64)
}

/// The first Series Instance UID under Referenced Frame of Reference › RT
/// Referenced Study › RT Referenced Series.
fn referenced_series(file: &DicomFile) -> Option<String> {
    fn items(data_set: &DataSet, tag: u32) -> &[Item] {
        data_set.get(tag).map_or(&[], sequence_items)
    }
    items(&file.body, REFERENCED_FRAME_OF_REFERENCE)
        .iter()
        .flat_map(|frame| items(&frame.data_set, RT_REFERENCED_STUDY))
        .flat_map(|study| items(&study.data_set, RT_REFERENCED_SERIES))
        .filter_map(|series| plain(&series.data_set, SERIES_INSTANCE_UID))
        .find(|uid| !uid.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::Element;

    fn roi(number: &[u8], name: &[u8]) -> Vec<Element> {
        vec![text(ROI_NUMBER, b"IS", number), text(ROI_NAME, b"LO", name)]
    }

    fn image(uid: &[u8]) -> Vec<Element> {
        vec![
            text(0x0008_1150, b"UI", b"1.2.840.10008.5.1.4.1.1.2\0"),
            text(REFERENCED_SOP_INSTANCE_UID, b"UI", uid),
        ]
    }

    /// A contour on the images `uids`, its first point at `z`.
    fn contour(uids: &[&[u8]], z: &str) -> Vec<Element> {
        let mut elements = Vec::new();
        if !uids.is_empty() {
            elements.push(sq(
                CONTOUR_IMAGE,
                uids.iter().map(|uid| image(uid)).collect(),
            ));
        }
        let data = format!("1\\2\\{z}\\3\\4\\{z} ");
        elements.push(text(CONTOUR_DATA, b"DS", data.as_bytes()));
        elements
    }

    fn roi_contour(number: &[u8], color: &[u8], contours: Vec<Vec<Element>>) -> Vec<Element> {
        vec![
            text(ROI_DISPLAY_COLOR, b"IS", color),
            sq(CONTOUR_SEQUENCE, contours),
            text(REFERENCED_ROI_NUMBER, b"IS", number),
        ]
    }

    fn observation(number: &[u8], kind: &[u8]) -> Vec<Element> {
        vec![
            text(0x3006_0082, b"IS", number),
            text(REFERENCED_ROI_NUMBER, b"IS", number),
            text(RT_ROI_INTERPRETED_TYPE, b"CS", kind),
        ]
    }

    fn structure_set(
        rois: Vec<Vec<Element>>,
        contours: Vec<Vec<Element>>,
        observations: Vec<Vec<Element>>,
    ) -> DicomFile {
        file_of(vec![
            text(0x0008_0005, b"CS", b"ISO_IR 100"),
            sq(STRUCTURE_SET_ROI, rois),
            sq(ROI_CONTOUR, contours),
            sq(RT_ROI_OBSERVATIONS, observations),
        ])
    }

    #[test]
    fn structures_match_by_number_in_any_order() {
        let file = structure_set(
            vec![
                roi(b"1 ", b"PTV "),
                roi(b"2 ", b"BLADDER "),
                roi(b"3 ", b"CTV "),
            ],
            vec![
                roi_contour(b" 3", b"0\\0\\255 ", vec![contour(&[b"1.1\0"], "0")]),
                // Matches no structure.
                roi_contour(b"9 ", b"1\\1\\1 ", vec![]),
                roi_contour(b"01", b"255\\0\\0 ", vec![contour(&[b"1.1\0"], "0")]),
            ],
            vec![observation(b"2 ", b"ORGAN "), observation(b"1 ", b"PTV ")],
        );
        let set = structures(&file);
        let names: Vec<_> = set.structures.iter().map(|s| s.name.as_deref()).collect();
        assert_eq!(names, [Some("PTV"), Some("BLADDER"), Some("CTV")]);
        let [ptv, bladder, ctv] = set.structures.as_slice() else {
            panic!("three structures");
        };
        assert_eq!(ptv.roi_number, "1");
        // "01" is 1, " 3" is 3.
        assert_eq!(ptv.color, Some([255, 0, 0]));
        assert_eq!(ctv.color, Some([0, 0, 255]));
        assert_eq!(ptv.interpreted_type.as_deref(), Some("PTV"));
        assert_eq!(bladder.interpreted_type.as_deref(), Some("ORGAN"));
        assert_eq!(ctv.interpreted_type, None);
        // The bladder has no ROI Contour item.
        assert_eq!(
            (bladder.contours, bladder.slices, bladder.color),
            (0, 0, None)
        );

        // Each path resolves to its item.
        let at = |path: &NodePath, tag: u32| {
            assert_eq!(path.element(&file).unwrap().tag, tag);
            path.item(&file).unwrap()
        };
        assert_eq!(ptv.paths.len(), 3);
        assert_eq!(
            text::string(
                &at(&ptv.paths[0], STRUCTURE_SET_ROI).data_set,
                ROI_NAME,
                &Default::default()
            )
            .as_deref(),
            Some("PTV")
        );
        assert_eq!(ptv.paths[1].levels[0].item, Some(2));
        at(&ptv.paths[1], ROI_CONTOUR);
        assert_eq!(ptv.paths[2].levels[0].item, Some(1));
        at(&ptv.paths[2], RT_ROI_OBSERVATIONS);
        assert_eq!(bladder.paths.len(), 2);
        at(&bladder.paths[1], RT_ROI_OBSERVATIONS);
        assert_eq!(ctv.paths.len(), 2);
        at(&ctv.paths[1], ROI_CONTOUR);
    }

    #[test]
    fn with_a_repeated_number_the_first_item_wins() {
        let file = structure_set(
            vec![roi(b"1 ", b"A ")],
            vec![
                roi_contour(b"1 ", b"1\\2\\3 ", vec![]),
                roi_contour(b"1 ", b"4\\5\\6 ", vec![]),
            ],
            vec![observation(b"1 ", b"PTV "), observation(b"1 ", b"ORGAN ")],
        );
        let structure = &structures(&file).structures[0];
        assert_eq!(structure.color, Some([1, 2, 3]));
        assert_eq!(structure.interpreted_type.as_deref(), Some("PTV"));
        assert_eq!(structure.paths[1].levels[0].item, Some(0));
    }

    #[test]
    fn numbers_compare_as_whole_numbers_or_as_text() {
        assert!(same_number(" 3", "3"));
        assert!(same_number("03", "3 "));
        assert!(!same_number("3", "4"));
        assert!(same_number("A", "A"));
        assert!(!same_number("A", "B"));
        assert!(!same_number("", ""));
        assert!(!same_number("3", ""));
    }

    fn counts(contours: Vec<Vec<Element>>) -> (usize, usize) {
        let file = structure_set(
            vec![roi(b"1 ", b"A ")],
            vec![roi_contour(b"1 ", b"1\\2\\3 ", contours)],
            vec![],
        );
        let structure = &structures(&file).structures[0];
        (structure.contours, structure.slices)
    }

    #[test]
    fn contours_and_slices_are_counted() {
        // Two contours on one image.
        assert_eq!(
            counts(vec![contour(&[b"1.1\0"], "0"), contour(&[b"1.1\0"], "0")]),
            (2, 1)
        );
        // Three on two images.
        assert_eq!(
            counts(vec![
                contour(&[b"1.1\0"], "0"),
                contour(&[b"1.2\0"], "2"),
                contour(&[b"1.2\0"], "2"),
            ]),
            (3, 2)
        );
        // No image reference: by distinct plane, to 0.01 mm.
        assert_eq!(
            counts(vec![
                contour(&[], "-2.5"),
                contour(&[], "-2.500001"),
                contour(&[], "0"),
            ]),
            (3, 2)
        );
        // Mixed: each kind of key counts.
        assert_eq!(
            counts(vec![contour(&[b"1.1\0"], "0"), contour(&[], "0")]),
            (2, 2)
        );
        // A contour with neither an image nor a point adds nothing.
        assert_eq!(
            counts(vec![vec![text(0x3006_0042, b"CS", b"POINT ")]]),
            (1, 0)
        );
        // An empty Contour Sequence.
        assert_eq!(counts(vec![]), (0, 0));
    }

    #[test]
    fn a_roi_contour_item_without_a_contour_sequence_has_none() {
        let file = structure_set(
            vec![roi(b"1 ", b"A ")],
            vec![vec![
                text(ROI_DISPLAY_COLOR, b"IS", b"1\\2\\3 "),
                text(REFERENCED_ROI_NUMBER, b"IS", b"1 "),
            ]],
            vec![],
        );
        let structure = &structures(&file).structures[0];
        assert_eq!((structure.contours, structure.slices), (0, 0));
        assert_eq!(structure.color, Some([1, 2, 3]));
    }

    fn color_of(value: Option<&[u8]>) -> Option<[u8; 3]> {
        let mut item = vec![text(REFERENCED_ROI_NUMBER, b"IS", b"1 ")];
        if let Some(value) = value {
            item.push(text(ROI_DISPLAY_COLOR, b"IS", value));
        }
        let file = structure_set(vec![roi(b"1 ", b"A ")], vec![item], vec![]);
        structures(&file).structures[0].color
    }

    #[test]
    fn a_colour_is_three_numbers_from_0_to_255() {
        assert_eq!(color_of(Some(b"255\\128\\0 ")), Some([255, 128, 0]));
        assert_eq!(color_of(None), None);
        assert_eq!(color_of(Some(b"255\0")), None);
        assert_eq!(color_of(Some(b"1\\2\\3\\4 ")), None);
        assert_eq!(color_of(Some(b"1\\2\\256 ")), None);
        assert_eq!(color_of(Some(b"1\\-2\\3 ")), None);
        assert_eq!(color_of(Some(b"")), None);
    }

    #[test]
    fn names_decode_and_an_empty_name_is_none() {
        let file = structure_set(
            vec![
                roi(b"1 ", b"M\xfcller "),
                roi(b"2 ", b""),
                vec![text(ROI_NUMBER, b"IS", b"3 ")],
            ],
            vec![],
            vec![observation(b"1 ", b"")],
        );
        let set = structures(&file);
        assert_eq!(set.structures[0].name.as_deref(), Some("Müller"));
        assert_eq!(set.structures[0].interpreted_type, None);
        assert_eq!(set.structures[1].name, None);
        assert_eq!(set.structures[2].name, None);
    }

    fn labelled(number: &[u8], label: &[u8]) -> Vec<Element> {
        let mut item = observation(number, b"ORGAN ");
        item.push(text(ROI_OBSERVATION_LABEL, b"SH", label));
        item
    }

    fn item_path(sequence: u32, item: usize, tag: u32) -> ElementPath {
        ElementPath::nested(vec![sigiledit_dicom::PathStep { sequence, item }], tag)
    }

    // @req-5.5 @unit: a rename sets the ROI Name and, where it is exactly
    // the old name, the ROI Observation Label; a recolour sets the ROI
    // Display Color of the ROI Contour item.
    #[test]
    fn the_targets_are_the_name_the_matching_label_and_the_colour() {
        let file = structure_set(
            vec![roi(b"1 ", b"PTV "), roi(b"2 ", b"BLADDER ")],
            vec![
                roi_contour(b"2 ", b"0\\0\\255 ", vec![]),
                roi_contour(b"1 ", b"255\\0\\0 ", vec![]),
            ],
            // The label is padded with NUL; it is still the name.
            vec![labelled(b"2 ", b"Bladder "), labelled(b"1 ", b"PTV\0")],
        );
        let ptv = edit_targets(&file, "1").unwrap();
        assert_eq!(ptv.structure.name.as_deref(), Some("PTV"));
        assert_eq!(ptv.name, Some(item_path(STRUCTURE_SET_ROI, 0, ROI_NAME)));
        assert_eq!(
            ptv.label,
            Some(item_path(RT_ROI_OBSERVATIONS, 1, ROI_OBSERVATION_LABEL))
        );
        assert_eq!(
            ptv.color,
            Some(item_path(ROI_CONTOUR, 1, ROI_DISPLAY_COLOR))
        );
        assert!(ptv.color_held);
        // A label that differs, here only by case, is left alone.
        let bladder = edit_targets(&file, " 02").unwrap();
        assert_eq!(
            bladder.name,
            Some(item_path(STRUCTURE_SET_ROI, 1, ROI_NAME))
        );
        assert_eq!(bladder.label, None);
        assert_eq!(
            bladder.color,
            Some(item_path(ROI_CONTOUR, 0, ROI_DISPLAY_COLOR))
        );
        // No such ROI Number.
        assert_eq!(edit_targets(&file, "3"), None);
        assert_eq!(edit_targets(&file, ""), None);
    }

    #[test]
    fn a_structure_without_its_other_items_has_only_its_name() {
        let file = structure_set(
            vec![
                roi(b"1 ", b"PTV "),
                vec![text(ROI_NUMBER, b"IS", b"2 ")],
                roi(b"3 ", b"CTV "),
            ],
            vec![vec![text(REFERENCED_ROI_NUMBER, b"IS", b"3 ")]],
            vec![observation(b"1 ", b"PTV ")],
        );
        // No ROI Contour item, and an observation item without a label.
        let ptv = edit_targets(&file, "1").unwrap();
        assert!(ptv.name.is_some());
        assert_eq!((ptv.label, ptv.color, ptv.color_held), (None, None, false));
        // No ROI Name element: nothing to set it in.
        let unnamed = edit_targets(&file, "2").unwrap();
        assert_eq!(unnamed.name, None);
        // A ROI Contour item without a colour.
        let ctv = edit_targets(&file, "3").unwrap();
        assert_eq!(
            ctv.color,
            Some(item_path(ROI_CONTOUR, 0, ROI_DISPLAY_COLOR))
        );
        assert!(!ctv.color_held);
        // An empty name has no label to follow it.
        let file = structure_set(vec![roi(b"1 ", b"")], vec![], vec![labelled(b"1 ", b"")]);
        assert_eq!(edit_targets(&file, "1").unwrap().label, None);
    }

    // @req-5.5 @unit: two structures that share a name each give only their
    // own label.
    #[test]
    fn structures_that_share_a_name_give_only_their_own_label() {
        let file = structure_set(
            vec![roi(b"1 ", b"RING "), roi(b"2 ", b"RING ")],
            vec![],
            vec![labelled(b"1 ", b"RING "), labelled(b"2 ", b"RING ")],
        );
        let first = edit_targets(&file, "1").unwrap();
        let second = edit_targets(&file, "2").unwrap();
        assert_eq!(
            first.label,
            Some(item_path(RT_ROI_OBSERVATIONS, 0, ROI_OBSERVATION_LABEL))
        );
        assert_eq!(
            second.label,
            Some(item_path(RT_ROI_OBSERVATIONS, 1, ROI_OBSERVATION_LABEL))
        );
        assert_eq!(second.name, Some(item_path(STRUCTURE_SET_ROI, 1, ROI_NAME)));
    }

    #[test]
    fn the_referenced_series_is_found() {
        let series = |uid: &[u8]| vec![text(SERIES_INSTANCE_UID, b"UI", uid)];
        let study = |series: Vec<Vec<Element>>| vec![sq(RT_REFERENCED_SERIES, series)];
        let frame = |studies: Vec<Vec<Element>>| {
            vec![
                text(0x0020_0052, b"UI", b"1.9\0"),
                sq(RT_REFERENCED_STUDY, studies),
            ]
        };
        let file = file_of(vec![sq(
            REFERENCED_FRAME_OF_REFERENCE,
            vec![
                frame(vec![]),
                frame(vec![study(vec![series(b"1.2.3\0"), series(b"1.2.4\0")])]),
            ],
        )]);
        assert_eq!(
            structures(&file).referenced_series.as_deref(),
            Some("1.2.3")
        );
        assert_eq!(structures(&file_of(vec![])).referenced_series, None);
        // No ROI sequences: no structures.
        assert!(structures(&file).structures.is_empty());
    }
}
