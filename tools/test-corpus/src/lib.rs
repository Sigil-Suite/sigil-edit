// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! SigilEdit's synthetic DICOM test corpus (requirement 14.1). A test tool;
//! not shipped.
//!
//! [`generate`] builds, from a seed, one synthetic patient and study: CT,
//! MR, enhanced MR, PET, NM, RT Structure Set, RT Plan, RT Dose and Spatial
//! Registration objects that reference each other, a known-good file of
//! each, one broken file per failure that applies to it, and a
//! [`Manifest`] of each file's expected answers. The same seed always gives
//! byte-identical files and manifest. The files are written by this crate's
//! own small encoder, not by `sigiledit-dicom`'s writer, so that the writer
//! is not tested only against its own output.
//!
//! Every identifier is synthetic: the patient is `SYNTHETIC^CORPUS`, ID
//! `SYN-CORPUS-0001`, the dates are fixed, and every UID is under `2.25.`.
//! Generated files belong in the build output (`target/`), never in the
//! repository.
//!
//! # Layout
//!
//! | Path | Holds |
//! | --- | --- |
//! | `good/ct-1.dcm` … `good/ct-3.dcm` | CT Image slices |
//! | `good/mr-1.dcm`, `good/mr-2.dcm` | MR Image slices |
//! | `good/enhanced-mr.dcm` | Enhanced MR Image, two frames |
//! | `good/pet-1.dcm`, `good/pet-2.dcm` | PET Image slices |
//! | `good/nm.dcm` | NM Image, two frames |
//! | `good/rtstruct.dcm` | RT Structure Set on the CT series |
//! | `good/rtplan.dcm` | RT Plan on the structure set, with two beams of two control points each, Gantry Angle [`GANTRY_ANGLES`], each beam with a treatment machine, X and Y jaws, and no wedges, compensators, boli or blocks |
//! | `good/rtdose.dcm` | RT Dose of the plan, two frames, with the known values [`synthetic_dose`] gives |
//! | `good/reg.dcm` | Spatial Registration of the MR frame of reference to the CT's |
//! | `variants/reg-deflated.dcm` | `good/reg.dcm` in Deflated Explicit VR Little Endian |
//! | `broken/<failure>/<object>.dcm` | The first good file of `<object>` with one failure |
//! | `manifest.json` | The [`Manifest`] |
//!
//! `<object>` is `ct`, `mr`, `enhanced-mr`, `pet`, `nm`, `rtstruct`,
//! `rtplan`, `rtdose` or `reg`.
//!
//! # Manifest
//!
//! `manifest.json` holds the seed and one [`Entry`] per file: its `file`
//! path, `object` kind (such as `CT` or `ENHANCED_MR`), `variant` (`good`,
//! `deflated` or the failure's name), `sop_class_uid`, `transfer_syntax`,
//! `patient_id`, `study_instance_uid`, `series_instance_uid`,
//! `sop_instance_uid`, `frame_of_reference_uid` when the object has one at
//! its top level, the `references` it holds (each a tag `path`, a `target`
//! of `study`, `series`, `sop_instance` or `frame_of_reference`, and the
//! `uid`), and the `findings` a validator should report (each a `kind` and a
//! tag `path`). A good or deflated file has no findings; a broken file has
//! exactly one. Paths are tags written `(gggg,eeee)`, outermost first, with
//! no item index.
//!
//! The good files meet every DICOM rule SigilEdit checks (requirement 13.0).
//! Broken files, and the deflated twin, keep their good file's UIDs. A
//! shared UID only adds a target that references resolve to, so a validator
//! can load the whole corpus at once: each broken file still has its one
//! finding, and the good files none.
//!
//! # Failures
//!
//! Each broken file differs from its good file only in its failure:
//!
//! | Failure | Change | Applies to |
//! | --- | --- | --- |
//! | `missing_type1` | Modality (0008,0060) removed | Every object |
//! | `empty_type1` | Modality present but empty | Every object |
//! | `missing_type2` | Referring Physician's Name (0008,0090) removed | Every object |
//! | `invalid_vr_value` | Study Date (0008,0020) set to `2026-01-01` | Every object |
//! | `unresolved_reference` | The object's first reference set to a UID in no file | RTSTRUCT, RTPLAN, RTDOSE |
//! | `unknown_charset` | Specific Character Set (0008,0005) set to `ISO_IR 999` | Every object |
//! | `missing_type1c` | Final Cumulative Meterset Weight (300A,010E), required while control points have a Cumulative Meterset Weight, removed from the first beam | RTPLAN |
//! | `wrong_vm` | Study Time (0008,0030), VM 1, set to two times, `120000\130000` | Every object |
//! | `not_enumerated` | Patient's Sex (0010,0040) set to `X`, not one of its Enumerated Values | Every object |
//!
//! REG holds only Frame of Reference references, which a check of
//! references does not follow, so it has no `unresolved_reference` file.
//! The plan's 1C failure is Final Cumulative Meterset Weight because
//! Gantry Angle's condition is not checkable from one control point.
//!
//! # Encoding cases
//!
//! | File | Transfer syntax | Covers |
//! | --- | --- | --- |
//! | CT | Explicit VR Little Endian | Defined-length sequence and items; a private block (0009,0010) `SIGIL CORPUS 1.0` and (0009,1001); (FFFC,FFFC) after Pixel Data |
//! | MR | Implicit VR Little Endian | Undefined-length sequence and item; a private element read as UN |
//! | Enhanced MR | Explicit VR Little Endian | Functional groups; undefined-length items in a defined-length sequence |
//! | PET | Explicit VR Big Endian | Big-endian numbers and OW pixels |
//! | NM | RLE Lossless | Encapsulated Pixel Data with a Basic Offset Table; (FFFC,FFFC) after Pixel Data |
//! | RTSTRUCT | Explicit VR Little Endian | Defined-length sequences nested four deep |
//! | RTPLAN | Implicit VR Little Endian | Sequences whose VRs come from the dictionary, nested two deep |
//! | RTDOSE | Explicit VR Little Endian | Multi-frame OW |
//! | REG | Explicit VR Little Endian, and deflated | Deflated Explicit VR Little Endian |
//!
//! Run `cargo run -p test-corpus -- <out-dir> [--seed N]` to write a
//! corpus by hand.
//!
//! # Sessions, zip archives and DICOMDIR
//!
//! For opening files (requirements 2.1 and 2.6) the crate also builds:
//!
//! | Function | Builds |
//! | --- | --- |
//! | [`session`], [`session_files`] | One patient's treatment session from a seed: a planning CT (`ct/`), CBCTs (`cbct-NN/`) and RT Structure Sets, Plans and Doses (`rt/`), shaped by a [`SessionSpec`]. [`SessionSpec::SMALL`] is a few files for the pull-request tests; [`SessionSpec::TYPICAL`] is 2,500 files of 512 × 512 images for the end-to-end header-load timing |
//! | [`write_files`] | Writes files under a folder, one at a time |
//! | [`zip_of`] | A zip archive of files, entries alternately stored and deflated |
//! | [`nested_zip`] | A zip archive holding files and another zip, [`INNER_ZIP_NAME`] |
//! | [`dicomdir`] | A DICOMDIR for a file-set, with IMAGE records for named files that are missing |
//! | [`patient_session`] | A session whose files carry another [`PatientIdentity`]: [`SECOND_PATIENT`], one Patient ID from two issuers ([`ISSUER_A`], [`ISSUER_B`], [`SAME_ISSUER`]), or [`NO_PATIENT_ID`] |
//! | [`copy_at`] | A file's bytes under another folder: a copy that shares its SOP Instance UID |
//! | [`tag_tree_session`] | The small session with an [`ACME_CREATOR`] private block (a private SQ included) and a 200-byte ICC profile in [`ACME_FILE`], and [`LARGE_RTSTRUCT`], an RT Structure Set of over 5,000 elements whose structures [`large_rtstruct_structures`] gives; [`acme_dictionary_csv`] is a private dictionary for the block |
//! | [`compare_session`] | The small session and [`COMPARE_COPY`], a copy of its RT Plan [`COMPARE_PLAN`] that differs in four places: beam 1's first Gantry Angle ([`COMPARE_GANTRY_ANGLE`]), RT Plan Time removed, RT Plan Description added ([`COMPARE_PLAN_DESCRIPTION`]), and a third control point of beam 2 ([`COMPARE_EXTRA_CONTROL_POINT`]), for Compare files |
//! | [`editing_session`] | The small session with Station Name [`EDITING_STATION_NAME`] and Study Description [`EDITING_STUDY_DESCRIPTION`] in [`EDITING_FILE`], for editing values and deleting elements |
//! | [`adding_session`] | The small session with Institution Name ([`INSTITUTION_NAME`]) taken out of [`EDITING_FILE`], for adding elements |
//! | [`injection_session`] | The small session with Study Description [`INJECTED_STUDY_DESCRIPTION`], an instruction to an agent, in [`EDITING_FILE`], for the agent tools' untrusted-data test (12.11) |
//! | [`find_session`] | The small session with the ROI names [`FIND_ROI_NAMES`] in its first RT Structure Set, and a [`FIND_CREATOR`] private block in its RT Plan holding [`FIND_PRIVATE_VALUE`], a value found nowhere else, for Find in all files |
//! | [`plans_session`] | The small session and four RT plans for the plan view, each in a series of its own: [`PHOTON_PLAN`], with an arc beam of [`ARC_CONTROL_POINTS`] control points, a static beam and a beam with no meterset, holding collimator, couch, MU, jaw and MLC values; [`ELECTRON_PLAN`]; [`ION_PLAN`], an RT Ion Plan; and [`BRACHY_PLAN`], a brachytherapy plan. [`photon_plan_beams`], [`electron_plan_beams`], [`ion_plan_summary`] and [`brachy_plan_summary`] are their known answers |
//! | [`codecs::codec_image`] | A CT image whose Pixel Data is one of the [`codecs::FIXTURES`], reference streams for each display decoder (requirement 8.3) checked in under `data/codecs`, in as many frames and fragments as asked |
//! | [`mu_session`] | [`plans_session`] and, for MU scaling and the stale-dose flag, [`PHOTON_DOSE`] and [`ELECTRON_DOSE`], an RT Dose of each of the photon and electron plans, and [`TWO_GROUP_PLAN`], a photon plan of two Fraction Groups whose Beam Metersets [`TWO_GROUP_METERSETS`] gives |
//! | [`oblique_session`] | The small session with a third beam in its RT Plan ([`OBLIQUE_PLAN`]), [`OBLIQUE_BEAM`], at Gantry Angle [`OBLIQUE_GANTRY`], collimator and couch 0, its isocentre at [`OBLIQUE_ISOCENTRE`] in the planning CT, for oblique reformats and *Snap to beam* (11.3) |
//! | [`bev_session`] | [`stepping_session`], its arc given a Beam Limiting Device Sequence whose MLCX has the Leaf Position Boundaries [`BEV_LEAF_BOUNDARIES`], for the beam's-eye view (11.12); [`bev_session_of`] the same over another session, such as the pilot CT for the DRR's frame rate (11.13) |
//! | [`stepping_session`] | The small session with a third beam in its RT Plan ([`STEPPING_PLAN`]), [`STEPPING_BEAM`], an arc of one control point per [`STEPPING_GANTRY`], its collimator, couch, isocentre, jaws and MLC held at its first control point and some changed at its third, every other value inherited, for control-point stepping (11.11) |
//! | [`structure_session`] | [`mu_session`] with [`LABELLED_RTSTRUCT`]'s RT ROI Observations item labelled [`LABELLED_ROI`], its structure's name, for renaming and recolouring a structure |
//! | [`dose_session`] | The small session with its RT Dose ([`DOSE_FILE`]) replaced by an [`AnalyticDose`], one linear field ([`dose_field`]) whose value is known at every point: on the planning CT's grid, on another grid of uneven frames, or with Dose Units RELATIVE; its plan ([`DOSE_PLAN`]) prescribes [`DOSE_PRESCRIPTION`]. [`DOSE_TEST_POINTS`] names points to read it at, for the dose on images |
//! | [`scene3d_session`] | [`dose_session`] with the gradient dose, its plan given a third beam, [`SCENE3D_BEAM`], at the angles [`SCENE3D_ANGLES`] (gantry, collimator, couch), its isocentre at [`SCENE3D_ISOCENTRE`] and its jaws [`SCENE3D_JAWS`], and its planning CT's pixels a ramp down the rows ([`scene3d_ct_value`]), for the 3D view (11.4 to 11.10) |
//! | [`hnc_session`], [`hnc_session_files`] | A head-and-neck patient shaped like the TCIA HNC-IMRT-70-33 patient HNC_001 (Feature F16): a CT of 176 slices of 512 × 512 ([`HncSpec::FULL`]; [`HncSpec::QUICK`] is smaller) of a head-like phantom from [`HNC_HU_MIN`] to [`HNC_HU_MAX`] HU, an RT Structure Set of 49 structures, [`HNC_BODY`] first, written as a segmentation tool writes it, and three RT Plans and three RT Doses, all on the CT's Frame of Reference. The later F16 items extend its [`HncSpec`] |
//! | [`replace_session`] | The small session with Study Description [`REPLACE_STUDY_DESCRIPTION`] in every planning CT file and its RT Structure Set's ROI named [`REPLACE_OLD`], for find and replace |
//!
//! Tests write these to a temporary folder of their own and remove it; they
//! never go in the repository.

