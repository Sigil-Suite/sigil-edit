// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The arc dialog (requirement 5.9), opened by clicking the gantry angle of
//! an arc beam's control point in the plan view: what it shows and what the
//! user asks it to change.
//!
//! [`ArcEditState`] holds the plan, the beam, its gantry angles as the plan
//! view reads them, the choice (*Rotate the whole arc*, chosen when the
//! dialog opens; *Move only the start*; *Move only the stop*) and the
//! change typed, in degrees, signed. Everything shown is worked out from
//! them with the model's own rule, [`sigiledit_model::arc_changes`], so the
//! dialog refuses exactly what the command refuses. The session makes the
//! change with [`Workspace::edit_arc`] as one command; nothing here changes
//! a file.
//!
//! - The title names the beam: *Gantry · Beam “ARC1”*; under it, the arc:
//!   *181° to 179°, clockwise · 180 control points*.
//! - A change of 0, or what is not a number, marks the field and disables
//!   *Add to pending changes*, with the reason; an empty field only
//!   disables it.
//! - The preview: the start and stop angles now and, once the field can be
//!   used, after the change.
//! - A muted note: the Gantry Rotation Direction is not changed.

use sigiledit_model::rt::mu::parse_entry;
use sigiledit_model::{
    AngleError, ArcChoice, Beam, FileId, Held, Workspace, arc_changes, ends_after,
};

use crate::ui::AppWindow;

/// An angle as the dialog shows it: its shortest text and *°*.
pub fn degrees(value: f64) -> String {
    format!("{value}°")
}

/// The direction of an arc in words: *clockwise* for CW, *counter-clockwise*
/// for CC.
pub fn direction_text(rotation: Option<&str>) -> &'static str {
    match rotation {
        Some("CC") => "counter-clockwise",
        _ => "clockwise",
    }
}

/// The choices in the order the dialog lists them.
pub const CHOICES: [ArcChoice; 3] = [ArcChoice::WholeArc, ArcChoice::Start, ArcChoice::Stop];

/// A choice's label in the dialog.
pub fn choice_label(choice: ArcChoice) -> &'static str {
    match choice {
        ArcChoice::WholeArc => "Rotate the whole arc",
        ArcChoice::Start => "Move only the start",
        ArcChoice::Stop => "Move only the stop",
    }
}

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct ArcEditState {
    plan: Option<FileId>,
    beam: usize,
    label: String,
    rotation: Option<String>,
    gantry: Vec<Held<f64>>,
    choice: ArcChoice,
    value: String,
    error: String,
}

