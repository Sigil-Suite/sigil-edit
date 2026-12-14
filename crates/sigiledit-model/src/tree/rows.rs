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
//! - What is selected marks its rows: one series or a set of instances
//!   ([`Selection`]), or in the patient tree any rows of any kind
//!   ([`TreeSelection`], story 1044). Selection is by [`RowKey`], which does
//!   not change when more files are opened.
//!
//! Only the rows of open series are listed, so a UI drawing these rows in a
//! virtualized list builds the rows on screen and no more.

use std::collections::{HashMap, HashSet};

use crate::selection::RowSelection;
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

/// What marks rows selected when [`rows`] lists them: a [`Selection`], or
/// the patient tree's [`TreeSelection`].
pub trait SelectedRows {
    /// Whether the row `key` is selected.
    fn contains(&self, key: &RowKey) -> bool;
}

impl SelectedRows for Selection {
    fn contains(&self, key: &RowKey) -> bool {
        Selection::contains(self, key)
    }
}

/// The rows selected in the patient tree (story 1044): patients, studies,
/// series and instances, mixed as the user picks them, with the rules of
/// [`RowSelection`] (Feature F16, decision 3). A click selects one row,
/// Shift + click the rows from the anchor to it, and Ctrl + click (Cmd +
/// click on macOS) adds or removes one.
///
/// The rows are kept by [`RowKey`], not by place, as the rows on screen
/// change when a series opens or closes. Each click makes a
/// [`RowSelection`] of the rows on screen, clicks it, and reads the keys
/// back. A selected instance in a closed series stays selected, though no
/// row draws it: a Ctrl + click keeps it, and a click or a Shift + click,
/// which replace the selection, drop it.
///
/// The *(no Patient ID)* group is never selected: it is not one patient.
/// A range over it selects the rows around it.
///
/// - [`Self::files`] gives every file the selection covers.
/// - [`Self::shown`] gives the [`Selection`] the tag table and Graphics
///   show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeSelection {
    /// The rows selected, in the order they were selected.
    keys: Vec<RowKey>,
    /// The same, to look up.
    set: HashSet<RowKey>,
    /// Where a Shift + click's range starts.
    anchor: Option<RowKey>,
    /// The row last clicked.
    cursor: Option<RowKey>,
}

impl SelectedRows for TreeSelection {
    fn contains(&self, key: &RowKey) -> bool {
        self.set.contains(key)
    }
}

/// Whether the row `key` can be selected: any but the *(no Patient ID)*
/// group.
fn selectable(key: &RowKey) -> bool {
    !matches!(key, RowKey::Patient(patient) if !patient.is_patient())
}

impl TreeSelection {
    /// Nothing selected.
    pub fn new() -> Self {
        Self::default()
    }

    /// What `selection` selects: its series, or its instances in order.
    pub fn of(selection: &Selection) -> Self {
        match selection {
            Selection::None => TreeSelection::new(),
            Selection::Series(key) => Self::of_rows([RowKey::Series(key.clone())]),
            Selection::Instances(ids) => Self::of_rows(ids.iter().map(|id| RowKey::Instance(*id))),
        }
    }

    /// The rows `keys` selected, in that order, the first the anchor. The
    /// *(no Patient ID)* group is left out.
    pub fn of_rows(keys: impl IntoIterator<Item = RowKey>) -> Self {
        let mut keys: Vec<RowKey> = keys.into_iter().filter(selectable).collect();
        let mut seen = HashSet::new();
        keys.retain(|key| seen.insert(key.clone()));
        let mut tree = TreeSelection {
            anchor: keys.first().cloned(),
            cursor: keys.last().cloned(),
            ..TreeSelection::default()
        };
        tree.set_keys(keys);
        tree
    }

    fn set_keys(&mut self, keys: Vec<RowKey>) {
        self.set = keys.iter().cloned().collect();
        self.keys = keys;
    }

