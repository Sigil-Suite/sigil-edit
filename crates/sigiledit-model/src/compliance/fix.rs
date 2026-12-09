// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Fix actions (requirement 13.2): the fix of a compliance warning, where
//! the value it writes is known from the open files without guessing, added
//! to pending changes like any other edit.
//!
//! [`fix_for`] gives a finding's [`Fix`], or none:
//!
//! | Warning | Fix |
//! | --- | --- |
//! | A Type 2 attribute missing | [`Fix::AddEmpty`]: added empty, in tag order at its place |
//! | A Type 1 attribute missing or empty, whose value can be derived | [`Fix::CopyFromReferenced`] |
//! | A value not one of the enumerated values | [`Fix::SetTerm`], when exactly one allowed term matches it ignoring case and padding, or the attribute allows only one term |
//! | Anything else | None |
//!
//! A value is derived only as [`DERIVED`] lists: Referenced SOP Class UID
//! (0008,1150), copied from the SOP Class UID of the open file that the
//! Referenced SOP Instance UID beside it resolves to. A reference no open
//! file resolves (*Broken reference*) gets no fix: nothing says what it
//! should have been. Neither does a 1C or 2C attribute, a VR, VM or
//! character set fault, nor an attribute that takes several values.
//!
//! An IHE-RO profile warning gets the same fixes, when its rule reduces to
//! one of them: *is present* on a missing attribute to *Add empty*; *is
//! present with a value* to a derived value; and *is X* or *is X or Y* (with
//! or without *when it has a value*) to an enumerated value. Any other rule
//! gets none.
//!
//! A term that changes a value's meaning, not only its case or padding, is
//! never written into a UID or the description of the pixel data (group
//! 0028), whether a DICOM rule or a profile rule names it: there the only
//! allowed term would leave the object inconsistent with what it describes,
//! as Samples per Pixel set to 1 in a colour image would.
//!
//! [`apply_fix`] adds a fix as one command that changes one element in one
//! file: [`CommandKind::AddMissing`] for an attribute added, as *Add missing
//! attributes* adds it, and [`CommandKind::SetValue`] for a value set, as an
//! in-place edit sets it. One undo removes it.
//!
//! "Fix all of this kind" is the same fix of the same rule on the same
//! attribute in every open file that raises it ([`fix_all_plan`]), offered
//! when more than one file does, and applied as one command
//! ([`apply_fix_all`]): one undo reverts every file. A copied value is
//! copied in each file from its own referenced object.
//!
//! Nothing here writes to disk.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::fmt;

use sigiledit_dicom::{DicomFile, Value};
use sigiledit_standard::{self as standard, Compare, ConditionStatus, Expr, ValueKind};

use super::{Finding, Place, Results};
use crate::adding::AddTarget;
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::missing::{AddMissingError, MissingChoice};
use crate::references::{ReferenceIndex, Resolved, TargetKind};
use crate::tags::card::{iod_of, terms_at};
use crate::tags::path::NodePath;
use crate::text::charset_of;
use crate::tree::PatientKey;
use crate::tree::labels::count_text;
use crate::workspace::{FileId, Workspace};

/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;
/// (0008,1150) Referenced SOP Class UID.
const REFERENCED_SOP_CLASS_UID: u32 = 0x0008_1150;
/// (0008,1155) Referenced SOP Instance UID.
const REFERENCED_SOP_INSTANCE_UID: u32 = 0x0008_1155;

/// The attributes whose value can be derived from the open files: the
/// attribute, the reference beside it in the same item, and the attribute
/// of the referenced object whose value it copies.
pub const DERIVED: &[(u32, u32, u32)] = &[(
    REFERENCED_SOP_CLASS_UID,
    REFERENCED_SOP_INSTANCE_UID,
    SOP_CLASS_UID,
)];

/// The fix of one warning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Adds the missing attribute empty (zero length), in tag order at its
    /// place.
    AddEmpty,
    /// Sets the value to this term.
    SetTerm(String),
    /// Writes this value, copied from the referenced object `from`: adds the
    /// attribute when it is missing, or sets it when it is empty.
    CopyFromReferenced {
        /// The value.
        value: String,
        /// The open file it is copied from.
        from: FileId,
    },
}

impl Fix {
    /// The button's label: *Add empty*, *Set to CW* or *Copy from
    /// referenced object*.
    pub fn label(&self) -> String {
        match self {
            Fix::AddEmpty => "Add empty".to_owned(),
            Fix::SetTerm(term) => format!("Set to {term}"),
            Fix::CopyFromReferenced { .. } => "Copy from referenced object".to_owned(),
        }
    }

    /// Whether `other` is the same fix for "Fix all of this kind": the same
    /// variant, and for a term the same term. A copied value may differ, as
    /// each file copies it from its own referenced object.
    pub fn same_kind(&self, other: &Fix) -> bool {
        match (self, other) {
            (Fix::AddEmpty, Fix::AddEmpty) => true,
            (Fix::SetTerm(a), Fix::SetTerm(b)) => a == b,
            (Fix::CopyFromReferenced { .. }, Fix::CopyFromReferenced { .. }) => true,
            _ => false,
        }
    }

    /// The value the fix writes: empty for [`Fix::AddEmpty`].
    fn value(&self) -> &str {
        match self {
            Fix::AddEmpty => "",
            Fix::SetTerm(term) => term,
            Fix::CopyFromReferenced { value, .. } => value,
        }
    }
}

/// Why a fix was not applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixError {
    /// The warning has no fix, or no longer this one: the file changed.
    NotOffered,
    /// The results are not of the workspace as it is now.
    Stale,
    /// The value cannot be stored, for this reason.
    Blocked(String),
    /// The attribute could not be added.
    AddMissing(AddMissingError),
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for FixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FixError::NotOffered => {
                f.write_str("This warning has no fix any more. Nothing was changed.")
            }
            FixError::Stale => {
                f.write_str("The files changed since they were checked. Nothing was changed.")
            }
            FixError::Blocked(reason) => write!(f, "{reason} Nothing was changed."),
            FixError::AddMissing(error) => error.fmt(f),
            FixError::Apply(error) => write!(f, "Can't be fixed: {error}. Nothing was changed."),
        }
    }
}

impl std::error::Error for FixError {}

