// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! MU scaling (requirement 5.5) as one command.
//!
//! [`Workspace::scale_mu`] scales the Beam Meterset (300A,0086) of every
//! beam of one Fraction Group of a photon or electron plan, by a factor or
//! to a total ([`crate::rt::mu`]), as one [`CommandKind::ScaleMu`]
//! command: one line per Beam Meterset, undone and redone together. Nothing
//! else changes: not Beam Dose, not a Cumulative Meterset Weight, not a
//! prescription, and not another group. Every check is made before any
//! edit, so a refusal makes no command. It takes no UI type, so the plan
//! view's dialog and, later, an agent's tool both call it. Nothing is
//! written to disk.

use crate::commands::{Command, CommandKind, Edit, Source};
use crate::ds::ds_text;
use crate::rt::mu::{FractionGroupMu, MuError, ScaleMode, mu_groups, scale_plan};
use crate::rt::plan::plan_name;
use crate::workspace::{FileId, Workspace};

/// A number in a command's title: its shortest text.
fn number_text(value: f64) -> String {
    format!("{value}")
}

/// The title of a [`CommandKind::ScaleMu`] command: *Scale MU ×1.1 of
/// "PLAN"* or *Scale MU to 600 of "PLAN"*, with *(group 2)* after it when
/// the plan has more than one Fraction Group.
pub fn scale_mu_title(plan: &str, mode: ScaleMode, group: Option<&str>) -> String {
    let how = match mode {
        ScaleMode::Factor(factor) => format!("×{}", number_text(factor)),
        ScaleMode::Total(total) => format!("to {}", number_text(total)),
    };
    match group {
        Some(group) => format!("Scale MU {how} of \"{plan}\" ({group})"),
        None => format!("Scale MU {how} of \"{plan}\""),
    }
}

impl Workspace {
    /// The Fraction Group `group` (its item, from 0) of the open plan
    /// `plan`, with what MU scaling needs of it, or why it is not offered.
    pub fn mu_group(&self, plan: FileId, group: usize) -> Result<FractionGroupMu, MuError> {
        let open = self.get(plan).ok_or(MuError::NotOpen)?;
        let mut groups = mu_groups(&open.file)?;
        if group >= groups.len() {
            return Err(MuError::NoSuchGroup);
        }
        Ok(groups.swap_remove(group))
    }

