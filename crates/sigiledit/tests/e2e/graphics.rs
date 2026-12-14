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
//!   views. A beam's control-point rows are linked too (SE-75a); stepping
//!   through them is 11.11's test below.
//! - `e2e_linking_and_a_colour_edit_redraw_before_any_save` is 11.14's
//!   `@e2e` scenarios: the linking through real clicks, the Linked tags
//!   panel, an edit made in it going to pending changes, and a ROI Display
//!   Color edited in the tag tree redrawing the contour before any save.
//!
//! - `e2e_3d_view_places_the_volume_and_steps_the_slice_plane_with_2d`,
//!   `e2e_rtstruct_in_3d_stacks_contours_with_optional_surfaces` and
//!   `e2e_dose_and_plan_in_3d_and_none_on_another_frame_of_reference` are
//!   the `@e2e` scenarios of requirements 11.4/11.5 (#591, #592), 11.7
//!   (#594) and 11.9/11.10 (#596, #597): the 3D view (SE-76) on its own
//!   synthetic session (`test_corpus::scene3d_session`), read from the
//!   pixels it draws, which it composites on the CPU with or without an
//!   adapter (only its slab needs one).
//!
//! - `e2e_oblique_tilt_then_snap_to_a_gantry_40_beam` is the `@e2e`
//!   scenario of requirement 11.3 (#590): with a plan beam at gantry 40°,
//!   the user turns *Oblique (active view)* on in the Coronal view, tilts
//!   it by dragging a handle, and it redraws at that angle; then selects
//!   the beam and clicks *Snap to beam*, and the plane contains the beam's
//!   central axis.
//!
//! - `e2e_control_point_stepping_follows_the_tag_tree` is the `@e2e`
//!   scenario of requirement 11.11 (#598): with an arc selected
//!   (`test_corpus::stepping_session`), the user steps to the next control
//!   point with the Layers panel's stepper, at the minimum window, and the
//!   gantry angle, jaws and MLC shown update to it, inherited values
//!   included, and its control-point item is selected in the tag tree and
//!   listed in the Linked tags panel; a control point selected in the tag
//!   tree moves the stepper; it stops at both ends; nothing is edited.
//!
//! The 11.14 tests read what the views draw from the lines they draw
//! (`Session::graphics_lines`), never from read-back pixels, so they run
//! with or without a graphics adapter; the 11.3 test reads the plane each
//! view shows (`Session::graphics_plane`).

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
// control points are linked by SE-75a's and SE-77's tests.)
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

/// The window point at `at`, in the logical pixels of the 2D view titled
/// `title`.
fn in_view(
    window: &AppWindow,
    title: &str,
    at: sigiledit_model::graphics::view::Point,
) -> LogicalPosition {
    let view = ElementHandle::find_by_accessible_label(window, &format!("{title} view"))
        .find(|element| element.accessible_role() == Some(AccessibleRole::Image))
        .expect("the view");
    let corner = view.absolute_position();
    LogicalPosition::new(corner.x + at.x, corner.y + at.y)
}

/// Drags the left button from `from` to `to` in steps, as a mouse does.
fn drag(window: &AppWindow, from: LogicalPosition, to: LogicalPosition) {
    let mut events = vec![
        WindowEvent::PointerMoved { position: from },
        WindowEvent::PointerPressed {
            position: from,
            button: PointerEventButton::Left,
        },
    ];
    for step in 1..=8 {
        let t = step as f32 / 8.0;
        events.push(WindowEvent::PointerMoved {
            position: LogicalPosition::new(
                from.x + (to.x - from.x) * t,
                from.y + (to.y - from.y) * t,
            ),
        });
    }
    events.push(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    for event in events {
        window.window().dispatch_event(event);
    }
    slint::platform::update_timers_and_animations();
}

/// The angle between two directions, in degrees, either way round.
fn degrees_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let cos = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (length(a) * length(b));
    cos.abs().min(1.0).acos().to_degrees()
}

