// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The DICOM compliance checks (requirements 8.1 and 13.0): every open file
//! checked against the bundled DICOM Standard, as the workspace holds it,
//! pending edits included. The checks only warn: nothing here changes a
//! file, and nothing stops a save.
//!
//! [`check`] gives a [`RuleResult`] for each rule that applies to each
//! file: [`Outcome::Passed`], [`Outcome::Failed`] with its [`Finding`]s, or
//! [`Outcome::NotChecked`] with the reason. The UI and the MCP read tools
//! read the same [`Results`].
//!
//! # Where a file is checked
//!
//! The file's SOP Class UID gives its IOD, as the tag info card finds it.
//! Each *place* is checked: the body's top level, and every item of every
//! sequence the IOD defines there, at any depth. A sequence with no items
//! gives no place below it. At each place the attributes are the module
//! rows the IOD defines there ([`sigiledit_standard::attributes_at`]), of
//! the modules that count as for *Add missing attributes*: M modules, and C
//! or U modules with an attribute in the file. Private tags, repeating tags
//! and elements the IOD does not define at their place are not checked.
//!
//! The File Meta Information (group 0002) is checked too, whatever the
//! IOD: each of its elements with a text form gets the `vr` and `vm`
//! checks, as defined by PS3.10 Table 7.1-1 (the table its rules' ids
//! name, [`FILE_META_TABLE`]), in the default repertoire whatever the
//! body's Specific Character Set. Its elements get no Type, enumerated or
//! reference check.
//!
//! When several module rows define one tag at a place, the first row in IOD
//! order with the strictest Type (1, then 2, then 1C or 2C, then 3)
//! decides: it gives the rule and its citation, so one fault gives one
//! finding.
//!
//! # The checks
//!
//! | Check | Fails when | Label |
//! | --- | --- | --- |
//! | `type1`, `type2` | Type 1 or 2 missing; Type 1 empty | *Missing*, *Empty* |
//! | `type1c`, `type2c` | as Type 1 or 2, where the coded condition holds | *Missing*, *Empty* |
//! | `vr` | a value breaks its VR | *VR* |
//! | `vm` | the number of values breaks the dictionary's VM | *VM* |
//! | `vr`, `vm` in group 0002 | as `vr` and `vm`, for the File Meta Information | *VR*, *VM* |
//! | `enumerated` | a value is not one of the enumerated values | *Not enumerated* |
//! | `reference` | a reference of the reference map no open file resolves | *Broken reference* |
//! | `charset` | Specific Character Set has an unknown term | *Unknown term* |
//!
//! A 1C or 2C attribute whose rule is not checkable, or that has no coded
//! rule, is [`Outcome::NotChecked`] and never gives a finding. References
//! are those Tools › Check References… follows ([`ReferenceIndex`]), so the
//! two never disagree. Values are checked against their VR and VM only
//! where they have a text form.
//!
//! # Messages
//!
//! Every finding's [`Finding::message`] says first what is wrong with this
//! file's value, in plain words, then the rule it breaks, then the rule's
//! source: *"1.2.840.010008" is a malformed UID: component 010008 starts
//! with 0, and a component may start with 0 only if it is the single digit
//! 0. Each value of SOP Instance UID in the SOP Common Module (PS3.3 Table
//! C.12-1) must be a valid UI (Unique Identifier (UID)). DICOM PS3.5 2026c
//! · 9.1.* A VR finding cites the section of PS3.5 that holds the rule
//! broken ([`sigiledit_standard::vr::Reason::section`]): 9.1 for UI, 6.2.1
//! for a person name's component groups, and Table 6.2-1 for the rest; the
//! table that defines the attribute is named in the rule. A value that also
//! holds a character the file's Specific Character Set cannot encode gets
//! one VR finding naming both, citing the VR's section; one that only holds
//! such a character cites 6.2. A *Not enumerated* finding names the values
//! allowed. The compliance report's Section of a failed rule is its first
//! finding's citation ([`report::ReportRow::section`]), so the two agree.
//!
//! # IHE-RO profiles
//!
//! With profiles selected in [`CheckOptions`] (requirement 13.1), each file
//! is also checked against the coded rules of each selected profile
//! ([`sigiledit_standard::profile_rules_for`]) that name its IOD, as the
//! `profile` check ([`CheckKind::Profile`], [`Origin::Profile`]). A rule is
//! checked at each item its path reaches; a rule that is not checkable is
//! [`Outcome::NotChecked`] there. A rule that is not met gives one finding,
//! labelled *Profile rule*, on its attribute: on the element when it is
//! there, at its place as a missing attribute when the IOD defines it
//! there, and otherwise on the sequence that holds the item. No profile
//! rule reads a registration's matrix or deformation, and no finding shows
//! one.
//!
//! # Fixes
//!
//! Where a warning's fix is clear (13.2), [`fix_for`] gives it, and
//! [`apply_fix`] adds it to pending changes as one command; "Fix all of this
//! kind" ([`fix_all_plan`], [`apply_fix_all`]) adds it in every open file
//! that raises the same warning, as one command. See [`fix`].

pub mod fix;
mod profile;
pub mod report;
mod tree;

pub use fix::{
    Fix, FixAllPlan, FixError, apply_fix, apply_fix_all, fix_all_plan, fix_for, term_fix,
};
pub use profile::PROFILE_LABEL;
pub use report::{Filter, Labels, ObjectCount, Report, ReportRow, Summary, Verdict};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

use sigiledit_dicom::{ByteOrder, Element, PathStep, Value};
pub use sigiledit_standard::Profile;
use sigiledit_standard::charset::CharsetError;
use sigiledit_standard::{
    self as standard, AttributeTree, Iod, IodRowKind, Location, ModuleAttribute,
    SpecificCharacterSet, ValueKind,
};

use crate::adding::AddTarget;
use crate::editing::has_text_form;
use crate::missing::{counts, exact_tag};
use crate::references::{ReferenceIndex, Resolved, TargetKind};
use crate::tags::card::{
    Link, Term, TermResult, ValueState, element_state, iod_of, ps10_table_link, ps35_link,
    section_link, table_link, term_check, terms_at,
};
use crate::tags::path::{NodePath, Part};
use crate::tags::rows::tag_text;
use crate::text::charset_of;
use crate::validate::{self, Validity, Vm};
use crate::workspace::{FileId, OpenFile, Workspace};
use tree::{Tree, element_text, split};

/// (0008,0005) Specific Character Set.
const SPECIFIC_CHARACTER_SET: u32 = 0x0008_0005;

/// The PS3.10 table that defines the File Meta Information, and the table
/// its rules' ids name.
pub const FILE_META_TABLE: &str = "7.1-1";

/// How many allowed values a *Not enumerated* finding names before it
/// counts the rest.
const NAMED_TERMS: usize = 8;

/// The section of PS3.3 that lists the Specific Character Set terms.
pub const CHARSET_SECTION: &str = "C.12.1.1.2";

/// Why a 1C or 2C attribute with no coded rule is not checked.
pub const NO_CODED_RULE: &str = "No coded rule for this IOD";

/// Why the Enumerated Values of an attribute that takes several values,
/// listed for no value in particular, are not checked.
pub const NO_VALUE_POSITIONS: &str = "The bundled standard does not say which of the attribute's values its Enumerated Values apply to";

/// (5200,9229) Shared Functional Groups Sequence.
const SHARED: u32 = standard::SHARED_FUNCTIONAL_GROUPS;
/// (5200,9230) Per-Frame Functional Groups Sequence.
const PER_FRAME: u32 = standard::PER_FRAME_FUNCTIONAL_GROUPS;

/// What to check besides the DICOM rules, which are always checked and
/// cannot be left out: the IHE-RO profiles selected (13.1). The default
/// selects none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckOptions {
    /// The IHE-RO profiles whose rules are checked too.
    pub profiles: BTreeSet<Profile>,
}

impl CheckOptions {
    /// The options that check `profiles` besides the DICOM rules.
    pub fn with_profiles(profiles: impl IntoIterator<Item = Profile>) -> Self {
        CheckOptions {
            profiles: profiles.into_iter().collect(),
        }
    }

    /// The ids of the selected profiles, in the order of [`Profile::ALL`]:
    /// `BRTO-II`, `MMRO-III`, `TPPC`.
    pub fn profile_ids(&self) -> Vec<&'static str> {
        self.profiles.iter().map(|profile| profile.id()).collect()
    }
}

/// Where a rule comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The bundled DICOM Standard.
    Dicom,
    /// An IHE-RO profile's rules (13.1).
    Profile(Profile),
}

/// What a rule checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CheckKind {
    /// A Type 1 attribute: present, with a value.
    Type1,
    /// A Type 2 attribute: present.
    Type2,
    /// A Type 1C attribute, where its coded condition holds.
    Type1C,
    /// A Type 2C attribute, where its coded condition holds.
    Type2C,
    /// Each value against its VR.
    Vr,
    /// The number of values against the dictionary's VM.
    Vm,
    /// Each value against the enumerated values.
    Enumerated,
    /// A reference that must resolve to an open file.
    Reference,
    /// The terms of Specific Character Set (0008,0005).
    Charset,
    /// A rule of an IHE-RO profile.
    Profile,
}

impl CheckKind {
    /// The check's name in a [`RuleId`]: `type1`, `vr`, `charset`, …
    pub fn name(self) -> &'static str {
        match self {
            CheckKind::Type1 => "type1",
            CheckKind::Type2 => "type2",
            CheckKind::Type1C => "type1c",
            CheckKind::Type2C => "type2c",
            CheckKind::Vr => "vr",
            CheckKind::Vm => "vm",
            CheckKind::Enumerated => "enumerated",
            CheckKind::Reference => "reference",
            CheckKind::Charset => "charset",
            CheckKind::Profile => "profile",
        }
    }
}

/// A rule's identity: `dicom:<check>:<table>|<tags>`, such as
/// `dicom:type1:C.7-5a|(0008,0060)`, the tags from the top level to the
/// attribute, `/` between. An IHE-RO profile rule's is its id in the rules
/// data, which starts with the profile: `TPPC:042`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(pub String);

impl RuleId {
    fn new(check: CheckKind, table: &str, tags: &[u32]) -> Self {
        let tags: Vec<String> = tags.iter().map(|&tag| tag_text(tag)).collect();
        RuleId(format!("dicom:{}:{table}|{}", check.name(), tags.join("/")))
    }

    /// The identity of the IHE-RO profile rule `id`, such as `TPPC:042`.
    fn profile(id: &str) -> Self {
        RuleId(id.to_owned())
    }

    /// The identity as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One rule of the bundled standard, at one place of an IOD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Its identity.
    pub id: RuleId,
    /// Where it comes from.
    pub origin: Origin,
    /// What it checks.
    pub check: CheckKind,
    /// A short form: *Modality, Type 1*.
    pub summary: String,
    /// The rule in full: *Modality is Type 1 in the General Series Module:
    /// it must be present with a value*.
    pub text: String,
    /// Its source: *PS3.3 2026c · Table C.7-5a*.
    pub section: String,
    /// The source on dicom.nema.org, in the bundled edition.
    pub url: String,
}

/// Where a finding is in its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// An element of the file.
    Element(NodePath),
    /// An attribute the file lacks, at the place it would be added.
    Missing {
        /// Where it would go.
        target: AddTarget,
        /// The attribute.
        tag: u32,
    },
}

/// One way a file breaks a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The rule broken.
    pub rule: RuleId,
    /// The short label the tag table shows: *Missing*, *Empty*, *VR*, *VM*,
    /// *Not enumerated*, *Broken reference*, *Unknown term* or, for an
    /// IHE-RO profile rule, *Profile rule*.
    pub label: String,
    /// What is wrong, the rule broken and its source, in that order:
    /// *Modality is missing. Modality is Type 1 in the General Series
    /// Module: it must be present with a value. DICOM PS3.3 2026c · Table
    /// C.7-5a.*
    pub message: String,
    /// The source of the rule broken: *PS3.3 2026c · Table C.7-5a*, or for
    /// a VR the section of PS3.5 that holds the rule, *PS3.5 2026c · 9.1*.
    pub citation: String,
    /// The source on dicom.nema.org.
    pub url: String,
    /// Where it is.
    pub place: Place,
}

/// What checking a rule found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file meets the rule.
    Passed,
    /// The file breaks it.
    Failed(Vec<Finding>),
    /// The rule cannot be judged from the file, with the reason. Never
    /// counted as met, and never a finding.
    NotChecked {
        /// Why.
        reason: &'static str,
    },
}

/// One rule checked on one file at one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleResult {
    /// The file.
    pub file: FileId,
    /// The rule.
    pub rule: Arc<Rule>,
    /// The attribute it is about.
    pub attribute: u32,
    /// What was found.
    pub outcome: Outcome,
}

impl RuleResult {
    /// The findings, none unless it failed.
    pub fn findings(&self) -> &[Finding] {
        match &self.outcome {
            Outcome::Failed(findings) => findings,
            _ => &[],
        }
    }
}

