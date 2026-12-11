// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The stale-dose flag (requirement 5.7): the loaded RTDOSEs that no
//! longer match their plan, because a pending semantic edit changed the
//! plan's geometry or MU.
//!
//! - **Which edits.** A pending command whose kind's
//!   [`plan_effect`](crate::CommandKind::plan_effect) is
//!   [`PlanEffect::Geometry`] or [`PlanEffect::Mu`]; its plan is each RT
//!   Plan it changed. A tag edit, and every other command, has
//!   [`PlanEffect::None`] and never flags.
//! - **Which doses.** Each loaded RTDOSE whose Referenced RT Plan Sequence
//!   (300C,0002) › Referenced SOP Instance UID (0008,1155) leads to that
//!   plan, as [`referenced_plans`] resolves it (the SE-14 reference map). A
//!   dose that points at the plan some other way, or is not loaded, is not
//!   flagged.
//! - **No state.** [`stale_doses`] is worked out from the pending commands
//!   each time it is asked, so undo, redo, discard and save change it with
//!   no state of its own. It reads; it never changes a dose, and it never
//!   blocks a save.

use std::collections::BTreeMap;

use crate::commands::PlanEffect;
use crate::references::ReferenceIndex;
use crate::rt::dose::{PlanLink, referenced_plans};
use crate::rt::plan::plan_name;
use crate::rt::{RtKind, kind};
use crate::workspace::{FileId, Workspace};

/// What pending edits did to one plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanEffects {
    /// A pending edit changed its geometry: beam angles or isocenter.
    pub geometry: bool,
    /// A pending edit changed its MU.
    pub mu: bool,
}

impl PlanEffects {
    /// Adds `effect`.
    fn add(&mut self, effect: PlanEffect) {
        match effect {
            PlanEffect::None => {}
            PlanEffect::Geometry => self.geometry = true,
            PlanEffect::Mu => self.mu = true,
        }
    }

    /// Whether any edit a dose depends on is pending.
    pub fn any(self) -> bool {
        self.geometry || self.mu
    }
}

/// One loaded RTDOSE flagged as no longer matching one plan it references.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleDoseInfo {
    /// The open RTDOSE.
    pub dose: FileId,
    /// The open plan it references, with pending edits.
    pub plan: FileId,
    /// The plan as the banner names it: its RT Plan Label, or its SOP
    /// Instance UID.
    pub plan_label: String,
    /// What the pending edits did to the plan.
    pub effects: PlanEffects,
}

/// The plans pending commands changed the geometry or MU of, each with
/// what they did, the effects of every command on one plan combined.
pub fn edited_plans(workspace: &Workspace) -> BTreeMap<FileId, PlanEffects> {
    let mut plans: BTreeMap<FileId, PlanEffects> = BTreeMap::new();
    for command in workspace.pending() {
        let effect = command.kind.plan_effect();
        if effect == PlanEffect::None {
            continue;
        }
        for file in command.files() {
            let is_plan = workspace
                .get(file)
                .is_some_and(|open| matches!(kind(&open.file), Some(RtKind::Plan)));
            if is_plan {
                plans.entry(file).or_default().add(effect);
            }
        }
    }
    plans
}

/// The open plans the loaded RTDOSE `dose` references, by its Referenced
/// RT Plan Sequence as [`referenced_plans`] resolves it, in order, each
/// once.
fn plans_of_dose(index: &ReferenceIndex, workspace: &Workspace, dose: FileId) -> Vec<FileId> {
    let mut plans: Vec<FileId> = Vec::new();
    for reference in referenced_plans(index, workspace, dose) {
        let PlanLink::Found { files, .. } = reference.link else {
            continue;
        };
        plans.extend(files);
    }
    plans.sort();
    plans.dedup();
    plans
}

