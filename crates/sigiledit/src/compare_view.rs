// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Compare files view (requirement 3.6): which files are compared, the
//! comparison [`sigiledit_model::diff`] made of them, and the rows on
//! screen, drawn into one model the window's list shows.
//!
//! - **Two files.** With exactly two instances selected in the patient
//!   tree, View › Compare Files… compares them, the first in load order as
//!   the first file.
//! - **Before and after.** With exactly one instance selected that has
//!   pending edits, it compares the file as it is on disk, which the
//!   [`EditSource`] keeps, with the file as its pending edits leave it. The
//!   app's source is the workspace itself. When the edits are undone or
//!   discarded, there is nothing left to compare.
//! - Otherwise the view says what to select.
//!
//! *Differences only*, ticked at first, hides the rows that are the same.
//! Nothing here changes a file or writes anything. The model is set on the
//! window once and refilled in place.

use std::rc::Rc;

use slint::{ModelRc, VecModel};

use sigiledit_model::tree::duplicate_location;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{
    ABSENT, Diff, DiffOptions, DiffRow, DiffSide, DiffStatus, EditSource, FileId, Selection,
    ValueKind, Workspace, diff, diff_edits,
};

use crate::ui::{AppWindow, CompareRow, CompareStatus, CompareValueKind};

/// What the view says when the selection is not two files.
pub const SELECT_TWO: &str = "Select two files in the patient tree to compare them.";

/// What the view says when *Differences only* hides every row.
pub const NO_DIFFERENCES: &str = "No differences";

/// What is compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compared {
    /// Two open files, the first file first.
    Files(FileId, FileId),
    /// One open file, before and after its pending edits.
    Edits(FileId),
}

/// The view's state.
pub struct CompareState {
    compared: Option<Compared>,
    /// The comparison; `None` when there is nothing to compare.
    diff: Option<Diff>,
    /// The files and their locations, for the header line.
    header: String,
    differences_only: bool,
    rows: Rc<VecModel<CompareRow>>,
}

impl Default for CompareState {
    fn default() -> Self {
        CompareState {
            compared: None,
            diff: None,
            header: String::new(),
            differences_only: true,
            rows: Rc::new(VecModel::default()),
        }
    }
}

impl CompareState {
    /// Nothing compared.
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows on screen, for the window. The same model for the life of
    /// the state.
    pub fn rows_model(&self) -> ModelRc<CompareRow> {
        ModelRc::from(self.rows.clone())
    }

    /// The comparison on screen, if there is one.
    pub fn diff(&self) -> Option<&Diff> {
        self.diff.as_ref()
    }

    /// Whether *Differences only* is ticked.
    pub fn differences_only(&self) -> bool {
        self.differences_only
    }

    /// Compares what `selection` selects in `workspace`: two instances, or
    /// one whose pending edits `edits` has. *Differences only* is ticked
    /// again.
    pub fn open(&mut self, workspace: &Workspace, selection: &Selection, edits: &dyn EditSource) {
        self.compared = match selection {
            // In selection order: the file selected first is on the left.
            Selection::Instances(ids) if ids.len() == 2 => Some(Compared::Files(ids[0], ids[1])),
            Selection::Instances(ids) if ids.len() == 1 => ids
                .first()
                .copied()
                .filter(|&id| edits.original_file(id).is_some())
                .map(Compared::Edits),
            _ => None,
        };
        self.differences_only = true;
        self.rerun(workspace, edits);
    }

