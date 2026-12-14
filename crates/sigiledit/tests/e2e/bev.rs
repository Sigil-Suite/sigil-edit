// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end-to-end test of the beam's-eye view (SE-78):
//! `e2e_beams_eye_view_opens_from_a_beam_and_steps_with_its_control_points`
//! is the `@e2e` scenario of requirement 11.12 (#599). With the synthetic
//! patient open (`test_corpus::bev_session`: the small session, its plan
//! given the arc `ARC` with an MLC of four leaf pairs), the user opens the
//! beam's-eye view from the arc's item in the tag tree; it shows the jaws,
//! the MLC aperture, the projected structure, the isocenter crosshair and
//! the scale at the isocenter; it steps with the control points; and it
//! opens from the RTPLAN view and from a beam in the 3D view too. Nothing
//! is edited or written.
//!
//! What the view draws is read from what it shows (`get_bev`) and from the
//! pixels of its picture, which it draws on the CPU, so the test runs with
//! or without a graphics adapter.
//!
//! The DRR background (SE-79) has the two `@e2e` scenarios of requirement
//! 11.13 (#600): `e2e_drr_background_follows_its_presets_and_the_control_point`
//! turns it on (on the software adapter, or on macOS the Metal device; not
//! run without one), switches its presets and steps the control point;
//! `e2e_beams_eye_view_works_without_the_drr` shows the view with it off,
//! and on with no adapter, still drawing the jaws, the MLC, the structure
//! and the crosshair.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, BevView, MainView, TagTableRow};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, STEPPING_BEAM, STEPPING_GANTRY, bev_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-e2e-bev-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(bev_session(DEFAULT_SEED), &dir).unwrap();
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

/// Every file under `dir`, with its bytes, in order.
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

/// The first element labelled `label`.
fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// The element labelled `label` inside the one labelled `within`: for the
/// beam's-eye view, its whole view, not its tab.
fn find_in(window: &AppWindow, within: &str, label: &str) -> ElementHandle {
    let wanted = label.to_owned();
    let container = ElementHandle::find_by_accessible_label(window, within)
        .find(|e| {
            within != "Beam's-eye view" || e.accessible_role() == Some(AccessibleRole::Groupbox)
        })
        .unwrap_or_else(|| panic!("an element labelled {within:?}"));
    container
        .query_descendants()
        .match_predicate(move |e: &ElementHandle| {
            e.accessible_label().as_deref() == Some(wanted.as_str())
        })
        .find_first()
        .unwrap_or_else(|| panic!("{within} holds no element labelled {label:?}"))
}

/// The view tab titled `title`, in the window's one view tab row (bug
/// 1035).
fn view_tab(window: &AppWindow, title: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, title)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
        .unwrap_or_else(|| panic!("the {title} tab"))
}

/// A click on `element`.
fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Selects the patient tree's instance whose label starts with `name`,
/// scrolling the tree until it is in view, as the user would.
fn select_instance(window: &AppWindow, name: &str) {
    let tree = find(window, "Patient tree");
    let (tree_at, tree_size) = (tree.absolute_position(), tree.size());
    let in_view = |row: &ElementHandle| {
        let (at, size) = (row.absolute_position(), row.size());
        at.y >= tree_at.y && at.y + size.height <= tree_at.y + tree_size.height + 0.5
    };
    for _ in 0..50 {
        let prefix = name.to_owned();
        let row = tree
            .query_descendants()
            .match_predicate(move |e: &ElementHandle| {
                e.accessible_label()
                    .is_some_and(|label| label.starts_with(prefix.as_str()))
            })
            .find_all()
            .into_iter()
            .find(|row| in_view(row));
        if let Some(row) = row {
            click(&row);
            return;
        }
        let at = LogicalPosition::new(
            tree_at.x + tree_size.width / 2.0,
            tree_at.y + tree_size.height / 2.0,
        );
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: at,
                delta_x: 0.0,
                delta_y: -84.0,
            });
        slint::platform::update_timers_and_animations();
    }
    panic!("no patient tree row {name:?}");
}

fn tag_rows(window: &AppWindow) -> Vec<TagTableRow> {
    window.get_tag_rows().iter().collect()
}

