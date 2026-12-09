// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A session for the tag tree (requirements 3.1, 3.2, 3.4 and 3.5).
//!
//! [`tag_tree_session`] is the [`session`](crate::session) of
//! [`SessionSpec::SMALL`] with three changes:
//!
//! - `ct/ct-001.dcm` holds an [`ACME_CREATOR`] private block in group 0029:
//!   (0029,0010) the reservation, (0029,1001) LO, (0029,1002) DS,
//!   (0029,1003) a text value written as UN, and (0029,1010) a private SQ
//!   with an explicit SQ header whose one item holds a standard element and
//!   its own [`ACME_CREATOR`] block.
//! - `ct/ct-001.dcm` also holds (0028,2000) ICC Profile, OB, of
//!   [`ICC_PROFILE_LEN`] bytes: a binary value too large to show inline.
//! - [`LARGE_RTSTRUCT`] is one more file: an RT Structure Set of its own
//!   series with [`LARGE_RTSTRUCT_ROIS`] ROIs of
//!   [`LARGE_RTSTRUCT_CONTOURS`] contours each, over 5,000 elements counted
//!   at every depth.
//!
//! [`acme_dictionary_csv`] is a private dictionary for the block, in the
//! CSV form SigilEdit loads.

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Element, Object, Value, encode};
use crate::objects::{ObjectKind, seq, sop_reference, t};
use crate::rng::Rng;
use crate::session::{SessionSpec, session_objects};

/// The Private Creator of the tag-tree session's private block.
pub const ACME_CREATOR: &str = "ACME RT 1.0";

/// The file that holds the private block and the ICC profile.
pub const ACME_FILE: &str = "ct/ct-001.dcm";

/// The large RT Structure Set's name in the session.
pub const LARGE_RTSTRUCT: &str = "rt/rtstruct-large.dcm";

/// The ROIs of [`LARGE_RTSTRUCT`].
pub const LARGE_RTSTRUCT_ROIS: usize = 25;

/// The contours of each ROI of [`LARGE_RTSTRUCT`].
pub const LARGE_RTSTRUCT_CONTOURS: usize = 34;

/// The length of the ICC profile in [`ACME_FILE`], in bytes.
pub const ICC_PROFILE_LEN: usize = 200;

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;
/// (0020,0011) Series Number.
const SERIES_NUMBER: u32 = 0x0020_0011;
/// (3006,0002) Structure Set Label.
const STRUCTURE_SET_LABEL: u32 = 0x3006_0002;
/// The ROI sequences the large structure set replaces: Structure Set ROI,
/// ROI Contour and RT ROI Observations.
const ROI_SEQUENCES: [u32; 3] = [0x3006_0020, 0x3006_0039, 0x3006_0080];

/// The tag-tree session from `seed`: see the module documentation. The
/// other files are byte for byte those of [`session`](crate::session) with
/// [`SessionSpec::SMALL`].
pub fn tag_tree_session(seed: u64) -> Vec<CorpusFile> {
    let mut files = Vec::new();
    let mut large = None;
    for (name, mut object) in session_objects(seed, &SessionSpec::SMALL) {
        if name == ACME_FILE {
            add_acme_block(&mut object);
        }
        if name.starts_with("rt/rtstruct-") && large.is_none() {
            large = Some(large_rtstruct(seed, &object));
        }
        files.push(CorpusFile {
            name,
            bytes: encode(&object, &EXPLICIT_LE),
        });
    }
    if let Some(object) = large {
        files.push(CorpusFile {
            name: LARGE_RTSTRUCT.to_owned(),
            bytes: encode(&object, &EXPLICIT_LE),
        });
    }
    files
}

/// Adds the [`ACME_CREATOR`] block and the ICC profile to `object`.
fn add_acme_block(object: &mut Object) {
    let inner = vec![
        t(0x0008_0100, "SH", "ACME01"),
        t(0x0029_0010, "LO", ACME_CREATOR),
        t(0x0029_1001, "LO", "INNER"),
    ];
    object.elements.extend([
        Element {
            tag: 0x0028_2000,
            vr: "OB",
            value: Value::Bytes((0..ICC_PROFILE_LEN).map(|i| i as u8).collect()),
        },
        t(0x0029_0010, "LO", ACME_CREATOR),
        t(0x0029_1001, "LO", "PELVIS"),
        t(0x0029_1002, "DS", "1.5"),
        Element {
            tag: 0x0029_1003,
            vr: "UN",
            value: Value::Bytes(b"LEFT".to_vec()),
        },
        seq(0x0029_1010, vec![inner]),
    ]);
    object.sort_by_tag();
}

