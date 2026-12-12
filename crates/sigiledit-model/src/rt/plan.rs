// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Plan as the plan view shows it (requirements 5.2 and 5.10).
//!
//! - [`scope`]: which plans have beams the view lists, and which only a
//!   summary (5.10). An RT Ion Plan is [`PlanScope::Ion`]; an RT Plan with
//!   a Brachy Application Setup Sequence (300A,0230) and no Beam Sequence
//!   (300A,00B0) is [`PlanScope::Brachy`]; any other RT Plan, photon or
//!   electron, is [`PlanScope::Beams`]. The semantic edits use the same
//!   rule.
//! - [`beams`]: the beams of the first top-level Beam Sequence, each with
//!   its Beam Meterset from the Fraction Group Sequence and its control
//!   points (5.2).
//! - [`summary`]: what the view shows of an ion or brachytherapy plan.
//! - [`Beam::is_arc`]: whether a beam is an arc (5.9): its first control
//!   point's Gantry Rotation Direction (300A,011F) is `CW` or `CC`. `NONE`,
//!   or no direction there, is a static beam, whatever later control points
//!   hold.
//!
//! # Values in force
//!
//! A control point leaves out a value that does not change from the one
//! before it. Each angle, and each beam-limiting device, is [`Held`] on its
//! own: [`Held::Own`] when the control point holds it, [`Held::Inherited`]
//! from the nearest earlier control point of the beam that holds it, and
//! [`Held::Absent`] when none does. A value that is present but is not a
//! number is not held.
//!
//! Devices come from the Beam Limiting Device Position Sequence
//! (300A,011A), by RT Beam Limiting Device Type (300A,00B8): `X` or `ASYMX`
//! gives X1 and X2, the first two Leaf/Jaw Positions (300A,011C); `Y` or
//! `ASYMY` gives Y1 and Y2; `MLCX` or `MLCY` gives the MLC, every position,
//! bank A first and then bank B. Where one control point has several items
//! of one kind, the first is taken.
//!
//! The MLC's layout comes from the beam's Beam Limiting Device Sequence
//! (300A,00B6) ([`Beam::mlc`], SE-78): the first item whose RT Beam
//! Limiting Device Type is `MLCX` or `MLCY`, with its Leaf Position
//! Boundaries (300A,00BE), when they are numbers, at least two, and in
//! ascending order.
//!
//! Cumulative MU is Cumulative Meterset Weight (300A,0134) ÷ Final
//! Cumulative Meterset Weight (300A,010E) × Beam Meterset, and `None` when
//! any of them is missing or not a number, or the final weight is 0.
//!
//! Only the file given is read, so a file with pending edits shows them.

use sigiledit_dicom::{DataSet, DicomFile, Item};

use super::{RtKind, kind, plain, same_number, sequence_items, text_value, top_items, values};
use crate::tags::NodePath;
use crate::text;

/// (300A,0002) RT Plan Label.
const RT_PLAN_LABEL: u32 = 0x300A_0002;
/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (300A,0070) Fraction Group Sequence.
const FRACTION_GROUP: u32 = 0x300A_0070;
/// (300C,0004) Referenced Beam Sequence.
const REFERENCED_BEAM: u32 = 0x300C_0004;
/// (300C,0006) Referenced Beam Number.
const REFERENCED_BEAM_NUMBER: u32 = 0x300C_0006;
/// (300A,0086) Beam Meterset.
const BEAM_METERSET: u32 = 0x300A_0086;
/// (300A,00B0) Beam Sequence.
const BEAM_SEQUENCE: u32 = 0x300A_00B0;
/// (300A,00B4) Source-Axis Distance.
const SOURCE_AXIS_DISTANCE: u32 = 0x300A_00B4;
/// (300A,00C0) Beam Number.
const BEAM_NUMBER: u32 = 0x300A_00C0;
/// (300A,00C2) Beam Name.
const BEAM_NAME: u32 = 0x300A_00C2;
/// (300A,00C4) Beam Type.
const BEAM_TYPE: u32 = 0x300A_00C4;
/// (300A,00C6) Radiation Type.
const RADIATION_TYPE: u32 = 0x300A_00C6;
/// (300A,010E) Final Cumulative Meterset Weight.
const FINAL_WEIGHT: u32 = 0x300A_010E;
/// (300A,0111) Control Point Sequence.
const CONTROL_POINTS: u32 = 0x300A_0111;
/// (300A,0112) Control Point Index.
const CONTROL_POINT_INDEX: u32 = 0x300A_0112;
/// (300A,00B6) Beam Limiting Device Sequence.
const DEVICE_SEQUENCE: u32 = 0x300A_00B6;
/// (300A,00BE) Leaf Position Boundaries.
const LEAF_BOUNDARIES: u32 = 0x300A_00BE;
/// (300A,011A) Beam Limiting Device Position Sequence.
const DEVICE_POSITIONS: u32 = 0x300A_011A;
/// (300A,00B8) RT Beam Limiting Device Type.
const DEVICE_TYPE: u32 = 0x300A_00B8;
/// (300A,011C) Leaf/Jaw Positions.
const LEAF_JAW_POSITIONS: u32 = 0x300A_011C;
/// (300A,011E) Gantry Angle.
pub const GANTRY_ANGLE: u32 = 0x300A_011E;
/// (300A,011F) Gantry Rotation Direction.
pub const GANTRY_ROTATION_DIRECTION: u32 = 0x300A_011F;
/// (300A,0120) Beam Limiting Device Angle.
pub const COLLIMATOR_ANGLE: u32 = 0x300A_0120;
/// (300A,0122) Patient Support Angle.
pub const COUCH_ANGLE: u32 = 0x300A_0122;
/// (300A,0134) Cumulative Meterset Weight.
const CUMULATIVE_WEIGHT: u32 = 0x300A_0134;
/// (300A,0210) Source Sequence.
const SOURCE_SEQUENCE: u32 = 0x300A_0210;
/// (300A,0230) Application Setup Sequence.
const APPLICATION_SETUP: u32 = 0x300A_0230;
/// (300A,03A2) Ion Beam Sequence.
const ION_BEAM_SEQUENCE: u32 = 0x300A_03A2;