/// The tag tree's first row `row` says is the one, its index.
fn row_index(window: &AppWindow, row: impl Fn(&TagTableRow) -> bool) -> i32 {
    tag_rows(window)
        .iter()
        .find(|candidate| row(candidate))
        .expect("the row is listed")
        .index
}

/// The tag tree's selected row's item label, such as *Item 2 of
/// (300A,0111)*.
fn selected_item(window: &AppWindow) -> String {
    tag_rows(window)
        .iter()
        .find(|row| row.selected)
        .map(|row| row.item_label.to_string())
        .unwrap_or_default()
}

/// The side panel's button labelled `label`: in the beam's-eye view, at
/// the window's right, not the Graphics tab's stepper of the same name.
fn side_button(window: &AppWindow, label: &str) -> ElementHandle {
    find_in(window, "Beam's-eye view", label)
}

/// The beam selector's labels, and the one chosen.
fn selector(view: &BevView) -> (Vec<String>, Option<usize>) {
    let beams: Vec<_> = view.beams.iter().collect();
    (
        beams.iter().map(|beam| beam.label.to_string()).collect(),
        beams.iter().position(|beam| beam.chosen),
    )
}

/// The picture's pixels, RGB, and its width.
fn picture(view: &BevView) -> (u32, Vec<[u8; 3]>) {
    let buffer = view.image.to_rgba8().expect("a picture");
    let pixels = buffer
        .as_slice()
        .iter()
        .map(|pixel| [pixel.r, pixel.g, pixel.b])
        .collect();
    (buffer.width(), pixels)
}

fn count(pixels: &[[u8; 3]], colour: [u8; 4]) -> usize {
    pixels
        .iter()
        .filter(|pixel| **pixel == [colour[0], colour[1], colour[2]])
        .count()
}

/// Pixels of the MLC's leaves: the slate blue over black.
fn leaves(pixels: &[[u8; 3]]) -> usize {
    pixels
        .iter()
        .filter(|[r, g, b]| *b > r.saturating_add(40) && g > r && *r > 40)
        .count()
}

