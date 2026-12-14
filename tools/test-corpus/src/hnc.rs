// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A head-and-neck patient shaped like the public TCIA HNC-IMRT-70-33
//! patient HNC_001 that the 0.3.0 manual test opened (Feature F16, decision
//! 2): one planning CT of many 512 × 512 slices, one RT Structure Set of
//! dozens of structures written the way a segmentation tool writes it, and
//! three RT Plans and three RT Doses, all on the CT's Frame of Reference.
//! Nothing of the TCIA data is used or committed: every value is made here,
//! from a seed, and the same seed and [`HncSpec`] give the same bytes.
//!
//! - **CT** ([`HNC_CT_DESCRIPTION`]): uncompressed, Explicit VR Little
//!   Endian, signed 16-bit stored values with Rescale Intercept −1024, a
//!   500 mm field of view and slices [`HNC_CT_SPAN`] mm in all. Its pixels
//!   are a head-like phantom: air, a body of soft tissue whose outline
//!   follows a head, neck and shoulders down the slices, a skull ring and a
//!   spine of bone, an air sinus, and one small dental filling at
//!   [`HNC_HU_MAX`]; outside the reconstruction circle the padding is
//!   [`HNC_HU_MIN`], as a scanner writes it. Each pixel has a little
//!   deterministic noise, so a slice has many grey levels.
//! - **RT Structure Set** ([`HNC_RTSTRUCT_DESCRIPTION`]): ROIs named by
//!   [`hnc_roi_names`], the first [`HNC_BODY`], whose contours follow the
//!   body outline on every slice it is in; the others are small circles a
//!   few slices long. It is shaped as a segmentation tool writes it, not as
//!   the planning-system corpus is: its ROIs' generation algorithm is
//!   `AUTOMATIC`, its Manufacturer is the tool's, its ROI Contour and RT
//!   ROI Observations items are in the reverse order of its Structure Set
//!   ROI items (each found by its ROI Number), and its contours have no
//!   Contour Image Sequence, which is Type 3. Its Referenced Frame of
//!   Reference Sequence names the CT's study, series and slices.
//! - **RT Plans**: photon IMRT plans of static beams around the
//!   isocentre [`HNC_ISOCENTRE`], each on the structure set and carrying
//!   the CT's Frame of Reference UID, with a fraction group, a patient
//!   setup (HFS) and a prescription of [`HNC_PRESCRIPTION`] Gy.
//! - **RT Doses**: one per plan, a multi-frame grid around the isocentre
//!   on the CT's Frame of Reference.
//!
//! # Layout
//!
//! | Path | Holds |
//! | --- | --- |
//! | `ct/ct-001.dcm` … | The CT's slices, from the feet up |
//! | `rt/rtstruct.dcm` | The RT Structure Set |
//! | `rt/rtplan-1.dcm` … | The RT Plans |
//! | `rt/rtdose-1.dcm` … | The RT Doses, `rtdose-N` of `rtplan-N` |
//!
//! The later F16 items extend this generator rather than building their
//! own: add a field to [`HncSpec`], and give [`HncSpec::FULL`] the value
//! that keeps today's files as they are, so the tests that build from it
//! with `..HncSpec::FULL` keep their files.

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Element, Object, Value, encode};
use crate::objects::{
    ObjectKind, STUDY_COMPONENT_CLASS, Study, common, finish, frame_of_reference, native_pixels,
    rt_series, seq, sop_reference, t, us,
};
use crate::rng::Rng;

/// The shape of a generated HNC_001-shaped patient: see the module
/// description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HncSpec {
    /// Slices of the CT. Whatever the count, they span [`HNC_CT_SPAN`] mm,
    /// so the phantom keeps its shape with fewer, thicker slices.
    pub ct_slices: usize,
    /// Rows and Columns of each CT slice. The field of view is 500 mm
    /// whatever the size.
    pub image_size: u16,
    /// ROIs of the structure set, [`HNC_BODY`] first; at most
    /// [`HNC_ROI_NAMES`]'s length.
    pub structures: usize,
    /// RT Plans.
    pub plans: usize,
    /// RT Doses, one per plan from the first; at most `plans`.
    pub doses: usize,
}

impl HncSpec {
    /// The shape of HNC_001 itself: a CT of 176 slices of 512 × 512, 49
    /// structures, three plans and three doses.
    pub const FULL: HncSpec = HncSpec {
        ct_slices: 176,
        image_size: 512,
        structures: 49,
        plans: 3,
        doses: 3,
    };

