// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bulk edit (requirements 4.4 and 3.7): one value set in every element of
//! a scope, as one command.
//!
//! - **The scope** ([`BulkScope`]) is the selected files, a series, a study,
//!   a patient, or the elements of selected Find results.
//!   [`BulkScope::files`] is how each picks its files: once each, in the
//!   patient tree's order, and never a file of another patient.
//! - **The element.** For a scope of files, the element is the top-level
//!   element with the tag chosen ([`resolve_element`] reads a tag or a
//!   keyword), in each file. A file without it is skipped and counted: bulk
//!   edit never adds an element. For Find results, each match's own element
//!   is set, whatever its tag.
//! - **The plan** ([`Workspace::bulk_plan`]) checks the value in every
//!   element as an in-place edit checks it ([`EditTarget::stage`], with no
//!   override). A value that cannot be stored is left unchanged and listed
//!   with its reason; an element that already holds the value, or cannot
//!   be edited in place, is skipped and counted.
//! - **The command** ([`Workspace::bulk_edit`]) works the plan out again
//!   from the files as they are, and applies its edits as one
//!   [`CommandKind::BulkEdit`] command: one pending entry, one undo.
//!
//! Nothing is written to disk.

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use crate::adding::full_tag;
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source, element_label};
use crate::editing::EditTarget;
use crate::tags::path::{NodePath, Part};
use crate::tags::rows::tag_text;
use crate::tree::labels::count_text;
use crate::tree::{PatientKey, PatientTree, SeriesKey};
use crate::workspace::{FileId, Workspace};

/// What a bulk edit acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkScope {
    /// The files selected in the patient tree.
    Files(Vec<FileId>),
    /// Every instance of one series.
    Series(SeriesKey),
    /// Every file of one study of one patient, or of the *(no Patient ID)*
    /// group.
    Study {
        /// Its patient, or the *(no Patient ID)* group.
        patient: PatientKey,
        /// Its Study Instance UID; empty when absent.
        uid: String,
    },
    /// Every file of one patient. Never the *(no Patient ID)* group, which
    /// is not one.
    Patient(PatientKey),
    /// The elements of the selected Find results, each in its file.
    Matches(Vec<(FileId, NodePath)>),
}

impl BulkScope {
    /// The scope's files, once each, in the patient tree's order. Files not
    /// in `tree` come last, in the order given.
    pub fn files(&self, tree: &PatientTree) -> Vec<FileId> {
        let in_tree = || {
            tree.patients.iter().flat_map(|patient| {
                patient.studies.iter().flat_map(move |study| {
                    study.series.iter().flat_map(move |series| {
                        series
                            .instances
                            .iter()
                            .map(move |instance| (patient, study, series, instance.id))
                    })
                })
            })
        };
        let listed = |ids: Vec<FileId>| {
            let wanted: HashSet<FileId> = ids.iter().copied().collect();
            let mut out: Vec<FileId> = in_tree()
                .map(|(_, _, _, id)| id)
                .filter(|id| wanted.contains(id))
                .collect();
            let mut seen: HashSet<FileId> = out.iter().copied().collect();
            for id in ids {
                if seen.insert(id) {
                    out.push(id);
                }
            }
            out
        };
        match self {
            BulkScope::Files(ids) => listed(ids.clone()),
            BulkScope::Matches(matches) => listed(matches.iter().map(|(id, _)| *id).collect()),
            BulkScope::Series(key) => in_tree()
                .filter(|(_, _, series, _)| &series.key == key)
                .map(|(_, _, _, id)| id)
                .collect(),
            BulkScope::Study { patient, uid } => in_tree()
                .filter(|(p, study, _, _)| &p.key == patient && &study.uid == uid)
                .map(|(_, _, _, id)| id)
                .collect(),
            BulkScope::Patient(key) => {
                if !key.is_patient() {
                    return Vec::new();
                }
                in_tree()
                    .filter(|(p, _, _, _)| &p.key == key)
                    .map(|(_, _, _, id)| id)
                    .collect()
            }
        }
    }

