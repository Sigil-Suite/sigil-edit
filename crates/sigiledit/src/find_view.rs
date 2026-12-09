// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Find in all files view (requirement 3.7): the query, what it found,
//! how the matches are filtered and grouped, which groups are open and
//! which matches are selected, drawn into models the window's lists show.
//!
//! - **Searching.** Enter searches every open file with
//!   [`sigiledit_model::find::search`]. A new search clears the selection
//!   and the open groups, and a new text clears the filters too. Once a
//!   search has run, the *Match in* pills, the match options, files opened
//!   and a private dictionary loaded run it again, and the selection and
//!   open groups are kept for the matches still found.
//! - **Grouping and filtering** keep the selection. Actions use the
//!   selected matches that show.
//! - **Selecting.** Ticking a group selects all of its matches; ticking a
//!   file beneath it selects that file's matches in the group, or under
//!   *File* grouping, the one match.
//!
//! Nothing here changes a file or adds a pending change. The models are set
//! on the window once and refilled in place.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::time::Duration;

use slint::{ModelRc, VecModel};

use sigiledit_model::find::{
    self, FilterGroup, Filters, FindQuery, FindResults, Group, GroupBy, Match,
};
use sigiledit_model::text::group_thousands;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{BulkScope, EditSource, FileId, NodePath, PatientTree, SeriesKey, Workspace};

use crate::ui::{
    AppWindow, FindFilterKind, FindFilterOption, FindGroupBy, FindOption, FindRow, FindRowKind,
};

/// The file name *Export CSV* suggests.
pub const CSV_FILE_NAME: &str = "find-results.csv";

/// What the results area says before a search.
pub const BEFORE_SEARCH: &str = "Type text and press Enter to search all open files";

/// The status bar's hint while the view is shown.
pub const HINT: &str = "Double-click a file to open it in the tag tree";

/// What a results row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// The group at this index.
    Group(usize),
    /// The child at the second index of the group at the first.
    Child(usize, usize),
}

/// A group, known across searches and grouping changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum GroupKey {
    Value(String),
    Series(SeriesKey),
    File(FileId),
}

/// The view's state.
pub struct FindState {
    query: FindQuery,
    /// What the last search found; `None` before a search or after an
    /// invalid regular expression.
    results: Option<FindResults>,
    /// Why the last search could not run.
    error: Option<String>,
    /// How long the last search took, where it can be measured.
    elapsed: Option<Duration>,
    filters: Filters,
    group_by: GroupBy,
    open: HashSet<GroupKey>,
    /// The selected matches, indexes into the results.
    selected: BTreeSet<usize>,
    /// The matches that show, in order.
    visible: Vec<usize>,
    groups: Vec<Group>,
    entries: Vec<Entry>,
    rows: Rc<VecModel<FindRow>>,
    filter_rows: Rc<VecModel<FindFilterOption>>,
}

impl Default for FindState {
    fn default() -> Self {
        FindState {
            query: FindQuery::default(),
            results: None,
            error: None,
            elapsed: None,
            filters: Filters::new(),
            group_by: GroupBy::default(),
            open: HashSet::new(),
            selected: BTreeSet::new(),
            visible: Vec::new(),
            groups: Vec::new(),
            entries: Vec::new(),
            rows: Rc::new(VecModel::default()),
            filter_rows: Rc::new(VecModel::default()),
        }
    }
}

impl FindState {
    /// No search yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The results rows on screen, for the window. The same model for the
    /// life of the state.
    pub fn rows_model(&self) -> ModelRc<FindRow> {
        ModelRc::from(self.rows.clone())
    }

    /// The filter panel's rows, for the window. The same model for the life
    /// of the state.
    pub fn filters_model(&self) -> ModelRc<FindFilterOption> {
        ModelRc::from(self.filter_rows.clone())
    }

    /// The query, its pills and options.
    pub fn query(&self) -> &FindQuery {
        &self.query
    }

    /// What the last search found.
    pub fn results(&self) -> Option<&FindResults> {
        self.results.as_ref()
    }

    /// How the results are grouped.
    pub fn group_by(&self) -> GroupBy {
        self.group_by
    }

    /// Whether a search has run, found something or not.
    fn searched(&self) -> bool {
        self.results.is_some() || self.error.is_some()
    }