    /// [`HncSpec::FULL`] with a CT of 44 slices of 128 × 128, for the
    /// tests that need its shape but not its size: about a sixtieth of
    /// the pixels, the same structures, plans and doses.
    pub const QUICK: HncSpec = HncSpec {
        ct_slices: 44,
        image_size: 128,
        ..HncSpec::FULL
    };

    /// How many files the patient has.
    pub fn file_count(&self) -> usize {
        self.ct_slices + 1 + self.plans + self.doses.min(self.plans)
    }
}

/// The CT's Series Description (0008,103E): its tree label is
/// *IMRT HN · 176 instances*.
pub const HNC_CT_DESCRIPTION: &str = "IMRT HN";

/// The structure set's Series Description (0008,103E), as the segmentation
/// tool writes it.
pub const HNC_RTSTRUCT_DESCRIPTION: &str = "MultiOrganSegmentation Structures";

/// The structure set's Manufacturer (0008,0070): the segmentation tool.
pub const HNC_RTSTRUCT_MANUFACTURER: &str = "MultiOrganSegmentation";

/// The first ROI's name: the body outline.
pub const HNC_BODY: &str = "Body";

/// The lowest HU of the CT: the padding outside the reconstruction circle.
pub const HNC_HU_MIN: i32 = -2000;

/// The highest HU of the CT: a dental filling.
pub const HNC_HU_MAX: i32 = 2219;

/// The CT's length along the patient, first slice to last, in mm.
pub const HNC_CT_SPAN: f64 = 437.5;

/// The beams' isocentre, in LPS mm: in the head, on the CT.
pub const HNC_ISOCENTRE: [f64; 3] = [0.0, 10.0, 30.0];

/// The plans' Target Prescription Dose, in Gy.
pub const HNC_PRESCRIPTION: f64 = 70.0;

/// The ROI names, [`HNC_BODY`] first, of a head-and-neck structure set; a
/// spec's structures take the first ones.
pub const HNC_ROI_NAMES: [&str; 49] = [
    HNC_BODY,
    "Brainstem",
    "SpinalCord",
    "Brain",
    "Chiasm",
    "OpticNrv_L",
    "OpticNrv_R",
    "Eye_L",
    "Eye_R",
    "Lens_L",
    "Lens_R",
    "Parotid_L",
    "Parotid_R",
    "Submandibular_L",
    "Submandibular_R",
    "Mandible",
    "OralCavity",
    "Larynx",
    "Pharynx",
    "Esophagus",
    "Thyroid",
    "Cochlea_L",
    "Cochlea_R",
    "TMJ_L",
    "TMJ_R",
    "Lips",
    "BrachialPlex_L",
    "BrachialPlex_R",
    "Pituitary",
    "Hippocampus_L",
    "Hippocampus_R",
    "Lung_L",
    "Lung_R",
    "Trachea",
    "Constrictor_Sup",
    "Constrictor_Mid",
    "Constrictor_Inf",
    "Glottis",
    "Cerebellum",
    "Temporal_L",
    "Temporal_R",
    "Carotid_L",
    "Carotid_R",
    "Arytenoid_L",
    "Arytenoid_R",
    "GTV",
    "CTV_High",
    "PTV_70",
    "PTV_56",
];

/// The first `count` of [`HNC_ROI_NAMES`].
pub fn hnc_roi_names(count: usize) -> &'static [&'static str] {
    &HNC_ROI_NAMES[..count.min(HNC_ROI_NAMES.len())]
}

/// The CT's field of view, in mm, each way.
const FIELD_OF_VIEW: f64 = 500.0;

/// The first slice's place along the patient (Z), in mm: the shoulders.
const FIRST_Z: f64 = -250.0;

/// The CT's Rescale Intercept (0028,1052).
const INTERCEPT: i32 = -1024;

/// The dose grid's Dose Grid Scaling (3004,000E), Gy per stored value.
const DOSE_SCALING: f64 = 0.0012;

/// The dose grid: columns and rows, frames, and the spacing of each in mm.
const DOSE_GRID: (u16, usize, f64) = (64, 40, 4.0);

/// The patient's name: synthetic, as every identifier here is.
pub const HNC_PATIENT_NAME: &str = "SYNTHETIC^HNC";

/// The patient's ID: synthetic.
pub const HNC_PATIENT_ID: &str = "SYN-HNC-0001";

/// The identifiers of the patient, drawn from its seed in a fixed order.
struct Plan {
    spec: HncSpec,
    seed: u64,
    study: Study,
    ct_series: String,
    ct_sops: Vec<String>,
    rtstruct: (String, String),
    plans: Vec<(String, String)>,
    doses: Vec<(String, String)>,
}