/// The loaded RTDOSEs that reference the open plan `plan`, matched as the
/// stale-dose flag matches them (see the module documentation), in load
/// order. What a plan edit's dialog warns of; the flag itself is
/// [`stale_doses`].
pub fn doses_of_plan(workspace: &Workspace, plan: FileId) -> Vec<FileId> {
    let index = ReferenceIndex::build(workspace);
    workspace
        .files()
        .iter()
        .filter(|open| kind(&open.file) == Some(RtKind::Dose))
        .filter(|open| plans_of_dose(&index, workspace, open.id).contains(&plan))
        .map(|open| open.id)
        .collect()
}

/// The loaded RTDOSEs that no longer match a plan they reference: see the
/// module documentation. One entry per dose and plan, in load order of the
/// doses, then of the plans. None when no plan has a pending geometry or
/// MU edit.
pub fn stale_doses(workspace: &Workspace) -> Vec<StaleDoseInfo> {
    let plans = edited_plans(workspace);
    if plans.is_empty() {
        return Vec::new();
    }
    let index = ReferenceIndex::build(workspace);
    let mut stale = Vec::new();
    for open in workspace.files() {
        if kind(&open.file) != Some(RtKind::Dose) {
            continue;
        }
        for plan in plans_of_dose(&index, workspace, open.id) {
            if !plans.contains_key(&plan) {
                continue;
            }
            let Some(plan_file) = workspace.get(plan) else {
                continue;
            };
            stale.push(StaleDoseInfo {
                dose: open.id,
                plan,
                plan_label: plan_name(&plan_file.file),
                effects: plans[&plan],
            });
        }
    }
    stale
}