    /// Scales the MU of Fraction Group `group` of the open plan `plan` by
    /// `mode`, as one [`CommandKind::ScaleMu`] command asked for by
    /// `source`: see the module documentation. Refused, with no command
    /// made, when the plan is not open or not a photon or electron plan,
    /// has no Fraction Group or no Beam Meterset in the group, when one of
    /// the group's Beam Metersets is not a number, or when [`scale_plan`]
    /// refuses the scaling.
    pub fn scale_mu(
        &mut self,
        plan: FileId,
        group: usize,
        mode: ScaleMode,
        source: Source,
    ) -> Result<&Command, MuError> {
        let open = self.get(plan).ok_or(MuError::NotOpen)?;
        let groups = mu_groups(&open.file)?;
        let several = groups.len() > 1;
        let chosen = groups.get(group).ok_or(MuError::NoSuchGroup)?;
        if chosen.beams.is_empty() {
            return Err(MuError::NoBeamMeterset);
        }
        let values: Vec<f64> = chosen
            .beams
            .iter()
            .map(|beam| {
                beam.value
                    .ok_or_else(|| MuError::MetersetNotANumber(beam.label()))
            })
            .collect::<Result<_, _>>()?;
        let scaled = scale_plan(&values, mode)?;
        let edits = chosen
            .beams
            .iter()
            .zip(scaled)
            .map(|(beam, value)| {
                let text = ds_text(value).map_err(|_| MuError::DoesNotFit(value))?;
                Ok(Edit::set_value(plan, beam.path.clone(), text))
            })
            .collect::<Result<Vec<_>, MuError>>()?;
        let group_name = several.then(|| chosen.name());
        let title = scale_mu_title(&plan_name(&open.file), mode, group_name.as_deref());
        self.apply_titled(CommandKind::ScaleMu, edits, source, Some(title))
            .map_err(MuError::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::PlanEffect;
    use crate::references::tests::workspace;
    use crate::rt::mu::BEAM_METERSET;
    use crate::rt::mu::tests::{group, mu_plan};
    use crate::rt::tests::file_of;
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::{DicomFile, ElementPath, PathStep, Value};

    /// The bytes at `path` of the first file.
    fn bytes(workspace: &Workspace, path: &ElementPath) -> Vec<u8> {
        match &element_at(&workspace.files()[0].file, path).unwrap().value {
            Value::Bytes(bytes) => bytes.clone(),
            other => panic!("not a value: {other:?}"),
        }
    }

    fn meterset(group: usize, beam: usize) -> ElementPath {
        ElementPath::nested(
            vec![
                PathStep {
                    sequence: 0x300A_0070,
                    item: group,
                },
                PathStep {
                    sequence: 0x300C_0004,
                    item: beam,
                },
            ],
            BEAM_METERSET,
        )
    }

    fn two_groups() -> DicomFile {
        mu_plan(vec![
            group("1", &[("1", Some("250")), ("2", Some("100"))]),
            group("2", &[("1", Some("40"))]),
        ])
    }

    #[test]
    fn scaling_is_one_command_of_one_line_per_beam_meterset() {
        let mut ws = workspace(vec![two_groups()]);
        let plan = ws.files()[0].id;
        let before = ws.files()[0].file.clone();
        let command = ws
            .scale_mu(plan, 0, ScaleMode::Factor(1.1), Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::ScaleMu);
        assert_eq!(command.kind.plan_effect(), PlanEffect::Mu);
        assert_eq!(command.source, Source::User);
        assert_eq!(
            command.description.title,
            "Scale MU ×1.1 of \"PLAN\" (group 1)"
        );
        let paths: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
        assert_eq!(paths, [&meterset(0, 0), &meterset(0, 1)]);
        assert_eq!(bytes(&ws, &meterset(0, 0)), b"275 ");
        assert_eq!(bytes(&ws, &meterset(0, 1)), b"110 ");
        // The other group, the Beam Doses and the weights are as they were.
        assert_eq!(bytes(&ws, &meterset(1, 0)), b"40");
        let mut expected = before.clone();
        for (path, value) in [(meterset(0, 0), "275"), (meterset(0, 1), "110")] {
            expected
                .set_value(&path, value.as_bytes().to_vec())
                .unwrap();
        }
        assert_eq!(ws.files()[0].file, expected, "nothing else changed");
        assert_eq!(ws.pending().len(), 1);
        // One undo puts every value back, one redo makes them again.
        ws.undo().unwrap();
        assert_eq!(ws.files()[0].file, before);
        assert!(ws.pending().is_empty());
        ws.redo().unwrap();
        assert_eq!(ws.files()[0].file, expected);
    }

    #[test]
    fn a_total_scales_the_chosen_group_only() {
        let mut ws = workspace(vec![two_groups()]);
        let plan = ws.files()[0].id;
        let command = ws
            .scale_mu(plan, 1, ScaleMode::Total(60.0), Source::Agent)
            .unwrap()
            .clone();
        assert_eq!(command.changes.len(), 1);
        assert_eq!(
            command.description.title,
            "Scale MU to 60 of \"PLAN\" (group 2)"
        );
        assert_eq!(bytes(&ws, &meterset(1, 0)), b"60");
        assert_eq!(bytes(&ws, &meterset(0, 0)), b"250 ");
    }

    #[test]
    fn one_group_is_not_named_in_the_title() {
        let mut ws = workspace(vec![mu_plan(vec![group("1", &[("1", Some("250"))])])]);
        let plan = ws.files()[0].id;
        let command = ws
            .scale_mu(plan, 0, ScaleMode::Total(300.0), Source::User)
            .unwrap();
        assert_eq!(command.description.title, "Scale MU to 300 of \"PLAN\"");
    }

    #[test]
    fn every_refusal_makes_no_command() {
        let ion = file_of(vec![text(
            0x0008_0016,
            b"UI",
            b"1.2.840.10008.5.1.4.1.1.481.8\0",
        )]);
        let brachy = file_of(vec![
            text(0x0008_0016, b"UI", b"1.2.840.10008.5.1.4.1.1.481.5\0"),
            sq(0x300A_0230, vec![vec![]]),
        ]);
        let cases: Vec<(DicomFile, usize, ScaleMode, MuError)> = vec![
            (ion, 0, ScaleMode::Factor(2.0), MuError::NotPhotonOrElectron),
            (
                brachy,
                0,
                ScaleMode::Factor(2.0),
                MuError::NotPhotonOrElectron,
            ),
            (
                mu_plan(vec![]),
                0,
                ScaleMode::Factor(2.0),
                MuError::NoFractionGroup,
            ),
            (
                mu_plan(vec![group("1", &[("1", None)])]),
                0,
                ScaleMode::Factor(2.0),
                MuError::NoBeamMeterset,
            ),
            (
                mu_plan(vec![
                    group("1", &[("1", Some("10"))]),
                    group("2", &[("1", None)]),
                ]),
                1,
                ScaleMode::Factor(2.0),
                MuError::NoBeamMeterset,
            ),
            (
                two_groups(),
                2,
                ScaleMode::Factor(2.0),
                MuError::NoSuchGroup,
            ),
            (two_groups(), 0, ScaleMode::Factor(0.0), MuError::BadFactor),
            (two_groups(), 0, ScaleMode::Factor(-1.0), MuError::BadFactor),
            (
                two_groups(),
                0,
                ScaleMode::Factor(f64::NAN),
                MuError::BadFactor,
            ),
            (two_groups(), 0, ScaleMode::Total(0.0), MuError::BadTarget),
            (two_groups(), 0, ScaleMode::Total(-10.0), MuError::BadTarget),
            (
                mu_plan(vec![group("1", &[("1", Some("10")), ("2", Some("x"))])]),
                0,
                ScaleMode::Factor(2.0),
                MuError::MetersetNotANumber("B".to_owned()),
            ),
        ];
        for (file, group, mode, error) in cases {
            let mut ws = workspace(vec![file]);
            let before = ws.files()[0].file.clone();
            let plan = ws.files()[0].id;
            assert_eq!(
                ws.scale_mu(plan, group, mode, Source::User).unwrap_err(),
                error
            );
            assert!(ws.pending().is_empty(), "{error}");
            assert!(!ws.can_undo());
            assert_eq!(ws.files()[0].file, before);
        }
        let mut ws = workspace(vec![two_groups()]);
        assert_eq!(
            ws.scale_mu(FileId(99), 0, ScaleMode::Factor(2.0), Source::User)
                .unwrap_err(),
            MuError::NotOpen
        );
    }

    #[test]
    fn a_group_is_read_for_the_dialog() {
        let ws = workspace(vec![two_groups()]);
        let plan = ws.files()[0].id;
        assert_eq!(ws.mu_group(plan, 0).unwrap().total(), Some(350.0));
        assert_eq!(ws.mu_group(plan, 1).unwrap().name(), "group 2");
        assert_eq!(ws.mu_group(plan, 2), Err(MuError::NoSuchGroup));
        assert_eq!(ws.mu_group(FileId(99), 0), Err(MuError::NotOpen));
    }

    #[test]
    fn titles_name_the_factor_or_total() {
        assert_eq!(
            scale_mu_title("P", ScaleMode::Factor(0.95), None),
            "Scale MU ×0.95 of \"P\""
        );
        assert_eq!(
            scale_mu_title("P", ScaleMode::Total(1200.5), Some("group 3")),
            "Scale MU to 1200.5 of \"P\" (group 3)"
        );
    }
}