/// One file of the patient.
#[derive(Clone, Copy)]
enum File {
    Ct(usize),
    RtStruct,
    RtPlan(usize),
    RtDose(usize),
}

impl Plan {
    fn new(seed: u64, spec: &HncSpec) -> Self {
        let mut rng = Rng::new(seed ^ 0x4E43_0001);
        let study = Study {
            study_uid: rng.uid(),
            for_a: rng.uid(),
            for_b: String::new(),
            for_c: String::new(),
        };
        let ct_series = rng.uid();
        let ct_sops = (0..spec.ct_slices).map(|_| rng.uid()).collect();
        let rtstruct = (rng.uid(), rng.uid());
        let plans = (0..spec.plans).map(|_| (rng.uid(), rng.uid())).collect();
        let doses = (0..spec.doses.min(spec.plans))
            .map(|_| (rng.uid(), rng.uid()))
            .collect();
        Plan {
            spec: *spec,
            seed,
            study,
            ct_series,
            ct_sops,
            rtstruct,
            plans,
            doses,
        }
    }

    fn files(&self) -> Vec<File> {
        let mut files: Vec<File> = (0..self.spec.ct_slices).map(File::Ct).collect();
        files.push(File::RtStruct);
        files.extend((0..self.plans.len()).map(File::RtPlan));
        files.extend((0..self.doses.len()).map(File::RtDose));
        files
    }

    fn build(&self, file: File) -> CorpusFile {
        let (name, object) = match file {
            File::Ct(index) => (format!("ct/ct-{:03}.dcm", index + 1), self.ct(index)),
            File::RtStruct => ("rt/rtstruct.dcm".to_owned(), self.rtstruct()),
            File::RtPlan(index) => (format!("rt/rtplan-{}.dcm", index + 1), self.rtplan(index)),
            File::RtDose(index) => (format!("rt/rtdose-{}.dcm", index + 1), self.rtdose(index)),
        };
        CorpusFile {
            name,
            bytes: encode(&object, &EXPLICIT_LE),
        }
    }

    /// The General Patient, Study and Series attributes, and SOP Common,
    /// for the patient.
    fn common(&self, kind: ObjectKind, series: &str, number: u32, sop: &str) -> Vec<Element> {
        let mut elements = common(&self.study, kind, series, number, sop);
        set(&mut elements, t(0x0010_0010, "PN", HNC_PATIENT_NAME));
        set(&mut elements, t(0x0010_0020, "LO", HNC_PATIENT_ID));
        set(&mut elements, t(0x0008_1030, "LO", "HN IMRT"));
        elements
    }

    /// Each CT pixel's width and height, in mm.
    fn pixel_spacing(&self) -> f64 {
        FIELD_OF_VIEW / f64::from(self.spec.image_size.max(1))
    }

    /// The centre of the first pixel, in X and Y, in mm.
    fn first_pixel(&self) -> f64 {
        -FIELD_OF_VIEW / 2.0 + self.pixel_spacing() / 2.0
    }

    /// The distance between slices, in mm.
    fn slice_spacing(&self) -> f64 {
        HNC_CT_SPAN / (self.spec.ct_slices.max(2) - 1) as f64
    }

    /// Slice `index`'s place along the patient, in mm.
    fn slice_z(&self, index: usize) -> f64 {
        FIRST_Z + index as f64 * self.slice_spacing()
    }

