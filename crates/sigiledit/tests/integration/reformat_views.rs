// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of the reformats, the linked crosshair, the slice keys
//! and the geometry chips (SE-70; 11.2, 11.20 to 11.22, 11.25), driven
//! through the window, headless, with clicks, drags and key presses as the
//! user gives them, on the corpus's geometry volumes written to a
//! temporary folder and shown in the Graphics tab at the minimum window.
//!
//! - Moving the crosshair in one view (its context menu's *Move crosshair
//!   here*, a drag of one of its lines) moves the other two to the same
//!   patient point: each view's position readout follows.
//! - A slice key moves the view with focus: D, ↓, Page Down, Home and End
//!   step the native slice; in a reformat they move its plane along its
//!   normal, and the other views follow.
//! - Each view lists the geometry's warning chips, alike in both themes
//!   and within the view at 1024 × 700; a series of two orientations has a
//!   Stack select, and no file changes.
//! - Magnified, a view's pixels between the voxels' centres show the value
//!   interpolated there, the value the readout gives at the same point.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, Tokens};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{
    CorpusFile, DEFAULT_SEED, anisotropic_ct, gap_ct, mixed_orientation_ct, tilted_ct,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// `files` in a folder of their own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str, files: Vec<CorpusFile>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-reformats-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(files, &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// Every file under it, by its path from it with `/`, and its bytes.
    fn contents(&self) -> Vec<(String, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let name = path.strip_prefix(&self.0).unwrap();
                    let name = name.to_string_lossy().replace('\\', "/");
                    found.push((name, std::fs::read(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open and its
/// one CT series shown in the Graphics tab.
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
    window.invoke_graphics_choose_series(0);
    assert!(window.get_graphics_native_shown());
    session
}

fn all(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(window, label).collect()
}

/// The one element labelled `label` with `role`.
fn find(window: &AppWindow, label: &str, role: AccessibleRole) -> ElementHandle {
    all(window, label)
        .into_iter()
        .find(|element| element.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("an element labelled {label:?}, {role:?}"))
}

/// A rectangle: left, top, right, bottom.
type Rect = (f32, f32, f32, f32);

fn rect(element: &ElementHandle) -> Rect {
    let (at, size) = (element.absolute_position(), element.size());
    (at.x, at.y, at.x + size.width, at.y + size.height)
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner.0 >= outer.0 - 0.5
        && inner.1 >= outer.1 - 0.5
        && inner.2 <= outer.2 + 0.5
        && inner.3 <= outer.3 + 0.5
}

/// The view labelled `name` (*Axial*, *Coronal*, *Sagittal*).
fn view(window: &AppWindow, name: &str) -> ElementHandle {
    find(window, &format!("{name} view"), AccessibleRole::Image)
}

fn pointer(window: &AppWindow, event: WindowEvent) {
    window.window().dispatch_event(event);
    slint::platform::update_timers_and_animations();
}

fn press_at(window: &AppWindow, position: LogicalPosition, button: PointerEventButton) {
    pointer(window, WindowEvent::PointerMoved { position });
    pointer(window, WindowEvent::PointerPressed { position, button });
}

fn release_at(window: &AppWindow, position: LogicalPosition, button: PointerEventButton) {
    pointer(window, WindowEvent::PointerReleased { position, button });
}

/// A click of `button` at `position`, which also gives its view focus.
fn click_at(window: &AppWindow, position: LogicalPosition, button: PointerEventButton) {
    press_at(window, position, button);
    release_at(window, position, button);
}

/// Presses and releases `text`, one key, in the element with focus.
fn press(window: &AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// The screen point of a view showing an image of `image` mm fitted, at
/// `u`, `v` mm from the image's top-left corner.
fn on_image(view: &ElementHandle, image: (f32, f32), u: f32, v: f32) -> LogicalPosition {
    let (left, top, right, bottom) = rect(view);
    let (width, height) = (right - left, bottom - top);
    let scale = (width / image.0).min(height / image.1);
    let pan = (
        (width - image.0 * scale) / 2.0,
        (height - image.1 * scale) / 2.0,
    );
    LogicalPosition::new(left + pan.0 + u * scale, top + pan.1 + v * scale)
}

/// The three views' position readouts: the native slice's, then the
/// coronal and sagittal planes'.
fn positions(window: &AppWindow) -> (String, String, String) {
    (
        window.get_graphics_position_text().to_string(),
        window.get_graphics_coronal_position().to_string(),
        window.get_graphics_sagittal_position().to_string(),
    )
}

/// The columns of `image` where its crosshair's vertical line is: those
/// with more than a fifth of their pixels #DB8FDB. `None` when nothing was
/// drawn (no adapter at all).
fn crosshair_columns(image: &slint::Image) -> Option<Vec<u32>> {
    let buffer = image.to_rgba8()?;
    let (width, height) = (buffer.width(), buffer.height());
    if width == 0 {
        return None;
    }
    let pixels = buffer.as_slice();
    Some(
        (0..width)
            .filter(|&x| {
                let pink = (0..height)
                    .filter(|&y| {
                        let p = pixels[(y * width + x) as usize];
                        (p.r, p.g, p.b) == (0xDB, 0x8F, 0xDB)
                    })
                    .count();
                pink * 5 > height as usize
            })
            .collect(),
    )
}

// @req-11.2: the CT shows as axial, coronal and sagittal; moving the
// crosshair in one view moves the other two to the same point.
#[test]
fn moving_the_crosshair_in_one_view_moves_the_other_two_to_the_same_point() {
    let dir = TempDir::new("crosshair", anisotropic_ct(DEFAULT_SEED));
    let session = open_ct(&dir);
    let window = session.window();
    assert_eq!(window.get_graphics_native_title(), "Axial");
    assert_eq!(window.get_graphics_coronal_title(), "Coronal");
    assert_eq!(window.get_graphics_sagittal_title(), "Sagittal");
    // On the first slice, the crosshair at its centre, (0, 0, 0).
    assert_eq!(
        positions(window),
        (
            "z 0.0 mm · 1/10".to_owned(),
            "y 0.0 mm".to_owned(),
            "x 0.0 mm".to_owned()
        )
    );
    assert!(window.get_graphics_crosshair());

    // The coronal view's context menu, opened by a right-click at x 4,
    // z 12 (its image is 16 mm across, from x −8, and 20 mm down, from
    // z 19): *Move crosshair here*.
    let coronal = view(window, "Coronal");
    let at = on_image(&coronal, (16.0, 20.0), 12.0, 7.0);
    click_at(window, at, PointerEventButton::Right);
    let row = find(window, "Move crosshair here", AccessibleRole::Checkbox);
    row.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert_eq!(
        positions(window),
        (
            "z 12.0 mm · 7/10".to_owned(),
            "y 0.0 mm".to_owned(),
            "x 4.0 mm".to_owned()
        ),
        "the axial slice and the sagittal plane followed; the coronal plane stayed"
    );

    // In the axial view (16 × 8 mm, from x −8 and y −4): drag the
    // crosshair's horizontal line, away from its centre, 2 mm down.
    let axial = view(window, "Axial");
    let from = on_image(&axial, (16.0, 8.0), 2.0, 4.0);
    let to = on_image(&axial, (16.0, 8.0), 2.0, 6.0);
    press_at(window, from, PointerEventButton::Left);
    pointer(window, WindowEvent::PointerMoved { position: to });
    release_at(window, to, PointerEventButton::Left);
    assert_eq!(
        positions(window),
        (
            "z 12.0 mm · 7/10".to_owned(),
            "y 2.0 mm".to_owned(),
            "x 4.0 mm".to_owned()
        ),
        "only the line dragged moved, and the coronal plane with it"
    );
    assert!(
        session.workspace().pending().is_empty(),
        "nothing is edited"
    );
}

// The owner's comment on SE-70: a slice key moves the slice in the view
// with focus, the reformats included, and the others follow.
#[test]
fn a_slice_key_moves_the_slice_of_the_view_with_focus_and_the_others_follow() {
    let dir = TempDir::new("keys", anisotropic_ct(DEFAULT_SEED));
    let session = open_ct(&dir);
    let window = session.window();
    // A click away from the crosshair gives the Axial view focus.
    let axial = view(window, "Axial");
    click_at(
        window,
        on_image(&axial, (16.0, 8.0), 1.0, 1.0),
        PointerEventButton::Left,
    );
    press(window, "d");
    assert_eq!(window.get_graphics_position_text(), "z 2.0 mm · 2/10");
    press(window, Key::PageDown);
    assert_eq!(window.get_graphics_position_text(), "z 18.0 mm · 10/10");
    press(window, Key::Home);
    assert_eq!(window.get_graphics_position_text(), "z 0.0 mm · 1/10");
    press(window, Key::DownArrow);
    press(window, Key::DownArrow);
    assert_eq!(window.get_graphics_position_text(), "z 4.0 mm · 3/10");
    press(window, "a");
    press(window, Key::End);
    assert_eq!(window.get_graphics_position_text(), "z 18.0 mm · 10/10");
    assert_eq!(
        window.get_graphics_coronal_position(),
        "y 0.0 mm",
        "the slice keys moved the native slice only"
    );

    // In the coronal view: the same keys move its plane along y, a row
    // (0.5 mm) a step, kept within the rows' centres (y −3.75 to 3.75);
    // the native slice stays.
    let sagittal_before = crosshair_columns(&window.get_graphics_sagittal_image());
    let coronal = view(window, "Coronal");
    click_at(
        window,
        on_image(&coronal, (16.0, 20.0), 1.0, 10.0),
        PointerEventButton::Left,
    );
    assert_eq!(window.get_graphics_active_view(), 1);
    press(window, "d");
    assert_eq!(window.get_graphics_coronal_position(), "y 0.5 mm");
    press(window, Key::PageDown);
    assert_eq!(
        window.get_graphics_coronal_position(),
        "y 3.8 mm",
        "kept to the last row"
    );
    press(window, Key::Home);
    assert_eq!(window.get_graphics_coronal_position(), "y \u{2212}3.8 mm");
    press(window, Key::End);
    assert_eq!(window.get_graphics_coronal_position(), "y 3.8 mm");
    assert_eq!(window.get_graphics_position_text(), "z 18.0 mm · 10/10");
    assert_eq!(window.get_graphics_sagittal_position(), "x 0.0 mm");
    // The sagittal view, whose plane crosses y, follows: its crosshair's
    // vertical line moved right (y grows to its right).
    if let (Some(before), Some(after)) = (
        sagittal_before,
        crosshair_columns(&window.get_graphics_sagittal_image()),
    ) {
        assert!(!before.is_empty() && !after.is_empty());
        assert!(after[0] > before[0], "{before:?} → {after:?}");
    }
    assert!(session.workspace().pending().is_empty());
}

/// The chips listed for each view, as the window has them.
fn listed_chips(window: &AppWindow) -> [Vec<String>; 3] {
    let texts = |model: slint::ModelRc<sigiledit::ui::ViewChip>| {
        model
            .iter()
            .map(|chip| {
                assert!(chip.warning);
                chip.text.to_string()
            })
            .collect::<Vec<_>>()
    };
    [
        texts(window.get_graphics_native_chips()),
        texts(window.get_graphics_coronal_chips()),
        texts(window.get_graphics_sagittal_chips()),
    ]
}

/// Checks each chip of `chips` shows inside its view, at most the view's
/// width less 20 px, in both themes.
fn assert_chips_fit(window: &AppWindow, chips: &[Vec<String>; 3]) {
    for dark in [false, true] {
        window.global::<Tokens>().set_dark(dark);
        for (name, texts) in ["Axial", "Coronal", "Sagittal"].iter().zip(chips) {
            let shown = rect(&view(window, name));
            for text in texts {
                let chip = all(window, text)
                    .into_iter()
                    .map(|element| rect(&element))
                    .find(|chip| inside(*chip, shown))
                    .unwrap_or_else(|| panic!("{text:?} in the {name} view, dark {dark}"));
                assert!(chip.2 - chip.0 <= shown.2 - shown.0 - 20.0 + 0.5, "{text}");
                assert!(chip.2 - chip.0 > 0.0 && chip.3 - chip.1 > 0.0, "{text}");
            }
        }
    }
    // Their colours are the fixed viewport ones: the same in both themes.
    let tokens = window.global::<Tokens>();
    let style = |tokens: &Tokens| {
        (
            tokens.get_viewport_chip_warning(),
            tokens.get_viewport_chip_warning_text(),
        )
    };
    tokens.set_dark(false);
    let light = style(&tokens);
    tokens.set_dark(true);
    assert_eq!(light, style(&tokens));
}

// @req-11.20 @req-11.22: the tilt and the missing slices are noted, in
// each view that shows them, alike in both themes at the minimum window.
#[test]
fn the_geometry_chips_fit_their_views_in_both_themes() {
    let tilted = TempDir::new("tilted", tilted_ct(DEFAULT_SEED));
    let session = open_ct(&tilted);
    let window = session.window();
    let tilt = "Tilted acquisition (gantry tilt 12°)".to_owned();
    let chips = listed_chips(window);
    assert_eq!(chips, [vec![tilt.clone()], vec![tilt.clone()], vec![tilt]]);
    assert_chips_fit(window, &chips);
    drop(session);

    let gapped = TempDir::new("gap", gap_ct(DEFAULT_SEED));
    let session = open_ct(&gapped);
    let window = session.window();
    let gap = "3 slices missing (z 22.5\u{2013}32.5 mm), not interpolated".to_owned();
    let chips = listed_chips(window);
    assert_eq!(chips, [vec![], vec![gap.clone()], vec![gap]]);
    assert_chips_fit(window, &chips);
}

// @req-11.25: a series of axial and sagittal images shows as two stacks,
// with a warning in every view and a Stack select, and no file changes.
#[test]
fn a_mixed_series_shows_as_two_stacks_with_a_warning_and_no_file_changes() {
    let dir = TempDir::new("mixed", mixed_orientation_ct(DEFAULT_SEED));
    let before = dir.contents();
    let session = open_ct(&dir);
    let window = session.window();
    let warning =
        "Series has 2 orientations: shown as Axial (60) and Sagittal (20). Files unchanged."
            .to_owned();
    let chips = listed_chips(window);
    assert_eq!(
        chips,
        [
            vec![warning.clone()],
            vec![warning.clone()],
            vec![warning.clone()]
        ]
    );
    assert_chips_fit(window, &chips);
    let stacks: Vec<String> = window
        .get_graphics_stacks()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(stacks, ["Axial (60)", "Sagittal (20)"]);
    let select = find(window, "Stack", AccessibleRole::Combobox);
    assert!(inside(rect(&select), rect(&view(window, "Axial"))));
    assert_eq!(window.get_graphics_native_title(), "Axial");
    assert_eq!(window.get_graphics_position_text(), "z 0.0 mm · 1/60");

    // The sagittal stack, chosen: its own native slices and reformats.
    window.invoke_graphics_choose_stack(1);
    assert_eq!(window.get_graphics_stack_index(), 1);
    assert_eq!(window.get_graphics_native_title(), "Sagittal");
    assert!(
        window.get_graphics_position_text().ends_with("1/20"),
        "{}",
        window.get_graphics_position_text()
    );
    assert_eq!(window.get_graphics_coronal_title(), "Axial");
    assert_eq!(listed_chips(window)[0], [warning]);
    // And back, as it was left.
    window.invoke_graphics_choose_stack(0);
    assert_eq!(window.get_graphics_position_text(), "z 0.0 mm · 1/60");
    assert!(session.workspace().pending().is_empty(), "no edit");
    drop(session);
    assert_eq!(dir.contents(), before, "no file changed");
}

/// The number a readout starts with, written with a minus sign (U+2212)
/// for a negative and its unit after a space: *−24 HU*.
fn readout_number(text: &str) -> f64 {
    let number = text.split(' ').next().unwrap_or_default();
    number
        .replace('\u{2212}', "-")
        .parse()
        .unwrap_or_else(|_| panic!("a number: {text:?}"))
}

// The owner's decision on the Feature's review (F14's sampling decision:
// trilinear wherever a value falls between voxels): magnified, a view is
// not drawn in blocks of the nearest value. The coronal view of a CT whose
// HU rise 10 a mm along z, its slices 2 mm apart, shows at each point
// between two slices the value interpolated there, the one the value
// readout gives at the same point. The reformat is resampled every 0.5 mm
// down (the finer pixel spacing), and the points are half way between
// those too: in the Brain window (W 80 L 40) the nearest resampled value,
// 2.5 HU away, would be 8 grey levels off, and the nearest voxel's 32.
#[test]
fn a_magnified_view_draws_between_voxels_the_value_the_readout_gives() {
    let dir = TempDir::new("sampling", anisotropic_ct(DEFAULT_SEED));
    let session = open_ct(&dir);
    let window = session.window();
    window.invoke_graphics_choose_window(3);
    assert_eq!(window.get_graphics_window_choice(), "Brain");
    assert_eq!(window.get_graphics_window_text(), "W 80 L 40");
    let coronal = view(window, "Coronal");
    let (left, top, right, bottom) = rect(&coronal);
    // Fitted, its image is 16 mm across and 20 mm down: many pixels to a
    // voxel, 2 mm down.
    let per_voxel = 2.0 * ((right - left) / 16.0).min((bottom - top) / 20.0);
    assert!(per_voxel >= 16.0, "{per_voxel} pixels a voxel");
    let image = window
        .get_graphics_coronal_image()
        .to_rgba8()
        .unwrap_or_else(|| {
            panic!(
                "the coronal view is drawn, on {:?}: {:?}",
                session.graphics_adapter(),
                session.graphics_draw_error(1)
            )
        });
    // A pixel is a logical pixel here.
    assert_eq!(image.width(), (right - left).round() as u32);
    // The grey the window draws a value in: 0 HU black, 80 white.
    let grey = |hu: f64| ((hu / 80.0).clamp(0.0, 1.0) * 255.0).round() as i32;

    // At x −4 (4 mm from the left, clear of the crosshair at x 0), half
    // way between two slices: z 1, 3, 5 and 7 (19 − z mm down).
    for z in [1.0f32, 3.0, 5.0, 7.0] {
        let at = on_image(&coronal, (16.0, 20.0), 4.0, 19.0 - z);
        let (x, y) = ((at.x - left).floor(), (at.y - top).floor());
        // The readout at the centre of the pixel there.
        pointer(
            window,
            WindowEvent::PointerMoved {
                position: LogicalPosition::new(left + x + 0.5, top + y + 0.5),
            },
        );
        assert_eq!(window.get_graphics_value_view(), 1, "z {z}");
        let text = window.get_graphics_value_text().to_string();
        let (nearest, interpolated) = text
            .split_once(" · interp. ")
            .unwrap_or_else(|| panic!("z {z}: an interpolated value in {text:?}"));
        let (nearest, interpolated) = (readout_number(nearest), readout_number(interpolated));
        assert!(
            (nearest - interpolated).abs() >= 8.0,
            "z {z}: the point is between voxels: {text:?}"
        );
        let pixel = image.as_slice()[(y as u32 * image.width() + x as u32) as usize];
        assert!(pixel.r == pixel.g && pixel.g == pixel.b, "z {z}: grey");
        let drawn = i32::from(pixel.r);
        assert!(
            (drawn - grey(interpolated)).abs() <= 2,
            "z {z}: drawn {drawn}, where the readout {text:?} is {} and the nearest voxel {}",
            grey(interpolated),
            grey(nearest)
        );
    }
}
