// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The patient tree's rows as drawn: which series are open, what is
//! selected, and the workspace counts for the status bar.
//!
//! - Patient, group and study rows are always open and have no caret.
//! - A series starts open unless it has more than
//!   [`OPEN_SERIES_MAX_INSTANCES`] instances; one that holds a duplicate SOP
//!   Instance UID always starts open, so both *Same UID* rows show. The
//!   user's own choices ([`Expansion`]) are kept across rebuilds.
//! - A series holding a file with a pending edit has the pending dot
//!   ([`DotKind::Pending`]); its instances keep their series' colour.
//! - One series, or a set of instances, is selected ([`Selection`]).
//!   Selection is by [`SeriesKey`] and [`FileId`], which do not change when
//!   more files are opened.
//!
//! Only the rows of open series are listed, so a UI drawing these rows in a
//! virtualized list builds the rows on screen and no more.

use std::collections::{HashMap, HashSet};

use crate::workspace::{FileId, Workspace};

use super::labels::{self, DotKind};
use super::{Duplicate, PatientKey, PatientTree, SeriesKey, SeriesNode};

/// A series with more instances than this starts collapsed.
pub const OPEN_SERIES_MAX_INSTANCES: usize = 20;

/// Which series are open: the default, unless the user opened or closed
/// one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expansion {
    overrides: HashMap<SeriesKey, bool>,
}

impl Expansion {
    /// No choices made: every series as its default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `series` starts open: when it is small enough, or holds a
    /// file in `duplicates`.
    pub fn default_open(series: &SeriesNode, duplicates: &HashMap<FileId, Duplicate>) -> bool {
        series.instances.len() <= OPEN_SERIES_MAX_INSTANCES
            || series
                .instances
                .iter()
                .any(|instance| duplicates.contains_key(&instance.id))
    }

    /// Whether `series` is open now.
    pub fn is_open(&self, series: &SeriesNode, duplicates: &HashMap<FileId, Duplicate>) -> bool {
        self.overrides
            .get(&series.key)
            .copied()
            .unwrap_or_else(|| Self::default_open(series, duplicates))
    }

    /// Opens `series` if it is closed, and closes it if it is open.
    pub fn toggle(&mut self, series: &SeriesNode, duplicates: &HashMap<FileId, Duplicate>) {
        let open = self.is_open(series, duplicates);
        self.overrides.insert(series.key.clone(), !open);
    }

    /// Opens `series`, whether it was open or closed: to show an instance
    /// selected from elsewhere, such as Find in all files.
    pub fn open(&mut self, series: &SeriesNode) {
        self.overrides.insert(series.key.clone(), true);
    }
}

/// What is selected in the tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Selection {
    /// Nothing.
    #[default]
    None,
    /// One series.
    Series(SeriesKey),
    /// One or more instances, each once, in the order they were selected:
    /// the click first, then each Ctrl/Cmd-click. Compare Files puts the
    /// first-selected on the left.
    Instances(Vec<FileId>),
}

impl Selection {
    /// What a single click on the row `key` selects: the series or the
    /// instance, replacing what was selected. `None` for a patient, group or
    /// study row, which cannot be selected.
    pub fn clicked(key: &RowKey) -> Option<Selection> {
        match key {
            RowKey::Series(series) => Some(Selection::Series(series.clone())),
            RowKey::Instance(id) => Some(Selection::Instances(vec![*id])),
            RowKey::Patient(_) | RowKey::Study { .. } => None,
        }
    }

    /// What a Ctrl-click (Cmd-click on macOS) on the row `key` selects,
    /// starting from `self`: an instance is added to the selected
    /// instances, or taken out of them when it is already there, and taking
    /// the last one out selects nothing. On a series, or while a series is
    /// selected, it selects as a single click does. `None` for a row that
    /// cannot be selected.
    pub fn toggled(&self, key: &RowKey) -> Option<Selection> {
        match (self, key) {
            (Selection::Instances(ids), RowKey::Instance(id)) => {
                let mut ids = ids.clone();
                match ids.iter().position(|selected| selected == id) {
                    Some(at) => {
                        ids.remove(at);
                    }
                    None => ids.push(*id),
                }
                Some(if ids.is_empty() {
                    Selection::None
                } else {
                    Selection::Instances(ids)
                })
            }
            _ => Selection::clicked(key),
        }
    }