    fn ct(&self, index: usize) -> Object {
        let size = self.spec.image_size;
        let spacing = self.pixel_spacing();
        let first = self.first_pixel();
        let z = self.slice_z(index);
        let mut elements = self.common(ObjectKind::Ct, &self.ct_series, 2, &self.ct_sops[index]);
        elements.extend(frame_of_reference(&self.study.for_a));
        let values = (0..usize::from(size) * usize::from(size))
            .map(|at| {
                let (row, column) = (at / usize::from(size), at % usize::from(size));
                let x = first + column as f64 * spacing;
                let y = first + row as f64 * spacing;
                let hu = match phantom_hu(x, y, z) {
                    // The padding is flat, as a scanner writes it.
                    HNC_HU_MIN => HNC_HU_MIN,
                    hu => hu + noise(self.seed, column, row, index),
                };
                // Signed stored values: two's complement in the 16-bit word.
                ((hu.clamp(HNC_HU_MIN, HNC_HU_MAX) - INTERCEPT) as i16) as u16
            })
            .collect();
        elements.extend([
            t(0x0008_0008, "CS", "ORIGINAL\\PRIMARY\\AXIAL"),
            t(0x0008_103E, "LO", HNC_CT_DESCRIPTION),
            t(0x0018_0050, "DS", &ds(self.slice_spacing())),
            t(0x0018_0060, "DS", "120"),
            t(0x0018_5100, "CS", "HFS"),
            t(0x0020_0012, "IS", "1"),
            t(0x0020_0013, "IS", &(index + 1).to_string()),
            t(
                0x0020_0032,
                "DS",
                &format!("{}\\{}\\{}", ds(first), ds(first), ds(z)),
            ),
            t(0x0020_0037, "DS", "1\\0\\0\\0\\1\\0"),
            t(0x0020_1041, "DS", &ds(z)),
            us(0x0028_0002, &[1]),
            t(0x0028_0004, "CS", "MONOCHROME2"),
            us(0x0028_0010, &[size]),
            us(0x0028_0011, &[size]),
            t(
                0x0028_0030,
                "DS",
                &format!("{}\\{}", ds(spacing), ds(spacing)),
            ),
            us(0x0028_0100, &[16]),
            us(0x0028_0101, &[16]),
            us(0x0028_0102, &[15]),
            us(0x0028_0103, &[1]),
            t(0x0028_1050, "DS", "40"),
            t(0x0028_1051, "DS", "400"),
            t(0x0028_1052, "DS", &INTERCEPT.to_string()),
            t(0x0028_1053, "DS", "1"),
            t(0x0028_1054, "LO", "HU"),
            native_pixels(values),
        ]);
        finish(elements)
    }

    fn rtstruct(&self) -> Object {
        let kind = ObjectKind::RtStruct;
        let ct_class = ObjectKind::Ct.sop_class_uid();
        let (series, sop) = &self.rtstruct;
        let mut elements = self.common(kind, series, 3, sop);
        elements.extend(rt_series());
        set(
            &mut elements,
            t(0x0008_0070, "LO", HNC_RTSTRUCT_MANUFACTURER),
        );
        let contour_images = self
            .ct_sops
            .iter()
            .map(|slice| sop_reference(ct_class, slice))
            .collect();
        let mut referenced_study = sop_reference(STUDY_COMPONENT_CLASS, &self.study.study_uid);
        referenced_study.push(seq(
            0x3006_0014,
            vec![vec![
                t(0x0020_000E, "UI", &self.ct_series),
                seq(0x3006_0016, contour_images),
            ]],
        ));
        let names = hnc_roi_names(self.spec.structures);
        let rois = names
            .iter()
            .enumerate()
            .map(|(at, name)| {
                vec![
                    t(0x3006_0022, "IS", &(at + 1).to_string()),
                    t(0x3006_0024, "UI", &self.study.for_a),
                    t(0x3006_0026, "LO", name),
                    t(0x3006_0036, "CS", "AUTOMATIC"),
                ]
            })
            .collect();
        // The tool's order: last ROI first, each found by its number.
        let contours = (0..names.len())
            .rev()
            .map(|at| {
                let items = self
                    .roi_contours(at)
                    .into_iter()
                    .map(|points| {
                        let data: Vec<String> = points
                            .iter()
                            .flat_map(|point| point.iter().map(|v| ds(*v)))
                            .collect();
                        vec![
                            t(0x3006_0042, "CS", "CLOSED_PLANAR"),
                            t(0x3006_0046, "IS", &points.len().to_string()),
                            t(0x3006_0050, "DS", &data.join("\\")),
                        ]
                    })
                    .collect();
                let [r, g, b] = roi_colour(at);
                vec![
                    t(0x3006_002A, "IS", &format!("{r}\\{g}\\{b}")),
                    seq(0x3006_0040, items),
                    t(0x3006_0084, "IS", &(at + 1).to_string()),
                ]
            })
            .collect();
        let observations = (0..names.len())
            .rev()
            .map(|at| {
                let kind = match names[at] {
                    HNC_BODY => "EXTERNAL",
                    "GTV" => "GTV",
                    "CTV_High" => "CTV",
                    name if name.starts_with("PTV") => "PTV",
                    _ => "ORGAN",
                };
                vec![
                    t(0x3006_0082, "IS", &(at + 1).to_string()),
                    t(0x3006_0084, "IS", &(at + 1).to_string()),
                    t(0x3006_00A4, "CS", kind),
                    t(0x3006_00A6, "PN", ""),
                ]
            })
            .collect();
        elements.extend([
            t(0x0008_103E, "LO", HNC_RTSTRUCT_DESCRIPTION),
            t(0x3006_0002, "SH", "Structures"),
            t(0x3006_0008, "DA", crate::objects::DATE),
            t(0x3006_0009, "TM", crate::objects::TIME),
            seq(
                0x3006_0010,
                vec![vec![
                    t(0x0020_0052, "UI", &self.study.for_a),
                    seq(0x3006_0012, vec![referenced_study]),
                ]],
            ),
            seq(0x3006_0020, rois),
            seq(0x3006_0039, contours),
            seq(0x3006_0080, observations),
        ]);
        finish(elements)
    }

