// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the compliance checks: the `@e2e @smoke` scenario of
//! requirement 13.2 (#622) and the `@smoke` scenario of 13.0 (#620), smoke
//! tests that run in the pull-request gate, and the `@e2e` scenarios of 13.1
//! (#621) and of the warnings inside a closed sequence (#830), which do
//! not. All run on the synthetic corpus written to a
//! temporary folder. They compare tags and texts, never paths.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, PatientTreeRow, TagRowKind, TagTableRow, TreeRowKind};
use sigiledit_model::{CommandKind, Edit, ElementPath, PathStep, Source};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, generate};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The corpus's good files in a folder of their own, the good plan
/// replaced by `plan` (a corpus path) when given; removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, plan: Option<&str>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-compliance-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = generate(DEFAULT_SEED);
        for file in &corpus.files {
            let name = file.name.rsplit('/').next().unwrap();
            let wanted = match plan {
                Some(plan) if name == "rtplan.dcm" => file.name == plan,
                _ => file.name.starts_with("good/"),
            };
            if wanted {
                std::fs::write(dir.join(name), &file.bytes).unwrap();
            }
        }
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open.
fn open(dir: &TempDir) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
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
    session.open_paths(vec![dir.0.clone()]);
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// Scrolls the element labelled `list` by `dy` with the mouse wheel.
fn scroll(window: &AppWindow, list: &str, dy: f32) {
    let list = find(window, list);
    let (at, size) = (list.absolute_position(), list.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// The element labelled `label` in the list labelled `list`, scrolling to
/// it as the user would.
fn reveal(window: &AppWindow, list: &str, label: &str) -> ElementHandle {
    for _ in 0..200 {
        if let Some(element) = ElementHandle::find_by_accessible_label(window, label).next() {
            return element;
        }
        scroll(window, list, -84.0);
    }
    panic!("no {label:?} after scrolling {list}");
}

/// Clicks the element labelled `label` in the list labelled `list`,
/// scrolling to it as the user would.
fn click(window: &AppWindow, list: &str, label: &str) {
    reveal(window, list, label).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn tag_rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

fn tree_rows(window: &AppWindow) -> Vec<PatientTreeRow> {
    window.get_tree_rows().iter().collect()
}

/// @req-13.0 @integration @smoke: Known-good files raise no DICOM warnings.
#[test]
fn smoke_known_good_corpus_raises_no_warning() {
    let dir = TempDir::new("good", None);
    let session = open(&dir);
    let window = session.window();

    // The checks ran on the files as loaded.
    let results = session.compliance().expect("the files were checked");
    assert_eq!(results.revision(), session.workspace().revision());
    assert_eq!(results.findings().count(), 0);

    // No series carries a pill.
    let rows = tree_rows(window);
    assert!(rows.iter().any(|row| row.kind == TreeRowKind::Series));
    assert!(
        rows.iter()
            .all(|row| row.issues == 0 && row.issues_tooltip.is_empty())
    );

    // No tag row of the plan, opened down to its control points, warns.
    click(window, "Patient tree", "rtplan.dcm, 1 of 1");
    window.invoke_expand_all_sequences();
    slint::platform::update_timers_and_animations();
    let rows = tag_rows(window);
    assert!(rows.iter().any(|row| row.tag == "(300A,011E)"), "opened");
    let warned: Vec<_> = rows
        .iter()
        .filter(|row| !row.issue_label.is_empty() || row.missing)
        .map(|row| row.tag.to_string())
        .collect();
    assert!(warned.is_empty(), "{warned:?}");
}

/// @req-13.2 @e2e @smoke: A non-compliant tag is flagged where it sits, and
/// its info card names the rule and its source.
#[test]
fn smoke_a_plan_that_breaks_a_rule_is_flagged_where_it_sits() {
    let dir = TempDir::new("flagged", Some("broken/invalid_vr_value/rtplan.dcm"));
    let session = open(&dir);
    let window = session.window();

    // Given a plan file that breaks a rule, when the user selects it.
    click(window, "Patient tree", "rtplan.dcm, 1 of 1");

    // Then the tag concerned, Study Date, shows a warning in the tag tree:
    // a short label, and as the tooltip what is wrong, the rule and its
    // PS3.5 source.
    let rows = tag_rows(window);
    let date = rows
        .iter()
        .find(|row| row.tag == "(0008,0020)")
        .expect("the Study Date row");
    assert_eq!(date.issue_label, "VR");
    assert!(
        date.issue_tooltip
            .starts_with("\"2026-01-01\" is not a date in the form YYYYMMDD. "),
        "{}",
        date.issue_tooltip
    );
    assert!(
        date.issue_tooltip
            .ends_with(". DICOM PS3.5 2026c · 6.2, Table 6.2-1."),
        "{}",
        date.issue_tooltip
    );
    assert!(date.issue_tooltip.contains("Study Date"));
    // It is the only tag that warns.
    let warned = rows
        .iter()
        .filter(|row| !row.issue_label.is_empty())
        .count();
    assert_eq!(warned, 1);
    // The warning is drawn in the row, and read out with it.
    let row = find(window, "(0008,0020) Study Date");
    assert_eq!(
        row.accessible_description().unwrap_or_default(),
        format!("VR: {}", date.issue_tooltip)
    );

    // And its info card names the rule and its source.
    click(window, "Tag table", "(0008,0020) Study Date");
    let listed = tag_rows(window);
    let at = listed
        .iter()
        .position(|row| row.tag == "(0008,0020)")
        .unwrap();
    assert_eq!(listed[at + 1].kind, TagRowKind::Card);
    let card = window.get_tag_card();
    assert!(card.compliance_warn);
    assert_eq!(card.compliance, date.issue_tooltip);
    assert!(card.compliance.contains("Study Date"));
    assert!(card.compliance.contains("DA"));
    assert!(
        ElementHandle::find_by_accessible_label(
            window,
            &format!("Compliance: {}", card.compliance)
        )
        .next()
        .is_some(),
        "the Compliance line is on the card"
    );

    // And the plan's series shows the pill with its count.
    let rows = tree_rows(window);
    let pilled: Vec<&PatientTreeRow> = rows.iter().filter(|row| row.issues > 0).collect();
    assert_eq!(pilled.len(), 1);
    assert!(pilled[0].label.starts_with("RTPLAN"), "{}", pilled[0].label);
    assert_eq!(pilled[0].issues, 1);
    assert_eq!(pilled[0].issues_tooltip, "1 compliance issue");
}

/// One row of the open dropdown menus: its title, whether it shows a ✓,
/// and the element of its title, for clicking.
fn menu_rows(window: &AppWindow) -> Vec<(String, bool, ElementHandle)> {
    ElementHandle::find_by_element_type_name(window, "MenuItemBase")
        .filter_map(|row| {
            let mut texts = Vec::new();
            row.visit_descendants(|element| {
                if element.type_name().as_deref() == Some("Text") {
                    texts.push(element);
                }
                ControlFlow::<()>::Continue(())
            });
            let label = |e: &ElementHandle| e.accessible_label().unwrap_or_default().to_string();
            let checked = texts.first().is_some_and(|text| label(text) == "✓");
            if checked {
                texts.remove(0);
            }
            let title = texts.into_iter().next()?;
            Some((label(&title), checked, title))
        })
        .collect()
}

/// Opens Tools › Compliance Profiles and reads its items.
fn open_profiles(window: &AppWindow) -> Vec<(String, bool, ElementHandle)> {
    slint::platform::update_timers_and_animations();
    find(window, "Tools").mock_single_click(PointerEventButton::Left);
    let tools = menu_rows(window);
    let (_, _, item) = tools
        .iter()
        .find(|(title, _, _)| title == "Compliance Profiles")
        .expect("Tools › Compliance Profiles");
    item.mock_single_click(PointerEventButton::Left);
    menu_rows(window).into_iter().skip(tools.len()).collect()
}

/// The ticked items of Tools › Compliance Profiles, which it closes.
fn ticked(window: &AppWindow) -> Vec<String> {
    let ticked = open_profiles(window)
        .into_iter()
        .filter(|(_, checked, _)| *checked)
        .map(|(title, _, _)| title)
        .collect();
    find(window, "Tools").mock_single_click(PointerEventButton::Left);
    ticked
}

/// @req-13.1 @e2e: Profiles can be selected.
#[test]
#[ignore = "e2e"]
fn profiles_can_be_selected() {
    // Given the synthetic patient is open.
    let dir = TempDir::new("profiles", None);
    let session = open(&dir);
    let window = session.window();

    // When the user opens the compliance profiles.
    let offered: Vec<String> = open_profiles(window)
        .into_iter()
        .map(|(title, _, _)| title)
        .collect();
    find(window, "Tools").mock_single_click(PointerEventButton::Left);

    // Then BRTO-II, TPPC and MMRO-III can each be switched on, and CDEB and
    // TDW-II are not offered.
    assert_eq!(offered, ["BRTO-II", "MMRO-III", "TPPC"]);
    assert!(ticked(window).is_empty());
    let mut on = Vec::new();
    for profile in ["BRTO-II", "TPPC", "MMRO-III"] {
        let (_, _, item) = open_profiles(window)
            .into_iter()
            .find(|(title, _, _)| title == profile)
            .unwrap();
        item.mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
        on.push(profile.to_owned());
        on.sort();
        assert_eq!(ticked(window), on, "{profile} is switched on");
        // Its rules are checked at once.
        let results = session.compliance().expect("checked");
        assert!(
            results
                .all()
                .any(|r| matches!(r.rule.origin, sigiledit_model::Origin::Profile(p) if p.id() == profile)),
            "{profile} is checked"
        );
    }
    assert!(session.workspace().pending().is_empty());
}

/// `(gggg,eeee)` as a number.
fn tag_number(text: &str) -> u32 {
    let hex: String = text.chars().filter(char::is_ascii_hexdigit).collect();
    u32::from_str_radix(&hex, 16).unwrap()
}

/// @req-13.2 @e2e: A warning inside a closed sequence shows on its row.
#[test]
#[ignore = "e2e"]
fn a_warning_inside_a_closed_sequence_shows_on_its_row() {
    // Given a plan whose first reference, inside a sequence, is broken.
    const PLAN: &str = "broken/unresolved_reference/rtplan.dcm";
    let corpus = generate(DEFAULT_SEED);
    let entry = |name: &str| {
        corpus
            .manifest
            .files
            .iter()
            .find(|entry| entry.file == name)
            .unwrap()
    };
    let broken = &entry(PLAN).findings[0].path;
    let good_uid = entry("good/rtplan.dcm").references[0].uid.clone();
    assert!(broken.len() >= 2, "inside a sequence: {broken:?}");
    let sequence = broken[0].clone();
    let dir = TempDir::new("inside", Some(PLAN));
    let session = open(&dir);
    let window = session.window();
    click(window, "Patient tree", "rtplan.dcm, 1 of 1");
    let row_of = |tag: &str| {
        tag_rows(window)
            .into_iter()
            .find(|row| row.tag == tag)
            .unwrap_or_else(|| panic!("a {tag} row"))
    };
    let marker = |label: &str| ElementHandle::find_by_accessible_label(window, label).count();

    // When the sequence is closed, then its row shows the marker, with its
    // name, and reads it out.
    let closed = row_of(&sequence);
    assert!(!closed.open);
    assert_eq!(closed.inside_count, 1);
    assert_eq!(closed.inside_label, "1 warning inside");
    let label = format!("{} {}", closed.tag, closed.name);
    let row = reveal(window, "Tag table", &label);
    assert_eq!(marker("1 warning inside"), 1);
    assert_eq!(
        row.accessible_description().unwrap_or_default(),
        "1 warning inside"
    );
    // No other row has one.
    assert_eq!(
        tag_rows(window)
            .iter()
            .filter(|row| row.inside_count > 0)
            .count(),
        1
    );

    // Open, the sequence has no marker; its closed item has it.
    find(window, &format!("Expand {label}")).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    let rows = tag_rows(window);
    let at = rows.iter().position(|row| row.tag == sequence).unwrap();
    assert!(rows[at].open);
    assert_eq!(rows[at].inside_count, 0);
    assert_eq!(rows[at + 1].kind, TagRowKind::Item);
    assert_eq!(rows[at + 1].inside_count, 1);
    reveal(window, "Tag table", &format!("Item 1 of {sequence}"));
    reveal(window, "Tag table", &label);
    assert_eq!(marker("1 warning inside"), 1, "on the item only");

    // Closed again, the marker is back.
    find(window, &format!("Collapse {label}")).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert_eq!(row_of(&sequence).inside_count, 1);
    reveal(window, "Tag table", &label);
    assert_eq!(marker("1 warning inside"), 1);

    // When the reference is fixed, the marker goes.
    let file = session.shown_file().expect("the plan is shown");
    let (last, outer) = broken.split_last().unwrap();
    let steps = outer
        .iter()
        .map(|tag| PathStep {
            sequence: tag_number(tag),
            item: 0,
        })
        .collect();
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                file,
                ElementPath::nested(steps, tag_number(last)),
                good_uid,
            )],
            Source::User,
        )
        .expect("the edit applies");
    slint::platform::update_timers_and_animations();
    assert_eq!(session.compliance().unwrap().findings().count(), 0);
    let fixed = row_of(&sequence);
    assert_eq!(fixed.inside_count, 0);
    assert!(fixed.inside_label.is_empty());
    reveal(window, "Tag table", &label);
    assert_eq!(marker("1 warning inside"), 0);

    // And undone, it is back.
    assert!(session.undo());
    slint::platform::update_timers_and_animations();
    assert_eq!(row_of(&sequence).inside_count, 1);
    reveal(window, "Tag table", &label);
    assert_eq!(marker("1 warning inside"), 1);
}
