// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A session for the plan view (requirements 5.2 and 5.10).
//!
//! [`plans_session`] is the [`session`](crate::session) of
//! [`SessionSpec::SMALL`], byte for byte, plus four RT plans of the same
//! patient and study, each in a series of its own:
//!
//! - [`PHOTON_PLAN`], label `PHOTON`, with a Fraction Group and three
//!   photon beams:
//!   - `ARC1`, DYNAMIC, [`ARC_CONTROL_POINTS`] control points. Gantry Angle
//!     (181 + 2i) mod 360 at control point i, so the arc crosses 0°, and
//!     Gantry Rotation Direction CW at the first. Collimator 30, couch 0
//!     and ASYMX/ASYMY jaws only at the first, so later control points
//!     inherit them. An MLCX of [`MLC_PAIRS`] leaf pairs that moves at every
//!     control point, its first and last two pairs closed. Cumulative
//!     Meterset Weight i/179 to six decimals, Final Cumulative Meterset
//!     Weight 1, Beam Meterset 250.
//!   - `STATIC2`, STATIC, two control points: gantry 90, collimator 10,
//!     couch 350, X/Y jaws and an MLCX at the first; the second holds only
//!     its index and weight, so every value there is inherited. Beam
//!     Meterset 100.
//!   - `NOMU`, STATIC, two control points, whose Referenced Beam item in
//!     the Fraction Group holds no Beam Meterset: its Beam Meterset and
//!     cumulative MU are unknown, and MU scaling leaves it out.
//! - [`ELECTRON_PLAN`], label `ELECTRON`: one beam, `E1`, STATIC,
//!   ELECTRON, with an Applicator Sequence and X/Y jaws, no MLC and no
//!   couch angle. Beam Meterset 200.
//! - [`ION_PLAN`]: RT Ion Plan Storage, label `IONPLAN`, two Ion Beam
//!   Sequence items and no Beam Sequence.
//! - [`BRACHY_PLAN`]: RT Plan Storage, label `BRACHY`, Brachy Treatment Type
//!   HDR, one Source item, two Application Setup items and no Beam
//!   Sequence.
//!
//! [`photon_plan_beams`], [`electron_plan_beams`], [`ion_plan_summary`] and
//! [`brachy_plan_summary`] are the known answers the plan view's tests
//! check against.
//!
//! [`mu_session`], for MU scaling and the stale-dose flag (5.5, 5.7), is
//! [`plans_session`], byte for byte, plus three files of the same patient
//! and study, each in a series of its own:
//!
//! - [`PHOTON_DOSE`]: an RT Dose, Dose Summation Type PLAN, whose
//!   Referenced RT Plan Sequence points at [`PHOTON_PLAN`].
//! - [`ELECTRON_DOSE`]: the same, pointing at [`ELECTRON_PLAN`].
//! - [`TWO_GROUP_PLAN`]: a photon plan, label `TWOGROUP`, of two static
//!   beams, `G1` and `G2`, and two Fraction Groups: group 1 holds Beam
//!   Meterset 120 for beam 1 and 80 for beam 2, group 2 holds 30 for beam
//!   1. Each Referenced Beam item also holds a Beam Dose (300A,0084) of 2.
//!
//! [`structure_session`], for renaming and recolouring a structure (5.5),
//! is [`mu_session`] with [`LABELLED_RTSTRUCT`]'s RT ROI Observations item
//! labelled with its structure's name: ROI Observation Label (3006,0085)
//! [`LABELLED_ROI`], as its ROI Name.

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Element, Object, Value, encode};
use crate::objects::{ObjectKind, Study, common, finish, rt_series, seq, sop_reference, t};
use crate::rng::Rng;
use crate::session::{SessionSpec, session, session_objects};

/// The photon plan's name in the session.
pub const PHOTON_PLAN: &str = "plans/photon.dcm";

/// The electron plan's name in the session.
pub const ELECTRON_PLAN: &str = "plans/electron.dcm";

/// The RT Ion Plan's name in the session.
pub const ION_PLAN: &str = "plans/ion.dcm";

/// The brachytherapy plan's name in the session.
pub const BRACHY_PLAN: &str = "plans/brachy.dcm";

/// The dose of [`PHOTON_PLAN`] in [`mu_session`].
pub const PHOTON_DOSE: &str = "plans/photon-dose.dcm";

/// The dose of [`ELECTRON_PLAN`] in [`mu_session`].
pub const ELECTRON_DOSE: &str = "plans/electron-dose.dcm";

/// The plan of two Fraction Groups in [`mu_session`].
pub const TWO_GROUP_PLAN: &str = "plans/two-groups.dcm";

/// The Beam Metersets of [`TWO_GROUP_PLAN`]: each group's, in the order of
/// its Referenced Beam Sequence, as (beam number, Beam Meterset).
pub const TWO_GROUP_METERSETS: [&[(&str, &str)]; 2] =
    [&[("1", "120"), ("2", "80")], &[("1", "30")]];

/// The control points of the photon plan's arc beam, `ARC1`.
pub const ARC_CONTROL_POINTS: usize = 180;

/// The leaf pairs of each MLC of the photon plan.
pub const MLC_PAIRS: usize = 20;

/// The SOP Class UID of RT Ion Plan Storage.
const ION_PLAN_CLASS: &str = "1.2.840.10008.5.1.4.1.1.481.8";

/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;

/// A value of a control point, as the plan view shows it: the value in
/// force there, `None` when no control point up to it holds one, and
/// whether it is in force from an earlier control point.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownValue<T> {
    /// The value in force.
    pub value: Option<T>,
    /// Whether an earlier control point holds it, and this one does not.
    pub inherited: bool,
}

impl<T> KnownValue<T> {
    /// A value the control point holds.
    fn own(value: T) -> Self {
        KnownValue {
            value: Some(value),
            inherited: false,
        }
    }

    /// A value an earlier control point holds.
    fn inherited(value: T) -> Self {
        KnownValue {
            value: Some(value),
            inherited: true,
        }
    }

    /// A value no control point holds.
    fn absent() -> Self {
        KnownValue {
            value: None,
            inherited: false,
        }
    }
}

/// One control point of a plan's beam: the known answers.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownControlPoint {
    /// Control Point Index (300A,0112).
    pub index: usize,
    /// Gantry Angle (300A,011E), in degrees.
    pub gantry: KnownValue<f64>,
    /// Beam Limiting Device Angle (300A,0120), in degrees.
    pub collimator: KnownValue<f64>,
    /// Patient Support Angle (300A,0122), in degrees.
    pub couch: KnownValue<f64>,
    /// Cumulative Meterset Weight ÷ Final Cumulative Meterset Weight × Beam
    /// Meterset, in MU; `None` when the beam has no meterset.
    pub cumulative_mu: Option<f64>,
    /// X1, X2, Y1 and Y2, in mm.
    pub jaws: [KnownValue<f64>; 4],
    /// The MLC's leaf positions, in mm: bank A, then bank B.
    pub mlc: KnownValue<Vec<f64>>,
}

