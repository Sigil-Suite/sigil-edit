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
//! Any rows can be selected, of any kind (story 1044; [`TreeSelection`]):
//! a click selects one row, Shift + click a range, and Ctrl + click (Cmd +
//! click on macOS) adds or removes one. De-identify, Compliance, Write
//! copies and the row's context menu act on every file the selection
//! covers ([`TreeState::selected_files`]); the tag table and Graphics show
//! what [`TreeSelection::shown`] gives. The context menu opens on a
//! right-click, or with the Menu key or Shift+F10 on the row clicked last,
//! which has the keyboard focus.
//!
//! The model is set on the window once and refilled in place, so the list
//! keeps its scroll position when files are added or a series opens.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use sigiledit_model::tree::labels::{
    DotKind, NO_PATIENT_ID_TOOLTIP, NO_PATIENT_ID_WARNING, SAME_UID, SAME_UID_TOOLTIP,
    compliance_issues_text,
};
use sigiledit_model::tree::{self, rows};
use sigiledit_model::{
    BulkScope, Duplicate, Expansion, FileId, PatientTree, RowKey, RowKind, Selection, TreeRow,
    TreeSelection, Workspace, WorkspaceCounts,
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
    /// The rows selected.
    selection: TreeSelection,
    /// What the tag table and Graphics show for it.
    shown: Selection,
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
            selection: TreeSelection::new(),
            shown: Selection::None,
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

    /// What the tag table, Graphics and the reference graph show for the
    /// selection: see [`TreeSelection::shown`].
    pub fn selection(&self) -> &Selection {
        &self.shown
    }

    /// The rows selected, of any kind.
    pub fn rows_selected(&self) -> &TreeSelection {
        &self.selection
    }

    /// Every file the selection covers, once each, in the tree's order: a
    /// patient's, study's or series' files, and each file selected. What
    /// *Selected files* in De-identify and Compliance holds, and what Write
    /// copies and the context menu act on.
    pub fn selected_files(&self) -> Vec<FileId> {
        self.selection.files(&self.tree)
    }

    /// The two files Compare… and View › Compare Files… compare (story
    /// 1047), the first on the left: `None` unless the selection covers
    /// exactly two files ([`Self::selected_files`]). Two files selected
    /// alone keep the order they were selected in, so the file selected
    /// first is on the left; two files covered otherwise, as by a series of
    /// two slices, are in the tree's order.
    pub fn compare_pair(&self) -> Option<[FileId; 2]> {
        let [first, second] = self.selected_files()[..] else {
            return None;
        };
        match &self.shown {
            Selection::Instances(ids)
                if ids.len() == 2 && ids.contains(&first) && ids.contains(&second) =>
            {
                Some([ids[0], ids[1]])
            }
            _ => Some([first, second]),
        }
    }

    /// The files File › Close Patient and the context menu's *Close* close
    /// (story 1046): every file under the topmost patients, studies and
    /// series selected ([`TreeSelection::topmost`]). Empty while only files
    /// are selected, or nothing.
    pub fn files_to_close(&self) -> Vec<FileId> {
        self.selection.files_of_topmost(&self.tree)
    }

    /// Whether Close has anything to close: a patient, study or series is
    /// selected.
    pub fn can_close(&self) -> bool {
        !self.selection.topmost(&self.tree).is_empty()
    }

    /// The file the tag table shows for the selection: the first selected
    /// instance in load order, or a selected series' first instance.
    pub fn shown_file(&self) -> Option<FileId> {
        match &self.shown {
            Selection::None => None,
            Selection::Instances(ids) => ids.iter().min().copied(),
            Selection::Series(key) => self
                .tree
                .find_series(key)
                .and_then(|series| series.instances.first())
                .map(|instance| instance.id),
        }
    }

    /// Where `file` is in its series, for the tag header's *Instance N of
    /// M*: its 1-based place among the series' instances, and how many the
    /// series has. A file alone in its series, as an RT Plan usually is, is
    /// instance 1 of 1. `None` for a file the tree does not hold.
    pub fn instance_position(&self, file: FileId) -> Option<(usize, usize)> {
        self.tree.series().find_map(|series| {
            series
                .instances
                .iter()
                .position(|instance| instance.id == file)
                .map(|index| (index + 1, series.instances.len()))
        })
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
        let before = std::mem::replace(&mut self.tree, tree::build(workspace));
        self.duplicates = tree::duplicate_sop_uids(workspace);
        self.pending = workspace.pending_files();
        self.counts = rows::counts(&self.tree, workspace);
        self.selection.regroup(&before, &self.tree);
        self.refresh();
    }

    /// A click on row `index`: selects it alone, whatever its kind but the
    /// *(no Patient ID)* group, which is never selected.
    pub fn click(&mut self, index: usize) {
        if self.selection.click(&self.keys, index) {
            self.refresh();
        }
    }

    /// Shift + click on row `index`: selects the rows from the anchor, the
    /// row last clicked or Ctrl-clicked, to it.
    pub fn shift_click(&mut self, index: usize) {
        if self.selection.shift_click(&self.keys, index) {
            self.refresh();
        }
    }

    /// A Ctrl-click (Cmd-click on macOS) on row `index`: adds the row to the
    /// selection or takes it out, whatever its kind, the rest kept; so two
    /// files can be selected to compare.
    pub fn ctrl_click(&mut self, index: usize) {
        if self.selection.ctrl_click(&self.keys, index) {
            self.refresh();
        }
    }

    /// The context menu opens on row `index`: a row outside the selection
    /// is selected first, as a click selects it; a row in it keeps the
    /// selection, which the menu then acts on. Gives whether the selection
    /// changed.
    pub fn context_open(&mut self, index: usize) -> bool {
        let changed = self.selection.context_open(&self.keys, index);
        if changed {
            self.refresh();
        }
        changed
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
        self.selection = TreeSelection::of(&selection);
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

    /// What Edit › Bulk Edit Selection… and De-identify act on: one series
    /// selected alone, or else every file the selection covers
    /// ([`Self::selected_files`]). `None` when it covers none.
    pub fn selection_scope(&self) -> Option<BulkScope> {
        if let [RowKey::Series(key)] = self.selection.keys() {
            return Some(BulkScope::Series(key.clone()));
        }
        let files = self.selected_files();
        (!files.is_empty()).then_some(BulkScope::Files(files))
    }

    /// The file whose folder *Show in folder* on row `index` opens: the
    /// row's file, or the first file under a patient, study or series.
    pub fn first_file_at(&self, index: usize) -> Option<FileId> {
        let key = self.keys.get(index)?;
        TreeSelection::of_rows([key.clone()])
            .files(&self.tree)
            .first()
            .copied()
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
        self.shown = self.selection.shown(&self.tree);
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
        // With as many rows as before, as when the selection changes, the
        // rows that changed are set in place: the rows drawn stay, so a
        // row's context menu, opening as its row is selected, still shows.
        if self.model.row_count() == rows.len() {
            for (index, row) in rows.into_iter().enumerate() {
                if self.model.row_data(index).as_ref() != Some(&row) {
                    self.model.set_row_data(index, row);
                }
            }
        } else {
            self.model.set_vec(rows);
        }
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
    fn clicking_a_row_selects_it() {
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

        // Opening more files keeps the selection.
        let other = SessionDir::empty("tree-select-more");
        write_patient(&other, "second", 4, &SessionSpec::SMALL, &SECOND_PATIENT);
        session.open_paths(vec![other.path("second")]);
        assert_eq!(selected(&session), ["rtplan-01.dcm"]);

        // A study row, and a patient row, are selected too (story 1044); the
        // tag table shows their first series.
        find(window, "SYN1 · 2026-01-01").mock_single_click(PointerEventButton::Left);
        assert_eq!(selected(&session), ["SYN1 · 2026-01-01"]);
        assert!(matches!(session.selection(), Selection::Series(_)));
        assert_eq!(session.selected_files().len(), 10);
        find(window, "SYNTHETIC^CORPUS, SYN-CORPUS-0001")
            .mock_single_click(PointerEventButton::Left);
        assert_eq!(selected(&session), ["SYNTHETIC^CORPUS"]);
        assert!(session.shown_file().is_some());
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

    /// The HNC_001-shaped patient (Feature F16, decision 2), its CT made
    /// small, in `patient/`, and a second patient in `second/`, opened in
    /// a session that records the files it is asked to show in their folder.
    fn hnc_and_second(
        test: &str,
    ) -> (
        SessionDir,
        crate::Session,
        Rc<crate::test_support::FakeLinks>,
    ) {
        hnc_and_second_with(test, |_| Rc::default())
    }

    /// [`hnc_and_second`], with the picker `picker` gives for the folder.
    fn hnc_and_second_with(
        test: &str,
        picker: impl FnOnce(&SessionDir) -> Rc<crate::test_support::FakePicker>,
    ) -> (
        SessionDir,
        crate::Session,
        Rc<crate::test_support::FakeLinks>,
    ) {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        let dir = SessionDir::with_files(
            test,
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        write_patient(&dir, "second", 21, &SessionSpec::SMALL, &SECOND_PATIENT);
        let links = Rc::new(crate::test_support::FakeLinks::default());
        let session = crate::test_support::open_session_with_links(picker(&dir), links.clone());
        session.open_paths(vec![dir.path("patient"), dir.path("second")]);
        (dir, session, links)
    }

    /// The rows listed now.
    fn tree_rows(session: &crate::Session) -> Vec<PatientTreeRow> {
        session.window().get_tree_rows().iter().collect()
    }

    /// The first row whose label is `label`, from row `from` on.
    fn row_from(session: &crate::Session, from: usize, label: &str) -> PatientTreeRow {
        tree_rows(session)
            .into_iter()
            .skip(from)
            .find(|row| row.label == label)
            .unwrap_or_else(|| panic!("a row {label:?}"))
    }

    /// The indexes of the rows selected.
    fn selected_rows(session: &crate::Session) -> Vec<i32> {
        tree_rows(session)
            .iter()
            .filter(|row| row.selected)
            .map(|row| row.index)
            .collect()
    }

    /// Clicks the row drawn for `row` with `key` held.
    fn click_holding(
        window: &crate::ui::AppWindow,
        key: slint::platform::Key,
        row: &PatientTreeRow,
    ) {
        let key = slint::SharedString::from(key);
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        find(window, &row.accessible).mock_single_click(PointerEventButton::Left);
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
    }

    /// Right-clicks the row drawn for `row`, which opens its context menu.
    fn right_click(window: &crate::ui::AppWindow, row: &PatientTreeRow) {
        find(window, &row.accessible).mock_single_click(PointerEventButton::Right);
        slint::platform::update_timers_and_animations();
    }

    /// The titles of the context menu's items on screen.
    fn menu_titles(window: &crate::ui::AppWindow) -> Vec<String> {
        let mut titles = Vec::new();
        for item in ElementHandle::find_by_element_type_name(window, "MenuItemBase") {
            item.visit_descendants(|element| {
                if element.type_name().as_deref() == Some("Text")
                    && let Some(label) = element.accessible_label()
                    && !label.is_empty()
                {
                    titles.push(label.to_string());
                }
                std::ops::ControlFlow::<()>::Continue(())
            });
        }
        titles
    }

    /// Clicks the context menu's item `title`.
    fn choose(window: &crate::ui::AppWindow, title: &str) {
        let mut found = None;
        for item in ElementHandle::find_by_element_type_name(window, "MenuItemBase") {
            item.visit_descendants(|element| {
                if element.type_name().as_deref() == Some("Text")
                    && element.accessible_label().as_deref() == Some(title)
                {
                    found = Some(element);
                    return std::ops::ControlFlow::Break(());
                }
                std::ops::ControlFlow::Continue(())
            });
        }
        found
            .unwrap_or_else(|| panic!("a menu item {title:?}"))
            .mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    /// Closes the context menu, if one is open.
    fn close_menu(window: &crate::ui::AppWindow) {
        let escape = slint::SharedString::from(slint::platform::Key::Escape);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: escape.clone(),
        });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: escape });
        slint::platform::update_timers_and_animations();
    }

    /// Presses `keys` together, the first held down first, and lets them
    /// go.
    fn press_keys(window: &crate::ui::AppWindow, keys: &[slint::platform::Key]) {
        let keys: Vec<slint::SharedString> = keys.iter().map(|&key| key.into()).collect();
        for key in &keys {
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        }
        for key in keys.into_iter().rev() {
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: key });
        }
        slint::platform::update_timers_and_animations();
    }

    // The keyboard opens a row's context menu too: the row clicked last has
    // the focus, and the Menu key, or Shift+F10, opens its menu, the row
    // selected first when it is outside the selection, as a right-click
    // does. F10 alone does not.
    #[test]
    fn the_menu_key_or_shift_f10_opens_the_focused_rows_menu() {
        use slint::platform::Key;
        let (_dir, session, _) = hnc_and_second("tree-menu-key");
        let window = session.window();
        let ct = row_from(&session, 0, "IMRT HN · 6 instances");
        let plan = row_from(&session, 0, "rtplan-1.dcm");
        find(window, &plan.accessible).mock_single_click(PointerEventButton::Left);
        // The selection moves elsewhere without a click on the tree.
        window.invoke_tree_row_clicked(ct.index);
        assert_eq!(selected_rows(&session), [ct.index]);
        press_keys(window, &[Key::Menu]);
        assert_eq!(
            menu_titles(window),
            [
                "De-identify…",
                "Check compliance…",
                "Compare…",
                "Show in folder"
            ]
        );
        assert_eq!(selected_rows(&session), [plan.index], "selected first");
        close_menu(window);
        assert!(menu_titles(window).is_empty());

        find(window, &ct.accessible).mock_single_click(PointerEventButton::Left);
        press_keys(window, &[Key::F10]);
        assert!(menu_titles(window).is_empty(), "F10 alone");
        press_keys(window, &[Key::Shift, Key::F10]);
        assert!(
            menu_titles(window).contains(&"Bulk Edit Series…".to_owned()),
            "{:?}",
            menu_titles(window)
        );
        close_menu(window);
    }

    // Story 1044: Shift + click selects the range of rows from the row
    // clicked to the row Shift-clicked, any kind of row, on the HNC_001-
    // shaped patient; the files it covers are its own.
    #[test]
    fn a_shift_click_selects_a_range_of_rows() {
        let (_dir, session, _) = hnc_and_second("tree-shift-click");
        let window = session.window();
        let ct = row_from(&session, 0, "IMRT HN · 6 instances");
        let third = row_from(&session, 0, "ct-003.dcm");
        find(window, &ct.accessible).mock_single_click(PointerEventButton::Left);
        click_holding(window, slint::platform::Key::Shift, &third);
        assert_eq!(
            selected_rows(&session),
            (ct.index..=third.index).collect::<Vec<_>>()
        );
        // The series covers its six slices; the slices in the range are
        // among them.
        assert_eq!(session.selected_files().len(), 6);
        assert_eq!(window.get_tree_selected_files(), 6);
        // From the same anchor, back up to the patient row.
        let patient = &tree_rows(&session)[0];
        click_holding(window, slint::platform::Key::Shift, patient);
        assert_eq!(selected_rows(&session), (0..=ct.index).collect::<Vec<_>>());
        assert_eq!(
            find(window, &patient.accessible).accessible_item_selected(),
            Some(true)
        );
        // The patient covers all its files.
        let spec_files = 6 + 1 + 3 + 3;
        assert_eq!(session.selected_files().len(), spec_files);
    }

    // Story 1044: Ctrl + click adds a row of any kind, or takes it out;
    // Cmd + click, which Slint reports as Meta, does the same on macOS.
    #[test]
    fn ctrl_or_cmd_click_adds_or_removes_one_row() {
        let (_dir, session, _) = hnc_and_second("tree-ctrl-cmd-click");
        let window = session.window();
        let rows = tree_rows(&session);
        let (patient, study) = (&rows[0], &rows[1]);
        let plan = row_from(&session, 0, "rtplan-1.dcm");
        find(window, &plan.accessible).mock_single_click(PointerEventButton::Left);
        click_holding(window, slint::platform::Key::Control, study);
        assert_eq!(selected_rows(&session), [study.index, plan.index]);
        click_holding(window, slint::platform::Key::Meta, patient);
        assert_eq!(
            selected_rows(&session),
            [patient.index, study.index, plan.index]
        );
        // Again takes each out.
        click_holding(window, slint::platform::Key::Meta, study);
        click_holding(window, slint::platform::Key::Control, patient);
        assert_eq!(selected_rows(&session), [plan.index]);
        assert_eq!(session.selected_files().len(), 1);
    }

    // Story 1044: right-clicking a row outside the selection selects it
    // first; right-clicking a row in it keeps the selection.
    #[test]
    fn a_right_click_selects_a_row_outside_the_selection_only() {
        let (_dir, session, _) = hnc_and_second("tree-right-click");
        let window = session.window();
        let ct = row_from(&session, 0, "IMRT HN · 6 instances");
        let second = row_from(&session, 0, "ct-002.dcm");
        let plan = row_from(&session, 0, "rtplan-1.dcm");
        find(window, &second.accessible).mock_single_click(PointerEventButton::Left);
        click_holding(window, slint::platform::Key::Control, &plan);
        right_click(window, &plan);
        assert!(menu_titles(window).contains(&"De-identify…".to_owned()));
        assert_eq!(selected_rows(&session), [second.index, plan.index]);
        close_menu(window);
        right_click(window, &ct);
        assert_eq!(selected_rows(&session), [ct.index]);
        assert!(matches!(session.selection(), Selection::Series(_)));
        close_menu(window);
    }

    // Story 1044: the menu on a patient, study or series has Close; on a
    // file it does not. Close is enabled there (story 1046). Compare… is
    // enabled only with exactly two files selected (story 1047). Show in
    // folder shows the file's folder, and is not offered where the build
    // cannot (the web).
    #[test]
    fn the_context_menu_offers_its_items_by_row_kind() {
        let (dir, session, links) = hnc_and_second("tree-context-menu");
        let window = session.window();
        let closed = Rc::new(std::cell::Cell::new(0));
        let compared = Rc::new(std::cell::Cell::new(0));
        let counter = closed.clone();
        window.on_tree_close(move |_| counter.set(counter.get() + 1));
        let counter = compared.clone();
        window.on_tree_compare(move |_| counter.set(counter.get() + 1));
        let rows = tree_rows(&session);
        let ct = row_from(&session, 0, "IMRT HN · 6 instances");
        let plan = row_from(&session, 0, "rtplan-1.dcm");
        let dose = row_from(&session, 0, "rtdose-1.dcm");

        for row in [&rows[0], &rows[1], &ct] {
            right_click(window, row);
            let titles = menu_titles(window);
            for title in [
                "Regenerate UIDs…",
                "Close",
                "De-identify…",
                "Check compliance…",
                "Compare…",
                "Show in folder",
            ] {
                assert!(
                    titles.contains(&title.to_owned()),
                    "{title} on {}: {titles:?}",
                    row.label
                );
            }
            assert!(titles.iter().any(|t| t.starts_with("Bulk Edit")));
            // Close is enabled: choosing it raises `tree-close`.
            let before = closed.get();
            choose(window, "Close");
            assert_eq!(closed.get(), before + 1, "Close on {}", row.label);
            close_menu(window);
        }
        right_click(window, &plan);
        let titles = menu_titles(window);
        assert_eq!(
            titles,
            [
                "De-identify…",
                "Check compliance…",
                "Compare…",
                "Show in folder"
            ]
        );
        // Show in folder shows the plan file itself.
        choose(window, "Show in folder");
        assert_eq!(
            links.shown.borrow().as_slice(),
            [dir.path("patient/rt/rtplan-1.dcm")]
        );

        // One file: Compare… is disabled.
        right_click(window, &plan);
        choose(window, "Compare…");
        assert_eq!(compared.get(), 0, "disabled with one file");
        close_menu(window);
        // Two files: it is enabled (story 1047).
        click_holding(window, slint::platform::Key::Control, &dose);
        assert_eq!(window.get_tree_selected_files(), 2);
        right_click(window, &dose);
        choose(window, "Compare…");
        assert_eq!(compared.get(), 1);
        // Three files: disabled again.
        click_holding(window, slint::platform::Key::Control, &ct);
        assert_eq!(window.get_tree_selected_files(), 8);
        right_click(window, &dose);
        choose(window, "Compare…");
        assert_eq!(compared.get(), 1);
        close_menu(window);

        // On a series, Show in folder shows its first file.
        find(window, &ct.accessible).mock_single_click(PointerEventButton::Left);
        right_click(window, &ct);
        choose(window, "Show in folder");
        assert_eq!(
            links.shown.borrow().last(),
            Some(&dir.path("patient/ct/ct-001.dcm"))
        );

        // Where it cannot show a folder, the item is not offered.
        window.set_can_show_in_folder(false);
        right_click(window, &plan);
        assert!(!menu_titles(window).contains(&"Show in folder".to_owned()));
        close_menu(window);
    }

    /// The workspace's files as they are now, to show nothing changed them.
    fn files_now(session: &crate::Session) -> Vec<sigiledit_dicom::DicomFile> {
        session
            .workspace()
            .files()
            .iter()
            .map(|f| f.file.clone())
            .collect()
    }

    // Story 1047: with two files selected, the menu's Compare… opens
    // Compare files on them, the file selected first on the left, and
    // changes no file.
    #[test]
    fn compare_in_the_menu_opens_compare_files_on_the_two_files() {
        let (_dir, session, _) = hnc_and_second("tree-menu-compare");
        let window = session.window();
        let before = files_now(&session);
        let first = row_from(&session, 0, "rtplan-3.dcm");
        let second = row_from(&session, 0, "rtplan-1.dcm");
        find(window, &first.accessible).mock_single_click(PointerEventButton::Left);
        click_holding(window, slint::platform::Key::Control, &second);
        right_click(window, &second);
        choose(window, "Compare…");
        assert!(session.main_view_is_compare());
        assert_eq!(
            window.get_compare_header(),
            "rtplan-3.dcm (rt) vs rtplan-1.dcm (rt)"
        );
        assert_eq!(window.get_compare_message(), "");
        assert!(session.compare_diff().is_some_and(|d| d.differences > 0));
        assert!(exists(window, "Compare files"));
        // Leaving the view and toggling *Differences only* change nothing.
        window.invoke_compare_toggle_differences_only();
        window.invoke_compare_back();
        assert_eq!(files_now(&session), before);
        assert!(session.workspace().pending().is_empty());
    }

    // Story 1047: a series of two slices is two files: Compare… compares
    // them in the tree's order. With a third file selected it is disabled,
    // and choosing it leaves the view as it was.
    #[test]
    fn compare_in_the_menu_takes_a_series_of_two_and_not_three_files() {
        let spec = test_corpus::HncSpec {
            ct_slices: 2,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        let dir = SessionDir::with_files(
            "tree-menu-compare-series",
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let ct = row_from(&session, 0, "IMRT HN · 2 instances");
        right_click(window, &ct);
        assert_eq!(window.get_tree_selected_files(), 2);
        choose(window, "Compare…");
        assert!(session.main_view_is_compare());
        assert_eq!(
            window.get_compare_header(),
            "ct-001.dcm (ct) vs ct-002.dcm (ct)"
        );
        window.invoke_compare_back();
        // A plan as well: three files.
        let plan = row_from(&session, 0, "rtplan-1.dcm");
        click_holding(window, slint::platform::Key::Control, &plan);
        assert_eq!(window.get_tree_selected_files(), 3);
        right_click(window, &plan);
        choose(window, "Compare…");
        close_menu(window);
        assert_eq!(window.get_main_view(), crate::ui::MainView::Tags);
        // Even raised, it does nothing with three files.
        window.invoke_tree_compare(plan.index);
        assert_eq!(window.get_main_view(), crate::ui::MainView::Tags);
    }

    // Story 1044: De-identify… and Check compliance… in the menu act on
    // the selection: every file it covers, across patients.
    #[test]
    fn the_menu_acts_on_every_file_the_selection_covers() {
        let (dir, session, _) = hnc_and_second_with("tree-menu-actions", |dir| {
            Rc::new(crate::test_support::FakePicker {
                output_folder: Some(dir.path("out")),
                ..crate::test_support::FakePicker::default()
            })
        });
        let window = session.window();
        let rows = tree_rows(&session);
        // The HNC patient, and a file under the second patient.
        let second_patient = rows
            .iter()
            .position(|row| row.label == "SYNTHETIC^SECOND")
            .unwrap();
        let plan = row_from(&session, second_patient, "rtplan-01.dcm");
        window.invoke_tree_row_clicked(0);
        window.invoke_tree_row_ctrl_clicked(plan.index);
        let files = session.selected_files();
        assert_eq!(files.len(), 6 + 1 + 3 + 3 + 1);
        right_click(window, &rows[0]);
        choose(window, "Check compliance…");
        assert_eq!(window.get_main_view(), crate::ui::MainView::Compliance);
        assert_eq!(
            window.get_compliance_scope_text(),
            format!("Scope: Selected files ({} objects)", 6 + 1 + 3 + 3 + 1 - 5)
        );
        window.set_main_view(crate::ui::MainView::Tags);
        // Right-clicking the patient again, inside the selection, keeps it.
        right_click(window, &rows[0]);
        choose(window, "De-identify…");
        assert!(window.get_deid_open());
        let scopes: Vec<String> = window
            .get_deid_scopes()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            scopes[1], "Selected files · 9 series · 14 files · 2 patients",
            "{scopes:?}"
        );
        // It opens on the selection, so writing at once acts on exactly the
        // selected files: all of the HNC patient's and the second
        // patient's plan, in a folder per patient.
        assert_eq!(window.get_deid_scope_index(), 1);
        window.invoke_deid_choose_output_folder();
        assert!(window.get_deid_can_run());
        window.invoke_deid_confirmed();
        assert!(!window.get_deid_result_failed());
        let mut written = Vec::new();
        let mut folders = Vec::new();
        for patient in std::fs::read_dir(dir.path("out")).unwrap() {
            let patient = patient.unwrap().path();
            folders.push(patient.clone());
            let mut stack = vec![patient];
            while let Some(at) = stack.pop() {
                for entry in std::fs::read_dir(&at).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        stack.push(path);
                    } else {
                        written.push(path);
                    }
                }
            }
        }
        assert_eq!(written.len(), files.len(), "{written:?}");
        assert_eq!(folders.len(), 2, "{folders:?}");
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