impl ArcEditState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on beam `beam` of the open plan `plan`: *Rotate the
    /// whole arc*, nothing typed. Refused, with why, for a plan whose
    /// angles are not edited (5.10), for no such beam, and for a beam that
    /// is not an arc.
    pub fn open(
        &mut self,
        plan: FileId,
        beam: usize,
        workspace: &Workspace,
    ) -> Result<(), AngleError> {
        let shown: Beam = workspace.angle_beam(plan, beam)?;
        if !shown.is_arc() {
            return Err(AngleError::NotAnArc);
        }
        *self = ArcEditState {
            plan: Some(plan),
            beam,
            label: shown.label(),
            rotation: shown.rotation.clone(),
            gantry: shown
                .control_points
                .iter()
                .map(|point| point.gantry.clone())
                .collect(),
            ..ArcEditState::default()
        };
        Ok(())
    }

    /// The plan and the beam the dialog changes.
    pub fn target(&self) -> Option<(FileId, usize)> {
        Some((self.plan?, self.beam))
    }

    /// The choice made.
    pub fn choice(&self) -> ArcChoice {
        self.choice
    }

    /// `choice` was chosen. What was typed stays.
    pub fn choose(&mut self, choice: ArcChoice) {
        self.choice = choice;
        self.error.clear();
    }

    /// The field now holds `text`.
    pub fn set_value(&mut self, text: &str) {
        self.value = text.to_owned();
        self.error.clear();
    }

    /// Why the last change was refused: shown until anything changes.
    pub fn refuse(&mut self, error: String) {
        self.error = error;
    }

    /// The change the field asks for, in degrees; `None` while it is
    /// empty, not a number for anything else.
    pub fn change(&self) -> Option<f64> {
        if self.value.trim().is_empty() {
            return None;
        }
        let text = self.value.trim();
        let text = text.strip_suffix('°').unwrap_or(text);
        Some(parse_entry(text).unwrap_or(f64::NAN))
    }

    /// The new gantry angles, `None` while the field is empty, or why they
    /// cannot be made: [`arc_changes`]'s answer.
    fn changes(&self) -> Option<Result<Vec<(usize, f64)>, AngleError>> {
        let held: Vec<&Held<f64>> = self.gantry.iter().collect();
        self.change()
            .map(|change| arc_changes(&held, change, self.choice))
    }

    /// Whether *Add to pending changes* makes the change: the field holds
    /// one the rule takes.
    pub fn can_confirm(&self) -> bool {
        matches!(self.changes(), Some(Ok(_)))
    }

    /// Whether the field is marked: it holds what cannot be used.
    pub fn value_bad(&self) -> bool {
        matches!(
            self.changes(),
            Some(Err(AngleError::BadChange
                | AngleError::ZeroChange
                | AngleError::ChangeTooLarge))
        )
    }

    /// What the dialog says under the field: why the change cannot be made,
    /// or why the last one was refused.
    pub fn message(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        match self.changes() {
            Some(Err(error)) => error.to_string(),
            _ => String::new(),
        }
    }

    /// The title: *Gantry · Beam “ARC1”*.
    pub fn title(&self) -> String {
        format!("Gantry · Beam “{}”", self.label)
    }

    /// The start and stop angles in force now.
    fn ends(&self) -> (Option<f64>, Option<f64>) {
        let held: Vec<&Held<f64>> = self.gantry.iter().collect();
        ends_after(&held, &[])
    }

    /// The line under the title: *181° to 179°, clockwise · 180 control
    /// points*.
    pub fn context(&self) -> String {
        let (start, stop) = self.ends();
        let angle = |value: Option<f64>| value.map_or_else(|| "—".to_owned(), degrees);
        let points = sigiledit_model::tree::labels::count_text(
            self.gantry.len(),
            "control point",
            "control points",
        );
        format!(
            "{} to {}, {} · {points}",
            angle(start),
            angle(stop),
            direction_text(self.rotation.as_deref())
        )
    }

    /// The preview's two lines, *Start 181° → 191°* and *Stop 179° → 189°*:
    /// each angle now, and after the change once the field can be used.
    pub fn preview(&self) -> (String, String) {
        let (start, stop) = self.ends();
        let after = match self.changes() {
            Some(Ok(changes)) => {
                let held: Vec<&Held<f64>> = self.gantry.iter().collect();
                Some(ends_after(&held, &changes))
            }
            _ => None,
        };
        let line = |name: &str, before: Option<f64>, after: Option<Option<f64>>| {
            let before = before.map_or_else(|| "—".to_owned(), degrees);
            match after.flatten() {
                Some(after) => format!("{name} {before} → {}", degrees(after)),
                None => format!("{name} {before}"),
            }
        };
        (
            line("Start", start, after.map(|(start, _)| start)),
            line("Stop", stop, after.map(|(_, stop)| stop)),
        )
    }

    /// Gives the dialog's state to `window`.
    pub fn sync(&self, window: &AppWindow) {
        window.set_arc_edit_title(self.title().into());
        window.set_arc_edit_context(self.context().into());
        let index = CHOICES
            .iter()
            .position(|choice| *choice == self.choice)
            .unwrap_or(0);
        window.set_arc_edit_choice(index as i32);
        window.set_arc_edit_value(self.value.as_str().into());
        window.set_arc_edit_value_bad(self.value_bad());
        window.set_arc_edit_message(self.message().into());
        let (start, stop) = self.preview();
        window.set_arc_edit_start(start.into());
        window.set_arc_edit_stop(stop.into());
        window.set_arc_edit_can_confirm(self.can_confirm());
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
    use test_corpus::{DEFAULT_SEED, ELECTRON_PLAN, ION_PLAN, PHOTON_PLAN, mu_session};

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

    /// The dialog on the photon plan's arc, `ARC1`.
    fn arc1(session: &Session) -> ArcEditState {
        let mut state = ArcEditState::new();
        state
            .open(id(session, PHOTON_PLAN), 0, &session.workspace())
            .expect("ARC1 is an arc");
        state
    }

    // @req-5.9 @unit
    #[test]
    fn the_dialog_opens_on_rotate_the_whole_arc_with_nothing_typed() {
        let (_dir, session) = opened("arc-edit-open");
        let state = arc1(&session);
        assert_eq!(state.choice(), ArcChoice::WholeArc);
        assert_eq!(state.title(), "Gantry · Beam “ARC1”");
        assert_eq!(
            state.context(),
            "181° to 179°, clockwise · 180 control points"
        );
        assert_eq!(
            state.preview(),
            ("Start 181°".to_owned(), "Stop 179°".to_owned())
        );
        assert!(!state.can_confirm());
        assert!(!state.value_bad());
        assert_eq!(state.message(), "");
        assert_eq!(
            CHOICES.map(choice_label),
            [
                "Rotate the whole arc",
                "Move only the start",
                "Move only the stop"
            ]
        );
    }

    // @req-5.9 @unit: the preview is the model's rule, for each choice.
    #[test]
    fn the_preview_follows_the_change_and_the_choice() {
        let (_dir, session) = opened("arc-edit-preview");
        let mut state = arc1(&session);
        state.set_value("+10");
        assert!(state.can_confirm());
        assert_eq!(state.change(), Some(10.0));
        assert_eq!(
            state.preview(),
            (
                "Start 181° → 191°".to_owned(),
                "Stop 179° → 189°".to_owned()
            )
        );
        state.choose(ArcChoice::Start);
        assert_eq!(
            state.preview(),
            (
                "Start 181° → 191°".to_owned(),
                "Stop 179° → 179°".to_owned()
            )
        );
        state.choose(ArcChoice::Stop);
        state.set_value("-200°");
        assert_eq!(
            state.preview(),
            (
                "Start 181° → 181°".to_owned(),
                "Stop 179° → 339°".to_owned()
            )
        );
    }

    // @req-5.9 @unit: a change of 0, or not a number, marks the field and
    // disables adding.
    #[test]
    fn a_change_of_0_or_not_a_number_disables_adding() {
        let (_dir, session) = opened("arc-edit-bad");
        let mut state = arc1(&session);
        for (text, message) in [
            ("0", "Enter a change other than 0°."),
            ("-0", "Enter a change other than 0°."),
            ("360", "Enter a change of less than 360° either way."),
            ("-370", "Enter a change of less than 360° either way."),
            ("ten", "Enter a change in degrees."),
            ("1e999", "Enter a change in degrees."),
        ] {
            state.set_value(text);
            assert!(!state.can_confirm(), "{text}");
            assert!(state.value_bad(), "{text}");
            assert_eq!(state.message(), message, "{text}");
            assert_eq!(
                state.preview(),
                ("Start 181°".to_owned(), "Stop 179°".to_owned())
            );
        }
        state.set_value("  ");
        assert!(!state.can_confirm());
        assert!(!state.value_bad(), "an empty field is not marked");
        state.set_value("-20");
        assert!(state.can_confirm());
    }

    #[test]
    fn a_static_beam_or_an_ion_plan_opens_no_dialog() {
        let (_dir, session) = opened("arc-edit-refused");
        let workspace = session.workspace();
        let mut state = ArcEditState::new();
        let photon = id(&session, PHOTON_PLAN);
        assert_eq!(state.open(photon, 1, &workspace), Err(AngleError::NotAnArc));
        assert_eq!(
            state.open(photon, 9, &workspace),
            Err(AngleError::NoSuchBeam)
        );
        assert_eq!(
            state.open(id(&session, ION_PLAN), 0, &workspace),
            Err(AngleError::NotPhotonOrElectron)
        );
        assert_eq!(state.target(), None);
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

    /// The index of the plan view's first row whose title is `title`.
    fn row(session: &Session, title: &str) -> i32 {
        session
            .window()
            .get_plan_rows()
            .iter()
            .find(|row| row.title == title)
            .unwrap_or_else(|| panic!("a plan row {title:?}"))
            .index
    }

    // @req-5.9: the gantry of an arc opens the dialog; *Cancel* adds
    // nothing; *Add to pending changes* adds one command.
    #[test]
    fn the_gantry_of_an_arc_opens_the_dialog_and_adding_makes_one_command() {
        let (_dir, session) = opened("arc-edit-dialog");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        window.invoke_plan_row_toggled(0);
        slint::platform::update_timers_and_animations();
        // The first control point's gantry button.
        find(window, "Gantry 181.0°").mock_single_click(PointerEventButton::Left);
        assert!(window.get_arc_edit_open());
        assert_eq!(window.get_arc_edit_title(), "Gantry · Beam “ARC1”");
        assert_eq!(window.get_arc_edit_choice(), 0);
        assert!(!window.get_arc_edit_can_confirm());
        assert!(exists(window, "Rotate the whole arc"));
        assert!(exists(
            window,
            "The Gantry Rotation Direction is not changed."
        ));
        // Cancel: nothing added.
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_arc_edit_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_plan_angle_clicked(row(&session, "CP 5"), 0);
        assert!(window.get_arc_edit_open());
        window.invoke_arc_edit_value_edited("0".into());
        assert!(window.get_arc_edit_value_bad());
        assert!(!window.get_arc_edit_can_confirm());
        // A disabled button adds nothing.
        window.invoke_arc_edit_confirmed();
        assert!(session.workspace().pending().is_empty());
        window.invoke_arc_edit_choice_chosen(2);
        window.invoke_arc_edit_value_edited("-9".into());
        assert_eq!(window.get_arc_edit_choice(), 2);
        assert_eq!(window.get_arc_edit_stop(), "Stop 179° → 170°");
        find(window, "Add to pending changes").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_arc_edit_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::EditArc);
        assert_eq!(
            pending[0].description.title,
            "Beam \"ARC1\" arc stop moved −9°"
        );
        assert_eq!(pending[0].changes.len(), 1);
        // The plan view shows the new angle at once.
        let last = window
            .get_plan_rows()
            .iter()
            .find(|row| row.title == "CP 179")
            .unwrap();
        assert_eq!(last.gantry, "170.0°");
    }

    // @req-5.5: a static beam's angle, and an arc's collimator, are edited
    // in place; a bad entry is marked and refused; Esc gives it up.
    #[test]
    fn angles_are_edited_in_place_on_a_static_beam() {
        let (_dir, session) = opened("arc-edit-in-place");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        // STATIC2 is the second beam; open it.
        window.invoke_plan_row_toggled(1);
        let first = row(&session, "CP 0");
        let rows: Vec<_> = window.get_plan_rows().iter().collect();
        let point = &rows[first as usize];
        assert_eq!(point.gantry_action, crate::ui::AngleAction::Edit);
        // The second control point inherits every angle: nothing to click.
        let second = &rows[first as usize + 1];
        assert_eq!(second.gantry_action, crate::ui::AngleAction::None);
        window.invoke_plan_angle_clicked(first + 1, 0);
        assert_eq!(
            window
                .get_plan_rows()
                .row_data(first as usize + 1)
                .unwrap()
                .editing,
            -1
        );

        window.invoke_plan_angle_clicked(first, 0);
        let editing = window.get_plan_rows().row_data(first as usize).unwrap();
        assert_eq!(editing.editing, 0);
        assert_eq!(editing.edit_text, "90");
        assert!(!window.get_arc_edit_open());
        // A bad entry: marked, with why, and nothing added.
        window.invoke_plan_angle_committed("left".into());
        let refused = window.get_plan_rows().row_data(first as usize).unwrap();
        assert!(refused.edit_bad);
        assert_eq!(refused.editing, 0);
        assert_eq!(
            window.get_plan_angle_message(),
            "Enter an angle in degrees."
        );
        assert!(session.workspace().pending().is_empty());
        // Esc gives it up.
        window.invoke_plan_angle_cancelled();
        assert_eq!(
            window
                .get_plan_rows()
                .row_data(first as usize)
                .unwrap()
                .editing,
            -1
        );
        assert_eq!(window.get_plan_angle_message(), "");

        window.invoke_plan_angle_clicked(first, 0);
        window.invoke_plan_angle_committed("-45°".into());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::SetAngle);
        assert_eq!(
            pending[0].description.title,
            "Beam \"STATIC2\" gantry 90° → 315°"
        );
        let shown = window.get_plan_rows().row_data(first as usize).unwrap();
        assert_eq!(shown.editing, -1);
        assert_eq!(shown.gantry, "315.0°");
        // The inheriting control point shows the new value too.
        let next = window.get_plan_rows().row_data(first as usize + 1).unwrap();
        assert_eq!(next.gantry, "315.0°");
        assert!(next.gantry_inherited);

        // The arc's collimator is edited in place, with no arc question.
        window.invoke_plan_row_toggled(0);
        let arc_first = row(&session, "CP 0");
        window.invoke_plan_angle_clicked(arc_first, 1);
        assert!(!window.get_arc_edit_open());
        window.invoke_plan_angle_committed("45".into());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 2);
        assert_eq!(
            pending[1].description.title,
            "Beam \"ARC1\" collimator 30° → 45°"
        );
    }

    // @req-5.10: an ion plan's view has no angle controls; an electron
    // plan's own angles have them.
    #[test]
    fn only_a_photon_or_electron_plan_offers_angle_edits() {
        let (_dir, session) = opened("arc-edit-scope");
        let window = session.window();
        select(&session, ION_PLAN);
        assert!(window.get_plan_summary());
        assert_eq!(window.get_plan_rows().row_count(), 0);
        window.invoke_plan_angle_clicked(0, 0);
        assert!(!window.get_arc_edit_open());
        select(&session, ELECTRON_PLAN);
        window.invoke_plan_row_toggled(0);
        let rows: Vec<_> = window.get_plan_rows().iter().collect();
        assert_eq!(rows[1].gantry_action, crate::ui::AngleAction::Edit);
        assert_eq!(rows[1].collimator_action, crate::ui::AngleAction::Edit);
        // No couch angle: nothing to click.
        assert_eq!(rows[1].couch_action, crate::ui::AngleAction::None);
    }

    // @req-1.12 @req-1.13: the dialog fits the 1024 × 700 window in both
    // themes, with one primary button, last.
    #[test]
    fn the_dialog_fits_the_minimum_window_in_both_themes() {
        let (_dir, session) = opened("arc-edit-fit");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        window.invoke_plan_row_toggled(0);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_arc_edit_open(false);
            slint::platform::update_timers_and_animations();
            let cell = find(window, "Gantry 181.0°");
            let (at, size) = (cell.absolute_position(), cell.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}");
            assert!(at.x + size.width <= 1024.0 && at.y + size.height <= 700.0);
            window.invoke_plan_angle_clicked(1, 0);
            window.invoke_arc_edit_value_edited("10".into());
            slint::platform::update_timers_and_animations();
            let mut right = Vec::new();
            for label in [
                "Rotate the whole arc",
                "Move only the start",
                "Move only the stop",
                "Change (°)",
                "Cancel",
                "Add to pending changes",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
                right.push(at.x);
            }
            // *Add to pending changes* is after *Cancel*.
            assert!(right[5] > right[4], "{theme:?}");
        }
    }
}