/// An RT Structure Set built from `rtstruct`, the session's first, in a
/// series of its own, with [`LARGE_RTSTRUCT_ROIS`] ROIs of
/// [`LARGE_RTSTRUCT_CONTOURS`] contours each on the same CT slices.
fn large_rtstruct(seed: u64, rtstruct: &Object) -> Object {
    let mut rng = Rng::new(seed ^ 0x7A67_7472_6565);
    let (series, sop) = (rng.uid(), rng.uid());
    let ct_class = ObjectKind::Ct.sop_class_uid();
    // The CT slices the first structure set's contour images reference.
    let slices: Vec<String> = referenced_slices(rtstruct);
    let frame_of_reference = rtstruct
        .elements
        .iter()
        .find(|e| e.tag == 0x3006_0010)
        .and_then(|e| match &e.value {
            Value::Sequence { items, .. } => items.first(),
            _ => None,
        })
        .and_then(|item| item.elements.iter().find(|e| e.tag == 0x0020_0052))
        .and_then(Element::as_text)
        .unwrap_or_default()
        .to_owned();

    let mut object = rtstruct.clone();
    object
        .elements
        .retain(|e| !ROI_SEQUENCES.contains(&e.tag) && e.tag != STRUCTURE_SET_LABEL);
    for element in &mut object.elements {
        match element.tag {
            SOP_INSTANCE_UID => element.value = Value::Text(sop.clone()),
            SERIES_INSTANCE_UID => element.value = Value::Text(series.clone()),
            SERIES_NUMBER => element.value = Value::Text("199".to_owned()),
            _ => {}
        }
    }
    let rois = 1..=LARGE_RTSTRUCT_ROIS;
    let structure_set_rois = rois
        .clone()
        .map(|roi| {
            vec![
                t(0x3006_0022, "IS", &roi.to_string()),
                t(0x3006_0024, "UI", &frame_of_reference),
                t(0x3006_0026, "LO", &roi_name(roi)),
                t(0x3006_0036, "CS", "MANUAL"),
            ]
        })
        .collect();
    let contours = rois
        .clone()
        .map(|roi| {
            let contours = (0..LARGE_RTSTRUCT_CONTOURS)
                .map(|index| {
                    let slice = slices
                        .get(index % slices.len().max(1))
                        .map(String::as_str)
                        .unwrap_or_default();
                    let z = 2 * (index % slices.len().max(1));
                    vec![
                        seq(0x3006_0016, vec![sop_reference(ct_class, slice)]),
                        t(0x3006_0042, "CS", "CLOSED_PLANAR"),
                        t(0x3006_0046, "IS", "4"),
                        t(
                            0x3006_0050,
                            "DS",
                            &format!("-4\\-4\\{z}\\4\\-4\\{z}\\4\\4\\{z}\\-4\\4\\{z}"),
                        ),
                    ]
                })
                .collect();
            let [r, g, b] = roi_color(roi);
            vec![
                t(0x3006_002A, "IS", &format!("{r}\\{g}\\{b}")),
                seq(0x3006_0040, contours),
                t(0x3006_0084, "IS", &roi.to_string()),
            ]
        })
        .collect();
    let observations = rois
        .map(|roi| {
            vec![
                t(0x3006_0082, "IS", &roi.to_string()),
                t(0x3006_0084, "IS", &roi.to_string()),
                t(0x3006_00A4, "CS", ROI_TYPE),
                t(0x3006_00A6, "PN", ""),
            ]
        })
        .collect();
    object.elements.extend([
        t(STRUCTURE_SET_LABEL, "SH", "LARGE"),
        seq(ROI_SEQUENCES[0], structure_set_rois),
        seq(ROI_SEQUENCES[1], contours),
        seq(ROI_SEQUENCES[2], observations),
    ]);
    object.sort_by_tag();
    object
}

/// The name of ROI `roi` of [`LARGE_RTSTRUCT`]: *ROI_01*, *ROI_02*, …
fn roi_name(roi: usize) -> String {
    format!("ROI_{roi:02}")
}

/// The ROI Display Color of ROI `roi` of [`LARGE_RTSTRUCT`].
fn roi_color(roi: usize) -> [u8; 3] {
    [(roi * 10 % 256) as u8, 255, 0]
}

/// The RT ROI Interpreted Type of every ROI of [`LARGE_RTSTRUCT`].
const ROI_TYPE: &str = "ORGAN";

