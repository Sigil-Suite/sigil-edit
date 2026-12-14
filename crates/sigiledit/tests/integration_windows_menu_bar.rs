// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of the Windows build's menu bar (bug 1035): with
//! Slint's real winit backend, the Edit menu is drawn in the window, from
//! the theme in effect, and every row's text can be read, the disabled
//! rows' as well, in both themes.
//!
//! The headless backend the UI tests run on draws the menu bar in the
//! window, so a test of the menu's rows there says nothing about Windows,
//! where Slint's winit backend gives the menus to Windows to draw (a native
//! menu, in the system's colours) unless `SLINT_NO_MUDA` is set
//! (`windows_menus.rs`). This test looks at the pixels of a snapshot of
//! the window: a native menu is not in it, so without the fix there is no
//! menu to read, and a menu whose disabled rows were drawn in the
//! background's colour would show too few lines of text.
//!
//! The window is made inactive and outside the screen, and the click on
//! *Edit* is sent to the window, not to the desktop. Slint's software
//! renderer draws it, so no GPU is needed. A process sets Slint's platform
//! once, so this file holds one test. The areas read are in logical pixels,
//! multiplied by the window's scale factor to index the snapshot, so the
//! test holds at any scale: `SLINT_SCALE_FACTOR=2` runs it at 2.

#![cfg(windows)]

use sigiledit::settings::SharedSettings;
use sigiledit::theme::ThemeChoice;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// The size of the window, in logical pixels.
const WIDTH: f32 = 1200.0;
const HEIGHT: f32 = 700.0;

/// The middle of the second title of the menu bar, *Edit*, in logical
/// pixels, as the click is sent.
const EDIT: (f32, f32) = (66.0, 20.0);

/// The rows of the Edit menu that have a title: from *Undo* to *Switch
/// File to UTF-8…*, the separators not counted.
const EDIT_ROWS: usize = 17;

/// What the menu's titles are read from, in logical pixels: the columns a
/// title's text is in (the menu is at the left of the window, its titles
/// start at 81 px), and the rows the open menu is in.
const TITLE_COLUMNS: std::ops::Range<f32> = 76.0..200.0;
const MENU_ROWS: std::ops::Range<f32> = 46.0..620.0;

/// The fewest rows of pixels a line of text is, in logical pixels: a
/// separator is one.
const MIN_TEXT_ROWS: f32 = 6.0;

/// The most lines of text the same area may show before the menu opens:
/// the window's own text there, the empty patient panel's, is far less
/// than the menu's rows, so the lines counted with the menu open are its.
const CLOSED_LINES: usize = 5;

/// A snapshot of the window, in physical pixels, with the window's scale
/// factor, which the logical positions above are multiplied by.
struct Shot {
    width: usize,
    scale: f32,
    pixels: Vec<[u8; 3]>,
}

impl Shot {
    fn of(window: &slint::Window) -> Shot {
        let buffer = window.take_snapshot().expect("a snapshot of the window");
        let (rgba, _) = buffer.as_bytes().as_chunks::<4>();
        let pixels = rgba.iter().map(|[r, g, b, _]| [*r, *g, *b]).collect();
        Shot {
            width: buffer.width() as usize,
            scale: window.scale_factor(),
            pixels,
        }
    }

    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.pixels[y * self.width + x]
    }

    /// The physical pixels of a range of logical ones.
    fn physical(&self, logical: std::ops::Range<f32>) -> std::ops::Range<usize> {
        (logical.start * self.scale).round() as usize..(logical.end * self.scale).round() as usize
    }
}

