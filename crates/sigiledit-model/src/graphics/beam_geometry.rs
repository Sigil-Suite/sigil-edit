// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A beam's geometry in patient space (SE-75a; F15's shared helper): its
//! source, central axis and isocentre, and the axes of its beam's-eye view,
//! in the DICOM patient coordinate system (LPS: + x the patient's Left, + y
//! Posterior, + z Superior), from the plan's angles. The 2D views draw beams
//! with it now; the 3D view (SE-76), the beam's-eye view (SE-78) and the DRR
//! (SE-79) use the same.
//!
//! # Conventions (IEC 61217)
//!
//! Every rotation is about the positive axis by the right-hand rule, as IEC
//! 61217 counts it (clockwise seen from the origin looking along the axis):
//!
//! - The IEC FIXED system: origin at the isocentre, + X to the right of an
//!   observer at the foot of the couch facing the gantry, + Y towards the
//!   gantry, + Z up.
//! - Gantry Angle (300A,011E) turns the IEC GANTRY system about Y: at 0° the
//!   source is straight up, at 90° on + X.
//! - Beam Limiting Device Angle (300A,0120), the collimator, turns the IEC
//!   BEAM LIMITING DEVICE system about the gantry's Z, the beam axis
//!   pointing to the source: counter-clockwise in the beam's-eye view. It
//!   moves neither the source nor the axis.
//! - Patient Support Angle (300A,0122), the couch, is the orientation of the
//!   IEC PATIENT SUPPORT system in the fixed one: a turn about the fixed Z,
//!   counter-clockwise seen from above, so at 90° the patient's head,
//!   towards + Y at 0°, points to − X. The patient turns with the couch, so the
//!   source, fixed in the room, turns the other way in patient space.
//! - The patient support system maps to LPS by the patient's position on
//!   the couch ([`PatientPosition`]). Head first supine (HFS): + X is the
//!   patient's Left (+ x), + Y Superior (+ z), + Z Anterior (− y).
//!
//! The composition, from the beam limiting device system to LPS, is
//! position × couch⁻¹ × gantry × collimator. For HFS at couch 0: gantry 0
//! puts the source Anterior, 90 at the patient's Left, 180 Posterior and 270
//! at the patient's Right, each the Source-Axis Distance (300A,00B4) from
//! the isocentre ([`DEFAULT_SAD`] without one).
//!
//! Each beam's position is the plan's own ([`BeamPosition`]): Patient
//! Position (0018,5100) of the item of its Patient Setup Sequence
//! (300A,0180) whose Patient Setup Number (300A,0182) is the beam's
//! Referenced Patient Setup Number (300C,006A), or of its only item for a
//! beam that names none; else the position of the image series the plan is
//! drawn on, which the caller gives; else HFS, assumed, which the views
//! say ([`position_note`]). HFS, HFP, FFS and FFP are drawn; any other
//! value (a decubitus position) is not, and counts as none. Table top
//! pitch, roll and eccentric rotation are not read, and count as 0.
//!
//! # Adapters
//!
//! - [`angles_at`]: a control point's angles in force, through
//!   [`Held::value`]: no gantry or couch angle, no geometry; no collimator
//!   angle counts as 0.
//! - [`plan_beams`]: each beam of a photon or electron plan with the
//!   geometry at each control point: the angles and the Isocenter Position
//!   in force there ([`crate::rt::isocenter::in_force`]), and the jaws, MLC
//!   and each angle in force there on its own, for display, with the beam's
//!   MLC layout and each control point's Cumulative Meterset Weight
//!   (SE-78). Nothing for an ion or brachytherapy plan, or a plan with no
//!   beams.
//!
//! Pure functions: nothing here changes a file.

use sigiledit_dicom::DicomFile;

use super::volume::{Vec3, add_scaled, dot};
use crate::rt::isocenter::{in_force, isocenters};
use crate::rt::plan::{Beam, Held, MlcDevice, PlanScope, beams, scope};
use crate::rt::{plain, same_number, top_items};
use crate::tags::NodePath;

/// The Source-Axis Distance a beam without one is drawn with, in mm: the
/// usual linac's.
pub const DEFAULT_SAD: f64 = 1000.0;

/// How the patient lies on the couch, which maps the IEC PATIENT SUPPORT
/// system to LPS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PatientPosition {
    /// Head first supine.
    #[default]
    Hfs,
    /// Head first prone.
    Hfp,
    /// Feet first supine.
    Ffs,
    /// Feet first prone.
    Ffp,
}

impl PatientPosition {
    /// The position a Patient Position (0018,5100) of `value` names: `HFS`,
    /// `HFP`, `FFS` or `FFP`, whatever its case or padding. `None` for any
    /// other value, a decubitus position among them, which is not drawn.
    pub fn parse(value: &str) -> Option<PatientPosition> {
        match value.trim().to_ascii_uppercase().as_str() {
            "HFS" => Some(PatientPosition::Hfs),
            "HFP" => Some(PatientPosition::Hfp),
            "FFS" => Some(PatientPosition::Ffs),
            "FFP" => Some(PatientPosition::Ffp),
            _ => None,
        }
    }

    /// `v`, in the IEC PATIENT SUPPORT system, in LPS.
    fn to_lps(self, [x, y, z]: Vec3) -> Vec3 {
        match self {
            PatientPosition::Hfs => [x, -z, y],
            PatientPosition::Hfp => [-x, z, y],
            PatientPosition::Ffs => [-x, -z, -y],
            PatientPosition::Ffp => [x, z, -y],
        }
    }
}

