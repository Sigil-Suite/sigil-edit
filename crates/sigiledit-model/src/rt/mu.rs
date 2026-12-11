// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A plan's MU, as MU scaling reads and scales it (requirement 5.5).
//!
//! - [`fraction_groups`]: each item of the plan's Fraction Group Sequence
//!   (300A,0070), with the Beam Meterset (300A,0086) of each item of its
//!   Referenced Beam Sequence (300C,0004) that holds one: where it is, its
//!   value, and the beam it is for; and the beams of its items that hold
//!   none, which are not scaled ([`unscaled_text`] says so).
//! - [`scale_plan`]: the scaling rule, a pure function. By a factor, each
//!   Beam Meterset is multiplied by it; to a total, each is multiplied by
//!   the total ÷ the group's sum, so the beams keep their proportions. Each
//!   result is rounded to 4 decimal places, and must be written as DS
//!   ([`crate::ds`]).
//! - [`mu_groups`]: the groups of a plan that MU scaling is offered for, or
//!   why it is not: a plan that is not photon or electron (5.10), that has
//!   no Fraction Group, or no Beam Meterset.
//!
//! Only the Beam Meterset values of one group are scaled. Beam Dose
//! (300A,0084), Cumulative Meterset Weights and prescriptions are not
//! changed: a weight is a share of the meterset, which scaling keeps. Only
//! the file given is read, so a file with pending edits shows them.

use std::fmt;

use sigiledit_dicom::{DicomFile, ElementPath, PathStep};

use super::plan::{beams, is_editable, items_of, parse, scope};
use super::{plain, same_number, sequence_items};
use crate::commands::ApplyError;
use crate::ds::{DsError, ds_text};

/// (300A,0070) Fraction Group Sequence.
const FRACTION_GROUP: u32 = 0x300A_0070;
/// (300A,0071) Fraction Group Number.
const FRACTION_GROUP_NUMBER: u32 = 0x300A_0071;
/// (300C,0004) Referenced Beam Sequence.
const REFERENCED_BEAM: u32 = 0x300C_0004;
/// (300C,0006) Referenced Beam Number.
const REFERENCED_BEAM_NUMBER: u32 = 0x300C_0006;
/// (300A,0086) Beam Meterset.
pub const BEAM_METERSET: u32 = 0x300A_0086;

/// One Beam Meterset of a Fraction Group.
#[derive(Clone, Debug, PartialEq)]
pub struct BeamMu {
    /// Referenced Beam Number (300C,0006), without padding; `None` when
    /// absent or empty.
    pub beam_number: Option<String>,
    /// The Beam Name (300A,00C2) of the beam with that number, when the
    /// Beam Sequence has one.
    pub beam_name: Option<String>,
    /// Where the Beam Meterset (300A,0086) is.
    pub path: ElementPath,
    /// Its value; `None` when it is not a number.
    pub value: Option<f64>,
}

impl BeamMu {
    /// The beam as a message names it: its name, its number, or its place.
    pub fn label(&self) -> String {
        self.beam_name
            .clone()
            .or_else(|| self.beam_number.clone())
            .unwrap_or_else(|| format!("item {}", self.path.steps[1].item + 1))
    }
}

/// One Fraction Group of a plan, with its Beam Metersets.
#[derive(Clone, Debug, PartialEq)]
pub struct FractionGroupMu {
    /// Its item of the Fraction Group Sequence, from 0.
    pub index: usize,
    /// Fraction Group Number (300A,0071), without padding; `None` when
    /// absent or empty.
    pub number: Option<String>,
    /// One per item of its Referenced Beam Sequence that holds a Beam
    /// Meterset, in order.
    pub beams: Vec<BeamMu>,
    /// The beams of its Referenced Beam Sequence items that hold no Beam
    /// Meterset, in order, each named as [`BeamMu::label`] names a beam:
    /// left out of the scaling.
    pub unscaled: Vec<String>,
}

impl FractionGroupMu {
    /// The group as the dialog and a command's title name it: *group 2*,
    /// by its Fraction Group Number, or its place without one.
    pub fn name(&self) -> String {
        match &self.number {
            Some(number) => format!("group {number}"),
            None => format!("group {}", self.index + 1),
        }
    }

