// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *De-identify* dialog (requirements 7.2, 7.3, 7.5, 7.6 and 7.7;
//! design page *De-identify*): the settings of a de-identification run of
//! the current patient, its dry run, and what the run did.
//!
//! [`DeidentifyState`] holds what the dialog shows; [`prepare`] runs the
//! engine ([`sigiledit_model::deidentify`]) on in-memory copies of the files
//! in scope and, with *Regenerate UIDs* ticked, points every reference to a
//! regenerated UID in the copies at its new UID, through the same reference
//! scan and rewrite Regenerate UIDs uses ([`ReferenceIndex::scan`],
//! [`rewrite_references`]). The dry run's counts come from it. The primary
//! button ([`DeidentifyState::start_run`]) hands the run to
//! [`crate::deid_run`], which reads the same files in full, goes through
//! the same [`prepare_files`], and writes the copies and the change report;
//! the dialog shows what it did ([`DeidentifyState::result_lines`]).
//! Nothing here changes a loaded file or writes a DICOM file. No control
//! saves in place: de-identification always writes copies (7.5).
//!
//! - **Title bar:** the patient's name and *always written as copies*; the
//!   scope list, *Whole patient*, and the selection in the patient tree
//!   when there is one, each with its series and file counts. The
//!   selection holds every file it covers, whichever patients they belong
//!   to (story 1044); one that spans patients says how many, and each
//!   patient is then de-identified as one of its own with a pseudonym of
//!   its own ([`pseudonyms`]), in one run, one output folder and one change
//!   report. Patient Name and Patient ID cannot be typed then, and no
//!   values are saved.
//! - **Profile options:** the seven of [`OFFERED`], all off when the dialog
//!   opens. Clean Pixel Data is never offered ([`PIXEL_NOTE`]); nor is
//!   *Retain Safe Private*: the engine has no list of safe private
//!   attributes, so private elements are always removed ([`PRIVATE_NOTE`]).
//!   *Retain UIDs* and *Regenerate UIDs* exclude each other: while one is
//!   ticked the other is unticked and disabled.
//! - **Keep structure names** ([`KEEP_NAMES_TEXT`]): ticked when the dialog
//!   opens, it keeps ROI Name (3006,0026), which the Basic Profile empties
//!   ([`DeidOptions::keep_structure_names`]). It is not a PS3.15 option, and
//!   the note under the options says so ([`STRUCTURE_NAMES_NOTE`]); *Clean
//!   Descriptors* wins over it.
//! - **Replacement values:** Patient Name, Patient ID and Patient's Birth
//!   Date, the *Date offset*, Study Description while *Clean Descriptors*
//!   is on, and each attribute added with *+ Add attribute…*
//!   ([`add_candidates`]), which can be removed again. A value typed
//!   overrides the profile's; an empty field keeps it ([`row_note`]). A
//!   value its VR or VM does not allow is marked with the reason and stops
//!   the run ([`DeidentifyState::can_run`]).
//! - **Pseudonym:** Patient Name and Patient ID open filled with a
//!   pseudonym ([`default_pseudonym`]: `ANON-0001`, or the next one that
//!   holds no loaded patient's Patient ID or name, as the run checks it),
//!   so the copies are one patient with an ID. Saved values win over it.
//!   Clearing the field leaves the value empty, as the profile does, and
//!   the row says so; saved with the field empty, it stays empty.
//! - **Date offset:** whole signed days ([`parse_offset`]). When none is
//!   typed, a random one drawn when the dialog opens is used and shown.
//!   Typing one turns *Retain Longitudinal Temporal Information with
//!   Modified Dates* on; the offset applies only with that option.
//! - **Saved values** (7.2): *Save these values for this patient* saves the
//!   typed values and the offset when the run starts
//!   ([`DeidentifyState::commit_saved`]), in [`crate::deid_values`], never
//!   on a keystroke. Opening the dialog for a patient with saved values
//!   fills the rows with them; *Load saved values* fills them again;
//!   *Forget saved values* clears them.
//! - **Before you export:** [`NO_GUARANTEE`], always; the copies to write
//!   and the files whose Burned In Annotation (0028,0301) is YES, named
//!   when there are any, and the files that may contain burned-in text
//!   ([`sigiledit_model::deid::burned_in`]), which are still written; the
//!   four statements; and the dry run, worked out again after every change,
//!   with its warnings: among them, files in scope that share a SOP
//!   Instance UID ([`shared_uid_note`]), whose copies would share a new one.
//!   The change report lists each UID replaced with its new UID
//!   ([`Prepared::uid_pairs`]).
//!   After a run: the copies written, the output folder and the report,
//!   or why nothing was written, and each file not written with why.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use slint::{Model, ModelRc, SharedString, VecModel};

use sigiledit_dicom::{DicomFile, Value};
use sigiledit_model::deid::{self, AttributeType, Rule, offset_text, parse_offset, random_offset};
use sigiledit_model::text::{group_thousands, string};
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::validate::{Validity, check};
use sigiledit_model::workspace::display_path;
use sigiledit_model::{
    BulkScope, CommandKind, DeidAction, DeidChange, DeidError, DeidOptions, Edit, ElementPath,
    FileId, LoadBatch, Location, NO_GUARANTEE, PatientKey, PatientTree, ReferenceIndex,
    Replacements, Source, TargetKind, UNLOADED_FILES_NOTE, Workspace, deidentify,
    rewrite_references,
};
use sigiledit_standard::{DeidOption, SpecificCharacterSet};

use crate::deid_run::{RunError, RunInput, RunOutcome};
use crate::deid_values::{DeidValuesStore, SavedValues};
use crate::ui::{AppWindow, DeidAddMatch, DeidCountRow, DeidOptionRow, DeidValueRow};

/// The one profile offered.
pub const PROFILE: &str = "Basic Application Confidentiality Profile (PS3.15 Annex E)";
/// After the patient's name in the title bar (7.5).
pub const COPIES_NOTE: &str = "always written as copies";
/// Under the options (7.6).
pub const PIXEL_NOTE: &str = "Clean Pixel Data is not offered: SigilEdit never changes pixel data.";
/// Under the options: the engine keeps no private element.
pub const PRIVATE_NOTE: &str =
    "Private elements are always removed. Retain Safe Private is not offered yet.";
/// The *Keep structure names* checkbox: SigilEdit's own, not the profile's.
pub const KEEP_NAMES_TEXT: &str = "Keep structure names (not part of the Basic profile)";
/// Under the options: what happens to structure names.
pub const STRUCTURE_NAMES_NOTE: &str = "PS3.15 Table E.1-1 empties ROI Name in the Basic profile. SigilEdit keeps structure names unless you untick Keep structure names or tick Clean Descriptors. Other structure text (description, generation description, observation label) is still removed.";
/// The pseudonym's prefix: Patient Name and Patient ID open as
/// `ANON-0001` ([`default_pseudonym`]).
pub const PSEUDONYM_PREFIX: &str = "ANON-";
/// The note of an empty Patient Name or Patient ID row, which the profile
/// empties.
pub const LEFT_EMPTY: &str = "left empty";
/// The same, where the profile gives a dummy value to a Type 1 attribute
/// (Patient ID's `Z/D`).
pub const LEFT_EMPTY_OR_DUMMY: &str = "left empty, or a dummy value where one is required";
/// The *Regenerate UIDs* checkbox (7.7).
pub const REGENERATE_TEXT: &str =
    "Regenerate UIDs, and update every reference to them in the copies";
/// The checkbox under the replacement values (7.2).
pub const SAVE_VALUES_TEXT: &str = "Save these values for this patient";
/// Beside *Save these values for this patient*: where they are kept.
pub const SAVED_LOCALLY_NOTE: &str =
    "Saved values stay on this computer, in SigilEdit's data folder.";
/// The *Date offset* row's name.
pub const OFFSET_NAME: &str = "Date offset";
/// The four statements of *Before you export* (7.5).
pub const STATEMENTS: [&str; 4] = [
    "Originals are never modified.",
    "Output folders are named Patient/Study/Series from the new values.",
    "The change log lists which tags changed, and each UID replaced with its new UID. It holds no other old value.",
    "No backups are written into the output folder.",
];
/// Under the burned-in lists (7.6).
pub const BURNED_IN_NOTE: &str = "These files are still written: SigilEdit never changes pixel data. Check their images before sharing them. Files not listed are not known to be free of burned-in text.";
/// The footer's note.
pub const FOOTER_NOTE: &str =
    "Written all-or-nothing into a temporary folder, renamed when complete.";
/// The dry run's status once it is worked out.
pub const UP_TO_DATE: &str = "Up to date";
/// The primary button while a run writes.
pub const WRITING: &str = "Writing\u{2026}";
/// The footer's note while a run writes.
pub const WRITING_NOTE: &str =
    "Writing the de-identified copies. Cancel stops the run and leaves nothing behind.";
/// *Cancel* once a run has ended: it closes the dialog.
pub const CLOSE_TEXT: &str = "Close";
/// Why the run cannot start without an output folder.
pub const CHOOSE_FOLDER: &str = "Choose an output folder.";
/// The note when loaded files are outside the scope (7.7).
pub const OUTSIDE_SCOPE_NOTE: &str = "Loaded files outside the chosen scope are not changed.";
/// The note of the Patient Name and Patient ID rows while the scope spans
/// patients (story 1044): each patient gets a pseudonym of its own, which
/// cannot be typed.
pub const PER_PATIENT_NOTE: &str = "ANON-nnnn per patient: each patient gets its own";
/// The note of a row whose value was saved for the dialog's patient, while
/// the scope spans patients: it is left out, so no other patient gets it.
pub const SAVED_FOR_ONE_NOTE: &str = "saved for one patient: not used across patients";

/// (0010,0010) Patient's Name.
const PATIENT_NAME: u32 = 0x0010_0010;
/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (0010,0030) Patient's Birth Date.
const BIRTH_DATE: u32 = 0x0010_0030;
/// (0008,1030) Study Description.
const STUDY_DESCRIPTION: u32 = 0x0008_1030;

/// The rows always listed.
const FIXED_ROWS: [u32; 3] = [PATIENT_NAME, PATIENT_ID, BIRTH_DATE];

/// The options the dialog offers, in the board's order, two to a row.
/// Retain Safe Private, Full Dates and Clean Graphics are not offered.
pub const OFFERED: [DeidOption; 7] = [
    DeidOption::RetainLongitudinalModifiedDates,
    DeidOption::RetainPatientCharacteristics,
    DeidOption::RetainDeviceIdentity,
    DeidOption::RetainInstitutionIdentity,
    DeidOption::RetainUids,
    DeidOption::CleanDescriptors,
    DeidOption::CleanStructuredContent,
];

/// An option's checkbox label.
pub fn option_label(option: DeidOption) -> &'static str {
    match option {
        DeidOption::RetainSafePrivate => "Retain Safe Private",
        DeidOption::RetainUids => "Retain UIDs",
        DeidOption::RetainDeviceIdentity => "Retain Device Identity",
        DeidOption::RetainInstitutionIdentity => "Retain Institution Identity",
        DeidOption::RetainPatientCharacteristics => "Retain Patient Characteristics",
        DeidOption::RetainLongitudinalFullDates => {
            "Retain Longitudinal Temporal Information with Full Dates"
        }
        DeidOption::RetainLongitudinalModifiedDates => {
            "Retain Longitudinal Temporal Information with Modified Dates"
        }
        DeidOption::CleanDescriptors => "Clean Descriptors",
        DeidOption::CleanStructuredContent => "Clean Structured Content",
        DeidOption::CleanGraphics => "Clean Graphics",
    }
}

/// `tag` as the standard writes it: `(0010,0020)`.
fn tag_text(tag: u32) -> String {
    crate::deid_values::tag_text(tag)
}

/// The dictionary's name of `tag`, or its tag when it has none.
fn tag_name(tag: u32) -> String {
    sigiledit_standard::element(tag)
        .map(|element| element.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| tag_text(tag))
}

/// The dictionary's first VR and VM of `tag`.
fn vr_vm(tag: u32) -> Option<(&'static str, &'static str)> {
    let element = sigiledit_standard::element(tag)?;
    Some((element.vr.first()?.as_str(), element.vm.as_str()))
}

/// What the profile does to `tag` under `options`, as the engine resolves
/// it with the attribute's strictest Type anywhere; `None` when Table
/// E.1-1 has no row for it.
fn profile_rule(tag: u32, options: &DeidOptions) -> Option<deid::Resolved> {
    let row = deid::row_for(tag)?;
    let ty = deid::attribute_type(None, &[tag]);
    let vr = vr_vm(tag)
        .and_then(|(vr, _)| <[u8; 2]>::try_from(vr.as_bytes()).ok())
        .map_or(sigiledit_dicom::Vr::UN, sigiledit_dicom::Vr);
    Some(deid::resolve(row, options, ty, vr))
}

/// Why `text`, typed for `tag`, cannot be stored: its VR's or VM's rule,
/// or a character the default repertoire cannot hold, as the same value
/// goes into every file. `None` when it can, and for empty text.
pub fn value_problem(tag: u32, text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let (vr, vm) = vr_vm(tag)?;
    match check(vr, vm, &SpecificCharacterSet::default(), text) {
        Validity::Valid(_) => None,
        Validity::Blocked(blocked) => Some(blocked.reason),
    }
}