// @req-11.3 @e2e: an oblique reformat tilts freely by hand and snaps to a
// gantry-40° beam's central axis in one click.
#[test]
#[ignore = "e2e"]
fn e2e_oblique_tilt_then_snap_to_a_gantry_40_beam() {
    use sigiledit_model::graphics::beam_geometry::Angles;
    use sigiledit_model::graphics::oblique::{beam_axis, plane_contains_axis};
    use sigiledit_model::graphics::view::Point;

    let dir = TempDir::with_files("oblique", test_corpus::oblique_session(DEFAULT_SEED));
    let plan = dir.0.join(test_corpus::OBLIQUE_PLAN);
    let on_disk = std::fs::read(&plan).unwrap();
    let session = open(&dir);
    let window = session.window();

    // Given the synthetic patient's planning CT, its Coronal view an
    // orthogonal reformat, and a plan with a beam at gantry 40°...
    show_planning_ct(window);
    find(window, "Coronal");
    let coronal = session.graphics_plane(1).expect("the coronal reformat");
    assert!(degrees_between(coronal.normal(), [0.0, 1.0, 0.0]) < 1e-9);
    let beams: Vec<_> = window.get_graphics_beams().iter().collect();
    assert_eq!(beams[2].name, test_corpus::OBLIQUE_BEAM);
    assert_eq!(beams[2].angles, "G 40.0° T 0.0°");
    // ...with no beam selected, *Snap to beam* is disabled and says why.
    let snap = find(window, "Snap to beam");
    assert_eq!(
        snap.accessible_description().unwrap_or_default(),
        "Select a beam to snap to"
    );
    click(window, "Snap to beam");
    assert!(session.graphics_tilt_handles().is_none(), "nothing snapped");

    // When the user makes the Coronal view active and turns Oblique on...
    let (_, centre, _) = {
        click_at(window, in_view(window, "Coronal", Point::new(20.0, 120.0)));
        click(window, "Oblique (active view)");
        session
            .graphics_tilt_handles()
            .expect("the Coronal view is oblique")
    };
    find(window, "Coronal \u{00B7} oblique");
    assert_eq!(
        find(window, "Oblique (active view)").accessible_checked(),
        Some(true)
    );
    let (view, _, [handle, _]) = session.graphics_tilt_handles().unwrap();
    assert_eq!(view, 1);
    let before = window.get_graphics_coronal_image();

    // ...and tilts the plane by hand: the handle on the horizontal line
    // turned 30° clockwise round the crosshair's centre...
    let arm = handle.x - centre.x;
    let turned = Point::new(
        centre.x + arm,
        centre.y + arm.abs() * 30f32.to_radians().tan(),
    );
    drag(
        window,
        in_view(window, "Coronal", handle),
        in_view(window, "Coronal", turned),
    );

    // ...then the reformat redraws at that angle: its readout and angle
    // field say 30°, its plane is 30° from the coronal, and its image
    // changed (when an adapter drew it).
    let readout = window.get_graphics_coronal_position().to_string();
    assert!(
        readout.ends_with("V 30.0°") || readout.ends_with("V \u{2212}30.0°"),
        "{readout}"
    );
    find(window, &readout);
    let tilted = session.graphics_plane(1).unwrap();
    assert!(
        (degrees_between(tilted.normal(), coronal.normal()) - 30.0).abs() < 0.05,
        "{:?}",
        tilted.normal()
    );
    let field = find(window, "Tilt about the vertical axis, degrees");
    assert!(
        field
            .accessible_value()
            .unwrap_or_default()
            .ends_with("30.0")
    );
    if before.size().width > 0 {
        assert!(window.get_graphics_coronal_image() != before, "redrawn");
    }

    // When the user selects the gantry-40° beam in the beam list and
    // chooses Snap to beam...
    let coronal_view = ElementHandle::find_by_accessible_label(window, "Coronal view")
        .find(|element| element.accessible_role() == Some(AccessibleRole::Image))
        .unwrap();
    let (corner, size) = (coronal_view.absolute_position(), coronal_view.size());
    let beams_button = ElementHandle::find_by_accessible_label(window, "Beams")
        .find(|button| {
            let at = button.absolute_position();
            at.x >= corner.x
                && at.y >= corner.y
                && at.x < corner.x + size.width
                && at.y < corner.y + size.height
        })
        .expect("the Coronal view's Beams button");
    beams_button.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    find(window, "Select beam G40").invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(
        find(window, "Select beam G40").accessible_checked(),
        Some(true)
    );
    let snap = find(window, "Snap to beam");
    assert_ne!(
        snap.accessible_description().unwrap_or_default(),
        "Select a beam to snap to"
    );
    // The beam list is a popup still open over the window, which a click
    // outside it only closes: the button is pressed as assistive
    // technology does.
    snap.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();

    // ...then the plane contains the beam's central axis, through its
    // isocentre.
    let axis = beam_axis(Angles {
        gantry: test_corpus::OBLIQUE_GANTRY,
        collimator: 0.0,
        couch: 0.0,
    });
    let plane = session.graphics_plane(1).unwrap();
    assert!(plane_contains_axis(
        &plane,
        test_corpus::OBLIQUE_ISOCENTRE,
        axis,
        1e-6
    ));
    assert!(!plane_contains_axis(
        &tilted,
        test_corpus::OBLIQUE_ISOCENTRE,
        axis,
        1e-3
    ));
    find(window, "Coronal \u{00B7} oblique");

    // Tilting and snapping changed only the view: no tag, no file.
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
    assert_eq!(std::fs::read(&plan).unwrap(), on_disk, "nothing is written");
}