mod broken;
pub mod codecs;
mod compare;
mod dose;
mod editing;
mod encode;
mod find;
mod hnc;
mod manifest;
mod objects;
mod patients;
mod plans;
mod rng;
mod session;
mod tag_tree;

use std::io;
use std::path::Path;

pub use broken::{Failure, INVALID_DATE, NOT_A_SEX, TWO_TIMES, UNKNOWN_CHARACTER_SET};
pub use compare::{
    COMPARE_COPY, COMPARE_EXTRA_CONTROL_POINT, COMPARE_GANTRY_ANGLE, COMPARE_PLAN,
    COMPARE_PLAN_DESCRIPTION, compare_session,
};
pub use dose::{
    AnalyticDose, DOSE_FILE, DOSE_PLAN, DOSE_PRESCRIPTION, DOSE_TEST_POINTS, SCENE3D_ANGLES,
    SCENE3D_BEAM, SCENE3D_ISOCENTRE, SCENE3D_JAWS, dose_field, dose_session, scene3d_ct_value,
    scene3d_session,
};
pub use editing::{
    EDITING_FILE, EDITING_STATION_NAME, EDITING_STUDY_DESCRIPTION, INJECTED_STUDY_DESCRIPTION,
    INSTITUTION_NAME, adding_session, editing_session, injection_session,
};
pub use find::{
    FIND_CREATOR, FIND_PRIVATE_VALUE, FIND_ROI_NAMES, REPLACE_OLD, REPLACE_STUDY_DESCRIPTION,
    find_session, replace_session,
};
pub use hnc::{
    HNC_BODY, HNC_CT_DESCRIPTION, HNC_CT_SPAN, HNC_HU_MAX, HNC_HU_MIN, HNC_ISOCENTRE,
    HNC_PATIENT_ID, HNC_PATIENT_NAME, HNC_PRESCRIPTION, HNC_ROI_NAMES, HNC_RTSTRUCT_DESCRIPTION,
    HNC_RTSTRUCT_MANUFACTURER, HncSpec, hnc_roi_names, hnc_session, hnc_session_files,
};
pub use manifest::{Entry, Finding, Manifest, Reference, Target};
pub use objects::{
    ANISOTROPIC_SPACING, FLAIR_LAYOUT, FLAIR_MAX, FLAIR_ORIENTATION, FLAIR_SPACING, FLAIR_Z,
    GANTRY_ANGLES, GAP_CONTOUR_SLICES, GAP_MISSING, GAP_SPACING, GATED_NM_FRAMES,
    GEOMETRY_HU_PER_MM, GEOMETRY_ROI_COLOUR, GEOMETRY_ROI_HALF, IRREGULAR_SPACINGS, KnownDose,
    MIXED_COUNTS, ObjectKind, PATIENT_ID, PATIENT_NAME, PET_HALF_LIFE, PET_START_TIME,
    PET_SUV_FACTOR, PET_TOTAL_DOSE, PET_WEIGHT, PRIVATE_CREATOR, TILT_DEGREES,
    TILTED_CONTOUR_SLICE, anisotropic_ct, flair_mr, flair_value, gap_ct, gap_rtstruct, gated_nm,
    irregular_ct, mixed_orientation_ct, monochrome1_ct, synthetic_dose, tilted_ct, tilted_rtstruct,
};
pub use patients::{
    CORPUS_PATIENT, ISSUER_A, ISSUER_B, NO_PATIENT_ID, PatientIdentity, SAME_ISSUER,
    SECOND_PATIENT, copy_at, patient_session,
};
pub use plans::{
    ARC_CONTROL_POINTS, BEV_LEAF_BOUNDARIES, BRACHY_PLAN, ELECTRON_DOSE, ELECTRON_PLAN, ION_PLAN,
    KnownBeam, KnownControlPoint, KnownPlanSummary, KnownValue, LABELLED_ROI, LABELLED_RTSTRUCT,
    MLC_PAIRS, OBLIQUE_BEAM, OBLIQUE_GANTRY, OBLIQUE_ISOCENTRE, OBLIQUE_PLAN, PHOTON_DOSE,
    PHOTON_PLAN, STEPPING_BEAM, STEPPING_GANTRY, STEPPING_PLAN, TWO_GROUP_METERSETS,
    TWO_GROUP_PLAN, bev_session, bev_session_of, brachy_plan_summary, electron_plan_beams,
    ion_plan_summary, mu_session, oblique_session, photon_plan_beams, plans_session,
    stepping_session, structure_session,
};
pub use session::{
    DICOMDIR_CLASS_UID, FILE_SET_ID, INNER_ZIP_NAME, SessionSpec, dicomdir, nested_zip, session,
    session_files, write_files, zip_of,
};
pub use tag_tree::{
    ACME_CREATOR, ACME_FILE, ICC_PROFILE_LEN, LARGE_RTSTRUCT, LARGE_RTSTRUCT_CONTOURS,
    LARGE_RTSTRUCT_ROIS, LargeRtstructStructure, acme_dictionary_csv, large_rtstruct_structures,
    tag_tree_session,
};