/// The note beside a replacement row for `tag`, with `typed` in its field,
/// under `options` (the design page's examples are *replaces profile
/// default*, *Type 2: kept empty* and *Clean Descriptors on*):
///
/// - a value that cannot be stored: why ([`value_problem`]);
/// - a value typed where the profile replaces the value: *replaces
///   profile default*; where it keeps or removes the element, the value is
///   not used, and the note says so;
/// - an empty Patient Name or Patient ID field, the user's choice, as the
///   dialog opens them with a pseudonym: *left empty* ([`LEFT_EMPTY`]), or
///   [`LEFT_EMPTY_OR_DUMMY`] for Patient ID, whose `Z/D` gives a dummy
///   where an IOD needs a value;
/// - an empty field, when an offered option's column gives the action:
///   *Clean Descriptors on*;
/// - otherwise what the profile does: *Type 2: kept empty*, *emptied*,
///   *dummy value*, *new UID*, *removed*, *kept*, *date shifted*.
pub fn row_note(tag: u32, typed: &str, options: &DeidOptions) -> String {
    if let Some(problem) = value_problem(tag, typed) {
        return problem;
    }
    let Some(resolved) = profile_rule(tag, options) else {
        return String::new();
    };
    if !typed.is_empty() {
        return match resolved.rule {
            Rule::Keep => "not used: the profile keeps it".to_owned(),
            Rule::Remove => "not used: the profile removes it".to_owned(),
            _ => "replaces profile default".to_owned(),
        };
    }
    if let Some(note) = left_empty(tag, resolved.rule) {
        return note.to_owned();
    }
    if let Some(option) = resolved.column.filter(|option| OFFERED.contains(option)) {
        return format!("{} on", option_label(option));
    }
    match resolved.rule {
        Rule::Empty if deid::attribute_type(None, &[tag]) == AttributeType::Two => {
            "Type 2: kept empty".to_owned()
        }
        Rule::Empty => "emptied".to_owned(),
        Rule::Dummy => "dummy value".to_owned(),
        Rule::NewUid => "new UID".to_owned(),
        Rule::Remove => "removed".to_owned(),
        Rule::Keep => "kept".to_owned(),
        Rule::Shift => "date shifted".to_owned(),
    }
}

/// Whether `tag` is one the dialog opens with a pseudonym: Patient Name
/// or Patient ID.
fn is_pseudonym_row(tag: u32) -> bool {
    tag == PATIENT_NAME || tag == PATIENT_ID
}

/// What an empty Patient Name or Patient ID row says, under `rule`, the
/// profile's: [`LEFT_EMPTY`], or [`LEFT_EMPTY_OR_DUMMY`] where the
/// attribute's strictest Type gives a dummy; `None` for another row.
fn left_empty(tag: u32, rule: Rule) -> Option<&'static str> {
    if !is_pseudonym_row(tag) {
        return None;
    }
    match rule {
        Rule::Empty => Some(LEFT_EMPTY),
        Rule::Dummy => Some(LEFT_EMPTY_OR_DUMMY),
        _ => None,
    }
}

/// The pseudonym Patient Name and Patient ID open with: `ANON-0001`, or
/// the first `ANON-nnnn` that holds no original value of a file loaded in
/// `workspace` as the run checks the patient folder named for it
/// ([`crate::deid_run::patient_values`]): no file's Patient ID, so two
/// patients de-identified in one workspace do not merge on it, and none
/// that the run would refuse, such as `ANON-0001` for an original Patient
/// ID `0001`. Where every `ANON-nnnn` would be refused, for a name with the
/// part `Anon`, the first such `ANONnnnn`. A patient de-identified in
/// another session can still be given the same one: saved values keep a
/// patient's own.
pub fn default_pseudonym(workspace: &Workspace) -> String {
    pseudonyms(workspace, 1).remove(0)
}

/// `count` pseudonyms, one for each patient of a run across patients (story
/// 1044): the first [`default_pseudonym`], then each next one that holds no
/// original value of a loaded file, so no two patients share one and the
/// run refuses none.
pub fn pseudonyms(workspace: &Workspace, count: usize) -> Vec<String> {
    let originals =
        crate::deid_run::patient_values(workspace.files().iter().map(|open| &open.file));
    let free = |pseudonym: &String| {
        !originals
            .iter()
            .any(|(value, _)| crate::deid_run::holds(pseudonym, value))
    };
    // Each original value can rule out at most one `ANONnnnn`, a single
    // word, so the second run of candidates always gives enough.
    let joined = PSEUDONYM_PREFIX.trim_end_matches('-');
    (1..=9999)
        .map(|n| format!("{PSEUDONYM_PREFIX}{n:04}"))
        .chain((1..).map(|n| format!("{joined}{n:04}")))
        .filter(free)
        .take(count.max(1))
        .collect()
}

/// The placeholder of an empty field for `tag`: what the profile puts
/// there, *(profile default)*; for an emptied Patient Name or Patient ID,
/// *left empty*, as the field held a pseudonym.
fn placeholder(tag: u32, options: &DeidOptions) -> String {
    let rule = profile_rule(tag, options).map(|r| r.rule);
    if let Some(note) = rule.and_then(|rule| left_empty(tag, rule)) {
        return note.to_owned();
    }
    let what = match rule {
        Some(Rule::Empty) => "empty".to_owned(),
        Some(Rule::Dummy) => vr_vm(tag)
            .and_then(|(vr, _)| <[u8; 2]>::try_from(vr.as_bytes()).ok())
            .and_then(|vr| deid::dummy_for(sigiledit_dicom::Vr(vr)))
            .filter(|value| value.iter().all(u8::is_ascii_graphic))
            .map_or_else(
                || "dummy".to_owned(),
                |value| String::from_utf8_lossy(&value).into_owned(),
            ),
        Some(Rule::NewUid) => "new UID".to_owned(),
        Some(Rule::Remove) => "removed".to_owned(),
        Some(Rule::Keep) => "kept".to_owned(),
        Some(Rule::Shift) => "shifted".to_owned(),
        None => "unchanged".to_owned(),
    };
    format!("{what} (profile default)")
}

/// The attributes *+ Add attribute…* offers under `options`, in Table
/// E.1-1's order: those whose value the profile replaces (it empties,
/// gives a dummy, shifts or cleans it), one tag each, neither private, a
/// sequence nor a UID, which the run regenerates. `shown` are left out, as
/// they already have a row; `query` keeps those whose tag or name holds it,
/// ignoring case.
pub fn add_candidates(options: &DeidOptions, shown: &[u32], query: &str) -> Vec<u32> {
    let query = query.trim().to_lowercase();
    sigiledit_standard::deid()
        .iter()
        .filter_map(|row| {
            let pattern = row.tag_pattern()?;
            (pattern.mask == u32::MAX).then_some(pattern.value)
        })
        .filter(|&tag| !sigiledit_standard::tag::is_private(tag) && !shown.contains(&tag))
        .filter(|&tag| matches!(vr_vm(tag), Some((vr, _)) if vr != "SQ" && vr != "UI"))
        .filter(|&tag| {
            profile_rule(tag, options).is_some_and(|resolved| {
                matches!(resolved.rule, Rule::Empty | Rule::Dummy | Rule::Shift)
            })
        })
        .filter(|&tag| {
            query.is_empty()
                || tag_text(tag).to_lowercase().contains(&query)
                || tag_name(tag).to_lowercase().contains(&query)
        })
        .collect()
}

/// One entry of the scope list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// *Whole patient*, *Selected series* or *Selected files*.
    pub name: String,
    /// The files, in the patient tree's order.
    pub files: Vec<FileId>,
    /// How many series they are in.
    pub series: usize,
    /// The files of each patient they belong to, in the tree's order: one
    /// list, unless the selection spans patients (story 1044), when each
    /// patient is de-identified as one of its own. The *(no Patient ID)*
    /// group's files are one list.
    pub patients: Vec<Vec<FileId>>,
}

impl Scope {
    /// The entry as the list shows it: *Whole patient · 28 series · 1,251
    /// files*, and *· 2 patients* when it spans more than one.
    pub fn text(&self) -> String {
        let mut text = format!(
            "{} · {} · {}",
            self.name,
            count_text(self.series, "series", "series"),
            count_text(self.files.len(), "file", "files")
        );
        if self.patients.len() > 1 {
            text.push_str(&format!(
                " · {}",
                count_text(self.patients.len(), "patient", "patients")
            ));
        }
        text
    }
}

/// The patient the dialog opens on: the patient of the first file of
/// `selection`, or else the first patient in `tree`. `None` with no files.
pub fn current_patient(tree: &PatientTree, selection: Option<&BulkScope>) -> Option<PatientKey> {
    let selected = selection
        .map(|scope| scope.files(tree))
        .and_then(|files| files.first().copied());
    if let Some(file) = selected
        && let Some(patient) = tree.patients.iter().find(|patient| {
            patient
                .studies
                .iter()
                .flat_map(|study| &study.series)
                .any(|series| series.instances.iter().any(|i| i.id == file))
        })
    {
        return Some(patient.key.clone());
    }
    tree.patients.first().map(|patient| patient.key.clone())
}

/// The scope list for `patient`: the whole patient, then every file of
/// `selection` in the tree, when there are any, whichever patients they
/// belong to (story 1044).
fn scopes(tree: &PatientTree, patient: &PatientKey, selection: Option<&BulkScope>) -> Vec<Scope> {
    if !tree.patients.iter().any(|p| &p.key == patient) {
        return Vec::new();
    }
    // Each file in the tree with its patient's and its series' index.
    let mut place: HashMap<FileId, (usize, usize)> = HashMap::new();
    let mut whole: Vec<FileId> = Vec::new();
    let mut series_index = 0;
    for (patient_index, node) in tree.patients.iter().enumerate() {
        for series in node.studies.iter().flat_map(|study| &study.series) {
            for instance in &series.instances {
                place.insert(instance.id, (patient_index, series_index));
                if &node.key == patient {
                    whole.push(instance.id);
                }
            }
            series_index += 1;
        }
    }
    let scope = |name: &str, ids: Vec<FileId>| {
        let mut patients: Vec<(usize, Vec<FileId>)> = Vec::new();
        for id in &ids {
            let Some(&(at, _)) = place.get(id) else {
                continue;
            };
            match patients.iter_mut().find(|(known, _)| *known == at) {
                Some((_, files)) => files.push(*id),
                None => patients.push((at, vec![*id])),
            }
        }
        Scope {
            name: name.to_owned(),
            series: ids
                .iter()
                .filter_map(|id| place.get(id).map(|(_, series)| series))
                .collect::<HashSet<_>>()
                .len(),
            files: ids,
            patients: patients.into_iter().map(|(_, files)| files).collect(),
        }
    };
    let mut list = vec![scope("Whole patient", whole)];
    if let Some(selection) = selection {
        let chosen: Vec<FileId> = selection
            .files(tree)
            .into_iter()
            .filter(|id| place.contains_key(id))
            .collect();
        if !chosen.is_empty() {
            let name = match selection {
                BulkScope::Series(_) => "Selected series",
                _ => "Selected files",
            };
            list.push(scope(name, chosen));
        }
    }
    list
}

/// What a run is asked to do: the files, the options, the date offset and
/// the values typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The files in scope, in order.
    pub files: Vec<FileId>,
    /// The options chosen; [`DeidOptions::regenerate_uids`] follows the
    /// references in the copies.
    pub options: DeidOptions,
    /// The date offset in days.
    pub offset: i32,
    /// The values typed, by tag.
    pub typed: Replacements,
    /// When the files are of more than one patient (story 1044): each
    /// patient's files and the pseudonym its Patient Name and Patient ID
    /// are given in place of those in `typed`, so each patient is
    /// de-identified as one of its own. Empty for one patient.
    pub per_patient: Vec<(Vec<FileId>, String)>,
}

/// The dry run's counts, from the engine's changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Elements given a dummy value or the value typed.
    pub replaced: usize,
    /// Elements emptied.
    pub emptied: usize,
    /// Elements removed.
    pub removed: usize,
    /// Dates shifted.
    pub shifted: usize,
    /// Distinct old UIDs given a new one.
    pub uids: usize,
    /// Elements the profile changes but the engine could not.
    pub failed: usize,
}

/// What [`prepare`] made: the de-identified copies and what was done.
#[derive(Clone, Debug)]
pub struct Prepared {
    /// Each file in scope with its de-identified copy, in order.
    pub files: Vec<(FileId, DicomFile)>,
    /// Every change the engine made, its `file` an index into `files`.
    pub changes: Vec<DeidChange>,
    /// The counts of `changes`.
    pub counts: Counts,
    /// The references in the copies pointed at a regenerated UID, with
    /// *Regenerate UIDs* ticked.
    pub references_updated: usize,
    /// The elements those references are in: each copy's index in `files`
    /// and the element's path in the copy. The change report lists them.
    pub references: Vec<(usize, ElementPath)>,
    /// Each UID replaced in the copies with its new UID, each old UID
    /// once, in the order first met: see [`uid_pairs`].
    pub uid_pairs: Vec<(String, String)>,
    /// What the dialog notes about the run.
    pub warnings: Vec<String>,
}

/// What the dialog notes of `count` files in scope that share SOP Instance
/// UID `uid`.
pub fn shared_uid_note(count: usize, uid: &str) -> String {
    format!(
        "{count} files in scope share SOP Instance UID {uid}: an edited copy opened next to its original? Their copies would get the same new UID. Remove one from the scope."
    )
}

/// One note ([`shared_uid_note`]) for each SOP Instance UID two or more of
/// `originals` share, in the order first met.
fn shared_uid_notes(originals: &[DicomFile]) -> Vec<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for file in originals {
        let uid = own_uid(file, TargetKind::SopInstance);
        if uid.is_empty() {
            continue;
        }
        match counts.iter_mut().find(|(known, _)| *known == uid) {
            Some((_, count)) => *count += 1,
            None => counts.push((uid, 1)),
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(uid, count)| shared_uid_note(count, &uid))
        .collect()
}

/// The UIDs of `value` (`\`-separated), without padding.
fn uids_in(value: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(value)
        .split('\\')
        .map(|uid| uid.trim_matches(|c| c == '\0' || c == ' ').to_owned())
        .collect()
}

