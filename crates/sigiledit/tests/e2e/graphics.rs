// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the Graphics tab's native view (SE-69), on the small
//! synthetic session written to a temporary folder:
//!
//! - `smoke_scrolling_the_planning_ct_shows_slice_index_and_position` is
//!   the `@smoke` scenario of requirement 11.1 (#588): the planning CT,
//!   opened in the graphics view and scrolled with the wheel, steps slice
//!   by slice in its acquired plane, and the Axial viewport shows the
//!   slice's position and index.
//! - `e2e_picking_the_bone_preset_gives_w_2000_l_400` is 11.1's *picks the
//!   Bone preset* scenario: the planning CT, the toolbar's *W/L: …* menu,
//!   Bone, and the viewport reads *W 2000 L 400*.
//! - `e2e_rtstruct_contours_draw_in_their_colours_and_can_be_hidden_and_filled`
//!   is the `@e2e` scenario of requirement 11.6 (#593): the RTSTRUCT shown
//!   on the planning CT draws its structure's contour in its colour on the
//!   slice it lies on, and the structure can be hidden, shown, and
//!   switched between line and fill from the Layers panel.
//! - `smoke_selection_is_linked_both_ways` is the `@smoke` scenario of
//!   requirement 11.14 (#601): a structure, a contour and the dose object,
//!   each selected in the Axial view, highlight their element or item in
//!   the tag tree, and each selected in the tag tree is highlighted in the
//!   views. Beams and control points are not drawn in F14 (F15 adds them).
//! - `e2e_linking_and_a_colour_edit_redraw_before_any_save` is 11.14's
//!   `@e2e` scenarios: the linking through real clicks, the Linked tags
//!   panel, an edit made in it going to pending changes, and a ROI Display
//!   Color edited in the tag tree redrawing the contour before any save.
//!
//! The 11.14 tests read what the views draw from the lines they draw
//! (`Session::graphics_lines`), never from read-back pixels, so they run
//! with or without a graphics adapter.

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
use sigiledit::ui::{MainView, TagTableRow};
use sigiledit_model::graphics::link::Selected;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{AnalyticDose, DEFAULT_SEED, SessionSpec, dose_session, session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The small synthetic session in a folder of its own, removed when
/// dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        Self::with_files(test, session(DEFAULT_SEED, &SessionSpec::SMALL))
    }

    /// The small synthetic session with a dose of known values, which draws
    /// isodose lines on the planning CT.
    fn with_dose(test: &str) -> Self {
        Self::with_files(test, dose_session(DEFAULT_SEED, AnalyticDose::Gradient))
    }

    fn with_files(test: &str, files: Vec<test_corpus::CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-graphics-{test}-{}",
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

/// The one element labelled `label`.
fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// Turns the wheel one notch towards the user over the middle of
/// `element`, as a mouse does.
fn wheel_down_over(window: &AppWindow, element: &ElementHandle) {
    let (at, size) = (element.absolute_position(), element.size());
    let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y: -60.0,
        });
}