    /// The rows selected, in the order they were selected.
    pub fn keys(&self) -> &[RowKey] {
        &self.keys
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Whether the row `key` is selected.
    pub fn contains(&self, key: &RowKey) -> bool {
        self.set.contains(key)
    }

    /// Where a Shift + click's range starts, if anywhere.
    pub fn anchor(&self) -> Option<&RowKey> {
        self.anchor.as_ref()
    }

    /// A click on row `index` of `rows`, the rows on screen, with Shift
    /// held (`shift`) or Ctrl or Cmd held (`ctrl`): see the type's
    /// description. A row past `rows`, or the *(no Patient ID)* group,
    /// changes nothing. Gives whether the selection changed.
    pub fn click_with(&mut self, rows: &[RowKey], index: usize, shift: bool, ctrl: bool) -> bool {
        if !rows.get(index).is_some_and(selectable) {
            return false;
        }
        let place = |key: &Option<RowKey>| {
            key.as_ref()
                .and_then(|key| rows.iter().position(|row| row == key))
        };
        let selected = rows
            .iter()
            .enumerate()
            .filter(|(_, key)| self.set.contains(*key))
            .map(|(at, _)| at);
        let mut picked = RowSelection::from_rows(
            rows.len(),
            selected,
            place(&self.anchor),
            place(&self.cursor),
        );
        picked.click_with(index, shift, ctrl);
        let anchor = picked.anchor().map(|at| rows[at].clone());
        let cursor = picked.cursor().map(|at| rows[at].clone());
        let picked: HashSet<&RowKey> = picked
            .rows()
            .into_iter()
            .map(|at| &rows[at])
            .filter(|key| selectable(key))
            .collect();
        let on_screen: HashSet<&RowKey> = rows.iter().collect();
        // Those kept in the order they were selected, then those new in the
        // rows' order; a Ctrl + click keeps the rows not on screen.
        let mut keys: Vec<RowKey> = self
            .keys
            .iter()
            .filter(|key| picked.contains(key) || (ctrl && !on_screen.contains(key)))
            .cloned()
            .collect();
        let had: HashSet<&RowKey> = self.keys.iter().collect();
        keys.extend(
            rows.iter()
                .filter(|key| picked.contains(key) && !had.contains(key))
                .cloned(),
        );
        let changed = keys != self.keys || anchor != self.anchor;
        self.set_keys(keys);
        self.anchor = anchor;
        self.cursor = cursor;
        changed
    }

    /// A plain click on row `index` of `rows`: it alone is selected.
    pub fn click(&mut self, rows: &[RowKey], index: usize) -> bool {
        self.click_with(rows, index, false, false)
    }

    /// Shift + click on row `index` of `rows`: the rows from the anchor to
    /// it.
    pub fn shift_click(&mut self, rows: &[RowKey], index: usize) -> bool {
        self.click_with(rows, index, true, false)
    }

    /// Ctrl + click (Cmd + click on macOS) on row `index` of `rows`: it is
    /// added, or taken out.
    pub fn ctrl_click(&mut self, rows: &[RowKey], index: usize) -> bool {
        self.click_with(rows, index, false, true)
    }

    /// The context menu opens on row `index` of `rows`: a row outside the
    /// selection is selected first, as a click selects it; a row in it
    /// keeps the selection, so the menu acts on all of it. Gives whether
    /// the selection changed.
    pub fn context_open(&mut self, rows: &[RowKey], index: usize) -> bool {
        match rows.get(index) {
            Some(key) if self.contains(key) => false,
            Some(_) => self.click(rows, index),
            None => false,
        }
    }

    /// Every file the selection covers, once each, in the patient tree's
    /// order: a patient's, a study's and a series' instances, and each
    /// instance selected. A selection that mixes levels, such as a patient
    /// and a file under another patient, covers all of them. A row no
    /// longer in `tree` covers nothing.
    pub fn files(&self, tree: &PatientTree) -> Vec<FileId> {
        let mut files = Vec::new();
        for patient in &tree.patients {
            let whole_patient =
                patient.key.is_patient() && self.contains(&RowKey::Patient(patient.key.clone()));
            for study in &patient.studies {
                let whole_study = whole_patient
                    || self.contains(&RowKey::Study {
                        patient: patient.key.clone(),
                        uid: study.uid.clone(),
                    });
                for series in &study.series {
                    let whole_series =
                        whole_study || self.contains(&RowKey::Series(series.key.clone()));
                    files.extend(
                        series
                            .instances
                            .iter()
                            .filter(|instance| {
                                whole_series || self.contains(&RowKey::Instance(instance.id))
                            })
                            .map(|instance| instance.id),
                    );
                }
            }
        }
        files
    }

    /// The topmost patients, studies and series selected, in the patient
    /// tree's order: what Close acts on (story 1046). A row under another
    /// row selected is left out, as its parent covers it. Instances are
    /// never in it, as Close closes a patient, a study or a series, not one
    /// file: a selection of instances alone gives none. A row no longer in
    /// `tree` is left out.
    pub fn topmost(&self, tree: &PatientTree) -> Vec<RowKey> {
        let mut topmost = Vec::new();
        for patient in &tree.patients {
            let key = RowKey::Patient(patient.key.clone());
            if patient.key.is_patient() && self.contains(&key) {
                topmost.push(key);
                continue;
            }
            for study in &patient.studies {
                let key = RowKey::Study {
                    patient: patient.key.clone(),
                    uid: study.uid.clone(),
                };
                if self.contains(&key) {
                    topmost.push(key);
                    continue;
                }
                topmost.extend(
                    study
                        .series
                        .iter()
                        .map(|series| RowKey::Series(series.key.clone()))
                        .filter(|key| self.contains(key)),
                );
            }
        }
        topmost
    }

    /// Every file under [`Self::topmost`], once each, in the patient tree's
    /// order: the files Close closes.
    pub fn files_of_topmost(&self, tree: &PatientTree) -> Vec<FileId> {
        TreeSelection::of_rows(self.topmost(tree)).files(tree)
    }

    /// What the tag table, Graphics and the reference graph show for the
    /// selection, as a [`Selection`]:
    ///
    /// - instances only: those instances, in the order selected, so
    ///   Compare Files puts the first selected on the left;
    /// - one series alone: that series;
    /// - otherwise the first series or instance selected, or with only
    ///   patients and studies selected, the first series of the first.
    pub fn shown(&self, tree: &PatientTree) -> Selection {
        if self.keys.is_empty() {
            return Selection::None;
        }
        let instances: Option<Vec<FileId>> = self
            .keys
            .iter()
            .map(|key| match key {
                RowKey::Instance(id) => Some(*id),
                _ => None,
            })
            .collect();
        if let Some(ids) = instances {
            return Selection::Instances(ids);
        }
        if let Some(found) = self.keys.iter().find_map(|key| match key {
            RowKey::Series(series) => Some(Selection::Series(series.clone())),
            RowKey::Instance(id) => Some(Selection::Instances(vec![*id])),
            _ => None,
        }) {
            return found;
        }
        self.keys
            .iter()
            .find_map(|key| first_series_of(tree, key))
            .map_or(Selection::None, Selection::Series)
    }

    /// The tree was grouped again, from `before` to `after`: each row
    /// still in it stays selected; a series no longer in it gives way to
    /// the series now holding its first instance, as an edit can regroup a
    /// series; any other row gone is dropped.
    pub fn regroup(&mut self, before: &PatientTree, after: &PatientTree) {
        let carry = |key: &RowKey| -> Option<RowKey> {
            if holds(after, key) {
                return Some(key.clone());
            }
            let RowKey::Series(series) = key else {
                return None;
            };
            let first = before.find_series(series)?.instances.first()?.id;
            after
                .series()
                .find(|series| series.instances.iter().any(|i| i.id == first))
                .map(|series| RowKey::Series(series.key.clone()))
        };
        let mut keys: Vec<RowKey> = Vec::new();
        for key in self.keys.iter().filter_map(carry) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        self.anchor = self.anchor.as_ref().and_then(carry);
        self.cursor = self.cursor.as_ref().and_then(carry);
        self.set_keys(keys);
    }
}

/// The first series under the row `key` in `tree`: a patient's or a
/// study's first, or the series itself.
fn first_series_of(tree: &PatientTree, key: &RowKey) -> Option<SeriesKey> {
    match key {
        RowKey::Patient(patient) => tree
            .patients
            .iter()
            .find(|p| &p.key == patient)?
            .studies
            .iter()
            .flat_map(|study| &study.series)
            .next()
            .map(|series| series.key.clone()),
        RowKey::Study { patient, uid } => tree
            .patients
            .iter()
            .find(|p| &p.key == patient)?
            .studies
            .iter()
            .find(|study| &study.uid == uid)?
            .series
            .first()
            .map(|series| series.key.clone()),
        RowKey::Series(series) => Some(series.clone()),
        RowKey::Instance(_) => None,
    }
}

/// Whether `tree` has the row `key`.
fn holds(tree: &PatientTree, key: &RowKey) -> bool {
    match key {
        RowKey::Patient(patient) => tree.patients.iter().any(|p| &p.key == patient),
        RowKey::Study { patient, uid } => tree
            .patients
            .iter()
            .filter(|p| &p.key == patient)
            .any(|p| p.studies.iter().any(|study| &study.uid == uid)),
        RowKey::Series(series) => tree.find_series(series).is_some(),
        RowKey::Instance(id) => tree
            .series()
            .any(|series| series.instances.iter().any(|i| i.id == *id)),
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
    fn finish(mut self, selection: &impl SelectedRows) -> Self {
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
    selection: &impl SelectedRows,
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
    selection: &impl SelectedRows,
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

    /// An HNC_001-shaped patient (Feature F16, decision 2), its CT made
    /// small, a second patient and the *(no Patient ID)* group, by folder.
    fn hnc_sets() -> Vec<(&'static str, Vec<test_corpus::CorpusFile>)> {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        vec![
            (
                "hnc",
                test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
            ),
            ("second", files_of(11, &SECOND_PATIENT)),
            ("group", files_of(12, &NO_PATIENT_ID)),
        ]
    }

    fn workspace_of_sets(sets: &[(&str, Vec<test_corpus::CorpusFile>)]) -> Workspace {
        let borrowed: Vec<(&str, &[test_corpus::CorpusFile])> = sets
            .iter()
            .map(|(folder, files)| (*folder, files.as_slice()))
            .collect();
        workspace_of(&borrowed)
    }

    /// [`hnc_sets`], opened: its tree and workspace.
    fn hnc_and_two_more() -> (PatientTree, Workspace) {
        let workspace = workspace_of_sets(&hnc_sets());
        (build(&workspace), workspace)
    }

    fn keys_of(tree: &PatientTree, selection: &TreeSelection) -> (Vec<RowKey>, Vec<TreeRow>) {
        let rows = rows(
            tree,
            &Expansion::new(),
            selection,
            &HashMap::new(),
            &HashSet::new(),
        );
        (rows.iter().map(|row| row.key.clone()).collect(), rows)
    }

    fn at(rows: &[TreeRow], label: &str) -> usize {
        rows.iter()
            .position(|row| row.label == label || row.accessible == label)
            .unwrap_or_else(|| panic!("a row {label:?}"))
    }

    fn file_named(workspace: &Workspace, folder: &str, name: &str) -> FileId {
        workspace
            .files()
            .iter()
            .find(|f| {
                f.location.file_name() == name
                    && matches!(&f.location, crate::workspace::Location::Disk(path)
                        if path.starts_with(format!("/{folder}")))
            })
            .unwrap_or_else(|| panic!("{folder}/{name}"))
            .id
    }

    fn patient_files(tree: &PatientTree, index: usize) -> Vec<FileId> {
        tree.patients[index]
            .studies
            .iter()
            .flat_map(|study| &study.series)
            .flat_map(|series| series.instances.iter().map(|i| i.id))
            .collect()
    }

    // Story 1044: a patient, a study and a series each cover all their
    // files, in the tree's order.
    #[test]
    fn a_patient_study_or_series_covers_all_its_files() {
        let (tree, _) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, rows) = keys_of(&tree, &selection);
        assert_eq!(rows[0].label, test_corpus::HNC_PATIENT_NAME);
        let hnc = patient_files(&tree, 0);
        assert_eq!(hnc.len(), 6 + 1 + 3 + 3);

        assert!(selection.click(&keys, 0));
        assert_eq!(selection.files(&tree), hnc);
        assert!(selection.click(&keys, 1));
        assert_eq!(selection.files(&tree), hnc, "its one study");
        let ct = at(
            &rows,
            &format!("{} · 6 instances", test_corpus::HNC_CT_DESCRIPTION),
        );
        selection.click(&keys, ct);
        assert_eq!(selection.files(&tree), hnc[..6]);
        // A series alone is shown as itself.
        assert!(matches!(selection.shown(&tree), Selection::Series(_)));
        // A patient is shown as its first series.
        selection.click(&keys, 0);
        assert_eq!(
            selection.shown(&tree),
            Selection::Series(tree.patients[0].studies[0].series[0].key.clone())
        );
    }

    // Story 1044: a selection that mixes levels covers every file it
    // covers, each once, in the tree's order.
    #[test]
    fn a_mixed_selection_covers_every_file_once() {
        let (tree, workspace) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, rows) = keys_of(&tree, &selection);
        let second = at(&rows, "SYNTHETIC^SECOND");
        let plan = file_named(&workspace, "second", "rtplan-01.dcm");
        let plan_row = keys
            .iter()
            .position(|key| key == &RowKey::Instance(plan))
            .unwrap();
        // The HNC patient, then a file under the second patient.
        selection.click(&keys, 0);
        selection.ctrl_click(&keys, plan_row);
        let mut expected = patient_files(&tree, 0);
        expected.push(plan);
        assert_eq!(selection.files(&tree), expected);
        // The second patient's series and the file in it overlap: once.
        let series = keys
            .iter()
            .position(|key| matches!(key, RowKey::Series(_)) && key == &keys[plan_row - 1])
            .unwrap();
        selection.ctrl_click(&keys, series);
        assert_eq!(selection.files(&tree), expected);
        // The second patient as well covers all of its files.
        selection.ctrl_click(&keys, second);
        let mut both = patient_files(&tree, 0);
        both.extend(patient_files(&tree, 1));
        assert_eq!(selection.files(&tree), both);
        // Mixed, it is shown as its first series or file.
        assert_eq!(selection.shown(&tree), Selection::Instances(vec![plan]));
    }

