// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Compliance view (requirement 13.3; design page *Compliance*): the
//! result of every DICOM rule and every rule of the IHE-RO profiles
//! selected, for a chosen set of open files, one row per rule per file
//! ([`sigiledit_model::Report`]), with a summary counted from those rows;
//! and *Export report…*, which writes the report as HTML and CSV to a
//! folder the user picks.
//!
//! - **Results.** The view shows the session's latest compliance results:
//!   it never checks by itself. They are checked again after every change,
//!   so the view follows pending edits; *Re-check* runs the checks again
//!   on demand. While a check runs, the last rows stay, dimmed.
//! - **Scope.** *All open files*, every file the patient tree's selection
//!   covers (story 1044: patients, studies, series and files, mixed),
//!   each patient, each study and each series. The view opens on the tree's
//!   selection when there is one, otherwise on every open file.
//! - **Check.** The bundled DICOM edition, always checked, and the profiles
//!   selected. A profile is ticked or unticked in the Check menu or in
//!   Tools › Compliance Profiles (story 1047): both change the one
//!   selection the session keeps, which checks again, and both show it.
//! - **Export.** One HTML and one CSV file, named `compliance-report`, with
//!   ` (2)` and so on when either name is taken in the folder, ignoring
//!   case, each created new so no file is ever replaced. Nothing else is
//!   written. The web build shows the view, and its export is disabled.
//!
//! A large session can give hundreds of thousands of rows, so the table's
//! model makes each row on screen when the list asks for it, from the
//! report it holds.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{
    BulkScope, FileId, Finding, Fix, ObjectId, PatientTree, Profile, Report, ReportFilter,
    ReportRow, Results, Verdict, Workspace, fix_for, object_of,
};
use sigiledit_save::{SaveFs, unique_pair};
use sigiledit_standard::EDITION;

use crate::ui::{AppWindow, ComplianceObject, ComplianceResult, ComplianceRow};

/// The name the exported files start with: `compliance-report.html` and
/// `compliance-report.csv`.
pub const REPORT_STEM: &str = "compliance-report";

/// What *Export report…* warns before it writes.
pub const IDENTIFIERS_WARNING: &str = "A report can contain patient identifiers: patient names, IDs, birth dates, UIDs, file names and attribute values.";

/// What the view says when no file is open.
pub const NO_FILES: &str = "Open files to check them against the DICOM Standard.";

/// What the view says before the first results of its files.
pub const CHECKING: &str = "Checking…";

/// What the view says when its scope holds no open file.
pub const EMPTY_SCOPE: &str = "No open files in this scope.";

/// What the view says when *Failed only* has nothing to list.
pub const NOTHING_FAILED: &str = "No rules failed. Choose All rules to see every rule checked.";

/// Why *Export report…* is disabled in the web build.
pub const NO_EXPORT_ON_WEB: &str = "The web build writes no files.";

/// The set of files the view covers: the Scope menu's choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScopeChoice {
    /// Every open file.
    All,
    /// The files or series selected in the patient tree.
    Selection,
    /// One patient, study or series.
    Of(BulkScope),
}

/// One entry of the Scope menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeOption {
    /// What it is called: *All open files*, *Selected files*, a patient's
    /// name, a study's or a series' label.
    pub name: String,
    /// What it covers.
    pub choice: ScopeChoice,
    /// Its open files, in the patient tree's order.
    pub files: Vec<FileId>,
    /// Its objects: image series and RT objects.
    pub objects: usize,
}

impl ScopeOption {
    /// The menu's text: *Planning · 2026-10-14 (4 objects)*.
    pub fn text(&self) -> String {
        format!(
            "{} ({})",
            self.name,
            count_text(self.objects, "object", "objects")
        )
    }
}

/// The number of objects `files` make up.
fn object_count(workspace: &Workspace, files: &[FileId]) -> usize {
    files
        .iter()
        .filter_map(|&file| workspace.get(file))
        .map(object_of)
        .collect::<HashSet<ObjectId>>()
        .len()
}

/// The Scope menu's entries for `workspace` as `tree` groups it: every
/// open file, the selection when there is one, then each patient (not the
/// *(no Patient ID)* group, which is not one), study and series, in the
/// tree's order.
pub fn scope_options(
    workspace: &Workspace,
    tree: &PatientTree,
    selected: &[FileId],
) -> Vec<ScopeOption> {
    let option = |name: String, choice: ScopeChoice, files: Vec<FileId>| ScopeOption {
        objects: object_count(workspace, &files),
        name,
        choice,
        files,
    };
    let all: Vec<FileId> = workspace.files().iter().map(|open| open.id).collect();
    let all = BulkScope::Files(all).files(tree);
    let mut options = vec![option("All open files".to_owned(), ScopeChoice::All, all)];
    if !selected.is_empty() {
        options.push(option(
            "Selected files".to_owned(),
            ScopeChoice::Selection,
            BulkScope::Files(selected.to_vec()).files(tree),
        ));
    }
    for patient in &tree.patients {
        if patient.key.is_patient() {
            let scope = BulkScope::Patient(patient.key.clone());
            let files = scope.files(tree);
            options.push(option(patient.label.clone(), ScopeChoice::Of(scope), files));
        }
        for study in &patient.studies {
            let scope = BulkScope::Study {
                patient: patient.key.clone(),
                uid: study.uid.clone(),
            };
            let files = scope.files(tree);
            options.push(option(study.label.clone(), ScopeChoice::Of(scope), files));
            for series in &study.series {
                let scope = BulkScope::Series(series.key.clone());
                let files = scope.files(tree);
                options.push(option(series.label.clone(), ScopeChoice::Of(scope), files));
            }
        }
    }
    options
}

