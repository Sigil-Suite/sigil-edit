// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A plan's isocenter, as the isocenter shift reads and moves it
//! (requirements 5.5 and 5.8). Pure functions: the command's builder
//! ([`crate::isocenter_edit`]) and the plan view's dialog both use them, so
//! what the dialog shows is what the command does.
//!
//! A shift is in the DICOM patient coordinate system, the one Isocenter
//! Position (300A,012C) uses, in mm along x, y and z: + x is to the
//! patient's Left, + y Posterior and + z Superior (5.8). The dialog's
//! fields are labelled so: [`X_LABEL`], [`Y_LABEL`] and [`Z_LABEL`].
//!
//! - [`isocenters`]: each beam of the plan's Beam Sequence with every
//!   control point of it that holds its own Isocenter Position. A control
//!   point that leaves it out, or holds it empty, inherits it, and is given
//!   no element.
//! - [`shift`]: one position moved by an offset. Each coordinate is the sum
//!   rounded to 6 decimal places (a nanometre), so that 0.1 + 0.2 is
//!   written as 0.3, and must be written as DS ([`crate::ds`]).
//! - [`distinct`]: the isocenters of the plan, each once, in the order of
//!   first appearance, for the dialog's preview.
//! - [`in_force`]: the Isocenter Position in force at each control point
//!   of a beam, by the plan's rule for values in force ([`Held`]): its own,
//!   else the nearest earlier control point's own. A position that is not
//!   three numbers is not held, as a value that is not a number is not.

use std::fmt;

use sigiledit_dicom::{DicomFile, Value};

use super::plan::{Beam, Held, beams, parse};
use super::values;
use crate::commands::ApplyError;
use crate::ds::ds_text;
use crate::tags::NodePath;

/// (300A,012C) Isocenter Position.
pub const ISOCENTER_POSITION: u32 = 0x300A_012C;

/// The label of the x field: + x is to the patient's Left (5.8).
pub const X_LABEL: &str = "x (+ Left) mm";
/// The label of the y field: + y is Posterior (5.8).
pub const Y_LABEL: &str = "y (+ Posterior) mm";
/// The label of the z field: + z is Superior (5.8).
pub const Z_LABEL: &str = "z (+ Superior) mm";

/// Why an isocenter shift is not made. Nothing changed. Its text is the
/// message the user sees.
#[derive(Clone, Debug, PartialEq)]
pub enum IsocenterError {
    /// The plan is not open.
    NotOpen,
    /// The plan is not a photon or electron plan (5.10).
    NotPhotonOrElectron,
    /// No control point of any beam holds an Isocenter Position.
    NoIsocenter,
    /// An Isocenter Position of the beam named is not three numbers.
    NotANumber(String),
    /// The offset is (0, 0, 0).
    ZeroShift,
    /// A coordinate of the offset is not a number.
    BadOffset,
    /// A shifted coordinate does not fit in a DS of 16 characters.
    DoesNotFit(f64),
    /// The command layer refused the edits.
    Apply(ApplyError),
}

impl fmt::Display for IsocenterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IsocenterError::NotOpen => f.write_str("The plan is not open."),
            IsocenterError::NotPhotonOrElectron => {
                f.write_str("Isocenter shifts are offered for photon and electron plans only.")
            }
            IsocenterError::NoIsocenter => {
                f.write_str("No beam of this plan holds an Isocenter Position to shift.")
            }
            IsocenterError::NotANumber(beam) => write!(
                f,
                "Beam \"{beam}\" has an Isocenter Position that is not three numbers."
            ),
            IsocenterError::ZeroShift => f.write_str("Enter a shift other than (0, 0, 0)."),
            IsocenterError::BadOffset => f.write_str("Enter a shift in mm for x, y and z."),
            IsocenterError::DoesNotFit(value) => write!(
                f,
                "{value} mm does not fit in a Decimal String of 16 characters."
            ),
            IsocenterError::Apply(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for IsocenterError {}

/// One control point that holds its own Isocenter Position.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnIsocenter {
    /// Its item of the Control Point Sequence (300A,0111).
    pub point: NodePath,
    /// The position, in mm; `None` when it is not three numbers.
    pub position: Option<[f64; 3]>,
}