/// What "Fix all of this kind" would do, worked out before anything
/// changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixAllPlan {
    /// The fix, as the warning it was asked on gives it.
    pub fix: Fix,
    /// Each warning fixed, with its file and its own fix, in load order.
    pub targets: Vec<(FileId, Finding, Fix)>,
    /// How many files change.
    pub files: usize,
    /// How many patients those files are of.
    pub patients: usize,
}

impl FixAllPlan {
    /// How many elements change: one per warning.
    pub fn elements(&self) -> usize {
        self.targets.len()
    }

    /// Whether "Fix all of this kind" is offered: more than one file raises
    /// the warning.
    pub fn offered(&self) -> bool {
        self.files > 1
    }

    /// What the confirmation says before anything changes: *Add empty
    /// changes 4 elements in 4 files of 2 patients.*
    pub fn preview_text(&self) -> String {
        format!(
            "{} changes {} in {} of {}. The changes go to pending changes; nothing is written until you save.",
            self.fix.label(),
            count_text(self.elements(), "element", "elements"),
            count_text(self.files, "file", "files"),
            count_text(self.patients, "patient", "patients"),
        )
    }
}

/// The open files as a fix reads them, with the reference index built once
/// when a derived value first needs it.
struct Reader<'w> {
    workspace: &'w Workspace,
    index: OnceCell<ReferenceIndex>,
}

impl<'w> Reader<'w> {
    fn new(workspace: &'w Workspace) -> Self {
        Reader {
            workspace,
            index: OnceCell::new(),
        }
    }

    fn index(&self) -> &ReferenceIndex {
        self.index
            .get_or_init(|| ReferenceIndex::build(self.workspace))
    }
}

/// The fix of `finding`, a warning of `file`, or `None` when the value it
/// would write cannot be known from the open files: see the module
/// documentation. Reads the workspace and changes nothing.
pub fn fix_for(workspace: &Workspace, file: FileId, finding: &Finding) -> Option<Fix> {
    Reader::new(workspace).fix(file, finding)
}

/// What a rule asks of its attribute, in the forms a fix can meet.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wants {
    /// Present, with or without a value.
    Present,
    /// Present, with a value.
    Value,
    /// One of these values, the first of the enumerated list where several
    /// rows give one.
    Terms(Vec<String>),
}

impl Reader<'_> {
    fn fix(&self, file: FileId, finding: &Finding) -> Option<Fix> {
        let tag = place_tag(&finding.place);
        let wants = match finding.rule.as_str().strip_prefix("dicom:") {
            Some(rest) => {
                let (check, rest) = rest.split_once(':')?;
                let (table, _) = rest.split_once('|')?;
                match check {
                    "type2" => Wants::Present,
                    "type1" => Wants::Value,
                    "enumerated" => Wants::Terms(self.enumerated(file, finding, table)?),
                    // 1C and 2C, VR, VM, references and the character set.
                    _ => return None,
                }
            }
            None => {
                let rule = standard::profile_rule(finding.rule.as_str())?;
                if rule.status != ConditionStatus::Coded {
                    return None;
                }
                let attribute = rule
                    .path
                    .last()
                    .and_then(|text| standard::TagPattern::parse(text))
                    .filter(standard::TagPattern::is_exact)?
                    .value;
                if attribute != tag {
                    return None;
                }
                profile_wants(rule.expr.as_ref()?, attribute)?
            }
        };
        match (&finding.place, wants) {
            (Place::Missing { target, tag }, Wants::Present) => {
                self.addable(target, *tag).then_some(Fix::AddEmpty)
            }
            (Place::Missing { target, tag }, Wants::Value) => {
                let (value, from) = self.derived(file, target.item.as_ref(), *tag)?;
                (self.addable(target, *tag) && self.add_stores(target, *tag, &value))
                    .then_some(Fix::CopyFromReferenced { value, from })
            }
            (Place::Element(path), Wants::Value) => {
                let target = self.workspace.edit_target(file, path).ok()?;
                if !target.text.trim_matches([' ', '\0']).is_empty() {
                    return None;
                }
                let (value, from) = self.derived(file, path.parent().as_ref(), tag)?;
                target
                    .stage(&value, false)
                    .is_ok()
                    .then_some(Fix::CopyFromReferenced { value, from })
            }
            (Place::Element(path), Wants::Terms(terms)) => {
                let target = self.workspace.edit_target(file, path).ok()?;
                if target.warning().is_some() || target.text.contains('\\') {
                    return None;
                }
                let term = term_fix(&target.text, &terms)?;
                let same_meaning = term
                    .trim()
                    .eq_ignore_ascii_case(target.text.trim_matches([' ', '\0']));
                if !same_meaning && rewrites_what_it_describes(tag) {
                    return None;
                }
                (target.text != term && target.stage(&term, false).is_ok())
                    .then_some(Fix::SetTerm(term))
            }
            _ => None,
        }
    }

    /// The enumerated values that apply to a single value of the element
    /// `finding` is on, as the `enumerated` rule of module table `table`
    /// checks them.
    fn enumerated(&self, file: FileId, finding: &Finding, table: &str) -> Option<Vec<String>> {
        let Place::Element(path) = &finding.place else {
            return None;
        };
        let open = self.workspace.get(file)?;
        let (iod, _) = iod_of(&open.file)?;
        let terms: Vec<String> = standard::locate(&iod, &path.tag_path())
            .iter()
            .filter(|(iod, _)| iod.module_table == table)
            .map(|(_, location)| terms_at(location))
            .find(|terms| terms.iter().any(|t| t.kind == ValueKind::Enumerated))?
            .into_iter()
            .filter(|t| t.kind == ValueKind::Enumerated && t.position <= 1)
            .map(|t| t.value)
            .collect();
        (!terms.is_empty()).then_some(terms)
    }

    /// Whether *Add missing attributes* lists `tag` at `target`, so it can
    /// be added there.
    fn addable(&self, target: &AddTarget, tag: u32) -> bool {
        self.workspace
            .missing_attributes(target)
            .is_ok_and(|list| list.get(tag).is_some())
    }

    /// Whether `value` can be stored in `tag` added at `target`.
    fn add_stores(&self, target: &AddTarget, tag: u32, value: &str) -> bool {
        let Ok(list) = self.workspace.missing_attributes(target) else {
            return false;
        };
        let Some(attribute) = list.get(tag) else {
            return false;
        };
        attribute.takes_value
            && matches!(
                crate::validate::check(&attribute.vr, &attribute.vm, &target.charset, value),
                crate::validate::Validity::Valid(_)
            )
    }

    /// The value of `tag` in the item `item` of `file`, derived as
    /// [`DERIVED`] says, with the open file it comes from: `None` unless
    /// exactly one reference beside it resolves, to files that agree on
    /// one value.
    fn derived(&self, file: FileId, item: Option<&NodePath>, tag: u32) -> Option<(String, FileId)> {
        let &(_, beside, copied) = DERIVED.iter().find(|(derived, ..)| *derived == tag)?;
        let item = item?;
        let references: Vec<_> = self
            .index()
            .references_of(self.workspace, file)
            .into_iter()
            .filter(|r| {
                r.kind == TargetKind::SopInstance
                    && r.path.levels.last().is_some_and(|l| l.tag == beside)
                    && r.path.parent().as_ref() == Some(item)
            })
            .collect();
        let [reference] = references.as_slice() else {
            return None;
        };
        let Resolved::Found(files) = &reference.resolved else {
            return None;
        };
        let values: BTreeSet<String> = files
            .iter()
            .filter_map(|&id| self.workspace.get(id))
            .filter_map(|open| plain_value(&open.file, copied))
            .collect();
        match (values.len(), values.into_iter().next(), files.first()) {
            (1, Some(value), Some(&from)) if !value.is_empty() => Some((value, from)),
            _ => None,
        }
    }
}