/// One structure of [`LARGE_RTSTRUCT`], as the structure set view lists it
/// (5.1): the known answers its tests check against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LargeRtstructStructure {
    /// ROI Name (3006,0026).
    pub name: String,
    /// ROI Display Color (3006,002A).
    pub color: [u8; 3],
    /// RT ROI Interpreted Type (3006,00A4).
    pub interpreted_type: &'static str,
    /// The items of its Contour Sequence (3006,0040).
    pub contours: usize,
    /// The distinct CT instances its contours reference.
    pub slices: usize,
}

/// The [`LARGE_RTSTRUCT_ROIS`] structures of [`LARGE_RTSTRUCT`] generated
/// from `seed`, in the order of its Structure Set ROI Sequence. Every
/// structure's contours go round the CT slices that the session's first
/// structure set references, one contour per slice, so each covers as many
/// slices as it has contours, up to the number of those slices.
pub fn large_rtstruct_structures(seed: u64) -> Vec<LargeRtstructStructure> {
    let slices = session_objects(seed, &SessionSpec::SMALL)
        .find(|(name, _)| name.starts_with("rt/rtstruct-"))
        .map(|(_, object)| referenced_slices(&object).len())
        .unwrap_or_default();
    (1..=LARGE_RTSTRUCT_ROIS)
        .map(|roi| LargeRtstructStructure {
            name: roi_name(roi),
            color: roi_color(roi),
            interpreted_type: ROI_TYPE,
            contours: LARGE_RTSTRUCT_CONTOURS,
            slices: LARGE_RTSTRUCT_CONTOURS.min(slices),
        })
        .collect()
}

