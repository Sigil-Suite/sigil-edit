// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The known-good objects of the synthetic patient and study, and the
//! references between them.
//!
//! Every object carries the Type 1 and Type 2 attributes at the top level of
//! its IOD's mandatory modules, and the Type 1 attributes of every sequence
//! it holds. Identifiers are synthetic: a fixed patient, fixed dates, and
//! UIDs under `2.25.` from the seeded generator.

use serde::{Deserialize, Serialize};

use crate::encode::{
    DEFLATED_LE, EXPLICIT_BE, EXPLICIT_LE, Element, Encoding, IMPLICIT_LE, Item, LengthForm,
    Object, RLE_LOSSLESS, Value,
};
use crate::manifest::{Reference, Target, tag_text};
use crate::rng::Rng;

/// The synthetic Patient's Name every object carries.
pub const PATIENT_NAME: &str = "SYNTHETIC^CORPUS";
/// The synthetic Patient ID every object carries.
pub const PATIENT_ID: &str = "SYN-CORPUS-0001";
/// The fixed date of every date attribute but the birth date.
pub const DATE: &str = "20260101";
/// The fixed time of every time attribute.
pub const TIME: &str = "120000";
/// The Specific Character Set of every known-good object.
pub const CHARACTER_SET: &str = "ISO_IR 100";
/// The Private Creator of the corpus's private block.
pub const PRIVATE_CREATOR: &str = "SIGIL CORPUS 1.0";

/// Rows and Columns of every image.
const SIZE: u16 = 16;
const PIXELS: usize = SIZE as usize * SIZE as usize;

/// The kinds of object in the corpus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ObjectKind {
    /// CT Image, three slices.
    #[serde(rename = "CT")]
    Ct,
    /// MR Image, two slices.
    #[serde(rename = "MR")]
    Mr,
    /// Enhanced MR Image, one file of two frames.
    #[serde(rename = "ENHANCED_MR")]
    EnhancedMr,
    /// Positron Emission Tomography Image, two slices.
    #[serde(rename = "PET")]
    Pet,
    /// Nuclear Medicine Image, one file of two frames.
    #[serde(rename = "NM")]
    Nm,
    /// RT Structure Set.
    #[serde(rename = "RTSTRUCT")]
    RtStruct,
    /// RT Plan.
    #[serde(rename = "RTPLAN")]
    RtPlan,
    /// RT Dose, one file of two frames.
    #[serde(rename = "RTDOSE")]
    RtDose,
    /// Spatial Registration.
    #[serde(rename = "REG")]
    Reg,
}

impl ObjectKind {
    /// Every kind, in the corpus's order.
    pub const ALL: [ObjectKind; 9] = [
        ObjectKind::Ct,
        ObjectKind::Mr,
        ObjectKind::EnhancedMr,
        ObjectKind::Pet,
        ObjectKind::Nm,
        ObjectKind::RtStruct,
        ObjectKind::RtPlan,
        ObjectKind::RtDose,
        ObjectKind::Reg,
    ];

    /// The SOP Class UID of the kind's Storage SOP Class.
    pub fn sop_class_uid(self) -> &'static str {
        match self {
            ObjectKind::Ct => "1.2.840.10008.5.1.4.1.1.2",
            ObjectKind::Mr => "1.2.840.10008.5.1.4.1.1.4",
            ObjectKind::EnhancedMr => "1.2.840.10008.5.1.4.1.1.4.1",
            ObjectKind::Pet => "1.2.840.10008.5.1.4.1.1.128",
            ObjectKind::Nm => "1.2.840.10008.5.1.4.1.1.20",
            ObjectKind::RtStruct => "1.2.840.10008.5.1.4.1.1.481.3",
            ObjectKind::RtPlan => "1.2.840.10008.5.1.4.1.1.481.5",
            ObjectKind::RtDose => "1.2.840.10008.5.1.4.1.1.481.2",
            ObjectKind::Reg => "1.2.840.10008.5.1.4.1.1.66.1",
        }
    }

    /// The Modality: the one PS3.4 Table B.5-1 gives for the SOP class, or
    /// for the classes it gives none (MR, PET and NM Image) the one their
    /// IOD's General Series description names.
    pub fn modality(self) -> &'static str {
        let from_table = sigiledit_standard::sop_class(self.sop_class_uid())
            .map(|class| class.modality.as_str())
            .filter(|modality| !modality.is_empty());
        from_table.unwrap_or(match self {
            ObjectKind::Mr => "MR",
            ObjectKind::Pet => "PT",
            ObjectKind::Nm => "NM",
            _ => "OT",
        })
    }

    /// The lower-case name used in file names, such as `enhanced-mr`.
    pub fn file_stem(self) -> &'static str {
        match self {
            ObjectKind::Ct => "ct",
            ObjectKind::Mr => "mr",
            ObjectKind::EnhancedMr => "enhanced-mr",
            ObjectKind::Pet => "pet",
            ObjectKind::Nm => "nm",
            ObjectKind::RtStruct => "rtstruct",
            ObjectKind::RtPlan => "rtplan",
            ObjectKind::RtDose => "rtdose",
            ObjectKind::Reg => "reg",
        }
    }

    /// Whether objects of this kind hold references to other objects.
    pub fn holds_references(self) -> bool {
        matches!(
            self,
            ObjectKind::RtStruct | ObjectKind::RtPlan | ObjectKind::RtDose | ObjectKind::Reg
        )
    }
}

/// One known-good file of the corpus, as a model.
#[derive(Clone, Debug)]
pub(crate) struct Instance {
    /// The kind of object.
    pub kind: ObjectKind,
    /// The file name without folder or extension, such as `ct-1`.
    pub stem: String,
    /// How the file is encoded.
    pub encoding: Encoding,
    /// The body.
    pub model: Object,
    /// The references the body holds, the one a broken reference replaces
    /// first.
    pub references: Vec<Reference>,
}

/// The identifiers the objects share.
pub(crate) struct Study {
    pub(crate) study_uid: String,
    /// CT, RTSTRUCT, RTDOSE and REG.
    pub(crate) for_a: String,
    /// MR and enhanced MR.
    pub(crate) for_b: String,
    /// PET and NM.
    pub(crate) for_c: String,
}

pub(crate) fn t(tag: u32, vr: &'static str, text: &str) -> Element {
    Element::text(tag, vr, text)
}

pub(crate) fn us(tag: u32, values: &[u16]) -> Element {
    Element {
        tag,
        vr: "US",
        value: Value::U16(values.to_vec()),
    }
}

fn ul(tag: u32, values: &[u32]) -> Element {
    Element {
        tag,
        vr: "UL",
        value: Value::U32(values.to_vec()),
    }
}

fn at(tag: u32, tags: &[u32]) -> Element {
    Element {
        tag,
        vr: "AT",
        value: Value::Tags(tags.to_vec()),
    }
}

fn sq(tag: u32, length: LengthForm, items: Vec<Item>) -> Element {
    Element {
        tag,
        vr: "SQ",
        value: Value::Sequence { items, length },
    }
}

/// A defined-length sequence of defined-length items.
pub(crate) fn seq(tag: u32, items: Vec<Vec<Element>>) -> Element {
    sq(
        tag,
        LengthForm::Defined,
        items.into_iter().map(item).collect(),
    )
}

fn item(elements: Vec<Element>) -> Item {
    Item {
        elements,
        length: LengthForm::Defined,
    }
}

fn undefined_item(elements: Vec<Element>) -> Item {
    Item {
        elements,
        length: LengthForm::Undefined,
    }
}

/// The Code Sequence Macro's attributes for a code.
pub(crate) fn code(value: &str, scheme: &str, meaning: &str) -> Vec<Element> {
    vec![
        t(0x0008_0100, "SH", value),
        t(0x0008_0102, "SH", scheme),
        t(0x0008_0104, "LO", meaning),
    ]
}

/// A SOP Instance Reference: Referenced SOP Class and Instance UIDs.
pub(crate) fn sop_reference(class: &str, instance: &str) -> Vec<Element> {
    vec![t(0x0008_1150, "UI", class), t(0x0008_1155, "UI", instance)]
}

fn reference(path: &[u32], target: Target, uid: &str) -> Reference {
    Reference {
        path: path.iter().map(|&tag| tag_text(tag)).collect(),
        target,
        uid: uid.to_owned(),
    }
}

fn pixel_values(rng: &mut Rng, count: usize, max: u16) -> Vec<u16> {
    (0..count)
        .map(|_| rng.below(u64::from(max) + 1) as u16)
        .collect()
}

pub(crate) fn native_pixels(values: Vec<u16>) -> Element {
    Element {
        tag: 0x7FE0_0010,
        vr: "OW",
        value: Value::Words(values),
    }
}

/// (FFFC,FFFC) Data Set Trailing Padding: an element after Pixel Data.
fn trailing_padding() -> Element {
    Element {
        tag: 0xFFFC_FFFC,
        vr: "OB",
        value: Value::Bytes(vec![0; 8]),
    }
}

/// A private block: its reservation and one element in it.
fn private_block(value: &str) -> Vec<Element> {
    vec![
        t(0x0009_0010, "LO", PRIVATE_CREATOR),
        Element {
            tag: 0x0009_1001,
            vr: "LO",
            value: Value::Text(value.to_owned()),
        },
    ]
}

