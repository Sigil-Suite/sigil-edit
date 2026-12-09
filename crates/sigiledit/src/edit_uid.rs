// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Edit a UID* dialog (requirement 6.4; Dialogs and states page, *Edit
//! a UID*): what it shows when the user commits an edit of a file's own SOP
//! Instance, Series Instance, Study Instance or Frame of Reference UID in
//! the tag table, and what it stages.
//!
//! [`EditUidState`] holds the element being edited, as the in-place
//! editor's [`EditTarget`] gives it, the UID typed, whether *Also update
//! references* is ticked, and the [`ReferenceScan`] of the old UID in the
//! other loaded files ([`ReferenceIndex::scan`]), worked out again on every
//! change of the field. The session stages the edit with
//! [`Workspace::follow_uid`]; nothing here changes a file.
//!
//! - The context line names the tag, the UID and the file's series:
//!   *(0020,000E) Series Instance UID · CT-Sim*.
//! - The checkbox reads *Also update N references to the old UID in M other
//!   loaded files* ([`ReferenceScan::followed_option_text`]), counting only
//!   the references that would change. It is off by default, and disabled,
//!   but shown, when no reference would change.
//! - For a Study, Series or Frame of Reference UID that other loaded files
//!   hold too ([`ReferenceScan::kept_by`]), a second checkbox, unticked by
//!   default: *Also give the N other loaded files with this Frame of
//!   Reference UID the new UID* ([`share_option_text`]). Unticked, only the
//!   edited file changes; the other files keep the old UID, the references
//!   to it are left unchanged, because they still point at those files, so
//!   the first checkbox counts 0 and is disabled
//!   ([`follow_change`](sigiledit_model::follow_change)). Ticking it also
//!   ticks the first, as the other files and the references move together;
//!   unticking the first unticks it. With no other holder it is not shown,
//!   and references follow as the first checkbox says.
//! - Under them: the note on references left unchanged, either because the
//!   old SOP Instance UID is shared ([`ReferenceScan::shared_note`]) or
//!   because the second box is unticked ([`kept_uid_note`]); and the note
//!   that files not loaded are not updated ([`UNLOADED_FILES_NOTE`]),
//!   always.
//! - *Stage edit* is disabled while the field holds the old UID or a value
//!   that cannot be stored, whose reason shows under the field.
//! - Opened from *Write invalid value*, the value forced is staged as
//!   written against a warning; once the field changes, that no longer
//!   holds, and any warning on the new text shows again.

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::tags::rows::tag_text;
use sigiledit_model::text::{charset_of, string};
use sigiledit_model::tree::labels::series_name;
use sigiledit_model::{
    Edit, EditTarget, FileId, ReferenceIndex, ReferenceScan, TargetKind, UNLOADED_FILES_NOTE,
    Workspace, kept_uid_note, option_text, share_option_text,
};

use crate::ui::AppWindow;

/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;

/// The note under the checkbox, from the design page.
pub const UNDO_NOTE: &str = "Off by default. When on, the edit and its references undo together.";

/// The kind of UID an edit of `target` sets, when it opens the dialog: a
/// file's own top-level SOP Instance, Series Instance, Study Instance or
/// Frame of Reference UID, in its body. A UID inside a sequence is a plain
/// value.
pub fn followed_kind(edit: &Edit) -> Option<TargetKind> {
    let Edit::SetValue { path, .. } = edit else {
        return None;
    };
    if !path.steps.is_empty() {
        return None;
    }
    TargetKind::of_own_tag(path.tag)
}

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct EditUidState {
    target: Option<EditTarget>,
    kind: Option<TargetKind>,
    overridden: bool,
    context: String,
    text: String,
    follow: bool,
    share: bool,
    scan: Option<ReferenceScan>,
    kept: Vec<FileId>,
    blocked: String,
    error: String,
}