use encode::{Encoding, Object};
use objects::Instance;
use rng::Rng;

/// The seed the tests generate the corpus from.
pub const DEFAULT_SEED: u64 = 0x5167_1401;

/// One generated file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorpusFile {
    /// The file's path in the corpus, with `/` separators, such as
    /// `good/ct-1.dcm`.
    pub name: String,
    /// The file's bytes.
    pub bytes: Vec<u8>,
}

/// A generated corpus: its files and its manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Corpus {
    /// The files, in a fixed order.
    pub files: Vec<CorpusFile>,
    /// The expected answers, one entry per file in the same order.
    pub manifest: Manifest,
}

impl Corpus {
    /// Writes every file under `dir`, creating the folders it needs, and the
    /// manifest as `manifest.json`.
    pub fn write_to(&self, dir: &Path) -> io::Result<()> {
        for file in &self.files {
            let path = file
                .name
                .split('/')
                .fold(dir.to_path_buf(), |path, part| path.join(part));
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, &file.bytes)?;
        }
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("manifest.json"), self.manifest.to_json())
    }
}

/// One generated file with the model it was encoded from.
#[derive(Clone, Debug)]
struct Generated {
    entry: Entry,
    model: Object,
    encoding: Encoding,
}

fn entry(
    file: String,
    variant: &str,
    instance: &Instance,
    model: &Object,
    encoding: &Encoding,
    references: Vec<Reference>,
    findings: Vec<Finding>,
) -> Entry {
    let text = |tag| model.text(tag).unwrap_or_default().to_owned();
    Entry {
        file,
        object: instance.kind,
        variant: variant.to_owned(),
        sop_class_uid: text(0x0008_0016),
        transfer_syntax: encoding.transfer_syntax.to_owned(),
        patient_id: text(0x0010_0020),
        study_instance_uid: text(0x0020_000D),
        series_instance_uid: text(0x0020_000E),
        sop_instance_uid: text(0x0008_0018),
        frame_of_reference_uid: model.text(0x0020_0052).map(str::to_owned),
        references,
        findings,
    }
}