/// One beam of a plan: the known answers.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownBeam {
    /// Beam Number (300A,00C0).
    pub number: &'static str,
    /// Beam Name (300A,00C2).
    pub name: &'static str,
    /// Beam Type (300A,00C4).
    pub beam_type: &'static str,
    /// Radiation Type (300A,00C6).
    pub radiation_type: &'static str,
    /// Beam Meterset (300A,0086) from the Fraction Group; `None` when the
    /// Fraction Group has no item for the beam.
    pub meterset: Option<f64>,
    /// Its control points, in order.
    pub control_points: Vec<KnownControlPoint>,
}

/// An ion or brachytherapy plan's summary: the known answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownPlanSummary {
    /// RT Plan Label (300A,0002).
    pub label: &'static str,
    /// *RT Ion Plan* or *Brachytherapy plan*.
    pub plan_type: &'static str,
    /// The items of the Ion Beam Sequence (300A,03A2).
    pub ion_beams: usize,
    /// The items of the Application Setup Sequence (300A,0230).
    pub application_setups: usize,
    /// The items of the Source Sequence (300A,0210).
    pub sources: usize,
}

/// One control point as the generator writes it: what it holds itself.
struct PointSpec {
    gantry: Option<f64>,
    gantry_direction: Option<&'static str>,
    collimator: Option<f64>,
    couch: Option<f64>,
    x: Option<[f64; 2]>,
    y: Option<[f64; 2]>,
    /// Device types: `ASYMX`/`ASYMY` or `X`/`Y`.
    asymmetric: bool,
    mlc: Option<Vec<f64>>,
    weight: String,
}

impl PointSpec {
    fn weight_only(weight: &str) -> Self {
        PointSpec {
            gantry: None,
            gantry_direction: None,
            collimator: None,
            couch: None,
            x: None,
            y: None,
            asymmetric: false,
            mlc: None,
            weight: weight.to_owned(),
        }
    }
}

/// One beam as the generator writes it.
struct BeamSpec {
    number: &'static str,
    name: &'static str,
    beam_type: &'static str,
    radiation_type: &'static str,
    /// Its Beam Meterset in the Fraction Group; `None` for no item.
    meterset: Option<&'static str>,
    applicator: bool,
    points: Vec<PointSpec>,
}

/// A number as a DS value: the shortest text that reads back as it.
fn ds(value: f64) -> String {
    format!("{value}")
}

/// The MLC of `ARC1` at control point `i`: bank A, then bank B. Pairs 0, 1,
/// 18 and 19 are closed, both leaves at one place; the others open.
fn arc_mlc(i: usize) -> Vec<f64> {
    let closed = |pair: usize| !(2..MLC_PAIRS - 2).contains(&pair);
    let a: Vec<f64> = (0..MLC_PAIRS)
        .map(|pair| {
            if closed(pair) {
                0.5 * (i % 4) as f64
            } else {
                -5.0 - 2.5 * ((i + pair) % 7) as f64
            }
        })
        .collect();
    let b: Vec<f64> = (0..MLC_PAIRS)
        .map(|pair| {
            if closed(pair) {
                0.5 * (i % 4) as f64
            } else {
                5.0 + 1.5 * ((3 * i + pair) % 5) as f64
            }
        })
        .collect();
    a.into_iter().chain(b).collect()
}

/// The MLC of `STATIC2`: every pair open, 15 mm each side.
fn static_mlc() -> Vec<f64> {
    let mut leaves = vec![-15.0; MLC_PAIRS];
    leaves.extend(vec![15.0; MLC_PAIRS]);
    leaves
}

/// The Cumulative Meterset Weight of `ARC1`'s control point `i`.
fn arc_weight(i: usize) -> String {
    let last = (ARC_CONTROL_POINTS - 1) as f64;
    format!("{:.6}", i as f64 / last)
}

/// The photon plan's beams, as written.
fn photon_beams() -> Vec<BeamSpec> {
    let arc = (0..ARC_CONTROL_POINTS)
        .map(|i| {
            let first = i == 0;
            PointSpec {
                gantry: Some(((181 + 2 * i) % 360) as f64),
                gantry_direction: first.then_some("CW"),
                collimator: first.then_some(30.0),
                couch: first.then_some(0.0),
                x: first.then_some([-50.0, 50.0]),
                y: first.then_some([-60.0, 60.0]),
                asymmetric: true,
                mlc: Some(arc_mlc(i)),
                weight: arc_weight(i),
            }
        })
        .collect();
    let static2 = vec![
        PointSpec {
            gantry: Some(90.0),
            gantry_direction: Some("NONE"),
            collimator: Some(10.0),
            couch: Some(350.0),
            x: Some([-40.0, 40.0]),
            y: Some([-45.0, 45.0]),
            asymmetric: false,
            mlc: Some(static_mlc()),
            weight: "0".to_owned(),
        },
        PointSpec::weight_only("1"),
    ];
    let nomu = vec![
        PointSpec {
            gantry: Some(270.0),
            gantry_direction: Some("NONE"),
            collimator: Some(0.0),
            couch: Some(0.0),
            x: Some([-30.0, 30.0]),
            y: Some([-30.0, 30.0]),
            asymmetric: false,
            mlc: None,
            weight: "0".to_owned(),
        },
        PointSpec::weight_only("1"),
    ];
    vec![
        BeamSpec {
            number: "1",
            name: "ARC1",
            beam_type: "DYNAMIC",
            radiation_type: "PHOTON",
            meterset: Some("250"),
            applicator: false,
            points: arc,
        },
        BeamSpec {
            number: "2",
            name: "STATIC2",
            beam_type: "STATIC",
            radiation_type: "PHOTON",
            meterset: Some("100"),
            applicator: false,
            points: static2,
        },
        BeamSpec {
            number: "3",
            name: "NOMU",
            beam_type: "STATIC",
            radiation_type: "PHOTON",
            meterset: None,
            applicator: false,
            points: nomu,
        },
    ]
}

/// The electron plan's beam, as written.
fn electron_beams() -> Vec<BeamSpec> {
    vec![BeamSpec {
        number: "1",
        name: "E1",
        beam_type: "STATIC",
        radiation_type: "ELECTRON",
        meterset: Some("200"),
        applicator: true,
        points: vec![
            PointSpec {
                gantry: Some(0.0),
                gantry_direction: Some("NONE"),
                collimator: Some(0.0),
                couch: None,
                x: Some([-50.0, 50.0]),
                y: Some([-50.0, 50.0]),
                asymmetric: false,
                mlc: None,
                weight: "0".to_owned(),
            },
            PointSpec::weight_only("1"),
        ],
    }]
}

