// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Shift isocenter* dialog (requirements 5.5 and 5.8; *Dialogs and
//! states*, *Shift isocenter*), opened by *Shift isocenter…* in the plan
//! view's footer: what it shows and the offset the user asks for.
//!
//! [`ShiftIsocenterState`] holds the plan, what the shift reads of it
//! ([`sigiledit_model::IsocenterView`]), the loaded RTDOSEs that reference
//! it, and the text of the three fields, each `0` when the dialog opens.
//! Everything shown is worked out with the model's own rule,
//! [`sigiledit_model::rt::isocenter::shift`], so the dialog refuses what the
//! command refuses. The session shifts with
//! [`Workspace::shift_isocenter`] as one command; nothing here changes a
//! file.
//!
//! - The context line: *RTPLAN · PHOTON · applies to beams 1 and 2 · DICOM
//!   patient coordinates*.
//! - The fields, labelled *x (+ Left) mm*, *y (+ Posterior) mm* and *z (+
//!   Superior) mm* (5.8). A field that is empty or not a number is marked,
//!   with the reason, and *Add to pending changes* is disabled; so it is
//!   for an offset of (0, 0, 0), with nothing marked.
//! - The preview: one line per distinct isocenter, before and after, in mm
//!   to one decimal: *(0.0, −12.5, 4.0) → (2.0, −12.5, 3.0) mm*.
//! - The warning, one line per loaded RTDOSE that references the plan,
//!   matched as the stale-dose flag matches it
//!   ([`sigiledit_model::doses_of_plan`]): *RTDOSE "Plan dose" will no
//!   longer match the plan. It is not recalculated.* Nothing in a dose
//!   changes.

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::rt::isocenter::{beams_text, position_text, preview_text, shift};
use sigiledit_model::rt::mu::parse_entry;
use sigiledit_model::{FileId, IsocenterError, IsocenterView, Workspace, doses_of_plan};

use crate::save_dialog::dose_name;
use crate::ui::AppWindow;

/// The dialog's title.
pub const TITLE: &str = "Shift isocenter";

/// One isocenter, before and after the shift, in mm.
type Moved = ([f64; 3], [f64; 3]);

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct ShiftIsocenterState {
    plan: Option<FileId>,
    view: Option<IsocenterView>,
    doses: Vec<String>,
    fields: [String; 3],
    error: String,
}

