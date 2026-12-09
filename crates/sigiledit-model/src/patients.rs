// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Merge patients, Split patient and Move files to patient (requirement
//! 2.4): the three explicit commands that change which patient a file
//! belongs to, each as one command.
//!
//! - **The identity** ([`Identity`]) is what the files get: Patient ID,
//!   Issuer of Patient ID, Patient's Name and Patient's Birth Date. An open
//!   patient's ([`Workspace::identity_of`]) is its key's ID and issuer, and
//!   the name and birth date of its first file in load order, the file the
//!   patient tree takes its label from. Split takes one typed in its dialog.
//! - **The rule** ([`Workspace::relabel_plan`]) decides what changes in
//!   each file: only those four elements, and only where they differ from
//!   the identity. One the file has is set, as an in-place edit sets it,
//!   checked and encoded in the file's character set; set empty when the
//!   identity has no value. One the file lacks is added when the identity
//!   has a value, and left absent when it has none. Nothing else changes
//!   (4.1): Patient's Sex is compared, and a difference is flagged, but it
//!   is never written. A value a file cannot hold blocks the command, with
//!   no override.
//! - **The plan** ([`PatientPlan`]) is the preview: how many files change,
//!   and each element that changes with its current and new value, grouped
//!   by source patient with a file count.
//! - **The commands** ([`Workspace::merge_patients`],
//!   [`Workspace::split_patient`], [`Workspace::move_to_patient`]) work the
//!   plan out again from the files as they are and apply it as one command:
//!   one pending entry, labelled with every patient it touches, and one
//!   undo.
//!
//! The *(no Patient ID)* group is never a patient here: it is never merged,
//! split, moved from or moved to. Nothing is written to disk.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use sigiledit_dicom::{Length, Value, pad_value};

use crate::bulk::{BlockedValue, BulkScope, Staged, stage};
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::diff::ABSENT;
use crate::tags::path::{NodePath, Part};
use crate::text::{charset_of, string};
use crate::tree::labels::{count_text, patient_right};
use crate::tree::{PatientKey, PatientTree};
use crate::validate::{self, Validity};
use crate::workspace::{FileId, Workspace};

/// (0010,0010) Patient's Name.
pub const PATIENTS_NAME: u32 = 0x0010_0010;
/// (0010,0020) Patient ID.
pub const PATIENT_ID: u32 = 0x0010_0020;
/// (0010,0021) Issuer of Patient ID.
pub const ISSUER_OF_PATIENT_ID: u32 = 0x0010_0021;
/// (0010,0030) Patient's Birth Date.
pub const PATIENTS_BIRTH_DATE: u32 = 0x0010_0030;
/// (0010,0040) Patient's Sex: compared, never written.
pub const PATIENTS_SEX: u32 = 0x0010_0040;

/// The four elements a patient command sets, in tag order, with their
/// names.
pub const PATIENT_ELEMENTS: [(u32, &str); 4] = [
    (PATIENTS_NAME, "Patient's Name"),
    (PATIENT_ID, "Patient ID"),
    (ISSUER_OF_PATIENT_ID, "Issuer of Patient ID"),
    (PATIENTS_BIRTH_DATE, "Patient's Birth Date"),
];

/// What a value reads as in the preview when it is empty.
pub const EMPTY: &str = "(empty)";

/// The identity files get from a patient command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// Patient ID.
    pub id: String,
    /// Issuer of Patient ID; empty for none.
    pub issuer: String,
    /// Patient's Name, whole: every value and component group.
    pub name: String,
    /// Patient's Birth Date.
    pub birth_date: String,
    /// Patient's Sex, only to compare: `None` when it is not compared, as
    /// for a new identity. It is never written.
    pub sex: Option<String>,
}

impl Identity {
    /// The patient the identity makes a file belong to.
    pub fn key(&self) -> PatientKey {
        PatientKey::from_parts(self.id.trim().to_owned(), self.issuer.trim().to_owned())
    }

    /// The value it gives the element `tag`, one of [`PATIENT_ELEMENTS`].
    fn value(&self, tag: u32) -> &str {
        match tag {
            PATIENTS_NAME => &self.name,
            PATIENT_ID => &self.id,
            ISSUER_OF_PATIENT_ID => &self.issuer,
            PATIENTS_BIRTH_DATE => &self.birth_date,
            _ => "",
        }
    }
}

/// Which of the three commands a plan is for, for its summary line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PatientCommand {
    /// Merge patients: the files get the checked identity.
    #[default]
    Merge,
    /// Split patient: the files get a new identity.
    Split,
    /// Move files to patient: the files get the target's identity, named by
    /// its label.
    Move(String),
}

/// One element that changes, in the files of one source patient that
/// change it the same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementChange {
    /// Its name: *Patient ID*.
    pub element: String,
    /// Its value now: [`ABSENT`] when the file lacks it, [`EMPTY`] when it
    /// is empty.
    pub from: String,
    /// Its value after: [`EMPTY`] when it is set empty.
    pub to: String,
    /// How many files of the group change it so.
    pub files: usize,
}

impl ElementChange {
    /// A line of the preview: *Patient ID: SYN-2 → SYN-1*, then *(3
    /// files)* when not every file of its group of `group_files` changes it
    /// so.
    pub fn text(&self, group_files: usize) -> String {
        let line = format!("{}: {} → {}", self.element, self.from, self.to);
        if self.files == group_files {
            line
        } else {
            format!("{line} ({})", count_text(self.files, "file", "files"))
        }
    }
}

/// The files of one source patient in a plan, and what changes in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceGroup {
    /// The patient.
    pub key: PatientKey,
    /// The patient's name, as its tree row shows it.
    pub label: String,
    /// The Patient ID and issuer, as its tree row shows them at the right.
    pub right: String,
    /// How many of its files the command acts on.
    pub files: usize,
    /// What changes in them, element by element, in tag order.
    pub changes: Vec<ElementChange>,
}

impl SourceGroup {
    /// The group's header in the preview: *SYNTHETIC^SECOND ·
    /// SYN-CORPUS-0002 · 10 files*.
    pub fn header(&self) -> String {
        let files = count_text(self.files, "file", "files");
        if self.right.is_empty() {
            format!("{} · {files}", self.label)
        } else {
            format!("{} · {} · {files}", self.label, self.right)
        }
    }
}

