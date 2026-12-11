// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A synthetic treatment session for opening files (requirements 2.1 and
//! 2.6), and the containers it is opened from: zip archives and a DICOMDIR.
//!
//! [`session`] builds one patient as a radiotherapy department holds it: a
//! planning CT, a series of CBCTs, and RT Structure Sets, Plans and Doses
//! that reference them, in subfolders `ct/`, `cbct-NN/` and `rt/`. Every
//! file is Explicit VR Little Endian and every image has constant pixel
//! values, so even [`SessionSpec::TYPICAL`]'s 2,500 files are quick to make.
//! The same seed gives the same bytes. Each RT Plan holds the corpus RT
//! Plan's fixed beams and control points, with Gantry Angles
//! [`GANTRY_ANGLES`](crate::GANTRY_ANGLES), for filtering the tag tree
//! (3.3).

use std::io::{self, Cursor, Write};
use std::path::Path;

use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Element, LengthForm, Object, Value, encode, encode_with_media};
use crate::objects::{
    ObjectKind, PATIENT_ID, PATIENT_NAME, STUDY_COMPONENT_CLASS, Study, beam_sequence, common,
    finish, frame_of_reference, image_plane, native_pixels, rt_series, seq, sop_reference, t, us,
};
use crate::rng::Rng;

/// The SOP class of a DICOMDIR: Media Storage Directory Storage.
pub const DICOMDIR_CLASS_UID: &str = "1.2.840.10008.1.3.10";

/// The File-set ID a generated DICOMDIR carries.
pub const FILE_SET_ID: &str = "SIGIL_SESSION";

/// The name of the zip a [`nested_zip`] holds.
pub const INNER_ZIP_NAME: &str = "inner.zip";

/// The shape of a generated session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    /// Slices of the planning CT.
    pub ct_slices: usize,
    /// CBCT series, one per fraction imaged.
    pub cbct_series: usize,
    /// Slices of each CBCT.
    pub cbct_slices: usize,
    /// RT Structure Sets, on the planning CT.
    pub rtstructs: usize,
    /// RT Plans, each on a structure set.
    pub rtplans: usize,
    /// RT Doses, each of a plan.
    pub rtdoses: usize,
    /// Rows and Columns of every image and dose grid.
    pub image_size: u16,
}

impl SessionSpec {
    /// A few small files, for the pull-request tests.
    pub const SMALL: SessionSpec = SessionSpec {
        ct_slices: 3,
        cbct_series: 2,
        cbct_slices: 2,
        rtstructs: 1,
        rtplans: 1,
        rtdoses: 1,
        image_size: 16,
    };

    /// A typical session (requirement 2.6): a 180-slice planning CT, 12
    /// CBCTs of 191 slices, 10 structure sets, 6 plans and 12 doses, 2,500
    /// files of 512 × 512 images.
    pub const TYPICAL: SessionSpec = SessionSpec {
        ct_slices: 180,
        cbct_series: 12,
        cbct_slices: 191,
        rtstructs: 10,
        rtplans: 6,
        rtdoses: 12,
        image_size: 512,
    };

    /// The pilot gate's planning CT (SE-74, requirement 1.15): 300 slices
    /// of 512 × 512 images, 512 × 512 × 300, with one structure set, plan
    /// and dose on it and no CBCT, for timing a reformat drag, the frame
    /// rate and a pan with the dose shown.
    pub const PILOT_CT: SessionSpec = SessionSpec {
        ct_slices: 300,
        cbct_series: 0,
        cbct_slices: 0,
        rtstructs: 1,
        rtplans: 1,
        rtdoses: 1,
        image_size: 512,
    };

    /// How many files the session has.
    pub fn file_count(&self) -> usize {
        self.ct_slices
            + self.cbct_series * self.cbct_slices
            + self.rtstructs
            + self.rtplans
            + self.rtdoses
    }
}

/// One file of the session, with its identifiers drawn but not built.
enum Planned {
    Ct {
        index: usize,
        sop: String,
    },
    Cbct {
        series: usize,
        index: usize,
        sop: String,
    },
    RtStruct {
        index: usize,
        series: String,
        sop: String,
    },
    RtPlan {
        index: usize,
        series: String,
        sop: String,
        rtstruct: usize,
    },
    RtDose {
        index: usize,
        series: String,
        sop: String,
        rtplan: usize,
    },
}