    /// Where the scope is, for the dialog's title: *CT-Sim · 3 files*,
    /// *Study SYN1*, *Patient SYNTHETIC^CORPUS*, *2 selected files* or *5
    /// selected elements*.
    pub fn label(&self, tree: &PatientTree) -> String {
        match self {
            BulkScope::Files(_) => {
                count_text(self.files(tree).len(), "selected file", "selected files")
            }
            BulkScope::Matches(matches) => {
                let distinct: HashSet<&(FileId, NodePath)> = matches.iter().collect();
                count_text(distinct.len(), "selected element", "selected elements")
            }
            BulkScope::Series(key) => {
                let name = tree
                    .find_series(key)
                    .map_or_else(String::new, |series| series.name.clone());
                format!(
                    "{name} · {}",
                    count_text(self.files(tree).len(), "file", "files")
                )
            }
            BulkScope::Study { patient, uid } => {
                let name = tree
                    .patients
                    .iter()
                    .filter(|p| &p.key == patient)
                    .flat_map(|p| &p.studies)
                    .find(|study| &study.uid == uid)
                    .map_or_else(String::new, |study| study.name.clone());
                format!("Study {name}")
            }
            BulkScope::Patient(key) => {
                let name = tree
                    .patients
                    .iter()
                    .find(|p| &p.key == key)
                    .map_or_else(String::new, |p| p.label.clone());
                format!("Patient {name}")
            }
        }
    }

    /// Whether the scope is selected Find results, whose elements are set
    /// whatever their tag: the dialog asks for no element.
    pub fn is_matches(&self) -> bool {
        matches!(self, BulkScope::Matches(_))
    }
}

/// The element a bulk edit sets, as [`resolve_element`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementChoice {
    /// Its tag.
    pub tag: u32,
    /// Its dictionary name; empty when the dictionary has none.
    pub name: String,
    /// Its keyword; empty when the dictionary has none.
    pub keyword: String,
}

impl ElementChoice {
    /// The element as the dialog names it: *Institution Name (0008,0080)*,
    /// or the tag alone when the dictionary has no name for it.
    pub fn text(&self) -> String {
        if self.name.is_empty() {
            tag_text(self.tag)
        } else {
            format!("{} {}", self.name, tag_text(self.tag))
        }
    }
}

/// The element `query` names: a whole tag (`00080080`, `0008,0080` or
/// `(0008,0080)`), any tag, private ones included; or the keyword or
/// dictionary name of one element, exactly but in any letter case. `None`
/// when it names none.
pub fn resolve_element(query: &str) -> Option<ElementChoice> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    if let Some(tag) = full_tag(query) {
        let row = sigiledit_standard::element(tag);
        return Some(ElementChoice {
            tag,
            name: row.map(|row| row.name.clone()).unwrap_or_default(),
            keyword: row.map(|row| row.keyword.clone()).unwrap_or_default(),
        });
    }
    let lower = query.to_lowercase();
    sigiledit_standard::elements()
        .iter()
        .filter(|row| row.keyword.to_lowercase() == lower || row.name.to_lowercase() == lower)
        .find_map(|row| {
            let pattern = row.tag_pattern()?;
            pattern.is_exact().then(|| ElementChoice {
                tag: pattern.value,
                name: row.name.clone(),
                keyword: row.keyword.clone(),
            })
        })
}

/// A value a bulk edit or a replace would set that cannot be stored: left
/// unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedValue {
    /// The file.
    pub file: FileId,
    /// Its file name.
    pub file_name: String,
    /// The element, as pending changes names it: *ROI Name [ROI 1]*.
    pub label: String,
    /// Why it cannot be stored, as the in-place edit says it.
    pub reason: String,
}

impl BlockedValue {
    /// One line of the dialog's list: *rtstruct-01.dcm · RT ROI Interpreted
    /// Type […]: ‹reason›*.
    pub fn text(&self) -> String {
        format!("{} · {}: {}", self.file_name, self.label, self.reason)
    }
}

/// What a bulk edit would do, worked out before anything changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BulkPlan {
    /// The edits, one per element that changes, in the scope's order.
    pub edits: Vec<Edit>,
    /// How many files the scope has.
    pub scope_files: usize,
    /// Files without the element, skipped: nothing is added.
    pub missing: usize,
    /// Elements that already hold the value, skipped.
    pub unchanged: usize,
    /// Elements that cannot be edited in place (a sequence, a binary value,
    /// a file with a deflated transfer syntax and so on), skipped. The
    /// Transfer Syntax UID counts here too: it is edited only in place,
    /// where its warning shows (8.6).
    pub not_editable: usize,
    /// Values that cannot be stored, left unchanged.
    pub blocked: Vec<BlockedValue>,
    /// The element, by name, for the preview: empty for Find results.
    pub element: String,
    /// The value set.
    pub value: String,
    /// Whether the scope is Find results.
    pub matches: bool,
}