/// What the plan view shows of a plan (5.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlanScope {
    /// A photon or electron RT Plan: its beams and control points.
    Beams,
    /// An RT Ion Plan: a summary.
    Ion,
    /// A brachytherapy RT Plan: a summary.
    Brachy,
}

impl PlanScope {
    /// The plan type a summary names: *RT Plan*, *RT Ion Plan* or
    /// *Brachytherapy plan*.
    pub fn plan_type(self) -> &'static str {
        match self {
            PlanScope::Beams => "RT Plan",
            PlanScope::Ion => "RT Ion Plan",
            PlanScope::Brachy => "Brachytherapy plan",
        }
    }
}

/// The scope of `file`: see the module documentation. `None` when it is not
/// an RT Plan or RT Ion Plan, by its SOP Class UID.
pub fn scope(file: &DicomFile) -> Option<PlanScope> {
    match kind(file)? {
        RtKind::IonPlan => Some(PlanScope::Ion),
        RtKind::Plan => {
            let has = |tag| file.body.get(tag).is_some();
            if has(APPLICATION_SETUP) && !has(BEAM_SEQUENCE) {
                Some(PlanScope::Brachy)
            } else {
                Some(PlanScope::Beams)
            }
        }
        _ => None,
    }
}

/// Whether `file` takes the semantic plan edits (5.10): MU scaling, and
/// the angle and isocenter edits. Only a photon or electron RT Plan does
/// ([`PlanScope::Beams`]); an RT Ion Plan, a brachytherapy plan and any
/// other file do not. The plan view and the commands' builders both ask.
pub fn is_editable(file: &DicomFile) -> bool {
    scope(file) == Some(PlanScope::Beams)
}

/// The plan as a message names it: its RT Plan Label (300A,0002), or,
/// without one, its SOP Instance UID (0008,0018), or *RT Plan*.
pub fn plan_name(file: &DicomFile) -> String {
    text_value(&file.body, RT_PLAN_LABEL, &text::charset_of(file))
        .or_else(|| plain(&file.body, SOP_INSTANCE_UID).filter(|uid| !uid.is_empty()))
        .unwrap_or_else(|| "RT Plan".to_owned())
}

/// A value at one control point: held there, in force from an earlier one,
/// or held by none.
#[derive(Clone, Debug, PartialEq)]
pub enum Held<T> {
    /// The control point holds it.
    Own(T),
    /// The nearest earlier control point of the beam that holds it holds
    /// this.
    Inherited(T),
    /// No control point up to this one holds it.
    Absent,
}

impl<T> Held<T> {
    /// The value in force; `None` when absent.
    pub fn value(&self) -> Option<&T> {
        match self {
            Held::Own(value) | Held::Inherited(value) => Some(value),
            Held::Absent => None,
        }
    }

    /// Whether the value is in force from an earlier control point.
    pub fn is_inherited(&self) -> bool {
        matches!(self, Held::Inherited(_))
    }
}

impl<T: Clone> Held<T> {
    /// What one control point shows: its own value, or `last`, the value in
    /// force before it, as inherited.
    pub(crate) fn from(own: Option<T>, last: &Option<T>) -> Self {
        match (own, last) {
            (Some(value), _) => Held::Own(value),
            (None, Some(value)) => Held::Inherited(value.clone()),
            (None, None) => Held::Absent,
        }
    }
}

/// One control point of a beam, with the values in force at it.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlPoint {
    /// Control Point Index (300A,0112), without padding; `None` when
    /// absent or empty.
    pub index: Option<String>,
    /// Gantry Angle (300A,011E), in degrees.
    pub gantry: Held<f64>,
    /// Beam Limiting Device Angle (300A,0120), in degrees.
    pub collimator: Held<f64>,
    /// Patient Support Angle (300A,0122), in degrees.
    pub couch: Held<f64>,
    /// The meterset delivered up to this control point, in MU: see the
    /// module documentation.
    pub cumulative_mu: Option<f64>,
    /// Cumulative Meterset Weight (300A,0134), as the control point holds
    /// it; `None` when absent or not a number.
    pub cumulative_weight: Option<f64>,
    /// The jaws X1, X2, Y1 and Y2, in mm.
    pub jaws: [Held<f64>; 4],
    /// The MLC's leaf positions, in mm: bank A, then bank B.
    pub mlc: Held<Vec<f64>>,
    /// Its item of the Control Point Sequence (300A,0111).
    pub path: NodePath,
}