    // Story 1046: Close acts on the topmost patients, studies and series
    // selected; what is under one of them, and a file alone, are not
    // targets of their own.
    #[test]
    fn close_acts_on_the_topmost_patients_studies_and_series() {
        let (tree, workspace) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, rows) = keys_of(&tree, &selection);
        let hnc = RowKey::Patient(tree.patients[0].key.clone());
        let study = keys[1].clone();
        let ct = at(
            &rows,
            &format!("{} · 6 instances", test_corpus::HNC_CT_DESCRIPTION),
        );
        let series: Vec<usize> = (0..keys.len())
            .filter(|&at| matches!(keys[at], RowKey::Series(_)))
            .collect();

        // A patient with its study, a series and a file reduces to the
        // patient, and covers its files.
        selection.click(&keys, 0);
        selection.ctrl_click(&keys, 1);
        selection.ctrl_click(&keys, ct);
        selection.ctrl_click(&keys, ct + 1);
        assert_eq!(selection.topmost(&tree), [hnc]);
        assert_eq!(selection.files_of_topmost(&tree), patient_files(&tree, 0));

        // A study and a file in another patient: the study alone, and the
        // file is not closed.
        let plan = file_named(&workspace, "second", "rtplan-01.dcm");
        let plan_row = keys
            .iter()
            .position(|key| key == &RowKey::Instance(plan))
            .unwrap();
        selection.click(&keys, 1);
        selection.ctrl_click(&keys, plan_row);
        assert_eq!(selection.topmost(&tree), [study]);
        assert!(!selection.files_of_topmost(&tree).contains(&plan));