/// The results of one file: those of its own content, kept while it does
/// not change, those of its references, which depend on the other files,
/// and those of each selected profile, kept while the file does not change.
#[derive(Clone, Debug)]
struct FileResults {
    file: FileId,
    own: Arc<Vec<RuleResult>>,
    references: Vec<RuleResult>,
    profiles: Vec<Arc<Vec<RuleResult>>>,
}

impl FileResults {
    /// The lists of results: its own, its references', then each profile's.
    fn lists(&self) -> impl Iterator<Item = &[RuleResult]> {
        [&self.own[..], &self.references[..]]
            .into_iter()
            .chain(self.profiles.iter().map(|list| &list[..]))
    }

    fn list(&self, index: usize) -> &[RuleResult] {
        match index {
            0 => &self.own,
            1 => &self.references,
            _ => &self.profiles[index - 2],
        }
    }

    fn all(&self) -> impl Iterator<Item = &RuleResult> {
        self.lists().flatten()
    }
}

/// Where one finding is in [`Results`].
#[derive(Clone, Copy, Debug)]
struct At {
    file: usize,
    /// Its list in [`FileResults::lists`].
    list: usize,
    result: usize,
    finding: usize,
}

/// What [`check`] found in every open file, at one revision of the
/// workspace, with the options it checked with.
#[derive(Clone, Debug, Default)]
pub struct Results {
    revision: u64,
    options: CheckOptions,
    files: Vec<FileResults>,
    at_element: HashMap<(FileId, NodePath), Vec<At>>,
    missing: HashMap<FileId, Vec<At>>,
    counts: HashMap<FileId, usize>,
    /// The number of findings below each sequence and item that has any.
    inside: HashMap<(FileId, NodePath), usize>,
}

impl Results {
    fn new(revision: u64, options: CheckOptions, files: Vec<FileResults>) -> Self {
        let mut results = Results {
            revision,
            options,
            files,
            ..Results::default()
        };
        for (file_index, file) in results.files.iter().enumerate() {
            for (list_index, list) in file.lists().enumerate() {
                for (result_index, result) in list.iter().enumerate() {
                    for (finding_index, finding) in result.findings().iter().enumerate() {
                        let at = At {
                            file: file_index,
                            list: list_index,
                            result: result_index,
                            finding: finding_index,
                        };
                        *results.counts.entry(file.file).or_default() += 1;
                        // The innermost sequence or item it is below.
                        let below = match &finding.place {
                            Place::Element(path) => {
                                results
                                    .at_element
                                    .entry((file.file, path.clone()))
                                    .or_default()
                                    .push(at);
                                path.parent()
                            }
                            Place::Missing { target, .. } => {
                                results.missing.entry(file.file).or_default().push(at);
                                target.item.clone()
                            }
                        };
                        let mut above = below;
                        while let Some(path) = above {
                            above = path.parent();
                            *results.inside.entry((file.file, path)).or_default() += 1;
                        }
                    }
                }
            }
        }
        results
    }

    fn finding(&self, at: At) -> &Finding {
        &self.files[at.file].list(at.list)[at.result].findings()[at.finding]
    }

    /// The [`Workspace::revision`] the files were checked at.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The options the files were checked with: which IHE-RO profiles.
    pub fn options(&self) -> &CheckOptions {
        &self.options
    }

    /// Every result, file by file in load order.
    pub fn all(&self) -> impl Iterator<Item = &RuleResult> {
        self.files.iter().flat_map(FileResults::all)
    }

    /// The results of `file`.
    pub fn of_file(&self, file: FileId) -> impl Iterator<Item = &RuleResult> {
        self.files
            .iter()
            .filter(move |f| f.file == file)
            .flat_map(FileResults::all)
    }

    /// Every finding, with its file, file by file in load order.
    pub fn findings(&self) -> impl Iterator<Item = (FileId, &Finding)> {
        self.all()
            .flat_map(|result| result.findings().iter().map(move |f| (result.file, f)))
    }

    /// The findings on the element at `path` of `file`.
    pub fn findings_at(&self, file: FileId, path: &NodePath) -> Vec<&Finding> {
        self.at_element
            .get(&(file, path.clone()))
            .map(|list| list.iter().map(|&at| self.finding(at)).collect())
            .unwrap_or_default()
    }

    /// The number of findings below the sequence or item at `path` of
    /// `file`, at any depth: on its elements, and attributes missing from
    /// its items, but not on the sequence itself. 0 for an element.
    pub fn findings_inside(&self, file: FileId, path: &NodePath) -> usize {
        self.inside.get(&(file, path.clone())).copied().unwrap_or(0)
    }

    /// The findings of attributes `file` lacks.
    pub fn missing_in(&self, file: FileId) -> Vec<&Finding> {
        self.missing
            .get(&file)
            .map(|list| list.iter().map(|&at| self.finding(at)).collect())
            .unwrap_or_default()
    }

    /// The number of findings in `file`.
    pub fn file_issue_count(&self, file: FileId) -> usize {
        self.counts.get(&file).copied().unwrap_or(0)
    }

    /// The number of findings in `files`.
    pub fn issue_count(&self, files: &[FileId]) -> usize {
        files.iter().map(|&file| self.file_issue_count(file)).sum()
    }

    /// The number of findings in each file that has any.
    pub fn issue_counts(&self) -> &HashMap<FileId, usize> {
        &self.counts
    }
}

/// What [`check_cached`] keeps of one file between checks, at its
/// revision: its own results, and those of each profile checked so far.
#[derive(Clone, Debug)]
struct CachedFile {
    revision: u64,
    own: Arc<Vec<RuleResult>>,
    profiles: BTreeMap<Profile, Arc<Vec<RuleResult>>>,
}

/// What [`check_cached`] keeps between checks: each file's own results and
/// its profile results at its revision, and the rules met so far.
#[derive(Clone, Debug, Default)]
pub struct Cache {
    files: HashMap<FileId, CachedFile>,
    rules: HashMap<RuleId, Arc<Rule>>,
}

/// Checks every open file of `workspace` against the bundled DICOM
/// Standard, and against the rules of the IHE-RO profiles `options`
/// selects, as the workspace holds it now: see the module documentation.
pub fn check(workspace: &Workspace, options: &CheckOptions) -> Results {
    check_cached(workspace, options, &Cache::default()).0
}

/// [`check`], reusing from `cache` the results of each file whose
/// revision has not changed since, and its results of each profile checked
/// before; the references, which depend on the other files, are always
/// checked again. A profile not selected gives no results, but its cached
/// ones are kept for when it is selected again. Gives the results and the
/// cache for the next check.
pub fn check_cached(
    workspace: &Workspace,
    options: &CheckOptions,
    cache: &Cache,
) -> (Results, Cache) {
    let mut checker = Checker {
        rules: cache.rules.clone(),
        attributes: HashMap::new(),
        terms: HashMap::new(),
        profile_rules: HashMap::new(),
    };
    let index = ReferenceIndex::build(workspace);
    let mut next = Cache::default();
    let mut files = Vec::with_capacity(workspace.files().len());
    for open in workspace.files() {
        let cached = cache
            .files
            .get(&open.id)
            .filter(|cached| cached.revision == open.revision());
        let own = match cached {
            Some(cached) => cached.own.clone(),
            None => Arc::new(checker.file(workspace, open)),
        };
        let mut kept = cached
            .map(|cached| cached.profiles.clone())
            .unwrap_or_default();
        let profiles = options
            .profiles
            .iter()
            .map(|&profile| {
                kept.entry(profile)
                    .or_insert_with(|| Arc::new(checker.profile(workspace, open, profile)))
                    .clone()
            })
            .collect();
        next.files.insert(
            open.id,
            CachedFile {
                revision: open.revision(),
                own: own.clone(),
                profiles: kept,
            },
        );
        let references = checker.references(workspace, &index, open);
        files.push(FileResults {
            file: open.id,
            own,
            references,
            profiles,
        });
    }
    next.rules = checker.rules;
    (
        Results::new(workspace.revision(), options.clone(), files),
        next,
    )
}

type Rows = Arc<Vec<(&'static Iod, Location<'static>)>>;

/// What one check keeps while it runs.
struct Checker {
    rules: HashMap<RuleId, Arc<Rule>>,
    /// [`standard::attributes_at`] of each IOD and sequence path met.
    attributes: HashMap<(String, Vec<u32>), Rows>,
    /// The terms of each module row met, by its address.
    terms: HashMap<usize, Arc<Vec<Term>>>,
    /// The rules of each profile that name each IOD met, with their paths.
    profile_rules: HashMap<(Profile, String), Arc<Vec<profile::Coded>>>,
}

impl Checker {
    /// The rule `id`, made by `make` the first time it is met.
    fn rule(&mut self, id: RuleId, make: impl FnOnce(RuleId) -> Rule) -> Arc<Rule> {
        self.rules
            .entry(id.clone())
            .or_insert_with(|| Arc::new(make(id)))
            .clone()
    }

    fn attributes(&mut self, table: &str, sequences: &[u32]) -> Rows {
        self.attributes
            .entry((table.to_owned(), sequences.to_vec()))
            .or_insert_with(|| Arc::new(standard::attributes_at(table, sequences)))
            .clone()
    }

    fn terms(&mut self, location: &Location<'static>) -> Arc<Vec<Term>> {
        let key = location.row as *const ModuleAttribute as usize;
        self.terms
            .entry(key)
            .or_insert_with(|| Arc::new(terms_at(location)))
            .clone()
    }

    /// The results of `open`'s own content: its character set, and each
    /// place its IOD defines.
    fn file(&mut self, workspace: &Workspace, open: &OpenFile) -> Vec<RuleResult> {
        let mut out = Vec::new();
        self.charset(open, &mut out);
        self.meta(open, &mut out);
        let file = &open.file;
        let Some((table, _)) = iod_of(file) else {
            return out;
        };
        let charset = charset_of(file);
        let order = file.transfer_syntax.byte_order;
        let tree = Tree::new(&file.body, &charset, order);
        let mut walk = Walk {
            checker: self,
            workspace,
            open,
            table: &table,
            charset: &charset,
            order,
            counted: HashMap::new(),
            out: &mut out,
        };
        walk.place(&mut vec![&tree], None);
        out
    }

    /// The `charset` rule, when (0008,0005) is present.
    fn charset(&mut self, open: &OpenFile, out: &mut Vec<RuleResult>) {
        let body = &open.file.body;
        let Some(index) = body
            .elements
            .iter()
            .position(|e| e.tag == SPECIFIC_CHARACTER_SET)
        else {
            return;
        };
        let Value::Bytes(bytes) = &body.elements[index].value else {
            return;
        };
        let pin = standard::pin();
        let link = section_link(pin, CHARSET_SECTION);
        let rule = self.rule(
            RuleId::new(
                CheckKind::Charset,
                CHARSET_SECTION,
                &[SPECIFIC_CHARACTER_SET],
            ),
            |id| Rule {
                id,
                origin: Origin::Dicom,
                check: CheckKind::Charset,
                summary: "Specific Character Set, Defined Terms".to_owned(),
                text: "each value of Specific Character Set must be one of its Defined Terms"
                    .to_owned(),
                section: link.label.clone(),
                url: link.url.clone(),
            },
        );
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_matches(|c| c == '\0' || c == ' ');
        let outcome = match SpecificCharacterSet::parse(text) {
            Err(CharsetError::UnknownTerm(term)) => Outcome::Failed(vec![Finding {
                rule: rule.id.clone(),
                label: "Unknown term".to_owned(),
                message: message(
                    &format!(
                        "Specific Character Set holds {term}, which is not one of its Defined Terms"
                    ),
                    &rule.text,
                    &dicom_source(&rule.section),
                ),
                citation: rule.section.clone(),
                url: rule.url.clone(),
                place: Place::Element(NodePath::top(Part::Body, index, SPECIFIC_CHARACTER_SET)),
            }]),
            _ => Outcome::Passed,
        };
        out.push(RuleResult {
            file: open.id,
            rule,
            attribute: SPECIFIC_CHARACTER_SET,
            outcome,
        });
    }

    /// The `reference` rule of each reference `open` holds.
    fn references(
        &mut self,
        workspace: &Workspace,
        index: &ReferenceIndex,
        open: &OpenFile,
    ) -> Vec<RuleResult> {
        let pin = standard::pin();
        let mut out = Vec::new();
        for reference in index.references_of(workspace, open.id) {
            let row = reference.row;
            let tags = reference.path.tag_path();
            let attribute = tags.last().copied().unwrap_or_default();
            let rule = self.rule(
                RuleId::new(CheckKind::Reference, &row.module, &tags),
                |id| {
                    let link = table_link(pin, &row.module);
                    let module = standard::iod_modules(&row.iod)
                        .into_iter()
                        .find(|iod| iod.module_table == row.module)
                        .map(module_name)
                        .unwrap_or_else(|| format!("module of Table {}", row.module));
                    let name = attribute_name(attribute);
                    Rule {
                        id,
                        origin: Origin::Dicom,
                        check: CheckKind::Reference,
                        summary: format!("{name}, reference"),
                        text: format!(
                            "{name} in the {module} refers to another object, which must be open"
                        ),
                        section: link.label,
                        url: link.url,
                    }
                },
            );
            let outcome = match reference.resolved {
                Resolved::Found(_) => Outcome::Passed,
                Resolved::Missing => {
                    let kind = match reference.kind {
                        TargetKind::SopInstance => "SOP Instance UID",
                        TargetKind::Series => "Series Instance UID",
                        TargetKind::Study => "Study Instance UID",
                        TargetKind::FrameOfReference => "Frame of Reference UID",
                    };
                    Outcome::Failed(vec![Finding {
                        rule: rule.id.clone(),
                        label: "Broken reference".to_owned(),
                        message: message(
                            &format!(
                                "{} refers to the {kind} {}, which no open file has",
                                attribute_name(attribute),
                                reference.uid
                            ),
                            &rule.text,
                            &dicom_source(&rule.section),
                        ),
                        citation: rule.section.clone(),
                        url: rule.url.clone(),
                        place: Place::Element(reference.path.clone()),
                    }])
                }
            };
            out.push(RuleResult {
                file: open.id,
                rule,
                attribute,
                outcome,
            });
        }
        out
    }
}

