// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Change color* dialog (requirement 5.5), opened by *Change color…*
//! in the structure set view's footer: what it shows and the colour the
//! user asks for.
//!
//! [`RecolorStructureState`] holds the structure set, what a recolour reads
//! of the structure ([`sigiledit_model::StructureEditView`]) and the text of
//! the three fields, *Red*, *Green* and *Blue*, which start at the
//! structure's colour, or at 0 when it has none. Everything shown is worked
//! out with the model's own check, [`sigiledit_model::check_color`], so the
//! dialog refuses what the command refuses. The session recolours with
//! [`Workspace::recolor_structure`] as one command; nothing here changes a
//! file.
//!
//! - A field that is not a whole number from 0 to 255 is marked, the reason
//!   shown in `err`, and *Add to pending changes* is disabled; so it is,
//!   with nothing marked, for the structure's own colour.
//! - The swatch shows the colour typed, or only its border while a field
//!   cannot be used.
//! - A structure whose ROI Contour item holds no ROI Display Color is
//!   recoloured by adding the element there, holding the colour: the
//!   context line says *adds* rather than *sets*, and the command's title
//!   says it is added. A structure with no ROI Contour item does not open
//!   the dialog.

use slint::Color;

use sigiledit_model::{
    FileId, StructureEditError, StructureEditView, Workspace, check_color, structure_label,
};

use crate::ui::AppWindow;

/// The dialog's title.
pub const TITLE: &str = "Change color";

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct RecolorStructureState {
    file: Option<FileId>,
    view: Option<StructureEditView>,
    fields: [String; 3],
    error: String,
}