/// One beam of a plan, with the control points that hold an Isocenter
/// Position of their own.
#[derive(Clone, Debug, PartialEq)]
pub struct BeamIsocenter {
    /// Beam Number (300A,00C0); `None` when absent or empty.
    pub number: Option<String>,
    /// The beam as a message names it: see [`crate::Beam::label`].
    pub label: String,
    /// Its control points that hold their own Isocenter Position, in order.
    pub points: Vec<OwnIsocenter>,
}

/// `text`, a DS value of three numbers separated by `\`, as a position;
/// `None` when it has fewer or more values, or one is not a number.
pub fn parse_position(text: &str) -> Option<[f64; 3]> {
    let parts: Vec<Option<f64>> = text.split('\\').map(parse).collect();
    match parts.as_slice() {
        [Some(x), Some(y), Some(z)] => Some([*x, *y, *z]),
        _ => None,
    }
}

/// The beams of `file` with their own Isocenter Positions: see the module
/// documentation. One entry per item of the Beam Sequence, a beam that
/// holds none included, with no points.
pub fn isocenters(file: &DicomFile) -> Vec<BeamIsocenter> {
    beams(file)
        .beams
        .into_iter()
        .map(|beam| {
            let points = beam
                .control_points
                .iter()
                .filter_map(|point| {
                    let item = point.path.item(file)?;
                    let element = item.data_set.get(ISOCENTER_POSITION)?;
                    if !matches!(element.value, Value::Bytes(_)) {
                        return Some(OwnIsocenter {
                            point: point.path.clone(),
                            position: None,
                        });
                    }
                    let text = values(&item.data_set, ISOCENTER_POSITION)?.join("\\");
                    // An empty value holds nothing: the point inherits.
                    if text.trim_matches(|c| c == '\\' || c == ' ').is_empty() {
                        return None;
                    }
                    Some(OwnIsocenter {
                        point: point.path.clone(),
                        position: parse_position(&text),
                    })
                })
                .collect();
            BeamIsocenter {
                label: beam.label(),
                number: beam.number,
                points,
            }
        })
        .collect()
}

/// The Isocenter Position in force at each control point of `beam`, in
/// order: see the module documentation. `own` is the beam's entry of
/// [`isocenters`] for the same file.
pub fn in_force(beam: &Beam, own: &BeamIsocenter) -> Vec<Held<[f64; 3]>> {
    let mut last: Option<[f64; 3]> = None;
    beam.control_points
        .iter()
        .map(|point| {
            let position = own
                .points
                .iter()
                .find(|held| held.point == point.path)
                .and_then(|held| held.position);
            let held = Held::from(position, &last);
            if position.is_some() {
                last = position;
            }
            held
        })
        .collect()
}

/// The isocenters of `beams`, each once, in the order of first appearance.
/// A position that is not three numbers is left out.
pub fn distinct(beams: &[BeamIsocenter]) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = Vec::new();
    for position in beams
        .iter()
        .flat_map(|beam| &beam.points)
        .filter_map(|point| point.position)
    {
        if !out.contains(&position) {
            out.push(position);
        }
    }
    out
}