/// The Referenced SOP Instance UIDs (0008,1155) found at any depth of
/// `object`'s Contour Image Sequences (3006,0016), each once, in order.
fn referenced_slices(object: &Object) -> Vec<String> {
    fn walk(elements: &[Element], in_contour_images: bool, out: &mut Vec<String>) {
        for element in elements {
            if in_contour_images
                && element.tag == 0x0008_1155
                && let Some(uid) = element.as_text()
                && !out.iter().any(|known| known == uid)
            {
                out.push(uid.to_owned());
            }
            if let Value::Sequence { items, .. } = &element.value {
                for item in items {
                    walk(&item.elements, element.tag == 0x3006_0016, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(&object.elements, false, &mut out);
    out
}

/// A private dictionary for the [`ACME_CREATOR`] block, as CSV with the
/// header `creator,tag,vr,vm,name,keyword`. It names (0029,xx01),
/// (0029,xx02), (0029,xx03), whose VR it gives as LO where the file has UN,
/// and the sequence (0029,xx10).
pub fn acme_dictionary_csv() -> String {
    [
        "creator,tag,vr,vm,name,keyword",
        "ACME RT 1.0,\"0029,xx01\",LO,1,Acme Site Name,AcmeSiteName",
        "ACME RT 1.0,\"0029,xx02\",DS,1,Acme Dose Scale,AcmeDoseScale",
        "ACME RT 1.0,\"(0029,xx03)\",LO,1,Acme Laterality,AcmeLaterality",
        "ACME RT 1.0,\"0029,xx10\",SQ,1,Acme Beam Sequence,AcmeBeamSequence",
    ]
    .join("\n")
        + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEFAULT_SEED, session};
    use sigiledit_dicom::{DataSet, LoadMode, Value as DicomValue, parse_bytes};

    fn file<'a>(files: &'a [CorpusFile], name: &str) -> &'a CorpusFile {
        files.iter().find(|f| f.name == name).unwrap()
    }

    fn count(data_set: &DataSet) -> usize {
        data_set
            .elements
            .iter()
            .map(|element| {
                1 + match &element.value {
                    DicomValue::Sequence(sequence) => sequence
                        .items
                        .iter()
                        .map(|item| count(&item.data_set))
                        .sum(),
                    _ => 0,
                }
            })
            .sum()
    }

    #[test]
    fn the_large_rtstruct_has_over_5000_elements_at_every_depth() {
        let files = tag_tree_session(DEFAULT_SEED);
        let parsed = parse_bytes(&file(&files, LARGE_RTSTRUCT).bytes, LoadMode::Full).unwrap();
        let total = count(&parsed.meta) + count(&parsed.body);
        assert!(total >= 5_000, "{total} elements");
        // Its own series and instance.
        let first = parse_bytes(
            &file(&files, "rt/rtstruct-01.dcm").bytes,
            LoadMode::HeaderFirst,
        )
        .unwrap();
        for tag in [SOP_INSTANCE_UID, SERIES_INSTANCE_UID] {
            assert_ne!(parsed.body.get(tag), first.body.get(tag));
        }
    }

    #[test]
    fn the_ct_holds_the_acme_block_and_an_icc_profile() {
        let files = tag_tree_session(DEFAULT_SEED);
        let parsed = parse_bytes(&file(&files, ACME_FILE).bytes, LoadMode::HeaderFirst).unwrap();
        let icc = parsed.body.get(0x0028_2000).unwrap();
        assert_eq!(icc.vr.as_str(), Some("OB"));
        assert!(matches!(&icc.value, DicomValue::Bytes(b) if b.len() == ICC_PROFILE_LEN));
        for tag in [0x0029_1001, 0x0029_1002, 0x0029_1003, 0x0029_1010] {
            let element = parsed.body.get(tag).unwrap();
            assert_eq!(element.private_creator.as_deref(), Some(ACME_CREATOR));
        }
        let DicomValue::Sequence(private_sq) = &parsed.body.get(0x0029_1010).unwrap().value else {
            panic!("the private SQ does not nest");
        };
        let inner = &private_sq.items[0].data_set;
        assert!(inner.get(0x0008_0100).is_some());
        assert_eq!(
            inner.get(0x0029_1001).unwrap().private_creator.as_deref(),
            Some(ACME_CREATOR)
        );
    }

    #[test]
    fn the_other_files_are_the_small_sessions() {
        let files = tag_tree_session(DEFAULT_SEED);
        let small = session(DEFAULT_SEED, &SessionSpec::SMALL);
        assert_eq!(files.len(), small.len() + 1);
        for original in &small {
            let ours = file(&files, &original.name);
            assert_eq!(ours.bytes == original.bytes, original.name != ACME_FILE);
        }
        assert_eq!(files, tag_tree_session(DEFAULT_SEED));
    }

    /// The items of the sequence `tag` of `data_set`.
    fn items(data_set: &DataSet, tag: u32) -> &[sigiledit_dicom::Item] {
        match &data_set.get(tag).unwrap().value {
            DicomValue::Sequence(sequence) => &sequence.items,
            _ => panic!("({tag:08X}) is not a sequence"),
        }
    }

    /// The text of `tag` of `data_set`, without padding.
    fn text(data_set: &DataSet, tag: u32) -> String {
        match &data_set.get(tag).unwrap().value {
            DicomValue::Bytes(bytes) => String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
            _ => panic!("({tag:08X}) is not text"),
        }
    }

    #[test]
    fn the_large_rtstructs_known_answers_match_the_file() {
        let files = tag_tree_session(DEFAULT_SEED);
        let parsed = parse_bytes(&file(&files, LARGE_RTSTRUCT).bytes, LoadMode::Full).unwrap();
        let answers = large_rtstruct_structures(DEFAULT_SEED);
        assert_eq!(answers.len(), LARGE_RTSTRUCT_ROIS);
        let rois = items(&parsed.body, ROI_SEQUENCES[0]);
        let contours = items(&parsed.body, ROI_SEQUENCES[1]);
        let observations = items(&parsed.body, ROI_SEQUENCES[2]);
        assert_eq!(rois.len(), answers.len());
        for (index, answer) in answers.iter().enumerate() {
            // The generator writes the three items of a ROI at one index.
            let number = text(&rois[index].data_set, 0x3006_0022);
            assert_eq!(text(&contours[index].data_set, 0x3006_0084), number);
            assert_eq!(text(&observations[index].data_set, 0x3006_0084), number);
            assert_eq!(text(&rois[index].data_set, 0x3006_0026), answer.name);
            let [r, g, b] = answer.color;
            assert_eq!(
                text(&contours[index].data_set, 0x3006_002A),
                format!("{r}\\{g}\\{b}")
            );
            assert_eq!(
                text(&observations[index].data_set, 0x3006_00A4),
                answer.interpreted_type
            );
            let contour_items = items(&contours[index].data_set, 0x3006_0040);
            assert_eq!(contour_items.len(), answer.contours);
            let uids: std::collections::HashSet<String> = contour_items
                .iter()
                .flat_map(|contour| items(&contour.data_set, 0x3006_0016))
                .map(|image| text(&image.data_set, 0x0008_1155))
                .collect();
            assert!(!uids.contains(""));
            assert_eq!(uids.len(), answer.slices, "{}", answer.name);
        }
        // The slice count differs from the contour count.
        assert!(answers[0].slices > 0 && answers[0].slices < answers[0].contours);
    }

    #[test]
    fn the_dictionary_names_the_block() {
        let csv = acme_dictionary_csv();
        assert!(csv.starts_with("creator,tag,vr,vm,name,keyword\n"));
        assert_eq!(csv.lines().count(), 5);
        assert!(csv.lines().skip(1).all(|l| l.starts_with(ACME_CREATOR)));
    }
}