    /// Whether the row `key` is selected.
    pub fn contains(&self, key: &RowKey) -> bool {
        match (self, key) {
            (Selection::Series(selected), RowKey::Series(series)) => selected == series,
            (Selection::Instances(ids), RowKey::Instance(id)) => ids.contains(id),
            _ => false,
        }
    }
}

/// The kind of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowKind {
    /// A patient.
    Patient,
    /// The *(no Patient ID)* group.
    Group,
    /// A study.
    Study,
    /// A series.
    Series,
    /// An instance: one open file.
    Instance,
}

/// Which node a row shows, for handling clicks on it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// A patient, or the *(no Patient ID)* group.
    Patient(PatientKey),
    /// A study.
    Study {
        /// Its patient.
        patient: PatientKey,
        /// Its Study Instance UID.
        uid: String,
    },
    /// A series.
    Series(SeriesKey),
    /// An instance.
    Instance(FileId),
}

/// One row on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    /// What the row is.
    pub kind: RowKind,
    /// Its level: 0 for a patient, up to 3 for an instance.
    pub depth: usize,
    /// Its label.
    pub label: String,
    /// For a file that shares its SOP Instance UID, after the first: where
    /// it is, in muted text. Otherwise empty.
    pub location: String,
    /// The muted text at the right: the Patient ID, the modality code, or
    /// the instance's place in its series.
    pub right: String,
    /// Its dot, for a series or an instance.
    pub dot: Option<DotKind>,
    /// Whether it has a caret: series rows only.
    pub has_caret: bool,
    /// Whether it is open, showing its children.
    pub open: bool,
    /// Whether it is selected.
    pub selected: bool,
    /// Whether it carries the *Same UID* pill.
    pub same_uid: bool,
    /// Whether it carries the *(no Patient ID)* group's warning.
    pub group_warning: bool,
    /// For a series, how many compliance issues its files have: the
    /// warning pill's count when not 0.
    pub issues: usize,
    /// The node it shows.
    pub key: RowKey,
    /// Its accessible label: the label, the location, the right-hand text,
    /// *Same UID* when marked and *pending* for the pending dot, joined with
    /// `, `. A series' compliance issues are not in it, so it names the row
    /// the same while they come and go: the pill reads them out.
    pub accessible: String,
}

impl TreeRow {
    fn new(kind: RowKind, depth: usize, label: String, key: RowKey) -> Self {
        TreeRow {
            kind,
            depth,
            label,
            location: String::new(),
            right: String::new(),
            dot: None,
            has_caret: false,
            open: true,
            selected: false,
            same_uid: false,
            group_warning: false,
            issues: 0,
            key,
            accessible: String::new(),
        }
    }

    /// Fills in the accessible label from the row's texts.
    fn finish(mut self, selection: &Selection) -> Self {
        self.selected = selection.contains(&self.key);
        let mut parts = vec![self.label.as_str()];
        for part in [self.location.as_str(), self.right.as_str()] {
            if !part.is_empty() {
                parts.push(part);
            }
        }
        if self.same_uid {
            parts.push(labels::SAME_UID);
        }
        if self.group_warning {
            parts.push(labels::NO_PATIENT_ID_WARNING);
        }
        if self.dot == Some(DotKind::Pending) {
            parts.push(labels::PENDING);
        }
        self.accessible = parts.join(", ");
        self
    }
}

/// The rows on screen, in order: every patient and study, every series,
/// and the instances of the open series. A series holding a file in
/// `pending`, the files with a pending edit, has the pending dot.
pub fn rows(
    tree: &PatientTree,
    expansion: &Expansion,
    selection: &Selection,
    duplicates: &HashMap<FileId, Duplicate>,
    pending: &HashSet<FileId>,
) -> Vec<TreeRow> {
    rows_with_issues(
        tree,
        expansion,
        selection,
        duplicates,
        pending,
        &HashMap::new(),
    )
}