/// The identifiers of a session, drawn from its seed in a fixed order.
struct Plan {
    spec: SessionSpec,
    study: Study,
    ct_series: String,
    cbct_series: Vec<String>,
    cbct_frames: Vec<String>,
    ct_sops: Vec<String>,
    rtstruct_sops: Vec<String>,
    rtplan_sops: Vec<String>,
    files: Vec<Planned>,
}

impl Plan {
    fn new(seed: u64, spec: &SessionSpec) -> Self {
        let mut rng = Rng::new(seed);
        let study = Study {
            study_uid: rng.uid(),
            for_a: rng.uid(),
            for_b: String::new(),
            for_c: String::new(),
        };
        let ct_series = rng.uid();
        let ct_sops: Vec<String> = (0..spec.ct_slices).map(|_| rng.uid()).collect();
        let mut files: Vec<Planned> = ct_sops
            .iter()
            .enumerate()
            .map(|(index, sop)| Planned::Ct {
                index,
                sop: sop.clone(),
            })
            .collect();
        let mut cbct_series = Vec::new();
        let mut cbct_frames = Vec::new();
        for series in 0..spec.cbct_series {
            cbct_series.push(rng.uid());
            cbct_frames.push(rng.uid());
            for index in 0..spec.cbct_slices {
                files.push(Planned::Cbct {
                    series,
                    index,
                    sop: rng.uid(),
                });
            }
        }
        let mut rtstruct_sops = Vec::new();
        for index in 0..spec.rtstructs {
            let (series, sop) = (rng.uid(), rng.uid());
            rtstruct_sops.push(sop.clone());
            files.push(Planned::RtStruct { index, series, sop });
        }
        let mut rtplan_sops = Vec::new();
        for index in 0..spec.rtplans {
            let (series, sop) = (rng.uid(), rng.uid());
            rtplan_sops.push(sop.clone());
            files.push(Planned::RtPlan {
                index,
                series,
                sop,
                rtstruct: index % spec.rtstructs.max(1),
            });
        }
        for index in 0..spec.rtdoses {
            files.push(Planned::RtDose {
                index,
                series: rng.uid(),
                sop: rng.uid(),
                rtplan: index % spec.rtplans.max(1),
            });
        }
        Plan {
            spec: *spec,
            study,
            ct_series,
            cbct_series,
            cbct_frames,
            ct_sops,
            rtstruct_sops,
            rtplan_sops,
            files,
        }
    }

    /// The Image Pixel attributes of one monochrome frame of the session's
    /// size, and its constant pixels.
    fn pixels(&self, value: u16, frames: usize) -> Vec<Element> {
        let size = self.spec.image_size;
        let count = usize::from(size) * usize::from(size) * frames;
        vec![
            us(0x0028_0002, &[1]),
            t(0x0028_0004, "CS", "MONOCHROME2"),
            us(0x0028_0010, &[size]),
            us(0x0028_0011, &[size]),
            us(0x0028_0100, &[16]),
            us(0x0028_0101, &[16]),
            us(0x0028_0102, &[15]),
            us(0x0028_0103, &[0]),
            native_pixels(vec![value; count]),
        ]
    }

    /// One CT image slice: the planning CT's or a CBCT's.
    #[allow(clippy::too_many_arguments)]
    fn ct_image(
        &self,
        series: &str,
        series_number: u32,
        description: &str,
        frame_of_reference_uid: &str,
        index: usize,
        sop: &str,
    ) -> Object {
        let mut elements = common(&self.study, ObjectKind::Ct, series, series_number, sop);
        elements.extend(frame_of_reference(frame_of_reference_uid));
        elements.extend(image_plane(index as u32 * 2));
        elements.extend(self.pixels(1000, 1));
        elements.extend([
            t(0x0008_0008, "CS", "ORIGINAL\\PRIMARY\\AXIAL"),
            t(0x0008_103E, "LO", description),
            t(0x0018_0060, "DS", "120"),
            t(0x0020_0012, "IS", "1"),
            t(0x0020_0013, "IS", &(index + 1).to_string()),
            t(0x0028_1052, "DS", "-1024"),
            t(0x0028_1053, "DS", "1"),
        ]);
        finish(elements)
    }

