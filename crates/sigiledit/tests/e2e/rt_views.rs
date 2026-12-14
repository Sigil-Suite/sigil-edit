// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the RT views, each on a synthetic session written to
//! a temporary folder:
//!
//! - the `@e2e` scenario of requirement 5.1 (#552), on the tag-tree
//!   session, which holds the corpus's large RT Structure Set;
//! - the `@e2e` scenario of requirement 5.2 (#553), on the plans session,
//!   which holds the corpus's photon and electron plans;
//! - the `@e2e` scenario of requirement 5.3 (#554), on the synthetic
//!   patient: the corpus's good files, its RT Dose among them.
//!
//! The tests are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored rt_views::`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, DoseField, InspectorView, PlanRow, PlanRowKind};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{Color, ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{
    CorpusFile, DEFAULT_SEED, KnownBeam, KnownValue, LARGE_RTSTRUCT_ROIS, electron_plan_beams,
    large_rtstruct_structures, photon_plan_beams, plans_session, synthetic_dose, tag_tree_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// `files`, a synthetic session, in a folder of its own, removed when
/// dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-rt-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(files, &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at the narrowest window that shows the inspector open,
/// 1025 × 700 (at the minimum, 1024, it folds to its rail), with `dir`
/// open.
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
        .set_size(LogicalSize::new(1025.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// Selects the instance labelled `label` in the patient tree, scrolling
/// the tree until it is in view, as the user would.
fn select_instance(window: &AppWindow, label: &str) {
    let tree = find(window, "Patient tree");
    let (tree_at, tree_size) = (tree.absolute_position(), tree.size());
    let in_view = |row: &ElementHandle| {
        let (at, size) = (row.absolute_position(), row.size());
        at.y >= tree_at.y && at.y + size.height <= tree_at.y + tree_size.height + 0.5
    };
    for _ in 0..50 {
        if let Some(row) =
            ElementHandle::find_by_accessible_label(window, label).find(|row| in_view(row))
        {
            row.mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            return;
        }
        scroll_over(window, &tree, -84.0);
    }
    panic!("no patient tree row {label:?}");
}

fn scroll_over(window: &AppWindow, element: &ElementHandle, dy: f32) {
    let (at, size) = (element.absolute_position(), element.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// @req-5.1 @e2e
/// Scenario: The RTSTRUCT view lists structures. With the synthetic patient
/// open, the user opens the RTSTRUCT view of the large RT Structure Set;
/// each structure shows its name, colour, contour count and slices covered,
/// and the counts match the corpus's known answers.
#[test]
#[ignore = "e2e"]
fn the_rtstruct_view_lists_every_structure() {
    let dir = TempDir::new("structures", tag_tree_session(DEFAULT_SEED));
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "rtstruct-large.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::StructureSet);
    let subtitle = window.get_structure_subtitle();
    assert!(
        subtitle.starts_with(&format!("RTSTRUCT · {LARGE_RTSTRUCT_ROIS} structures")),
        "{subtitle}"
    );

    let answers = large_rtstruct_structures(DEFAULT_SEED);
    let rows: Vec<_> = window.get_structure_rows().iter().collect();
    assert_eq!(rows.len(), answers.len());
    for (row, answer) in rows.iter().zip(&answers) {
        assert_eq!(row.name, answer.name);
        assert_eq!(row.type_label, answer.interpreted_type, "{}", answer.name);
        assert!(row.has_color, "{}", answer.name);
        let [r, g, b] = answer.color;
        assert_eq!(row.color, Color::from_rgb_u8(r, g, b), "{}", answer.name);
        assert_eq!(row.contours, answer.contours.to_string(), "{}", answer.name);
        assert_eq!(row.slices, answer.slices.to_string(), "{}", answer.name);
    }

    // The list scrolls: its last row is built only once scrolled to.
    let last = answers.last().unwrap();
    let label = format!(
        "{}, {}, {} contours, {} slice{}",
        last.name,
        last.interpreted_type,
        last.contours,
        last.slices,
        if last.slices == 1 { "" } else { "s" }
    );
    let view = find(window, "Structure set view");
    let inside = |row: &ElementHandle| {
        let (at, size) = (row.absolute_position(), row.size());
        let (view_at, view_size) = (view.absolute_position(), view.size());
        at.y >= view_at.y && at.y + size.height <= view_at.y + view_size.height + 0.5
    };
    let shown = || {
        ElementHandle::find_by_accessible_label(window, &label)
            .next()
            .is_some_and(|row| inside(&row))
    };
    assert!(!shown(), "the last row shows before scrolling");
    let mut scrolls = 0;
    while !shown() {
        scrolls += 1;
        assert!(scrolls <= 50, "no structure row {label:?} in view");
        scroll_over(window, &view, -64.0);
    }
    assert!(session.workspace().pending().is_empty());
}

/// `value` to `decimals` decimals as the plan view shows numbers: a minus
/// sign (−) when negative, none when it rounds to zero.
fn fixed(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        Some(rest) => format!("−{rest}"),
        None => text,
    }
}

/// A known value as the plan view shows it, or *—*.
fn shown(value: &KnownValue<f64>, unit: &str) -> String {
    value
        .value
        .map_or_else(|| "—".to_owned(), |v| format!("{}{unit}", fixed(v, 1)))
}

/// A jaw pair as the plan view shows it, and whether it reads as inherited:
/// some of it is, and none of it is the control point's own.
fn jaws(first: &KnownValue<f64>, second: &KnownValue<f64>) -> (String, bool) {
    let own = |v: &KnownValue<f64>| v.value.is_some() && !v.inherited;
    (
        format!("{} / {}", shown(first, ""), shown(second, "")),
        !own(first) && !own(second) && (first.inherited || second.inherited),
    )
}

/// The MLC summary: *N pairs · M open*, a pair open when B − A > 0.
fn mlc_summary(mlc: &Option<Vec<f64>>) -> String {
    let Some(mlc) = mlc else {
        return "—".to_owned();
    };
    let pairs = mlc.len() / 2;
    let open = (0..pairs)
        .filter(|&p| mlc[pairs + p] - mlc[p] > 0.0)
        .count();
    format!(
        "{pairs} pair{} · {open} open",
        if pairs == 1 { "" } else { "s" }
    )
}

fn plan_rows(window: &AppWindow) -> Vec<PlanRow> {
    window.get_plan_rows().iter().collect()
}

/// Clicks the caret of the plan view row labelled `label`: at the left of
/// the row's first line.
fn click_caret(window: &AppWindow, label: &str, indent: f32) {
    let row = find(window, label);
    let at = row.absolute_position();
    let position = LogicalPosition::new(at.x + 12.0 + indent + 7.0, at.y + 5.0 + 8.0);
    window.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    slint::platform::update_timers_and_animations();
}

/// Checks the beam rows of the plan view against `answers`.
fn check_beams(rows: &[PlanRow], answers: &[KnownBeam]) {
    let beams: Vec<&PlanRow> = rows
        .iter()
        .filter(|r| r.kind == PlanRowKind::Beam)
        .collect();
    assert_eq!(beams.len(), answers.len());
    for (row, answer) in beams.iter().zip(answers) {
        assert_eq!(row.title, format!("{} · {}", answer.number, answer.name));
        let meterset = answer
            .meterset
            .map_or_else(|| "—".to_owned(), |m| format!("{} MU", fixed(m, 2)));
        let points = answer.control_points.len();
        assert_eq!(
            row.detail,
            format!(
                "{} · {} · {meterset} · {points} control point{}",
                answer.beam_type,
                answer.radiation_type,
                if points == 1 { "" } else { "s" }
            )
        );
    }
}

/// Checks the control point rows of `beam`, open in the view, against its
/// known answers: each angle, MU, jaw pair and MLC summary, and which are
/// inherited.
fn check_points(rows: &[PlanRow], answer: &KnownBeam) {
    let start = rows
        .iter()
        .position(|r| r.title == format!("{} · {}", answer.number, answer.name))
        .unwrap();
    let points = &rows[start + 1..start + 1 + answer.control_points.len()];
    for (row, known) in points.iter().zip(&answer.control_points) {
        let at = format!("{} CP {}", answer.name, known.index);
        assert_eq!(row.kind, PlanRowKind::Point, "{at}");
        assert_eq!(row.title, format!("CP {}", known.index), "{at}");
        for (value, inherited, known) in [
            (&row.gantry, row.gantry_inherited, &known.gantry),
            (&row.collimator, row.collimator_inherited, &known.collimator),
            (&row.couch, row.couch_inherited, &known.couch),
        ] {
            assert_eq!(value.as_str(), shown(known, "°"), "{at}");
            assert_eq!(inherited, known.inherited, "{at}");
        }
        let mu = known
            .cumulative_mu
            .map_or_else(|| "—".to_owned(), |mu| fixed(mu, 2));
        assert_eq!(row.mu, mu, "{at}");
        let (x, x_inherited) = jaws(&known.jaws[0], &known.jaws[1]);
        let (y, y_inherited) = jaws(&known.jaws[2], &known.jaws[3]);
        assert_eq!(
            (row.x.as_str(), row.x_inherited),
            (x.as_str(), x_inherited),
            "{at}"
        );
        assert_eq!(
            (row.y.as_str(), row.y_inherited),
            (y.as_str(), y_inherited),
            "{at}"
        );
        assert_eq!(row.detail, mlc_summary(&known.mlc.value), "{at}");
        assert_eq!(row.mlc_inherited, known.mlc.inherited, "{at}");
    }
}

/// @req-5.2 @e2e
/// Scenario: The RTPLAN view lists beams and control points. With the
/// synthetic patient open, the user opens the RTPLAN view and expands a
/// beam; each control point shows gantry, collimator and couch angles, MU,
/// jaw positions and MLC positions, and the values match the corpus's
/// known answers.
#[test]
#[ignore = "e2e"]
fn the_rtplan_view_lists_beams_and_control_points() {
    let dir = TempDir::new("plans", plans_session(DEFAULT_SEED));
    let session = open(&dir);
    let window = session.window();
    select_instance(window, "photon.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Plan);
    assert_eq!(window.get_plan_subtitle(), "RTPLAN · PHOTON · 3 beams");
    let answers = photon_plan_beams();
    check_beams(&plan_rows(window), &answers);

    // Open the arc by its caret.
    let arc = &answers[0];
    let arc_label = format!(
        "Beam 1 · ARC1, {} · {} · {} MU · 180 control points",
        arc.beam_type,
        arc.radiation_type,
        fixed(arc.meterset.unwrap(), 2)
    );
    click_caret(window, &arc_label, 0.0);
    let rows = plan_rows(window);
    assert_eq!(rows.len(), answers.len() + arc.control_points.len());
    check_points(&rows, arc);

    // Open the first control point's MLC by its caret: one row per pair.
    let first = find(window, "Plan view")
        .query_descendants()
        .match_predicate(|e: &ElementHandle| {
            e.accessible_label()
                .is_some_and(|l| l.starts_with("Control point 0,"))
        })
        .find_first()
        .expect("the first control point's row");
    let label = first.accessible_label().unwrap();
    click_caret(window, &label, 18.0);
    let mlc = arc.control_points[0].mlc.value.clone().unwrap();
    let pairs = mlc.len() / 2;
    let leaves: Vec<String> = plan_rows(window)
        .iter()
        .filter(|r| r.kind == PlanRowKind::Leaf)
        .map(|r| r.title.to_string())
        .collect();
    let expected: Vec<String> = (0..pairs)
        .map(|p| {
            format!(
                "Pair {} · A {} · B {}",
                p + 1,
                fixed(mlc[p], 1),
                fixed(mlc[pairs + p], 1)
            )
        })
        .collect();
    assert_eq!(leaves, expected);
    assert!(exists(window, &expected[0]));
    click_caret(window, &label, 18.0);
    assert_eq!(
        plan_rows(window).len(),
        answers.len() + arc.control_points.len()
    );

    // Scroll to the last control point: built only once scrolled to.
    let view = find(window, "Plan view");
    let last = || {
        view.query_descendants()
            .match_predicate(|e: &ElementHandle| {
                e.accessible_label()
                    .is_some_and(|l| l.starts_with("Control point 179,"))
            })
            .find_first()
    };
    let inside = |row: &ElementHandle| {
        let (at, size) = (row.absolute_position(), row.size());
        let (view_at, view_size) = (view.absolute_position(), view.size());
        at.y >= view_at.y && at.y + size.height <= view_at.y + view_size.height + 0.5
    };
    assert!(
        last().is_none(),
        "the last control point is built before scrolling"
    );
    let mut scrolls = 0;
    while !last().is_some_and(|row| inside(&row)) {
        scrolls += 1;
        assert!(
            scrolls <= 400,
            "the last control point never came into view"
        );
        scroll_over(window, &view, -128.0);
    }

    // The other beams, opened: STATIC2 inherits everything at its second
    // control point, and NOMU has no meterset.
    for beam in [&answers[1], &answers[2]] {
        let index = plan_rows(window)
            .iter()
            .find(|r| r.title == format!("{} · {}", beam.number, beam.name))
            .unwrap()
            .index;
        window.invoke_plan_row_toggled(index);
    }
    check_points(&plan_rows(window), &answers[1]);
    check_points(&plan_rows(window), &answers[2]);

    // The electron plan: no MLC and no couch angle.
    select_instance(window, "electron.dcm, 1 of 1");
    assert_eq!(window.get_plan_subtitle(), "RTPLAN · ELECTRON · 1 beam");
    let electron = electron_plan_beams();
    check_beams(&plan_rows(window), &electron);
    let label = plan_rows(window)[0].accessible.to_string();
    click_caret(window, &label, 0.0);
    let rows = plan_rows(window);
    check_points(&rows, &electron[0]);
    for row in &rows[1..] {
        assert_eq!((row.detail.as_str(), row.couch.as_str()), ("—", "—"));
        assert!(!row.can_open);
    }
    assert!(session.workspace().pending().is_empty());
}

fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

/// The synthetic patient: the corpus's good files. Its broken files and
/// variants are left out, as they share the good files' UIDs.
fn synthetic_patient() -> Vec<CorpusFile> {
    test_corpus::generate(DEFAULT_SEED)
        .files
        .into_iter()
        .filter(|file| file.name.starts_with("good/"))
        .collect()
}

/// A value as the dose view shows it: a leading `-` as a minus sign (−).
fn signed(value: &str) -> String {
    match value.strip_prefix('-') {
        Some(rest) => format!("−{rest}"),
        None => value.to_owned(),
    }
}

/// @req-5.3 @e2e
/// Scenario: The RTDOSE view shows grid, scaling and plan. With the
/// synthetic patient open, the user opens the RTDOSE view; it shows the
/// grid geometry, Dose Grid Scaling and the referenced plan, as the
/// corpus's known values give them, without reading the dose's pixel data.
#[test]
#[ignore = "e2e"]
fn the_rtdose_view_shows_grid_scaling_and_plan() {
    let dir = TempDir::new("dose", synthetic_patient());
    let session = open(&dir);
    let window = session.window();
    // Cut the dose on disk after it was opened: showing the view must not
    // read its pixel data, or anything else, from disk.
    let path = dir.0.join("good").join("rtdose.dcm");
    let length = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(length / 2)
        .unwrap();

    // When the user opens the RTDOSE view.
    select_instance(window, "rtdose.dcm, 1 of 1");
    assert_eq!(window.get_inspector_view(), InspectorView::Dose);
    assert_eq!(window.get_dose_subtitle(), "RTDOSE · Plan dose");
    assert!(exists(window, "Dose view"));

    // Then it shows the grid geometry, Dose Grid Scaling and the
    // referenced plan.
    let known = synthetic_dose();
    let fields: Vec<DoseField> = window.get_dose_fields().iter().collect();
    let value = |label: &str| {
        let field = fields
            .iter()
            .find(|f| f.label == label)
            .unwrap_or_else(|| panic!("a dose field {label:?}"));
        (field.value.to_string(), field.error)
    };
    let [row_spacing, column_spacing] = known.pixel_spacing;
    let [first, last] = known.offsets;
    let step = last.parse::<f64>().unwrap() - first.parse::<f64>().unwrap();
    let expected = [
        ("Dose Units", known.units.to_owned()),
        ("Dose Type", known.dose_type.to_owned()),
        ("Summation Type", known.summation.to_owned()),
        (
            "Grid size",
            format!("{} × {} × {}", known.columns, known.rows, known.frames),
        ),
        (
            "Grid spacing",
            format!("{column_spacing} × {row_spacing} × {step} mm"),
        ),
        ("Grid origin (mm)", known.origin.map(signed).join(", ")),
        (
            "Frame offsets",
            format!("2 · {}–{} mm", signed(first), signed(last)),
        ),
        ("Dose Grid Scaling", known.scaling.to_owned()),
        ("Referenced plan", format!("{} · found", known.plan_label)),
    ];
    assert_eq!(fields.len(), expected.len());
    for (label, shown) in expected {
        assert_eq!(value(label), (shown, false), "{label}");
    }
    assert_eq!(value("Grid size").0, "16 × 16 × 2");
    assert_eq!(value("Grid spacing").0, "1 × 1 × 2 mm");
    assert_eq!(value("Grid origin (mm)").0, "−8, −8, 0");
    assert_eq!(value("Frame offsets").0, "2 · 0–2 mm");
    assert!(exists(
        window,
        &format!("Dose Grid Scaling: {}", known.scaling)
    ));
    assert!(session.workspace().pending().is_empty());
}