// @req-11.1 @e2e @smoke: native slices scroll in the acquired plane, and
// the viewport shows the slice index and position.
#[test]
fn smoke_scrolling_the_planning_ct_shows_slice_index_and_position() {
    let dir = TempDir::new("smoke");
    let session = open(&dir);
    let window = session.window();

    // When the user opens the planning CT in the graphics view...
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    let axial = find(window, "Axial view");
    find(window, "z 0.0 mm · 1/3");
    find(window, "Axial slice");

    // ...and scrolls: each notch steps one slice in the acquired plane,
    // 2 mm along z, and the viewport says where it is.
    wheel_down_over(window, &axial);
    find(window, "z 2.0 mm · 2/3");
    wheel_down_over(window, &axial);
    find(window, "z 4.0 mm · 3/3");
    // Past the last slice, it stays there.
    wheel_down_over(window, &axial);
    find(window, "z 4.0 mm · 3/3");
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// @req-11.1 @e2e: the user picks the Bone preset from the window/level
// menu, and every 2D view shows W 2000 L 400.
#[test]
#[ignore = "e2e"]
fn e2e_picking_the_bone_preset_gives_w_2000_l_400() {
    let dir = TempDir::new("bone");
    let session = open(&dir);
    let window = session.window();

    // Given the planning CT in the graphics view, on Soft tissue...
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    find(window, "W 400 L 40");

    // ...when the user opens the toolbar's W/L menu and picks Bone...
    let menu = ElementHandle::find_by_accessible_label(window, "Window/level")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("the W/L menu button");
    assert_eq!(
        menu.accessible_value().unwrap_or_default(),
        "W/L: Soft tissue"
    );
    menu.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    find(window, "Bone").mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();

    // ...the viewports read W 2000 L 400, and the menu names Bone.
    let shown = ElementHandle::find_by_accessible_label(window, "W 2000 L 400").count();
    assert_eq!(shown, 3, "in the Axial, Coronal and Sagittal views");
    assert_eq!(menu.accessible_value().unwrap_or_default(), "W/L: Bone");
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

/// `image`'s pixels as red, green, blue, with its width and height; `None`
/// when nothing was drawn (no adapter at all, not even a software one).
fn pixels_of(image: &slint::Image) -> Option<(u32, u32, Vec<[u8; 3]>)> {
    let buffer = image.to_rgba8()?;
    let (width, height) = (buffer.width(), buffer.height());
    if width == 0 || height == 0 {
        return None;
    }
    let pixels = buffer.as_slice().iter().map(|p| [p.r, p.g, p.b]).collect();
    Some((width, height, pixels))
}

/// How many pixels of `image` are pure red, the structure's colour; `None`
/// when nothing was drawn.
fn red_pixels(image: &slint::Image) -> Option<usize> {
    let (_, _, pixels) = pixels_of(image)?;
    Some(pixels.iter().filter(|p| **p == [255, 0, 0]).count())
}

/// The pixel of the Axial view's image 2 mm right of and below the centre
/// of the CT's 16 mm square slice: inside the structure's 8 mm square,
/// off its line and off the crosshair. `None` when nothing was drawn.
fn inside_the_square(image: &slint::Image) -> Option<[u8; 3]> {
    let (width, height, pixels) = pixels_of(image)?;
    // The slice is fitted and centred: width / 16 pixels a mm, or
    // height / 16, whichever is less.
    let per_mm = (width.min(height) as f32) / 16.0;
    let x = (width as f32 / 2.0 + 2.0 * per_mm) as u32;
    let y = (height as f32 / 2.0 + 2.0 * per_mm) as u32;
    Some(pixels[(y * width + x) as usize])
}

/// Turns the wheel one notch away from the user over `element`.
fn wheel_up_over(window: &AppWindow, element: &ElementHandle) {
    let (at, size) = (element.absolute_position(), element.size());
    let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y: 60.0,
        });
}

