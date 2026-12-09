// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The patient tree in the Workspace panel (requirements 2.2, 2.4 and 2.7):
//! the workspace grouped by [`sigiledit_model::tree`], its rows on screen
//! in one model the window's virtualized list draws, and what the user has
//! opened, closed and selected.
//!
//! A series holding a file with a pending edit has the pending dot. When an
//! edit regroups the tree, what is selected stays selected: a series that
//! no longer exists gives way to the series now holding the file it showed.
//!
//! The model is set on the window once and refilled in place, so the list
//! keeps its scroll position when files are added or a series opens.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};

use sigiledit_model::tree::labels::{
    DotKind, NO_PATIENT_ID_TOOLTIP, NO_PATIENT_ID_WARNING, SAME_UID, SAME_UID_TOOLTIP,
    compliance_issues_text,
};
use sigiledit_model::tree::{self, rows};
use sigiledit_model::{
    BulkScope, Duplicate, Expansion, FileId, PatientTree, RowKey, RowKind, Selection, TreeRow,
    Workspace, WorkspaceCounts,
};

use crate::ui::{AppWindow, PatientTreeRow, TreeDot, TreeRowKind, TreeTexts};

/// Gives the tree's pill texts, from [`sigiledit_model::tree::labels`], to
/// `window`.
pub fn set_texts(window: &AppWindow) {
    let texts = window.global::<TreeTexts>();
    texts.set_same_uid(SAME_UID.into());
    texts.set_same_uid_tooltip(SAME_UID_TOOLTIP.into());
    texts.set_group_warning(NO_PATIENT_ID_WARNING.into());
    texts.set_group_warning_tooltip(NO_PATIENT_ID_TOOLTIP.into());
}

/// The tree, the rows on screen and the user's choices.
pub struct TreeState {
    tree: PatientTree,
    duplicates: HashMap<FileId, Duplicate>,
    /// The files with a pending edit.
    pending: HashSet<FileId>,
    /// The number of compliance issues of each file that has any.
    issues: HashMap<FileId, usize>,
    counts: WorkspaceCounts,
    expansion: Expansion,
    selection: Selection,
    /// The node each row on screen shows, by row.
    keys: Vec<RowKey>,
    model: Rc<VecModel<PatientTreeRow>>,
}

impl Default for TreeState {
    fn default() -> Self {
        TreeState {
            tree: PatientTree::default(),
            duplicates: HashMap::new(),
            pending: HashSet::new(),
            issues: HashMap::new(),
            counts: WorkspaceCounts::default(),
            expansion: Expansion::new(),
            selection: Selection::None,
            keys: Vec::new(),
            model: Rc::new(VecModel::default()),
        }
    }
}

impl TreeState {
    /// An empty tree.
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows on screen, for the window. The same model for the life of
    /// the state.
    pub fn model(&self) -> ModelRc<PatientTreeRow> {
        ModelRc::from(self.model.clone())
    }

    /// What is selected.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The file the tag table shows for the selection: the first selected
    /// instance in load order, or a selected series' first instance.
    pub fn shown_file(&self) -> Option<FileId> {
        match &self.selection {
            Selection::None => None,
            Selection::Instances(ids) => ids.iter().min().copied(),
            Selection::Series(key) => self
                .tree
                .find_series(key)
                .and_then(|series| series.instances.first())
                .map(|instance| instance.id),
        }
    }

    /// The workspace counts, for the status bar.
    pub fn counts(&self) -> WorkspaceCounts {
        self.counts
    }

    /// Groups `workspace` again, after files were added or a command
    /// changed them, and marks the series with pending edits. Which series
    /// are open and what is selected stay as they were; a selected series
    /// that no longer exists gives way to the series now holding the file
    /// it showed.
    pub fn rebuild(&mut self, workspace: &Workspace) {
        let shown = self.shown_file();
        self.tree = tree::build(workspace);
        self.duplicates = tree::duplicate_sop_uids(workspace);
        self.pending = workspace.pending_files();
        self.counts = rows::counts(&self.tree, workspace);
        if let Selection::Series(key) = &self.selection
            && self.tree.find_series(key).is_none()
        {
            self.selection = shown
                .and_then(|id| {
                    self.tree
                        .series()
                        .find(|series| series.instances.iter().any(|i| i.id == id))
                })
                .map_or(Selection::None, |series| {
                    Selection::Series(series.key.clone())
                });
        }
        self.refresh();
    }

