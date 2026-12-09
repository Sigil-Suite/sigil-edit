// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Find and replace* dialog (requirement 4.5; Find in all files page),
//! opened by Edit › Find and Replace… (Ctrl+H): what it shows and what the
//! user asks it to replace.
//!
//! [`ReplaceState`] holds the [`ReplaceQuery`]: the text to find, its
//! replacement, the match options *Aa*, *ab* and *.\** of Find in all files
//! and the *Private tags* pill, off by default. *Preview* asks the model
//! what replacing would do ([`Workspace::replace_plan`]): how many values in
//! how many files change, and which values cannot be stored and stay
//! unchanged, the first five by name. An invalid regular expression says
//! why, in the warn colour.
//!
//! The primary button, *Replace 4 values*, is enabled only once a preview
//! has run with something to change, and any change to a field or an
//! option clears the preview: nothing is replaced that was not previewed.
//! The session replaces with [`Workspace::find_replace`], as one command,
//! which works the plan out again from the files as they are. Nothing here
//! changes a file.

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{ReplacePlan, ReplaceQuery, Workspace};

use crate::bulk_edit::blocked_lines;
use crate::ui::{AppWindow, FindOption};

/// What the preview line says before *Preview*.
pub const BEFORE_PREVIEW: &str = "Preview to see how many values will change.";

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct ReplaceState {
    query: ReplaceQuery,
    /// What the last preview found, for the query as it is.
    plan: Option<ReplacePlan>,
    /// Why the last preview could not run.
    invalid: Option<String>,
    /// Why the last replace was refused.
    error: String,
}