    /// The contours of ROI `at`, each its points in LPS mm: the body's
    /// outline on every slice it is in, or another ROI's small circle on
    /// the slices of its few centimetres.
    fn roi_contours(&self, at: usize) -> Vec<Vec<[f64; 3]>> {
        let slices = 0..self.spec.ct_slices;
        if at == 0 {
            return slices
                .filter_map(|index| {
                    let z = self.slice_z(index);
                    let (a, b) = body_axes(z)?;
                    // Just inside the skin, so it lies on the body.
                    Some(circle(0.0, 0.0, a * 0.98, b * 0.98, z, 32))
                })
                .collect();
        }
        let (x, y, z0, radius) = organ_place(at);
        slices
            .map(|index| self.slice_z(index))
            .filter(|z| (z - z0).abs() <= 15.0)
            .map(|z| circle(x, y, radius, radius, z, 12))
            .collect()
    }

    fn rtplan(&self, index: usize) -> Object {
        let kind = ObjectKind::RtPlan;
        let (series, sop) = &self.plans[index];
        let mut elements = self.common(kind, series, 10 + index as u32, sop);
        elements.extend(rt_series());
        elements.extend(frame_of_reference(&self.study.for_a));
        let count = [7, 9, 5][index % 3];
        let [x, y, z] = HNC_ISOCENTRE;
        let isocentre = format!("{}\\{}\\{}", ds(x), ds(y), ds(z));
        let jaws = |positions: bool| -> Vec<Vec<Element>> {
            [("ASYMX", "-50\\50"), ("ASYMY", "-60\\60")]
                .iter()
                .map(|(device, at)| {
                    let mut jaw = vec![t(0x300A_00B8, "CS", device)];
                    if positions {
                        jaw.push(t(0x300A_011C, "DS", at));
                    } else {
                        jaw.push(t(0x300A_00BC, "IS", "1"));
                    }
                    jaw
                })
                .collect()
        };
        let beams = (0..count)
            .map(|beam| {
                let gantry = ds((beam as f64 * 360.0 / count as f64).round());
                let points = vec![
                    vec![
                        t(0x300A_0112, "IS", "0"),
                        t(0x300A_0114, "DS", "6"),
                        seq(0x300A_011A, jaws(true)),
                        t(0x300A_011E, "DS", &gantry),
                        t(0x300A_011F, "CS", "NONE"),
                        t(0x300A_0120, "DS", "0"),
                        t(0x300A_0121, "CS", "NONE"),
                        t(0x300A_0122, "DS", "0"),
                        t(0x300A_0123, "CS", "NONE"),
                        t(0x300A_012C, "DS", &isocentre),
                        t(0x300A_0134, "DS", "0"),
                    ],
                    vec![t(0x300A_0112, "IS", "1"), t(0x300A_0134, "DS", "1")],
                ];
                vec![
                    t(0x300A_00B2, "SH", "SYNLINAC"),
                    t(0x300A_00B3, "CS", "MU"),
                    t(0x300A_00B4, "DS", "1000"),
                    seq(0x300A_00B6, jaws(false)),
                    t(0x300A_00C0, "IS", &(beam + 1).to_string()),
                    t(0x300A_00C2, "LO", &format!("G{gantry}")),
                    t(0x300A_00C4, "CS", "STATIC"),
                    t(0x300A_00C6, "CS", "PHOTON"),
                    t(0x300A_00CE, "CS", "TREATMENT"),
                    t(0x300A_00D0, "IS", "0"),
                    t(0x300A_00E0, "IS", "0"),
                    t(0x300A_00ED, "IS", "0"),
                    t(0x300A_00F0, "IS", "0"),
                    t(0x300A_010E, "DS", "1"),
                    t(0x300A_0110, "IS", "2"),
                    seq(0x300A_0111, points),
                    t(0x300C_006A, "IS", "1"),
                ]
            })
            .collect();
        let referenced_beams = (0..count)
            .map(|beam| {
                vec![
                    t(0x300A_0086, "DS", "120"),
                    t(0x300C_0006, "IS", &(beam + 1).to_string()),
                ]
            })
            .collect();
        elements.extend([
            t(0x0008_103E, "LO", &format!("IMRT plan {}", index + 1)),
            t(0x300A_0002, "SH", &format!("HN_IMRT_{}", index + 1)),
            t(0x300A_0006, "DA", crate::objects::DATE),
            t(0x300A_0007, "TM", crate::objects::TIME),
            t(0x300A_000C, "CS", "PATIENT"),
            seq(
                0x300A_0010,
                vec![vec![
                    t(0x300A_0012, "IS", "1"),
                    t(0x300A_0014, "CS", "SITE"),
                    t(0x300A_0020, "CS", "TARGET"),
                    t(0x300A_0026, "DS", &ds(HNC_PRESCRIPTION)),
                ]],
            ),
            seq(
                0x300A_0070,
                vec![vec![
                    t(0x300A_0071, "IS", "1"),
                    t(0x300A_0078, "IS", "35"),
                    t(0x300A_0080, "IS", &count.to_string()),
                    t(0x300A_00A0, "IS", "0"),
                    seq(0x300C_0004, referenced_beams),
                ]],
            ),
            seq(0x300A_00B0, beams),
            seq(
                0x300A_0180,
                vec![vec![t(0x0018_5100, "CS", "HFS"), t(0x300A_0182, "IS", "1")]],
            ),
            seq(
                0x300C_0060,
                vec![sop_reference(
                    ObjectKind::RtStruct.sop_class_uid(),
                    &self.rtstruct.1,
                )],
            ),
        ]);
        finish(elements)
    }