/// The Check menu button's text: *Check: DICOM 2026c + BRTO-II + TPPC*.
pub fn check_text(profiles: &std::collections::BTreeSet<Profile>) -> String {
    let mut text = format!("Check: DICOM {EDITION}");
    for profile in profiles {
        text.push_str(" + ");
        text.push_str(profile.id());
    }
    text
}

/// The note under the summary panel's objects.
pub fn note_text(profiles: bool) -> String {
    let checked = if profiles {
        format!(
            "Checked against the DICOM Standard {EDITION} (always) and IHE-RO Technical Framework Rev 3.0."
        )
    } else {
        format!("Checked against the DICOM Standard {EDITION} (always).")
    };
    format!("{checked} Fixes go to pending changes; nothing changes until you save.")
}

/// Today's date, local, as the exported files state it: `2026-12-08`.
/// Empty in the web build, which exports nothing.
pub fn today() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        chrono::Local::now().format("%Y-%m-%d").to_string()
    }
    #[cfg(target_arch = "wasm32")]
    {
        String::new()
    }
}

/// *Export report…*: writes `report`, made on `date`, to `folder` as
/// `compliance-report.html` and `compliance-report.csv`, with ` (2)` and so
/// on when either name is taken there, ignoring case. Each is created new,
/// so no file is replaced; if the second cannot be written, the first is
/// removed. Returns the files written, or what went wrong.
pub fn export(
    report: &Report,
    date: &str,
    folder: &Path,
    fs: &dyn SaveFs,
) -> Result<(PathBuf, PathBuf), String> {
    let shown = sigiledit_model::workspace::display_path;
    let listing = fs
        .list(folder)
        .map_err(|error| format!("{}: {error}", shown(folder)))?;
    let (html, csv) = unique_pair(
        listing.iter().map(String::as_str),
        REPORT_STEM,
        ".html",
        ".csv",
    );
    let (html, csv) = (folder.join(html), folder.join(csv));
    fs.write_new(&html, report.to_html(date).as_bytes())
        .map_err(|error| format!("{}: {error}", shown(&html)))?;
    if let Err(error) = fs.write_new(&csv, report.to_csv(date).as_bytes()) {
        let _ = fs.remove_file(&html);
        return Err(format!("{}: {error}", shown(&csv)));
    }
    Ok((html, csv))
}

/// What the table's model draws its rows from.
#[derive(Default)]
struct Shown {
    report: Rc<Report>,
    /// The report's rows shown, by index, in order.
    visible: Vec<usize>,
    /// The object column's text of each file.
    objects: HashMap<FileId, String>,
    /// The Fix button's label of each failed row that has a fix, by row.
    fixes: HashMap<usize, String>,
}

/// The results table's rows: each made from the report when the list asks
/// for it, so a large report costs only the rows on screen.
#[derive(Default)]
pub struct ComplianceRows {
    shown: RefCell<Shown>,
    notify: ModelNotify,
}

impl ComplianceRows {
    fn set(&self, shown: Shown) {
        *self.shown.borrow_mut() = shown;
        self.notify.reset();
    }
}

impl Model for ComplianceRows {
    type Data = ComplianceRow;

    fn row_count(&self) -> usize {
        self.shown.borrow().visible.len()
    }