/// Clicks the element labelled `label` and lets the window settle.
fn click(window: &AppWindow, label: &str) {
    find(window, label).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

// @req-11.6 @e2e: the RTSTRUCT on the planning CT draws its contour in its
// structure's colour on the slice it belongs to, and the structure can be
// hidden, shown, and switched between line and fill.
#[test]
#[ignore = "e2e"]
fn e2e_rtstruct_contours_draw_in_their_colours_and_can_be_hidden_and_filled() {
    let dir = TempDir::new("rtstruct");
    let session = open(&dir);
    let window = session.window();

    // Given the synthetic patient's planning CT in the graphics view...
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    find(window, "z 0.0 mm · 1/3");

    // ...the RTSTRUCT shows on it: its structure, PTV, is listed under
    // Structures, ticked, drawn as a line.
    find(window, "STRUCTURES");
    let checkbox = find(window, "PTV show");
    assert_eq!(checkbox.accessible_checked(), Some(true));
    find(window, "PTV draw style, line");
    let rendered = red_pixels(&window.get_graphics_native_image()).is_some();
    if !rendered {
        eprintln!("no adapter: the views drew nothing, so their pixels are not checked");
    }

    // Its contour, an 8 mm square on the first slice, is drawn in its ROI
    // Display Color, red, in the Axial view and cut by both reformats.
    let images = || {
        [
            window.get_graphics_native_image(),
            window.get_graphics_coronal_image(),
            window.get_graphics_sagittal_image(),
        ]
    };
    if rendered {
        for (view, image) in images().iter().enumerate() {
            assert!(red_pixels(image).unwrap() > 0, "view {view} shows it");
        }
        let inside = inside_the_square(&window.get_graphics_native_image()).unwrap();
        assert_eq!(inside[0], inside[1], "a line: the inside is the CT's grey");
    }

    // On the next slice, 2 mm off it, the Axial view shows none; back on
    // its own slice, it shows again.
    let axial = find(window, "Axial view");
    wheel_down_over(window, &axial);
    find(window, "z 2.0 mm · 2/3");
    if rendered {
        assert_eq!(red_pixels(&window.get_graphics_native_image()), Some(0));
    }
    wheel_up_over(window, &axial);
    find(window, "z 0.0 mm · 1/3");
    if rendered {
        assert!(red_pixels(&window.get_graphics_native_image()).unwrap() > 0);
    }

    // Unticked, it is gone from every view; ticked, it is back.
    click(window, "PTV show");
    assert_eq!(find(window, "PTV show").accessible_checked(), Some(false));
    if rendered {
        for (view, image) in images().iter().enumerate() {
            assert_eq!(red_pixels(image), Some(0), "view {view} hides it");
        }
    }
    click(window, "PTV show");
    assert_eq!(find(window, "PTV show").accessible_checked(), Some(true));
    if rendered {
        for (view, image) in images().iter().enumerate() {
            assert!(red_pixels(image).unwrap() > 0, "view {view} shows it again");
        }
    }

    // A click on *line* fills it: its inside turns red over the grey, which
    // still shows through. Another click, and it is a line again.
    click(window, "PTV draw style, line");
    find(window, "PTV draw style, fill");
    if rendered {
        let inside = inside_the_square(&window.get_graphics_native_image()).unwrap();
        assert!(inside[0] > inside[1] + 40, "filled red: {inside:?}");
        assert!(inside[1] > 0, "see-through: {inside:?}");
        assert!(red_pixels(&window.get_graphics_native_image()).unwrap() > 0);
    }
    click(window, "PTV draw style, fill");
    find(window, "PTV draw style, line");
    if rendered {
        let inside = inside_the_square(&window.get_graphics_native_image()).unwrap();
        assert_eq!(inside[0], inside[1], "a line again: {inside:?}");
    }
    assert!(
        session.workspace().pending().is_empty(),
        "drawing changes no tag"
    );
}

/// Opens the planning CT in the graphics view.
fn show_planning_ct(window: &AppWindow) {
    window.invoke_open_graphics();
    let ct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CT-Sim"))
        .expect("the planning CT is listed") as i32;
    window.invoke_graphics_choose_series(ct);
    find(window, "z 0.0 mm · 1/3");
}

/// The Axial view's image.
fn axial_view(window: &AppWindow) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, "Axial view")
        .find(|element| element.accessible_role() == Some(AccessibleRole::Image))
        .expect("the Axial view")
}

/// The window point over patient point `x`, `y` on the Axial view's slice:
/// the CT's 16 × 16 mm image is fitted and centred in the view, its
/// top-left corner at x −8.5, y −8.5.
fn over(window: &AppWindow, x: f64, y: f64) -> LogicalPosition {
    let view = axial_view(window);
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

/// Clicks the left button at `position`, as a mouse does: onto the view,
/// press, release.
fn click_at(window: &AppWindow, position: LogicalPosition) {
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        },
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        },
    ] {
        window.window().dispatch_event(event);
    }
    slint::platform::update_timers_and_animations();
}

/// The tag table's rows.
fn tag_rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

/// The tag table's selected row.
fn selected_row(window: &AppWindow) -> TagTableRow {
    tag_rows(window)
        .into_iter()
        .find(|row| row.selected)
        .expect("a row is selected in the tag tree")
}

