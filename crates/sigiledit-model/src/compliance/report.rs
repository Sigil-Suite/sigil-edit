// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The compliance report (requirement 13.3): the [`Results`] of a set of
//! open files as one row per rule per file, a summary counted from those
//! rows, and the report as HTML and CSV, to attach to a ticket or send to a
//! vendor. Nothing here touches the disk; the caller writes the text where
//! the user chose.
//!
//! # Rows
//!
//! [`rows`] collapses the results of each file, which are per place (a
//! rule checked in each item of a sequence gives one result per item), to
//! one [`ReportRow`] per rule: [`Verdict::Failed`] when it failed anywhere,
//! with every finding; otherwise [`Verdict::NotChecked`] when it could not
//! be judged anywhere, with the reason; otherwise [`Verdict::Passed`]. A
//! rule not checked is never counted as met. Failed rows come first, then
//! those not checked, then those passed, each in file order, then by rule.
//!
//! # Identifiers
//!
//! A report can name patients, files and objects ([`Labels`]). With
//! identifiers left out, the labels never read a patient's name, ID or
//! birth date, a UID, a file's name or path, or an attribute's value: each
//! object is named by its kind and a number, such as *RT Plan 1* or *CT
//! series 2*, and each file by its number within its object. Every other
//! column comes from the rule alone (its text, section and link), the
//! attribute's tag and dictionary name, and the findings' short labels and
//! citations (a failed rule's section and link are its first finding's,
//! [`ReportRow::section`]), never from a finding's message, which can quote
//! a value. So the rows
//! are the same in both forms, but for the names.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use sigiledit_dicom::{DicomFile, Element, Value};
use sigiledit_standard::EDITION;

use super::{Finding, Origin, Outcome, Place, Results, Rule, RuleId, attribute_name, capitalized};
use crate::adding::AddTarget;
use crate::references::{ObjectId, object_of};
use crate::rt::{self, RtKind};
use crate::tags::path::{NodePath, Part};
use crate::tags::rows::{MISSING_INDEX, tag_text};
use crate::text::{charset_of, spreadsheet_safe, string};
use crate::tree::PatientTree;
use crate::tree::labels::{count_text, series_detail};
use crate::workspace::{FileId, Workspace};

/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;

/// What each exported file says when patient identifiers were left out.
pub const IDENTIFIERS_LEFT_OUT: &str = "Patient identifiers were left out of this report: patient names, IDs, birth dates, UIDs, file names and attribute values. Objects are named by labels such as RT Plan 1.";

/// What each exported file says when it holds patient identifiers.
pub const CONTAINS_IDENTIFIERS: &str = "This report contains patient identifiers.";

/// What the exported files call the selected profiles when none is.
pub const NO_PROFILES: &str = "None";

/// What a rule came to in one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verdict {
    /// The file breaks the rule somewhere.
    Failed,
    /// The rule could not be judged from the file: never counted as met.
    NotChecked,
    /// The file meets the rule everywhere it applies.
    Passed,
}

impl Verdict {
    /// *Failed*, *Not checked* or *Passed*.
    pub fn text(self) -> &'static str {
        match self {
            Verdict::Failed => "Failed",
            Verdict::NotChecked => "Not checked",
            Verdict::Passed => "Passed",
        }
    }
}

/// Which rows a report shows: the *Failed only* / *All rules* switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// Failed rows only.
    FailedOnly,
    /// Every row.
    #[default]
    All,
}

impl Filter {
    /// Whether `row` shows.
    pub fn shows(self, row: &ReportRow) -> bool {
        match self {
            Filter::FailedOnly => row.verdict == Verdict::Failed,
            Filter::All => true,
        }
    }
}

/// One rule checked on one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportRow {
    /// The file.
    pub file: FileId,
    /// The object it belongs to.
    pub object: ObjectId,
    /// What the rule came to.
    pub verdict: Verdict,
    /// Why: the findings' short labels for a failed rule (*Missing*,
    /// *VR*, …), the reason a rule was not checked, empty for a pass.
    pub reason: String,
    /// The rule.
    pub rule: Arc<Rule>,
    /// The attribute it is about.
    pub attribute: u32,
    /// Every way the file breaks it, in the order found; empty unless it
    /// failed.
    pub findings: Vec<Finding>,
}

impl ReportRow {
    /// Where the rule comes from: *DICOM*, or the profile, such as
    /// *BRTO-II*.
    pub fn origin(&self) -> &'static str {
        match self.rule.origin {
            Origin::Dicom => "DICOM",
            Origin::Profile(profile) => profile.id(),
        }
    }

    /// The rule in one line, from the rule alone: a DICOM rule's text
    /// (*Patient's Birth Date is Type 2 in the Patient Module: it must be
    /// present*), or a profile rule's summary (*RT Plan Name is present*),
    /// as its text is the Technical Framework's table row.
    pub fn rule_text(&self) -> String {
        match self.rule.origin {
            Origin::Dicom => capitalized(&self.rule.text),
            Origin::Profile(_) => capitalized(&self.rule.summary),
        }
    }

    /// The section of the standard the row cites: for a failed rule, the
    /// first finding's citation, so the row agrees with the finding (a
    /// person name's component groups break PS3.5 6.2.1, while its VR rule
    /// names 6.2); otherwise the rule's section. A rule failed at several
    /// places is cited as its first finding is, as [`ReportRow::target`]
    /// lands on it.
    pub fn section(&self) -> &str {
        match self.findings.first() {
            Some(finding) => &finding.citation,
            None => &self.rule.section,
        }
    }

    /// The link of [`ReportRow::section`]: the first finding's for a failed
    /// rule, otherwise the rule's. Empty when it has none.
    pub fn url(&self) -> &str {
        match self.findings.first() {
            Some(finding) => &finding.url,
            None => &self.rule.url,
        }
    }

    /// The attribute's tag, `(gggg,eeee)`.
    pub fn tag(&self) -> String {
        tag_text(self.attribute)
    }

    /// The attribute's dictionary name, or its tag.
    pub fn attribute_name(&self) -> String {
        attribute_name(self.attribute)
    }

    /// Where *Go to tag* lands in the tag tree: the element of the first
    /// finding, or the row of the attribute it lacks (as the tag tree lists
    /// it, under the item it would be added to); for a rule with no
    /// finding, the first element of the file with the attribute's tag.
    /// `None` when the file has no such element.
    pub fn target(&self, workspace: &Workspace) -> Option<NodePath> {
        match self.findings.first().map(|finding| &finding.place) {
            Some(Place::Element(path)) => Some(path.clone()),
            Some(Place::Missing { target, tag }) => Some(missing_row(target, *tag)),
            None => workspace
                .get(self.file)
                .and_then(|open| first_element_with_tag(&open.file, self.attribute)),
        }
    }
}

