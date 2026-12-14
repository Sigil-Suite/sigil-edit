// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of bug 1032 on the HNC_001-shaped patient
//! (`test_corpus::hnc_session`: a CT of many 512 × 512 slices, an RT
//! Structure Set of 49 structures written as a segmentation tool writes
//! it, three RT Plans and three RT Doses on the CT's Frame of Reference),
//! written to a temporary folder and driven through the window, headless.
//!
//! In 0.3.0, View › Graphics listed the CT in the select but loaded
//! nothing until the user chose it again: the views showed the renderer's
//! test slice, the 3D view stayed black, and the Layers panel listed no
//! structures, dose or plan (bug 1033). Here Graphics is opened and the
//! series is never chosen by hand, so the series shown must load by
//! itself, and the beam's-eye view must draw its DRR through it.
//!
//! The tests that read drawn pixels run on the software adapter, and are
//! not run (they say so) where there is none, as on macOS.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::graphics::bev::{JAWS_COLOUR, NO_SERIES_TEXT};
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, MainView, TagTableRow};
use sigiledit_model::graphics::drr::IDLE_RATE_TEXT;
use sigiledit_render::{RenderError, Renderer, RendererOptions};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, HNC_BODY, HNC_CT_DESCRIPTION, HncSpec, hnc_session_files};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The patient of `spec` in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, spec: &HncSpec) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-hnc-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(hnc_session_files(DEFAULT_SEED, spec), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the software adapter is there; else why the test is not run.
fn software_adapter() -> bool {
    match Renderer::new(RendererOptions {
        prefer_software: true,
    }) {
        Ok(_) => true,
        Err(RenderError::NoAdapter) => {
            eprintln!("not run: no software adapter on this machine");
            false
        }
        Err(error) => panic!("no renderer: {error}"),
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open: its
/// renderer on the software adapter when `software`, else none at all, as
/// on a machine with no adapter.
fn open(dir: &TempDir, software: bool) -> Session {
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
    session.set_renderer_start(Box::new(move || {
        if software {
            sigiledit::graphics::start_renderer_with(RendererOptions {
                prefer_software: true,
            })
        } else {
            Err(RenderError::NoAdapter)
        }
    }));
    // A clock that stands still: the DRR's rate is read as of its render.
    session.set_graphics_clock(Rc::new(|| 1_000.0));
    let window = session.window();
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    session
}

/// The distinct greys of `image`'s opaque pixels, and how many of its
/// pixels are not black; `None` when nothing was drawn.
fn greys(image: &slint::Image) -> Option<(BTreeSet<u8>, usize)> {
    let buffer = image.to_rgba8()?;
    if buffer.width() == 0 || buffer.height() == 0 {
        return None;
    }
    let mut greys = BTreeSet::new();
    let mut lit = 0;
    for pixel in buffer.as_slice() {
        if pixel.a == 255 {
            greys.insert(pixel.r);
        }
        if pixel.a > 0 && (pixel.r, pixel.g, pixel.b) != (0, 0, 0) {
            lit += 1;
        }
    }
    Some((greys, lit))
}

/// The CT's place in the Layers panel's select.
fn ct_index(window: &AppWindow) -> i32 {
    window
        .get_graphics_series()
        .iter()
        .position(|label| label.starts_with(HNC_CT_DESCRIPTION))
        .expect("the CT is listed") as i32
}

/// What the Layers panel and the views show once the CT is loaded, with
/// no series chosen by hand: the CT in the select and in the views, its
/// 49 structures, Body first, its dose and its plan's beams.
fn assert_loaded_and_linked(window: &AppWindow, spec: &HncSpec) {
    assert_eq!(window.get_graphics_series_index(), ct_index(window));
    assert!(
        window.get_graphics_series().row_count() == 1,
        "the CT is the one image series"
    );
    assert!(!window.get_graphics_loading(), "loaded");
    assert_eq!(window.get_graphics_message(), "", "no load error");
    assert!(window.get_graphics_native_shown(), "the CT is shown");
    assert_eq!(
        window.get_graphics_slice_count(),
        spec.ct_slices as i32,
        "every slice"
    );
    // Bug 1033: the structures, dose and plan on the CT's frame.
    let structures = window.get_graphics_structures();
    assert_eq!(structures.row_count(), spec.structures);
    assert_eq!(structures.row_data(0).unwrap().name, HNC_BODY);
    assert!(window.get_graphics_overlays_enabled(), "on the CT's frame");
    let dose = window.get_graphics_dose();
    assert!(dose.present && dose.enabled, "the dose: {}", dose.note);
    assert!(
        window.get_graphics_beams().row_count() > 0,
        "the plan's beams"
    );
    assert!(window.get_graphics_beams_enabled());
}

// Bug 1032: View › Graphics loads the series it shows, with no choice in
// the select, and lists what is linked on it (bug 1033); opening it again
// loads nothing again. No adapter is needed for any of it.
#[test]
fn opening_graphics_loads_the_series_shown_without_choosing_it() {
    let spec = HncSpec::QUICK;
    let dir = TempDir::new("open", &spec);
    let session = open(&dir, false);
    let window = session.window();
    // Opening files reads no pixel data (2.3).
    assert!(!window.get_graphics_native_shown());

    window.invoke_open_graphics();
    assert_eq!(window.get_main_view(), MainView::Graphics);
    assert_loaded_and_linked(window, &spec);

    // Away and back: the series stays loaded, and is not loaded again,
    // which would resample its reformats.
    window.set_main_view(MainView::Tags);
    let resamples = session.graphics_counts().resamples;
    window.invoke_open_graphics();
    assert_loaded_and_linked(window, &spec);
    assert_eq!(
        session.graphics_counts().resamples,
        resamples,
        "not loaded again"
    );
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// Bug 1032, as the owner saw it: the HNC_001-sized CT, 176 slices of
// 512 × 512, opened in Graphics with no choice in the select, draws in
// every 2D view and in 3D, and the beam's-eye view then draws its DRR
// behind the beam, its header giving the rate it renders at.
#[test]
fn the_full_size_ct_draws_in_graphics_and_behind_the_beams_eye_view() {
    if !software_adapter() {
        return;
    }
    let spec = HncSpec::FULL;
    let started = Instant::now();
    let dir = TempDir::new("full", &spec);
    let written = started.elapsed();
    let session = open(&dir, true);
    let opened = started.elapsed();
    let window = session.window();

    window.invoke_open_graphics();
    let loaded = started.elapsed();
    assert_loaded_and_linked(window, &spec);
    for (view, image) in [
        ("axial", window.get_graphics_native_image()),
        ("coronal", window.get_graphics_coronal_image()),
        ("sagittal", window.get_graphics_sagittal_image()),
    ] {
        let (greys, _) = greys(&image).unwrap_or_else(|| panic!("the {view} view is drawn"));
        // The test slice is a ramp of a few hundred pixels; the CT's
        // body, bone and noise give many more levels than its ramp.
        assert!(greys.len() > 20, "the {view} view shows the CT: {greys:?}");
    }
    let three_d = window.get_graphics_three_d();
    assert!(three_d.shown, "the 3D view shows the series");
    let (_, lit) = greys(&three_d.image).expect("the 3D view is drawn");
    assert!(lit > 0, "the 3D view is not black");

    // The beam's-eye view on the plan's first beam, the CT loaded.
    window.invoke_open_beams_eye();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    let view = window.get_bev();
    assert!(view.drr_enabled, "{}", view.drr_reason);
    assert_eq!(view.drr_reason, "");
    window.invoke_bev_drr_show(true);
    let rendered = started.elapsed();
    let view = window.get_bev();
    assert!(view.drr_shown, "the DRR is drawn: {}", view.drr_reason);
    assert!(session.drr_renders() >= 1);
    let (greys, lit) = greys(&view.drr_image).expect("a DRR image");
    assert!(greys.len() > 3, "the skull's shades: {greys:?}");
    assert!(lit > 0, "not black");
    // One render is no rate yet: the meter needs two in its second.
    assert_eq!(view.drr_rate, IDLE_RATE_TEXT);
    // Soft tissue, in the same second: the head's outline, many shades,
    // and the header gives the rate it renders at.
    window.invoke_bev_drr_preset(1);
    let soft = window.get_bev();
    assert!(session.drr_renders() >= 2, "rendered again");
    let (soft_greys, _) = self::greys(&soft.drr_image).expect("a DRR image");
    assert!(soft_greys.len() > 10, "soft tissue: {soft_greys:?}");
    assert_eq!(soft.drr_rate, "DRR 2 fps", "its rate, while it renders");
    eprintln!(
        "HNC_001-sized patient: written in {:.1} s, opened in {:.1} s, \
         Graphics loaded in {:.1} s, DRR drawn in {:.1} s",
        written.as_secs_f64(),
        (opened - written).as_secs_f64(),
        (loaded - opened).as_secs_f64(),
        (rendered - loaded).as_secs_f64(),
    );
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// The beam's-eye view opened before Graphics ever was (View › Beam's-Eye
// View first): it chooses and loads the plan's CT itself, and draws the
// DRR through it.
#[test]
fn the_beams_eye_view_opened_first_draws_a_drr_through_the_plans_ct() {
    if !software_adapter() {
        return;
    }
    let spec = HncSpec::QUICK;
    let dir = TempDir::new("bev-first", &spec);
    let session = open(&dir, true);
    let window = session.window();
    window.invoke_open_beams_eye();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    window.invoke_bev_drr_show(true);
    let view = window.get_bev();
    assert!(view.drr_shown, "the DRR is drawn: {}", view.drr_reason);
    assert_eq!(view.drr_note, "", "through the plan's CT");
    let (greys, _) = greys(&view.drr_image).expect("a DRR image");
    assert!(greys.len() > 3, "the skull's shades: {greys:?}");
    window.invoke_open_graphics();
    assert_loaded_and_linked(window, &spec);
}

/// The median of `times`, in ms.
fn median_ms(times: &mut [Duration]) -> f64 {
    assert!(!times.is_empty(), "something was timed");
    times.sort();
    times[times.len() / 2].as_secs_f64() * 1000.0
}

/// What a resize burst of `steps` size steps, a frame interval apart on
/// the session's clock `now`, cost: the median of its coarse steps' draws,
/// in ms, the first step, at full size, left out; and then that of the
/// draw once it settles, at full size. Each step's time is the window's
/// handling of it, the views' draw included. The coarse steps make no
/// structure overlays; the settling draw makes them, when `structures`.
fn resize_burst(
    session: &Session,
    now: &Rc<Cell<f64>>,
    steps: u32,
    structures: bool,
) -> (f64, f64) {
    let window = session.window();
    let base = window
        .window()
        .size()
        .to_logical(window.window().scale_factor());
    let mut coarse = Vec::new();
    let mut made = 0;
    for step in 1..=steps {
        now.set(now.get() + 20.0);
        let draws = session.graphics_counts().view_draws;
        let started = Instant::now();
        window.window().set_size(LogicalSize::new(
            base.width + 6.0 * step as f32,
            base.height + 3.0 * step as f32,
        ));
        slint::platform::update_timers_and_animations();
        let took = started.elapsed();
        assert!(
            session.graphics_counts().view_draws > draws,
            "step {step} drew the views"
        );
        if step > 1 {
            coarse.push(took);
        }
        if step == 1 {
            made = session.graphics_counts().structure_overlays;
        }
    }
    assert_eq!(
        session.graphics_counts().structure_overlays,
        made,
        "no coarse step made the structures' overlays"
    );
    // The size settles: one more draw, at full size.
    now.set(now.get() + 20.0);
    let draws = session.graphics_counts().view_draws;
    let started = Instant::now();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(17));
    slint::platform::update_timers_and_animations();
    let settled = started.elapsed();
    assert!(
        session.graphics_counts().view_draws > draws,
        "the settling draw drew the views"
    );
    assert_eq!(
        session.graphics_counts().structure_overlays > made,
        structures,
        "the settling draw draws the structures"
    );
    (median_ms(&mut coarse), settled.as_secs_f64() * 1000.0)
}

/// The median time, in ms, of `count` full-size draws of the Graphics
/// tab's views made by moving the slice, as a user scrolling does.
fn slice_draws(session: &Session, count: i32) -> f64 {
    let window = session.window();
    let middle = window.get_graphics_slice_count() / 2;
    let mut times = Vec::new();
    for step in 0..count {
        let started = Instant::now();
        window.invoke_graphics_slice_moved(middle + step % 2);
        times.push(started.elapsed());
    }
    median_ms(&mut times)
}

/// The pixels of the beam's-eye view's picture `image` in the jaws' colour,
/// and those of its leaves, slate blue over black.
fn jaws_and_leaves(image: &slint::Image) -> (usize, usize) {
    let buffer = image.to_rgba8().expect("a picture");
    let [r, g, b, _] = JAWS_COLOUR;
    let jaws = buffer
        .as_slice()
        .iter()
        .filter(|pixel| (pixel.r, pixel.g, pixel.b) == (r, g, b))
        .count();
    let leaves = buffer
        .as_slice()
        .iter()
        .filter(|p| p.b > p.r.saturating_add(40) && p.g > p.r && p.r > 40)
        .count();
    (jaws, leaves)
}

/// The median time, in ms, of `count` draws of the beam's-eye view made by
/// stepping its control point, back and forth.
fn bev_draws(session: &Session, count: u32) -> f64 {
    let window = session.window();
    let mut times = Vec::new();
    for step in 0..count {
        let started = Instant::now();
        window.invoke_bev_step(step % 2 == 0);
        times.push(started.elapsed());
    }
    median_ms(&mut times)
}

// Bug 1034: with the HNC_001-sized patient in Graphics at the owner's
// window size, 1440 × 900, a resize step's coarse draw with its 49
// structures shown costs at most twice one with none shown, measured here
// on the software adapter (the owner measured 40 to 50 ms a coarse draw on
// Windows in 0.3.0, a sixteenth of the pixels). The settling draw draws
// the structures again. The times are printed for the pull request, with
// those of a full-size draw of the views and of the beam's-eye view.
#[test]
fn a_coarse_resize_draw_with_49_structures_costs_at_most_twice_one_with_none() {
    if !software_adapter() {
        return;
    }
    let spec = HncSpec::FULL;
    let dir = TempDir::new("resize-structures", &spec);
    let session = open(&dir, true);
    let window = session.window();
    window.window().set_size(LogicalSize::new(1440.0, 900.0));
    slint::platform::update_timers_and_animations();
    window.invoke_open_graphics();
    assert_loaded_and_linked(window, &spec);
    let now = Rc::new(Cell::new(1_000.0));
    let clock = now.clone();
    session.set_graphics_clock(Rc::new(move || clock.get()));
    let structures = window.get_graphics_structures().row_count();
    assert_eq!(structures, 49);

    // Warm: the reformats, the 3D view's volume and the dose made once.
    resize_burst(&session, &now, 4, true);
    let (shown_coarse, shown_settled) = resize_burst(&session, &now, 12, true);
    let shown_slice = slice_draws(&session, 8);

    window.invoke_graphics_structures_show_all(false);
    assert!(
        window
            .get_graphics_structures()
            .iter()
            .all(|row| !row.visible),
        "every structure hidden"
    );
    let (none_coarse, none_settled) = resize_burst(&session, &now, 12, false);
    let none_slice = slice_draws(&session, 8);

    // The beam's-eye view, stepped: with none shown, then all 49, each an
    // outline that leaves the jaws and the MLC's leaves in sight.
    window.invoke_open_beams_eye();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    let none_bev = bev_draws(&session, 8);
    let (none_jaws, none_leaves) = jaws_and_leaves(&window.get_bev().image);
    window.invoke_graphics_structures_show_all(true);
    let shown_bev = bev_draws(&session, 8);
    let (jaws, leaves) = jaws_and_leaves(&window.get_bev().image);
    // The fixture's beams may have no MLC: then only the jaws count.
    assert!(none_jaws > 50, "the jaws are drawn: {none_jaws}");
    assert!(
        jaws * 10 >= none_jaws * 9 && leaves * 10 >= none_leaves * 8,
        "the jaws ({jaws} of {none_jaws} pixels) and leaves ({leaves} of {none_leaves}) show \
         through 49 structures"
    );
    let legend = window.get_bev().legend_structures;
    assert_eq!(legend.row_count(), 49, "the legend lists every structure");
    // A resize step of the view projects nothing again.
    let projections = session.bev_projections();
    let base = window
        .window()
        .size()
        .to_logical(window.window().scale_factor());
    for step in 1..=3 {
        now.set(now.get() + 20.0);
        window.window().set_size(LogicalSize::new(
            base.width + 6.0 * step as f32,
            base.height,
        ));
        slint::platform::update_timers_and_animations();
    }
    assert_eq!(session.bev_projections(), projections, "projected once");

    eprintln!(
        "Bug 1034, HNC_001-sized patient at 1440 × 900 on the software adapter, median ms:\n\
         \x20 coarse resize draw: {shown_coarse:.1} with 49 structures, {none_coarse:.1} with none \
         ({:.2}×)\n\
         \x20 settling draw:      {shown_settled:.1} with 49 structures, {none_settled:.1} with none\n\
         \x20 slice moved:        {shown_slice:.1} with 49 structures, {none_slice:.1} with none\n\
         \x20 beam's-eye step:    {shown_bev:.1} with 49 structures, {none_bev:.1} with none",
        shown_coarse / none_coarse,
    );
    assert!(
        shown_coarse <= 2.0 * none_coarse,
        "a coarse draw with 49 structures, {shown_coarse:.1} ms, costs at most twice one with \
         none, {none_coarse:.1} ms"
    );
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

/// Selects the patient tree's instance whose label starts with `name`,
/// scrolling the tree until it is in view, as the user would.
fn select_instance(window: &AppWindow, name: &str) {
    let in_tree = |row: &ElementHandle| {
        let tree = ElementHandle::find_by_accessible_label(window, "Patient tree")
            .next()
            .expect("the patient tree");
        let (at, size) = (row.absolute_position(), row.size());
        let (tree_at, tree_size) = (tree.absolute_position(), tree.size());
        at.y >= tree_at.y && at.y + size.height <= tree_at.y + tree_size.height + 0.5
    };
    for _ in 0..50 {
        let prefix = name.to_owned();
        let row = ElementHandle::query_descendants(
            &ElementHandle::find_by_accessible_label(window, "Patient tree")
                .next()
                .expect("the patient tree"),
        )
        .match_predicate(move |e: &ElementHandle| {
            e.accessible_label()
                .is_some_and(|label| label.starts_with(prefix.as_str()))
        })
        .find_all()
        .into_iter()
        .find(|row| in_tree(row));
        if let Some(row) = row {
            row.mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            return;
        }
        let tree = ElementHandle::find_by_accessible_label(window, "Patient tree")
            .next()
            .expect("the patient tree");
        let (at, size) = (tree.absolute_position(), tree.size());
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
                delta_x: 0.0,
                delta_y: -84.0,
            });
        slint::platform::update_timers_and_animations();
    }
    panic!("no patient tree row {name:?}");
}

/// The tag tree's first row `row` says is the one, its index.
fn row_index(window: &AppWindow, row: impl Fn(&TagTableRow) -> bool) -> i32 {
    window
        .get_tag_rows()
        .iter()
        .find(|candidate| row(candidate))
        .expect("the row is listed")
        .index
}

// Bug 1032's review: HNC_001 has three RT Plans on its one CT. The
// beam's-eye view opened on a beam of each, from its item in the tag tree,
// shows that plan on the CT and draws the DRR through it. In 0.3.0 only
// the first plan on the CT's frame was ever shown on it, so a beam of the
// second or third plan opened on no series and had no DRR.
#[test]
fn a_beam_of_each_plan_on_the_ct_draws_a_drr_through_it() {
    if !software_adapter() {
        return;
    }
    let spec = HncSpec::QUICK;
    assert_eq!(spec.plans, 3);
    let dir = TempDir::new("each-plan", &spec);
    let session = open(&dir, true);
    let window = session.window();
    // Each plan's beam count, as the fixture writes them, tells them apart.
    for (plan, beams) in [(3, 5), (2, 9), (1, 7), (2, 9)] {
        window.set_main_view(MainView::Tags);
        select_instance(window, &format!("rtplan-{plan}"));
        // The Beam Sequence stays open from a visit before.
        let item = |row: &TagTableRow| row.item_label == "Item 1 of (300A,00B0)";
        if !window.get_tag_rows().iter().any(|row| item(&row)) {
            let sequence = row_index(window, |row| row.tag == "(300A,00B0)");
            window.invoke_tag_caret_clicked(sequence);
        }
        let first = row_index(window, item);
        window.invoke_tag_row_clicked(first);
        window.invoke_tag_row_context_beams_eye(first);
        slint::platform::update_timers_and_animations();

        assert_eq!(window.get_main_view(), MainView::BeamsEye, "plan {plan}");
        let view = window.get_bev();
        assert_ne!(view.message, NO_SERIES_TEXT, "plan {plan} opens on the CT");
        assert_eq!(view.beams.row_count(), beams, "plan {plan}'s beams");
        assert_eq!(
            window.get_graphics_beams().row_count(),
            beams,
            "plan {plan} is shown on the CT"
        );
        assert_eq!(window.get_graphics_series_index(), ct_index(window));
        window.invoke_bev_drr_show(true);
        let view = window.get_bev();
        assert!(
            view.drr_shown,
            "plan {plan}'s DRR is drawn: {}",
            view.drr_reason
        );
        assert_eq!(view.drr_note, "", "plan {plan}: through the CT");
        let (greys, lit) = greys(&view.drr_image).expect("a DRR image");
        assert!(
            greys.len() > 3,
            "plan {plan}: the skull's shades: {greys:?}"
        );
        assert!(lit > 0, "plan {plan}: not black");
    }
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}