/// Clicks the tag table row `row` says, as the user does.
fn click_row(window: &AppWindow, row: impl Fn(&TagTableRow) -> bool) {
    let index = tag_rows(window)
        .iter()
        .find(|candidate| row(candidate))
        .expect("the row is listed")
        .index;
    window.invoke_tag_row_clicked(index);
    slint::platform::update_timers_and_animations();
}

/// Whether the views draw the selection: a highlighted line over its halo,
/// in each 2D view.
fn highlighted_everywhere(session: &Session) -> bool {
    let lines = session.graphics_lines();
    (0..3).all(|view| {
        lines
            .iter()
            .any(|line| line.view == view && line.colour == sigiledit::graphics::HALO)
    })
}

/// A point of the dose's isodose line on the Axial view at its slice
/// shown, clear of the contour, the slider and the toolbar.
fn isodose_point(session: &Session) -> [f64; 3] {
    session
        .graphics_lines()
        .into_iter()
        .filter(|line| line.view == 0 && line.colour != [255, 0, 0, 255])
        .flat_map(|line| line.points)
        .find(|point| point[0].abs() < 5.0 && point[1] > -4.0 && point[1] < 6.0)
        .expect("an isodose line on the Axial view")
}

fn contour(item: usize) -> Selected {
    Selected::Contour {
        roi_number: "1".to_owned(),
        item,
    }
}

fn ptv() -> Selected {
    Selected::Structure {
        roi_number: "1".to_owned(),
    }
}

// @req-11.14 @e2e @smoke: a structure, a contour and the dose object, each
// selected in the graphics view, are highlighted in the tag tree; each
// selected in the tag tree is highlighted in the graphics view. (Beams and
// control points are not drawn in F14: F15 adds their rows.)
#[test]
fn smoke_selection_is_linked_both_ways() {
    let dir = TempDir::with_dose("linking-smoke");
    let session = open(&dir);
    let window = session.window();
    show_planning_ct(window);

    // A contour: clicked on its line in the Axial view...
    click_at(window, over(window, -4.0, 2.0));
    assert_eq!(session.graphics_selected(), Some(contour(0)));
    // ...its Contour Sequence item is selected in the tag tree.
    assert_eq!(selected_row(window).item_label, "Item 1 of (3006,0040)");
    assert!(highlighted_everywhere(&session));
    // A structure: the same line clicked again selects its structure, and
    // its Structure Set ROI item in the tag tree.
    click_at(window, over(window, -4.0, 2.0));
    assert_eq!(session.graphics_selected(), Some(ptv()));
    assert_eq!(selected_row(window).item_label, "Item 1 of (3006,0020)");
    assert!(highlighted_everywhere(&session));
    // Selected in the tag tree, each is highlighted in the views: the
    // contour's item...
    click_row(window, |row| row.item_label == "Item 1 of (3006,0040)");
    assert_eq!(session.graphics_selected(), Some(contour(0)));
    assert!(highlighted_everywhere(&session));
    // ...the structure's ROI Contour item...
    click_row(window, |row| row.item_label == "Item 1 of (3006,0039)");
    assert_eq!(session.graphics_selected(), Some(ptv()));
    assert!(highlighted_everywhere(&session));

    // The dose object: an isodose line clicked, off the contour's slice...
    window.invoke_graphics_slice_moved(1);
    let point = isodose_point(&session);
    click_at(window, over(window, point[0], point[1]));
    assert_eq!(session.graphics_selected(), Some(Selected::Dose));
    // ...selects its Dose Units in the tag tree...
    assert_eq!(selected_row(window).tag, "(3004,0002)");
    assert!(
        session
            .graphics_lines()
            .iter()
            .any(|line| line.view == 0 && line.colour == sigiledit::graphics::HALO)
    );
    // ...and a click on empty image selects nothing; selecting the dose's
    // row in the tag tree selects it in the views again.
    click_at(window, over(window, 0.0, -7.0));
    assert_eq!(session.graphics_selected(), None);
    click_row(window, |row| row.tag == "(3004,0002)");
    assert_eq!(session.graphics_selected(), Some(Selected::Dose));
    assert_eq!(window.get_main_view(), MainView::Graphics);
    assert!(
        session.workspace().pending().is_empty(),
        "linking edits nothing"
    );
}

