// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Scale MU* dialog (requirement 5.5), opened by *Scale MU…* in the
//! plan view's footer: what it shows and what the user asks it to scale.
//!
//! [`ScaleMuState`] holds the plan, its Fraction Groups
//! ([`sigiledit_model::mu_groups`]), the group chosen (the first when the
//! dialog opens), the mode (*By a factor* or *To a total MU*) and the text
//! typed. Everything shown is worked out from them with the model's own
//! rule, [`sigiledit_model::rt::mu::scale_plan`], so the dialog refuses
//! exactly what the command refuses. The session scales with
//! [`Workspace::scale_mu`] as one command; nothing here changes a file.
//!
//! - The title names the plan: *Scale MU · “PHOTON”*.
//! - The *Fraction group* list shows only for a plan of more than one,
//!   each entry with its current total.
//! - A factor or total of 0 or less, or what is not a number, marks the
//!   field and disables *Add to pending changes*, with the reason; an empty
//!   field only disables it.
//! - Under the field: the group's current total and, once the field can be
//!   used, its new total, and each beam's MU before and after.
//! - A muted line naming the beams of the group that hold no Beam
//!   Meterset, which are left out of the scaling
//!   ([`sigiledit_model::unscaled_text`]).

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::rt::mu::{parse_entry, round_mu, scale_plan};
use sigiledit_model::{
    FileId, FractionGroupMu, MuError, ScaleMode, Workspace, ds_text, mu_groups, plan_name,
    unscaled_text,
};

use crate::ui::{AppWindow, MuBeamRow};

/// An MU value as the dialog shows it: its shortest text, rounded to 4
/// decimal places.
pub fn mu_text(value: f64) -> String {
    format!("{}", round_mu(value))
}

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct ScaleMuState {
    plan: Option<FileId>,
    plan_name: String,
    groups: Vec<FractionGroupMu>,
    group: usize,
    by_total: bool,
    value: String,
    error: String,
}