    /// Each Beam Meterset's value, when every one is a number.
    pub fn values(&self) -> Option<Vec<f64>> {
        self.beams.iter().map(|beam| beam.value).collect()
    }

    /// The sum of its Beam Metersets, when every one is a number.
    pub fn total(&self) -> Option<f64> {
        self.values().map(|values| values.iter().sum())
    }
}

/// How MU is scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScaleMode {
    /// Each Beam Meterset times this.
    Factor(f64),
    /// The group's Beam Metersets made to sum to this, each in proportion.
    Total(f64),
}

/// Why MU is not scaled, or not offered. Nothing changed. Its text is the
/// message the user sees.
#[derive(Clone, Debug, PartialEq)]
pub enum MuError {
    /// The plan is not open.
    NotOpen,
    /// The plan is not a photon or electron plan (5.10).
    NotPhotonOrElectron,
    /// The plan has no Fraction Group Sequence item.
    NoFractionGroup,
    /// The group asked for is not one of the plan's.
    NoSuchGroup,
    /// No Referenced Beam item of the plan, or of the group, holds a Beam
    /// Meterset.
    NoBeamMeterset,
    /// A Beam Meterset of the group is not a number: the beam.
    MetersetNotANumber(String),
    /// The factor is 0 or less, or not a number.
    BadFactor,
    /// The total is 0 or less, or not a number.
    BadTarget,
    /// The group's Beam Metersets sum to 0 or less, so they cannot be
    /// scaled to a total.
    ZeroTotal,
    /// A scaled Beam Meterset would be 0 or less where it was more.
    NotPositive,
    /// A scaled Beam Meterset does not fit in a DS of 16 characters.
    DoesNotFit(f64),
    /// The command layer refused the edits.
    Apply(ApplyError),
}

impl fmt::Display for MuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MuError::NotOpen => f.write_str("The plan is not open."),
            MuError::NotPhotonOrElectron => {
                f.write_str("MU scaling is offered for photon and electron plans only.")
            }
            MuError::NoFractionGroup => {
                f.write_str("This plan has no Fraction Group, so it has no MU to scale.")
            }
            MuError::NoSuchGroup => f.write_str("The plan has no such Fraction Group."),
            MuError::NoBeamMeterset => f.write_str(
                "This plan's Fraction Group has no Beam Meterset, so it has no MU to scale.",
            ),
            MuError::MetersetNotANumber(beam) => {
                write!(f, "The Beam Meterset of beam {beam} is not a number.")
            }
            MuError::BadFactor => f.write_str("Enter a factor greater than 0."),
            MuError::BadTarget => f.write_str("Enter a total MU greater than 0."),
            MuError::ZeroTotal => {
                f.write_str("The group's MU totals 0, so it cannot be scaled to a total.")
            }
            MuError::NotPositive => f.write_str("A beam's MU would be 0 or less."),
            MuError::DoesNotFit(value) => write!(
                f,
                "{value} MU does not fit in a Decimal String of 16 characters."
            ),
            MuError::Apply(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for MuError {}

/// The Fraction Groups of `file`, each with its Beam Metersets: see the
/// module documentation. None for a plan without a Fraction Group
/// Sequence.
pub fn fraction_groups(file: &DicomFile) -> Vec<FractionGroupMu> {
    let Some(sequence) = file.body.get(FRACTION_GROUP) else {
        return Vec::new();
    };
    let names: Vec<(String, Option<String>)> = beams(file)
        .beams
        .into_iter()
        .filter_map(|beam| Some((beam.number?, beam.name)))
        .collect();
    sequence_items(sequence)
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let referenced = items_of(&group.data_set, REFERENCED_BEAM);
            let (beams, unscaled): (Vec<BeamMu>, Vec<BeamMu>) = referenced
                .iter()
                .enumerate()
                .map(|(item, beam)| {
                    let beam_number = plain(&beam.data_set, REFERENCED_BEAM_NUMBER)
                        .filter(|number| !number.is_empty());
                    let beam_name = beam_number.as_deref().and_then(|number| {
                        names
                            .iter()
                            .find(|(other, _)| same_number(other, number))
                            .and_then(|(_, name)| name.clone())
                    });
                    BeamMu {
                        beam_number,
                        beam_name,
                        path: ElementPath::nested(
                            vec![
                                PathStep {
                                    sequence: FRACTION_GROUP,
                                    item: index,
                                },
                                PathStep {
                                    sequence: REFERENCED_BEAM,
                                    item,
                                },
                            ],
                            BEAM_METERSET,
                        ),
                        value: plain(&beam.data_set, BEAM_METERSET)
                            .as_deref()
                            .and_then(parse),
                    }
                })
                .partition(|beam| {
                    referenced[beam.path.steps[1].item]
                        .data_set
                        .get(BEAM_METERSET)
                        .is_some()
                });
            FractionGroupMu {
                index,
                number: plain(&group.data_set, FRACTION_GROUP_NUMBER)
                    .filter(|number| !number.is_empty()),
                beams,
                unscaled: unscaled.iter().map(BeamMu::label).collect(),
            }
        })
        .collect()
}