    fn row_data(&self, row: usize) -> Option<ComplianceRow> {
        let shown = self.shown.borrow();
        let index = *shown.visible.get(row)?;
        let data = shown.report.rows.get(index)?;
        let object = shown.objects.get(&data.file).cloned().unwrap_or_default();
        let fix = shown.fixes.get(&index).cloned().unwrap_or_default();
        Some(ui_row(data, &object, &fix))
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

/// One row as the window draws it.
fn ui_row(row: &ReportRow, object: &str, fix: &str) -> ComplianceRow {
    let result = match row.verdict {
        Verdict::Failed => ComplianceResult::Failed,
        Verdict::NotChecked => ComplianceResult::NotChecked,
        Verdict::Passed => ComplianceResult::Passed,
    };
    let rule = row.rule_text();
    let tag = row.tag();
    let attribute = row.attribute_name();
    let mut accessible = format!(
        "{}: {object} · {}, {rule}, {}, {tag} {attribute}",
        row.verdict.text(),
        row.origin(),
        row.section()
    );
    if !row.reason.is_empty() {
        accessible.push_str(&format!(" ({})", row.reason));
    }
    ComplianceRow {
        result,
        result_text: row.verdict.text().into(),
        object: object.into(),
        origin: row.origin().into(),
        rule: rule.into(),
        section: row.section().into(),
        has_link: !row.url().is_empty(),
        tag: tag.into(),
        attribute: attribute.into(),
        reason: row.reason.as_str().into(),
        fix: fix.into(),
        accessible: accessible.into(),
    }
}

/// The Compliance view's state.
pub struct ComplianceViewState {
    scope: ScopeChoice,
    options: Vec<ScopeOption>,
    /// The entry of `options` in effect.
    chosen: usize,
    filter: ReportFilter,
    /// The report shown, naming objects as the patient tree does.
    report: Rc<Report>,
    /// Whether the report is of results checked: false before any.
    has_report: bool,
    /// The fix of each failed row that has one, by row.
    fixes: HashMap<usize, (Finding, Fix)>,
    /// The report's rows shown, by index.
    visible: Vec<usize>,
    /// Whether a check is under way, or the results shown are of the files
    /// as they were.
    checking: bool,
    /// Whether any file is open.
    has_files: bool,
    /// The patients of the scope, for the summary's sub-line.
    patients: String,
    rows: Rc<ComplianceRows>,
    scopes: Rc<VecModel<SharedString>>,
    objects: Rc<VecModel<ComplianceObject>>,
}

impl Default for ComplianceViewState {
    fn default() -> Self {
        ComplianceViewState {
            scope: ScopeChoice::All,
            options: Vec::new(),
            chosen: 0,
            filter: ReportFilter::All,
            report: Rc::default(),
            has_report: false,
            fixes: HashMap::new(),
            visible: Vec::new(),
            checking: false,
            has_files: false,
            patients: String::new(),
            rows: Rc::default(),
            scopes: Rc::default(),
            objects: Rc::default(),
        }
    }
}

impl ComplianceViewState {
    /// Nothing shown yet: every open file, all rules.
    pub fn new() -> Self {
        Self::default()
    }

    /// The table's rows, for the window: the same model for the life of
    /// the state.
    pub fn rows_model(&self) -> ModelRc<ComplianceRow> {
        ModelRc::from(self.rows.clone())
    }

    /// The Scope menu's entries, for the window.
    pub fn scopes_model(&self) -> ModelRc<SharedString> {
        ModelRc::from(self.scopes.clone())
    }

    /// The summary panel's objects, for the window.
    pub fn objects_model(&self) -> ModelRc<ComplianceObject> {
        ModelRc::from(self.objects.clone())
    }

    /// View › Compliance: covers the files selected in the patient tree
    /// when there are any, otherwise every open file.
    pub fn open(&mut self, selected: &[FileId]) {
        self.scope = if selected.is_empty() {
            ScopeChoice::All
        } else {
            ScopeChoice::Selection
        };
    }

    /// The Scope menu's entries.
    pub fn options(&self) -> &[ScopeOption] {
        &self.options
    }

    /// The Scope menu's entry in effect.
    pub fn scope(&self) -> Option<&ScopeOption> {
        self.options.get(self.chosen)
    }

    /// Chooses the Scope menu's entry at `index`. Returns whether it is
    /// one; the report is made again on the next refresh.
    pub fn choose_scope(&mut self, index: usize) -> bool {
        match self.options.get(index) {
            Some(option) => {
                self.scope = option.choice.clone();
                self.chosen = index;
                true
            }
            None => false,
        }
    }

    /// *Failed only* (`true`) or *All rules*.
    pub fn set_failed_only(&mut self, failed_only: bool) {
        self.filter = if failed_only {
            ReportFilter::FailedOnly
        } else {
            ReportFilter::All
        };
        self.show();
    }

    /// Whether *Failed only* is pressed.
    pub fn failed_only(&self) -> bool {
        self.filter == ReportFilter::FailedOnly
    }

    /// The report shown.
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// The files of the scope in effect, in the patient tree's order.
    pub fn files(&self) -> &[FileId] {
        self.scope().map_or(&[], |option| &option.files)
    }

    /// The row shown at `index`.
    pub fn row(&self, index: usize) -> Option<&ReportRow> {
        self.report.rows.get(*self.visible.get(index)?)
    }

    /// The fix of the row shown at `index`, with the warning it fixes,
    /// when it failed and has one.
    pub fn fix(&self, index: usize) -> Option<(FileId, &Finding, &Fix)> {
        let at = *self.visible.get(index)?;
        let (finding, fix) = self.fixes.get(&at)?;
        Some((self.report.rows[at].file, finding, fix))
    }

    /// Lists the scope's entries again from `workspace` as `tree` groups it,
    /// and makes the report again from `results` when there are any; with
    /// none, the last report stays, shown as checking. `checking` says a
    /// check is under way or the results are of the files as they were.
    pub fn refresh(
        &mut self,
        workspace: &Workspace,
        tree: &PatientTree,
        selected: &[FileId],
        results: Option<&Results>,
        checking: bool,
    ) {
        self.options = scope_options(workspace, tree, selected);
        self.chosen = self
            .options
            .iter()
            .position(|option| option.choice == self.scope)
            .unwrap_or(0);
        if self.chosen == 0 {
            self.scope = ScopeChoice::All;
        }
        self.has_files = !workspace.files().is_empty();
        self.checking = checking || results.is_none();
        let files = self.files().to_vec();
        self.patients = patients_text(tree, &files);
        if let Some(results) = results {
            let report = Report::new(results, workspace, tree, &files, true);
            self.fixes = report
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.verdict == Verdict::Failed)
                .filter_map(|(index, row)| {
                    let finding = row.findings.first()?;
                    let fix = fix_for(workspace, row.file, finding)?;
                    Some((index, (finding.clone(), fix)))
                })
                .collect();
            self.report = Rc::new(report);
            self.has_report = true;
        }
        self.scopes.set_vec(
            self.options
                .iter()
                .map(|option| SharedString::from(option.text()))
                .collect::<Vec<_>>(),
        );
        let report = &self.report;
        self.objects.set_vec(
            report
                .summary
                .objects
                .iter()
                .map(|object| ComplianceObject {
                    label: report.labels.object(&object.object).into(),
                    score: format!("{}/{}", object.passed, object.checked()).into(),
                    failed: object.failed > 0,
                })
                .collect::<Vec<_>>(),
        );
        self.show();
    }

    /// Lists the rows the filter shows again.
    fn show(&mut self) {
        let report = &self.report;
        self.visible = report
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.filter.shows(row))
            .map(|(index, _)| index)
            .collect();
        // A series' rows name the file too, as its label covers them all.
        let mut objects = HashMap::new();
        for object in &report.summary.objects {
            let label = report.labels.object(&object.object);
            for &file in &object.files {
                let text = match (object.files.len() > 1, report.labels.file(file)) {
                    (true, Some(location)) => {
                        let name = location.rsplit(['/', '\\']).next().unwrap_or(location);
                        format!("{label} · {name}")
                    }
                    _ => label.to_owned(),
                };
                objects.insert(file, text);
            }
        }
        self.rows.set(Shown {
            report: report.clone(),
            visible: self.visible.clone(),
            objects,
            fixes: self
                .fixes
                .iter()
                .map(|(&index, (_, fix))| (index, fix.label()))
                .collect(),
        });
    }