impl BulkPlan {
    /// How many files change.
    pub fn files(&self) -> usize {
        self.edits
            .iter()
            .map(Edit::file)
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// What the dialog says before anything changes: *Sets Institution Name
    /// to “TEST SITE” in 10 files*, or for Find results *Sets 5 values to
    /// “X” in 3 files*; then what is skipped or left unchanged, each after
    /// ` · `.
    pub fn preview_text(&self) -> String {
        let files = count_text(self.files(), "file", "files");
        let mut parts = vec![match (self.edits.is_empty(), self.matches) {
            (true, _) => "Nothing will change".to_owned(),
            (false, false) => format!("Sets {} to “{}” in {files}", self.element, self.value),
            (false, true) => format!(
                "Sets {} to “{}” in {files}",
                count_text(self.edits.len(), "value", "values"),
                self.value
            ),
        }];
        if self.missing > 0 {
            parts.push(if self.missing == 1 {
                "1 file lacks it and is skipped".to_owned()
            } else {
                format!(
                    "{} lack it and are skipped",
                    count_text(self.missing, "file", "files")
                )
            });
        }
        if self.unchanged > 0 {
            parts.push(if self.unchanged == 1 {
                "1 already has the value".to_owned()
            } else {
                format!("{} already have the value", self.unchanged)
            });
        }
        if self.not_editable > 0 {
            parts.push(if self.not_editable == 1 {
                "1 can't be edited in place and is skipped".to_owned()
            } else {
                format!(
                    "{} can't be edited in place and are skipped",
                    self.not_editable
                )
            });
        }
        parts.extend(blocked_text(self.blocked.len()));
        parts.join(" · ")
    }
}

/// *1 value can't be stored and stays unchanged*, or for several *… stay
/// unchanged*; nothing for none.
pub(crate) fn blocked_text(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 value can't be stored and stays unchanged".to_owned()),
        n => Some(format!(
            "{} can't be stored and stay unchanged",
            count_text(n, "value", "values")
        )),
    }
}

/// Why a bulk edit was not applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkError {
    /// No element was chosen for a scope of files.
    NoElement,
    /// No element in the scope would change.
    NothingToChange,
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for BulkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BulkError::NoElement => f.write_str("Choose an element. Nothing was changed."),
            BulkError::NothingToChange => {
                f.write_str("No value would change. Nothing was changed.")
            }
            BulkError::Apply(error) => write!(f, "Can't be set: {error}. Nothing was changed."),
        }
    }
}

impl std::error::Error for BulkError {}

/// Where an element's checks go: staged, already holding the value, or
/// blocked.
pub(crate) enum Staged {
    /// The edit that sets it.
    Edit(Edit),
    /// It already holds the value.
    Unchanged,
    /// The value cannot be stored in it, for this reason.
    Blocked(String),
}

/// `text` checked and staged in `target`, with no override.
pub(crate) fn stage(target: &EditTarget, text: &str) -> Staged {
    if target.text == text {
        return Staged::Unchanged;
    }
    match target.stage(text, false) {
        Ok(edit) => Staged::Edit(edit),
        Err(error) => Staged::Blocked(error.reason()),
    }
}

impl Workspace {
    /// The value `text` in `target`'s element, labelled as pending changes
    /// labels it, when it cannot be stored.
    pub(crate) fn blocked_value(&self, target: &EditTarget, reason: String) -> BlockedValue {
        let open = self.get(target.file);
        BlockedValue {
            file: target.file,
            file_name: open.map(|o| o.location.file_name()).unwrap_or_default(),
            label: open
                .map(|o| element_label(&o.file, &target.path, self.private_dictionaries()))
                .unwrap_or_else(|| tag_text(target.path.tag)),
            reason,
        }
    }

