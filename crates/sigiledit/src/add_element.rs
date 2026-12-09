// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Add element* panel (requirement 4.7; Editing page), opened by Edit ›
//! Add Element… (Ins): what it shows and what the user asks it to add.
//!
//! [`AddElementState`] holds the panel's [`AddTarget`], what was typed, the
//! matches from the bundled dictionary ([`AddTarget::matches`]), the
//! highlighted one and its VR, and the *Private element…* view's creator,
//! group and VR. Its methods turn what the user does into an
//! [`AddRequest`], which the session applies; [`AddElementState::sync`]
//! gives it all to the window. Nothing here changes a file.
//!
//! - A match already at the target is dimmed as *already present* and
//!   cannot be added; a retired one is marked *retired*.
//! - The VR comes from the dictionary. When it gives several, none is
//!   picked until the user picks one.
//! - The private view lists the creators reserved at the target and *New
//!   creator*, which asks for the creator and an odd group. It shows what
//!   the add reserves and adds, or why it cannot, before anything is
//!   added. The VR starts as the one a loaded private dictionary gives the
//!   element, or UN.

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::private_block::PrivateSlot;
use sigiledit_model::{AddTarget, ElementMatch, ReservedCreator, Workspace};

use crate::ui::{AddMatchRow, AppWindow};

/// The note of a match already at the target.
pub const ALREADY_PRESENT: &str = "already present";
/// The note of a retired match.
pub const RETIRED: &str = "retired";
/// The last entry of the creator picker.
pub const NEW_CREATOR: &str = "New creator";

/// What the user asked the panel to add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddRequest {
    /// The standard element `tag`, with `vr`.
    Standard {
        /// The tag.
        tag: u32,
        /// One of the VRs the dictionary gives it.
        vr: String,
    },
    /// A private element of `creator` in the odd `group`, with `vr`.
    Private {
        /// The group.
        group: u16,
        /// The Private Creator.
        creator: String,
        /// The VR.
        vr: String,
    },
}

/// The *Private element…* view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PrivateForm {
    /// The creators reserved at the target.
    creators: Vec<ReservedCreator>,
    /// The picker's entry: an index of `creators`, or its length for *New
    /// creator*.
    choice: usize,
    /// The new creator, as typed.
    creator: String,
    /// The new creator's group, as typed.
    group: String,
    /// The VR the user picked, if any.
    vr: Option<String>,
    /// The VR a loaded private dictionary gives the element, if any.
    dictionary_vr: Option<String>,
    /// Where the element goes, or why it can't be added; `None` while the
    /// creator or group is still to be typed.
    slot: Option<Result<PrivateSlot, String>>,
    /// Why the last add was refused.
    refused: String,
}

/// The panel's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct AddElementState {
    target: Option<AddTarget>,
    query: String,
    matches: Vec<ElementMatch>,
    highlight: usize,
    vr: Option<String>,
    error: String,
    private: Option<PrivateForm>,
}

/// Every VR PS3.5 defines, in its table's order: what the private view
/// offers.
fn all_vrs() -> Vec<String> {
    sigiledit_standard::vr::rules()
        .iter()
        .map(|rule| rule.vr.clone())
        .collect()
}

/// `text` as a group: one to four hex digits.
fn parse_group(text: &str) -> Option<u16> {
    let text = text.trim();
    if text.is_empty() || text.len() > 4 {
        return None;
    }
    u16::from_str_radix(text, 16).ok()
}