// @req-11.12 @e2e: the user opens the beam's-eye view from a beam in the
// tag tree; it shows the jaws, the MLC aperture, the projected structures,
// an isocenter crosshair and a scale at isocenter; it steps with the
// control points; and it can also be opened from a beam in the 3D view.
#[test]
#[ignore = "e2e"]
fn e2e_beams_eye_view_opens_from_a_beam_and_steps_with_its_control_points() {
    use sigiledit::graphics::bev::{CROSSHAIR_COLOUR, JAWS_COLOUR};

    let dir = TempDir::new("open-and-step");
    let on_disk = files_in(&dir.0);
    let session = open(&dir);
    let window = session.window();
    let count_points = STEPPING_GANTRY.len();

    // Given the synthetic patient is open: View › Beam's-Eye View can open.
    assert!(window.get_beams_eye_available());

    // When the user opens the beam's-eye view from the arc's item in the
    // tag tree: its plan shown there, the Beam Sequence opened, the item
    // selected, and its context menu's Beam's-Eye View chosen...
    select_instance(window, "rtplan-01");
    let sequence = row_index(window, |row| row.tag == "(300A,00B0)");
    window.invoke_tag_caret_clicked(sequence);
    let arc = row_index(window, |row| row.item_label == "Item 3 of (300A,00B0)");
    window.invoke_tag_row_clicked(arc);
    let row = &tag_rows(window)[arc as usize];
    assert!(row.selected && row.can_open_beam, "the menu offers it");
    window.invoke_tag_row_context_beams_eye(arc);
    slint::platform::update_timers_and_animations();

    // ...then it shows the arc, chosen among every beam of the plan...
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    let view = window.get_bev();
    let (labels, chosen) = selector(&view);
    assert_eq!(labels.len(), 3, "every beam: {labels:?}");
    assert_eq!(chosen, Some(2));
    assert!(labels[2].ends_with(STEPPING_BEAM));
    find_in(window, "Beam's-eye view", &labels[2]);
    // ...at its first control point, its angles and the scale over it...
    assert_eq!(
        (
            view.gantry.as_str(),
            view.collimator.as_str(),
            view.couch.as_str()
        ),
        ("180.0°", "30.0°", "0.0°")
    );
    find(window, "Gantry 180.0° · Coll 30.0° · Couch 0.0°");
    find(window, "SAD 1000 mm · ticks 1 cm at isocenter");
    find(window, &format!("Control point 1 of {count_points}"));
    // ...its jaws and aperture read out...
    find(window, "Jaw X \u{2212}50.0 / 50.0");
    find(window, "Jaw Y \u{2212}60.0 / 60.0");
    find(window, "Open leaves 4 of 4 pairs");
    // ...the structure, with its checkbox, and the jaws in the legend...
    let legend: Vec<String> = view
        .legend
        .iter()
        .map(|entry| entry.label.to_string())
        .collect();
    assert_eq!(legend, ["Jaws"]);
    find_in(window, "Legend", "Jaws");
    let structures: Vec<String> = view
        .legend_structures
        .iter()
        .map(|entry| entry.label.to_string())
        .collect();
    assert_eq!(structures.len(), 1, "{structures:?}");
    find_in(window, "Legend", &format!("Legend {}", structures[0]));
    find_in(window, "Legend", &format!("Legend {} show", structures[0]));
    // ...and the picture: on black, the leaves, the dashed jaws, the
    // crosshair with its ticks, and the structure in its colour.
    let (width, first) = picture(&view);
    assert_eq!(first[0], [0, 0, 0]);
    assert!(leaves(&first) > 1000, "the MLC's leaves");
    assert!(count(&first, JAWS_COLOUR) > 50, "the jaws");
    assert!(
        count(&first, CROSSHAIR_COLOUR) > width as usize,
        "the crosshair"
    );
    assert!(
        first.iter().any(|[r, g, b]| *r > 200 && *g < 60 && *b < 60),
        "the red structure"
    );

    // When the user steps to the next control point, twice...
    click(&side_button(window, "Next control point"));
    find(window, "Gantry 225.0° · Coll 30.0° · Couch 0.0°");
    assert_eq!(selected_item(window), "Item 2 of (300A,0111)");
    click(&side_button(window, "Next control point"));
    // ...then the gantry, the jaws and the aperture are that control
    // point's, and its item is selected in the tag tree.
    find(window, &format!("Control point 3 of {count_points}"));
    find(window, "Gantry 270.0° · Coll 30.0° · Couch 0.0°");
    find(window, "Jaw Y \u{2212}40.0 / 40.0");
    find(window, "Open leaves 2 of 4 pairs");
    assert_eq!(selected_item(window), "Item 3 of (300A,0111)");
    let (_, third) = picture(&window.get_bev());
    assert!(leaves(&third) > leaves(&first), "the middle pairs closed");
    // Previous steps back.
    click(&side_button(window, "Previous control point"));
    find(window, "Gantry 225.0° · Coll 30.0° · Couch 0.0°");
    find(window, "Jaw Y \u{2212}60.0 / 60.0");
    assert_eq!(selected_item(window), "Item 2 of (300A,0111)");

    // It opens from the RTPLAN view: the arc's BEV button, at its first
    // control point. The RTPLAN view is in the inspector, which folds to
    // its rail at the minimum window (bug 1035): one pixel wider shows it.
    // The Tag tree tab is in the window's one view tab row.
    slint::ComponentHandle::window(window).set_size(LogicalSize::new(1025.0, 700.0));
    click(&view_tab(window, "Tag tree"));
    assert_eq!(window.get_main_view(), MainView::Tags);
    // The list shows the control point selected: scrolled up to the beams.
    let list = find(window, "Plan view");
    let (at, size) = (list.absolute_position(), list.size());
    let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y: 2000.0,
        });
    slint::platform::update_timers_and_animations();
    let beam_row = format!("Beam 3 \u{00B7} {STEPPING_BEAM}");
    let row = find(window, "Plan view")
        .query_descendants()
        .match_predicate(move |e: &ElementHandle| {
            e.accessible_label()
                .is_some_and(|label| label.starts_with(beam_row.as_str()))
        })
        .find_first()
        .expect("the arc's row in the RTPLAN view");
    let button = row
        .query_descendants()
        .match_predicate(|e: &ElementHandle| {
            e.accessible_label().as_deref() == Some("Beam's-eye view")
        })
        .find_first()
        .expect("the row's BEV button");
    button.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    find(window, &format!("Control point 1 of {count_points}"));
    assert_eq!(selected_item(window), "Item 1 of (300A,0111)");

    // And from a beam in the 3D view: step to the last control point in
    // the Graphics tab, then its Plan section's Beam's-eye view.
    click(&view_tab(window, "Graphics"));
    assert_eq!(window.get_main_view(), MainView::Graphics);
    for _ in 0..count_points {
        window.invoke_graphics_control_point_step(true);
    }
    // The Plan section's button, in the Layers panel at the window's left
    // (the view tabs share its name), scrolled into view.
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
    let open = ElementHandle::find_by_accessible_label(window, "Beam's-eye view")
        .find(|e| {
            e.accessible_role() == Some(AccessibleRole::Button) && e.absolute_position().x < 300.0
        })
        .expect("the Plan section's Beam's-eye view");
    assert_eq!(open.accessible_enabled(), Some(true));
    open.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    find(
        window,
        &format!("Control point {count_points} of {count_points}"),
    );
    find(window, "Gantry 0.0° · Coll 30.0° · Couch 0.0°");
    assert_eq!(
        selected_item(window),
        format!("Item {count_points} of (300A,0111)")
    );
    assert_eq!(
        side_button(window, "Next control point").accessible_enabled(),
        Some(false),
        "it stops at the last"
    );

    // Nothing was edited, and nothing written.
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
    assert_eq!(files_in(&dir.0), on_disk, "nothing is written");
}