/// The 3D view's image's pixels as red, green, blue, with its width and
/// height. The 3D view is composited on the CPU, so it is drawn with or
/// without an adapter; only its slab needs one.
fn three_d_pixels(window: &AppWindow) -> (u32, u32, Vec<[u8; 3]>) {
    pixels_of(&window.get_graphics_three_d().image).expect("the 3D view is drawn")
}

/// How many of `pixels` are `colour`.
fn count(pixels: &[[u8; 3]], colour: [u8; 3]) -> usize {
    pixels.iter().filter(|p| **p == colour).count()
}

/// The mean row of the pixels of the 3D view in `colour`, if any.
fn mean_row(window: &AppWindow, colour: [u8; 3]) -> Option<f64> {
    let (width, _, pixels) = three_d_pixels(window);
    let rows: Vec<f64> = pixels
        .iter()
        .enumerate()
        .filter(|(_, p)| **p == colour)
        .map(|(i, _)| (i as u32 / width) as f64)
        .collect();
    (!rows.is_empty()).then(|| rows.iter().sum::<f64>() / rows.len() as f64)
}

/// Whether `pixel` is a red, such as a structure's or a dose level's,
/// shaded or blended: far more red than green or blue.
fn reddish(pixel: &[u8; 3]) -> bool {
    let [r, g, b] = pixel.map(i32::from);
    r > 120 && g < 130 && b < 130 && r > g + 60 && r > b + 40
}

/// The 3D view's pixels now, to compare one drawing with another.
fn three_d_image(window: &AppWindow) -> Vec<[u8; 3]> {
    three_d_pixels(window).2
}

/// The slice plane's outline colour: the viewport accent, #DB8FDB.
const ACCENT: [u8; 3] = [0xDB, 0x8F, 0xDB];

/// A beam's axis and isocentre in 3D: #5AD2F4.
const BEAM: [u8; 3] = [0x5A, 0xD2, 0xF4];

/// Whether the 3D view drew its slab: pixels of the volume in grey, which
/// nothing else draws. Only with an adapter.
fn slab_drawn(window: &AppWindow) -> bool {
    let (_, _, pixels) = three_d_pixels(window);
    pixels
        .iter()
        .any(|p| p[0] == p[1] && p[1] == p[2] && p[0] > 40 && *p != [255, 255, 255])
}

/// The bytes of every file in `dir`, by name, to show nothing was written.
fn files_in(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                files.push((path, bytes));
            }
        }
    }
    files.sort();
    files
}

/// Opens the planning CT of the 3D view's session.
fn open_3d(test: &str) -> (TempDir, Session) {
    let dir = TempDir::with_files(test, test_corpus::scene3d_session(DEFAULT_SEED));
    let session = open(&dir);
    show_planning_ct(session.window());
    (dir, session)
}