/// The tag a finding is on: the element's, or the missing attribute's.
fn place_tag(place: &Place) -> u32 {
    match place {
        Place::Element(path) => path.levels.last().map_or(0, |level| level.tag),
        Place::Missing { tag, .. } => *tag,
    }
}

/// The top-level text value `tag` of `file`, without padding.
fn plain_value(file: &DicomFile, tag: u32) -> Option<String> {
    match &file.body.get(tag)?.value {
        Value::Bytes(bytes) => Some(
            String::from_utf8_lossy(bytes)
                .trim_matches([' ', '\0'])
                .to_owned(),
        ),
        _ => None,
    }
}

/// Whether setting `tag` to a value a rule names could leave the object
/// inconsistent with what it describes: a UID, which names another object or
/// a class, or an attribute of the pixel data's description (group 0028).
fn rewrites_what_it_describes(tag: u32) -> bool {
    tag >> 16 == 0x0028
        || standard::element(tag).is_some_and(|entry| entry.vr.iter().any(|vr| vr == "UI"))
}

/// The term `value` is fixed to, of the allowed `terms`: the one term that
/// matches it ignoring case and padding, or the only term allowed. `None`
/// when no term or several match, and there is more than one term.
pub fn term_fix(value: &str, terms: &[String]) -> Option<String> {
    let mut distinct: Vec<&String> = Vec::new();
    for term in terms {
        if !distinct.contains(&term) {
            distinct.push(term);
        }
    }
    if let [only] = distinct.as_slice() {
        return Some((*only).clone());
    }
    let value = value.trim_matches([' ', '\0']);
    let matching: Vec<&&String> = distinct
        .iter()
        .filter(|term| term.trim().eq_ignore_ascii_case(value))
        .collect();
    match matching.as_slice() {
        [one] => Some((**one).clone()),
        _ => None,
    }
}

/// Whether the path of an expression names the rule's own attribute in its
/// own item.
fn own(path: &[String], attribute: u32) -> bool {
    matches!(
        standard::schema::parse_path(path),
        Some((standard::schema::Anchor::Up(0), tag)) if tag == attribute
    )
}

/// What a profile rule's expression asks of `attribute`, in a form a fix
/// can meet; `None` for anything else, which needs a choice.
fn profile_wants(expr: &Expr, attribute: u32) -> Option<Wants> {
    match expr {
        Expr::Present { path } if own(path, attribute) => Some(Wants::Present),
        Expr::ValueCount {
            path,
            compare: Compare::AtLeast,
            count: 1,
        } if own(path, attribute) => Some(Wants::Value),
        Expr::Equals {
            path,
            value,
            position: 0 | 1,
        } if own(path, attribute) => Some(Wants::Terms(vec![value.clone()])),
        Expr::Or { exprs } => {
            let mut terms = Vec::new();
            for expr in exprs {
                match expr {
                    // *when it has a value*: an absent or empty attribute
                    // meets the rule.
                    Expr::ValueCount {
                        path,
                        compare: Compare::Exactly,
                        count: 0,
                    } if own(path, attribute) => {}
                    _ => match profile_wants(expr, attribute)? {
                        Wants::Terms(more) => terms.extend(more),
                        _ => return None,
                    },
                }
            }
            (!terms.is_empty()).then_some(Wants::Terms(terms))
        }
        _ => None,
    }
}

/// Adds `fix` of `finding`, a warning of `file`, to pending changes as one
/// command asked for by `source`, and returns it: an attribute added as
/// *Add missing attributes* adds it ([`CommandKind::AddMissing`]), or a
/// value set as an in-place edit sets it ([`CommandKind::SetValue`]). One
/// element of one file changes, and one undo removes it. Refused, changing
/// nothing, when the warning no longer has this fix. Nothing is written to
/// disk.
pub fn apply_fix<'w>(
    workspace: &'w mut Workspace,
    file: FileId,
    finding: &Finding,
    fix: &Fix,
    source: Source,
) -> Result<&'w Command, FixError> {
    if fix_for(workspace, file, finding).as_ref() != Some(fix) {
        return Err(FixError::NotOffered);
    }
    match fix_edits(workspace, file, finding, fix)? {
        Edits::Add(places) => workspace
            .add_missing_many(&places, source)
            .map_err(FixError::AddMissing),
        Edits::Set(edits) => workspace
            .apply(CommandKind::SetValue, edits, source)
            .map_err(FixError::Apply),
    }
}

/// What a fix does: attributes added at their places, or values set.
enum Edits {
    Add(Vec<(AddTarget, Vec<MissingChoice>)>),
    Set(Vec<Edit>),
}