/// The dose view's banner line for `info`: *This dose no longer matches
/// plan "PLAN": its MU has pending edits. It is not recalculated.*, naming
/// its geometry, its MU, or its geometry and MU.
pub fn banner_text(info: &StaleDoseInfo) -> String {
    let what = match (info.effects.geometry, info.effects.mu) {
        (true, true) => "its geometry and MU have pending edits",
        (true, false) => "its geometry has pending edits",
        _ => "its MU has pending edits",
    };
    format!(
        "This dose no longer matches plan \"{}\": {what}. It is not recalculated.",
        info.plan_label
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::{CommandKind, Edit, Source};
    use crate::references::tests::{add, workspace};
    use crate::rt::mu::ScaleMode;
    use crate::rt::mu::tests::{group, mu_plan};
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::text;
    use sigiledit_dicom::{DicomFile, Element, ElementPath, PathStep};

    const RTDOSE: &str = "1.2.840.10008.5.1.4.1.1.481.2";
    const RTPLAN: &str = "1.2.840.10008.5.1.4.1.1.481.5";

    fn ui(tag: u32, uid: &str) -> Element {
        let mut bytes = uid.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(0);
        }
        text(tag, b"UI", &bytes)
    }

    /// A dose with SOP Instance UID `sop`, referencing `plans`.
    pub(crate) fn dose(sop: &str, plans: &[&str]) -> DicomFile {
        file_of(vec![
            ui(0x0008_0016, RTDOSE),
            ui(0x0008_0018, sop),
            crate::tags::path::tests::sq(
                0x300C_0002,
                plans
                    .iter()
                    .map(|plan| vec![ui(0x0008_1150, RTPLAN), ui(0x0008_1155, plan)])
                    .collect(),
            ),
        ])
    }

    /// A photon plan with SOP Instance UID `sop`, label PLAN, and one
    /// Fraction Group of beams 1 and 2.
    pub(crate) fn plan(sop: &str) -> DicomFile {
        let mut file = mu_plan(vec![group("1", &[("1", Some("250")), ("2", Some("100"))])]);
        file.body.elements.insert(1, ui(0x0008_0018, sop));
        file
    }

    /// Plan 3.1, plan 3.2, a dose of 3.1, a dose of 3.2 and a dose of
    /// both.
    fn patient() -> Workspace {
        workspace(vec![
            plan("3.1"),
            plan("3.2"),
            dose("4.1", &["3.1"]),
            dose("4.2", &["3.2"]),
            dose("4.3", &["3.2", "3.1"]),
        ])
    }

    fn ids(ws: &Workspace) -> Vec<FileId> {
        ws.files().iter().map(|open| open.id).collect()
    }

    fn scale(ws: &mut Workspace, plan: FileId) {
        ws.scale_mu(plan, 0, ScaleMode::Factor(2.0), Source::User)
            .unwrap();
    }

    fn flagged(ws: &Workspace) -> Vec<(FileId, FileId)> {
        stale_doses(ws)
            .into_iter()
            .map(|info| (info.dose, info.plan))
            .collect()
    }

    const MU: PlanEffects = PlanEffects {
        geometry: false,
        mu: true,
    };

    // @req-5.7 @unit
    #[test]
    fn an_mu_edit_flags_every_loaded_dose_of_its_plan_and_no_other() {
        let mut ws = patient();
        let [p1, _p2, d1, _d2, d3] = ids(&ws)[..] else {
            panic!("five files");
        };
        assert!(stale_doses(&ws).is_empty());
        scale(&mut ws, p1);
        assert_eq!(
            stale_doses(&ws),
            [
                StaleDoseInfo {
                    dose: d1,
                    plan: p1,
                    plan_label: "PLAN".to_owned(),
                    effects: MU,
                },
                StaleDoseInfo {
                    dose: d3,
                    plan: p1,
                    plan_label: "PLAN".to_owned(),
                    effects: MU,
                },
            ]
        );
    }

    #[test]
    fn a_tag_edit_does_not_flag() {
        let mut ws = patient();
        let p1 = ids(&ws)[0];
        ws.apply(
            CommandKind::SetValue,
            vec![Edit::set_value(p1, ElementPath::top(0x300A_0002), "NEW")],
            Source::User,
        )
        .unwrap();
        // Even a tag edit of a Beam Meterset: only a semantic edit flags.
        ws.apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                p1,
                ElementPath::nested(
                    vec![
                        PathStep {
                            sequence: 0x300A_0070,
                            item: 0,
                        },
                        PathStep {
                            sequence: 0x300C_0004,
                            item: 0,
                        },
                    ],
                    0x300A_0086,
                ),
                "1",
            )],
            Source::User,
        )
        .unwrap();
        assert!(edited_plans(&ws).is_empty());
        assert!(stale_doses(&ws).is_empty());
    }

    #[test]
    fn undo_and_discard_clear_the_flag_redo_restores_it_and_save_clears_it() {
        let mut ws = patient();
        let p1 = ids(&ws)[0];
        scale(&mut ws, p1);
        assert_eq!(stale_doses(&ws).len(), 2);
        ws.undo().unwrap();
        assert!(stale_doses(&ws).is_empty());
        ws.redo().unwrap();
        assert_eq!(stale_doses(&ws).len(), 2);
        ws.discard();
        assert!(stale_doses(&ws).is_empty());
        scale(&mut ws, p1);
        assert_eq!(stale_doses(&ws).len(), 2);
        // What Save calls once the files are written.
        ws.clear_history();
        assert!(stale_doses(&ws).is_empty());
    }

    #[test]
    fn the_effects_on_one_plan_combine() {
        let mut ws = patient();
        let [p1, p2, d1, d2, d3] = ids(&ws)[..] else {
            panic!("five files");
        };
        scale(&mut ws, p1);
        scale(&mut ws, p1);
        scale(&mut ws, p2);
        assert_eq!(edited_plans(&ws).len(), 2);
        assert_eq!(
            flagged(&ws),
            [(d1, p1), (d2, p2), (d3, p1), (d3, p2)],
            "a dose of both plans is flagged for each"
        );
        // Geometry kinds come with SE-59 and SE-60: the effects combine.
        let mut effects = PlanEffects::default();
        assert!(!effects.any());
        effects.add(PlanEffect::Mu);
        effects.add(PlanEffect::Geometry);
        effects.add(PlanEffect::None);
        assert_eq!(
            effects,
            PlanEffects {
                geometry: true,
                mu: true
            }
        );
    }

    #[test]
    fn a_dose_that_is_not_loaded_is_not_flagged() {
        let mut ws = workspace(vec![plan("3.1"), dose("4.2", &["3.2"])]);
        let p1 = ids(&ws)[0];
        scale(&mut ws, p1);
        assert!(stale_doses(&ws).is_empty());
        // The dose of the plan is loaded later: it is flagged at once.
        add(&mut ws, vec![dose("4.1", &["3.1"])]);
        assert_eq!(flagged(&ws), [(ids(&ws)[2], p1)]);
    }

    #[test]
    fn a_uid_edit_on_the_plan_moves_the_match() {
        let mut ws = patient();
        let [p1, _p2, d1, _d2, d3] = ids(&ws)[..] else {
            panic!("five files");
        };
        scale(&mut ws, p1);
        ws.apply(
            CommandKind::SetValue,
            vec![Edit::set_value(p1, ElementPath::top(0x0008_0018), "3.9")],
            Source::User,
        )
        .unwrap();
        assert!(stale_doses(&ws).is_empty(), "no dose references 3.9");
        ws.undo().unwrap();
        assert_eq!(flagged(&ws), [(d1, p1), (d3, p1)]);
    }

    #[test]
    fn the_dose_is_never_changed() {
        let mut ws = patient();
        let before: Vec<DicomFile> = ws.files().iter().map(|f| f.file.clone()).collect();
        let p1 = ids(&ws)[0];
        scale(&mut ws, p1);
        assert_eq!(stale_doses(&ws).len(), 2);
        for (index, open) in ws.files().iter().enumerate().skip(1) {
            assert_eq!(open.file, before[index], "file {index}");
        }
        assert!(ws.pending()[0].files().iter().all(|file| *file == p1));
    }

    #[test]
    fn the_banner_names_the_plan_and_what_changed() {
        let info = |geometry, mu| StaleDoseInfo {
            dose: FileId(1),
            plan: FileId(0),
            plan_label: "PHOTON".to_owned(),
            effects: PlanEffects { geometry, mu },
        };
        assert_eq!(
            banner_text(&info(false, true)),
            "This dose no longer matches plan \"PHOTON\": its MU has pending edits. \
             It is not recalculated."
        );
        assert_eq!(
            banner_text(&info(true, false)),
            "This dose no longer matches plan \"PHOTON\": its geometry has pending edits. \
             It is not recalculated."
        );
        assert_eq!(
            banner_text(&info(true, true)),
            "This dose no longer matches plan \"PHOTON\": its geometry and MU have pending \
             edits. It is not recalculated."
        );
    }

    // @req-5.7 @unit: a plan's doses are matched as the flag matches them,
    // with no edit pending.
    #[test]
    fn the_doses_of_a_plan_are_its_loaded_doses_and_no_others() {
        let ws = patient();
        let [p1, p2, d1, d2, d3] = ids(&ws)[..] else {
            panic!("five files");
        };
        assert_eq!(doses_of_plan(&ws, p1), [d1, d3]);
        assert_eq!(doses_of_plan(&ws, p2), [d2, d3]);
        // A dose is no plan's dose; a plan of no loaded dose has none.
        assert!(doses_of_plan(&ws, d1).is_empty());
        let ws = workspace(vec![plan("3.1"), dose("4.2", &["3.2"])]);
        assert!(doses_of_plan(&ws, ids(&ws)[0]).is_empty());
    }

    #[test]
    fn a_plan_without_a_label_is_named_by_its_uid() {
        let mut file = plan("3.1");
        file.body.elements.retain(|e| e.tag != 0x300A_0002);
        let mut ws = workspace(vec![file, dose("4.1", &["3.1"])]);
        let p1 = ids(&ws)[0];
        scale(&mut ws, p1);
        assert_eq!(stale_doses(&ws)[0].plan_label, "3.1");
    }
}
