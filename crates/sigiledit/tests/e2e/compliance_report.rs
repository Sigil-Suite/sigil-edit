// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the compliance report: the two `@e2e` scenarios of
//! requirement 13.3 (#623), and the Compliance view's header at the
//! minimum window in both themes. None is a smoke test, so none runs in the
//! pull-request gate. They run on the synthetic patient written to a
//! temporary folder, and compare texts, never paths.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, Opener, Picker};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, ComplianceResult, ComplianceRow, ThemeChoice};
use sigiledit_dicom::{Element, Value};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, SessionSpec};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A temporary folder, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-compliance-report-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A picker that picks only the report's folder, and counts its calls.
#[derive(Default)]
struct ReportPicker {
    folder: RefCell<Option<PathBuf>>,
    calls: Cell<usize>,
}

impl Picker for ReportPicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_folder(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn pick_csv_save(&self) -> Option<PathBuf> {
        None
    }
    fn pick_report_folder(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.folder.borrow().clone()
    }
}

/// The synthetic patient, written to `dir`, open in SigilEdit at its
/// minimum window, 1024 × 700, with `picker`.
fn open(dir: &TempDir, picker: Rc<ReportPicker>) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let files = test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL);
    test_corpus::write_files(files, &dir.0.join("patient")).unwrap();
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker,
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    session
        .window()
        .window()
        .set_size(LogicalSize::new(1024.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.0.join("patient")]);
    session
}

/// The top of the Compliance view, under the menu bar.
fn view_top(window: &AppWindow) -> f32 {
    ElementHandle::find_by_accessible_label(window, "Compliance")
        .find(|element| element.accessible_role() == Some(AccessibleRole::Groupbox))
        .expect("the Compliance view")
        .absolute_position()
        .y
}

/// The control labelled `label` in the Compliance view's header: a view
/// tab of the window's view tab row right above it (bug 1035), or another
/// control in its 88 px.
fn header_control(window: &AppWindow, label: &str) -> ElementHandle {
    let top = view_top(window);
    let tab = matches!(label, "Tag tree" | "Compliance");
    ElementHandle::find_by_accessible_label(window, label)
        .find(|element| {
            let y = element.absolute_position().y - top;
            let size = element.size();
            if tab {
                element.accessible_role() == Some(AccessibleRole::Tab) && (-40.0..0.0).contains(&y)
            } else {
                (0.0..88.0).contains(&y) && size.width > 0.0 && size.height <= 48.0
            }
        })
        .unwrap_or_else(|| panic!("a header control labelled {label:?}"))
}

