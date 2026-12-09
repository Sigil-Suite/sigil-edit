// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Bulk edit* dialog (requirements 4.4 and 3.7; Find in all files
//! page), opened by Edit › Bulk Edit Selection…, *Edit N selected values…*
//! in Find in all files, and the patient tree's *Bulk Edit Series…*,
//! *Study…* and *Patient…*: what it shows and what the user asks it to set.
//!
//! [`BulkEditState`] holds the [`BulkScope`], the element typed (a tag or a
//! keyword, read by [`resolve_element`]) and the value, and the
//! [`BulkPlan`] the model works out from them
//! ([`Workspace::bulk_plan`]), again on every change. The session sets the
//! values with [`Workspace::bulk_edit`] as one command; nothing here
//! changes a file.
//!
//! - The title names the scope: *Bulk edit · CT-Sim · 3 files*.
//! - The *Element* field shows for a scope of files, not for Find results,
//!   whose elements are set whatever their tag. Under it is the element it
//!   names, or *No element named “…”*.
//! - The preview says what will change, which files lack the element and
//!   are skipped, and how many values cannot be stored and stay unchanged;
//!   the first five of those are listed with their reasons.
//! - The primary button names how many files (*Set in 3 files*) or, for
//!   Find results, values (*Set 5 values*) change. It is disabled while
//!   nothing would.

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{
    BulkPlan, BulkScope, ElementChoice, PatientTree, Workspace, resolve_element,
};

use crate::ui::AppWindow;

/// How many values that cannot be stored the dialog lists by name.
pub const BLOCKED_SHOWN: usize = 5;

/// The first [`BLOCKED_SHOWN`] of `lines`, then *and N more*.
pub fn blocked_lines(lines: impl ExactSizeIterator<Item = String>) -> Vec<String> {
    let total = lines.len();
    let mut shown: Vec<String> = lines.take(BLOCKED_SHOWN).collect();
    if total > BLOCKED_SHOWN {
        shown.push(format!("and {} more", total - BLOCKED_SHOWN));
    }
    shown
}

/// What the preview says while no element is named.
pub const NAME_AN_ELEMENT: &str = "Type the tag or keyword of the element to set.";

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct BulkEditState {
    scope: Option<BulkScope>,
    label: String,
    element_query: String,
    element: Option<ElementChoice>,
    value: String,
    plan: BulkPlan,
    error: String,
}