/// A source patient whose Patient's Sex differs from the identity's.
/// Flagged only: the command does not change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SexDifference {
    /// The source patient.
    pub key: PatientKey,
    /// Its name, as its tree row shows it.
    pub label: String,
    /// Its Patient's Sex; empty for none.
    pub sex: String,
    /// The identity's Patient's Sex; empty for none.
    pub identity_sex: String,
}

impl SexDifference {
    /// The warning: *Patient's Sex differs: SYNTHETIC^SECOND is F, the
    /// identity kept is M. It is not changed.*
    pub fn text(&self) -> String {
        let shown = |sex: &str| {
            if sex.is_empty() {
                EMPTY.to_owned()
            } else {
                sex.to_owned()
            }
        };
        format!(
            "Patient's Sex differs: {} is {}, the identity kept is {}. It is not changed.",
            self.label,
            shown(&self.sex),
            shown(&self.identity_sex)
        )
    }
}

/// What a patient command would do, worked out before anything changes:
/// its edits and its preview.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatientPlan {
    /// Which command it is for.
    pub command: PatientCommand,
    /// The identity the files get.
    pub identity: Identity,
    /// The edits, file by file, each file's in tag order.
    pub edits: Vec<Edit>,
    /// How many files change: those with at least one edit.
    pub files: usize,
    /// The source patients, in the patient tree's order.
    pub groups: Vec<SourceGroup>,
    /// Source patients whose Patient's Sex differs from the identity's.
    pub sex_differs: Vec<SexDifference>,
    /// Values a file cannot hold: any one blocks the command.
    pub blocked: Vec<BlockedValue>,
}

impl PatientPlan {
    /// The card's line: *Keep the checked identity. 183 files get Patient
    /// ID, Issuer, Name and Birth Date from it. Undoes as one step.* Split
    /// and Move name where the identity comes from in place of *it*.
    pub fn summary(&self) -> String {
        if self.files == 0 {
            return "Nothing will change: the files already have this identity.".to_owned();
        }
        let files = if self.files == 1 {
            "1 file gets".to_owned()
        } else {
            format!("{} get", count_text(self.files, "file", "files"))
        };
        let elements = "Patient ID, Issuer, Name and Birth Date";
        match &self.command {
            PatientCommand::Merge => format!(
                "Keep the checked identity. {files} {elements} from it. Undoes as one step."
            ),
            PatientCommand::Split => {
                format!("{files} {elements} from the new identity. Undoes as one step.")
            }
            PatientCommand::Move(target) => {
                format!("{files} {elements} from {target}. Undoes as one step.")
            }
        }
    }

    /// Whether the command can be confirmed: something changes and nothing
    /// is blocked.
    pub fn can_confirm(&self) -> bool {
        !self.edits.is_empty() && self.blocked.is_empty()
    }
}

/// Why a patient command was not worked out or applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatientError {
    /// A patient named is not an open patient: the *(no Patient ID)* group,
    /// or no longer open.
    NotAPatient,
    /// Merge needs two patients or more.
    TooFewPatients,
    /// The identity to keep is not among the patients merged.
    KeepNotListed,
    /// No files are selected.
    NoFiles,
    /// The selected files belong to more than one patient.
    MixedPatients,
    /// The files would move to the patient they are in.
    SamePatient,
    /// Split needs a Patient ID.
    PatientIdRequired,
    /// The new identity is an open patient's: Move files to it instead.
    IdentityOpen(PatientKey),
    /// No element would change.
    NothingToChange,
    /// A file cannot hold a value of the identity.
    Blocked,
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for PatientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatientError::NotAPatient => {
                f.write_str("Choose open patients, not (no Patient ID). Nothing was changed.")
            }
            PatientError::TooFewPatients => {
                f.write_str("Choose two patients or more to merge. Nothing was changed.")
            }
            PatientError::KeepNotListed => {
                f.write_str("Keep one of the patients merged. Nothing was changed.")
            }
            PatientError::NoFiles => {
                f.write_str("Select instances or a series in the tree. Nothing was changed.")
            }
            PatientError::MixedPatients => f.write_str(
                "The selected files belong to more than one patient. Nothing was changed.",
            ),
            PatientError::SamePatient => {
                f.write_str("The files are already in that patient. Nothing was changed.")
            }
            PatientError::PatientIdRequired => {
                f.write_str("Type a Patient ID. Nothing was changed.")
            }
            PatientError::IdentityOpen(key) => {
                let right = match key {
                    PatientKey::Patient { id, issuer } => patient_right(id, issuer),
                    PatientKey::NoPatientId => String::new(),
                };
                write!(
                    f,
                    "{right} is already open: move the files to it instead. Nothing was changed."
                )
            }
            PatientError::NothingToChange => {
                f.write_str("No value would change. Nothing was changed.")
            }
            PatientError::Blocked => {
                f.write_str("A file can't store a value of this identity. Nothing was changed.")
            }
            PatientError::Apply(error) => write!(f, "Can't be set: {error}. Nothing was changed."),
        }
    }
}

impl std::error::Error for PatientError {}

/// Each file of `tree` with its patient.
fn patients_of_files(tree: &PatientTree) -> HashMap<FileId, &PatientKey> {
    tree.patients
        .iter()
        .flat_map(|patient| {
            patient
                .studies
                .iter()
                .flat_map(|study| &study.series)
                .flat_map(|series| &series.instances)
                .map(move |instance| (instance.id, &patient.key))
        })
        .collect()
}

/// The one patient all of `files` belong to in `tree`. `None` when `files`
/// is empty, a file is not in the tree, the files belong to more than one
/// patient, or they are in the *(no Patient ID)* group, which is not one.
pub fn selection_patient(tree: &PatientTree, files: &[FileId]) -> Option<PatientKey> {
    selection_source(tree, files).ok()
}