/// One beam of a photon or electron plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Beam {
    /// Beam Number (300A,00C0); `None` when absent or empty.
    pub number: Option<String>,
    /// Beam Name (300A,00C2).
    pub name: Option<String>,
    /// Beam Type (300A,00C4): STATIC or DYNAMIC.
    pub beam_type: Option<String>,
    /// Radiation Type (300A,00C6): PHOTON, ELECTRON, …
    pub radiation_type: Option<String>,
    /// Beam Meterset (300A,0086) of the Referenced Beam item, in the
    /// Fraction Group Sequence (300A,0070), whose Referenced Beam Number
    /// is this beam's number; the first such item. `None` when there is
    /// none, or its value is not a number.
    pub meterset: Option<f64>,
    /// Source-Axis Distance (300A,00B4), in mm; `None` when absent or not
    /// a number.
    pub sad: Option<f64>,
    /// Gantry Rotation Direction (300A,011F) of its first control point,
    /// without padding: `CW`, `CC` or `NONE`; `None` when absent or empty,
    /// or when the beam has no control point.
    pub rotation: Option<String>,
    /// Its control points, in the order of its Control Point Sequence.
    pub control_points: Vec<ControlPoint>,
    /// Its item of the Beam Sequence (300A,00B0).
    pub path: NodePath,
    /// Its MLC, as its Beam Limiting Device Sequence describes it; `None`
    /// when it lists none (SE-78).
    pub mlc: Option<MlcDevice>,
}

/// Which way an MLC's leaves move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MlcKind {
    /// `MLCX`: along the beam limiting device's X.
    X,
    /// `MLCY`: along its Y.
    Y,
}

/// A beam's MLC, from its Beam Limiting Device Sequence (300A,00B6).
#[derive(Clone, Debug, PartialEq)]
pub struct MlcDevice {
    /// Which way its leaves move.
    pub kind: MlcKind,
    /// Its Leaf Position Boundaries (300A,00BE), in mm at the isocentre's
    /// plane, one more than its leaf pairs, ascending; `None` when absent,
    /// fewer than two, not numbers or not ascending.
    pub boundaries: Option<Vec<f64>>,
}

impl Beam {
    /// Whether the beam is an arc (5.9): its first control point's Gantry
    /// Rotation Direction is `CW` or `CC`.
    pub fn is_arc(&self) -> bool {
        matches!(self.rotation.as_deref(), Some("CW" | "CC"))
    }

    /// The beam as a command's title names it: its Beam Name, or, without
    /// one, its Beam Number, or *item n*, its place in the Beam Sequence
    /// from 1.
    pub fn label(&self) -> String {
        self.name
            .clone()
            .or_else(|| self.number.clone())
            .unwrap_or_else(|| {
                let item = self.path.levels.last().and_then(|level| level.item);
                format!("item {}", item.map_or(1, |item| item + 1))
            })
    }
}

/// A photon or electron plan: its label and its beams.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeamPlan {
    /// RT Plan Label (300A,0002), decoded; `None` when absent or empty.
    pub label: Option<String>,
    /// One per item of the first top-level Beam Sequence, in its order.
    pub beams: Vec<Beam>,
}

/// What the plan view shows of an ion or brachytherapy plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanSummary {
    /// RT Plan Label (300A,0002), decoded; `None` when absent or empty.
    pub label: Option<String>,
    /// The plan's scope, which names its type.
    pub scope: PlanScope,
    /// The items of the Ion Beam Sequence (300A,03A2).
    pub ion_beams: usize,
    /// The items of the Application Setup Sequence (300A,0230).
    pub application_setups: usize,
    /// The items of the Source Sequence (300A,0210).
    pub sources: usize,
}

impl PlanSummary {
    /// The plan type: *RT Ion Plan* or *Brachytherapy plan*.
    pub fn plan_type(&self) -> &'static str {
        self.scope.plan_type()
    }
}

/// The label and beams of `file`: see the module documentation.
pub fn beams(file: &DicomFile) -> BeamPlan {
    let charset = text::charset_of(file);
    let metersets = metersets(file);
    let beams = top_items(file, BEAM_SEQUENCE)
        .into_iter()
        .map(|(path, item)| {
            let data_set = &item.data_set;
            let number = text_value(data_set, BEAM_NUMBER, &charset);
            let meterset = number.as_deref().and_then(|number| {
                metersets
                    .iter()
                    .find(|(referenced, _)| same_number(referenced, number))
                    .and_then(|(_, meterset)| *meterset)
            });
            let rotation = items_of(data_set, CONTROL_POINTS)
                .first()
                .and_then(|first| plain(&first.data_set, GANTRY_ROTATION_DIRECTION))
                .filter(|direction| !direction.is_empty());
            let control_points = control_points(data_set, &path, meterset);
            Beam {
                mlc: mlc_device(data_set),
                rotation,
                name: text_value(data_set, BEAM_NAME, &charset),
                beam_type: text_value(data_set, BEAM_TYPE, &charset),
                radiation_type: text_value(data_set, RADIATION_TYPE, &charset),
                number,
                meterset,
                sad: number_of(data_set, SOURCE_AXIS_DISTANCE),
                control_points,
                path,
            }
        })
        .collect();
    BeamPlan {
        label: text_value(&file.body, RT_PLAN_LABEL, &charset),
        beams,
    }
}