/// [`rows`], each series counting the compliance issues of its files in
/// `issues`, the number of findings of each file that has any.
pub fn rows_with_issues(
    tree: &PatientTree,
    expansion: &Expansion,
    selection: &Selection,
    duplicates: &HashMap<FileId, Duplicate>,
    pending: &HashSet<FileId>,
    issues: &HashMap<FileId, usize>,
) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for patient in &tree.patients {
        let kind = if patient.key.is_patient() {
            RowKind::Patient
        } else {
            RowKind::Group
        };
        let mut row = TreeRow::new(
            kind,
            0,
            patient.label.clone(),
            RowKey::Patient(patient.key.clone()),
        );
        row.right = patient.right.clone();
        row.group_warning = kind == RowKind::Group;
        rows.push(row.finish(selection));

        for study in &patient.studies {
            let key = RowKey::Study {
                patient: patient.key.clone(),
                uid: study.uid.clone(),
            };
            rows.push(TreeRow::new(RowKind::Study, 1, study.label.clone(), key).finish(selection));

            for series in &study.series {
                let open = expansion.is_open(series, duplicates);
                let mut row = TreeRow::new(
                    RowKind::Series,
                    2,
                    series.label.clone(),
                    RowKey::Series(series.key.clone()),
                );
                row.right = series.code.clone();
                let edited = series
                    .instances
                    .iter()
                    .any(|instance| pending.contains(&instance.id));
                row.dot = Some(if edited { DotKind::Pending } else { series.dot });
                row.issues = series
                    .instances
                    .iter()
                    .filter_map(|instance| issues.get(&instance.id))
                    .sum();
                row.has_caret = true;
                row.open = open;
                rows.push(row.finish(selection));
                if !open {
                    continue;
                }

                let total = series.instances.len();
                for (index, instance) in series.instances.iter().enumerate() {
                    let mut row = TreeRow::new(
                        RowKind::Instance,
                        3,
                        instance.file_name.clone(),
                        RowKey::Instance(instance.id),
                    );
                    row.right = labels::instance_position(index, total);
                    row.dot = Some(series.dot);
                    if let Some(duplicate) = duplicates.get(&instance.id) {
                        row.same_uid = true;
                        row.location = duplicate.location.clone().unwrap_or_default();
                    }
                    rows.push(row.finish(selection));
                }
            }
        }
    }
    rows
}

/// What the workspace holds, for the status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceCounts {
    /// Patients. The *(no Patient ID)* group is not one.
    pub patients: usize,
    /// Studies, those in the group included.
    pub studies: usize,
    /// Series, those in the group included.
    pub series: usize,
    /// Instances: every open file.
    pub instances: usize,
    /// Files the opens so far skipped, each counted once.
    pub skipped: usize,
}