/// The edit `fix` makes for `finding`, a warning of `file`.
fn fix_edits(
    workspace: &Workspace,
    file: FileId,
    finding: &Finding,
    fix: &Fix,
) -> Result<Edits, FixError> {
    match &finding.place {
        Place::Missing { target, tag } => Ok(Edits::Add(vec![(
            target.clone(),
            vec![MissingChoice {
                tag: *tag,
                value: fix.value().to_owned(),
            }],
        )])),
        Place::Element(path) => {
            let target = workspace
                .edit_target(file, path)
                .map_err(|_| FixError::NotOffered)?;
            let edit = target
                .stage(fix.value(), false)
                .map_err(|error| FixError::Blocked(error.reason()))?;
            Ok(Edits::Set(vec![edit]))
        }
    }
}

/// The warnings of the same kind as `finding` of `file`: the same rule on
/// the same attribute, missing or present as it is, with the same fix, in
/// every open file of `results`. Each is listed with its own fix. `None`
/// when `finding` has no fix. Reads the workspace and changes nothing.
pub fn fix_all_plan(
    workspace: &Workspace,
    results: &Results,
    file: FileId,
    finding: &Finding,
) -> Option<FixAllPlan> {
    let reader = Reader::new(workspace);
    let fix = reader.fix(file, finding)?;
    let tag = place_tag(&finding.place);
    let missing = matches!(finding.place, Place::Missing { .. });
    let mut targets = Vec::new();
    for (id, other) in results.findings() {
        if other.rule != finding.rule
            || place_tag(&other.place) != tag
            || matches!(other.place, Place::Missing { .. }) != missing
        {
            continue;
        }
        match reader.fix(id, other) {
            Some(own) if own.same_kind(&fix) => targets.push((id, other.clone(), own)),
            _ => {}
        }
    }
    let files: BTreeSet<FileId> = targets.iter().map(|(id, ..)| *id).collect();
    let patients: BTreeSet<PatientKey> = files
        .iter()
        .filter_map(|&id| workspace.get(id))
        .map(|open| PatientKey::of(&open.file, &charset_of(&open.file)))
        .collect();
    Some(FixAllPlan {
        fix,
        files: files.len(),
        patients: patients.len(),
        targets,
    })
}