/// The summary of `file`, shown as `scope`.
pub fn summary(file: &DicomFile, scope: PlanScope) -> PlanSummary {
    let count = |tag| top_items(file, tag).len();
    PlanSummary {
        label: text_value(&file.body, RT_PLAN_LABEL, &text::charset_of(file)),
        scope,
        ion_beams: count(ION_BEAM_SEQUENCE),
        application_setups: count(APPLICATION_SETUP),
        sources: count(SOURCE_SEQUENCE),
    }
}

/// Every Referenced Beam item of every Fraction Group, in order: its
/// Referenced Beam Number and its Beam Meterset, where that is a number.
fn metersets(file: &DicomFile) -> Vec<(String, Option<f64>)> {
    top_items(file, FRACTION_GROUP)
        .into_iter()
        .flat_map(|(_, group)| items_of(&group.data_set, REFERENCED_BEAM))
        .filter_map(|beam| {
            let number = plain(&beam.data_set, REFERENCED_BEAM_NUMBER)?;
            Some((number, number_of(&beam.data_set, BEAM_METERSET)))
        })
        .collect()
}

/// The items of the sequence `tag` of `data_set`; none when it has none.
pub(super) fn items_of(data_set: &DataSet, tag: u32) -> &[Item] {
    data_set.get(tag).map_or(&[], sequence_items)
}