    /// An RT Structure Set on the planning CT, with one ROI.
    fn rtstruct(&self, index: usize, series: &str, sop: &str) -> Object {
        let kind = ObjectKind::RtStruct;
        let ct_class = ObjectKind::Ct.sop_class_uid();
        let mut elements = common(&self.study, kind, series, 100 + index as u32, sop);
        elements.extend(rt_series());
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
        let first_slice = self.ct_sops.first().map(String::as_str).unwrap_or_default();
        elements.extend([
            t(0x3006_0002, "SH", &format!("SESSION{:02}", index + 1)),
            t(0x3006_0008, "DA", crate::objects::DATE),
            t(0x3006_0009, "TM", crate::objects::TIME),
            seq(
                0x3006_0010,
                vec![vec![
                    t(0x0020_0052, "UI", &self.study.for_a),
                    seq(0x3006_0012, vec![referenced_study]),
                ]],
            ),
            seq(
                0x3006_0020,
                vec![vec![
                    t(0x3006_0022, "IS", "1"),
                    t(0x3006_0024, "UI", &self.study.for_a),
                    t(0x3006_0026, "LO", "PTV"),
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
                            seq(0x3006_0016, vec![sop_reference(ct_class, first_slice)]),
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
                    t(0x3006_00A4, "CS", "PTV"),
                    t(0x3006_00A6, "PN", ""),
                ]],
            ),
        ]);
        finish(elements)
    }

    /// An RT Plan on a structure set, with the fixed beams of
    /// [`beam_sequence`].
    fn rtplan(&self, index: usize, series: &str, sop: &str, rtstruct: usize) -> Object {
        let kind = ObjectKind::RtPlan;
        let mut elements = common(&self.study, kind, series, 200 + index as u32, sop);
        elements.extend(rt_series());
        let structure_set = self
            .rtstruct_sops
            .get(rtstruct)
            .map(String::as_str)
            .unwrap_or_default();
        elements.extend([
            t(0x300A_0002, "SH", &format!("PLAN{:02}", index + 1)),
            t(0x300A_0006, "DA", crate::objects::DATE),
            t(0x300A_0007, "TM", crate::objects::TIME),
            t(0x300A_000C, "CS", "PATIENT"),
            beam_sequence(),
            seq(
                0x300C_0060,
                vec![sop_reference(
                    ObjectKind::RtStruct.sop_class_uid(),
                    structure_set,
                )],
            ),
        ]);
        finish(elements)
    }

    /// An RT Dose of a plan: one dose plane on the planning CT's frame of
    /// reference.
    fn rtdose(&self, index: usize, series: &str, sop: &str, rtplan: usize) -> Object {
        let kind = ObjectKind::RtDose;
        let mut elements = common(&self.study, kind, series, 300 + index as u32, sop);
        elements.extend(rt_series());
        elements.extend(frame_of_reference(&self.study.for_a));
        elements.extend(image_plane(0));
        elements.extend(self.pixels(100, 1));
        let plan = self
            .rtplan_sops
            .get(rtplan)
            .map(String::as_str)
            .unwrap_or_default();
        elements.extend([
            t(0x0020_0013, "IS", "1"),
            t(0x0028_0008, "IS", "1"),
            Element {
                tag: 0x0028_0009,
                vr: "AT",
                value: Value::Tags(vec![0x3004_000C]),
            },
            t(0x3004_0002, "CS", "GY"),
            t(0x3004_0004, "CS", "PHYSICAL"),
            t(0x3004_000A, "CS", "PLAN"),
            t(0x3004_000C, "DS", "0"),
            t(0x3004_000E, "DS", "0.0001"),
            seq(
                0x300C_0002,
                vec![sop_reference(ObjectKind::RtPlan.sop_class_uid(), plan)],
            ),
        ]);
        finish(elements)
    }

    /// The file `planned`, built and encoded.
    fn build(&self, planned: &Planned) -> CorpusFile {
        let (name, object) = self.object(planned);
        CorpusFile {
            name,
            bytes: encode(&object, &EXPLICIT_LE),
        }
    }