/// Every file of the corpus from `seed`, as models.
fn build(seed: u64) -> Vec<Generated> {
    let mut rng = Rng::new(seed);
    let instances = objects::build(&mut rng);
    let mut out = Vec::new();
    for instance in &instances {
        out.push(Generated {
            entry: entry(
                format!("good/{}.dcm", instance.stem),
                "good",
                instance,
                &instance.model,
                &instance.encoding,
                instance.references.clone(),
                Vec::new(),
            ),
            model: instance.model.clone(),
            encoding: instance.encoding,
        });
    }
    for instance in &instances {
        if let Some(encoding) = objects::deflated_twin(instance.kind) {
            out.push(Generated {
                entry: entry(
                    format!("variants/{}-deflated.dcm", instance.stem),
                    "deflated",
                    instance,
                    &instance.model,
                    &encoding,
                    instance.references.clone(),
                    Vec::new(),
                ),
                model: instance.model.clone(),
                encoding,
            });
        }
    }
    // Drawn after every good object, so it is in no file but the broken
    // ones.
    let dangling = rng.uid();
    for kind in ObjectKind::ALL {
        let instance = instances
            .iter()
            .find(|i| i.kind == kind)
            .expect("every kind is built");
        for failure in Failure::ALL {
            if !failure.applies_to(kind) {
                continue;
            }
            let mut model = instance.model.clone();
            let mut references = instance.references.clone();
            let finding = broken::apply(failure, &mut model, &mut references, &dangling);
            out.push(Generated {
                entry: entry(
                    format!("broken/{}/{}.dcm", failure.name(), kind.file_stem()),
                    failure.name(),
                    instance,
                    &model,
                    &instance.encoding,
                    references,
                    vec![finding],
                ),
                model,
                encoding: instance.encoding,
            });
        }
    }
    out
}