/// The Patient, General Study, General Series (or RT Series), General
/// Equipment and SOP Common attributes every object has.
pub(crate) fn common(
    study: &Study,
    kind: ObjectKind,
    series_uid: &str,
    series_number: u32,
    sop_uid: &str,
) -> Vec<Element> {
    vec![
        t(0x0008_0005, "CS", CHARACTER_SET),
        t(0x0008_0016, "UI", kind.sop_class_uid()),
        t(0x0008_0018, "UI", sop_uid),
        t(0x0008_0020, "DA", DATE),
        t(0x0008_0030, "TM", TIME),
        t(0x0008_0050, "SH", ""),
        t(0x0008_0060, "CS", kind.modality()),
        t(0x0008_0070, "LO", "SYNTHETIC"),
        t(0x0008_0080, "LO", "SYNTHETIC"),
        t(0x0008_0090, "PN", ""),
        t(0x0010_0010, "PN", PATIENT_NAME),
        t(0x0010_0020, "LO", PATIENT_ID),
        t(0x0010_0030, "DA", "19700101"),
        t(0x0010_0040, "CS", "O"),
        t(0x0020_000D, "UI", &study.study_uid),
        t(0x0020_000E, "UI", series_uid),
        t(0x0020_0010, "SH", "SYN1"),
        t(0x0020_0011, "IS", &series_number.to_string()),
    ]
}

pub(crate) fn frame_of_reference(uid: &str) -> Vec<Element> {
    vec![t(0x0020_0052, "UI", uid), t(0x0020_1040, "LO", "")]
}

/// The Image Pixel attributes of a 16 × 16 monochrome image.
fn image_pixel(bits_stored: u16) -> Vec<Element> {
    vec![
        us(0x0028_0002, &[1]),
        t(0x0028_0004, "CS", "MONOCHROME2"),
        us(0x0028_0010, &[SIZE]),
        us(0x0028_0011, &[SIZE]),
        us(0x0028_0100, &[16]),
        us(0x0028_0101, &[bits_stored]),
        us(0x0028_0102, &[bits_stored - 1]),
        us(0x0028_0103, &[0]),
    ]
}

/// The Image Plane attributes of an axial slice at `z`.
pub(crate) fn image_plane(z: u32) -> Vec<Element> {
    vec![
        t(0x0018_0050, "DS", "2"),
        t(0x0020_0032, "DS", &format!("-8\\-8\\{z}")),
        t(0x0020_0037, "DS", "1\\0\\0\\0\\1\\0"),
        t(0x0028_0030, "DS", "1\\1"),
    ]
}

/// The object with `elements`, sorted by tag at every level. Elements after
/// Pixel Data, such as (FFFC,FFFC), sort after it by their tags.
pub(crate) fn finish(elements: Vec<Element>) -> Object {
    let mut object = Object { elements };
    object.sort_by_tag();
    object
}

/// Builds every known-good object, in the corpus's order, from `rng`.
pub(crate) fn build(rng: &mut Rng) -> Vec<Instance> {
    let study = Study {
        study_uid: rng.uid(),
        for_a: rng.uid(),
        for_b: rng.uid(),
        for_c: rng.uid(),
    };
    let mut instances = Vec::new();
    let ct = ct(rng, &study);
    let ct_series = ct[0].model.text(0x0020_000E).unwrap_or_default().to_owned();
    let ct_slices: Vec<String> = ct
        .iter()
        .map(|i| i.model.text(0x0008_0018).unwrap_or_default().to_owned())
        .collect();
    instances.extend(ct);
    instances.extend(mr(rng, &study));
    instances.push(enhanced_mr(rng, &study));
    instances.extend(pet(rng, &study));
    instances.push(nm(rng, &study));
    let rtstruct = rtstruct(rng, &study, &ct_series, &ct_slices);
    let rtstruct_uid = rtstruct
        .model
        .text(0x0008_0018)
        .unwrap_or_default()
        .to_owned();
    instances.push(rtstruct);
    let rtplan = rtplan(rng, &study, &rtstruct_uid);
    let rtplan_uid = rtplan
        .model
        .text(0x0008_0018)
        .unwrap_or_default()
        .to_owned();
    instances.push(rtplan);
    instances.push(rtdose(rng, &study, &rtplan_uid));
    instances.push(reg(rng, &study));
    instances
}

/// The kinds whose good file has a deflated twin, with that twin's
/// encoding.
pub(crate) fn deflated_twin(kind: ObjectKind) -> Option<Encoding> {
    (kind == ObjectKind::Reg).then_some(DEFLATED_LE)
}

/// CT: Explicit VR Little Endian, a defined-length sequence, a private
/// block, and trailing padding after Pixel Data.
fn ct(rng: &mut Rng, study: &Study) -> Vec<Instance> {
    let kind = ObjectKind::Ct;
    let series = rng.uid();
    (0..3u32)
        .map(|index| {
            let sop = rng.uid();
            let mut elements = common(study, kind, &series, 1, &sop);
            elements.extend(frame_of_reference(&study.for_a));
            elements.extend(image_plane(index * 2));
            elements.extend(image_pixel(12));
            elements.extend(private_block("SYNTHETIC PRIVATE VALUE"));
            elements.extend([
                t(0x0008_0008, "CS", "ORIGINAL\\PRIMARY\\AXIAL"),
                seq(
                    0x0008_1032,
                    vec![code("SYN-CT-01", "99SYN", "SYNTHETIC CT PROCEDURE")],
                ),
                t(0x0018_0060, "DS", "120"),
                t(0x0018_5100, "CS", "HFS"),
                t(0x0020_0012, "IS", "1"),
                t(0x0020_0013, "IS", &(index + 1).to_string()),
                t(0x0028_1052, "DS", "-1024"),
                t(0x0028_1053, "DS", "1"),
                native_pixels(pixel_values(rng, PIXELS, 4095)),
                trailing_padding(),
            ]);
            Instance {
                kind,
                stem: format!("ct-{}", index + 1),
                encoding: EXPLICIT_LE,
                model: finish(elements),
                references: Vec::new(),
            }
        })
        .collect()
}

/// MR: Implicit VR Little Endian, an undefined-length sequence and item,
/// and a private block read back as UN.
fn mr(rng: &mut Rng, study: &Study) -> Vec<Instance> {
    let kind = ObjectKind::Mr;
    let series = rng.uid();
    (0..2u32)
        .map(|index| {
            let sop = rng.uid();
            let mut elements = common(study, kind, &series, 2, &sop);
            elements.extend(frame_of_reference(&study.for_b));
            elements.extend(image_plane(index * 2));
            elements.extend(image_pixel(12));
            elements.extend(private_block("SYNTHETIC MR VALUE"));
            elements.extend([
                t(0x0008_0008, "CS", "ORIGINAL\\PRIMARY\\M"),
                sq(
                    0x0008_1032,
                    LengthForm::Undefined,
                    vec![undefined_item(code(
                        "SYN-MR-01",
                        "99SYN",
                        "SYNTHETIC MR PROCEDURE",
                    ))],
                ),
                t(0x0018_0020, "CS", "SE"),
                t(0x0018_0021, "CS", "NONE"),
                t(0x0018_0022, "CS", ""),
                t(0x0018_0023, "CS", "2D"),
                t(0x0018_0080, "DS", "500"),
                t(0x0018_0081, "DS", "10"),
                t(0x0018_0091, "IS", "1"),
                t(0x0018_5100, "CS", "HFS"),
                t(0x0020_0013, "IS", &(index + 1).to_string()),
                native_pixels(pixel_values(rng, PIXELS, 4095)),
            ]);
            Instance {
                kind,
                stem: format!("mr-{}", index + 1),
                encoding: IMPLICIT_LE,
                model: finish(elements),
                references: Vec::new(),
            }
        })
        .collect()
}