    /// The file `planned`, built but not encoded: its name in the session
    /// and its object, so a caller can change the object first.
    fn object(&self, planned: &Planned) -> (String, Object) {
        match planned {
            Planned::Ct { index, sop } => (
                format!("ct/ct-{:03}.dcm", index + 1),
                self.ct_image(&self.ct_series, 1, "CT-Sim", &self.study.for_a, *index, sop),
            ),
            Planned::Cbct { series, index, sop } => (
                format!("cbct-{:02}/cbct-{:03}.dcm", series + 1, index + 1),
                self.ct_image(
                    &self.cbct_series[*series],
                    10 + *series as u32,
                    &format!("CBCT Fx{}", series + 1),
                    &self.cbct_frames[*series],
                    *index,
                    sop,
                ),
            ),
            Planned::RtStruct { index, series, sop } => (
                format!("rt/rtstruct-{:02}.dcm", index + 1),
                self.rtstruct(*index, series, sop),
            ),
            Planned::RtPlan {
                index,
                series,
                sop,
                rtstruct,
            } => (
                format!("rt/rtplan-{:02}.dcm", index + 1),
                self.rtplan(*index, series, sop, *rtstruct),
            ),
            Planned::RtDose {
                index,
                series,
                sop,
                rtplan,
            } => (
                format!("rt/rtdose-{:02}.dcm", index + 1),
                self.rtdose(*index, series, sop, *rtplan),
            ),
        }
    }
}

/// The files of a session, built one at a time: see [`session`]. Use it to
/// write a large session without holding it all in memory.
pub fn session_files(seed: u64, spec: &SessionSpec) -> impl Iterator<Item = CorpusFile> {
    let plan = Plan::new(seed, spec);
    (0..plan.files.len()).map(move |index| plan.build(&plan.files[index]))
}

/// The objects of a session, built but not encoded, each with its name:
/// see [`session`]. For [`crate::patient_session`], which changes them
/// before encoding.
pub(crate) fn session_objects(
    seed: u64,
    spec: &SessionSpec,
) -> impl Iterator<Item = (String, Object)> {
    let plan = Plan::new(seed, spec);
    (0..plan.files.len()).map(move |index| plan.object(&plan.files[index]))
}

/// One synthetic patient's session from `seed`, shaped by `spec`: the
/// planning CT (`ct/`), the CBCTs (`cbct-01/` …, each its own series and
/// frame of reference, as CT Image Storage), then the structure sets,
/// plans and doses (`rt/`). Structure sets reference the CT; plans a
/// structure set; doses a plan. Every file is a Part 10 file in Explicit
/// VR Little Endian, of the corpus's synthetic patient.
pub fn session(seed: u64, spec: &SessionSpec) -> Vec<CorpusFile> {
    session_files(seed, spec).collect()
}

/// Writes `files` under `dir`, creating the folders they need. Returns how
/// many were written.
pub fn write_files(files: impl IntoIterator<Item = CorpusFile>, dir: &Path) -> io::Result<usize> {
    let mut count = 0;
    for file in files {
        let path = file
            .name
            .split('/')
            .fold(dir.to_path_buf(), |path, part| path.join(part));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &file.bytes)?;
        count += 1;
    }
    Ok(count)
}

/// A zip archive of `files`, each under its name. Entries alternate stored
/// and deflated, so both are read.
pub fn zip_of(files: &[CorpusFile]) -> Vec<u8> {
    let entries: Vec<(&str, &[u8])> = files
        .iter()
        .map(|f| (f.name.as_str(), f.bytes.as_slice()))
        .collect();
    zip_entries(&entries)
}

/// A zip archive of `outer`, and of one more entry, [`INNER_ZIP_NAME`],
/// that is itself a zip of `inner`.
pub fn nested_zip(outer: &[CorpusFile], inner: &[CorpusFile]) -> Vec<u8> {
    let inner = zip_of(inner);
    let mut entries: Vec<(&str, &[u8])> = outer
        .iter()
        .map(|f| (f.name.as_str(), f.bytes.as_slice()))
        .collect();
    entries.push((INNER_ZIP_NAME, &inner));
    zip_entries(&entries)
}

fn zip_entries(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (index, (name, bytes)) in entries.iter().enumerate() {
        let method = if index % 2 == 0 {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(method),
        )
        .expect("an in-memory zip entry starts");
        zip.write_all(bytes).expect("an in-memory zip entry writes");
    }
    zip.finish()
        .expect("an in-memory zip finishes")
        .into_inner()
}