    /// Compares the same files again, as after a private dictionary loads.
    pub fn rerun(&mut self, workspace: &Workspace, edits: &dyn EditSource) {
        let dictionaries = workspace.private_dictionaries();
        let options = DiffOptions::new(dictionaries);
        let (diff, header) = match self.compared {
            Some(Compared::Files(first, second)) => {
                match (workspace.get(first), workspace.get(second)) {
                    (Some(a), Some(b)) => (
                        Some(diff(&a.file, &b.file, &options)),
                        format!(
                            "{} ({}) vs {} ({})",
                            a.location.file_name(),
                            duplicate_location(&a.location, &b.location),
                            b.location.file_name(),
                            duplicate_location(&b.location, &a.location),
                        ),
                    ),
                    _ => (None, String::new()),
                }
            }
            Some(Compared::Edits(file)) => match workspace.get(file) {
                Some(open) => {
                    let name = open.location.file_name();
                    (
                        diff_edits(workspace, file, edits, &options),
                        format!(
                            "{name} ({}) vs {name} with pending edits",
                            duplicate_location(&open.location, &open.location)
                        ),
                    )
                }
                None => (None, String::new()),
            },
            None => (None, String::new()),
        };
        self.header = if diff.is_some() {
            header
        } else {
            String::new()
        };
        self.diff = diff;
        self.refresh();
    }

    /// Ticks or unticks *Differences only*.
    pub fn toggle_differences_only(&mut self) {
        self.differences_only = !self.differences_only;
        self.refresh();
    }

    /// The header line's files: `<name> (<location>) vs <name>
    /// (<location>)`. Empty when nothing is compared.
    pub fn header(&self) -> &str {
        &self.header
    }

    /// The number of differences, as *1 difference* or *N differences*.
    pub fn count(&self) -> String {
        let n = self.diff.as_ref().map_or(0, |diff| diff.differences);
        count_text(n, "difference", "differences")
    }

    /// What the view says in place of the table: what to select, or that no
    /// row differs. Empty when there are rows.
    pub fn message(&self) -> &'static str {
        match &self.diff {
            None => SELECT_TWO,
            Some(diff) if diff.visible(self.differences_only).next().is_none() => NO_DIFFERENCES,
            Some(_) => "",
        }
    }

    /// Lists the rows on screen again.
    fn refresh(&mut self) {
        let rows: Vec<CompareRow> = match &self.diff {
            Some(diff) => diff.visible(self.differences_only).map(ui_row).collect(),
            None => Vec::new(),
        };
        self.rows.set_vec(rows);
    }

    /// Sets everything the view shows but the rows, which are refilled in
    /// place.
    pub fn sync(&self, window: &AppWindow) {
        window.set_compare_header(self.header.as_str().into());
        window.set_compare_count(self.count().into());
        window.set_compare_message(self.message().into());
        window.set_compare_differences_only(self.differences_only);
    }
}

/// One side of a row as the window draws it.
fn ui_side(side: &Option<DiffSide>) -> (String, CompareValueKind) {
    match side {
        None => (ABSENT.to_owned(), CompareValueKind::Absent),
        Some(side) => (
            side.value.clone(),
            match side.kind {
                ValueKind::Plain => CompareValueKind::Plain,
                ValueKind::Empty => CompareValueKind::Empty,
                ValueKind::Summary => CompareValueKind::Summary,
                ValueKind::Dash => CompareValueKind::Dash,
            },
        ),
    }
}