/// The line the *Scale MU* dialog shows, in muted text, for the beams of a
/// group that hold no Beam Meterset, by the names [`FractionGroupMu`]
/// gives them: *1 beam has no Beam Meterset and is not scaled: SETUP.*, or
/// *2 beams have no Beam Meterset and are not scaled: SETUP, KV.* `None`
/// when there is none.
pub fn unscaled_text(unscaled: &[String]) -> Option<String> {
    match unscaled {
        [] => None,
        [one] => Some(format!(
            "1 beam has no Beam Meterset and is not scaled: {one}."
        )),
        several => Some(format!(
            "{} beams have no Beam Meterset and are not scaled: {}.",
            several.len(),
            several.join(", ")
        )),
    }
}

/// The Fraction Groups of `file` MU scaling is offered for: every group,
/// when `file` is a photon or electron plan with a Fraction Group and at
/// least one Beam Meterset. Otherwise why not, the message the plan view
/// shows in place of the button.
pub fn mu_groups(file: &DicomFile) -> Result<Vec<FractionGroupMu>, MuError> {
    if scope(file).is_none() || !is_editable(file) {
        return Err(MuError::NotPhotonOrElectron);
    }
    let groups = fraction_groups(file);
    if groups.is_empty() {
        return Err(MuError::NoFractionGroup);
    }
    if groups.iter().all(|group| group.beams.is_empty()) {
        return Err(MuError::NoBeamMeterset);
    }
    Ok(groups)
}

