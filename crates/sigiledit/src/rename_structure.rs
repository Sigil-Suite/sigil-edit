// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Rename structure* dialog (requirement 5.5), opened by *Rename…* in
//! the structure set view's footer: what it shows and the name the user
//! asks for.
//!
//! [`RenameStructureState`] holds the structure set, what a rename reads of
//! the structure ([`sigiledit_model::StructureEditView`]) and the name
//! typed, which starts as the structure's name. Everything shown is worked
//! out with the model's own checks, so the dialog refuses what the command
//! refuses. The session renames with [`Workspace::rename_structure`] as one
//! command; nothing here changes a file.
//!
//! - The name is trimmed of spaces at both ends. An empty name, one of
//!   more than 64 characters, or one holding a backslash is marked, the
//!   reason shown in `err`, and *Add to pending changes* is disabled; an
//!   unchanged name only disables it.
//! - A name another structure of the set has is allowed, with a muted
//!   warning.
//! - When the structure's ROI Observation Label is exactly its name, a
//!   muted line says the rename sets it too; or, for a name too long for a
//!   label, that the label keeps its value.

use sigiledit_model::rt::structures::ROI_NAME;
use sigiledit_model::structure_edit::LABEL_MAX;
use sigiledit_model::{
    FileId, StructureEditError, StructureEditView, Workspace, check_name, duplicate_warning,
    label_follows,
};

use crate::structure_view::NO_NAME;
use crate::ui::AppWindow;

/// The dialog's title.
pub const TITLE: &str = "Rename structure";

/// The line naming the second element a rename sets.
pub const LABEL_NOTE: &str = "Also sets ROI Observation Label (3006,0085) to the new name.";

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct RenameStructureState {
    file: Option<FileId>,
    view: Option<StructureEditView>,
    name: String,
    error: String,
}