impl RecolorStructureState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on the structure `roi_number` of the open RT
    /// Structure Set `file`, the fields holding its colour. Refused, with
    /// why, when there is no such structure or it has no ROI Contour item.
    pub fn open(
        &mut self,
        file: FileId,
        roi_number: &str,
        workspace: &Workspace,
    ) -> Result<(), StructureEditError> {
        let view = workspace.structure_edit_view(file, roi_number)?;
        if view.targets.color.is_none() {
            return Err(StructureEditError::NoContourItem);
        }
        let [r, g, b] = view.targets.structure.color.unwrap_or_default();
        *self = RecolorStructureState {
            file: Some(file),
            view: Some(view),
            fields: [r.to_string(), g.to_string(), b.to_string()],
            error: String::new(),
        };
        Ok(())
    }

    /// The structure set.
    pub fn file(&self) -> Option<FileId> {
        self.file
    }

    /// The ROI Number of the structure recoloured.
    pub fn roi_number(&self) -> Option<&str> {
        Some(self.view.as_ref()?.targets.structure.roi_number.as_str())
    }

    /// Field `channel` (0 red, 1 green, 2 blue) now holds `text`.
    pub fn set_field(&mut self, channel: usize, text: &str) {
        if let Some(field) = self.fields.get_mut(channel) {
            *field = text.to_owned();
            self.error.clear();
        }
    }

    /// The text of field `channel`.
    pub fn field(&self, channel: usize) -> &str {
        self.fields.get(channel).map_or("", String::as_str)
    }

    /// Why the last change was refused: shown until anything changes.
    pub fn refuse(&mut self, error: String) {
        self.error = error;
    }

    /// Whether field `channel` is marked: it is not a whole number from 0
    /// to 255.
    pub fn field_bad(&self, channel: usize) -> bool {
        check_color([self.field(channel), "0", "0"]).is_err()
    }

    /// The colour the fields ask for; `None` while one cannot be used.
    pub fn color(&self) -> Option<[u8; 3]> {
        check_color([self.field(0), self.field(1), self.field(2)]).ok()
    }

    /// The colour typed, or why it cannot be used or is not a change.
    fn checked(&self) -> Result<[u8; 3], StructureEditError> {
        let view = self.view.as_ref().ok_or(StructureEditError::NotOpen)?;
        let color = check_color([self.field(0), self.field(1), self.field(2)])?;
        if view.targets.structure.color == Some(color) {
            return Err(StructureEditError::SameColor);
        }
        Ok(color)
    }

    /// Whether *Add to pending changes* recolours.
    pub fn can_confirm(&self) -> bool {
        self.checked().is_ok()
    }

    /// What the dialog says in `err`: why a field cannot be used, why the
    /// structure cannot be recoloured, or why the last change was refused.
    /// Nothing for the structure's own colour, which only disables *Add to
    /// pending changes*.
    pub fn message(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        match self.checked() {
            Err(StructureEditError::SameColor) | Ok(_) => String::new(),
            Err(error) => error.to_string(),
        }
    }

    /// The title: *Change color*.
    pub fn title(&self) -> String {
        TITLE.to_owned()
    }

    /// The context line: *“PTV” · ROI Number 1 · now (255, 0, 0) · sets ROI
    /// Display Color (3006,002A)*, or *now no colour*; *adds ROI Display
    /// Color* when its ROI Contour item has none.
    pub fn context(&self) -> String {
        let Some(view) = &self.view else {
            return String::new();
        };
        let structure = &view.targets.structure;
        let now = match structure.color {
            Some([r, g, b]) => format!("({r}, {g}, {b})"),
            None => "no colour".to_owned(),
        };
        let does = if view.targets.color_held {
            "sets"
        } else {
            "adds"
        };
        format!(
            "“{}” · ROI Number {} · now {now} · {does} ROI Display Color (3006,002A)",
            structure_label(structure),
            structure.roi_number
        )
    }

    /// Gives the dialog's state to `window`.
    pub fn sync(&self, window: &AppWindow) {
        window.set_recolor_structure_title(self.title().into());
        window.set_recolor_structure_context(self.context().into());
        window.set_recolor_structure_red(self.field(0).into());
        window.set_recolor_structure_green(self.field(1).into());
        window.set_recolor_structure_blue(self.field(2).into());
        window.set_recolor_structure_red_bad(self.field_bad(0));
        window.set_recolor_structure_green_bad(self.field_bad(1));
        window.set_recolor_structure_blue_bad(self.field_bad(2));
        let color = self.color();
        window.set_recolor_structure_has_swatch(color.is_some());
        let [r, g, b] = color.unwrap_or_default();
        window.set_recolor_structure_swatch(Color::from_rgb_u8(r, g, b));
        window.set_recolor_structure_message(self.message().into());
        window.set_recolor_structure_can_confirm(self.can_confirm());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use sigiledit_model::{CommandKind, Edit, ElementPath, PathStep, Source};
    use slint::Model as _;
    use slint::platform::PointerEventButton;

    /// The structure session, opened, with its RT Structure Set shown: one
    /// structure, PTV, red, its observation labelled PTV.
    fn shown(test: &str) -> (SessionDir, Session, FileId) {
        let dir = SessionDir::with_files(
            test,
            test_corpus::structure_session(test_corpus::DEFAULT_SEED),
        );
        let session = open_session(std::rc::Rc::default());
        crate::test_support::unfold_inspector(&session);
        session.open_paths(vec![dir.path("patient")]);
        let index = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with("rtstruct-01.dcm"))
            .expect("a tree row for the structure set")
            .index;
        session.window().invoke_tree_row_clicked(index);
        let file = session.shown_file().expect("the structure set is shown");
        (dir, session, file)
    }

    fn state(session: &Session, file: FileId) -> RecolorStructureState {
        let mut state = RecolorStructureState::new();
        state.open(file, "1", &session.workspace()).unwrap();
        state
    }

    // @req-5.5 @unit: the fields start at the structure's colour, which
    // only disables adding; each field takes a whole number from 0 to 255.
    #[test]
    fn the_fields_start_at_the_colour_and_each_is_checked() {
        let (_dir, session, file) = shown("recolor-structure-fields");
        let mut state = state(&session, file);
        assert_eq!(state.title(), "Change color");
        assert_eq!(
            state.context(),
            "“PTV” · ROI Number 1 · now (255, 0, 0) · sets ROI Display Color (3006,002A)"
        );
        assert_eq!(
            [state.field(0), state.field(1), state.field(2)],
            ["255", "0", "0"]
        );
        assert_eq!(state.color(), Some([255, 0, 0]));
        assert!(!state.can_confirm());
        assert_eq!(state.message(), "");
        state.set_field(2, "255");
        assert!(state.can_confirm());
        assert_eq!(state.color(), Some([255, 0, 255]));
        for (channel, text, message) in [
            (0, "256", "Enter a whole number from 0 to 255 for red."),
            (1, "-1", "Enter a whole number from 0 to 255 for green."),
            (2, "1.5", "Enter a whole number from 0 to 255 for blue."),
            (1, "", "Enter a whole number from 0 to 255 for green."),
        ] {
            let mut state = state.clone();
            state.set_field(channel, text);
            assert!(state.field_bad(channel), "{text:?}");
            assert!(
                (0..3)
                    .filter(|other| *other != channel)
                    .all(|other| !state.field_bad(other))
            );
            assert!(!state.can_confirm(), "{text:?}");
            assert_eq!(state.color(), None);
            assert_eq!(state.message(), message);
        }
        state.set_field(0, "0");
        state.refuse("Refused.".to_owned());
        assert_eq!(state.message(), "Refused.");
        state.set_field(0, "1");
        assert_eq!(state.message(), "");
    }

    // @req-5.5 @unit: a ROI Contour item without a ROI Display Color is
    // recoloured by adding it, and the dialog and the pending card say so;
    // a structure with no ROI Contour item does not open the dialog.
    #[test]
    fn a_missing_colour_is_added_and_no_contour_item_is_refused() {
        let (_dir, session, file) = shown("recolor-structure-none");
        let step = |sequence: u32| PathStep { sequence, item: 0 };
        session
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(
                    file,
                    ElementPath::nested(vec![step(0x3006_0039)], 0x3006_002A),
                )],
                Source::User,
            )
            .unwrap();
        let mut state = state(&session, file);
        assert_eq!(
            [state.field(0), state.field(1), state.field(2)],
            ["0", "0", "0"]
        );
        assert_eq!(
            state.context(),
            "“PTV” · ROI Number 1 · now no colour · adds ROI Display Color (3006,002A)"
        );
        state.set_field(0, "10");
        assert!(state.can_confirm());
        assert_eq!(state.message(), "");
        // The dialog adds it, as one command whose card says so.
        let window = session.window();
        window.invoke_structure_row_clicked(0);
        window.invoke_structure_color_requested();
        assert!(window.get_recolor_structure_open());
        window.invoke_recolor_structure_edited(0, "10".into());
        window.invoke_recolor_structure_confirmed();
        assert!(!window.get_recolor_structure_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 2);
        assert_eq!(
            pending[1].description.title,
            "Recolor structure \"PTV\" to (10, 0, 0), adding ROI Display Color"
        );
        // The newest card comes first.
        let card = window.get_pending_cards().row_data(0).unwrap();
        assert_eq!(
            card.title.as_str(),
            "Recolor structure \"PTV\" to (10, 0, 0), adding ROI Display Color"
        );
        assert!(session.undo());
        assert_eq!(session.workspace().pending().len(), 1);
        session
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(file, ElementPath::top(0x3006_0039))],
                Source::User,
            )
            .unwrap();
        assert_eq!(
            RecolorStructureState::new().open(file, "1", &session.workspace()),
            Err(StructureEditError::NoContourItem)
        );
        // The footer disables *Change color…* and says why.
        window.invoke_structure_row_clicked(0);
        assert!(window.get_structure_rename_enabled());
        assert!(!window.get_structure_color_enabled());
        assert_eq!(
            window.get_structure_color_tooltip(),
            "This structure has no contour item to hold a colour."
        );
        assert_eq!(
            find(window, "Change color…")
                .accessible_description()
                .as_deref(),
            Some("This structure has no contour item to hold a colour.")
        );
        window.invoke_structure_color_requested();
        assert!(!window.get_recolor_structure_open());
    }

    // @req-5.5: *Change color…* opens the dialog on the selected structure;
    // *Cancel* adds nothing; *Add to pending changes* adds one command, and
    // the view's swatch and the tag tree show the new colour as pending at
    // once.
    #[test]
    fn the_footer_opens_the_dialog_and_adding_makes_one_command() {
        let (_dir, session, _) = shown("recolor-structure-dialog");
        let window = session.window();
        window.invoke_structure_color_requested();
        assert!(!window.get_recolor_structure_open(), "nothing selected");
        window.invoke_structure_row_clicked(0);
        find(window, "Change color…").mock_single_click(PointerEventButton::Left);
        assert!(window.get_recolor_structure_open());
        for label in ["Red", "Green", "Blue", "Color swatch"] {
            assert!(exists(window, label), "{label}");
        }
        assert!(window.get_recolor_structure_has_swatch());
        assert_eq!(
            window.get_recolor_structure_swatch(),
            Color::from_rgb_u8(255, 0, 0)
        );
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_recolor_structure_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_structure_color_requested();
        window.invoke_recolor_structure_edited(1, "300".into());
        assert!(window.get_recolor_structure_green_bad());
        assert!(!window.get_recolor_structure_has_swatch());
        window.invoke_recolor_structure_confirmed();
        assert!(session.workspace().pending().is_empty());
        window.invoke_recolor_structure_edited(0, "0".into());
        window.invoke_recolor_structure_edited(1, "128".into());
        window.invoke_recolor_structure_edited(2, "255".into());
        assert_eq!(
            window.get_recolor_structure_swatch(),
            Color::from_rgb_u8(0, 128, 255)
        );
        find(window, "Add to pending changes").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_recolor_structure_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::RecolorStructure);
        assert_eq!(pending[0].source, Source::User);
        assert_eq!(
            pending[0].description.title,
            "Recolor structure \"PTV\" to (0, 128, 255)"
        );
        let row = window.get_structure_rows().row_data(0).unwrap();
        assert_eq!(row.color, Color::from_rgb_u8(0, 128, 255));
        window.invoke_expand_all_sequences();
        assert!(
            window
                .get_tag_rows()
                .iter()
                .any(|row| row.tag == "(3006,002A)" && row.pending),
            "the tag tree marks the new colour pending"
        );
        assert!(session.undo());
        let row = window.get_structure_rows().row_data(0).unwrap();
        assert_eq!(row.color, Color::from_rgb_u8(255, 0, 0));
        assert!(session.redo());
        assert_eq!(session.workspace().pending().len(), 1);
    }

    // @req-1.12 @req-1.13: the dialog fits the 1024 × 700 window in both
    // themes; *Add to pending changes* is the one primary button, last.
    #[test]
    fn the_dialog_fits_the_minimum_window_in_both_themes() {
        let (_dir, session, _) = shown("recolor-structure-fit");
        let window = session.window();
        window.invoke_structure_row_clicked(0);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_recolor_structure_open(false);
            window.invoke_structure_color_requested();
            window.invoke_recolor_structure_edited(0, "x".into());
            slint::platform::update_timers_and_animations();
            let mut right = 0.0;
            for label in [
                "Change color",
                "Red",
                "Green",
                "Blue",
                "Color swatch",
                "Change color message",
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
}