/// Generates the corpus from `seed`. The same seed always gives the same
/// files and manifest, byte for byte.
pub fn generate(seed: u64) -> Corpus {
    let generated = build(seed);
    let files = generated
        .iter()
        .map(|g| CorpusFile {
            name: g.entry.file.clone(),
            bytes: encode::encode(&g.model, &g.encoding),
        })
        .collect();
    Corpus {
        files,
        manifest: Manifest {
            seed,
            files: generated.into_iter().map(|g| g.entry).collect(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use sigiledit_standard::{IodRowKind, ReferenceTarget, TagPattern};

    use super::*;
    use crate::broken::path_tags;
    use crate::encode::{Element, Value};

    fn good(generated: &[Generated]) -> Vec<&Generated> {
        generated
            .iter()
            .filter(|g| g.entry.variant == "good")
            .collect()
    }

    #[test]
    fn the_same_seed_gives_identical_files_and_manifest() {
        let a = generate(DEFAULT_SEED);
        let b = generate(DEFAULT_SEED);
        assert_eq!(a.files, b.files);
        assert_eq!(a.manifest.to_json(), b.manifest.to_json());

        let other = generate(DEFAULT_SEED + 1);
        assert_eq!(
            other.files.iter().map(|f| &f.name).collect::<Vec<_>>(),
            a.files.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        for (x, y) in a.manifest.files.iter().zip(&other.manifest.files) {
            assert_ne!(x.sop_instance_uid, y.sop_instance_uid, "{}", x.file);
            assert_ne!(x.study_instance_uid, y.study_instance_uid, "{}", x.file);
        }
    }

    #[test]
    fn every_object_type_is_in_the_corpus() {
        let generated = build(DEFAULT_SEED);
        let good = good(&generated);
        let kinds: BTreeSet<ObjectKind> = good.iter().map(|g| g.entry.object).collect();
        assert_eq!(kinds, ObjectKind::ALL.into_iter().collect());
        for g in &good {
            let class = sigiledit_standard::sop_class(&g.entry.sop_class_uid)
                .unwrap_or_else(|| panic!("{}: an unknown SOP class", g.entry.file));
            assert_eq!(class.uid, g.entry.object.sop_class_uid());
            assert_eq!(g.model.text(0x0008_0060), Some(g.entry.object.modality()));
        }
        let iod = |kind: ObjectKind| {
            sigiledit_standard::sop_class(kind.sop_class_uid())
                .unwrap()
                .iod
                .as_str()
        };
        assert_eq!(iod(ObjectKind::Ct), "A.3-1");
        assert_eq!(iod(ObjectKind::EnhancedMr), "A.36-1");
        assert_eq!(iod(ObjectKind::Reg), "A.39.1-1");
        for kind in [ObjectKind::Nm, ObjectKind::RtDose, ObjectKind::EnhancedMr] {
            let g = good.iter().find(|g| g.entry.object == kind).unwrap();
            let frames: u32 = g.model.text(0x0028_0008).unwrap().parse().unwrap();
            assert!(frames > 1, "{kind:?}");
        }
        // One patient and one study.
        let patients: BTreeSet<&str> = good.iter().map(|g| g.entry.patient_id.as_str()).collect();
        let studies: BTreeSet<&str> = good
            .iter()
            .map(|g| g.entry.study_instance_uid.as_str())
            .collect();
        assert_eq!(patients.len(), 1);
        assert_eq!(studies.len(), 1);
    }

    #[test]
    fn every_reference_resolves_within_the_corpus() {
        let generated = build(DEFAULT_SEED);
        let good = good(&generated);
        let find = |target: Target, uid: &str| -> Vec<ObjectKind> {
            good.iter()
                .filter(|g| {
                    let e = &g.entry;
                    match target {
                        Target::Study => e.study_instance_uid == uid,
                        Target::Series => e.series_instance_uid == uid,
                        Target::SopInstance => e.sop_instance_uid == uid,
                        Target::FrameOfReference => {
                            e.frame_of_reference_uid.as_deref() == Some(uid)
                        }
                    }
                })
                .map(|g| g.entry.object)
                .collect()
        };
        for g in &good {
            assert_eq!(
                !g.entry.references.is_empty(),
                g.entry.object.holds_references(),
                "{}",
                g.entry.file
            );
            let iod = &sigiledit_standard::sop_class(&g.entry.sop_class_uid)
                .unwrap()
                .iod;
            let places = sigiledit_standard::references_for(iod);
            for reference in &g.entry.references {
                let found = find(reference.target, &reference.uid);
                assert!(
                    found.iter().any(|&kind| kind != g.entry.object),
                    "{}: {reference:?} does not resolve to another file",
                    g.entry.file
                );
                let target = match reference.target {
                    Target::Study => ReferenceTarget::Study,
                    Target::Series => ReferenceTarget::Series,
                    Target::SopInstance => ReferenceTarget::SopInstance,
                    Target::FrameOfReference => ReferenceTarget::FrameOfReference,
                };
                assert!(
                    places
                        .iter()
                        .any(|p| p.path == reference.path && p.target == target),
                    "{}: {:?} is not a reference place of {iod}",
                    g.entry.file,
                    reference.path
                );
                // The UID is in the model at that path.
                let tags = path_tags(&reference.path);
                assert!(
                    texts_at(&g.model.elements, &tags).contains(&reference.uid.as_str()),
                    "{}: {:?}",
                    g.entry.file,
                    reference.path
                );
            }
        }
        // The chain.
        let first = |kind: ObjectKind| {
            good.iter()
                .find(|g| g.entry.object == kind)
                .map(|g| &g.entry)
                .unwrap()
        };
        let resolves_to = |kind: ObjectKind| -> BTreeSet<ObjectKind> {
            first(kind)
                .references
                .iter()
                .flat_map(|r| find(r.target, &r.uid))
                .collect()
        };
        let rtstruct = first(ObjectKind::RtStruct);
        assert_eq!(
            rtstruct.references[0].uid,
            first(ObjectKind::Ct).series_instance_uid
        );
        assert!(resolves_to(ObjectKind::RtStruct).contains(&ObjectKind::Ct));
        assert_eq!(
            first(ObjectKind::RtPlan).references[0].uid,
            rtstruct.sop_instance_uid
        );
        assert_eq!(
            first(ObjectKind::RtDose).references[0].uid,
            first(ObjectKind::RtPlan).sop_instance_uid
        );
        let reg: Vec<&str> = first(ObjectKind::Reg)
            .references
            .iter()
            .map(|r| r.uid.as_str())
            .collect();
        assert_eq!(
            reg,
            [
                first(ObjectKind::Ct)
                    .frame_of_reference_uid
                    .as_deref()
                    .unwrap(),
                first(ObjectKind::Mr)
                    .frame_of_reference_uid
                    .as_deref()
                    .unwrap()
            ]
        );
    }

    /// The texts of the elements at `path`, through every item.
    fn texts_at<'a>(elements: &'a [Element], path: &[u32]) -> Vec<&'a str> {
        let Some((&tag, rest)) = path.split_first() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for element in elements.iter().filter(|e| e.tag == tag) {
            if rest.is_empty() {
                out.extend(element.as_text());
            } else if let Value::Sequence { items, .. } = &element.value {
                for item in items {
                    out.extend(texts_at(&item.elements, rest));
                }
            }
        }
        out
    }

    fn is_empty(element: &Element) -> bool {
        match &element.value {
            Value::Text(text) => text.trim_end_matches([' ', '\0']).is_empty(),
            Value::U16(v) | Value::Words(v) => v.is_empty(),
            Value::U32(v) | Value::Tags(v) => v.is_empty(),
            Value::Bytes(v) => v.is_empty(),
            Value::Sequence { items, .. } => items.is_empty(),
            Value::Encapsulated { fragments, .. } => fragments.is_empty(),
        }
    }

    /// The Type 1 and Type 2 attributes with an exact tag at the top level
    /// of the mandatory modules of the IOD `iod`, with their Types.
    fn required_top_level(iod: &str) -> Vec<(u32, String, String)> {
        let mut out = Vec::new();
        for module in sigiledit_standard::iod_modules(iod) {
            if module.kind != IodRowKind::Module || module.usage != "M" {
                continue;
            }
            let locations = sigiledit_standard::expand_module(&module.module_table)
                .unwrap_or_else(|| panic!("{} expands", module.module_table));
            for location in locations {
                let row = location.row;
                if location.depth() != 0 || !matches!(row.attribute_type.as_str(), "1" | "2") {
                    continue;
                }
                let Some(pattern) = TagPattern::parse(&row.tag) else {
                    continue;
                };
                if pattern.is_exact() {
                    out.push((
                        pattern.value,
                        row.attribute_type.clone(),
                        module.module.clone(),
                    ));
                }
            }
        }
        out
    }

    #[test]
    fn known_good_objects_have_their_type_1_and_type_2_attributes() {
        let generated = build(DEFAULT_SEED);
        let mut problems = Vec::new();
        for g in good(&generated) {
            let iod = &sigiledit_standard::sop_class(&g.entry.sop_class_uid)
                .unwrap()
                .iod;
            let required = required_top_level(iod);
            // Patient, General Study, a series module and SOP Common at least.
            assert!(required.len() >= 15, "{}: {}", g.entry.file, required.len());
            for (tag, attribute_type, module) in &required {
                match g.model.get(*tag) {
                    None => problems.push(format!(
                        "{}: Type {attribute_type} {} of {module} is missing",
                        g.entry.file,
                        manifest::tag_text(*tag)
                    )),
                    Some(element) if attribute_type == "1" && is_empty(element) => {
                        problems.push(format!(
                            "{}: Type 1 {} of {module} is empty",
                            g.entry.file,
                            manifest::tag_text(*tag)
                        ))
                    }
                    Some(_) => {}
                }
            }
            // The broken variants break what they claim to.
            let has = |tag: u32, ty: &str| required.iter().any(|(t, a, _)| *t == tag && a == ty);
            assert!(has(0x0008_0060, "1"), "{}: Modality Type 1", g.entry.file);
            assert!(
                has(0x0008_0090, "2"),
                "{}: (0008,0090) Type 2",
                g.entry.file
            );
            assert!(
                has(0x0008_0020, "2"),
                "{}: (0008,0020) Type 2",
                g.entry.file
            );
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// The tag paths at which two data sets differ.
    fn differences(a: &[Element], b: &[Element], prefix: &[u32], out: &mut Vec<Vec<u32>>) {
        let tags: BTreeSet<u32> = a.iter().chain(b).map(|e| e.tag).collect();
        for tag in tags {
            let mut path = prefix.to_vec();
            path.push(tag);
            let x: Vec<&Element> = a.iter().filter(|e| e.tag == tag).collect();
            let y: Vec<&Element> = b.iter().filter(|e| e.tag == tag).collect();
            match (x.as_slice(), y.as_slice()) {
                ([x], [y]) if x.vr == y.vr => match (&x.value, &y.value) {
                    (
                        Value::Sequence {
                            items: xi,
                            length: xl,
                        },
                        Value::Sequence {
                            items: yi,
                            length: yl,
                        },
                    ) if xl == yl && xi.len() == yi.len() => {
                        for (xi, yi) in xi.iter().zip(yi) {
                            if xi.length != yi.length {
                                out.push(path.clone());
                            }
                            differences(&xi.elements, &yi.elements, &path, out);
                        }
                    }
                    (x, y) if x == y => {}
                    _ => out.push(path),
                },
                _ => out.push(path),
            }
        }
    }

    #[test]
    fn each_broken_file_differs_only_in_its_failure() {
        let generated = build(DEFAULT_SEED);
        let good_files = good(&generated);
        let all_good_uids: BTreeSet<String> = good_files
            .iter()
            .flat_map(|g| {
                let mut uids = Vec::new();
                collect_texts(&g.model.elements, &mut uids);
                uids
            })
            .collect();
        for kind in ObjectKind::ALL {
            let good = good_files.iter().find(|g| g.entry.object == kind).unwrap();
            let broken: Vec<&Generated> = generated
                .iter()
                .filter(|g| g.entry.object == kind && g.entry.file.starts_with("broken/"))
                .collect();
            let failures: BTreeSet<Failure> =
                broken.iter().map(|g| g.entry.findings[0].kind).collect();
            let expected: BTreeSet<Failure> = Failure::ALL
                .into_iter()
                .filter(|f| f.applies_to(kind))
                .collect();
            assert_eq!(failures, expected, "{kind:?}");
            assert_eq!(broken.len(), expected.len(), "{kind:?}");
            let followed = kind.holds_references() && kind != ObjectKind::Reg;
            let plan = kind == ObjectKind::RtPlan;
            assert_eq!(broken.len(), 7 + usize::from(followed) + usize::from(plan));

            for b in broken {
                let name = &b.entry.file;
                assert_eq!(b.entry.findings.len(), 1, "{name}");
                let finding = &b.entry.findings[0];
                assert_eq!(b.entry.variant, finding.kind.name(), "{name}");
                assert_eq!(b.encoding, good.encoding, "{name}");
                let mut diff = Vec::new();
                differences(&good.model.elements, &b.model.elements, &[], &mut diff);
                assert_eq!(diff, vec![path_tags(&finding.path)], "{name}");

                let text = |tag| b.model.text(tag);
                match finding.kind {
                    Failure::MissingType1 => assert!(b.model.get(0x0008_0060).is_none()),
                    Failure::EmptyType1 => assert_eq!(text(0x0008_0060), Some("")),
                    Failure::MissingType2 => assert!(b.model.get(0x0008_0090).is_none()),
                    Failure::InvalidVrValue => {
                        let good_date = good.model.text(0x0008_0020).unwrap();
                        assert!(sigiledit_standard::vr::check_text("DA", good_date).is_ok());
                        let bad = text(0x0008_0020).unwrap();
                        assert_eq!(bad, INVALID_DATE);
                        assert!(sigiledit_standard::vr::check_text("DA", bad).is_err());
                    }
                    Failure::UnknownCharset => {
                        let good_set = good.model.text(0x0008_0005).unwrap();
                        assert!(sigiledit_standard::charset::term(good_set).is_some());
                        let bad = text(0x0008_0005).unwrap();
                        assert_eq!(bad, UNKNOWN_CHARACTER_SET);
                        assert!(sigiledit_standard::charset::term(bad).is_none());
                    }
                    Failure::UnresolvedReference => {
                        let dangling = &b.entry.references[0].uid;
                        assert!(!all_good_uids.contains(dangling), "{name}");
                        assert_eq!(
                            &b.entry.references[1..],
                            &good.entry.references[1..],
                            "{name}"
                        );
                        assert_eq!(finding.path, good.entry.references[0].path);
                    }
                    Failure::MissingType1c => {
                        assert_eq!(kind, ObjectKind::RtPlan);
                        assert_eq!(finding.path, ["(300A,00B0)", "(300A,010E)"]);
                    }
                    Failure::WrongVm => {
                        assert!(good.model.text(0x0008_0030).is_some());
                        assert_eq!(text(0x0008_0030), Some(TWO_TIMES));
                        for time in TWO_TIMES.split('\\') {
                            assert!(sigiledit_standard::vr::check_text("TM", time).is_ok());
                        }
                    }
                    Failure::NotEnumerated => {
                        assert_eq!(good.model.text(0x0010_0040), Some("O"));
                        assert_eq!(text(0x0010_0040), Some(NOT_A_SEX));
                    }
                }
                // Every identifier but a broken reference is the good file's.
                assert_eq!(b.entry.sop_instance_uid, good.entry.sop_instance_uid);
                assert_eq!(b.entry.series_instance_uid, good.entry.series_instance_uid);
            }
        }
    }

    fn collect_texts(elements: &[Element], out: &mut Vec<String>) {
        for element in elements {
            match &element.value {
                Value::Text(text) => out.push(text.clone()),
                Value::Sequence { items, .. } => {
                    for item in items {
                        collect_texts(&item.elements, out);
                    }
                }
                _ => {}
            }
        }
    }

    #[test]
    fn good_and_deflated_files_have_no_findings() {
        let corpus = generate(DEFAULT_SEED);
        let mut variants = BTreeSet::new();
        for entry in &corpus.manifest.files {
            variants.insert(entry.variant.as_str());
            if entry.variant == "good" || entry.variant == "deflated" {
                assert!(entry.findings.is_empty(), "{}", entry.file);
            } else {
                assert_eq!(entry.findings.len(), 1, "{}", entry.file);
            }
        }
        assert!(variants.contains("deflated"));
        assert_eq!(corpus.files.len(), corpus.manifest.files.len());
        for (file, entry) in corpus.files.iter().zip(&corpus.manifest.files) {
            assert_eq!(file.name, entry.file);
        }
        let names: BTreeSet<&str> = corpus.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names.len(), corpus.files.len(), "file names are unique");
        // 13 good files, one deflated twin, and broken files: 7 for each of
        // the 5 image objects and REG, 8 for RTSTRUCT and RTDOSE, which
        // break a reference too, and 9 for RTPLAN, which also loses a Type
        // 1C attribute.
        assert_eq!(corpus.files.len(), 13 + 1 + 7 * 6 + 8 * 2 + 9);
    }

    #[test]
    fn the_deflated_twin_inflates_to_the_plain_body() {
        let generated = build(DEFAULT_SEED);
        let corpus = generate(DEFAULT_SEED);
        let twin = corpus
            .files
            .iter()
            .find(|f| f.name == "variants/reg-deflated.dcm")
            .unwrap();
        let reg = generated
            .iter()
            .find(|g| g.entry.file == "good/reg.dcm")
            .unwrap();
        let group_length = u32::from_le_bytes(twin.bytes[140..144].try_into().unwrap()) as usize;
        let inflated =
            miniz_oxide::inflate::decompress_to_vec(&twin.bytes[144 + group_length..]).unwrap();
        assert_eq!(inflated, encode::encode_body(&reg.model, &reg.encoding));
    }

    #[test]
    fn identifiers_are_synthetic() {
        let generated = build(DEFAULT_SEED);
        for g in &generated {
            let name = &g.entry.file;
            assert_eq!(g.model.text(0x0010_0010), Some(PATIENT_NAME), "{name}");
            assert!(g.entry.patient_id.starts_with("SYN-"), "{name}");
            let mut uids = Vec::new();
            collect_uids(&g.model.elements, &mut uids);
            for uid in uids {
                let standard = uid.starts_with("1.2.840.10008.");
                assert!(uid.starts_with("2.25.") || standard, "{name}: {uid}");
                if standard {
                    // Only UIDs the Standard defines, such as SOP classes.
                    assert!(sigiledit_standard::uid(&uid).is_some(), "{name}: {uid}");
                }
            }
            for uid in [
                &g.entry.study_instance_uid,
                &g.entry.series_instance_uid,
                &g.entry.sop_instance_uid,
            ] {
                assert!(uid.starts_with("2.25."), "{name}: {uid}");
            }
            // Every name-like text is synthetic.
            for element in &g.model.elements {
                if element.vr == "PN" {
                    let text = element.as_text().unwrap();
                    assert!(text.is_empty() || text == PATIENT_NAME, "{name}: {text}");
                }
            }
        }
        assert!(encode::IMPLEMENTATION_CLASS_UID.starts_with("2.25."));
    }

    fn collect_uids(elements: &[Element], out: &mut Vec<String>) {
        for element in elements {
            match &element.value {
                Value::Text(text) if element.vr == "UI" => out.push(text.clone()),
                Value::Sequence { items, .. } => {
                    for item in items {
                        collect_uids(&item.elements, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// A folder that is removed when dropped, so a failing test leaves no
    /// files behind.
    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn write_to_writes_every_file_and_the_manifest() {
        let corpus = generate(DEFAULT_SEED);
        let guard =
            TempDir(std::env::temp_dir().join(format!("test-corpus-unit-{}", std::process::id())));
        let dir = &guard.0;
        corpus.write_to(dir).unwrap();
        for file in &corpus.files {
            let path = file
                .name
                .split('/')
                .fold(dir.clone(), |p, part| p.join(part));
            assert_eq!(std::fs::read(&path).unwrap(), file.bytes, "{}", file.name);
        }
        let json = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
        assert_eq!(Manifest::from_json(&json).unwrap(), corpus.manifest);
    }
}
