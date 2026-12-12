// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of the beam's-eye view's DRR background (SE-79; 11.13),
//! driven through the window, headless, on the beam's-eye view's session
//! (`test_corpus::bev_session`: the small synthetic patient, its CT and its
//! plan's arc) written to a temporary folder, the renderer started on the
//! software adapter. Not run (it says so) where there is none, as on macOS.
//!
//! With *Show DRR background* on, the DRR is ray-cast through the CT and
//! shows several shades; each preset, the sliders and the HU fields change
//! it; a control point, collimator or couch change renders it again, a
//! redraw with nothing changed does not; the header gives the measured
//! redraw rate; and nothing is written to the folder or edited.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, BevView, MainView};
use sigiledit_model::{CommandKind, Edit, ElementPath, Source};
use sigiledit_render::{RenderError, Renderer, RendererOptions};
use slint::{ComponentHandle, LogicalSize};
use test_corpus::{DEFAULT_SEED, bev_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// `files` in a folder of their own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-drr-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(bev_session(DEFAULT_SEED), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// Every file under it, by its path.
    fn files(&self) -> BTreeSet<PathBuf> {
        fn walk(dir: &Path, out: &mut BTreeSet<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert(path);
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.0, &mut out);
        out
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

/// SigilEdit at its minimum window, 1024 × 700, its renderer on the
/// software adapter and its clock `clock` ms, with the beam's-eye view's
/// session open and the beam's-eye view shown on the arc.
fn open_arc(dir: &TempDir, clock: Rc<Cell<f64>>) -> Session {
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
    session.set_renderer_start(Box::new(|| {
        sigiledit::graphics::start_renderer_with(RendererOptions {
            prefer_software: true,
        })
    }));
    session.set_graphics_clock(Rc::new(move || clock.get()));
    let window = session.window();
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    window.invoke_open_beams_eye();
    assert_eq!(window.get_main_view(), MainView::BeamsEye);
    window.invoke_bev_choose_beam(2);
    assert_eq!(window.get_bev().gantry, "180.0°", "the arc's first point");
    session
}

/// The DRR's image's opaque pixels' greys, and the image as bytes.
fn drr(view: &BevView) -> (BTreeSet<u8>, Vec<u8>) {
    assert!(view.drr_shown, "the DRR is drawn: {}", view.drr_reason);
    let buffer = view.drr_image.to_rgba8().expect("an image");
    let mut greys = BTreeSet::new();
    let mut bytes = Vec::new();
    for pixel in buffer.as_slice() {
        if pixel.a == 255 {
            greys.insert(pixel.r);
        }
        bytes.extend([pixel.r, pixel.g, pixel.b, pixel.a]);
    }
    (greys, bytes)
}

/// Sets `tag` in the arc's first control point to `value`, as one pending
/// edit, as an agent's edit in the beam's-eye view's own tests.
fn edit_first_point(session: &Session, tag: u32, value: &str) {
    let workspace = session.workspace();
    let (plan, steps) = workspace
        .files()
        .iter()
        .find_map(|open| {
            let beams = sigiledit_model::graphics::beam_geometry::plan_beams(&open.file);
            let arc = beams
                .iter()
                .find(|beam| beam.label == test_corpus::STEPPING_BEAM)?;
            Some((open.id, arc.points[0].path.item_steps(&open.file)?))
        })
        .expect("the arc");
    drop(workspace);
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                plan,
                ElementPath::nested(steps, tag),
                value,
            )],
            Source::User,
        )
        .unwrap();
}

/// The DRR's image, which must have been rendered again since `before`
/// renders.
fn rendered_again(session: &Session, window: &AppWindow, before: u64, what: &str) -> Vec<u8> {
    assert!(session.drr_renders() > before, "{what}: rendered again");
    drr(&window.get_bev()).1
}