/// Where a beam's patient position was found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PositionSource {
    /// The plan's Patient Setup Sequence, for the beam's setup.
    Setup,
    /// The image series the plan is drawn on.
    Series,
    /// Nowhere: head first supine is assumed, and the views say so.
    #[default]
    Assumed,
}

/// The patient position a beam is drawn for, and where it was found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BeamPosition {
    /// The position.
    pub position: PatientPosition,
    /// Where it was found.
    pub source: PositionSource,
}

impl BeamPosition {
    /// The position of a beam whose setup gives `setup` and which is drawn
    /// on a series that gives `series`: the setup's, else the series',
    /// else HFS, assumed.
    pub fn of(setup: Option<PatientPosition>, series: Option<PatientPosition>) -> BeamPosition {
        match (setup, series) {
            (Some(position), _) => BeamPosition {
                position,
                source: PositionSource::Setup,
            },
            (None, Some(position)) => BeamPosition {
                position,
                source: PositionSource::Series,
            },
            (None, None) => BeamPosition::default(),
        }
    }
}

/// What the views say when a beam is drawn head first supine because
/// neither the plan nor its image series gives a patient position.
pub const POSITION_ASSUMED_NOTE: &str =
    "No patient position in the plan or its image series: beams are drawn head first supine (HFS).";

/// [`POSITION_ASSUMED_NOTE`] when any of `beams` is drawn in an assumed
/// position; `None` when each has its own, or there is none.
pub fn position_note<'a>(beams: impl IntoIterator<Item = &'a PlanBeam>) -> Option<&'static str> {
    beams
        .into_iter()
        .any(|beam| beam.position.source == PositionSource::Assumed)
        .then_some(POSITION_ASSUMED_NOTE)
}

/// (300A,0180) Patient Setup Sequence.
const PATIENT_SETUP_SEQUENCE: u32 = 0x300A_0180;
/// (300A,0182) Patient Setup Number.
const PATIENT_SETUP_NUMBER: u32 = 0x300A_0182;
/// (300C,006A) Referenced Patient Setup Number.
const REFERENCED_PATIENT_SETUP_NUMBER: u32 = 0x300C_006A;
/// (0018,5100) Patient Position.
pub const PATIENT_POSITION: u32 = 0x0018_5100;

/// The patient position an image `file` was acquired in: its Patient
/// Position (0018,5100), when it is one that is drawn
/// ([`PatientPosition::parse`]).
pub fn series_position(file: &DicomFile) -> Option<PatientPosition> {
    plain(&file.body, PATIENT_POSITION).and_then(|value| PatientPosition::parse(&value))
}

/// The patient position each beam of the RT Plan `file` is set up in, one
/// per item of its Beam Sequence: Patient Position of the Patient Setup
/// item whose number the beam references; of the only item, for a beam
/// that references none. `None` for a beam whose setup is not in the plan,
/// has no position, or has one that is not drawn
/// ([`PatientPosition::parse`]).
pub fn setup_positions(file: &DicomFile) -> Vec<Option<PatientPosition>> {
    let setups: Vec<(Option<String>, Option<PatientPosition>)> =
        top_items(file, PATIENT_SETUP_SEQUENCE)
            .into_iter()
            .map(|(_, item)| {
                (
                    plain(&item.data_set, PATIENT_SETUP_NUMBER),
                    plain(&item.data_set, PATIENT_POSITION)
                        .and_then(|value| PatientPosition::parse(&value)),
                )
            })
            .collect();
    beams(file)
        .beams
        .iter()
        .map(|beam| {
            let referenced = beam
                .path
                .item(file)
                .and_then(|item| plain(&item.data_set, REFERENCED_PATIENT_SETUP_NUMBER))
                .filter(|number| !number.trim().is_empty());
            match referenced {
                Some(number) => setups
                    .iter()
                    .find(|(setup, _)| {
                        setup
                            .as_deref()
                            .is_some_and(|setup| same_number(setup, &number))
                    })
                    .and_then(|(_, position)| *position),
                None => match setups.as_slice() {
                    [(_, position)] => *position,
                    _ => None,
                },
            }
        })
        .collect()
}

/// A beam's angles at one control point, in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Angles {
    /// Gantry Angle (300A,011E).
    pub gantry: f64,
    /// Beam Limiting Device Angle (300A,0120).
    pub collimator: f64,
    /// Patient Support Angle (300A,0122).
    pub couch: f64,
}

/// A beam's geometry at one control point, in LPS mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamGeometry {
    /// The radiation source.
    pub source: Vec3,
    /// The central axis's direction, from the source to the isocentre, one
    /// long.
    pub axis: Vec3,
    /// The isocentre.
    pub isocentre: Vec3,
    /// The Source-Axis Distance: from the source to the isocentre.
    pub sad: f64,
    /// The beam-to-patient rotation: the IEC BEAM LIMITING DEVICE system's
    /// X, Y and Z axes in LPS, each one long. Z points from the isocentre to
    /// the source.
    pub rotation: [Vec3; 3],
}

/// The axes of a beam's-eye view, in LPS, each one long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeFrame {
    /// Across the field: the beam limiting device's X, turned with the
    /// collimator.
    pub x: Vec3,
    /// Up the field: its Y, turned with the collimator.
    pub y: Vec3,
    /// The field plane's normal, along the beam: from the source to the
    /// isocentre.
    pub normal: Vec3,
}

/// `v` turned by `degrees` about the Y axis, by the right-hand rule.
fn about_y(degrees: f64, [x, y, z]: Vec3) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [cos * x + sin * z, y, -sin * x + cos * z]
}