// @req-11.4 @req-11.5 @e2e: the 3D view places the volume in patient
// coordinates with orientation labels, and the current slice as a plane
// that steps with the 2D views' scrolling.
#[test]
#[ignore = "e2e"]
fn e2e_3d_view_places_the_volume_and_steps_the_slice_plane_with_2d() {
    let (dir, session) = open_3d("3d-place");
    let before = files_in(&dir.0);
    let window = session.window();

    // When the user opens the 3D view...
    let view = window.get_graphics_three_d();
    assert!(view.shown);
    let three_d = find(window, "3D view");
    assert!(three_d.size().height >= 260.0, "{:?}", three_d.size());
    // ...the volume is drawn in patient coordinates, with orientation
    // labels: from the front, the patient's Left on the right, the head
    // up.
    for label in ["R", "L", "A", "P", "H", "F"] {
        find(window, &format!("Orientation {label}"));
    }
    let labels: Vec<_> = view.labels.iter().collect();
    let at = |name: &str| labels.iter().find(|l| l.text == name).unwrap();
    assert!(at("L").x > at("R").x, "Left on the right, from the front");
    assert!(at("H").y < at("F").y, "head up");
    // The box's edges, #A6A6AD a little see-through, over the
    // background.
    let (_, _, pixels) = three_d_pixels(window);
    let edge = |p: &&[u8; 3]| {
        (120..=175).contains(&p[0]) && p[1].abs_diff(p[0]) <= 2 && (5..=8).contains(&(p[2] - p[0]))
    };
    assert!(pixels.iter().filter(edge).count() > 0, "the box");
    // The current slice is drawn as a plane, and the readout says which.
    find(window, "Slice plane 1 / 3");
    let first = mean_row(window, ACCENT).expect("the slice plane's outline");

    // When the user scrolls slices in the 2D view, the plane steps with it:
    // up, towards the head, a slice at a time.
    let axial = find(window, "Axial view");
    wheel_down_over(window, &axial);
    find(window, "z 2.0 mm · 2/3");
    find(window, "Slice plane 2 / 3");
    let second = mean_row(window, ACCENT).unwrap();
    assert!(second < first - 1.0, "{first} then {second}");
    wheel_down_over(window, &axial);
    find(window, "Slice plane 3 / 3");
    let third = mean_row(window, ACCENT).unwrap();
    assert!(third < second - 1.0, "{second} then {third}");
    assert!(
        ((first - second) - (second - third)).abs() < 1.5,
        "even steps"
    );

    // The slab: Full and MIP at first; a thinner slab and another mode
    // draw the volume differently (with an adapter to draw it).
    find(window, "Slab thickness, Full");
    find(window, "Projection, MIP");
    let rendered = slab_drawn(window);
    if !rendered {
        eprintln!("no adapter: the slab is not drawn, so its pixels are not checked");
    }
    let full = three_d_image(window);
    click(window, "Slab thickness, Full");
    find(window, "Slab thickness, 5 mm");
    let thin = three_d_image(window);
    click(window, "Projection, MIP");
    find(window, "Projection, MinIP");
    let min = three_d_image(window);
    if rendered {
        assert!(thin != full, "a 5 mm slab draws differently");
        assert!(min != thin, "MinIP draws differently");
    }

    // Nothing is edited or written.
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
    assert_eq!(files_in(&dir.0), before, "nothing is written");
}