/// What a DICOMDIR record needs of one file, read from its bytes.
#[derive(Default)]
struct Summary {
    class_uid: String,
    instance_uid: String,
    transfer_syntax: String,
    study_uid: String,
    series_uid: String,
    modality: String,
}

/// Reads the File Meta Information of a Part 10 file, and when its body is
/// Explicit VR Little Endian, the top-level attributes before the first
/// undefined length.
fn summarize(bytes: &[u8]) -> Summary {
    let mut summary = Summary::default();
    let mut at = 132;
    let mut in_body = false;
    while at + 8 <= bytes.len() {
        let word = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let tag = u32::from(word(at)) << 16 | u32::from(word(at + 2));
        if tag >> 16 != 0x0002 {
            if summary.transfer_syntax != EXPLICIT_LE.transfer_syntax {
                break;
            }
            in_body = true;
        }
        let vr = &bytes[at + 4..at + 6];
        let long = [
            b"OB", b"OD", b"OF", b"OL", b"OV", b"OW", b"SQ", b"SV", b"UC", b"UN", b"UR", b"UT",
            b"UV",
        ]
        .iter()
        .any(|long| long.as_slice() == vr);
        let (len, value_at) = if long {
            if at + 12 > bytes.len() {
                break;
            }
            let len = u32::from_le_bytes(bytes[at + 8..at + 12].try_into().unwrap());
            (len, at + 12)
        } else {
            (u32::from(word(at + 6)), at + 8)
        };
        if len == u32::MAX || value_at + len as usize > bytes.len() {
            break;
        }
        let value = || {
            String::from_utf8_lossy(&bytes[value_at..value_at + len as usize])
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned()
        };
        match (in_body, tag) {
            (false, 0x0002_0002) => summary.class_uid = value(),
            (false, 0x0002_0003) => summary.instance_uid = value(),
            (false, 0x0002_0010) => summary.transfer_syntax = value(),
            (true, 0x0008_0060) => summary.modality = value(),
            (true, 0x0020_000D) => summary.study_uid = value(),
            (true, 0x0020_000E) => summary.series_uid = value(),
            _ => {}
        }
        at = value_at + len as usize;
    }
    summary
}

/// A UID under `2.25.` made from `text`, so a DICOMDIR of the same files
/// always has the same UID.
fn derived_uid(text: &str) -> String {
    let fnv = |basis: u64| {
        text.bytes().fold(basis, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
        })
    };
    let n = u128::from(fnv(0xCBF2_9CE4_8422_2325)) << 64 | u128::from(fnv(0x8422_2325_CBF2_9CE4));
    format!("2.25.{}", n.max(1))
}

/// A directory record: the record keys every record has, then `keys`.
fn record(record_type: &str, keys: Vec<Element>) -> Vec<Element> {
    let ul = |tag, value| Element {
        tag,
        vr: "UL",
        value: Value::U32(vec![value]),
    };
    let mut elements = vec![
        ul(0x0004_1400, 0),
        us(0x0004_1410, &[0xFFFF]),
        ul(0x0004_1420, 0),
        t(0x0004_1430, "CS", record_type),
    ];
    elements.extend(keys);
    elements
}