    /// A click on row `index`: selects it if it is a series or an instance,
    /// replacing the selection. Other rows change nothing.
    pub fn click(&mut self, index: usize) {
        let Some(selection) = self.keys.get(index).and_then(Selection::clicked) else {
            return;
        };
        self.selection = selection;
        self.refresh();
    }

    /// A Ctrl-click (Cmd-click on macOS) on row `index`: adds an instance to
    /// the selected instances or takes it out, so two files can be selected
    /// to compare. On a series, or while a series is selected, it selects as
    /// a click does. Other rows change nothing.
    pub fn ctrl_click(&mut self, index: usize) {
        let Some(selection) = self
            .keys
            .get(index)
            .and_then(|key| self.selection.toggled(key))
        else {
            return;
        };
        self.selection = selection;
        self.refresh();
    }

    /// Selects `selection`, replacing what was selected, as from Find in
    /// all files' *Select in tree*. Every closed series that holds a
    /// selected instance opens, so the instances show.
    pub fn select(&mut self, selection: Selection) {
        if let Selection::Instances(ids) = &selection {
            for series in self.tree.series() {
                if series.instances.iter().any(|i| ids.contains(&i.id)) {
                    self.expansion.open(series);
                }
            }
        }
        self.selection = selection;
        self.refresh();
    }

    /// What *Bulk Edit Patient…*, *Study…* or *Series…* in row `index`'s
    /// context menu acts on: the patient, study or series. `None` for an
    /// instance, and for the *(no Patient ID)* group, which is not one
    /// patient. A study under that group is the group's files of that
    /// study, as its menu item says.
    pub fn scope_at(&self, index: usize) -> Option<BulkScope> {
        match self.keys.get(index)? {
            RowKey::Patient(key) if key.is_patient() => Some(BulkScope::Patient(key.clone())),
            RowKey::Study { patient, uid } => Some(BulkScope::Study {
                patient: patient.clone(),
                uid: uid.clone(),
            }),
            RowKey::Series(key) => Some(BulkScope::Series(key.clone())),
            _ => None,
        }
    }

    /// What Edit › Bulk Edit Selection… acts on in the Tags view: the
    /// selected instances, or the selected series. `None` when nothing is
    /// selected.
    pub fn selection_scope(&self) -> Option<BulkScope> {
        match &self.selection {
            Selection::None => None,
            Selection::Series(key) => Some(BulkScope::Series(key.clone())),
            Selection::Instances(ids) => Some(BulkScope::Files(ids.clone())),
        }
    }

    /// The patient tree as grouped now.
    pub fn tree(&self) -> &PatientTree {
        &self.tree
    }

    /// A click on the caret of row `index`: opens or closes its series.
    pub fn toggle(&mut self, index: usize) {
        let Some(RowKey::Series(key)) = self.keys.get(index) else {
            return;
        };
        let Some(series) = self.tree.find_series(key) else {
            return;
        };
        self.expansion.toggle(series, &self.duplicates);
        self.refresh();
    }

    /// Takes the number of compliance issues of each file that has any,
    /// for the series pills, and lists the rows again.
    pub fn set_issue_counts(&mut self, issues: HashMap<FileId, usize>) {
        if issues != self.issues {
            self.issues = issues;
            self.refresh();
        }
    }

    /// Lists the rows on screen again.
    fn refresh(&mut self) {
        let rows = rows::rows_with_issues(
            &self.tree,
            &self.expansion,
            &self.selection,
            &self.duplicates,
            &self.pending,
            &self.issues,
        );
        self.keys = rows.iter().map(|row| row.key.clone()).collect();
        let rows: Vec<PatientTreeRow> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| ui_row(index, row))
            .collect();
        self.model.set_vec(rows);
    }
}