impl BulkEditState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on `scope`, of `workspace` as `tree` groups it: no
    /// element named and no value typed.
    pub fn open(&mut self, scope: BulkScope, workspace: &Workspace, tree: &PatientTree) {
        *self = BulkEditState {
            label: scope.label(tree),
            scope: Some(scope),
            ..BulkEditState::default()
        };
        self.replan(workspace, tree);
    }

    /// The scope the dialog acts on.
    pub fn scope(&self) -> Option<&BulkScope> {
        self.scope.as_ref()
    }

    /// The tag of the element named; `None` for Find results, or while the
    /// field names none.
    pub fn tag(&self) -> Option<u32> {
        if self.asks_element() {
            self.element.as_ref().map(|choice| choice.tag)
        } else {
            None
        }
    }

    /// The value typed.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// What setting the value would do now.
    pub fn plan(&self) -> &BulkPlan {
        &self.plan
    }

    /// The *Element* field now holds `text`.
    pub fn set_element(&mut self, text: &str, workspace: &Workspace, tree: &PatientTree) {
        self.element_query = text.to_owned();
        self.element = resolve_element(text);
        self.replan(workspace, tree);
    }

    /// The *Value* field now holds `text`.
    pub fn set_value(&mut self, text: &str, workspace: &Workspace, tree: &PatientTree) {
        self.value = text.to_owned();
        self.replan(workspace, tree);
    }

    /// Works the plan out again from the inputs; clears a refusal.
    fn replan(&mut self, workspace: &Workspace, tree: &PatientTree) {
        self.error.clear();
        self.plan = match &self.scope {
            Some(scope) if !self.asks_element() || self.element.is_some() => {
                workspace.bulk_plan(tree, scope, self.tag(), &self.value)
            }
            _ => BulkPlan::default(),
        };
    }

    /// Whether the dialog asks for an element: not for Find results.
    pub fn asks_element(&self) -> bool {
        !self.scope.as_ref().is_some_and(BulkScope::is_matches)
    }

    /// The title: *Bulk edit · ‹scope›*.
    pub fn title(&self) -> String {
        format!("Bulk edit · {}", self.label)
    }

    /// What the *Element* field names: *Institution Name (0008,0080)*, *No
    /// element named “…”*, or nothing while it is empty.
    pub fn element_text(&self) -> String {
        match &self.element {
            Some(choice) => choice.text(),
            None if self.element_query.trim().is_empty() => String::new(),
            None => format!("No element named “{}”", self.element_query.trim()),
        }
    }

    /// What the preview line says.
    pub fn preview(&self) -> String {
        if self.asks_element() && self.element.is_none() {
            NAME_AN_ELEMENT.to_owned()
        } else {
            self.plan.preview_text()
        }
    }

    /// The primary button's text: *Set in 3 files*, or for Find results
    /// *Set 5 values*.
    pub fn primary_text(&self) -> String {
        if self.asks_element() {
            format!("Set in {}", count_text(self.plan.files(), "file", "files"))
        } else {
            format!(
                "Set {}",
                count_text(self.plan.edits.len(), "value", "values")
            )
        }
    }

    /// Whether the primary button sets: something would change.
    pub fn can_confirm(&self) -> bool {
        self.scope.is_some() && !self.plan.edits.is_empty()
    }

    /// The set was refused, for `reason`: the dialog stays open and says
    /// so until the next change.
    pub fn refuse(&mut self, reason: String) {
        self.error = reason;
    }

    /// Why the last set was refused; empty when it was not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Gives the dialog's texts and buttons to the window.
    pub fn sync(&self, window: &AppWindow) {
        window.set_bulk_title(self.title().into());
        window.set_bulk_asks_element(self.asks_element());
        window.set_bulk_element_query(self.element_query.clone().into());
        window.set_bulk_element_text(self.element_text().into());
        window.set_bulk_element_found(self.element.is_some());
        window.set_bulk_value(self.value.clone().into());
        window.set_bulk_preview(self.preview().into());
        let blocked: Vec<SharedString> = blocked_lines(self.plan.blocked.iter().map(|b| b.text()))
            .into_iter()
            .map(SharedString::from)
            .collect();
        window.set_bulk_blocked(ModelRc::new(VecModel::from(blocked)));
        window.set_bulk_primary_text(self.primary_text().into());
        window.set_bulk_can_confirm(self.can_confirm());
        window.set_bulk_error(self.error.clone().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{FileId, NodePath, Part, StdFs, build_tree};

    /// The small session opened from `dir`, and its tree.
    fn opened(dir: &SessionDir) -> (Workspace, PatientTree) {
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        let tree = build_tree(&workspace);
        (workspace, tree)
    }

    fn ct_series(tree: &PatientTree) -> BulkScope {
        let series = tree.series().find(|s| s.name == "CT-Sim").unwrap();
        BulkScope::Series(series.key.clone())
    }

    // @req-4.4 @unit: the element field names the element; the button
    // counts the files and is disabled while nothing would change.
    #[test]
    fn a_scope_of_files_asks_for_the_element_and_counts_files() {
        let dir = SessionDir::new("bulk-state-files");
        let (workspace, tree) = opened(&dir);
        let mut state = BulkEditState::new();
        state.open(ct_series(&tree), &workspace, &tree);
        assert!(state.asks_element());
        assert_eq!(state.title(), "Bulk edit · CT-Sim · 3 files");
        assert_eq!(state.element_text(), "");
        assert_eq!(state.preview(), NAME_AN_ELEMENT);
        assert_eq!(state.primary_text(), "Set in 0 files");
        assert!(!state.can_confirm());

        state.set_element("Institution", &workspace, &tree);
        assert_eq!(state.element_text(), "No element named “Institution”");
        assert_eq!(state.tag(), None);
        assert!(!state.can_confirm());
        state.set_element("institutionname", &workspace, &tree);
        assert_eq!(state.element_text(), "Institution Name (0008,0080)");
        assert_eq!(state.tag(), Some(0x0008_0080));
        // Empty is a value too, valid for Institution Name.
        assert!(state.can_confirm());
        state.set_value("TEST SITE", &workspace, &tree);
        assert_eq!(state.primary_text(), "Set in 3 files");
        assert!(state.can_confirm());
        assert_eq!(
            state.preview(),
            "Sets Institution Name to “TEST SITE” in 3 files"
        );
        // A value every file already has changes nothing.
        state.set_value("SYNTHETIC", &workspace, &tree);
        assert!(!state.can_confirm());
        assert_eq!(state.primary_text(), "Set in 0 files");
    }

    // @req-3.7 @unit: Find results ask for no element and count values.
    #[test]
    fn find_results_ask_for_no_element_and_count_values() {
        let dir = SessionDir::new("bulk-state-matches");
        let (workspace, tree) = opened(&dir);
        let files: Vec<FileId> = workspace.files().iter().map(|f| f.id).take(2).collect();
        let index = |id: FileId| {
            workspace
                .get(id)
                .unwrap()
                .file
                .body
                .elements
                .iter()
                .position(|e| e.tag == 0x0008_0080)
                .unwrap()
        };
        let scope = BulkScope::Matches(
            files
                .iter()
                .map(|&id| (id, NodePath::top(Part::Body, index(id), 0x0008_0080)))
                .collect(),
        );
        let mut state = BulkEditState::new();
        state.open(scope, &workspace, &tree);
        assert!(!state.asks_element());
        assert_eq!(state.title(), "Bulk edit · 2 selected elements");
        assert_eq!(state.tag(), None);
        state.set_value("TEST SITE", &workspace, &tree);
        assert_eq!(state.primary_text(), "Set 2 values");
        assert!(state.can_confirm());
        assert_eq!(state.preview(), "Sets 2 values to “TEST SITE” in 2 files");
    }

    // @req-4.4 @req-8.4 @unit: values that cannot be stored are listed, the
    // first five by name; a refusal shows until the next change.
    #[test]
    fn blocked_values_are_listed_and_a_refusal_shows_until_the_next_change() {
        let dir = SessionDir::new("bulk-state-blocked");
        let (workspace, tree) = opened(&dir);
        let mut state = BulkEditState::new();
        let all: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        state.open(BulkScope::Files(all.clone()), &workspace, &tree);
        state.set_element("SeriesNumber", &workspace, &tree);
        state.set_value("abc", &workspace, &tree);
        assert!(!state.can_confirm());
        assert_eq!(state.plan().blocked.len(), all.len());
        let lines = blocked_lines(state.plan().blocked.iter().map(|b| b.text()));
        assert_eq!(lines.len(), BLOCKED_SHOWN + 1);
        assert_eq!(
            lines.last().unwrap(),
            &format!("and {} more", all.len() - BLOCKED_SHOWN)
        );
        assert!(lines[0].contains("Series Number: "), "{}", lines[0]);
        state.refuse("refused".to_owned());
        assert_eq!(state.error(), "refused");
        state.set_value("7", &workspace, &tree);
        assert_eq!(state.error(), "");
        assert!(state.can_confirm());
        assert_eq!(
            blocked_lines(Vec::<String>::new().into_iter()),
            Vec::<String>::new()
        );
    }
}