/// The rank of a Type: the strictest first.
fn rank(attribute_type: &str) -> u8 {
    match attribute_type {
        "1" => 0,
        "2" => 1,
        "1C" | "2C" => 2,
        "3" => 3,
        _ => 4,
    }
}

/// A module's name as the warnings write it: *General Series Module*, or
/// for a functional group macro, *Pixel Measures Macro*.
fn module_name(iod: &Iod) -> String {
    match iod.kind {
        IodRowKind::Module => format!("{} Module", iod.module),
        IodRowKind::FunctionalGroup => format!("{} Macro", iod.module),
    }
}

/// The dictionary's name of `tag`, or the tag.
fn attribute_name(tag: u32) -> String {
    standard::element(tag)
        .map(|entry| entry.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| tag_text(tag))
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `text` as a sentence of a message: capitalized, without its full stop.
fn sentence(text: &str) -> String {
    capitalized(text.trim().trim_end_matches('.'))
}

/// A finding's message, in the order a reader needs it: what is wrong with
/// this file, the rule it breaks, and the rule's source. *Modality is
/// missing. Modality is Type 1 in the RT Series Module: it must be present
/// with a value. DICOM PS3.3 2026c · Table C.8-39.*
fn message(problem: &str, rule: &str, source: &str) -> String {
    format!(
        "{}. {}. {}.",
        sentence(problem),
        sentence(rule),
        source.trim().trim_end_matches('.')
    )
}

/// A DICOM rule's source as a message ends with it: *DICOM PS3.3 2026c ·
/// Table C.7-5a*.
fn dicom_source(section: &str) -> String {
    format!("DICOM {section}")
}

/// `a`, `a and b`, or `a, b and c`.
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// The values allowed, as a *Not enumerated* finding names them: all of
/// them, or the first [`NAMED_TERMS`] and how many more: *A, B and C*, or
/// *A, B, C, D, E, F, G, H and 4 more (12 in all)*.
fn allowed_text(allowed: &[String]) -> String {
    if allowed.len() <= NAMED_TERMS {
        return and_list(allowed);
    }
    format!(
        "{} and {} more ({} in all)",
        allowed[..NAMED_TERMS].join(", "),
        allowed.len() - NAMED_TERMS,
        allowed.len()
    )
}

/// Where an attribute is defined, as its VR and VM rules name it.
struct Defined<'a> {
    /// The table its rules' ids name: the PS3.3 module table, or
    /// [`FILE_META_TABLE`].
    table: &'a str,
    /// Where it is, as a rule's text names it: *the SOP Common Module*, *the
    /// File Meta Information*.
    within: String,
    /// The table that defines it there, as a rule's text names it: *PS3.3
    /// Table C.12-1*.
    table_text: String,
    /// The link to that table, the VM rule's source.
    link: Link,
}

impl Checker {
    /// The `vr` and `vm` rules of `text`, the value of the attribute `tag`
    /// of VR `vr` at `path`, defined as `defined` says. The VR rule's source
    /// is the section of PS3.5 that holds it; the VM rule's is the table
    /// that defines the attribute. A value of the File Meta Information,
    /// when `meta`, holds only the default repertoire, whatever `charset`.
    /// Gives the dictionary's VM.
    #[allow(clippy::too_many_arguments)]
    fn vr_and_vm(
        &mut self,
        file: FileId,
        defined: &Defined<'_>,
        (tag, tags): (u32, &[u32]),
        vr: &str,
        text: &str,
        path: &NodePath,
        (meta, charset): (bool, &SpecificCharacterSet),
        out: &mut Vec<RuleResult>,
    ) -> Option<String> {
        let pin = standard::pin();
        let name = attribute_name(tag);
        let failed = |rule: &Rule, label: &str, problem: &str, link: &Link| {
            Outcome::Failed(vec![Finding {
                rule: rule.id.clone(),
                label: label.to_owned(),
                message: message(problem, &rule.text, &dicom_source(&link.label)),
                citation: link.label.clone(),
                url: link.url.clone(),
                place: Place::Element(path.clone()),
            }])
        };

        // VR, each value; the count is the VM's.
        let vr_name = standard::vr::rule(vr)
            .map(|rule| format!(" ({})", rule.name))
            .unwrap_or_default();
        let vr_link = ps35_link(pin, if vr == "UI" { "9.1" } else { "6.2" });
        let rule = self.rule(RuleId::new(CheckKind::Vr, defined.table, tags), |id| Rule {
            id,
            origin: Origin::Dicom,
            check: CheckKind::Vr,
            summary: format!("{name}, VR {vr}"),
            text: format!(
                "each value of {name} in {} ({}) must be a valid {vr}{vr_name}",
                defined.within, defined.table_text
            ),
            section: vr_link.label.clone(),
            url: vr_link.url.clone(),
        });
        let fault = match validate::vr_fault(vr, text) {
            // The VR's fault, and a character the character set cannot hold
            // beside it, in one finding citing the VR's section.
            Some((problem, section)) => {
                let problem = match validate::charset_fault(vr, charset, text, meta) {
                    Some(reason) => format!("{problem}. {reason}"),
                    None => problem,
                };
                Some((problem, ps35_link(pin, section)))
            }
            None => {
                // A character the character set cannot hold.
                let validity = if meta {
                    validate::check_file_meta(vr, "1-n", text)
                } else {
                    validate::check(vr, "1-n", charset, text)
                };
                match validity {
                    Validity::Valid(_) => None,
                    Validity::Blocked(blocked) => Some((blocked.reason, vr_link.clone())),
                }
            }
        };
        let outcome = match fault {
            None => Outcome::Passed,
            Some((problem, link)) => failed(&rule, "VR", &problem, &link),
        };
        out.push(RuleResult {
            file,
            rule,
            attribute: tag,
            outcome,
        });

        // VM, when the dictionary gives one and there is a value.
        let dictionary_vm = standard::element(tag).map(|entry| entry.vm.clone());
        if let Some((vm_text, vm)) = dictionary_vm
            .clone()
            .and_then(|text| Vm::parse(&text).map(|vm| (text, vm)))
        {
            let rule = self.rule(RuleId::new(CheckKind::Vm, defined.table, tags), |id| Rule {
                id,
                origin: Origin::Dicom,
                check: CheckKind::Vm,
                summary: format!("{name}, VM {vm_text}"),
                text: format!(
                    "{name} in {} takes {} (VM {vm_text})",
                    defined.within,
                    vm_words(&vm)
                ),
                section: defined.link.label.clone(),
                url: defined.link.url.clone(),
            });
            let count = split(vr, text).len();
            let outcome = if count == 0 || vm.allows(count) {
                Outcome::Passed
            } else {
                let values = if count == 1 { "value" } else { "values" };
                failed(
                    &rule,
                    "VM",
                    &format!("{name} has {count} {values}"),
                    &defined.link,
                )
            };
            out.push(RuleResult {
                file,
                rule,
                attribute: tag,
                outcome,
            });
        }
        dictionary_vm
    }

    /// The `vr` and `vm` rules of each element of `open`'s File Meta
    /// Information (group 0002) with a text form, defined by PS3.10 Table
    /// 7.1-1, and in the default repertoire whatever the body's Specific
    /// Character Set.
    fn meta(&mut self, open: &OpenFile, out: &mut Vec<RuleResult>) {
        let defined = Defined {
            table: FILE_META_TABLE,
            within: "the File Meta Information".to_owned(),
            table_text: format!("PS3.10 Table {FILE_META_TABLE}"),
            link: ps10_table_link(standard::pin(), FILE_META_TABLE),
        };
        let charset = SpecificCharacterSet::default();
        for (index, element) in open.file.meta.elements.iter().enumerate() {
            let tag = element.tag;
            if tag >> 16 != 0x0002 {
                continue;
            }
            let Some(vr) = element.vr.as_str() else {
                continue;
            };
            if !has_text_form(vr) {
                continue;
            }
            // The File Meta Information is always Explicit VR Little Endian.
            let Some(text) = element_text(element, &charset, ByteOrder::Little) else {
                continue;
            };
            self.vr_and_vm(
                open.id,
                &defined,
                (tag, &[tag]),
                vr,
                &text,
                &NodePath::top(Part::Meta, index, tag),
                (true, &charset),
                out,
            );
        }
    }
}

/// Where an attribute was found at a place.
#[derive(Clone, Copy)]
enum Found<'a> {
    /// There, at its path.
    Here(&'a Element, &'a NodePath),
    /// Not there, but in the shared functional group item, which serves
    /// every frame.
    Shared,
    /// Not there.
    Absent,
}

/// The walk through the places of one file.
struct Walk<'c, 'w> {
    checker: &'c mut Checker,
    workspace: &'w Workspace,
    open: &'w OpenFile,
    table: &'w str,
    charset: &'w SpecificCharacterSet,
    order: ByteOrder,
    /// Whether each module counts, by the module and the functional group
    /// item on the way.
    counted: HashMap<(usize, Option<PathStep>), bool>,
    out: &'c mut Vec<RuleResult>,
}

impl Walk<'_, '_> {
    fn counts(&mut self, iod: &'static Iod, steps: &[PathStep]) -> bool {
        let first = match iod.kind {
            IodRowKind::Module => None,
            IodRowKind::FunctionalGroup => steps.first().copied(),
        };
        let key = (iod as *const Iod as usize, first);
        let file = &self.open.file;
        *self
            .counted
            .entry(key)
            .or_insert_with(|| counts(iod, file, steps))
    }