// @req-11.7 @e2e: the RTSTRUCT in 3D: each structure's contour on the
// slice plane shown, in its colour (bug 1034: no longer every slice's,
// stacked), surfaces that can be switched on, and a structure hidden by
// its checkbox hidden in 3D too.
#[test]
#[ignore = "e2e"]
fn e2e_rtstruct_in_3d_stacks_contours_with_optional_surfaces() {
    let (dir, session) = open_3d("3d-rtstruct");
    let before = files_in(&dir.0);
    let window = session.window();
    // The view turned a little, so the contour on the slice plane is seen
    // as the square it is rather than edge on.
    for _ in 0..6 {
        click_3d_menu(window, "Orbit up");
    }

    // When the user shows the RTSTRUCT in the 3D view, its structure, PTV,
    // is drawn on the slice plane in its colour, red.
    find(window, "PTV show");
    let (_, _, pixels) = three_d_pixels(window);
    let red = count(&pixels, [255, 0, 0]);
    assert!(red > 0, "the contour in its colour");

    // Surfaces are off at first, and can be switched on: the surface is
    // drawn, shaded, in the structure's colour, and off again.
    let surfaces = find(window, "Surfaces");
    assert_eq!(surfaces.accessible_checked(), Some(false));
    let without = three_d_image(window);
    press(window, "Surfaces");
    assert_eq!(find(window, "Surfaces").accessible_checked(), Some(true));
    let with = three_d_image(window);
    assert!(with != without, "the surface is drawn");
    let (_, _, pixels) = three_d_pixels(window);
    assert!(
        pixels.iter().any(|p| reddish(p) && *p != [255, 0, 0]),
        "shaded red"
    );
    press(window, "Surfaces");
    assert!(three_d_image(window) == without, "and gone");

    // Hiding the structure with its checkbox hides it in 3D too.
    press(window, "PTV show");
    let (_, _, pixels) = three_d_pixels(window);
    assert_eq!(count(&pixels, [255, 0, 0]), 0, "hidden in 3D");
    press(window, "PTV show");
    let (_, _, pixels) = three_d_pixels(window);
    assert_eq!(count(&pixels, [255, 0, 0]), red, "shown again");

    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
    assert_eq!(files_in(&dir.0), before, "nothing is written");
}

/// Clicks the control labelled `label` as assistive technology does: the
/// Layers panel's lower rows lie below the fold at the minimum window.
fn press(window: &AppWindow, label: &str) {
    find(window, label).invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
}

/// Opens the 3D view's menu and clicks `row`; the menu stays open, so it is
/// closed again by a click outside it.
fn click_3d_menu(window: &AppWindow, row: &str) {
    find(window, "3D view menu").invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    find(window, row).invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
}