/// `row` as the window draws it.
fn ui_row(index: usize, row: TreeRow) -> PatientTreeRow {
    PatientTreeRow {
        index: index as i32,
        kind: match row.kind {
            RowKind::Patient => TreeRowKind::Patient,
            RowKind::Group => TreeRowKind::Group,
            RowKind::Study => TreeRowKind::Study,
            RowKind::Series => TreeRowKind::Series,
            RowKind::Instance => TreeRowKind::Instance,
        },
        depth: row.depth as i32,
        label: row.label.into(),
        location: row.location.into(),
        right: row.right.into(),
        dot: match row.dot {
            None => TreeDot::None,
            Some(DotKind::Image) => TreeDot::Image,
            Some(DotKind::Rt) => TreeDot::Rt,
            Some(DotKind::Pending) => TreeDot::Pending,
        },
        has_caret: row.has_caret,
        open: row.open,
        selected: row.selected,
        same_uid: row.same_uid,
        group_warning: row.group_warning,
        issues: row.issues as i32,
        issues_tooltip: if row.issues > 0 {
            compliance_issues_text(row.issues).into()
        } else {
            Default::default()
        },
        accessible: row.accessible.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use i_slint_backend_testing::ElementHandle;
    use i_slint_core::items::AccessibleRole;
    use slint::Model;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition};
    use test_corpus::{
        CORPUS_PATIENT, NO_PATIENT_ID, PatientIdentity, SECOND_PATIENT, SessionSpec,
    };

    /// Writes the session of `patient` under `folder` in `dir`.
    fn write_patient(
        dir: &SessionDir,
        folder: &str,
        seed: u64,
        spec: &SessionSpec,
        patient: &PatientIdentity,
    ) {
        let files = test_corpus::patient_session(seed, spec, patient);
        test_corpus::write_files(files, &dir.path(folder)).unwrap();
    }

    /// The accessible labels of the tree's rows that are built.
    fn built_rows(window: &crate::ui::AppWindow) -> Vec<ElementHandle> {
        ElementHandle::find_by_element_type_name(window, "TreeRow")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::ListItem))
            .collect()
    }

    fn row_labels(session: &crate::Session) -> Vec<String> {
        session
            .window()
            .get_tree_rows()
            .iter()
            .map(|row| row.accessible.to_string())
            .collect()
    }

    #[test]
    fn two_patients_show_two_patient_rows_each_with_its_levels() {
        let dir = SessionDir::empty("two-patients");
        write_patient(&dir, "first", 1, &SessionSpec::SMALL, &CORPUS_PATIENT);
        write_patient(&dir, "second", 2, &SessionSpec::SMALL, &SECOND_PATIENT);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("first"), dir.path("second")]);
        let window = session.window();

        let rows: Vec<PatientTreeRow> = window.get_tree_rows().iter().collect();
        let patients: Vec<&PatientTreeRow> = rows
            .iter()
            .filter(|r| r.kind == TreeRowKind::Patient)
            .collect();
        assert_eq!(patients.len(), 2);
        assert_eq!(patients[0].accessible, "SYNTHETIC^CORPUS, SYN-CORPUS-0001");
        assert_eq!(patients[1].accessible, "SYNTHETIC^SECOND, SYN-CORPUS-0002");
        // Each patient has its own study, series and instance rows.
        let second = rows
            .iter()
            .position(|r| r.index == patients[1].index)
            .unwrap();
        for part in [&rows[..second], &rows[second..]] {
            let kinds: Vec<TreeRowKind> = part.iter().map(|r| r.kind).collect();
            assert_eq!(
                kinds.iter().filter(|k| **k == TreeRowKind::Study).count(),
                1
            );
            assert_eq!(
                kinds.iter().filter(|k| **k == TreeRowKind::Series).count(),
                6
            );
            assert_eq!(
                kinds
                    .iter()
                    .filter(|k| **k == TreeRowKind::Instance)
                    .count(),
                10
            );
        }
        // Both patient rows are drawn.
        for label in [
            "SYNTHETIC^CORPUS, SYN-CORPUS-0001",
            "SYNTHETIC^SECOND, SYN-CORPUS-0002",
        ] {
            assert!(exists(window, label), "{label}");
        }
        assert_eq!(
            window.get_status_left(),
            "2 patients · 2 studies · 12 series · 20 instances"
        );
    }

    #[test]
    fn rows_are_drawn_with_their_labels_and_counts() {
        let dir = SessionDir::new("tree-rows");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let labels = row_labels(&session);
        assert_eq!(
            labels[..4],
            [
                "SYNTHETIC^CORPUS, SYN-CORPUS-0001",
                "SYN1 · 2026-01-01",
                "CT-Sim · 3 instances, CT",
                "ct-001.dcm, 1 of 3",
            ]
        );
        for label in [
            "RTSTRUCT · 1 structure, RS",
            "RTPLAN · PLAN01, RP",
            "rtplan-01.dcm, 1 of 1",
            "RTDOSE · Plan dose, RD",
        ] {
            assert!(labels.iter().any(|l| l == label), "{label}");
            assert!(exists(session.window(), label), "{label} drawn");
        }
        let rows: Vec<PatientTreeRow> = session.window().get_tree_rows().iter().collect();
        let plan = rows.iter().find(|r| r.label == "RTPLAN · PLAN01").unwrap();
        assert_eq!(plan.dot, TreeDot::Rt);
        assert!(plan.has_caret && plan.open);
        let ct = rows
            .iter()
            .find(|r| r.label == "CT-Sim · 3 instances")
            .unwrap();
        assert_eq!(ct.dot, TreeDot::Image);
        let study = &rows[1];
        assert_eq!((study.kind, study.dot), (TreeRowKind::Study, TreeDot::None));
    }

    #[test]
    fn the_no_patient_id_group_shows_its_warning() {
        let dir = SessionDir::empty("no-id");
        write_patient(&dir, "unknown", 3, &SessionSpec::SMALL, &NO_PATIENT_ID);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("unknown")]);
        let window = session.window();
        let rows: Vec<PatientTreeRow> = window.get_tree_rows().iter().collect();
        assert_eq!(rows[0].kind, TreeRowKind::Group);
        assert_eq!(rows[0].label, "(no Patient ID)");
        assert!(rows[0].group_warning);
        let pill = find(window, NO_PATIENT_ID_WARNING);
        assert_eq!(
            pill.accessible_description().as_deref(),
            Some(NO_PATIENT_ID_TOOLTIP)
        );
        // Hovering the pill shows its tooltip.
        let tooltip = NO_PATIENT_ID_TOOLTIP;
        assert!(!exists(window, tooltip));
        let (at, size) = (pill.absolute_position(), pill.size());
        window.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
        });
        slint::platform::update_timers_and_animations();
        assert!(exists(window, tooltip));
        window.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(600.0, 400.0),
        });
        slint::platform::update_timers_and_animations();
        assert!(!exists(window, tooltip));
        // The group is not a patient.
        assert_eq!(
            window.get_status_left(),
            "0 patients · 1 study · 6 series · 10 instances"
        );
    }

    #[test]
    fn clicking_a_series_or_instance_row_selects_it() {
        let dir = SessionDir::new("tree-select");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let selected = |session: &crate::Session| -> Vec<String> {
            session
                .window()
                .get_tree_rows()
                .iter()
                .filter(|r| r.selected)
                .map(|r| r.label.to_string())
                .collect()
        };

        find(window, "RTPLAN · PLAN01, RP").mock_single_click(PointerEventButton::Left);
        assert_eq!(selected(&session), ["RTPLAN · PLAN01"]);
        assert!(matches!(session.selection(), Selection::Series(_)));
        let row = find(window, "RTPLAN · PLAN01, RP");
        assert_eq!(row.accessible_item_selected(), Some(true));

        find(window, "rtplan-01.dcm, 1 of 1").mock_single_click(PointerEventButton::Left);
        assert_eq!(selected(&session), ["rtplan-01.dcm"]);
        let plan_id = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        assert_eq!(
            session.selection(),
            Selection::Instances([plan_id].into_iter().collect())
        );
        assert_eq!(
            find(window, "RTPLAN · PLAN01, RP").accessible_item_selected(),
            Some(false)
        );

        // A patient or study row is not selected; the selection stays.
        find(window, "SYN1 · 2026-01-01").mock_single_click(PointerEventButton::Left);
        assert_eq!(selected(&session), ["rtplan-01.dcm"]);

        // Opening more files keeps the selection.
        let other = SessionDir::empty("tree-select-more");
        write_patient(&other, "second", 4, &SessionSpec::SMALL, &SECOND_PATIENT);
        session.open_paths(vec![other.path("second")]);
        assert_eq!(selected(&session), ["rtplan-01.dcm"]);
    }

    #[test]
    fn a_ctrl_click_adds_an_instance_to_the_selection() {
        let dir = SessionDir::new("tree-ctrl-click");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let id = |name: &str| {
            session
                .workspace()
                .files()
                .iter()
                .find(|f| f.location.file_name() == name)
                .unwrap()
                .id
        };
        let (plan, dose) = (id("rtplan-01.dcm"), id("rtdose-01.dcm"));

        find(window, "rtplan-01.dcm, 1 of 1").mock_single_click(PointerEventButton::Left);
        // Ctrl held while the pointer goes down: the dose is added.
        let control = slint::SharedString::from(slint::platform::Key::Control);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: control.clone(),
        });
        find(window, "rtdose-01.dcm, 1 of 1").mock_single_click(PointerEventButton::Left);
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: control });
        assert_eq!(
            session.selection(),
            Selection::Instances([plan, dose].into_iter().collect())
        );
        assert_eq!(
            find(window, "rtdose-01.dcm, 1 of 1").accessible_item_selected(),
            Some(true)
        );
        // The tag table shows the first in load order: the dose, read
        // before the plan.
        assert!(dose < plan);
        assert_eq!(session.shown_file(), Some(dose));

        // Again on the plan takes it out.
        let plan_row = window
            .get_tree_rows()
            .iter()
            .find(|r| r.label == "rtplan-01.dcm")
            .unwrap()
            .index;
        window.invoke_tree_row_ctrl_clicked(plan_row);
        assert_eq!(
            session.selection(),
            Selection::Instances([dose].into_iter().collect())
        );
        assert_eq!(session.shown_file(), Some(dose));
        // A plain click replaces the selection.
        find(window, "rtplan-01.dcm, 1 of 1").mock_single_click(PointerEventButton::Left);
        assert_eq!(
            session.selection(),
            Selection::Instances([plan].into_iter().collect())
        );
    }

    #[test]
    fn only_the_rows_on_screen_are_built() {
        let dir = SessionDir::empty("tree-large");
        let spec = SessionSpec {
            ct_slices: 400,
            image_size: 2,
            ..SessionSpec::SMALL
        };
        write_patient(&dir, "large", 5, &spec, &CORPUS_PATIENT);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("large")]);
        let window = session.window();
        let rows = || -> Vec<PatientTreeRow> { window.get_tree_rows().iter().collect() };
        let ct = rows()
            .into_iter()
            .find(|r| r.label == "CT-Sim · 400 instances")
            .unwrap();
        assert!(!ct.open, "a large series starts closed");
        let closed = rows().len();

        find(window, "Expand CT-Sim · 400 instances").mock_single_click(PointerEventButton::Left);
        // The caret opens the series and selects nothing.
        assert!(matches!(session.selection(), Selection::None));
        assert_eq!(rows().len(), closed + 400);
        assert!(rows().len() > 400);
        slint::platform::update_timers_and_animations();
        let built = built_rows(window).len();
        assert!(built > 0 && built < 40, "{built} rows built");

        find(window, "Collapse CT-Sim · 400 instances").mock_single_click(PointerEventButton::Left);
        assert_eq!(rows().len(), closed);
    }

    #[test]
    fn the_pills_show_the_texts_of_labels_rs() {
        let session = open_session(Rc::default());
        let window = session.window();
        let texts = window.global::<TreeTexts>();
        assert_eq!(texts.get_same_uid(), SAME_UID);
        assert_eq!(texts.get_same_uid_tooltip(), SAME_UID_TOOLTIP);
        assert_eq!(texts.get_group_warning(), NO_PATIENT_ID_WARNING);
        assert_eq!(texts.get_group_warning_tooltip(), NO_PATIENT_ID_TOOLTIP);

        // A file and its copy share a SOP Instance UID: each has the pill.
        let dir = SessionDir::empty("tree-pill-texts");
        let session_files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let plan = session_files
            .iter()
            .find(|f| f.name == "rt/rtplan-01.dcm")
            .unwrap();
        test_corpus::write_files([plan.clone()], &dir.path("patient")).unwrap();
        let copy = test_corpus::copy_at(plan, "exports/old");
        test_corpus::write_files([copy], &dir.path("copies")).unwrap();
        session.open_paths(vec![dir.path("patient"), dir.path("copies")]);
        let pills: Vec<ElementHandle> =
            ElementHandle::find_by_accessible_label(window, SAME_UID).collect();
        assert_eq!(pills.len(), 2);
        for pill in pills {
            assert_eq!(
                pill.accessible_description().as_deref(),
                Some(SAME_UID_TOOLTIP)
            );
        }
    }

    #[test]
    fn the_tree_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::empty("tree-fits");
        write_patient(&dir, "unknown", 6, &SessionSpec::SMALL, &NO_PATIENT_ID);
        let session_files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let plan = session_files
            .iter()
            .find(|f| f.name == "rt/rtplan-01.dcm")
            .unwrap();
        test_corpus::write_files(session_files.clone(), &dir.path("patient")).unwrap();
        let copy = test_corpus::copy_at(plan, "exports/old");
        test_corpus::write_files([copy], &dir.path("copies")).unwrap();
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![
                dir.path("patient"),
                dir.path("copies"),
                dir.path("unknown"),
            ]);
            let window = session.window();
            let panel = find(window, "Patient panel");
            let (panel_at, panel_size) = (panel.absolute_position(), panel.size());
            let mut checked = 0;
            for label in [SAME_UID, NO_PATIENT_ID_WARNING] {
                for element in ElementHandle::find_by_accessible_label(window, label) {
                    let (at, size) = (element.absolute_position(), element.size());
                    assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                    assert!(at.x >= panel_at.x, "{theme:?}: {label} at {at:?}");
                    assert!(
                        at.x + size.width <= panel_at.x + panel_size.width,
                        "{theme:?}: {label} at {at:?} wider than the panel"
                    );
                    checked += 1;
                }
            }
            // Two Same UID pills are on screen; the group is below them and
            // may be scrolled out of view.
            assert!(checked >= 2, "{theme:?}: {checked} pills");
            for row in built_rows(window) {
                let (at, size) = (row.absolute_position(), row.size());
                assert!(at.x >= panel_at.x && at.x + size.width <= panel_at.x + panel_size.width);
                assert!(at.y + size.height <= 700.0 || at.y >= 700.0);
            }
        }
    }

    #[test]
    fn the_status_bar_counts_the_workspace_and_its_skipped_files() {
        let dir = SessionDir::new("tree-status");
        std::fs::write(dir.path("patient/notes.txt"), "Not DICOM.\n").unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient/ct")]);
        assert_eq!(
            session.window().get_status_left(),
            "1 patient · 1 study · 1 series · 3 instances"
        );
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(
            session.window().get_status_left(),
            "1 patient · 1 study · 6 series · 10 instances · 1 skipped"
        );
    }

    #[test]
    fn select_opens_the_closed_series_of_the_instances_it_selects() {
        let dir = SessionDir::empty("tree-select-opens-series");
        let spec = SessionSpec {
            ct_slices: sigiledit_model::OPEN_SERIES_MAX_INSTANCES + 1,
            image_size: 2,
            ..SessionSpec::SMALL
        };
        write_patient(&dir, "p", 9, &spec, &SECOND_PATIENT);
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("p")], &sigiledit_model::StdFs);
        let mut state = TreeState::new();
        state.rebuild(&workspace);
        let labels = |state: &TreeState| -> Vec<String> {
            state
                .model
                .iter()
                .map(|row| row.label.to_string())
                .collect()
        };
        assert!(!labels(&state).contains(&"ct-021.dcm".to_owned()));
        let id = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-021.dcm")
            .unwrap()
            .id;
        state.select(Selection::Instances(vec![id]));
        assert!(labels(&state).contains(&"ct-021.dcm".to_owned()));
        assert_eq!(state.shown_file(), Some(id));
        let selected: Vec<String> = state
            .model
            .iter()
            .filter(|row| row.selected)
            .map(|row| row.label.to_string())
            .collect();
        assert_eq!(selected, ["ct-021.dcm"]);
    }
}