/// Each UID replaced in `copies` with its new UID, each old UID once, in
/// the order first met: every UI element of `originals` the engine gave a
/// new UID or replaced (`changes`), each UID in it paired with the one in
/// the same place in its copy; then each copy's own Study, Series, SOP
/// Instance and Frame of Reference UID, which the reference rewrite follows
/// ([`follow_references`]). `copies` are in the order of `originals`;
/// `keep` says which files count, by index (the run lists only the files it
/// writes).
pub fn uid_pairs(
    originals: &[DicomFile],
    copies: &[&DicomFile],
    changes: &[DeidChange],
    keep: impl Fn(usize) -> bool,
) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |old: String, new: String| {
        if !old.is_empty() && !new.is_empty() && old != new && seen.insert(old.clone()) {
            pairs.push((old, new));
        }
    };
    for change in changes {
        if !keep(change.file) || !matches!(change.action, DeidAction::NewUid | DeidAction::Replaced)
        {
            continue;
        }
        let element =
            |file: &DicomFile| match sigiledit_model::tags::path::element_at(file, &change.path) {
                Some(element) if element.vr.0 == *b"UI" => match &element.value {
                    Value::Bytes(bytes) => Some(uids_in(bytes)),
                    _ => None,
                },
                _ => None,
            };
        let (Some(original), Some(copy)) = (
            originals.get(change.file).and_then(element),
            copies.get(change.file).and_then(|copy| element(copy)),
        ) else {
            continue;
        };
        if original.len() == copy.len() {
            for (old, new) in original.into_iter().zip(copy) {
                add(old, new);
            }
        }
    }
    for kind in TargetKind::ALL {
        for (index, (original, copy)) in originals.iter().zip(copies).enumerate() {
            if keep(index) {
                add(own_uid(original, kind), own_uid(copy, kind));
            }
        }
    }
    pairs
}

/// The counts of `changes` made to `originals`: see [`Counts`].
fn counts(originals: &[DicomFile], changes: &[DeidChange]) -> Counts {
    let mut counts = Counts::default();
    let mut olds: HashSet<String> = HashSet::new();
    for change in changes {
        match change.action {
            DeidAction::Replaced => counts.replaced += 1,
            DeidAction::Emptied => counts.emptied += 1,
            DeidAction::Removed => counts.removed += 1,
            DeidAction::Shifted => counts.shifted += 1,
            DeidAction::Failed(_) => counts.failed += 1,
            DeidAction::Kept => {}
            DeidAction::NewUid => {
                let old = originals
                    .get(change.file)
                    .and_then(|file| sigiledit_model::tags::path::element_at(file, &change.path));
                if let Some(Value::Bytes(bytes)) = old.map(|element| &element.value) {
                    for uid in String::from_utf8_lossy(bytes).split('\\') {
                        let uid = uid.trim_matches(|c| c == '\0' || c == ' ');
                        if !uid.is_empty() {
                            olds.insert(uid.to_owned());
                        }
                    }
                }
            }
        }
    }
    counts.uids = olds.len();
    counts
}

/// The UID of `kind` of `file`, at the top level of its body, without
/// padding; empty when absent.
fn own_uid(file: &DicomFile, kind: TargetKind) -> String {
    string(&file.body, kind.own_tag(), &SpecificCharacterSet::default()).unwrap_or_default()
}

/// De-identifies copies of `request`'s files in `workspace`, as they are
/// now, pending edits included, and with *Regenerate UIDs* follows the
/// references: see the [module documentation](self). Pure: neither the
/// workspace nor any file changes, and nothing is written.
///
/// With [`DeidOptions::regenerate_uids`], each old Study, Series, SOP
/// Instance and Frame of Reference UID is paired with the new one its
/// copies have; the copies are loaded into a workspace of their own, kept
/// only for this, and every reference to each old UID in them is pointed at
/// the new one by [`ReferenceIndex::scan`] and [`rewrite_references`], as
/// Regenerate UIDs does. An old UID given two new ones is left alone, with
/// a warning. Refuses what [`DeidOptions::validate`] refuses.
pub fn prepare(workspace: &Workspace, request: &Request) -> Result<Prepared, DeidError> {
    let ids: Vec<FileId> = request
        .files
        .iter()
        .copied()
        .filter(|&id| workspace.get(id).is_some())
        .collect();
    let originals: Vec<DicomFile> = ids
        .iter()
        .filter_map(|&id| workspace.get(id).map(|open| open.file.clone()))
        .collect();
    let outside = ids.len() < workspace.files().len();
    prepare_files(ids, &originals, request, outside)
}

/// [`prepare`], of `originals`, the files `ids` as the run reads them: the
/// dry run gives the loaded files, and the run ([`crate::deid_run`]) the
/// same files read in full. `outside` notes that loaded files are outside
/// the scope. Pure, as [`prepare`] is.
pub fn prepare_files(
    ids: Vec<FileId>,
    originals: &[DicomFile],
    request: &Request,
    outside: bool,
) -> Result<Prepared, DeidError> {
    let result = deidentify_by_patient(&ids, originals, request)?;
    let counts = counts(originals, &result.changes);
    let mut warnings = Vec::new();
    if outside {
        warnings.push(OUTSIDE_SCOPE_NOTE.to_owned());
    }
    warnings.extend(shared_uid_notes(originals));
    let mut copies = result.files;
    let mut references_updated = 0;
    let mut references = Vec::new();
    if request.options.regenerate_uids {
        warnings.push(UNLOADED_FILES_NOTE.to_owned());
        let followed = follow_references(originals, copies);
        copies = followed.files;
        references_updated = followed.updated;
        references = followed.elements;
        warnings.extend(followed.notes);
    }
    let uid_pairs = uid_pairs(
        originals,
        &copies.iter().collect::<Vec<_>>(),
        &result.changes,
        |_| true,
    );
    Ok(Prepared {
        files: ids.into_iter().zip(copies).collect(),
        changes: result.changes,
        counts,
        references_updated,
        references,
        uid_pairs,
        warnings,
    })
}

/// The engine's run of `originals`, the files `ids`, for `request`: in one
/// go, or with [`Request::per_patient`], each patient's files as a run of
/// their own, its Patient Name and Patient ID given its pseudonym, the
/// copies and changes then put back in the order of `ids`. A file in no
/// patient's list is run with the values typed.
fn deidentify_by_patient(
    ids: &[FileId],
    originals: &[DicomFile],
    request: &Request,
) -> Result<sigiledit_model::DeidResult, DeidError> {
    if request.per_patient.len() < 2 {
        return deidentify(originals, &request.options, request.offset, &request.typed);
    }
    let mut copies: Vec<Option<DicomFile>> = vec![None; originals.len()];
    let mut changes: Vec<DeidChange> = Vec::new();
    let groups = request
        .per_patient
        .iter()
        .map(|(files, pseudonym)| {
            (
                files.iter().copied().collect::<HashSet<_>>(),
                Some(pseudonym),
            )
        })
        .chain(std::iter::once((HashSet::new(), None)));
    for (files, pseudonym) in groups {
        let at: Vec<usize> = (0..originals.len())
            .filter(|&index| {
                copies[index].is_none() && (pseudonym.is_none() || files.contains(&ids[index]))
            })
            .collect();
        if at.is_empty() {
            continue;
        }
        let mut typed = request.typed.clone();
        if let Some(pseudonym) = pseudonym {
            for tag in [PATIENT_NAME, PATIENT_ID] {
                typed.insert(tag, pseudonym.as_bytes().to_vec());
            }
        }
        let group: Vec<DicomFile> = at.iter().map(|&index| originals[index].clone()).collect();
        let result = deidentify(&group, &request.options, request.offset, &typed)?;
        for (index, copy) in at.iter().zip(result.files) {
            copies[*index] = Some(copy);
        }
        changes.extend(result.changes.into_iter().map(|mut change| {
            change.file = at[change.file];
            change
        }));
    }
    // File by file in order, each file's changes as the engine met them.
    changes.sort_by_key(|change| change.file);
    Ok(sigiledit_model::DeidResult {
        files: copies.into_iter().flatten().collect(),
        changes,
    })
}

/// What [`follow_references`] did.
struct Followed {
    /// The copies, references pointed at the new UIDs.
    files: Vec<DicomFile>,
    /// How many references changed.
    updated: usize,
    /// Each element changed: the copy's index and the element's path.
    elements: Vec<(usize, ElementPath)>,
    /// The warnings.
    notes: Vec<String>,
}

/// Points every reference to an old UID in `copies` at its new UID: see
/// [`prepare`].
fn follow_references(originals: &[DicomFile], copies: Vec<DicomFile>) -> Followed {
    // Each old UID's new one, by kind, in the order first met.
    let mut pairs: Vec<(TargetKind, String, String)> = Vec::new();
    let mut split: HashSet<(TargetKind, String)> = HashSet::new();
    for kind in TargetKind::ALL {
        for (original, copy) in originals.iter().zip(&copies) {
            let (old, new) = (own_uid(original, kind), own_uid(copy, kind));
            if old.is_empty() || new.is_empty() || old == new {
                continue;
            }
            match pairs.iter().find(|(k, o, _)| *k == kind && *o == old) {
                Some((_, _, known)) if *known != new => {
                    split.insert((kind, old));
                }
                Some(_) => {}
                None => pairs.push((kind, old, new)),
            }
        }
    }
    let mut notes = Vec::new();
    if !split.is_empty() {
        notes.push(format!(
            "{} given more than one new UID, so references to {} are left unchanged.",
            count_text(split.len(), "old UID was", "old UIDs were"),
            if split.len() == 1 { "it" } else { "them" }
        ));
    }

    // The copies, in a workspace of their own that only this uses.
    let mut scratch = copies_workspace(copies);
    let index = ReferenceIndex::build(&scratch);
    let mut updated = 0;
    let mut refused = 0;
    let mut elements: Vec<(usize, ElementPath)> = Vec::new();
    for (kind, old, new) in &pairs {
        if split.contains(&(*kind, old.clone())) {
            continue;
        }
        let scan = index.scan(&scratch, *kind, old, None);
        let edits = rewrite_references(&scratch, &scan, new, None);
        if edits.is_empty() {
            continue;
        }
        let changed: Vec<(usize, ElementPath)> = edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::SetValue { file, path, .. } => {
                    let index = scratch.files().iter().position(|open| open.id == *file)?;
                    Some((index, path.clone()))
                }
                _ => None,
            })
            .collect();
        // Applied one UID at a time, so an element holding two old UIDs
        // gets both new ones.
        match scratch.apply(CommandKind::SetValue, edits, Source::User) {
            Ok(_) => {
                updated += scan.references();
                for element in changed {
                    if !elements.contains(&element) {
                        elements.push(element);
                    }
                }
            }
            Err(_) => refused += scan.references(),
        }
    }
    if refused > 0 {
        notes.push(format!(
            "{} could not be updated.",
            count_text(refused, "reference", "references")
        ));
    }
    let files = scratch
        .files()
        .iter()
        .map(|open| open.file.clone())
        .collect();
    Followed {
        files,
        updated,
        elements,
        notes,
    }
}

/// A workspace holding `copies`, in order, in memory only: what
/// [`prepare`] follows references in. Each has a made-up location of its
/// own; nothing is read or written.
pub fn copies_workspace(copies: Vec<DicomFile>) -> Workspace {
    let mut workspace = Workspace::new();
    workspace.add(LoadBatch {
        loaded: copies
            .into_iter()
            .enumerate()
            .map(|(index, file)| sigiledit_model::open::Loaded {
                location: Location::Disk(PathBuf::from(format!("deid-copy-{index}.dcm"))),
                file,
                bytes: None,
                stamp: None,
            })
            .collect(),
        skipped: Vec::new(),
        root: PathBuf::new(),
        dicomdirs: Vec::new(),
    });
    workspace
}

/// What the dialog says when the saved values' file, which could not be
/// read, was moved to `bad` before a run.
pub fn moved_note(bad: &Path) -> String {
    let name = bad
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| display_path(bad));
    format!(
        "{} could not be read; it was moved to {name}, and the values saved now start a new file.",
        crate::deid_values::FILE_NAME
    )
}

/// The rows of the replacement list, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// An attribute, by tag.
    Tag(u32),
    /// The *Date offset* row.
    Offset,
}

/// The dialog's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct DeidentifyState {
    patient: Option<PatientKey>,
    patient_label: String,
    selection: Option<BulkScope>,
    scopes: Vec<Scope>,
    scope: usize,
    /// A pseudonym for each patient of the scope that spans most of them
    /// (story 1044), in the order of [`Scope::patients`].
    pseudonyms: Vec<String>,
    options: DeidOptions,
    typed: BTreeMap<u32, String>,
    added: Vec<u32>,
    offset_text: String,
    /// The values loaded from the store for `patient`, by tag, while their
    /// rows are as loaded: left out while the scope spans patients.
    loaded: BTreeMap<u32, String>,
    /// Whether the offset is the one loaded from the store, as loaded.
    loaded_offset: bool,
    random_offset: i32,
    save_values: bool,
    store: Option<DeidValuesStore>,
    saved_note: String,
    output_folder: Option<PathBuf>,
    adding: Option<String>,
    burned: Vec<String>,
    may_contain: Vec<String>,
    prepared: Option<Result<Prepared, DeidError>>,
    notice: String,
    /// Whether a run is writing.
    running: bool,
    /// What the last run did.
    result: Option<Result<RunOutcome, RunError>>,
    /// What starting the last run said of the saved values' file moved
    /// aside, when it was.
    moved: Option<String>,
}

