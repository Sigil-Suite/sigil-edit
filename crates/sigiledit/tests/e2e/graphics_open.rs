// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of bug 1032 on the HNC_001-shaped patient
//! (`test_corpus::hnc_session`, [`HncSpec::QUICK`]: its CT smaller, its 49
//! structures, three plans and three doses as they are), written to a
//! temporary folder: the user opens the folder and View › Graphics, and
//! never touches the image series select.
//!
//! In 0.3.0 the select showed *IMRT HN · 176 instances*, but nothing
//! loaded it until the user chose it again: the three planes showed the
//! renderer's test slice, the 3D view stayed black, and the Layers panel
//! said no structures or dose were linked (bug 1033). Here the CT shows in
//! the views, its structures are listed, and opening the tab again loads
//! nothing again.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, MainView};
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, HNC_BODY, HNC_CT_DESCRIPTION, HncSpec, hnc_session};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The patient in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-graphics-open-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(hnc_session(DEFAULT_SEED, &HncSpec::QUICK), &dir).unwrap();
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

/// The distinct colours of `image`, and how many of its pixels are not
/// black; `None` when nothing was drawn.
fn colours(image: &slint::Image) -> Option<(BTreeSet<[u8; 3]>, usize)> {
    let buffer = image.to_rgba8()?;
    if buffer.width() == 0 || buffer.height() == 0 {
        return None;
    }
    let colours = buffer
        .as_slice()
        .iter()
        .map(|p| [p.r, p.g, p.b])
        .collect::<BTreeSet<_>>();
    let lit = buffer
        .as_slice()
        .iter()
        .filter(|p| (p.r, p.g, p.b) != (0, 0, 0))
        .count();
    Some((colours, lit))
}

/// What the Graphics tab shows of the CT, loaded with no choice made.
fn assert_ct_shown(session: &Session, window: &AppWindow) {
    let series = window.get_graphics_series();
    let ct = series
        .iter()
        .position(|label| label.starts_with(HNC_CT_DESCRIPTION))
        .expect("the CT is listed");
    assert_eq!(window.get_graphics_series_index(), ct as i32);
    assert!(!window.get_graphics_loading());
    assert!(window.get_graphics_native_shown(), "not the test slice");
    // Its slice readout, which only a loaded series has.
    let readout = format!("/{}", HncSpec::QUICK.ct_slices);
    let position = window.get_graphics_position_text();
    assert!(position.ends_with(&readout), "{position}");
    // The renderer's test slice is a ramp with a lighter square; the CT's
    // body, skull, air and noise give many more shades. Drawn only where
    // there is an adapter.
    if session.graphics_adapter().is_some() {
        let (shades, _) =
            colours(&window.get_graphics_native_image()).expect("the Axial view is drawn");
        assert!(shades.len() > 20, "the CT, {} shades", shades.len());
    }
    // The 3D view, composited on the CPU with or without an adapter.
    let three_d = window.get_graphics_three_d();
    assert!(three_d.shown, "the 3D view shows the CT");
    let (_, lit) = colours(&three_d.image).expect("the 3D view is drawn");
    assert!(lit > 0, "the 3D view is not black");
    // Bug 1033: the structures, dose and plans are listed.
    let structures = window.get_graphics_structures();
    assert_eq!(structures.row_count(), HncSpec::QUICK.structures);
    assert_eq!(structures.row_data(0).unwrap().name, HNC_BODY);
    assert!(window.get_graphics_dose().present);
    assert!(window.get_graphics_beams().row_count() > 0);
}

// Bug 1032 @smoke: View › Graphics on the HNC_001-shaped patient shows its
// CT in the views and in 3D, and lists its structures, dose and plan,
// with no series chosen by hand; opening it again loads nothing again.
#[test]
fn smoke_graphics_shows_the_ct_without_choosing_it() {
    let dir = TempDir::new("smoke");
    let session = open(&dir);
    let window = session.window();

    // When the user opens Graphics, and does not touch the select...
    window.invoke_open_graphics();
    assert_eq!(window.get_main_view(), MainView::Graphics);
    // ...the CT it shows is the CT loaded.
    assert_ct_shown(&session, window);

    // Back to the tags and to Graphics again: still shown, not loaded
    // again, which would resample its reformats.
    window.set_main_view(MainView::Tags);
    let before = session.graphics_counts().resamples;
    window.invoke_open_graphics();
    assert_ct_shown(&session, window);
    assert_eq!(session.graphics_counts().resamples, before);
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}