    /// What setting `text` in `scope` would do, with `tree` the patient tree
    /// of this workspace: for a scope of files, in the top-level element
    /// with `tag` of each file (nothing when `tag` is `None`); for Find
    /// results, in each match's element. Reads the files and changes
    /// nothing.
    pub fn bulk_plan(
        &self,
        tree: &PatientTree,
        scope: &BulkScope,
        tag: Option<u32>,
        text: &str,
    ) -> BulkPlan {
        let files = scope.files(tree);
        let mut plan = BulkPlan {
            scope_files: files.len(),
            value: text.to_owned(),
            matches: scope.is_matches(),
            ..BulkPlan::default()
        };
        let nodes: Vec<(FileId, NodePath)> = match scope {
            BulkScope::Matches(matches) => {
                let mut seen = HashSet::new();
                matches
                    .iter()
                    .filter(|m| seen.insert((*m).clone()))
                    .cloned()
                    .collect()
            }
            _ => {
                let Some(tag) = tag else {
                    return plan;
                };
                plan.element = resolve_element(&tag_text(tag))
                    .filter(|choice| !choice.name.is_empty())
                    .map_or_else(|| tag_text(tag), |choice| choice.name);
                let part = if tag >> 16 == 0x0002 {
                    Part::Meta
                } else {
                    Part::Body
                };
                let mut nodes = Vec::new();
                for id in files {
                    let index = self.get(id).and_then(|open| {
                        let data_set = match part {
                            Part::Meta => &open.file.meta,
                            Part::Body => &open.file.body,
                        };
                        data_set.elements.iter().position(|e| e.tag == tag)
                    });
                    match index {
                        Some(index) => nodes.push((id, NodePath::top(part, index, tag))),
                        None => plan.missing += 1,
                    }
                }
                nodes
            }
        };
        for (file, node) in nodes {
            let target = match self.edit_target(file, &node) {
                Ok(target) if target.warning().is_none() => target,
                _ => {
                    plan.not_editable += 1;
                    continue;
                }
            };
            match stage(&target, text) {
                Staged::Edit(edit) => plan.edits.push(edit),
                Staged::Unchanged => plan.unchanged += 1,
                Staged::Blocked(reason) => plan.blocked.push(self.blocked_value(&target, reason)),
            }
        }
        plan
    }