/// `row` as the window draws it.
fn ui_row(row: &DiffRow) -> CompareRow {
    let (left, left_kind) = ui_side(&row.left);
    let (right, right_kind) = ui_side(&row.right);
    let name = row.label();
    CompareRow {
        status: match row.status {
            DiffStatus::Same => CompareStatus::Same,
            DiffStatus::Changed => CompareStatus::Changed,
            DiffStatus::Added => CompareStatus::Added,
            DiffStatus::Removed => CompareStatus::Removed,
        },
        accessible: format!(
            "{}, {} {}, {}, {}",
            row.status.label(),
            row.tag,
            name,
            left,
            right
        )
        .into(),
        tag: row.tag.as_str().into(),
        name: name.into(),
        left: left.into(),
        left_kind,
        right: right.into(),
        right_kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::{MainView, ThemeChoice};
    use i_slint_backend_testing::ElementHandle;
    use i_slint_core::items::AccessibleRole;
    use sigiledit_dicom::DicomFile;
    use sigiledit_model::{CommandKind, Edit, ElementPath, Location, Source};
    use slint::Model;
    use slint::platform::PointerEventButton;
    use test_corpus::{COMPARE_GANTRY_ANGLE, GANTRY_ANGLES};

    /// The copy's folder, `exports/old`, as the app shows it: with the
    /// platform's separator.
    fn exports_old() -> String {
        std::path::Path::new("exports")
            .join("old")
            .display()
            .to_string()
    }

    /// The compare session, written under `session/` and opened.
    fn opened(test: &str) -> (SessionDir, Session) {
        let dir = SessionDir::empty(test);
        let files = test_corpus::compare_session(test_corpus::DEFAULT_SEED);
        test_corpus::write_files(files, &dir.path("session")).unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("session")]);
        (dir, session)
    }

    /// The index of the tree row labelled `label`, the `nth` with it.
    fn tree_row(session: &Session, label: &str, nth: usize) -> i32 {
        session
            .window()
            .get_tree_rows()
            .iter()
            .filter(|row| row.label == label)
            .nth(nth)
            .unwrap_or_else(|| panic!("a tree row {label:?}"))
            .index
    }

    /// Whether `location` is a file directly in a folder named `folder`,
    /// compared as a path component: a substring of the whole path would
    /// also match the folders above the session, such as the temp folder.
    fn in_folder(location: &Location, folder: &str) -> bool {
        matches!(location, Location::Disk(path)
            if path.parent().and_then(std::path::Path::file_name) == Some(folder.as_ref()))
    }

    /// Selects the plan and its copy, the second with a Ctrl-click.
    fn select_both_plans(session: &Session) {
        let window = session.window();
        window.invoke_tree_row_clicked(tree_row(session, "rtplan-01.dcm", 0));
        window.invoke_tree_row_ctrl_clicked(tree_row(session, "rtplan-01.dcm", 1));
    }

    fn rows(window: &AppWindow) -> Vec<CompareRow> {
        window.get_compare_rows().iter().collect()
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
    fn two_selected_files_are_compared_with_their_locations_and_count() {
        let (_dir, session) = opened("compare-two");
        let window = session.window();
        select_both_plans(&session);
        window.invoke_open_compare();
        assert!(session.main_view_is_compare());
        // The first file is the one selected first: the copy, the first
        // of the two rows.
        let header = format!("rtplan-01.dcm ({}) vs rtplan-01.dcm (rt)", exports_old());
        assert_eq!(window.get_compare_header(), header);
        assert_eq!(window.get_compare_count(), "4 differences");
        assert_eq!(window.get_compare_message(), "");
        assert!(window.get_compare_differences_only());
        let rows = rows(window);
        assert_eq!(rows.len(), 6, "{rows:?}");
        let angle = rows
            .iter()
            .find(|row| row.name == "Gantry Angle [beam 1, cp 1]")
            .unwrap();
        assert_eq!(angle.status, CompareStatus::Changed);
        assert_eq!(
            (angle.left.as_str(), angle.right.as_str()),
            (COMPARE_GANTRY_ANGLE, GANTRY_ANGLES[0])
        );
        assert_eq!(
            angle.accessible,
            "Changed, (300A,011E) Gantry Angle [beam 1, cp 1], 179, 0"
        );
        // RT Plan Time is only in the plan, the second file.
        let time = rows.iter().find(|row| row.tag == "(300A,0007)").unwrap();
        assert_eq!(time.status, CompareStatus::Added);
        assert_eq!(
            (time.left.as_str(), time.left_kind),
            (ABSENT, CompareValueKind::Absent)
        );
        // The view is drawn: the header, the checkbox and the rows.
        for label in [
            "Compare files",
            header.as_str(),
            "4 differences",
            "Differences only",
            "Changed, (300A,011E) Gantry Angle [beam 1, cp 1], 179, 0",
        ] {
            assert!(exists(window, label), "{label}");
        }
        assert!(!exists(window, "Tag panel"));
    }

    #[test]
    fn the_file_selected_first_is_on_the_left_whatever_the_load_order() {
        let (_dir, session) = opened("compare-order");
        let window = session.window();
        // The plan in `rt/` is loaded after the copy in `exports/old/`, and
        // is selected first.
        window.invoke_tree_row_clicked(tree_row(&session, "rtplan-01.dcm", 1));
        window.invoke_tree_row_ctrl_clicked(tree_row(&session, "rtplan-01.dcm", 0));
        let Selection::Instances(selected) = session.selection() else {
            panic!("instances are selected");
        };
        assert!(selected[0] > selected[1], "selected after loading");
        window.invoke_open_compare();
        assert_eq!(
            window.get_compare_header(),
            format!("rtplan-01.dcm (rt) vs rtplan-01.dcm ({})", exports_old())
        );
        let rows = rows(window);
        // RT Plan Description is only in the copy, now the second file.
        let description = rows.iter().find(|row| row.tag == "(300A,0004)").unwrap();
        assert_eq!(description.status, CompareStatus::Added);
        assert_eq!(
            (description.left.as_str(), description.left_kind),
            (ABSENT, CompareValueKind::Absent)
        );
        // RT Plan Time is only in the plan, now the first file.
        let time = rows.iter().find(|row| row.tag == "(300A,0007)").unwrap();
        assert_eq!(time.status, CompareStatus::Removed);
        let angle = rows
            .iter()
            .find(|row| row.name == "Gantry Angle [beam 1, cp 1]")
            .unwrap();
        assert_eq!(
            (angle.left.as_str(), angle.right.as_str()),
            (GANTRY_ANGLES[0], COMPARE_GANTRY_ANGLE)
        );
    }

    #[test]
    fn differences_only_starts_ticked_and_toggles_the_rows() {
        let (_dir, session) = opened("compare-toggle");
        let window = session.window();
        select_both_plans(&session);
        window.invoke_open_compare();
        let differing = rows(window).len();
        let checkbox = ElementHandle::find_by_accessible_label(window, "Differences only")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
            .unwrap();
        assert_eq!(checkbox.accessible_checked(), Some(true));
        checkbox.mock_single_click(PointerEventButton::Left);
        assert!(!window.get_compare_differences_only());
        assert_eq!(checkbox.accessible_checked(), Some(false));
        let all = rows(window);
        assert!(all.len() > differing, "{} rows", all.len());
        assert!(all.iter().any(|row| row.status == CompareStatus::Same));
        // The count does not change.
        assert_eq!(window.get_compare_count(), "4 differences");
        window.invoke_compare_toggle_differences_only();
        assert_eq!(rows(window).len(), differing);
    }

    #[test]
    fn without_two_files_selected_the_view_says_what_to_select() {
        let (_dir, session) = opened("compare-select");
        let window = session.window();
        // Nothing selected.
        window.invoke_open_compare();
        assert!(session.main_view_is_compare());
        assert_eq!(window.get_compare_message(), SELECT_TWO);
        assert_eq!(window.get_compare_header(), "");
        assert!(rows(window).is_empty());
        assert!(exists(window, SELECT_TWO));
        // One file, with no pending edits: not a before-and-after diff.
        window.invoke_compare_back();
        window.invoke_tree_row_clicked(tree_row(&session, "rtplan-01.dcm", 0));
        window.invoke_open_compare();
        assert_eq!(window.get_compare_message(), SELECT_TWO);
        // Three files.
        select_both_plans(&session);
        window.invoke_tree_row_ctrl_clicked(tree_row(&session, "rtdose-01.dcm", 0));
        window.invoke_open_compare();
        assert_eq!(window.get_compare_message(), SELECT_TWO);
        // A series.
        window.invoke_tree_row_clicked(tree_row(&session, "RTPLAN · PLAN01", 0));
        window.invoke_open_compare();
        assert_eq!(window.get_compare_message(), SELECT_TWO);
    }

    #[test]
    fn back_returns_to_the_tags_view() {
        let (_dir, session) = opened("compare-back");
        let window = session.window();
        select_both_plans(&session);
        window.invoke_open_compare();
        find(window, "← Tags").mock_single_click(PointerEventButton::Left);
        assert_eq!(window.get_main_view(), MainView::Tags);
        assert!(exists(window, "Tag panel"));
        assert!(!exists(window, "Compare files"));
    }

    /// Sets the plan in `rt/`'s Patient's Name through the session, and
    /// selects that one instance in the tree.
    fn edit_the_plan(session: &Session) -> FileId {
        let plan = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm" && in_folder(&f.location, "rt"))
            .unwrap()
            .id;
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    ElementPath::top(0x0010_0010),
                    "EDITED^NAME",
                )],
                Source::User,
            )
            .unwrap();
        plan
    }

    #[test]
    fn one_file_with_pending_edits_is_compared_before_and_after() {
        let (_dir, session) = opened("compare-edits");
        let plan = edit_the_plan(&session);
        let mut state = CompareState::new();
        {
            let workspace = session.workspace();
            state.open(
                &workspace,
                &Selection::Instances([plan].into_iter().collect()),
                &*workspace,
            );
        }
        assert_eq!(
            state.header(),
            "rtplan-01.dcm (rt) vs rtplan-01.dcm with pending edits"
        );
        assert_eq!(state.count(), "1 difference");
        let rows: Vec<CompareRow> = state.rows.iter().collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Patient's Name");
        assert_eq!(rows[0].right, "EDITED^NAME");
        // Once undone, there is nothing left to compare.
        assert!(session.undo());
        state.rerun(&session.workspace(), &*session.workspace());
        assert!(state.diff().is_none());
    }

    // @req-3.6: Compare files opens before and after on one selected
    // instance with a pending edit, from the app.
    #[test]
    fn compare_files_opens_before_and_after_on_one_edited_instance() {
        let (_dir, session) = opened("compare-edits-app");
        let window = session.window();
        let plan = edit_the_plan(&session);
        // Selects the edited plan, not its copy.
        for nth in 0..2 {
            window.invoke_tree_row_clicked(tree_row(&session, "rtplan-01.dcm", nth));
            if session.shown_file() == Some(plan) {
                break;
            }
        }
        assert_eq!(session.shown_file(), Some(plan));
        window.invoke_open_compare();
        assert!(session.main_view_is_compare());
        assert_eq!(
            window.get_compare_header(),
            "rtplan-01.dcm (rt) vs rtplan-01.dcm with pending edits"
        );
        assert_eq!(window.get_compare_count(), "1 difference");
        let shown: Vec<CompareRow> = rows(window);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].right, "EDITED^NAME");
        // Discarding shows the file as on disk again: nothing to compare.
        session.discard();
        assert!(rows(window).is_empty());
        assert!(session.compare_diff().is_none());
    }

    #[test]
    fn comparing_changes_no_file() {
        let (_dir, session) = opened("compare-no-change");
        let window = session.window();
        let before = files(&session);
        select_both_plans(&session);
        window.invoke_open_compare();
        window.invoke_compare_toggle_differences_only();
        window.invoke_compare_back();
        assert_eq!(files(&session), before);
    }

    #[test]
    fn the_view_fits_the_minimum_window_in_both_themes() {
        let (_dir, session) = opened("compare-fit");
        let window = session.window();
        select_both_plans(&session);
        window.invoke_open_compare();
        window.invoke_compare_toggle_differences_only();
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            let table = find(window, "Compared elements");
            let right = table.absolute_position().x + table.size().width;
            assert!(right <= 1024.0, "{theme:?}: {right}");
            let checkbox = find(window, "Differences only");
            let end = checkbox.absolute_position().x + checkbox.size().width;
            assert!(end <= 1024.0 && checkbox.size().width > 0.0, "{theme:?}");
            let built: Vec<ElementHandle> =
                ElementHandle::find_by_element_type_name(window, "CompareRowView").collect();
            assert!(!built.is_empty());
            // Only the rows on screen are built.
            assert!(built.len() < rows(window).len(), "{} built", built.len());
            for row in built {
                let (at, size) = (row.absolute_position(), row.size());
                assert!(size.height >= 30.0);
                assert!(at.x + size.width <= 1024.0, "{theme:?}");
            }
        }
    }
}