/// [`selection_patient`], with why there is none.
fn selection_source(tree: &PatientTree, files: &[FileId]) -> Result<PatientKey, PatientError> {
    let of = patients_of_files(tree);
    let keys: BTreeSet<&PatientKey> = files
        .iter()
        .map(|id| of.get(id).copied().ok_or(PatientError::NoFiles))
        .collect::<Result<_, _>>()?;
    match keys.into_iter().collect::<Vec<_>>().as_slice() {
        [] => Err(PatientError::NoFiles),
        [key] if key.is_patient() => Ok((*key).clone()),
        [_] => Err(PatientError::NotAPatient),
        _ => Err(PatientError::MixedPatients),
    }
}

/// Whether `key` is an open patient of `tree`, not the *(no Patient ID)*
/// group.
fn is_open_patient(tree: &PatientTree, key: &PatientKey) -> bool {
    key.is_patient() && tree.patients.iter().any(|p| &p.key == key)
}

/// How a value reads in the preview.
fn shown(text: &str) -> String {
    if text.is_empty() {
        EMPTY.to_owned()
    } else {
        text.to_owned()
    }
}

impl Workspace {
    /// The top-level element `tag` of the body of `file`, as an in-place edit
    /// reads its text: whole.
    fn patient_text(&self, file: FileId, tag: u32) -> Option<String> {
        let open = self.get(file)?;
        let index = open.file.body.elements.iter().position(|e| e.tag == tag)?;
        self.edit_target(file, &NodePath::top(Part::Body, index, tag))
            .ok()
            .map(|target| target.text)
    }

    /// The Patient's Sex of `file`, without padding; empty when absent.
    fn patient_sex(&self, file: FileId) -> String {
        self.get(file)
            .and_then(|open| string(&open.file.body, PATIENTS_SEX, &charset_of(&open.file)))
            .unwrap_or_default()
    }

    /// The identity of the open patient `key` of `tree`: its key's Patient
    /// ID and issuer, and the Patient's Name, Birth Date and Sex of its
    /// first file in load order. `None` for the *(no Patient ID)* group,
    /// which is not a patient, and a patient that is not open.
    pub fn identity_of(&self, tree: &PatientTree, key: &PatientKey) -> Option<Identity> {
        let PatientKey::Patient { id, issuer } = key else {
            return None;
        };
        let first = BulkScope::Patient(key.clone())
            .files(tree)
            .into_iter()
            .min()?;
        Some(Identity {
            id: id.clone(),
            issuer: issuer.clone(),
            name: self.patient_text(first, PATIENTS_NAME).unwrap_or_default(),
            birth_date: self
                .patient_text(first, PATIENTS_BIRTH_DATE)
                .unwrap_or_default(),
            sex: Some(self.patient_sex(first)),
        })
    }

    /// The rule: what giving `identity` to `files` would change, with
    /// `tree` the patient tree of this workspace, for `command`. See the
    /// module documentation. Reads the files and changes nothing.
    pub fn relabel_plan(
        &self,
        tree: &PatientTree,
        files: &[FileId],
        identity: &Identity,
        command: PatientCommand,
    ) -> PatientPlan {
        let files = BulkScope::Files(files.to_vec()).files(tree);
        let of = patients_of_files(tree);
        let mut plan = PatientPlan {
            command,
            identity: identity.clone(),
            ..PatientPlan::default()
        };
        // The groups in tree order, each with its first file in load order.
        let mut groups: Vec<(SourceGroup, FileId)> = Vec::new();
        for &file in &files {
            let Some(open) = self.get(file) else {
                continue;
            };
            let key = of
                .get(&file)
                .map(|key| (*key).clone())
                .unwrap_or_else(|| PatientKey::of(&open.file, &charset_of(&open.file)));
            let index = match groups.iter().position(|(group, _)| group.key == key) {
                Some(index) => index,
                None => {
                    let node = tree.patients.iter().find(|p| p.key == key);
                    groups.push((
                        SourceGroup {
                            label: node.map(|n| n.label.clone()).unwrap_or_default(),
                            right: node.map(|n| n.right.clone()).unwrap_or_default(),
                            key,
                            files: 0,
                            changes: Vec::new(),
                        },
                        file,
                    ));
                    groups.len() - 1
                }
            };
            let (group, first) = &mut groups[index];
            group.files += 1;
            *first = (*first).min(file);

            let mut changed = false;
            for (tag, element) in PATIENT_ELEMENTS {
                let new = identity.value(tag);
                let place = open.file.body.elements.iter().position(|e| e.tag == tag);
                let change = match place {
                    Some(index) => {
                        let node = NodePath::top(Part::Body, index, tag);
                        match self.edit_target(file, &node) {
                            Ok(target) => match stage(&target, new) {
                                Staged::Unchanged => None,
                                Staged::Edit(edit) => {
                                    plan.edits.push(edit);
                                    Some(shown(&target.text))
                                }
                                Staged::Blocked(reason) => {
                                    plan.blocked.push(self.blocked_value(&target, reason));
                                    None
                                }
                            },
                            Err(why) => {
                                plan.blocked.push(BlockedValue {
                                    file,
                                    file_name: open.location.file_name(),
                                    label: element.to_owned(),
                                    reason: why.to_string(),
                                });
                                None
                            }
                        }
                    }
                    None if new.is_empty() => None,
                    None => match self.insert_patient_element(file, tag, new) {
                        Ok(edit) => {
                            plan.edits.push(edit);
                            Some(ABSENT.to_owned())
                        }
                        Err(reason) => {
                            plan.blocked.push(BlockedValue {
                                file,
                                file_name: open.location.file_name(),
                                label: element.to_owned(),
                                reason,
                            });
                            None
                        }
                    },
                };
                let Some(from) = change else {
                    continue;
                };
                changed = true;
                let to = shown(new);
                match group
                    .changes
                    .iter_mut()
                    .find(|c| c.element == element && c.from == from && c.to == to)
                {
                    Some(line) => line.files += 1,
                    None => group.changes.push(ElementChange {
                        element: element.to_owned(),
                        from,
                        to,
                        files: 1,
                    }),
                }
            }
            if changed {
                plan.files += 1;
            }
        }
        for (group, first) in &mut groups {
            // Tag order, each element's lines in the order first met.
            group.changes.sort_by_key(|change| {
                PATIENT_ELEMENTS
                    .iter()
                    .position(|(_, name)| *name == change.element)
            });
            if let Some(identity_sex) = &identity.sex {
                let sex = self.patient_sex(*first);
                if &sex != identity_sex {
                    plan.sex_differs.push(SexDifference {
                        key: group.key.clone(),
                        label: group.label.clone(),
                        sex,
                        identity_sex: identity_sex.clone(),
                    });
                }
            }
        }
        plan.groups = groups.into_iter().map(|(group, _)| group).collect();
        plan
    }