    fn rtdose(&self, index: usize) -> Object {
        let kind = ObjectKind::RtDose;
        let (series, sop) = &self.doses[index];
        let mut elements = self.common(kind, series, 20 + index as u32, sop);
        elements.extend(rt_series());
        elements.extend(frame_of_reference(&self.study.for_a));
        let (size, frames, spacing) = DOSE_GRID;
        let half = f64::from(size - 1) * spacing / 2.0;
        let [cx, cy, cz] = HNC_ISOCENTRE;
        let origin = [
            cx - half,
            cy - half,
            cz - (frames - 1) as f64 * spacing / 2.0,
        ];
        let peak = HNC_PRESCRIPTION * (1.0 - 0.1 * index as f64);
        let mut values = Vec::with_capacity(usize::from(size) * usize::from(size) * frames);
        for frame in 0..frames {
            for row in 0..usize::from(size) {
                for column in 0..usize::from(size) {
                    let d = [
                        origin[0] + column as f64 * spacing - cx,
                        origin[1] + row as f64 * spacing - cy,
                        origin[2] + frame as f64 * spacing - cz,
                    ];
                    let r2 = d.iter().map(|v| v * v).sum::<f64>();
                    let gy = peak * (-r2 / (2.0 * 35.0 * 35.0)).exp();
                    values.push((gy / DOSE_SCALING).round() as u16);
                }
            }
        }
        let offsets: Vec<String> = (0..frames).map(|f| ds(f as f64 * spacing)).collect();
        let (_, plan) = &self.plans[index];
        elements.extend([
            t(0x0008_103E, "LO", &format!("Dose of plan {}", index + 1)),
            t(0x0020_0013, "IS", "1"),
            t(
                0x0020_0032,
                "DS",
                &format!("{}\\{}\\{}", ds(origin[0]), ds(origin[1]), ds(origin[2])),
            ),
            t(0x0020_0037, "DS", "1\\0\\0\\0\\1\\0"),
            us(0x0028_0002, &[1]),
            t(0x0028_0004, "CS", "MONOCHROME2"),
            t(0x0028_0008, "IS", &frames.to_string()),
            Element {
                tag: 0x0028_0009,
                vr: "AT",
                value: Value::Tags(vec![0x3004_000C]),
            },
            us(0x0028_0010, &[size]),
            us(0x0028_0011, &[size]),
            t(
                0x0028_0030,
                "DS",
                &format!("{}\\{}", ds(spacing), ds(spacing)),
            ),
            us(0x0028_0100, &[16]),
            us(0x0028_0101, &[16]),
            us(0x0028_0102, &[15]),
            us(0x0028_0103, &[0]),
            t(0x3004_0002, "CS", "GY"),
            t(0x3004_0004, "CS", "PHYSICAL"),
            t(0x3004_000A, "CS", "PLAN"),
            t(0x3004_000C, "DS", &offsets.join("\\")),
            t(0x3004_000E, "DS", &ds(DOSE_SCALING)),
            seq(
                0x300C_0002,
                vec![sop_reference(ObjectKind::RtPlan.sop_class_uid(), plan)],
            ),
            native_pixels(values),
        ]);
        finish(elements)
    }
}