/// The path of the tag tree's row of the attribute `tag` missing at
/// `target`: see [`crate::tags::mark_issues`].
fn missing_row(target: &AddTarget, tag: u32) -> NodePath {
    target
        .item
        .as_ref()
        .and_then(|item| item.element_at(MISSING_INDEX, tag))
        .unwrap_or_else(|| NodePath::top(Part::Body, MISSING_INDEX, tag))
}

/// The first element of `file`'s body with `tag`, at any depth, in the
/// order the tag tree lists them: each element, then the items of its
/// sequence; for a tag of group 0002, the File Meta Information's element.
/// `None` when there is none.
pub fn first_element_with_tag(file: &DicomFile, tag: u32) -> Option<NodePath> {
    fn within(elements: &[Element], at: Option<&NodePath>, tag: u32) -> Option<NodePath> {
        for (index, element) in elements.iter().enumerate() {
            let path = match at {
                Some(item) => item.element_at(index, element.tag)?,
                None => NodePath::top(Part::Body, index, element.tag),
            };
            if element.tag == tag {
                return Some(path);
            }
            if let Value::Sequence(sequence) = &element.value {
                for (number, item) in sequence.items.iter().enumerate() {
                    let item_path = path.item_at(number)?;
                    if let Some(found) = within(&item.data_set.elements, Some(&item_path), tag) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }
    if tag >> 16 == 0x0002 {
        return file
            .meta
            .elements
            .iter()
            .position(|element| element.tag == tag)
            .map(|index| NodePath::top(Part::Meta, index, tag));
    }
    within(&file.body.elements, None, tag)
}

/// The rows of `files`, in that order, from `results`: one per rule per
/// file, failed first, then not checked, then passed, each in file order,
/// then by rule. Files not open are left out.
pub fn rows(results: &Results, workspace: &Workspace, files: &[FileId]) -> Vec<ReportRow> {
    let mut out = Vec::new();
    for &file in files {
        let Some(open) = workspace.get(file) else {
            continue;
        };
        let object = object_of(open);
        let mut by_rule: BTreeMap<&RuleId, ReportRow> = BTreeMap::new();
        for result in results.of_file(file) {
            let (verdict, reason, findings) = match &result.outcome {
                Outcome::Passed => (Verdict::Passed, "", &[][..]),
                Outcome::NotChecked { reason } => (Verdict::NotChecked, *reason, &[][..]),
                Outcome::Failed(findings) => (Verdict::Failed, "", &findings[..]),
            };
            let row = by_rule.entry(&result.rule.id).or_insert_with(|| ReportRow {
                file,
                object: object.clone(),
                verdict,
                reason: reason.to_owned(),
                rule: result.rule.clone(),
                attribute: result.attribute,
                findings: Vec::new(),
            });
            if verdict < row.verdict {
                row.verdict = verdict;
                row.reason = reason.to_owned();
            }
            row.findings.extend(findings.iter().cloned());
        }
        for mut row in by_rule.into_values() {
            if row.verdict == Verdict::Failed {
                let mut labels: Vec<&str> = Vec::new();
                for finding in &row.findings {
                    if !labels.contains(&finding.label.as_str()) {
                        labels.push(&finding.label);
                    }
                }
                row.reason = labels.join(", ");
            }
            out.push(row);
        }
    }
    // Stable: file order, then rule, within each verdict.
    out.sort_by_key(|row| row.verdict);
    out
}

/// The counts of one object in the summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectCount {
    /// The object.
    pub object: ObjectId,
    /// Its files in the scope, in scope order.
    pub files: Vec<FileId>,
    /// Its rules met.
    pub passed: usize,
    /// Its rules failed.
    pub failed: usize,
    /// Its rules not checked.
    pub not_checked: usize,
}

impl ObjectCount {
    /// Its rules checked: met or failed, never those not checked.
    pub fn checked(&self) -> usize {
        self.passed + self.failed
    }
}

/// The counts of a report's rows, counted from the rows themselves, so the
/// two never disagree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Rows passed.
    pub passed: usize,
    /// Rows failed.
    pub failed: usize,
    /// Rows not checked.
    pub not_checked: usize,
    /// Each object of the scope, in the order of its first file.
    pub objects: Vec<ObjectCount>,
}

impl Summary {
    /// The counts of `rows`, with an entry for each object of `files`
    /// open in `workspace`, in the order of its first file, whether it has
    /// rows or not.
    pub fn new(workspace: &Workspace, files: &[FileId], rows: &[ReportRow]) -> Self {
        let mut summary = Summary::default();
        let mut index: HashMap<ObjectId, usize> = HashMap::new();
        for &file in files {
            let Some(open) = workspace.get(file) else {
                continue;
            };
            let object = object_of(open);
            let at = *index.entry(object.clone()).or_insert_with(|| {
                summary.objects.push(ObjectCount {
                    object,
                    files: Vec::new(),
                    passed: 0,
                    failed: 0,
                    not_checked: 0,
                });
                summary.objects.len() - 1
            });
            summary.objects[at].files.push(file);
        }
        for row in rows {
            let count = index.get(&row.object).map(|&at| &mut summary.objects[at]);
            match row.verdict {
                Verdict::Passed => {
                    summary.passed += 1;
                    if let Some(count) = count {
                        count.passed += 1;
                    }
                }
                Verdict::Failed => {
                    summary.failed += 1;
                    if let Some(count) = count {
                        count.failed += 1;
                    }
                }
                Verdict::NotChecked => {
                    summary.not_checked += 1;
                    if let Some(count) = count {
                        count.not_checked += 1;
                    }
                }
            }
        }
        summary
    }

    /// The headline: *3 rules failed*, *1 rule failed*, or *No rules
    /// failed*.
    pub fn headline(&self) -> String {
        match self.failed {
            0 => "No rules failed".to_owned(),
            n => format!("{} failed", count_text(n, "rule", "rules")),
        }
    }
}

/// The names a report gives its objects, files and patients: as the view
/// names them, or, with identifiers left out, by kind and number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Labels {
    identifiers: bool,
    objects: HashMap<ObjectId, String>,
    /// Each file's number within its object, from 1, in scope order.
    instances: HashMap<FileId, usize>,
    /// Each file's patient, as the patient tree names them; empty with
    /// identifiers left out.
    patients: HashMap<FileId, String>,
    /// Each file's location, as the app shows it; empty with identifiers
    /// left out.
    files: HashMap<FileId, String>,
}