    /// Enter in the search field: searches every open file for `text`. The
    /// selection and open groups are cleared, and the filters too when the
    /// text is new.
    pub fn search(
        &mut self,
        workspace: &Workspace,
        tree: &PatientTree,
        edits: &dyn EditSource,
        text: &str,
    ) {
        if text != self.query.text {
            self.filters.clear();
        }
        self.query.text = text.to_owned();
        self.selected.clear();
        self.open.clear();
        self.run(workspace, tree, edits);
    }

    /// Runs the search again, if one has run, over the files open now: after
    /// a pill or option changed, files were opened or a private dictionary
    /// loaded. The matches still found stay selected, and the groups open.
    pub fn rerun(&mut self, workspace: &Workspace, tree: &PatientTree, edits: &dyn EditSource) {
        if !self.searched() {
            self.refresh();
            return;
        }
        let selected: HashSet<(FileId, NodePath)> = self
            .results
            .as_ref()
            .map(|results| {
                self.selected
                    .iter()
                    .filter_map(|&i| results.matches.get(i))
                    .map(|m| (m.file, m.path.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.run(workspace, tree, edits);
        if let Some(results) = &self.results {
            self.selected = results
                .matches
                .iter()
                .enumerate()
                .filter(|(_, m)| selected.contains(&(m.file, m.path.clone())))
                .map(|(i, _)| i)
                .collect();
        }
        self.refresh();
    }

    /// Searches for the query as it is now.
    fn run(&mut self, workspace: &Workspace, tree: &PatientTree, edits: &dyn EditSource) {
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();
        let found = find::search(workspace, tree, &self.query, edits);
        #[cfg(not(target_arch = "wasm32"))]
        let elapsed = Some(start.elapsed());
        #[cfg(target_arch = "wasm32")]
        let elapsed = None;
        match found {
            Ok(results) => {
                self.results = Some(results);
                self.error = None;
                self.elapsed = elapsed;
            }
            Err(error) => {
                self.results = None;
                self.error = Some(error.to_string());
                self.elapsed = None;
                self.selected.clear();
            }
        }
        self.refresh();
    }

    /// Turns a *Match in* pill or a match option on or off, and runs the
    /// search again if one has run.
    pub fn toggle_option(
        &mut self,
        option: FindOption,
        workspace: &Workspace,
        tree: &PatientTree,
        edits: &dyn EditSource,
    ) {
        let flag = match option {
            FindOption::TagNumbers => &mut self.query.tag_numbers,
            FindOption::Keywords => &mut self.query.keywords,
            FindOption::Values => &mut self.query.values,
            FindOption::PrivateTags => &mut self.query.private_tags,
            FindOption::MatchCase => &mut self.query.match_case,
            FindOption::WholeWord => &mut self.query.whole_word,
            FindOption::Regex => &mut self.query.regex,
        };
        *flag = !*flag;
        self.rerun(workspace, tree, edits);
    }

    /// Groups the results `by`. The selection stays.
    pub fn set_group_by(&mut self, by: GroupBy) {
        if by != self.group_by {
            self.group_by = by;
            self.open.clear();
            self.refresh();
        }
    }

    /// Ticks or unticks option `index` of filter group `group` (0 modality,
    /// 1 study, 2 VR, 3 state). The selection stays.
    pub fn toggle_filter(&mut self, group: usize, index: usize) {
        let (Some(results), Some(&group)) = (&self.results, FilterGroup::ALL.get(group)) else {
            return;
        };
        self.filters.toggle(results, group, index);
        self.refresh();
    }

    /// *Clear filters*.
    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.refresh();
    }

    /// The members of row `index`.
    fn members(&self, index: usize) -> Option<&[usize]> {
        match *self.entries.get(index)? {
            Entry::Group(g) => Some(&self.groups[g].members),
            Entry::Child(g, c) => Some(&self.groups[g].children[c].members),
        }
    }

    /// Ticks or unticks row `index`: selects all of its matches, or
    /// deselects them when they all were selected.
    pub fn check(&mut self, index: usize) {
        let Some(members) = self.members(index).map(<[usize]>::to_vec) else {
            return;
        };
        if members.iter().all(|i| self.selected.contains(i)) {
            for i in &members {
                self.selected.remove(i);
            }
        } else {
            self.selected.extend(members);
        }
        self.refresh();
    }

    /// The caret of row `index`: opens or closes its group.
    pub fn caret(&mut self, index: usize) {
        let Some(Entry::Group(g)) = self.entries.get(index).copied() else {
            return;
        };
        let key = self.group_key(&self.groups[g]);
        if !self.open.remove(&key) {
            self.open.insert(key);
        }
        self.refresh();
    }

    /// The match a double-click on row `index` opens: a file row's first
    /// match in its group, or one match. `None` for a value or series
    /// group, which is not one file.
    pub fn target(&self, index: usize) -> Option<(FileId, NodePath)> {
        let results = self.results.as_ref()?;
        let first = match (*self.entries.get(index)?, self.group_by) {
            (Entry::Child(g, c), _) => *self.groups[g].children[c].members.first()?,
            (Entry::Group(g), GroupBy::File) => *self.groups[g].members.first()?,
            (Entry::Group(_), _) => return None,
        };
        let m = results.matches.get(first)?;
        Some((m.file, m.path.clone()))
    }

    /// The selected matches that show, in order.
    pub fn selected_visible(&self) -> Vec<usize> {
        self.visible
            .iter()
            .copied()
            .filter(|i| self.selected.contains(i))
            .collect()
    }

    /// Whether *Export CSV* and *Select in tree* can act: a match that
    /// shows is selected.
    pub fn can_act(&self) -> bool {
        self.visible.iter().any(|i| self.selected.contains(i))
    }

    /// What *Select in tree* selects: the files of the selected matches
    /// that show, and the first of those matches, to reveal in the tag
    /// table.
    pub fn select_targets(&self) -> Option<(BTreeSet<FileId>, (FileId, NodePath))> {
        let results = self.results.as_ref()?;
        let selected: Vec<&Match> = self
            .selected_visible()
            .into_iter()
            .filter_map(|i| results.matches.get(i))
            .collect();
        let first = selected.first()?;
        let files = selected.iter().map(|m| m.file).collect();
        Some((files, (first.file, first.path.clone())))
    }

    /// What *Edit N selected values…* and Edit › Bulk Edit Selection… act
    /// on: the elements of the selected matches that show, each in its
    /// file. `None` when none is selected.
    pub fn bulk_scope(&self) -> Option<BulkScope> {
        let results = self.results.as_ref()?;
        let matches: Vec<(FileId, NodePath)> = self
            .selected_visible()
            .into_iter()
            .filter_map(|i| results.matches.get(i))
            .map(|m| (m.file, m.path.clone()))
            .collect();
        (!matches.is_empty()).then_some(BulkScope::Matches(matches))
    }

    /// The selected matches that show, as CSV (see
    /// [`sigiledit_model::find::export::csv`]).
    pub fn csv(&self, workspace: &Workspace) -> String {
        match &self.results {
            Some(results) => find::export::csv(workspace, results, &self.selected_visible()),
            None => String::new(),
        }
    }

    /// The key of `group` under the grouping now.
    fn group_key(&self, group: &Group) -> GroupKey {
        let first = group
            .members
            .first()
            .and_then(|&i| self.results.as_ref()?.matches.get(i));
        match (self.group_by, first) {
            (GroupBy::Series, Some(m)) => GroupKey::Series(
                self.results
                    .as_ref()
                    .and_then(|r| r.facts(m.file))
                    .map(|f| f.series.clone())
                    .unwrap_or_else(|| SeriesKey {
                        patient: sigiledit_model::PatientKey::NoPatientId,
                        study_uid: String::new(),
                        series_uid: String::new(),
                    }),
            ),
            (GroupBy::File, Some(m)) => GroupKey::File(m.file),
            _ => GroupKey::Value(group.label.clone()),
        }
    }

    /// Filters, groups and lists the rows again.
    fn refresh(&mut self) {
        let Some(results) = &self.results else {
            self.visible.clear();
            self.groups.clear();
            self.entries.clear();
            self.rows.set_vec(Vec::new());
            self.filter_rows.set_vec(Vec::new());
            return;
        };
        self.visible = self.filters.visible(results);
        self.groups = find::groups(results, &self.visible, self.group_by);
        let checked = |members: &[usize]| {
            !members.is_empty() && members.iter().all(|i| self.selected.contains(i))
        };
        let mut entries = Vec::new();
        let mut rows = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            let open = self.open.contains(&self.group_key(group));
            entries.push(Entry::Group(g));
            rows.push(FindRow {
                index: rows.len() as i32,
                kind: FindRowKind::Group,
                checked: checked(&group.members),
                open,
                value: group.label.as_str().into(),
                files: group_thousands(group.files).into(),
                modality: group.modality.as_str().into(),
                series: group.series.as_str().into(),
                pending: group.pending,
            });
            if !open {
                continue;
            }
            for (c, child) in group.children.iter().enumerate() {
                entries.push(Entry::Child(g, c));
                rows.push(FindRow {
                    index: rows.len() as i32,
                    kind: FindRowKind::Child,
                    checked: checked(&child.members),
                    open: false,
                    value: child.label.as_str().into(),
                    files: "".into(),
                    modality: "".into(),
                    series: child.detail.as_str().into(),
                    pending: child.pending,
                });
            }
        }
        self.entries = entries;
        self.rows.set_vec(rows);

        let options = self.filters.options(results);
        let mut filter_rows = Vec::new();
        for (g, group) in FilterGroup::ALL.into_iter().enumerate() {
            filter_rows.push(FindFilterOption {
                kind: FindFilterKind::Heading,
                group: g as i32,
                index: -1,
                label: group.heading().into(),
                count: "".into(),
                ticked: false,
            });
            for (i, option) in options.group(group).iter().enumerate() {
                filter_rows.push(FindFilterOption {
                    kind: FindFilterKind::Option,
                    group: g as i32,
                    index: i as i32,
                    label: option.label.as_str().into(),
                    count: group_thousands(option.count).into(),
                    ticked: option.ticked,
                });
            }
        }
        self.filter_rows.set_vec(filter_rows);
    }

    /// What the results area says in place of the table: before a search,
    /// the reason a regular expression is invalid, or that nothing matched;
    /// empty when there are matches.
    pub fn message(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        match &self.results {
            None => BEFORE_SEARCH.to_owned(),
            Some(_) if self.query.text.trim().is_empty() => BEFORE_SEARCH.to_owned(),
            Some(results) if results.matches.is_empty() => {
                format!("No matches for “{}”", self.query.text.trim())
            }
            Some(_) => String::new(),
        }
    }

    /// The primary button's text: *Edit N selected values…*, N being the
    /// distinct values among the selected matches that show.
    pub fn edit_label(&self) -> String {
        let values: BTreeSet<&str> = match &self.results {
            Some(results) => self
                .selected_visible()
                .into_iter()
                .filter_map(|i| results.matches.get(i))
                .map(|m| m.value.as_str())
                .collect(),
            None => BTreeSet::new(),
        };
        format!(
            "Edit {}…",
            count_text(values.len(), "selected value", "selected values")
        )
    }

    /// Sets everything the view and the status bar show, but the models,
    /// which are refilled in place. `can_write` says whether files can be
    /// written here (not in the web build).
    pub fn sync(&self, window: &AppWindow, can_write: bool) {
        let query = &self.query;
        window.set_find_tag_numbers(query.tag_numbers);
        window.set_find_keywords(query.keywords);
        window.set_find_values(query.values);
        window.set_find_private_tags(query.private_tags);
        window.set_find_match_case(query.match_case);
        window.set_find_whole_word(query.whole_word);
        window.set_find_regex(query.regex);
        window.set_find_group_by(match self.group_by {
            GroupBy::Value => FindGroupBy::Value,
            GroupBy::Series => FindGroupBy::Series,
            GroupBy::File => FindGroupBy::File,
        });
        let message = self.message();
        window.set_find_message_warn(self.error.is_some());
        window.set_find_message(message.as_str().into());
        match &self.results {
            Some(results) if message.is_empty() => {
                let summary = find::summary(results, &self.visible);
                window.set_find_summary_lead(summary.lead.into());
                window.set_find_summary_counts(summary.counts.into());
            }
            _ => {
                window.set_find_summary_lead("".into());
                window.set_find_summary_counts("".into());
            }
        }
        match &self.results {
            Some(results) => {
                window.set_find_status(find::status_text(results, self.elapsed).into());
                window.set_find_pending(find::pending_text(results).into());
            }
            None => {
                window.set_find_status("".into());
                window.set_find_pending("".into());
            }
        }
        window.set_find_edit_label(self.edit_label().into());
        let can_act = self.can_act();
        window.set_find_can_select(can_act);
        window.set_find_can_edit(can_act);
        window.set_find_can_export(can_act && can_write);
    }
}

/// `by` in the model's terms.
pub fn group_by(by: FindGroupBy) -> GroupBy {
    match by {
        FindGroupBy::Value => GroupBy::Value,
        FindGroupBy::Series => GroupBy::Series,
        FindGroupBy::File => GroupBy::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::test_support::{FakePicker, SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use i_slint_backend_testing::ElementHandle;
    use i_slint_core::items::AccessibleRole;
    use sigiledit_dicom::DicomFile;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, Model, SharedString};

    /// Presses and releases `text`, one key.
    fn press(window: &AppWindow, text: SharedString) {
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
    }

    /// Presses Control (Cmd on macOS), Shift and `key` together.
    fn press_ctrl_shift(window: &AppWindow, key: char) {
        let modifiers = [Key::Control, Key::Shift].map(SharedString::from);
        for modifier in &modifiers {
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: modifier.clone(),
            });
        }
        press(window, key.to_string().into());
        for modifier in modifiers.into_iter().rev() {
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: modifier });
        }
        slint::platform::update_timers_and_animations();
    }

    /// The button labelled `label`.
    fn button(window: &AppWindow, label: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(window, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("a button labelled {label:?}"))
    }

    fn click(window: &AppWindow, label: &str) {
        button(window, label).mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    /// Types `text` in the search field and presses Enter.
    fn search(window: &AppWindow, text: &str) {
        let field = find(window, "Search all open files");
        field.mock_single_click(PointerEventButton::Left);
        let length = field.accessible_value().unwrap_or_default().chars().count();
        for _ in 0..length {
            press(window, Key::Backspace.into());
        }
        for c in text.chars() {
            press(window, c.to_string().into());
        }
        press(window, Key::Return.into());
    }

    fn rows(window: &AppWindow) -> Vec<FindRow> {
        window.get_find_rows().iter().collect()
    }

    /// The small session, opened, with Find in all files shown.
    fn opened(test: &str, picker: Rc<FakePicker>) -> (SessionDir, Session) {
        let dir = SessionDir::new(test);
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        press_ctrl_shift(session.window(), 'f');
        (dir, session)
    }

    fn files(session: &Session) -> Vec<DicomFile> {
        session
            .workspace()
            .files()
            .iter()
            .map(|f| f.file.clone())
            .collect()
    }

    #[test]
    fn ctrl_shift_f_shows_the_view_in_place_of_the_panels_and_back_returns() {
        let session = open_session(Rc::default());
        let window = session.window();
        assert!(exists(window, "Tag panel"));
        assert!(!exists(window, "Search all open files"));
        press_ctrl_shift(window, 'f');
        assert!(session.main_view_is_find());
        for label in [
            "Search all open files",
            "Filters",
            "Search results",
            "Match options",
        ] {
            assert!(exists(window, label), "{label}");
        }
        for label in ["Tag panel", "Patient panel", "Inspector", "Search tags"] {
            assert!(!exists(window, label), "{label} is hidden");
        }
        // Before a search, the view says what to do; the status bar has the
        // hint.
        assert!(exists(window, BEFORE_SEARCH));
        click(window, "← Tags");
        assert!(!session.main_view_is_find());
        assert!(exists(window, "Tag panel"));
        assert!(!exists(window, "Search all open files"));
    }

    #[test]
    fn the_menu_item_opens_the_view_and_focuses_its_field() {
        let session = open_session(Rc::default());
        let window = session.window();
        slint::platform::update_timers_and_animations();
        find(window, "Edit").mock_single_click(PointerEventButton::Left);
        find(window, "Find in All Files…").mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
        assert!(session.main_view_is_find());
        press(window, "x".into());
        assert_eq!(
            find(window, "Search all open files")
                .accessible_value()
                .as_deref(),
            Some("x")
        );
    }

    #[test]
    fn a_search_lists_value_groups_that_open_to_their_files() {
        let (_dir, session) = opened("find-groups", Rc::default());
        let window = session.window();
        search(window, "PatientName");
        let groups = rows(window);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].value, "SYNTHETIC^CORPUS");
        assert_eq!(groups[0].files, "10");
        assert!(!groups[0].open);
        assert_eq!(window.get_find_summary_lead(), "(0010,0010) Patient's Name");
        assert_eq!(
            window.get_find_summary_counts(),
            "10 matches in 10 files · 1 distinct value"
        );
        assert!(
            window
                .get_find_status()
                .starts_with("Searched 10 files across 1 patient")
        );
        assert_eq!(window.get_find_pending(), "");
        click(window, "Expand SYNTHETIC^CORPUS");
        let open = rows(window);
        assert_eq!(open.len(), 11);
        assert!(open[0].open);
        assert_eq!(open[1].kind, FindRowKind::Child);
        assert_eq!(open[1].value, "ct-001.dcm");
        assert_eq!(open[1].series, "instance 1 of 3");
        click(window, "Collapse SYNTHETIC^CORPUS");
        assert_eq!(rows(window).len(), 1);
    }

    #[test]
    fn pills_and_options_run_the_search_again() {
        let (_dir, session) = opened("find-pills", Rc::default());
        let window = session.window();
        // Every pill but Private tags is on, and no option.
        for pill in ["Tag numbers", "Keywords", "Values"] {
            assert_eq!(
                button(window, pill).accessible_checked(),
                Some(true),
                "{pill}"
            );
        }
        assert_eq!(
            button(window, "Private tags").accessible_checked(),
            Some(false)
        );
        for option in ["Match case", "Whole word", "Regular expression"] {
            assert_eq!(button(window, option).accessible_checked(), Some(false));
        }
        search(window, "ptv");
        let count = |session: &Session| session.find_results().unwrap().matches.len();
        // The ROI Name and the RT ROI Interpreted Type.
        assert_eq!(count(&session), 2);
        click(window, "Match case");
        assert!(window.get_find_match_case());
        assert_eq!(count(&session), 0);
        assert!(exists(window, "No matches for “ptv”"));
        click(window, "Match case");
        click(window, "Values");
        assert!(!window.get_find_values());
        assert_eq!(count(&session), 0);
        click(window, "Values");
        click(window, "Whole word");
        assert_eq!(count(&session), 2);
        click(window, "Regular expression");
        search(window, "^p.v$");
        assert_eq!(count(&session), 2);
        search(window, "PTV_(");
        assert!(session.find_results().is_none());
        assert!(window.get_find_message_warn());
        assert!(
            window
                .get_find_message()
                .starts_with("Not a valid regular expression: ")
        );
        assert_eq!(window.get_find_rows().row_count(), 0);
    }

    #[test]
    fn one_grouping_is_always_chosen_value_first() {
        let (_dir, session) = opened("find-group-by", Rc::default());
        let window = session.window();
        search(window, "SeriesDescription");
        assert_eq!(window.get_find_group_by(), FindGroupBy::Value);
        assert_eq!(button(window, "Value").accessible_checked(), Some(true));
        click(window, "Series");
        assert_eq!(window.get_find_group_by(), FindGroupBy::Series);
        click(window, "Series");
        assert_eq!(window.get_find_group_by(), FindGroupBy::Series);
        let checked: Vec<bool> = ["Value", "Series", "File"]
            .iter()
            .map(|s| button(window, s).accessible_checked() == Some(true))
            .collect();
        assert_eq!(checked, [false, true, false]);
        assert_eq!(rows(window)[0].series, "SYN1 · CT-Sim");
        click(window, "File");
        assert_eq!(rows(window)[0].value, "ct-001.dcm");
    }

    #[test]
    fn filters_count_their_matches_and_clear_filters_resets_them() {
        let (_dir, session) = opened("find-filters", Rc::default());
        let window = session.window();
        search(window, "SeriesInstanceUID");
        let filters: Vec<FindFilterOption> = window.get_find_filters().iter().collect();
        let headings: Vec<String> = filters
            .iter()
            .filter(|f| f.kind == FindFilterKind::Heading)
            .map(|f| f.label.to_string())
            .collect();
        assert_eq!(headings, ["MODALITY", "STUDY", "VALUE TYPE (VR)", "STATE"]);
        let ct = filters.iter().find(|f| f.label == "CT").unwrap();
        assert_eq!((ct.count.as_str(), ct.ticked), ("7", true));
        assert!(filters.iter().any(|f| f.label == "Other VRs"));
        let only_edited = filters.iter().find(|f| f.label == "Only edited").unwrap();
        assert!(!only_edited.ticked);
        // Untick CT.
        let element = ElementHandle::find_by_accessible_label(window, "CT")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
            .unwrap();
        element.mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
        assert!(
            window
                .get_find_summary_counts()
                .contains("(filtered from 11)")
        );
        click(window, "Clear filters");
        assert!(!window.get_find_summary_counts().contains("filtered from"));
    }

    #[test]
    fn actions_and_bulk_edit_need_a_selection() {
        let (_dir, session) = opened("find-actions", Rc::default());
        let window = session.window();
        search(window, "SeriesDescription");
        assert!(!window.get_find_can_export());
        assert!(!window.get_find_can_select());
        assert_eq!(
            button(window, "Export CSV").accessible_enabled(),
            Some(false)
        );
        assert_eq!(
            button(window, "Select in tree").accessible_enabled(),
            Some(false)
        );
        let edit = button(window, "Edit 0 selected values…");
        assert_eq!(edit.accessible_enabled(), Some(false));
        assert!(!window.get_find_can_edit());
        // Tick two value groups. The rows are built again after each.
        let tick = |row: usize| {
            let boxes: Vec<ElementHandle> =
                ElementHandle::find_by_accessible_label(window, "Select value").collect();
            assert_eq!(boxes.len(), 3);
            boxes[row].mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
        };
        tick(0);
        tick(1);
        assert!(window.get_find_can_export() && window.get_find_can_select());
        assert!(window.get_find_can_edit());
        let edit = button(window, "Edit 2 selected values…");
        assert_eq!(edit.accessible_enabled(), Some(true));
        assert!(rows(window)[0].checked);
        // Unticking a group deselects its matches.
        tick(0);
        assert_eq!(window.get_find_edit_label(), "Edit 1 selected value…");
    }

    #[test]
    fn ticking_a_file_selects_its_matches_in_the_group() {
        let (_dir, session) = opened("find-child", Rc::default());
        let window = session.window();
        search(window, "PatientName");
        click(window, "Expand SYNTHETIC^CORPUS");
        window.invoke_find_row_checked(2);
        slint::platform::update_timers_and_animations();
        let all = rows(window);
        assert!(!all[0].checked && !all[1].checked && all[2].checked);
        // Ticking the group selects every file; again, none.
        window.invoke_find_row_checked(0);
        assert!(rows(window).iter().all(|r| r.checked));
        window.invoke_find_row_checked(0);
        assert!(rows(window).iter().all(|r| !r.checked));
    }

    #[test]
    fn searching_grouping_and_filtering_change_no_file() {
        let (_dir, session) = opened("find-no-change", Rc::default());
        let window = session.window();
        let before = files(&session);
        search(window, "PTV");
        click(window, "Private tags");
        click(window, "Series");
        click(window, "File");
        window.invoke_find_filter_toggled(3, 2);
        window.invoke_find_row_checked(0);
        click(window, "Clear filters");
        assert_eq!(files(&session), before);
    }

    #[test]
    fn the_view_fits_the_minimum_window_in_both_themes() {
        let (_dir, session) = opened("find-fit", Rc::default());
        let window = session.window();
        search(window, "PatientName");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            let filters = find(window, "Filters");
            let results = find(window, "Search results");
            assert_eq!(filters.size().width, 260.0);
            assert!(results.size().width >= 420.0, "{}", results.size().width);
            let right = results.absolute_position().x + results.size().width;
            assert!(right <= 1024.0 + 0.5, "{right}");
            // Nothing wraps: the search row and the options row each keep
            // their controls on one line.
            let field = find(window, "Search all open files");
            let options = find(window, "Match options");
            assert!((field.absolute_position().y - options.absolute_position().y).abs() < 8.0);
            let tags = button(window, "Tag numbers");
            let group = find(window, "Group results");
            assert!((tags.absolute_position().y - group.absolute_position().y).abs() < 8.0);
            assert!(group.absolute_position().x + group.size().width <= 1024.0);
        }
    }

    #[test]
    fn export_csv_writes_the_selected_results_where_the_user_picks() {
        let out = SessionDir::empty("find-csv-out");
        let picker = Rc::new(FakePicker {
            csv: Some(out.path("results.csv")),
            ..FakePicker::default()
        });
        let (_dir, session) = opened("find-csv", picker.clone());
        let window = session.window();
        search(window, "PatientName");
        // Nothing selected: nothing to export, the picker is not asked.
        window.invoke_find_export_csv();
        assert_eq!(picker.calls.get(), 0);
        window.invoke_find_row_checked(0);
        click(window, "Export CSV");
        assert_eq!(picker.calls.get(), 1);
        let text = std::fs::read_to_string(out.path("results.csv")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "File,Tag,Keyword,Value");
        assert_eq!(lines.len(), 11);
        assert!(
            lines[1].ends_with(",\"(0010,0010)\",PatientName,SYNTHETIC^CORPUS"),
            "{text}"
        );
    }

    #[test]
    fn a_csv_that_cannot_be_written_is_reported() {
        let picker = Rc::new(FakePicker {
            csv: Some(std::path::PathBuf::from("/nonexistent-folder/out.csv")),
            ..FakePicker::default()
        });
        let (_dir, session) = opened("find-csv-error", picker);
        let window = session.window();
        search(window, "PatientName");
        window.invoke_find_row_checked(0);
        window.invoke_find_export_csv();
        assert_eq!(window.get_dictionary_error_title(), "CSV not exported");
        assert!(window.get_dictionary_error_text().starts_with("out.csv: "));
    }

    #[test]
    fn select_in_tree_selects_the_files_and_shows_the_first_match() {
        let (_dir, session) = opened("find-select", Rc::default());
        let window = session.window();
        search(window, "RTROIInterpretedType");
        window.invoke_find_row_checked(0);
        click(window, "Select in tree");
        assert!(!session.main_view_is_find());
        let results = session.find_results().unwrap();
        let m = &results.matches[0];
        assert_eq!(
            session.selection(),
            sigiledit_model::Selection::Instances(vec![m.file])
        );
        assert_eq!(session.shown_file(), Some(m.file));
        assert_eq!(session.selected_tag(), Some(m.path.clone()));
        // The match is inside a sequence, opened to show it.
        let selected: Vec<_> = window
            .get_tag_rows()
            .iter()
            .filter(|r| r.selected)
            .collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].tag, "(3006,00A4)");
    }

    #[test]
    fn a_double_click_on_a_file_opens_it_in_the_tag_tree() {
        let (_dir, session) = opened("find-double", Rc::default());
        let window = session.window();
        search(window, "PatientName");
        click(window, "Expand SYNTHETIC^CORPUS");
        // A value group is not one file.
        window.invoke_find_row_double_clicked(0);
        assert!(session.main_view_is_find());
        let name = rows(window)[3].value.to_string();
        window.invoke_find_row_double_clicked(3);
        assert!(!session.main_view_is_find());
        let shown = session.shown_file().expect("a file shown");
        assert_eq!(
            session.workspace().get(shown).unwrap().location.file_name(),
            name
        );
        // Its Patient's Name is selected in the tag table.
        let selected: Vec<_> = window
            .get_tag_rows()
            .iter()
            .filter(|r| r.selected)
            .collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].tag, "(0010,0010)");
    }

    #[test]
    fn files_opened_later_are_searched_too() {
        let dir = SessionDir::new("find-later");
        let session = open_session(Rc::default());
        let window = session.window();
        press_ctrl_shift(window, 'f');
        search(window, "PatientName");
        assert!(exists(window, "No matches for “PatientName”"));
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(session.find_results().unwrap().matches.len(), 10);
        assert_eq!(rows(window)[0].files, "10");
    }
}