    /// Checks the place `scope` ends with: the top level when `item` is
    /// `None`, otherwise that item. Then each item of the sequences defined
    /// there.
    fn place<'t>(&mut self, scope: &mut Vec<&'t Tree<'t>>, item: Option<NodePath>) {
        let here: &'t Tree<'t> = scope.last().expect("a place");
        let (sequences, steps): (Vec<u32>, Vec<PathStep>) = match &item {
            None => (Vec::new(), Vec::new()),
            Some(item) => item
                .levels
                .iter()
                .map(|level| {
                    (
                        level.tag,
                        PathStep {
                            sequence: level.tag,
                            item: level.item.unwrap_or_default(),
                        },
                    )
                })
                .unzip(),
        };
        let rows = self.checker.attributes(self.table, &sequences);
        // A functional group macro's attributes may be in the shared item
        // or in each per-frame item.
        let group_item = match sequences.as_slice() {
            [sequence] if *sequence == SHARED || *sequence == PER_FRAME => Some(*sequence),
            _ => None,
        };
        let shared = scope
            .first()
            .and_then(|top| top.items.get(&SHARED))
            .and_then(|items| items.first());
        // The rows of each tag, in IOD order.
        let mut by_tag: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (index, (iod, location)) in rows.iter().enumerate() {
            let Some(tag) = exact_tag(&location.row.tag) else {
                continue;
            };
            if standard::tag::is_private(tag) || tag >> 16 == 0x0002 {
                continue;
            }
            if !self.counts(iod, &steps) {
                continue;
            }
            by_tag.entry(tag).or_default().push(index);
        }
        for (&tag, indexes) in &by_tag {
            let mut deciding = indexes[0];
            for &index in indexes {
                if rank(&rows[index].1.row.attribute_type)
                    < rank(&rows[deciding].1.row.attribute_type)
                {
                    deciding = index;
                }
            }
            let found = here.set.elements.iter().position(|e| e.tag == tag);
            let path = found.map(|index| match &item {
                None => NodePath::top(Part::Body, index, tag),
                Some(item) => item.element_at(index, tag).expect("an item path"),
            });
            let element = found.map(|index| &here.set.elements[index]);
            let sequence_tags = {
                let mut tags = sequences.clone();
                tags.push(tag);
                tags
            };
            let in_macro = rows[deciding].0.kind == IodRowKind::FunctionalGroup;
            let found = match (element, &path) {
                (Some(element), Some(path)) => Found::Here(element, path),
                _ => match group_item {
                    // Checked in each per-frame item instead.
                    Some(SHARED) if in_macro => continue,
                    Some(PER_FRAME)
                        if in_macro
                            && shared.is_some_and(|shared| shared.set.get(tag).is_some()) =>
                    {
                        Found::Shared
                    }
                    _ => Found::Absent,
                },
            };
            self.presence(&rows[deciding], tag, &sequence_tags, found, &item, scope);
            if let (Some(element), Some(path)) = (element, &path) {
                let enumerated = indexes.iter().copied().find(|&index| {
                    self.checker
                        .terms(&rows[index].1)
                        .iter()
                        .any(|t| t.kind == ValueKind::Enumerated)
                });
                self.values(
                    &rows[deciding],
                    enumerated.map(|index| &rows[index]),
                    tag,
                    &sequence_tags,
                    element,
                    path,
                );
            }
        }
        // Each item of each sequence defined here.
        for (index, element) in here.set.elements.iter().enumerate() {
            if !by_tag.contains_key(&element.tag) {
                continue;
            }
            if !matches!(element.value, Value::Sequence(_)) {
                continue;
            }
            // Only the first with its tag, as the conditions read it.
            if here.set.elements.iter().position(|e| e.tag == element.tag) != Some(index) {
                continue;
            }
            let Some(items) = here.items.get(&element.tag) else {
                continue;
            };
            let path = match &item {
                None => NodePath::top(Part::Body, index, element.tag),
                Some(item) => item.element_at(index, element.tag).expect("an item path"),
            };
            for (number, child) in items.iter().enumerate() {
                scope.push(child);
                self.place(scope, path.item_at(number));
                scope.pop();
            }
        }
    }

    /// The Type rule of `tag`, decided by `row`, at the place `item`;
    /// `element` and its path when it is there.
    fn presence(
        &mut self,
        (iod, location): &(&'static Iod, Location<'static>),
        tag: u32,
        tags: &[u32],
        found: Found<'_>,
        item: &Option<NodePath>,
        scope: &[&Tree<'_>],
    ) {
        let (check, with_value) = match location.row.attribute_type.as_str() {
            "1" => (CheckKind::Type1, true),
            "2" => (CheckKind::Type2, false),
            "1C" => (CheckKind::Type1C, true),
            "2C" => (CheckKind::Type2C, false),
            _ => return,
        };
        let table = iod.module_table.as_str();
        let rule = self.checker.rule(RuleId::new(check, table, tags), |id| {
            let name = attribute_name(tag);
            let module = module_name(iod);
            let ty = &location.row.attribute_type;
            let must = if with_value {
                "it must be present with a value"
            } else {
                "it must be present, and may be empty"
            };
            let text = match check {
                CheckKind::Type1C | CheckKind::Type2C => {
                    format!(
                        "{name} is Type {ty} in the {module}: where its condition holds, {must}"
                    )
                }
                _ => format!("{name} is Type {ty} in the {module}: {must}"),
            };
            let link = table_link(standard::pin(), table);
            Rule {
                id,
                origin: Origin::Dicom,
                check,
                summary: format!("{name}, Type {ty}"),
                text,
                section: link.label,
                url: link.url,
            }
        });
        let name = attribute_name(tag);
        let finding = |label: &str, state: &str, place: Place| Finding {
            rule: rule.id.clone(),
            label: label.to_owned(),
            message: message(
                &format!("{name} is {state}"),
                &rule.text,
                &dicom_source(&rule.section),
            ),
            citation: rule.section.clone(),
            url: rule.url.clone(),
            place,
        };
        let failed = match found {
            Found::Shared => None,
            Found::Absent => Some(finding(
                "Missing",
                "missing",
                Place::Missing {
                    target: self.target(item),
                    tag,
                },
            )),
            Found::Here(element, path)
                if with_value && element_state(element) != ValueState::Present =>
            {
                Some(finding("Empty", "empty", Place::Element(path.clone())))
            }
            Found::Here(..) => None,
        };
        let outcome = match check {
            CheckKind::Type1C | CheckKind::Type2C => {
                match standard::condition_rule(&location.row.xml_id) {
                    None => Outcome::NotChecked {
                        reason: NO_CODED_RULE,
                    },
                    Some(condition) => {
                        let scope: Vec<&dyn AttributeTree> =
                            scope.iter().map(|t| *t as &dyn AttributeTree).collect();
                        match condition.holds(&scope) {
                            None => Outcome::NotChecked {
                                reason: condition.reason.as_str(),
                            },
                            Some(false) => Outcome::Passed,
                            Some(true) => {
                                failed.map_or(Outcome::Passed, |f| Outcome::Failed(vec![f]))
                            }
                        }
                    }
                }
            }
            _ => failed.map_or(Outcome::Passed, |f| Outcome::Failed(vec![f])),
        };
        self.out.push(RuleResult {
            file: self.open.id,
            rule,
            attribute: tag,
            outcome,
        });
    }

    /// Where an attribute missing at `item` would be added.
    fn target(&self, item: &Option<NodePath>) -> AddTarget {
        missing_target(self.workspace, self.open, item, self.charset, self.order)
    }

    /// The `vr`, `vm` and `enumerated` rules of the value of `element`,
    /// at `path`: the first two decided by `row`, the last by `enumerated`,
    /// the first row with enumerated values.
    fn values(
        &mut self,
        (iod, _): &(&'static Iod, Location<'static>),
        enumerated: Option<&(&'static Iod, Location<'static>)>,
        tag: u32,
        tags: &[u32],
        element: &Element,
        path: &NodePath,
    ) {
        let Some(vr) = element.vr.as_str() else {
            return;
        };
        if !has_text_form(vr) {
            return;
        }
        let Some(text) = element_text(element, self.charset, self.order) else {
            return;
        };
        let values = split(vr, &text);
        let table = iod.module_table.as_str();
        let name = attribute_name(tag);
        let defined = Defined {
            table,
            within: format!("the {}", module_name(iod)),
            table_text: format!("PS3.3 Table {table}"),
            link: table_link(standard::pin(), table),
        };
        let dictionary_vm = self.checker.vr_and_vm(
            self.open.id,
            &defined,
            (tag, tags),
            vr,
            &text,
            path,
            (false, self.charset),
            self.out,
        );

        // Enumerated values.
        if let Some((iod, location)) = enumerated {
            let table = iod.module_table.as_str();
            let terms = self.checker.terms(location);
            let module = module_name(iod);
            let link = table_link(standard::pin(), table);
            let rule = self
                .checker
                .rule(RuleId::new(CheckKind::Enumerated, table, tags), |id| Rule {
                    id,
                    origin: Origin::Dicom,
                    check: CheckKind::Enumerated,
                    summary: format!("{name}, Enumerated Values"),
                    text: format!(
                        "each value of {name} in the {module} must be one of its Enumerated Values"
                    ),
                    section: link.label,
                    url: link.url,
                });
            // A list for no value in particular, of an attribute that takes
            // several: the bundled data has lost which values it is for, as
            // for Image Type's Value 1 and Value 2.
            let several = dictionary_vm
                .as_deref()
                .and_then(Vm::parse)
                .is_some_and(|vm| vm.max != Some(1));
            let unplaced = terms
                .iter()
                .filter(|t| t.kind == ValueKind::Enumerated)
                .all(|t| t.position == 0);
            let outcome = match term_check(&values, &terms) {
                _ if several && unplaced => Outcome::NotChecked {
                    reason: NO_VALUE_POSITIONS,
                },
                Some(check) if check.breaks_enumeration() => {
                    let wrong: Vec<String> = check
                        .results
                        .iter()
                        .filter(|r| r.kind == ValueKind::Enumerated && !r.listed)
                        .map(|r| not_enumerated(r, values.len(), &terms))
                        .collect();
                    Outcome::Failed(vec![Finding {
                        rule: rule.id.clone(),
                        label: "Not enumerated".to_owned(),
                        message: message(
                            &wrong.join("; "),
                            &rule.text,
                            &dicom_source(&rule.section),
                        ),
                        citation: rule.section.clone(),
                        url: rule.url.clone(),
                        place: Place::Element(path.clone()),
                    }])
                }
                _ => Outcome::Passed,
            };
            self.out.push(RuleResult {
                file: self.open.id,
                rule,
                attribute: tag,
                outcome,
            });
        }
    }
}

/// What is wrong with one value that is not an Enumerated Value, among
/// `count` values, and the values allowed in its place: *"X" is not an
/// Enumerated Value; the values allowed are M, F and O*, or with several
/// values *value 2 of 3, "X", is not …*.
fn not_enumerated(result: &TermResult, count: usize, terms: &[Term]) -> String {
    let allowed: Vec<String> = terms
        .iter()
        .filter(|t| t.kind == ValueKind::Enumerated)
        .filter(|t| t.position == 0 || t.position == result.number)
        .fold(Vec::new(), |mut allowed, t| {
            if !allowed.contains(&t.value) {
                allowed.push(t.value.clone());
            }
            allowed
        });
    let value = if count > 1 {
        format!("value {} of {count}, \"{}\",", result.number, result.value)
    } else {
        format!("\"{}\"", result.value)
    };
    match allowed.as_slice() {
        [only] => format!("{value} is not an Enumerated Value; the one value allowed is {only}"),
        _ => format!(
            "{value} is not an Enumerated Value; the values allowed are {}",
            allowed_text(&allowed)
        ),
    }
}

/// Where an attribute `open` lacks at `item` (the top level for `None`)
/// would be added.
fn missing_target(
    workspace: &Workspace,
    open: &OpenFile,
    item: &Option<NodePath>,
    charset: &SpecificCharacterSet,
    order: ByteOrder,
) -> AddTarget {
    let file = &open.file;
    workspace
        .add_target(open.id, item.as_ref())
        .unwrap_or_else(|_| AddTarget {
            file: open.id,
            item: item.clone(),
            steps: item
                .as_ref()
                .and_then(|item| item.item_steps(file))
                .unwrap_or_default(),
            charset: charset.clone(),
            order,
            explicit_vr: file.transfer_syntax.explicit_vr,
            text: String::new(),
        })
}

/// How many values `vm` allows, in words: *1 value*, *1 to 3 values*, *1
/// or more values*, *a multiple of 2 values*.
fn vm_words(vm: &Vm) -> String {
    match (vm.fixed(), vm.max) {
        (Some(1), _) => "1 value".to_owned(),
        (Some(n), _) => format!("{n} values"),
        (None, _) if vm.step > 1 => format!("a multiple of {} values", vm.step),
        (None, Some(max)) => format!("{} to {max} values", vm.min),
        (None, None) => format!("{} or more values", vm.min),
    }
}