/// The counts of `tree`, and the skipped files of `workspace`.
pub fn counts(tree: &PatientTree, workspace: &Workspace) -> WorkspaceCounts {
    let mut counts = WorkspaceCounts {
        skipped: workspace.skipped_count(),
        ..WorkspaceCounts::default()
    };
    for patient in &tree.patients {
        if patient.key.is_patient() {
            counts.patients += 1;
        }
        counts.studies += patient.studies.len();
        for study in &patient.studies {
            counts.series += study.series.len();
            counts.instances += study
                .series
                .iter()
                .map(|series| series.instances.len())
                .sum::<usize>();
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{files_of, workspace_of};
    use crate::tree::{build, duplicate_sop_uids};
    use test_corpus::{NO_PATIENT_ID, SECOND_PATIENT, SessionSpec};

    fn big_series_spec() -> SessionSpec {
        SessionSpec {
            ct_slices: OPEN_SERIES_MAX_INSTANCES + 1,
            image_size: 2,
            ..SessionSpec::SMALL
        }
    }

    fn labels(rows: &[TreeRow]) -> Vec<String> {
        rows.iter().map(|row| row.accessible.clone()).collect()
    }

    #[test]
    fn rows_are_listed_patient_study_series_instance() {
        let files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let tree = build(&workspace_of(&[("p", &files)]));
        let rows = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &HashSet::new(),
        );
        let kinds: Vec<(RowKind, usize)> = rows.iter().take(4).map(|r| (r.kind, r.depth)).collect();
        assert_eq!(
            kinds,
            [
                (RowKind::Patient, 0),
                (RowKind::Study, 1),
                (RowKind::Series, 2),
                (RowKind::Instance, 3),
            ]
        );
        // One patient, one study, six series and ten instances.
        assert_eq!(rows.len(), 1 + 1 + 6 + 10);
        assert_eq!(
            labels(&rows)[..4],
            [
                "SYNTHETIC^CORPUS, SYN-CORPUS-0001",
                "SYN1 · 2026-01-01",
                "CT-Sim · 3 instances, CT",
                "ct-001.dcm, 1 of 3",
            ]
        );
        assert!(!rows[0].has_caret && !rows[1].has_caret && rows[2].has_caret);
        assert_eq!(rows[2].dot, Some(DotKind::Image));
        assert_eq!(rows[0].dot, None);
        let plan = rows.iter().find(|r| r.label == "rtplan-01.dcm").unwrap();
        assert_eq!(plan.right, "1 of 1");
        assert_eq!(plan.dot, Some(DotKind::Rt));
    }

    // @req-13.0 @unit: a series counts the compliance issues of its files;
    // the count stays out of the row's accessible label.
    #[test]
    fn a_series_counts_the_compliance_issues_of_its_files() {
        let files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let workspace = workspace_of(&[("p", &files)]);
        let tree = build(&workspace);
        let id = |name: &str| {
            workspace
                .files()
                .iter()
                .find(|f| f.location.file_name() == name)
                .unwrap()
                .id
        };
        let issues: HashMap<FileId, usize> = [
            (id("ct-001.dcm"), 2),
            (id("ct-002.dcm"), 1),
            (id("rtplan-01.dcm"), 4),
        ]
        .into_iter()
        .collect();
        let rows = rows_with_issues(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &HashSet::new(),
            &issues,
        );
        let series = |label: &str| rows.iter().find(|r| r.label.starts_with(label)).unwrap();
        assert_eq!(series("CT-Sim").issues, 3);
        assert_eq!(series("RTPLAN").issues, 4);
        assert_eq!(series("CT-Sim").accessible, "CT-Sim · 3 instances, CT");
        // Only series rows count.
        assert!(
            rows.iter()
                .filter(|r| r.kind != RowKind::Series)
                .all(|r| r.issues == 0)
        );
        // With no issues, as `rows` lists them.
        let plain = rows_with_issues(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &HashSet::new(),
            &HashMap::new(),
        );
        assert!(plain.iter().all(|r| r.issues == 0));
        assert_eq!(
            labels(&plain),
            labels(&super::rows(
                &tree,
                &Expansion::new(),
                &Selection::None,
                &HashMap::new(),
                &HashSet::new()
            ))
        );
        assert_eq!(labels::compliance_issues_text(3), "3 compliance issues");
        assert_eq!(labels::compliance_issues_text(1), "1 compliance issue");
        assert_eq!(
            labels::compliance_issues_text(1_254),
            "1,254 compliance issues"
        );
    }

    #[test]
    fn only_a_series_holding_a_pending_file_has_the_pending_dot() {
        use crate::commands::{CommandKind, Edit, Source};
        let files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let mut workspace = workspace_of(&[("p", &files)]);
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    plan,
                    sigiledit_dicom::ElementPath::top(0x300A_0002),
                    "EDITED",
                )],
                Source::User,
            )
            .unwrap();
        let tree = build(&workspace);
        let rows = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &workspace.pending_files(),
        );
        let pending: Vec<&str> = rows
            .iter()
            .filter(|r| r.dot == Some(DotKind::Pending))
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(pending, ["RTPLAN · EDITED"]);
        assert!(
            rows.iter()
                .any(|r| r.accessible == "RTPLAN · EDITED, RP, pending")
        );
        // Its instance keeps the series' colour.
        let instance = rows.iter().find(|r| r.label == "rtplan-01.dcm").unwrap();
        assert_eq!(instance.dot, Some(DotKind::Rt));
    }

    #[test]
    fn a_large_series_starts_closed() {
        let files = test_corpus::patient_session(1, &big_series_spec(), &SECOND_PATIENT);
        let tree = build(&workspace_of(&[("p", &files)]));
        let rows = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &HashSet::new(),
        );
        let ct = rows.iter().find(|r| r.label.starts_with("CT-Sim")).unwrap();
        assert!(!ct.open);
        assert!(!rows.iter().any(|r| r.label == "ct-001.dcm"));
        // The small CBCT series are open.
        assert!(rows.iter().any(|r| r.label == "cbct-001.dcm"));
    }

    #[test]
    fn open_opens_a_large_closed_series_and_keeps_an_open_one_open() {
        let files = test_corpus::patient_session(5, &big_series_spec(), &SECOND_PATIENT);
        let tree = build(&workspace_of(&[("p", &files)]));
        let none = HashMap::new();
        let mut expansion = Expansion::new();
        let ct = tree.series().next().unwrap().clone();
        let cbct = tree.series().nth(1).unwrap().clone();
        assert!(ct.instances.len() > OPEN_SERIES_MAX_INSTANCES);
        assert!(!expansion.is_open(&ct, &none));
        expansion.open(&ct);
        expansion.open(&cbct);
        assert!(expansion.is_open(&ct, &none));
        assert!(expansion.is_open(&cbct, &none));
        let rows = rows(&tree, &expansion, &Selection::None, &none, &HashSet::new());
        assert!(rows.iter().any(|r| r.label == "ct-001.dcm"));
    }

    #[test]
    fn a_series_holding_a_duplicate_starts_open() {
        let files = test_corpus::patient_session(2, &big_series_spec(), &SECOND_PATIENT);
        let copy = test_corpus::copy_at(&files[0], "exports/old");
        let workspace = workspace_of(&[("p", &files), ("p", &[copy])]);
        let tree = build(&workspace);
        let duplicates = duplicate_sop_uids(&workspace);
        let rows = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &duplicates,
            &HashSet::new(),
        );
        let marked: Vec<&TreeRow> = rows.iter().filter(|r| r.same_uid).collect();
        assert_eq!(marked.len(), 2);
        assert_eq!(marked[0].location, "");
        assert_eq!(marked[1].location, "exports/old");
        assert_eq!(
            marked[1].accessible,
            "ct-001.dcm, exports/old, 2 of 22, Same UID"
        );
    }

    #[test]
    fn a_toggle_flips_a_series_and_survives_a_rebuild() {
        let files = test_corpus::patient_session(3, &big_series_spec(), &SECOND_PATIENT);
        let workspace = workspace_of(&[("p", &files)]);
        let tree = build(&workspace);
        let none = HashMap::new();
        let mut expansion = Expansion::new();
        let ct = tree.series().next().unwrap().clone();
        let cbct = tree.series().nth(1).unwrap().clone();
        expansion.toggle(&ct, &none);
        expansion.toggle(&cbct, &none);
        assert!(expansion.is_open(&ct, &none));
        assert!(!expansion.is_open(&cbct, &none));

        // Another patient opens; the choices stay.
        let other = files_of(4, &NO_PATIENT_ID);
        let workspace = workspace_of(&[("p", &files), ("q", &other)]);
        let tree = build(&workspace);
        let rows = rows(&tree, &expansion, &Selection::None, &none, &HashSet::new());
        let count = |label: &str| rows.iter().filter(|r| r.label == label).count();
        // The first patient's large CT, opened, and the new patient's
        // small one, at its default.
        assert_eq!(count("ct-001.dcm"), 2);
        // The first patient's second CBCT and both of the new patient's;
        // the first patient's first CBCT stays closed.
        assert_eq!(count("cbct-001.dcm"), 3);
        expansion.toggle(&ct, &none);
        assert!(!expansion.is_open(&ct, &none));
    }

    #[test]
    fn a_click_replaces_the_selection_which_survives_a_rebuild() {
        let files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let workspace = workspace_of(&[("p", &files)]);
        let tree = build(&workspace);
        let none = HashMap::new();
        let before = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &none,
            &HashSet::new(),
        );

        let series = before.iter().find(|r| r.kind == RowKind::Series).unwrap();
        let selection = Selection::clicked(&series.key).unwrap();
        assert!(matches!(selection, Selection::Series(_)));
        let after = rows(&tree, &Expansion::new(), &selection, &none, &HashSet::new());
        let selected: Vec<&str> = after
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(selected, ["CT-Sim · 3 instances"]);

        let instance = before.iter().find(|r| r.label == "rtplan-01.dcm").unwrap();
        let selection = Selection::clicked(&instance.key).unwrap();
        let after = rows(&tree, &Expansion::new(), &selection, &none, &HashSet::new());
        let selected: Vec<&str> = after
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(selected, ["rtplan-01.dcm"]);

        // Patient and study rows cannot be selected.
        assert_eq!(Selection::clicked(&before[0].key), None);
        assert_eq!(Selection::clicked(&before[1].key), None);

        // More files open; the same instance stays selected.
        let other = files_of(5, &SECOND_PATIENT);
        let workspace = workspace_of(&[("p", &files), ("q", &other)]);
        let tree = build(&workspace);
        let rebuilt = rows(&tree, &Expansion::new(), &selection, &none, &HashSet::new());
        let selected: Vec<&TreeRow> = rebuilt.iter().filter(|r| r.selected).collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].key, instance.key);
    }

    #[test]
    fn a_ctrl_click_adds_or_removes_an_instance() {
        let files = test_corpus::session(test_corpus::DEFAULT_SEED, &SessionSpec::SMALL);
        let tree = build(&workspace_of(&[("p", &files)]));
        let rows = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &HashSet::new(),
        );
        let key = |label: &str| rows.iter().find(|r| r.label == label).unwrap().key.clone();
        let id = |label: &str| match key(label) {
            RowKey::Instance(id) => id,
            other => panic!("{other:?} is not an instance"),
        };
        let (plan, dose) = (key("rtplan-01.dcm"), key("rtdose-01.dcm"));

        // From nothing, it selects the one instance.
        let one = Selection::None.toggled(&plan).unwrap();
        assert_eq!(one, Selection::Instances(vec![id("rtplan-01.dcm")]));
        let two = one.toggled(&dose).unwrap();
        assert_eq!(
            two,
            Selection::Instances(vec![id("rtplan-01.dcm"), id("rtdose-01.dcm")])
        );
        // Again on a selected instance takes it out; the last one out
        // leaves nothing selected.
        let back = two.toggled(&plan).unwrap();
        assert_eq!(back, Selection::Instances(vec![id("rtdose-01.dcm")]));
        assert_eq!(back.toggled(&dose), Some(Selection::None));

        // On a series, or from a series, it is a single click.
        let series = rows.iter().find(|r| r.kind == RowKind::Series).unwrap();
        let selected = two.toggled(&series.key).unwrap();
        assert!(matches!(selected, Selection::Series(_)));
        assert_eq!(selected.toggled(&plan), Selection::clicked(&plan));
        // Patient and study rows are not selected.
        assert_eq!(two.toggled(&rows[0].key), None);
    }

    #[test]
    fn the_group_row_carries_its_warning() {
        let files = files_of(6, &NO_PATIENT_ID);
        let tree = build(&workspace_of(&[("p", &files)]));
        let rows = rows(
            &tree,
            &Expansion::new(),
            &Selection::None,
            &HashMap::new(),
            &HashSet::new(),
        );
        assert_eq!(rows[0].kind, RowKind::Group);
        assert!(rows[0].group_warning);
        assert_eq!(rows[0].accessible, "(no Patient ID), Several patients?");
    }

    #[test]
    fn counts_leave_out_the_group_but_not_its_files() {
        let named = files_of(7, &SECOND_PATIENT);
        let unnamed = files_of(8, &NO_PATIENT_ID);
        let workspace = workspace_of(&[("p", &named), ("q", &unnamed)]);
        let tree = build(&workspace);
        assert_eq!(
            counts(&tree, &workspace),
            WorkspaceCounts {
                patients: 1,
                studies: 2,
                series: 12,
                instances: 20,
                skipped: 0,
            }
        );
        assert_eq!(
            counts(&PatientTree::default(), &Workspace::new()),
            WorkspaceCounts::default()
        );
    }
}