    /// The edit that adds the top-level element `tag`, one of
    /// [`PATIENT_ELEMENTS`], to `file` with `text`, checked and encoded as
    /// the file stores it; or why it cannot be.
    fn insert_patient_element(&self, file: FileId, tag: u32, text: &str) -> Result<Edit, String> {
        let target = self.add_target(file, None).map_err(|why| why.to_string())?;
        let row =
            sigiledit_standard::element(tag).ok_or_else(|| "Not in the dictionary".to_owned())?;
        let vr = row.vr.first().map(String::as_str).unwrap_or("LO");
        let mut element = target.new_element(tag, vr);
        if let Validity::Blocked(why) = validate::check(vr, &row.vm, &target.charset, text) {
            return Err(why.reason);
        }
        let bytes = validate::encode(vr, text, &target.charset, target.order)
            .map_err(|failure| format!("Can't be stored: {failure}"))?;
        let bytes = pad_value(element.vr, bytes);
        element.length = Length::Defined(bytes.len() as u32);
        element.value = Value::Bytes(bytes);
        Ok(Edit::InsertElement {
            file,
            path: target.path(tag),
            element,
        })
    }

    /// What merging `patients` into `keep` would do, with `tree` the
    /// patient tree of this workspace: every file of the patients other
    /// than `keep` gets `keep`'s identity; `keep`'s own files are not
    /// touched. Refused for fewer than two patients, a key that is not an
    /// open patient, and a `keep` not among `patients`.
    pub fn merge_plan(
        &self,
        tree: &PatientTree,
        patients: &[PatientKey],
        keep: &PatientKey,
    ) -> Result<PatientPlan, PatientError> {
        let mut distinct: Vec<&PatientKey> = Vec::new();
        for key in patients {
            if !is_open_patient(tree, key) {
                return Err(PatientError::NotAPatient);
            }
            if !distinct.contains(&key) {
                distinct.push(key);
            }
        }
        if distinct.len() < 2 {
            return Err(PatientError::TooFewPatients);
        }
        if !distinct.contains(&keep) {
            return Err(PatientError::KeepNotListed);
        }
        let identity = self
            .identity_of(tree, keep)
            .ok_or(PatientError::NotAPatient)?;
        let files: Vec<FileId> = distinct
            .iter()
            .filter(|key| **key != keep)
            .flat_map(|key| BulkScope::Patient((*key).clone()).files(tree))
            .collect();
        Ok(self.relabel_plan(tree, &files, &identity, PatientCommand::Merge))
    }

    /// What splitting `files` off their patient as `identity` would do. The
    /// files must all be of one open patient; the identity needs a Patient
    /// ID, and must not be an open patient's: then the files are moved to
    /// it instead ([`PatientError::IdentityOpen`]). Patient's Sex is not
    /// compared: a split keeps it.
    pub fn split_plan(
        &self,
        tree: &PatientTree,
        files: &[FileId],
        identity: &Identity,
    ) -> Result<PatientPlan, PatientError> {
        selection_source(tree, files)?;
        let identity = Identity {
            id: identity.id.trim().to_owned(),
            issuer: identity.issuer.trim().to_owned(),
            name: identity.name.trim().to_owned(),
            birth_date: identity.birth_date.trim().to_owned(),
            sex: None,
        };
        if identity.id.is_empty() {
            return Err(PatientError::PatientIdRequired);
        }
        let key = identity.key();
        if tree.patients.iter().any(|p| p.key == key) {
            return Err(PatientError::IdentityOpen(key));
        }
        Ok(self.relabel_plan(tree, files, &identity, PatientCommand::Split))
    }

    /// What moving `files` to the open patient `target` would do: they get
    /// its identity. The files must all be of one open patient other than
    /// `target`.
    pub fn move_plan(
        &self,
        tree: &PatientTree,
        files: &[FileId],
        target: &PatientKey,
    ) -> Result<PatientPlan, PatientError> {
        let source = selection_source(tree, files)?;
        if !is_open_patient(tree, target) {
            return Err(PatientError::NotAPatient);
        }
        if &source == target {
            return Err(PatientError::SamePatient);
        }
        let identity = self
            .identity_of(tree, target)
            .ok_or(PatientError::NotAPatient)?;
        let label = tree
            .patients
            .iter()
            .find(|p| &p.key == target)
            .map(|p| p.label.clone())
            .unwrap_or_default();
        Ok(self.relabel_plan(tree, files, &identity, PatientCommand::Move(label)))
    }

    /// Applies `plan` as one command of `kind` asked for by `source`.
    fn apply_patient_plan(
        &mut self,
        plan: Result<PatientPlan, PatientError>,
        kind: CommandKind,
        source: Source,
    ) -> Result<&Command, PatientError> {
        let plan = plan?;
        if !plan.blocked.is_empty() {
            return Err(PatientError::Blocked);
        }
        if plan.edits.is_empty() {
            return Err(PatientError::NothingToChange);
        }
        self.apply(kind, plan.edits, source)
            .map_err(PatientError::Apply)
    }

    /// Merges `patients` into `keep`, as [`Workspace::merge_plan`] works it
    /// out from the files as they are now, as one
    /// [`CommandKind::MergePatients`] command asked for by `source`, and
    /// returns it. Refused, changing nothing, when the plan is refused, a
    /// value is blocked, or nothing would change. Nothing is written to
    /// disk.
    pub fn merge_patients(
        &mut self,
        tree: &PatientTree,
        patients: &[PatientKey],
        keep: &PatientKey,
        source: Source,
    ) -> Result<&Command, PatientError> {
        let plan = self.merge_plan(tree, patients, keep);
        self.apply_patient_plan(plan, CommandKind::MergePatients, source)
    }