impl RenameStructureState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on the structure `roi_number` of the open RT
    /// Structure Set `file`, the field holding its name. Refused, with why,
    /// when there is no such structure.
    pub fn open(
        &mut self,
        file: FileId,
        roi_number: &str,
        workspace: &Workspace,
    ) -> Result<(), StructureEditError> {
        let view = workspace.structure_edit_view(file, roi_number)?;
        *self = RenameStructureState {
            file: Some(file),
            name: view.targets.structure.name.clone().unwrap_or_default(),
            view: Some(view),
            error: String::new(),
        };
        Ok(())
    }

    /// The structure set.
    pub fn file(&self) -> Option<FileId> {
        self.file
    }

    /// The ROI Number of the structure renamed.
    pub fn roi_number(&self) -> Option<&str> {
        Some(self.view.as_ref()?.targets.structure.roi_number.as_str())
    }

    /// The field now holds `text`.
    pub fn set_name(&mut self, text: &str) {
        self.name = text.to_owned();
        self.error.clear();
    }

    /// The text of the field.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Why the last rename was refused: shown until anything changes.
    pub fn refuse(&mut self, error: String) {
        self.error = error;
    }

    /// The name the field asks for, trimmed; or why it cannot be used.
    fn checked(&self) -> Result<String, StructureEditError> {
        let view = self.view.as_ref().ok_or(StructureEditError::NotOpen)?;
        if view.targets.name.is_none() {
            return Err(StructureEditError::NoNameElement);
        }
        let name = check_name(&self.name)?;
        if view.targets.structure.name.as_deref() == Some(name.as_str()) {
            return Err(StructureEditError::SameName);
        }
        Ok(name)
    }

    /// The name *Add to pending changes* renames to; `None` while it
    /// cannot be used or is unchanged.
    pub fn new_name(&self) -> Option<String> {
        self.checked().ok()
    }

    /// Whether *Add to pending changes* renames.
    pub fn can_confirm(&self) -> bool {
        self.checked().is_ok()
    }

    /// Whether the field is marked: the name is refused by
    /// [`check_name`]. An unchanged name is not marked.
    pub fn name_bad(&self) -> bool {
        check_name(&self.name).is_err()
    }

    /// What the dialog says in `err`: why the name cannot be used, or why
    /// the last rename was refused. Nothing for an unchanged name, which
    /// only disables *Add to pending changes*.
    pub fn message(&self) -> String {
        if !self.error.is_empty() {
            return self.error.clone();
        }
        match self.checked() {
            Err(StructureEditError::SameName) | Ok(_) => String::new(),
            Err(error) => error.to_string(),
        }
    }

    /// The muted warning for a name another structure of the set has.
    pub fn warning(&self) -> String {
        let (Some(view), Ok(name)) = (&self.view, check_name(&self.name)) else {
            return String::new();
        };
        duplicate_warning(&name, &view.set, &view.targets.structure.roi_number).unwrap_or_default()
    }

    /// The muted line on the ROI Observation Label: that the rename sets it
    /// too, or that a name this long leaves it; empty when the label is not
    /// the structure's name.
    pub fn label_note(&self) -> String {
        let Some(view) = &self.view else {
            return String::new();
        };
        let targets = &view.targets;
        if targets.label.is_none() {
            return String::new();
        }
        let name = check_name(&self.name).unwrap_or_default();
        if label_follows(targets, &name) {
            LABEL_NOTE.to_owned()
        } else {
            format!(
                "ROI Observation Label (3006,0085) keeps \"{}\": a label holds at most \
                 {LABEL_MAX} characters.",
                targets.structure.name.as_deref().unwrap_or_default()
            )
        }
    }

    /// The title: *Rename structure*.
    pub fn title(&self) -> String {
        TITLE.to_owned()
    }

    /// The context line: *ROI Number 1 · now “PTV” · sets ROI Name
    /// (3006,0026)*.
    pub fn context(&self) -> String {
        let Some(view) = &self.view else {
            return String::new();
        };
        let structure = &view.targets.structure;
        format!(
            "ROI Number {} · now “{}” · sets ROI Name ({:04X},{:04X})",
            structure.roi_number,
            structure.name.as_deref().unwrap_or(NO_NAME),
            ROI_NAME >> 16,
            ROI_NAME & 0xFFFF
        )
    }

    /// Gives the dialog's state to `window`.
    pub fn sync(&self, window: &AppWindow) {
        window.set_rename_structure_title(self.title().into());
        window.set_rename_structure_context(self.context().into());
        window.set_rename_structure_name(self.name().into());
        window.set_rename_structure_name_bad(self.name_bad());
        window.set_rename_structure_message(self.message().into());
        window.set_rename_structure_warning(self.warning().into());
        window.set_rename_structure_label_note(self.label_note().into());
        window.set_rename_structure_can_confirm(self.can_confirm());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use crate::{Session, ui::InspectorView};
    use sigiledit_model::{CommandKind, Source};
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
        assert_eq!(
            session.window().get_inspector_view(),
            InspectorView::StructureSet
        );
        (dir, session, file)
    }

    fn state(session: &Session, file: FileId) -> RenameStructureState {
        let mut state = RenameStructureState::new();
        state.open(file, "1", &session.workspace()).unwrap();
        state
    }

    // @req-5.5 @unit: the field starts at the structure's name, and an
    // unchanged name only disables adding.
    #[test]
    fn the_dialog_opens_with_the_name_and_the_label_it_sets_too() {
        let (_dir, session, file) = shown("rename-structure-open");
        let mut state = state(&session, file);
        assert_eq!(state.title(), "Rename structure");
        assert_eq!(
            state.context(),
            "ROI Number 1 · now “PTV” · sets ROI Name (3006,0026)"
        );
        assert_eq!(state.name(), "PTV");
        assert!(!state.can_confirm());
        assert!(!state.name_bad());
        assert_eq!(state.message(), "");
        assert_eq!(state.warning(), "");
        // The corpus labels its observation with the name.
        assert_eq!(state.label_note(), LABEL_NOTE);
        state.set_name(" PTV_7000 ");
        assert!(state.can_confirm());
        assert_eq!(state.new_name().as_deref(), Some("PTV_7000"));
        // Too long for the label: the dialog says the label keeps its name.
        state.set_name("PTV_HIGH_RISK_70GY");
        assert!(state.can_confirm());
        assert_eq!(
            state.label_note(),
            "ROI Observation Label (3006,0085) keeps \"PTV\": a label holds at most 16 \
             characters."
        );
        // Another case is another name.
        state.set_name("ptv");
        assert!(state.can_confirm());
        assert_eq!(
            RenameStructureState::new().open(file, "9", &session.workspace()),
            Err(StructureEditError::NoStructure("9".to_owned()))
        );
    }

    // @req-5.5 @unit: an empty name, one too long, and one with a backslash
    // are marked and refused, and the dialog says why.
    #[test]
    fn a_name_that_cannot_be_used_is_marked_with_the_reason() {
        let (_dir, session, file) = shown("rename-structure-bad");
        let mut state = state(&session, file);
        for (name, message) in [
            ("", "Enter a name: it cannot be empty."),
            ("   ", "Enter a name: it cannot be empty."),
            (
                &"A".repeat(65),
                "A name holds at most 64 characters; this one has 65.",
            ),
            (
                "PTV\\2",
                "A name cannot hold a backslash (\\), which separates values.",
            ),
        ] {
            state.set_name(name);
            assert!(state.name_bad(), "{name:?}");
            assert!(!state.can_confirm(), "{name:?}");
            assert_eq!(state.message(), message);
            assert_eq!(state.new_name(), None);
        }
        state.set_name(&"A".repeat(64));
        assert!(state.can_confirm());
        // A refusal by the command shows until the name changes.
        state.refuse("Refused.".to_owned());
        assert_eq!(state.message(), "Refused.");
        state.set_name("CTV");
        assert_eq!(state.message(), "");
    }

    // @req-5.5 @unit: a name another structure has is allowed, with a
    // warning.
    #[test]
    fn a_duplicate_name_is_warned_about_and_allowed() {
        let (_dir, session, file) = shown("rename-structure-duplicate");
        // The session's set has one structure: give the dialog's view of
        // the set a second, BLADDER.
        let mut state = state(&session, file);
        let mut view = state.view.clone().unwrap();
        let mut other = view.targets.structure.clone();
        other.roi_number = "2".to_owned();
        other.name = Some("BLADDER".to_owned());
        view.set.push(other);
        state.view = Some(view);
        state.set_name("BLADDER ");
        assert!(state.can_confirm());
        assert!(!state.name_bad());
        assert_eq!(
            state.warning(),
            "Another structure in this set is already named \"BLADDER\"."
        );
        state.set_name("CTV");
        assert_eq!(state.warning(), "");
    }

    // @req-5.5: *Rename…* opens the dialog on the selected structure;
    // *Cancel* adds nothing; *Add to pending changes* adds one command, and
    // the view and the tag tree show the new name as pending at once.
    #[test]
    fn the_footer_opens_the_dialog_and_adding_makes_one_command() {
        let (_dir, session, _) = shown("rename-structure-dialog");
        let window = session.window();
        // Nothing selected: both buttons disabled, and asking opens
        // nothing.
        assert!(!window.get_structure_rename_enabled());
        assert!(!window.get_structure_color_enabled());
        assert!(!find(window, "Rename…").accessible_enabled().unwrap_or(true));
        window.invoke_structure_rename_requested();
        assert!(!window.get_rename_structure_open());

        window.invoke_structure_row_clicked(0);
        assert!(window.get_structure_rename_enabled());
        assert!(window.get_structure_color_enabled());
        find(window, "Rename…").mock_single_click(PointerEventButton::Left);
        assert!(window.get_rename_structure_open());
        assert_eq!(window.get_rename_structure_name(), "PTV");
        assert!(exists(window, "Also changes"));
        assert!(!window.get_rename_structure_can_confirm());
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_rename_structure_open());
        assert!(session.workspace().pending().is_empty());

        window.invoke_structure_rename_requested();
        window.invoke_rename_structure_edited("".into());
        assert!(window.get_rename_structure_name_bad());
        assert_eq!(
            find(window, "Rename structure message")
                .accessible_value()
                .as_deref(),
            Some("Enter a name: it cannot be empty.")
        );
        // A disabled button adds nothing.
        window.invoke_rename_structure_confirmed();
        assert!(session.workspace().pending().is_empty());
        window.invoke_rename_structure_edited("PTV_7000".into());
        assert!(window.get_rename_structure_can_confirm());
        find(window, "Add to pending changes").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_rename_structure_open());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, CommandKind::RenameStructure);
        assert_eq!(pending[0].source, Source::User);
        assert_eq!(
            pending[0].description.title,
            "Rename structure \"PTV\" to \"PTV_7000\""
        );
        assert_eq!(pending[0].changes.len(), 2, "the name and its label");
        // Shown at once: the view's row and the tag tree's pending row.
        let rows: Vec<_> = window.get_structure_rows().iter().collect();
        assert_eq!(rows[0].name, "PTV_7000");
        window.invoke_expand_all_sequences();
        assert!(
            window
                .get_tag_rows()
                .iter()
                .any(|row| row.tag == "(3006,0026)" && row.pending),
            "the tag tree marks the new name pending"
        );
        // The structure stays selected, so its buttons stay enabled.
        assert!(window.get_structure_rename_enabled());
        // One undo reverts it all.
        assert!(session.undo());
        assert!(session.workspace().pending().is_empty());
        assert_eq!(window.get_structure_rows().row_data(0).unwrap().name, "PTV");
    }

    // @req-1.12 @req-1.13: the footer and the dialog fit the 1024 × 700
    // window in both themes; *Add to pending changes* is the one primary
    // button, last.
    #[test]
    fn the_footer_and_dialog_fit_the_minimum_window_in_both_themes() {
        let (_dir, session, _) = shown("rename-structure-fit");
        let window = session.window();
        window.invoke_structure_row_clicked(0);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_rename_structure_open(false);
            slint::platform::update_timers_and_animations();
            for label in ["Rename…", "Change color…"] {
                let button = find(window, label);
                let (at, size) = (button.absolute_position(), button.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0 && at.y + size.height <= 700.0);
            }
            window.invoke_structure_rename_requested();
            window.invoke_rename_structure_edited("A\\B".into());
            slint::platform::update_timers_and_animations();
            let mut right = 0.0;
            for label in [
                "Rename structure",
                "Name",
                "Rename structure message",
                "Also changes",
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
