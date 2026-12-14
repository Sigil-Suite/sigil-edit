// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Compare files view (requirement 3.6): which files are compared, the
//! comparison [`sigiledit_model::diff`] made of them, and the rows on
//! screen, drawn into one model the window's list shows.
//!
//! - **Two files.** With exactly two files covered by the patient tree's
//!   selection, View › Compare Files… and the tree's right-click Compare…
//!   (story 1047) compare them ([`crate::patient_tree::TreeState::compare_pair`]).
//!   Two files selected alone are in the order they were selected, the
//!   first selected on the left; two covered otherwise, as by a series of
//!   two slices, are in the tree's order. Compare works on two files only,
//!   never on two series or two patients.
//! - **Before and after.** With exactly one instance selected that has
//!   pending edits, it compares the file as it is on disk, which the
//!   [`EditSource`] keeps, with the file as its pending edits leave it. The
//!   app's source is the workspace itself. When the edits are undone or
//!   discarded, there is nothing left to compare.
//! - Otherwise the view says what to select.
//!
//! *Differences only*, ticked at first, hides the rows that are the same.
//! It keeps Pixel Data that is *Not compared*: read header-first on both
//! sides, it may differ though its length and frames do not.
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

    /// Compares the open files `first` and `second`, `first` on the left,
    /// as the tree's Compare… does. *Differences only* is ticked again.
    pub fn open_files(
        &mut self,
        workspace: &Workspace,
        [first, second]: [FileId; 2],
        edits: &dyn EditSource,
    ) {
        self.compared = Some(Compared::Files(first, second));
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
            DiffStatus::NotCompared => CompareStatus::NotCompared,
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
        // A series of three slices.
        window.invoke_tree_row_clicked(tree_row(&session, "CT-Sim · 3 instances", 0));
        window.invoke_open_compare();
        assert_eq!(window.get_compare_message(), SELECT_TWO);
    }

    // Story 1047: a series of two files, the plan and its copy, which
    // share a series, is two files: View › Compare Files… compares them,
    // in the tree's order, as the tree's Compare… does.
    #[test]
    fn a_series_of_two_files_is_compared_in_the_trees_order() {
        let (_dir, session) = opened("compare-series-of-two");
        let window = session.window();
        window.invoke_tree_row_clicked(tree_row(&session, "RTPLAN · PLAN01", 0));
        assert_eq!(session.selected_files().len(), 2);
        window.invoke_open_compare();
        assert!(session.main_view_is_compare());
        assert_eq!(window.get_compare_message(), "");
        assert_eq!(window.get_compare_count(), "4 differences");
        let [first, second] = session.selected_files()[..] else {
            panic!("two files");
        };
        let workspace = session.workspace();
        let name = |id: FileId| {
            let open = workspace.get(id).unwrap();
            (open.location.file_name().to_owned(), open.location.clone())
        };
        let ((a, at), (b, bt)) = (name(first), name(second));
        assert_eq!(
            window.get_compare_header(),
            format!(
                "{a} ({}) vs {b} ({})",
                duplicate_location(&at, &bt),
                duplicate_location(&bt, &at)
            )
        );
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

    /// The HNC_001-shaped patient (Feature F16, decision 2), its CT made
    /// small, in `patient/`, opened in a session whose output folder for
    /// copies and De-identify is `out/`.
    fn hnc_opened(test: &str) -> (SessionDir, Session) {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        let dir = SessionDir::with_files(
            test,
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        let picker = Rc::new(crate::test_support::FakePicker {
            output_folder: Some(dir.path("out")),
            ..crate::test_support::FakePicker::default()
        });
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        (dir, session)
    }

    /// The open file named `name` in a folder named `folder`.
    fn file_in(session: &Session, folder: &str, name: &str) -> FileId {
        session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == name && in_folder(&f.location, folder))
            .unwrap_or_else(|| panic!("{folder}/{name}"))
            .id
    }

    /// The one open file under the folder `root`, such as a copy written
    /// there, whatever the name the copy was given.
    fn only_file_under(session: &Session, root: &std::path::Path) -> FileId {
        let under: Vec<FileId> = session
            .workspace()
            .files()
            .iter()
            .filter(|f| matches!(&f.location, Location::Disk(path) if path.starts_with(root)))
            .map(|f| f.id)
            .collect();
        assert_eq!(under.len(), 1, "one file under {}", root.display());
        under[0]
    }

    /// Selects the files `first` and then `second`, with a click and a
    /// Ctrl-click on their rows, and chooses the tree's Compare… on the
    /// second, as its right-click menu does.
    fn compare_from_the_tree(session: &Session, first: FileId, second: FileId) {
        let window = session.window();
        let row_of = |file: FileId| -> i32 {
            let name = session
                .workspace()
                .get(file)
                .unwrap()
                .location
                .file_name()
                .to_owned();
            // Of the rows with the file's name, the one that shows it.
            let rows: Vec<i32> = window
                .get_tree_rows()
                .iter()
                .filter(|row| row.label == name.as_str())
                .map(|row| row.index)
                .collect();
            rows.into_iter()
                .find(|&index| {
                    window.invoke_tree_row_clicked(index);
                    session.shown_file() == Some(file)
                })
                .unwrap_or_else(|| panic!("a tree row for {name}"))
        };
        let (a, b) = (row_of(first), row_of(second));
        window.invoke_tree_row_clicked(a);
        window.invoke_tree_row_ctrl_clicked(b);
        assert_eq!(session.selected_files().len(), 2);
        window.invoke_tree_compare(b);
        assert!(session.main_view_is_compare());
    }

    /// The row on screen named `name` (with its place) and tagged `tag`.
    fn row_named<'a>(rows: &'a [CompareRow], tag: &str, name: &str) -> &'a CompareRow {
        rows.iter()
            .find(|row| row.tag == tag && row.name == name)
            .unwrap_or_else(|| panic!("a row {tag} {name}: {rows:#?}"))
    }

    /// Checks the three kinds of difference are marked apart: each status
    /// is its own, and the accessible label starts with it, so a screen
    /// reader says it.
    fn assert_marked(row: &CompareRow, status: CompareStatus) {
        assert_eq!(row.status, status, "{row:?}");
        let word = match status {
            CompareStatus::Same => "Same",
            CompareStatus::Changed => "Changed",
            CompareStatus::NotCompared => "Not compared",
            CompareStatus::Added => "Added",
            CompareStatus::Removed => "Removed",
        };
        let expected = format!("{word}, {} {}, ", row.tag, row.name);
        assert!(row.accessible.starts_with(&expected), "{row:?}");
        match status {
            CompareStatus::Added => assert_eq!(row.left_kind, CompareValueKind::Absent),
            CompareStatus::Removed => assert_eq!(row.right_kind, CompareValueKind::Absent),
            _ => {
                assert_ne!(row.left_kind, CompareValueKind::Absent);
                assert_ne!(row.right_kind, CompareValueKind::Absent);
            }
        }
    }

    // Story 1047: two RT Plans of the HNC_001-shaped patient, of seven
    // beams and of five, from the tree's Compare…: a changed value at the
    // top level and in a control point, and the beams only the first plan
    // has, item and elements, are each marked as theirs.
    #[test]
    fn two_hnc_plans_mark_changed_values_and_beams_in_one_plan_only() {
        let (_dir, session) = hnc_opened("compare-hnc-plans");
        let window = session.window();
        let seven = file_in(&session, "rt", "rtplan-1.dcm");
        let five = file_in(&session, "rt", "rtplan-3.dcm");
        compare_from_the_tree(&session, seven, five);
        assert_eq!(
            window.get_compare_header(),
            "rtplan-1.dcm (rt) vs rtplan-3.dcm (rt)"
        );
        let shown = rows(window);
        // A changed value at the top level.
        let label = row_named(&shown, "(300A,0002)", "RT Plan Label");
        assert_marked(label, CompareStatus::Changed);
        assert_eq!(
            (label.left.as_str(), label.right.as_str()),
            ("HN_IMRT_1", "HN_IMRT_3")
        );
        // A changed value in a sequence, with its place: the second beam's
        // Gantry Angle, 360 / 7 against 360 / 5.
        let angle = row_named(&shown, "(300A,011E)", "Gantry Angle [beam 2, cp 1]");
        assert_marked(angle, CompareStatus::Changed);
        assert_eq!((angle.left.as_str(), angle.right.as_str()), ("51", "72"));
        let beams = row_named(&shown, "(300A,0080)", "Number of Beams [fraction group 1]");
        assert_marked(beams, CompareStatus::Changed);
        // Beams 6 and 7 are only in the first plan: each an item row, with
        // its elements beneath it, Removed.
        for beam in [6, 7] {
            let item = row_named(
                &shown,
                "(300A,00B0)",
                &format!("Beam Sequence [beam {beam}]"),
            );
            assert_marked(item, CompareStatus::Removed);
            assert_eq!(item.left, "17 elements");
            let inner = row_named(
                &shown,
                "(300A,011E)",
                &format!("Gantry Angle [beam {beam}, cp 1]"),
            );
            assert_marked(inner, CompareStatus::Removed);
        }
        assert!(
            !shown.iter().any(|row| row.name == "Beam Sequence [beam 5]"),
            "beam 5 is in both"
        );
        // A sequence on both sides is no difference itself: *Differences
        // only* hides its row, not the differences in its items.
        assert!(!shown.iter().any(|row| row.name == "Beam Sequence"));
        // The other way round, the same beams are Added.
        compare_from_the_tree(&session, five, seven);
        let shown = rows(window);
        let item = row_named(&shown, "(300A,00B0)", "Beam Sequence [beam 7]");
        assert_marked(item, CompareStatus::Added);
        assert_eq!(item.right, "17 elements");
        let angle = row_named(&shown, "(300A,011E)", "Gantry Angle [beam 2, cp 1]");
        assert_eq!((angle.left.as_str(), angle.right.as_str()), ("72", "51"));
    }

    // Story 1047: an HNC plan and its copy written after edits through the
    // session: the changed angle in a control point, the element deleted,
    // and the beam removed are each marked as theirs.
    #[test]
    fn an_original_and_its_edited_copy_mark_each_edit() {
        let (dir, session) = hnc_opened("compare-hnc-edited");
        let window = session.window();
        let plan = file_in(&session, "rt", "rtplan-1.dcm");
        let first_point = vec![
            sigiledit_model::PathStep {
                sequence: 0x300A_00B0,
                item: 0,
            },
            sigiledit_model::PathStep {
                sequence: 0x300A_0111,
                item: 0,
            },
        ];
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    ElementPath::nested(first_point, 0x300A_011E),
                    "15",
                )],
                Source::User,
            )
            .unwrap();
        session
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(plan, ElementPath::top(0x300A_0007))],
                Source::User,
            )
            .unwrap();
        session
            .apply(
                CommandKind::ItemRemove,
                vec![Edit::RemoveItem {
                    file: plan,
                    sequence: ElementPath::top(0x300A_00B0),
                    index: 6,
                }],
                Source::User,
            )
            .unwrap();
        // Write Copies… of the plan alone, to `out/`; the edits are then
        // dropped, so the plan in the workspace is as on disk.
        window.invoke_tree_row_clicked(tree_row(&session, "rtplan-1.dcm", 0));
        assert_eq!(session.selected_files(), [plan]);
        assert!(session.open_copies_dialog());
        click_button(window, "Choose…");
        click_button(window, "Write 1 copy");
        assert!(!window.get_save_open(), "{}", window.get_save_error());
        assert!(session.workspace().pending().is_empty());
        session.open_paths(vec![dir.path("out")]);
        let copy = only_file_under(&session, &dir.path("out"));
        compare_from_the_tree(&session, plan, copy);
        assert_eq!(window.get_compare_count(), "3 differences");
        let shown = rows(window);
        let angle = row_named(&shown, "(300A,011E)", "Gantry Angle [beam 1, cp 1]");
        assert_marked(angle, CompareStatus::Changed);
        assert_eq!((angle.left.as_str(), angle.right.as_str()), ("0", "15"));
        let time = row_named(&shown, "(300A,0007)", "RT Plan Time");
        assert_marked(time, CompareStatus::Removed);
        let beam = row_named(&shown, "(300A,00B0)", "Beam Sequence [beam 7]");
        assert_marked(beam, CompareStatus::Removed);
        // Comparing changed neither file.
        assert!(session.workspace().pending().is_empty());
    }

    // Story 1047: an HNC plan and its de-identified copy, written by
    // De-identify (bug 1043's output): the identifiers and UIDs replaced,
    // at the top level and inside the plan's sequences, are Changed, and
    // the attributes De-identify removed are Removed.
    #[test]
    fn an_original_and_its_de_identified_copy_mark_what_de_identify_changed() {
        let (dir, session) = hnc_opened("compare-hnc-deid");
        let window = session.window();
        let plan = file_in(&session, "rt", "rtplan-1.dcm");
        window.invoke_tree_row_clicked(tree_row(&session, "rtplan-1.dcm", 0));
        window.invoke_deidentify_requested();
        assert!(window.get_deid_open());
        window.invoke_deid_choose_output_folder();
        assert!(window.get_deid_can_run());
        window.invoke_deid_confirmed();
        assert!(!window.get_deid_result_failed());
        session.open_paths(vec![dir.path("out")]);
        let copy = only_file_under(&session, &dir.path("out"));
        compare_from_the_tree(&session, plan, copy);
        let shown = rows(window);
        for (tag, name) in [
            ("(0010,0010)", "Patient's Name"),
            ("(0010,0020)", "Patient ID"),
            ("(0008,0018)", "SOP Instance UID"),
        ] {
            assert_marked(row_named(&shown, tag, name), CompareStatus::Changed);
        }
        // The structure set it references was given a new UID too, and
        // each beam's machine name was emptied: changes inside sequences,
        // each with its place.
        let reference = row_named(
            &shown,
            "(0008,1155)",
            "Referenced SOP Instance UID [referenced Structure Set 1]",
        );
        assert_marked(reference, CompareStatus::Changed);
        for beam in 1..=7 {
            let machine = row_named(
                &shown,
                "(300A,00B2)",
                &format!("Treatment Machine Name [beam {beam}]"),
            );
            assert_marked(machine, CompareStatus::Changed);
            assert_eq!(machine.right_kind, CompareValueKind::Empty);
        }
        // What De-identify removed is only in the original.
        for (tag, name) in [
            ("(0008,0080)", "Institution Name"),
            ("(0008,103E)", "Series Description"),
        ] {
            assert_marked(row_named(&shown, tag, name), CompareStatus::Removed);
        }
    }

    // Story 1047: two CT slices of the HNC patient: where each slice is is
    // Changed; nothing is in one slice only. Their Pixel Data, read
    // header-first, alike in its length, encapsulation and frames, is Not
    // compared, never Same, as the pixels differ, and is still listed with
    // Differences only; it is no difference.
    #[test]
    fn two_hnc_ct_slices_mark_their_place_changed_and_their_pixels_not_compared() {
        let (_dir, session) = hnc_opened("compare-hnc-ct");
        let window = session.window();
        let first = file_in(&session, "ct", "ct-003.dcm");
        let second = file_in(&session, "ct", "ct-004.dcm");
        compare_from_the_tree(&session, first, second);
        assert_eq!(
            window.get_compare_header(),
            "ct-003.dcm (ct) vs ct-004.dcm (ct)"
        );
        let shown = rows(window);
        let number = row_named(&shown, "(0020,0013)", "Instance Number");
        assert_marked(number, CompareStatus::Changed);
        assert_eq!((number.left.as_str(), number.right.as_str()), ("3", "4"));
        for (tag, name) in [
            ("(0020,0032)", "Image Position (Patient)"),
            ("(0020,1041)", "Slice Location"),
            ("(0008,0018)", "SOP Instance UID"),
        ] {
            assert_marked(row_named(&shown, tag, name), CompareStatus::Changed);
        }
        let pixels = row_named(&shown, "(7FE0,0010)", "Pixel Data");
        assert_marked(pixels, CompareStatus::NotCompared);
        assert_eq!(
            (pixels.left_kind, pixels.right_kind),
            (CompareValueKind::Summary, CompareValueKind::Summary)
        );
        assert_eq!(pixels.left, pixels.right);
        assert!(
            shown
                .iter()
                .all(|row| row.status == CompareStatus::Changed || row == pixels),
            "{shown:#?}"
        );
        let changed = shown.len() - 1;
        assert_eq!(
            window.get_compare_count(),
            format!("{changed} differences"),
            "Not compared is no difference"
        );
    }

    /// Clicks the button labelled `label`.
    fn click_button(window: &AppWindow, label: &str) {
        ElementHandle::find_by_accessible_label(window, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("a button labelled {label:?}"))
            .mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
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