    /// Splits `files` off their patient as `identity`, as
    /// [`Workspace::split_plan`] works it out, as one
    /// [`CommandKind::SplitPatient`] command. Refused as
    /// [`Workspace::merge_patients`] is.
    pub fn split_patient(
        &mut self,
        tree: &PatientTree,
        files: &[FileId],
        identity: &Identity,
        source: Source,
    ) -> Result<&Command, PatientError> {
        let plan = self.split_plan(tree, files, identity);
        self.apply_patient_plan(plan, CommandKind::SplitPatient, source)
    }

    /// Moves `files` to `target`, as [`Workspace::move_plan`] works it out,
    /// as one [`CommandKind::MoveToPatient`] command. Refused as
    /// [`Workspace::merge_patients`] is.
    pub fn move_to_patient(
        &mut self,
        tree: &PatientTree,
        files: &[FileId],
        target: &PatientKey,
        source: Source,
    ) -> Result<&Command, PatientError> {
        let plan = self.move_plan(tree, files, target);
        self.apply_patient_plan(plan, CommandKind::MoveToPatient, source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Change;
    use crate::tree::build;
    use crate::tree::tests::{files_of, workspace_of};
    use sigiledit_dicom::{DicomFile, ElementPath};
    use test_corpus::{CORPUS_PATIENT, ISSUER_A, NO_PATIENT_ID, SECOND_PATIENT, SessionSpec};

    fn key(id: &str, issuer: &str) -> PatientKey {
        PatientKey::Patient {
            id: id.to_owned(),
            issuer: issuer.to_owned(),
        }
    }

    fn corpus() -> PatientKey {
        key(test_corpus::PATIENT_ID, "")
    }

    fn second() -> PatientKey {
        key("SYN-CORPUS-0002", "")
    }

    fn issuer_a() -> PatientKey {
        key("12345", "HOSP_A")
    }

    /// The corpus patient in `a/` and the second patient in `b/`.
    fn two_patients() -> Workspace {
        let first = files_of(1, &CORPUS_PATIENT);
        let other = files_of(2, &SECOND_PATIENT);
        workspace_of(&[("a", &first), ("b", &other)])
    }

    fn files(workspace: &Workspace) -> Vec<DicomFile> {
        workspace.files().iter().map(|f| f.file.clone()).collect()
    }

    fn patient_files(tree: &PatientTree, key: &PatientKey) -> Vec<FileId> {
        BulkScope::Patient(key.clone()).files(tree)
    }

    fn keys(tree: &PatientTree) -> Vec<PatientKey> {
        tree.patients.iter().map(|p| p.key.clone()).collect()
    }

    /// The text of the top-level element `tag` of `file`, `None` when
    /// absent.
    fn text_of(workspace: &Workspace, file: FileId, tag: u32) -> Option<String> {
        let open = workspace.get(file).unwrap();
        open.file.body.get(tag)?;
        Some(workspace.patient_text(file, tag).unwrap())
    }

    /// Sets the top-level `tag` of `file` to `text`, as an in-place edit.
    fn set(workspace: &mut Workspace, file: FileId, tag: u32, text: &str) {
        let index = workspace
            .get(file)
            .unwrap()
            .file
            .body
            .elements
            .iter()
            .position(|e| e.tag == tag)
            .unwrap();
        let target = workspace
            .edit_target(file, &NodePath::top(Part::Body, index, tag))
            .unwrap();
        let edit = target.stage(text, false).unwrap();
        workspace
            .apply(CommandKind::SetValue, vec![edit], Source::User)
            .unwrap();
    }

    /// Every element of `after` but the four patient elements is the same
    /// as in `before`.
    fn only_patient_elements_differ(before: &DicomFile, after: &DicomFile) {
        let others = |file: &DicomFile| {
            file.body
                .elements
                .iter()
                .filter(|e| !PATIENT_ELEMENTS.iter().any(|(tag, _)| *tag == e.tag))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(others(before), others(after));
        assert_eq!(before.meta, after.meta);
    }

    // @req-2.4 @unit: an open patient's identity is its key's ID and issuer
    // and its first file's name, birth date and sex; the (no Patient ID)
    // group has none.
    #[test]
    fn an_identity_comes_from_the_key_and_the_first_file() {
        let workspace = two_patients();
        let tree = build(&workspace);
        assert_eq!(
            workspace.identity_of(&tree, &corpus()),
            Some(Identity {
                id: test_corpus::PATIENT_ID.to_owned(),
                issuer: String::new(),
                name: test_corpus::PATIENT_NAME.to_owned(),
                birth_date: "19700101".to_owned(),
                sex: Some("O".to_owned()),
            })
        );
        assert_eq!(workspace.identity_of(&tree, &PatientKey::NoPatientId), None);
        assert_eq!(workspace.identity_of(&tree, &key("NOT-OPEN", "")), None);
    }

    // @req-2.4 @unit: merge gives every file of the other patient the kept
    // identity, as one command labelled with both patients; the tree
    // regroups, and one undo restores the files and the grouping.
    #[test]
    fn a_merge_is_one_command_and_one_undo_restores_the_grouping() {
        let mut workspace = two_patients();
        let tree = build(&workspace);
        let before = files(&workspace);
        let kept = patient_files(&tree, &corpus());
        let moved = patient_files(&tree, &second());
        let plan = workspace
            .merge_plan(&tree, &[corpus(), second()], &corpus())
            .unwrap();
        assert_eq!(plan.files, 10);
        assert_eq!(
            plan.summary(),
            "Keep the checked identity. 10 files get Patient ID, Issuer, Name and Birth Date \
             from it. Undoes as one step."
        );
        assert!(plan.can_confirm());
        assert!(plan.edits.iter().all(|e| moved.contains(&e.file())));
        assert_eq!(files(&workspace), before, "a plan changes nothing");

        let command = workspace
            .merge_patients(&tree, &[corpus(), second()], &corpus(), Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::MergePatients);
        assert_eq!(
            command.description.title,
            "Merge 2 patients into SYN-CORPUS-0001"
        );
        assert_eq!(command.patients, BTreeSet::from([corpus(), second()]));
        // Name and ID in each of the ten files, one line each.
        assert_eq!(command.description.lines.len(), 20);
        assert_eq!(workspace.pending().len(), 1);
        for &id in &moved {
            assert_eq!(
                text_of(&workspace, id, PATIENT_ID).as_deref(),
                Some(test_corpus::PATIENT_ID)
            );
            assert_eq!(
                text_of(&workspace, id, PATIENTS_NAME).as_deref(),
                Some(test_corpus::PATIENT_NAME)
            );
        }
        for (open, old) in workspace.files().iter().zip(&before) {
            if kept.contains(&open.id) {
                assert_eq!(&open.file, old, "the kept patient's files are untouched");
            } else {
                only_patient_elements_differ(old, &open.file);
            }
        }
        assert_eq!(keys(&build(&workspace)), [corpus()]);

        workspace.undo().unwrap();
        assert_eq!(files(&workspace), before);
        assert_eq!(keys(&build(&workspace)), [corpus(), second()]);
    }

    // @req-2.4 @unit: a missing issuer is added when the kept identity has
    // one; Patient's Sex and every other element stay as they were.
    #[test]
    fn a_missing_issuer_is_inserted_when_the_identity_has_one() {
        let other = files_of(2, &SECOND_PATIENT);
        let issued = files_of(3, &ISSUER_A);
        let mut workspace = workspace_of(&[("b", &other), ("c", &issued)]);
        let tree = build(&workspace);
        let before = files(&workspace);
        let plan = workspace
            .merge_plan(&tree, &[second(), issuer_a()], &issuer_a())
            .unwrap();
        let group = &plan.groups[0];
        assert_eq!(group.key, second());
        let lines: Vec<String> = group.changes.iter().map(|c| c.text(group.files)).collect();
        assert_eq!(
            lines,
            [
                "Patient's Name: SYNTHETIC^SECOND → SYNTHETIC^HOSPITAL_A",
                "Patient ID: SYN-CORPUS-0002 → 12345",
                "Issuer of Patient ID: (absent) → HOSP_A",
            ]
        );
        assert!(plan.edits.iter().any(
            |e| matches!(e, Edit::InsertElement { path, .. } if path.tag == ISSUER_OF_PATIENT_ID)
        ));
        let command = workspace
            .merge_patients(&tree, &[second(), issuer_a()], &issuer_a(), Source::User)
            .unwrap()
            .clone();
        assert!(command.changes.iter().any(
            |c| matches!(c, Change::InsertElement { path, .. } if path.tag == ISSUER_OF_PATIENT_ID)
        ));
        for (open, old) in workspace.files().iter().zip(&before) {
            assert_eq!(open.file.body.get(PATIENTS_SEX), old.body.get(PATIENTS_SEX));
            only_patient_elements_differ(old, &open.file);
        }
        assert_eq!(keys(&build(&workspace)), [issuer_a()]);
    }

    // @req-2.4 @unit: an issuer is set empty when the kept identity has
    // none, and the files join it.
    #[test]
    fn an_issuer_is_set_empty_when_the_identity_has_none() {
        let other = files_of(2, &SECOND_PATIENT);
        let issued = files_of(3, &ISSUER_A);
        let mut workspace = workspace_of(&[("b", &other), ("c", &issued)]);
        let tree = build(&workspace);
        let plan = workspace
            .merge_plan(&tree, &[second(), issuer_a()], &second())
            .unwrap();
        let group = &plan.groups[0];
        assert_eq!(group.key, issuer_a());
        assert!(
            group
                .changes
                .iter()
                .any(|c| c.text(group.files) == "Issuer of Patient ID: HOSP_A → (empty)"),
            "{:?}",
            group.changes
        );
        workspace
            .merge_patients(&tree, &[second(), issuer_a()], &second(), Source::User)
            .unwrap();
        let moved = patient_files(&tree, &issuer_a());
        for id in moved {
            assert_eq!(
                text_of(&workspace, id, ISSUER_OF_PATIENT_ID).as_deref(),
                Some("")
            );
        }
        assert_eq!(keys(&build(&workspace)), [second()]);
    }

    // @req-2.4 @unit: an element the files lack stays absent when the
    // identity has no value for it.
    #[test]
    fn an_absent_element_with_no_value_is_left_absent() {
        let mut workspace = two_patients();
        let tree = build(&workspace);
        let plan = workspace
            .merge_plan(&tree, &[corpus(), second()], &second())
            .unwrap();
        assert!(
            plan.edits
                .iter()
                .all(|e| e.path().tag != ISSUER_OF_PATIENT_ID)
        );
        workspace
            .merge_patients(&tree, &[corpus(), second()], &second(), Source::User)
            .unwrap();
        for open in workspace.files() {
            assert!(open.file.body.get(ISSUER_OF_PATIENT_ID).is_none());
        }
    }

    // @req-2.4 @req-8.5 @unit: a value a file's character set cannot hold
    // blocks the command, which changes nothing.
    #[test]
    fn a_value_the_charset_cannot_hold_blocks_the_command() {
        let mut workspace = two_patients();
        let tree = build(&workspace);
        let ct: Vec<FileId> = patient_files(&tree, &corpus())[..3].to_vec();
        let identity = Identity {
            id: "SYN-NEW".to_owned(),
            name: "山田^太郎".to_owned(),
            ..Identity::default()
        };
        let plan = workspace.split_plan(&tree, &ct, &identity).unwrap();
        assert_eq!(plan.blocked.len(), 3);
        assert_eq!(plan.blocked[0].label, "Patient's Name");
        assert!(!plan.can_confirm());
        let before = files(&workspace);
        assert_eq!(
            workspace.split_patient(&tree, &ct, &identity, Source::User),
            Err(PatientError::Blocked)
        );
        assert_eq!(files(&workspace), before);
        assert!(workspace.pending().is_empty());
    }

    // @req-2.4 @unit: merge needs two open patients or more, never the (no
    // Patient ID) group, and keeps one of them.
    #[test]
    fn a_merge_is_refused_without_two_patients_or_with_no_patient_id() {
        let first = files_of(1, &CORPUS_PATIENT);
        let other = files_of(2, &SECOND_PATIENT);
        let none = files_of(3, &NO_PATIENT_ID);
        let mut workspace = workspace_of(&[("a", &first), ("b", &other), ("n", &none)]);
        let tree = build(&workspace);
        let plan = |patients: &[PatientKey], keep: &PatientKey| {
            workspace.merge_plan(&tree, patients, keep).err()
        };
        assert_eq!(
            plan(&[corpus()], &corpus()),
            Some(PatientError::TooFewPatients)
        );
        assert_eq!(
            plan(&[corpus(), corpus()], &corpus()),
            Some(PatientError::TooFewPatients)
        );
        assert_eq!(
            plan(&[corpus(), PatientKey::NoPatientId], &corpus()),
            Some(PatientError::NotAPatient)
        );
        assert_eq!(
            plan(&[corpus(), second()], &PatientKey::NoPatientId),
            Some(PatientError::KeepNotListed)
        );
        assert_eq!(
            plan(&[corpus(), key("NOT-OPEN", "")], &corpus()),
            Some(PatientError::NotAPatient)
        );
        assert!(
            workspace
                .merge_patients(&tree, &[corpus()], &corpus(), Source::User)
                .is_err()
        );
        assert!(workspace.pending().is_empty());
        assert!(
            PatientError::TooFewPatients
                .to_string()
                .ends_with("Nothing was changed.")
        );
    }

    // @req-2.4 @unit: split gives only the selected files the new identity,
    // which starts from the source's issuer, name and birth date; they form
    // a new patient and the rest stay.
    #[test]
    fn a_split_moves_only_the_selected_files_to_a_new_patient() {
        let mut workspace = two_patients();
        let tree = build(&workspace);
        let ct_series = tree
            .series()
            .find(|s| s.name == "CT-Sim" && s.key.patient == corpus())
            .unwrap();
        let ct: Vec<FileId> = ct_series.instances.iter().map(|i| i.id).collect();
        assert_eq!(ct.len(), 3);
        let identity = Identity {
            id: " SYN-NEW ".to_owned(),
            sex: None,
            ..workspace.identity_of(&tree, &corpus()).unwrap()
        };
        let plan = workspace.split_plan(&tree, &ct, &identity).unwrap();
        assert!(plan.sex_differs.is_empty(), "a split keeps Patient's Sex");
        assert_eq!(plan.groups.len(), 1);
        assert_eq!(
            plan.groups[0].header(),
            "SYNTHETIC^CORPUS · SYN-CORPUS-0001 · 3 files"
        );
        assert_eq!(
            plan.groups[0].changes[0].text(3),
            "Patient ID: SYN-CORPUS-0001 → SYN-NEW"
        );
        assert_eq!(plan.groups[0].changes.len(), 1);
        assert_eq!(
            plan.summary(),
            "3 files get Patient ID, Issuer, Name and Birth Date from the new identity. \
             Undoes as one step."
        );
        let command = workspace
            .split_patient(&tree, &ct, &identity, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SplitPatient);
        assert_eq!(
            command.description.title,
            "Split 3 files to new patient SYN-NEW"
        );
        assert_eq!(
            command.patients,
            BTreeSet::from([corpus(), key("SYN-NEW", "")])
        );
        let after = build(&workspace);
        assert_eq!(patient_files(&after, &key("SYN-NEW", "")), ct);
        assert_eq!(patient_files(&after, &corpus()).len(), 7);
        assert_eq!(patient_files(&after, &second()).len(), 10);
    }

    // @req-2.4 @unit: split needs a Patient ID, and one that is not an open
    // patient's; it acts on one patient's files only.
    #[test]
    fn a_split_needs_a_new_patient_id_and_one_patients_files() {
        let first = files_of(1, &CORPUS_PATIENT);
        let other = files_of(2, &SECOND_PATIENT);
        let none = files_of(3, &NO_PATIENT_ID);
        let workspace = workspace_of(&[("a", &first), ("b", &other), ("n", &none)]);
        let tree = build(&workspace);
        let ours = patient_files(&tree, &corpus());
        let theirs = patient_files(&tree, &second());
        let split = |files: &[FileId], id: &str| {
            let identity = Identity {
                id: id.to_owned(),
                ..Identity::default()
            };
            workspace.split_plan(&tree, files, &identity).err()
        };
        assert_eq!(
            split(&ours[..1], "  "),
            Some(PatientError::PatientIdRequired)
        );
        assert_eq!(
            split(&ours[..1], "SYN-CORPUS-0002"),
            Some(PatientError::IdentityOpen(second()))
        );
        assert_eq!(
            split(&ours[..1], test_corpus::PATIENT_ID),
            Some(PatientError::IdentityOpen(corpus()))
        );
        assert_eq!(split(&[], "X"), Some(PatientError::NoFiles));
        assert_eq!(
            split(&[ours[0], theirs[0]], "X"),
            Some(PatientError::MixedPatients)
        );
        let no_id: Vec<FileId> = workspace
            .files()
            .iter()
            .map(|f| f.id)
            .filter(|id| !ours.contains(id) && !theirs.contains(id))
            .collect();
        assert!(!no_id.is_empty());
        assert_eq!(split(&no_id, "X"), Some(PatientError::NotAPatient));
    }

    // @req-2.4 @unit: move gives the selected files the target's identity
    // and they join it; never to the patient they are in, nor from or to
    // the (no Patient ID) group.
    #[test]
    fn a_move_joins_the_target_and_is_refused_to_the_source() {
        let first = files_of(1, &CORPUS_PATIENT);
        let other = files_of(2, &SECOND_PATIENT);
        let none = files_of(3, &NO_PATIENT_ID);
        let mut workspace = workspace_of(&[("a", &first), ("b", &other), ("n", &none)]);
        let tree = build(&workspace);
        let ours = patient_files(&tree, &corpus());
        let theirs = patient_files(&tree, &second());
        let no_id = patient_files(&tree, &PatientKey::NoPatientId);
        assert!(no_id.is_empty(), "the group is never a patient's files");
        let no_id: Vec<FileId> = workspace
            .files()
            .iter()
            .map(|f| f.id)
            .filter(|id| !ours.contains(id) && !theirs.contains(id))
            .collect();
        let refused =
            |files: &[FileId], target: &PatientKey| workspace.move_plan(&tree, files, target).err();
        assert_eq!(
            refused(&ours[..2], &corpus()),
            Some(PatientError::SamePatient)
        );
        assert_eq!(
            refused(&[ours[0], theirs[0]], &second()),
            Some(PatientError::MixedPatients)
        );
        assert_eq!(
            refused(&no_id[..1], &second()),
            Some(PatientError::NotAPatient)
        );
        assert_eq!(
            refused(&ours[..1], &PatientKey::NoPatientId),
            Some(PatientError::NotAPatient)
        );

        let moving = [ours[0], ours[4]];
        let plan = workspace.move_plan(&tree, &moving, &second()).unwrap();
        assert_eq!(
            plan.summary(),
            "2 files get Patient ID, Issuer, Name and Birth Date from SYNTHETIC^SECOND. \
             Undoes as one step."
        );
        let command = workspace
            .move_to_patient(&tree, &moving, &second(), Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::MoveToPatient);
        assert_eq!(
            command.description.title,
            "Move 2 files to patient SYN-CORPUS-0002"
        );
        assert_eq!(command.patients, BTreeSet::from([corpus(), second()]));
        let after = build(&workspace);
        let joined = patient_files(&after, &second());
        assert_eq!(joined.len(), 12);
        assert!(moving.iter().all(|id| joined.contains(id)));
        assert_eq!(patient_files(&after, &corpus()).len(), 8);
        workspace.undo().unwrap();
        assert_eq!(patient_files(&build(&workspace), &second()), theirs);
    }

    // @req-2.4 @unit: the preview groups by source patient with a file
    // count, folds files that change alike into one line with their count,
    // and flags a difference in Patient's Sex.
    #[test]
    fn the_preview_folds_lines_by_source_patient_and_flags_sex() {
        let mut workspace = two_patients();
        let tree = build(&workspace);
        let theirs = patient_files(&tree, &second());
        let first = *theirs.iter().min().unwrap();
        set(&mut workspace, theirs[3], PATIENTS_BIRTH_DATE, "19800101");
        set(&mut workspace, first, PATIENTS_SEX, "F");
        let plan = workspace
            .merge_plan(&tree, &[corpus(), second()], &corpus())
            .unwrap();
        assert_eq!(plan.groups.len(), 1);
        let group = &plan.groups[0];
        assert_eq!(
            group.header(),
            "SYNTHETIC^SECOND · SYN-CORPUS-0002 · 10 files"
        );
        let lines: Vec<String> = group.changes.iter().map(|c| c.text(group.files)).collect();
        assert_eq!(
            lines,
            [
                "Patient's Name: SYNTHETIC^SECOND → SYNTHETIC^CORPUS",
                "Patient ID: SYN-CORPUS-0002 → SYN-CORPUS-0001",
                "Patient's Birth Date: 19800101 → 19700101 (1 file)",
            ]
        );
        assert_eq!(
            plan.sex_differs,
            [SexDifference {
                key: second(),
                label: "SYNTHETIC^SECOND".to_owned(),
                sex: "F".to_owned(),
                identity_sex: "O".to_owned(),
            }]
        );
        assert_eq!(
            plan.sex_differs[0].text(),
            "Patient's Sex differs: SYNTHETIC^SECOND is F, the identity kept is O. It is not \
             changed."
        );
        // Patient's Sex is flagged, never changed.
        assert!(plan.edits.iter().all(|e| e.path().tag != PATIENTS_SEX));
    }

    // @req-2.4 @unit: the one patient of a selection.
    #[test]
    fn a_selection_belongs_to_one_patient_or_none() {
        let first = files_of(1, &CORPUS_PATIENT);
        let other = files_of(2, &SECOND_PATIENT);
        let none = files_of(3, &NO_PATIENT_ID);
        let workspace = workspace_of(&[("a", &first), ("b", &other), ("n", &none)]);
        let tree = build(&workspace);
        let ours = patient_files(&tree, &corpus());
        let theirs = patient_files(&tree, &second());
        let no_id: Vec<FileId> = workspace
            .files()
            .iter()
            .map(|f| f.id)
            .filter(|id| !ours.contains(id) && !theirs.contains(id))
            .collect();
        assert_eq!(selection_patient(&tree, &ours[..3]), Some(corpus()));
        assert_eq!(selection_patient(&tree, &[ours[0], theirs[0]]), None);
        assert_eq!(selection_patient(&tree, &[]), None);
        assert_eq!(selection_patient(&tree, &no_id), None);
    }

    // @req-2.4 @unit: editing Patient ID directly in one file of a patient
    // with 50 files changes only that element in that file.
    #[test]
    fn editing_patient_id_in_one_file_changes_only_that_element() {
        let seeds: Vec<Vec<test_corpus::CorpusFile>> = (1..=5)
            .map(|seed| files_of(seed, &CORPUS_PATIENT))
            .collect();
        let folders = ["a", "b", "c", "d", "e"];
        let sets: Vec<(&str, &[test_corpus::CorpusFile])> = folders
            .iter()
            .zip(&seeds)
            .map(|(folder, files)| (*folder, files.as_slice()))
            .collect();
        let mut workspace = workspace_of(&sets);
        assert_eq!(workspace.files().len(), 5 * SessionSpec::SMALL.file_count());
        assert_eq!(workspace.files().len(), 50);
        let before = files(&workspace);
        let edited = workspace.files()[17].id;
        set(&mut workspace, edited, PATIENT_ID, "SYN-OTHER");
        let command = &workspace.pending()[0];
        assert_eq!(command.changes.len(), 1);
        assert_eq!(workspace.pending_files(), [edited].into_iter().collect());
        let path = ElementPath::top(PATIENT_ID);
        for (open, old) in workspace.files().iter().zip(&before) {
            assert_eq!(workspace.is_pending(open.id, &path), open.id == edited);
            if open.id != edited {
                assert_eq!(&open.file, old);
            } else {
                only_patient_elements_differ(old, &open.file);
                assert_eq!(
                    open.file.body.get(PATIENTS_NAME),
                    old.body.get(PATIENTS_NAME)
                );
            }
        }
    }
}