    /// The Scope menu button's text: *Scope: Planning (4 objects)*.
    pub fn scope_text(&self) -> String {
        match self.scope() {
            Some(option) => format!("Scope: {}", option.text()),
            None => "Scope: All open files (0 objects)".to_owned(),
        }
    }

    /// The summary's sub-line: the scope's patient, or how many, then the
    /// scope's name and object count.
    pub fn subline(&self) -> String {
        let scope = match self.scope() {
            Some(option) => format!(
                "{}, {}",
                option.name,
                count_text(option.objects, "object", "objects")
            ),
            None => String::new(),
        };
        match (self.patients.is_empty(), scope.is_empty()) {
            (true, _) => scope,
            (false, true) => self.patients.clone(),
            (false, false) => format!("{} · {scope}", self.patients),
        }
    }

    /// What the table says in place of its rows; empty when it has rows.
    pub fn message(&self) -> &'static str {
        if !self.has_files {
            NO_FILES
        } else if !self.has_report {
            CHECKING
        } else if self.files().is_empty() {
            EMPTY_SCOPE
        } else if self.visible.is_empty() && self.failed_only() {
            NOTHING_FAILED
        } else {
            ""
        }
    }

    /// Whether *Export report…* can export: a report with rows, of the
    /// files as they are now with the profiles selected now (no check under
    /// way), outside the web build.
    pub fn can_export(&self) -> bool {
        !cfg!(target_arch = "wasm32")
            && self.has_report
            && !self.checking
            && self.report.is_exportable()
    }

    /// Sets everything the view shows but the rows, the scopes and the
    /// objects, which are refilled in place. `profiles` are those selected
    /// in Tools › Compliance Profiles.
    pub fn sync(&self, window: &AppWindow, profiles: &std::collections::BTreeSet<Profile>) {
        let summary = &self.report.summary;
        window.set_compliance_check_text(check_text(profiles).into());
        window.set_compliance_edition(format!("DICOM {EDITION}").into());
        window.set_compliance_scope_text(self.scope_text().into());
        window.set_compliance_scope_index(self.chosen as i32);
        window.set_compliance_failed_only(self.failed_only());
        window.set_compliance_headline(summary.headline().into());
        window.set_compliance_headline_ok(summary.failed == 0);
        window.set_compliance_subline(self.subline().into());
        window.set_compliance_passed(summary.passed.to_string().into());
        window.set_compliance_failed(summary.failed.to_string().into());
        window.set_compliance_not_checked(summary.not_checked.to_string().into());
        window.set_compliance_note(note_text(!profiles.is_empty()).into());
        window.set_compliance_message(self.message().into());
        window.set_compliance_checking(self.checking && self.has_files);
        window.set_compliance_can_export(self.can_export());
        window.set_compliance_export_reason(
            if cfg!(target_arch = "wasm32") {
                NO_EXPORT_ON_WEB
            } else {
                ""
            }
            .into(),
        );
        window.set_compliance_identifiers_warning(IDENTIFIERS_WARNING.into());
    }
}

