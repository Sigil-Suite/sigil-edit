// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of the dose on images (SE-72; 11.8, 11.23), driven
//! through the window, headless, at the minimum window, on the synthetic
//! patient with a dose of known values (`test_corpus::dose_session`)
//! written to a temporary folder and its planning CT shown in the Graphics
//! tab.
//!
//! - *RTDOSE draws on images with correct values* (11.8): isodose lines
//!   and the colour wash each switch on and off on their own, with the
//!   scale bar on every 2D view; the toggle gives levels in Gy or % of the
//!   plan's 60 Gy prescription; the dose at the cursor in the status bar is
//!   the known dose at each named point within 0.5%, in both units.
//! - *Dose is resampled to the displayed plane* (11.8): a dose on a grid
//!   of another spacing and extent, uneven frames, read at the cursor where
//!   it covers the CT and not where it does not; the isodose lines every
//!   2D view draws lie where the known dose has their level, checked on
//!   what is drawn, so with or without a graphics adapter. The
//!   oblique plane is #504's: the model's integration tests resample to
//!   one (`sigiledit-model`, `tests/integration/dose.rs`).
//! - *Relative dose shows percentages only* (11.23): Gy is disabled; the
//!   levels, note line, scale bar and cursor are in %; each view has the
//!   warning chip.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{
    AnalyticDose, CorpusFile, DEFAULT_SEED, DOSE_PRESCRIPTION, DOSE_TEST_POINTS, dose_field,
    dose_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// `files` in a folder of their own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-dose-{test}-{}",
            std::process::id()
        ));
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

