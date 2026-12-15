// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of bug 1057 on a synthetic series of the layout of
//! the MR whose 3D view drew an empty box in the web build
//! (`test_corpus::flair_mr`: TCIA UPENN-GBM-00001's T2 FLAIR, 256 rows ×
//! 192 columns, 16-bit unsigned, Implicit VR Little Endian, 60 slices 3 mm
//! apart with Spacing Between Slices 1 mm, turned 0.1° in plane), written
//! to a temporary folder and driven through the window, headless, with the
//! renderer on the software adapter. They are not run (they say so) where
//! there is none, as on macOS.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::AppWindow;
use sigiledit_render::{RenderError, Renderer, RendererOptions};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The series in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-flair-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(test_corpus::flair_mr(test_corpus::DEFAULT_SEED), &dir).unwrap();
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

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open in the
/// Graphics tab, its renderer on the software adapter.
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
    session.set_renderer_start(Box::new(|| {
        sigiledit::graphics::start_renderer_with(RendererOptions {
            prefer_software: true,
        })
    }));
    let window = session.window();
    window.window().set_size(LogicalSize::new(1024.0, 700.0));
    window.show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    window.invoke_open_graphics();
    assert!(!window.get_graphics_loading(), "loaded");
    assert_eq!(window.get_graphics_message(), "", "no load error");
    assert!(window.get_graphics_three_d().shown, "the 3D view shows it");
    session
}

/// The 3D view's pixels.
fn pixels(window: &AppWindow) -> Vec<[u8; 4]> {
    let buffer = window
        .get_graphics_three_d()
        .image
        .to_rgba8()
        .expect("the 3D view is drawn");
    buffer
        .as_slice()
        .iter()
        .map(|pixel| [pixel.r, pixel.g, pixel.b, pixel.a])
        .collect()
}

/// How many pixels of `a` and `b` differ.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

/// Clicks the 3D view's toolbar button `command` until `done` holds of
/// its view.
fn step_until(
    window: &AppWindow,
    command: i32,
    done: impl Fn(&sigiledit::ui::Scene3dView) -> bool,
) {
    for _ in 0..8 {
        if done(&window.get_graphics_three_d()) {
            return;
        }
        window.invoke_graphics_three_d_command(command);
    }
    panic!("the 3D view's toolbar never got there");
}

// Bug 1057: the MR's layout draws its MIP, MinIP and Average in the 3D
// view at Full and at a 20 mm slab: each picture holds the volume's slab,
// many pixels unlike the box alone with *Show volume* off, and no note says
// it is not drawn.
#[test]
fn the_flair_mr_draws_its_slabs_in_the_3d_view() {
    if !software_adapter() {
        return;
    }
    let dir = TempDir::new("slabs");
    let session = open(&dir);
    let window = session.window();
    for thickness in ["Full", "20 mm"] {
        step_until(window, 0, |view| view.slab == thickness);
        for mode in ["MIP", "MinIP", "Average"] {
            step_until(window, 1, |view| view.mode == mode);
            let view = window.get_graphics_three_d();
            assert_eq!(view.note, "", "{thickness} {mode}: drawn");
            let shown = pixels(window);
            // *Show volume* off: the box, plane and labels alone.
            window.invoke_graphics_three_d_command(13);
            assert!(!window.get_graphics_three_d().volume);
            let alone = pixels(window);
            window.invoke_graphics_three_d_command(13);
            let drawn = differing(&shown, &alone);
            assert!(
                drawn > shown.len() / 20,
                "{thickness} {mode}: the slab is drawn: {drawn} of {} pixels",
                shown.len()
            );
        }
    }
}

// Bug 1057: Shift+drag in the 3D view, as the user does it, changes the 3D
// view's own window/level: its readout and its picture.
#[test]
fn shift_drag_in_the_3d_view_changes_its_window_and_picture() {
    if !software_adapter() {
        return;
    }
    let dir = TempDir::new("window-level");
    let session = open(&dir);
    let window = session.window();
    let before = window.get_graphics_three_d().window_text;
    assert_eq!(before, "W 78 L 30", "the file's window");
    let picture = pixels(window);

    let view = ElementHandle::find_by_accessible_label(window, "3D view")
        .next()
        .expect("the 3D view");
    let (at, size) = (view.absolute_position(), view.size());
    let start = LogicalPosition::new(at.x + size.width / 3.0, at.y + size.height / 3.0);
    let to = |step: f32| LogicalPosition::new(start.x + 30.0 * step, start.y + 10.0 * step);
    let events = window.window();
    events.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    events.dispatch_event(WindowEvent::PointerMoved { position: start });
    events.dispatch_event(WindowEvent::PointerPressed {
        position: start,
        button: PointerEventButton::Left,
    });
    for step in 1..=5 {
        events.dispatch_event(WindowEvent::PointerMoved {
            position: to(step as f32),
        });
    }
    events.dispatch_event(WindowEvent::PointerReleased {
        position: to(5.0),
        button: PointerEventButton::Left,
    });
    events.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });

    let after = window.get_graphics_three_d().window_text;
    assert_ne!(after, before, "the readout follows the drag");
    let changed = differing(&pixels(window), &picture);
    assert!(changed > 1000, "the picture follows the drag: {changed}");
}
