// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Merge patients*, *Split patient* and *Move files to patient*
//! dialog (requirement 2.4; Dialogs and states page, *Merge patients*),
//! opened by Tools › Merge Patients…, Split Patient… and Move Files to
//! Patient…: what it shows and what the user asks it to do.
//!
//! [`PatientDialogState`] holds the mode, its choices, and the
//! [`PatientPlan`] the model works out from them
//! ([`Workspace::merge_plan`], [`Workspace::split_plan`],
//! [`Workspace::move_plan`]), again on every change. The session applies
//! the command ([`PatientRequest`]) as one command; nothing here changes a
//! file.
//!
//! - **Merge** lists every open patient with its name, Patient ID, issuer
//!   when there is one, and file count: a checkbox merges it, a radio button
//!   keeps its identity. With exactly two patients open, both start ticked
//!   and the first is kept; with more, none is. Keeping a patient ticks it.
//!   The primary button names the kept Patient ID: *Merge into
//!   SYN-CORPUS-0001*.
//! - **Split** acts on the files selected in the tree, all of one patient.
//!   The new Patient ID starts empty and is required; Issuer, Name and Birth
//!   Date start from that patient. An ID already open says so and offers
//!   *Move instead*, which turns the dialog into Move with that patient
//!   picked.
//! - **Move** acts on the selected files too, and lists every other open
//!   patient as a target, the first picked.
//! - **The preview** in each: the card's summary line, then each source
//!   patient with its file count and every element that changes in its
//!   files with its current and new value; a difference in Patient's Sex,
//!   which is not changed; and the values that cannot be stored, which
//!   block the command.
//!
//! The *(no Patient ID)* group is never listed, nor a source.

use slint::{ModelRc, SharedString, VecModel};

use sigiledit_model::tree::labels::{count_text, patient_right};
use sigiledit_model::{
    BulkScope, FileId, Identity, PatientError, PatientKey, PatientPlan, PatientTree, Workspace,
    selection_patient,
};

use crate::bulk_edit::blocked_lines;
use crate::ui::{AppWindow, PatientChoiceRow, PatientDialogMode, PatientPreviewRow};

/// Which command the dialog is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PatientMode {
    /// Merge patients.
    #[default]
    Merge,
    /// Split patient.
    Split,
    /// Move files to patient.
    Move,
}

/// One open patient in the dialog's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatientRow {
    /// Who it is.
    pub key: PatientKey,
    /// Its name, as its tree row shows it.
    pub name: String,
    /// Patient ID.
    pub id: String,
    /// Issuer of Patient ID; empty for none.
    pub issuer: String,
    /// *1,068 files*.
    pub files: String,
    /// Merge: whether it is merged.
    pub included: bool,
    /// Merge: whether its identity is kept. Move: whether it is the target.
    pub kept: bool,
}

/// A field of the Split dialog's new identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityField {
    /// Patient ID.
    Id,
    /// Issuer of Patient ID.
    Issuer,
    /// Patient's Name.
    Name,
    /// Patient's Birth Date.
    BirthDate,
}

impl IdentityField {
    /// The field the window numbers `index`: 0 Patient ID, 1 Issuer, 2
    /// Name, 3 Birth Date.
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(IdentityField::Id),
            1 => Some(IdentityField::Issuer),
            2 => Some(IdentityField::Name),
            3 => Some(IdentityField::BirthDate),
            _ => None,
        }
    }
}

/// What the dialog asks the session to apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatientRequest {
    /// Merge `patients` into `keep`.
    Merge {
        /// The patients merged, `keep` among them.
        patients: Vec<PatientKey>,
        /// The identity kept.
        keep: PatientKey,
    },
    /// Split `files` off as `identity`.
    Split {
        /// The files.
        files: Vec<FileId>,
        /// The new identity.
        identity: Identity,
    },
    /// Move `files` to `target`.
    Move {
        /// The files.
        files: Vec<FileId>,
        /// The patient they move to.
        target: PatientKey,
    },
}

/// What the notice says while there are not enough patients ticked.
pub const TICK_PATIENTS: &str = "Tick two patients or more, and the identity to keep.";