impl ShiftIsocenterState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on the open plan `plan`, each field `0`. Refused,
    /// with why, for a plan the shift is not offered for.
    pub fn open(&mut self, plan: FileId, workspace: &Workspace) -> Result<(), IsocenterError> {
        let view = workspace.isocenter_view(plan)?;
        let doses = doses_of_plan(workspace, plan)
            .into_iter()
            .filter_map(|dose| workspace.get(dose))
            .map(dose_name)
            .collect();
        *self = ShiftIsocenterState {
            plan: Some(plan),
            view: Some(view),
            doses,
            fields: ["0".to_owned(), "0".to_owned(), "0".to_owned()],
            error: String::new(),
        };
        Ok(())
    }

    /// The plan the dialog shifts.
    pub fn plan(&self) -> Option<FileId> {
        self.plan
    }

    /// Field `axis` (0 x, 1 y, 2 z) now holds `text`.
    pub fn set_field(&mut self, axis: usize, text: &str) {
        if let Some(field) = self.fields.get_mut(axis) {
            *field = text.to_owned();
            self.error.clear();
        }
    }

    /// The text of field `axis`.
    pub fn field(&self, axis: usize) -> &str {
        self.fields.get(axis).map_or("", String::as_str)
    }

    /// Why the last shift was refused: shown until anything changes.
    pub fn refuse(&mut self, error: String) {
        self.error = error;
    }

    /// Whether field `axis` is marked: it is empty or not a number.
    pub fn field_bad(&self, axis: usize) -> bool {
        parse_entry(self.field(axis)).is_none()
    }

    /// The offset the fields ask for, in mm; `None` while one is empty or
    /// not a number.
    pub fn offset(&self) -> Option<[f64; 3]> {
        Some([
            parse_entry(&self.fields[0])?,
            parse_entry(&self.fields[1])?,
            parse_entry(&self.fields[2])?,
        ])
    }

    /// Each distinct isocenter of the plan, shifted by the offset; `None`
    /// while the fields cannot be used, or why the result cannot be.
    fn shifted(&self) -> Option<Result<Vec<Moved>, IsocenterError>> {
        let offset = self.offset()?;
        let view = self.view.as_ref()?;
        Some(
            view.isocenters
                .iter()
                .map(|before| shift(*before, offset).map(|after| (*before, after)))
                .collect(),
        )
    }

    /// Whether *Add to pending changes* shifts: every field is a number,
    /// the offset is not (0, 0, 0), and every result fits.
    pub fn can_confirm(&self) -> bool {
        let Some(offset) = self.offset() else {
            return false;
        };
        offset.iter().any(|value| *value != 0.0) && matches!(self.shifted(), Some(Ok(_)))
    }

    /// What the dialog says under the fields: why a field or the result
    /// cannot be used, or why the last shift was refused. Nothing for an
    /// offset of (0, 0, 0), which only disables *Add to pending changes*.
    pub fn message(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        if self.offset().is_none() {
            return IsocenterError::BadOffset.to_string();
        }
        match self.shifted() {
            Some(Err(error)) => error.to_string(),
            _ => String::new(),
        }
    }

    /// The title: *Shift isocenter*.
    pub fn title(&self) -> String {
        TITLE.to_owned()
    }

    /// The context line: *RTPLAN · PHOTON · applies to beams 1 and 2 ·
    /// DICOM patient coordinates*.
    pub fn context(&self) -> String {
        let Some(view) = &self.view else {
            return String::new();
        };
        format!(
            "RTPLAN · {} · applies to {} · DICOM patient coordinates",
            view.plan_label,
            beams_text(&view.beams)
        )
    }

    /// The preview, one line per distinct isocenter: before and, once the
    /// fields can be used, after.
    pub fn preview(&self) -> Vec<String> {
        let Some(view) = &self.view else {
            return Vec::new();
        };
        match self.shifted() {
            Some(Ok(pairs)) => pairs
                .into_iter()
                .map(|(before, after)| preview_text(before, after))
                .collect(),
            _ => view
                .isocenters
                .iter()
                .map(|before| format!("{} mm", position_text(*before)))
                .collect(),
        }
    }

    /// The warning, one line per loaded RTDOSE that references the plan.
    pub fn warnings(&self) -> Vec<String> {
        self.doses
            .iter()
            .map(|name| {
                format!("RTDOSE \"{name}\" will no longer match the plan. It is not recalculated.")
            })
            .collect()
    }

    /// Gives the dialog's state to `window`.
    pub fn sync(&self, window: &AppWindow) {
        let strings = |lines: Vec<String>| {
            let lines: Vec<SharedString> = lines.into_iter().map(SharedString::from).collect();
            ModelRc::new(VecModel::from(lines))
        };
        window.set_shift_isocenter_title(self.title().into());
        window.set_shift_isocenter_context(self.context().into());
        window.set_shift_isocenter_x(self.field(0).into());
        window.set_shift_isocenter_y(self.field(1).into());
        window.set_shift_isocenter_z(self.field(2).into());
        window.set_shift_isocenter_x_bad(self.field_bad(0));
        window.set_shift_isocenter_y_bad(self.field_bad(1));
        window.set_shift_isocenter_z_bad(self.field_bad(2));
        window.set_shift_isocenter_message(self.message().into());
        window.set_shift_isocenter_preview(strings(self.preview()));
        window.set_shift_isocenter_warnings(strings(self.warnings()));
        window.set_shift_isocenter_can_confirm(self.can_confirm());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use sigiledit_model::{CommandKind, Source, X_LABEL, Y_LABEL, Z_LABEL};
    use slint::Model as _;
    use slint::platform::PointerEventButton;
    use test_corpus::{
        BRACHY_PLAN, DEFAULT_SEED, ELECTRON_PLAN, ION_PLAN, PHOTON_PLAN, mu_session,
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

    fn state(session: &Session, name: &str) -> ShiftIsocenterState {
        let mut state = ShiftIsocenterState::new();
        state
            .open(id(session, name), &session.workspace())
            .expect("the isocenter shift is offered");
        state
    }

    // @req-5.8 @unit: the fields start at 0, and nothing can be added
    // until the offset is not (0, 0, 0).
    #[test]
    fn the_dialog_opens_with_every_field_at_0() {
        let (_dir, session) = opened("shift-isocenter-open");
        let mut state = state(&session, PHOTON_PLAN);
        assert_eq!(state.title(), "Shift isocenter");
        assert_eq!(
            state.context(),
            "RTPLAN · PHOTON · applies to beams 1, 2 and 3 · DICOM patient coordinates"
        );
        assert_eq!([state.field(0), state.field(1), state.field(2)], ["0"; 3]);
        assert_eq!(state.offset(), Some([0.0; 3]));
        assert!(!state.can_confirm());
        assert!((0..3).all(|axis| !state.field_bad(axis)));
        assert_eq!(state.message(), "");
        assert_eq!(state.preview(), ["(0.0, 0.0, 0.0) → (0.0, 0.0, 0.0) mm"]);
        // The 5.8 scenario, as the dialog previews it.
        state.set_field(0, "10");
        state.set_field(1, "-5");
        state.set_field(2, "20");
        assert!(state.can_confirm());
        assert_eq!(state.offset(), Some([10.0, -5.0, 20.0]));
        assert_eq!(state.preview(), ["(0.0, 0.0, 0.0) → (10.0, −5.0, 20.0) mm"]);
    }

    // @req-5.8 @unit: an empty or non-numeric field is marked, and nothing
    // can be added.
    #[test]
    fn an_empty_or_non_numeric_field_is_marked_and_disables_adding() {
        let (_dir, session) = opened("shift-isocenter-bad");
        let mut state = state(&session, PHOTON_PLAN);
        state.set_field(0, "2");
        for (axis, text) in [(0, ""), (1, "abc"), (2, "  "), (1, "1e999"), (2, "5 mm")] {
            let mut state = state.clone();
            state.set_field(axis, text);
            assert!(state.field_bad(axis), "{text:?}");
            assert!(
                (0..3)
                    .filter(|other| *other != axis)
                    .all(|other| !state.field_bad(other)),
                "{text:?}"
            );
            assert!(!state.can_confirm(), "{text:?}");
            assert_eq!(state.message(), "Enter a shift in mm for x, y and z.");
            // The preview shows the isocenter as it is.
            assert_eq!(state.preview(), ["(0.0, 0.0, 0.0) mm"]);
        }
        // A result that does not fit is refused with why.
        state.set_field(0, "12345678901234567");
        assert!(!state.can_confirm());
        assert!(!state.field_bad(0));
        assert!(
            state
                .message()
                .ends_with("does not fit in a Decimal String of 16 characters.")
        );
        state.set_field(0, "2.5");
        assert!(state.can_confirm());
        assert_eq!(state.message(), "");
    }

    // @req-5.7 @unit: the warning names each loaded dose of the plan; a
    // plan with none has none.
    #[test]
    fn the_warning_names_each_dose_of_the_plan() {
        let (_dir, session) = opened("shift-isocenter-warning");
        let photon = state(&session, PHOTON_PLAN);
        assert_eq!(
            photon.warnings(),
            ["RTDOSE \"Plan dose\" will no longer match the plan. It is not recalculated."]
        );
        let electron = state(&session, ELECTRON_PLAN);
        assert_eq!(electron.warnings().len(), 1);
        // A dose that is not loaded: no warning.
        let dir = SessionDir::with_files(
            "shift-isocenter-no-dose",
            mu_session(DEFAULT_SEED)
                .into_iter()
                .filter(|file| !file.name.contains("dose"))
                .collect(),
        );
        let session = open_session(std::rc::Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        assert!(state(&session, PHOTON_PLAN).warnings().is_empty());
    }

    // @req-5.10 @unit: an ion or brachytherapy plan is refused.
    #[test]
    fn an_ion_or_brachy_plan_is_refused() {
        let (_dir, session) = opened("shift-isocenter-refused");
        let workspace = session.workspace();
        let mut state = ShiftIsocenterState::new();
        for plan in [ION_PLAN, BRACHY_PLAN] {
            assert_eq!(
                state.open(id(&session, plan), &workspace),
                Err(IsocenterError::NotPhotonOrElectron),
                "{plan}"
            );
        }
        assert_eq!(state.plan(), None);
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

    // @req-5.5 @req-5.8: *Shift isocenter…* in the plan view's footer opens
    // the dialog; *Cancel* adds nothing; *Add to pending changes* adds one
    // command.
    #[test]
    fn the_footer_opens_the_dialog_and_adding_makes_one_command() {
        let (_dir, session) = opened("shift-isocenter-dialog");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        assert_eq!(window.get_plan_isocenter_message(), "");
        find(window, "Shift isocenter…").mock_single_click(PointerEventButton::Left);
        assert!(window.get_shift_isocenter_open());
        assert!(!window.get_scale_mu_open());
        assert_eq!(window.get_shift_isocenter_title(), "Shift isocenter");
        for label in [X_LABEL, Y_LABEL, Z_LABEL] {
            assert!(exists(window, label), "{label}");
        }
        assert!(exists(
            window,
            "RTDOSE \"Plan dose\" will no longer match the plan. It is not recalculated."
        ));
        assert!(!window.get_shift_isocenter_can_confirm());
        // Cancel: nothing added.
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_shift_isocenter_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_shift_isocenter_requested();
        window.invoke_shift_isocenter_edited(1, "minus five".into());
        assert!(window.get_shift_isocenter_y_bad());
        assert!(!window.get_shift_isocenter_can_confirm());
        // A disabled button adds nothing.
        window.invoke_shift_isocenter_confirmed();
        assert!(session.workspace().pending().is_empty());
        window.invoke_shift_isocenter_edited(0, "10".into());
        window.invoke_shift_isocenter_edited(1, "-5".into());
        window.invoke_shift_isocenter_edited(2, "20".into());
        assert!(!window.get_shift_isocenter_y_bad());
        assert!(window.get_shift_isocenter_can_confirm());
        assert_eq!(
            window
                .get_shift_isocenter_preview()
                .iter()
                .collect::<Vec<_>>(),
            ["(0.0, 0.0, 0.0) → (10.0, −5.0, 20.0) mm"]
        );
        find(window, "Add to pending changes").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_shift_isocenter_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::ShiftIsocenter);
        assert_eq!(pending[0].source, Source::User);
        assert_eq!(
            pending[0].description.title,
            "Shift isocenter by (10, −5, 20) mm of \"PHOTON\""
        );
        // The stale-dose flag reads it.
        assert_eq!(sigiledit_model::stale_doses(&session.workspace()).len(), 1);
    }

    // @req-5.10: the footer offers the shift only for a photon or electron
    // plan; asking anyway for another opens nothing.
    #[test]
    fn the_footer_follows_the_plan_scope() {
        let (_dir, session) = opened("shift-isocenter-footer");
        let window = session.window();
        for plan in [ION_PLAN, BRACHY_PLAN] {
            select(&session, plan);
            assert!(!window.get_plan_edits_shown(), "{plan}");
            assert!(!exists(window, "Shift isocenter…"), "{plan}");
            window.invoke_shift_isocenter_requested();
            assert!(!window.get_shift_isocenter_open(), "{plan}");
        }
        select(&session, ELECTRON_PLAN);
        assert!(window.get_plan_edits_shown());
        assert!(exists(window, "Shift isocenter…"));
        // A plan with no isocenter says so in place of the button.
        select(&session, "rtplan-01.dcm");
        assert!(window.get_plan_edits_shown());
        assert_eq!(
            window.get_plan_isocenter_message(),
            "No beam of this plan holds an Isocenter Position to shift."
        );
        assert!(!exists(window, "Shift isocenter…"));
        window.invoke_shift_isocenter_requested();
        assert!(!window.get_shift_isocenter_open());
    }

    // @req-1.12 @req-1.13: the footer and the dialog fit the 1024 × 700
    // window in both themes; *Add to pending changes* is the one primary
    // button, last.
    #[test]
    fn the_footer_and_dialog_fit_the_minimum_window_in_both_themes() {
        let (_dir, session) = opened("shift-isocenter-fit");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_shift_isocenter_open(false);
            slint::platform::update_timers_and_animations();
            let button = find(window, "Shift isocenter…");
            let (at, size) = (button.absolute_position(), button.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}");
            assert!(at.x + size.width <= 1024.0 && at.y + size.height <= 700.0);
            window.invoke_shift_isocenter_requested();
            window.invoke_shift_isocenter_edited(2, "-1".into());
            slint::platform::update_timers_and_animations();
            assert_eq!(window.get_shift_isocenter_warnings().row_count(), 1);
            let mut right = 0.0;
            for label in [
                "Shift isocenter",
                X_LABEL,
                Y_LABEL,
                Z_LABEL,
                "Cancel",
                "Add to pending changes",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
                if label == "Cancel" {
                    right = at.x;
                }
                if label == "Add to pending changes" {
                    assert!(at.x > right, "{theme:?}: the primary button is last");
                }
            }
        }
    }

    /// The MU session, with the photon plan's arc beam holding an
    /// Isocenter Position of its own, each different, at its first `count`
    /// control points: `count` distinct isocenters.
    fn with_isocenters(count: usize) -> Vec<test_corpus::CorpusFile> {
        use sigiledit_dicom::{ElementPath, LoadMode, PathStep, Value, parse_bytes};
        let mut files = mu_session(DEFAULT_SEED);
        let photon = files
            .iter_mut()
            .find(|file| file.name == PHOTON_PLAN)
            .expect("the photon plan");
        let mut plan = parse_bytes(&photon.bytes, LoadMode::Full).unwrap();
        let at = |point: usize| {
            let steps = vec![
                PathStep {
                    sequence: 0x300A_00B0,
                    item: 0,
                },
                PathStep {
                    sequence: 0x300A_0111,
                    item: point,
                },
            ];
            ElementPath::nested(steps, 0x300A_012C)
        };
        let points = |plan: &sigiledit_dicom::DicomFile| -> Vec<Vec<u32>> {
            let Value::Sequence(beams) = &plan.body.get(0x300A_00B0).unwrap().value else {
                panic!("a Beam Sequence");
            };
            let Value::Sequence(points) = &beams.items[0].data_set.get(0x300A_0111).unwrap().value
            else {
                panic!("a Control Point Sequence");
            };
            points
                .items
                .iter()
                .map(|item| item.data_set.elements.iter().map(|e| e.tag).collect())
                .collect()
        };
        let template = {
            let Value::Sequence(beams) = &plan.body.get(0x300A_00B0).unwrap().value else {
                panic!("a Beam Sequence");
            };
            let Value::Sequence(cps) = &beams.items[0].data_set.get(0x300A_0111).unwrap().value
            else {
                panic!("a Control Point Sequence");
            };
            cps.items[0].data_set.get(0x300A_012C).unwrap().clone()
        };
        for point in 1..count {
            let tags = &points(&plan)[point];
            let index = tags
                .iter()
                .position(|tag| *tag > 0x300A_012C)
                .unwrap_or(tags.len());
            plan.insert_element(&at(point), index, template.clone())
                .unwrap();
        }
        for point in 0..count {
            let value = format!("{point}\\0\\0");
            plan.set_value(&at(point), value.into_bytes()).unwrap();
        }
        let mut bytes = Vec::new();
        plan.write(&mut bytes, None).unwrap();
        photon.bytes = bytes;
        files
    }

    // @req-1.12 @req-1.13: with 25 distinct isocenters the preview scrolls,
    // and *Cancel* and *Add to pending changes* stay inside the 1024 × 700
    // window, in both themes.
    #[test]
    fn the_dialog_fits_the_minimum_window_with_25_isocenters() {
        let dir = SessionDir::with_files("shift-isocenter-25", with_isocenters(25));
        let session = open_session(std::rc::Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        assert_eq!(
            session
                .workspace()
                .isocenter_view(id(&session, PHOTON_PLAN))
                .unwrap()
                .isocenters
                .len(),
            25
        );
        select(&session, PHOTON_PLAN);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_shift_isocenter_open(false);
            window.invoke_shift_isocenter_requested();
            window.invoke_shift_isocenter_edited(0, "1".into());
            slint::platform::update_timers_and_animations();
            assert_eq!(window.get_shift_isocenter_preview().row_count(), 25);
            let preview = find(window, "Isocenter preview");
            assert!(
                preview.size().height <= 120.5,
                "{theme:?}: the preview is capped"
            );
            for label in ["Cancel", "Add to pending changes"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(at.x >= 0.0 && at.y >= 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(
                    at.y + size.height <= 700.0,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
        }
        // One isocenter keeps the preview at its natural height.
        let (_dir, session) = opened("shift-isocenter-one");
        let window = session.window();
        select(&session, PHOTON_PLAN);
        window.invoke_shift_isocenter_requested();
        slint::platform::update_timers_and_animations();
        let preview = find(window, "Isocenter preview");
        assert!(preview.size().height < 30.0, "{:?}", preview.size());
    }
}