/// A DICOMDIR (PS3.10 §8, PS3.3 F.5) for the file-set `files`, named
/// `DICOMDIR`, which belongs in the folder that holds them. Explicit VR
/// Little Endian, Media Storage Directory Storage, File-set ID
/// [`FILE_SET_ID`].
///
/// It has one PATIENT record, the corpus's synthetic patient, then a STUDY
/// record per study, a SERIES record per series and an IMAGE record per
/// file, each IMAGE record with the file's name as its Referenced File ID
/// (`/` written `\`) and the SOP class, instance and transfer syntax from
/// its meta group. Each name in `missing` adds an IMAGE record for a file
/// that is not in `files`. The records are in file order. Every offset is
/// 0: they are not meaningful, and readers that follow the records in order
/// do not need them.
pub fn dicomdir(files: &[CorpusFile], missing: &[&str]) -> CorpusFile {
    let mut records = vec![record(
        "PATIENT",
        vec![
            t(0x0010_0010, "PN", PATIENT_NAME),
            t(0x0010_0020, "LO", PATIENT_ID),
        ],
    )];
    let mut study = None;
    let mut series = None;
    let mut instance_number = 0;
    let mut series_number = 0;
    let image = |name: &str, number: usize, summary: &Summary| {
        record(
            "IMAGE",
            vec![
                t(0x0004_1500, "CS", &name.replace('/', "\\")),
                t(0x0004_1510, "UI", &summary.class_uid),
                t(0x0004_1511, "UI", &summary.instance_uid),
                t(0x0004_1512, "UI", &summary.transfer_syntax),
                t(0x0020_0013, "IS", &number.to_string()),
            ],
        )
    };
    for file in files {
        let summary = summarize(&file.bytes);
        if study.as_ref() != Some(&summary.study_uid) {
            study = Some(summary.study_uid.clone());
            series = None;
            records.push(record(
                "STUDY",
                vec![
                    t(0x0008_0020, "DA", crate::objects::DATE),
                    t(0x0008_0030, "TM", crate::objects::TIME),
                    t(0x0008_0050, "SH", ""),
                    t(0x0008_1030, "LO", ""),
                    t(0x0020_000D, "UI", &summary.study_uid),
                    t(0x0020_0010, "SH", "SYN1"),
                ],
            ));
        }
        if series.as_ref() != Some(&summary.series_uid) {
            series = Some(summary.series_uid.clone());
            instance_number = 0;
            series_number += 1;
            records.push(record(
                "SERIES",
                vec![
                    t(0x0008_0060, "CS", &summary.modality),
                    t(0x0020_000E, "UI", &summary.series_uid),
                    t(0x0020_0011, "IS", &series_number.to_string()),
                ],
            ));
        }
        instance_number += 1;
        records.push(image(&file.name, instance_number, &summary));
    }
    for (index, name) in missing.iter().enumerate() {
        let summary = Summary {
            class_uid: ObjectKind::Ct.sop_class_uid().to_owned(),
            instance_uid: derived_uid(&format!("missing {name}")),
            transfer_syntax: EXPLICIT_LE.transfer_syntax.to_owned(),
            ..Summary::default()
        };
        records.push(image(name, index + 1, &summary));
    }

    let instance_uid = derived_uid(
        &files
            .iter()
            .map(|f| f.name.as_str())
            .chain(missing.iter().copied())
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let ul = |tag, value| Element {
        tag,
        vr: "UL",
        value: Value::U32(vec![value]),
    };
    let object = finish(vec![
        t(0x0004_1130, "CS", FILE_SET_ID),
        ul(0x0004_1200, 0),
        ul(0x0004_1202, 0),
        us(0x0004_1212, &[0]),
        Element {
            tag: 0x0004_1220,
            vr: "SQ",
            value: Value::Sequence {
                items: records
                    .into_iter()
                    .map(|elements| crate::encode::Item {
                        elements,
                        length: LengthForm::Defined,
                    })
                    .collect(),
                length: LengthForm::Defined,
            },
        },
    ]);
    CorpusFile {
        name: "DICOMDIR".to_owned(),
        bytes: encode_with_media(&object, &EXPLICIT_LE, DICOMDIR_CLASS_UID, &instance_uid),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io::Read;

    use sigiledit_dicom::{DataSet, LoadMode, Value as DicomValue, parse_bytes};

    use super::*;
    use crate::DEFAULT_SEED;

    fn text(data_set: &DataSet, tag: u32) -> String {
        match &data_set.get(tag).map(|e| &e.value) {
            Some(DicomValue::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
            _ => String::new(),
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_session() {
        let a = session(DEFAULT_SEED, &SessionSpec::SMALL);
        assert_eq!(a, session(DEFAULT_SEED, &SessionSpec::SMALL));
        let b = session(DEFAULT_SEED + 1, &SessionSpec::SMALL);
        assert_eq!(
            a.iter().map(|f| &f.name).collect::<Vec<_>>(),
            b.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        assert_ne!(a, b);
        assert_eq!(a.len(), SessionSpec::SMALL.file_count());
    }

    #[test]
    fn the_pilot_ct_is_one_512_by_512_by_300_ct_with_its_rt_objects() {
        let spec = SessionSpec::PILOT_CT;
        assert_eq!(spec.file_count(), 303);
        // Built small, so the test stays quick: only the image size differs.
        let files = session(
            DEFAULT_SEED,
            &SessionSpec {
                image_size: 4,
                ..spec
            },
        );
        let folders: BTreeSet<&str> = files
            .iter()
            .map(|file| file.name.split('/').next().unwrap())
            .collect();
        assert_eq!(folders, BTreeSet::from(["ct", "rt"]), "no CBCT");
        let ct = files.iter().filter(|f| f.name.starts_with("ct/")).count();
        assert_eq!(ct, 300);
        let first = parse_bytes(&files[0].bytes, LoadMode::HeaderFirst).unwrap();
        assert_eq!(text(&first.body, 0x0008_0060), "CT");
    }

    #[test]
    fn the_typical_session_has_the_shape_of_requirement_2_6() {
        let spec = SessionSpec::TYPICAL;
        assert_eq!(spec.file_count(), 2_500);
        assert!(spec.cbct_series >= 10);
        // Built small, so the test stays quick: only the image size differs.
        let files = session(
            DEFAULT_SEED,
            &SessionSpec {
                image_size: 4,
                ..spec
            },
        );
        assert_eq!(files.len(), 2_500);
        let mut patients = BTreeSet::new();
        let mut series_by_modality: Vec<(String, String)> = Vec::new();
        let mut folders = BTreeSet::new();
        for file in &files {
            let parsed = parse_bytes(&file.bytes, LoadMode::HeaderFirst)
                .unwrap_or_else(|e| panic!("{}: {e}", file.name));
            patients.insert(text(&parsed.body, 0x0010_0020));
            let pair = (
                text(&parsed.body, 0x0008_0060),
                text(&parsed.body, 0x0020_000E),
            );
            if !series_by_modality.contains(&pair) {
                series_by_modality.push(pair);
            }
            folders.insert(file.name.split('/').next().unwrap().to_owned());
        }
        assert_eq!(patients.len(), 1);
        let count = |modality: &str| {
            series_by_modality
                .iter()
                .filter(|(m, _)| m == modality)
                .count()
        };
        // The planning CT and the CBCTs are each their own CT series.
        assert_eq!(count("CT"), 1 + 12);
        assert_eq!(count("RTSTRUCT"), 10);
        assert_eq!(count("RTPLAN"), 6);
        assert_eq!(count("RTDOSE"), 12);
        assert!(folders.contains("ct") && folders.contains("cbct-12") && folders.contains("rt"));
    }

    #[test]
    fn every_session_file_parses() {
        for file in session(DEFAULT_SEED, &SessionSpec::SMALL) {
            let parsed = parse_bytes(&file.bytes, LoadMode::Full)
                .unwrap_or_else(|e| panic!("{}: {e}", file.name));
            assert_eq!(
                text(&parsed.meta, 0x0002_0003),
                text(&parsed.body, 0x0008_0018),
                "{}",
                file.name
            );
        }
    }

    #[test]
    fn rt_objects_reference_the_ct_and_the_plan() {
        let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
        let parsed = |prefix: &str| {
            let file = files.iter().find(|f| f.name.starts_with(prefix)).unwrap();
            parse_bytes(&file.bytes, LoadMode::Full).unwrap()
        };
        let referenced = |file: &sigiledit_dicom::DicomFile, tag: u32| {
            let Some(DicomValue::Sequence(sequence)) = file.body.get(tag).map(|e| &e.value) else {
                panic!("no sequence");
            };
            text(&sequence.items[0].data_set, 0x0008_1155)
        };
        let ct = parsed("ct/");
        let rtstruct = parsed("rt/rtstruct");
        let rtplan = parsed("rt/rtplan");
        let rtdose = parsed("rt/rtdose");
        assert_eq!(
            referenced(&rtplan, 0x300C_0060),
            text(&rtstruct.body, 0x0008_0018)
        );
        assert_eq!(
            referenced(&rtdose, 0x300C_0002),
            text(&rtplan.body, 0x0008_0018)
        );
        assert_eq!(text(&rtdose.body, 0x0020_0052), text(&ct.body, 0x0020_0052));
    }

    #[test]
    fn every_rtplan_has_the_corpus_beams() {
        let spec = SessionSpec {
            rtplans: 2,
            ..SessionSpec::SMALL
        };
        let files = session(DEFAULT_SEED, &spec);
        let plans: Vec<_> = files
            .iter()
            .filter(|f| f.name.starts_with("rt/rtplan-"))
            .collect();
        assert_eq!(
            plans.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["rt/rtplan-01.dcm", "rt/rtplan-02.dcm"]
        );
        for plan in plans {
            assert_eq!(
                crate::objects::tests::gantry_angles(&plan.bytes),
                crate::GANTRY_ANGLES,
                "{}",
                plan.name
            );
        }
    }

    #[test]
    fn a_zip_holds_every_file_stored_or_deflated() {
        let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
        let zip = zip_of(&files);
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        assert_eq!(archive.len(), files.len());
        let mut methods = BTreeSet::new();
        for (index, file) in files.iter().enumerate() {
            let mut entry = archive.by_index(index).unwrap();
            assert_eq!(entry.name().unwrap(), file.name);
            methods.insert(format!("{:?}", entry.compression()));
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, file.bytes);
        }
        assert_eq!(methods.len(), 2);
    }

    #[test]
    fn a_nested_zip_holds_a_zip() {
        let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
        let zip = nested_zip(&files[..1], &files[1..3]);
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut inner = Vec::new();
        archive
            .by_name(INNER_ZIP_NAME)
            .unwrap()
            .read_to_end(&mut inner)
            .unwrap();
        assert_eq!(inner, zip_of(&files[1..3]));
    }

    #[test]
    fn a_dicomdir_references_every_file_and_the_missing_ones() {
        let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
        let dicomdir = dicomdir(&files, &["MISSING/IM1"]);
        assert_eq!(dicomdir.name, "DICOMDIR");
        assert_eq!(dicomdir, super::dicomdir(&files, &["MISSING/IM1"]));
        let parsed = parse_bytes(&dicomdir.bytes, LoadMode::Full).unwrap();
        assert_eq!(text(&parsed.meta, 0x0002_0002), DICOMDIR_CLASS_UID);
        assert_eq!(text(&parsed.body, 0x0004_1130), FILE_SET_ID);
        let Some(DicomValue::Sequence(records)) = parsed.body.get(0x0004_1220).map(|e| &e.value)
        else {
            panic!("no Directory Record Sequence");
        };
        let types: Vec<String> = records
            .items
            .iter()
            .map(|item| text(&item.data_set, 0x0004_1430))
            .collect();
        assert_eq!(types[0], "PATIENT");
        assert_eq!(types[1], "STUDY");
        assert_eq!(types[2], "SERIES");
        assert_eq!(
            types.iter().filter(|t| *t == "IMAGE").count(),
            files.len() + 1
        );
        let referenced: Vec<String> = records
            .items
            .iter()
            .map(|item| text(&item.data_set, 0x0004_1500))
            .filter(|id| !id.is_empty())
            .collect();
        let mut expected: Vec<String> = files.iter().map(|f| f.name.replace('/', "\\")).collect();
        expected.push("MISSING\\IM1".to_owned());
        assert_eq!(referenced, expected);
        // Each IMAGE record names its file's SOP instance.
        let first_image = records
            .items
            .iter()
            .find(|item| text(&item.data_set, 0x0004_1430) == "IMAGE")
            .unwrap();
        let first = parse_bytes(&files[0].bytes, LoadMode::HeaderFirst).unwrap();
        assert_eq!(
            text(&first_image.data_set, 0x0004_1511),
            text(&first.meta, 0x0002_0003)
        );
        // One SERIES record per series.
        let series = types.iter().filter(|t| *t == "SERIES").count();
        assert_eq!(series, 1 + 2 + 3);
    }

    #[test]
    fn session_files_are_written_into_their_folders() {
        let dir = std::env::temp_dir().join(format!("sigil-corpus-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let written = write_files(session_files(DEFAULT_SEED, &SessionSpec::SMALL), &dir);
        let exists = dir.join("cbct-02").join("cbct-002.dcm").is_file();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(written.unwrap(), SessionSpec::SMALL.file_count());
        assert!(exists);
    }
}