/// The relative luminance of a colour (WCAG 2).
fn luminance([r, g, b]: [u8; 3]) -> f64 {
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

/// The contrast ratio of two colours (WCAG 2), 1 to 21.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The lines of text in the menu's title columns, each as the best contrast
/// of any of its pixels with the menu's background, which is the colour
/// most of the area has. A line is a run of rows with a pixel that is
/// clearly not the background.
fn lines_of_text(shot: &Shot) -> Vec<f64> {
    let (columns, rows) = (shot.physical(TITLE_COLUMNS), shot.physical(MENU_ROWS));
    let min_rows = (MIN_TEXT_ROWS * shot.scale).round() as usize;
    let mut colours = std::collections::HashMap::new();
    for y in rows.clone() {
        for x in columns.clone() {
            *colours.entry(shot.at(x, y)).or_insert(0usize) += 1;
        }
    }
    let background = colours
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(colour, _)| colour)
        .expect("pixels");
    let mut lines = Vec::new();
    let mut run: Option<(usize, f64)> = None;
    for y in rows.clone().chain(std::iter::once(rows.end)) {
        let row_best = if y == rows.end {
            1.0
        } else {
            columns
                .clone()
                .map(|x| contrast(shot.at(x, y), background))
                .fold(1.0, f64::max)
        };
        if row_best > 1.3 {
            run = Some(run.map_or((1, row_best), |(run_rows, best)| {
                (run_rows + 1, best.max(row_best))
            }));
        } else if let Some((run_rows, best)) = run.take()
            && run_rows >= min_rows
        {
            lines.push(best);
        }
    }
    lines
}

/// Opens *Edit* in a window of the theme and gives the snapshots before
/// and after the click.
fn edit_menu(dark: bool) -> (Shot, Shot) {
    let settings = SharedSettings::default();
    settings.update(|settings| {
        settings.theme = if dark {
            ThemeChoice::Dark
        } else {
            ThemeChoice::Light
        };
    });
    let window = sigiledit::build_workspace(settings).expect("the window is made");
    window.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
    window.show().expect("the window shows");
    let shots: Rc<RefCell<Vec<Shot>>> = Rc::default();
    let step = Rc::new(Cell::new(0));
    let timer = Timer::default();
    let (weak, kept, at) = (window.as_weak(), shots.clone(), step.clone());
    timer.start(TimerMode::Repeated, Duration::from_millis(400), move || {
        let window = weak.upgrade().expect("the window is open");
        let step = at.replace(at.get() + 1);
        let (x, y) = EDIT;
        let position = LogicalPosition::new(x, y);
        match step {
            // Past the window's first frames.
            2 => kept.borrow_mut().push(Shot::of(window.window())),
            3 => {
                window
                    .window()
                    .dispatch_event(WindowEvent::PointerMoved { position });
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
            }
            5 => {
                kept.borrow_mut().push(Shot::of(window.window()));
                slint::quit_event_loop().expect("the loop quits");
            }
            _ => {}
        }
    });
    slint::run_event_loop().expect("the event loop runs");
    window.hide().expect("the window hides");
    let mut shots = shots.take().into_iter();
    (shots.next().unwrap(), shots.next().unwrap())
}

#[test]
fn the_edit_menu_is_drawn_in_the_window_and_its_disabled_rows_are_readable() {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| {
            attributes
                .with_active(false)
                .with_position(PhysicalPosition::new(-20_000, -20_000))
        })
        .select()
        .expect("Slint's winit backend with its software renderer");
    for dark in [true, false] {
        let (closed, open) = edit_menu(dark);
        let theme = if dark { "dark" } else { "light" };
        // Before the click, the same area shows far fewer lines: the ones
        // counted below are the menu's.
        let before = lines_of_text(&closed);
        assert!(
            before.len() <= CLOSED_LINES,
            "{theme}: {} lines before the menu opened: {before:?}",
            before.len()
        );
        let lines = lines_of_text(&open);
        assert_eq!(
            lines.len(),
            EDIT_ROWS,
            "{theme}: a line of text for each row of Edit, disabled ones too: {lines:?}"
        );
        // Dimmed, but readable: WCAG's 3:1 for large text and controls.
        for (row, best) in lines.iter().enumerate() {
            assert!(*best >= 3.0, "{theme}: row {row} has contrast {best:.2}");
        }
    }
}