#[cfg(not(target_arch = "wasm32"))]
/// The DRR's image as bytes, and how many greys its drawn pixels hold.
fn drr_image(view: &BevView) -> (Vec<u8>, usize) {
    assert!(view.drr_shown, "the DRR is drawn: {}", view.drr_reason);
    let buffer = view.drr_image.to_rgba8().expect("an image");
    let mut greys = std::collections::BTreeSet::new();
    let mut bytes = Vec::new();
    for pixel in buffer.as_slice() {
        if pixel.a == 255 {
            greys.insert(pixel.r);
        }
        bytes.extend([pixel.r, pixel.g, pixel.b, pixel.a]);
    }
    (bytes, greys.len())
}

#[cfg(not(target_arch = "wasm32"))]
/// Opens the beam's-eye view from View › Beam's-Eye View, then chooses the
/// arc in its beam selector.
fn open_arc(window: &AppWindow) {
    window.invoke_open_beams_eye();
    slint::platform::update_timers_and_animations();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    let (labels, _) = selector(&window.get_bev());
    click(&find_in(window, "Beam", &labels[2]));
    find(window, "Gantry 180.0° · Coll 30.0° · Couch 0.0°");
}

// @req-11.13 @e2e: given the beam's-eye view of a beam whose plan
// references the CT, when the user turns on the DRR, a DRR ray-cast from
// the beam source at the plan's source-axis distance fills the background;
// the bone, soft tissue and both presets change its appearance; when the
// control point (and with it the gantry angle) changes, the DRR renders
// again for the new geometry.
// The desktop's renderer start; the web build starts it otherwise.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "e2e"]
fn e2e_drr_background_follows_its_presets_and_the_control_point() {
    let dir = TempDir::new("drr");
    let on_disk = files_in(&dir.0);
    let session = open(&dir);
    session.set_renderer_start(Box::new(|| {
        sigiledit::graphics::start_renderer_with(sigiledit_render::RendererOptions {
            prefer_software: !cfg!(target_os = "macos"),
        })
    }));
    let window = session.window();
    open_arc(window);
    find(window, "SAD 1000 mm · ticks 1 cm at isocenter");

    // When the user turns on the DRR...
    click(&find_in(window, "DRR", "Show DRR background"));
    let view = window.get_bev();
    if cfg!(target_os = "macos") && !view.drr_enabled {
        eprintln!("not run: no Metal device on this machine");
        return;
    }
    // ...then the DRR fills the background, under the picture.
    assert!(view.drr_show && view.drr_enabled, "{}", view.drr_reason);
    let (_, greys) = drr_image(&view);
    assert!(greys >= 1);
    let renders = session.drr_renders();
    assert_eq!(renders, 1);
    // The picture is drawn over it: clear where nothing is drawn.
    let picture = view.image.to_rgba8().expect("a picture");
    assert_eq!(picture.as_slice()[0].a, 0, "the picture's corner is clear");

    // When the control point changes, the gantry with it...
    click(&side_button(window, "Next control point"));
    find(window, "Gantry 225.0° · Coll 30.0° · Couch 0.0°");
    // ...then the DRR renders again for the new geometry.
    assert_eq!(session.drr_renders(), renders + 1);

    // The presets each change its appearance, one chosen at a time.
    let mut images = Vec::new();
    for preset in ["Bone", "Soft tissue", "Both"] {
        click(&find_in(window, "DRR", preset));
        let segment = find_in(window, "DRR", preset);
        assert_eq!(segment.accessible_checked(), Some(true), "{preset}");
        images.push(drr_image(&window.get_bev()).0);
    }
    assert_ne!(images[0], images[1], "Bone and Soft tissue differ");
    assert_ne!(images[1], images[2], "Soft tissue and Both differ");
    assert_eq!(
        find_in(window, "DRR", "Bone").accessible_checked(),
        Some(false)
    );
    let (_, soft_greys) = {
        click(&find_in(window, "DRR", "Soft tissue"));
        drr_image(&window.get_bev())
    };
    assert!(soft_greys > 3, "{soft_greys} greys");

    // The header gives the redraw rate.
    let rate = window.get_bev().drr_rate.to_string();
    assert!(rate.starts_with("DRR ") && rate.ends_with(" fps"), "{rate}");
    find(window, &format!("DRR redraw rate {rate}"));

    // Nothing was edited, and nothing written.
    assert!(session.workspace().pending().is_empty());
    assert_eq!(files_in(&dir.0), on_disk, "nothing is written");
}