impl Labels {
    /// The labels of the objects of `files`, in `workspace` as `tree`
    /// groups it. With `identifiers` false, nothing that names a patient or
    /// a file is read: see the module documentation.
    pub fn new(
        workspace: &Workspace,
        tree: &PatientTree,
        files: &[FileId],
        identifiers: bool,
    ) -> Self {
        let mut labels = Labels {
            identifiers,
            ..Labels::default()
        };
        // The scope's files of each object, in order.
        let mut objects: Vec<(ObjectId, Vec<FileId>)> = Vec::new();
        let mut index: HashMap<ObjectId, usize> = HashMap::new();
        for &file in files {
            let Some(open) = workspace.get(file) else {
                continue;
            };
            let object = object_of(open);
            let at = *index.entry(object.clone()).or_insert_with(|| {
                objects.push((object, Vec::new()));
                objects.len() - 1
            });
            objects[at].1.push(file);
        }
        let mut numbers: HashMap<String, usize> = HashMap::new();
        for (object, ids) in &objects {
            for (number, &id) in ids.iter().enumerate() {
                labels.instances.insert(id, number + 1);
            }
            let label = if identifiers {
                object_label(workspace, tree, object, ids.len())
            } else {
                let kind = object_kind(workspace, tree, object);
                let number = numbers.entry(kind.clone()).or_default();
                *number += 1;
                format!("{kind} {number}")
            };
            labels.objects.insert(object.clone(), label);
        }
        if identifiers {
            for patient in &tree.patients {
                let ids = patient
                    .studies
                    .iter()
                    .flat_map(|study| &study.series)
                    .flat_map(|series| &series.instances);
                for instance in ids {
                    labels.patients.insert(instance.id, patient.label.clone());
                }
            }
            for &file in files {
                if let Some(open) = workspace.get(file) {
                    labels.files.insert(file, open.location.to_string());
                }
            }
        }
        labels
    }

    /// Whether the labels name patients and files.
    pub fn has_identifiers(&self) -> bool {
        self.identifiers
    }

    /// The object's label: *RTPLAN · PELVIS_VMAT*, *CT-Sim · 180 images*;
    /// with identifiers left out, *RT Plan 1*, *CT series 2*.
    pub fn object(&self, object: &ObjectId) -> &str {
        self.objects.get(object).map_or("", String::as_str)
    }

    /// The file's number within its object, from 1.
    pub fn instance(&self, file: FileId) -> usize {
        self.instances.get(&file).copied().unwrap_or(0)
    }

    /// The file's patient; `None` with identifiers left out.
    pub fn patient(&self, file: FileId) -> Option<&str> {
        self.identifiers
            .then(|| self.patients.get(&file).map_or("", String::as_str))
    }

    /// The file's location as the app shows it; `None` with identifiers
    /// left out.
    pub fn file(&self, file: FileId) -> Option<&str> {
        self.identifiers
            .then(|| self.files.get(&file).map_or("", String::as_str))
    }
}

/// The kind of RT object `kind` is, as a label with identifiers left out.
fn rt_kind_name(kind: RtKind) -> &'static str {
    match kind {
        RtKind::StructureSet => "RT Structure Set",
        RtKind::Plan => "RT Plan",
        RtKind::IonPlan => "RT Ion Plan",
        RtKind::Dose => "RT Dose",
        RtKind::Registration => "Registration",
    }
}

/// The modality of an RT object when it has none.
fn rt_modality(kind: RtKind) -> &'static str {
    match kind {
        RtKind::StructureSet => "RTSTRUCT",
        RtKind::Plan | RtKind::IonPlan => "RTPLAN",
        RtKind::Dose => "RTDOSE",
        RtKind::Registration => "REG",
    }
}

/// Whether `modality` is written as a Modality code is: upper-case letters,
/// digits and `_`, at most 16. Anything else is not named in a report
/// that leaves identifiers out.
fn is_code(modality: &str) -> bool {
    !modality.is_empty()
        && modality.len() <= 16
        && modality
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// An object's kind, the start of its label with identifiers left out:
/// *RT Plan*, *CT series*, or *Image series* for a series whose Modality is
/// not a code.
fn object_kind(workspace: &Workspace, tree: &PatientTree, object: &ObjectId) -> String {
    match object {
        ObjectId::File(id) => workspace
            .get(*id)
            .and_then(|open| rt::kind(&open.file))
            .map_or("Object", rt_kind_name)
            .to_owned(),
        ObjectId::Series(key) => match tree.find_series(key) {
            Some(series) if is_code(&series.modality) => format!("{} series", series.modality),
            _ => "Image series".to_owned(),
        },
    }
}

/// An object's label as the view names it: an RT object's Modality and its
/// detail, as the patient tree gives a series of it (*RTPLAN ·
/// PELVIS_VMAT*, *RTSTRUCT · 14 structures*); a series' name and its count
/// of files in the scope (*CT-Sim · 180 images*).
fn object_label(
    workspace: &Workspace,
    tree: &PatientTree,
    object: &ObjectId,
    files: usize,
) -> String {
    match object {
        ObjectId::File(id) => {
            let Some(open) = workspace.get(*id) else {
                return String::new();
            };
            let file = &open.file;
            let charset = charset_of(file);
            let modality = string(&file.body, MODALITY, &charset)
                .filter(|modality| !modality.is_empty())
                .or_else(|| rt::kind(file).map(|kind| rt_modality(kind).to_owned()))
                .unwrap_or_default();
            match series_detail(&modality, 1, &file.body, &charset) {
                Some(detail) => format!("{modality} · {detail}"),
                None => modality,
            }
        }
        ObjectId::Series(key) => {
            let name = tree
                .find_series(key)
                .map_or_else(|| "Series".to_owned(), |series| series.name.clone());
            format!("{name} · {}", count_text(files, "image", "images"))
        }
    }
}

/// A report on a set of open files: its rows, their summary, the names it
/// gives its objects, and the profiles checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// One per rule per file: see [`rows`].
    pub rows: Vec<ReportRow>,
    /// Counted from the rows.
    pub summary: Summary,
    /// The names of its objects, files and patients.
    pub labels: Labels,
    /// The IHE-RO profiles checked besides the DICOM rules, by id.
    pub profiles: Vec<&'static str>,
}