/// `v` turned by `degrees` about the Z axis, by the right-hand rule.
fn about_z(degrees: f64, [x, y, z]: Vec3) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [cos * x - sin * y, sin * x + cos * y, z]
}

/// The geometry of a beam at `angles`, with its isocentre at `isocentre`
/// (LPS mm) and `sad` mm from the source to it, for a patient lying in
/// `position`: see the module documentation.
pub fn beam_geometry(
    angles: Angles,
    isocentre: Vec3,
    sad: f64,
    position: PatientPosition,
) -> BeamGeometry {
    let to_patient = |v: Vec3| {
        let v = about_z(angles.collimator, v);
        let v = about_y(angles.gantry, v);
        let v = about_z(-angles.couch, v);
        position.to_lps(v)
    };
    let rotation = [
        to_patient([1.0, 0.0, 0.0]),
        to_patient([0.0, 1.0, 0.0]),
        to_patient([0.0, 0.0, 1.0]),
    ];
    let up = rotation[2];
    BeamGeometry {
        source: add_scaled(isocentre, up, sad),
        axis: [-up[0], -up[1], -up[2]],
        isocentre,
        sad,
        rotation,
    }
}

/// The axes of `geometry`'s beam's-eye view.
pub fn eye_frame(geometry: &BeamGeometry) -> EyeFrame {
    let [x, y, _] = geometry.rotation;
    EyeFrame {
        x,
        y,
        normal: geometry.axis,
    }
}

impl BeamGeometry {
    /// The point `distance` mm along the central axis from the source.
    pub fn along(&self, distance: f64) -> Vec3 {
        add_scaled(self.source, self.axis, distance)
    }

    /// How far `point` is past the source along the central axis, in mm.
    pub fn depth_of(&self, point: Vec3) -> f64 {
        dot(super::volume::sub(point, self.source), self.axis)
    }
}

/// The angles in force at control point `index` of `beam`: see the module
/// documentation. `None` past its last control point.
pub fn angles_at(beam: &Beam, index: usize) -> Option<Angles> {
    let point = beam.control_points.get(index)?;
    Some(Angles {
        gantry: *point.gantry.value()?,
        collimator: point.collimator.value().copied().unwrap_or(0.0),
        couch: *point.couch.value()?,
    })
}

/// The jaws in force at control point `index` of `beam`, X1, X2, Y1 and
/// Y2, through [`Held::value`]: `None` past its last control point, or
/// unless all four are held there or earlier.
pub fn jaws_at(beam: &Beam, index: usize) -> Option<[f64; 4]> {
    let jaws = &beam.control_points.get(index)?.jaws;
    Some([
        *jaws[0].value()?,
        *jaws[1].value()?,
        *jaws[2].value()?,
        *jaws[3].value()?,
    ])
}

/// The geometry of `beam` at control point `index`, its isocentres in force
/// being `isocentres` (one per control point), for a patient lying in
/// `position`; `None` without angles or an isocentre there. A beam with no
/// usable Source-Axis Distance (absent, or not above 0) has
/// [`DEFAULT_SAD`].
pub fn geometry_at(
    beam: &Beam,
    isocentres: &[Held<[f64; 3]>],
    index: usize,
    position: PatientPosition,
) -> Option<BeamGeometry> {
    let angles = angles_at(beam, index)?;
    let isocentre = *isocentres.get(index)?.value()?;
    let sad = beam.sad.filter(|sad| *sad > 0.0).unwrap_or(DEFAULT_SAD);
    Some(beam_geometry(angles, isocentre, sad, position))
}

/// One control point of a beam, with its angles and geometry, if it has
/// them.
#[derive(Clone, Debug, PartialEq)]
pub struct PointGeometry {
    /// Its item of the Control Point Sequence (300A,0111).
    pub path: NodePath,
    /// Its angles in force.
    pub angles: Option<Angles>,
    /// Its geometry.
    pub geometry: Option<BeamGeometry>,
    /// Its jaws in force, X1, X2, Y1 and Y2, in mm at the isocentre's
    /// plane; `None` unless all four are held there (SE-76's field
    /// outline).
    pub jaws: Option<[f64; 4]>,
    /// Each angle in force on its own, held there or earlier, for display
    /// (SE-77's readout): unlike [`PointGeometry::angles`], a gantry angle
    /// shows without a couch angle.
    pub held: HeldAngles,
    /// Its MLC's leaf positions in force, in mm: bank A, then bank B; `None`
    /// when no control point up to it holds them (SE-77, SE-78).
    pub mlc: Option<Vec<f64>>,
    /// Its own Cumulative Meterset Weight (300A,0134), for the beam's-eye
    /// view's readout (SE-78).
    pub cumulative_weight: Option<f64>,
}

/// A control point's angles in force, each on its own, in degrees: `None`
/// for one that neither it nor an earlier control point holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeldAngles {
    /// Gantry Angle (300A,011E).
    pub gantry: Option<f64>,
    /// Beam Limiting Device Angle (300A,0120).
    pub collimator: Option<f64>,
    /// Patient Support Angle (300A,0122).
    pub couch: Option<f64>,
}

/// One beam of a plan, with its geometry at each control point.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanBeam {
    /// The beam as a list names it: see [`Beam::label`].
    pub label: String,
    /// Its Beam Number (300A,00C0), without padding; `None` when absent or
    /// empty.
    pub number: Option<String>,
    /// Its item of the Beam Sequence (300A,00B0).
    pub path: NodePath,
    /// Its control points, in order.
    pub points: Vec<PointGeometry>,
    /// Its MLC's layout, when its Beam Limiting Device Sequence lists one
    /// (SE-78): the beam's-eye view and the 3D field outline draw the
    /// aperture with it.
    pub mlc: Option<MlcDevice>,
    /// The patient position its geometry is worked out for, and where it
    /// was found.
    pub position: BeamPosition,
}