/// `value` rounded to 4 decimal places, as MU is written.
pub fn round_mu(value: f64) -> f64 {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    // No -0.
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// The Beam Meterset `values` scaled by `mode`, each rounded to 4 decimal
/// places: see the module documentation. Refused when the factor or total
/// is not a number above 0, when scaling to a total a group that sums to
/// 0 or less, when a value would become 0 or less where it was more (or
/// stays below 0), or when a value would not fit in a DS.
pub fn scale_plan(values: &[f64], mode: ScaleMode) -> Result<Vec<f64>, MuError> {
    let factor = match mode {
        ScaleMode::Factor(factor) => {
            if !factor.is_finite() || factor <= 0.0 {
                return Err(MuError::BadFactor);
            }
            factor
        }
        ScaleMode::Total(total) => {
            if !total.is_finite() || total <= 0.0 {
                return Err(MuError::BadTarget);
            }
            let sum: f64 = values.iter().sum();
            if sum.is_nan() || sum <= 0.0 {
                return Err(MuError::ZeroTotal);
            }
            total / sum
        }
    };
    values
        .iter()
        .map(|&value| {
            let scaled = round_mu(value * factor);
            if scaled < 0.0 || (scaled == 0.0 && value != 0.0) {
                return Err(MuError::NotPositive);
            }
            match ds_text(scaled) {
                Ok(_) => Ok(scaled),
                Err(DsError::NotFinite) => Err(MuError::DoesNotFit(scaled)),
                Err(DsError::TooLong(value)) => Err(MuError::DoesNotFit(value)),
            }
        })
        .collect()
}

/// A number the user typed: trimmed, and finite. `None` for anything
/// else, an empty field included.
pub fn parse_entry(text: &str) -> Option<f64> {
    parse(text)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::Element;

    const PLAN_CLASS: &[u8] = b"1.2.840.10008.5.1.4.1.1.481.5\0";

    fn ds(tag: u32, value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(tag, b"DS", &bytes)
    }

    fn is(tag: u32, value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(tag, b"IS", &bytes)
    }

    /// A Fraction Group numbered `number` of `beams`, each a beam number
    /// and, when given, its Beam Meterset, with a Beam Dose of 2.
    pub(crate) fn group(number: &str, beams: &[(&str, Option<&str>)]) -> Vec<Element> {
        vec![
            is(FRACTION_GROUP_NUMBER, number),
            sq(
                REFERENCED_BEAM,
                beams
                    .iter()
                    .map(|(beam, meterset)| {
                        let mut item = vec![ds(0x300A_0084, "2")];
                        if let Some(meterset) = meterset {
                            item.push(ds(BEAM_METERSET, meterset));
                        }
                        item.push(is(REFERENCED_BEAM_NUMBER, beam));
                        item
                    })
                    .collect(),
            ),
        ]
    }

    /// A photon plan with `groups` and beams 1 `A` and 2 `B`, each with
    /// one control point of Cumulative Meterset Weight 0.
    pub(crate) fn mu_plan(groups: Vec<Vec<Element>>) -> DicomFile {
        let beam = |number: &str, name: &str| {
            vec![
                is(0x300A_00C0, number),
                text(0x300A_00C2, b"LO", format!("{name} ").as_bytes()),
                sq(
                    0x300A_0111,
                    vec![vec![is(0x300A_0112, "0"), ds(0x300A_0134, "0")]],
                ),
            ]
        };
        let mut elements = vec![
            text(0x0008_0016, b"UI", PLAN_CLASS),
            text(0x300A_0002, b"SH", b"PLAN"),
        ];
        if !groups.is_empty() {
            elements.push(sq(FRACTION_GROUP, groups));
        }
        elements.push(sq(0x300A_00B0, vec![beam("1", "A"), beam("2", "B")]));
        file_of(elements)
    }

    #[test]
    fn each_group_lists_its_beam_metersets_and_where_they_are() {
        let file = mu_plan(vec![
            group("1", &[("1", Some("250")), ("2", Some("x")), ("3", None)]),
            group("7", &[("2", Some("50"))]),
        ]);
        let groups = fraction_groups(&file);
        assert_eq!(groups.len(), 2);
        let first = &groups[0];
        assert_eq!(first.name(), "group 1");
        // The item with no Beam Meterset is not listed, but named as not
        // scaled.
        assert_eq!(first.beams.len(), 2);
        assert_eq!(first.unscaled, ["3"]);
        assert_eq!(first.beams[0].beam_number.as_deref(), Some("1"));
        assert_eq!(first.beams[0].beam_name.as_deref(), Some("A"));
        assert_eq!(first.beams[0].label(), "A");
        assert_eq!(first.beams[0].value, Some(250.0));
        assert_eq!(
            first.beams[0].path,
            ElementPath::nested(
                vec![
                    PathStep {
                        sequence: FRACTION_GROUP,
                        item: 0
                    },
                    PathStep {
                        sequence: REFERENCED_BEAM,
                        item: 0
                    },
                ],
                BEAM_METERSET
            )
        );
        // Not a number: listed with no value, and the group has no total.
        assert_eq!(first.beams[1].value, None);
        assert_eq!(first.total(), None);
        let second = &groups[1];
        assert_eq!(second.name(), "group 7");
        assert_eq!(second.total(), Some(50.0));
        assert_eq!(second.beams[0].path.steps[0].item, 1);
        assert!(second.unscaled.is_empty());
    }

    #[test]
    fn a_beam_without_a_meterset_is_named_as_not_scaled() {
        let file = mu_plan(vec![group(
            "1",
            &[("1", Some("250")), ("9", None), ("2", None), ("", None)],
        )]);
        let group = &fraction_groups(&file)[0];
        assert_eq!(group.beams.len(), 1);
        // By its name, its number without one, or its place without either.
        assert_eq!(group.unscaled, ["9", "B", "item 4"]);
        assert_eq!(unscaled_text(&[]), None);
        assert_eq!(
            unscaled_text(&["SETUP".to_owned()]).as_deref(),
            Some("1 beam has no Beam Meterset and is not scaled: SETUP.")
        );
        assert_eq!(
            unscaled_text(&group.unscaled).as_deref(),
            Some("3 beams have no Beam Meterset and are not scaled: 9, B, item 4.")
        );
    }

    #[test]
    fn a_factor_scales_each_meterset_rounded_to_4_places() {
        assert_eq!(
            scale_plan(&[250.0, 100.0], ScaleMode::Factor(1.1)).unwrap(),
            [275.0, 110.0]
        );
        assert_eq!(
            scale_plan(&[100.0], ScaleMode::Factor(1.0 / 3.0)).unwrap(),
            [33.3333]
        );
        assert_eq!(
            scale_plan(&[0.00004], ScaleMode::Factor(1.0)),
            Err(MuError::NotPositive)
        );
        // A beam of 0 MU stays 0.
        assert_eq!(
            scale_plan(&[0.0, 10.0], ScaleMode::Factor(2.0)).unwrap(),
            [0.0, 20.0]
        );
    }

    #[test]
    fn a_total_scales_each_meterset_in_proportion() {
        let scaled = scale_plan(&[250.0, 100.0], ScaleMode::Total(700.0)).unwrap();
        assert_eq!(scaled, [500.0, 200.0]);
        let scaled = scale_plan(&[1.0, 2.0], ScaleMode::Total(1.0)).unwrap();
        assert_eq!(scaled, [0.3333, 0.6667]);
        assert_eq!(
            scale_plan(&[0.0, 0.0], ScaleMode::Total(10.0)),
            Err(MuError::ZeroTotal)
        );
    }

    #[test]
    fn a_factor_or_total_of_0_or_less_or_not_a_number_is_refused() {
        for factor in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                scale_plan(&[100.0], ScaleMode::Factor(factor)),
                Err(MuError::BadFactor),
                "{factor}"
            );
        }
        for total in [0.0, -5.0, f64::NAN] {
            assert_eq!(
                scale_plan(&[100.0], ScaleMode::Total(total)),
                Err(MuError::BadTarget),
                "{total}"
            );
        }
        assert_eq!(parse_entry(" 1.5 "), Some(1.5));
        assert_eq!(parse_entry("abc"), None);
        assert_eq!(parse_entry(""), None);
        assert_eq!(parse_entry("inf"), None);
    }

    #[test]
    fn a_meterset_too_long_for_ds_is_refused() {
        assert!(matches!(
            scale_plan(&[123456789.0], ScaleMode::Factor(1000.1234)),
            Err(MuError::DoesNotFit(_))
        ));
    }

    #[test]
    fn scaling_is_offered_only_for_a_beam_plan_with_metersets() {
        let groups = mu_groups(&mu_plan(vec![group("1", &[("1", Some("250"))])])).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(mu_groups(&mu_plan(vec![])), Err(MuError::NoFractionGroup));
        assert_eq!(
            mu_groups(&mu_plan(vec![group("1", &[("1", None)])])),
            Err(MuError::NoBeamMeterset)
        );
        let ion = file_of(vec![text(
            0x0008_0016,
            b"UI",
            b"1.2.840.10008.5.1.4.1.1.481.8\0",
        )]);
        assert_eq!(mu_groups(&ion), Err(MuError::NotPhotonOrElectron));
        let brachy = file_of(vec![
            text(0x0008_0016, b"UI", PLAN_CLASS),
            sq(0x300A_0230, vec![vec![]]),
        ]);
        assert_eq!(mu_groups(&brachy), Err(MuError::NotPhotonOrElectron));
        assert_eq!(
            MuError::NoFractionGroup.to_string(),
            "This plan has no Fraction Group, so it has no MU to scale."
        );
    }
}