/// Enhanced MR: Explicit VR Little Endian, two frames, shared and
/// per-frame functional groups, the per-frame items of undefined length.
fn enhanced_mr(rng: &mut Rng, study: &Study) -> Instance {
    let kind = ObjectKind::EnhancedMr;
    let series = rng.uid();
    let sop = rng.uid();
    let dimension_organization = rng.uid();
    let image_type = "DERIVED\\PRIMARY\\VOLUME\\NONE";
    let mut elements = common(study, kind, &series, 3, &sop);
    elements.extend(frame_of_reference(&study.for_b));
    elements.extend(image_pixel(12));
    let shared = vec![
        seq(
            0x0018_9226,
            vec![vec![
                t(0x0008_9007, "CS", image_type),
                t(0x0008_9205, "CS", "MONOCHROME"),
                t(0x0008_9206, "CS", "VOLUME"),
                t(0x0008_9207, "CS", "NONE"),
                t(0x0008_9208, "CS", "MAGNITUDE"),
                t(0x0008_9209, "CS", "T1"),
            ]],
        ),
        seq(
            0x0020_9071,
            vec![vec![
                seq(
                    0x0008_2218,
                    vec![code("SYN-ANAT-01", "99SYN", "SYNTHETIC REGION")],
                ),
                t(0x0020_9072, "CS", "U"),
            ]],
        ),
        seq(
            0x0020_9116,
            vec![vec![t(0x0020_0037, "DS", "1\\0\\0\\0\\1\\0")]],
        ),
        seq(
            0x0028_9110,
            vec![vec![
                t(0x0018_0050, "DS", "2"),
                t(0x0028_0030, "DS", "1\\1"),
            ]],
        ),
        seq(
            0x0028_9145,
            vec![vec![
                t(0x0028_1052, "DS", "0"),
                t(0x0028_1053, "DS", "1"),
                t(0x0028_1054, "CS", "US"),
            ]],
        ),
    ];
    let per_frame = (1..=2u32)
        .map(|frame| {
            undefined_item(vec![
                seq(
                    0x0020_9111,
                    vec![vec![
                        t(0x0020_9056, "SH", "1"),
                        ul(0x0020_9057, &[frame]),
                        ul(0x0020_9157, &[frame]),
                    ]],
                ),
                seq(
                    0x0020_9113,
                    vec![vec![t(
                        0x0020_0032,
                        "DS",
                        &format!("-8\\-8\\{}", (frame - 1) * 2),
                    )]],
                ),
            ])
        })
        .collect();
    elements.extend([
        t(0x0008_0008, "CS", image_type),
        t(0x0008_0023, "DA", DATE),
        t(0x0008_0033, "TM", TIME),
        t(0x0008_1010, "SH", "SYN-STATION-1"),
        t(0x0008_1090, "LO", "SYNTHETIC SCANNER"),
        t(0x0008_9205, "CS", "MONOCHROME"),
        t(0x0008_9206, "CS", "VOLUME"),
        t(0x0008_9207, "CS", "NONE"),
        t(0x0008_9208, "CS", "MAGNITUDE"),
        t(0x0008_9209, "CS", "T1"),
        t(0x0018_1000, "LO", "SYN-0001"),
        t(0x0018_1020, "LO", "1.0"),
        t(0x0018_5100, "CS", "HFS"),
        t(0x0018_9004, "CS", "PRODUCT"),
        t(0x0018_9174, "CS", "IEC"),
        t(0x0020_0013, "IS", "1"),
        seq(
            0x0020_9221,
            vec![vec![t(0x0020_9164, "UI", &dimension_organization)]],
        ),
        seq(
            0x0020_9222,
            vec![vec![
                t(0x0020_9164, "UI", &dimension_organization),
                at(0x0020_9165, &[0x0020_9057]),
                at(0x0020_9167, &[0x0020_9111]),
            ]],
        ),
        t(0x0028_0008, "IS", "2"),
        t(0x0028_0301, "CS", "NO"),
        t(0x0028_2110, "CS", "00"),
        sq(0x0040_0555, LengthForm::Defined, Vec::new()),
        t(0x2050_0020, "CS", "IDENTITY"),
        sq(0x5200_9229, LengthForm::Defined, vec![item(shared)]),
        sq(0x5200_9230, LengthForm::Defined, per_frame),
        native_pixels(pixel_values(rng, PIXELS * 2, 4095)),
    ]);
    Instance {
        kind,
        stem: "enhanced-mr".to_owned(),
        encoding: EXPLICIT_LE,
        model: finish(elements),
        references: Vec::new(),
    }
}

/// The PET series' SUVbw inputs (requirements 1.19, 11.24), chosen so SUV
/// is worked out by hand: 140 MBq of a radionuclide with a half-life of
/// 6600 s, injected at 10:10:00, one half-life before the Series and
/// Acquisition Times of 12:00:00, so 70 MBq is left; Decay Correction
/// START; a 70 kg patient. SUVbw = Bq/ml × 70,000 g / 70e6 Bq, so each
/// stored value (Rescale Slope 1, Intercept 0, Units BQML) over 1000.
pub const PET_SUV_FACTOR: f64 = 0.001;
/// Radionuclide Total Dose (0018,1074) of the PET series, in Bq.
pub const PET_TOTAL_DOSE: &str = "140000000";
/// Radionuclide Half Life (0018,1075) of the PET series, in s.
pub const PET_HALF_LIFE: &str = "6600";
/// Radiopharmaceutical Start Time (0018,1072) of the PET series.
pub const PET_START_TIME: &str = "101000";
/// Patient's Weight (0010,1030) of the PET series, in kg.
pub const PET_WEIGHT: &str = "70";

/// PET: Explicit VR Big Endian, with every tag SUVbw needs
/// ([`PET_SUV_FACTOR`]).
fn pet(rng: &mut Rng, study: &Study) -> Vec<Instance> {
    let kind = ObjectKind::Pet;
    let series = rng.uid();
    (0..2u16)
        .map(|index| {
            let sop = rng.uid();
            let mut elements = common(study, kind, &series, 4, &sop);
            elements.extend(frame_of_reference(&study.for_c));
            elements.extend(image_plane(u32::from(index) * 2));
            elements.extend(image_pixel(16));
            elements.extend([
                t(0x0008_0008, "CS", "ORIGINAL\\PRIMARY"),
                t(0x0008_0021, "DA", DATE),
                t(0x0008_0022, "DA", DATE),
                t(0x0008_0031, "TM", TIME),
                t(0x0008_0032, "TM", TIME),
                t(0x0010_1030, "DS", PET_WEIGHT),
                t(0x0018_1181, "CS", "NONE"),
                t(0x0018_1242, "IS", "60000"),
                t(0x0020_0013, "IS", &(index + 1).to_string()),
                t(0x0028_0051, "CS", "DECY\\ATTN"),
                t(0x0028_1052, "DS", "0"),
                t(0x0028_1053, "DS", "1"),
                seq(
                    0x0054_0016,
                    vec![vec![
                        t(0x0018_1072, "TM", PET_START_TIME),
                        t(0x0018_1074, "DS", PET_TOTAL_DOSE),
                        t(0x0018_1075, "DS", PET_HALF_LIFE),
                        seq(
                            0x0054_0300,
                            vec![code("SYN-NUC-01", "99SYN", "SYNTHETIC RADIONUCLIDE")],
                        ),
                    ]],
                ),
                us(0x0054_0081, &[2]),
                sq(0x0054_0410, LengthForm::Defined, Vec::new()),
                sq(0x0054_0414, LengthForm::Defined, Vec::new()),
                t(0x0054_1000, "CS", "STATIC\\IMAGE"),
                t(0x0054_1001, "CS", "BQML"),
                t(0x0054_1002, "CS", "EMISSION"),
                t(0x0054_1102, "CS", "START"),
                t(0x0054_1300, "DS", "0"),
                t(0x0054_1321, "DS", "1"),
                us(0x0054_1330, &[index + 1]),
                native_pixels(pixel_values(rng, PIXELS, u16::MAX)),
            ]);
            Instance {
                kind,
                stem: format!("pet-{}", index + 1),
                encoding: EXPLICIT_BE,
                model: finish(elements),
                references: Vec::new(),
            }
        })
        .collect()
}