impl PlanBeam {
    /// The beam as the beam's-eye view's selector names it (SE-78): its
    /// number and its label, *1 · ARC_CW*; its label alone when it has no
    /// number, or its label is its number.
    pub fn selector_label(&self) -> String {
        match &self.number {
            Some(number) if *number != self.label => format!("{number} \u{00B7} {}", self.label),
            _ => self.label.clone(),
        }
    }

    /// The control point drawn when `wanted` is asked for: `wanted` itself
    /// when it has a geometry, else the first that has one; with it, its
    /// geometry. `None` when none has.
    pub fn drawn_point(&self, wanted: Option<usize>) -> Option<(usize, &BeamGeometry)> {
        wanted
            .and_then(|index| Some((index, self.points.get(index)?.geometry.as_ref()?)))
            .or_else(|| {
                self.points
                    .iter()
                    .enumerate()
                    .find_map(|(index, point)| Some((index, point.geometry.as_ref()?)))
            })
    }
}

/// The beams of `file` with their geometry at each control point, each for
/// the patient position its setup in the plan gives, else head first
/// supine, assumed: [`plan_beams_on`] with no image series. Read from the
/// file as it is, so a pending edit shows.
pub fn plan_beams(file: &DicomFile) -> Vec<PlanBeam> {
    plan_beams_on(file, None)
}