/// A text value read as a number: finite, or `None`.
pub(super) fn parse(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The first value of `tag` of `data_set` as a number.
fn number_of(data_set: &DataSet, tag: u32) -> Option<f64> {
    parse(&plain(data_set, tag)?)
}

/// The MLC of the beam item `beam`: see the module documentation.
fn mlc_device(beam: &DataSet) -> Option<MlcDevice> {
    items_of(beam, DEVICE_SEQUENCE).iter().find_map(|item| {
        let kind = match plain(&item.data_set, DEVICE_TYPE)?.as_str() {
            "MLCX" => MlcKind::X,
            "MLCY" => MlcKind::Y,
            _ => return None,
        };
        let boundaries = values(&item.data_set, LEAF_BOUNDARIES)
            .and_then(|values| values.iter().map(|value| parse(value)).collect())
            .filter(|bounds: &Vec<f64>| {
                bounds.len() >= 2 && bounds.windows(2).all(|pair| pair[0] < pair[1])
            });
        Some(MlcDevice { kind, boundaries })
    })
}

/// What one control point holds of each beam-limiting device: X jaws, Y
/// jaws and the MLC.
#[derive(Default)]
struct Devices {
    x: Option<[f64; 2]>,
    y: Option<[f64; 2]>,
    mlc: Option<Vec<f64>>,
}

/// The devices a control point holds: see the module documentation.
fn devices(data_set: &DataSet) -> Devices {
    let mut devices = Devices::default();
    for item in items_of(data_set, DEVICE_POSITIONS) {
        let Some(kind) = plain(&item.data_set, DEVICE_TYPE) else {
            continue;
        };
        let positions: Option<Vec<f64>> = values(&item.data_set, LEAF_JAW_POSITIONS)
            .and_then(|values| values.iter().map(|value| parse(value)).collect());
        let Some(positions) = positions else {
            continue;
        };
        let pair = || match positions.as_slice() {
            [a, b, ..] => Some([*a, *b]),
            _ => None,
        };
        match kind.as_str() {
            "X" | "ASYMX" if devices.x.is_none() => devices.x = pair(),
            "Y" | "ASYMY" if devices.y.is_none() => devices.y = pair(),
            "MLCX" | "MLCY" if devices.mlc.is_none() && !positions.is_empty() => {
                devices.mlc = Some(positions.clone());
            }
            _ => {}
        }
    }
    devices
}

/// The control points of the beam item `beam` at `path`, with the values
/// in force at each, given the beam's meterset.
fn control_points(beam: &DataSet, path: &NodePath, meterset: Option<f64>) -> Vec<ControlPoint> {
    let Some((element, sequence)) = beam
        .elements
        .iter()
        .enumerate()
        .find(|(_, element)| element.tag == CONTROL_POINTS)
    else {
        return Vec::new();
    };
    let Some(sequence_path) = path.element_at(element, CONTROL_POINTS) else {
        return Vec::new();
    };
    let final_weight = number_of(beam, FINAL_WEIGHT).filter(|weight| *weight != 0.0);
    let (mut gantry, mut collimator, mut couch) = (None, None, None);
    let mut jaws: [Option<f64>; 4] = [None; 4];
    let mut mlc: Option<Vec<f64>> = None;
    let mut out = Vec::new();
    for (index, item) in sequence_items(sequence).iter().enumerate() {
        let Some(path) = sequence_path.item_at(index) else {
            continue;
        };
        let data_set = &item.data_set;
        let angle = |tag, last: &mut Option<f64>| {
            let own = number_of(data_set, tag);
            let held = Held::from(own, last);
            if own.is_some() {
                *last = own;
            }
            held
        };
        let gantry_held = angle(GANTRY_ANGLE, &mut gantry);
        let collimator_held = angle(COLLIMATOR_ANGLE, &mut collimator);
        let couch_held = angle(COUCH_ANGLE, &mut couch);
        let devices = devices(data_set);
        let own_jaws = [
            devices.x.map(|x| x[0]),
            devices.x.map(|x| x[1]),
            devices.y.map(|y| y[0]),
            devices.y.map(|y| y[1]),
        ];
        let jaws_held = std::array::from_fn(|i| {
            let held = Held::from(own_jaws[i], &jaws[i]);
            if own_jaws[i].is_some() {
                jaws[i] = own_jaws[i];
            }
            held
        });
        let mlc_held = Held::from(devices.mlc.clone(), &mlc);
        if devices.mlc.is_some() {
            mlc = devices.mlc;
        }
        let cumulative_weight = number_of(data_set, CUMULATIVE_WEIGHT);
        let cumulative_mu = match (cumulative_weight, final_weight, meterset) {
            (Some(weight), Some(total), Some(meterset)) => Some(weight / total * meterset),
            _ => None,
        };
        out.push(ControlPoint {
            index: plain(data_set, CONTROL_POINT_INDEX).filter(|index| !index.is_empty()),
            gantry: gantry_held,
            collimator: collimator_held,
            couch: couch_held,
            cumulative_mu,
            cumulative_weight,
            jaws: jaws_held,
            mlc: mlc_held,
            path,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::Element;

    const PLAN_CLASS: &[u8] = b"1.2.840.10008.5.1.4.1.1.481.5\0";
    const ION_CLASS: &[u8] = b"1.2.840.10008.5.1.4.1.1.481.8\0";

    fn class(uid: &[u8]) -> Element {
        text(0x0008_0016, b"UI", uid)
    }

    /// A control point holding `elements` after its index.
    fn point(index: usize, elements: Vec<Element>) -> Vec<Element> {
        let mut point = vec![text(
            CONTROL_POINT_INDEX,
            b"IS",
            format!("{index} ").as_bytes(),
        )];
        point.extend(elements);
        point
    }

    fn ds(tag: u32, value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(tag, b"DS", &bytes)
    }

    fn device(kind: &str, positions: &str) -> Vec<Element> {
        let mut kind = kind.as_bytes().to_vec();
        if kind.len() % 2 == 1 {
            kind.push(b' ');
        }
        vec![
            text(DEVICE_TYPE, b"CS", &kind),
            ds(LEAF_JAW_POSITIONS, positions),
        ]
    }

    fn beam(
        number: &str,
        name: &str,
        extra: Vec<Element>,
        points: Vec<Vec<Element>>,
    ) -> Vec<Element> {
        let mut beam = vec![
            text(BEAM_NUMBER, b"IS", format!("{number} ").as_bytes()),
            text(BEAM_NAME, b"LO", format!("{name} ").as_bytes()),
            text(BEAM_TYPE, b"CS", b"STATIC"),
            text(RADIATION_TYPE, b"CS", b"PHOTON"),
        ];
        beam.extend(extra);
        beam.push(sq(CONTROL_POINTS, points));
        beam
    }

    fn fraction_group(beams: &[(&str, &str)]) -> Element {
        sq(
            FRACTION_GROUP,
            vec![vec![sq(
                REFERENCED_BEAM,
                beams
                    .iter()
                    .map(|(number, meterset)| {
                        vec![
                            ds(BEAM_METERSET, meterset),
                            text(
                                REFERENCED_BEAM_NUMBER,
                                b"IS",
                                format!("{number} ").as_bytes(),
                            ),
                        ]
                    })
                    .collect(),
            )]],
        )
    }

    fn plan(elements: Vec<Element>) -> DicomFile {
        let mut all = vec![text(0x0008_0005, b"CS", b"ISO_IR 100"), class(PLAN_CLASS)];
        all.extend(elements);
        file_of(all)
    }

    /// The one beam of a plan of `points`, final weight 1 and meterset 100.
    fn one_beam(points: Vec<Vec<Element>>) -> Beam {
        let file = plan(vec![
            fraction_group(&[("1", "100")]),
            sq(
                BEAM_SEQUENCE,
                vec![beam("1", "B", vec![ds(FINAL_WEIGHT, "1")], points)],
            ),
        ]);
        beams(&file).beams.remove(0)
    }

    #[test]
    fn the_scope_follows_the_class_and_the_sequences() {
        let beams = sq(BEAM_SEQUENCE, vec![]);
        let setups = sq(APPLICATION_SETUP, vec![vec![]]);
        assert_eq!(
            scope(&file_of(vec![class(ION_CLASS)])),
            Some(PlanScope::Ion)
        );
        assert_eq!(
            scope(&file_of(vec![class(PLAN_CLASS), setups.clone()])),
            Some(PlanScope::Brachy)
        );
        // Both, or neither: a plan with beams.
        assert_eq!(
            scope(&file_of(vec![class(PLAN_CLASS), beams.clone(), setups])),
            Some(PlanScope::Beams)
        );
        assert_eq!(
            scope(&file_of(vec![class(PLAN_CLASS)])),
            Some(PlanScope::Beams)
        );
        assert_eq!(
            scope(&file_of(vec![class(PLAN_CLASS), beams])),
            Some(PlanScope::Beams)
        );
        // Not a plan.
        assert_eq!(
            scope(&file_of(vec![class(b"1.2.840.10008.5.1.4.1.1.481.3\0")])),
            None
        );
        assert_eq!(scope(&file_of(vec![])), None);
        assert_eq!(PlanScope::Ion.plan_type(), "RT Ion Plan");
        assert_eq!(PlanScope::Brachy.plan_type(), "Brachytherapy plan");
    }

    #[test]
    fn beams_read_their_fields_and_meterset_by_number() {
        let file = plan(vec![
            text(RT_PLAN_LABEL, b"SH", b"M\xfcller "),
            fraction_group(&[("01", "250"), ("3", "x")]),
            sq(
                BEAM_SEQUENCE,
                vec![
                    beam(
                        "1",
                        "ARC1",
                        vec![ds(SOURCE_AXIS_DISTANCE, "1000")],
                        vec![point(0, vec![])],
                    ),
                    beam("2", "NOMU", vec![], vec![]),
                    beam("3", "BAD", vec![ds(SOURCE_AXIS_DISTANCE, "far")], vec![]),
                ],
            ),
        ]);
        let shown = beams(&file);
        assert_eq!(shown.label.as_deref(), Some("Müller"));
        let [first, second, third] = shown.beams.as_slice() else {
            panic!("three beams");
        };
        assert_eq!(first.number.as_deref(), Some("1"));
        assert_eq!(first.name.as_deref(), Some("ARC1"));
        assert_eq!(first.beam_type.as_deref(), Some("STATIC"));
        assert_eq!(first.radiation_type.as_deref(), Some("PHOTON"));
        // "01" is beam 1.
        assert_eq!(first.meterset, Some(250.0));
        assert_eq!(first.control_points.len(), 1);
        assert_eq!(first.sad, Some(1000.0));
        assert_eq!(third.sad, None, "not a number");
        // No Referenced Beam item for beam 2; beam 3's is not a number.
        assert_eq!(second.meterset, None);
        assert_eq!(third.meterset, None);
        assert!(second.control_points.is_empty());
        // No beams.
        assert_eq!(beams(&plan(vec![])), BeamPlan::default());
    }

    #[test]
    fn each_angle_is_own_inherited_or_absent() {
        let beam = one_beam(vec![
            point(0, vec![ds(GANTRY_ANGLE, "181"), ds(COLLIMATOR_ANGLE, "30")]),
            point(1, vec![ds(GANTRY_ANGLE, "183")]),
            point(2, vec![ds(COUCH_ANGLE, "350")]),
            point(3, vec![ds(COLLIMATOR_ANGLE, "45"), ds(GANTRY_ANGLE, "not")]),
        ]);
        let gantry: Vec<_> = beam
            .control_points
            .iter()
            .map(|p| p.gantry.clone())
            .collect();
        assert_eq!(
            gantry,
            [
                Held::Own(181.0),
                Held::Own(183.0),
                Held::Inherited(183.0),
                // Not a number: not held, so the earlier value is in force.
                Held::Inherited(183.0),
            ]
        );
        let collimator: Vec<_> = beam
            .control_points
            .iter()
            .map(|p| p.collimator.clone())
            .collect();
        assert_eq!(
            collimator,
            [
                Held::Own(30.0),
                Held::Inherited(30.0),
                Held::Inherited(30.0),
                // Held again.
                Held::Own(45.0),
            ]
        );
        let couch: Vec<_> = beam
            .control_points
            .iter()
            .map(|p| p.couch.clone())
            .collect();
        assert_eq!(
            couch,
            [
                Held::Absent,
                Held::Absent,
                Held::Own(350.0),
                Held::Inherited(350.0)
            ]
        );
        assert_eq!(beam.control_points[3].index.as_deref(), Some("3"));
        assert_eq!(Held::Inherited(1.0).value(), Some(&1.0));
        assert!(Held::Inherited(1.0).is_inherited());
        assert!(!Held::Own(1.0).is_inherited());
        assert_eq!(Held::<f64>::Absent.value(), None);
    }

    #[test]
    fn each_device_is_held_on_its_own() {
        let positions = |devices: Vec<Vec<Element>>| sq(DEVICE_POSITIONS, devices);
        let beam = one_beam(vec![
            point(
                0,
                vec![positions(vec![
                    device("ASYMX", "-50\\50"),
                    device("Y", "-60\\60"),
                    device("MLCX", "-10\\-5\\5\\10"),
                ])],
            ),
            point(1, vec![positions(vec![device("MLCX", "-9\\-4\\4\\9")])]),
            point(2, vec![positions(vec![device("X", "-40\\40")])]),
            // One position is no jaw pair, and is not held.
            point(3, vec![positions(vec![device("ASYMY", "-30")])]),
        ]);
        let points = &beam.control_points;
        assert_eq!(
            points[0].jaws,
            [
                Held::Own(-50.0),
                Held::Own(50.0),
                Held::Own(-60.0),
                Held::Own(60.0)
            ]
        );
        assert_eq!(points[0].mlc, Held::Own(vec![-10.0, -5.0, 5.0, 10.0]));
        assert_eq!(
            points[1].jaws,
            [
                Held::Inherited(-50.0),
                Held::Inherited(50.0),
                Held::Inherited(-60.0),
                Held::Inherited(60.0)
            ]
        );
        assert_eq!(points[1].mlc, Held::Own(vec![-9.0, -4.0, 4.0, 9.0]));
        assert_eq!(
            points[2].jaws,
            [
                Held::Own(-40.0),
                Held::Own(40.0),
                Held::Inherited(-60.0),
                Held::Inherited(60.0)
            ]
        );
        assert_eq!(points[2].mlc, Held::Inherited(vec![-9.0, -4.0, 4.0, 9.0]));
        assert_eq!(points[3].jaws[2], Held::Inherited(-60.0));

        // MLCY is read too; a beam with no devices holds none.
        let beam = one_beam(vec![
            point(0, vec![]),
            point(1, vec![positions(vec![device("MLCY", "1\\2")])]),
        ]);
        assert_eq!(beam.control_points[0].mlc, Held::Absent);
        assert_eq!(
            beam.control_points[0].jaws,
            [Held::Absent, Held::Absent, Held::Absent, Held::Absent]
        );
        assert_eq!(beam.control_points[1].mlc, Held::Own(vec![1.0, 2.0]));
        // A position that is not a number: the device is not held.
        let beam = one_beam(vec![point(0, vec![positions(vec![device("X", "-1\\a")])])]);
        assert_eq!(beam.control_points[0].jaws[0], Held::Absent);
    }

    /// The MLC of a beam whose Beam Limiting Device Sequence holds `items`.
    fn mlc_of(items: Vec<Vec<Element>>) -> Option<MlcDevice> {
        let file = plan(vec![sq(
            BEAM_SEQUENCE,
            vec![beam("1", "B", vec![sq(DEVICE_SEQUENCE, items)], vec![])],
        )]);
        beams(&file).beams.remove(0).mlc
    }

    fn layout(kind: &str, boundaries: Option<&str>) -> Vec<Element> {
        let mut kind = kind.as_bytes().to_vec();
        if kind.len() % 2 == 1 {
            kind.push(b' ');
        }
        let mut item = vec![text(DEVICE_TYPE, b"CS", &kind)];
        if let Some(value) = boundaries {
            item.push(ds(LEAF_BOUNDARIES, value));
        }
        item
    }

    // SE-78: the MLC's type and leaf boundaries, which the beam's-eye view
    // and the 3D field outline need.
    #[test]
    fn the_mlc_layout_comes_from_the_beam_limiting_device_sequence() {
        assert_eq!(
            mlc_of(vec![
                layout("ASYMX", None),
                layout("MLCX", Some("-20\\-10\\0\\10\\20")),
            ]),
            Some(MlcDevice {
                kind: MlcKind::X,
                boundaries: Some(vec![-20.0, -10.0, 0.0, 10.0, 20.0]),
            })
        );
        assert_eq!(
            mlc_of(vec![layout("MLCY", Some("-5\\5"))]).map(|mlc| mlc.kind),
            Some(MlcKind::Y)
        );
        // No boundaries, too few, not numbers or not ascending: none.
        for bad in [None, Some("5"), Some("-5\\x"), Some("5\\-5")] {
            assert_eq!(
                mlc_of(vec![layout("MLCX", bad)]),
                Some(MlcDevice {
                    kind: MlcKind::X,
                    boundaries: None,
                }),
                "{bad:?}"
            );
        }
        // Jaws only, or no sequence: no MLC.
        assert_eq!(mlc_of(vec![layout("X", None), layout("Y", None)]), None);
        assert_eq!(one_beam(vec![]).mlc, None);
    }

    #[test]
    fn each_control_point_keeps_its_own_cumulative_weight() {
        let beam = one_beam(vec![
            point(0, vec![ds(CUMULATIVE_WEIGHT, "0")]),
            point(1, vec![ds(CUMULATIVE_WEIGHT, "0.25")]),
            point(2, vec![]),
        ]);
        let weights: Vec<_> = beam
            .control_points
            .iter()
            .map(|p| p.cumulative_weight)
            .collect();
        assert_eq!(weights, [Some(0.0), Some(0.25), None]);
    }

    fn mu(final_weight: Option<&str>, weight: Option<&str>, meterset: Option<&str>) -> Option<f64> {
        let mut extra = Vec::new();
        if let Some(value) = final_weight {
            extra.push(ds(FINAL_WEIGHT, value));
        }
        let mut cp = Vec::new();
        if let Some(value) = weight {
            cp.push(ds(CUMULATIVE_WEIGHT, value));
        }
        let mut elements = Vec::new();
        if let Some(value) = meterset {
            elements.push(fraction_group(&[("1", value)]));
        }
        elements.push(sq(
            BEAM_SEQUENCE,
            vec![beam("1", "B", extra, vec![point(0, cp)])],
        ));
        beams(&plan(elements)).beams[0].control_points[0].cumulative_mu
    }

    #[test]
    fn cumulative_mu_is_the_weight_share_of_the_meterset() {
        assert_eq!(mu(Some("1"), Some("0.5"), Some("200")), Some(100.0));
        assert_eq!(mu(Some("2"), Some("2"), Some("250")), Some(250.0));
        assert_eq!(mu(Some("1"), Some("0"), Some("250")), Some(0.0));
        // A missing or zero final weight.
        assert_eq!(mu(None, Some("0.5"), Some("200")), None);
        assert_eq!(mu(Some("0"), Some("0.5"), Some("200")), None);
        // A missing weight or meterset.
        assert_eq!(mu(Some("1"), None, Some("200")), None);
        assert_eq!(mu(Some("1"), Some("0.5"), None), None);
        // Not a number.
        assert_eq!(mu(Some("1"), Some("half"), Some("200")), None);
        assert_eq!(mu(Some("x"), Some("0.5"), Some("200")), None);
    }

    fn direction(value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(GANTRY_ROTATION_DIRECTION, b"CS", &bytes)
    }

    // @req-5.9 @unit: a beam is an arc by its first control point's
    // direction alone.
    #[test]
    fn a_beam_is_an_arc_when_its_first_control_point_turns() {
        for (first, later, arc) in [
            (Some("CW"), None, true),
            (Some("CC"), None, true),
            (Some("NONE"), None, false),
            (None, None, false),
            // A later control point's direction does not count.
            (None, Some("CW"), false),
            (Some("NONE"), Some("CC"), false),
        ] {
            let mut points = vec![point(0, vec![ds(GANTRY_ANGLE, "10")]), point(1, vec![])];
            if let Some(value) = first {
                points[0].push(direction(value));
            }
            if let Some(value) = later {
                points[1].push(direction(value));
            }
            let beam = one_beam(points);
            assert_eq!(beam.is_arc(), arc, "{first:?} then {later:?}");
            assert_eq!(beam.rotation.as_deref(), first, "{first:?}");
        }
        // No control point: no direction, not an arc.
        assert!(!one_beam(vec![]).is_arc());
    }

    #[test]
    fn a_beam_is_labelled_by_its_name_number_or_place() {
        let mut beam = one_beam(vec![]);
        assert_eq!(beam.label(), "B");
        beam.name = None;
        assert_eq!(beam.label(), "1");
        beam.number = None;
        assert_eq!(beam.label(), "item 1");
    }

    #[test]
    fn only_a_photon_or_electron_plan_is_editable() {
        assert!(is_editable(&plan(vec![])));
        assert!(!is_editable(&file_of(vec![class(ION_CLASS)])));
        assert!(!is_editable(&file_of(vec![
            class(PLAN_CLASS),
            sq(APPLICATION_SETUP, vec![vec![]]),
        ])));
        assert!(!is_editable(&file_of(vec![class(
            b"1.2.840.10008.5.1.4.1.1.481.2\0"
        )])));
    }

    #[test]
    fn a_plan_is_named_by_its_label_or_its_uid() {
        assert_eq!(
            plan_name(&plan(vec![text(RT_PLAN_LABEL, b"SH", b"PHOTON")])),
            "PHOTON"
        );
        assert_eq!(
            plan_name(&plan(vec![
                text(RT_PLAN_LABEL, b"SH", b"  "),
                text(SOP_INSTANCE_UID, b"UI", b"1.2.3\0"),
            ])),
            "1.2.3"
        );
        assert_eq!(plan_name(&plan(vec![])), "RT Plan");
    }

    #[test]
    fn every_path_resolves_to_its_item() {
        let file = plan(vec![
            text(RT_PLAN_LABEL, b"SH", b"P "),
            sq(
                BEAM_SEQUENCE,
                vec![
                    beam("1", "A", vec![], vec![point(0, vec![]), point(1, vec![])]),
                    beam("2", "B", vec![], vec![point(0, vec![])]),
                ],
            ),
        ]);
        let shown = beams(&file);
        for (b, beam) in shown.beams.iter().enumerate() {
            assert_eq!(beam.path.element(&file).unwrap().tag, BEAM_SEQUENCE);
            assert_eq!(beam.path.levels[0].item, Some(b));
            let item = beam.path.item(&file).unwrap();
            assert_eq!(plain(&item.data_set, BEAM_NUMBER), beam.number.clone());
            for (p, point) in beam.control_points.iter().enumerate() {
                assert!(point.path.is_within(&beam.path));
                assert_eq!(point.path.element(&file).unwrap().tag, CONTROL_POINTS);
                let item = point.path.item(&file).unwrap();
                assert_eq!(
                    plain(&item.data_set, CONTROL_POINT_INDEX),
                    Some(p.to_string())
                );
            }
        }
    }

    #[test]
    fn a_summary_counts_its_sequences() {
        let ion = file_of(vec![
            text(0x0008_0005, b"CS", b"ISO_IR 100"),
            class(ION_CLASS),
            text(RT_PLAN_LABEL, b"SH", b"\xc4ION"),
            sq(ION_BEAM_SEQUENCE, vec![vec![], vec![]]),
        ]);
        assert_eq!(
            summary(&ion, PlanScope::Ion),
            PlanSummary {
                label: Some("ÄION".to_owned()),
                scope: PlanScope::Ion,
                ion_beams: 2,
                application_setups: 0,
                sources: 0,
            }
        );
        let brachy = file_of(vec![
            class(PLAN_CLASS),
            sq(SOURCE_SEQUENCE, vec![vec![]]),
            sq(APPLICATION_SETUP, vec![vec![], vec![]]),
        ]);
        let summary = summary(&brachy, PlanScope::Brachy);
        assert_eq!(
            (
                summary.label.as_deref(),
                summary.ion_beams,
                summary.application_setups,
                summary.sources
            ),
            (None, 0, 2, 1)
        );
        assert_eq!(summary.plan_type(), "Brachytherapy plan");
    }
}