/// One RLE Lossless frame of 16-bit pixels (PS3.5 Annex G): the 64-byte
/// header and two segments, high bytes first, each written as literal runs
/// of at most 128 bytes.
pub(crate) fn rle_frame(pixels: &[u16]) -> Vec<u8> {
    let segment = |bytes: Vec<u8>| {
        let mut out = Vec::new();
        for run in bytes.chunks(128) {
            out.push((run.len() - 1) as u8);
            out.extend(run);
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        out
    };
    let high = segment(pixels.iter().map(|p| (p >> 8) as u8).collect());
    let low = segment(pixels.iter().map(|&p| p as u8).collect());
    let mut header = [0u32; 16];
    header[0] = 2;
    header[1] = 64;
    header[2] = 64 + high.len() as u32;
    let mut frame: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
    frame.extend(high);
    frame.extend(low);
    frame
}

/// NM: RLE Lossless, two frames, a filled Basic Offset Table, and trailing
/// padding after Pixel Data.
fn nm(rng: &mut Rng, study: &Study) -> Instance {
    nm_object(rng, study, false)
}

/// The frames of the gated NM variant, in order: (detector, energy
/// window, time slot).
pub const GATED_NM_FRAMES: [(u16, u16, u16); 4] = [(1, 1, 1), (1, 1, 2), (2, 1, 1), (2, 1, 2)];

/// A gated NM image (requirement 1.19), not part of the default corpus:
/// the corpus's NM with four frames, two detectors × two time slots
/// ([`GATED_NM_FRAMES`]), whose Frame Increment Pointer names the Time
/// Slot Vector too. Named `good/nm-gated.dcm`.
pub fn gated_nm(seed: u64) -> crate::CorpusFile {
    let mut rng = Rng::new(seed);
    let study = Study {
        study_uid: rng.uid(),
        for_a: rng.uid(),
        for_b: rng.uid(),
        for_c: rng.uid(),
    };
    let instance = nm_object(&mut rng, &study, true);
    crate::CorpusFile {
        name: "good/nm-gated.dcm".to_owned(),
        bytes: crate::encode::encode(&instance.model, &instance.encoding),
    }
}

/// The HU every pixel of the geometry volumes ([`tilted_ct`] and its
/// kin) holds per mm of its centre's z: a pixel at z mm is `10 × z` HU, to
/// the nearest whole HU. Linear in z, so trilinear interpolation between
/// any two slices gives the z of the point exactly.
pub const GEOMETRY_HU_PER_MM: f64 = 10.0;

/// The gantry tilt of [`tilted_ct`], in degrees.
pub const TILT_DEGREES: f64 = 12.0;

/// The slice spacings of [`irregular_ct`], in mm, repeated.
pub const IRREGULAR_SPACINGS: [f64; 3] = [2.0, 3.0, 2.5];

/// [`gap_ct`]'s slice spacing, the slices it leaves out (by index along a
/// stack of 23), and so how many are missing.
pub const GAP_SPACING: f64 = 2.5;
/// See [`GAP_SPACING`].
pub const GAP_MISSING: [usize; 3] = [10, 11, 12];

/// [`mixed_orientation_ct`]'s axial and sagittal slice counts.
pub const MIXED_COUNTS: (usize, usize) = (60, 20);

/// [`anisotropic_ct`]'s Pixel Spacing: rows 0.5 mm apart, columns 1 mm.
pub const ANISOTROPIC_SPACING: [f64; 2] = [0.5, 1.0];

/// One slice of a geometry volume: where its top-left pixel's centre is,
/// and its row and column directions.
struct PlacedSlice {
    position: [f64; 3],
    orientation: [f64; 6],
}

/// `value` as DS text: up to six decimals, trailing zeros dropped.
fn ds(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// The study and series UIDs of the geometry volume made from `seed`, and
/// the generator after them, which gives its slices' UIDs.
fn geometry_ids(seed: u64) -> (Rng, Study, String) {
    let mut rng = Rng::new(seed);
    let study = Study {
        study_uid: rng.uid(),
        for_a: rng.uid(),
        for_b: rng.uid(),
        for_c: rng.uid(),
    };
    let series = rng.uid();
    (rng, study, series)
}

/// A CT series of `slices`, 16 × 16 pixels spaced `spacing` (rows, then
/// columns), each pixel [`GEOMETRY_HU_PER_MM`] × its centre's z, with
/// `extra` in every file, named `good/geometry-<name>-NN.dcm`.
fn geometry_series(
    seed: u64,
    name: &str,
    slices: &[PlacedSlice],
    spacing: [f64; 2],
    photometric: &str,
    extra: &[Element],
) -> Vec<crate::CorpusFile> {
    let (mut rng, study, series) = geometry_ids(seed);
    let kind = ObjectKind::Ct;
    slices
        .iter()
        .enumerate()
        .map(|(index, slice)| {
            let sop = rng.uid();
            let mut elements = common(&study, kind, &series, 1, &sop);
            elements.extend(frame_of_reference(&study.for_a));
            let mut pixel = image_pixel(12);
            pixel.retain(|e| e.tag != 0x0028_0004);
            pixel.push(t(0x0028_0004, "CS", photometric));
            elements.extend(pixel);
            let [row, column] = [
                [
                    slice.orientation[0],
                    slice.orientation[1],
                    slice.orientation[2],
                ],
                [
                    slice.orientation[3],
                    slice.orientation[4],
                    slice.orientation[5],
                ],
            ];
            let values: Vec<u16> = (0..PIXELS)
                .map(|at| {
                    let (c, r) = ((at % SIZE as usize) as f64, (at / SIZE as usize) as f64);
                    let z =
                        slice.position[2] + row[2] * c * spacing[1] + column[2] * r * spacing[0];
                    (1024.0 + (z * GEOMETRY_HU_PER_MM).round()).clamp(0.0, 4095.0) as u16
                })
                .collect();
            let [x, y, z] = slice.position.map(ds);
            elements.extend([
                t(0x0008_0008, "CS", "ORIGINAL\\PRIMARY\\AXIAL"),
                t(0x0018_0050, "DS", "2"),
                t(0x0020_0013, "IS", &(index + 1).to_string()),
                t(0x0020_0032, "DS", &format!("{x}\\{y}\\{z}")),
                t(0x0020_0037, "DS", &slice.orientation.map(ds).join("\\")),
                t(
                    0x0028_0030,
                    "DS",
                    &format!("{}\\{}", ds(spacing[0]), ds(spacing[1])),
                ),
                t(0x0028_1052, "DS", "-1024"),
                t(0x0028_1053, "DS", "1"),
                native_pixels(values),
            ]);
            elements.extend(extra.iter().cloned());
            crate::CorpusFile {
                name: format!("good/geometry-{name}-{:02}.dcm", index + 1),
                bytes: crate::encode::encode(&finish(elements), &EXPLICIT_LE),
            }
        })
        .collect()
}

/// The axial orientation, as six numbers.
const AXIAL_ORIENTATION: [f64; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// An axial slice of 16 × 16 pixels 1 mm apart, centred on x = y = 0, at
/// `z`.
fn axial_at(z: f64) -> PlacedSlice {
    PlacedSlice {
        position: [-7.5, -7.5, z],
        orientation: AXIAL_ORIENTATION,
    }
}

/// A gantry-tilted CT (11.20): 20 slices, the table stepping 2 mm along z,
/// each slice tilted [`TILT_DEGREES`] about x through (0, 0, z), with
/// Gantry/Detector Tilt (0018,1120) saying so. Not in [`crate::generate`].
pub fn tilted_ct(seed: u64) -> Vec<crate::CorpusFile> {
    geometry_series(
        seed,
        "tilted",
        &tilted_slices(),
        [1.0, 1.0],
        "MONOCHROME2",
        &[t(0x0018_1120, "DS", &ds(TILT_DEGREES))],
    )
}

/// [`tilted_ct`]'s slices.
fn tilted_slices() -> Vec<PlacedSlice> {
    let angle = TILT_DEGREES.to_radians();
    let column = [0.0, angle.cos(), angle.sin()];
    (0..20)
        .map(|i| {
            let z = f64::from(i) * 2.0;
            PlacedSlice {
                position: [-7.5, -7.5 * column[1], z - 7.5 * column[2]],
                orientation: [1.0, 0.0, 0.0, column[0], column[1], column[2]],
            }
        })
        .collect()
}

/// An irregularly spaced CT (11.21): 20 axial slices, [`IRREGULAR_SPACINGS`]
/// apart in turn, from z = 0. Not in [`crate::generate`].
pub fn irregular_ct(seed: u64) -> Vec<crate::CorpusFile> {
    let mut z = 0.0;
    let slices: Vec<PlacedSlice> = (0..20)
        .map(|i| {
            let slice = axial_at(z);
            z += IRREGULAR_SPACINGS[i % IRREGULAR_SPACINGS.len()];
            slice
        })
        .collect();
    geometry_series(seed, "irregular", &slices, [1.0, 1.0], "MONOCHROME2", &[])
}

/// A CT with missing slices (11.22): a stack of 23 axial slices
/// [`GAP_SPACING`] apart from z = 0, with the slices [`GAP_MISSING`] left
/// out: a gap of 10 mm, four times the spacing. Not in [`crate::generate`].
pub fn gap_ct(seed: u64) -> Vec<crate::CorpusFile> {
    let slices: Vec<PlacedSlice> = (0..23)
        .filter(|i| !GAP_MISSING.contains(i))
        .map(|i| axial_at(i as f64 * GAP_SPACING))
        .collect();
    geometry_series(seed, "gap", &slices, [1.0, 1.0], "MONOCHROME2", &[])
}

/// The ROI Display Color of the structure on the geometry volumes
/// ([`tilted_rtstruct`], [`gap_rtstruct`]): yellow.
pub const GEOMETRY_ROI_COLOUR: [u8; 3] = [255, 255, 0];

/// Half the side of each square contour of [`tilted_rtstruct`] and
/// [`gap_rtstruct`], in mm: each is centred on its slice's centre, its
/// sides along the slice's rows and columns.
pub const GEOMETRY_ROI_HALF: f64 = 3.0;

/// The slice of [`tilted_ct`], from 0, that [`tilted_rtstruct`]'s one
/// contour lies on, in its tilted plane.
pub const TILTED_CONTOUR_SLICE: usize = 5;

/// The slices, by index along [`gap_ct`]'s stack of 23, that
/// [`gap_rtstruct`]'s contours lie on: one there (z 10), and one in the
/// missing band (z 27.5), on no slice.
pub const GAP_CONTOUR_SLICES: [usize; 2] = [4, 11];

/// An RT Structure Set on [`tilted_ct`] of the same seed: one structure,
/// *GEOMETRY ROI*, in [`GEOMETRY_ROI_COLOUR`], with one square contour on
/// slice [`TILTED_CONTOUR_SLICE`]'s tilted plane. Named
/// `good/geometry-tilted-rtstruct.dcm`. Not in [`crate::generate`].
pub fn tilted_rtstruct(seed: u64) -> crate::CorpusFile {
    let slices = tilted_slices();
    geometry_rtstruct(seed, "tilted", &[&slices[TILTED_CONTOUR_SLICE]])
}

/// An RT Structure Set on [`gap_ct`] of the same seed: one structure,
/// *GEOMETRY ROI*, in [`GEOMETRY_ROI_COLOUR`], with a square contour at
/// each of [`GAP_CONTOUR_SLICES`]. Named `good/geometry-gap-rtstruct.dcm`.
/// Not in [`crate::generate`].
pub fn gap_rtstruct(seed: u64) -> crate::CorpusFile {
    let planes: Vec<PlacedSlice> = GAP_CONTOUR_SLICES
        .iter()
        .map(|&i| axial_at(i as f64 * GAP_SPACING))
        .collect();
    geometry_rtstruct(seed, "gap", &planes.iter().collect::<Vec<_>>())
}

/// An RT Structure Set on the geometry volume `name` made from `seed`,
/// sharing its Frame of Reference and referencing its series: one
/// structure with a square contour, [`GEOMETRY_ROI_HALF`] either side of
/// the centre of each of `planes`, in its plane.
fn geometry_rtstruct(seed: u64, name: &str, planes: &[&PlacedSlice]) -> crate::CorpusFile {
    let (_, study, ct_series) = geometry_ids(seed);
    // Its own UIDs, from a generator of their own, so they are none of the
    // series'.
    let mut rng = Rng::new(seed ^ 0x5254_5354_5255_4354);
    let kind = ObjectKind::RtStruct;
    let series = rng.uid();
    let sop = rng.uid();
    let mut elements = common(&study, kind, &series, 2, &sop);
    elements.extend(rt_series());
    let mut referenced_study = sop_reference(STUDY_COMPONENT_CLASS, &study.study_uid);
    referenced_study.push(seq(
        0x3006_0014,
        vec![vec![t(0x0020_000E, "UI", &ct_series)]],
    ));
    let contours = planes
        .iter()
        .map(|plane| {
            let [r, c] = [
                [
                    plane.orientation[0],
                    plane.orientation[1],
                    plane.orientation[2],
                ],
                [
                    plane.orientation[3],
                    plane.orientation[4],
                    plane.orientation[5],
                ],
            ];
            // 16 pixels 1 mm apart: the centre is 7.5 mm along each.
            let point = |s: f64, u: f64| -> [f64; 3] {
                std::array::from_fn(|k| plane.position[k] + r[k] * (7.5 + s) + c[k] * (7.5 + u))
            };
            let half = GEOMETRY_ROI_HALF;
            let data: Vec<String> = [(-half, -half), (half, -half), (half, half), (-half, half)]
                .iter()
                .flat_map(|&(s, u)| point(s, u).map(ds))
                .collect();
            vec![
                t(0x3006_0042, "CS", "CLOSED_PLANAR"),
                t(0x3006_0046, "IS", "4"),
                t(0x3006_0050, "DS", &data.join("\\")),
            ]
        })
        .collect();
    let [red, green, blue] = GEOMETRY_ROI_COLOUR;
    elements.extend([
        t(0x3006_0002, "SH", "GEOMETRY"),
        t(0x3006_0008, "DA", DATE),
        t(0x3006_0009, "TM", TIME),
        seq(
            0x3006_0010,
            vec![vec![
                t(0x0020_0052, "UI", &study.for_a),
                seq(0x3006_0012, vec![referenced_study]),
            ]],
        ),
        seq(
            0x3006_0020,
            vec![vec![
                t(0x3006_0022, "IS", "1"),
                t(0x3006_0024, "UI", &study.for_a),
                t(0x3006_0026, "LO", "GEOMETRY ROI"),
                t(0x3006_0036, "CS", "MANUAL"),
            ]],
        ),
        seq(
            0x3006_0039,
            vec![vec![
                t(0x3006_002A, "IS", &format!("{red}\\{green}\\{blue}")),
                seq(0x3006_0040, contours),
                t(0x3006_0084, "IS", "1"),
            ]],
        ),
        seq(
            0x3006_0080,
            vec![vec![
                t(0x3006_0082, "IS", "1"),
                t(0x3006_0084, "IS", "1"),
                t(0x3006_00A4, "CS", "ORGAN"),
                t(0x3006_00A6, "PN", ""),
            ]],
        ),
    ]);
    crate::CorpusFile {
        name: format!("good/geometry-{name}-rtstruct.dcm"),
        bytes: crate::encode::encode(&finish(elements), &EXPLICIT_LE),
    }
}

/// The layout of the T2 FLAIR series of bug 1057 (TCIA UPENN-GBM-00001,
/// "t2_Flair_axial: Processed_CaPTk"): rows, columns, slices.
pub const FLAIR_LAYOUT: (u16, u16, usize) = (256, 192, 60);

/// Its pixel spacing, rows then columns, in mm.
pub const FLAIR_SPACING: [f64; 2] = [0.9375, 0.9375];

/// Its first slice's z, and the step between slices, in mm.
pub const FLAIR_Z: (f64, f64) = (-67.675, 3.0);

/// Its largest stored value: the series' values run from 0 to it.
pub const FLAIR_MAX: u16 = 1945;

/// Its Image Orientation (Patient): axial, turned 0.1° in plane.
pub const FLAIR_ORIENTATION: [f64; 6] = [
    0.999_998_48,
    -0.001_745_33,
    0.0,
    0.001_745_33,
    0.999_998_48,
    0.0,
];

/// The stored value of the FLAIR layout's pixel at `column`, `row` of
/// slice `slice`: a head, an ellipsoid of [`FLAIR_MAX`] in its core fading
/// to 400 at its edge, in air of 0.
pub fn flair_value(column: u16, row: u16, slice: usize) -> u16 {
    let (rows, columns, slices) = FLAIR_LAYOUT;
    let unit = |at: f64, count: f64| (at - (count - 1.0) / 2.0) / (count * 0.4);
    let (x, y, z) = (
        unit(f64::from(column), f64::from(columns)),
        unit(f64::from(row), f64::from(rows)),
        unit(slice as f64, slices as f64),
    );
    let r = x * x + y * y + z * z;
    if r >= 1.0 {
        0
    } else {
        let fade = ((r - 0.05) / 0.95).max(0.0);
        (f64::from(FLAIR_MAX) - (f64::from(FLAIR_MAX) - 400.0) * fade).round() as u16
    }
}

/// A synthetic series of the layout of the MR that drew nothing in the 3D
/// view (bug 1057): MR Image Storage, Implicit VR Little Endian, one frame
/// a file, [`FLAIR_LAYOUT`] (256 rows × 192 columns, not square), 16-bit
/// unsigned MONOCHROME2 values from 0 to [`FLAIR_MAX`] ([`flair_value`]),
/// slope 1 and intercept 0, a file window of C 30 W 78, [`FLAIR_SPACING`],
/// [`FLAIR_ORIENTATION`] on every slice, and z from [`FLAIR_Z`] in 3 mm
/// steps with no gap, x and y the same on every slice. Its Slice Thickness
/// is 3 mm and its Spacing Between Slices 1 mm, which contradicts the
/// positions' 3 mm steps, as the series' own does. Not in
/// [`crate::generate`].
pub fn flair_mr(seed: u64) -> Vec<crate::CorpusFile> {
    let (mut rng, study, series) = geometry_ids(seed);
    let kind = ObjectKind::Mr;
    let (rows, columns, slices) = FLAIR_LAYOUT;
    let [x, y] = [-90.0, -120.0].map(ds);
    (0..slices)
        .map(|index| {
            let sop = rng.uid();
            let mut elements = common(&study, kind, &series, 1, &sop);
            elements.extend(frame_of_reference(&study.for_a));
            let values: Vec<u16> = (0..usize::from(rows) * usize::from(columns))
                .map(|at| {
                    let column = (at % usize::from(columns)) as u16;
                    let row = (at / usize::from(columns)) as u16;
                    flair_value(column, row, index)
                })
                .collect();
            let z = ds(FLAIR_Z.0 + FLAIR_Z.1 * index as f64);
            elements.extend([
                t(0x0008_0008, "CS", "DERIVED\\SECONDARY\\AXIAL"),
                t(0x0008_103E, "LO", "t2_Flair_axial: synthetic"),
                t(0x0018_0050, "DS", "3"),
                t(0x0018_0088, "DS", "1"),
                t(0x0020_0013, "IS", &(index + 1).to_string()),
                t(0x0020_0032, "DS", &format!("{x}\\{y}\\{z}")),
                // As the series writes it, to eight decimals.
                t(
                    0x0020_0037,
                    "DS",
                    "0.99999848\\-0.00174533\\0\\0.00174533\\0.99999848\\0",
                ),
                us(0x0028_0002, &[1]),
                t(0x0028_0004, "CS", "MONOCHROME2"),
                us(0x0028_0010, &[rows]),
                us(0x0028_0011, &[columns]),
                t(
                    0x0028_0030,
                    "DS",
                    &format!("{}\\{}", ds(FLAIR_SPACING[0]), ds(FLAIR_SPACING[1])),
                ),
                us(0x0028_0100, &[16]),
                us(0x0028_0101, &[16]),
                us(0x0028_0102, &[15]),
                us(0x0028_0103, &[0]),
                t(0x0028_1050, "DS", "30"),
                t(0x0028_1051, "DS", "78"),
                t(0x0028_1052, "DS", "0"),
                t(0x0028_1053, "DS", "1"),
                native_pixels(values),
            ]);
            crate::CorpusFile {
                name: format!("good/flair-{:02}.dcm", index + 1),
                bytes: crate::encode::encode(&finish(elements), &IMPLICIT_LE),
            }
        })
        .collect()
}

/// A series of two orientations (11.25): [`MIXED_COUNTS`] axial slices 2 mm
/// apart from z = 0, and sagittal slices 1 mm apart across x, their tops
/// at z = 60, all one series. Not in [`crate::generate`].
pub fn mixed_orientation_ct(seed: u64) -> Vec<crate::CorpusFile> {
    let (axial, sagittal) = MIXED_COUNTS;
    let mut slices: Vec<PlacedSlice> = (0..axial).map(|i| axial_at(i as f64 * 2.0)).collect();
    slices.extend((0..sagittal).map(|i| PlacedSlice {
        position: [i as f64 - 9.5, -7.5, 60.0],
        orientation: [0.0, 1.0, 0.0, 0.0, 0.0, -1.0],
    }));
    geometry_series(seed, "mixed", &slices, [1.0, 1.0], "MONOCHROME2", &[])
}

/// A regular CT whose rows and columns are not the same distance apart
/// ([`ANISOTROPIC_SPACING`]): 10 axial slices 2 mm apart from z = 0. Not in
/// [`crate::generate`].
pub fn anisotropic_ct(seed: u64) -> Vec<crate::CorpusFile> {
    let slices: Vec<PlacedSlice> = (0..10)
        .map(|i| PlacedSlice {
            position: [-7.5, -3.75, f64::from(i) * 2.0],
            orientation: AXIAL_ORIENTATION,
        })
        .collect();
    geometry_series(
        seed,
        "anisotropic",
        &slices,
        ANISOTROPIC_SPACING,
        "MONOCHROME2",
        &[],
    )
}

/// A CT stored as MONOCHROME1, whose lowest values are white: 3 axial
/// slices 2 mm apart. Not in [`crate::generate`].
pub fn monochrome1_ct(seed: u64) -> Vec<crate::CorpusFile> {
    let slices: Vec<PlacedSlice> = (0..3).map(|i| axial_at(f64::from(i) * 2.0)).collect();
    geometry_series(seed, "monochrome1", &slices, [1.0, 1.0], "MONOCHROME1", &[])
}

/// An NM image: see [`nm`] and [`gated_nm`].
fn nm_object(rng: &mut Rng, study: &Study, gated: bool) -> Instance {
    let kind = ObjectKind::Nm;
    let series = rng.uid();
    let sop = rng.uid();
    let mut elements = common(study, kind, &series, 5, &sop);
    elements.extend(frame_of_reference(&study.for_c));
    elements.extend(image_pixel(16));
    let count = if gated { GATED_NM_FRAMES.len() } else { 2 };
    let frames: Vec<Vec<u8>> = (0..count)
        .map(|_| rle_frame(&pixel_values(rng, PIXELS, u16::MAX)))
        .collect();
    // Each offset is from the first fragment's item header.
    let offset_table: Vec<u32> = frames
        .iter()
        .scan(0u32, |at, frame| {
            let offset = *at;
            *at += 8 + frame.len() as u32;
            Some(offset)
        })
        .collect();
    let detector = || {
        vec![
            t(0x0018_1181, "CS", "PARA"),
            t(0x0018_1182, "IS", "0"),
            t(0x0020_0032, "DS", "-8\\-8\\0"),
            t(0x0020_0037, "DS", "1\\0\\0\\0\\1\\0"),
        ]
    };
    let (image_type, pointer, detectors, windows) = if gated {
        (
            "ORIGINAL\\PRIMARY\\GATED\\EMISSION",
            vec![0x0054_0010, 0x0054_0020, 0x0054_0070],
            GATED_NM_FRAMES.map(|(detector, _, _)| detector).to_vec(),
            GATED_NM_FRAMES.map(|(_, window, _)| window).to_vec(),
        )
    } else {
        (
            "ORIGINAL\\PRIMARY\\STATIC\\EMISSION",
            vec![0x0054_0010, 0x0054_0020],
            vec![1, 2],
            vec![1, 1],
        )
    };
    if gated {
        elements.extend([
            us(0x0054_0070, &GATED_NM_FRAMES.map(|(_, _, slot)| slot)),
            us(0x0054_0071, &[2]),
        ]);
    }
    elements.extend([
        t(0x0008_0008, "CS", image_type),
        t(0x0018_0070, "IS", "1000"),
        t(0x0018_1242, "IS", "1000"),
        t(0x0020_0013, "IS", "1"),
        t(0x0028_0008, "IS", &count.to_string()),
        at(0x0028_0009, &pointer),
        t(0x0028_0030, "DS", "2\\2"),
        us(0x0054_0010, &windows),
        us(0x0054_0011, &[1]),
        seq(
            0x0054_0012,
            vec![vec![
                seq(
                    0x0054_0013,
                    vec![vec![
                        t(0x0054_0014, "DS", "126"),
                        t(0x0054_0015, "DS", "154"),
                    ]],
                ),
                t(0x0054_0018, "SH", "PEAK"),
            ]],
        ),
        seq(
            0x0054_0016,
            vec![vec![seq(
                0x0054_0300,
                vec![code("SYN-NUC-02", "99SYN", "SYNTHETIC RADIONUCLIDE")],
            )]],
        ),
        us(0x0054_0020, &detectors),
        us(0x0054_0021, &[2]),
        seq(0x0054_0022, vec![detector(), detector()]),
        sq(0x0054_0410, LengthForm::Defined, Vec::new()),
        sq(0x0054_0414, LengthForm::Defined, Vec::new()),
        Element {
            tag: 0x7FE0_0010,
            vr: "OB",
            value: Value::Encapsulated {
                offset_table,
                fragments: frames,
            },
        },
        trailing_padding(),
    ]);
    Instance {
        kind,
        stem: "nm".to_owned(),
        encoding: RLE_LOSSLESS,
        model: finish(elements),
        references: Vec::new(),
    }
}

/// The RT Series attributes, which RT objects have in place of General
/// Series's Type 2 ones.
pub(crate) fn rt_series() -> Vec<Element> {
    vec![t(0x0008_1070, "PN", "")]
}

/// The SOP Class UID PS3.3 C.8.8.5.1 names for an RT Referenced Study.
pub(crate) const STUDY_COMPONENT_CLASS: &str = "1.2.840.10008.3.1.2.3.1";

/// RTSTRUCT: Explicit VR Little Endian, defined-length sequences nested
/// four deep, referencing the CT series, its slices and frame of reference.
fn rtstruct(rng: &mut Rng, study: &Study, ct_series: &str, ct_slices: &[String]) -> Instance {
    let kind = ObjectKind::RtStruct;
    let series = rng.uid();
    let sop = rng.uid();
    let ct_class = ObjectKind::Ct.sop_class_uid();
    let mut elements = common(study, kind, &series, 6, &sop);
    elements.extend(rt_series());
    let contour_images = ct_slices
        .iter()
        .map(|slice| sop_reference(ct_class, slice))
        .collect();
    let referenced_series = vec![
        t(0x0020_000E, "UI", ct_series),
        seq(0x3006_0016, contour_images),
    ];
    let mut referenced_study = sop_reference(STUDY_COMPONENT_CLASS, &study.study_uid);
    referenced_study.push(seq(0x3006_0014, vec![referenced_series]));
    elements.extend([
        t(0x3006_0002, "SH", "SYNTHETIC"),
        t(0x3006_0008, "DA", DATE),
        t(0x3006_0009, "TM", TIME),
        seq(
            0x3006_0010,
            vec![vec![
                t(0x0020_0052, "UI", &study.for_a),
                seq(0x3006_0012, vec![referenced_study]),
            ]],
        ),
        seq(
            0x3006_0020,
            vec![vec![
                t(0x3006_0022, "IS", "1"),
                t(0x3006_0024, "UI", &study.for_a),
                t(0x3006_0026, "LO", "SYNTHETIC ROI"),
                t(0x3006_0036, "CS", "MANUAL"),
            ]],
        ),
        seq(
            0x3006_0039,
            vec![vec![
                t(0x3006_002A, "IS", "255\\0\\0"),
                seq(
                    0x3006_0040,
                    vec![vec![
                        seq(0x3006_0016, vec![sop_reference(ct_class, &ct_slices[0])]),
                        t(0x3006_0042, "CS", "CLOSED_PLANAR"),
                        t(0x3006_0046, "IS", "4"),
                        t(0x3006_0050, "DS", "-4\\-4\\0\\4\\-4\\0\\4\\4\\0\\-4\\4\\0"),
                    ]],
                ),
                t(0x3006_0084, "IS", "1"),
            ]],
        ),
        seq(
            0x3006_0080,
            vec![vec![
                t(0x3006_0082, "IS", "1"),
                t(0x3006_0084, "IS", "1"),
                t(0x3006_00A4, "CS", "ORGAN"),
                t(0x3006_00A6, "PN", ""),
            ]],
        ),
    ]);
    let mut references = vec![
        reference(
            &[0x3006_0010, 0x3006_0012, 0x3006_0014, 0x0020_000E],
            Target::Series,
            ct_series,
        ),
        reference(
            &[0x3006_0010, 0x0020_0052],
            Target::FrameOfReference,
            &study.for_a,
        ),
        reference(
            &[0x3006_0010, 0x3006_0012, 0x0008_1155],
            Target::Study,
            &study.study_uid,
        ),
    ];
    for slice in ct_slices {
        references.push(reference(
            &[
                0x3006_0010,
                0x3006_0012,
                0x3006_0014,
                0x3006_0016,
                0x0008_1155,
            ],
            Target::SopInstance,
            slice,
        ));
    }
    references.push(reference(
        &[0x3006_0020, 0x3006_0024],
        Target::FrameOfReference,
        &study.for_a,
    ));
    references.push(reference(
        &[0x3006_0039, 0x3006_0040, 0x3006_0016, 0x0008_1155],
        Target::SopInstance,
        &ct_slices[0],
    ));
    Instance {
        kind,
        stem: "rtstruct".to_owned(),
        encoding: EXPLICIT_LE,
        model: finish(elements),
        references,
    }
}

/// The Gantry Angle (300A,011E) of each beam's first control point in
/// [`beam_sequence`], beam 1 first.
pub const GANTRY_ANGLES: [&str; 2] = ["0", "180"];

/// (300A,00B0) Beam Sequence of an RT Plan, from fixed values only: two
/// static photon beams, `BEAM1` and `BEAM2`, each with a (300A,0111)
/// Control Point Sequence of two control points. The first control point
/// holds the beam's Gantry Angle (300A,011E), [`GANTRY_ANGLES`]; the second
/// only its index and Cumulative Meterset Weight. No other fixed value of
/// the corpus holds `180`, so filtering the tag tree by it finds beam 2's
/// angle (3.3); a UID drawn from the seed may.
pub(crate) fn beam_sequence() -> Element {
    let beam = |number: usize, gantry: &str| {
        let control_points = vec![
            vec![
                t(0x300A_0112, "IS", "0"),
                t(0x300A_011E, "DS", gantry),
                t(0x300A_0134, "DS", "0"),
            ],
            vec![t(0x300A_0112, "IS", "1"), t(0x300A_0134, "DS", "1")],
        ];
        vec![
            t(0x300A_00C0, "IS", &number.to_string()),
            t(0x300A_00C2, "LO", &format!("BEAM{number}")),
            t(0x300A_00C4, "CS", "STATIC"),
            t(0x300A_00C6, "CS", "PHOTON"),
            t(0x300A_0110, "IS", "2"),
            seq(0x300A_0111, control_points),
        ]
    };
    seq(
        0x300A_00B0,
        GANTRY_ANGLES
            .iter()
            .enumerate()
            .map(|(index, gantry)| beam(index + 1, gantry))
            .collect(),
    )
}

/// [`beam_sequence`] with what its beams lack to meet the RT Beams Module:
/// a Treatment Machine Name, no wedges, compensators, boli or blocks, a
/// Final Cumulative Meterset Weight, and the X and Y jaws, in the Beam
/// Limiting Device Sequence and at the first control point. The corpus's
/// known-good plan has these; the sessions' plans keep [`beam_sequence`].
fn complete_beam_sequence() -> Element {
    let mut beams = beam_sequence();
    let Value::Sequence { items, .. } = &mut beams.value else {
        unreachable!("the beam sequence");
    };
    let jaws = |positions: bool| -> Vec<Vec<Element>> {
        ["ASYMX", "ASYMY"]
            .iter()
            .map(|device| {
                let mut jaw = vec![t(0x300A_00B8, "CS", device)];
                if positions {
                    jaw.push(t(0x300A_011C, "DS", "-50\\50"));
                } else {
                    jaw.push(t(0x300A_00BC, "IS", "1"));
                }
                jaw
            })
            .collect()
    };
    for beam in items.iter_mut() {
        for element in beam.elements.iter_mut() {
            if element.tag != 0x300A_0111 {
                continue;
            }
            let Value::Sequence { items: points, .. } = &mut element.value else {
                continue;
            };
            points[0].elements.push(seq(0x300A_011A, jaws(true)));
        }
        beam.elements.extend([
            t(0x300A_00B2, "SH", "SYNLINAC"),
            seq(0x300A_00B6, jaws(false)),
            t(0x300A_00D0, "IS", "0"),
            t(0x300A_00E0, "IS", "0"),
            t(0x300A_00ED, "IS", "0"),
            t(0x300A_00F0, "IS", "0"),
            t(0x300A_010E, "DS", "1"),
        ]);
    }
    beams
}

/// RTPLAN: Implicit VR Little Endian, defined-length sequences whose VRs
/// come from the dictionary, referencing the structure set, with the beams
/// of [`beam_sequence`].
fn rtplan(rng: &mut Rng, study: &Study, rtstruct: &str) -> Instance {
    let kind = ObjectKind::RtPlan;
    let series = rng.uid();
    let sop = rng.uid();
    let mut elements = common(study, kind, &series, 7, &sop);
    elements.extend(rt_series());
    elements.extend([
        t(0x300A_0002, "SH", DOSE.plan_label),
        t(0x300A_0006, "DA", DATE),
        t(0x300A_0007, "TM", TIME),
        t(0x300A_000C, "CS", "PATIENT"),
        complete_beam_sequence(),
        seq(
            0x300C_0060,
            vec![sop_reference(
                ObjectKind::RtStruct.sop_class_uid(),
                rtstruct,
            )],
        ),
    ]);
    Instance {
        kind,
        stem: "rtplan".to_owned(),
        encoding: IMPLICIT_LE,
        model: finish(elements),
        references: vec![reference(
            &[0x300C_0060, 0x0008_1155],
            Target::SopInstance,
            rtstruct,
        )],
    }
}

/// The known values of `good/rtdose.dcm` and of the plan it references,
/// `good/rtplan.dcm`, for the dose view (5.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownDose {
    /// Dose Units (3004,0002).
    pub units: &'static str,
    /// Dose Type (3004,0004).
    pub dose_type: &'static str,
    /// Dose Summation Type (3004,000A).
    pub summation: &'static str,
    /// Columns (0028,0011).
    pub columns: u16,
    /// Rows (0028,0010).
    pub rows: u16,
    /// Number of Frames (0028,0008).
    pub frames: &'static str,
    /// Pixel Spacing (0028,0030): row spacing, then column spacing.
    pub pixel_spacing: [&'static str; 2],
    /// Image Position (Patient) (0020,0032).
    pub origin: [&'static str; 3],
    /// Grid Frame Offset Vector (3004,000C).
    pub offsets: [&'static str; 2],
    /// Dose Grid Scaling (3004,000E).
    pub scaling: &'static str,
    /// The referenced plan's RT Plan Label (300A,0002).
    pub plan_label: &'static str,
}

/// The values [`rtdose`] and [`rtplan`] write. Pixel Spacing and Image
/// Position come from [`image_plane`]`(0)`, which every image shares.
const DOSE: KnownDose = KnownDose {
    units: "GY",
    dose_type: "PHYSICAL",
    summation: "PLAN",
    columns: SIZE,
    rows: SIZE,
    frames: "2",
    pixel_spacing: ["1", "1"],
    origin: ["-8", "-8", "0"],
    offsets: ["0", "2"],
    scaling: "0.0001",
    plan_label: "SYNPLAN",
};

/// The known values of the corpus's `good/rtdose.dcm` and its plan.
pub fn synthetic_dose() -> KnownDose {
    DOSE
}

/// RTDOSE: Explicit VR Little Endian, a two-frame dose grid, referencing the
/// plan.
fn rtdose(rng: &mut Rng, study: &Study, rtplan: &str) -> Instance {
    let kind = ObjectKind::RtDose;
    let series = rng.uid();
    let sop = rng.uid();
    let mut elements = common(study, kind, &series, 8, &sop);
    elements.extend(rt_series());
    elements.extend(frame_of_reference(&study.for_a));
    elements.extend(image_plane(0));
    elements.extend(image_pixel(16));
    elements.extend([
        t(0x0020_0013, "IS", "1"),
        t(0x0028_0008, "IS", DOSE.frames),
        at(0x0028_0009, &[0x3004_000C]),
        t(0x3004_0002, "CS", DOSE.units),
        t(0x3004_0004, "CS", DOSE.dose_type),
        t(0x3004_000A, "CS", DOSE.summation),
        t(0x3004_000C, "DS", &DOSE.offsets.join("\\")),
        t(0x3004_000E, "DS", DOSE.scaling),
        seq(
            0x300C_0002,
            vec![sop_reference(ObjectKind::RtPlan.sop_class_uid(), rtplan)],
        ),
        native_pixels(pixel_values(rng, PIXELS * 2, u16::MAX)),
    ]);
    Instance {
        kind,
        stem: "rtdose".to_owned(),
        encoding: EXPLICIT_LE,
        model: finish(elements),
        references: vec![reference(
            &[0x300C_0002, 0x0008_1155],
            Target::SopInstance,
            rtplan,
        )],
    }
}

/// REG: Explicit VR Little Endian (and a deflated twin), registering
/// frame of reference B to A.
fn reg(rng: &mut Rng, study: &Study) -> Instance {
    let kind = ObjectKind::Reg;
    let series = rng.uid();
    let sop = rng.uid();
    let mut elements = common(study, kind, &series, 9, &sop);
    elements.extend(frame_of_reference(&study.for_a));
    let registration = |frame_of_reference: &str, matrix: &str| {
        vec![
            t(0x0020_0052, "UI", frame_of_reference),
            seq(
                0x0070_0309,
                vec![vec![
                    seq(
                        0x0070_030A,
                        vec![vec![
                            t(0x0070_030C, "CS", "RIGID"),
                            t(0x3006_00C6, "DS", matrix),
                        ]],
                    ),
                    sq(0x0070_030D, LengthForm::Defined, Vec::new()),
                ]],
            ),
        ]
    };
    elements.extend([
        t(0x0008_0023, "DA", DATE),
        t(0x0008_0033, "TM", TIME),
        t(0x0020_0013, "IS", "1"),
        t(0x0070_0080, "CS", "SYNTHETIC_REG"),
        t(0x0070_0081, "LO", ""),
        t(0x0070_0084, "PN", ""),
        seq(
            0x0070_0308,
            vec![
                registration(
                    &study.for_a,
                    "1\\0\\0\\0\\0\\1\\0\\0\\0\\0\\1\\0\\0\\0\\0\\1",
                ),
                registration(
                    &study.for_b,
                    "1\\0\\0\\10\\0\\1\\0\\-5\\0\\0\\1\\2\\0\\0\\0\\1",
                ),
            ],
        ),
    ]);
    Instance {
        kind,
        stem: "reg".to_owned(),
        encoding: EXPLICIT_LE,
        model: finish(elements),
        references: vec![
            reference(
                &[0x0070_0308, 0x0020_0052],
                Target::FrameOfReference,
                &study.for_a,
            ),
            reference(
                &[0x0070_0308, 0x0020_0052],
                Target::FrameOfReference,
                &study.for_b,
            ),
        ],
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sigiledit_dicom::{DataSet, LoadMode, Value as DicomValue, parse_bytes};

    /// The items of the sequence `tag` in `data_set`.
    fn items(data_set: &DataSet, tag: u32) -> Vec<&DataSet> {
        match data_set.get(tag).map(|e| &e.value) {
            Some(DicomValue::Sequence(sequence)) => {
                sequence.items.iter().map(|item| &item.data_set).collect()
            }
            _ => panic!("no sequence ({:04X},{:04X})", tag >> 16, tag & 0xFFFF),
        }
    }

    /// The Gantry Angles (300A,011E) the file `bytes` holds at (300A,00B0)
    /// Beam Sequence ▸ (300A,0111) Control Point Sequence, beam by beam and
    /// control point by control point.
    pub(crate) fn gantry_angles(bytes: &[u8]) -> Vec<String> {
        let file = parse_bytes(bytes, LoadMode::Full).unwrap();
        let mut angles = Vec::new();
        for beam in items(&file.body, 0x300A_00B0) {
            for point in items(beam, 0x300A_0111) {
                if let Some(DicomValue::Bytes(bytes)) = point.get(0x300A_011E).map(|e| &e.value) {
                    angles.push(String::from_utf8_lossy(bytes).trim().to_owned());
                }
            }
        }
        angles
    }

    #[test]
    fn the_synthetic_dose_matches_the_built_dose_and_plan() {
        let instances = build(&mut Rng::new(crate::DEFAULT_SEED));
        let model = |kind| &instances.iter().find(|i| i.kind == kind).unwrap().model;
        let (dose, plan) = (model(ObjectKind::RtDose), model(ObjectKind::RtPlan));
        let known = synthetic_dose();
        let text = |tag| dose.text(tag).unwrap();
        assert_eq!(text(0x3004_0002), known.units);
        assert_eq!(text(0x3004_0004), known.dose_type);
        assert_eq!(text(0x3004_000A), known.summation);
        assert_eq!(text(0x0028_0008), known.frames);
        assert_eq!(text(0x0028_0030), known.pixel_spacing.join("\\"));
        assert_eq!(text(0x0020_0032), known.origin.join("\\"));
        assert_eq!(text(0x3004_000C), known.offsets.join("\\"));
        assert_eq!(text(0x3004_000E), known.scaling);
        let numbers = |tag| match dose.get(tag).map(|e| &e.value) {
            Some(Value::U16(values)) => values.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(numbers(0x0028_0011), [known.columns]);
        assert_eq!(numbers(0x0028_0010), [known.rows]);
        assert_eq!(plan.text(0x300A_0002), Some(known.plan_label));
    }

    #[test]
    fn the_corpus_rtplan_has_two_beams_with_gantry_angles() {
        let corpus = crate::generate(crate::DEFAULT_SEED);
        let plan = corpus
            .files
            .iter()
            .find(|f| f.name == "good/rtplan.dcm")
            .unwrap();
        assert_eq!(gantry_angles(&plan.bytes), GANTRY_ANGLES);
    }

    /// A test RLE decoder for the PackBits segments of PS3.5 §G.3.1.
    fn decode_segment(bytes: &[u8], count: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = 0;
        while out.len() < count {
            let n = bytes[at] as i8;
            at += 1;
            if n >= 0 {
                let len = n as usize + 1;
                out.extend(&bytes[at..at + len]);
                at += len;
            } else if n != -128 {
                let len = (-(n as isize)) as usize + 1;
                out.extend(std::iter::repeat_n(bytes[at], len));
                at += 1;
            }
        }
        out
    }

    fn decode_frame(frame: &[u8], count: usize) -> Vec<u16> {
        let word = |i: usize| u32::from_le_bytes(frame[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(word(0), 2);
        let high = decode_segment(&frame[word(1) as usize..], count);
        let low = decode_segment(&frame[word(2) as usize..], count);
        high.iter()
            .zip(&low)
            .map(|(&h, &l)| u16::from(h) << 8 | u16::from(l))
            .collect()
    }

    #[test]
    fn rle_frames_decode_back_to_their_pixels() {
        let mut rng = Rng::new(5);
        let pixels = pixel_values(&mut rng, PIXELS, u16::MAX);
        let frame = rle_frame(&pixels);
        assert_eq!(frame.len() % 2, 0);
        assert_eq!(decode_frame(&frame, PIXELS), pixels);
    }

    #[test]
    fn the_nm_frames_decode_and_the_offset_table_points_at_them() {
        let instances = build(&mut Rng::new(crate::DEFAULT_SEED));
        let nm = instances.iter().find(|i| i.kind == ObjectKind::Nm).unwrap();
        let Some(Value::Encapsulated {
            offset_table,
            fragments,
        }) = nm.model.get(0x7FE0_0010).map(|e| &e.value)
        else {
            panic!("NM Pixel Data is not encapsulated");
        };
        assert_eq!(fragments.len(), 2);
        assert_eq!(offset_table, &[0, 8 + fragments[0].len() as u32]);
        for fragment in fragments {
            assert_eq!(decode_frame(fragment, PIXELS).len(), PIXELS);
        }
    }

    #[test]
    fn modalities_come_from_the_sop_class_table_or_the_iod() {
        assert_eq!(ObjectKind::Ct.modality(), "CT");
        assert_eq!(ObjectKind::RtStruct.modality(), "RTSTRUCT");
        assert_eq!(ObjectKind::Reg.modality(), "REG");
        assert_eq!(ObjectKind::Pet.modality(), "PT");
        assert_eq!(ObjectKind::Nm.modality(), "NM");
        assert_eq!(ObjectKind::Mr.modality(), "MR");
    }

    /// The text of `tag` in the file `bytes`, trimmed.
    fn header(bytes: &[u8], tag: u32) -> String {
        let file = parse_bytes(bytes, LoadMode::Full).unwrap();
        match file.body.get(tag).map(|e| &e.value) {
            Some(DicomValue::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                .trim_end_matches(['\0', ' '])
                .to_owned(),
            other => panic!("({:04X},{:04X}): {other:?}", tag >> 16, tag & 0xFFFF),
        }
    }

    #[test]
    fn the_geometry_volumes_hold_their_cases() {
        let seed = crate::DEFAULT_SEED;
        let tilted = tilted_ct(seed);
        assert_eq!(tilted.len(), 20);
        assert_eq!(header(&tilted[0].bytes, 0x0018_1120), "12");
        assert_eq!(
            header(&tilted[0].bytes, 0x0020_0037),
            "1\\0\\0\\0\\0.978148\\0.207912"
        );
        assert_eq!(tilted[3].name, "good/geometry-tilted-04.dcm");
        let z = |file: &crate::CorpusFile| -> f64 {
            header(&file.bytes, 0x0020_0032)
                .split('\\')
                .nth(2)
                .unwrap()
                .parse()
                .unwrap()
        };
        let irregular: Vec<f64> = irregular_ct(seed).iter().map(z).collect();
        assert_eq!(&irregular[..5], [0.0, 2.0, 5.0, 7.5, 9.5]);
        let gap: Vec<f64> = gap_ct(seed).iter().map(z).collect();
        assert_eq!(gap.len(), 20);
        assert_eq!((gap[9], gap[10]), (22.5, 32.5));
        let mixed = mixed_orientation_ct(seed);
        assert_eq!(mixed.len(), 80);
        let series: std::collections::BTreeSet<String> = mixed
            .iter()
            .map(|file| header(&file.bytes, 0x0020_000E))
            .collect();
        assert_eq!(series.len(), 1, "one series");
        assert_eq!(header(&mixed[60].bytes, 0x0020_0037), "0\\1\\0\\0\\0\\-1");
        assert_eq!(
            header(&anisotropic_ct(seed)[0].bytes, 0x0028_0030),
            "0.5\\1"
        );
        assert_eq!(
            header(&monochrome1_ct(seed)[0].bytes, 0x0028_0004),
            "MONOCHROME1"
        );
        // Every pixel is 10 HU a mm of its z, stored with 1024 added: an
        // axial slice at z 7.5 stores 1099 everywhere.
        let file = parse_bytes(&irregular_ct(seed)[3].bytes, LoadMode::Full).unwrap();
        match file.body.get(0x7FE0_0010).map(|e| &e.value) {
            Some(DicomValue::Bytes(bytes)) => {
                assert_eq!(&bytes[..4], [0x4B, 0x04, 0x4B, 0x04]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_geometry_structure_sets_are_on_their_volumes() {
        let seed = crate::DEFAULT_SEED;
        for (rtstruct, series) in [
            (tilted_rtstruct(seed), tilted_ct(seed)),
            (gap_rtstruct(seed), gap_ct(seed)),
        ] {
            let file = parse_bytes(&rtstruct.bytes, LoadMode::Full).unwrap();
            assert_eq!(
                header(&rtstruct.bytes, 0x0008_0016),
                ObjectKind::RtStruct.sop_class_uid()
            );
            // Its own UIDs, none of its series'.
            let own = header(&rtstruct.bytes, 0x0008_0018);
            assert!(series.iter().all(|f| header(&f.bytes, 0x0008_0018) != own));
            assert_ne!(
                header(&rtstruct.bytes, 0x0020_000E),
                header(&series[0].bytes, 0x0020_000E)
            );
            assert_eq!(
                header(&rtstruct.bytes, 0x0020_000D),
                header(&series[0].bytes, 0x0020_000D)
            );
            // Its Frame of Reference and referenced series are the series'.
            let frame = &file.body.get(0x3006_0010).unwrap().value;
            let DicomValue::Sequence(frame) = frame else {
                panic!("a sequence");
            };
            let text = |data_set: &DataSet, tag: u32| match data_set.get(tag).map(|e| &e.value) {
                Some(DicomValue::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                    .trim_end_matches(['\0', ' '])
                    .to_owned(),
                other => panic!("{other:?}"),
            };
            assert_eq!(
                text(&frame.items[0].data_set, 0x0020_0052),
                header(&series[0].bytes, 0x0020_0052)
            );
        }
        // The tilted contour's first corner: 3 mm before slice 5's centre,
        // (0, 0, 10), along x and along its tilted columns.
        let file = parse_bytes(&tilted_rtstruct(seed).bytes, LoadMode::Full).unwrap();
        let DicomValue::Sequence(rois) = &file.body.get(0x3006_0039).unwrap().value else {
            panic!("a sequence");
        };
        let DicomValue::Sequence(contours) =
            &rois.items[0].data_set.get(0x3006_0040).unwrap().value
        else {
            panic!("a sequence");
        };
        assert_eq!(contours.items.len(), 1);
        let Some(DicomValue::Bytes(data)) = contours.items[0]
            .data_set
            .get(0x3006_0050)
            .map(|e| &e.value)
        else {
            panic!("Contour Data");
        };
        let data = String::from_utf8_lossy(data);
        assert!(data.starts_with("-3\\-2.934443\\9.376265\\"), "{data}");
    }
}