// @req-11.13: the DRR fills the background from the beam's source; the
// presets, sliders and HU fields change it; it renders again on a control
// point, collimator or couch change; the header gives its redraw rate.
#[test]
fn the_drr_renders_from_the_source_and_follows_its_controls_and_the_beam() {
    if !software_adapter() {
        return;
    }
    let dir = TempDir::new("controls");
    let before_files = dir.files();
    let clock = Rc::new(Cell::new(1_000.0));
    let session = open_arc(&dir, clock.clone());
    let window = session.window();
    assert!(
        window.get_bev().drr_enabled,
        "{}",
        window.get_bev().drr_reason
    );
    window.invoke_bev_drr_show(true);
    let view = window.get_bev();
    assert!(view.drr_show && view.drr_enabled, "{}", view.drr_reason);
    assert!(session.graphics_adapter().is_some(), "the renderer started");
    // Bone: the CT is soft tissue only, so its rays weigh nothing, black
    // but drawn where the CT is.
    let (greys, bone) = drr(&view);
    assert_eq!(greys, BTreeSet::from([0]), "bone only: nothing weighs");
    assert_eq!(session.drr_renders(), 1);
    // At 225° the paths through the CT's box differ: several shades.
    window.invoke_bev_step(true);
    assert_eq!(window.get_bev().gantry, "225.0°");
    assert_eq!(session.drr_renders(), 2, "the control point renders again");
    window.invoke_bev_drr_preset(1);
    let (greys, soft) = drr(&window.get_bev());
    assert!(greys.len() > 3, "soft tissue: {greys:?}");
    window.invoke_bev_drr_preset(2);
    let (_, both) = drr(&window.get_bev());
    assert_ne!(soft, both, "Both differs from Soft tissue");
    window.invoke_bev_drr_preset(0);
    let (_, bone_225) = drr(&window.get_bev());
    assert_ne!(bone_225, soft, "Bone differs from Soft tissue");
    assert_eq!(bone.len(), bone_225.len(), "the same size");

    // The sliders and the HU fields.
    window.invoke_bev_drr_preset(1);
    let renders = session.drr_renders();
    window.invoke_bev_drr_contrast(95.0);
    let sharper = rendered_again(&session, window, renders, "contrast");
    assert_ne!(sharper, soft);
    let renders = session.drr_renders();
    window.invoke_bev_drr_brightness(80.0);
    let brighter = rendered_again(&session, window, renders, "brightness");
    assert_ne!(brighter, sharper);
    let renders = session.drr_renders();
    window.invoke_bev_drr_range("-50".into(), "60".into());
    let narrower = rendered_again(&session, window, renders, "HU range");
    assert_ne!(narrower, brighter);

    // A redraw with nothing changed reuses the image.
    let renders = session.drr_renders();
    window.invoke_bev_resized();
    assert_eq!(session.drr_renders(), renders, "nothing changed: reused");

    // The collimator and couch, edited, render it again from the new
    // geometry.
    window.invoke_bev_slide(0);
    let renders = session.drr_renders();
    let at_first = drr(&window.get_bev()).1;
    edit_first_point(&session, sigiledit_model::rt::plan::COLLIMATOR_ANGLE, "75");
    assert_eq!(window.get_bev().collimator, "75.0°");
    let turned = rendered_again(&session, window, renders, "collimator");
    assert_ne!(turned, at_first, "the collimator turns the DRR");
    let renders = session.drr_renders();
    edit_first_point(&session, sigiledit_model::rt::plan::COUCH_ANGLE, "20");
    assert_eq!(window.get_bev().couch, "20.0°");
    let couch = rendered_again(&session, window, renders, "couch");
    assert_ne!(couch, turned, "the couch turns the DRR");

    // The header's rate: the renders of the last second.
    clock.set(10_000.0);
    window.invoke_bev_drr_contrast(20.0);
    clock.set(10_100.0);
    window.invoke_bev_drr_contrast(30.0);
    clock.set(10_200.0);
    window.invoke_bev_drr_contrast(40.0);
    assert_eq!(window.get_bev().drr_rate, "DRR 3 fps");
    clock.set(12_000.0);
    window.invoke_bev_resized();
    assert_eq!(window.get_bev().drr_rate, "DRR \u{2013} fps", "idle");

    // Turned off: the picture alone, on black.
    window.invoke_bev_drr_show(false);
    let off = window.get_bev();
    assert!(!off.drr_shown);
    let picture = off.image.to_rgba8().expect("a picture");
    assert!(picture.as_slice().iter().all(|pixel| pixel.a == 255));

    // Two edits pending, the view's: nothing else edited, nothing written.
    assert_eq!(session.workspace().pending().len(), 2);
    assert_eq!(dir.files(), before_files, "no file written");
}

// The owner's decision on PR 447: the beam's-eye view opens on the plan's
// CT, and its DRR, cast through the series the Graphics tab shows, says
// nothing of it then. When the plan's structure set names a series that is
// not open, the DRR is still drawn through the series shown, and the side
// panel says so under the checkbox.
#[test]
fn the_drr_says_when_it_is_not_drawn_through_the_plans_ct() {
    use sigiledit_model::graphics::drr::CT_NOT_OPEN_NOTE;
    if !software_adapter() {
        return;
    }
    let dir = TempDir::new("series");
    let session = open_arc(&dir, Rc::new(Cell::new(1_000.0)));
    let window = session.window();
    window.invoke_bev_drr_show(true);
    let view = window.get_bev();
    drr(&view);
    assert_eq!(view.drr_note, "", "drawn through the plan's CT");
    // The structure set's series: one that is not open.
    let set = session
        .workspace()
        .files()
        .iter()
        .find(|open| {
            sigiledit_model::rt::structures::structures(&open.file)
                .referenced_series
                .is_some()
        })
        .map(|open| open.id)
        .expect("the structure set");
    let step = |sequence| sigiledit_model::PathStep { sequence, item: 0 };
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                set,
                ElementPath::nested(
                    vec![step(0x3006_0010), step(0x3006_0012), step(0x3006_0014)],
                    0x0020_000E,
                ),
                "1.2.826.0.1.3680043.2.1125.77",
            )],
            Source::User,
        )
        .unwrap();
    let view = window.get_bev();
    drr(&view);
    assert_eq!(view.drr_note, CT_NOT_OPEN_NOTE);
    assert!(view.drr_enabled && view.drr_reason.is_empty());
}