// @req-11.9 @req-11.10 @e2e: the dose's isodose surface at the chosen
// level, and the plan's isocentre, beam axes and field outlines at its
// angles; on a series of another Frame of Reference, none of it, and the
// Structures, Dose and Plan sections dimmed.
#[test]
#[ignore = "e2e"]
fn e2e_dose_and_plan_in_3d_and_none_on_another_frame_of_reference() {
    let (dir, session) = open_3d("3d-dose-plan");
    let before = files_in(&dir.0);
    let window = session.window();
    // The Plan section, and on a CBCT the mismatch box above it, lie below
    // the Layers panel's fold at the minimum window, where it scrolls to:
    // the window is made taller so the test reaches them.
    window.window().set_size(LogicalSize::new(1024.0, 1200.0));
    slint::platform::update_timers_and_animations();
    for _ in 0..4 {
        click_3d_menu(window, "Orbit up");
        click_3d_menu(window, "Orbit right");
    }

    // When the user shows RTDOSE in the 3D view, an isodose surface is
    // drawn at the chosen level: the highest level shown, 105%, at first.
    find(window, "DOSE");
    let level = find(window, "3D surface level");
    assert_eq!(level.accessible_value().unwrap_or_default(), "105%");
    let at_95 = three_d_image(window);
    let layers = window.get_graphics_layers_3d();
    let levels: Vec<String> = layers.levels.iter().map(|l| l.to_string()).collect();
    let eighty = levels
        .iter()
        .position(|l| l == "80%")
        .expect("the 80% level") as i32;
    // Changing the level redraws the surface.
    window.invoke_graphics_surface_level(eighty);
    slint::platform::update_timers_and_animations();
    assert_eq!(window.get_graphics_layers_3d().level, eighty);
    let at_80 = three_d_image(window);
    assert!(at_80 != at_95, "the surface moved with the level");

    // The plan: Beams & isocenter on at first, Field outlines off. The
    // isocentre and the beam's central axis are drawn at its angles.
    find(window, "PLAN");
    assert_eq!(
        find(window, "Beams & isocenter").accessible_checked(),
        Some(true)
    );
    assert_eq!(
        find(window, "Field outlines").accessible_checked(),
        Some(false)
    );
    let (_, _, pixels) = three_d_pixels(window);
    let axis = count(&pixels, BEAM);
    assert!(axis > 0, "the axis and isocentre");
    let without_outline = three_d_image(window);
    press(window, "Field outlines");
    assert_eq!(
        find(window, "Field outlines").accessible_checked(),
        Some(true)
    );
    assert!(
        three_d_image(window) != without_outline,
        "the field outline is drawn"
    );
    // Off again, and the beams off: no beam colour left.
    press(window, "Field outlines");
    press(window, "Beams & isocenter");
    let (_, _, pixels) = three_d_pixels(window);
    assert_eq!(count(&pixels, BEAM), 0, "no beams");
    press(window, "Beams & isocenter");

    // The geometry drawn is the plan's: its isocentre and its gantry,
    // collimator and couch angles, through the model the 2D views share.
    let beams = window.get_graphics_beams();
    let row = beams
        .iter()
        .find(|beam| beam.name == test_corpus::SCENE3D_BEAM)
        .expect("the beam is listed");
    assert_eq!(row.angles, "G 40.0° T 10.0°");

    // On a CBCT, of its own Frame of Reference: no overlay is drawn in 3D,
    // and the three sections are dimmed and take no clicks.
    let cbct = window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with("CBCT"))
        .expect("a CBCT is listed") as i32;
    window.invoke_graphics_choose_series(cbct);
    slint::platform::update_timers_and_animations();
    assert!(window.get_graphics_three_d().shown);
    let (_, _, pixels) = three_d_pixels(window);
    assert_eq!(count(&pixels, BEAM), 0, "no beams");
    assert_eq!(count(&pixels, [255, 0, 0]), 0, "no contours");
    assert!(!pixels.iter().any(reddish), "no dose surface, no structure");
    for label in [
        "PTV show",
        "Surfaces",
        "Isodose lines",
        "Beams & isocenter",
        "Field outlines",
    ] {
        assert_eq!(
            find(window, label).accessible_enabled(),
            Some(false),
            "{label} takes no clicks"
        );
    }
    assert!(!window.get_graphics_layers_3d().plan_enabled);
    // The volume and its plane still draw.
    find(window, "Orientation L");
    assert!(mean_row(window, ACCENT).is_some());

    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
    assert_eq!(files_in(&dir.0), before, "nothing is written");
}

/// Turns the wheel over the Layers panel far enough to scroll it to its
/// end, where the Plan section and its stepper are at the minimum window.
fn scroll_layers_down(window: &AppWindow) {
    let layers = find(window, "Layers");
    let (at, size) = (layers.absolute_position(), layers.size());
    let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y: -2000.0,
        });
    slint::platform::update_timers_and_animations();
}

/// The tag tree's selected row's item label, such as *Item 2 of
/// (300A,0111)*.
fn selected_item(window: &AppWindow) -> String {
    selected_row(window).item_label.to_string()
}