fn click(window: &AppWindow, label: &str) {
    header_control(window, label).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn ui_rows(window: &AppWindow) -> Vec<ComplianceRow> {
    window.get_compliance_rows().iter().collect()
}

/// Every value of `elements`, at any depth, that names the patient or an
/// instance: UIDs other than those the DICOM Standard defines, person
/// names, Patient ID and Patient's Birth Date.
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
                for value in String::from_utf8_lossy(bytes).split('\\') {
                    let value = value.trim_matches(|c| c == '\0' || c == ' ');
                    if !value.is_empty() && !value.starts_with("1.2.840.10008.") {
                        out.insert(value.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
}

/// @req-13.3 @e2e: The compliance report lists each rule per file.
#[test]
#[ignore = "e2e"]
fn the_compliance_report_lists_each_rule_per_file() {
    let dir = TempDir::new("lists");
    let session = open(&dir, Rc::default());
    let window = session.window();

    // Given BRTO-II is selected and the user chooses a set of objects.
    window.invoke_choose_profile("BRTO-II".into(), true);
    window.invoke_open_compliance();
    assert!(session.main_view_is_compliance());
    let scopes: Vec<String> = window
        .get_compliance_scopes()
        .iter()
        .map(|s| s.to_string())
        .collect();
    let plan = scopes
        .iter()
        .position(|s| s.starts_with("RTPLAN"))
        .expect("the plan in the Scope menu");
    let study = scopes
        .iter()
        .position(|s| s.starts_with("SYN1"))
        .expect("the study in the Scope menu");

    // When the user builds the compliance report for the study.
    window.invoke_compliance_choose_scope(study as i32);
    assert!(
        window
            .get_compliance_scope_text()
            .starts_with("Scope: SYN1")
    );

    // Then it lists each DICOM and BRTO-II rule as met or failed for each
    // file: one row per rule checked on each file of the scope.
    let results = session.compliance().expect("the files were checked");
    let report = session.compliance_report();
    let files: Vec<_> = session.workspace().files().iter().map(|f| f.id).collect();
    let expected: HashSet<_> = files
        .iter()
        .flat_map(|&file| results.of_file(file))
        .map(|result| (result.file, result.rule.id.clone()))
        .collect();
    let listed: HashSet<_> = report
        .rows
        .iter()
        .map(|row| (row.file, row.rule.id.clone()))
        .collect();
    assert_eq!(listed, expected);
    assert_eq!(listed.len(), report.rows.len(), "once each");
    let rows = ui_rows(window);
    assert_eq!(rows.len(), report.rows.len());
    let origins: HashSet<String> = rows.iter().map(|row| row.origin.to_string()).collect();
    assert_eq!(
        origins,
        HashSet::from(["DICOM".to_owned(), "BRTO-II".to_owned()])
    );
    assert!(
        rows.iter()
            .any(|row| row.result == ComplianceResult::Passed)
    );
    assert!(
        rows.iter()
            .any(|row| row.result == ComplianceResult::Failed)
    );

    // And each row links to its DICOM or IHE-RO section and names the
    // attribute.
    for row in &rows {
        assert!(row.has_link, "{}", row.accessible);
        let section = row.section.to_string();
        if row.origin == "DICOM" {
            // A VR rule cites PS3.5, and one of the File Meta Information's
            // VM rules PS3.10.
            assert!(
                ["PS3.3 ", "PS3.5 ", "PS3.10 "]
                    .iter()
                    .any(|part| section.starts_with(part)),
                "{section}"
            );
        } else {
            assert!(section.starts_with("IHE-RO BRTO-II"), "{section}");
        }
        assert!(row.tag.starts_with('(') && row.tag.ends_with(')'));
        assert!(!row.attribute.is_empty());
        assert!(!row.object.is_empty());
    }
    for row in &report.rows {
        assert!(row.url().starts_with("https://"), "{}", row.url());
    }

    // The summary's counts are the rows'.
    let count = |result| rows.iter().filter(|row| row.result == result).count();
    assert_eq!(
        window.get_compliance_failed(),
        count(ComplianceResult::Failed).to_string()
    );
    assert_eq!(
        window.get_compliance_passed(),
        count(ComplianceResult::Passed).to_string()
    );

    // Another set of objects changes the rows to that set.
    window.invoke_compliance_choose_scope(plan as i32);
    let plan_rows = session.compliance_report().rows;
    assert!(!plan_rows.is_empty() && plan_rows.len() < report.rows.len());
    let plan_file = plan_rows[0].file;
    assert!(plan_rows.iter().all(|row| row.file == plan_file));

    // Go to tag opens the Tags view at the attribute.
    let first = &plan_rows[0];
    let go = ElementHandle::find_by_accessible_label(window, "Go to tag")
        .find(|element| element.size().width > 0.0)
        .expect("a Go to tag link on screen");
    go.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert!(!session.main_view_is_compliance());
    assert_eq!(session.shown_file(), Some(first.file));
    let selected = session.selected_tag().expect("the attribute's row");
    assert_eq!(selected.levels.last().unwrap().tag, first.attribute);
}

/// @req-13.3 @e2e: The report can be exported.
#[test]
#[ignore = "e2e"]
fn the_report_can_be_exported() {
    let dir = TempDir::new("exports");
    let out = dir.0.join("reports");
    std::fs::create_dir_all(&out).unwrap();
    let picker = Rc::new(ReportPicker::default());
    *picker.folder.borrow_mut() = Some(out.clone());
    let session = open(&dir, picker.clone());
    let window = session.window();
    window.invoke_choose_profile("BRTO-II".into(), true);
    window.invoke_open_compliance();

    // When the user exports the compliance report, the dialog warns about
    // patient identifiers, with Leave out patient identifiers ticked.
    click(window, "Export report…");
    assert!(window.get_compliance_export_open());
    let warning = ElementHandle::find_by_accessible_label(window, "Patient identifiers warning")
        .next()
        .expect("the warning");
    assert!(
        warning
            .accessible_value()
            .unwrap()
            .contains("patient names, IDs, birth dates, UIDs, file names and attribute values")
    );
    let leave_out =
        ElementHandle::find_by_accessible_label(window, "Leave out patient identifiers")
            .next()
            .expect("the checkbox");
    assert_eq!(leave_out.accessible_checked(), Some(true));
    ElementHandle::find_by_accessible_label(window, "Choose folder…")
        .next()
        .expect("Choose folder…")
        .mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert_eq!(picker.calls.get(), 1);
    assert!(!window.get_compliance_export_open());

    // Then a file is written that can be attached to a ticket or sent to a
    // vendor: an HTML and a CSV file, and nothing else.
    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["compliance-report.csv", "compliance-report.html"]);
    let csv = std::fs::read_to_string(out.join("compliance-report.csv")).unwrap();
    let html = std::fs::read_to_string(out.join("compliance-report.html")).unwrap();

    // And it states the DICOM edition, the profiles checked and the date.
    let edition = sigiledit_standard::EDITION;
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], format!("DICOM edition,{edition}"));
    assert_eq!(lines[1], "Profiles,BRTO-II");
    let date = lines[2].strip_prefix("Date,").expect("the date");
    assert!(
        date.len() == 10 && date.as_bytes()[4] == b'-' && date.as_bytes()[7] == b'-',
        "{date}"
    );
    assert!(html.contains(&format!("<dd>{edition}</dd>")));
    assert!(html.contains("<dd>BRTO-II</dd>"));
    assert!(html.contains(&format!("<dd>{date}</dd>")));
    // One row per rule per file, each with its result, rule, source and
    // attribute.
    let report = session.compliance_report();
    assert_eq!(lines.len(), 6 + report.rows.len());
    assert!(html.contains("<a href=\"https://dicom.nema.org/"));

    // With identifiers left out, neither file names the patient, a UID or
    // a file, and each says so.
    let mut known = HashSet::new();
    for open in session.workspace().files() {
        identifiers_in(&open.file.body.elements, &mut known);
        known.insert(open.location.file_name());
    }
    known.insert(test_corpus::PATIENT_NAME.to_owned());
    known.insert(test_corpus::PATIENT_ID.to_owned());
    for identifier in &known {
        assert!(
            !csv.contains(identifier.as_str()),
            "{identifier} in the CSV"
        );
        assert!(
            !html.contains(identifier.as_str()),
            "{identifier} in the HTML"
        );
    }
    assert!(csv.contains("Patient identifiers were left out"));
    assert!(html.contains("Patient identifiers were left out"));
}