// @req-11.13 @req-1.14 @e2e: given the DRR is unavailable or turned off,
// the beam's-eye view still shows the jaws, the MLC, the structures and the
// crosshair.
// The desktop's renderer start; the web build starts it otherwise.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "e2e"]
fn e2e_beams_eye_view_works_without_the_drr() {
    use sigiledit::graphics::bev::{CROSSHAIR_COLOUR, JAWS_COLOUR};

    let dir = TempDir::new("no-drr");
    let session = open(&dir);
    // No adapter at all: the DRR cannot run.
    session.set_renderer_start(Box::new(|| Err(sigiledit_render::RenderError::NoAdapter)));
    let window = session.window();
    open_arc(window);
    let check = |view: &BevView, what: &str| {
        let (width, pixels) = picture(view);
        assert_eq!(pixels[0], [0, 0, 0], "{what}: on black");
        assert!(leaves(&pixels) > 1000, "{what}: the MLC's leaves");
        assert!(count(&pixels, JAWS_COLOUR) > 50, "{what}: the jaws");
        assert!(
            count(&pixels, CROSSHAIR_COLOUR) > width as usize,
            "{what}: the crosshair"
        );
        assert!(
            pixels
                .iter()
                .any(|[r, g, b]| *r > 200 && *g < 60 && *b < 60),
            "{what}: the red structure"
        );
        assert!(!view.drr_shown, "{what}: no DRR");
    };
    // Turned off.
    check(&window.get_bev(), "off");
    find(window, "DRR redraw rate DRR \u{2013} fps");
    // Turned on, unavailable: the checkbox is disabled, saying why.
    click(&find_in(window, "DRR", "Show DRR background"));
    let view = window.get_bev();
    assert!(!view.drr_enabled);
    find(window, view.drr_reason.as_str());
    assert_eq!(
        find_in(window, "DRR", "Show DRR background").accessible_enabled(),
        Some(false)
    );
    check(&view, "unavailable");
    click(&side_button(window, "Next control point"));
    find(window, "Gantry 225.0° · Coll 30.0° · Couch 0.0°");
    check(&window.get_bev(), "stepped");
    assert_eq!(session.drr_renders(), 0);
}