impl AddElementState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the panel on `target`, empty: nothing typed, nothing listed.
    pub fn open(&mut self, target: AddTarget) {
        *self = AddElementState {
            target: Some(target),
            ..Self::default()
        };
    }

    /// Where the element goes.
    pub fn target(&self) -> Option<&AddTarget> {
        self.target.as_ref()
    }

    /// The matches listed.
    pub fn matches(&self) -> &[ElementMatch] {
        &self.matches
    }

    /// The highlighted match, if any is listed.
    pub fn highlighted(&self) -> Option<&ElementMatch> {
        self.matches.get(self.highlight)
    }

    /// The VR the element would be added with: the dictionary's when it
    /// gives one, the one the user picked when it gives several.
    pub fn vr(&self) -> Option<&str> {
        self.vr.as_deref()
    }

    /// The field now holds `text`: lists its matches at the target, and
    /// highlights the first.
    pub fn set_query(&mut self, workspace: &Workspace, text: &str) {
        self.query = text.to_owned();
        self.matches = self
            .target
            .as_ref()
            .map(|target| target.matches(workspace, text))
            .unwrap_or_default();
        self.error.clear();
        self.set_highlight(0);
    }

    /// Highlights match `index`, kept within the list: Up and Down, or a
    /// click. A VR picked for another match is forgotten.
    pub fn highlight(&mut self, index: i32) {
        let last = self.matches.len().saturating_sub(1);
        let index = usize::try_from(index).unwrap_or(0).min(last);
        if index != self.highlight {
            self.error.clear();
            self.set_highlight(index);
        }
    }

    fn set_highlight(&mut self, index: usize) {
        self.highlight = index;
        self.vr = match self.highlighted().map(|m| m.vrs.as_slice()) {
            Some([only]) => Some(only.clone()),
            _ => None,
        };
    }

    /// Picks `vr` for the highlighted match, when the dictionary gives it.
    pub fn choose_vr(&mut self, vr: &str) {
        if self
            .highlighted()
            .is_some_and(|m| m.vrs.iter().any(|allowed| allowed == vr))
        {
            self.vr = Some(vr.to_owned());
        }
    }

    /// The primary button's text: *Add ‹name›* of the highlighted match.
    pub fn primary_text(&self) -> String {
        match self.highlighted() {
            Some(found) => format!("Add {}", found.name),
            None => "Add".to_owned(),
        }
    }

    /// Whether the primary button adds: a match is highlighted, is not
    /// already at the target, and has its VR.
    pub fn can_add(&self) -> bool {
        self.highlighted().is_some_and(|m| !m.present) && self.vr.is_some()
    }

    /// What Enter, or the primary button, asks to add, when it can.
    pub fn request(&self) -> Option<AddRequest> {
        if !self.can_add() {
            return None;
        }
        Some(AddRequest::Standard {
            tag: self.highlighted()?.tag,
            vr: self.vr.clone()?,
        })
    }

    /// The add was refused, for `reason`: the panel stays open and says so.
    pub fn refuse(&mut self, reason: String) {
        match &mut self.private {
            Some(form) => form.refused = reason,
            None => self.error = reason,
        }
    }

    /// Why the last add was refused, in the view shown; empty when it was
    /// not.
    pub fn error(&self) -> &str {
        match &self.private {
            Some(form) => &form.refused,
            None => &self.error,
        }
    }

    /// *Private element…*: shows the private view, the first creator
    /// reserved at the target picked, or *New creator* when there is none.
    pub fn open_private(&mut self, workspace: &Workspace) {
        let creators = self
            .target
            .as_ref()
            .map(|target| target.creators(workspace))
            .unwrap_or_default();
        self.private = Some(PrivateForm {
            choice: 0,
            creators,
            ..PrivateForm::default()
        });
        self.update_private(workspace);
    }

    /// *Back*: the matches again.
    pub fn back(&mut self) {
        self.private = None;
    }

    /// Whether the private view is shown.
    pub fn private_view(&self) -> bool {
        self.private.is_some()
    }

    /// Picks entry `index` of the creator picker.
    pub fn choose_creator(&mut self, workspace: &Workspace, index: i32) {
        if let Some(form) = &mut self.private
            && let Ok(index) = usize::try_from(index)
            && index <= form.creators.len()
        {
            form.choice = index;
            form.vr = None;
            self.update_private(workspace);
        }
    }

    /// The *Creator* field now holds `text`.
    pub fn set_creator(&mut self, workspace: &Workspace, text: &str) {
        if let Some(form) = &mut self.private {
            form.creator = text.to_owned();
            self.update_private(workspace);
        }
    }

    /// The *Group* field now holds `text`.
    pub fn set_group(&mut self, workspace: &Workspace, text: &str) {
        if let Some(form) = &mut self.private {
            form.group = text.to_owned();
            self.update_private(workspace);
        }
    }

    /// Picks entry `index` of the VR picker.
    pub fn choose_private_vr(&mut self, index: i32) {
        let vrs = all_vrs();
        if let Some(form) = &mut self.private
            && let Some(vr) = usize::try_from(index).ok().and_then(|i| vrs.get(i))
        {
            form.vr = Some(vr.clone());
        }
    }

    /// Whether *New creator* is picked.
    fn new_creator(form: &PrivateForm) -> bool {
        form.choice >= form.creators.len()
    }

    /// The creator and group the private view would add to, when they are
    /// known: the one picked, or the new one typed. `Err` says why the
    /// group typed is not one.
    fn private_owner(form: &PrivateForm) -> Option<Result<(u16, String), String>> {
        if let Some(existing) = form.creators.get(form.choice) {
            return Some(Ok((existing.group, existing.creator.clone())));
        }
        if form.creator.trim().is_empty() || form.group.trim().is_empty() {
            return None;
        }
        Some(match parse_group(&form.group) {
            Some(group) => Ok((group, form.creator.clone())),
            None => Err(format!(
                "\"{}\" is not a group: type 4 hex digits, such as 0009.",
                form.group.trim()
            )),
        })
    }

    /// Works out the private view's slot and dictionary VR again.
    fn update_private(&mut self, workspace: &Workspace) {
        let (Some(target), Some(form)) = (&self.target, &mut self.private) else {
            return;
        };
        form.refused.clear();
        form.dictionary_vr = None;
        form.slot = Self::private_owner(form).map(|owner| {
            let (group, creator) = owner?;
            let slot = target
                .private_slot(workspace, group, &creator)
                .map_err(|error| error.to_string())?;
            form.dictionary_vr = workspace
                .private_dictionaries()
                .lookup(creator.trim(), slot.element)
                .map(|entry| entry.vr.clone());
            Ok(slot)
        });
    }

    /// The private view's VR: the one picked, else the private
    /// dictionary's, else UN.
    pub fn private_vr(&self) -> Option<String> {
        let form = self.private.as_ref()?;
        Some(
            form.vr
                .clone()
                .or_else(|| form.dictionary_vr.clone())
                .unwrap_or_else(|| "UN".to_owned()),
        )
    }

    /// What the add would do, *Reserves (0009,0011) · adds (0009,1100)*, or
    /// why it can't: `(preview, error)`, each empty when there is none.
    pub fn private_texts(&self) -> (String, String) {
        match self.private.as_ref().and_then(|form| form.slot.as_ref()) {
            Some(Ok(slot)) => (slot.preview(), String::new()),
            Some(Err(reason)) => (String::new(), reason.clone()),
            None => (String::new(), String::new()),
        }
    }

    /// What *Add private element* asks to add, when it can.
    pub fn private_request(&self) -> Option<AddRequest> {
        let form = self.private.as_ref()?;
        let Some(Ok(_)) = &form.slot else {
            return None;
        };
        let (group, creator) = Self::private_owner(form)?.ok()?;
        Some(AddRequest::Private {
            group,
            creator: creator.trim().to_owned(),
            vr: self.private_vr()?,
        })
    }

    /// Gives the panel's texts, lists and buttons to the window.
    pub fn sync(&self, window: &AppWindow) {
        window.set_add_target_text(
            self.target
                .as_ref()
                .map(|t| t.text.clone())
                .unwrap_or_default()
                .into(),
        );
        window.set_add_query(self.query.clone().into());
        let rows: Vec<AddMatchRow> = self.matches.iter().map(match_row).collect();
        window.set_add_matches(ModelRc::new(VecModel::from(rows)));
        window.set_add_highlight(self.highlight as i32);
        let choices: Vec<SharedString> = match self.highlighted() {
            Some(found) if found.vrs.len() > 1 => {
                found.vrs.iter().map(|vr| vr.clone().into()).collect()
            }
            _ => Vec::new(),
        };
        window.set_add_vr_choices(ModelRc::new(VecModel::from(choices)));
        window.set_add_chosen_vr(self.vr.clone().unwrap_or_default().into());
        window.set_add_primary_text(self.primary_text().into());
        window.set_add_can_confirm(self.can_add());
        window.set_add_error(self.error.clone().into());

        window.set_add_private_view(self.private.is_some());
        let Some(form) = &self.private else {
            return;
        };
        let mut creators: Vec<SharedString> = form
            .creators
            .iter()
            .map(|c| format!("{} · group {:04X}", c.creator, c.group).into())
            .collect();
        creators.push(NEW_CREATOR.into());
        window.set_add_creators(ModelRc::new(VecModel::from(creators)));
        window.set_add_creator_index(form.choice as i32);
        window.set_add_new_creator(Self::new_creator(form));
        window.set_add_private_creator(form.creator.clone().into());
        window.set_add_private_group(form.group.clone().into());
        let vrs = all_vrs();
        let chosen = self.private_vr().unwrap_or_default();
        window
            .set_add_private_vr_index(vrs.iter().position(|vr| *vr == chosen).unwrap_or(0) as i32);
        let vrs: Vec<SharedString> = vrs.into_iter().map(Into::into).collect();
        window.set_add_private_vrs(ModelRc::new(VecModel::from(vrs)));
        let (preview, error) = self.private_texts();
        window.set_add_private_preview(preview.into());
        let error = if form.refused.is_empty() {
            error
        } else {
            form.refused.clone()
        };
        window.set_add_private_error(error.into());
        window.set_add_private_can_confirm(self.private_request().is_some());
    }
}