    /// Sets `text` in `scope`, as [`Workspace::bulk_plan`] works it out from
    /// the files as they are now, as one [`CommandKind::BulkEdit`] command
    /// asked for by `source`, and returns it: one pending entry that one
    /// undo removes from every file. Values that cannot be stored are left
    /// unchanged and files without the element skipped. Refused, changing
    /// nothing, when no element is chosen for a scope of files or nothing
    /// would change. Nothing is written to disk.
    pub fn bulk_edit(
        &mut self,
        tree: &PatientTree,
        scope: &BulkScope,
        tag: Option<u32>,
        text: &str,
        source: Source,
    ) -> Result<&Command, BulkError> {
        if tag.is_none() && !scope.is_matches() {
            return Err(BulkError::NoElement);
        }
        let plan = self.bulk_plan(tree, scope, tag, text);
        if plan.edits.is_empty() {
            return Err(BulkError::NothingToChange);
        }
        self.apply(CommandKind::BulkEdit, plan.edits, source)
            .map_err(BulkError::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::build;
    use crate::tree::tests::{files_of, workspace_of};
    use sigiledit_dicom::{DicomFile, ElementPath};
    use test_corpus::{CORPUS_PATIENT, INSTITUTION_NAME, SECOND_PATIENT};

    /// Two seeds of the corpus patient (two studies) and the second patient.
    fn two_patients() -> Workspace {
        let first = files_of(1, &CORPUS_PATIENT);
        let second = files_of(2, &CORPUS_PATIENT);
        let other = files_of(3, &SECOND_PATIENT);
        workspace_of(&[("a", &first), ("b", &second), ("c", &other)])
    }

    fn corpus_patient() -> PatientKey {
        PatientKey::Patient {
            id: test_corpus::PATIENT_ID.to_owned(),
            issuer: String::new(),
        }
    }

    /// Every file of the patient tree in its order.
    fn tree_order(tree: &PatientTree) -> Vec<FileId> {
        tree.series()
            .flat_map(|series| series.instances.iter().map(|i| i.id))
            .collect()
    }

    fn folder_of(workspace: &Workspace, id: FileId) -> String {
        match &workspace.get(id).unwrap().location {
            crate::workspace::Location::Disk(path) => path
                .components()
                .nth(1)
                .unwrap()
                .as_os_str()
                .to_string_lossy()
                .into_owned(),
            other => panic!("{other:?}"),
        }
    }

    fn files(workspace: &Workspace) -> Vec<DicomFile> {
        workspace.files().iter().map(|f| f.file.clone()).collect()
    }

    // @req-4.4 @unit: the selected files, once each, in tree order.
    #[test]
    fn a_selection_of_files_is_taken_once_each_in_tree_order() {
        let workspace = two_patients();
        let tree = build(&workspace);
        let order = tree_order(&tree);
        let (a, b, c) = (order[5], order[1], order[20]);
        let scope = BulkScope::Files(vec![a, b, a, c, b]);
        assert_eq!(scope.files(&tree), vec![b, a, c]);
        assert_eq!(scope.label(&tree), "3 selected files");
    }

    // @req-4.4 @unit: a series gives its own instances only.
    #[test]
    fn a_series_gives_its_instances_only() {
        let workspace = two_patients();
        let tree = build(&workspace);
        let series = tree
            .series()
            .find(|s| s.name == "CT-Sim" && s.key.patient == corpus_patient())
            .unwrap();
        let scope = BulkScope::Series(series.key.clone());
        let ids: Vec<FileId> = series.instances.iter().map(|i| i.id).collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(scope.files(&tree), ids);
        assert_eq!(scope.label(&tree), "CT-Sim · 3 files");
    }

    // @req-4.4 @unit: a study gives every series of that study, and no
    // other study's files.
    #[test]
    fn a_study_gives_only_its_own_files() {
        let workspace = two_patients();
        let tree = build(&workspace);
        let patient = tree
            .patients
            .iter()
            .find(|p| p.key == corpus_patient())
            .unwrap();
        assert_eq!(patient.studies.len(), 2);
        let study = &patient.studies[0];
        let scope = BulkScope::Study {
            patient: patient.key.clone(),
            uid: study.uid.clone(),
        };
        let expected: Vec<FileId> = study
            .series
            .iter()
            .flat_map(|s| s.instances.iter().map(|i| i.id))
            .collect();
        let files = scope.files(&tree);
        assert_eq!(files, expected);
        assert_eq!(files.len(), 10);
        let folders: BTreeSet<String> = files.iter().map(|&id| folder_of(&workspace, id)).collect();
        assert_eq!(folders.len(), 1, "one seed's files: {folders:?}");
        assert_eq!(scope.label(&tree), format!("Study {}", study.name));
    }

    // @req-4.4 @unit: a patient gives both its studies and none of the
    // other patient's files; the (no Patient ID) group is not a patient.
    #[test]
    fn a_patient_gives_all_its_studies_and_no_other_patients_files() {
        let workspace = two_patients();
        let tree = build(&workspace);
        let scope = BulkScope::Patient(corpus_patient());
        let files = scope.files(&tree);
        assert_eq!(files.len(), 20);
        let folders: BTreeSet<String> = files.iter().map(|&id| folder_of(&workspace, id)).collect();
        assert_eq!(folders, BTreeSet::from(["a".to_owned(), "b".to_owned()]));
        let order = tree_order(&tree);
        let in_order: Vec<FileId> = order
            .iter()
            .copied()
            .filter(|id| files.contains(id))
            .collect();
        assert_eq!(files, in_order);
        assert_eq!(
            scope.label(&tree),
            format!("Patient {}", test_corpus::PATIENT_NAME)
        );
        assert!(
            BulkScope::Patient(PatientKey::NoPatientId)
                .files(&tree)
                .is_empty()
        );
    }

    // @req-3.7 @unit: Find results give their distinct files.
    #[test]
    fn find_results_give_their_distinct_files() {
        let workspace = two_patients();
        let tree = build(&workspace);
        let order = tree_order(&tree);
        let name = NodePath::top(Part::Body, 0, 0x0010_0010);
        let scope = BulkScope::Matches(vec![
            (order[3], name.clone()),
            (order[0], name.clone()),
            (order[3], NodePath::top(Part::Body, 1, 0x0008_0080)),
            (order[0], name.clone()),
        ]);
        assert_eq!(scope.files(&tree), vec![order[0], order[3]]);
        assert_eq!(scope.label(&tree), "3 selected elements");
        assert!(scope.is_matches());
    }

    // @req-4.4 @unit: a tag in any form, a keyword or a name, in any case.
    #[test]
    fn an_element_is_named_by_tag_keyword_or_name_in_any_case() {
        let institution = ElementChoice {
            tag: INSTITUTION_NAME,
            name: "Institution Name".to_owned(),
            keyword: "InstitutionName".to_owned(),
        };
        for query in [
            "00080080",
            "0008,0080",
            "(0008,0080)",
            " InstitutionName ",
            "institutionname",
            "Institution Name",
            "INSTITUTION NAME",
        ] {
            assert_eq!(resolve_element(query), Some(institution.clone()), "{query}");
        }
        assert_eq!(institution.text(), "Institution Name (0008,0080)");
        let private = resolve_element("(0009,1001)").unwrap();
        assert_eq!(private.tag, 0x0009_1001);
        assert_eq!(private.text(), "(0009,1001)");
        for query in ["", "Institution", "0008", "(0008,00)", "NoSuchKeyword"] {
            assert_eq!(resolve_element(query), None, "{query}");
        }
    }

    fn scope_of_patient() -> (Workspace, PatientTree, BulkScope) {
        let workspace = two_patients();
        let tree = build(&workspace);
        (workspace, tree, BulkScope::Patient(corpus_patient()))
    }

    // @req-4.4 @unit: every file of the scope that has the element is set,
    // as one command that one undo removes from every file.
    #[test]
    fn a_bulk_edit_is_one_command_and_one_undo_restores_every_file() {
        let (mut workspace, tree, scope) = scope_of_patient();
        let before = files(&workspace);
        let plan = workspace.bulk_plan(&tree, &scope, Some(INSTITUTION_NAME), "TEST SITE");
        assert_eq!(plan.edits.len(), 20);
        assert_eq!(plan.files(), 20);
        assert_eq!(plan.scope_files, 20);
        assert_eq!(
            plan.preview_text(),
            "Sets Institution Name to “TEST SITE” in 20 files"
        );
        // The plan changed nothing.
        assert_eq!(files(&workspace), before);
        let command = workspace
            .bulk_edit(
                &tree,
                &scope,
                Some(INSTITUTION_NAME),
                "TEST SITE",
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::BulkEdit);
        assert_eq!(
            command.description.title,
            "Set Institution Name in 20 files"
        );
        assert_eq!(command.description.lines.len(), 20);
        assert_eq!(workspace.pending().len(), 1);
        let path = ElementPath::top(INSTITUTION_NAME);
        let scoped: HashSet<FileId> = scope.files(&tree).into_iter().collect();
        for open in workspace.files() {
            assert_eq!(
                workspace.is_pending(open.id, &path),
                scoped.contains(&open.id),
                "{}",
                open.location
            );
        }
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), before);
        assert!(workspace.pending().is_empty());
    }