impl ReplaceState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog with `find` as the text to find, nothing to replace
    /// it with, every option off and no preview.
    pub fn open(&mut self, find: &str) {
        *self = ReplaceState {
            query: ReplaceQuery {
                find: find.to_owned(),
                ..ReplaceQuery::default()
            },
            ..ReplaceState::default()
        };
    }

    /// The query, as the fields and options have it.
    pub fn query(&self) -> &ReplaceQuery {
        &self.query
    }

    /// What the last preview found, while nothing has changed since.
    pub fn plan(&self) -> Option<&ReplacePlan> {
        self.plan.as_ref()
    }

    /// Clears the preview and a refusal, after a change.
    fn changed(&mut self) {
        self.plan = None;
        self.invalid = None;
        self.error.clear();
    }

    /// The *Find* field now holds `text`.
    pub fn set_find(&mut self, text: &str) {
        if self.query.find != text {
            self.query.find = text.to_owned();
            self.changed();
        }
    }

    /// The *Replace with* field now holds `text`.
    pub fn set_replace(&mut self, text: &str) {
        if self.query.replace != text {
            self.query.replace = text.to_owned();
            self.changed();
        }
    }

    /// Turns a match option or *Private tags* on or off. The *Match in*
    /// pills of Find in all files are not the dialog's: it matches values.
    pub fn toggle(&mut self, option: FindOption) {
        let flag = match option {
            FindOption::MatchCase => &mut self.query.match_case,
            FindOption::WholeWord => &mut self.query.whole_word,
            FindOption::Regex => &mut self.query.regex,
            FindOption::PrivateTags => &mut self.query.private_tags,
            FindOption::TagNumbers | FindOption::Keywords | FindOption::Values => return,
        };
        *flag = !*flag;
        self.changed();
    }

    /// *Preview*: works out what replacing would do in `workspace`, changing
    /// nothing.
    pub fn preview(&mut self, workspace: &Workspace) {
        self.error.clear();
        match workspace.replace_plan(&self.query) {
            Ok(plan) => {
                self.plan = Some(plan);
                self.invalid = None;
            }
            Err(error) => {
                self.plan = None;
                self.invalid = Some(error.to_string());
            }
        }
    }

    /// What the preview line says: the counts, or why the expression is not
    /// valid, or what to do.
    pub fn preview_text(&self) -> String {
        if let Some(reason) = &self.invalid {
            return reason.clone();
        }
        match &self.plan {
            Some(_) if self.query.find.trim().is_empty() => "Type the text to find.".to_owned(),
            Some(plan) => plan.preview_text(),
            None => BEFORE_PREVIEW.to_owned(),
        }
    }

    /// The primary button's text: *Replace 4 values* once previewed,
    /// *Replace* before.
    pub fn primary_text(&self) -> String {
        match &self.plan {
            Some(plan) if plan.values() > 0 => {
                format!("Replace {}", count_text(plan.values(), "value", "values"))
            }
            _ => "Replace".to_owned(),
        }
    }

    /// Whether the primary button replaces: a preview ran, found something
    /// to change, and nothing changed since.
    pub fn can_confirm(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.values() > 0)
    }

    /// The replace was refused, for `reason`: the dialog stays open and says
    /// so, and the preview is cleared.
    pub fn refuse(&mut self, reason: String) {
        self.plan = None;
        self.error = reason;
    }

    /// Why the last replace was refused; empty when it was not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Gives the dialog's texts and buttons to the window.
    pub fn sync(&self, window: &AppWindow) {
        let query = &self.query;
        window.set_replace_find_text(query.find.clone().into());
        window.set_replace_replace_text(query.replace.clone().into());
        window.set_replace_match_case(query.match_case);
        window.set_replace_whole_word(query.whole_word);
        window.set_replace_regex(query.regex);
        window.set_replace_private_tags(query.private_tags);
        window.set_replace_preview(self.preview_text().into());
        window.set_replace_preview_warn(self.invalid.is_some());
        let blocked: Vec<SharedString> = match &self.plan {
            Some(plan) => blocked_lines(plan.blocked.iter().map(|b| b.text()))
                .into_iter()
                .map(SharedString::from)
                .collect(),
            None => Vec::new(),
        };
        window.set_replace_blocked(ModelRc::new(VecModel::from(blocked)));
        window.set_replace_primary_text(self.primary_text().into());
        window.set_replace_can_confirm(self.can_confirm());
        window.set_replace_error(self.error.clone().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::StdFs;

    fn opened(dir: &SessionDir) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        workspace
    }

    // @req-4.5 @unit: the primary button is disabled until a preview, and
    // any change clears the preview.
    #[test]
    fn replace_needs_a_preview_and_a_change_clears_it() {
        let dir = SessionDir::new("replace-state-preview");
        let workspace = opened(&dir);
        let mut state = ReplaceState::new();
        state.open("SYNTHETIC");
        assert_eq!(state.query().find, "SYNTHETIC");
        assert!(!state.query().private_tags);
        assert!(!state.can_confirm());
        assert_eq!(state.preview_text(), BEFORE_PREVIEW);
        assert_eq!(state.primary_text(), "Replace");

        state.set_replace("SITE");
        state.preview(&workspace);
        assert!(state.can_confirm());
        let values = state.plan().unwrap().values();
        assert!(values >= workspace.files().len());
        assert_eq!(state.primary_text(), format!("Replace {values} values"));
        assert_eq!(
            state.preview_text(),
            format!(
                "{values} values in {} files will change",
                workspace.files().len()
            )
        );
        // The same text again changes nothing.
        state.set_replace("SITE");
        assert!(state.can_confirm());

        // A field or an option changed: preview again.
        state.set_find("SYNTHETIC^");
        assert!(!state.can_confirm());
        assert_eq!(state.preview_text(), BEFORE_PREVIEW);
        state.preview(&workspace);
        assert!(state.can_confirm());
        state.toggle(FindOption::MatchCase);
        assert!(state.query().match_case);
        assert!(!state.can_confirm());
        state.preview(&workspace);
        state.set_replace("X");
        assert!(!state.can_confirm());
        state.preview(&workspace);
        state.toggle(FindOption::PrivateTags);
        assert!(state.query().private_tags);
        assert!(!state.can_confirm());
        // The Match in pills are not the dialog's.
        state.preview(&workspace);
        state.toggle(FindOption::Keywords);
        assert!(state.can_confirm());
    }

    // @req-4.5 @unit: an invalid expression says why, and nothing found
    // enables nothing.
    #[test]
    fn an_invalid_expression_says_why_and_nothing_found_enables_nothing() {
        let dir = SessionDir::new("replace-state-invalid");
        let workspace = opened(&dir);
        let mut state = ReplaceState::new();
        state.open("PTV_(");
        state.toggle(FindOption::Regex);
        state.preview(&workspace);
        assert!(!state.can_confirm());
        assert!(
            state
                .preview_text()
                .starts_with("Not a valid regular expression: ")
        );
        state.toggle(FindOption::Regex);
        state.preview(&workspace);
        assert_eq!(state.preview_text(), "No values will change");
        assert!(!state.can_confirm());
        state.set_find(" ");
        state.preview(&workspace);
        assert_eq!(state.preview_text(), "Type the text to find.");
        state.refuse("refused".to_owned());
        assert_eq!(state.error(), "refused");
        state.set_find("X");
        assert_eq!(state.error(), "");
    }
}