/// SigilEdit at its minimum window, 1024 × 700, with the synthetic patient
/// and `dose` open, its planning CT shown in the Graphics tab.
fn open_ct(dir: &TempDir) -> Session {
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
    let window = session.window();
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    assert!(window.get_graphics_native_shown());
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    all(window, label)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn all(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(window, label).collect()
}

/// The Axial view's image.
fn axial(window: &AppWindow) -> ElementHandle {
    all(window, "Axial view")
        .into_iter()
        .find(|element| element.accessible_role() == Some(AccessibleRole::Image))
        .expect("the Axial view")
}

/// Clicks the element labelled `label` and lets the window settle.
fn click(window: &AppWindow, label: &str) {
    find(window, label).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// The Axial view's screen point over patient point `x`, `y` on its slice:
/// the CT's 16 × 16 mm image is fitted and centred in the view, its
/// top-left corner at x −8.5, y −8.5.
fn over(window: &AppWindow, x: f64, y: f64) -> LogicalPosition {
    let view = axial(window);
    let (at, size) = (view.absolute_position(), view.size());
    let scale = (size.width / 16.0).min(size.height / 16.0);
    let pan = (
        (size.width - 16.0 * scale) / 2.0,
        (size.height - 16.0 * scale) / 2.0,
    );
    LogicalPosition::new(
        at.x + pan.0 + (x as f32 + 8.5) * scale,
        at.y + pan.1 + (y as f32 + 8.5) * scale,
    )
}

/// Moves the pointer over patient point `point`, on the Axial view's
/// slice `slice`, and gives the status bar's cursor text. The move goes to
/// the view's own pointer input at that point: at the minimum window, with
/// the Linked tags panel (SE-73), the CT fills the view's width, and its
/// right edge lies under the slice slider, which would take the pointer.
fn status_at(window: &AppWindow, point: [f64; 3], slice: usize) -> String {
    window.invoke_graphics_slice_moved(slice as i32);
    let position = over(window, point[0], point[1]);
    let view = axial(window).absolute_position();
    let (x, y) = (position.x - view.x, position.y - view.y);
    // Onto the view, then to the point, so the view sees the pointer
    // arrive whatever it saw last.
    for x in [x + 1.0, x] {
        window.invoke_graphics_view_pointer(0, 2, 3, x, y, false, false, false, false, false);
        slint::platform::update_timers_and_animations();
    }
    window.get_graphics_cursor_text().to_string()
}

/// The dose at the end of a status text, *… · 68.40 Gy · interp. 68.41
/// Gy*: its nearest and interpolated numbers and its unit (*Gy* or *%*);
/// `None` when it shows no dose.
fn dose_of(status: &str) -> Option<(f64, f64, String)> {
    let (before, interpolated) = status.rsplit_once(" · interp. ")?;
    let nearest = before.rsplit(" · ").next()?;
    let split = |text: &str| -> Option<(f64, String)> {
        let text = text.trim();
        if let Some(number) = text.strip_suffix(" Gy") {
            Some((number.parse().ok()?, "Gy".to_owned()))
        } else {
            let number = text.strip_suffix('%')?;
            Some((number.parse().ok()?, "%".to_owned()))
        }
    };
    let (nearest, unit) = split(nearest)?;
    let (interpolated, again) = split(interpolated)?;
    (unit == again).then_some((nearest, interpolated, unit))
}

fn within_half_a_percent(value: f64, known: f64) -> bool {
    (value - known).abs() <= known.abs() * 0.005
}

/// The Dose section's level labels.
fn level_labels(window: &AppWindow) -> Vec<String> {
    window
        .get_graphics_dose_levels()
        .iter()
        .map(|row| row.label.to_string())
        .collect()
}

/// Each 2D view's warning chips' texts.
fn chips(window: &AppWindow) -> Vec<Vec<String>> {
    [
        window.get_graphics_native_chips(),
        window.get_graphics_coronal_chips(),
        window.get_graphics_sagittal_chips(),
    ]
    .iter()
    .map(|chips| chips.iter().map(|chip| chip.text.to_string()).collect())
    .collect()
}

// @req-11.8: the RTDOSE shown on the CT has isodose lines and a colour
// wash, each switched on and off on its own, with a scale bar; levels in
// Gy or % of a reference; and the dose at the cursor is the synthetic
// dose's known value at each named point within 0.5%.
#[test]
fn rtdose_draws_on_images_with_correct_values() {
    let dir = TempDir::new("values", dose_session(DEFAULT_SEED, AnalyticDose::Gradient));
    let session = open_ct(&dir);
    let window = session.window();

    // The Dose section: % of the 60 Gy prescription, isodose lines on,
    // the wash off, the board's levels.
    find(window, "DOSE");
    let dose = window.get_graphics_dose();
    assert!(dose.present && dose.enabled && dose.percent);
    assert!(dose.isodose && !dose.wash);
    assert!(dose.shown);
    assert_eq!(level_labels(window), ["105%", "95%", "80%", "50%", "20%"]);
    assert_eq!(dose.note, "% of 60.00 Gy prescription");
    let visible: Vec<bool> = window
        .get_graphics_dose_levels()
        .iter()
        .map(|row| row.visible)
        .collect();
    assert_eq!(visible, [true, true, true, true, false]);
    // A scale bar on each 2D view, from the top level to 0.
    assert_eq!(all(window, "Dose scale bar, 105% to 0").len(), 3);

    // Isodose lines and the wash switch on their own: both, the wash
    // alone, neither (no scale bar), the lines alone again.
    click(window, "Color wash");
    let dose = window.get_graphics_dose();
    assert!(dose.isodose && dose.wash);
    assert_eq!(find(window, "Color wash").accessible_checked(), Some(true));
    click(window, "Isodose lines");
    let dose = window.get_graphics_dose();
    assert!(!dose.isodose && dose.wash && dose.shown);
    assert_eq!(all(window, "Dose scale bar, 105% to 0").len(), 3);
    click(window, "Color wash");
    assert!(!window.get_graphics_dose().shown);
    assert!(all(window, "Dose scale bar, 105% to 0").is_empty());
    click(window, "Isodose lines");
    assert!(window.get_graphics_dose().shown);
    // A level's checkbox shows or hides its line.
    click(window, "20% isodose line");
    assert!(
        window
            .get_graphics_dose_levels()
            .row_data(4)
            .unwrap()
            .visible
    );

    // In %: the dose at each named point, to 0.5% of the known dose.
    for (name, point, slice) in DOSE_TEST_POINTS {
        let status = status_at(window, point, slice);
        let (nearest, interpolated, unit) = dose_of(&status).expect(name);
        assert_eq!(unit, "%", "{name}: {status}");
        let known = AnalyticDose::Gradient.known_at(point).unwrap() / DOSE_PRESCRIPTION * 100.0;
        assert!(
            within_half_a_percent(interpolated, known),
            "{name}: {status}"
        );
        assert!(within_half_a_percent(nearest, known), "{name}: {status}");
        assert!(
            window
                .get_graphics_dose()
                .note
                .starts_with("% of 60.00 Gy prescription · dose at cursor "),
            "the note line reads the cursor"
        );
    }

    // In Gy: the labels, note line, scale bar and cursor follow.
    window.invoke_graphics_dose_unit(false);
    assert!(!window.get_graphics_dose().percent);
    assert_eq!(
        level_labels(window),
        ["63.00 Gy", "57.00 Gy", "48.00 Gy", "30.00 Gy", "12.00 Gy"]
    );
    assert_eq!(all(window, "Dose scale bar, 63.00 Gy to 0").len(), 3);
    for (name, point, slice) in DOSE_TEST_POINTS {
        let status = status_at(window, point, slice);
        let (nearest, interpolated, unit) = dose_of(&status).expect(name);
        assert_eq!(unit, "Gy", "{name}: {status}");
        let known = AnalyticDose::Gradient.known_at(point).unwrap();
        assert!(
            within_half_a_percent(interpolated, known),
            "{name}: {status}"
        );
        assert!(within_half_a_percent(nearest, known), "{name}: {status}");
        assert!(
            window
                .get_graphics_dose()
                .note
                .starts_with("Absolute dose · dose at cursor "),
            "{name}"
        );
    }
    window.invoke_graphics_dose_unit(true);
    assert_eq!(level_labels(window)[0], "105%");

    // *Edit levels…* in %: new levels take their place.
    click(window, "Edit levels\u{2026}");
    assert!(window.get_graphics_dose().editing);
    assert_eq!(window.get_graphics_dose().edit_text, "105, 95, 80, 50, 20");
    window.invoke_graphics_dose_apply_levels("abc".into());
    assert!(window.get_graphics_dose().editing, "an error keeps it open");
    assert_ne!(window.get_graphics_dose().edit_error, "");
    window.invoke_graphics_dose_apply_levels("100, 90 70".into());
    assert!(!window.get_graphics_dose().editing);
    assert_eq!(level_labels(window), ["100%", "90%", "70%"]);
    assert_eq!(all(window, "Dose scale bar, 100% to 0").len(), 3);
    assert!(
        session.workspace().pending().is_empty(),
        "showing dose changes no tag"
    );
}

/// Whether `colour` is the 80% level's colour, #F5A623, opaque.
fn is_80_percent(colour: [u8; 4]) -> bool {
    colour == [0xF5, 0xA6, 0x23, 255]
}

// @req-11.8: a dose grid of another spacing and extent from the CT, its
// frames unevenly spaced, is resampled to each displayed plane: the dose
// at the cursor is the known dose where the grid covers the CT and none
// where it does not, and the isodose lines sit where the known dose puts
// them.
#[test]
fn dose_is_resampled_to_the_displayed_plane() {
    let dir = TempDir::new(
        "resampled",
        dose_session(DEFAULT_SEED, AnalyticDose::Resampled),
    );
    let session = open_ct(&dir);
    let window = session.window();
    window.invoke_graphics_dose_unit(false);
    // Points of the CT within the dose grid (x −6 to 6.5, y −7 to 5, z −1
    // to 3), off its grid points: the dose interpolated between them. (The
    // CT's top right corner is under the view's toolbar.)
    for (point, slice) in [
        ([0.0, 0.0, 0.0], 0),
        ([-5.0, 4.0, 2.0], 1),
        ([6.0, -3.0, 2.0], 1),
    ] {
        let status = status_at(window, point, slice);
        let (_, interpolated, unit) = dose_of(&status).unwrap_or_else(|| panic!("{status}"));
        assert_eq!(unit, "Gy");
        assert!(
            within_half_a_percent(interpolated, dose_field(point)),
            "{point:?}: {status}"
        );
    }
    // Outside the grid, on the CT: no dose, not 0.
    for (point, slice) in [
        ([7.0, 0.0, 2.0], 1),
        ([0.0, 6.0, 0.0], 0),
        ([0.0, 0.0, 4.0], 2),
    ] {
        let status = status_at(window, point, slice);
        assert!(status.contains("HU"), "on the CT: {status}");
        assert_eq!(dose_of(&status), None, "{point:?}: {status}");
        assert!(!status.contains(" Gy"), "{status}");
    }

    // Only the 80% line, 48 Gy: the isodose lines each 2D view draws lie
    // where the known dose is 48 Gy, 1.5x + y = 0 on the axial plane. What
    // the views draw is checked, not read-back pixels, so the check runs
    // with or without a graphics adapter.
    for index in [0, 1, 3] {
        window.invoke_graphics_dose_level_toggled(index);
    }
    window.invoke_graphics_slice_moved(0);
    let lines = session.graphics_lines();
    let level = 0.8 * DOSE_PRESCRIPTION;
    for view in 0..3 {
        let drawn: Vec<_> = lines
            .iter()
            .filter(|line| line.view == view && is_80_percent(line.colour))
            .collect();
        assert!(!drawn.is_empty(), "view {view} draws the 80% line");
        for line in drawn {
            for point in &line.points {
                let dose = dose_field(*point);
                assert!(
                    (dose - level).abs() < 0.02,
                    "view {view}: a point of the 80% line at {point:?} has {dose} Gy"
                );
                assert!(
                    AnalyticDose::Resampled.known_at(*point).is_some(),
                    "view {view}: within the dose grid: {point:?}"
                );
            }
        }
    }
    // No other level is drawn (the structure set's contour is).
    let other_levels: Vec<[u8; 4]> = sigiledit_model::graphics::dose::levels::default_levels()
        .into_iter()
        .filter(|level| level.percent != 80.0)
        .map(|level| {
            let [r, g, b] = level.colour;
            [r, g, b, 255]
        })
        .collect();
    assert!(
        lines
            .iter()
            .all(|line| !other_levels.contains(&line.colour)),
        "only the 80% line of the levels"
    );
}

// @req-11.23: an RTDOSE whose Dose Units is RELATIVE shows isodose levels
// and the dose at the cursor in percent only; Gy levels are disabled.
#[test]
fn relative_dose_shows_percentages_only() {
    let dir = TempDir::new(
        "relative",
        dose_session(DEFAULT_SEED, AnalyticDose::Relative),
    );
    let session = open_ct(&dir);
    let window = session.window();
    let dose = window.get_graphics_dose();
    assert!(dose.enabled && dose.percent);
    assert!(!dose.gy_allowed, "Gy is disabled");
    assert_eq!(find(window, "Dose in Gy").accessible_enabled(), Some(false));
    assert_eq!(find(window, "Dose in %").accessible_checked(), Some(true));
    // A click on Gy is refused: everything stays in %.
    click(window, "Dose in Gy");
    window.invoke_graphics_dose_unit(false);
    let dose = window.get_graphics_dose();
    assert!(dose.percent);
    assert_eq!(level_labels(window), ["105%", "95%", "80%", "50%", "20%"]);
    assert_eq!(dose.note, "% of relative dose 1.0");
    assert_eq!(all(window, "Dose scale bar, 105% to 0").len(), 3);
    // The dose at the cursor, in %: 1.0 is 100%.
    let (name, point, slice) = DOSE_TEST_POINTS[0];
    let status = status_at(window, point, slice);
    let (_, interpolated, unit) = dose_of(&status).expect(name);
    assert_eq!(unit, "%");
    let known = dose_field(point) / DOSE_PRESCRIPTION * 100.0;
    assert!(within_half_a_percent(interpolated, known), "{status}");
    assert!(
        window
            .get_graphics_dose()
            .note
            .starts_with("% of relative dose 1.0 · dose at cursor ")
    );
    // *Edit levels…* takes no Gy.
    click(window, "Edit levels\u{2026}");
    window.invoke_graphics_dose_apply_levels("50 Gy".into());
    assert_eq!(
        window.get_graphics_dose().edit_error,
        "“Gy”: levels are in % here"
    );
    // Every 2D view shows the warning chip.
    let expected = "Dose Units RELATIVE: levels in % only";
    for (view, texts) in chips(window).iter().enumerate() {
        assert!(
            texts.iter().any(|text| text == expected),
            "view {view}: {texts:?}"
        );
    }
    find(window, expected);
}