impl Report {
    /// The report on `files`, in that order, from `results` of `workspace`
    /// as `tree` groups it; naming patients and files only with
    /// `identifiers`.
    pub fn new(
        results: &Results,
        workspace: &Workspace,
        tree: &PatientTree,
        files: &[FileId],
        identifiers: bool,
    ) -> Self {
        let rows = rows(results, workspace, files);
        Report {
            summary: Summary::new(workspace, files, &rows),
            labels: Labels::new(workspace, tree, files, identifiers),
            profiles: results.options().profile_ids(),
            rows,
        }
    }

    /// Whether there is anything to export: any row.
    pub fn is_exportable(&self) -> bool {
        !self.rows.is_empty()
    }

    /// The profiles checked as the exported files write them: *BRTO-II +
    /// TPPC*, or *None*.
    pub fn profiles_text(&self) -> String {
        if self.profiles.is_empty() {
            NO_PROFILES.to_owned()
        } else {
            self.profiles.join(" + ")
        }
    }

    /// What the exported files say about identifiers.
    pub fn identifiers_statement(&self) -> &'static str {
        if self.labels.has_identifiers() {
            CONTAINS_IDENTIFIERS
        } else {
            IDENTIFIERS_LEFT_OUT
        }
    }

    /// The columns of a row, in the order of [`Report::columns`].
    fn cells(&self, row: &ReportRow) -> Vec<String> {
        let mut cells = vec![
            row.verdict.text().to_owned(),
            self.labels.object(&row.object).to_owned(),
            self.labels.instance(row.file).to_string(),
            row.origin().to_owned(),
            row.rule_text(),
            row.section().to_owned(),
            row.url().to_owned(),
            row.tag(),
            row.attribute_name(),
            row.reason.clone(),
        ];
        if let (Some(patient), Some(file)) =
            (self.labels.patient(row.file), self.labels.file(row.file))
        {
            cells.push(patient.to_owned());
            cells.push(file.to_owned());
        }
        cells
    }

    /// The column headings: Result, Object, Instance, Origin, Rule,
    /// Section, Source URL, Tag, Attribute and Reason, then Patient and
    /// File when the report names them.
    pub fn columns(&self) -> Vec<&'static str> {
        let mut columns = vec![
            "Result",
            "Object",
            "Instance",
            "Origin",
            "Rule",
            "Section",
            "Source URL",
            "Tag",
            "Attribute",
            "Reason",
        ];
        if self.labels.has_identifiers() {
            columns.extend(["Patient", "File"]);
        }
        columns
    }

    /// The report as CSV, made on `date` (`YYYY-MM-DD`): first the bundled
    /// DICOM edition, the profiles checked, the date and what it says about
    /// identifiers, one record each, then an empty record, the column
    /// headings and one record per row, each cell made safe from being run
    /// as a formula ([`spreadsheet_safe`]).
    pub fn to_csv(&self, date: &str) -> String {
        let mut writer = csv::WriterBuilder::new()
            .flexible(true)
            .from_writer(Vec::new());
        // Writing to memory cannot fail.
        let _ = writer.write_record(["DICOM edition", EDITION]);
        let _ = writer.write_record(["Profiles", &self.profiles_text()]);
        let _ = writer.write_record(["Date", date]);
        let _ = writer.write_record(["Patient identifiers", self.identifiers_statement()]);
        let _ = writer.write_record([""]);
        let _ = writer.write_record(self.columns());
        // A cell a spreadsheet would run as a formula, such as a patient
        // name or label from a file that starts with `=`, is written as
        // text, as the change log's CSV writes it.
        for row in &self.rows {
            let cells = self.cells(row);
            let _ = writer.write_record(cells.iter().map(|cell| spreadsheet_safe(cell)));
        }
        let bytes = writer.into_inner().unwrap_or_default();
        String::from_utf8(bytes).unwrap_or_default()
    }

    /// The report as one self-contained HTML page, made on `date`
    /// (`YYYY-MM-DD`): its own styles, no scripts and nothing loaded from
    /// elsewhere. It states the edition, the profiles, the date and what it
    /// says about identifiers, then the counts, each object's passed and
    /// checked rules, and one table row per row, each rule's section a link
    /// to its source.
    pub fn to_html(&self, date: &str) -> String {
        let mut html = String::new();
        html.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
        html.push_str("<title>SigilEdit compliance report</title>\n<style>\n");
        html.push_str(STYLE);
        html.push_str("</style>\n</head>\n<body>\n<h1>SigilEdit compliance report</h1>\n");
        html.push_str("<dl class=\"facts\">\n");
        for (term, value) in [
            ("DICOM edition", EDITION.to_owned()),
            ("Profiles", self.profiles_text()),
            ("Date", date.to_owned()),
        ] {
            let _ = writeln!(html, "<dt>{term}</dt><dd>{}</dd>", escape(&value));
        }
        html.push_str("</dl>\n");
        let _ = writeln!(
            html,
            "<p class=\"identifiers\">{}</p>",
            escape(self.identifiers_statement())
        );
        let summary = &self.summary;
        let _ = writeln!(
            html,
            "<p class=\"counts\"><span class=\"failed\">{} failed</span> · {} passed · {} not checked</p>",
            summary.failed, summary.passed, summary.not_checked
        );
        html.push_str("<h2>Objects</h2>\n<ul class=\"objects\">\n");
        for object in &summary.objects {
            let _ = writeln!(
                html,
                "<li>{} <span class=\"score\">{}/{}</span></li>",
                escape(self.labels.object(&object.object)),
                object.passed,
                object.checked()
            );
        }
        html.push_str("</ul>\n<h2>Rules</h2>\n<table>\n<thead><tr>");
        for column in self.columns() {
            if column == "Section" || column == "Source URL" {
                continue;
            }
            let _ = write!(html, "<th>{column}</th>");
        }
        html.push_str("<th>Source</th></tr></thead>\n<tbody>\n");
        for row in &self.rows {
            let class = match row.verdict {
                Verdict::Failed => "failed",
                Verdict::NotChecked => "not-checked",
                Verdict::Passed => "passed",
            };
            let _ = write!(html, "<tr class=\"{class}\">");
            let cells = self.cells(row);
            for (index, cell) in cells.iter().enumerate() {
                // Section and Source URL make the one Source link, last.
                if index == 5 || index == 6 {
                    continue;
                }
                let _ = write!(html, "<td>{}</td>", escape(cell));
            }
            if row.url().is_empty() {
                let _ = write!(html, "<td>{}</td>", escape(row.section()));
            } else {
                let _ = write!(
                    html,
                    "<td><a href=\"{}\">{}</a></td>",
                    escape(row.url()),
                    escape(row.section())
                );
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</tbody>\n</table>\n</body>\n</html>\n");
        html
    }
}

/// The page's own styles: legible printed or on screen, failed rows on a
/// warm background as the app draws them.
const STYLE: &str = "body { font-family: sans-serif; font-size: 13px; color: #1C1C1E; margin: 24px; }
h1 { font-size: 20px; }
h2 { font-size: 15px; margin-top: 24px; }
dl.facts { display: grid; grid-template-columns: max-content auto; gap: 4px 16px; }
dt { font-weight: 600; }
dd { margin: 0; }
p.identifiers { font-weight: 600; }
.failed { color: #8A4B00; }
ul.objects { list-style: none; padding: 0; }
.score { font-family: monospace; color: #5C5C63; }
table { border-collapse: collapse; width: 100%; }
th, td { text-align: left; padding: 6px 8px; border-bottom: 1px solid #ECECEE; vertical-align: top; }
th { font-size: 11px; text-transform: uppercase; color: #5C5C63; }
tr.failed { background: #FCF4E8; }
tr.failed td:first-child { color: #8A4B00; font-weight: 600; }
tr.passed td:first-child { color: #1B6B45; font-weight: 600; }
td:nth-child(6), td:nth-child(7) { font-family: monospace; }
a { color: #800080; }
";

/// `text` for HTML text or an attribute value: `&`, `<`, `>`, `"` and `'`
/// written as references, so it is never read as markup.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::super::{CheckKind, CheckOptions, FileResults, RuleResult, check};
    use super::*;
    use crate::open::{LoadBatch, Loaded};
    use crate::tree::build;
    use crate::workspace::Location;
    use sigiledit_dicom::{LoadMode, parse_bytes};
    use sigiledit_standard::Profile;

    const DATE: &str = "2026-12-08";

    /// The folder the test's files are said to be in.
    fn folder() -> PathBuf {
        PathBuf::from("reports").join("SYN-CORPUS-FOLDER")
    }

    /// A workspace of the corpus files `names`, in order, from FileId(0),
    /// each in [`folder`] under its own name.
    fn workspace(names: &[&str]) -> Workspace {
        workspace_with(names, |_| {})
    }

    /// [`workspace`], the first file changed by `change`.
    fn workspace_with(names: &[&str], change: impl FnOnce(&mut DicomFile)) -> Workspace {
        let mut change = Some(change);
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: names
                .iter()
                .map(|name| {
                    let file = corpus
                        .files
                        .iter()
                        .find(|f| f.name == *name)
                        .unwrap_or_else(|| panic!("{name}"));
                    let mut parsed = parse_bytes(&file.bytes, LoadMode::HeaderFirst).unwrap();
                    if let Some(change) = change.take() {
                        change(&mut parsed);
                    }
                    Loaded {
                        location: Location::Disk(folder().join(name.rsplit('/').next().unwrap())),
                        file: parsed,
                        bytes: None,
                        stamp: None,
                    }
                })
                .collect(),
            skipped: Vec::new(),
            root: folder(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    fn ids(workspace: &Workspace) -> Vec<FileId> {
        workspace.files().iter().map(|open| open.id).collect()
    }

    /// The plan with a Study Date that breaks its VR, its structure set, and
    /// the three CT slices.
    const SESSION: [&str; 5] = [
        "broken/invalid_vr_value/rtplan.dcm",
        "good/rtstruct.dcm",
        "good/ct-1.dcm",
        "good/ct-2.dcm",
        "good/ct-3.dcm",
    ];

    fn rule(id: &str, text: &str, origin: Origin) -> Arc<Rule> {
        Arc::new(Rule {
            id: RuleId(id.to_owned()),
            origin,
            check: CheckKind::Type2,
            summary: text.to_owned(),
            text: text.to_owned(),
            section: "PS3.3 2026c · Table C.7-1".to_owned(),
            url: "https://dicom.nema.org/medical/dicom/2026c/output/chtml/part03/sect_C.7.html"
                .to_owned(),
        })
    }

    fn result(file: FileId, rule: &Arc<Rule>, outcome: Outcome) -> RuleResult {
        RuleResult {
            file,
            rule: rule.clone(),
            attribute: 0x0010_0030,
            outcome,
        }
    }

    fn failed(rule: &Arc<Rule>, label: &str, path: NodePath) -> Outcome {
        Outcome::Failed(vec![Finding {
            rule: rule.id.clone(),
            label: label.to_owned(),
            message: format!("{label}: SECRET-VALUE"),
            citation: rule.section.clone(),
            url: rule.url.clone(),
            place: Place::Element(path),
        }])
    }

    /// Results made by hand: each file's own results as given.
    fn results(files: Vec<(FileId, Vec<RuleResult>)>, options: CheckOptions) -> Results {
        Results::new(
            0,
            options,
            files
                .into_iter()
                .map(|(file, own)| FileResults {
                    file,
                    own: Arc::new(own),
                    references: Vec::new(),
                    profiles: Vec::new(),
                })
                .collect(),
        )
    }

    // @req-13.3 @unit: one row per rule per file, each rule of each file
    // listed, failed rows with the finding's citation and link.
    #[test]
    fn each_rule_of_each_file_gives_one_row() {
        let workspace = workspace(&SESSION);
        let files = ids(&workspace);
        let results = check(&workspace, &CheckOptions::with_profiles([Profile::BrtoIi]));
        let rows = rows(&results, &workspace, &files);

        let mut seen = HashSet::new();
        for row in &rows {
            assert!(seen.insert((row.file, row.rule.id.clone())), "{row:?}");
        }
        let expected: HashSet<_> = results
            .all()
            .map(|result| (result.file, result.rule.id.clone()))
            .collect();
        assert_eq!(seen, expected);
        assert!(rows.iter().any(|row| row.origin() == "BRTO-II"));
        assert!(rows.iter().any(|row| row.origin() == "DICOM"));

        // The plan's Study Date fails its VR, cited to PS3.5, the rule it
        // breaks, with its PS3.3 table named in the rule.
        let date = rows
            .iter()
            .find(|row| row.verdict == Verdict::Failed && row.attribute == 0x0008_0020)
            .expect("the Study Date row");
        assert_eq!(date.file, FileId(0));
        assert_eq!(date.reason, "VR");
        assert_eq!(date.tag(), "(0008,0020)");
        assert_eq!(date.attribute_name(), "Study Date");
        assert_eq!(date.rule.section, "PS3.5 2026c · 6.2, Table 6.2-1");
        assert!(
            date.rule_text().contains("(PS3.3 Table C.7-3)"),
            "{}",
            date.rule_text()
        );
        assert!(date.rule.url.starts_with("https://dicom.nema.org/"));
        assert_eq!(date.findings[0].citation, date.rule.section);
        // Go to tag lands on the element.
        assert_eq!(
            date.target(&workspace),
            Some(match &date.findings[0].place {
                Place::Element(path) => path.clone(),
                Place::Missing { .. } => panic!("an element"),
            })
        );
    }

    // @req-13.3 @unit: a failed row's Section and link are its finding's
    // citation: a person name with too many component groups is cited to
    // PS3.5 6.2.1, in the row, the CSV and the HTML, while its VR rule names
    // 6.2; a passed row keeps the rule's.
    #[test]
    fn a_failed_rows_section_is_its_findings_citation() {
        const REFERRING_PHYSICIAN: u32 = 0x0008_0090;
        let workspace = workspace_with(&["good/rtplan.dcm", "good/rtstruct.dcm"], |plan| {
            let element = plan
                .body
                .elements
                .iter_mut()
                .find(|e| e.tag == REFERRING_PHYSICIAN)
                .unwrap();
            let text = b"A^B^C^D^E^F ";
            element.value = Value::Bytes(text.to_vec());
            element.length = sigiledit_dicom::Length::Defined(text.len() as u32);
        });
        let plan = FileId(0);
        let results = check(&workspace, &CheckOptions::default());
        let report = Report::new(&results, &workspace, &build(&workspace), &[plan], true);
        let name = report
            .rows
            .iter()
            .find(|row| row.attribute == REFERRING_PHYSICIAN && row.rule.check == CheckKind::Vr)
            .expect("the Referring Physician's Name VR row");
        assert_eq!(name.verdict, Verdict::Failed);
        assert_eq!(name.rule.section, "PS3.5 2026c · 6.2, Table 6.2-1");
        assert_eq!(name.section(), "PS3.5 2026c · 6.2.1");
        assert_eq!(name.section(), name.findings[0].citation);
        assert_eq!(name.url(), name.findings[0].url);
        assert!(
            name.url().ends_with("part05.html#sect_6.2.1"),
            "{}",
            name.url()
        );

        let cells = report.cells(name);
        assert_eq!(cells[5], "PS3.5 2026c · 6.2.1");
        assert_eq!(cells[6], name.url());
        let csv = report.to_csv(DATE);
        assert!(csv.contains(",PS3.5 2026c · 6.2.1,"), "{csv}");
        let html = report.to_html(DATE);
        assert!(
            html.contains(&format!(
                "<td><a href=\"{}\">PS3.5 2026c · 6.2.1</a></td>",
                escape(name.url())
            )),
            "{html}"
        );

        // A passed row keeps its rule's section and link.
        let passed = report
            .rows
            .iter()
            .find(|row| row.verdict == Verdict::Passed)
            .expect("a passed row");
        assert_eq!(passed.section(), passed.rule.section);
        assert_eq!(passed.url(), passed.rule.url);
    }

    // @req-13.3 @unit: a rule checked at several places is one row: failed
    // anywhere, else not checked anywhere, else passed.
    #[test]
    fn a_rule_of_several_places_is_failed_then_not_checked_then_passed() {
        let workspace = workspace(&["good/rtplan.dcm", "good/rtstruct.dcm", "good/ct-1.dcm"]);
        let (plan, structure, ct) = (FileId(0), FileId(1), FileId(2));
        let a = rule("dicom:type2:A", "a rule", Origin::Dicom);
        let place = |index| NodePath::top(Part::Body, index, 0x0010_0030);
        let not_checked = || Outcome::NotChecked { reason: "Why not" };
        let results = results(
            vec![
                (
                    plan,
                    vec![
                        result(plan, &a, Outcome::Passed),
                        result(plan, &a, failed(&a, "Missing", place(1))),
                        result(plan, &a, not_checked()),
                        result(plan, &a, failed(&a, "Empty", place(2))),
                    ],
                ),
                (
                    structure,
                    vec![
                        result(structure, &a, Outcome::Passed),
                        result(structure, &a, not_checked()),
                    ],
                ),
                (
                    ct,
                    vec![
                        result(ct, &a, Outcome::Passed),
                        result(ct, &a, Outcome::Passed),
                    ],
                ),
            ],
            CheckOptions::default(),
        );
        let rows = rows(&results, &workspace, &[plan, structure, ct]);
        let verdicts: Vec<_> = rows
            .iter()
            .map(|row| (row.file, row.verdict, row.reason.as_str()))
            .collect();
        assert_eq!(
            verdicts,
            [
                (plan, Verdict::Failed, "Missing, Empty"),
                (structure, Verdict::NotChecked, "Why not"),
                (ct, Verdict::Passed, ""),
            ]
        );
        assert_eq!(rows[0].findings.len(), 2);
        // The reason is never a finding's message, which can quote a value.
        assert!(rows.iter().all(|row| !row.reason.contains("SECRET")));
        // A passed rule lands on the first element with its tag.
        let birth = first_element_with_tag(&workspace.get(ct).unwrap().file, 0x0010_0030);
        assert!(birth.is_some());
        assert_eq!(rows[2].target(&workspace), birth);
    }

    // @req-13.3 @unit: the summary counts the rows, and each object's
    // passed over checked, never counting a rule not checked.
    #[test]
    fn the_summary_counts_are_the_rows() {
        let workspace = workspace(&SESSION);
        let files = ids(&workspace);
        let results = check(&workspace, &CheckOptions::with_profiles([Profile::BrtoIi]));
        let report = Report::new(&results, &workspace, &build(&workspace), &files, true);
        let summary = &report.summary;
        let count = |verdict| {
            report
                .rows
                .iter()
                .filter(|row| row.verdict == verdict)
                .count()
        };
        assert_eq!(summary.failed, count(Verdict::Failed));
        assert_eq!(summary.passed, count(Verdict::Passed));
        assert_eq!(summary.not_checked, count(Verdict::NotChecked));
        assert!(summary.failed > 0 && summary.passed > 0);
        assert_eq!(
            summary.failed + summary.passed + summary.not_checked,
            report.rows.len()
        );
        // Three objects: the plan, the structure set, the CT series.
        assert_eq!(summary.objects.len(), 3);
        assert_eq!(summary.objects[2].files, [FileId(2), FileId(3), FileId(4)]);
        for object in &summary.objects {
            let of = |verdict| {
                report
                    .rows
                    .iter()
                    .filter(|row| row.object == object.object && row.verdict == verdict)
                    .count()
            };
            assert_eq!(object.passed, of(Verdict::Passed));
            assert_eq!(object.failed, of(Verdict::Failed));
            assert_eq!(object.not_checked, of(Verdict::NotChecked));
            assert_eq!(object.checked(), object.passed + object.failed);
        }
        assert_eq!(
            summary.headline(),
            count_text(summary.failed, "rule", "rules") + " failed"
        );
        assert_eq!(Summary::default().headline(), "No rules failed");
        let one = Summary {
            failed: 1,
            ..Summary::default()
        };
        assert_eq!(one.headline(), "1 rule failed");
    }

    // @req-13.3 @unit: failed rows first, then not checked, then passed,
    // each in scope order; only the files of the scope; Failed only shows
    // the failed rows.
    #[test]
    fn rows_are_ordered_scoped_and_filtered() {
        let workspace = workspace(&SESSION);
        let results = check(&workspace, &CheckOptions::default());
        // The scope is the structure set and the plan, in that order.
        let scope = [FileId(1), FileId(0)];
        let rows = rows(&results, &workspace, &scope);
        assert!(rows.iter().all(|row| scope.contains(&row.file)));
        let rank = |row: &ReportRow| {
            (
                row.verdict,
                scope.iter().position(|&f| f == row.file).unwrap(),
            )
        };
        assert!(rows.windows(2).all(|pair| rank(&pair[0]) <= rank(&pair[1])));
        for pair in rows.windows(2) {
            if rank(&pair[0]) == rank(&pair[1]) {
                assert!(pair[0].rule.id < pair[1].rule.id);
            }
        }
        assert_eq!(rows[0].verdict, Verdict::Failed);

        let failed: Vec<_> = rows
            .iter()
            .filter(|row| Filter::FailedOnly.shows(row))
            .collect();
        assert!(!failed.is_empty());
        assert!(failed.iter().all(|row| row.verdict == Verdict::Failed));
        assert_eq!(
            rows.iter().filter(|row| Filter::All.shows(row)).count(),
            rows.len()
        );
        assert_eq!(Filter::default(), Filter::All);
    }

    // @req-13.3 @unit: the CSV opens with the edition, the profiles, the
    // date and what it says about identifiers, then one record per row,
    // quoted where a cell holds a comma or a quote.
    #[test]
    fn the_csv_states_edition_profiles_and_date_and_quotes_its_cells() {
        let workspace = workspace(&["good/rtplan.dcm"]);
        let plan = FileId(0);
        let a = rule("dicom:type2:A", "a rule, with \"quotes\"", Origin::Dicom);
        let b = rule(
            "TPPC:001",
            "plan name is present",
            Origin::Profile(Profile::Tppc),
        );
        let results = results(
            vec![(
                plan,
                vec![
                    result(plan, &a, Outcome::Passed),
                    result(plan, &b, Outcome::Passed),
                ],
            )],
            CheckOptions::with_profiles([Profile::Tppc, Profile::BrtoIi]),
        );
        let report = Report::new(&results, &workspace, &build(&workspace), &[plan], false);
        let csv = report.to_csv(DATE);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], format!("DICOM edition,{EDITION}"));
        assert_eq!(lines[1], "Profiles,BRTO-II + TPPC");
        assert_eq!(lines[2], format!("Date,{DATE}"));
        assert!(lines[3].starts_with("Patient identifiers,"));
        assert!(lines[3].contains("left out"));
        assert_eq!(
            lines[5],
            "Result,Object,Instance,Origin,Rule,Section,Source URL,Tag,Attribute,Reason"
        );
        // By rule: `TPPC:001` sorts before `dicom:type2:A`.
        assert!(
            lines[6].starts_with("Passed,RT Plan 1,1,TPPC,Plan name is present,"),
            "{}",
            lines[6]
        );
        assert!(
            lines[7].starts_with("Passed,RT Plan 1,1,DICOM,\"A rule, with \"\"quotes\"\"\","),
            "{}",
            lines[7]
        );
        assert!(lines[7].contains(",\"(0010,0030)\",Patient's Birth Date,"));
        assert!(lines[7].contains(",https://dicom.nema.org/"));
        assert_eq!(lines.len(), 8);

        let none = results_with_no_profiles(&workspace);
        assert!(none.to_csv(DATE).contains("Profiles,None"));
    }

    // @req-13.3 @unit: a value from a file that a spreadsheet would run as
    // a formula, here a Modality of `=1+1` that starts the object's label,
    // is text in the CSV, written as the change log's CSV writes it.
    #[test]
    fn a_cell_a_spreadsheet_takes_for_a_formula_is_text_in_the_csv() {
        const MODALITY_TAG: u32 = 0x0008_0060;
        let mut workspace = workspace(&["good/rtplan.dcm"]);
        let plan = FileId(0);
        let index = workspace
            .get(plan)
            .unwrap()
            .file
            .body
            .elements
            .iter()
            .position(|e| e.tag == MODALITY_TAG)
            .unwrap();
        // `=` is not a CS character: written against the warning.
        let edit = workspace
            .edit_target(plan, &NodePath::top(Part::Body, index, MODALITY_TAG))
            .unwrap()
            .stage("=1+1", true)
            .unwrap();
        workspace
            .apply(
                crate::CommandKind::SetValue,
                vec![edit],
                crate::Source::User,
            )
            .unwrap();
        let a = rule("dicom:type2:A", "a rule", Origin::Dicom);
        let results = results(
            vec![(plan, vec![result(plan, &a, Outcome::Passed)])],
            CheckOptions::default(),
        );
        let report = Report::new(&results, &workspace, &build(&workspace), &[plan], true);
        let object = report.labels.object(&report.rows[0].object).to_owned();
        assert!(object.starts_with("=1+1"), "{object}");

        let csv = report.to_csv(DATE);
        let row = csv.lines().nth(6).unwrap();
        assert!(
            row.starts_with(&format!("Passed,'{object},1,DICOM,")),
            "{row}"
        );
        assert!(!row.split(',').any(|cell| cell.starts_with('=')), "{row}");
    }

    fn results_with_no_profiles(workspace: &Workspace) -> Report {
        let results = check(workspace, &CheckOptions::default());
        Report::new(
            &results,
            workspace,
            &build(workspace),
            &ids(workspace),
            true,
        )
    }

    // @req-13.3 @unit: the HTML escapes every text, links each section to
    // its source, loads nothing, runs nothing, and says what it holds.
    #[test]
    fn the_html_is_escaped_self_contained_and_links_each_section() {
        let workspace = workspace(&["good/rtplan.dcm"]);
        let plan = FileId(0);
        let a = rule(
            "dicom:type2:A",
            "<script>alert(\"x\")</script> & more",
            Origin::Dicom,
        );
        let results = results(
            vec![(
                plan,
                vec![result(
                    plan,
                    &a,
                    failed(&a, "Missing", NodePath::top(Part::Body, 0, 0x0010_0030)),
                )],
            )],
            CheckOptions::with_profiles([Profile::BrtoIi]),
        );
        let tree = build(&workspace);
        for identifiers in [false, true] {
            let report = Report::new(&results, &workspace, &tree, &[plan], identifiers);
            let html = report.to_html(DATE);
            assert!(!html.to_lowercase().contains("<script"), "{html}");
            assert!(html.contains("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; more"));
            assert!(html.contains(&format!("<dd>{EDITION}</dd>")));
            assert!(html.contains("<dd>BRTO-II</dd>"));
            assert!(html.contains(&format!("<dd>{DATE}</dd>")));
            assert!(html.contains(
                "<a href=\"https://dicom.nema.org/medical/dicom/2026c/output/chtml/part03/sect_C.7.html\">PS3.3 2026c · Table C.7-1</a>"
            ));
            // Nothing is loaded: no source, stylesheet or other link than
            // the rules' own.
            assert!(!html.contains("src="));
            assert!(!html.contains("<link"));
            assert!(!html.contains("@import"));
            assert_eq!(html.matches("href=").count(), report.rows.len());
            assert!(html.contains("<tr class=\"failed\">"));
            assert!(!html.contains("SECRET"));
            let statement = if identifiers {
                CONTAINS_IDENTIFIERS
            } else {
                IDENTIFIERS_LEFT_OUT
            };
            assert!(html.contains(&escape(statement)));
        }
        assert_eq!(escape("a'b"), "a&#39;b");
    }

    /// Every text value of `elements`, at any depth, of the VRs that name
    /// a patient or an instance: UIDs and person names, with Patient ID
    /// and Patient's Birth Date.
    fn identifiers_in(elements: &[Element], out: &mut HashSet<String>) {
        for element in elements {
            match &element.value {
                Value::Sequence(sequence) => {
                    for item in &sequence.items {
                        identifiers_in(&item.data_set.elements, out);
                    }
                }
                Value::Bytes(bytes)
                    if matches!(&element.vr.0, b"UI" | b"PN")
                        || element.tag == 0x0010_0020
                        || element.tag == 0x0010_0030 =>
                {
                    let text = String::from_utf8_lossy(bytes);
                    for value in text.split('\\') {
                        let value = value.trim_matches(|c| c == '\0' || c == ' ');
                        if !value.is_empty() {
                            out.insert(value.to_owned());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // @req-13.3 @unit: with Leave out patient identifiers on, neither file
    // holds a patient's name, ID or birth date, a UID, a file's name or its
    // folder; each object has a label of its own, every other column is
    // unchanged, and each file says identifiers were left out. With it off,
    // the files name patients and files and say they hold identifiers.
    #[test]
    fn leaving_out_identifiers_writes_none_of_them() {
        let mut names = SESSION.to_vec();
        names.push("good/rtdose.dcm");
        let workspace = workspace(&names);
        let files = ids(&workspace);
        let tree = build(&workspace);
        let results = check(&workspace, &CheckOptions::with_profiles([Profile::BrtoIi]));

        let mut known = HashSet::new();
        for open in workspace.files() {
            identifiers_in(&open.file.body.elements, &mut known);
            identifiers_in(&open.file.meta.elements, &mut known);
            known.insert(open.location.file_name());
        }
        // The UIDs the DICOM Standard itself defines, such as SOP Class
        // UIDs, name no patient or instance; a rule may quote one.
        known.retain(|value| !value.starts_with("1.2.840.10008."));
        known.insert(test_corpus::PATIENT_NAME.to_owned());
        known.insert(test_corpus::PATIENT_ID.to_owned());
        known.insert(folder().to_string_lossy().into_owned());
        known.insert("SYN-CORPUS-FOLDER".to_owned());
        assert!(known.len() > 10, "{known:?}");
        // A failed rule whose message quotes the bad value, which must not
        // be written either.
        let failed: Vec<&Finding> = results.findings().map(|(_, f)| f).collect();
        assert!(!failed.is_empty());

        let left_out = Report::new(&results, &workspace, &tree, &files, false);
        let kept = Report::new(&results, &workspace, &tree, &files, true);
        let outputs = [left_out.to_csv(DATE), left_out.to_html(DATE)];
        for output in &outputs {
            for identifier in &known {
                assert!(
                    !output.contains(identifier.as_str()),
                    "{identifier} in the report"
                );
            }
            assert!(output.contains("RT Plan 1"));
            assert!(output.contains("CT series 1"));
        }
        assert!(outputs[0].contains(IDENTIFIERS_LEFT_OUT));
        assert!(outputs[1].contains(&escape(IDENTIFIERS_LEFT_OUT)));

        // Each object has a label of its own.
        let labels: Vec<&str> = left_out
            .summary
            .objects
            .iter()
            .map(|object| left_out.labels.object(&object.object))
            .collect();
        assert_eq!(
            labels,
            [
                "RT Plan 1",
                "RT Structure Set 1",
                "CT series 1",
                "RT Dose 1"
            ]
        );
        // The rows are the same, but for the object's name and the patient
        // and file columns.
        assert_eq!(left_out.rows, kept.rows);
        for row in &left_out.rows {
            let mut a = left_out.cells(row);
            let mut b = kept.cells(row);
            assert_eq!(a.len(), 10);
            assert_eq!(b.len(), 12);
            b.truncate(10);
            a.remove(1);
            b.remove(1);
            assert_eq!(a, b);
        }

        // With identifiers, the files name the patient and the files, and
        // say they hold identifiers.
        let csv = kept.to_csv(DATE);
        let html = kept.to_html(DATE);
        let patient = &tree.patients[0].label;
        for output in [&csv, &html] {
            assert!(output.contains(patient.as_str()), "{patient}");
            assert!(output.contains("rtplan.dcm"));
            assert!(output.contains("ct-2.dcm"));
            assert!(output.contains("CT · 3 images") || output.contains("· 3 images"));
        }
        assert!(csv.contains(CONTAINS_IDENTIFIERS));
        assert!(html.contains(CONTAINS_IDENTIFIERS));
        assert!(csv.contains(",Patient,File"));
    }
}