// @req-11.14 @e2e: the linking through clicks in the view and the tag tree
// with the Linked tags panel; an edit there goes to pending changes; and a
// ROI Display Color edited in the tag tree redraws the contour in its new
// colour before any save.
#[test]
#[ignore = "e2e"]
fn e2e_linking_and_a_colour_edit_redraw_before_any_save() {
    let dir = TempDir::with_dose("linking-e2e");
    let session = open(&dir);
    let window = session.window();
    let rtstruct = dir.0.join("rt").join("rtstruct-01.dcm");
    let on_disk = std::fs::read(&rtstruct).unwrap();

    // Given a structure shown on the CT...
    show_planning_ct(window);
    find(
        window,
        "Same frame of reference as plan, dose and structures",
    );
    find(window, "Click a contour, beam or dose line to see its tags");

    // ...when the user clicks its contour, the Linked tags panel lists it,
    // its ROI Display Color highlighted, and the tag tree selects its item.
    click_at(window, over(window, -4.0, 2.0));
    find(window, "Selected in view: PTV contour, slice 1");
    find(
        window,
        "RTSTRUCT \u{203A} ROI Contour Sequence [1] \u{203A} Contour Sequence [1]",
    );
    let colour = find(window, "(3006,002A) ROI Display Color");
    assert_eq!(colour.accessible_value().unwrap_or_default(), "255\\0\\0");
    let rows: Vec<_> = window.get_graphics_linked_rows().iter().collect();
    assert!(rows[0].linked && rows[0].tag == "(3006,002A)");
    assert_eq!(selected_row(window).item_label, "Item 1 of (3006,0040)");

    // An edit in the Linked tags panel goes to pending changes, one tag,
    // and redraws the contour at once.
    window.invoke_graphics_linked_edit(0, "0\\0\\255".into());
    assert_eq!(session.workspace().pending().len(), 1);
    assert_eq!(window.get_pending_count(), 1);
    let blue = [0, 0, 255, 255];
    assert!(
        session
            .graphics_lines()
            .iter()
            .any(|line| line.colour == blue)
    );

    // *Open in Tags* shows the contour's item in the Tags tab, where the
    // user edits its ROI Display Color in the tag tree...
    click(window, "Open in Tags");
    assert_eq!(window.get_main_view(), MainView::Tags);
    click_row(window, |row| row.tag == "(3006,002A)");
    window.invoke_edit_value();
    window.invoke_value_edited("0\\255\\0".into());
    window.invoke_value_enter();
    slint::platform::update_timers_and_animations();
    assert_eq!(session.workspace().pending().len(), 2);

    // ...then the contour redraws in the new colour in every view, before
    // any save: the file on disk is as it was.
    window.invoke_open_graphics();
    let green = [0, 255, 0, 255];
    for view in 0..3 {
        let colours: Vec<[u8; 4]> = session
            .graphics_lines()
            .iter()
            .filter(|line| line.view == view && line.colour != sigiledit::graphics::HALO)
            .filter(|line| line.colour == green || line.colour == blue)
            .map(|line| line.colour)
            .collect();
        assert!(!colours.is_empty() && colours.iter().all(|c| *c == green));
    }
    assert_eq!(std::fs::read(&rtstruct).unwrap(), on_disk, "nothing saved");

    // The dose object: clicked on an isodose line, listed with its Dose
    // Units highlighted; selected from the tag tree, highlighted.
    window.invoke_graphics_slice_moved(1);
    let point = isodose_point(&session);
    click_at(window, over(window, point[0], point[1]));
    assert_eq!(session.graphics_selected(), Some(Selected::Dose));
    find(window, "Selected in view: dose");
    let units = find(window, "(3004,0002) Dose Units");
    assert_eq!(units.accessible_value().unwrap_or_default(), "GY");
    click_at(window, over(window, 0.0, -7.0));
    click_row(window, |row| row.tag == "(3004,000E)");
    assert_eq!(session.graphics_selected(), Some(Selected::Dose));
}