/// What the notice says while the new Patient ID is empty.
pub const TYPE_AN_ID: &str = "Type the new Patient ID.";

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct PatientDialogState {
    mode: PatientMode,
    /// Merge: every open patient. Move: every open patient but the source.
    rows: Vec<PatientRow>,
    /// Split and Move: the selected files.
    files: Vec<FileId>,
    /// Split and Move: their patient.
    source: Option<PatientKey>,
    /// Split and Move: *3 files of SYNTHETIC^CORPUS · SYN-CORPUS-0001*.
    context: String,
    /// Split: the new identity typed.
    identity: Identity,
    /// Split: the open patients' names, to say which one a typed identity
    /// is.
    open_names: Vec<(PatientKey, String)>,
    plan: Option<PatientPlan>,
    /// Why there is no plan.
    refusal: Option<PatientError>,
    /// Why the last confirm was refused.
    error: String,
}

/// The open patients of `tree`, as the dialog lists them, without the
/// *(no Patient ID)* group.
fn patient_rows(tree: &PatientTree) -> Vec<PatientRow> {
    tree.patients
        .iter()
        .filter_map(|patient| {
            let PatientKey::Patient { id, issuer } = &patient.key else {
                return None;
            };
            let files = BulkScope::Patient(patient.key.clone()).files(tree).len();
            Some(PatientRow {
                key: patient.key.clone(),
                name: patient.label.clone(),
                id: id.clone(),
                issuer: issuer.clone(),
                files: count_text(files, "file", "files"),
                included: false,
                kept: false,
            })
        })
        .collect()
}

/// The patient `key` as the dialog names it: its Patient ID, and issuer
/// when there is one.
fn right_of(key: &PatientKey) -> String {
    match key {
        PatientKey::Patient { id, issuer } => patient_right(id, issuer),
        PatientKey::NoPatientId => String::new(),
    }
}

/// *3 files of SYNTHETIC^CORPUS · SYN-CORPUS-0001*.
fn context_of(tree: &PatientTree, files: usize, source: &PatientKey) -> String {
    let name = tree
        .patients
        .iter()
        .find(|p| &p.key == source)
        .map(|p| p.label.clone())
        .unwrap_or_default();
    format!(
        "{} of {name} · {}",
        count_text(files, "file", "files"),
        right_of(source)
    )
}