/// `found` as the panel's list draws it.
fn match_row(found: &ElementMatch) -> AddMatchRow {
    let note = if found.present {
        ALREADY_PRESENT
    } else if found.retired {
        RETIRED
    } else {
        ""
    };
    AddMatchRow {
        tag: found.tag_text.clone().into(),
        name: found.name.clone().into(),
        vr: found.vr_text().into(),
        note: note.into(),
        present: found.present,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{FileId, NodePath, Part, StdFs};

    /// The small session opened from `dir`, and ct-001.dcm's id.
    fn opened(dir: &SessionDir) -> (Workspace, FileId) {
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        let ct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        (workspace, ct)
    }

    fn state(workspace: &Workspace, file: FileId) -> AddElementState {
        let mut state = AddElementState::new();
        state.open(workspace.add_target(file, None).unwrap());
        state
    }

    // @req-4.7 @unit: Up and Down move the highlight within the list; the
    // primary button names it.
    #[test]
    fn the_highlight_moves_within_the_list_and_names_the_primary_button() {
        let dir = SessionDir::new("add-highlight");
        let (workspace, ct) = opened(&dir);
        let mut state = state(&workspace, ct);
        assert_eq!(state.primary_text(), "Add");
        assert!(!state.can_add());
        state.set_query(&workspace, "station name");
        assert!(state.matches().len() > 1);
        assert_eq!(state.highlighted().unwrap().name, "Station Name");
        assert_eq!(state.primary_text(), "Add Station Name");
        assert_eq!(state.vr(), Some("SH"));
        assert!(state.can_add());
        assert_eq!(
            state.request(),
            Some(AddRequest::Standard {
                tag: 0x0008_1010,
                vr: "SH".to_owned()
            })
        );
        state.highlight(1);
        assert_eq!(state.highlighted().unwrap().tag, state.matches()[1].tag);
        state.highlight(-1);
        assert_eq!(state.highlighted().unwrap().tag, state.matches()[0].tag);
        state.highlight(10_000);
        assert_eq!(
            state.highlighted().unwrap().tag,
            state.matches().last().unwrap().tag
        );
        // A new query highlights its first match.
        state.set_query(&workspace, "");
        assert!(state.highlighted().is_none());
        assert_eq!(state.request(), None);
    }

    // @req-4.7 @unit: an element already there is dimmed and can't be added.
    #[test]
    fn a_present_match_cannot_be_added() {
        let dir = SessionDir::new("add-present");
        let (workspace, ct) = opened(&dir);
        let mut state = state(&workspace, ct);
        state.set_query(&workspace, "Insti");
        let institution = state.highlighted().unwrap();
        assert_eq!(institution.name, "Institution Name");
        assert!(institution.present);
        assert_eq!(match_row(institution).note, ALREADY_PRESENT);
        assert!(!state.can_add());
        assert_eq!(state.request(), None);
    }

    // @req-4.7 @unit: with several VRs, none is picked until the user picks.
    #[test]
    fn a_match_with_several_vrs_waits_for_the_user_to_pick_one() {
        let dir = SessionDir::new("add-vr");
        let (workspace, ct) = opened(&dir);
        let mut state = state(&workspace, ct);
        state.set_query(&workspace, "(0028,0106)");
        assert_eq!(state.highlighted().unwrap().vr_text(), "US or SS");
        assert_eq!(state.vr(), None);
        assert!(!state.can_add());
        state.choose_vr("OB");
        assert_eq!(state.vr(), None);
        state.choose_vr("SS");
        assert!(state.can_add());
        assert_eq!(
            state.request(),
            Some(AddRequest::Standard {
                tag: 0x0028_0106,
                vr: "SS".to_owned()
            })
        );
        // A retired element is marked.
        state.set_query(&workspace, "(0008,0010)");
        assert_eq!(match_row(state.highlighted().unwrap()).note, RETIRED);
    }

    // @req-4.7 @unit: the private view's preview and errors.
    #[test]
    fn the_private_view_previews_the_reservation_or_says_why_not() {
        let dir = SessionDir::new("add-private");
        let (workspace, ct) = opened(&dir);
        let mut state = state(&workspace, ct);
        state.refuse("an earlier reason".to_owned());
        state.open_private(&workspace);
        assert!(state.private_view());
        // The small session's CT reserves no block: only *New creator*.
        assert_eq!(state.private_texts(), (String::new(), String::new()));
        assert_eq!(state.private_request(), None);
        state.set_creator(&workspace, "SIGIL TEST");
        state.set_group(&workspace, "0009");
        assert_eq!(
            state.private_texts(),
            (
                "Reserves (0009,0010) · adds (0009,1000)".to_owned(),
                String::new()
            )
        );
        assert_eq!(state.private_vr().as_deref(), Some("UN"));
        assert_eq!(
            state.private_request(),
            Some(AddRequest::Private {
                group: 0x0009,
                creator: "SIGIL TEST".to_owned(),
                vr: "UN".to_owned()
            })
        );
        let lo = all_vrs().iter().position(|vr| vr == "LO").unwrap();
        state.choose_private_vr(lo as i32);
        assert_eq!(state.private_vr().as_deref(), Some("LO"));

        state.set_group(&workspace, "0008");
        assert_eq!(
            state.private_texts().1,
            "Group 0008 is not a private group: use an odd group from 0009 to FFFD. Nothing \
             was added."
        );
        assert_eq!(state.private_request(), None);
        state.set_group(&workspace, "zz");
        assert_eq!(
            state.private_texts().1,
            "\"zz\" is not a group: type 4 hex digits, such as 0009."
        );
        // A refusal shows in the private view; Back shows the matches.
        state.set_group(&workspace, "9");
        state.refuse("refused".to_owned());
        assert_eq!(state.error(), "refused");
        state.back();
        assert!(!state.private_view());
        assert_eq!(state.error(), "an earlier reason");
    }

    #[test]
    fn a_creator_reserved_at_the_target_can_be_picked() {
        let dir = SessionDir::new("add-private-existing");
        let (mut workspace, ct) = opened(&dir);
        let target = workspace.add_target(ct, None).unwrap();
        workspace
            .add_private_element(&target, 0x0011, "ACME", "LO", sigiledit_model::Source::User)
            .unwrap();
        // Inside the shown item, or at the top level.
        let mut state = AddElementState::new();
        let selected = NodePath::top(Part::Body, 0, 0x0008_0005);
        state.open(workspace.add_target(ct, Some(&selected)).unwrap());
        state.open_private(&workspace);
        assert_eq!(
            state.private_texts().0,
            "Adds (0011,1001)",
            "the first creator is picked"
        );
        assert_eq!(
            state.private_request(),
            Some(AddRequest::Private {
                group: 0x0011,
                creator: "ACME".to_owned(),
                vr: "UN".to_owned()
            })
        );
        // *New creator* is after the reserved ones.
        state.choose_creator(&workspace, 1);
        assert_eq!(state.private_request(), None);
        state.choose_creator(&workspace, 5);
        assert_eq!(state.private_request(), None);
    }
}