/// @req-13.3 @e2e: At the minimum window, 1024 × 700, every control of the
/// Compliance view's header is in the window, in the dark and light
/// themes.
#[test]
#[ignore = "e2e"]
fn every_header_control_is_in_the_minimum_window_in_both_themes() {
    let dir = TempDir::new("header");
    let session = open(&dir, Rc::default());
    let window = session.window();
    window.invoke_choose_profile("BRTO-II".into(), true);
    window.invoke_choose_profile("TPPC".into(), true);
    window.invoke_choose_profile("MMRO-III".into(), true);
    window.invoke_open_compliance();

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        window.invoke_choose_theme(theme);
        slint::platform::update_timers_and_animations();
        let mut seen: Vec<(f32, f32, f32, f32)> = Vec::new();
        for label in [
            "Tag tree",
            "Compliance",
            "Check",
            "Scope",
            "Failed only",
            "All rules",
            "Re-check",
            "Export report…",
        ] {
            let control = header_control(window, label);
            let (at, size) = (control.absolute_position(), control.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{label}");
            assert!(
                at.x >= 0.0 && at.x + size.width <= 1024.0 + 0.5,
                "{label} at {at:?}, {size:?}"
            );
            assert!(at.y >= 0.0 && at.y + size.height <= 700.0, "{label}");
            // No control covers another.
            for &(x, y, w, h) in &seen {
                let apart = at.x >= x + w - 0.5
                    || x >= at.x + size.width - 0.5
                    || at.y >= y + h - 0.5
                    || y >= at.y + size.height - 0.5;
                assert!(
                    apart || label == "Failed only" || label == "All rules",
                    "{label}"
                );
            }
            if label != "Failed only" && label != "All rules" {
                seen.push((at.x, at.y, size.width, size.height));
            }
        }
        // The header's texts are drawn.
        assert!(
            window
                .get_compliance_check_text()
                .ends_with("+ BRTO-II + MMRO-III + TPPC")
        );
        assert!(!window.get_compliance_headline().is_empty());
        // The table's rows are drawn too.
        assert!(!ui_rows(window).is_empty());
    }

    // In a window wide enough, as the design draws it at 1440 px, every
    // control is in one 48 px row.
    window.window().set_size(LogicalSize::new(1440.0, 900.0));
    slint::platform::update_timers_and_animations();
    let top = view_top(window);
    for label in [
        "Check",
        "Scope",
        "Failed only",
        "Re-check",
        "Export report…",
    ] {
        let control = header_control(window, label);
        let (at, size) = (control.absolute_position(), control.size());
        assert!(
            at.y - top < 16.0 && at.y + size.height - top <= 48.0,
            "{label} at {at:?}"
        );
        assert!(at.x + size.width <= 1440.0 + 0.5, "{label}");
    }
}