/// "Fix all of this kind": the fix of `finding`, a warning of `file`, in
/// every open file that raises the same warning, as [`fix_all_plan`] works
/// it out from `results`, as one command asked for by `source`: one pending
/// entry, and one undo reverts every file. Added attributes are one
/// [`CommandKind::AddMissing`] command; values set are one
/// [`CommandKind::BulkEdit`] command, as a bulk edit sets them. Refused,
/// changing nothing, when `results` are not of the workspace as it is now,
/// or the warning has no fix. Nothing is written to disk.
pub fn apply_fix_all<'w>(
    workspace: &'w mut Workspace,
    results: &Results,
    file: FileId,
    finding: &Finding,
    source: Source,
) -> Result<&'w Command, FixError> {
    if results.revision() != workspace.revision() {
        return Err(FixError::Stale);
    }
    let plan = fix_all_plan(workspace, results, file, finding).ok_or(FixError::NotOffered)?;
    let mut places = Vec::new();
    let mut sets = Vec::new();
    for (id, finding, fix) in &plan.targets {
        match fix_edits(workspace, *id, finding, fix)? {
            Edits::Add(more) => places.extend(more),
            Edits::Set(more) => sets.extend(more),
        }
    }
    if !places.is_empty() {
        workspace
            .add_missing_many(&places, source)
            .map_err(FixError::AddMissing)
    } else {
        let kind = if sets.len() == 1 {
            CommandKind::SetValue
        } else {
            CommandKind::BulkEdit
        };
        workspace.apply(kind, sets, source).map_err(FixError::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compliance::{CheckOptions, Profile, RuleId, check};
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::Part;
    use crate::workspace::Location;
    use sigiledit_dicom::{Element, ElementPath, Length, LoadMode, parse_bytes};

    const PLAN: FileId = FileId(0);
    const STRUCTURES: FileId = FileId(1);
    const MODALITY: u32 = 0x0008_0060;
    const REFERRING_PHYSICIAN: u32 = 0x0008_0090;
    const STUDY_DATE: u32 = 0x0008_0020;
    const PATIENT_ID: u32 = 0x0010_0020;
    const PATIENTS_SEX: u32 = 0x0010_0040;
    const RT_PLAN_LABEL: u32 = 0x300A_0002;
    const RT_PLAN_GEOMETRY: u32 = 0x300A_000C;
    const BEAMS: u32 = 0x300A_00B0;
    const FINAL_WEIGHT: u32 = 0x300A_010E;
    const REFERENCED_STRUCTURE_SET: u32 = 0x300C_0060;

    /// The corpus's file `name`, parsed header-first as the app opens it.
    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus
            .files
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("{name}"));
        parse_bytes(&file.bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    /// A workspace of `files`, in order, from FileId(0).
    fn workspace(files: Vec<DicomFile>) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: files
                .into_iter()
                .enumerate()
                .map(|(index, file)| Loaded {
                    location: Location::Disk(format!("/data/{index}.dcm").into()),
                    file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    /// The good plan, changed by `change`.
    fn plan(change: impl FnOnce(&mut DicomFile)) -> DicomFile {
        let mut plan = corpus_file("good/rtplan.dcm");
        change(&mut plan);
        plan
    }

    /// The plan, changed by `change`, with the structure set it refers to.
    fn plan_with(change: impl FnOnce(&mut DicomFile)) -> Workspace {
        workspace(vec![plan(change), corpus_file("good/rtstruct.dcm")])
    }

    fn set(set: &mut sigiledit_dicom::DataSet, tag: u32, text: &[u8]) {
        let element = set.elements.iter_mut().find(|e| e.tag == tag).unwrap();
        element.value = Value::Bytes(text.to_vec());
        element.length = Length::Defined(text.len() as u32);
    }

    fn items(element: &mut Element) -> &mut Vec<sigiledit_dicom::Item> {
        match &mut element.value {
            Value::Sequence(sequence) => &mut sequence.items,
            _ => panic!("a sequence"),
        }
    }

    /// The first item of the top-level sequence `tag`.
    fn first_item(file: &mut DicomFile, tag: u32) -> &mut sigiledit_dicom::DataSet {
        let element = file
            .body
            .elements
            .iter_mut()
            .find(|e| e.tag == tag)
            .unwrap();
        &mut items(element)[0].data_set
    }

    /// The findings of `file` on `tag`, of the check named `check` (`type1`,
    /// `enumerated`, …, or a profile rule's id).
    fn findings_on(results: &Results, file: FileId, tag: u32, check: &str) -> Vec<Finding> {
        results
            .findings()
            .filter(|(id, f)| {
                *id == file
                    && place_tag(&f.place) == tag
                    && (f.rule.as_str() == check
                        || f.rule.as_str().split(':').nth(1) == Some(check))
            })
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// The one finding of `file` on `tag` of `check`.
    fn one(
        workspace: &Workspace,
        options: &CheckOptions,
        file: FileId,
        tag: u32,
        check_name: &str,
    ) -> Finding {
        let results = check(workspace, options);
        let found = findings_on(&results, file, tag, check_name);
        assert_eq!(found.len(), 1, "{found:#?}");
        found[0].clone()
    }

    fn dicom(workspace: &Workspace, file: FileId, tag: u32, check_name: &str) -> Finding {
        one(workspace, &CheckOptions::default(), file, tag, check_name)
    }

    // @req-13.2 @unit: a missing Type 2 attribute offers *Add empty*;
    // applied, it is added in tag order with zero length as one pending
    // command, and one undo removes it.
    #[test]
    fn a_missing_type_2_attribute_is_added_empty() {
        let mut workspace = plan_with(|f| f.body.elements.retain(|e| e.tag != REFERRING_PHYSICIAN));
        let before = workspace.get(PLAN).unwrap().file.clone();
        let finding = dicom(&workspace, PLAN, REFERRING_PHYSICIAN, "type2");
        let fix = fix_for(&workspace, PLAN, &finding).expect("a fix");
        assert_eq!(fix, Fix::AddEmpty);
        assert_eq!(fix.label(), "Add empty");

        let command = apply_fix(&mut workspace, PLAN, &finding, &fix, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddMissing);
        assert_eq!(command.changes.len(), 1);
        assert_eq!(command.files(), BTreeSet::from([PLAN]));
        assert_eq!(workspace.pending().len(), 1);
        let file = &workspace.get(PLAN).unwrap().file;
        let added = file.body.get(REFERRING_PHYSICIAN).unwrap();
        assert_eq!(added.length, Length::Defined(0));
        let tags: Vec<u32> = file.body.elements.iter().map(|e| e.tag).collect();
        assert!(tags.is_sorted(), "in tag order");
        // The warning is gone while the fix is pending.
        assert!(
            findings_on(
                &check(&workspace, &CheckOptions::default()),
                PLAN,
                REFERRING_PHYSICIAN,
                "type2"
            )
            .is_empty()
        );
        // Applied again, it is no longer offered.
        assert_eq!(
            apply_fix(&mut workspace, PLAN, &finding, &fix, Source::User),
            Err(FixError::NotOffered)
        );
        workspace.undo().unwrap();
        assert_eq!(workspace.get(PLAN).unwrap().file, before);
        assert_eq!(fix_for(&workspace, PLAN, &finding), Some(Fix::AddEmpty));
    }

    // @req-13.2 @unit: a missing Type 1 attribute whose value cannot be
    // known, and a reference no open file resolves, have no fix.
    #[test]
    fn a_value_that_cannot_be_known_has_no_fix() {
        let workspace = plan_with(|f| f.body.elements.retain(|e| e.tag != MODALITY));
        let finding = dicom(&workspace, PLAN, MODALITY, "type1");
        assert_eq!(fix_for(&workspace, PLAN, &finding), None);

        // The plan alone: its reference to the structure set is broken.
        let alone = workspace_of_plan();
        let results = check(&alone, &CheckOptions::default());
        let broken: Vec<&Finding> = results.findings().map(|(_, f)| f).collect();
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].label, "Broken reference");
        assert_eq!(fix_for(&alone, PLAN, broken[0]), None);
    }

    fn workspace_of_plan() -> Workspace {
        workspace(vec![corpus_file("good/rtplan.dcm")])
    }

    // @req-13.2 @unit: a missing Referenced SOP Class UID beside a
    // reference to an open file is copied from that file; with the file
    // not open, there is no fix.
    #[test]
    fn a_missing_reference_is_copied_from_the_open_referenced_object() {
        let remove = |f: &mut DicomFile| {
            first_item(f, REFERENCED_STRUCTURE_SET)
                .elements
                .retain(|e| e.tag != REFERENCED_SOP_CLASS_UID)
        };
        let mut workspace = plan_with(remove);
        let class = plain_value(&workspace.get(STRUCTURES).unwrap().file, SOP_CLASS_UID).unwrap();
        let finding = dicom(&workspace, PLAN, REFERENCED_SOP_CLASS_UID, "type1");
        assert!(matches!(finding.place, Place::Missing { .. }));
        let fix = fix_for(&workspace, PLAN, &finding).expect("a fix");
        assert_eq!(
            fix,
            Fix::CopyFromReferenced {
                value: class.clone(),
                from: STRUCTURES
            }
        );
        assert_eq!(fix.label(), "Copy from referenced object");
        let command = apply_fix(&mut workspace, PLAN, &finding, &fix, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddMissing);
        let file = &workspace.get(PLAN).unwrap().file;
        let item = first_item(&mut file.clone(), REFERENCED_STRUCTURE_SET).clone();
        let added = item.get(REFERENCED_SOP_CLASS_UID).unwrap();
        let Value::Bytes(bytes) = &added.value else {
            panic!("a value");
        };
        assert_eq!(String::from_utf8_lossy(bytes).trim_end_matches('\0'), class);

        // The structure set not open: the reference is broken, and the
        // missing class has no fix either.
        let alone = self::workspace(vec![plan(remove)]);
        let finding = dicom(&alone, PLAN, REFERENCED_SOP_CLASS_UID, "type1");
        assert_eq!(fix_for(&alone, PLAN, &finding), None);
    }

    // @req-13.2 @unit: an empty Referenced SOP Class UID is set to the
    // referenced object's, as an in-place edit sets it.
    #[test]
    fn an_empty_reference_is_set_from_the_open_referenced_object() {
        let mut workspace = plan_with(|f| {
            set(
                first_item(f, REFERENCED_STRUCTURE_SET),
                REFERENCED_SOP_CLASS_UID,
                b"",
            )
        });
        let finding = dicom(&workspace, PLAN, REFERENCED_SOP_CLASS_UID, "type1");
        assert_eq!(finding.label, "Empty");
        let fix = fix_for(&workspace, PLAN, &finding).expect("a fix");
        let command = apply_fix(&mut workspace, PLAN, &finding, &fix, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SetValue);
        assert_eq!(command.changes.len(), 1);
        assert!(
            findings_on(
                &check(&workspace, &CheckOptions::default()),
                PLAN,
                REFERENCED_SOP_CLASS_UID,
                "type1"
            )
            .is_empty()
        );
    }

    // @req-13.2 @unit: a wrong enumerated value is fixed to the one term it
    // matches ignoring case and padding; with no match, no fix.
    #[test]
    fn a_wrong_enumerated_value_is_set_to_the_one_matching_term() {
        let mut workspace = plan_with(|f| set(&mut f.body, PATIENTS_SEX, b"f "));
        let finding = dicom(&workspace, PLAN, PATIENTS_SEX, "enumerated");
        let fix = fix_for(&workspace, PLAN, &finding).expect("a fix");
        assert_eq!(fix, Fix::SetTerm("F".into()));
        assert_eq!(fix.label(), "Set to F");
        let command = apply_fix(&mut workspace, PLAN, &finding, &fix, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::SetValue);
        assert_eq!(command.changes.len(), 1);
        let sex = workspace
            .get(PLAN)
            .unwrap()
            .file
            .body
            .get(PATIENTS_SEX)
            .unwrap();
        assert_eq!(sex.value, Value::Bytes(b"F ".to_vec()));
        workspace.undo().unwrap();

        let none = plan_with(|f| set(&mut f.body, PATIENTS_SEX, b"X "));
        let finding = dicom(&none, PLAN, PATIENTS_SEX, "enumerated");
        assert_eq!(fix_for(&none, PLAN, &finding), None);
    }

    // @req-13.2 @unit: in the pixel data's description, the only allowed
    // term is not written over another value, but a case fix is.
    #[test]
    fn a_pixel_description_term_is_fixed_only_for_case() {
        let ct = |samples: &[u8], photometric: &[u8]| {
            let mut file = corpus_file("good/ct-1.dcm");
            set(&mut file.body, 0x0028_0004, photometric);
            if let Some(element) = file.body.elements.iter_mut().find(|e| e.tag == 0x0028_0002) {
                element.value = Value::Bytes(samples.to_vec());
            }
            workspace(vec![file])
        };
        let workspace = ct(&[1, 0], b"monochrome2 ");
        let results = check(&workspace, &CheckOptions::default());
        let found = findings_on(&results, FileId(0), 0x0028_0004, "enumerated");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(
            fix_for(&workspace, FileId(0), &found[0]),
            Some(Fix::SetTerm("MONOCHROME2".into()))
        );
        // Samples per Pixel 3 in a CT, which allows only 1: not set to 1.
        let workspace = ct(&[3, 0], b"MONOCHROME2 ");
        let results = check(&workspace, &CheckOptions::default());
        let found = findings_on(&results, FileId(0), 0x0028_0002, "enumerated");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(fix_for(&workspace, FileId(0), &found[0]), None);
    }

    // @req-13.2 @unit: the term is the one matching ignoring case and
    // padding, or the only one allowed; two matches or none give no fix.
    #[test]
    fn the_term_is_the_one_match_or_the_only_term() {
        let terms = |list: &[&str]| list.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        let rotation = terms(&["CW", "CC", "NONE"]);
        assert_eq!(term_fix("cw", &rotation).as_deref(), Some("CW"));
        assert_eq!(term_fix(" cw ", &rotation).as_deref(), Some("CW"));
        assert_eq!(term_fix("Cc\0", &rotation).as_deref(), Some("CC"));
        assert_eq!(term_fix("CLOCKWISE", &rotation), None);
        assert_eq!(term_fix("anything", &terms(&["GY"])).as_deref(), Some("GY"));
        assert_eq!(term_fix("x", &terms(&["GY", "GY"])).as_deref(), Some("GY"));
        assert_eq!(term_fix("a", &terms(&["A", "a"])), None);
        assert_eq!(term_fix("", &terms(&["A", "B"])), None);
    }

    // @req-13.2 @unit: 1C, VR and VM faults, a value that takes several
    // values, and the character set have no fix.
    #[test]
    fn other_checks_have_no_fix() {
        let workspace = plan_with(|f| {
            let beams = f.body.elements.iter_mut().find(|e| e.tag == BEAMS).unwrap();
            items(beams)[0]
                .data_set
                .elements
                .retain(|e| e.tag != FINAL_WEIGHT);
            set(&mut f.body, STUDY_DATE, b"2026-01-01");
            set(&mut f.body, 0x0008_0030, b"120000\\130000 ");
            set(&mut f.body, 0x0008_0005, b"ISO_IR 999");
        });
        let results = check(&workspace, &CheckOptions::default());
        let found: Vec<&Finding> = results
            .findings()
            .filter(|(id, _)| *id == PLAN)
            .map(|(_, f)| f)
            .collect();
        let checks: BTreeSet<&str> = found
            .iter()
            .map(|f| f.rule.as_str().split(':').nth(1).unwrap())
            .collect();
        assert_eq!(
            checks,
            BTreeSet::from(["charset", "type1c", "vm", "vr"]),
            "{found:#?}"
        );
        for finding in found {
            assert_eq!(fix_for(&workspace, PLAN, finding), None, "{}", finding.rule);
        }
    }

    /// A finding of the rule `id` at `place`, as a check would give it.
    fn finding_of(id: &str, place: Place) -> Finding {
        Finding {
            rule: RuleId(id.to_owned()),
            label: crate::compliance::PROFILE_LABEL.to_owned(),
            message: String::new(),
            citation: String::new(),
            url: String::new(),
            place,
        }
    }

    fn top_path(workspace: &Workspace, tag: u32) -> NodePath {
        let body = &workspace.get(PLAN).unwrap().file.body;
        let index = body.elements.iter().position(|e| e.tag == tag).unwrap();
        NodePath::top(Part::Body, index, tag)
    }

    // @req-13.1 @req-13.2 @unit: a profile rule *is X* offers the fix to X,
    // as a DICOM enumerated value does; *is present with a value* has no
    // fix where the value cannot be known.
    #[test]
    fn a_profile_rule_reduces_to_the_same_fixes() {
        let tppc = CheckOptions::with_profiles([Profile::Tppc]);
        let mut workspace = plan_with(|f| {
            if f.body.get(RT_PLAN_GEOMETRY).is_none() {
                let at = f
                    .body
                    .elements
                    .iter()
                    .position(|e| e.tag > RT_PLAN_GEOMETRY)
                    .unwrap();
                f.body.elements.insert(
                    at,
                    crate::tags::path::tests::text(RT_PLAN_GEOMETRY, b"CS", b"PATIENT "),
                );
            }
            set(&mut f.body, RT_PLAN_GEOMETRY, b"TREATMENT_DEVICE");
        });
        // TPPC:042, *RT Plan Geometry is PATIENT*: one term.
        let finding = one(&workspace, &tppc, PLAN, RT_PLAN_GEOMETRY, "TPPC:042");
        let fix = fix_for(&workspace, PLAN, &finding).expect("a fix");
        assert_eq!(fix, Fix::SetTerm("PATIENT".into()));
        apply_fix(&mut workspace, PLAN, &finding, &fix, Source::User).unwrap();
        assert!(
            findings_on(
                &check(&workspace, &tppc),
                PLAN,
                RT_PLAN_GEOMETRY,
                "TPPC:042"
            )
            .is_empty()
        );

        // TPPC:038, *RT Plan Label is present with a value*: no value known.
        let workspace = plan_with(|f| f.body.elements.retain(|e| e.tag != RT_PLAN_LABEL));
        let finding = one(&workspace, &tppc, PLAN, RT_PLAN_LABEL, "TPPC:038");
        assert_eq!(fix_for(&workspace, PLAN, &finding), None);
    }

    // @req-13.2 @unit: profile rules that are not checkable, that negate,
    // or that would rewrite a UID or the pixel data's description, have no
    // fix.
    #[test]
    fn other_profile_rules_have_no_fix() {
        let workspace = plan_with(|_| {});
        let geometry = |workspace: &Workspace| Place::Element(top_path(workspace, RT_PLAN_LABEL));
        // Not checkable.
        let rule = standard::profile_rule("TPPC:001").unwrap();
        assert_eq!(rule.status, ConditionStatus::NotCheckable);
        assert_eq!(
            fix_for(
                &workspace,
                PLAN,
                &finding_of("TPPC:001", geometry(&workspace))
            ),
            None
        );
        // A rule on another attribute than the one found.
        assert_eq!(
            fix_for(
                &workspace,
                PLAN,
                &finding_of("TPPC:042", geometry(&workspace))
            ),
            None
        );
        // An unknown rule.
        assert_eq!(
            fix_for(
                &workspace,
                PLAN,
                &finding_of("TPPC:999", geometry(&workspace))
            ),
            None
        );
        // BRTO-II:162, *Referenced SOP Class UID is CT Image Storage*: a UID
        // the rule names is not written over another.
        let ws = plan_with(|f| {
            set(
                first_item(f, REFERENCED_STRUCTURE_SET),
                REFERENCED_SOP_CLASS_UID,
                b"1.2.840.10008.5.1.4.1.1.4",
            )
        });
        let place = {
            let file = &ws.get(PLAN).unwrap().file;
            let at = file
                .body
                .elements
                .iter()
                .position(|e| e.tag == REFERENCED_STRUCTURE_SET)
                .unwrap();
            let item = &file.body.elements[at];
            let Value::Sequence(sequence) = &item.value else {
                panic!("a sequence");
            };
            let index = sequence.items[0]
                .data_set
                .elements
                .iter()
                .position(|e| e.tag == REFERENCED_SOP_CLASS_UID)
                .unwrap();
            NodePath::top(Part::Body, at, REFERENCED_STRUCTURE_SET)
                .item_at(0)
                .unwrap()
                .element_at(index, REFERENCED_SOP_CLASS_UID)
                .unwrap()
        };
        let uid = finding_of("BRTO-II:162", Place::Element(place));
        assert!(
            profile_wants(
                standard::profile_rule("BRTO-II:162")
                    .unwrap()
                    .expr
                    .as_ref()
                    .unwrap(),
                REFERENCED_SOP_CLASS_UID
            )
            .is_some(),
            "it reduces to one term"
        );
        assert_eq!(fix_for(&ws, PLAN, &uid), None);
        assert!(rewrites_what_it_describes(REFERENCED_SOP_CLASS_UID));
        assert!(rewrites_what_it_describes(0x0028_0103));
        assert!(!rewrites_what_it_describes(RT_PLAN_GEOMETRY));
    }

    // @req-13.2 @unit: how a profile rule's expression reduces.
    #[test]
    fn profile_expressions_reduce_to_what_a_fix_can_meet() {
        let own = || vec!["(300A,000C)".to_owned()];
        let up = || vec!["..".to_owned(), "(300A,000C)".to_owned()];
        let equals = |value: &str| Expr::Equals {
            path: own(),
            value: value.into(),
            position: 0,
        };
        let empty = Expr::ValueCount {
            path: own(),
            compare: Compare::Exactly,
            count: 0,
        };
        assert_eq!(
            profile_wants(&Expr::Present { path: own() }, RT_PLAN_GEOMETRY),
            Some(Wants::Present)
        );
        assert_eq!(
            profile_wants(
                &Expr::ValueCount {
                    path: own(),
                    compare: Compare::AtLeast,
                    count: 1
                },
                RT_PLAN_GEOMETRY
            ),
            Some(Wants::Value)
        );
        assert_eq!(
            profile_wants(&equals("PATIENT"), RT_PLAN_GEOMETRY),
            Some(Wants::Terms(vec!["PATIENT".into()]))
        );
        assert_eq!(
            profile_wants(
                &Expr::Or {
                    exprs: vec![
                        empty.clone(),
                        Expr::Or {
                            exprs: vec![equals("A"), equals("B")]
                        }
                    ]
                },
                RT_PLAN_GEOMETRY
            ),
            Some(Wants::Terms(vec!["A".into(), "B".into()]))
        );
        // Only *when it has a value*: nothing to set.
        assert_eq!(
            profile_wants(
                &Expr::Or {
                    exprs: vec![empty.clone(), empty]
                },
                RT_PLAN_GEOMETRY
            ),
            None
        );
        // Another attribute, another item, a negation, an *and*, a value
        // at position 2: no fix.
        for expr in [
            Expr::Present { path: up() },
            Expr::Not {
                expr: Box::new(equals("A")),
            },
            Expr::And {
                exprs: vec![equals("A"), equals("B")],
            },
            Expr::Equals {
                path: own(),
                value: "0".into(),
                position: 2,
            },
        ] {
            assert_eq!(profile_wants(&expr, RT_PLAN_GEOMETRY), None, "{expr:?}");
        }
        assert_eq!(profile_wants(&equals("A"), RT_PLAN_LABEL), None);
    }

    /// Three copies of the plan without Referring Physician's Name, and
    /// with `sex` as Patient's Sex: two of one patient and the third of
    /// another, each with a SOP Instance UID of its own.
    fn three_plans(sex: &[u8]) -> Workspace {
        let files = (0..3)
            .map(|index| {
                plan(|f| {
                    f.body.elements.retain(|e| e.tag != REFERRING_PHYSICIAN);
                    set(&mut f.body, PATIENTS_SEX, sex);
                    let uid = format!("2.25.{}", 1000 + index);
                    set(&mut f.body, 0x0008_0018, uid.as_bytes());
                    if index == 2 {
                        set(&mut f.body, PATIENT_ID, b"OTHER-ID");
                    }
                })
            })
            .collect();
        workspace(files)
    }

    // @req-13.2 @unit: "Fix all of this kind" counts the elements, files and
    // patients first, and applies as one command that one undo reverts.
    #[test]
    fn fix_all_of_this_kind_is_one_command_over_every_file() {
        let mut workspace = three_plans(b"F ");
        let before: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
        let results = check(&workspace, &CheckOptions::default());
        let finding = findings_on(&results, PLAN, REFERRING_PHYSICIAN, "type2")[0].clone();
        let plan = fix_all_plan(&workspace, &results, PLAN, &finding).unwrap();
        assert_eq!(plan.fix, Fix::AddEmpty);
        assert_eq!((plan.elements(), plan.files, plan.patients), (3, 3, 2));
        assert!(plan.offered());
        assert!(
            plan.preview_text()
                .starts_with("Add empty changes 3 elements in 3 files of 2 patients."),
            "{}",
            plan.preview_text()
        );

        let command = apply_fix_all(&mut workspace, &results, PLAN, &finding, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddMissing);
        assert_eq!(command.changes.len(), 3);
        assert_eq!(command.files().len(), 3);
        assert_eq!(workspace.pending().len(), 1);
        let after = check(&workspace, &CheckOptions::default());
        for file in workspace.files() {
            assert!(
                findings_on(&after, file.id, REFERRING_PHYSICIAN, "type2").is_empty(),
                "every file is fixed"
            );
        }
        // The results it was planned from are now stale.
        assert_eq!(
            apply_fix_all(&mut workspace, &results, PLAN, &finding, Source::User),
            Err(FixError::Stale)
        );
        workspace.undo().unwrap();
        let undone: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
        assert_eq!(undone, before);
    }

    // @req-13.2 @unit: a term set in every file is one bulk edit; a warning
    // raised by one file only is not offered "Fix all".
    #[test]
    fn fix_all_sets_a_term_as_one_bulk_edit() {
        let mut workspace = three_plans(b"f ");
        let results = check(&workspace, &CheckOptions::default());
        let finding = findings_on(&results, FileId(1), PATIENTS_SEX, "enumerated")[0].clone();
        let plan = fix_all_plan(&workspace, &results, FileId(1), &finding).unwrap();
        assert_eq!(plan.fix, Fix::SetTerm("F".into()));
        assert_eq!((plan.elements(), plan.files), (3, 3));
        let command = apply_fix_all(&mut workspace, &results, FileId(1), &finding, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::BulkEdit);
        assert_eq!(command.changes.len(), 3);
        for file in workspace.files() {
            assert_eq!(
                file.file.body.get(PATIENTS_SEX).unwrap().value,
                Value::Bytes(b"F ".to_vec())
            );
        }

        // One file only.
        let one_file = plan_with(|f| f.body.elements.retain(|e| e.tag != REFERRING_PHYSICIAN));
        let results = check(&one_file, &CheckOptions::default());
        let finding = findings_on(&results, PLAN, REFERRING_PHYSICIAN, "type2")[0].clone();
        let plan = fix_all_plan(&one_file, &results, PLAN, &finding).unwrap();
        assert_eq!((plan.elements(), plan.files, plan.patients), (1, 1, 1));
        assert!(!plan.offered());
        // No fix, no plan.
        let none = plan_with(|f| f.body.elements.retain(|e| e.tag != MODALITY));
        let results = check(&none, &CheckOptions::default());
        let finding = findings_on(&results, PLAN, MODALITY, "type1")[0].clone();
        assert_eq!(fix_all_plan(&none, &results, PLAN, &finding), None);
    }

    // @req-13.2 @unit: a value the file cannot store is refused, and
    // nothing changes.
    #[test]
    fn a_fix_that_no_longer_applies_changes_nothing() {
        let mut workspace = plan_with(|f| set(&mut f.body, PATIENTS_SEX, b"f "));
        let finding = dicom(&workspace, PLAN, PATIENTS_SEX, "enumerated");
        let before = workspace.get(PLAN).unwrap().file.clone();
        // Another fix than the one offered.
        assert_eq!(
            apply_fix(
                &mut workspace,
                PLAN,
                &finding,
                &Fix::SetTerm("M".into()),
                Source::User
            ),
            Err(FixError::NotOffered)
        );
        // The file changed under the finding.
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(PLAN, ElementPath::top(PATIENTS_SEX), "F")],
                Source::User,
            )
            .unwrap();
        assert_eq!(
            apply_fix(
                &mut workspace,
                PLAN,
                &finding,
                &Fix::SetTerm("F".into()),
                Source::User
            ),
            Err(FixError::NotOffered)
        );
        workspace.undo().unwrap();
        assert_eq!(workspace.get(PLAN).unwrap().file, before);
        assert!(!workspace.can_undo());
        assert!(
            FixError::Stale
                .to_string()
                .ends_with("Nothing was changed.")
        );
    }
}