/// The elements of one control point.
fn point_elements(index: usize, point: &PointSpec) -> Vec<Element> {
    let mut elements = vec![
        t(0x300A_0112, "IS", &index.to_string()),
        t(0x300A_0134, "DS", &point.weight),
    ];
    let angle = |tag, value: Option<f64>| value.map(|v| t(tag, "DS", &ds(v)));
    elements.extend(angle(0x300A_011E, point.gantry));
    elements.extend(point.gantry_direction.map(|d| t(0x300A_011F, "CS", d)));
    elements.extend(angle(0x300A_0120, point.collimator));
    elements.extend(angle(0x300A_0122, point.couch));
    let device = |kind: &'static str, positions: &[f64]| {
        let text: Vec<String> = positions.iter().map(|p| ds(*p)).collect();
        vec![
            t(0x300A_00B8, "CS", kind),
            t(0x300A_011C, "DS", &text.join("\\")),
        ]
    };
    let mut devices = Vec::new();
    if let Some(x) = point.x {
        devices.push(device(if point.asymmetric { "ASYMX" } else { "X" }, &x));
    }
    if let Some(y) = point.y {
        devices.push(device(if point.asymmetric { "ASYMY" } else { "Y" }, &y));
    }
    if let Some(mlc) = &point.mlc {
        devices.push(device("MLCX", mlc));
    }
    if !devices.is_empty() {
        elements.push(seq(0x300A_011A, devices));
    }
    if index == 0 {
        elements.push(t(0x300A_0114, "DS", "6"));
        elements.push(t(0x300A_012C, "DS", "0\\0\\0"));
    }
    elements
}

/// The elements of one beam's Beam Sequence item.
fn beam_elements(beam: &BeamSpec) -> Vec<Element> {
    let has_mlc = beam.points.iter().any(|p| p.mlc.is_some());
    let asymmetric = beam.points.iter().any(|p| p.asymmetric);
    let device = |kind: &'static str, pairs: usize| {
        vec![
            t(0x300A_00B8, "CS", kind),
            t(0x300A_00BC, "IS", &pairs.to_string()),
        ]
    };
    let mut devices = vec![
        device(if asymmetric { "ASYMX" } else { "X" }, 1),
        device(if asymmetric { "ASYMY" } else { "Y" }, 1),
    ];
    if has_mlc {
        devices.push(device("MLCX", MLC_PAIRS));
    }
    let mut elements = vec![
        t(0x300A_00B2, "SH", "SYNLINAC"),
        t(0x300A_00B3, "CS", "MU"),
        seq(0x300A_00B6, devices),
        t(0x300A_00C0, "IS", beam.number),
        t(0x300A_00C2, "LO", beam.name),
        t(0x300A_00C4, "CS", beam.beam_type),
        t(0x300A_00C6, "CS", beam.radiation_type),
        t(0x300A_00CE, "CS", "TREATMENT"),
        t(0x300A_00D0, "IS", "0"),
        t(0x300A_00E0, "IS", "0"),
        t(0x300A_00ED, "IS", "0"),
        t(0x300A_00F0, "IS", "0"),
        t(0x300A_010E, "DS", "1"),
        t(0x300A_0110, "IS", &beam.points.len().to_string()),
        seq(
            0x300A_0111,
            beam.points
                .iter()
                .enumerate()
                .map(|(index, point)| point_elements(index, point))
                .collect(),
        ),
    ];
    if beam.applicator {
        elements.push(seq(
            0x300A_0107,
            vec![vec![
                t(0x300A_0108, "SH", "A10"),
                t(0x300A_0109, "CS", "ELECTRON_SQUARE"),
            ]],
        ));
    }
    elements
}

/// The Fraction Group Sequence of a plan of `beams`: one Referenced Beam
/// item per beam, with its Beam Meterset where it has one (Type 3), so a
/// beam with no meterset is one MU scaling leaves out.
fn fraction_group(beams: &[BeamSpec]) -> Element {
    let referenced = beams
        .iter()
        .map(|beam| {
            let mut item = Vec::new();
            if let Some(meterset) = beam.meterset {
                item.push(t(0x300A_0086, "DS", meterset));
            }
            item.push(t(0x300C_0006, "IS", beam.number));
            item
        })
        .collect();
    seq(
        0x300A_0070,
        vec![vec![
            t(0x300A_0071, "IS", "1"),
            t(0x300A_0078, "IS", "1"),
            t(0x300A_0080, "IS", &beams.len().to_string()),
            t(0x300A_00A0, "IS", "0"),
            seq(0x300C_0004, referenced),
        ]],
    )
}

/// The elements every plan of the session has: the corpus patient and
/// study, a series of its own numbered `series_number`, and its label.
fn plan_base(
    study: &Study,
    rng: &mut Rng,
    series_number: u32,
    label: &str,
    geometry: &str,
) -> Vec<Element> {
    let (series, sop) = (rng.uid(), rng.uid());
    let mut elements = common(study, ObjectKind::RtPlan, &series, series_number, &sop);
    elements.extend(rt_series());
    elements.extend([
        t(0x300A_0002, "SH", label),
        t(0x300A_0006, "DA", crate::objects::DATE),
        t(0x300A_0007, "TM", crate::objects::TIME),
        t(0x300A_000C, "CS", geometry),
    ]);
    elements
}

/// A photon or electron plan of `beams`.
fn beam_plan(
    study: &Study,
    rng: &mut Rng,
    series_number: u32,
    label: &str,
    beams: &[BeamSpec],
) -> Object {
    let mut elements = plan_base(study, rng, series_number, label, "PATIENT");
    elements.push(fraction_group(beams));
    elements.push(seq(0x300A_00B0, beams.iter().map(beam_elements).collect()));
    finish(elements)
}

/// The RT Ion Plan.
fn ion_plan(study: &Study, rng: &mut Rng) -> Object {
    let mut elements = plan_base(study, rng, 402, "IONPLAN", "PATIENT");
    for element in &mut elements {
        if element.tag == SOP_CLASS_UID {
            *element = t(SOP_CLASS_UID, "UI", ION_PLAN_CLASS);
        }
    }
    let beam = |number: &str, name: &str| {
        vec![
            t(0x300A_00B2, "SH", "SYNPROTON"),
            t(0x300A_00C0, "IS", number),
            t(0x300A_00C2, "LO", name),
            t(0x300A_00C4, "CS", "STATIC"),
            t(0x300A_00C6, "CS", "PROTON"),
            t(0x300A_0110, "IS", "0"),
        ]
    };
    elements.push(seq(0x300A_03A2, vec![beam("1", "P1"), beam("2", "P2")]));
    finish(elements)
}

/// The brachytherapy plan.
fn brachy_plan(study: &Study, rng: &mut Rng) -> Object {
    let mut elements = plan_base(study, rng, 403, "BRACHY", "PATIENT");
    let setup = |number: &str| {
        vec![
            t(0x300A_0232, "CS", "FLETCHER"),
            t(0x300A_0234, "IS", number),
            t(0x300A_0236, "LO", &format!("SETUP{number}")),
        ]
    };
    elements.extend([
        t(0x300A_0200, "CS", "INTRACAVITARY"),
        t(0x300A_0202, "CS", "HDR"),
        seq(
            0x300A_0210,
            vec![vec![
                t(0x300A_0212, "IS", "1"),
                t(0x300A_0214, "CS", "POINT"),
                t(0x300A_0226, "LO", "IR192"),
            ]],
        ),
        seq(0x300A_0230, vec![setup("1"), setup("2")]),
    ]);
    finish(elements)
}

/// The plans session from `seed`: see the module documentation.
pub fn plans_session(seed: u64) -> Vec<CorpusFile> {
    let (_, plans) = plan_objects(seed);
    let mut files = session(seed, &SessionSpec::SMALL);
    files.extend(plans.into_iter().map(|(name, object)| CorpusFile {
        name: name.to_owned(),
        bytes: encode(&object, &EXPLICIT_LE),
    }));
    files
}