    // @req-4.4 @unit: a file without the element is skipped and counted;
    // nothing is added to it.
    #[test]
    fn a_file_without_the_element_is_skipped_not_added_to() {
        let (mut workspace, tree, scope) = scope_of_patient();
        let first = scope.files(&tree)[0];
        workspace
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(
                    first,
                    ElementPath::top(INSTITUTION_NAME),
                )],
                Source::User,
            )
            .unwrap();
        let plan = workspace.bulk_plan(&tree, &scope, Some(INSTITUTION_NAME), "TEST SITE");
        assert_eq!(plan.missing, 1);
        assert_eq!(plan.edits.len(), 19);
        assert!(plan.edits.iter().all(|e| e.file() != first));
        assert!(
            plan.edits
                .iter()
                .all(|e| matches!(e, Edit::SetValue { .. }))
        );
        assert_eq!(
            plan.preview_text(),
            "Sets Institution Name to “TEST SITE” in 19 files · 1 file lacks it and is skipped"
        );
        let command = workspace
            .bulk_edit(
                &tree,
                &scope,
                Some(INSTITUTION_NAME),
                "TEST SITE",
                Source::User,
            )
            .unwrap();
        assert!(!command.files().contains(&first));
        assert!(
            workspace
                .get(first)
                .unwrap()
                .file
                .body
                .get(INSTITUTION_NAME)
                .is_none(),
            "nothing added"
        );
    }

    // @req-8.6 @unit: the Transfer Syntax UID is edited only in place, with
    // its warning: a bulk edit counts it as not editable and changes none.
    #[test]
    fn a_bulk_edit_leaves_the_transfer_syntax_uid_alone() {
        let (mut workspace, tree, scope) = scope_of_patient();
        let plan = workspace.bulk_plan(&tree, &scope, Some(0x0002_0010), "1.2.840.10008.1.2");
        assert!(plan.edits.is_empty());
        assert_eq!(plan.not_editable, 20);
        assert_eq!(
            workspace.bulk_edit(
                &tree,
                &scope,
                Some(0x0002_0010),
                "1.2.840.10008.1.2",
                Source::User
            ),
            Err(BulkError::NothingToChange)
        );
        assert!(workspace.pending().is_empty());
    }

    // @req-4.4 @req-8.4 @unit: a value the VR cannot hold is blocked,
    // counted and left unchanged; an equal value is counted as unchanged.
    #[test]
    fn an_invalid_value_is_blocked_and_an_equal_one_is_unchanged() {
        let (mut workspace, tree, scope) = scope_of_patient();
        let before = files(&workspace);
        // (0020,0011) Series Number is IS.
        let plan = workspace.bulk_plan(&tree, &scope, Some(0x0020_0011), "abc");
        assert!(plan.edits.is_empty());
        assert_eq!(plan.blocked.len(), 20);
        assert!(
            plan.blocked[0].label == "Series Number",
            "{:?}",
            plan.blocked[0]
        );
        assert!(!plan.blocked[0].reason.is_empty());
        assert!(plan.blocked[0].text().contains(" · Series Number: "));
        assert_eq!(
            plan.preview_text(),
            "Nothing will change · 20 values can't be stored and stay unchanged"
        );
        assert_eq!(
            workspace.bulk_edit(&tree, &scope, Some(0x0020_0011), "abc", Source::User),
            Err(BulkError::NothingToChange)
        );
        assert_eq!(files(&workspace), before);
        assert!(workspace.pending().is_empty());

        let plan = workspace.bulk_plan(&tree, &scope, Some(INSTITUTION_NAME), "SYNTHETIC");
        assert_eq!(plan.unchanged, 20);
        assert!(plan.edits.is_empty());
        assert_eq!(
            plan.preview_text(),
            "Nothing will change · 20 already have the value"
        );
    }

    // @req-3.7 @req-4.4 @unit: Find results of mixed VRs: only the elements
    // that cannot hold the value are blocked.
    #[test]
    fn find_results_of_mixed_vrs_block_only_what_cannot_hold_the_value() {
        let workspace = two_patients();
        let tree = build(&workspace);
        let id = tree_order(&tree)[0];
        let index = |tag| {
            workspace
                .get(id)
                .unwrap()
                .file
                .body
                .elements
                .iter()
                .position(|e| e.tag == tag)
                .unwrap()
        };
        let lo = NodePath::top(Part::Body, index(INSTITUTION_NAME), INSTITUTION_NAME);
        let is = NodePath::top(Part::Body, index(0x0020_0011), 0x0020_0011);
        let da = NodePath::top(Part::Body, index(0x0008_0020), 0x0008_0020);
        let scope = BulkScope::Matches(vec![(id, lo), (id, is), (id, da)]);
        let plan = workspace.bulk_plan(&tree, &scope, None, "12");
        assert_eq!(plan.edits.len(), 2, "LO and IS take 12");
        assert_eq!(plan.blocked.len(), 1);
        assert_eq!(plan.blocked[0].label, "Study Date");
        assert_eq!(
            plan.preview_text(),
            "Sets 2 values to “12” in 1 file · 1 value can't be stored and stays unchanged"
        );
    }

    #[test]
    fn a_scope_of_files_needs_an_element() {
        let (mut workspace, tree, scope) = scope_of_patient();
        let plan = workspace.bulk_plan(&tree, &scope, None, "X");
        assert!(plan.edits.is_empty());
        assert_eq!(plan.scope_files, 20);
        assert_eq!(
            workspace.bulk_edit(&tree, &scope, None, "X", Source::User),
            Err(BulkError::NoElement)
        );
        assert!(workspace.pending().is_empty());
    }
}