// @req-11.11 @e2e: with an arc selected, the user steps to the next control
// point: the gantry angle and the jaw and MLC aperture update to it, and its
// control-point item is selected in the tag tree.
#[test]
#[ignore = "e2e"]
fn e2e_control_point_stepping_follows_the_tag_tree() {
    use test_corpus::{STEPPING_BEAM, STEPPING_GANTRY, STEPPING_PLAN};

    let dir = TempDir::with_files("stepping", test_corpus::stepping_session(DEFAULT_SEED));
    let plan = dir.0.join(STEPPING_PLAN);
    let on_disk = std::fs::read(&plan).unwrap();
    let session = open(&dir);
    let window = session.window();
    let count = STEPPING_GANTRY.len();

    // Given the synthetic patient's planning CT, with its plan's beams on
    // it, and no beam selected: the stepper takes no clicks.
    show_planning_ct(window);
    find(
        window,
        "Same frame of reference as plan, dose and structures",
    );
    scroll_layers_down(window);
    assert_eq!(
        find(window, "Next control point").accessible_enabled(),
        Some(false)
    );
    find(window, "Control point \u{2014} / \u{2014}");

    // ...when the user selects the arc in a view's beam list...
    find(window, "Beams").invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    let choose = format!("Select beam {STEPPING_BEAM}");
    find(window, &choose).invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(find(window, &choose).accessible_checked(), Some(true));
    // (The beam list is a popup still over the window: a click outside it
    // only closes it.)
    click(window, &format!("Control point 1 / {count}"));
    // The readout under the stepper scrolls into view with it.
    scroll_layers_down(window);
    find(
        window,
        "Gantry 180.0° \u{00B7} Coll 30.0° \u{00B7} Couch 0.0°",
    );
    find(
        window,
        "Jaws X \u{2212}50.0 / 50.0 \u{00B7} Y \u{2212}60.0 / 60.0",
    );
    find(
        window,
        "MLC 4 pairs \u{00B7} 4 open \u{00B7} widest 20.0 mm",
    );
    assert_eq!(
        find(window, "Previous control point").accessible_enabled(),
        Some(false),
        "at the first control point"
    );

    // ...and steps to the next control point with a click...
    click(window, "Next control point");

    // ...then the gantry angle updates to that control point's, the jaws
    // and MLC it inherits stay in force...
    find(window, &format!("Control point 2 / {count}"));
    find(
        window,
        "Gantry 225.0° \u{00B7} Coll 30.0° \u{00B7} Couch 0.0°",
    );
    find(
        window,
        "Jaws X \u{2212}50.0 / 50.0 \u{00B7} Y \u{2212}60.0 / 60.0",
    );
    find(
        window,
        "MLC 4 pairs \u{00B7} 4 open \u{00B7} widest 20.0 mm",
    );
    // ...its control-point item is selected in the tag tree, the Graphics
    // tab still shown...
    assert_eq!(selected_item(window), "Item 2 of (300A,0111)");
    assert_eq!(window.get_main_view(), MainView::Graphics);
    // ...and the Linked tags panel lists the item.
    find(window, "Selected in view: ARC, control point 2");
    find(
        window,
        "RTPLAN \u{203A} Beam Sequence [3] \u{203A} Control Point Sequence [2]",
    );
    let gantry = find(window, "(300A,011E) Gantry Angle");
    assert_eq!(gantry.accessible_value().unwrap_or_default(), "225");

    // The next control point holds its own Y jaws and MLC: the aperture
    // changes with it.
    click(window, "Next control point");
    find(
        window,
        "Gantry 270.0° \u{00B7} Coll 30.0° \u{00B7} Couch 0.0°",
    );
    find(
        window,
        "Jaws X \u{2212}50.0 / 50.0 \u{00B7} Y \u{2212}40.0 / 40.0",
    );
    find(
        window,
        "MLC 4 pairs \u{00B7} 2 open \u{00B7} widest 20.0 mm",
    );
    assert_eq!(selected_item(window), "Item 3 of (300A,0111)");

    // Selecting another control-point item in the tag tree moves the
    // stepper to it: the last, where Next takes no clicks.
    let last = format!("Item {count} of (300A,0111)");
    click_row(window, |row| row.item_label == last.as_str());
    scroll_layers_down(window);
    find(window, &format!("Control point {count} / {count}"));
    find(
        window,
        "Gantry 0.0° \u{00B7} Coll 30.0° \u{00B7} Couch 0.0°",
    );
    find(window, "Selected in view: ARC, control point 5");
    assert_eq!(
        find(window, "Next control point").accessible_enabled(),
        Some(false)
    );
    click(window, "Next control point");
    find(window, &format!("Control point {count} / {count}"));

    // Stepping back stops at the first control point.
    for _ in 0..count + 1 {
        click(window, "Previous control point");
    }
    find(window, &format!("Control point 1 / {count}"));
    assert_eq!(selected_item(window), "Item 1 of (300A,0111)");
    assert_eq!(
        find(window, "Previous control point").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        find(window, "Next control point").accessible_enabled(),
        Some(true)
    );

    // Stepping changed the view and the selection only: no tag, no file.
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
    assert_eq!(std::fs::read(&plan).unwrap(), on_disk, "nothing is written");
}