impl ScaleMuState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on the open plan `plan`: the first group, *By a
    /// factor*, nothing typed. Refused, with why, for a plan MU scaling is
    /// not offered for.
    pub fn open(&mut self, plan: FileId, workspace: &Workspace) -> Result<(), MuError> {
        let open = workspace.get(plan).ok_or(MuError::NotOpen)?;
        let groups = mu_groups(&open.file)?;
        *self = ScaleMuState {
            plan: Some(plan),
            plan_name: plan_name(&open.file),
            groups,
            ..ScaleMuState::default()
        };
        Ok(())
    }

    /// The plan the dialog scales.
    pub fn plan(&self) -> Option<FileId> {
        self.plan
    }

    /// The group chosen, its item from 0.
    pub fn group(&self) -> usize {
        self.group
    }

    /// The group at `index` was chosen.
    pub fn choose_group(&mut self, index: usize) {
        if index < self.groups.len() {
            self.group = index;
            self.error.clear();
        }
    }

    /// *To a total MU* was chosen, or, when `by_total` is false, *By a
    /// factor*. What was typed stays.
    pub fn set_by_total(&mut self, by_total: bool) {
        self.by_total = by_total;
        self.error.clear();
    }

    /// The field now holds `text`.
    pub fn set_value(&mut self, text: &str) {
        self.value = text.to_owned();
        self.error.clear();
    }

    /// Why the last scaling was refused: shown until anything changes.
    pub fn refuse(&mut self, error: String) {
        self.error = error;
    }

    /// The scaling the field asks for; `None` while it is empty.
    pub fn mode(&self) -> Option<ScaleMode> {
        if self.value.trim().is_empty() {
            return None;
        }
        let value = parse_entry(&self.value).unwrap_or(f64::NAN);
        Some(if self.by_total {
            ScaleMode::Total(value)
        } else {
            ScaleMode::Factor(value)
        })
    }

    /// The group chosen.
    fn chosen(&self) -> Option<&FractionGroupMu> {
        self.groups.get(self.group)
    }

    /// The group's Beam Metersets, or why it cannot be scaled.
    fn values(&self) -> Result<Vec<f64>, MuError> {
        let group = self.chosen().ok_or(MuError::NoSuchGroup)?;
        if group.beams.is_empty() {
            return Err(MuError::NoBeamMeterset);
        }
        group
            .beams
            .iter()
            .map(|beam| {
                beam.value
                    .ok_or_else(|| MuError::MetersetNotANumber(beam.label()))
            })
            .collect()
    }

    /// The scaled Beam Metersets, `None` while the field is empty, or why
    /// they cannot be: [`scale_plan`]'s answer.
    fn scaled(&self) -> Option<Result<Vec<f64>, MuError>> {
        match self.values() {
            Err(error) => Some(Err(error)),
            Ok(values) => self.mode().map(|mode| scale_plan(&values, mode)),
        }
    }

    /// Whether *Add to pending changes* scales: the field holds a scaling
    /// the rule takes.
    pub fn can_confirm(&self) -> bool {
        matches!(self.scaled(), Some(Ok(_)))
    }

    /// Whether the field is marked: it holds what cannot be used.
    pub fn value_bad(&self) -> bool {
        self.values().is_ok() && matches!(self.scaled(), Some(Err(_)))
    }

    /// What the dialog says under the field: why the field or the group
    /// cannot be used, or why the last scaling was refused.
    pub fn message(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        match self.scaled() {
            Some(Err(error)) => error.to_string(),
            _ => String::new(),
        }
    }

    /// The title: *Scale MU · “PHOTON”*.
    pub fn title(&self) -> String {
        format!("Scale MU · “{}”", self.plan_name)
    }

    /// The *Fraction group* entries: *Fraction group 1 · 200 MU*, or *·
    /// MU not a number* for a group whose total cannot be worked out.
    pub fn group_entries(&self) -> Vec<String> {
        self.groups
            .iter()
            .map(|group| match group.total() {
                Some(total) if !group.beams.is_empty() => {
                    format!("Fraction {} · {} MU", group.name(), mu_text(total))
                }
                Some(_) => format!("Fraction {} · no Beam Meterset", group.name()),
                None => format!("Fraction {} · MU not a number", group.name()),
            })
            .collect()
    }

    /// *Current total: 200 MU*; empty when the group has none.
    pub fn current_total(&self) -> String {
        self.values()
            .map(|values| format!("Current total: {} MU", mu_text(values.iter().sum())))
            .unwrap_or_default()
    }

    /// *New total: 220 MU*; empty while the field cannot be used.
    pub fn result_total(&self) -> String {
        match self.scaled() {
            Some(Ok(scaled)) => format!("New total: {} MU", mu_text(scaled.iter().sum())),
            _ => String::new(),
        }
    }

    /// One row per beam of the group: its MU, and once the field can be
    /// used, its MU after, as it will be written.
    pub fn beam_rows(&self) -> Vec<MuBeamRow> {
        let Some(group) = self.chosen() else {
            return Vec::new();
        };
        let scaled = match self.scaled() {
            Some(Ok(scaled)) => Some(scaled),
            _ => None,
        };
        group
            .beams
            .iter()
            .enumerate()
            .map(|(index, beam)| MuBeamRow {
                beam: beam.label().into(),
                before: beam
                    .value
                    .map_or_else(|| "not a number".to_owned(), mu_text)
                    .into(),
                after: scaled
                    .as_ref()
                    .and_then(|scaled| ds_text(scaled[index]).ok())
                    .unwrap_or_default()
                    .into(),
            })
            .collect()
    }

    /// The line naming the beams of the group that hold no Beam Meterset
    /// and are not scaled; empty when there are none.
    pub fn unscaled(&self) -> String {
        self.chosen()
            .and_then(|group| unscaled_text(&group.unscaled))
            .unwrap_or_default()
    }

    /// Gives the dialog's state to `window`.
    pub fn sync(&self, window: &AppWindow) {
        window.set_scale_mu_title(self.title().into());
        let entries: Vec<SharedString> = self
            .group_entries()
            .into_iter()
            .map(SharedString::from)
            .collect();
        window.set_scale_mu_groups(ModelRc::new(VecModel::from(entries)));
        window.set_scale_mu_group_index(self.group as i32);
        window.set_scale_mu_by_total(self.by_total);
        window.set_scale_mu_value(self.value.as_str().into());
        window.set_scale_mu_value_bad(self.value_bad());
        window.set_scale_mu_message(self.message().into());
        window.set_scale_mu_current_total(self.current_total().into());
        window.set_scale_mu_result_total(self.result_total().into());
        window.set_scale_mu_beams(ModelRc::new(VecModel::from(self.beam_rows())));
        window.set_scale_mu_unscaled(self.unscaled().into());
        window.set_scale_mu_can_confirm(self.can_confirm());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use sigiledit_model::CommandKind;
    use slint::Model as _;
    use slint::platform::PointerEventButton;
    use test_corpus::{
        DEFAULT_SEED, ELECTRON_PLAN, ION_PLAN, PHOTON_PLAN, TWO_GROUP_PLAN, mu_session,
    };

    fn opened(test: &str) -> (SessionDir, Session) {
        let dir = SessionDir::with_files(test, mu_session(DEFAULT_SEED));
        let session = open_session(std::rc::Rc::default());
        crate::test_support::unfold_inspector(&session);
        session.open_paths(vec![dir.path("patient")]);
        (dir, session)
    }

    /// The open file whose name in the session is `name`.
    fn id(session: &Session, name: &str) -> FileId {
        let file = name.rsplit('/').next().unwrap();
        session
            .workspace()
            .files()
            .iter()
            .find(|open| open.location.file_name() == file)
            .unwrap_or_else(|| panic!("{name} is open"))
            .id
    }

    fn state(session: &Session, name: &str) -> ScaleMuState {
        let mut state = ScaleMuState::new();
        state
            .open(id(session, name), &session.workspace())
            .expect("MU scaling is offered");
        state
    }

    #[test]
    fn mu_shows_rounded_to_4_places() {
        assert_eq!(mu_text(250.0), "250");
        assert_eq!(mu_text(100.0 / 3.0), "33.3333");
        assert_eq!(mu_text(0.1 + 0.2), "0.3");
    }

    // @req-5.5 @unit: the photon plan's beam with no Beam Meterset is named
    // in one muted line, and is not scaled; a group without one has none.
    #[test]
    fn a_beam_without_a_meterset_is_named_as_not_scaled() {
        let (_dir, session) = opened("scale-mu-unscaled");
        let window = session.window();
        let photon = state(&session, PHOTON_PLAN);
        assert_eq!(
            photon.unscaled(),
            "1 beam has no Beam Meterset and is not scaled: NOMU."
        );
        let beams: Vec<String> = photon
            .beam_rows()
            .iter()
            .map(|row| row.beam.to_string())
            .collect();
        assert_eq!(beams, ["ARC1", "STATIC2"]);
        assert_eq!(state(&session, ELECTRON_PLAN).unscaled(), "");
        photon.sync(window);
        window.set_scale_mu_open(true);
        assert_eq!(
            find(window, "Beams not scaled")
                .accessible_value()
                .as_deref(),
            Some("1 beam has no Beam Meterset and is not scaled: NOMU.")
        );
    }

    #[test]
    fn a_factor_previews_each_beam_and_the_totals() {
        let (_dir, session) = opened("scale-mu-factor");
        let mut state = state(&session, PHOTON_PLAN);
        assert_eq!(state.title(), "Scale MU · “PHOTON”");
        // One group: no list to choose from, but its entry is there.
        assert_eq!(state.group_entries(), ["Fraction group 1 · 350 MU"]);
        assert_eq!(state.current_total(), "Current total: 350 MU");
        // Nothing typed: nothing to add, nothing marked.
        assert!(!state.can_confirm());
        assert!(!state.value_bad());
        assert_eq!(state.message(), "");
        assert_eq!(state.result_total(), "");
        state.set_value("1.1");
        assert!(state.can_confirm());
        assert_eq!(state.mode(), Some(ScaleMode::Factor(1.1)));
        assert_eq!(state.result_total(), "New total: 385 MU");
        let rows: Vec<(String, String, String)> = state
            .beam_rows()
            .iter()
            .map(|row| {
                (
                    row.beam.to_string(),
                    row.before.to_string(),
                    row.after.to_string(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("ARC1".to_owned(), "250".to_owned(), "275".to_owned()),
                ("STATIC2".to_owned(), "100".to_owned(), "110".to_owned()),
            ]
        );
    }

    // @req-5.5: a factor or total of 0 or less, or not a number, is refused
    // with a message, and nothing can be added.
    #[test]
    fn a_bad_factor_or_total_marks_the_field_and_disables_adding() {
        let (_dir, session) = opened("scale-mu-bad");
        let mut state = state(&session, PHOTON_PLAN);
        for (by_total, text, message) in [
            (false, "0", "Enter a factor greater than 0."),
            (false, "-1.5", "Enter a factor greater than 0."),
            (false, "abc", "Enter a factor greater than 0."),
            (true, "0", "Enter a total MU greater than 0."),
            (true, "-20", "Enter a total MU greater than 0."),
            (true, "many", "Enter a total MU greater than 0."),
        ] {
            state.set_by_total(by_total);
            state.set_value(text);
            assert!(!state.can_confirm(), "{text}");
            assert!(state.value_bad(), "{text}");
            assert_eq!(state.message(), message, "{text}");
            assert_eq!(state.result_total(), "");
        }
        state.set_value("700");
        assert!(state.can_confirm());
        assert_eq!(state.result_total(), "New total: 700 MU");
    }

    #[test]
    fn a_plan_of_two_groups_scales_the_group_chosen() {
        let (_dir, session) = opened("scale-mu-groups");
        let mut state = state(&session, TWO_GROUP_PLAN);
        assert_eq!(
            state.group_entries(),
            ["Fraction group 1 · 200 MU", "Fraction group 2 · 30 MU"]
        );
        assert_eq!(state.group(), 0, "the first is chosen");
        state.choose_group(1);
        state.set_by_total(true);
        state.set_value("60");
        assert_eq!(state.current_total(), "Current total: 30 MU");
        assert_eq!(state.result_total(), "New total: 60 MU");
        // Out of range: nothing changes.
        state.choose_group(5);
        assert_eq!(state.group(), 1);
    }

    #[test]
    fn an_ion_or_brachy_plan_and_a_plan_without_groups_are_refused() {
        let (_dir, session) = opened("scale-mu-refused");
        let workspace = session.workspace();
        let mut state = ScaleMuState::new();
        assert_eq!(
            state.open(id(&session, ION_PLAN), &workspace),
            Err(MuError::NotPhotonOrElectron)
        );
        let rtplan = workspace
            .files()
            .iter()
            .find(|open| open.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        assert_eq!(
            state.open(rtplan, &workspace),
            Err(MuError::NoFractionGroup)
        );
        assert!(state.open(id(&session, ELECTRON_PLAN), &workspace).is_ok());
    }

    /// Clicks the patient tree's row of the file `name` of the session.
    fn select(session: &Session, name: &str) {
        let file = name.rsplit('/').next().unwrap();
        let index = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with(file))
            .unwrap_or_else(|| panic!("a tree row {file:?}"))
            .index;
        session.window().invoke_tree_row_clicked(index);
    }

    // @req-5.5 @req-5.10: *Scale MU…* in the plan view's footer opens the
    // dialog; *Cancel* adds nothing; *Add to pending changes* adds one
    // command.
    #[test]
    fn the_footer_opens_the_dialog_and_adding_makes_one_command() {
        let (_dir, session) = opened("scale-mu-dialog");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        assert!(window.get_plan_edits_shown());
        assert_eq!(window.get_plan_mu_message(), "");
        find(window, "Scale MU…").mock_single_click(PointerEventButton::Left);
        assert!(window.get_scale_mu_open());
        assert_eq!(window.get_scale_mu_title(), "Scale MU · “PHOTON”");
        assert!(!window.get_scale_mu_can_confirm());
        assert!(exists(
            window,
            "Only Beam Meterset changes: Beam Dose, Cumulative Meterset Weights and \
             prescriptions are not changed."
        ));
        // Cancel: nothing added.
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_scale_mu_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_scale_mu_requested();
        window.invoke_scale_mu_value_edited("0".into());
        assert!(window.get_scale_mu_value_bad());
        assert!(!window.get_scale_mu_can_confirm());
        assert_eq!(
            window.get_scale_mu_message(),
            "Enter a factor greater than 0."
        );
        // A disabled button adds nothing.
        window.invoke_scale_mu_confirmed();
        assert!(session.workspace().pending().is_empty());
        window.invoke_scale_mu_mode_chosen(true);
        window.invoke_scale_mu_value_edited("700".into());
        assert!(window.get_scale_mu_can_confirm());
        assert_eq!(window.get_scale_mu_result_total(), "New total: 700 MU");
        find(window, "Add to pending changes").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_scale_mu_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::ScaleMu);
        assert_eq!(
            pending[0].description.title,
            "Scale MU to 700 of \"PHOTON\""
        );
        assert_eq!(pending[0].changes.len(), 2);
        // The plan view shows the new MU at once.
        let rows: Vec<String> = window
            .get_plan_rows()
            .iter()
            .map(|row| row.detail.to_string())
            .collect();
        assert!(rows.iter().any(|detail| detail.contains("500")), "{rows:?}");
    }

    // @req-5.10: the footer shows only for a photon or electron plan; a plan
    // without a Fraction Group shows why in place of the button.
    #[test]
    fn the_footer_follows_the_plan_scope() {
        let (_dir, session) = opened("scale-mu-footer");
        let window = session.window();
        select(&session, ION_PLAN);
        assert!(!window.get_plan_edits_shown());
        assert!(!exists(window, "Scale MU…"));
        select(&session, ELECTRON_PLAN);
        assert!(window.get_plan_edits_shown());
        assert!(exists(window, "Scale MU…"));
        select(&session, "rtplan-01.dcm");
        assert!(window.get_plan_edits_shown());
        assert_eq!(
            window.get_plan_mu_message(),
            "This plan has no Fraction Group, so it has no MU to scale."
        );
        assert!(!exists(window, "Scale MU…"));
        // Asking anyway opens nothing.
        window.invoke_scale_mu_requested();
        assert!(!window.get_scale_mu_open());
    }

    // @req-1.12 @req-1.13: the footer and the dialog fit the 1024 × 700
    // window in both themes.
    #[test]
    fn the_footer_and_dialog_fit_the_minimum_window_in_both_themes() {
        let (_dir, session) = opened("scale-mu-fit");
        let window = session.window();
        select(&session, TWO_GROUP_PLAN);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_scale_mu_open(false);
            slint::platform::update_timers_and_animations();
            let button = find(window, "Scale MU…");
            let (at, size) = (button.absolute_position(), button.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}");
            assert!(at.x + size.width <= 1024.0 && at.y + size.height <= 700.0);
            window.invoke_scale_mu_requested();
            window.invoke_scale_mu_value_edited("1.05".into());
            slint::platform::update_timers_and_animations();
            assert_eq!(window.get_scale_mu_groups().row_count(), 2);
            for label in [
                "Fraction group",
                "By a factor",
                "To a total MU",
                "Factor",
                "Cancel",
                "Add to pending changes",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
        }
    }
}