/// The links of a rule's source, for the UI.
impl Rule {
    /// The source as a link: *PS3.3 2026c · Table C.7-5a*.
    pub fn link(&self) -> Link {
        Link {
            label: self.section.clone(),
            url: self.url.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandKind, Edit, Source};
    use crate::open::{LoadBatch, Loaded};
    use crate::workspace::Location;
    use sigiledit_dicom::{DicomFile, ElementPath, Length, LoadMode, parse_bytes};

    const MODALITY: u32 = 0x0008_0060;
    const REFERRING_PHYSICIAN: u32 = 0x0008_0090;
    const STUDY_DATE: u32 = 0x0008_0020;
    const STUDY_TIME: u32 = 0x0008_0030;
    const PATIENTS_SEX: u32 = 0x0010_0040;
    const BEAMS: u32 = 0x300A_00B0;
    const CONTROL_POINTS: u32 = 0x300A_0111;
    const GANTRY_ANGLE: u32 = 0x300A_011E;
    const FINAL_WEIGHT: u32 = 0x300A_010E;
    const CUMULATIVE_WEIGHT: u32 = 0x300A_0134;

    /// The corpus's files, parsed header-first as the app opens them.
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

    const PLAN: FileId = FileId(0);

    /// The plan, changed by `change`, with the structure set it refers to.
    fn plan_with(change: impl FnOnce(&mut DicomFile)) -> Workspace {
        let mut plan = corpus_file("good/rtplan.dcm");
        change(&mut plan);
        workspace(vec![plan, corpus_file("good/rtstruct.dcm")])
    }

    fn findings(results: &Results, file: FileId) -> Vec<&Finding> {
        results
            .findings()
            .filter(|(f, _)| *f == file)
            .map(|(_, finding)| finding)
            .collect()
    }

    /// The one finding of the plan: its check and label.
    fn one(workspace: &Workspace) -> Finding {
        let results = check(workspace, &CheckOptions::default());
        let found = findings(&results, PLAN);
        assert_eq!(found.len(), 1, "{found:#?}");
        found[0].clone()
    }

    fn check_of(finding: &Finding) -> &str {
        finding.rule.as_str().split(':').nth(1).unwrap()
    }

    fn set(file: &mut DicomFile, tag: u32, text: &[u8]) {
        let element = file
            .body
            .elements
            .iter_mut()
            .find(|e| e.tag == tag)
            .unwrap();
        element.value = Value::Bytes(text.to_vec());
        element.length = Length::Defined(text.len() as u32);
    }

    fn items(element: &mut Element) -> &mut Vec<sigiledit_dicom::Item> {
        match &mut element.value {
            Value::Sequence(sequence) => &mut sequence.items,
            _ => panic!("a sequence"),
        }
    }

    fn beams(file: &mut DicomFile) -> &mut Vec<sigiledit_dicom::Item> {
        items(
            file.body
                .elements
                .iter_mut()
                .find(|e| e.tag == BEAMS)
                .unwrap(),
        )
    }

    fn element_tag(place: &Place) -> u32 {
        match place {
            Place::Element(path) => path.levels.last().unwrap().tag,
            Place::Missing { tag, .. } => *tag,
        }
    }

    // @req-13.0 @unit: the known-good plan, with its structure set, breaks
    // no rule.
    #[test]
    fn the_good_plan_passes_every_check() {
        let workspace = plan_with(|_| {});
        let results = check(&workspace, &CheckOptions::default());
        assert!(findings(&results, PLAN).is_empty());
        // Each kind of check was made, and passed, on it.
        for kind in [
            CheckKind::Type1,
            CheckKind::Type2,
            CheckKind::Type1C,
            CheckKind::Vr,
            CheckKind::Vm,
            CheckKind::Enumerated,
            CheckKind::Reference,
            CheckKind::Charset,
        ] {
            assert!(
                results
                    .of_file(PLAN)
                    .any(|r| r.rule.check == kind && r.outcome == Outcome::Passed),
                "{kind:?}"
            );
        }
        assert_eq!(results.revision(), workspace.revision());
    }

    // @req-13.0 @req-8.1 @unit: each fault of 13.0 gives its one finding,
    // on the tag concerned.
    #[test]
    fn each_fault_gives_one_finding_on_its_tag() {
        type Change = Box<dyn FnOnce(&mut DicomFile)>;
        let cases: Vec<(&str, &str, u32, Change)> = vec![
            (
                "type1",
                "Missing",
                MODALITY,
                Box::new(|f: &mut DicomFile| f.body.elements.retain(|e| e.tag != MODALITY)),
            ),
            (
                "type1",
                "Empty",
                MODALITY,
                Box::new(|f: &mut DicomFile| set(f, MODALITY, b"")),
            ),
            (
                "type2",
                "Missing",
                REFERRING_PHYSICIAN,
                Box::new(|f: &mut DicomFile| {
                    f.body.elements.retain(|e| e.tag != REFERRING_PHYSICIAN)
                }),
            ),
            (
                "type1c",
                "Missing",
                FINAL_WEIGHT,
                Box::new(|f: &mut DicomFile| {
                    beams(f)[0]
                        .data_set
                        .elements
                        .retain(|e| e.tag != FINAL_WEIGHT)
                }),
            ),
            (
                "vr",
                "VR",
                STUDY_DATE,
                Box::new(|f: &mut DicomFile| set(f, STUDY_DATE, b"2026-01-01")),
            ),
            (
                "vm",
                "VM",
                STUDY_TIME,
                Box::new(|f: &mut DicomFile| set(f, STUDY_TIME, b"120000\\130000 ")),
            ),
            (
                "enumerated",
                "Not enumerated",
                PATIENTS_SEX,
                Box::new(|f: &mut DicomFile| set(f, PATIENTS_SEX, b"X ")),
            ),
            (
                "charset",
                "Unknown term",
                0x0008_0005,
                Box::new(|f: &mut DicomFile| set(f, 0x0008_0005, b"ISO_IR 999")),
            ),
        ];
        for (check, label, tag, change) in cases {
            let finding = one(&plan_with(change));
            assert_eq!(
                (
                    check_of(&finding),
                    finding.label.as_str(),
                    element_tag(&finding.place)
                ),
                (check, label, tag),
                "{}",
                finding.message
            );
            let part = if check == "vr" { "PS3.5" } else { "PS3.3" };
            assert!(
                finding.citation.starts_with(&format!("{part} 2026c · ")),
                "{}",
                finding.citation
            );
        }
    }

    /// The rule of `finding` in `results`.
    fn rule_of<'r>(results: &'r Results, finding: &Finding) -> &'r Rule {
        &results
            .all()
            .find(|r| r.rule.id == finding.rule)
            .expect("the finding's rule")
            .rule
    }

    /// Asserts that `finding`'s message is `problem`, then its rule's text,
    /// then the source it cites, in that order.
    fn assert_problem_rule_source(results: &Results, finding: &Finding, problem: &str) {
        let rule = rule_of(results, finding);
        let expected = format!(
            "{problem}. {}. DICOM {}.",
            capitalized(&rule.text),
            finding.citation
        );
        assert_eq!(finding.message, expected);
    }

    // @req-13.0 @unit: every DICOM finding's message says what is wrong,
    // then the rule, then the source; a VR finding cites PS3.5 and names
    // the PS3.3 table in its rule.
    #[test]
    fn each_finding_says_what_is_wrong_then_the_rule_then_the_source() {
        type Change = Box<dyn FnOnce(&mut DicomFile)>;
        let cases: Vec<(&str, Change, &str)> = vec![
            (
                "Missing",
                Box::new(|f: &mut DicomFile| f.body.elements.retain(|e| e.tag != MODALITY)),
                "Modality is missing",
            ),
            (
                "Empty",
                Box::new(|f: &mut DicomFile| set(f, MODALITY, b"")),
                "Modality is empty",
            ),
            (
                "Missing",
                Box::new(|f: &mut DicomFile| {
                    f.body.elements.retain(|e| e.tag != REFERRING_PHYSICIAN)
                }),
                "Referring Physician's Name is missing",
            ),
            (
                "Missing",
                Box::new(|f: &mut DicomFile| {
                    beams(f)[0]
                        .data_set
                        .elements
                        .retain(|e| e.tag != FINAL_WEIGHT)
                }),
                "Final Cumulative Meterset Weight is missing",
            ),
            (
                "Empty",
                Box::new(|f: &mut DicomFile| {
                    let weight = beams(f)[0]
                        .data_set
                        .elements
                        .iter_mut()
                        .find(|e| e.tag == FINAL_WEIGHT)
                        .unwrap();
                    weight.value = Value::Bytes(Vec::new());
                    weight.length = Length::Defined(0);
                }),
                "Final Cumulative Meterset Weight is empty",
            ),
            (
                "VR",
                Box::new(|f: &mut DicomFile| set(f, STUDY_DATE, b"20260431")),
                "\"20260431\" is not a real date: day 31 of April is out of range, \
                 as April has 30 days",
            ),
            (
                "VM",
                Box::new(|f: &mut DicomFile| set(f, STUDY_TIME, b"120000\\130000 ")),
                "Study Time has 2 values",
            ),
            (
                "Not enumerated",
                Box::new(|f: &mut DicomFile| set(f, PATIENTS_SEX, b"X ")),
                "\"X\" is not an Enumerated Value; the values allowed are M, F and O",
            ),
            (
                "Unknown term",
                Box::new(|f: &mut DicomFile| set(f, 0x0008_0005, b"ISO_IR 999")),
                "Specific Character Set holds ISO_IR 999, which is not one of its Defined Terms",
            ),
        ];
        for (label, change, problem) in cases {
            let workspace = plan_with(change);
            let results = check(&workspace, &CheckOptions::default());
            let found = findings(&results, PLAN);
            assert_eq!(found.len(), 1, "{label}: {found:#?}");
            let finding = found[0];
            assert_eq!(finding.label, label);
            assert_problem_rule_source(&results, finding, problem);
        }
        // The plan's structure set is not open: a broken reference.
        let workspace = workspace(vec![corpus_file("good/rtplan.dcm")]);
        let results = check(&workspace, &CheckOptions::default());
        let finding = findings(&results, PLAN)[0];
        assert_eq!(finding.label, "Broken reference");
        let uid = &ReferenceIndex::build(&workspace).broken(&workspace)[0].missing[0].uid;
        assert_problem_rule_source(
            &results,
            finding,
            &format!(
                "Referenced SOP Instance UID refers to the SOP Instance UID {uid}, \
                 which no open file has"
            ),
        );
    }

    /// The SOP Instance UID of the CT file the work item started from: four
    /// components with a leading zero.
    const LEADING_ZEROS: &str = "1.3.6.1.4.1.25111.0023.20160219.144712.00.1.00.0001";
    const SOP_INSTANCE_UID: u32 = 0x0008_0018;
    const MEDIA_STORAGE_SOP_INSTANCE_UID: u32 = 0x0002_0003;

    // @req-13.0 @unit: a malformed SOP Instance UID names each component
    // with a leading zero and cites PS3.5 9.1, with the SOP Common Module's
    // table named in the rule.
    #[test]
    fn a_malformed_uid_names_its_components_and_cites_ps3_5() {
        let workspace = plan_with(|f| set(f, SOP_INSTANCE_UID, LEADING_ZEROS.as_bytes()));
        let results = check(&workspace, &CheckOptions::default());
        let finding = *findings(&results, PLAN)
            .iter()
            .find(|f| f.label == "VR")
            .expect("the VR finding");
        assert_eq!(element_tag(&finding.place), SOP_INSTANCE_UID);
        assert_problem_rule_source(
            &results,
            finding,
            &format!(
                "\"{LEADING_ZEROS}\" is a malformed UID: components 0023, 00, 00 and 0001 \
                 start with 0, and a component may start with 0 only if it is the single digit 0"
            ),
        );
        assert_eq!(finding.citation, "PS3.5 2026c · 9.1");
        assert!(
            finding.url.ends_with("/output/html/part05.html#sect_9.1"),
            "{}",
            finding.url
        );
        let rule = rule_of(&results, finding);
        assert_eq!(
            rule.text,
            "each value of SOP Instance UID in the SOP Common Module (PS3.3 Table C.12-1) \
             must be a valid UI (Unique Identifier (UID))"
        );
        assert_eq!(
            (rule.section.as_str(), rule.url.as_str()),
            (finding.citation.as_str(), finding.url.as_str())
        );
        assert_eq!(rule.id.as_str(), "dicom:vr:C.12-1|(0008,0018)");
    }

    // @req-13.0 @unit: a VR finding of any other VR cites Table 6.2-1,
    // and a person name's component groups section 6.2.1.
    #[test]
    fn other_vr_findings_cite_table_6_2_1_or_section_6_2_1() {
        let finding = one(&plan_with(|f| set(f, STUDY_DATE, b"2026-01-01")));
        assert_eq!(finding.citation, "PS3.5 2026c · 6.2, Table 6.2-1");
        assert!(
            finding.url.ends_with("part05.html#table_6.2-1"),
            "{}",
            finding.url
        );
        assert!(
            finding
                .message
                .ends_with(". DICOM PS3.5 2026c · 6.2, Table 6.2-1.")
        );
        let finding = one(&plan_with(|f| set(f, REFERRING_PHYSICIAN, b"A=B=C=D ")));
        assert_eq!(finding.label, "VR");
        assert_eq!(finding.citation, "PS3.5 2026c · 6.2.1");
        assert!(
            finding.url.ends_with("part05.html#sect_6.2.1"),
            "{}",
            finding.url
        );
    }

    // @req-13.0 @unit: a value that breaks its VR and holds a character the
    // file's Specific Character Set cannot encode gets one finding naming
    // both, citing the VR's section; either alone gives one finding as
    // before.
    #[test]
    fn a_vr_fault_keeps_the_character_set_reason_beside_it() {
        // Without (0008,0005), the default repertoire, which cannot hold é.
        let name = |text: &'static str| {
            plan_with(move |f| {
                f.body.elements.retain(|e| e.tag != SPECIFIC_CHARACTER_SET);
                set(f, REFERRING_PHYSICIAN, text.as_bytes());
            })
        };
        let charset = "This file's character set is the default repertoire (ASCII), \
                       which can't store é";
        let groups = "has 4 component groups, more than the three a name may have, \
                      separated by \"=\"";

        // Both: one finding, the VR's problem then the character set's,
        // citing the VR's section.
        let workspace = name("A=B=C=Dé ");
        let results = check(&workspace, &CheckOptions::default());
        let found = findings(&results, PLAN);
        assert_eq!(found.len(), 1, "{found:#?}");
        let both = found[0];
        assert_eq!(both.label, "VR");
        assert_eq!(element_tag(&both.place), REFERRING_PHYSICIAN);
        assert_eq!(both.citation, "PS3.5 2026c · 6.2.1");
        assert_problem_rule_source(&results, both, &format!("\"A=B=C=Dé\" {groups}. {charset}"));

        // The VR's fault alone, as before.
        let workspace = name("A=B=C=D ");
        let results = check(&workspace, &CheckOptions::default());
        let vr = one(&workspace);
        assert_eq!(vr.citation, "PS3.5 2026c · 6.2.1");
        assert_problem_rule_source(&results, &vr, &format!("\"A=B=C=D\" {groups}"));

        // The character set's alone, as before: cited to 6.2.
        let workspace = name("Dé^A ");
        let results = check(&workspace, &CheckOptions::default());
        let unencodable = one(&workspace);
        assert_eq!(unencodable.label, "VR");
        assert_eq!(unencodable.citation, "PS3.5 2026c · 6.2, Table 6.2-1");
        assert_problem_rule_source(&results, &unencodable, charset);

        // In the File Meta Information too, which holds only the default
        // repertoire.
        let workspace = plan_with(|f| {
            set_meta(
                f,
                IMPLEMENTATION_VERSION_NAME,
                "VERSION-NAME-ABCDé ".as_bytes(),
            )
        });
        let results = check(&workspace, &CheckOptions::default());
        let path = meta_path(&workspace, IMPLEMENTATION_VERSION_NAME);
        let at = results.findings_at(PLAN, &path);
        assert_eq!(at.len(), 1, "{at:#?}");
        let problem = at[0].message.split(". ").take(2).collect::<Vec<_>>();
        assert!(
            problem[0].starts_with("\"VERSION-NAME-ABCDé\" is "),
            "{problem:?}"
        );
        assert_eq!(
            problem[1],
            "File Meta Information holds only the default repertoire (ASCII), which can't store é"
        );
    }

    const IMPLEMENTATION_VERSION_NAME: u32 = 0x0002_0013;

    /// Sets the File Meta Information's `tag` to `text`.
    fn set_meta(file: &mut DicomFile, tag: u32, text: &[u8]) {
        let element = file
            .meta
            .elements
            .iter_mut()
            .find(|e| e.tag == tag)
            .unwrap();
        element.value = Value::Bytes(text.to_vec());
        element.length = Length::Defined(text.len() as u32);
    }

    /// The path of the File Meta Information's `tag` in the plan.
    fn meta_path(workspace: &Workspace, tag: u32) -> NodePath {
        let meta = &workspace.get(PLAN).unwrap().file.meta;
        let index = meta.elements.iter().position(|e| e.tag == tag).unwrap();
        NodePath::top(Part::Meta, index, tag)
    }

    // @req-13.0 @unit: a malformed Media Storage SOP Instance UID gets the
    // same VR warning as the SOP Instance UID beside it, at its File Meta
    // Information element, defined by PS3.10 Table 7.1-1.
    #[test]
    fn a_malformed_media_storage_sop_instance_uid_is_found_in_the_file_meta_information() {
        let workspace = plan_with(|f| {
            set(f, SOP_INSTANCE_UID, LEADING_ZEROS.as_bytes());
            set_meta(f, MEDIA_STORAGE_SOP_INSTANCE_UID, LEADING_ZEROS.as_bytes());
        });
        let results = check(&workspace, &CheckOptions::default());
        let path = meta_path(&workspace, MEDIA_STORAGE_SOP_INSTANCE_UID);
        let at = results.findings_at(PLAN, &path);
        assert_eq!(at.len(), 1, "{at:#?}");
        let meta = at[0];
        assert_eq!(meta.label, "VR");
        assert_eq!(meta.place, Place::Element(path.clone()));
        assert_eq!(meta.citation, "PS3.5 2026c · 9.1");
        let rule = rule_of(&results, meta);
        assert_eq!(rule.id.as_str(), "dicom:vr:7.1-1|(0002,0003)");
        assert_eq!(
            rule.text,
            "each value of Media Storage SOP Instance UID in the File Meta Information \
             (PS3.10 Table 7.1-1) must be a valid UI (Unique Identifier (UID))"
        );
        // The same problem as the body's SOP Instance UID.
        let body = *findings(&results, PLAN)
            .iter()
            .find(|f| element_tag(&f.place) == SOP_INSTANCE_UID)
            .expect("the body's finding");
        let problem = |f: &Finding| f.message.split(". ").next().unwrap().to_owned();
        assert_eq!(problem(meta), problem(body));
        assert!(problem(meta).contains("components 0023, 00, 00 and 0001 start with 0"));
        // Counted with the body's, and in no sequence.
        assert_eq!(results.file_issue_count(PLAN), 2);
        // The VM rule cites PS3.10 Table 7.1-1.
        let vm = results
            .of_file(PLAN)
            .find(|r| {
                r.rule.check == CheckKind::Vm && r.attribute == MEDIA_STORAGE_SOP_INSTANCE_UID
            })
            .expect("the VM rule");
        assert_eq!(vm.outcome, Outcome::Passed);
        assert_eq!(vm.rule.section, "PS3.10 2026c · Table 7.1-1");
        assert!(
            vm.rule.url.ends_with("part10.html#table_7.1-1"),
            "{}",
            vm.rule.url
        );
        // Like the body's VR finding, it has no fix.
        assert_eq!(fix_for(&workspace, PLAN, meta), None);
        assert_eq!(fix_for(&workspace, PLAN, body), None);
        // The report has its row, failed, and Go to tag lands on it.
        let rows = report::rows(&results, &workspace, &[PLAN]);
        let row = rows
            .iter()
            .find(|row| {
                row.attribute == MEDIA_STORAGE_SOP_INSTANCE_UID && row.rule.check == CheckKind::Vr
            })
            .expect("the report row");
        assert_eq!(row.verdict, Verdict::Failed);
        assert_eq!(row.target(&workspace), Some(path.clone()));
        // A rule it passes lands on its element too.
        let vm = rows
            .iter()
            .find(|row| {
                row.attribute == MEDIA_STORAGE_SOP_INSTANCE_UID && row.rule.check == CheckKind::Vm
            })
            .expect("the VM row");
        assert_eq!(vm.verdict, Verdict::Passed);
        assert_eq!(vm.target(&workspace), Some(path));
    }

    // @req-13.0 @unit: a valid File Meta Information passes its VR and VM
    // rules, and gets no Type, enumerated or reference rule.
    #[test]
    fn a_valid_file_meta_information_passes_and_gets_only_vr_and_vm_rules() {
        let workspace = plan_with(|_| {});
        let results = check(&workspace, &CheckOptions::default());
        let meta: Vec<&RuleResult> = results
            .of_file(PLAN)
            .filter(|r| r.attribute >> 16 == 0x0002)
            .collect();
        assert!(meta.iter().any(
            |r| r.attribute == MEDIA_STORAGE_SOP_INSTANCE_UID && r.rule.check == CheckKind::Vr
        ));
        assert!(
            meta.iter().all(|r| r.outcome == Outcome::Passed),
            "{meta:#?}"
        );
        assert!(
            meta.iter()
                .all(|r| matches!(r.rule.check, CheckKind::Vr | CheckKind::Vm))
        );
        assert!(
            meta.iter()
                .all(|r| r.rule.id.as_str().contains(":7.1-1|(0002,"))
        );
        // A VM fault of the File Meta Information is found too.
        let workspace = plan_with(|f| set_meta(f, 0x0002_0002, b"1.2.3\\1.2.4"));
        let finding = one(&workspace);
        assert_eq!(finding.label, "VM");
        assert_eq!(
            finding.place,
            Place::Element(meta_path(&workspace, 0x0002_0002))
        );
        assert_eq!(finding.citation, "PS3.10 2026c · Table 7.1-1");
        assert!(
            finding
                .message
                .starts_with("Media Storage SOP Class UID has 2 values. "),
            "{}",
            finding.message
        );
    }

    // @req-13.0 @unit: a value that is not an Enumerated Value names the
    // values allowed for its position, all of them or the first several
    // and a count.
    #[test]
    fn not_enumerated_names_the_values_allowed() {
        let term = |value: &str, position: u32| Term {
            value: value.to_owned(),
            kind: ValueKind::Enumerated,
            position,
        };
        let result = |value: &str, number: u32| TermResult {
            value: value.to_owned(),
            kind: ValueKind::Enumerated,
            listed: false,
            number,
        };
        let terms = [term("M", 0), term("F", 0), term("O", 0)];
        assert_eq!(
            not_enumerated(&result("X", 1), 1, &terms),
            "\"X\" is not an Enumerated Value; the values allowed are M, F and O"
        );
        let placed = [term("A", 1), term("B", 2), term("C", 2)];
        assert_eq!(
            not_enumerated(&result("X", 2), 3, &placed),
            "value 2 of 3, \"X\", is not an Enumerated Value; the values allowed are B and C"
        );
        assert_eq!(
            not_enumerated(&result("X", 1), 3, &placed),
            "value 1 of 3, \"X\", is not an Enumerated Value; the one value allowed is A"
        );
        let many: Vec<Term> = (1..=12).map(|n| term(&format!("T{n}"), 0)).collect();
        assert_eq!(
            not_enumerated(&result("X", 1), 1, &many),
            "\"X\" is not an Enumerated Value; the values allowed are \
             T1, T2, T3, T4, T5, T6, T7, T8 and 4 more (12 in all)"
        );
        let eight: Vec<String> = (1..=8).map(|n| format!("T{n}")).collect();
        assert_eq!(allowed_text(&eight), "T1, T2, T3, T4, T5, T6, T7 and T8");
    }

    // @req-8.1 @unit: a missing Type 1 names the attribute and its module,
    // and its place is one *Add missing attributes* lists it at.
    #[test]
    fn a_missing_attribute_names_its_module_and_can_be_added_there() {
        let workspace = plan_with(|f| {
            f.body
                .elements
                .retain(|e| e.tag != MODALITY && e.tag != REFERRING_PHYSICIAN)
        });
        let results = check(&workspace, &CheckOptions::default());
        let missing = results.missing_in(PLAN);
        assert_eq!(missing.len(), 2);
        let modality = missing
            .iter()
            .find(|f| element_tag(&f.place) == MODALITY)
            .unwrap();
        assert!(
            modality
                .message
                .contains("Modality is Type 1 in the RT Series Module"),
            "{}",
            modality.message
        );
        assert!(
            modality.message.starts_with("Modality is missing. "),
            "{}",
            modality.message
        );
        assert!(modality.rule.as_str().starts_with("dicom:type1:"));
        assert!(modality.rule.as_str().ends_with("|(0008,0060)"));
        for finding in missing {
            let Place::Missing { target, tag } = &finding.place else {
                panic!("a missing place");
            };
            assert_eq!(target.file, PLAN);
            let list = workspace.missing_attributes(target).unwrap();
            assert!(list.get(*tag).is_some(), "{tag:08X}");
        }
    }

    // @req-13.0 @unit: rule ids name the check, the table and the tags.
    #[test]
    fn rule_ids_name_the_check_the_table_and_the_path() {
        assert_eq!(
            RuleId::new(CheckKind::Type1, "C.7-5a", &[MODALITY]).as_str(),
            "dicom:type1:C.7-5a|(0008,0060)"
        );
        assert_eq!(
            RuleId::new(CheckKind::Type1C, "C.8-50", &[BEAMS, FINAL_WEIGHT]).to_string(),
            "dicom:type1c:C.8-50|(300A,00B0)/(300A,010E)"
        );
        // Each result's rule is the one its id names, once per place.
        let workspace = plan_with(|_| {});
        let results = check(&workspace, &CheckOptions::default());
        let ids: Vec<&str> = results.of_file(PLAN).map(|r| r.rule.id.as_str()).collect();
        assert!(ids.iter().all(|id| id.starts_with("dicom:")));
        assert!(ids.contains(&"dicom:type1c:C.8-50|(300A,00B0)/(300A,010E)"));
    }

    // @req-13.0 @unit: a 1C whose condition does not hold passes, missing.
    #[test]
    fn a_1c_whose_condition_does_not_hold_passes() {
        let workspace = plan_with(|f| {
            for beam in beams(f).iter_mut() {
                beam.data_set.elements.retain(|e| e.tag != FINAL_WEIGHT);
                let points = beam
                    .data_set
                    .elements
                    .iter_mut()
                    .find(|e| e.tag == CONTROL_POINTS)
                    .unwrap();
                for point in items(points) {
                    point
                        .data_set
                        .elements
                        .retain(|e| e.tag != CUMULATIVE_WEIGHT);
                }
            }
        });
        let results = check(&workspace, &CheckOptions::default());
        let final_weight: Vec<&RuleResult> = results
            .of_file(PLAN)
            .filter(|r| r.rule.check == CheckKind::Type1C && r.attribute == FINAL_WEIGHT)
            .collect();
        assert_eq!(final_weight.len(), 2, "one per beam");
        assert!(final_weight.iter().all(|r| r.outcome == Outcome::Passed));
    }

    // @req-13.0 @unit: a 1C whose rule is not checkable raises no warning,
    // and is never counted as met.
    #[test]
    fn a_rule_that_is_not_checkable_is_not_checked_and_never_warns() {
        let workspace = plan_with(|f| {
            let points = beams(f)[0]
                .data_set
                .elements
                .iter_mut()
                .find(|e| e.tag == CONTROL_POINTS)
                .unwrap();
            items(points)[0]
                .data_set
                .elements
                .retain(|e| e.tag != GANTRY_ANGLE);
        });
        let results = check(&workspace, &CheckOptions::default());
        assert!(findings(&results, PLAN).is_empty());
        let gantry: Vec<&RuleResult> = results
            .of_file(PLAN)
            .filter(|r| r.attribute == GANTRY_ANGLE && r.rule.check == CheckKind::Type1C)
            .collect();
        assert!(!gantry.is_empty());
        for result in gantry {
            let Outcome::NotChecked { reason } = result.outcome else {
                panic!("{:?}", result.outcome);
            };
            assert!(!reason.is_empty());
            assert!(result.findings().is_empty());
        }
    }

    // @req-13.0 @unit: a 1C or 2C attribute with no coded rule is not
    // checked either.
    #[test]
    fn an_attribute_with_no_coded_rule_is_not_checked() {
        // The REG IOD is outside the hand-coded rules.
        let workspace = workspace(vec![corpus_file("good/reg.dcm")]);
        let results = check(&workspace, &CheckOptions::default());
        let unruled: Vec<&RuleResult> = results
            .all()
            .filter(|r| {
                r.outcome
                    == Outcome::NotChecked {
                        reason: NO_CODED_RULE,
                    }
            })
            .collect();
        assert!(!unruled.is_empty());
        assert!(
            unruled
                .iter()
                .all(|r| matches!(r.rule.check, CheckKind::Type1C | CheckKind::Type2C))
        );
        assert_eq!(results.findings().count(), 0);
    }

    // @req-13.0 @unit: a sequence with no items gives no place below it.
    #[test]
    fn a_sequence_with_no_items_gives_no_place() {
        let workspace = plan_with(|f| beams(f).clear());
        let results = check(&workspace, &CheckOptions::default());
        let below: Vec<&str> = results
            .of_file(PLAN)
            .map(|r| r.rule.id.as_str())
            .filter(|id| id.contains("(300A,00B0)/"))
            .collect();
        assert!(below.is_empty(), "{below:?}");
    }

    // @req-13.0 @unit: a tag that several modules define at a place gives
    // one result per check, decided by its strictest Type.
    #[test]
    fn a_tag_in_two_modules_gives_one_finding() {
        // Find a top-level tag that two counted modules of the CT IOD define.
        let file = corpus_file("good/ct-1.dcm");
        let (table, _) = iod_of(&file).unwrap();
        let mut seen: HashMap<u32, Vec<String>> = HashMap::new();
        for (iod, location) in standard::attributes_at(&table, &[]) {
            if !counts(iod, &file, &[]) {
                continue;
            }
            if let Some(tag) = exact_tag(&location.row.tag) {
                seen.entry(tag)
                    .or_default()
                    .push(location.row.attribute_type.clone());
            }
        }
        let (&tag, _) = seen
            .iter()
            .filter(|(tag, types)| {
                types.len() > 1
                    && types.iter().any(|t| t == "1" || t == "2")
                    && file.body.get(**tag).is_some()
                    && **tag >> 16 != 0x0028
            })
            .min_by_key(|(tag, _)| **tag)
            .expect("a tag two modules define");
        let mut broken = file.clone();
        broken.body.elements.retain(|e| e.tag != tag);
        let workspace = workspace(vec![broken]);
        let results = check(&workspace, &CheckOptions::default());
        let presence: Vec<&RuleResult> = results
            .all()
            .filter(|r| {
                r.attribute == tag && matches!(r.rule.check, CheckKind::Type1 | CheckKind::Type2)
            })
            .collect();
        assert_eq!(presence.len(), 1, "{tag:08X}: {presence:#?}");
        let found: Vec<_> = results
            .findings()
            .filter(|(_, f)| element_tag(&f.place) == tag)
            .collect();
        assert_eq!(found.len(), 1, "{tag:08X}");
    }

    // @req-13.0 @unit: references that must resolve are the ones Check
    // References follows, and break as it says.
    #[test]
    fn reference_findings_match_the_broken_reference_check() {
        let workspace = workspace(vec![corpus_file("good/rtplan.dcm")]);
        let results = check(&workspace, &CheckOptions::default());
        let found = findings(&results, PLAN);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].label, "Broken reference");
        let index = ReferenceIndex::build(&workspace);
        let broken = index.broken(&workspace);
        assert_eq!(broken.len(), 1);
        assert!(found[0].message.contains(&broken[0].missing[0].uid));
        let reference = index.references_of(&workspace, PLAN);
        assert_eq!(found[0].place, Place::Element(reference[0].path.clone()));
    }

    // @req-13.0 @unit: a pending fix clears its warning; undo brings it
    // back.
    #[test]
    fn a_pending_fix_clears_its_finding_and_undo_brings_it_back() {
        let mut workspace = plan_with(|f| set(f, STUDY_DATE, b"2026-01-01"));
        assert_eq!(one(&workspace).label, "VR");
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    PLAN,
                    ElementPath::top(STUDY_DATE),
                    "20260101",
                )],
                Source::User,
            )
            .unwrap();
        let results = check(&workspace, &CheckOptions::default());
        assert!(findings(&results, PLAN).is_empty());
        workspace.undo().unwrap();
        assert_eq!(one(&workspace).label, "VR");
    }

    // @req-13.0 @unit: findings are found by place and counted by file.
    #[test]
    fn results_find_and_count_findings() {
        let workspace = plan_with(|f| {
            set(f, STUDY_DATE, b"2026-01-01");
            f.body.elements.retain(|e| e.tag != MODALITY);
        });
        let results = check(&workspace, &CheckOptions::default());
        let plan = &workspace.get(PLAN).unwrap().file;
        let date = plan
            .body
            .elements
            .iter()
            .position(|e| e.tag == STUDY_DATE)
            .unwrap();
        let at = results.findings_at(PLAN, &NodePath::top(Part::Body, date, STUDY_DATE));
        assert_eq!(at.len(), 1);
        assert_eq!(at[0].label, "VR");
        assert!(
            results
                .findings_at(PLAN, &NodePath::top(Part::Body, 0, 0x0008_0005))
                .is_empty()
        );
        assert_eq!(results.missing_in(PLAN).len(), 1);
        assert_eq!(results.file_issue_count(PLAN), 2);
        assert_eq!(results.issue_counts().get(&PLAN), Some(&2));
        // The structure set's references to the CT, which is not open.
        let structures = results.file_issue_count(FileId(1));
        assert!(structures > 0);
        assert!(
            findings(&results, FileId(1))
                .iter()
                .all(|f| f.label == "Broken reference")
        );
        assert_eq!(results.issue_count(&[PLAN, FileId(1)]), 2 + structures);
        assert_eq!(results.file_issue_count(FileId(7)), 0);
        assert_eq!(results.findings().count(), 2 + structures);
    }

    // @req-13.0 @unit: a check that reuses the unchanged files' results
    // finds what a full check finds.
    #[test]
    fn a_cached_check_equals_a_full_check_after_an_edit() {
        let mut workspace = workspace(vec![
            corpus_file("good/rtplan.dcm"),
            corpus_file("good/rtstruct.dcm"),
            corpus_file("good/ct-1.dcm"),
        ]);
        let (_, cache) = check_cached(&workspace, &CheckOptions::default(), &Cache::default());
        // The structure set's SOP Instance UID changes: the plan's
        // reference breaks, though the plan itself did not change.
        workspace
            .apply(
                CommandKind::SetValue,
                vec![
                    Edit::set_value(FileId(1), ElementPath::top(STUDY_DATE), "2026-01-01"),
                    Edit::set_value(FileId(1), ElementPath::top(0x0008_0018), "2.25.12345"),
                ],
                Source::User,
            )
            .unwrap();
        let (cached, _) = check_cached(&workspace, &CheckOptions::default(), &cache);
        let full = check(&workspace, &CheckOptions::default());
        let all = |results: &Results| results.all().cloned().collect::<Vec<_>>();
        assert_eq!(all(&cached), all(&full));
        assert_eq!(cached.revision(), full.revision());
        assert_eq!(findings(&full, PLAN).len(), 1, "the broken reference");
        assert!(!findings(&full, FileId(1)).is_empty(), "the bad date");
    }

    // @req-13.0 @unit: Enumerated Values listed for no value in particular,
    // of an attribute that takes several, are not checked.
    #[test]
    fn enumerated_values_for_no_value_of_a_multi_valued_attribute_are_not_checked() {
        let workspace = workspace(vec![corpus_file("good/ct-1.dcm")]);
        let results = check(&workspace, &CheckOptions::default());
        let image_type: Vec<&RuleResult> = results
            .all()
            .filter(|r| r.attribute == 0x0008_0008 && r.rule.check == CheckKind::Enumerated)
            .collect();
        assert!(!image_type.is_empty());
        assert!(image_type.iter().all(|r| r.outcome
            == Outcome::NotChecked {
                reason: NO_VALUE_POSITIONS
            }));
    }

    // @req-13.0 @unit: a functional group macro's attribute may be in the
    // shared item instead of each per-frame item.
    #[test]
    fn a_functional_group_in_the_shared_item_counts_for_every_frame() {
        let workspace = workspace(vec![corpus_file("good/enhanced-mr.dcm")]);
        let results = check(&workspace, &CheckOptions::default());
        assert_eq!(results.findings().count(), 0);
        // Pixel Measures is in the shared item only: each frame passes.
        let pixel_measures: Vec<&RuleResult> = results
            .all()
            .filter(|r| r.attribute == 0x0028_9110 && r.rule.id.as_str().contains("(5200,9230)"))
            .collect();
        assert_eq!(pixel_measures.len(), 2, "one per frame");
        assert!(pixel_measures.iter().all(|r| r.outcome == Outcome::Passed));
    }

    // IHE-RO profile rules (13.1).

    const RT_PLAN_LABEL: u32 = 0x300A_0002;
    const BEAM_NAME: u32 = 0x300A_00C2;
    const CONTENT_DESCRIPTION: u32 = 0x0070_0081;
    const REFERENCED_BEAMS: u32 = 0x300C_0004;
    const FRACTION_GROUPS: u32 = 0x300A_0070;

    fn profiles(profiles: &[Profile]) -> CheckOptions {
        CheckOptions::with_profiles(profiles.iter().copied())
    }

    /// The results of the rule `id` in `file`.
    fn of_rule<'r>(results: &'r Results, file: FileId, id: &str) -> Vec<&'r RuleResult> {
        results
            .of_file(file)
            .filter(|r| r.rule.id.as_str() == id)
            .collect()
    }

    /// The findings of `profile`'s rules in `file`.
    fn profile_findings(results: &Results, file: FileId, profile: Profile) -> Vec<Finding> {
        results
            .of_file(file)
            .filter(|r| r.rule.origin == Origin::Profile(profile))
            .flat_map(|r| r.findings().iter().cloned())
            .collect()
    }

    /// The findings of the rule `id` in `file`.
    fn rule_findings(results: &Results, file: FileId, id: &str) -> Vec<Finding> {
        of_rule(results, file, id)
            .iter()
            .flat_map(|r| r.findings().iter().cloned())
            .collect()
    }

    /// The one failed result of the rule `id` in `file`, with its finding.
    fn failed<'r>(results: &'r Results, file: FileId, id: &str) -> (&'r RuleResult, &'r Finding) {
        let found: Vec<&RuleResult> = of_rule(results, file, id)
            .into_iter()
            .filter(|r| matches!(r.outcome, Outcome::Failed(_)))
            .collect();
        assert_eq!(found.len(), 1, "{id}: {found:#?}");
        assert_eq!(found[0].findings().len(), 1);
        (found[0], &found[0].findings()[0])
    }

    /// The index of the top-level element `tag` of `file` in `workspace`.
    fn top(workspace: &Workspace, file: FileId, tag: u32) -> NodePath {
        let body = &workspace.get(file).unwrap().file.body;
        let index = body.elements.iter().position(|e| e.tag == tag).unwrap();
        NodePath::top(Part::Body, index, tag)
    }

    // @req-13.1 @unit: with no profile selected, the checks are the DICOM
    // checks alone.
    #[test]
    fn with_no_profile_only_the_dicom_rules_are_checked() {
        let workspace = plan_with(|_| {});
        let results = check(&workspace, &CheckOptions::default());
        assert!(results.all().all(|r| r.rule.origin == Origin::Dicom));
        assert!(results.options().profiles.is_empty());
        let with = check(&workspace, &profiles(&Profile::ALL));
        let dicom: Vec<RuleResult> = with
            .all()
            .filter(|r| r.rule.origin == Origin::Dicom)
            .cloned()
            .collect();
        assert_eq!(dicom, results.all().cloned().collect::<Vec<_>>());
        assert!(with.all().any(|r| r.rule.origin != Origin::Dicom));
        assert_eq!(with.options(), &profiles(&Profile::ALL));
        assert_eq!(
            with.options().profile_ids(),
            ["BRTO-II", "MMRO-III", "TPPC"]
        );
    }

    // @req-13.1 @req-13.2 @unit: a BRTO-II rule the plan breaks gives one
    // finding on its tag, citing the profile and its RO TF section; met, it
    // passes.
    #[test]
    fn a_brto_ii_rule_fails_on_its_tag_and_passes_when_met() {
        let id = "BRTO-II:068";
        let options = profiles(&[Profile::BrtoIi]);
        let good = plan_with(|_| {});
        let results = check(&good, &options);
        let passed = of_rule(&results, PLAN, id);
        assert_eq!(passed.len(), 1);
        assert_eq!(passed[0].outcome, Outcome::Passed);

        let broken = plan_with(|f| set(f, RT_PLAN_LABEL, b""));
        let results = check(&broken, &options);
        let (result, finding) = failed(&results, PLAN, id);
        assert_eq!(result.rule.origin, Origin::Profile(Profile::BrtoIi));
        assert_eq!(result.rule.check, CheckKind::Profile);
        assert_eq!(result.attribute, RT_PLAN_LABEL);
        let source = standard::profile_rule(id).unwrap();
        assert_eq!(
            result.rule.section,
            format!("IHE-RO BRTO-II · {} § {}", source.table, source.section)
        );
        assert!(result.rule.url.starts_with(standard::IHE_RO_SOURCE));
        assert_eq!(result.rule.summary, "RT Plan Label is present with a value");
        assert_eq!(finding.label, PROFILE_LABEL);
        assert_eq!(finding.citation, result.rule.section);
        assert!(
            finding
                .message
                .starts_with("Not met: RT Plan Label is present with a value. "),
            "{}",
            finding.message
        );
        assert!(
            finding
                .message
                .ends_with(&format!(". {}.", result.rule.section)),
            "{}",
            finding.message
        );
        assert_eq!(
            finding.place,
            Place::Element(top(&broken, PLAN, RT_PLAN_LABEL))
        );
        assert!(
            results
                .findings_at(PLAN, &top(&broken, PLAN, RT_PLAN_LABEL))
                .iter()
                .any(|f| f.rule.as_str() == id)
        );
    }

    // @req-13.1 @unit: a TPPC rule on an attribute the plan lacks is listed
    // where the attribute would be added, beside the DICOM rule's finding.
    #[test]
    fn a_tppc_rule_on_a_missing_attribute_is_at_its_place() {
        let id = "TPPC:038";
        let broken = plan_with(|f| f.body.elements.retain(|e| e.tag != RT_PLAN_LABEL));
        let results = check(&broken, &profiles(&[Profile::Tppc]));
        let (result, finding) = failed(&results, PLAN, id);
        assert_eq!(result.rule.origin, Origin::Profile(Profile::Tppc));
        assert!(result.rule.section.starts_with("IHE-RO TPPC · RO TF-3 § "));
        let Place::Missing { target, tag } = &finding.place else {
            panic!("{:?}", finding.place);
        };
        assert_eq!((*tag, target.item.clone()), (RT_PLAN_LABEL, None));
        assert!(
            broken
                .missing_attributes(target)
                .unwrap()
                .get(RT_PLAN_LABEL)
                .is_some()
        );
        // The DICOM rule finds it missing too.
        let missing: Vec<&str> = results
            .missing_in(PLAN)
            .iter()
            .filter(|f| element_tag(&f.place) == RT_PLAN_LABEL)
            .map(|f| f.label.as_str())
            .collect();
        assert_eq!(missing, ["Missing", PROFILE_LABEL]);
    }

    // @req-13.1 @unit: an MMRO-III rule checks a Spatial Registration's
    // own attribute, and is not checked on a plan.
    #[test]
    fn an_mmro_iii_rule_fails_on_the_registration_and_not_on_a_plan() {
        let id = "MMRO-III:091";
        let options = profiles(&[Profile::MmroIii]);
        let mut reg = corpus_file("good/reg.dcm");
        set(&mut reg, CONTENT_DESCRIPTION, b"Rigid CT to MR ");
        let good = workspace(vec![reg]);
        let results = check(&good, &options);
        assert_eq!(
            of_rule(&results, FileId(0), id)
                .iter()
                .map(|r| &r.outcome)
                .collect::<Vec<_>>(),
            [&Outcome::Passed]
        );
        let mut reg = corpus_file("good/reg.dcm");
        set(&mut reg, CONTENT_DESCRIPTION, b"");
        let broken = workspace(vec![reg]);
        let results = check(&broken, &options);
        let (result, finding) = failed(&results, FileId(0), id);
        assert_eq!(result.rule.origin, Origin::Profile(Profile::MmroIii));
        assert_eq!(
            finding.place,
            Place::Element(top(&broken, FileId(0), CONTENT_DESCRIPTION))
        );
        // A rule whose IODs leave out the plan gives it no result.
        let plan = check(&plan_with(|_| {}), &options);
        assert!(of_rule(&plan, PLAN, id).is_empty());
    }

    // @req-13.1 @unit: a rule in a sequence is checked in each item.
    #[test]
    fn a_rule_in_a_sequence_is_checked_in_each_item() {
        let id = "TPPC:060";
        let workspace = plan_with(|f| beams(f)[1].data_set.elements.retain(|e| e.tag != BEAM_NAME));
        let results = check(&workspace, &profiles(&[Profile::Tppc]));
        let outcomes: Vec<bool> = of_rule(&results, PLAN, id)
            .iter()
            .map(|r| r.outcome == Outcome::Passed)
            .collect();
        assert_eq!(outcomes, [true, false], "one result per beam");
        let (_, finding) = failed(&results, PLAN, id);
        let Place::Missing { target, tag } = &finding.place else {
            panic!("{:?}", finding.place);
        };
        assert_eq!(*tag, BEAM_NAME);
        let item = target.item.as_ref().unwrap();
        assert_eq!(item.tag_path(), [BEAMS]);
        assert_eq!(item.levels[0].item, Some(1));
        // A sequence with no items reaches no place.
        let none = plan_with(|f| beams(f).clear());
        let results = check(&none, &profiles(&[Profile::Tppc]));
        assert!(of_rule(&results, PLAN, id).is_empty());
    }

    // @req-13.1 @unit: an attribute the IOD does not define where the rule
    // asks for it, such as one the bundled edition has retired, is found on
    // the sequence that holds its item.
    #[test]
    fn an_attribute_the_iod_does_not_define_is_found_on_its_sequence() {
        let id = "TPPC:054";
        let source = standard::profile_rule(id).unwrap();
        let path: Vec<u32> = [FRACTION_GROUPS, REFERENCED_BEAMS, 0x300A_0082].to_vec();
        assert_eq!(source.path.len(), 3);
        assert!(standard::locate("A.20.3-1", &path).is_empty());
        // A fraction group whose one referenced beam lacks it.
        let workspace = plan_with(|f| {
            use crate::tags::path::tests::{sq, text};
            let group = sq(
                FRACTION_GROUPS,
                vec![vec![
                    text(0x300A_0071, b"IS", b"1 "),
                    sq(
                        REFERENCED_BEAMS,
                        vec![vec![text(0x300C_0006, b"IS", b"1 ")]],
                    ),
                ]],
            );
            let at = f
                .body
                .elements
                .iter()
                .position(|e| e.tag > FRACTION_GROUPS)
                .unwrap();
            f.body.elements.insert(at, group);
        });
        let results = check(&workspace, &profiles(&[Profile::Tppc]));
        let failed: Vec<&Finding> = of_rule(&results, PLAN, id)
            .iter()
            .flat_map(|r| r.findings())
            .collect();
        assert_eq!(failed.len(), 1);
        for finding in failed {
            let Place::Element(at) = &finding.place else {
                panic!("{:?}", finding.place);
            };
            assert_eq!(at.tag_path(), [FRACTION_GROUPS, REFERENCED_BEAMS]);
        }
    }

    // @req-13.1 @unit: a rule that is not checkable is not checked, and
    // never warns.
    #[test]
    fn a_profile_rule_that_is_not_checkable_never_warns() {
        let id = "TPPC:001";
        let source = standard::profile_rule(id).unwrap();
        assert_eq!(source.status, standard::ConditionStatus::NotCheckable);
        let results = check(&plan_with(|_| {}), &profiles(&[Profile::Tppc]));
        let found = of_rule(&results, PLAN, id);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].outcome,
            Outcome::NotChecked {
                reason: source.reason.as_str()
            }
        );
        assert!(found[0].findings().is_empty());
    }

    // @req-13.1 @unit: a profile rule's id is the rule data's own.
    #[test]
    fn profile_rule_ids_are_the_rule_datas() {
        assert_eq!(CheckKind::Profile.name(), "profile");
        let results = check(&plan_with(|_| {}), &profiles(&Profile::ALL));
        for result in results.all() {
            if let Origin::Profile(profile) = result.rule.origin {
                let source = standard::profile_rule(result.rule.id.as_str()).unwrap();
                assert_eq!(source.profile, profile);
                assert!(
                    result
                        .rule
                        .id
                        .as_str()
                        .starts_with(&format!("{}:", profile.id()))
                );
            }
        }
        assert!(!of_rule(&results, PLAN, "TPPC:038").is_empty());
        assert!(!of_rule(&results, PLAN, "BRTO-II:068").is_empty());
    }

    // @req-13.1 @unit: switching a profile off drops its results; the
    // DICOM results of an unchanged file are reused, and so are a profile's
    // when it is switched on again.
    #[test]
    fn switching_a_profile_reuses_the_cached_results() {
        let workspace = plan_with(|f| set(f, RT_PLAN_LABEL, b""));
        let both = profiles(&[Profile::BrtoIi, Profile::Tppc]);
        let (results, cache) = check_cached(&workspace, &both, &Cache::default());
        assert_eq!(rule_findings(&results, PLAN, "BRTO-II:068").len(), 1);
        assert_eq!(rule_findings(&results, PLAN, "TPPC:038").len(), 1);

        let tppc = profiles(&[Profile::Tppc]);
        let (fewer, next) = check_cached(&workspace, &tppc, &cache);
        assert!(rule_findings(&fewer, PLAN, "BRTO-II:068").is_empty());
        assert!(profile_findings(&fewer, PLAN, Profile::BrtoIi).is_empty());
        assert!(
            fewer
                .all()
                .all(|r| r.rule.origin != Origin::Profile(Profile::BrtoIi))
        );
        assert_eq!(
            profile_findings(&fewer, PLAN, Profile::Tppc),
            profile_findings(&results, PLAN, Profile::Tppc)
        );
        let full = check(&workspace, &tppc);
        assert_eq!(
            fewer.all().cloned().collect::<Vec<_>>(),
            full.all().cloned().collect::<Vec<_>>()
        );
        // The DICOM results and the profile results are the cached ones.
        let before = &cache.files[&PLAN];
        let after = &next.files[&PLAN];
        assert!(Arc::ptr_eq(&before.own, &after.own));
        assert!(Arc::ptr_eq(
            &before.profiles[&Profile::Tppc],
            &after.profiles[&Profile::Tppc]
        ));
        // BRTO-II's are kept for when it is switched on again.
        assert!(Arc::ptr_eq(
            &before.profiles[&Profile::BrtoIi],
            &after.profiles[&Profile::BrtoIi]
        ));
        let (again, _) = check_cached(&workspace, &both, &next);
        assert_eq!(
            again.all().cloned().collect::<Vec<_>>(),
            results.all().cloned().collect::<Vec<_>>()
        );
        assert_eq!(fewer.revision(), workspace.revision());
    }

    // @req-13.2 @unit: each sequence and item counts the findings below it,
    // at any depth, missing attributes included, and not its own; an
    // element counts none.
    #[test]
    fn a_sequence_and_an_item_count_the_findings_below_them() {
        let workspace = plan_with(|f| {
            let beams = beams(f);
            beams[0].data_set.elements.retain(|e| e.tag != FINAL_WEIGHT);
            let points = beams[0]
                .data_set
                .elements
                .iter_mut()
                .find(|e| e.tag == CONTROL_POINTS)
                .unwrap();
            let angle = items(points)[0]
                .data_set
                .elements
                .iter_mut()
                .find(|e| e.tag == GANTRY_ANGLE)
                .unwrap();
            angle.value = Value::Bytes(b"ab".to_vec());
            angle.length = Length::Defined(2);
        });
        let results = check(&workspace, &CheckOptions::default());
        assert_eq!(findings(&results, PLAN).len(), 2);
        let file = &workspace.get(PLAN).unwrap().file;
        let index = |data_set: &sigiledit_dicom::DataSet, tag: u32| {
            data_set.elements.iter().position(|e| e.tag == tag).unwrap()
        };
        let sequence = NodePath::top(Part::Body, index(&file.body, BEAMS), BEAMS);
        let beam = |n: usize| sequence.item_at(n).unwrap();
        let first = &beam(0).item(file).unwrap().data_set;
        let points = beam(0)
            .element_at(index(first, CONTROL_POINTS), CONTROL_POINTS)
            .unwrap();
        let point = |n: usize| points.item_at(n).unwrap();
        let angle = point(0)
            .element_at(
                index(&point(0).item(file).unwrap().data_set, GANTRY_ANGLE),
                GANTRY_ANGLE,
            )
            .unwrap();
        assert_eq!(results.findings_at(PLAN, &angle).len(), 1);

        let inside = |path: &NodePath| results.findings_inside(PLAN, path);
        // The missing weight and the angle two sequences down.
        assert_eq!(inside(&sequence), 2);
        assert_eq!(inside(&beam(0)), 2);
        assert_eq!(inside(&beam(1)), 0);
        assert_eq!(inside(&points), 1);
        assert_eq!(inside(&point(0)), 1);
        assert_eq!(inside(&point(1)), 0);
        assert_eq!(
            inside(&angle),
            0,
            "an element's own finding is not inside it"
        );
        assert_eq!(results.findings_inside(FileId(1), &sequence), 0);
    }
}