/// `value` rounded to 6 decimal places; -0 is 0.
fn round_position(value: f64) -> f64 {
    let rounded = (value * 1e6).round() / 1e6;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// `position` moved by `offset`, in mm: see the module documentation.
/// Refused when a coordinate of `offset` is not a number, or a result does
/// not fit in a DS.
pub fn shift(position: [f64; 3], offset: [f64; 3]) -> Result<[f64; 3], IsocenterError> {
    if offset.iter().any(|value| !value.is_finite()) {
        return Err(IsocenterError::BadOffset);
    }
    let mut out = [0.0; 3];
    for (axis, value) in out.iter_mut().enumerate() {
        let sum = position[axis] + offset[axis];
        let rounded = round_position(sum);
        if !rounded.is_finite() || ds_text(rounded).is_err() {
            return Err(IsocenterError::DoesNotFit(sum));
        }
        *value = rounded;
    }
    Ok(out)
}

/// `position` as Isocenter Position holds it: each coordinate as DS,
/// separated by `\`. Refused when one does not fit.
pub fn position_ds(position: [f64; 3]) -> Result<String, IsocenterError> {
    let parts = position
        .iter()
        .map(|value| ds_text(*value).map_err(|_| IsocenterError::DoesNotFit(*value)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(parts.join("\\"))
}

/// `value` with a Unicode minus in place of `-`.
fn minus(text: String) -> String {
    match text.strip_prefix('-') {
        Some(rest) => format!("−{rest}"),
        None => text,
    }
}

/// A position as the preview shows it: one decimal each, *(0.0, −12.5,
/// 4.0)*.
pub fn position_text(position: [f64; 3]) -> String {
    let parts: Vec<String> = position
        .iter()
        .map(|value| {
            let text = format!("{value:.1}");
            // No "−0.0".
            if text.trim_start_matches('-') == "0.0" {
                "0.0".to_owned()
            } else {
                minus(text)
            }
        })
        .collect();
    format!("({})", parts.join(", "))
}

/// The preview of one isocenter: *(0.0, −12.5, 4.0) → (2.0, −12.5, 3.0)
/// mm*.
pub fn preview_text(before: [f64; 3], after: [f64; 3]) -> String {
    format!("{} → {} mm", position_text(before), position_text(after))
}

/// An offset as a title shows it: each its shortest text, *(10, −5, 20)*.
pub fn offset_text(offset: [f64; 3]) -> String {
    let parts: Vec<String> = offset
        .iter()
        .map(|value| {
            let value = if *value == 0.0 { 0.0 } else { *value };
            minus(format!("{value}"))
        })
        .collect();
    format!("({})", parts.join(", "))
}

/// The beams a shift applies to, as the dialog's context line names them:
/// *beam 1*, *beams 1 and 2*, *beams 1, 2 and 3*, each by its Beam Number,
/// or its label without one. Empty for none.
pub fn beams_text(beams: &[BeamIsocenter]) -> String {
    let names: Vec<String> = beams
        .iter()
        .map(|beam| beam.number.clone().unwrap_or_else(|| beam.label.clone()))
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => format!("beam {one}"),
        [rest @ .., last] => format!("beams {} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req-5.8 @unit: Isocenter shifts use the DICOM patient coordinate
    // system.
    #[test]
    fn a_shift_adds_the_offset_in_patient_coordinates() {
        assert_eq!(
            shift([0.0, 0.0, 0.0], [10.0, -5.0, 20.0]).unwrap(),
            [10.0, -5.0, 20.0]
        );
        assert_eq!(
            position_ds(shift([0.0, 0.0, 0.0], [10.0, -5.0, 20.0]).unwrap()).unwrap(),
            "10\\-5\\20"
        );
        // The dialog labels x, y and z as Left, Posterior and Superior.
        assert_eq!(X_LABEL, "x (+ Left) mm");
        assert_eq!(Y_LABEL, "y (+ Posterior) mm");
        assert_eq!(Z_LABEL, "z (+ Superior) mm");
    }

    #[test]
    fn a_sum_is_cleaned_of_rounding_noise() {
        assert_eq!(
            shift([0.1, -12.5, 4.0], [0.2, 0.0, -1.0]).unwrap(),
            [0.3, -12.5, 3.0]
        );
        // -0 is written 0.
        let moved = shift([5.0, 0.0, 0.0], [-5.0, 0.0, 0.0]).unwrap();
        assert_eq!(moved[0].to_bits(), 0.0_f64.to_bits());
        assert_eq!(position_ds(moved).unwrap(), "0\\0\\0");
    }

    #[test]
    fn a_bad_offset_or_a_result_too_long_is_refused() {
        for offset in [
            [f64::NAN, 0.0, 0.0],
            [0.0, f64::INFINITY, 0.0],
            [0.0, 0.0, f64::NEG_INFINITY],
        ] {
            assert_eq!(
                shift([0.0; 3], offset),
                Err(IsocenterError::BadOffset),
                "{offset:?}"
            );
        }
        // 17 characters.
        assert_eq!(
            shift([0.0; 3], [0.0, 0.0, -123456789.123456]),
            Err(IsocenterError::DoesNotFit(-123456789.123456))
        );
        assert!(matches!(
            shift([f64::MAX, 0.0, 0.0], [f64::MAX, 0.0, 0.0]),
            Err(IsocenterError::DoesNotFit(_))
        ));
        assert_eq!(
            IsocenterError::DoesNotFit(1.5).to_string(),
            "1.5 mm does not fit in a Decimal String of 16 characters."
        );
    }

    #[test]
    fn a_position_is_exactly_three_numbers() {
        assert_eq!(parse_position("0\\0\\0"), Some([0.0, 0.0, 0.0]));
        assert_eq!(
            parse_position(" -12.5\\3.25 \\1e2"),
            Some([-12.5, 3.25, 100.0])
        );
        for text in ["1\\2", "1\\2\\3\\4", "1\\x\\3", "", "1\\\\3", "1\\2\\inf"] {
            assert_eq!(parse_position(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_preview_has_one_decimal_and_a_unicode_minus() {
        assert_eq!(
            preview_text([0.0, -12.5, 4.0], [2.0, -12.5, 3.0]),
            "(0.0, −12.5, 4.0) → (2.0, −12.5, 3.0) mm"
        );
        assert_eq!(position_text([0.04, -0.04, 1.26]), "(0.0, 0.0, 1.3)");
        assert_eq!(position_text([-100.0, 0.0, 0.0]), "(−100.0, 0.0, 0.0)");
    }

    #[test]
    fn an_offset_and_the_beams_are_named() {
        assert_eq!(offset_text([10.0, -5.0, 20.0]), "(10, −5, 20)");
        assert_eq!(offset_text([0.5, -0.0, 0.0]), "(0.5, 0, 0)");
        let beam = |number: Option<&str>, label: &str| BeamIsocenter {
            number: number.map(str::to_owned),
            label: label.to_owned(),
            points: Vec::new(),
        };
        assert_eq!(beams_text(&[]), "");
        assert_eq!(beams_text(&[beam(Some("1"), "A")]), "beam 1");
        assert_eq!(
            beams_text(&[beam(Some("1"), "A"), beam(Some("2"), "B")]),
            "beams 1 and 2"
        );
        assert_eq!(
            beams_text(&[beam(Some("1"), "A"), beam(None, "B"), beam(Some("3"), "C")]),
            "beams 1, B and 3"
        );
    }

    #[test]
    fn distinct_isocenters_keep_their_first_order() {
        let point = |position| OwnIsocenter {
            point: NodePath {
                part: crate::tags::Part::Body,
                levels: Vec::new(),
            },
            position,
        };
        let beams = [
            BeamIsocenter {
                number: Some("1".to_owned()),
                label: "A".to_owned(),
                points: vec![point(Some([1.0, 2.0, 3.0])), point(None)],
            },
            BeamIsocenter {
                number: Some("2".to_owned()),
                label: "B".to_owned(),
                points: vec![point(Some([0.0, 0.0, 0.0])), point(Some([1.0, 2.0, 3.0]))],
            },
        ];
        assert_eq!(distinct(&beams), [[1.0, 2.0, 3.0], [0.0, 0.0, 0.0]]);
    }
}