/// The study of the plans session from `seed`, and its four plans, each
/// with its name.
fn plan_objects(seed: u64) -> (Study, Vec<(&'static str, Object)>) {
    let study_uid = session_objects(seed, &SessionSpec::SMALL)
        .find_map(|(_, object)| object.text(0x0020_000D).map(str::to_owned))
        .unwrap_or_default();
    let study = Study {
        study_uid,
        for_a: String::new(),
        for_b: String::new(),
        for_c: String::new(),
    };
    let mut rng = Rng::new(seed ^ 0x0070_6C61_6E73);
    let plans = [
        (
            PHOTON_PLAN,
            beam_plan(&study, &mut rng, 400, "PHOTON", &photon_beams()),
        ),
        (
            ELECTRON_PLAN,
            beam_plan(&study, &mut rng, 401, "ELECTRON", &electron_beams()),
        ),
        (ION_PLAN, ion_plan(&study, &mut rng)),
        (BRACHY_PLAN, brachy_plan(&study, &mut rng)),
    ];
    (study, plans.into())
}

/// An RT Dose of the plan `plan`, a SOP Instance UID: Dose Summation Type
/// PLAN, no pixel data.
fn plan_dose(study: &Study, rng: &mut Rng, series_number: u32, plan: &str) -> Object {
    let (series, sop) = (rng.uid(), rng.uid());
    let mut elements = common(study, ObjectKind::RtDose, &series, series_number, &sop);
    elements.extend(rt_series());
    elements.extend([
        t(0x3004_0002, "CS", "GY"),
        t(0x3004_0004, "CS", "PHYSICAL"),
        t(0x3004_000A, "CS", "PLAN"),
        t(0x3004_000E, "DS", "0.0001"),
        seq(
            0x300C_0002,
            vec![sop_reference(ObjectKind::RtPlan.sop_class_uid(), plan)],
        ),
    ]);
    finish(elements)
}

/// The plan of two Fraction Groups: see the module documentation.
fn two_group_plan(study: &Study, rng: &mut Rng) -> Object {
    let beam = |number: &'static str, name: &'static str, gantry: f64| BeamSpec {
        number,
        name,
        beam_type: "STATIC",
        radiation_type: "PHOTON",
        meterset: None,
        applicator: false,
        points: vec![
            PointSpec {
                gantry: Some(gantry),
                gantry_direction: Some("NONE"),
                collimator: Some(0.0),
                couch: Some(0.0),
                x: Some([-40.0, 40.0]),
                y: Some([-40.0, 40.0]),
                asymmetric: false,
                mlc: None,
                weight: "0".to_owned(),
            },
            PointSpec::weight_only("1"),
        ],
    };
    let beams = [beam("1", "G1", 0.0), beam("2", "G2", 180.0)];
    let mut elements = plan_base(study, rng, 412, "TWOGROUP", "PATIENT");
    let groups = TWO_GROUP_METERSETS
        .iter()
        .enumerate()
        .map(|(index, metersets)| {
            vec![
                t(0x300A_0071, "IS", &(index + 1).to_string()),
                t(0x300A_0078, "IS", "1"),
                t(0x300A_0080, "IS", &metersets.len().to_string()),
                t(0x300A_00A0, "IS", "0"),
                seq(
                    0x300C_0004,
                    metersets
                        .iter()
                        .map(|(number, meterset)| {
                            vec![
                                t(0x300A_0084, "DS", "2"),
                                t(0x300A_0086, "DS", meterset),
                                t(0x300C_0006, "IS", number),
                            ]
                        })
                        .collect(),
                ),
            ]
        })
        .collect();
    elements.push(seq(0x300A_0070, groups));
    elements.push(seq(0x300A_00B0, beams.iter().map(beam_elements).collect()));
    finish(elements)
}

/// The MU session from `seed`: see the module documentation.
pub fn mu_session(seed: u64) -> Vec<CorpusFile> {
    let (study, plans) = plan_objects(seed);
    let uid = |name: &str| {
        plans
            .iter()
            .find(|(plan, _)| *plan == name)
            .and_then(|(_, object)| object.text(0x0008_0018))
            .unwrap_or_default()
            .to_owned()
    };
    let (photon, electron) = (uid(PHOTON_PLAN), uid(ELECTRON_PLAN));
    let mut rng = Rng::new(seed ^ 0x006D_7573_6361_6C65);
    let added = [
        (PHOTON_DOSE, plan_dose(&study, &mut rng, 410, &photon)),
        (ELECTRON_DOSE, plan_dose(&study, &mut rng, 411, &electron)),
        (TWO_GROUP_PLAN, two_group_plan(&study, &mut rng)),
    ];
    let mut files = plans_session(seed);
    files.extend(added.into_iter().map(|(name, object)| CorpusFile {
        name: name.to_owned(),
        bytes: encode(&object, &EXPLICIT_LE),
    }));
    files
}

/// The RT Structure Set [`structure_session`] labels.
pub const LABELLED_RTSTRUCT: &str = "rt/rtstruct-01.dcm";
/// The name, and observation label, of its one structure.
pub const LABELLED_ROI: &str = "PTV";

/// [`mu_session`], with [`LABELLED_RTSTRUCT`]'s RT ROI Observations item
/// given a ROI Observation Label (3006,0085) of [`LABELLED_ROI`], its
/// structure's ROI Name: see the module documentation.
pub fn structure_session(seed: u64) -> Vec<CorpusFile> {
    let labelled = session_objects(seed, &SessionSpec::SMALL)
        .find(|(name, _)| *name == LABELLED_RTSTRUCT)
        .map(|(name, mut object)| {
            for element in &mut object.elements {
                if element.tag != 0x3006_0080 {
                    continue;
                }
                if let Value::Sequence { items, .. } = &mut element.value {
                    for item in items {
                        item.elements.push(t(0x3006_0085, "SH", LABELLED_ROI));
                        item.elements.sort_by_key(|element| element.tag);
                    }
                }
            }
            CorpusFile {
                name,
                bytes: encode(&object, &EXPLICIT_LE),
            }
        })
        .expect("the session has a structure set");
    mu_session(seed)
        .into_iter()
        .map(|file| {
            if file.name == labelled.name {
                labelled.clone()
            } else {
                file
            }
        })
        .collect()
}

/// The small session's RT Plan, to which [`oblique_session`] adds a beam.
pub const OBLIQUE_PLAN: &str = "rt/rtplan-01.dcm";

/// The name of the beam [`oblique_session`] adds.
pub const OBLIQUE_BEAM: &str = "G40";

/// Its Gantry Angle (300A,011E), in degrees.
pub const OBLIQUE_GANTRY: f64 = 40.0;

/// Its Isocenter Position (300A,012C), in mm: the planning CT's middle
/// slice, at the centre of its 16 mm square (its pixel centres run from
/// −8 to 7 mm).
pub const OBLIQUE_ISOCENTRE: [f64; 3] = [0.0, 0.0, 2.0];

/// The small session, its RT Plan ([`OBLIQUE_PLAN`]) given a third static
/// photon beam, [`OBLIQUE_BEAM`], for oblique reformats (11.3): Gantry
/// Angle [`OBLIQUE_GANTRY`], collimator and couch at 0 and its Isocenter
/// Position [`OBLIQUE_ISOCENTRE`] at its first control point, of two. The
/// plan's other beams are as they are.
pub fn oblique_session(seed: u64) -> Vec<CorpusFile> {
    let [x, y, z] = OBLIQUE_ISOCENTRE;
    let beam = vec![
        t(0x300A_00C0, "IS", "3"),
        t(0x300A_00C2, "LO", OBLIQUE_BEAM),
        t(0x300A_00C4, "CS", "STATIC"),
        t(0x300A_00C6, "CS", "PHOTON"),
        t(0x300A_0110, "IS", "2"),
        seq(
            0x300A_0111,
            vec![
                vec![
                    t(0x300A_0112, "IS", "0"),
                    t(0x300A_011E, "DS", &OBLIQUE_GANTRY.to_string()),
                    t(0x300A_0120, "DS", "0"),
                    t(0x300A_0122, "DS", "0"),
                    t(0x300A_012C, "DS", &format!("{x}\\{y}\\{z}")),
                    t(0x300A_0134, "DS", "0"),
                ],
                vec![t(0x300A_0112, "IS", "1"), t(0x300A_0134, "DS", "1")],
            ],
        ),
    ];
    with_beam_added(seed, &SessionSpec::SMALL, OBLIQUE_PLAN, beam)
}

/// The small session from `seed`, its plan `plan` given `beam` after its
/// own beams; every other file as it is.
fn with_beam_added(
    seed: u64,
    spec: &SessionSpec,
    plan: &str,
    beam: Vec<Element>,
) -> Vec<CorpusFile> {
    let Value::Sequence { items: added, .. } = seq(0x300A_00B0, vec![beam]).value else {
        unreachable!("a sequence");
    };
    session_objects(seed, spec)
        .map(|(name, mut object)| {
            if name == plan {
                for element in &mut object.elements {
                    if element.tag != 0x300A_00B0 {
                        continue;
                    }
                    if let Value::Sequence { items, .. } = &mut element.value {
                        items.extend(added.iter().cloned());
                    }
                }
            }
            CorpusFile {
                bytes: encode(&object, &EXPLICIT_LE),
                name,
            }
        })
        .collect()
}

/// The small session's RT Plan, to which [`stepping_session`] adds an arc.
pub const STEPPING_PLAN: &str = "rt/rtplan-01.dcm";

/// The name of the arc [`stepping_session`] adds.
pub const STEPPING_BEAM: &str = "ARC";

/// The Gantry Angle (300A,011E) each of its control points holds, in
/// degrees, one per control point.
pub const STEPPING_GANTRY: [f64; 5] = [180.0, 225.0, 270.0, 315.0, 0.0];

/// The small session, its RT Plan ([`STEPPING_PLAN`]) given a third beam,
/// [`STEPPING_BEAM`], a photon arc of one control point per
/// [`STEPPING_GANTRY`], for control-point stepping (11.11). Each control
/// point holds its Gantry Angle and Cumulative Meterset Weight. The first
/// also holds collimator 30 and couch 0, its Isocenter Position
/// [`OBLIQUE_ISOCENTRE`] in the planning CT, ASYMX jaws −50 / 50, ASYMY
/// −60 / 60 and an MLCX of four leaf pairs, all open, 20, 10, 10 and 20 mm
/// wide; the third holds ASYMY −40 / 40 and the MLCX with its two middle
/// pairs closed. Every value a control point does not hold is inherited.
/// The plan's other beams are as they are.
pub fn stepping_session(seed: u64) -> Vec<CorpusFile> {
    with_beam_added(
        seed,
        &SessionSpec::SMALL,
        STEPPING_PLAN,
        stepping_beam(Vec::new()),
    )
}

/// The Leaf Position Boundaries (300A,00BE) of [`bev_session`]'s MLCX, in
/// mm: four pairs, 10 mm wide.
pub const BEV_LEAF_BOUNDARIES: [f64; 5] = [-20.0, -10.0, 0.0, 10.0, 20.0];

/// [`stepping_session`], its arc given a Beam Limiting Device Sequence
/// (300A,00B6) of ASYMX, ASYMY and an MLCX of four leaf pairs with
/// [`BEV_LEAF_BOUNDARIES`], so the beam's-eye view (11.12) can draw its
/// leaves: at the first control point every pair is open, at the third the
/// two middle pairs are closed.
pub fn bev_session(seed: u64) -> Vec<CorpusFile> {
    bev_session_of(seed, &SessionSpec::SMALL)
}

/// [`bev_session`] made from the session `spec` in place of the small one:
/// the pilot gate's DRR frame rate (11.13) draws the arc over the pilot CT
/// ([`SessionSpec::PILOT_CT`]).
pub fn bev_session_of(seed: u64, spec: &SessionSpec) -> Vec<CorpusFile> {
    let device =
        |kind: &str, pairs: &str| vec![t(0x300A_00B8, "CS", kind), t(0x300A_00BC, "IS", pairs)];
    let mut mlc = device("MLCX", &(BEV_LEAF_BOUNDARIES.len() - 1).to_string());
    let bounds: Vec<String> = BEV_LEAF_BOUNDARIES.iter().map(|b| ds(*b)).collect();
    mlc.push(t(0x300A_00BE, "DS", &bounds.join("\\")));
    let layout = seq(
        0x300A_00B6,
        vec![device("ASYMX", "1"), device("ASYMY", "1"), mlc],
    );
    with_beam_added(seed, spec, STEPPING_PLAN, stepping_beam(vec![layout]))
}

/// [`stepping_session`]'s arc, with `extra` after its Beam Number.
fn stepping_beam(extra: Vec<Element>) -> Vec<Element> {
    let [x, y, z] = OBLIQUE_ISOCENTRE;
    let device = |kind: &str, positions: &str| {
        vec![t(0x300A_00B8, "CS", kind), t(0x300A_011C, "DS", positions)]
    };
    let last = (STEPPING_GANTRY.len() - 1) as f64;
    let points = STEPPING_GANTRY
        .iter()
        .enumerate()
        .map(|(i, gantry)| {
            let mut point = vec![t(0x300A_0112, "IS", &i.to_string())];
            match i {
                0 => point.push(seq(
                    0x300A_011A,
                    vec![
                        device("ASYMX", "-50\\50"),
                        device("ASYMY", "-60\\60"),
                        device("MLCX", "-10\\-5\\-5\\-10\\10\\5\\5\\10"),
                    ],
                )),
                2 => point.push(seq(
                    0x300A_011A,
                    vec![
                        device("ASYMY", "-40\\40"),
                        device("MLCX", "-10\\0\\0\\-10\\10\\0\\0\\10"),
                    ],
                )),
                _ => {}
            }
            point.push(t(0x300A_011E, "DS", &ds(*gantry)));
            if i == 0 {
                point.extend([
                    t(0x300A_0120, "DS", "30"),
                    t(0x300A_0122, "DS", "0"),
                    t(0x300A_012C, "DS", &format!("{x}\\{y}\\{z}")),
                ]);
            }
            point.push(t(0x300A_0134, "DS", &ds(i as f64 / last)));
            point
        })
        .collect();
    let mut beam = extra;
    beam.extend([
        t(0x300A_00C0, "IS", "3"),
        t(0x300A_00C2, "LO", STEPPING_BEAM),
        t(0x300A_00C4, "CS", "DYNAMIC"),
        t(0x300A_00C6, "CS", "PHOTON"),
        t(0x300A_0110, "IS", &STEPPING_GANTRY.len().to_string()),
        seq(0x300A_0111, points),
    ]);
    beam
}

/// The known answers of `beams`: each value in force at each control
/// point, worked out by the rule the module documentation gives.
fn known(beams: Vec<BeamSpec>) -> Vec<KnownBeam> {
    fn held<T: Clone>(own: Option<T>, last: &mut Option<T>) -> KnownValue<T> {
        match own {
            Some(value) => {
                *last = Some(value.clone());
                KnownValue::own(value)
            }
            None => match last {
                Some(value) => KnownValue::inherited(value.clone()),
                None => KnownValue::absent(),
            },
        }
    }
    beams
        .into_iter()
        .map(|beam| {
            let meterset: Option<f64> = beam.meterset.map(|m| m.parse().unwrap());
            let (mut gantry, mut collimator, mut couch) = (None, None, None);
            let mut jaws: [Option<f64>; 4] = [None; 4];
            let mut mlc = None;
            let control_points = beam
                .points
                .iter()
                .enumerate()
                .map(|(index, point)| {
                    let own_jaws = [
                        point.x.map(|x| x[0]),
                        point.x.map(|x| x[1]),
                        point.y.map(|y| y[0]),
                        point.y.map(|y| y[1]),
                    ];
                    let weight: f64 = point.weight.parse().unwrap();
                    KnownControlPoint {
                        index,
                        gantry: held(point.gantry, &mut gantry),
                        collimator: held(point.collimator, &mut collimator),
                        couch: held(point.couch, &mut couch),
                        cumulative_mu: meterset.map(|m| weight / 1.0 * m),
                        jaws: std::array::from_fn(|i| held(own_jaws[i], &mut jaws[i])),
                        mlc: held(point.mlc.clone(), &mut mlc),
                    }
                })
                .collect();
            KnownBeam {
                number: beam.number,
                name: beam.name,
                beam_type: beam.beam_type,
                radiation_type: beam.radiation_type,
                meterset,
                control_points,
            }
        })
        .collect()
}

/// The beams of [`PHOTON_PLAN`], as the plan view shows them.
pub fn photon_plan_beams() -> Vec<KnownBeam> {
    known(photon_beams())
}

/// The beam of [`ELECTRON_PLAN`], as the plan view shows it.
pub fn electron_plan_beams() -> Vec<KnownBeam> {
    known(electron_beams())
}

/// The summary of [`ION_PLAN`].
pub fn ion_plan_summary() -> KnownPlanSummary {
    KnownPlanSummary {
        label: "IONPLAN",
        plan_type: "RT Ion Plan",
        ion_beams: 2,
        application_setups: 0,
        sources: 0,
    }
}

/// The summary of [`BRACHY_PLAN`].
pub fn brachy_plan_summary() -> KnownPlanSummary {
    KnownPlanSummary {
        label: "BRACHY",
        plan_type: "Brachytherapy plan",
        ion_beams: 0,
        application_setups: 2,
        sources: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_SEED;
    use sigiledit_dicom::{DataSet, DicomFile, LoadMode, Value as DicomValue, parse_bytes};

    fn parsed(files: &[CorpusFile], name: &str) -> DicomFile {
        let file = files.iter().find(|f| f.name == name).unwrap();
        parse_bytes(&file.bytes, LoadMode::Full).unwrap()
    }

    fn text(data_set: &DataSet, tag: u32) -> Option<String> {
        match &data_set.get(tag)?.value {
            DicomValue::Bytes(bytes) => Some(
                String::from_utf8_lossy(bytes)
                    .trim_matches(|c| c == '\0' || c == ' ')
                    .to_owned(),
            ),
            _ => None,
        }
    }

    fn number(data_set: &DataSet, tag: u32) -> Option<f64> {
        text(data_set, tag).map(|t| t.parse().unwrap())
    }

    fn numbers(data_set: &DataSet, tag: u32) -> Vec<f64> {
        text(data_set, tag)
            .unwrap()
            .split('\\')
            .map(|t| t.trim().parse().unwrap())
            .collect()
    }

    fn items(data_set: &DataSet, tag: u32) -> Vec<DataSet> {
        match data_set.get(tag).map(|e| &e.value) {
            Some(DicomValue::Sequence(sequence)) => sequence
                .items
                .iter()
                .map(|item| item.data_set.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn the_oblique_session_adds_a_gantry_40_beam_and_changes_nothing_else() {
        let plain = crate::session(DEFAULT_SEED, &SessionSpec::SMALL);
        let oblique = oblique_session(DEFAULT_SEED);
        assert_eq!(oblique.len(), plain.len());
        for (file, before) in oblique.iter().zip(&plain) {
            assert_eq!(file.name, before.name);
            if file.name != OBLIQUE_PLAN {
                assert_eq!(file.bytes, before.bytes, "{}", file.name);
            }
        }
        let plan = parsed(&oblique, OBLIQUE_PLAN);
        let beams = items(&plan.body, 0x300A_00B0);
        assert_eq!(beams.len(), 3);
        let old = items(&parsed(&plain, OBLIQUE_PLAN).body, 0x300A_00B0);
        assert_eq!(beams[..2], old[..], "the other beams as they were");
        assert_eq!(text(&beams[2], 0x300A_00C2).as_deref(), Some(OBLIQUE_BEAM));
        let first = &items(&beams[2], 0x300A_0111)[0];
        assert_eq!(number(first, 0x300A_011E), Some(OBLIQUE_GANTRY));
        assert_eq!(number(first, 0x300A_0120), Some(0.0));
        assert_eq!(number(first, 0x300A_0122), Some(0.0));
        assert_eq!(numbers(first, 0x300A_012C), OBLIQUE_ISOCENTRE);
    }

    #[test]
    fn the_stepping_session_adds_an_arc_and_changes_nothing_else() {
        let plain = crate::session(DEFAULT_SEED, &SessionSpec::SMALL);
        let stepping = stepping_session(DEFAULT_SEED);
        assert_eq!(stepping.len(), plain.len());
        for (file, before) in stepping.iter().zip(&plain) {
            assert_eq!(file.name, before.name);
            if file.name != STEPPING_PLAN {
                assert_eq!(file.bytes, before.bytes, "{}", file.name);
            }
        }
        let plan = parsed(&stepping, STEPPING_PLAN);
        let beams = items(&plan.body, 0x300A_00B0);
        assert_eq!(beams.len(), 3);
        let old = items(&parsed(&plain, STEPPING_PLAN).body, 0x300A_00B0);
        assert_eq!(beams[..2], old[..], "the other beams as they were");
        assert_eq!(text(&beams[2], 0x300A_00C2).as_deref(), Some(STEPPING_BEAM));
        let points = items(&beams[2], 0x300A_0111);
        assert_eq!(points.len(), STEPPING_GANTRY.len());
        for (point, gantry) in points.iter().zip(STEPPING_GANTRY) {
            assert_eq!(number(point, 0x300A_011E), Some(gantry));
        }
        assert_eq!(numbers(&points[0], 0x300A_012C), OBLIQUE_ISOCENTRE);
        assert_eq!(items(&points[0], 0x300A_011A).len(), 3);
        assert_eq!(items(&points[1], 0x300A_011A).len(), 0, "inherited");
        assert_eq!(items(&points[2], 0x300A_011A).len(), 2);
    }

    // The pilot gate's DRR frame rate: the arc over another session's CT,
    // here the pilot CT's spec built with small images, so the test stays
    // quick.
    #[test]
    fn the_bev_session_of_another_spec_adds_the_arc_to_its_plan() {
        let spec = SessionSpec {
            image_size: 4,
            ..SessionSpec::PILOT_CT
        };
        let files = bev_session_of(DEFAULT_SEED, &spec);
        assert_eq!(files.len(), spec.file_count());
        let plan = parsed(&files, STEPPING_PLAN);
        let beams = items(&plan.body, 0x300A_00B0);
        assert_eq!(beams.len(), 3);
        assert_eq!(text(&beams[2], 0x300A_00C2).as_deref(), Some(STEPPING_BEAM));
        assert_eq!(items(&beams[2], 0x300A_00B6).len(), 3, "jaws and MLC");
        assert_eq!(
            bev_session(DEFAULT_SEED),
            bev_session_of(DEFAULT_SEED, &SessionSpec::SMALL)
        );
    }

    /// Checks `answers` against the beams of `file`, reading each control
    /// point's own values and carrying them forward here.
    fn check(file: &DicomFile, answers: &[KnownBeam]) {
        let beams = items(&file.body, 0x300A_00B0);
        assert_eq!(beams.len(), answers.len());
        let groups = items(&file.body, 0x300A_0070);
        let referenced = items(&groups[0], 0x300C_0004);
        for (beam, answer) in beams.iter().zip(answers) {
            assert_eq!(text(beam, 0x300A_00C0).as_deref(), Some(answer.number));
            assert_eq!(text(beam, 0x300A_00C2).as_deref(), Some(answer.name));
            assert_eq!(text(beam, 0x300A_00C4).as_deref(), Some(answer.beam_type));
            assert_eq!(
                text(beam, 0x300A_00C6).as_deref(),
                Some(answer.radiation_type)
            );
            let meterset = referenced
                .iter()
                .find(|r| text(r, 0x300C_0006).as_deref() == Some(answer.number))
                .and_then(|r| number(r, 0x300A_0086));
            assert_eq!(meterset, answer.meterset, "{}", answer.name);
            let final_weight = number(beam, 0x300A_010E).unwrap();
            let points = items(beam, 0x300A_0111);
            assert_eq!(points.len(), answer.control_points.len());
            let mut last: [Option<f64>; 7] = [None; 7];
            let mut last_mlc: Option<Vec<f64>> = None;
            for (point, known) in points.iter().zip(&answer.control_points) {
                assert_eq!(text(point, 0x300A_0112), Some(known.index.to_string()));
                let devices = items(point, 0x300A_011A);
                let device = |kinds: [&str; 2]| {
                    devices
                        .iter()
                        .find(|d| text(d, 0x300A_00B8).is_some_and(|k| kinds.contains(&k.as_str())))
                        .map(|d| numbers(d, 0x300A_011C))
                };
                let x = device(["X", "ASYMX"]);
                let y = device(["Y", "ASYMY"]);
                let own = [
                    number(point, 0x300A_011E),
                    number(point, 0x300A_0120),
                    number(point, 0x300A_0122),
                    x.as_ref().map(|x| x[0]),
                    x.as_ref().map(|x| x[1]),
                    y.as_ref().map(|y| y[0]),
                    y.as_ref().map(|y| y[1]),
                ];
                let expected = [
                    &known.gantry,
                    &known.collimator,
                    &known.couch,
                    &known.jaws[0],
                    &known.jaws[1],
                    &known.jaws[2],
                    &known.jaws[3],
                ];
                for (i, value) in own.iter().enumerate() {
                    let shown = value.or(last[i]);
                    assert_eq!(shown, expected[i].value, "{} {i}", answer.name);
                    assert_eq!(
                        value.is_none() && last[i].is_some(),
                        expected[i].inherited,
                        "{} {i}",
                        answer.name
                    );
                    if value.is_some() {
                        last[i] = *value;
                    }
                }
                let mlc = device(["MLCX", "MLCY"]);
                assert_eq!(mlc.clone().or(last_mlc.clone()), known.mlc.value);
                assert_eq!(mlc.is_none() && last_mlc.is_some(), known.mlc.inherited);
                if mlc.is_some() {
                    last_mlc = mlc;
                }
                let weight = number(point, 0x300A_0134).unwrap();
                assert_eq!(
                    meterset.map(|m| weight / final_weight * m),
                    known.cumulative_mu
                );
            }
        }
    }

    #[test]
    fn every_plan_parses_with_its_class() {
        let files = plans_session(DEFAULT_SEED);
        for (name, class) in [
            (PHOTON_PLAN, ObjectKind::RtPlan.sop_class_uid()),
            (ELECTRON_PLAN, ObjectKind::RtPlan.sop_class_uid()),
            (ION_PLAN, ION_PLAN_CLASS),
            (BRACHY_PLAN, ObjectKind::RtPlan.sop_class_uid()),
        ] {
            let file = parsed(&files, name);
            assert_eq!(text(&file.body, SOP_CLASS_UID).as_deref(), Some(class));
            assert_eq!(
                text(&file.body, 0x0010_0020).as_deref(),
                Some(crate::PATIENT_ID)
            );
        }
        for name in [ION_PLAN, BRACHY_PLAN] {
            assert!(parsed(&files, name).body.get(0x300A_00B0).is_none());
        }
        // One study, and a series and instance of its own for each.
        let uid = |name, tag| text(&parsed(&files, name).body, tag).unwrap();
        let rtplan = "rt/rtplan-01.dcm";
        let names = [rtplan, PHOTON_PLAN, ELECTRON_PLAN, ION_PLAN, BRACHY_PLAN];
        for name in names {
            assert_eq!(uid(name, 0x0020_000D), uid(rtplan, 0x0020_000D));
        }
        for tag in [0x0020_000E, 0x0008_0018] {
            let uids: std::collections::HashSet<String> =
                names.iter().map(|name| uid(name, tag)).collect();
            assert_eq!(uids.len(), names.len());
        }
    }

    #[test]
    fn the_known_answers_match_the_files() {
        let files = plans_session(DEFAULT_SEED);
        let photon = photon_plan_beams();
        check(&parsed(&files, PHOTON_PLAN), &photon);
        check(&parsed(&files, ELECTRON_PLAN), &electron_plan_beams());

        // The arc: 180 control points that cross 0°, with inherited
        // collimator, couch and jaws, and an MLC that moves each time.
        let arc = &photon[0];
        assert_eq!(arc.control_points.len(), ARC_CONTROL_POINTS);
        assert_eq!(arc.control_points[0].gantry.value, Some(181.0));
        assert_eq!(arc.control_points[89].gantry.value, Some(359.0));
        assert_eq!(arc.control_points[90].gantry.value, Some(1.0));
        let last = arc.control_points.last().unwrap();
        assert_eq!(last.gantry.value, Some(179.0));
        assert_eq!(last.cumulative_mu, Some(250.0));
        assert!(last.collimator.inherited && last.couch.inherited);
        assert!(last.jaws.iter().all(|jaw| jaw.inherited));
        assert!(!last.mlc.inherited);
        assert_ne!(arc.control_points[1].mlc, arc.control_points[2].mlc);
        // STATIC2's second control point inherits everything.
        let second = &photon[1].control_points[1];
        assert!(second.gantry.inherited && second.collimator.inherited);
        assert!(second.couch.inherited && second.mlc.inherited);
        // NOMU has no meterset.
        assert_eq!(photon[2].meterset, None);
        assert!(
            photon[2]
                .control_points
                .iter()
                .all(|p| p.cumulative_mu.is_none())
        );
        // The electron beam has no MLC and no couch angle.
        let electron = &electron_plan_beams()[0];
        assert!(
            electron
                .control_points
                .iter()
                .all(|p| p.mlc.value.is_none())
        );
        assert!(
            electron
                .control_points
                .iter()
                .all(|p| p.couch.value.is_none())
        );
    }

    #[test]
    fn the_summaries_match_the_files() {
        let files = plans_session(DEFAULT_SEED);
        for (name, answer) in [
            (ION_PLAN, ion_plan_summary()),
            (BRACHY_PLAN, brachy_plan_summary()),
        ] {
            let file = parsed(&files, name);
            assert_eq!(text(&file.body, 0x300A_0002).as_deref(), Some(answer.label));
            assert_eq!(items(&file.body, 0x300A_03A2).len(), answer.ion_beams);
            assert_eq!(
                items(&file.body, 0x300A_0230).len(),
                answer.application_setups
            );
            assert_eq!(items(&file.body, 0x300A_0210).len(), answer.sources);
        }
    }

    #[test]
    fn the_other_files_are_the_small_session() {
        let files = plans_session(DEFAULT_SEED);
        let small = session(DEFAULT_SEED, &SessionSpec::SMALL);
        assert_eq!(files.len(), small.len() + 4);
        assert_eq!(files[..small.len()], small[..]);
        let added: Vec<&str> = files[small.len()..]
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(added, [PHOTON_PLAN, ELECTRON_PLAN, ION_PLAN, BRACHY_PLAN]);
        assert_eq!(files, plans_session(DEFAULT_SEED));
        // No two names are one where case is ignored.
        let names: std::collections::HashSet<String> =
            files.iter().map(|f| f.name.to_lowercase()).collect();
        assert_eq!(names.len(), files.len());
    }

    #[test]
    fn the_mu_session_adds_two_doses_and_a_plan_of_two_groups() {
        let files = mu_session(DEFAULT_SEED);
        let plans = plans_session(DEFAULT_SEED);
        assert_eq!(
            files[..plans.len()],
            plans[..],
            "the plans session as it is"
        );
        let added: Vec<&str> = files[plans.len()..]
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(added, [PHOTON_DOSE, ELECTRON_DOSE, TWO_GROUP_PLAN]);
        assert_eq!(files, mu_session(DEFAULT_SEED));
        let names: std::collections::HashSet<String> =
            files.iter().map(|f| f.name.to_lowercase()).collect();
        assert_eq!(names.len(), files.len());
        // Each dose references its plan.
        for (dose, plan) in [(PHOTON_DOSE, PHOTON_PLAN), (ELECTRON_DOSE, ELECTRON_PLAN)] {
            let dose = parsed(&files, dose);
            let plan = parsed(&files, plan);
            assert_eq!(
                text(&dose.body, 0x0008_0016).as_deref(),
                Some(ObjectKind::RtDose.sop_class_uid())
            );
            assert_eq!(text(&dose.body, 0x3004_000A).as_deref(), Some("PLAN"));
            let reference = &items(&dose.body, 0x300C_0002)[0];
            assert_eq!(text(reference, 0x0008_1155), text(&plan.body, 0x0008_0018));
        }
        // The two groups hold the Beam Metersets they are said to.
        let plan = parsed(&files, TWO_GROUP_PLAN);
        assert_eq!(text(&plan.body, 0x300A_0002).as_deref(), Some("TWOGROUP"));
        let groups = items(&plan.body, 0x300A_0070);
        assert_eq!(groups.len(), 2);
        for (group, metersets) in groups.iter().zip(TWO_GROUP_METERSETS) {
            let held: Vec<(String, String)> = items(group, 0x300C_0004)
                .iter()
                .map(|beam| {
                    (
                        text(beam, 0x300C_0006).unwrap(),
                        text(beam, 0x300A_0086).unwrap(),
                    )
                })
                .collect();
            let expected: Vec<(String, String)> = metersets
                .iter()
                .map(|(number, meterset)| ((*number).to_owned(), (*meterset).to_owned()))
                .collect();
            assert_eq!(held, expected);
        }
        assert_eq!(items(&plan.body, 0x300A_00B0).len(), 2);
    }

    #[test]
    fn the_structure_session_labels_only_its_structure_set() {
        let files = structure_session(DEFAULT_SEED);
        let mu = mu_session(DEFAULT_SEED);
        assert_eq!(files.len(), mu.len());
        for (file, other) in files.iter().zip(&mu) {
            assert_eq!(file.name, other.name);
            if file.name != LABELLED_RTSTRUCT {
                assert_eq!(file.bytes, other.bytes, "{}", file.name);
            }
        }
        let rtstruct = parsed(&files, LABELLED_RTSTRUCT);
        let roi = &items(&rtstruct.body, 0x3006_0020)[0];
        assert_eq!(text(roi, 0x3006_0026).as_deref(), Some(LABELLED_ROI));
        let observation = &items(&rtstruct.body, 0x3006_0080)[0];
        assert_eq!(
            text(observation, 0x3006_0085).as_deref(),
            Some(LABELLED_ROI)
        );
        let tags: Vec<u32> = observation.elements.iter().map(|e| e.tag).collect();
        assert!(tags.is_sorted(), "{tags:x?}");
    }

    #[test]
    fn every_beam_of_the_photon_plan_has_a_referenced_beam_item() {
        let files = plans_session(DEFAULT_SEED);
        let plan = parsed(&files, PHOTON_PLAN);
        let group = &items(&plan.body, 0x300A_0070)[0];
        let referenced: Vec<(Option<String>, Option<String>)> = items(group, 0x300C_0004)
            .iter()
            .map(|beam| (text(beam, 0x300C_0006), text(beam, 0x300A_0086)))
            .collect();
        assert_eq!(
            referenced,
            [
                (Some("1".to_owned()), Some("250".to_owned())),
                (Some("2".to_owned()), Some("100".to_owned())),
                (Some("3".to_owned()), None),
            ]
        );
    }
}