/// The scope's patient as the patient tree names it, or how many patients
/// it covers; empty when it covers none.
fn patients_text(tree: &PatientTree, files: &[FileId]) -> String {
    let wanted: HashSet<FileId> = files.iter().copied().collect();
    let names: Vec<&str> = tree
        .patients
        .iter()
        .filter(|patient| {
            patient
                .studies
                .iter()
                .flat_map(|study| &study.series)
                .flat_map(|series| &series.instances)
                .any(|instance| wanted.contains(&instance.id))
        })
        .map(|patient| patient.label.as_str())
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        many => count_text(many.len(), "patient", "patients"),
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use slint::Model;

    use super::*;
    use crate::Session;
    use crate::test_support::{FakePicker, SessionDir, open_session};
    use sigiledit_model::compliance::report::{CONTAINS_IDENTIFIERS, IDENTIFIERS_LEFT_OUT};
    use sigiledit_model::{NodePath, Place};
    use sigiledit_save::StdSaveFs;

    /// The small synthetic session, opened with `picker`, with BRTO-II and
    /// TPPC selected.
    fn opened(test: &str, picker: Rc<FakePicker>) -> (SessionDir, Session) {
        let dir = SessionDir::new(test);
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_choose_profile("BRTO-II".into(), true);
        window.invoke_choose_profile("TPPC".into(), true);
        (dir, session)
    }

    fn ui_rows(session: &Session) -> Vec<ComplianceRow> {
        session.window().get_compliance_rows().iter().collect()
    }

    /// Clicks the patient tree's row whose label starts with `label`.
    fn click_tree_row(session: &Session, label: &str) {
        let index = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.label.starts_with(label))
            .unwrap_or_else(|| panic!("a tree row {label:?}"))
            .index;
        session.window().invoke_tree_row_clicked(index);
    }

    // Story 1044: *Selected files* covers exactly the files the patient
    // tree's selection covers, when it mixes levels across two patients:
    // the HNC_001-shaped patient whole, and one file of another.
    #[test]
    fn selected_files_covers_a_mixed_selection_across_patients() {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        let dir = SessionDir::with_files(
            "compliance-mixed-selection",
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        test_corpus::write_files(
            test_corpus::patient_session(
                41,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::SECOND_PATIENT,
            ),
            &dir.path("second"),
        )
        .unwrap();
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient"), dir.path("second")]);
        let window = session.window();
        let rows: Vec<_> = window.get_tree_rows().iter().collect();
        let plan = rows
            .iter()
            .find(|row| row.label == "rtplan-01.dcm")
            .unwrap()
            .index;
        window.invoke_tree_row_clicked(0);
        window.invoke_tree_row_ctrl_clicked(plan);
        let selected: HashSet<FileId> = session.selected_files().into_iter().collect();
        assert_eq!(selected.len(), 6 + 1 + 3 + 3 + 1);
        window.invoke_open_compliance();
        assert_eq!(window.get_compliance_scope_index(), 1);
        let report = session.compliance_report();
        let files: HashSet<FileId> = report.rows.iter().map(|row| row.file).collect();
        assert_eq!(files, selected);
    }

    /// The names in `folder`, sorted.
    fn listing(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // @req-13.3 @unit: View › Compliance (Ctrl+4) shows the view; Tools ›
    // Check Compliance… (F7) shows it and checks every file again.
    #[test]
    fn view_compliance_and_check_compliance_open_the_view() {
        let (_dir, session) = opened("compliance-open", Rc::default());
        let window = session.window();
        assert!(!session.main_view_is_compliance());
        window.invoke_open_compliance();
        assert!(session.main_view_is_compliance());
        assert!(!session.compliance_report().rows.is_empty());
        let shown = session.compliance().unwrap();

        // The Tag tree tab goes back.
        window.set_main_view(crate::ui::MainView::Tags);
        window.invoke_check_compliance();
        assert!(session.main_view_is_compliance());
        let checked = session.compliance().unwrap();
        assert!(!Rc::ptr_eq(&shown, &checked), "checked again");
        assert_eq!(checked.revision(), session.workspace().revision());
        assert_eq!(*checked.options(), *shown.options());
    }

    // Bug 1035: in a tall window the Result panel is packed to the top: its
    // headline, counts and object list keep their own heights rather than
    // spreading down the window.
    #[test]
    fn the_result_panel_is_packed_to_the_top() {
        use crate::test_support::find;
        use slint::ComponentHandle;
        let (_dir, session) = opened("compliance-packed", Rc::default());
        let window = session.window();
        window
            .window()
            .set_size(slint::LogicalSize::new(1440.0, 1200.0));
        window.invoke_open_compliance();
        slint::platform::update_timers_and_animations();
        let summary = find(window, "Summary");
        let result = find(window, "Result");
        let objects = find(window, "Objects");
        let top = summary.absolute_position().y;
        assert!(result.absolute_position().y - top < 80.0);
        // RESULT, the headline, the subline, the counts and OBJECTS take
        // about 200 px at their own heights.
        assert!(
            objects.absolute_position().y - top < 280.0,
            "the object list starts at {} in a panel from {top}",
            objects.absolute_position().y
        );
        assert!(summary.size().height > 900.0, "the panel itself fills");
    }

    // @req-13.3 @unit: Re-check runs the checks again, for the profiles
    // selected now, and the view shows the new results.
    #[test]
    fn re_check_checks_again_for_the_profiles_selected_now() {
        let (_dir, session) = opened("compliance-recheck", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        let before = session.compliance().unwrap();
        window.invoke_compliance_recheck();
        let after = session.compliance().unwrap();
        assert!(!Rc::ptr_eq(&before, &after));
        assert_eq!(after.options().profile_ids(), ["BRTO-II", "TPPC"]);
        assert_eq!(
            session.compliance_report().rows.len(),
            ui_rows(&session).len()
        );
        assert!(!window.get_compliance_checking());
    }

    // @req-13.3 @unit: the Check menu button names the bundled edition and
    // the profiles selected, and follows Tools › Compliance Profiles.
    #[test]
    fn the_check_button_names_the_edition_and_the_profiles() {
        let (_dir, session) = opened("compliance-check-text", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        assert_eq!(
            window.get_compliance_check_text(),
            format!("Check: DICOM {EDITION} + BRTO-II + TPPC")
        );
        assert_eq!(window.get_compliance_edition(), format!("DICOM {EDITION}"));
        window.invoke_choose_profile("TPPC".into(), false);
        assert_eq!(
            window.get_compliance_check_text(),
            format!("Check: DICOM {EDITION} + BRTO-II")
        );
        // Only DICOM and BRTO-II rules are listed now.
        let origins: HashSet<String> = ui_rows(&session)
            .iter()
            .map(|row| row.origin.to_string())
            .collect();
        assert_eq!(
            origins,
            HashSet::from(["DICOM".to_owned(), "BRTO-II".to_owned()])
        );
        assert!(window.get_compliance_note().contains("IHE-RO"));
        window.invoke_choose_profile("BRTO-II".into(), false);
        assert_eq!(
            window.get_compliance_check_text(),
            format!("Check: DICOM {EDITION}")
        );
        assert!(!window.get_compliance_note().contains("IHE-RO"));
    }

    /// Opens the Check menu and gives its row for the profile `id`.
    fn check_menu_row(window: &AppWindow, id: &str) -> i_slint_backend_testing::ElementHandle {
        use i_slint_backend_testing::ElementHandle;
        use i_slint_core::items::AccessibleRole;
        ElementHandle::find_by_accessible_label(window, "Check")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .expect("the Check menu button")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
        ElementHandle::find_by_accessible_label(window, id)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
            .unwrap_or_else(|| panic!("the Check menu's {id} row"))
    }

    // Story 1047: ticking or unticking BRTO-II, MMRO-III or TPPC in the
    // Check menu turns the profile on or off, checks again with it, and
    // the ticks Tools › Compliance Profiles shows follow.
    #[test]
    fn the_check_menu_turns_each_profile_on_or_off_and_checks_again() {
        let (_dir, session) = opened("compliance-check-menu", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        let ticks = |window: &AppWindow| {
            [
                window.get_brto_ii_ticked(),
                window.get_mmro_iii_ticked(),
                window.get_tppc_ticked(),
            ]
        };
        for (index, id) in ["BRTO-II", "MMRO-III", "TPPC"].into_iter().enumerate() {
            let profile = Profile::from_id(id).unwrap();
            for _ in 0..2 {
                let was = session.compliance_profiles().contains(&profile);
                let text = window.get_compliance_check_text();
                let row = check_menu_row(window, id);
                assert_eq!(row.accessible_checked(), Some(was), "{id}");
                assert_eq!(row.accessible_enabled(), Some(true), "{id}");
                row.mock_single_click(slint::platform::PointerEventButton::Left);
                slint::platform::update_timers_and_animations();
                let profiles = session.compliance_profiles();
                assert_eq!(profiles.contains(&profile), !was, "{id}");
                // Checked again with the profiles now selected.
                let results = session.compliance().expect("results");
                assert_eq!(results.options().profiles, profiles, "{id}");
                assert_ne!(window.get_compliance_check_text(), text, "{id}");
                assert_eq!(
                    window.get_compliance_check_text().contains(id),
                    !was,
                    "{id}"
                );
                let origins: HashSet<String> = ui_rows(&session)
                    .iter()
                    .map(|row| row.origin.to_string())
                    .collect();
                assert_eq!(origins.contains(id), !was, "{id}: {origins:?}");
                // Tools › Compliance Profiles shows the same.
                assert_eq!(ticks(window)[index], !was, "{id}");
                // The menu shows the tick it set.
                let row = check_menu_row(window, id);
                assert_eq!(row.accessible_checked(), Some(!was), "{id}");
                close_popup(window);
            }
        }
        // The edition is always checked, and is not a choice.
        let edition = check_menu_row(window, &format!("DICOM {EDITION} (always checked)"));
        assert_eq!(edition.accessible_checked(), Some(true));
        assert_eq!(edition.accessible_enabled(), Some(false));
        close_popup(window);
        // The footer sends the user to Tools for the details.
        check_menu_row(window, "TPPC");
        assert!(crate::test_support::exists(
            window,
            "Details in Tools › Compliance Profiles"
        ));
        close_popup(window);
    }

    /// Presses Esc, which closes an open popup.
    fn close_popup(window: &AppWindow) {
        use slint::ComponentHandle;
        use slint::platform::WindowEvent;
        let escape = SharedString::from(slint::platform::Key::Escape);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: escape.clone(),
        });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: escape });
        slint::platform::update_timers_and_animations();
    }

    // @req-13.3 @unit: the Scope menu offers every open file, the
    // selection, the patient, the study and each series; the view opens on
    // the selection, and another choice changes the rows and the counts.
    #[test]
    fn the_scope_menu_changes_the_rows_and_the_counts() {
        let (_dir, session) = opened("compliance-scope", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        assert_eq!(
            window.get_compliance_scope_text(),
            "Scope: All open files (6 objects)"
        );
        let scopes: Vec<String> = window
            .get_compliance_scopes()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(scopes[0], "All open files (6 objects)");
        assert!(scopes.iter().any(|s| s.starts_with("CT-Sim")), "{scopes:?}");
        assert!(scopes.iter().any(|s| s.starts_with("RTPLAN")), "{scopes:?}");
        let all = session.compliance_report();
        assert_eq!(all.summary.objects.len(), 6);

        // With a series selected, the view opens on it.
        window.set_main_view(crate::ui::MainView::Tags);
        click_tree_row(&session, "RTPLAN");
        window.invoke_open_compliance();
        assert_eq!(
            window.get_compliance_scope_text(),
            "Scope: Selected files (1 object)"
        );
        assert_eq!(window.get_compliance_scope_index(), 1);
        let plan = session.compliance_report();
        let files: HashSet<FileId> = plan.rows.iter().map(|row| row.file).collect();
        assert_eq!(files.len(), 1);
        assert!(plan.rows.len() < all.rows.len());

        // Choose the CT series: only its files' rows, and counts that match.
        // The menu now lists the selection second.
        let ct = window
            .get_compliance_scopes()
            .iter()
            .position(|s| s.starts_with("CT-Sim"))
            .unwrap();
        window.invoke_compliance_choose_scope(ct as i32);
        assert!(
            window
                .get_compliance_scope_text()
                .starts_with("Scope: CT-Sim")
        );
        let report = session.compliance_report();
        assert_eq!(report.summary.objects.len(), 1);
        let rows = ui_rows(&session);
        assert_eq!(rows.len(), report.rows.len());
        let count = |result| rows.iter().filter(|row| row.result == result).count();
        assert_eq!(
            window.get_compliance_failed(),
            count(ComplianceResult::Failed).to_string()
        );
        assert_eq!(
            window.get_compliance_passed(),
            count(ComplianceResult::Passed).to_string()
        );
        assert_eq!(
            window.get_compliance_not_checked(),
            count(ComplianceResult::NotChecked).to_string()
        );
        let objects: Vec<ComplianceObject> = window.get_compliance_objects().iter().collect();
        assert_eq!(objects.len(), 1);
        assert_eq!(
            objects[0].score,
            format!(
                "{}/{}",
                count(ComplianceResult::Passed),
                count(ComplianceResult::Passed) + count(ComplianceResult::Failed)
            )
        );
        assert!(objects[0].label.starts_with("CT-Sim · 3 images"));
        // A series' rows name each file.
        assert!(rows.iter().all(|row| row.object.contains(".dcm")));
        assert!(window.get_compliance_subline().contains("CT-Sim"));
    }

    // @req-13.3 @unit: Failed only lists the failed rows, All rules every
    // row; each row names its object, origin, rule, source and attribute.
    #[test]
    fn failed_only_lists_the_failed_rows() {
        let (_dir, session) = opened("compliance-filter", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        let all = ui_rows(&session);
        assert!(!window.get_compliance_failed_only());
        window.invoke_compliance_show_failed_only(true);
        assert!(window.get_compliance_failed_only());
        let failed = ui_rows(&session);
        assert!(!failed.is_empty());
        assert!(
            failed
                .iter()
                .all(|row| row.result == ComplianceResult::Failed)
        );
        assert_eq!(
            failed.len().to_string(),
            window.get_compliance_failed().to_string()
        );
        let row = &failed[0];
        assert_eq!(row.result_text, "Failed");
        assert!(!row.object.is_empty() && !row.origin.is_empty() && !row.rule.is_empty());
        assert!(row.has_link && !row.section.is_empty());
        assert!(row.tag.starts_with('(') && !row.attribute.is_empty());
        window.invoke_compliance_show_failed_only(false);
        assert_eq!(ui_rows(&session).len(), all.len());
        assert_eq!(window.get_compliance_message(), "");
    }

    // @req-13.3 @unit: a failed row's Source is its finding's citation and
    // link, so a person name's component groups show PS3.5 6.2.1, as the
    // finding cites it, though its VR rule names 6.2.
    #[test]
    fn a_failed_rows_source_is_its_findings_citation() {
        let rule = std::sync::Arc::new(sigiledit_model::Rule {
            id: sigiledit_model::RuleId("dicom:vr:C.7-3|(0008,0090)".to_owned()),
            origin: sigiledit_model::Origin::Dicom,
            check: sigiledit_model::CheckKind::Vr,
            summary: "Referring Physician's Name, VR PN".to_owned(),
            text: "each value of Referring Physician's Name must be a valid PN".to_owned(),
            section: "PS3.5 2026c · 6.2, Table 6.2-1".to_owned(),
            url: "https://dicom.nema.org/medical/dicom/2026c/output/html/part05.html#table_6.2-1"
                .to_owned(),
        });
        let finding = Finding {
            rule: rule.id.clone(),
            label: "VR".to_owned(),
            message: "\"A^B^C^D^E^F\" has 6 components".to_owned(),
            citation: "PS3.5 2026c · 6.2.1".to_owned(),
            url: "https://dicom.nema.org/medical/dicom/2026c/output/html/part05.html#sect_6.2.1"
                .to_owned(),
            place: Place::Element(NodePath::top(sigiledit_model::Part::Body, 3, 0x0008_0090)),
        };
        let mut row = ReportRow {
            file: FileId(0),
            object: ObjectId::File(FileId(0)),
            verdict: Verdict::Failed,
            reason: "VR".to_owned(),
            rule,
            attribute: 0x0008_0090,
            findings: vec![finding],
        };
        let ui = ui_row(&row, "RT Plan 1", "");
        assert_eq!(ui.section, "PS3.5 2026c · 6.2.1");
        assert!(ui.has_link);
        assert!(
            ui.accessible.contains(", PS3.5 2026c · 6.2.1, "),
            "{}",
            ui.accessible
        );

        // Passed, it shows the rule's.
        row.verdict = Verdict::Passed;
        row.reason.clear();
        row.findings.clear();
        let ui = ui_row(&row, "RT Plan 1", "");
        assert_eq!(ui.section, "PS3.5 2026c · 6.2, Table 6.2-1");
    }

    // @req-13.3 @unit: Go to tag shows the Tags view at the attribute: the
    // row of an attribute the file lacks, or the element of a rule met.
    #[test]
    fn go_to_tag_lands_on_the_attribute() {
        let (_dir, session) = opened("compliance-go-to-tag", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        let report = session.compliance_report();

        // A failed row of a missing attribute: its *(missing)* row.
        let (index, row) = report
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| {
                matches!(row.findings.first().map(|f| &f.place), Some(Place::Missing { target, .. }) if target.item.is_none())
            })
            .expect("a missing attribute");
        let (file, attribute) = (row.file, row.attribute);
        window.invoke_compliance_go_to_tag(index as i32);
        assert!(!session.main_view_is_compliance());
        assert_eq!(session.shown_file(), Some(file));
        let selected = session.selected_tag().expect("a row selected");
        assert_eq!(selected.levels.last().unwrap().tag, attribute);
        let tag_rows: Vec<_> = window.get_tag_rows().iter().collect();
        assert!(
            tag_rows
                .iter()
                .any(|r| r.missing && r.tag == sigiledit_model::tags::rows::tag_text(attribute))
        );

        // A passed row: the first element with its tag.
        window.invoke_open_compliance();
        let report = session.compliance_report();
        let (index, row) = report
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.verdict == Verdict::Passed && row.attribute == 0x0008_0060)
            .expect("Modality met");
        let file = row.file;
        window.invoke_compliance_go_to_tag(index as i32);
        assert_eq!(session.shown_file(), Some(file));
        let selected: NodePath = session.selected_tag().expect("a row selected");
        assert_eq!(selected.levels.len(), 1);
        assert_eq!(selected.levels[0].tag, 0x0008_0060);
    }

    // @req-13.2 @req-13.3 @unit: a failed row whose fix is clear offers it;
    // pressed, it adds one pending change, and nothing is written.
    #[test]
    fn a_rows_fix_adds_a_pending_change() {
        let (dir, session) = opened("compliance-fix", Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        let rows = ui_rows(&session);
        let index = rows
            .iter()
            .position(|row| !row.fix.is_empty())
            .expect("a row with a fix");
        assert_eq!(rows[index].result, ComplianceResult::Failed);
        let before = listing(&dir.path("patient"));
        window.invoke_compliance_fix(index as i32);
        assert_eq!(session.workspace().pending().len(), 1);
        assert!(window.get_can_undo());
        assert_eq!(listing(&dir.path("patient")), before);
        // The view follows the pending fix.
        assert_eq!(
            session.compliance().unwrap().revision(),
            session.workspace().revision()
        );
        assert!(session.main_view_is_compliance());
    }

    // @req-13.3 @unit: Export report writes an HTML and a CSV file, with
    // ` (2)` when a name is taken there whatever its case, replaces nothing
    // and writes nothing else.
    #[test]
    fn export_writes_two_new_files_beside_what_is_there() {
        let (_dir, session) = opened("compliance-export-names", Rc::default());
        session.window().invoke_open_compliance();
        let report = session.compliance_report();
        let out = SessionDir::empty("compliance-export-names-out");
        let folder = out.path("reports");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("COMPLIANCE-REPORT.HTML"), "taken").unwrap();

        let (html, csv) = export(&report, "2026-12-08", &folder, &StdSaveFs).unwrap();
        assert_eq!(html, folder.join("compliance-report (2).html"));
        assert_eq!(csv, folder.join("compliance-report (2).csv"));
        assert_eq!(
            std::fs::read_to_string(folder.join("COMPLIANCE-REPORT.HTML")).unwrap(),
            "taken"
        );
        let text = std::fs::read_to_string(&csv).unwrap();
        assert!(text.starts_with(&format!("DICOM edition,{EDITION}\n")));
        assert!(text.contains("Date,2026-12-08"));
        assert!(std::fs::read_to_string(&html).unwrap().contains("<table>"));
        assert_eq!(listing(&folder).len(), 3);

        // Again: two more files, none replaced.
        let (html, csv) = export(&report, "2026-12-08", &folder, &StdSaveFs).unwrap();
        assert_eq!(html, folder.join("compliance-report (3).html"));
        assert_eq!(csv, folder.join("compliance-report (3).csv"));
        assert_eq!(listing(&folder).len(), 5);
    }

    // @req-13.3 @unit: *Choose folder…* in the export dialog asks for a
    // folder and writes the report there, leaving out patient identifiers
    // when ticked; cancelling the folder writes nothing.
    #[test]
    fn the_export_dialog_writes_to_the_folder_picked() {
        let out = SessionDir::empty("compliance-export-dialog-out");
        let picker = Rc::new(FakePicker {
            report_folder: Some(out.path("")),
            ..FakePicker::default()
        });
        let (_dir, session) = opened("compliance-export-dialog", picker.clone());
        let window = session.window();
        window.invoke_open_compliance();
        assert!(window.get_compliance_can_export());
        assert_eq!(
            window.get_compliance_identifiers_warning(),
            IDENTIFIERS_WARNING
        );

        window.set_compliance_export_open(true);
        window.invoke_compliance_export(true);
        assert!(!window.get_compliance_export_open());
        assert_eq!(picker.calls.get(), 1);
        assert_eq!(
            listing(&out.path("")),
            ["compliance-report.csv", "compliance-report.html"]
        );
        let csv = std::fs::read_to_string(out.path("compliance-report.csv")).unwrap();
        assert!(csv.contains(IDENTIFIERS_LEFT_OUT));
        assert!(!csv.contains("SYNTHETIC^CORPUS"));
        assert!(!csv.contains("rtplan-01.dcm"));
        assert_eq!(window.get_dictionary_error_title(), "Report exported");

        // With identifiers: the patient and the files are named.
        window.invoke_compliance_export(false);
        let csv = std::fs::read_to_string(out.path("compliance-report (2).csv")).unwrap();
        assert!(csv.contains(CONTAINS_IDENTIFIERS));
        assert!(csv.contains("SYNTHETIC^CORPUS"));
        assert!(csv.contains("rtplan-01.dcm"));
        assert_eq!(listing(&out.path("")).len(), 4);
    }

    #[test]
    fn nothing_is_written_when_no_folder_is_picked() {
        let picker = Rc::new(FakePicker::default());
        let (dir, session) = opened("compliance-export-cancel", picker.clone());
        let window = session.window();
        window.invoke_open_compliance();
        let before = listing(&dir.path(""));
        window.invoke_compliance_export(true);
        assert_eq!(picker.calls.get(), 1);
        assert_eq!(listing(&dir.path("")), before);
    }

    #[test]
    fn with_no_files_the_view_says_so_and_cannot_export() {
        let session = open_session(Rc::default());
        let window = session.window();
        window.invoke_open_compliance();
        assert_eq!(window.get_compliance_message(), NO_FILES);
        assert!(!window.get_compliance_can_export());
        assert_eq!(window.get_compliance_headline(), "No rules failed");
        assert!(window.get_compliance_headline_ok());
        assert!(ui_rows(&session).is_empty());
    }

    #[test]
    fn today_is_a_date() {
        let date = today();
        assert_eq!(date.len(), 10);
        assert!(date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 {
            b == b'-'
        } else {
            b.is_ascii_digit()
        }));
    }
}