impl DeidentifyState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the dialog on `patient`, with `selection`, the patient tree's
    /// selection, as a second scope, chosen when there is one (story 1044);
    /// every option off but *Keep structure
    /// names*, a new random date offset, Patient Name and Patient ID filled
    /// with [`default_pseudonym`], and the rows filled with the values saved
    /// for the patient in `store`, when there are any, which win. The dry
    /// run is worked out.
    pub fn open(
        &mut self,
        patient: PatientKey,
        selection: Option<BulkScope>,
        workspace: &Workspace,
        tree: &PatientTree,
        store: Option<DeidValuesStore>,
    ) {
        *self = DeidentifyState {
            patient: Some(patient),
            // The selection's scope, when there is one: `refresh` falls back
            // to the whole patient when the selection holds no file.
            scope: usize::from(selection.is_some()),
            selection,
            random_offset: random_offset(),
            store,
            ..DeidentifyState::default()
        };
        self.options.keep_structure_names = true;
        if self.fill_saved(false) {
            self.save_values = true;
        }
        let pseudonym = default_pseudonym(workspace);
        for tag in FIXED_ROWS.into_iter().filter(|&tag| is_pseudonym_row(tag)) {
            self.typed.entry(tag).or_insert_with(|| pseudonym.clone());
        }
        self.refresh(workspace, tree);
    }

    /// Whether the dialog is open.
    pub fn is_open(&self) -> bool {
        self.patient.is_some()
    }

    /// Closes the dialog. Nothing is saved or written.
    pub fn close(&mut self) {
        *self = DeidentifyState::default();
    }

    /// Works out again what the dialog shows from the loaded files as they
    /// are now: the scopes, the burned-in lists and the dry run. The
    /// settings are kept.
    pub fn refresh(&mut self, workspace: &Workspace, tree: &PatientTree) {
        let Some(patient) = &self.patient else {
            return;
        };
        self.patient_label = tree
            .patients
            .iter()
            .find(|p| &p.key == patient)
            .map(|p| p.label.clone())
            .unwrap_or_default();
        self.scopes = scopes(tree, patient, self.selection.as_ref());
        if self.scope >= self.scopes.len() {
            self.scope = 0;
        }
        let most = self.scopes.iter().map(|s| s.patients.len()).max();
        self.pseudonyms = pseudonyms(workspace, most.unwrap_or(1));
        self.update(workspace);
    }

    /// Works out the burned-in lists and the dry run again, after a
    /// setting changed.
    pub fn update(&mut self, workspace: &Workspace) {
        if !self.is_open() {
            return;
        }
        let opened: Vec<(&DicomFile, String)> = self
            .files()
            .iter()
            .filter_map(|&id| workspace.get(id))
            .map(|open| (&open.file, open.location.file_name()))
            .collect();
        let found = deid::burned_in(opened.iter().map(|(file, _)| *file));
        let name = |index: &usize| opened[*index].1.clone();
        self.burned = found.yes.iter().map(name).collect();
        self.may_contain = found.may_contain.iter().map(name).collect();
        self.prepared = Some(prepare(workspace, &self.request()));
    }

    /// The patient the dialog is for.
    pub fn patient(&self) -> Option<&PatientKey> {
        self.patient.as_ref()
    }

    /// The scope list.
    pub fn scopes(&self) -> &[Scope] {
        &self.scopes
    }

    /// The index of the scope chosen.
    pub fn scope_index(&self) -> usize {
        self.scope
    }

    /// Scope `index` is now chosen.
    pub fn choose_scope(&mut self, index: usize) {
        if index < self.scopes.len() {
            self.scope = index;
            self.notice.clear();
        }
    }

    /// The files of the scope chosen.
    pub fn files(&self) -> &[FileId] {
        self.scopes
            .get(self.scope)
            .map_or(&[], |s| s.files.as_slice())
    }

    /// Whether the scope chosen holds files of more than one patient (story
    /// 1044): each is then de-identified as one of its own, with a
    /// pseudonym of its own ([`Self::pseudonyms`]), and Patient Name and
    /// Patient ID cannot be typed.
    pub fn spans_patients(&self) -> bool {
        self.scopes
            .get(self.scope)
            .is_some_and(|scope| scope.patients.len() > 1)
    }

    /// The pseudonym of each patient of the scope chosen, in the tree's
    /// order, while it spans patients; empty otherwise.
    pub fn pseudonyms(&self) -> Vec<String> {
        match self.scopes.get(self.scope) {
            Some(scope) if scope.patients.len() > 1 => {
                self.pseudonyms[..scope.patients.len().min(self.pseudonyms.len())].to_vec()
            }
            _ => Vec::new(),
        }
    }

    /// Whether row `row` cannot be typed in: Patient Name and Patient ID
    /// while the scope spans patients.
    pub fn read_only(&self, row: RowKind) -> bool {
        matches!(row, RowKind::Tag(tag) if is_pseudonym_row(tag)) && self.spans_patients()
    }

    /// What row `row`'s field shows: the text typed, or for a row that
    /// cannot be typed in, each patient's pseudonym.
    pub fn shown_value(&self, row: RowKind) -> String {
        if self.read_only(row) {
            self.pseudonyms().join(", ")
        } else {
            self.value(row).to_owned()
        }
    }

    /// The options chosen. *Retain Safe Private* is never set.
    pub fn options(&self) -> DeidOptions {
        self.options
    }

    /// Whether offered option `index` ([`OFFERED`]) can be ticked: *Retain
    /// UIDs* not while *Regenerate UIDs* is ticked.
    pub fn option_enabled(&self, index: usize) -> bool {
        OFFERED.get(index).is_some_and(|&option| {
            option != DeidOption::RetainUids || !self.options.regenerate_uids
        })
    }

    /// Offered option `index` ([`OFFERED`]) is now `on`. Ticking *Retain
    /// UIDs* unticks *Regenerate UIDs*; it cannot be ticked while that is.
    pub fn set_option(&mut self, index: usize, on: bool) {
        let Some(&option) = OFFERED.get(index) else {
            return;
        };
        if on && !self.option_enabled(index) {
            return;
        }
        self.options.set(option, on);
        if option == DeidOption::RetainUids && on {
            self.options.regenerate_uids = false;
        }
        self.notice.clear();
    }

    /// Whether *Keep structure names* is ticked.
    pub fn keep_structure_names(&self) -> bool {
        self.options.keep_structure_names
    }

    /// *Keep structure names* is now `on`.
    pub fn set_keep_structure_names(&mut self, on: bool) {
        self.options.keep_structure_names = on;
        self.notice.clear();
    }

    /// Whether *Regenerate UIDs* is ticked.
    pub fn regenerate(&self) -> bool {
        self.options.regenerate_uids
    }

    /// Whether *Regenerate UIDs* can be ticked: not while *Retain UIDs* is.
    pub fn regenerate_enabled(&self) -> bool {
        !self.options.retain_uids
    }

    /// *Regenerate UIDs* is now `on`. Ticking it unticks *Retain UIDs*; it
    /// cannot be ticked while that is.
    pub fn set_regenerate(&mut self, on: bool) {
        if on && !self.regenerate_enabled() {
            return;
        }
        self.options.regenerate_uids = on;
        if on {
            self.options.retain_uids = false;
        }
        self.notice.clear();
    }

    /// The replacement rows, in order: Patient Name, Patient ID, Patient's
    /// Birth Date, the date offset, Study Description while *Clean
    /// Descriptors* is on, then the attributes added.
    pub fn rows(&self) -> Vec<RowKind> {
        let mut rows: Vec<RowKind> = FIXED_ROWS.iter().map(|&t| RowKind::Tag(t)).collect();
        rows.push(RowKind::Offset);
        if self.options.clean_descriptors && !self.added.contains(&STUDY_DESCRIPTION) {
            rows.push(RowKind::Tag(STUDY_DESCRIPTION));
        }
        rows.extend(self.added.iter().map(|&t| RowKind::Tag(t)));
        rows
    }

    /// The tags with a row.
    fn shown_tags(&self) -> Vec<u32> {
        self.rows()
            .into_iter()
            .filter_map(|row| match row {
                RowKind::Tag(tag) => Some(tag),
                RowKind::Offset => None,
            })
            .collect()
    }

    /// The text in row `row`'s field: none for a value saved for the
    /// dialog's patient while the scope spans patients, as the other
    /// patients' copies must not get it.
    pub fn value(&self, row: RowKind) -> &str {
        if self.saved_for_one(row) {
            return "";
        }
        match row {
            RowKind::Tag(tag) => self.typed.get(&tag).map_or("", String::as_str),
            RowKind::Offset => &self.offset_text,
        }
    }

    /// Whether row `row` holds the value saved for the dialog's patient,
    /// as loaded, while the scope spans patients.
    fn saved_for_one(&self, row: RowKind) -> bool {
        self.spans_patients()
            && match row {
                RowKind::Tag(tag) => self.loaded.contains_key(&tag),
                RowKind::Offset => self.loaded_offset,
            }
    }

    /// Row `index`'s field now holds `text`. An offset typed turns *Retain
    /// Longitudinal Temporal Information with Modified Dates* on.
    pub fn set_value(&mut self, index: usize, text: &str) {
        let Some(row) = self.rows().get(index).copied() else {
            return;
        };
        if self.read_only(row) {
            return;
        }
        match row {
            RowKind::Tag(tag) => {
                self.loaded.remove(&tag);
                if text.is_empty() {
                    self.typed.remove(&tag);
                } else {
                    self.typed.insert(tag, text.to_owned());
                }
            }
            RowKind::Offset => {
                self.offset_text = text.to_owned();
                self.loaded_offset = false;
                if matches!(parse_offset(text), Ok(Some(_))) {
                    self.options.retain_longitudinal_modified_dates = true;
                }
            }
        }
        self.notice.clear();
    }

    /// Why row `row`'s value cannot be used; `None` when it can.
    pub fn problem(&self, row: RowKind) -> Option<String> {
        if self.read_only(row) {
            return None;
        }
        match row {
            RowKind::Tag(tag) => value_problem(tag, self.value(row)),
            RowKind::Offset => parse_offset(self.value(row))
                .err()
                .map(|error| error.to_string()),
        }
    }

    /// Row `row`'s note: see [`row_note`]; for the date offset, *all dates
    /// shift together*, or the option it needs.
    pub fn note(&self, row: RowKind) -> String {
        if self.read_only(row) {
            return PER_PATIENT_NOTE.to_owned();
        }
        if self.saved_for_one(row) {
            return SAVED_FOR_ONE_NOTE.to_owned();
        }
        match row {
            RowKind::Tag(tag) => row_note(tag, self.value(row), &self.options),
            RowKind::Offset => match self.problem(row) {
                Some(problem) => problem,
                None if self.options.shifts_dates() => "all dates shift together".to_owned(),
                None => format!(
                    "applies with {}",
                    option_label(DeidOption::RetainLongitudinalModifiedDates)
                ),
            },
        }
    }

    /// The offset used: the one typed, or else the random one drawn when
    /// the dialog opened.
    pub fn offset(&self) -> i32 {
        match parse_offset(self.value(RowKind::Offset)) {
            Ok(Some(days)) => days,
            _ => self.random_offset,
        }
    }

    /// The values typed in the rows shown, as the engine takes them: an
    /// empty field gives none, so the profile's default stays, as does a
    /// value saved for the dialog's patient while the scope spans patients.
    pub fn replacements(&self) -> Replacements {
        self.shown_tags()
            .into_iter()
            .filter(|&tag| !self.saved_for_one(RowKind::Tag(tag)))
            .filter_map(|tag| {
                let text = self.typed.get(&tag)?;
                (!text.is_empty()).then(|| (tag, text.as_bytes().to_vec()))
            })
            .collect()
    }

    /// The run the dialog asks for now.
    pub fn request(&self) -> Request {
        let mut options = self.options;
        options.retain_safe_private = false;
        let per_patient = match self.scopes.get(self.scope) {
            Some(scope) if scope.patients.len() > 1 => scope
                .patients
                .iter()
                .cloned()
                .zip(self.pseudonyms())
                .collect(),
            _ => Vec::new(),
        };
        Request {
            files: self.files().to_vec(),
            options,
            offset: self.offset(),
            typed: self.replacements(),
            per_patient,
        }
    }

    /// Whether the list of *+ Add attribute…* is open.
    pub fn adding(&self) -> bool {
        self.adding.is_some()
    }

    /// The text searched in the list of *+ Add attribute…*.
    pub fn add_query(&self) -> &str {
        self.adding.as_deref().unwrap_or("")
    }

    /// *+ Add attribute…*: opens its list.
    pub fn start_adding(&mut self) {
        self.adding = Some(String::new());
    }

    /// The list of *+ Add attribute…* now searches `query`.
    pub fn set_add_query(&mut self, query: &str) {
        if self.adding.is_some() {
            self.adding = Some(query.to_owned());
        }
    }

    /// The attributes the list of *+ Add attribute…* offers now.
    pub fn add_matches(&self) -> Vec<u32> {
        if self.adding.is_none() {
            return Vec::new();
        }
        add_candidates(&self.options, &self.shown_tags(), self.add_query())
    }

    /// Match `index` of the list is added as a row; the list closes.
    pub fn add_match(&mut self, index: usize) {
        if let Some(&tag) = self.add_matches().get(index) {
            self.added.push(tag);
            self.adding = None;
            self.notice.clear();
        }
    }

    /// Closes the list of *+ Add attribute…* with nothing added.
    pub fn cancel_adding(&mut self) {
        self.adding = None;
    }

    /// Whether row `row` can be removed: an attribute added.
    pub fn removable(&self, row: RowKind) -> bool {
        matches!(row, RowKind::Tag(tag) if self.added.contains(&tag))
    }

    /// Removes row `index`, when it is an attribute added, with its value.
    pub fn remove_row(&mut self, index: usize) {
        let Some(RowKind::Tag(tag)) = self.rows().get(index).copied() else {
            return;
        };
        if let Some(at) = self.added.iter().position(|&t| t == tag) {
            self.added.remove(at);
            self.typed.remove(&tag);
            self.loaded.remove(&tag);
            self.notice.clear();
        }
    }

    /// The output folder chosen.
    pub fn output_folder(&self) -> Option<&Path> {
        self.output_folder.as_deref()
    }

    /// The output folder is now `folder`: where the run writes the copies,
    /// its change report beside it.
    pub fn set_output_folder(&mut self, folder: PathBuf) {
        self.output_folder = Some(folder);
        self.notice.clear();
    }

    /// Whether *Save these values for this patient* is ticked.
    pub fn save_values(&self) -> bool {
        self.save_values && !self.spans_patients()
    }

    /// Whether values can be saved for this patient: there is a store and
    /// the patient has an ID.
    pub fn can_save_values(&self) -> bool {
        self.store.is_some()
            && self.patient.as_ref().is_some_and(DeidValuesStore::can_save)
            && !self.spans_patients()
    }

    /// *Save these values for this patient* is now `on`.
    pub fn set_save_values(&mut self, on: bool) {
        self.save_values = on && self.can_save_values();
    }

    /// The note beside the saved values: where they are kept, or what the
    /// last load, save or forget said.
    pub fn saved_note(&self) -> &str {
        if self.saved_note.is_empty() && self.can_save_values() {
            SAVED_LOCALLY_NOTE
        } else {
            &self.saved_note
        }
    }

    /// The values as they would be saved: the typed ones of the rows shown,
    /// and the offset. While dates are shifted, that is the offset the run
    /// uses, the random one when none is typed, so the next export of the
    /// patient shifts its dates by the same amount; otherwise the text typed.
    /// A Patient Name or Patient ID cleared is saved empty, so the dialog
    /// opens with it empty again rather than with the pseudonym.
    pub fn saved_values(&self) -> SavedValues {
        let offset = if self.options.shifts_dates() {
            offset_text(self.offset())
        } else {
            self.offset_text.trim().to_owned()
        };
        let mut saved = SavedValues {
            offset,
            ..SavedValues::default()
        };
        for tag in self.shown_tags() {
            let text = self.typed.get(&tag).map_or("", String::as_str);
            if !text.is_empty() || is_pseudonym_row(tag) {
                saved.insert(tag, text);
            }
        }
        saved
    }

    /// *Load saved values*: fills the rows with the values saved for this
    /// patient, adding a row for each attribute that has none. Returns
    /// whether there were any. A file that cannot be read is noted.
    pub fn load_saved(&mut self) -> bool {
        self.fill_saved(true)
    }

    /// Fills the rows with the saved values: see [`Self::load_saved`].
    /// When `announce`, the note says what was done, also when nothing is
    /// saved; a file that cannot be read is always noted.
    fn fill_saved(&mut self, announce: bool) -> bool {
        let (Some(store), Some(patient)) = (&self.store, &self.patient) else {
            return false;
        };
        match store.load(patient) {
            Ok(Some(saved)) => {
                for (tag, value) in saved.by_tag() {
                    if !self.shown_tags().contains(&tag) {
                        self.added.push(tag);
                    }
                    self.typed.insert(tag, value.clone());
                    self.loaded.insert(tag, value);
                }
                if !saved.offset.is_empty() {
                    self.offset_text = saved.offset.clone();
                    self.loaded_offset = true;
                    if matches!(parse_offset(&saved.offset), Ok(Some(_))) {
                        self.options.retain_longitudinal_modified_dates = true;
                    }
                }
                if announce {
                    self.saved_note = "Saved values loaded.".to_owned();
                }
                true
            }
            Ok(None) => {
                if announce {
                    self.saved_note = "No values are saved for this patient.".to_owned();
                }
                false
            }
            Err(reason) => {
                self.saved_note = format!("Saved values could not be read: {reason}.");
                false
            }
        }
    }

    /// *Forget saved values*: clears what is saved for this patient, and
    /// unticks *Save these values for this patient*. The rows keep their
    /// text.
    pub fn forget_saved(&mut self) {
        let (Some(store), Some(patient)) = (&self.store, &self.patient) else {
            return;
        };
        self.saved_note = match store.forget(patient) {
            Ok(()) => "Saved values forgotten for this patient.".to_owned(),
            Err(error) => format!("Saved values could not be forgotten: {error}."),
        };
        self.save_values = false;
    }

    /// Saves the values for this patient when *Save these values for this
    /// patient* is ticked: what starting the run does, never a keystroke.
    pub fn commit_saved(&mut self) -> Result<(), String> {
        if !self.save_values() {
            return Ok(());
        }
        let (Some(store), Some(patient)) = (&self.store, &self.patient) else {
            return Ok(());
        };
        store
            .save(patient, &self.saved_values())
            .map_err(|error| format!("The values could not be saved: {error}."))
    }

    /// The dry run, once worked out: the copies and changes, or why the run
    /// is refused.
    pub fn prepared(&self) -> Option<&Result<Prepared, DeidError>> {
        self.prepared.as_ref()
    }

    /// Why the run cannot start now, the first reason first; none when it
    /// can: every value valid, the offset readable, the options consistent,
    /// a file in scope, and an output folder chosen.
    pub fn blockers(&self) -> Vec<String> {
        let mut blockers = Vec::new();
        let bad = self
            .rows()
            .into_iter()
            .filter(|&row| self.problem(row).is_some())
            .count();
        if bad > 0 {
            blockers.push(format!(
                "{} not valid.",
                count_text(bad, "replacement value is", "replacement values are")
            ));
        }
        if let Err(error) = self.options.validate() {
            blockers.push(format!("{error}."));
        }
        if self.files().is_empty() {
            blockers.push("No file is in the scope.".to_owned());
        }
        if self.output_folder.is_none() {
            blockers.push(CHOOSE_FOLDER.to_owned());
        }
        blockers
    }

    /// Whether the run can start: see [`Self::blockers`]; not while one
    /// writes.
    pub fn can_run(&self) -> bool {
        !self.running && self.blockers().is_empty()
    }

    /// The primary button: *Write 1,251 de-identified copies*, or
    /// *Writing…* while a run writes.
    pub fn primary_text(&self) -> String {
        if self.running {
            return WRITING.to_owned();
        }
        format!(
            "Write {}",
            count_text(
                self.files().len(),
                "de-identified copy",
                "de-identified copies"
            )
        )
    }

    /// What the dialog said after the primary button; empty until then.
    pub fn notice(&self) -> &str {
        &self.notice
    }

    /// The primary button: starts the run when it can, of the files in
    /// scope in `workspace`, keeping the report's copy in `data_dir`.
    ///
    /// First, a saved-values file that cannot be read, or that a newer
    /// build wrote, is moved aside to `deid-values.json.bad`
    /// ([`DeidValuesStore::move_aside`]) and the dialog says so; if it
    /// cannot be moved, the run does not start. Then the values are saved
    /// for this patient when asked ([`Self::commit_saved`]). Returns what
    /// the run ([`crate::deid_run::run`]) needs; the dialog says *Writing…*
    /// until [`Self::finish_run`]. Nothing else is written here.
    pub fn start_run(
        &mut self,
        workspace: &Workspace,
        data_dir: Option<&Path>,
    ) -> Result<RunInput, String> {
        if self.running {
            return Err(WRITING_NOTE.to_owned());
        }
        if let Some(blocker) = self.blockers().into_iter().next() {
            self.notice = blocker.clone();
            return Err(blocker);
        }
        match &self.prepared {
            Some(Ok(_)) => {}
            Some(Err(error)) => {
                self.notice = format!("{error}.");
                return Err(self.notice.clone());
            }
            None => {
                self.notice = "The dry run is not worked out yet.".to_owned();
                return Err(self.notice.clone());
            }
        }
        self.moved = None;
        if let Some(store) = &self.store {
            match store.move_aside() {
                Ok(Some(bad)) => {
                    let note = moved_note(&bad);
                    self.saved_note = note.clone();
                    self.moved = Some(note);
                }
                Ok(None) => {}
                Err(error) => {
                    let reason = format!(
                        "{} could not be read, and could not be moved aside: {error}. Nothing was written.",
                        crate::deid_values::FILE_NAME
                    );
                    self.saved_note = reason.clone();
                    self.notice = reason.clone();
                    return Err(reason);
                }
            }
        }
        if let Err(reason) = self.commit_saved() {
            self.notice = reason.clone();
            return Err(reason);
        }
        let Some(output) = self.output_folder.clone() else {
            return Err(CHOOSE_FOLDER.to_owned());
        };
        self.running = true;
        self.result = None;
        self.notice = WRITING_NOTE.to_owned();
        Ok(crate::deid_run::input(
            workspace,
            &self.request(),
            output,
            data_dir.map(Path::to_path_buf),
            crate::change_log::now(),
        ))
    }

    /// Whether a run is writing.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// The run started by [`Self::start_run`] ended with `result`: the
    /// dialog shows it ([`Self::result_lines`]).
    pub fn finish_run(&mut self, result: Result<RunOutcome, RunError>) {
        self.running = false;
        self.notice = match &result {
            Ok(outcome) => format!(
                "Wrote {}.",
                count_text(
                    outcome.written,
                    "de-identified copy",
                    "de-identified copies"
                )
            ),
            Err(error) => error.reason.clone(),
        };
        self.result = Some(result);
    }

    /// What the last run did, the copies and report, or why nothing was
    /// written; then each file not written, by its own name, with why;
    /// then the notes. The saved values' file moved aside comes first.
    /// Empty before a run.
    pub fn result_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.moved.iter().cloned().collect();
        let Some(result) = &self.result else {
            if self.running {
                lines.push(WRITING_NOTE.to_owned());
            }
            return lines;
        };
        let (refused, notes) = match result {
            Ok(outcome) => {
                lines.push(format!(
                    "Wrote {} to {}.",
                    count_text(
                        outcome.written,
                        "de-identified copy",
                        "de-identified copies"
                    ),
                    display_path(&outcome.output)
                ));
                lines.push(format!(
                    "Change report: {} and {}.",
                    display_path(&outcome.report_json),
                    display_path(&outcome.report_csv)
                ));
                (&outcome.refused, outcome.notes.as_slice())
            }
            Err(error) => {
                lines.push(error.reason.clone());
                (&error.refused, &[][..])
            }
        };
        if !refused.is_empty() {
            lines.push(format!(
                "{} not written:",
                count_text(refused.len(), "file was", "files were")
            ));
            lines.extend(
                refused
                    .iter()
                    .map(|refused| format!("{}: {}", refused.name, refused.reason)),
            );
        }
        lines.extend(notes.iter().cloned());
        lines
    }

    /// Whether the last run wrote nothing.
    pub fn result_failed(&self) -> bool {
        matches!(self.result, Some(Err(_)))
    }

    /// The dry run's rows: label and count. The dates row only when dates
    /// are shifted, *References updated* only with *Regenerate UIDs*, and
    /// *Could not change* only when something could not be.
    pub fn dry_rows(&self) -> Vec<(String, String)> {
        let Some(Ok(prepared)) = &self.prepared else {
            return Vec::new();
        };
        let counts = prepared.counts;
        let n = group_thousands;
        let mut rows = vec![
            ("Attributes replaced".to_owned(), n(counts.replaced)),
            ("Attributes emptied".to_owned(), n(counts.emptied)),
            ("Attributes removed".to_owned(), n(counts.removed)),
        ];
        if self.options.shifts_dates() {
            rows.push((
                format!(
                    "Dates shifted {}",
                    offset_text(self.offset()).replacen('-', "\u{2212}", 1)
                ),
                n(counts.shifted),
            ));
        }
        rows.push(("UIDs regenerated".to_owned(), n(counts.uids)));
        if self.options.regenerate_uids {
            rows.push((
                "References updated".to_owned(),
                n(prepared.references_updated),
            ));
        }
        if counts.failed > 0 {
            rows.push(("Could not change".to_owned(), n(counts.failed)));
        }
        rows
    }

    /// The dry run's status: *Up to date*, or why it cannot run.
    pub fn dry_status(&self) -> String {
        match &self.prepared {
            Some(Ok(_)) => UP_TO_DATE.to_owned(),
            Some(Err(error)) => format!("{error}"),
            None => String::new(),
        }
    }

    /// The names of the files in scope whose Burned In Annotation is YES.
    pub fn burned_in(&self) -> &[String] {
        &self.burned
    }

    /// The names of the files in scope that may contain burned-in text.
    pub fn may_contain(&self) -> &[String] {
        &self.may_contain
    }

    /// The title bar's line: the patient's name, then *always written as
    /// copies*.
    pub fn patient_line(&self) -> String {
        if self.spans_patients() {
            let count = self.pseudonyms().len();
            return format!(
                "{} · {COPIES_NOTE}",
                count_text(count, "patient", "patients")
            );
        }
        if self.patient_label.is_empty() {
            COPIES_NOTE.to_owned()
        } else {
            format!("{} · {COPIES_NOTE}", self.patient_label)
        }
    }

    /// Gives the dialog's state to the window.
    pub fn sync(&self, window: &AppWindow) {
        let strings = |items: Vec<String>| -> ModelRc<SharedString> {
            ModelRc::new(VecModel::from(
                items
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            ))
        };
        window.set_deid_patient(self.patient_line().into());
        window.set_deid_scopes(strings(self.scopes.iter().map(Scope::text).collect()));
        window.set_deid_scope_index(i32::try_from(self.scope).unwrap_or(0));
        window.set_deid_profile(PROFILE.into());
        let options: Vec<DeidOptionRow> = OFFERED
            .iter()
            .enumerate()
            .map(|(index, &option)| DeidOptionRow {
                text: option_label(option).into(),
                checked: self.options.is_on(option),
                enabled: self.option_enabled(index),
            })
            .collect();
        window.set_deid_options(ModelRc::new(VecModel::from(options)));
        window.set_deid_keep_names_text(KEEP_NAMES_TEXT.into());
        window.set_deid_keep_names(self.options.keep_structure_names);
        window.set_deid_option_notes(strings(vec![
            STRUCTURE_NAMES_NOTE.to_owned(),
            PIXEL_NOTE.to_owned(),
            PRIVATE_NOTE.to_owned(),
        ]));
        let rows: Vec<DeidValueRow> = self
            .rows()
            .into_iter()
            .map(|row| {
                let (tag, name, placeholder) = match row {
                    RowKind::Tag(tag) => (
                        tag_text(tag),
                        tag_name(tag),
                        placeholder(tag, &self.options),
                    ),
                    RowKind::Offset => (
                        String::new(),
                        OFFSET_NAME.to_owned(),
                        format!("{} (random)", offset_text(self.random_offset)),
                    ),
                };
                DeidValueRow {
                    tag: tag.into(),
                    name: name.into(),
                    value: self.shown_value(row).into(),
                    placeholder: placeholder.into(),
                    note: self.note(row).into(),
                    invalid: self.problem(row).is_some(),
                    removable: self.removable(row),
                    read_only: self.read_only(row),
                }
            })
            .collect();
        // Changed in place while the rows stay the same, so the field being
        // typed in keeps its focus.
        let current = window.get_deid_rows();
        match current.as_any().downcast_ref::<VecModel<DeidValueRow>>() {
            Some(model) if model.row_count() == rows.len() => {
                for (index, row) in rows.into_iter().enumerate() {
                    if model.row_data(index).as_ref() != Some(&row) {
                        model.set_row_data(index, row);
                    }
                }
            }
            _ => window.set_deid_rows(ModelRc::new(VecModel::from(rows))),
        }
        window.set_deid_adding(self.adding());
        window.set_deid_add_query(self.add_query().into());
        let matches: Vec<DeidAddMatch> = self
            .add_matches()
            .into_iter()
            .map(|tag| DeidAddMatch {
                tag: tag_text(tag).into(),
                name: tag_name(tag).into(),
            })
            .collect();
        window.set_deid_add_matches(ModelRc::new(VecModel::from(matches)));
        window.set_deid_save_text(SAVE_VALUES_TEXT.into());
        window.set_deid_can_save_values(self.can_save_values());
        window.set_deid_save_values(self.save_values());
        window.set_deid_saved_note(self.saved_note().into());
        window.set_deid_regenerate_text(REGENERATE_TEXT.into());
        window.set_deid_regenerate(self.options.regenerate_uids);
        window.set_deid_regenerate_enabled(self.regenerate_enabled());
        window.set_deid_output_folder(
            self.output_folder
                .as_deref()
                .map(display_path)
                .unwrap_or_default()
                .into(),
        );
        window.set_deid_warning(NO_GUARANTEE.into());
        window.set_deid_copies(group_thousands(self.files().len()).into());
        window.set_deid_burned_count(group_thousands(self.burned.len()).into());
        window.set_deid_burned_files(strings(self.burned.clone()));
        window.set_deid_may_contain(strings(self.may_contain.clone()));
        window.set_deid_burned_note(BURNED_IN_NOTE.into());
        window.set_deid_statements(strings(
            STATEMENTS.iter().map(|s| (*s).to_owned()).collect(),
        ));
        window.set_deid_dry_status(self.dry_status().into());
        let rows: Vec<DeidCountRow> = self
            .dry_rows()
            .into_iter()
            .map(|(label, count)| DeidCountRow {
                label: label.into(),
                count: count.into(),
            })
            .collect();
        window.set_deid_dry_rows(ModelRc::new(VecModel::from(rows)));
        let warnings = match &self.prepared {
            Some(Ok(prepared)) => prepared.warnings.clone(),
            _ => Vec::new(),
        };
        window.set_deid_dry_notes(strings(warnings));
        window.set_deid_footer_note(FOOTER_NOTE.into());
        window.set_deid_primary_text(self.primary_text().into());
        window.set_deid_can_run(self.can_run());
        window.set_deid_blocked(
            self.blockers()
                .into_iter()
                .next()
                .unwrap_or_default()
                .into(),
        );
        window.set_deid_notice(self.notice.as_str().into());
        window.set_deid_busy(self.running);
        window.set_deid_result(strings(self.result_lines()));
        window.set_deid_result_failed(self.result_failed());
        window.set_deid_cancel_text(
            if self.result.is_some() {
                CLOSE_TEXT
            } else {
                "Cancel"
            }
            .into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{ReferenceGraph, StdFs, build_tree, scan_references};

    /// The workspace opened from `paths`, and its tree.
    fn opened(paths: &[PathBuf]) -> (Workspace, PatientTree) {
        let mut workspace = Workspace::new();
        workspace.open(paths, &StdFs);
        let tree = build_tree(&workspace);
        (workspace, tree)
    }

    /// The dialog open on the small session's patient, with no store.
    fn dialog(dir: &SessionDir) -> (Workspace, PatientTree, DeidentifyState) {
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let mut state = DeidentifyState::new();
        let patient = current_patient(&tree, None).expect("a patient");
        state.open(patient, None, &workspace, &tree, None);
        (workspace, tree, state)
    }

    fn index_of(option: DeidOption) -> usize {
        OFFERED.iter().position(|&o| o == option).unwrap()
    }

    fn row_index(state: &DeidentifyState, row: RowKind) -> usize {
        state.rows().iter().position(|&r| r == row).unwrap()
    }

    fn files(workspace: &Workspace) -> Vec<DicomFile> {
        workspace.files().iter().map(|f| f.file.clone()).collect()
    }

    // @req-7.6 @unit: the dialog offers exactly the seven options, all off
    // when it opens, and Keep structure names, on; neither Clean Pixel Data
    // nor Retain Safe Private is offered, and the dialog says why.
    #[test]
    fn the_options_are_the_seven_all_off_with_the_notes() {
        let dir = SessionDir::new("deid-options");
        let (_, _, mut state) = dialog(&dir);
        let labels: Vec<&str> = OFFERED.iter().map(|&o| option_label(o)).collect();
        assert_eq!(
            labels,
            [
                "Retain Longitudinal Temporal Information with Modified Dates",
                "Retain Patient Characteristics",
                "Retain Device Identity",
                "Retain Institution Identity",
                "Retain UIDs",
                "Clean Descriptors",
                "Clean Structured Content",
            ]
        );
        assert!(!labels.iter().any(|l| l.contains("Pixel")));
        assert!(!OFFERED.contains(&DeidOption::RetainSafePrivate));
        assert_eq!(
            state.options(),
            DeidOptions {
                keep_structure_names: true,
                ..DeidOptions::default()
            },
            "all off at open but Keep structure names"
        );
        assert!(!state.regenerate());
        assert!(PIXEL_NOTE.starts_with("Clean Pixel Data is not offered"));
        assert!(PRIVATE_NOTE.starts_with("Private elements are always removed"));
        for index in 0..OFFERED.len() {
            state.set_option(index, true);
        }
        assert!(!state.request().options.retain_safe_private);
        assert!(!state.options().retain_safe_private);
    }

    // @req-7.7 @unit: Retain UIDs and Regenerate UIDs exclude each other,
    // either way round.
    #[test]
    fn retain_uids_and_regenerate_uids_exclude_each_other() {
        let dir = SessionDir::new("deid-exclusion");
        let (_, _, mut state) = dialog(&dir);
        let retain = index_of(DeidOption::RetainUids);
        assert!(state.option_enabled(retain) && state.regenerate_enabled());

        state.set_regenerate(true);
        assert!(state.regenerate());
        assert!(!state.option_enabled(retain), "Retain UIDs is disabled");
        state.set_option(retain, true);
        assert!(!state.options().retain_uids, "and cannot be ticked");

        state.set_regenerate(false);
        state.set_option(retain, true);
        assert!(state.options().retain_uids);
        assert!(!state.regenerate_enabled(), "Regenerate UIDs is disabled");
        state.set_regenerate(true);
        assert!(!state.regenerate(), "and cannot be ticked");
        assert!(state.options().validate().is_ok());
    }

    // @req-7.2 @req-7.4 @unit: typing a date offset turns Modified Dates on;
    // without one, the random offset is used; a bad one is marked.
    #[test]
    fn typing_an_offset_turns_modified_dates_on() {
        let dir = SessionDir::new("deid-offset");
        let (workspace, _, mut state) = dialog(&dir);
        let random = state.offset();
        assert_ne!(random, 0);
        assert!(!state.options().retain_longitudinal_modified_dates);
        assert!(
            !state
                .dry_rows()
                .iter()
                .any(|(l, _)| l.starts_with("Dates shifted")),
            "no dates row while Modified Dates is off"
        );
        let offset = row_index(&state, RowKind::Offset);
        state.set_value(offset, "-42 days");
        assert!(state.options().retain_longitudinal_modified_dates);
        assert_eq!(state.offset(), -42);
        assert_eq!(state.note(RowKind::Offset), "all dates shift together");
        state.update(&workspace);
        assert!(
            state
                .dry_rows()
                .iter()
                .any(|(l, _)| l == "Dates shifted \u{2212}42 days"),
            "{:?}",
            state.dry_rows()
        );

        state.set_value(offset, "1.5");
        assert!(state.problem(RowKind::Offset).is_some());
        assert!(!state.can_run());
        state.set_value(offset, "");
        assert_eq!(state.offset(), random, "the random one again");
    }

    // @req-7.2 @unit: an empty field gives no replacement, so the profile's
    // default stays; a typed value is the replacement.
    #[test]
    fn an_empty_row_keeps_the_default_and_a_typed_one_overrides() {
        let dir = SessionDir::new("deid-rows");
        let (workspace, _, mut state) = dialog(&dir);
        for tag in [PATIENT_NAME, PATIENT_ID] {
            state.set_value(row_index(&state, RowKind::Tag(tag)), "");
        }
        assert!(state.replacements().is_empty());
        assert_eq!(
            state.note(RowKind::Tag(BIRTH_DATE)),
            "Type 2: kept empty",
            "the board's note"
        );
        state.set_value(
            row_index(&state, RowKind::Tag(PATIENT_NAME)),
            "STUDY01^PT03",
        );
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_ID)), "PT03");
        let typed = state.replacements();
        assert_eq!(typed.len(), 2);
        assert_eq!(typed[&PATIENT_NAME], b"STUDY01^PT03");
        assert_eq!(typed[&PATIENT_ID], b"PT03");
        assert_eq!(
            state.note(RowKind::Tag(PATIENT_ID)),
            "replaces profile default"
        );

        // The copies carry the typed values.
        state.update(&workspace);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        for (_, copy) in &prepared.files {
            let name = string(&copy.body, PATIENT_NAME, &SpecificCharacterSet::default());
            assert_eq!(name.as_deref(), Some("STUDY01^PT03"));
            let id = string(&copy.body, PATIENT_ID, &SpecificCharacterSet::default());
            assert_eq!(id.as_deref(), Some("PT03"));
        }
        // Emptied again, the default is back.
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_ID)), "");
        assert!(!state.replacements().contains_key(&PATIENT_ID));
    }

    // @req-7.2 @unit: Patient Name and Patient ID open with the pseudonym,
    // which the copies carry; saved values win over it; a cleared field
    // says it is left empty and gives an empty value in the copies.
    #[test]
    fn name_and_id_open_with_a_pseudonym_the_user_can_clear() {
        let dir = SessionDir::new("deid-pseudonym");
        let (workspace, tree, mut state) = dialog(&dir);
        assert_eq!(default_pseudonym(&workspace), "ANON-0001");
        assert_eq!(state.value(RowKind::Tag(PATIENT_NAME)), "ANON-0001");
        assert_eq!(state.value(RowKind::Tag(PATIENT_ID)), "ANON-0001");
        assert_eq!(state.value(RowKind::Tag(BIRTH_DATE)), "");
        assert_eq!(
            state.note(RowKind::Tag(PATIENT_ID)),
            "replaces profile default"
        );
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        let charset = SpecificCharacterSet::default();
        for (_, copy) in &prepared.files {
            for tag in [PATIENT_NAME, PATIENT_ID] {
                assert_eq!(
                    string(&copy.body, tag, &charset).as_deref(),
                    Some("ANON-0001")
                );
            }
        }

        // Cleared: left empty, as the profile does.
        for (tag, note) in [
            (PATIENT_NAME, LEFT_EMPTY),
            (PATIENT_ID, LEFT_EMPTY_OR_DUMMY),
        ] {
            state.set_value(row_index(&state, RowKind::Tag(tag)), "");
            assert_eq!(state.note(RowKind::Tag(tag)), note);
            assert_eq!(placeholder(tag, &state.options()), note);
        }
        assert!(state.replacements().is_empty());
        state.update(&workspace);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        for (_, copy) in &prepared.files {
            for tag in [PATIENT_NAME, PATIENT_ID] {
                assert_eq!(string(&copy.body, tag, &charset).as_deref(), Some(""));
            }
        }

        // Saved values win over the pseudonym.
        let patient = current_patient(&tree, None).unwrap();
        let store = DeidValuesStore::in_data_dir(&dir.path("data"));
        let mut saved = SavedValues::default();
        saved.insert(PATIENT_ID, "STUDY-7".to_owned());
        store.save(&patient, &saved).unwrap();
        let mut state = DeidentifyState::new();
        state.open(patient, None, &workspace, &tree, Some(store));
        assert_eq!(state.value(RowKind::Tag(PATIENT_ID)), "STUDY-7");
        assert_eq!(state.value(RowKind::Tag(PATIENT_NAME)), "ANON-0001");
    }

    // @req-7.2 @unit: the pseudonym is the first ANON-nnnn no loaded
    // patient has as its Patient ID.
    #[test]
    fn the_pseudonym_is_one_no_loaded_patient_has() {
        let dir = SessionDir::new("deid-pseudonym-free");
        let (mut workspace, _) = opened(&[dir.path("patient")]);
        let id = workspace.files()[0].id;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![sigiledit_model::Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(PATIENT_ID),
                    "anon-0001",
                )],
                Source::User,
            )
            .unwrap();
        assert_eq!(default_pseudonym(&workspace), "ANON-0002");
    }

    // @req-7.1 @unit: Keep structure names is on when the dialog opens, can
    // be unticked, and the note under the options says what happens to
    // structure names and that the profile empties them.
    #[test]
    fn keep_structure_names_is_on_and_its_note_says_so() {
        let dir = SessionDir::new("deid-keep-names");
        let (_, _, mut state) = dialog(&dir);
        assert!(state.keep_structure_names());
        assert!(state.request().options.keep_structure_names);
        assert!(KEEP_NAMES_TEXT.contains("not part of the Basic profile"));
        assert!(STRUCTURE_NAMES_NOTE.contains("Table E.1-1 empties ROI Name"));
        assert!(STRUCTURE_NAMES_NOTE.contains("Clean Descriptors"));
        state.set_keep_structure_names(false);
        assert!(!state.request().options.keep_structure_names);
    }

    // @req-7.6 @unit: two files in scope with one SOP Instance UID are
    // warned of in the dry run; the run is not blocked.
    #[test]
    fn files_sharing_a_sop_instance_uid_are_warned_of() {
        let dir = SessionDir::new("deid-shared-uid");
        let (workspace, _) = opened(&[dir.path("patient")]);
        let originals = files(&workspace);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let request = Request {
            files: ids.clone(),
            options: DeidOptions::default(),
            offset: 0,
            typed: Replacements::new(),
            per_patient: Vec::new(),
        };
        let clean = prepare_files(ids.clone(), &originals, &request, false).unwrap();
        assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);

        let mut twice = originals.clone();
        twice.push(originals[0].clone());
        let mut ids = ids;
        ids.push(ids[0]);
        let prepared = prepare_files(ids, &twice, &request, false).unwrap();
        let uid = own_uid(&originals[0], TargetKind::SopInstance);
        assert_eq!(prepared.warnings, [shared_uid_note(2, &uid)]);
        assert!(prepared.warnings[0].contains("2 files in scope share SOP Instance UID"));
        assert!(prepared.warnings[0].contains(&uid));
        let (copy, again) = (&prepared.files[0].1, &prepared.files.last().unwrap().1);
        assert_eq!(
            own_uid(copy, TargetKind::SopInstance),
            own_uid(again, TargetKind::SopInstance),
            "what the warning says"
        );
    }

    // @req-7.3 @unit: the UID pairs hold each old UID once with the new UID
    // its copies have, Study, Series, SOP Instance and Frame of Reference
    // UIDs among them.
    #[test]
    fn the_uid_pairs_hold_each_old_uid_once_with_its_new_one() {
        let dir = SessionDir::new("deid-uid-pairs");
        let (workspace, _, mut state) = dialog(&dir);
        state.set_regenerate(true);
        state.update(&workspace);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        let pairs = &prepared.uid_pairs;
        let olds: HashSet<&String> = pairs.iter().map(|(old, _)| old).collect();
        assert_eq!(olds.len(), pairs.len(), "each old UID once");
        assert_eq!(prepared.counts.uids, pairs.len(), "as the dry run counts");
        let new_of: HashMap<&String, &String> = pairs.iter().map(|(old, new)| (old, new)).collect();
        for kind in TargetKind::ALL {
            let mut seen = 0;
            for (id, copy) in &prepared.files {
                let old = own_uid(&workspace.get(*id).unwrap().file, kind);
                if old.is_empty() {
                    continue;
                }
                seen += 1;
                assert_eq!(
                    new_of.get(&old).map(|new| new.as_str()),
                    Some(own_uid(copy, kind).as_str()),
                    "{kind:?}"
                );
            }
            assert!(seen > 0, "{kind:?} is covered");
        }
        for (old, new) in pairs {
            assert_ne!(old, new);
            assert!(new.starts_with("2.25."), "{new}");
        }
    }

    // @req-7.2 @unit: Study Description is listed while Clean Descriptors
    // is on; an attribute is added from the list and removed again.
    #[test]
    fn rows_follow_clean_descriptors_and_can_be_added_and_removed() {
        let dir = SessionDir::new("deid-add");
        let (_, _, mut state) = dialog(&dir);
        let base = state.rows();
        assert_eq!(
            base,
            [
                RowKind::Tag(PATIENT_NAME),
                RowKind::Tag(PATIENT_ID),
                RowKind::Tag(BIRTH_DATE),
                RowKind::Offset
            ]
        );
        state.set_option(index_of(DeidOption::CleanDescriptors), true);
        assert_eq!(state.rows().last(), Some(&RowKind::Tag(STUDY_DESCRIPTION)));
        state.set_value(state.rows().len() - 1, "Pelvis VMAT");
        assert_eq!(
            state.note(RowKind::Tag(STUDY_DESCRIPTION)),
            "replaces profile default"
        );
        state.set_option(index_of(DeidOption::CleanDescriptors), false);
        assert_eq!(state.rows(), base);
        assert!(
            !state.replacements().contains_key(&STUDY_DESCRIPTION),
            "a hidden row gives no value"
        );

        // + Add attribute…: a searchable list of what the profile replaces.
        assert!(!state.adding());
        state.start_adding();
        assert!(state.adding());
        let all = state.add_matches();
        assert!(!all.is_empty());
        for tag in &all {
            assert!(!FIXED_ROWS.contains(tag), "rows shown are not offered");
            let (vr, _) = vr_vm(*tag).unwrap();
            assert!(vr != "SQ" && vr != "UI", "{tag:08X} {vr}");
        }
        state.set_add_query("institution name");
        let matches = state.add_matches();
        assert_eq!(matches, [0x0008_0080], "Institution Name");
        state.add_match(0);
        assert!(!state.adding());
        let added = RowKind::Tag(0x0008_0080);
        assert_eq!(state.rows().last(), Some(&added));
        assert!(state.removable(added));
        assert!(!state.removable(RowKind::Tag(PATIENT_ID)));
        state.set_value(row_index(&state, added), "SITE");
        assert!(state.replacements().contains_key(&0x0008_0080));
        state.remove_row(row_index(&state, added));
        assert_eq!(state.rows(), base);
        assert!(!state.replacements().contains_key(&0x0008_0080));
        // A fixed row is not removed.
        state.remove_row(0);
        assert_eq!(state.rows(), base);
    }

    // @req-7.2 @unit: a value not valid for its attribute is marked with the
    // reason and stops the run.
    #[test]
    fn an_invalid_value_is_marked_and_blocks_the_run() {
        let dir = SessionDir::new("deid-invalid");
        let (workspace, _, mut state) = dialog(&dir);
        state.set_output_folder(dir.path("out"));
        state.update(&workspace);
        assert!(state.can_run(), "{:?}", state.blockers());

        state.set_value(row_index(&state, RowKind::Tag(BIRTH_DATE)), "2026-12-01");
        let problem = state
            .problem(RowKind::Tag(BIRTH_DATE))
            .expect("a DA problem");
        assert_eq!(state.note(RowKind::Tag(BIRTH_DATE)), problem);
        assert!(!state.can_run());
        assert_eq!(state.blockers()[0], "1 replacement value is not valid.");
        assert!(state.start_run(&workspace, None).is_err());
        state.set_value(row_index(&state, RowKind::Tag(BIRTH_DATE)), "20261201");
        assert!(state.can_run());

        // A name with too many components.
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_NAME)), "A^B^C^D^E^F");
        assert!(state.problem(RowKind::Tag(PATIENT_NAME)).is_some());
        assert!(!state.can_run());
        // A character the default repertoire cannot hold.
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_NAME)), "Ä^B");
        assert!(state.problem(RowKind::Tag(PATIENT_NAME)).is_some());
        state.set_value(
            row_index(&state, RowKind::Tag(PATIENT_NAME)),
            "STUDY01^PT03",
        );
        assert!(state.can_run());
    }

    // @req-7.6 @unit: the run needs an output folder and files in scope;
    // the button counts the copies.
    #[test]
    fn the_run_needs_a_folder_and_counts_the_copies() {
        let dir = SessionDir::new("deid-folder");
        let (workspace, _, mut state) = dialog(&dir);
        assert_eq!(state.blockers(), ["Choose an output folder."]);
        assert_eq!(
            state.primary_text(),
            format!(
                "Write {} de-identified copies",
                group_thousands(workspace.files().len())
            )
        );
        state.set_output_folder(dir.path("out"));
        let before = files(&workspace);
        let input = state.start_run(&workspace, None).expect("the run starts");
        assert_eq!(input.files.len(), workspace.files().len());
        assert_eq!(input.output, dir.path("out"));
        assert!(state.is_running());
        assert_eq!(state.primary_text(), WRITING);
        assert!(!state.can_run(), "not while writing");
        assert!(state.start_run(&workspace, None).is_err(), "not twice");
        assert!(!dir.path("out").exists(), "starting writes nothing");
        assert_eq!(files(&workspace), before);
    }

    // @req-7.6 @unit: the scope list has the whole patient, and the
    // selection when there is one, each with its series and file counts.
    #[test]
    fn the_scope_list_counts_series_and_files() {
        let dir = SessionDir::new("deid-scopes");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let series = tree.series().find(|s| s.name == "CT-Sim").unwrap();
        let selection = BulkScope::Series(series.key.clone());
        let patient = current_patient(&tree, Some(&selection)).unwrap();
        assert_eq!(patient, tree.patients[0].key);
        let mut state = DeidentifyState::new();
        state.open(patient, Some(selection), &workspace, &tree, None);
        let all_series = tree.series().count();
        assert_eq!(state.scopes().len(), 2);
        assert_eq!(
            state.scopes()[0].text(),
            format!(
                "Whole patient · {} · {}",
                count_text(all_series, "series", "series"),
                count_text(workspace.files().len(), "file", "files")
            )
        );
        assert_eq!(
            state.scopes()[1].text(),
            format!(
                "Selected series · 1 series · {}",
                count_text(series.instances.len(), "file", "files")
            )
        );
        assert_eq!(state.scope_index(), 1, "the selection is chosen");
        assert_eq!(state.files().len(), series.instances.len());
        state.update(&workspace);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        assert_eq!(prepared.files.len(), series.instances.len());
        assert!(prepared.warnings.contains(&OUTSIDE_SCOPE_NOTE.to_owned()));
        assert!(state.patient_line().ends_with(COPIES_NOTE));
    }

    // @req-7.6 @unit: the dry run counts the engine's changes by action,
    // and failures get a row of their own.
    #[test]
    fn the_counts_are_the_engines_changes_by_action() {
        let dir = SessionDir::new("deid-counts");
        let (workspace, _, state) = dialog(&dir);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        let count = |action: DeidAction| {
            prepared
                .changes
                .iter()
                .filter(|change| change.action == action)
                .count()
        };
        let counts = prepared.counts;
        assert_eq!(counts.replaced, count(DeidAction::Replaced));
        assert_eq!(counts.emptied, count(DeidAction::Emptied));
        assert_eq!(counts.removed, count(DeidAction::Removed));
        assert_eq!(counts.shifted, 0);
        assert!(counts.removed > 0 && counts.emptied > 0);
        assert!(counts.uids > 0);
        assert_eq!(counts.failed, 0);
        let labels: Vec<String> = state.dry_rows().into_iter().map(|(l, _)| l).collect();
        assert_eq!(
            labels,
            [
                "Attributes replaced",
                "Attributes emptied",
                "Attributes removed",
                "UIDs regenerated"
            ]
        );
        assert_eq!(state.dry_status(), UP_TO_DATE);

        // A date that cannot be shifted fails, and shows on its own row.
        let mut broken = workspace.clone();
        let id = broken.files()[0].id;
        broken
            .apply(
                CommandKind::SetValue,
                vec![sigiledit_model::Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0008_0020),
                    "20261341",
                )],
                Source::User,
            )
            .unwrap();
        let mut state = state.clone();
        state.set_value(row_index(&state, RowKind::Offset), "-42");
        state.update(&broken);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        assert!(prepared.counts.failed > 0);
        assert!(state.dry_rows().contains(&(
            "Could not change".to_owned(),
            group_thousands(prepared.counts.failed)
        )));
    }

    // @req-7.7 @unit: with Regenerate UIDs, every reference in the copies
    // holds a new UID, the copies' reference graph has no broken link, and
    // neither the originals nor the workspace change; Pixel Data is
    // byte-identical.
    #[test]
    fn regenerate_uids_follows_every_reference_in_the_copies() {
        let dir = SessionDir::new("deid-regenerate");
        let (workspace, _, mut state) = dialog(&dir);
        let before = files(&workspace);
        state.set_regenerate(true);
        state.update(&workspace);
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        assert!(
            state
                .dry_rows()
                .iter()
                .any(|(l, _)| l == "References updated")
        );
        assert!(prepared.warnings.contains(&UNLOADED_FILES_NOTE.to_owned()));

        let copies = copies_workspace(prepared.files.iter().map(|(_, f)| f.clone()).collect());
        assert_eq!(copies.files().len(), before.len());
        assert_eq!(ReferenceGraph::build(&copies).broken_count(), 0);
        for kind in TargetKind::ALL {
            for original in &before {
                let old = own_uid(original, kind);
                if old.is_empty() {
                    continue;
                }
                assert!(
                    scan_references(&copies, kind, &old, None).hits.is_empty(),
                    "a reference to an old {kind:?} UID is left"
                );
                for (_, copy) in &prepared.files {
                    assert_ne!(own_uid(copy, kind), old, "{kind:?} is new");
                }
            }
        }
        assert_eq!(files(&workspace), before, "the workspace is unchanged");
        assert!(workspace.pending().is_empty());
        for (id, copy) in &prepared.files {
            let original = &workspace.get(*id).unwrap().file;
            assert_eq!(
                copy.body.get(0x7FE0_0010).map(|e| &e.value),
                original.body.get(0x7FE0_0010).map(|e| &e.value),
                "Pixel Data is byte-identical"
            );
        }
    }

    // @req-7.7 @unit: the follow-up points every reference to an old UID
    // at its new one, through the reference scan and rewrite, when the
    // copies' own UIDs changed and their references did not: the links
    // broken before are whole after.
    #[test]
    fn the_follow_up_points_references_at_the_new_uids() {
        let dir = SessionDir::new("deid-follow");
        let (workspace, _) = opened(&[dir.path("patient")]);
        let originals = files(&workspace);
        let mut copies = originals.clone();
        let mut new_of: HashMap<String, String> = HashMap::new();
        for copy in &mut copies {
            for kind in TargetKind::ALL {
                let old = own_uid(copy, kind);
                if old.is_empty() {
                    continue;
                }
                let next = format!("2.25.{}", 1000 + new_of.len());
                let new = new_of.entry(old).or_insert(next).clone();
                copy.set_value(
                    &sigiledit_model::ElementPath::top(kind.own_tag()),
                    new.into_bytes(),
                )
                .unwrap();
            }
        }
        let before = copies_workspace(copies.clone());
        assert!(ReferenceGraph::build(&before).broken_count() > 0);

        let followed = follow_references(&originals, copies);
        assert!(followed.updated > 0);
        assert!(!followed.elements.is_empty());
        assert!(followed.notes.is_empty(), "{:?}", followed.notes);
        let after = copies_workspace(followed.files);
        assert_eq!(ReferenceGraph::build(&after).broken_count(), 0);
        for old in new_of.keys() {
            for kind in TargetKind::ALL {
                assert!(
                    scan_references(&after, kind, old, None).hits.is_empty(),
                    "a {kind:?} reference to an old UID is left"
                );
            }
        }
    }

    // @req-7.2 @unit: with a store, ticked values are saved when the run
    // starts, never before, and fill the rows when the dialog opens again;
    // Forget clears them. Without a store nothing is written.
    #[test]
    fn saved_values_are_written_when_the_run_starts_and_filled_on_open() {
        let dir = SessionDir::new("deid-saved");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let patient = current_patient(&tree, None).unwrap();
        let store = DeidValuesStore::in_data_dir(&dir.path("data"));
        let mut state = DeidentifyState::new();
        state.open(
            patient.clone(),
            None,
            &workspace,
            &tree,
            Some(store.clone()),
        );
        assert!(state.can_save_values());
        assert!(!state.save_values(), "unticked with nothing saved");
        assert_eq!(state.saved_note(), SAVED_LOCALLY_NOTE);
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_ID)), "PT03");
        state.set_value(row_index(&state, RowKind::Offset), "-42 days");
        state.set_save_values(true);
        state.set_output_folder(dir.path("out"));
        state.update(&workspace);
        assert!(!store.path().exists(), "nothing saved before the run");
        state.start_run(&workspace, None).unwrap();
        assert!(store.path().exists());

        state.close();
        state.open(
            patient.clone(),
            None,
            &workspace,
            &tree,
            Some(store.clone()),
        );
        assert_eq!(state.value(RowKind::Tag(PATIENT_ID)), "PT03");
        assert_eq!(state.value(RowKind::Offset), "-42 days");
        assert!(state.options().retain_longitudinal_modified_dates);
        assert!(state.save_values());

        // Load saved values fills the rows again.
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_ID)), "other");
        assert!(state.load_saved());
        assert_eq!(state.value(RowKind::Tag(PATIENT_ID)), "PT03");

        state.forget_saved();
        assert!(!state.save_values());
        assert_eq!(store.load(&patient), Ok(None));
        assert!(!state.load_saved());

        // Without a store, nothing can be saved and nothing is written.
        let mut plain = DeidentifyState::new();
        plain.open(patient, None, &workspace, &tree, None);
        assert!(!plain.can_save_values());
        plain.set_save_values(true);
        assert!(!plain.save_values());
        assert_eq!(plain.commit_saved(), Ok(()));
    }

    // @req-7.2 @unit: a Patient Name cleared and saved stays cleared: the
    // dialog opens on the patient again with it empty, as saved, not with
    // the pseudonym, and the run gives the copies an empty name.
    #[test]
    fn a_cleared_name_saved_stays_cleared_when_the_dialog_opens_again() {
        let dir = SessionDir::new("deid-saved-cleared");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let patient = current_patient(&tree, None).unwrap();
        let store = DeidValuesStore::in_data_dir(&dir.path("data"));
        let mut state = DeidentifyState::new();
        state.open(
            patient.clone(),
            None,
            &workspace,
            &tree,
            Some(store.clone()),
        );
        state.set_value(row_index(&state, RowKind::Tag(PATIENT_NAME)), "");
        state.set_save_values(true);
        state.set_output_folder(dir.path("out"));
        state.update(&workspace);
        state.start_run(&workspace, None).unwrap();

        state.close();
        state.open(patient, None, &workspace, &tree, Some(store));
        assert!(state.save_values(), "values are saved for the patient");
        assert_eq!(state.value(RowKind::Tag(PATIENT_NAME)), "");
        assert_eq!(state.note(RowKind::Tag(PATIENT_NAME)), LEFT_EMPTY);
        assert_eq!(state.value(RowKind::Tag(PATIENT_ID)), "ANON-0001");
        let Some(Ok(prepared)) = state.prepared() else {
            panic!("a dry run");
        };
        let charset = SpecificCharacterSet::default();
        for (_, copy) in &prepared.files {
            assert_eq!(
                string(&copy.body, PATIENT_NAME, &charset).as_deref(),
                Some("")
            );
        }
    }

    // @req-7.2 @unit: with dates shifted and no offset typed, the random
    // offset the run uses is saved, and the next open uses the same one.
    #[test]
    fn the_random_offset_used_is_saved_and_reused() {
        let dir = SessionDir::new("deid-saved-offset");
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let patient = current_patient(&tree, None).unwrap();
        let store = DeidValuesStore::in_data_dir(&dir.path("data"));
        let mut state = DeidentifyState::new();
        state.open(
            patient.clone(),
            None,
            &workspace,
            &tree,
            Some(store.clone()),
        );
        assert_eq!(state.value(RowKind::Offset), "", "no offset typed");
        let index = OFFERED
            .iter()
            .position(|&o| o == DeidOption::RetainLongitudinalModifiedDates)
            .unwrap();
        state.set_option(index, true);
        let used = state.offset();
        state.set_save_values(true);
        state.set_output_folder(dir.path("out"));
        state.update(&workspace);
        state.start_run(&workspace, None).unwrap();

        state.close();
        state.open(patient, None, &workspace, &tree, Some(store));
        assert_eq!(state.offset(), used);
        assert_eq!(state.value(RowKind::Offset), offset_text(used));
        assert!(state.options().retain_longitudinal_modified_dates);
    }

    // @req-7.5 @unit: no text in the dialog offers to save in place:
    // de-identification always writes copies.
    #[test]
    fn the_dialog_offers_no_in_place_option() {
        let source = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("ui")
                .join("de-identify.slint"),
        )
        .unwrap();
        let mut texts: Vec<String> = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(|line| line.split('"').skip(1).step_by(2).map(str::to_owned))
            .collect();
        texts.extend(STATEMENTS.iter().map(|s| (*s).to_owned()));
        texts.extend(
            [
                COPIES_NOTE,
                FOOTER_NOTE,
                WRITING,
                WRITING_NOTE,
                CLOSE_TEXT,
                REGENERATE_TEXT,
            ]
            .map(str::to_owned),
        );
        assert!(
            texts.iter().any(|t| t == "Before you export"),
            "the texts are read"
        );
        for text in &texts {
            let lower = text.to_lowercase();
            assert!(
                !lower.contains("in place")
                    && !lower.contains("in-place")
                    && !lower.contains("overwrite"),
                "{text}"
            );
        }
        assert_eq!(COPIES_NOTE, "always written as copies");
    }

    // @req-7.3 @req-7.5 @unit: after a run the dialog says what it wrote
    // and where the report is, or why nothing was written, and lists each
    // file not written by its own name; *Cancel* becomes *Close*.
    #[test]
    fn the_result_says_what_the_run_did() {
        let dir = SessionDir::new("deid-result");
        let (workspace, _, mut state) = dialog(&dir);
        state.set_output_folder(dir.path("out"));
        state.update(&workspace);
        assert!(state.result_lines().is_empty());
        state.start_run(&workspace, None).unwrap();
        assert_eq!(state.result_lines(), [WRITING_NOTE]);
        let refused = crate::deid_run::Refused {
            name: "ct-002.dcm".to_owned(),
            label: "file 2 (CT)".to_owned(),
            reason: "(0008,0020) Study Date: a date that cannot be shifted".to_owned(),
        };
        state.finish_run(Ok(RunOutcome {
            written: 3,
            output: dir.path("out"),
            report_json: dir.path("out-report.json"),
            report_csv: dir.path("out-report.csv"),
            kept: None,
            refused: vec![refused.clone()],
            notes: vec![OUTSIDE_SCOPE_NOTE.to_owned()],
        }));
        assert!(!state.is_running());
        assert!(!state.result_failed());
        assert_eq!(state.notice(), "Wrote 3 de-identified copies.");
        assert_eq!(
            state.result_lines(),
            [
                format!("Wrote 3 de-identified copies to {}.", dir.shown("out")),
                format!(
                    "Change report: {} and {}.",
                    dir.shown("out-report.json"),
                    dir.shown("out-report.csv")
                ),
                "1 file was not written:".to_owned(),
                "ct-002.dcm: (0008,0020) Study Date: a date that cannot be shifted".to_owned(),
                OUTSIDE_SCOPE_NOTE.to_owned(),
            ]
        );
        assert!(state.can_run(), "it can run again");

        // A run that wrote nothing.
        state.start_run(&workspace, None).unwrap();
        state.finish_run(Err(RunError {
            reason: "No file could be de-identified, so nothing was written.".to_owned(),
            refused: vec![refused],
            cancelled: false,
        }));
        assert!(state.result_failed());
        assert_eq!(
            state.result_lines(),
            [
                "No file could be de-identified, so nothing was written.",
                "1 file was not written:",
                "ct-002.dcm: (0008,0020) Study Date: a date that cannot be shifted",
            ]
        );
        assert_eq!(state.notice(), state.result_lines()[0]);
    }

    // @req-7.2 @unit: starting a run moves a saved-values file that cannot
    // be read, or that a newer build wrote, to deid-values.json.bad before
    // the values are saved, and the dialog says so; the run starts with a
    // fresh file, and the old one keeps what it held.
    #[test]
    fn starting_a_run_moves_an_unreadable_saved_values_file_aside() {
        for content in ["not json", r#"{"version":99,"patients":[]}"#] {
            let dir = SessionDir::new("deid-moved");
            let (workspace, tree) = opened(&[dir.path("patient")]);
            let patient = current_patient(&tree, None).unwrap();
            let store = DeidValuesStore::in_data_dir(&dir.path("data"));
            std::fs::create_dir_all(dir.path("data")).unwrap();
            std::fs::write(store.path(), content).unwrap();
            let mut state = DeidentifyState::new();
            state.open(
                patient.clone(),
                None,
                &workspace,
                &tree,
                Some(store.clone()),
            );
            state.set_value(row_index(&state, RowKind::Tag(PATIENT_ID)), "PT03");
            state.set_save_values(true);
            state.set_output_folder(dir.path("out"));
            state.update(&workspace);
            state.start_run(&workspace, None).unwrap();

            let bad = dir.path("data/deid-values.json.bad");
            assert_eq!(std::fs::read_to_string(&bad).unwrap(), content);
            assert_eq!(state.saved_note(), moved_note(&bad));
            assert!(state.saved_note().contains("deid-values.json.bad"));
            assert_eq!(state.result_lines()[0], moved_note(&bad));
            let saved = store.load(&patient).unwrap().unwrap();
            assert_eq!(
                saved.by_tag(),
                [
                    (PATIENT_NAME, "ANON-0001".to_owned()),
                    (PATIENT_ID, "PT03".to_owned())
                ]
            );
        }
    }

    // @req-7.6 @unit: a file whose Burned In Annotation is YES is named.
    #[test]
    fn a_burned_in_file_is_named() {
        let dir = SessionDir::new("deid-burned");
        let (mut workspace, tree) = opened(&[dir.path("patient")]);
        let (_, _, mut state) = dialog(&dir);
        assert!(state.burned_in().is_empty());
        let open = &workspace.files()[0];
        let (id, name) = (open.id, open.location.file_name());
        workspace
            .apply(
                CommandKind::AddElement,
                vec![sigiledit_model::Edit::InsertElement {
                    file: id,
                    path: sigiledit_model::ElementPath::top(0x0028_0301),
                    element: sigiledit_dicom::Element {
                        tag: 0x0028_0301,
                        vr: sigiledit_dicom::Vr(*b"CS"),
                        form: sigiledit_dicom::HeaderForm::Explicit16,
                        length: sigiledit_dicom::Length::Defined(4),
                        value: Value::Bytes(b"YES ".to_vec()),
                        private_creator: None,
                        offset: 0,
                    },
                }],
                Source::User,
            )
            .unwrap();
        state.refresh(&workspace, &tree);
        assert_eq!(state.burned_in(), [name]);
    }
}