/// The beams of `file` with their geometry at each control point, drawn on
/// an image series whose Patient Position is `series`, if it has one: each
/// beam for the position its setup in the plan gives, else `series`, else
/// head first supine, assumed ([`BeamPosition`]). See the module
/// documentation. Read from the file as it is, so a pending edit shows.
pub fn plan_beams_on(file: &DicomFile, series: Option<PatientPosition>) -> Vec<PlanBeam> {
    if scope(file) != Some(PlanScope::Beams) {
        return Vec::new();
    }
    let isocentres = isocenters(file);
    let setups = setup_positions(file);
    beams(file)
        .beams
        .iter()
        .zip(&isocentres)
        .enumerate()
        .map(|(at, (beam, own))| {
            let position = BeamPosition::of(setups.get(at).copied().flatten(), series);
            let held = in_force(beam, own);
            let points = beam
                .control_points
                .iter()
                .enumerate()
                .map(|(index, point)| PointGeometry {
                    path: point.path.clone(),
                    angles: angles_at(beam, index),
                    geometry: geometry_at(beam, &held, index, position.position),
                    jaws: jaws_at(beam, index),
                    held: HeldAngles {
                        gantry: point.gantry.value().copied(),
                        collimator: point.collimator.value().copied(),
                        couch: point.couch.value().copied(),
                    },
                    mlc: point.mlc.value().cloned(),
                    cumulative_weight: point.cumulative_weight,
                })
                .collect();
            PlanBeam {
                label: beam.label(),
                number: beam.number.clone(),
                path: beam.path.clone(),
                points,
                mlc: beam.mlc.clone(),
                position,
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::graphics::volume::{cross, sub};
    use crate::rt::isocenter::ISOCENTER_POSITION;
    use crate::rt::plan::{COLLIMATOR_ANGLE, COUCH_ANGLE, GANTRY_ANGLE};
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::Element;

    const CLOSE: f64 = 1e-9;

    pub(crate) fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    fn assert_close(a: Vec3, b: Vec3, what: &str) {
        assert!(close(a, b), "{what}: {a:?} vs {b:?}");
    }

    fn angles(gantry: f64, collimator: f64, couch: f64) -> Angles {
        Angles {
            gantry,
            collimator,
            couch,
        }
    }

    fn hfs(gantry: f64, collimator: f64, couch: f64) -> BeamGeometry {
        beam_geometry(
            angles(gantry, collimator, couch),
            [0.0; 3],
            DEFAULT_SAD,
            PatientPosition::Hfs,
        )
    }

    // The helper criterion: known gantry angles at couch 0.
    #[test]
    fn the_gantry_turns_the_source_round_the_patient() {
        for (gantry, source) in [
            (0.0, [0.0, -1000.0, 0.0]),
            (90.0, [1000.0, 0.0, 0.0]),
            (180.0, [0.0, 1000.0, 0.0]),
            (270.0, [-1000.0, 0.0, 0.0]),
        ] {
            let geometry = hfs(gantry, 0.0, 0.0);
            assert_close(geometry.source, source, &format!("gantry {gantry}"));
            let axis = [
                -source[0] / 1000.0,
                -source[1] / 1000.0,
                -source[2] / 1000.0,
            ];
            assert_close(geometry.axis, axis, &format!("gantry {gantry} axis"));
            assert!((dot(geometry.axis, geometry.axis) - 1.0).abs() < CLOSE);
            // The isocentre is on the axis, SAD from the source.
            assert_close(geometry.along(1000.0), geometry.isocentre, "on the axis");
            assert!((geometry.depth_of(geometry.isocentre) - 1000.0).abs() < 1e-6);
        }
        // Gantry 45: half way between Anterior and the patient's Left.
        let half = 1000.0 / 2f64.sqrt();
        assert_close(hfs(45.0, 0.0, 0.0).source, [half, -half, 0.0], "gantry 45");
    }

    #[test]
    fn the_couch_turns_the_patient_under_the_source() {
        // Straight down from above: the couch does not move it.
        assert_close(hfs(0.0, 0.0, 90.0).source, [0.0, -1000.0, 0.0], "g0 c90");
        // At couch 90 the head points away from + X, where gantry 90 puts
        // the source: the source is at the patient's feet.
        assert_close(hfs(90.0, 0.0, 90.0).source, [0.0, 0.0, -1000.0], "g90 c90");
        assert_close(hfs(90.0, 0.0, 270.0).source, [0.0, 0.0, 1000.0], "g90 c270");
        assert_close(hfs(270.0, 0.0, 90.0).source, [0.0, 0.0, 1000.0], "g270 c90");
        // Couch 180 swaps the patient's left and right.
        assert_close(
            hfs(90.0, 0.0, 180.0).source,
            [-1000.0, 0.0, 0.0],
            "g90 c180",
        );
        // A small turn: towards the feet by sin 10°.
        let turned = hfs(90.0, 0.0, 10.0).source;
        let (sin, cos) = 10f64.to_radians().sin_cos();
        assert_close(turned, [1000.0 * cos, 0.0, -1000.0 * sin], "g90 c10");
    }

    #[test]
    fn the_collimator_turns_only_the_eye_frame() {
        let plain = hfs(30.0, 0.0, 20.0);
        let turned = hfs(30.0, 90.0, 20.0);
        assert_close(turned.source, plain.source, "source");
        assert_close(turned.axis, plain.axis, "axis");
        let (before, after) = (eye_frame(&plain), eye_frame(&turned));
        assert_close(after.normal, before.normal, "normal");
        // Counter-clockwise from the source: X goes to where Y was.
        assert_close(after.x, before.y, "x");
        assert_close(after.y, [-before.x[0], -before.x[1], -before.x[2]], "y");
        // At gantry 0, couch 0, collimator 0: X is the patient's Left, Y
        // Superior, and the field's normal points Posterior.
        let frame = eye_frame(&hfs(0.0, 0.0, 0.0));
        assert_close(frame.x, [1.0, 0.0, 0.0], "x at 0");
        assert_close(frame.y, [0.0, 0.0, 1.0], "y at 0");
        assert_close(frame.normal, [0.0, 1.0, 0.0], "normal at 0");
    }

    #[test]
    fn the_rotation_is_orthonormal_and_the_axis_points_at_the_isocentre() {
        for (g, c, t) in [
            (0.0, 0.0, 0.0),
            (33.0, 17.0, 5.0),
            (181.5, 350.0, 270.0),
            (275.0, 45.0, 12.0),
        ] {
            let geometry = hfs(g, c, t);
            let [x, y, z] = geometry.rotation;
            for (a, b) in [(x, y), (y, z), (z, x)] {
                assert!(dot(a, b).abs() < CLOSE, "{g} {c} {t}: not at right angles");
            }
            for v in [x, y, z] {
                assert!((dot(v, v) - 1.0).abs() < CLOSE, "{g} {c} {t}: not one long");
            }
            // Right-handed.
            assert_close(cross(x, y), z, "x × y");
            let towards = sub(geometry.isocentre, geometry.source);
            let length = dot(towards, towards).sqrt();
            assert!((length - geometry.sad).abs() < 1e-6);
            assert_close(
                [
                    towards[0] / length,
                    towards[1] / length,
                    towards[2] / length,
                ],
                geometry.axis,
                "source to isocentre",
            );
        }
    }

    #[test]
    fn an_isocentre_away_from_the_origin_and_another_sad() {
        let geometry = beam_geometry(
            angles(90.0, 0.0, 0.0),
            [10.0, -20.0, 30.0],
            800.0,
            PatientPosition::Hfs,
        );
        assert_close(geometry.source, [810.0, -20.0, 30.0], "source");
        assert_close(geometry.axis, [-1.0, 0.0, 0.0], "axis");
        assert_eq!(geometry.isocentre, [10.0, -20.0, 30.0]);
        assert_eq!(geometry.sad, 800.0);
    }

    #[test]
    fn each_patient_position_puts_gantry_0_above_and_90_to_the_left_of_the_room() {
        // Gantry 0 is above the couch: Anterior when supine, Posterior when
        // prone. Gantry 90 is on the room's + X: the patient's Left for HFS
        // and FFP, Right for HFP and FFS.
        for (position, above, side) in [
            (PatientPosition::Hfs, -1.0, 1.0),
            (PatientPosition::Hfp, 1.0, -1.0),
            (PatientPosition::Ffs, -1.0, -1.0),
            (PatientPosition::Ffp, 1.0, 1.0),
        ] {
            let at =
                |gantry| beam_geometry(angles(gantry, 0.0, 0.0), [0.0; 3], 1.0, position).source;
            assert_close(at(0.0), [0.0, above, 0.0], &format!("{position:?} g0"));
            assert_close(at(90.0), [side, 0.0, 0.0], &format!("{position:?} g90"));
        }
        assert_eq!(PatientPosition::default(), PatientPosition::Hfs);
    }

    fn ds(tag: u32, value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(tag, b"DS", &bytes)
    }

    /// An RT Plan whose Beam Sequence holds a beam per item of `beams`,
    /// each a list of control points, each the elements it holds.
    pub(crate) fn plan_file(beams: Vec<(&str, Vec<Vec<Element>>)>) -> DicomFile {
        let items = beams
            .into_iter()
            .enumerate()
            .map(|(index, (name, points))| {
                let mut name = name.as_bytes().to_vec();
                if name.len() % 2 == 1 {
                    name.push(b' ');
                }
                vec![
                    text(0x300A_00C0, b"IS", format!("{} ", index + 1).as_bytes()),
                    text(0x300A_00C2, b"LO", &name),
                    sq(0x300A_0111, points),
                ]
            })
            .collect();
        file_of(vec![
            text(0x0008_0016, b"UI", b"1.2.840.10008.5.1.4.1.1.481.5\0"),
            sq(0x300A_00B0, items),
        ])
    }

    /// A control point holding these angles and isocentre, where given.
    pub(crate) fn point(
        gantry: Option<&str>,
        collimator: Option<&str>,
        couch: Option<&str>,
        isocentre: Option<&str>,
    ) -> Vec<Element> {
        let mut out = Vec::new();
        if let Some(value) = gantry {
            out.push(ds(GANTRY_ANGLE, value));
        }
        if let Some(value) = collimator {
            out.push(ds(COLLIMATOR_ANGLE, value));
        }
        if let Some(value) = couch {
            out.push(ds(COUCH_ANGLE, value));
        }
        if let Some(value) = isocentre {
            out.push(ds(ISOCENTER_POSITION, value));
        }
        out
    }

    /// [`plan_file`]'s plan with a Patient Setup Sequence of `setups`,
    /// each its Patient Setup Number and its Patient Position where given,
    /// and each beam's Referenced Patient Setup Number where `referenced`
    /// gives one, in the beams' order.
    fn plan_with_setups(
        setups: &[(&str, Option<&str>)],
        referenced: &[Option<&str>],
        beams: Vec<(&str, Vec<Vec<Element>>)>,
    ) -> DicomFile {
        let mut file = plan_file(beams);
        let even = |value: &str| {
            let mut bytes = value.as_bytes().to_vec();
            if bytes.len() % 2 == 1 {
                bytes.push(b' ');
            }
            bytes
        };
        let beams = file
            .body
            .elements
            .iter_mut()
            .find(|element| element.tag == 0x300A_00B0)
            .expect("the Beam Sequence");
        if let sigiledit_dicom::Value::Sequence(sequence) = &mut beams.value {
            for (item, number) in sequence.items.iter_mut().zip(referenced) {
                if let Some(number) = number {
                    item.data_set
                        .elements
                        .push(text(0x300C_006A, b"IS", &even(number)));
                }
            }
        }
        let items = setups
            .iter()
            .map(|(number, position)| {
                let mut item = Vec::new();
                if let Some(position) = position {
                    item.push(text(PATIENT_POSITION, b"CS", &even(position)));
                }
                item.push(text(0x300A_0182, b"IS", &even(number)));
                item
            })
            .collect();
        file.body.elements.push(sq(0x300A_0180, items));
        file
    }

    /// A beam at gantry 0 then 90, couch 0, about the origin.
    fn two_points() -> Vec<Vec<Element>> {
        vec![
            point(Some("0"), None, Some("0"), Some("0\\0\\0")),
            point(Some("90"), None, None, None),
        ]
    }

    /// Where `beam`'s source is at gantry 0 and at gantry 90, one long.
    fn sources(beam: &PlanBeam) -> (Vec3, Vec3) {
        let unit = |index: usize| {
            let geometry = beam.points[index].geometry.expect("a geometry");
            geometry.source.map(|v| v / geometry.sad)
        };
        (unit(0), unit(1))
    }

    // Story 845: a plan whose Patient Setup gives HFP, FFS or FFP draws its
    // beams for that position, each beam by its own setup. Gantry 0 is
    // above the couch (Anterior when supine, Posterior when prone) and
    // gantry 90 on the room's + X (the patient's Left for HFS and FFP,
    // Right for HFP and FFS).
    #[test]
    fn a_beam_is_drawn_for_the_position_its_patient_setup_gives() {
        for (value, position, above, side) in [
            ("HFS", PatientPosition::Hfs, -1.0, 1.0),
            ("HFP", PatientPosition::Hfp, 1.0, -1.0),
            ("FFS", PatientPosition::Ffs, -1.0, -1.0),
            ("FFP", PatientPosition::Ffp, 1.0, 1.0),
        ] {
            let file = plan_with_setups(
                &[("1", Some(value))],
                &[Some("1")],
                vec![("B1", two_points())],
            );
            let beams = plan_beams(&file);
            assert_eq!(
                beams[0].position,
                BeamPosition {
                    position,
                    source: PositionSource::Setup
                },
                "{value}"
            );
            let (at_0, at_90) = sources(&beams[0]);
            assert_close(at_0, [0.0, above, 0.0], &format!("{value} gantry 0"));
            assert_close(at_90, [side, 0.0, 0.0], &format!("{value} gantry 90"));
            assert_eq!(position_note(&beams), None, "{value}: nothing assumed");
            // The setup's position wins over the image series'.
            let on = plan_beams_on(&file, Some(PatientPosition::Hfs));
            assert_eq!(on[0].position.position, position, "{value}");
        }
        // Two setups: each beam its own, by number, as IS pads it; a beam
        // that names no setup among several has none.
        let file = plan_with_setups(
            &[("1", Some("HFS")), ("2", Some("FFP"))],
            &[Some(" 2"), Some("1"), None],
            vec![
                ("B1", two_points()),
                ("B2", two_points()),
                ("B3", two_points()),
            ],
        );
        assert_eq!(
            setup_positions(&file),
            [Some(PatientPosition::Ffp), Some(PatientPosition::Hfs), None]
        );
        // One setup and a beam that names none: that setup's.
        let file = plan_with_setups(&[("7", Some("hfp "))], &[None], vec![("B1", two_points())]);
        assert_eq!(setup_positions(&file), [Some(PatientPosition::Hfp)]);
    }

    // Story 845: without a position in the plan's setup, the image series'
    // is used; with neither, HFS is assumed and the views are told.
    #[test]
    fn a_beam_falls_back_to_the_series_position_then_to_hfs_assumed() {
        let series = Some(PatientPosition::Ffs);
        for (what, file) in [
            (
                "no Patient Setup Sequence",
                plan_file(vec![("B1", two_points())]),
            ),
            (
                "a setup with no Patient Position",
                plan_with_setups(&[("1", None)], &[Some("1")], vec![("B1", two_points())]),
            ),
            (
                "a setup the plan does not hold",
                plan_with_setups(
                    &[("1", Some("HFP"))],
                    &[Some("4")],
                    vec![("B1", two_points())],
                ),
            ),
            (
                "a position that is not drawn",
                plan_with_setups(
                    &[("1", Some("HFDR"))],
                    &[Some("1")],
                    vec![("B1", two_points())],
                ),
            ),
        ] {
            assert_eq!(setup_positions(&file), [None], "{what}");
            let on = plan_beams_on(&file, series);
            assert_eq!(
                on[0].position,
                BeamPosition {
                    position: PatientPosition::Ffs,
                    source: PositionSource::Series
                },
                "{what}"
            );
            let (at_0, at_90) = sources(&on[0]);
            assert_close(at_0, [0.0, -1.0, 0.0], &format!("{what}: gantry 0"));
            assert_close(at_90, [-1.0, 0.0, 0.0], &format!("{what}: gantry 90"));
            assert_eq!(position_note(&on), None, "{what}");
            // Neither: drawn as HFS, and said so.
            let assumed = plan_beams(&file);
            assert_eq!(
                assumed[0].position,
                BeamPosition {
                    position: PatientPosition::Hfs,
                    source: PositionSource::Assumed
                },
                "{what}"
            );
            let (at_0, at_90) = sources(&assumed[0]);
            assert_close(at_0, [0.0, -1.0, 0.0], &format!("{what}: gantry 0"));
            assert_close(at_90, [1.0, 0.0, 0.0], &format!("{what}: gantry 90"));
            assert_eq!(
                position_note(&assumed),
                Some(POSITION_ASSUMED_NOTE),
                "{what}"
            );
        }
        assert_eq!(position_note(&[]), None, "no beams, nothing to say");
        assert_eq!(PatientPosition::parse("ffp"), Some(PatientPosition::Ffp));
        assert_eq!(PatientPosition::parse(""), None);
    }

    #[test]
    fn the_adapters_take_values_in_force_from_earlier_control_points() {
        let file = plan_file(vec![(
            "ARC",
            vec![
                point(Some("0"), Some("30"), Some("0"), Some("0\\0\\0")),
                point(Some("90"), None, None, None),
                point(None, None, Some("10"), Some("5\\6\\7")),
                // Not three numbers: not held, so the last is in force.
                point(None, None, None, Some("1\\2")),
            ],
        )]);
        let beam = &beams(&file).beams[0];
        assert_eq!(angles_at(beam, 0), Some(angles(0.0, 30.0, 0.0)));
        assert_eq!(angles_at(beam, 1), Some(angles(90.0, 30.0, 0.0)));
        assert_eq!(angles_at(beam, 2), Some(angles(90.0, 30.0, 10.0)));
        assert_eq!(angles_at(beam, 4), None, "no such control point");
        let own = &isocenters(&file)[0];
        let held = in_force(beam, own);
        assert_eq!(
            held,
            [
                Held::Own([0.0, 0.0, 0.0]),
                Held::Inherited([0.0, 0.0, 0.0]),
                Held::Own([5.0, 6.0, 7.0]),
                Held::Inherited([5.0, 6.0, 7.0]),
            ]
        );
        let beams = plan_beams(&file);
        let geometry = beams[0].points[1].geometry.expect("geometry");
        assert_close(geometry.source, [1000.0, 0.0, 0.0], "inherited couch");
        assert_eq!(
            beams[0].points[3].geometry.unwrap().isocentre,
            [5.0, 6.0, 7.0]
        );
        assert_eq!(beams[0].label, "ARC");
        assert_eq!(beams[0].number.as_deref(), Some("1"));
        assert_eq!(beams[0].selector_label(), "1 \u{00B7} ARC");
        let mut unnamed = beams[0].clone();
        unnamed.label = "1".to_owned();
        assert_eq!(unnamed.selector_label(), "1");
        unnamed.number = None;
        unnamed.label = "item 1".to_owned();
        assert_eq!(unnamed.selector_label(), "item 1");
    }

    /// A Beam Limiting Device Position Sequence holding a device of each
    /// `kind` at its `positions`: jaws, or an MLC (`MLCX`).
    pub(crate) fn jaws(devices: &[(&str, &str)]) -> Element {
        sq(
            0x300A_011A,
            devices
                .iter()
                .map(|(kind, positions)| {
                    let mut kind = kind.as_bytes().to_vec();
                    if kind.len() % 2 == 1 {
                        kind.push(b' ');
                    }
                    vec![text(0x300A_00B8, b"CS", &kind), ds(0x300A_011C, positions)]
                })
                .collect(),
        )
    }

    // SE-76's field outline: the jaws in force, an inherited one included.
    #[test]
    fn the_jaws_in_force_come_with_each_control_point() {
        let mut first = point(Some("0"), None, Some("0"), Some("0\\0\\0"));
        first.push(jaws(&[("ASYMX", "-50\\40"), ("ASYMY", "-30\\60")]));
        let mut second = point(Some("90"), None, None, None);
        // Only Y held again: X is inherited.
        second.push(jaws(&[("Y", "-20\\20")]));
        let mut only_x = point(Some("0"), None, Some("0"), Some("0\\0\\0"));
        only_x.push(jaws(&[("X", "-10\\10")]));
        let file = plan_file(vec![
            ("JAWS", vec![first, second, point(None, None, None, None)]),
            ("HALF", vec![only_x]),
        ]);
        let beams = plan_beams(&file);
        let held: Vec<_> = beams[0].points.iter().map(|p| p.jaws).collect();
        assert_eq!(
            held,
            [
                Some([-50.0, 40.0, -30.0, 60.0]),
                Some([-50.0, 40.0, -20.0, 20.0]),
                Some([-50.0, 40.0, -20.0, 20.0]),
            ]
        );
        assert_eq!(beams[1].points[0].jaws, None, "no Y jaws held");
        assert_eq!(jaws_at(&super::beams(&file).beams[0], 9), None);
    }

    // SE-77's readout: the MLC and each angle in force, inherited ones
    // included, and a gantry angle shown without a couch angle.
    #[test]
    fn the_mlc_and_each_angle_in_force_come_with_each_control_point() {
        let mut first = point(Some("10"), Some("30"), None, None);
        first.push(jaws(&[("MLCX", "-5\\-4\\5\\6")]));
        let file = plan_file(vec![(
            "ARC",
            vec![first, point(Some("20"), None, None, None)],
        )]);
        let beams = plan_beams(&file);
        let points = &beams[0].points;
        assert_eq!(points[0].mlc, Some(vec![-5.0, -4.0, 5.0, 6.0]));
        assert_eq!(points[1].mlc, points[0].mlc, "inherited");
        assert_eq!(
            points[1].held,
            HeldAngles {
                gantry: Some(20.0),
                collimator: Some(30.0),
                couch: None,
            }
        );
        // No couch angle: no angles for the geometry, but the gantry shows.
        assert_eq!(points[1].angles, None);
        let bare = plan_beams(&plan_file(vec![("B", vec![point(None, None, None, None)])]));
        assert_eq!(bare[0].points[0].mlc, None);
        assert_eq!(bare[0].points[0].held, HeldAngles::default());
    }

    #[test]
    fn no_gantry_couch_or_isocentre_is_no_geometry() {
        let file = plan_file(vec![
            (
                "NOGANTRY",
                vec![point(None, Some("0"), Some("0"), Some("0\\0\\0"))],
            ),
            (
                "NOCOUCH",
                vec![point(Some("0"), None, None, Some("0\\0\\0"))],
            ),
            ("NOISO", vec![point(Some("0"), None, Some("0"), None)]),
            // No collimator angle counts as 0.
            (
                "NOCOLL",
                vec![point(Some("0"), None, Some("0"), Some("0\\0\\0"))],
            ),
        ]);
        let plan = beams(&file);
        assert_eq!(angles_at(&plan.beams[0], 0), None);
        assert_eq!(angles_at(&plan.beams[1], 0), None);
        let drawn: Vec<bool> = plan_beams(&file)
            .iter()
            .map(|beam| beam.points[0].geometry.is_some())
            .collect();
        assert_eq!(drawn, [false, false, false, true]);
        assert_eq!(angles_at(&plan.beams[3], 0), Some(angles(0.0, 0.0, 0.0)));
    }

    #[test]
    fn a_plan_with_no_beams_or_another_scope_gives_none() {
        assert!(plan_beams(&plan_file(Vec::new())).is_empty());
        // An RT Ion Plan.
        let ion = file_of(vec![text(
            0x0008_0016,
            b"UI",
            b"1.2.840.10008.5.1.4.1.1.481.8\0",
        )]);
        assert!(plan_beams(&ion).is_empty());
        // Not a plan.
        assert!(plan_beams(&file_of(Vec::new())).is_empty());
    }

    #[test]
    fn a_beams_sad_is_its_own_or_the_default() {
        let file = plan_file(vec![(
            "B",
            vec![point(Some("0"), None, Some("0"), Some("0\\0\\0"))],
        )]);
        let mut beam = beams(&file).beams.remove(0);
        let held = [Held::Own([0.0; 3])];
        let sad = |beam: &Beam| {
            geometry_at(beam, &held, 0, PatientPosition::Hfs)
                .unwrap()
                .sad
        };
        assert_eq!(sad(&beam), DEFAULT_SAD);
        beam.sad = Some(800.0);
        assert_eq!(sad(&beam), 800.0);
        beam.sad = Some(0.0);
        assert_eq!(sad(&beam), DEFAULT_SAD, "not above 0");
    }

    #[test]
    fn the_point_drawn_is_the_one_asked_for_or_the_first_with_geometry() {
        let file = plan_file(vec![(
            "B",
            vec![
                point(None, None, None, None),
                point(Some("10"), None, Some("0"), Some("0\\0\\0")),
                point(Some("20"), None, None, None),
            ],
        )]);
        let beam = &plan_beams(&file)[0];
        assert_eq!(beam.drawn_point(Some(2)).map(|(i, _)| i), Some(2));
        assert_eq!(beam.drawn_point(None).map(|(i, _)| i), Some(1));
        assert_eq!(beam.drawn_point(Some(0)).map(|(i, _)| i), Some(1));
        assert_eq!(beam.drawn_point(Some(9)).map(|(i, _)| i), Some(1));
    }
}