impl EditUidState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on the UID of `kind` that `target` names, with
    /// `text` typed in place, written against a warning when `overridden`
    /// (only while the field still holds `text`): *Also update references*
    /// and *Also give the N other loaded files…* both off.
    pub fn open(
        &mut self,
        target: EditTarget,
        kind: TargetKind,
        text: &str,
        overridden: bool,
        workspace: &Workspace,
    ) {
        let place = workspace
            .get(target.file)
            .map(|open| {
                let charset = charset_of(&open.file);
                let body = &open.file.body;
                let description = string(body, SERIES_DESCRIPTION, &charset);
                let modality = string(body, MODALITY, &charset).unwrap_or_default();
                series_name(description.as_deref(), &modality)
            })
            .unwrap_or_default();
        *self = EditUidState {
            context: format!("{} {} · {place}", tag_text(kind.own_tag()), kind.uid_name()),
            target: Some(target),
            kind: Some(kind),
            overridden,
            text: text.to_owned(),
            ..EditUidState::default()
        };
        self.set_text(text, workspace);
    }

    /// Whether the dialog is on a UID.
    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    /// The file whose UID is edited.
    pub fn file(&self) -> Option<FileId> {
        self.target.as_ref().map(|target| target.file)
    }

    /// The kind of UID edited.
    pub fn kind(&self) -> Option<TargetKind> {
        self.kind
    }

    /// The field now holds `text`: checks it and counts the references
    /// again, from the loaded files as they are now.
    /// A value forced with *Write invalid value* is forced no longer once
    /// the text changes.
    pub fn set_text(&mut self, text: &str, workspace: &Workspace) {
        if text != self.text {
            self.overridden = false;
        }
        self.text = text.to_owned();
        self.error.clear();
        self.blocked = match self.edit() {
            Err(reason) => reason,
            Ok(_) => String::new(),
        };
        self.scan = match (&self.target, self.kind) {
            (Some(target), Some(kind)) => Some(ReferenceIndex::build(workspace).scan(
                workspace,
                kind,
                &target.text,
                Some(target.file),
            )),
            _ => None,
        };
        self.kept = match (&self.scan, self.file()) {
            (Some(scan), Some(file)) => scan.kept_by(&[file]),
            _ => Vec::new(),
        };
    }

    /// The UID typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// *Also update references* is now ticked or not. Unticking it unticks
    /// *Also give the N other loaded files…*: those files never take the
    /// new UID without the references that point at them.
    pub fn set_follow(&mut self, follow: bool) {
        self.follow = follow;
        if !follow {
            self.share = false;
        }
    }

    /// Whether *Also update references* is ticked and can change something:
    /// what *Stage edit* asks for.
    pub fn follows(&self) -> bool {
        self.follow && self.option_enabled()
    }

    /// Whether the *Also give the N other loaded files…* box shows: other
    /// loaded files hold the old Study, Series or Frame of Reference UID.
    pub fn share_shown(&self) -> bool {
        !self.kept.is_empty()
    }

    /// The other loaded files that hold the old UID, in load order.
    pub fn others(&self) -> &[FileId] {
        &self.kept
    }

    /// The box's text: see [`share_option_text`]; empty when not shown.
    pub fn share_text(&self) -> String {
        match self.kind {
            Some(kind) if self.share_shown() => share_option_text(kind, self.kept.len()),
            _ => String::new(),
        }
    }

    /// The box is now ticked or not. Ticking it also ticks *Also update
    /// references*, as the other files and the references to them move
    /// together.
    pub fn set_share(&mut self, share: bool) {
        self.share = share;
        if share {
            self.follow = true;
        }
    }

    /// Whether the box is ticked; it starts unticked.
    pub fn shares(&self) -> bool {
        self.share
    }

    /// Whether the box can be ticked: whenever it shows.
    pub fn share_enabled(&self) -> bool {
        self.share_shown()
    }

    /// What the scan found for the old UID.
    pub fn scan(&self) -> Option<&ReferenceScan> {
        self.scan.as_ref()
    }

    /// The edited file, as the set the change is made in.
    fn set(&self) -> Vec<FileId> {
        self.file().into_iter().collect()
    }

    /// The checkbox's text: see [`ReferenceScan::followed_option_text`].
    /// References left unchanged because other files keep the old UID are
    /// not counted.
    pub fn option_text(&self) -> String {
        self.scan.as_ref().map_or_else(
            || option_text(0, 0),
            |scan| scan.followed_option_text(&self.set(), self.share),
        )
    }

    /// Whether the checkbox can be ticked: at least one reference would
    /// change.
    pub fn option_enabled(&self) -> bool {
        self.scan
            .as_ref()
            .is_some_and(|scan| scan.followed_references(&self.set(), self.share) > 0)
    }

    /// The notes under the checkboxes, after [`UNDO_NOTE`] and the
    /// shared note: files not loaded.
    pub fn notes(&self) -> Vec<String> {
        vec![UNLOADED_FILES_NOTE.to_owned()]
    }

    /// The note on references left unchanged: to a shared SOP Instance UID
    /// ([`ReferenceScan::shared_note`]), or, while *Also give the N other
    /// loaded files…* shows unticked, to the UID the other files keep
    /// ([`kept_uid_note`]). Empty otherwise.
    pub fn shared_note(&self) -> String {
        if let Some(note) = self.scan.as_ref().and_then(ReferenceScan::shared_note) {
            return note;
        }
        match (&self.scan, self.kind) {
            (Some(scan), Some(kind)) if self.share_shown() && !self.shares() => {
                kept_uid_note(kind, self.kept.len(), scan.hits.len())
            }
            _ => String::new(),
        }
    }

    /// The edit of the UID typed, as [`EditTarget::stage`] builds it; or
    /// why it cannot be stored.
    pub fn edit(&self) -> Result<Edit, String> {
        let Some(target) = &self.target else {
            return Err(String::new());
        };
        target
            .stage(&self.text, self.overridden)
            .map_err(|error| error.reason())
    }

    /// The edit's value bytes and whether it is written against a warning,
    /// when *Stage edit* can stage it.
    pub fn staged_value(&self) -> Option<(Vec<u8>, bool)> {
        if !self.can_confirm() {
            return None;
        }
        match self.edit().ok()? {
            Edit::SetValue {
                value, overridden, ..
            } => Some((value, overridden)),
            _ => None,
        }
    }

    /// Whether *Stage edit* stages: the field holds a new UID that can be
    /// stored.
    pub fn can_confirm(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| self.text != target.text)
            && self.blocked.is_empty()
    }

    /// Why the UID typed cannot be stored; empty when it can.
    pub fn blocked(&self) -> &str {
        &self.blocked
    }

    /// The stage was refused, for `reason`: the dialog stays open and says
    /// so until the next change.
    pub fn refuse(&mut self, reason: String) {
        self.error = reason;
    }

    /// Why the last stage was refused; empty when it was not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Closes the dialog.
    pub fn close(&mut self) {
        *self = EditUidState::default();
    }

    /// Gives the dialog's texts and buttons to the window.
    pub fn sync(&self, window: &AppWindow) {
        window.set_edit_uid_context(self.context.clone().into());
        window.set_edit_uid_value(self.text.clone().into());
        window.set_edit_uid_follow(self.follows());
        window.set_edit_uid_option_text(self.option_text().into());
        window.set_edit_uid_option_enabled(self.option_enabled());
        window.set_edit_uid_share_shown(self.share_shown());
        window.set_edit_uid_share(self.shares());
        window.set_edit_uid_share_text(self.share_text().into());
        window.set_edit_uid_share_enabled(self.share_enabled());
        window.set_edit_uid_shared_note(self.shared_note().into());
        let notes: Vec<SharedString> = self.notes().into_iter().map(SharedString::from).collect();
        window.set_edit_uid_notes(ModelRc::new(VecModel::from(notes)));
        window.set_edit_uid_blocked(self.blocked.clone().into());
        window.set_edit_uid_can_confirm(self.can_confirm());
        window.set_edit_uid_error(self.error.clone().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{ElementPath, NodePath, Part, StdFs};

    /// The small session opened from `dir`.
    fn opened(dir: &SessionDir) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        workspace
    }

    fn file_of_modality(workspace: &Workspace, modality: &str) -> FileId {
        workspace
            .files()
            .iter()
            .find(|open| {
                string(&open.file.body, MODALITY, &charset_of(&open.file)).as_deref()
                    == Some(modality)
            })
            .unwrap_or_else(|| panic!("a {modality} file"))
            .id
    }

    /// The in-place edit target of `file`'s top-level `tag`.
    fn target(workspace: &Workspace, file: FileId, tag: u32) -> EditTarget {
        let open = workspace.get(file).unwrap();
        let index = open
            .file
            .body
            .elements
            .iter()
            .position(|e| e.tag == tag)
            .unwrap();
        workspace
            .edit_target(file, &NodePath::top(Part::Body, index, tag))
            .unwrap()
    }

    // @req-6.4 @unit: the option is off by default, counts the references
    // live, and always says files not loaded are not updated.
    #[test]
    fn the_option_is_off_by_default_and_counts_live() {
        let dir = SessionDir::new("edit-uid-counts");
        let workspace = opened(&dir);
        let set = file_of_modality(&workspace, "RTSTRUCT");
        let target = target(&workspace, set, 0x0008_0018);
        let old = target.text.clone();
        let mut state = EditUidState::new();
        state.open(target, TargetKind::SopInstance, "2.25.1", false, &workspace);
        assert!(state.is_open());
        assert_eq!(state.file(), Some(set));
        assert!(
            state.context.starts_with("(0008,0018) SOP Instance UID · "),
            "{}",
            state.context
        );
        let scan = state.scan().unwrap().clone();
        assert!(scan.references() >= 1);
        assert_eq!(
            state.option_text(),
            option_text(scan.references(), scan.files())
        );
        assert!(state.option_enabled());
        assert!(!state.follows());
        assert!(state.can_confirm());
        assert_eq!(state.notes(), [UNLOADED_FILES_NOTE]);
        assert_eq!(state.shared_note(), "");
        state.set_follow(true);
        assert!(state.follows());

        // Each change of the field counts again, from the loaded files.
        state.set_text("2.25.12", &workspace);
        assert_eq!(state.scan(), Some(&scan));
        // The old UID stages nothing; a value that is not a UID is blocked.
        state.set_text(&old, &workspace);
        assert!(!state.can_confirm());
        state.set_text("not a uid", &workspace);
        assert!(!state.can_confirm());
        assert_ne!(state.blocked(), "");
        assert_eq!(state.staged_value(), None);
        state.set_text("2.25.123", &workspace);
        assert_eq!(state.blocked(), "");
        assert_eq!(state.staged_value(), Some((b"2.25.123".to_vec(), false)));
        state.refuse("refused".to_owned());
        assert_eq!(state.error(), "refused");
        state.set_text("2.25.1234", &workspace);
        assert_eq!(state.error(), "");
        state.close();
        assert!(!state.is_open());
    }

    // @req-6.4 @unit: with no references the option reads 0 in 0 and is
    // disabled, and a ticked box asks for nothing. A Study Instance UID
    // that other loaded files hold too is, by default, kept by them: the
    // box to give it to them shows unticked, only the edited file changes,
    // and the references to the old UID are left unchanged, which the note
    // says.
    #[test]
    fn no_references_read_zero_in_zero_and_disable_the_option() {
        let dir = SessionDir::new("edit-uid-none");
        let workspace = opened(&dir);
        let dose = file_of_modality(&workspace, "RTDOSE");
        let mut state = EditUidState::new();
        state.open(
            target(&workspace, dose, 0x0008_0018),
            TargetKind::SopInstance,
            "2.25.1",
            false,
            &workspace,
        );
        assert_eq!(
            state.option_text(),
            "Also update 0 references to the old UID in 0 other loaded files"
        );
        assert!(!state.option_enabled());
        state.set_follow(true);
        assert!(!state.follows());

        state.open(
            target(&workspace, dose, 0x0020_000D),
            TargetKind::Study,
            "2.25.1",
            false,
            &workspace,
        );
        assert_eq!(state.notes(), [UNLOADED_FILES_NOTE]);
        assert!(state.share_shown(), "the other files hold the study");
        assert!(!state.shares());
        assert_eq!(
            state.option_text(),
            "Also update 0 references to the old UID in 0 other loaded files"
        );
        assert!(!state.option_enabled());
        let scan = state.scan().unwrap();
        assert_eq!(
            state.shared_note(),
            kept_uid_note(TargetKind::Study, state.others().len(), scan.hits.len())
        );
    }

    // @req-6.4 @req-6.5 @unit: a Frame of Reference UID other loaded files
    // hold shows the box, unticked by default: the option counts 0 and is
    // disabled, and the note says the others keep the old UID and how many
    // references are left. Ticked, the option counts every reference and
    // is ticked with it; unticking the option unticks the box.
    #[test]
    fn a_shared_frame_offers_the_box_and_the_kept_note() {
        let dir = SessionDir::new("edit-uid-shared");
        let workspace = opened(&dir);
        let dose = file_of_modality(&workspace, "RTDOSE");
        let mut state = EditUidState::new();
        state.open(
            target(&workspace, dose, 0x0020_0052),
            TargetKind::FrameOfReference,
            "2.25.1",
            false,
            &workspace,
        );
        assert!(state.share_shown(), "the CT holds the dose's frame");
        assert!(!state.others().contains(&dose));
        assert!(!state.shares(), "unticked by default");
        assert!(state.share_enabled());
        assert_eq!(
            state.share_text(),
            share_option_text(TargetKind::FrameOfReference, state.others().len())
        );
        let scan = state.scan().unwrap().clone();
        assert!(!scan.hits.is_empty(), "the structure set is on the frame");
        let kept = kept_uid_note(
            TargetKind::FrameOfReference,
            state.others().len(),
            scan.hits.len(),
        );
        assert_eq!(state.option_text(), option_text(0, 0));
        assert!(!state.option_enabled());
        state.set_follow(true);
        assert!(!state.follows(), "no reference would change");
        assert_eq!(state.shared_note(), kept);

        state.set_share(true);
        assert!(state.shares());
        assert!(state.follows(), "ticking the box follows the references");
        assert_eq!(state.option_text(), scan.option_text());
        assert!(state.option_enabled());
        assert_eq!(state.shared_note(), "");

        state.set_follow(false);
        assert!(!state.shares(), "unticking the option unticks the box");
        assert_eq!(state.shared_note(), kept);

        // A SOP Instance UID never shows the box.
        state.open(
            target(&workspace, dose, 0x0008_0018),
            TargetKind::SopInstance,
            "2.25.1",
            false,
            &workspace,
        );
        assert!(!state.share_shown());
        assert_eq!(state.share_text(), "");
    }

    // @req-6.4 @unit: a value forced with Write invalid value is staged as
    // overridden only while the field still holds it: another value typed
    // after it shows its warning and is not staged as overridden.
    #[test]
    fn an_override_does_not_carry_over_to_new_text() {
        let dir = SessionDir::new("edit-uid-override");
        let workspace = opened(&dir);
        let set = file_of_modality(&workspace, "RTSTRUCT");
        let target = target(&workspace, set, 0x0008_0018);
        // Text that breaks the UI VR: a warning that can be overridden.
        let forced = "not a uid";
        let other = "still not a uid";
        assert!(
            target.stage(forced, false).is_err(),
            "{forced} needs an override"
        );
        assert!(target.stage(forced, true).is_ok());
        assert!(target.stage(other, true).is_ok());
        let mut state = EditUidState::new();
        state.open(target, TargetKind::SopInstance, forced, true, &workspace);
        assert_eq!(state.blocked(), "");
        assert_eq!(
            state.staged_value(),
            Some((forced.as_bytes().to_vec(), true))
        );

        state.set_text(other, &workspace);
        assert_ne!(state.blocked(), "", "the warning shows again");
        assert_eq!(state.staged_value(), None);

        // Typing the forced value back does not force it again.
        state.set_text(forced, &workspace);
        assert_ne!(state.blocked(), "");
        assert_eq!(state.staged_value(), None);
    }

    #[test]
    fn only_a_top_level_uid_of_the_four_kinds_opens_the_dialog() {
        let set = |path| Edit::set_value(FileId(0), path, "1.2");
        assert_eq!(
            followed_kind(&set(ElementPath::top(0x0020_0052))),
            Some(TargetKind::FrameOfReference)
        );
        assert_eq!(
            followed_kind(&set(ElementPath::top(0x0020_000E))),
            Some(TargetKind::Series)
        );
        assert_eq!(followed_kind(&set(ElementPath::top(0x0008_0016))), None);
        assert_eq!(
            followed_kind(&set(ElementPath::nested(
                vec![sigiledit_model::PathStep {
                    sequence: 0x3006_0010,
                    item: 0
                }],
                0x0020_0052
            ))),
            None
        );
        assert_eq!(
            followed_kind(&Edit::delete_element(
                FileId(0),
                ElementPath::top(0x0008_0018)
            )),
            None
        );
    }
}