        // Two series stay two, in the tree's order.
        selection.click(&keys, series[1]);
        selection.ctrl_click(&keys, series[0]);
        assert_eq!(
            selection.topmost(&tree),
            [keys[series[0]].clone(), keys[series[1]].clone()]
        );
        let RowKey::Series(first) = &keys[series[0]] else {
            unreachable!()
        };
        let RowKey::Series(second) = &keys[series[1]] else {
            unreachable!()
        };
        let mut expected: Vec<FileId> = tree
            .find_series(first)
            .unwrap()
            .instances
            .iter()
            .map(|i| i.id)
            .collect();
        expected.extend(
            tree.find_series(second)
                .unwrap()
                .instances
                .iter()
                .map(|i| i.id),
        );
        assert_eq!(selection.files_of_topmost(&tree), expected);

        // A file alone is not a target.
        selection.click(&keys, ct + 1);
        assert!(selection.topmost(&tree).is_empty());
        assert!(selection.files_of_topmost(&tree).is_empty());
        assert!(TreeSelection::new().topmost(&tree).is_empty());
    }

    // Story 1044: the *(no Patient ID)* group is not selected, and a range
    // over it selects the rows around it; its studies cover their files.
    #[test]
    fn the_group_is_never_selected_but_its_studies_are() {
        let (tree, _) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, rows) = keys_of(&tree, &selection);
        let group = at(&rows, "(no Patient ID)");
        assert!(!selection.click(&keys, group));
        assert!(selection.is_empty());
        selection.click(&keys, group - 1);
        selection.shift_click(&keys, group + 2);
        assert!(!selection.contains(&keys[group]));
        assert_eq!(selection.keys().len(), 3);
        // The second patient's last file, and the group's study and first
        // series, which the study covers.
        let unnamed = patient_files(&tree, 2);
        let RowKey::Instance(last) = keys[group - 1] else {
            panic!("the second patient's last row is a file");
        };
        let mut expected = vec![last];
        expected.extend(&unnamed);
        assert_eq!(selection.files(&tree), expected);
        selection.click(&keys, group + 1);
        assert_eq!(selection.files(&tree), unnamed);
    }

    // Story 1044, with RowSelection's rules (bug 1034): Shift + click
    // selects a range of rows of any kind, Ctrl + click adds or removes
    // one, and a Shift + click after it ranges from there.
    #[test]
    fn shift_ranges_and_ctrl_toggles_across_row_kinds() {
        let (tree, _) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, _) = keys_of(&tree, &selection);
        // The rows selected, by place.
        let places = |selection: &TreeSelection| -> Vec<usize> {
            (0..keys.len())
                .filter(|&at| selection.contains(&keys[at]))
                .collect()
        };
        selection.click(&keys, 1);
        assert!(selection.shift_click(&keys, 4));
        assert_eq!(places(&selection), [1, 2, 3, 4]);
        assert_eq!(selection.anchor(), Some(&keys[1]));
        // Backwards from the same anchor, over the patient row.
        selection.shift_click(&keys, 0);
        assert_eq!(places(&selection), [0, 1]);
        // Ctrl adds a row, and again takes it out.
        assert!(selection.ctrl_click(&keys, 6));
        assert_eq!(places(&selection), [0, 1, 6]);
        assert!(selection.ctrl_click(&keys, 6));
        assert_eq!(places(&selection), [0, 1]);
        assert_eq!(selection.anchor(), Some(&keys[6]));
        selection.shift_click(&keys, 8);
        assert_eq!(places(&selection), [6, 7, 8], "from the row ctrl-clicked");
        // The rows marked are the rows selected.
        let (_, rows) = keys_of(&tree, &selection);
        let marked: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].selected).collect();
        assert_eq!(marked, [6, 7, 8]);
        // A plain click replaces it all.
        selection.click(&keys, 2);
        assert_eq!(places(&selection), [2]);
    }

    // Story 1044: instances selected in the order clicked, so Compare Files
    // puts the first on the left.
    #[test]
    fn instances_are_shown_in_the_order_selected() {
        let (tree, workspace) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, _) = keys_of(&tree, &selection);
        let row = |id: FileId| {
            keys.iter()
                .position(|key| key == &RowKey::Instance(id))
                .unwrap()
        };
        let (plan, dose) = (
            file_named(&workspace, "second", "rtplan-01.dcm"),
            file_named(&workspace, "second", "rtdose-01.dcm"),
        );
        selection.click(&keys, row(plan));
        selection.ctrl_click(&keys, row(dose));
        assert_eq!(
            selection.shown(&tree),
            Selection::Instances(vec![plan, dose])
        );
        assert_eq!(
            TreeSelection::of(&Selection::Instances(vec![plan, dose])).keys(),
            [RowKey::Instance(plan), RowKey::Instance(dose)]
        );
    }

    // Story 1044: the context menu on a row outside the selection selects
    // it; on a row in it, the selection stays.
    #[test]
    fn the_context_menu_selects_a_row_outside_the_selection_only() {
        let (tree, _) = hnc_and_two_more();
        let mut selection = TreeSelection::new();
        let (keys, _) = keys_of(&tree, &selection);
        selection.click(&keys, 2);
        selection.shift_click(&keys, 5);
        assert!(!selection.context_open(&keys, 3));
        assert_eq!(selection.keys(), &keys[2..=5]);
        assert!(selection.context_open(&keys, 7));
        assert_eq!(selection.keys(), &keys[7..=7]);
    }

    // Story 1044: a selected instance stays selected while its series is
    // closed, and across a rebuild with more files opened.
    #[test]
    fn the_selection_survives_a_series_closing_and_a_rebuild() {
        let (tree, _) = hnc_and_two_more();
        let mut expansion = Expansion::new();
        let mut selection = TreeSelection::new();
        let (keys, _) = keys_of(&tree, &selection);
        let ct = tree
            .series()
            .find(|series| series.label.starts_with(test_corpus::HNC_CT_DESCRIPTION))
            .unwrap()
            .clone();
        let slice = ct.instances[0].id;
        let slice_row = keys
            .iter()
            .position(|key| key == &RowKey::Instance(slice))
            .unwrap();
        selection.click(&keys, slice_row);
        selection.ctrl_click(&keys, 0);
        // The CT closes: its slice is not on screen, and stays selected.
        expansion.toggle(&ct, &HashMap::new());
        let shown = rows(
            &tree,
            &expansion,
            &selection,
            &HashMap::new(),
            &HashSet::new(),
        );
        let closed: Vec<RowKey> = shown.iter().map(|row| row.key.clone()).collect();
        assert!(!closed.contains(&RowKey::Instance(slice)));
        assert!(selection.contains(&RowKey::Instance(slice)));
        // A Ctrl + click keeps it.
        selection.ctrl_click(&closed, 1);
        assert!(selection.contains(&RowKey::Instance(slice)));
        // More files open: the tree is grouped again, and all of it stays.
        let mut sets = hnc_sets();
        sets.push(("more", files_of(13, &test_corpus::CORPUS_PATIENT)));
        let after = build(&workspace_of_sets(&sets));
        let before = selection.clone();
        selection.regroup(&tree, &after);
        assert_eq!(selection, before);
        // A plain click drops what is not on screen.
        selection.click(&closed, 2);
        assert!(!selection.contains(&RowKey::Instance(slice)));
        // A row no longer in the tree is dropped.
        let mut gone = TreeSelection::of(&Selection::Instances(vec![FileId(9_999)]));
        gone.regroup(&tree, &after);
        assert!(gone.is_empty());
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