/// Puts `element` in `elements`, in place of one with its tag.
fn set(elements: &mut Vec<Element>, element: Element) {
    match elements.iter_mut().find(|e| e.tag == element.tag) {
        Some(old) => *old = element,
        None => elements.push(element),
    }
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

/// The body's half-widths across (X) and front to back (Y) at `z`, in mm;
/// `None` above the head. Shoulders, then the neck, the head, and the
/// crown's dome.
fn body_axes(z: f64) -> Option<(f64, f64)> {
    match z {
        z if z < -150.0 => Some((185.0, 110.0)),
        z if z < -60.0 => Some((60.0, 65.0)),
        z if z < 80.0 => Some((78.0, 98.0)),
        z if z < 165.0 => {
            let s = (1.0 - ((z - 80.0) / 85.0).powi(2)).max(0.0).sqrt();
            (s > 0.05).then_some((78.0 * s, 98.0 * s))
        }
        _ => None,
    }
}

/// The HU of the phantom at `x`, `y`, `z` in LPS mm, before noise: see the
/// module description.
fn phantom_hu(x: f64, y: f64, z: f64) -> i32 {
    // Outside the scanner's reconstruction circle.
    if x * x + y * y > (FIELD_OF_VIEW / 2.0).powi(2) {
        return HNC_HU_MIN;
    }
    let Some((a, b)) = body_axes(z) else {
        return -1000;
    };
    let r = ((x / a).powi(2) + (y / b).powi(2)).sqrt();
    if r >= 1.0 {
        return -1000;
    }
    // A dental filling, in front, at the teeth.
    if (-40.0..-30.0).contains(&z) && (x * x + (y + 72.0).powi(2)) < 36.0 {
        return HNC_HU_MAX;
    }
    if z >= -60.0 {
        // The skull, a ring under the skin.
        if (0.86..0.95).contains(&r) {
            return 1100 + (300.0 * (1.0 - (r - 0.905).abs() / 0.045)) as i32;
        }
        // A sinus, behind the nose.
        if (0.0..40.0).contains(&z) && x * x + (y + 55.0).powi(2) < 400.0 {
            return -950;
        }
        return 35;
    }
    // The spine, behind the airway.
    if x * x + (y - 25.0).powi(2) < 196.0 {
        return 700;
    }
    // The airway.
    if x * x + (y + 15.0).powi(2) < 64.0 && z > -150.0 {
        return -980;
    }
    20
}

/// A little noise, −12 to 12 HU, the same for the same pixel and seed.
fn noise(seed: u64, column: usize, row: usize, slice: usize) -> i32 {
    let mut h = seed
        ^ (column as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (row as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (slice as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    (h % 25) as i32 - 12
}

/// The place of ROI `at` (not the body): its centre's X, Y and Z and its
/// radius, in mm, inside the head and neck.
fn organ_place(at: usize) -> (f64, f64, f64, f64) {
    let angle = at as f64 * 2.399_963; // the golden angle, in radians
    let reach = 15.0 + (at % 5) as f64 * 9.0;
    let z = -100.0 + ((at * 37) % 220) as f64;
    let radius = 4.0 + (at % 4) as f64 * 2.0;
    (reach * angle.cos(), reach * angle.sin(), z, radius)
}

/// ROI `at`'s display colour.
fn roi_colour(at: usize) -> [u8; 3] {
    if at == 0 {
        return [0, 255, 0];
    }
    let hue = (at * 47 % 360) as f64;
    let channel = |shift: f64| {
        let h = ((hue + shift) % 360.0) / 60.0;
        let v = (1.0 - (h % 2.0 - 1.0).abs()).clamp(0.0, 1.0);
        (80.0 + 175.0 * v) as u8
    };
    [channel(0.0), channel(120.0), channel(240.0)]
}

/// `points` points on the ellipse of half-widths `a`, `b` about `x`, `y`,
/// on the plane `z`.
fn circle(x: f64, y: f64, a: f64, b: f64, z: f64, points: usize) -> Vec<[f64; 3]> {
    (0..points)
        .map(|i| {
            let t = i as f64 / points as f64 * std::f64::consts::TAU;
            [
                ((x + a * t.cos()) * 100.0).round() / 100.0,
                ((y + b * t.sin()) * 100.0).round() / 100.0,
                z,
            ]
        })
        .collect()
}

/// The files of an HNC_001-shaped patient, built one at a time: see
/// [`hnc_session`]. Use it to write the full-size patient, about 92 MB of
/// CT, without holding it all in memory.
pub fn hnc_session_files(seed: u64, spec: &HncSpec) -> impl Iterator<Item = CorpusFile> {
    let plan = Plan::new(seed, spec);
    plan.files().into_iter().map(move |file| plan.build(file))
}

/// An HNC_001-shaped patient from `seed`, shaped by `spec`: see the module
/// description. Write it with [`crate::write_files`].
pub fn hnc_session(seed: u64, spec: &HncSpec) -> Vec<CorpusFile> {
    hnc_session_files(seed, spec).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_SEED;
    use sigiledit_dicom::{DataSet, DicomFile, LoadMode, Value as DicomValue, parse_bytes};

    fn parse(file: &CorpusFile) -> DicomFile {
        parse_bytes(&file.bytes, LoadMode::Full).unwrap_or_else(|e| panic!("{}: {e}", file.name))
    }

    fn text(data_set: &DataSet, tag: u32) -> String {
        match &data_set.get(tag).map(|e| &e.value) {
            Some(DicomValue::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
            _ => String::new(),
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_bytes_and_another_seed_other_uids() {
        let a = hnc_session(DEFAULT_SEED, &HncSpec::QUICK);
        let b = hnc_session(DEFAULT_SEED, &HncSpec::QUICK);
        assert_eq!(a, b, "byte-identical");
        let c = hnc_session(DEFAULT_SEED + 1, &HncSpec::QUICK);
        assert_eq!(a.len(), c.len());
        assert_ne!(a[0].bytes, c[0].bytes, "another seed, other UIDs and noise");
    }

    #[test]
    fn it_has_the_counts_of_hnc_001() {
        let spec = HncSpec::QUICK;
        let files = hnc_session(DEFAULT_SEED, &spec);
        assert_eq!(files.len(), spec.file_count());
        let kinds = |stem: &str| files.iter().filter(|f| f.name.contains(stem)).count();
        assert_eq!(kinds("ct/ct-"), spec.ct_slices);
        assert_eq!(kinds("rt/rtstruct"), 1);
        assert_eq!(kinds("rt/rtplan-"), 3);
        assert_eq!(kinds("rt/rtdose-"), 3);
        // Every name is distinct ignoring case, for Windows and macOS.
        let names: std::collections::BTreeSet<String> =
            files.iter().map(|f| f.name.to_lowercase()).collect();
        assert_eq!(names.len(), files.len());

        let rtstruct = files.iter().find(|f| f.name == "rt/rtstruct.dcm").unwrap();
        let rtstruct = parse(rtstruct);
        assert_eq!(text(&rtstruct.body, 0x0008_103E), HNC_RTSTRUCT_DESCRIPTION);
        let Some(DicomValue::Sequence(rois)) = rtstruct.body.get(0x3006_0020).map(|e| &e.value)
        else {
            panic!("Structure Set ROI Sequence");
        };
        assert_eq!(rois.items.len(), 49);
        assert_eq!(text(&rois.items[0].data_set, 0x3006_0026), HNC_BODY);
        assert_eq!(HncSpec::FULL.ct_slices, 176);
        assert_eq!(HncSpec::FULL.image_size, 512);
        assert_eq!(HncSpec::FULL.file_count(), 176 + 1 + 3 + 3);

        // One Frame of Reference for all.
        let frame = text(&parse(&files[0]).body, 0x0020_0052);
        assert!(!frame.is_empty());
        for file in files
            .iter()
            .filter(|f| f.name.contains("rtplan") || f.name.contains("rtdose"))
        {
            assert_eq!(text(&parse(file).body, 0x0020_0052), frame, "{}", file.name);
        }
    }

    #[test]
    fn the_ct_spans_the_hu_of_hnc_001_and_has_a_head_in_it() {
        let spec = HncSpec::QUICK;
        let plan = Plan::new(DEFAULT_SEED, &spec);
        let (mut min, mut max) = (i32::MAX, i32::MIN);
        for index in 0..spec.ct_slices {
            let object = plan.ct(index);
            let Some(Value::Words(words)) = object.get(0x7FE0_0010).map(|e| &e.value) else {
                panic!("pixel data");
            };
            for &word in words {
                let hu = i32::from(word as i16) + INTERCEPT;
                min = min.min(hu);
                max = max.max(hu);
            }
        }
        assert_eq!((min, max), (HNC_HU_MIN, HNC_HU_MAX));
        // The middle of the head is soft tissue; its edge bone.
        assert_eq!(phantom_hu(0.0, 0.0, 30.0), 35);
        assert!(phantom_hu(0.0, 98.0 * 0.9, 30.0) > 1000);
        assert_eq!(phantom_hu(0.0, 0.0, 200.0), -1000, "above the head: air");
    }
}