impl PatientDialogState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens Merge on the open patients of `tree`.
    pub fn open_merge(&mut self, workspace: &Workspace, tree: &PatientTree) {
        let mut rows = patient_rows(tree);
        if rows.len() == 2 {
            for row in &mut rows {
                row.included = true;
            }
            rows[0].kept = true;
        }
        *self = PatientDialogState {
            mode: PatientMode::Merge,
            rows,
            ..PatientDialogState::default()
        };
        self.replan(workspace, tree);
    }

    /// Opens Split on `files`, which must all be of one open patient: the
    /// new Patient ID empty, the issuer, name and birth date that
    /// patient's. `false`, opening nothing, when they are not.
    pub fn open_split(
        &mut self,
        files: Vec<FileId>,
        workspace: &Workspace,
        tree: &PatientTree,
    ) -> bool {
        let Some(source) = selection_patient(tree, &files) else {
            return false;
        };
        let start = workspace.identity_of(tree, &source).unwrap_or_default();
        *self = PatientDialogState {
            mode: PatientMode::Split,
            context: context_of(tree, files.len(), &source),
            open_names: patient_rows(tree)
                .into_iter()
                .map(|row| (row.key, row.name))
                .collect(),
            files,
            source: Some(source),
            identity: Identity {
                id: String::new(),
                sex: None,
                ..start
            },
            ..PatientDialogState::default()
        };
        self.replan(workspace, tree);
        true
    }

    /// Opens Move on `files`, which must all be of one open patient, with
    /// `target` picked, or the first other patient. `false`, opening
    /// nothing, when the files are not of one patient or no other patient
    /// is open.
    pub fn open_move(
        &mut self,
        files: Vec<FileId>,
        target: Option<&PatientKey>,
        workspace: &Workspace,
        tree: &PatientTree,
    ) -> bool {
        let Some(source) = selection_patient(tree, &files) else {
            return false;
        };
        let mut rows: Vec<PatientRow> = patient_rows(tree)
            .into_iter()
            .filter(|row| row.key != source)
            .collect();
        if rows.is_empty() {
            return false;
        }
        let picked = target
            .and_then(|target| rows.iter().position(|row| &row.key == target))
            .unwrap_or(0);
        rows[picked].kept = true;
        *self = PatientDialogState {
            mode: PatientMode::Move,
            context: context_of(tree, files.len(), &source),
            rows,
            files,
            source: Some(source),
            ..PatientDialogState::default()
        };
        self.replan(workspace, tree);
        true
    }

    /// Which command the dialog is for.
    pub fn mode(&self) -> PatientMode {
        self.mode
    }

    /// The patients listed.
    pub fn rows(&self) -> &[PatientRow] {
        &self.rows
    }

    /// The new identity typed, for Split.
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// What the command would do now, once its choices are complete.
    pub fn plan(&self) -> Option<&PatientPlan> {
        self.plan.as_ref()
    }

    /// Merge: row `index` is ticked or not. Unticking the kept row keeps
    /// none.
    pub fn set_included(
        &mut self,
        index: usize,
        included: bool,
        workspace: &Workspace,
        tree: &PatientTree,
    ) {
        if self.mode != PatientMode::Merge {
            return;
        }
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        row.included = included;
        if !included {
            row.kept = false;
        }
        self.replan(workspace, tree);
    }

    /// Merge: row `index`'s identity is kept, and it is ticked. Move: row
    /// `index` is the target.
    pub fn keep(&mut self, index: usize, workspace: &Workspace, tree: &PatientTree) {
        if index >= self.rows.len() || self.mode == PatientMode::Split {
            return;
        }
        for (at, row) in self.rows.iter_mut().enumerate() {
            row.kept = at == index;
            if at == index && self.mode == PatientMode::Merge {
                row.included = true;
            }
        }
        self.replan(workspace, tree);
    }

    /// Split: `field` now holds `text`.
    pub fn set_field(
        &mut self,
        field: IdentityField,
        text: &str,
        workspace: &Workspace,
        tree: &PatientTree,
    ) {
        if self.mode != PatientMode::Split {
            return;
        }
        let slot = match field {
            IdentityField::Id => &mut self.identity.id,
            IdentityField::Issuer => &mut self.identity.issuer,
            IdentityField::Name => &mut self.identity.name,
            IdentityField::BirthDate => &mut self.identity.birth_date,
        };
        *slot = text.to_owned();
        self.replan(workspace, tree);
    }

    /// The open patient the typed identity is, when Split offers *Move
    /// instead*: another open patient than the files'.
    pub fn move_instead_target(&self) -> Option<&PatientKey> {
        match &self.refusal {
            Some(PatientError::IdentityOpen(key)) if Some(key) != self.source.as_ref() => Some(key),
            _ => None,
        }
    }

    /// *Move instead*: Move, on the same files, with the open patient the
    /// typed identity is picked.
    pub fn move_instead(&mut self, workspace: &Workspace, tree: &PatientTree) -> bool {
        let Some(target) = self.move_instead_target().cloned() else {
            return false;
        };
        let files = self.files.clone();
        self.open_move(files, Some(&target), workspace, tree)
    }

    /// Works the plan out again from the choices; clears a refusal.
    fn replan(&mut self, workspace: &Workspace, tree: &PatientTree) {
        self.error.clear();
        let result = match self.request() {
            None => {
                self.plan = None;
                self.refusal = None;
                return;
            }
            Some(PatientRequest::Merge { patients, keep }) => {
                workspace.merge_plan(tree, &patients, &keep)
            }
            Some(PatientRequest::Split { files, identity }) => {
                workspace.split_plan(tree, &files, &identity)
            }
            Some(PatientRequest::Move { files, target }) => {
                workspace.move_plan(tree, &files, &target)
            }
        };
        match result {
            Ok(plan) => {
                self.plan = Some(plan);
                self.refusal = None;
            }
            Err(error) => {
                self.plan = None;
                self.refusal = Some(error);
            }
        }
    }

    /// What the dialog asks for with its choices now; `None` while they
    /// are not complete: fewer than two patients ticked or none kept, for
    /// Merge; no target, for Move.
    pub fn request(&self) -> Option<PatientRequest> {
        match self.mode {
            PatientMode::Merge => {
                let patients: Vec<PatientKey> = self
                    .rows
                    .iter()
                    .filter(|row| row.included)
                    .map(|row| row.key.clone())
                    .collect();
                let keep = self.rows.iter().find(|row| row.kept)?.key.clone();
                (patients.len() >= 2).then_some(PatientRequest::Merge { patients, keep })
            }
            PatientMode::Split => Some(PatientRequest::Split {
                files: self.files.clone(),
                identity: self.identity.clone(),
            }),
            PatientMode::Move => Some(PatientRequest::Move {
                files: self.files.clone(),
                target: self.rows.iter().find(|row| row.kept)?.key.clone(),
            }),
        }
    }

    /// The title: *Merge patients*, *Split patient* or *Move files to
    /// patient*.
    pub fn title(&self) -> &'static str {
        match self.mode {
            PatientMode::Merge => "Merge patients",
            PatientMode::Split => "Split patient",
            PatientMode::Move => "Move files to patient",
        }
    }

    /// The files acted on, for Split and Move; empty for Merge.
    pub fn context(&self) -> &str {
        &self.context
    }

    /// The primary button's text: *Merge into SYN-CORPUS-0001*, *Split into
    /// SYN-NEW* or *Move to SYN-CORPUS-0002*; the verb alone while nothing
    /// is chosen.
    pub fn primary_text(&self) -> String {
        let kept = self.rows.iter().find(|row| row.kept).map(|row| &row.key);
        match self.mode {
            PatientMode::Merge => match kept {
                Some(key) => format!("Merge into {}", right_of(key)),
                None => "Merge".to_owned(),
            },
            PatientMode::Split => {
                let id = self.identity.id.trim();
                if id.is_empty() {
                    "Split".to_owned()
                } else {
                    format!("Split into {id}")
                }
            }
            PatientMode::Move => match kept {
                Some(key) => format!("Move to {}", right_of(key)),
                None => "Move".to_owned(),
            },
        }
    }

    /// Why nothing can be previewed now: patients to tick, an ID to type,
    /// or an identity that is already open. Empty when there is a plan.
    pub fn notice(&self) -> String {
        if self.plan.is_some() {
            return String::new();
        }
        match &self.refusal {
            None if self.mode == PatientMode::Merge => TICK_PATIENTS.to_owned(),
            None => String::new(),
            Some(PatientError::PatientIdRequired) => TYPE_AN_ID.to_owned(),
            Some(PatientError::IdentityOpen(key)) if Some(key) == self.source.as_ref() => {
                format!("{} is the patient these files are in now.", right_of(key))
            }
            Some(PatientError::IdentityOpen(key)) => format!(
                "{} is already open as {}. Use Move to move the files to it.",
                right_of(key),
                self.rows_name(key)
            ),
            Some(error) => error.to_string(),
        }
    }

    /// The name of the open patient `key`, as its tree row shows it.
    fn rows_name(&self, key: &PatientKey) -> String {
        self.open_names
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| right_of(key))
    }

    /// The summary line; empty without a plan.
    pub fn summary(&self) -> String {
        self.plan
            .as_ref()
            .map(PatientPlan::summary)
            .unwrap_or_default()
    }

    /// The preview, flattened: each source patient's header, then each
    /// element that changes in its files.
    pub fn preview(&self) -> Vec<(bool, String)> {
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        plan.groups
            .iter()
            .filter(|group| !group.changes.is_empty())
            .flat_map(|group| {
                std::iter::once((true, group.header())).chain(
                    group
                        .changes
                        .iter()
                        .map(|change| (false, change.text(group.files))),
                )
            })
            .collect()
    }

    /// The Patient's Sex differences, one line each.
    pub fn warnings(&self) -> Vec<String> {
        self.plan
            .iter()
            .flat_map(|plan| plan.sex_differs.iter().map(|d| d.text()))
            .collect()
    }

    /// Whether the primary button applies: there is a plan, something
    /// changes and nothing is blocked.
    pub fn can_confirm(&self) -> bool {
        self.plan.as_ref().is_some_and(PatientPlan::can_confirm)
    }

    /// The command was refused, for `reason`: the dialog stays open and
    /// says so until the next change.
    pub fn refuse(&mut self, reason: String) {
        self.error = reason;
    }

    /// Why the last confirm was refused; empty when it was not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Gives the dialog's texts and buttons to the window.
    pub fn sync(&self, window: &AppWindow) {
        window.set_patient_mode(match self.mode {
            PatientMode::Merge => PatientDialogMode::Merge,
            PatientMode::Split => PatientDialogMode::Split,
            PatientMode::Move => PatientDialogMode::MoveFiles,
        });
        window.set_patient_title(self.title().into());
        window.set_patient_context(self.context.clone().into());
        let rows: Vec<PatientChoiceRow> = self
            .rows
            .iter()
            .map(|row| PatientChoiceRow {
                name: row.name.clone().into(),
                id: row.id.clone().into(),
                issuer: row.issuer.clone().into(),
                files: row.files.clone().into(),
                included: row.included,
                kept: row.kept,
            })
            .collect();
        window.set_patient_rows(ModelRc::new(VecModel::from(rows)));
        window.set_patient_new_id(self.identity.id.clone().into());
        window.set_patient_new_issuer(self.identity.issuer.clone().into());
        window.set_patient_new_name(self.identity.name.clone().into());
        window.set_patient_new_birth_date(self.identity.birth_date.clone().into());
        window.set_patient_summary(self.summary().into());
        let preview: Vec<PatientPreviewRow> = self
            .preview()
            .into_iter()
            .map(|(header, text)| PatientPreviewRow {
                header,
                text: text.into(),
            })
            .collect();
        window.set_patient_preview(ModelRc::new(VecModel::from(preview)));
        let strings = |lines: Vec<String>| {
            let lines: Vec<SharedString> = lines.into_iter().map(SharedString::from).collect();
            ModelRc::new(VecModel::from(lines))
        };
        window.set_patient_warnings(strings(self.warnings()));
        let blocked = self
            .plan
            .as_ref()
            .map(|plan| blocked_lines(plan.blocked.iter().map(|b| b.text())))
            .unwrap_or_default();
        window.set_patient_blocked(strings(blocked));
        window.set_patient_notice(self.notice().into());
        window.set_patient_move_instead(self.move_instead_target().is_some());
        window.set_patient_primary_text(self.primary_text().into());
        window.set_patient_can_confirm(self.can_confirm());
        window.set_patient_error(self.error.clone().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{StdFs, build_tree};
    use test_corpus::{ISSUER_A, NO_PATIENT_ID, PatientIdentity, SECOND_PATIENT, SessionSpec};

    /// The small session in `patient/`, and each of `others` in its own
    /// folder.
    fn dir_with(test: &str, others: &[(&str, &PatientIdentity)]) -> SessionDir {
        let dir = SessionDir::new(test);
        for (seed, (folder, patient)) in (2..).zip(others) {
            let files = test_corpus::patient_session(seed, &SessionSpec::SMALL, patient);
            test_corpus::write_files(files, &dir.path(folder)).unwrap();
        }
        dir
    }

    /// Every folder of `dir` opened, and the tree.
    fn opened(dir: &SessionDir, folders: &[&str]) -> (Workspace, PatientTree) {
        let mut workspace = Workspace::new();
        let paths: Vec<_> = folders.iter().map(|folder| dir.path(folder)).collect();
        workspace.open(&paths, &StdFs);
        let tree = build_tree(&workspace);
        (workspace, tree)
    }

    fn ct_files(tree: &PatientTree) -> Vec<FileId> {
        tree.series()
            .find(|s| s.name == "CT-Sim")
            .unwrap()
            .instances
            .iter()
            .map(|i| i.id)
            .collect()
    }

    fn second() -> PatientKey {
        PatientKey::Patient {
            id: "SYN-CORPUS-0002".to_owned(),
            issuer: String::new(),
        }
    }

    // @req-2.4 @unit: Merge lists the open patients, not the (no Patient
    // ID) group; with two, both are ticked and the first kept, and the
    // primary button names the kept Patient ID.
    #[test]
    fn merge_lists_the_open_patients_and_names_the_kept_id() {
        let dir = dir_with(
            "patient-merge-rows",
            &[("second", &SECOND_PATIENT), ("none", &NO_PATIENT_ID)],
        );
        let (workspace, tree) = opened(&dir, &["patient", "second", "none"]);
        let mut state = PatientDialogState::new();
        state.open_merge(&workspace, &tree);
        assert_eq!(state.title(), "Merge patients");
        let rows: Vec<(&str, &str, &str, &str, bool, bool)> = state
            .rows()
            .iter()
            .map(|r| {
                (
                    r.name.as_str(),
                    r.id.as_str(),
                    r.issuer.as_str(),
                    r.files.as_str(),
                    r.included,
                    r.kept,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "SYNTHETIC^CORPUS",
                    "SYN-CORPUS-0001",
                    "",
                    "10 files",
                    true,
                    true
                ),
                (
                    "SYNTHETIC^SECOND",
                    "SYN-CORPUS-0002",
                    "",
                    "10 files",
                    true,
                    false
                ),
            ]
        );
        assert_eq!(state.primary_text(), "Merge into SYN-CORPUS-0001");
        assert!(state.can_confirm());
        assert_eq!(state.notice(), "");
        let preview = state.preview();
        assert_eq!(
            preview[0],
            (
                true,
                "SYNTHETIC^SECOND · SYN-CORPUS-0002 · 10 files".to_owned()
            )
        );
        assert!(preview.contains(&(
            false,
            "Patient ID: SYN-CORPUS-0002 → SYN-CORPUS-0001".to_owned()
        )));
        assert!(
            state
                .summary()
                .starts_with("Keep the checked identity. 10 files get")
        );

        // Unticking one leaves too few.
        state.set_included(1, false, &workspace, &tree);
        assert!(!state.can_confirm());
        assert_eq!(state.notice(), TICK_PATIENTS);
        assert!(state.preview().is_empty());
        // Keeping the other ticks it.
        state.keep(1, &workspace, &tree);
        assert!(state.rows()[1].included && state.rows()[1].kept);
        assert!(!state.rows()[0].kept);
        assert_eq!(state.primary_text(), "Merge into SYN-CORPUS-0002");
        assert!(state.can_confirm());
        assert_eq!(
            state.request(),
            Some(PatientRequest::Merge {
                patients: vec![state.rows()[0].key.clone(), second()],
                keep: second(),
            })
        );
    }

    // @req-2.4 @unit: with more than two patients none starts ticked, and
    // a row shows its issuer when it has one.
    #[test]
    fn merge_shows_the_issuer_and_ticks_none_of_three() {
        let dir = dir_with(
            "patient-merge-issuer",
            &[("second", &SECOND_PATIENT), ("issued", &ISSUER_A)],
        );
        let (workspace, tree) = opened(&dir, &["patient", "second", "issued"]);
        let mut state = PatientDialogState::new();
        state.open_merge(&workspace, &tree);
        assert_eq!(state.rows().len(), 3);
        assert!(state.rows().iter().all(|r| !r.included && !r.kept));
        assert_eq!(state.primary_text(), "Merge");
        assert!(!state.can_confirm());
        let issued = state.rows().iter().position(|r| r.id == "12345").unwrap();
        assert_eq!(state.rows()[issued].issuer, "HOSP_A");
        state.keep(issued, &workspace, &tree);
        assert_eq!(state.primary_text(), "Merge into 12345 · HOSP_A");
        assert!(!state.can_confirm(), "one patient ticked");
        state.set_included(0, true, &workspace, &tree);
        assert!(state.can_confirm());
    }

    // @req-2.4 @unit: Split starts from the source's identity with no ID,
    // needs one, and offers Move instead for an ID already open.
    #[test]
    fn split_needs_an_id_and_offers_move_for_one_already_open() {
        let dir = dir_with(
            "patient-split",
            &[("second", &SECOND_PATIENT), ("none", &NO_PATIENT_ID)],
        );
        let (workspace, tree) = opened(&dir, &["patient", "second", "none"]);
        let mut state = PatientDialogState::new();
        let ct = ct_files(&tree);
        assert!(state.open_split(ct.clone(), &workspace, &tree));
        assert_eq!(state.title(), "Split patient");
        assert_eq!(
            state.context(),
            "3 files of SYNTHETIC^CORPUS · SYN-CORPUS-0001"
        );
        assert_eq!(state.identity().id, "");
        assert_eq!(state.identity().name, "SYNTHETIC^CORPUS");
        assert_eq!(state.identity().birth_date, "19700101");
        assert_eq!(state.identity().issuer, "");
        assert_eq!(state.primary_text(), "Split");
        assert!(!state.can_confirm());
        assert_eq!(state.notice(), TYPE_AN_ID);

        state.set_field(IdentityField::Id, "SYN-CORPUS-0002", &workspace, &tree);
        assert!(!state.can_confirm());
        assert_eq!(
            state.notice(),
            "SYN-CORPUS-0002 is already open as SYNTHETIC^SECOND. Use Move to move the files \
             to it."
        );
        assert_eq!(state.move_instead_target(), Some(&second()));
        state.set_field(IdentityField::Id, "SYN-CORPUS-0001", &workspace, &tree);
        assert_eq!(
            state.move_instead_target(),
            None,
            "not to their own patient"
        );

        state.set_field(IdentityField::Id, "SYN-NEW", &workspace, &tree);
        assert_eq!(state.primary_text(), "Split into SYN-NEW");
        assert!(state.can_confirm());
        assert_eq!(state.preview().len(), 2, "a header and the Patient ID line");

        state.set_field(IdentityField::Id, "SYN-CORPUS-0002", &workspace, &tree);
        assert!(state.move_instead(&workspace, &tree));
        assert_eq!(state.mode(), PatientMode::Move);
        assert_eq!(state.primary_text(), "Move to SYN-CORPUS-0002");
        assert!(state.can_confirm());

        // The (no Patient ID) group is never a source.
        let no_id: Vec<FileId> = workspace
            .files()
            .iter()
            .map(|f| f.id)
            .filter(|id| selection_patient(&tree, &[*id]).is_none())
            .collect();
        assert!(!no_id.is_empty());
        assert!(!state.open_split(no_id.clone(), &workspace, &tree));
        assert!(!state.open_move(no_id, None, &workspace, &tree));
    }

    // @req-2.4 @unit: Move lists every other open patient, the first picked,
    // and nothing when no other patient is open.
    #[test]
    fn move_lists_the_other_patients_as_targets() {
        let dir = dir_with(
            "patient-move",
            &[("second", &SECOND_PATIENT), ("issued", &ISSUER_A)],
        );
        let (workspace, tree) = opened(&dir, &["patient", "second", "issued"]);
        let mut state = PatientDialogState::new();
        let ct = ct_files(&tree);
        assert!(state.open_move(ct.clone(), None, &workspace, &tree));
        assert_eq!(state.title(), "Move files to patient");
        let ids: Vec<&str> = state.rows().iter().map(|r| r.id.as_str()).collect();
        assert!(!ids.contains(&"SYN-CORPUS-0001"), "not the source: {ids:?}");
        assert_eq!(ids.len(), 2);
        assert!(state.rows()[0].kept);
        state.keep(1, &workspace, &tree);
        assert!(!state.rows()[0].kept && state.rows()[1].kept);
        assert!(state.can_confirm());
        assert!(state.primary_text().starts_with("Move to "));

        let alone = SessionDir::new("patient-move-alone");
        let (workspace, tree) = opened(&alone, &["patient"]);
        assert!(!state.open_move(ct_files(&tree), None, &workspace, &tree));
    }
}
