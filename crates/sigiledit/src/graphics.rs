// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Graphics tab (requirements 1.16, 1.18; Graphics page): View ›
//! Graphics (Ctrl+2) shows it, with the Layers panel's image series select
//! and the 2 × 2 grid of viewports (`ui/graphics-view.slint`).
//!
//! The renderer, `sigiledit-render`, starts the first time the tab opens,
//! never before, so a machine whose graphics fail is never troubled until
//! then. It draws offscreen, and the viewports show what it drew as a Slint
//! image. Until a series is chosen, every viewport shows the renderer's
//! test slice.
//!
//! Opening files reads no pixel data (2.3). Choosing a series in the
//! select loads that series' pixels, and only that series', through
//! `sigiledit_model::pixels`: on a thread of its own on the desktop, and a
//! file at a time between the browser's events in the web build. While it
//! loads, the viewports show *Loading pixels… N/M* over a thin progress
//! bar, in the fixed viewport colours, so they read the same in both
//! themes. A second choice drops the first's result, and on the desktop
//! stops the first load between files, so a replaced load never decodes
//! its whole series. When the pixels cannot be shown (a
//! transfer syntax with no decoder, corrupt or truncated data), the
//! viewports stay black and the Layers panel says why under the select;
//! tags stay editable. Decoded pixels are for display only: they never
//! reach the save (8.2).
//!
//! Once loaded, the Axial viewport shows the series' native plane (SE-69;
//! 11.1, 1.19, 11.24), whatever plane it was acquired in, from the pure
//! logic of `sigiledit_model::graphics`: [`NativeView`] holds what the
//! headers say of the series ([`SeriesInfo`]), its display unit (HU,
//! SUVbw, or stored units with a note naming what SUV lacks) and its
//! [`Viewer`], the slice shown, the window/level the 2D views share, and
//! each view's zoom and pan. Every 2D viewport hands its raw pointer, wheel
//! and pinch input to [`view_input`], which runs it through the model's
//! input layer; the views see only its actions. The renderer draws the
//! slice at the Axial viewport's own size, zoomed and panned, and the
//! readouts (position and index, window/level, value under the cursor,
//! note chip) and the status bar's cursor readout are filled in here.
//!
//! Every view is drawn in millimetres (SE-70): its zoom and pan are in mm,
//! and the renderer draws each pixel as wide and as tall as its spacing
//! says. A MONOCHROME1 image's ramp is turned round, its window in stored
//! values. A series whose slices are a stack also shows its reformats in
//! Coronal and Sagittal (11.2, 11.20 to 11.22): each resampled from the
//! slices' true positions by `sigiledit_model::graphics::reformat`, kept
//! while the crosshair moves within its plane, and drawn as the native view
//! is, with the crosshair's dashed lines and the dashed edges of any
//! missing-slice band drawn over the image (`sigiledit_render::overlay`).
//! The views' warning chips (orientations, tilt, missing slices, irregular
//! spacing) sit above the note chip. A series of more than one orientation
//! (11.25) is split into one stack per orientation, each its own
//! [`NativeView`], chosen by the Axial viewport's *Stack* select; its files
//! are not changed. A series that is no stack (NM, slices with no position)
//! leaves Coronal and Sagittal black: they keep their own zoom and pan and
//! show the shared window.
//!
//! Speed (SE-74, the owner's decisions on the reviews of SE-70 to SE-72):
//! while a drag moves the crosshair, the reformats are resampled on a grid
//! 2× coarser and at most once a frame ([`FrameGate`]), a move within the
//! frame showing the last image until a timer or the next move draws the
//! views again, and once more at full resolution on release; each series'
//! files are indexed once, not once a resample. A dose's isodose lines and
//! colour wash are kept with its resampled plane, so a pan or zoom only
//! moves them. The session reads the overlays again after an edit only
//! while the tab is open, and the structure set's Contour Data only when
//! the edit was to it or to the chosen series ([`overlay_read`]).
//! [`GraphicsCounts`] counts that work for the tests and the pilot gate.
//!
//! Each 2D view's toolbar, keys, context menu and the shortcut card (SE-69b)
//! go through the same model: keys pressed in a view are read by
//! `sigiledit_model::graphics::keymap` and applied by the [`Viewer`]
//! ([`view_key`]); the toolbar's buttons give the same commands
//! ([`view_command`]); the context menu opens where the input layer's
//! [`Action::OpenMenu`] says; and the card ([`ShortcutCard`]) shows the rows
//! of `sigiledit_model::graphics::shortcuts`, built from the input layer's
//! action list. An edit to a header of the loaded series reads its headers
//! again, without reloading its pixels ([`GraphicsState::refresh_info`]),
//! so a corrected SUV tag shows at once; an edit to Rows, Columns or the
//! slices' count loads the pixels again, decoded with the new headers.
//!
//! The RT Structure Set drawn on the chosen series (SE-71; 11.6) is the one
//! that references it, else one that shares its Frame of Reference
//! ([`structures_for`]), read from the files as they are now, so a pending
//! edit, such as a new ROI Display Color, redraws at once. Its contours
//! are drawn over each 2D view in its structures' colours: on the native
//! slice they lie on, and cut by each reformat's plane
//! (`sigiledit_model::graphics::contours`), under the crosshair and gap
//! lines. The Layers panel's Structures section lists each structure, with
//! a checkbox that shows or hides it in every view and its draw style,
//! *line* or *fill*, which a click switches
//! (`sigiledit_model::graphics::overlay`). On a series of another Frame of
//! Reference nothing is drawn and the section takes no clicks. Drawing
//! changes no tag and writes nothing.
//!
//! The RT Dose drawn on the chosen series (SE-72; 11.8, 11.23) is the
//! patient's first that shares its Frame of Reference, else its first
//! ([`dose_for`]), read from the files as they are now, so a pending edit
//! such as a new Dose Grid Scaling redraws at once. Its pixels load once,
//! the first time it is shown, as the series' do ([`start_dose_load`]),
//! never on opening files. Its grid is resampled to each 2D view's plane
//! on the view's own image grid, kept until the plane moves along its
//! normal or the dose changes, so panning and zooming reuse it
//! (`sigiledit_model::graphics::dose`); the views draw its colour wash and
//! isodose lines under the contours. The Layers panel's Dose section has
//! the % / Gy toggle, the *Isodose lines* and *Color wash* checkboxes, a
//! row per level, *Edit levels…* and the note line; each 2D view shows the
//! scale bar at its top left while dose is shown, and the value readout
//! and status bar add the dose at the cursor in the toggle's unit. A
//! RELATIVE dose has % only, and each view the warning chip
//! [`RELATIVE_CHIP`]. On a series of another Frame of Reference nothing is
//! drawn and the section takes no clicks. Drawing changes no tag and
//! writes nothing.
//!
//! The RT Structure Set, the RT Dose and the patient's RT Plan ([`plan_for`])
//! are checked against the chosen series' Frame of Reference (SE-73; 11.15,
//! [`frame_check`]). The Layers panel says *Same frame of reference as
//! plan, dose and structures*, or shows the warning box naming what can't
//! be drawn, and the status bar the frame-of-reference status. Each is
//! drawn only on a series that shares its frame: one that does not is not
//! drawn, its section takes no clicks and it cannot be selected, while one
//! that matches is drawn as before. With nothing that matches left to
//! draw, the 2D views are dimmed.
//!
//! Selection is linked both ways with the tag tree (SE-73; 11.14,
//! `sigiledit_model::graphics::link`). A plain click in a 2D view selects
//! the contour or isodose line under it, as drawn there; a second click on
//! the selected contour selects its structure; a click on nothing selects
//! nothing. The session then shows the selection's file in the tag tree,
//! its Contour Sequence item, Structure Set ROI item or Dose Units
//! selected, and the Graphics tab stays shown. A row selected in the tag
//! tree selects what it is in. The selection is drawn in every view thicker
//! over a white halo, and the Linked tags panel lists its tags as the tag
//! table shows them ([`linked_tag_rows`]), its ROI Display Color or Dose
//! Units highlighted; a value edited there is one pending edit, as in the
//! Tags tab. An edit redraws the views at once, the selection kept while
//! what it names is still drawn.
//!
//! - On the desktop, the renderer prefers a GPU and falls back to a software
//!   adapter, WARP on Windows, where there is none (1.18). Nothing tells the
//!   user which: the viewports render either way. Only when there is not
//!   even a software adapter do the viewports stay black, with
//!   [`UNAVAILABLE_NOTE`] in the status bar.
//! - In the web build, a browser without WebGPU, or whose WebGPU gives no
//!   adapter, gets the no-WebGPU panel in place of the viewports (1.18;
//!   Graphics edge cases page). No adapter is asked for before the tab
//!   opens, so the page never fails for want of WebGPU.
//!
//! Nothing here touches the workspace: tag editing, search, saving and
//! de-identification work the same with or without graphics.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sigiledit_model::graphics::contours::{
    Contour, Section, StructureContours, ViewPoint, fill_spans, native_section, on_slice_tolerance,
    plane_section, structure_contours,
};
use sigiledit_model::graphics::crosshair;
use sigiledit_model::graphics::dose::draw::{
    SCALE_BAR_HEIGHT, SCALE_BAR_WIDTH, isolines, scale_bar_pixels, wash_table,
};
use sigiledit_model::graphics::dose::levels::{
    DoseOverlays, DoseUnits, Unit, cursor_text, level_label, levels_text, note_line, parse_levels,
    reference_dose, scale_top_label, to_gy,
};
use sigiledit_model::graphics::dose::{DoseHeader, DoseVolume, prescription, resample_plane};
use sigiledit_model::graphics::frames::{ReferenceCheck, Shown};
use sigiledit_model::graphics::geometry::{Gap, stack_label};
use sigiledit_model::graphics::input::{
    Action, Axis, Button, Modifiers, PointerKind, RawInput, Target,
};
use sigiledit_model::graphics::keymap::{self, KeyCommand, KeyName};
use sigiledit_model::graphics::link::{
    ContourLines, HINT_TEXT, IMAGE_ONLY_TEXT, Selected, StructureLinks, clicked, dose_listed,
    dose_row, hit_test, selection_text,
};
use sigiledit_model::graphics::nm::NmSelector;
use sigiledit_model::graphics::overlay::{
    DrawStyle, Drawn, StructureOverlays, frame_of_reference_matches,
};
use sigiledit_model::graphics::reformat::{
    BLANK, DRAG_COARSENING, FrameGate, Grid, StackFrame, resample,
};
use sigiledit_model::graphics::sample::{
    gap_test, nearest, no_gaps, readout, status_text, trilinear,
};
use sigiledit_model::graphics::series::{Chip, DisplayUnit, GeometryChips, Modality, SeriesInfo};
use sigiledit_model::graphics::shortcuts::{self, InputKind, ShortcutCard, Tab};
use sigiledit_model::graphics::units::rescale;
use sigiledit_model::graphics::view::{Point, Size, max_scale, wheel_zoom_factor};
use sigiledit_model::graphics::viewer::{Changes, NATIVE, VIEWS, Viewer};
use sigiledit_model::graphics::volume::{RescaledFrame, Vec3, Volume, VolumeSlice, dot};
use sigiledit_model::graphics::window_level::{self, LinkedWindowLevel, WindowChoice};
use sigiledit_model::graphics::{format_number, short_number};
use sigiledit_model::pixels::{FilePixels, Frame, SeriesLoad, SeriesPixels};
use sigiledit_model::references::Resolved;
use sigiledit_model::rt::dose::{PlanLink, referenced_plans};
use sigiledit_model::rt::{RtKind, structures::structures};
use sigiledit_model::tags::{self as tag_rows, NodePath, TagExpansion};
use sigiledit_model::tree::{PatientTree, SeriesKey};
use sigiledit_model::{FileId, FileSource, ReferenceIndex, Workspace};
use sigiledit_render::{
    Colormap, DashedLine, FillSpans, LineAxis, Overlay, Polyline, RenderError, Renderer, RgbaImage,
    Samples, SliceImage, ViewParams, Wash, WindowLevel, draw_overlay,
};
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use crate::ui::{
    AppWindow, DoseLevelRow, DoseSection, LinkedTagRow, LinkedTags, MainView, ShortcutRow,
    StructureLayerRow, ViewChip,
};

/// The status bar's text on the Graphics tab when nothing can render: no
/// GPU and no software adapter, as on a bare Linux or macOS machine.
pub const UNAVAILABLE_NOTE: &str = "Graphics are not available on this computer";

/// The modalities whose series the Layers panel lists: the images graphics
/// can show (1.19). PET is `PT` in Modality (0008,0060).
const IMAGE_MODALITIES: [&str; 4] = ["CT", "MR", "PT", "NM"];

/// The renderer's test slice: its size, the size it is drawn at, and the
/// window that shows all its values.
const TEST_SLICE_SIZE: u32 = 64;
const TEST_DRAW_SIZE: u32 = 256;
const TEST_WINDOW: WindowLevel = WindowLevel {
    center: 2048.0,
    width: 4096.0,
};

/// The pixels of one wheel notch, as Slint gives them: winit's line
/// delta × 60. A trackpad's pixel deltas count as parts of a notch.
pub const WHEEL_NOTCH_PX: f32 = 60.0;

/// The colour of a missing-slice band's dashed edges (Graphics edge cases
/// page): #F2B36B.
pub const GAP_EDGE: [u8; 3] = [0xF2, 0xB3, 0x6B];

/// The dashes of the lines drawn over a view, in logical pixels: dash, then
/// gap.
const DASH: (f32, f32) = (6.0, 4.0);

/// A contour's line width, in logical pixels.
const CONTOUR_WIDTH: f32 = 1.5;

/// A selected contour's or isodose line's width, in logical pixels: twice
/// a line's, over a [`HALO`] one and a half pixels wider each side.
const SELECTED_WIDTH: f32 = 3.0;

/// The halo drawn under a selected line, so it stands out in its own
/// colour on any image: white, as the views' text is light (1.12).
pub const HALO: [u8; 4] = [255, 255, 255, 255];

/// A filled structure's alpha: about 35%, so the image shows through.
pub const FILL_ALPHA: u8 = 89;

/// An isodose line's width, in logical pixels.
const ISODOSE_WIDTH: f32 = 1.5;

/// The warning chip every 2D view shows while a RELATIVE dose is shown
/// (Graphics edge cases page, 11.23).
pub const RELATIVE_CHIP: &str = "Dose Units RELATIVE: levels in % only";

/// The most values Auto's percentiles are taken from: a series with more
/// is sampled evenly.
const AUTO_SAMPLES: usize = 1 << 20;

/// The viewports' text while a series' pixels load: *Loading pixels…
/// 12/200*, frames decoded of frames in all.
pub fn progress_text(done: usize, total: usize) -> String {
    format!("Loading pixels… {done}/{total}")
}

/// The image series of `tree`, in its order, each with its label, such as
/// *CT-Sim · 180 instances*.
pub fn image_series(tree: &PatientTree) -> Vec<(SeriesKey, String)> {
    tree.series()
        .filter(|series| IMAGE_MODALITIES.contains(&series.modality.trim()))
        .map(|series| (series.key.clone(), series.label.clone()))
        .collect()
}

/// The status bar's text on the Graphics tab after the renderer started
/// with `result`: nothing when it rendered, on a GPU or the software
/// adapter alike, and [`UNAVAILABLE_NOTE`] when it could not.
pub fn note_for<T>(result: &Result<T, RenderError>) -> &'static str {
    match result {
        Ok(_) => "",
        Err(_) => UNAVAILABLE_NOTE,
    }
}

/// What the web build's Graphics tab shows, from whether the browser has
/// `navigator.gpu` and, once asked, whether its WebGPU gave an adapter
/// (`None` before it is asked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebGpuState {
    /// The viewports, rendered or about to be.
    Viewports,
    /// The no-WebGPU panel in their place.
    Missing,
}

/// See [`WebGpuState`]. A browser that has `navigator.gpu` but no adapter
/// counts as having no WebGPU, as some do.
pub fn web_gpu_state(has_navigator_gpu: bool, adapter: Option<bool>) -> WebGpuState {
    if has_navigator_gpu && adapter != Some(false) {
        WebGpuState::Viewports
    } else {
        WebGpuState::Missing
    }
}

/// `image` as a Slint image.
pub fn slint_image(image: &RgbaImage) -> Image {
    let buffer =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&image.pixels, image.width, image.height);
    Image::from_rgba8(buffer)
}

/// The test slice, drawn by `renderer`.
#[cfg(target_arch = "wasm32")]
async fn draw_test_slice(renderer: &Renderer) -> Result<RgbaImage, RenderError> {
    renderer
        .render_slice_async(
            &SliceImage::test_pattern(TEST_SLICE_SIZE, TEST_SLICE_SIZE),
            TEST_WINDOW,
            TEST_DRAW_SIZE,
            TEST_DRAW_SIZE,
        )
        .await
}

/// What the desktop's Graphics tab does the first time it opens: starts a
/// renderer and draws the test slice with it, giving the renderer to keep,
/// if any, and the image drawn. The app uses [`start_renderer`]; the unit
/// tests give a fake, so the unit tier never opens a real adapter.
#[cfg(not(target_arch = "wasm32"))]
pub type StartRenderer = Box<dyn Fn() -> Result<(Option<Renderer>, RgbaImage), RenderError>>;

/// The desktop's [`StartRenderer`]: a renderer on the best adapter there
/// is, a GPU or else the software adapter, and the test slice drawn on it.
#[cfg(not(target_arch = "wasm32"))]
pub fn start_renderer() -> Result<(Option<Renderer>, RgbaImage), RenderError> {
    start_renderer_with(sigiledit_render::RendererOptions::default())
}

/// [`start_renderer`] on the adapter `options` ask for: with
/// `prefer_software`, the software adapter only, as the pilot gate's
/// stand-in for a remote-desktop session (SE-74).
#[cfg(not(target_arch = "wasm32"))]
pub fn start_renderer_with(
    options: sigiledit_render::RendererOptions,
) -> Result<(Option<Renderer>, RgbaImage), RenderError> {
    let renderer = Renderer::new(options)?;
    let image = renderer.render_slice(
        &SliceImage::test_pattern(TEST_SLICE_SIZE, TEST_SLICE_SIZE),
        TEST_WINDOW,
        TEST_DRAW_SIZE,
        TEST_DRAW_SIZE,
    )?;
    Ok((Some(renderer), image))
}

/// The [`StartRenderer`] a session starts with: the real one in the app,
/// and in the unit tests one that finds no adapter, until a test gives its
/// own (`Session::set_renderer_start`).
#[cfg(not(target_arch = "wasm32"))]
fn default_start() -> StartRenderer {
    if cfg!(test) {
        Box::new(|| Err(RenderError::NoAdapter))
    } else {
        Box::new(start_renderer)
    }
}

/// What [`GraphicsState::refresh_info`] did after an edit to the loaded
/// series' headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refreshed {
    /// Nothing the views show changed.
    Unchanged,
    /// The views follow the headers as they are now.
    Changed,
    /// The pixels' size or the slices' count changed: the pixels were
    /// dropped, and this load decodes them again.
    Reload(PixelRequest),
}

/// A load of a series' pixels to start: the series, and the load's
/// generation, which its progress and result carry, so those of a load a
/// later choice replaced are dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelRequest {
    /// The series chosen.
    pub key: SeriesKey,
    /// The load's generation.
    pub generation: u64,
}

/// Where the chosen series' pixels are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PixelState {
    /// None chosen, or none asked for yet.
    Idle,
    /// Loading: frames decoded, of frames in all.
    Loading {
        /// Frames decoded so far.
        done: usize,
        /// Frames in the series.
        total: usize,
    },
    /// Loaded, for display.
    Loaded(SeriesPixels),
    /// Not loaded, and why, as the Layers panel says it.
    Failed(String),
}

/// What a load running apart from the UI sends back to it.
#[derive(Debug)]
pub enum PixelEvent {
    /// `done` of `total` frames decoded.
    Progress {
        /// The load's generation.
        generation: u64,
        /// Frames decoded.
        done: usize,
        /// Frames in all.
        total: usize,
    },
    /// The load ended.
    Done {
        /// The load's generation.
        generation: u64,
        /// The pixels, or the message saying why there are none.
        result: Result<SeriesPixels, String>,
    },
    /// A dose's load ended ([`start_dose_load`]).
    Dose {
        /// The dose file.
        file: FileId,
        /// Its decoded frames, or the message saying why there are none.
        result: Result<Vec<Frame>, String>,
    },
}

/// Events sent by a load on another thread, taken on the UI thread.
pub type PixelEvents = Arc<Mutex<Vec<PixelEvent>>>;

/// The RT Structure Set shown on a series: see [`structures_for`].
#[derive(Clone, Debug, PartialEq)]
pub struct StructureShown {
    /// Its file.
    pub file: FileId,
    /// Its structures, as the file is now, with their contours.
    pub structures: Vec<StructureContours>,
    /// Whether it shares the series' Frame of Reference, so it may be
    /// drawn on it.
    pub enabled: bool,
    /// Its Frame of Reference UID, as the reference graph reads it.
    pub frame: Option<String>,
    /// Where its structures and contours are in its tag tree (11.14).
    pub links: StructureLinks,
}

/// The RT Structure Set to show on the series `key` of `tree`, among
/// `workspace`'s files as they are now. Of the patient's structure sets, in
/// the tree's order: the first that references the series (as the
/// Structure set view relates them), else the first that shares its Frame
/// of Reference, else the first; `None` when the patient has none. It is
/// enabled only when it shares the series' Frame of Reference, each read as
/// the reference graph reads it: the top-level Frame of Reference UID, else
/// the first in the reference map's Frame of Reference rows. A UID missing
/// on either side shares none. `index` is the reference graph of
/// `workspace` as it is now: a refresh builds it once for every object it
/// looks up.
pub fn structures_for(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
) -> Option<StructureShown> {
    let mut shown = structure_set_for(workspace, index, tree, key)?;
    let file = &workspace.get(shown.file)?.file;
    shown.structures = structure_contours(file);
    shown.links = StructureLinks::of(file);
    Some(shown)
}

/// [`structures_for`] without reading the chosen set's Contour Data: the
/// file, whether it is enabled and its frame, with no structures and no
/// links. What a refresh after an edit to neither it nor the series needs.
pub fn structure_set_for(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
) -> Option<StructureShown> {
    let series = tree.find_series(key)?;
    let sets: Vec<_> = tree
        .series()
        .filter(|other| other.key.patient == key.patient)
        .flat_map(|other| &other.instances)
        .filter_map(|instance| workspace.get(instance.id))
        .filter(|open| sigiledit_model::rt::kind(&open.file) == Some(RtKind::StructureSet))
        .collect();
    if sets.is_empty() {
        return None;
    }
    let series_frame = series
        .instances
        .iter()
        .find_map(|instance| workspace.get(instance.id))
        .and_then(|open| index.frame_of_reference(&open.file));
    let shares_frame = |file: &sigiledit_dicom::DicomFile| {
        frame_of_reference_matches(
            series_frame.as_deref(),
            index.frame_of_reference(file).as_deref(),
        )
    };
    let set = sets
        .iter()
        .find(|open| {
            !key.series_uid.is_empty()
                && structures(&open.file).referenced_series.as_deref()
                    == Some(key.series_uid.as_str())
        })
        .or_else(|| sets.iter().find(|open| shares_frame(&open.file)))
        .unwrap_or(&sets[0]);
    Some(StructureShown {
        file: set.id,
        structures: Vec::new(),
        enabled: shares_frame(&set.file),
        frame: index.frame_of_reference(&set.file),
        links: StructureLinks::default(),
    })
}

/// What a refresh of the Graphics tab's overlays reads again after an edit
/// (the owner's decision on SE-71's review), least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverlayRead {
    /// Nothing: no file they are read from changed.
    Nothing,
    /// Which RT objects are shown and their frames, the dose and the plan,
    /// keeping the structure set's contours as they were read.
    Objects,
    /// All of it, the shown structure set's Contour Data included.
    Contours,
}

/// What a refresh reads again after an edit to `edited`, each with whether
/// it is an RT object (now or at the last refresh), with `series` the files
/// of the chosen series and `shown_set` the structure set shown: the
/// contours only when the set or a file of the series changed, the other
/// RT objects when one of them did, and nothing for any other file.
pub fn overlay_read(
    edited: &[(FileId, bool)],
    series: &[FileId],
    shown_set: Option<FileId>,
) -> OverlayRead {
    edited
        .iter()
        .map(|&(file, rt)| {
            if Some(file) == shown_set || series.contains(&file) {
                OverlayRead::Contours
            } else if rt {
                OverlayRead::Objects
            } else {
                OverlayRead::Nothing
            }
        })
        .max()
        .unwrap_or(OverlayRead::Nothing)
}

/// The RT Dose shown on a series: see [`dose_for`].
#[derive(Clone, Debug, PartialEq)]
pub struct DoseShown {
    /// Its file.
    pub file: FileId,
    /// Its grid, as the file is now; `None` when it has no place in
    /// space.
    pub header: Option<DoseHeader>,
    /// The Target Prescription Dose of the plan it references, in Gy, if
    /// that plan is open and gives one.
    pub prescription: Option<f64>,
    /// Whether it shares the series' Frame of Reference, so it may be
    /// drawn on it.
    pub enabled: bool,
    /// Its Frame of Reference UID, as the reference graph reads it.
    pub frame: Option<String>,
}

/// The RT Dose to show on the series `key` of `tree`, among `workspace`'s
/// files as they are now. Of the patient's doses, in the tree's order: the
/// first that shares the series' Frame of Reference, else the first;
/// `None` when the patient has none. It is enabled only when it shares the
/// series' Frame of Reference, each read as [`structures_for`] reads it,
/// with `index`, the reference graph of `workspace` as it is now.
pub fn dose_for(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
) -> Option<DoseShown> {
    let series = tree.find_series(key)?;
    let doses: Vec<_> = tree
        .series()
        .filter(|other| other.key.patient == key.patient)
        .flat_map(|other| &other.instances)
        .filter_map(|instance| workspace.get(instance.id))
        .filter(|open| sigiledit_model::rt::kind(&open.file) == Some(RtKind::Dose))
        .collect();
    if doses.is_empty() {
        return None;
    }
    let series_frame = series
        .instances
        .iter()
        .find_map(|instance| workspace.get(instance.id))
        .and_then(|open| index.frame_of_reference(&open.file));
    let shares_frame = |file: &sigiledit_dicom::DicomFile| {
        frame_of_reference_matches(
            series_frame.as_deref(),
            index.frame_of_reference(file).as_deref(),
        )
    };
    let dose = doses
        .iter()
        .find(|open| shares_frame(&open.file))
        .unwrap_or(&doses[0]);
    let prescription = referenced_plans(index, workspace, dose.id)
        .into_iter()
        .find_map(|plan| match plan.link {
            PlanLink::Found { files, .. } => files
                .first()
                .and_then(|id| workspace.get(*id))
                .and_then(|open| prescription(&open.file)),
            PlanLink::Missing => None,
        });
    Some(DoseShown {
        file: dose.id,
        header: DoseHeader::read(&dose.file),
        prescription,
        enabled: shares_frame(&dose.file),
        frame: index.frame_of_reference(&dose.file),
    })
}

/// The Frame of Reference UID of the series `key` of `tree`, as
/// [`structures_for`] reads it, with `index`: its first open file's, the
/// top-level UID, else the first in the reference map's Frame of Reference
/// rows.
pub fn series_frame(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
) -> Option<String> {
    tree.find_series(key)?
        .instances
        .iter()
        .find_map(|instance| workspace.get(instance.id))
        .and_then(|open| index.frame_of_reference(&open.file))
}

/// Whether the series `key` of `tree` is a CBCT, as the mismatch box names
/// it: its name, from its Series Description, says *CBCT*.
pub fn is_cbct(tree: &PatientTree, key: &SeriesKey) -> bool {
    tree.find_series(key)
        .is_some_and(|series| series.name.to_uppercase().contains("CBCT"))
}

/// The RT Plan whose frame is checked on a series: see [`plan_for`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanShown {
    /// Its file.
    pub file: FileId,
    /// Its Frame of Reference UID: its own, else its referenced structure
    /// set's.
    pub frame: String,
}

/// The RT Plan checked against the series `key` of `tree` (11.15), among
/// `workspace`'s files as they are now. F14 draws no beams, so a plan has
/// no Layers section yet; its frame is checked all the same. A plan's
/// frame is its own Frame of Reference UID, as the reference graph reads
/// it, else that of the open RT Structure Set it references (Referenced
/// Structure Set Sequence), as the RT Plan module does not require one. A
/// plan whose frame cannot be found either way is not checked. Of the
/// patient's photon and ion plans that have one, in the tree's order: the
/// first that shares the series' Frame of Reference, else the first. Read
/// with `index`, the reference graph of `workspace` as it is now.
pub fn plan_for(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
) -> Option<PlanShown> {
    tree.find_series(key)?;
    let plans: Vec<PlanShown> = tree
        .series()
        .filter(|other| other.key.patient == key.patient)
        .flat_map(|other| &other.instances)
        .filter_map(|instance| workspace.get(instance.id))
        .filter(|open| {
            matches!(
                sigiledit_model::rt::kind(&open.file),
                Some(RtKind::Plan | RtKind::IonPlan)
            )
        })
        .filter_map(|open| {
            let frame = index.frame_of_reference(&open.file).or_else(|| {
                index
                    .references_of(workspace, open.id)
                    .into_iter()
                    .filter(|reference| {
                        reference.path.tag_path() == [REFERENCED_STRUCTURE_SET, REFERENCED_SOP]
                    })
                    .find_map(|reference| match reference.resolved {
                        Resolved::Found(files) => files
                            .first()
                            .and_then(|id| workspace.get(*id))
                            .and_then(|set| index.frame_of_reference(&set.file)),
                        Resolved::Missing => None,
                    })
            })?;
            Some(PlanShown {
                file: open.id,
                frame,
            })
        })
        .collect();
    let series = series_frame(workspace, index, tree, key);
    plans
        .iter()
        .find(|plan| frame_of_reference_matches(series.as_deref(), Some(&plan.frame)))
        .or(plans.first())
        .cloned()
}

/// (300C,0060) Referenced Structure Set Sequence.
const REFERENCED_STRUCTURE_SET: u32 = 0x300C_0060;
/// (0008,1155) Referenced SOP Instance UID.
const REFERENCED_SOP: u32 = 0x0008_1155;

/// The frame-of-reference check of what is shown on a series of Frame of
/// Reference UID `series`: its structure set, dose and plan, each when
/// there is one.
pub fn frame_check(
    series: Option<&str>,
    structures: Option<&StructureShown>,
    dose: Option<&DoseShown>,
    plan: Option<&PlanShown>,
) -> ReferenceCheck {
    let mut objects = Vec::new();
    if let Some(shown) = structures {
        objects.push((Shown::Structures, shown.frame.as_deref()));
    }
    if let Some(shown) = dose {
        objects.push((Shown::Dose, shown.frame.as_deref()));
    }
    if let Some(shown) = plan {
        objects.push((Shown::Plan, Some(shown.frame.as_str())));
    }
    ReferenceCheck::of(series, &objects)
}

/// Where the shown dose's pixels are.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DosePixels {
    /// None asked for.
    Idle,
    /// Loading the file's.
    Loading(FileId),
    /// The file's decoded frames.
    Loaded(FileId, Vec<Frame>),
    /// The file's could not be decoded, and why.
    Failed(FileId, String),
}

/// How often the Graphics tab did its costly work, since it was made: what
/// the pilot gate's measurements (SE-74) and the tests of its speed fixes
/// count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphicsCounts {
    /// Times the 2D views were drawn by the renderer with every reformat of
    /// its plane as it is now: a redraw that left one behind its plane, as
    /// a drag does while the frame gate is shut, is no new frame.
    pub frames: u64,
    /// Reformats resampled.
    pub resamples: u64,
    /// Times an RT Structure Set's Contour Data was read for the views.
    pub contour_reads: u64,
    /// Isodose lines traced, one level on one view's plane each.
    pub isoline_traces: u64,
}

/// A clock in ms from a fixed start, for the [`FrameGate`].
pub type FrameClock = Rc<dyn Fn() -> f64>;

/// The app's [`FrameClock`]: ms since the first time it was read, on the
/// desktop; the browser's time in ms, in the web build.
fn default_clock() -> FrameClock {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let start = std::time::Instant::now();
        Rc::new(move || start.elapsed().as_secs_f64() * 1000.0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        Rc::new(js_sys::Date::now)
    }
}

/// The Graphics tab's state: the series the select lists and the one
/// chosen, its pixels, and the renderer once it has started.
pub struct GraphicsState {
    /// How often it did its costly work.
    counts: GraphicsCounts,
    /// The clock the reformats' [`FrameGate`] reads.
    clock: FrameClock,
    /// Draws the views again once the gate opens, when a drag left a
    /// reformat behind its plane and no more input comes.
    frame_timer: slint::Timer,
    /// How long until the gate opens, in ms, when the last draw left a
    /// reformat behind its plane.
    frame_wait: Option<f64>,
    /// The image series listed, in order.
    series: Vec<SeriesKey>,
    /// Their labels, the select's model.
    labels: Rc<VecModel<SharedString>>,
    /// The series chosen in the select, if any.
    chosen: Option<SeriesKey>,
    /// The chosen series' pixels.
    pixels: PixelState,
    /// What the headers of the series said when its latest load started,
    /// and the load's generation: the native view is made from it once the
    /// pixels arrive. Kept once the load ends, loaded or failed, so an edit
    /// to Rows, Columns or the slices' count is seen whatever the load's
    /// state.
    loading_info: Option<(u64, SeriesInfo)>,
    /// What the loaded series' headers say, the whole series.
    loaded_info: Option<SeriesInfo>,
    /// The native view of each stack of the loaded series: one, or one per
    /// orientation (11.25).
    natives: Vec<NativeView>,
    /// The stack shown.
    stack: usize,
    /// The generation of the latest load asked for.
    generation: u64,
    /// The same, shared with the desktop's load thread, which stops between
    /// files once a later load replaces it.
    latest: Arc<AtomicU64>,
    /// A draw was asked for while one was under way, in the web build.
    #[cfg(target_arch = "wasm32")]
    redraw_pending: bool,
    /// What loads on other threads sent back.
    arrived: PixelEvents,
    /// Whether the renderer has been started.
    started: bool,
    /// The renderer, once it started and rendered.
    renderer: Option<Renderer>,
    /// How the renderer starts, on the desktop.
    #[cfg(not(target_arch = "wasm32"))]
    start: StartRenderer,
    /// The shortcut card.
    card: ShortcutCard,
    /// How many times a context menu was asked for: the viewports open
    /// theirs when it rises.
    menu_serial: i32,
    /// The structures of the RT Structure Set shown on the chosen series,
    /// as its file is now, with their contours; none without one.
    structures: Vec<StructureContours>,
    /// The Structures section: each structure shown or hidden, its draw
    /// style, and whether overlays may be drawn on the series.
    overlays: StructureOverlays,
    /// The Structures section's rows, the window's model.
    structure_rows: Rc<VecModel<StructureLayerRow>>,
    /// The RT Dose shown on the chosen series, as its file is now; none
    /// without one.
    dose: Option<DoseShown>,
    /// Its pixels, loaded once for the file and kept while it is shown.
    dose_pixels: DosePixels,
    /// Its values in patient space, once its pixels are loaded.
    dose_volume: Option<DoseVolume>,
    /// Raised each time the dose's values change, so the views' resampled
    /// planes are made again.
    dose_serial: u64,
    /// The Dose section: the units toggle, isodose lines and wash, and the
    /// levels.
    dose_overlays: DoseOverlays,
    /// The Dose section's level rows, the window's model.
    dose_rows: Rc<VecModel<DoseLevelRow>>,
    /// *Edit levels…*, while open: its text and its error.
    dose_edit: Option<(String, String)>,
    /// The frame-of-reference check of what is shown on the chosen series
    /// (11.15), and whether the series is a CBCT, as its box names it.
    check: ReferenceCheck,
    cbct: bool,
    /// Where the shown structure set's structures and contours are in its
    /// tag tree (11.14).
    links: StructureLinks,
    /// What is selected in the views, if anything (11.14).
    selected: Option<Selected>,
    /// Raised when a click in a view changed the selection, until the
    /// session takes it to show the selection in the tag tree.
    clicked: bool,
    /// The Linked tags panel: the file its rows are of, each row's path in
    /// it, the rows, and why the last edit in it was not made.
    linked_file: Option<FileId>,
    linked_paths: Vec<NodePath>,
    linked_rows: Rc<VecModel<LinkedTagRow>>,
    linked_error: String,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self::new()
    }
}

impl GraphicsState {
    /// No series and no renderer.
    pub fn new() -> Self {
        GraphicsState {
            counts: GraphicsCounts::default(),
            clock: default_clock(),
            frame_timer: slint::Timer::default(),
            frame_wait: None,
            series: Vec::new(),
            labels: Rc::new(VecModel::default()),
            chosen: None,
            pixels: PixelState::Idle,
            loading_info: None,
            loaded_info: None,
            natives: Vec::new(),
            stack: 0,
            generation: 0,
            latest: Arc::new(AtomicU64::new(0)),
            #[cfg(target_arch = "wasm32")]
            redraw_pending: false,
            arrived: Arc::new(Mutex::new(Vec::new())),
            started: false,
            renderer: None,
            #[cfg(not(target_arch = "wasm32"))]
            start: default_start(),
            card: ShortcutCard::new(),
            menu_serial: 0,
            structures: Vec::new(),
            overlays: StructureOverlays::new(),
            structure_rows: Rc::new(VecModel::default()),
            dose: None,
            dose_pixels: DosePixels::Idle,
            dose_volume: None,
            dose_serial: 0,
            dose_overlays: DoseOverlays::new(),
            dose_rows: Rc::new(VecModel::default()),
            dose_edit: None,
            check: ReferenceCheck::NoObjects,
            cbct: false,
            links: StructureLinks::default(),
            selected: None,
            clicked: false,
            linked_file: None,
            linked_paths: Vec::new(),
            linked_rows: Rc::new(VecModel::default()),
            linked_error: String::new(),
        }
    }

    /// How often it did its costly work, since it was made.
    pub fn counts(&self) -> GraphicsCounts {
        self.counts
    }

    /// Reads `clock` for the reformats' [`FrameGate`] from now on, in place
    /// of the app's: for tests that must say when a frame has passed.
    pub fn set_clock(&mut self, clock: FrameClock) {
        self.clock = clock;
    }

    /// Takes `check`, the frame-of-reference check of what is shown on the
    /// chosen series, which `cbct` says is a CBCT. A selection of an
    /// object that does not share the series' frame is cleared: it is not
    /// drawn to be selected. Gives whether anything changed.
    pub fn set_check(&mut self, check: ReferenceCheck, cbct: bool) -> bool {
        let changed = self.check != check || self.cbct != cbct;
        self.check = check;
        self.cbct = cbct;
        self.drop_unselectable() || changed
    }

    /// The frame-of-reference check of what is shown on the chosen series.
    pub fn check(&self) -> &ReferenceCheck {
        &self.check
    }

    /// The Layers panel's frame-of-reference text under the select.
    pub fn frame_text(&self) -> String {
        self.check.layers_text(self.cbct)
    }

    /// Whether the views are dimmed: a series loaded, an RT object shown
    /// on it of another Frame of Reference, and no structure set or dose
    /// that shares its frame left to draw.
    pub fn dimmed(&self) -> bool {
        self.check.is_mismatch()
            && self.native().is_some()
            && !self.overlays.enabled()
            && !self.dose_overlays.enabled()
    }

    /// What is selected in the views, if anything.
    pub fn selected(&self) -> Option<&Selected> {
        self.selected.as_ref()
    }

    /// Selects `selected` in the views, or nothing. Only what can be drawn
    /// on the series can be: a structure or contour of the structure set
    /// shown, which its file still holds, or the dose shown, each only
    /// while it shares the series' Frame of Reference. Anything else
    /// selects nothing. Gives whether the selection changed.
    pub fn select(&mut self, selected: Option<Selected>) -> bool {
        let selected = selected.filter(|selected| self.can_select(selected));
        let changed = self.selected != selected;
        self.selected = selected;
        changed
    }

    /// Whether `selected` can be selected now: see [`GraphicsState::select`].
    fn can_select(&self, selected: &Selected) -> bool {
        match selected {
            Selected::Dose => self.dose_overlays.enabled() && self.check.draws(Shown::Dose),
            Selected::Structure { .. } | Selected::Contour { .. } => {
                self.overlays.enabled()
                    && self.check.draws(Shown::Structures)
                    && self.links.row_of(selected).is_some()
            }
        }
    }

    /// Takes whether a click in a view changed the selection since last
    /// asked.
    pub fn take_clicked(&mut self) -> bool {
        std::mem::take(&mut self.clicked)
    }

    /// The file and the tag-tree row of the selection: its structure set's
    /// Structure Set ROI or Contour Sequence item, or its dose's Dose Units.
    pub fn selected_row(&self, workspace: &Workspace) -> Option<(FileId, NodePath)> {
        match self.selected.as_ref()? {
            Selected::Dose => {
                let file = self.dose_overlays.file()?;
                Some((file, dose_row(&workspace.get(file)?.file)?))
            }
            selected => Some((self.overlays.set()?, self.links.row_of(selected)?)),
        }
    }

    /// What selecting row `node` of `file` in the tag tree selects in the
    /// views: a structure or contour of the structure set shown, or the
    /// dose shown when it is the dose's file; nothing for any other row.
    pub fn selected_by(&self, file: FileId, node: Option<&NodePath>) -> Option<Selected> {
        if self.dose_overlays.file() == Some(file) {
            return node.map(|_| Selected::Dose);
        }
        if self.overlays.set() == Some(file) {
            return self.links.selected_by(node?);
        }
        None
    }

    /// The Linked tags panel's rows, for the window's life.
    pub fn linked_rows_model(&self) -> ModelRc<LinkedTagRow> {
        ModelRc::from(self.linked_rows.clone())
    }

    /// Lists the Linked tags panel's rows for the selection again, from
    /// `workspace` as it is now, pending edits included.
    pub fn refresh_linked(&mut self, workspace: &Workspace) {
        let listed = match &self.selected {
            None => None,
            Some(Selected::Dose) => self
                .dose_overlays
                .file()
                .and_then(|file| Some((file, dose_listed(&workspace.get(file)?.file)))),
            Some(selected) => self.overlays.set().and_then(|file| {
                Some((
                    file,
                    self.links.listed(&workspace.get(file)?.file, selected),
                ))
            }),
        };
        let linked = self.selected.as_ref().map_or(0, Selected::linked_tag);
        let (file, paths, rows) = match listed {
            Some((file, paths)) => {
                let (paths, rows) = linked_tag_rows(workspace, file, &paths, linked)
                    .into_iter()
                    .unzip();
                (Some(file), paths, rows)
            }
            None => (None, Vec::new(), Vec::new()),
        };
        if file != self.linked_file {
            self.linked_error.clear();
        }
        self.linked_file = file;
        self.linked_paths = paths;
        let model = &self.linked_rows;
        if model.row_count() == rows.len() {
            for (index, row) in rows.into_iter().enumerate() {
                if model.row_data(index).as_ref() != Some(&row) {
                    model.set_row_data(index, row);
                }
            }
        } else {
            model.set_vec(rows);
        }
    }

    /// The file and the path of the Linked tags panel's row `index`.
    pub fn linked_row(&self, index: usize) -> Option<(FileId, NodePath)> {
        Some((self.linked_file?, self.linked_paths.get(index)?.clone()))
    }

    /// Says why the last edit in the Linked tags panel was not made; empty
    /// once one is.
    pub fn set_linked_error(&mut self, error: String) {
        self.linked_error = error;
    }

    /// The Linked tags panel as it should show now: see [`LinkedTags`]'s
    /// fields in `graphics-view.slint`.
    pub fn linked(&self) -> LinkedTags {
        let Some(selected) = &self.selected else {
            let linkable = (self.overlays.enabled() && self.check.draws(Shown::Structures))
                || (self.dose_overlays.enabled() && self.check.draws(Shown::Dose));
            return LinkedTags {
                shown: false,
                empty_text: if linkable { HINT_TEXT } else { IMAGE_ONLY_TEXT }.into(),
                ..LinkedTags::default()
            };
        };
        let (name, slice) = match selected {
            Selected::Dose => (None, None),
            Selected::Structure { roi_number } => (self.links.name(roi_number), None),
            Selected::Contour { roi_number, item } => (
                self.links.name(roi_number),
                self.native().and_then(|native| {
                    let structure = self
                        .structures
                        .iter()
                        .find(|s| s.roi_number == *roi_number)?;
                    let at = structure.items.iter().position(|i| i == item)?;
                    native.slice_of(&structure.contours[at])
                }),
            ),
        };
        LinkedTags {
            shown: true,
            selection: selection_text(selected, name, slice).into(),
            path: self.links.path_text(selected).into(),
            empty_text: SharedString::new(),
            error: self.linked_error.clone().into(),
        }
    }

    /// Shows `shown` on the chosen series: the RT Dose file, its grid as
    /// the file is now, its plan's prescription and whether it shares the
    /// series' Frame of Reference; or, with `None`, no dose. The same file
    /// keeps the Dose section's choices and its loaded pixels. Gives
    /// whether what the views draw changed, and the dose file whose pixels
    /// to load, if they are not loaded or loading.
    pub fn set_dose(&mut self, shown: Option<DoseShown>) -> (bool, Option<FileId>) {
        let before = (self.dose_overlays.clone(), self.dose_serial);
        let Some(shown) = shown else {
            self.dose = None;
            self.dose_pixels = DosePixels::Idle;
            self.dose_edit = None;
            if self.dose_volume.take().is_some() {
                self.dose_serial += 1;
            }
            self.dose_overlays.clear();
            let selection_gone = self.drop_unselectable();
            return (
                before != (self.dose_overlays.clone(), self.dose_serial) || selection_gone,
                None,
            );
        };
        let file = shown.file;
        let pixels_of = match &self.dose_pixels {
            DosePixels::Idle => None,
            DosePixels::Loading(of) | DosePixels::Loaded(of, _) | DosePixels::Failed(of, _) => {
                Some(*of)
            }
        };
        if pixels_of != Some(file) {
            self.dose_pixels = DosePixels::Idle;
            self.dose_edit = None;
        }
        let rebuild = self.dose.as_ref().map(|d| (d.file, &d.header))
            != Some((file, &shown.header))
            || (self.dose_volume.is_none() && matches!(self.dose_pixels, DosePixels::Loaded(..)));
        let load = (shown.header.is_some() && self.dose_pixels == DosePixels::Idle).then(|| {
            self.dose_pixels = DosePixels::Loading(file);
            file
        });
        self.dose = Some(shown);
        self.update_dose(rebuild);
        let selection_gone = self.drop_unselectable();
        (
            before != (self.dose_overlays.clone(), self.dose_serial) || selection_gone,
            load,
        )
    }

    /// Makes the dose's volume again from its grid and pixels when
    /// `rebuild`, and shows it in the Dose section with its reference.
    fn update_dose(&mut self, rebuild: bool) {
        let Some(shown) = &self.dose else {
            return;
        };
        if rebuild {
            self.dose_volume = match (&shown.header, &self.dose_pixels) {
                (Some(header), DosePixels::Loaded(file, frames)) if *file == shown.file => {
                    DoseVolume::new(header, frames)
                }
                _ => None,
            };
            self.dose_serial += 1;
        }
        let units = shown
            .header
            .as_ref()
            .map_or(DoseUnits::Absolute, |header| header.units);
        let max = self.dose_volume.as_ref().map_or(0.0, |volume| volume.max);
        let reference = reference_dose(units, shown.prescription, max);
        self.dose_overlays
            .show(shown.file, units, reference, shown.enabled);
    }

    /// The Dose section's state.
    pub fn dose_overlays(&self) -> &DoseOverlays {
        &self.dose_overlays
    }

    /// The dose shown, in patient space, once its pixels are loaded.
    pub fn dose_volume(&self) -> Option<&DoseVolume> {
        self.dose_volume.as_ref()
    }

    /// Whether the dose is drawn on the views now: loaded, on a series of
    /// its Frame of Reference, with isodose lines or the wash on.
    pub fn dose_shown(&self) -> bool {
        self.dose_volume.is_some() && self.dose_overlays.shown()
    }

    /// The dose at the cursor, the nearest grid point's then the
    /// trilinear, in the file's units: only while the dose is shown, the
    /// cursor is over a view's image of a stack, and that point is within
    /// the dose grid and not in a missing-slice band.
    pub fn dose_at_cursor(&self) -> Option<(f64, f64)> {
        if !self.dose_shown() {
            return None;
        }
        let native = self.native()?;
        native.viewer.stack()?;
        let (_, point) = native.viewer.cursor_point()?;
        if native.in_gap(point) {
            return None;
        }
        let volume = self.dose_volume.as_ref()?;
        Some((volume.nearest_at(point)?, volume.value_at(point)?))
    }

    /// The Dose section's level rows, for the window's life.
    pub fn dose_rows_model(&self) -> ModelRc<DoseLevelRow> {
        ModelRc::from(self.dose_rows.clone())
    }

    /// The Dose section's level rows as they should show now: each level's
    /// label in the toggle's unit, its colour and its checkbox.
    pub fn dose_rows(&self) -> Vec<DoseLevelRow> {
        let overlays = &self.dose_overlays;
        if overlays.file().is_none() {
            return Vec::new();
        }
        overlays
            .levels()
            .iter()
            .map(|level| {
                let [r, g, b] = level.colour;
                DoseLevelRow {
                    label: level_label(level.percent, overlays.unit(), overlays.reference()).into(),
                    color: slint::Color::from_rgb_u8(r, g, b),
                    visible: level.visible,
                }
            })
            .collect()
    }

    /// The Dose section as it should show now: see [`DoseSection`]'s
    /// fields in `graphics-view.slint`.
    pub fn dose_section(&self) -> DoseSection {
        let overlays = &self.dose_overlays;
        let unit = overlays.unit();
        let reference = overlays.reference();
        let note = match (&self.dose, &self.dose_pixels) {
            (None, _) => String::new(),
            (Some(dose), _) if dose.header.is_none() => {
                "This dose can't be drawn: its grid has no usable position, orientation, \
                 pixel spacing or frame offsets."
                    .to_owned()
            }
            (_, DosePixels::Failed(_, message)) => {
                format!("This dose's pixels can't be shown: {message}")
            }
            (_, DosePixels::Loading(_)) => "Loading dose\u{2026}".to_owned(),
            _ if self.dose_volume.is_none() => {
                "This dose can't be drawn: its pixels don't match its grid.".to_owned()
            }
            _ => note_line(
                unit,
                reference,
                self.dose_at_cursor().map(|(_, interpolated)| interpolated),
            ),
        };
        let (editing, edit_text, edit_error) = match &self.dose_edit {
            Some((text, error)) => (true, text.clone(), error.clone()),
            None => (false, String::new(), String::new()),
        };
        DoseSection {
            present: overlays.file().is_some(),
            enabled: overlays.enabled() && self.dose_volume.is_some(),
            percent: unit == Unit::Percent,
            percent_allowed: overlays.percent_allowed(),
            gy_allowed: overlays.gy_allowed(),
            isodose: overlays.isodose(),
            wash: overlays.wash(),
            note: note.into(),
            shown: self.dose_shown(),
            scale_top: scale_top_label(overlays.levels(), unit, reference).into(),
            editing,
            edit_text: edit_text.into(),
            edit_error: edit_error.into(),
        }
    }

    /// Shows `shown` on the chosen series: the RT Structure Set file, its
    /// structures as the file is now, and whether it shares the series'
    /// Frame of Reference; or, with `None`, no structure set. The same
    /// file keeps each structure's choices. Gives whether what the views
    /// draw changed.
    pub fn set_structures(&mut self, shown: Option<StructureShown>) -> bool {
        let overlays_before = self.overlays.clone();
        // Moved out, not cloned: the new contours are compared with the old.
        let structures_before = std::mem::take(&mut self.structures);
        match shown {
            Some(shown) => {
                self.counts.contour_reads += 1;
                let numbers: Vec<String> = shown
                    .structures
                    .iter()
                    .map(|structure| structure.roi_number.clone())
                    .collect();
                self.overlays.show(shown.file, &numbers, shown.enabled);
                self.structures = shown.structures;
                self.links = shown.links;
            }
            None => {
                self.overlays.clear();
                self.links = StructureLinks::default();
            }
        }
        let selection_gone = self.drop_unselectable();
        overlays_before != self.overlays || structures_before != self.structures || selection_gone
    }

    /// Shows the structure set already shown again, `enabled` or not, and
    /// keeps its contours as they were read: for a refresh after an edit
    /// to neither it nor the chosen series. Gives whether what the views
    /// draw changed.
    pub fn keep_structures(&mut self, enabled: bool) -> bool {
        let Some(file) = self.overlays.set() else {
            return false;
        };
        let before = self.overlays.clone();
        let numbers: Vec<String> = self
            .structures
            .iter()
            .map(|structure| structure.roi_number.clone())
            .collect();
        self.overlays.show(file, &numbers, enabled);
        let selection_gone = self.drop_unselectable();
        before != self.overlays || selection_gone
    }

    /// Drops a selection that can no longer be made: its structure or
    /// contour gone from the structure set shown, or no longer drawn.
    /// Gives whether it was dropped.
    fn drop_unselectable(&mut self) -> bool {
        let gone = self
            .selected
            .as_ref()
            .is_some_and(|selected| !self.can_select(selected));
        if gone {
            self.selected = None;
        }
        gone
    }

    /// The structures of the structure set shown, as its file is now.
    pub fn structures(&self) -> &[StructureContours] {
        &self.structures
    }

    /// The Structures section's state.
    pub fn overlays(&self) -> &StructureOverlays {
        &self.overlays
    }

    /// The Structures section's rows, for the window's life.
    pub fn structure_rows_model(&self) -> ModelRc<StructureLayerRow> {
        ModelRc::from(self.structure_rows.clone())
    }

    /// The Structures section's rows as they should show now: each
    /// structure's name, colour, checkbox and style.
    pub fn structure_rows(&self) -> Vec<StructureLayerRow> {
        self.structures
            .iter()
            .enumerate()
            .map(|(index, structure)| {
                let [r, g, b] = structure.color.unwrap_or_default();
                StructureLayerRow {
                    name: structure
                        .name
                        .clone()
                        .unwrap_or_else(|| crate::structure_view::NO_NAME.to_owned())
                        .into(),
                    has_color: structure.color.is_some(),
                    color: slint::Color::from_rgb_u8(r, g, b),
                    visible: self.overlays.visible(index),
                    style: self.overlays.style(index).label().into(),
                }
            })
            .collect()
    }

    /// The shortcut card.
    pub fn card(&self) -> &ShortcutCard {
        &self.card
    }

    /// Reads the loaded series' headers again as `info`, after an edit,
    /// keeping its pixels, slice, zoom and pan: its title, unit, chips and
    /// values follow the headers as they are now (a corrected Patient's
    /// Weight gives SUVbw at once). Gives whether anything changed.
    ///
    /// The window stays as the user left it, unless it was Auto or *From
    /// file* and the unit changed: those values were in the old unit, so
    /// the window goes back to the series' default in the new one. A preset
    /// or a window set by hand is kept. Headers that change the stacks or
    /// the slices' places make the native views again, keeping the stack
    /// shown where it still is. Headers that change the pixels' size (Rows,
    /// Columns) or the slices' count leave the pixels decoded with the old
    /// ones meaningless: those are dropped and loaded again
    /// ([`Refreshed::Reload`]), whether the last load is loaded, still
    /// under way (it is replaced) or failed (it is tried again).
    pub fn refresh_info(&mut self, info: SeriesInfo) -> Refreshed {
        let resized = self.loading_info.as_ref().is_some_and(|(_, old)| {
            (old.rows, old.columns, old.slices.len())
                != (info.rows, info.columns, info.slices.len())
        });
        if resized {
            return self
                .reload()
                .map_or(Refreshed::Unchanged, Refreshed::Reload);
        }
        let PixelState::Loaded(pixels) = &self.pixels else {
            return Refreshed::Unchanged;
        };
        if self.natives.is_empty() || self.loaded_info.as_ref() == Some(&info) {
            return Refreshed::Unchanged;
        }
        let stacks = if info.slices.is_empty() || info.rows == 0 || info.columns == 0 {
            Vec::new()
        } else {
            info.stacks()
        };
        let same_shape = stacks.len() == self.natives.len()
            && stacks.iter().zip(&self.natives).all(|(new, old)| {
                new.slices.len() == old.info.slices.len()
                    && (new.rows, new.columns) == (old.info.rows, old.info.columns)
                    && StackFrame::of_series(new).as_ref() == old.viewer.stack()
            });
        if !same_shape {
            self.natives = natives_of(&info, pixels);
            self.stack = self.stack.min(self.natives.len().saturating_sub(1));
            self.loaded_info = (!self.natives.is_empty()).then_some(info);
            return Refreshed::Changed;
        }
        let orientations = info.orientations_chip();
        for (native, stack) in self.natives.iter_mut().zip(stacks) {
            let unit = stack.display_unit();
            let default = NativeView::default_window(&stack, &unit, pixels);
            if unit != native.unit
                && matches!(
                    native.viewer.window.choice,
                    WindowChoice::Auto | WindowChoice::FromFile
                )
            {
                native.viewer.window = default;
            } else {
                native.viewer.window.file = default.file;
            }
            // The cached reformats hold values rescaled by the old headers
            // (a slice's Rescale Slope or Intercept) or in the old unit.
            if unit != native.unit || native.info != stack {
                native.reformats = Default::default();
            }
            native.geometry = stack.geometry_chips();
            native.gaps = stack.gaps();
            native.orientations = orientations.clone();
            native.info = stack;
            native.unit = unit;
        }
        self.loaded_info = Some(info);
        Refreshed::Changed
    }

    /// Drops the chosen series' pixels and gives the load that decodes them
    /// again, as the headers are now; `None` with no series chosen.
    fn reload(&mut self) -> Option<PixelRequest> {
        let key = self.chosen.clone()?;
        self.new_generation();
        self.pixels = PixelState::Loading { done: 0, total: 0 };
        Some(PixelRequest {
            key,
            generation: self.generation,
        })
    }

    /// Starts the renderer with `start` from now on, in place of
    /// [`start_renderer`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_start(&mut self, start: StartRenderer) {
        self.start = start;
    }

    /// The select's model, for the window's life.
    pub fn labels_model(&self) -> ModelRc<SharedString> {
        ModelRc::from(self.labels.clone())
    }

    /// Lists the image series of `tree` again, and gives the index of the
    /// series chosen, which stays chosen while it exists. With none chosen,
    /// the first is shown in the select; it is chosen only when the user
    /// chooses it.
    pub fn set_series(&mut self, tree: &PatientTree) -> usize {
        let series = image_series(tree);
        self.labels.set_vec(
            series
                .iter()
                .map(|(_, label)| SharedString::from(label.as_str()))
                .collect::<Vec<_>>(),
        );
        self.series = series.into_iter().map(|(key, _)| key).collect();
        if let Some(chosen) = &self.chosen
            && !self.series.contains(chosen)
        {
            self.chosen = None;
            self.drop_pixels();
        }
        self.chosen_index().unwrap_or(0)
    }

    /// The user chose the series at `index` in the select: gives the load
    /// of its pixels to start, unless they are loaded or loading already.
    /// Any other load's result is dropped from now on.
    pub fn choose(&mut self, index: usize) -> Option<PixelRequest> {
        let key = self.series.get(index)?.clone();
        let same = self.chosen.as_ref() == Some(&key);
        if same
            && matches!(
                self.pixels,
                PixelState::Loading { .. } | PixelState::Loaded(_)
            )
        {
            return None;
        }
        self.chosen = Some(key.clone());
        self.new_generation();
        self.pixels = PixelState::Loading { done: 0, total: 0 };
        Some(PixelRequest {
            key,
            generation: self.generation,
        })
    }

    /// Forgets the pixels shown, and any load under way.
    fn drop_pixels(&mut self) {
        self.new_generation();
        self.pixels = PixelState::Idle;
    }

    /// Starts a new generation: every load before it is replaced, and the
    /// native view goes with its pixels.
    fn new_generation(&mut self) {
        self.generation += 1;
        self.latest.store(self.generation, Ordering::Relaxed);
        self.loading_info = None;
        self.loaded_info = None;
        self.natives = Vec::new();
        self.stack = 0;
    }

    /// The headers of the series load `generation` reads, for its native
    /// view.
    pub fn set_loading_info(&mut self, generation: u64, info: SeriesInfo) {
        if self.current(generation) {
            self.loading_info = Some((generation, info));
        }
    }

    /// Whether load `generation` is still the latest: what the desktop's
    /// load thread asks before each file.
    pub fn still_wanted(&self) -> impl Fn(u64) -> bool + Send + Sync + 'static {
        let latest = self.latest.clone();
        move |generation| latest.load(Ordering::Relaxed) == generation
    }

    /// The native view of the stack shown of the loaded series, if any.
    pub fn native(&self) -> Option<&NativeView> {
        self.natives.get(self.stack)
    }

    /// The same, to change.
    fn native_mut(&mut self) -> Option<&mut NativeView> {
        self.natives.get_mut(self.stack)
    }

    /// The stacks of the loaded series, as the Stack select lists them
    /// (*Axial (60)*), and the one shown.
    pub fn stacks(&self) -> (Vec<String>, usize) {
        let labels = self
            .natives
            .iter()
            .map(|native| stack_label(native.info.plane, native.info.slices.len()))
            .collect();
        (labels, self.stack)
    }

    /// Shows stack `index` of the loaded series. Gives whether it changed.
    pub fn choose_stack(&mut self, index: usize) -> bool {
        if index >= self.natives.len() || index == self.stack {
            return false;
        }
        self.stack = index;
        true
    }

    /// Whether `generation` is the latest load's.
    fn current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    /// Takes `event` from load `generation`, unless a later load replaced
    /// it. Gives whether it was taken.
    pub fn take(&mut self, event: PixelEvent) -> bool {
        match event {
            PixelEvent::Progress {
                generation,
                done,
                total,
            } => {
                if !self.current(generation) || !matches!(self.pixels, PixelState::Loading { .. }) {
                    return false;
                }
                self.pixels = PixelState::Loading { done, total };
            }
            PixelEvent::Done { generation, result } => {
                if !self.current(generation) {
                    return false;
                }
                self.pixels = match result {
                    Ok(pixels) => {
                        match &self.loading_info {
                            Some((made, info)) if *made == generation => {
                                self.natives = natives_of(info, &pixels);
                                self.stack = 0;
                                self.loaded_info = (!self.natives.is_empty()).then(|| info.clone());
                            }
                            _ => self.natives = Vec::new(),
                        }
                        PixelState::Loaded(pixels)
                    }
                    Err(message) => PixelState::Failed(message),
                };
            }
            PixelEvent::Dose { file, result } => {
                if self.dose_pixels != DosePixels::Loading(file) {
                    return false;
                }
                self.dose_pixels = match result {
                    Ok(frames) => DosePixels::Loaded(file, frames),
                    Err(message) => DosePixels::Failed(file, message),
                };
                self.update_dose(true);
            }
        }
        true
    }

    /// The chosen series' pixels.
    pub fn pixels(&self) -> &PixelState {
        &self.pixels
    }

    /// What the window shows of the load: whether it is loading, how far
    /// (0 to 1), the viewports' text, and the Layers panel's message.
    pub fn load_view(&self) -> (bool, f32, String, String) {
        match &self.pixels {
            PixelState::Loading { done, total } => (
                true,
                if *total == 0 {
                    0.0
                } else {
                    *done as f32 / *total as f32
                },
                progress_text(*done, *total),
                String::new(),
            ),
            PixelState::Failed(message) => (false, 0.0, String::new(), message.clone()),
            PixelState::Idle | PixelState::Loaded(_) => (false, 0.0, String::new(), String::new()),
        }
    }

    /// The events loads on other threads send to.
    pub fn events(&self) -> PixelEvents {
        self.arrived.clone()
    }

    /// The series chosen, if any.
    pub fn chosen(&self) -> Option<&SeriesKey> {
        self.chosen.as_ref()
    }

    fn chosen_index(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.series.iter().position(|key| key == chosen)
    }

    /// The renderer, once it has started and rendered.
    pub fn renderer(&self) -> Option<&Renderer> {
        self.renderer.as_ref()
    }
}

/// View › Graphics, Ctrl+2: shows the Graphics tab, starting the renderer
/// the first time.
pub(crate) fn open(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    window.set_main_view(MainView::Graphics);
    if state.borrow().started {
        return;
    }
    state.borrow_mut().started = true;
    start(state, window);
}

/// Shows `state`'s load in `window`: the viewports' progress and the
/// Layers panel's message.
pub(crate) fn show_load(state: &GraphicsState, window: &AppWindow) {
    let (loading, progress, text, message) = state.load_view();
    window.set_graphics_loading(loading);
    window.set_graphics_progress(progress);
    window.set_graphics_progress_text(text.into());
    window.set_graphics_message(message.into());
}

/// How a load runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadMode {
    /// On a thread of its own; events arrive through
    /// `graphics-pixels-arrived`.
    Background,
    /// Here, before returning: the unit tests. In the web build, a file at
    /// a time between the browser's events.
    Inline,
}

/// Starts `request`, loading the files `ids` of `workspace` through
/// `files`, as `mode` says.
pub(crate) fn start_load(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    request: PixelRequest,
    workspace: &Workspace,
    ids: &[sigiledit_model::FileId],
    files: Arc<dyn FileSource>,
    mode: LoadMode,
) {
    let load = SeriesLoad::new(workspace, ids);
    let generation = request.generation;
    state
        .borrow_mut()
        .set_loading_info(generation, SeriesInfo::read(workspace, ids));
    state.borrow_mut().take(PixelEvent::Progress {
        generation,
        done: 0,
        total: load.total_frames(),
    });
    show_load(&state.borrow(), window);
    show_native(&state.borrow(), window);
    window.set_graphics_image(Image::default());
    match mode {
        #[cfg(not(target_arch = "wasm32"))]
        LoadMode::Background => {
            use slint::ComponentHandle;
            let events = state.borrow().events();
            let wanted = state.borrow().still_wanted();
            let weak = window.as_weak();
            std::thread::spawn(move || {
                let send = |event: PixelEvent| {
                    events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
                    let weak = weak.clone();
                    let _ = weak.upgrade_in_event_loop(|w| w.invoke_graphics_pixels_arrived());
                };
                run_load(load, &*files, generation, &wanted, &send);
            });
        }
        #[cfg(target_arch = "wasm32")]
        LoadMode::Background => load_in_steps(state, window, load, files, generation),
        #[cfg(target_arch = "wasm32")]
        LoadMode::Inline => load_in_steps(state, window, load, files, generation),
        #[cfg(not(target_arch = "wasm32"))]
        LoadMode::Inline => {
            let events = state.borrow().events();
            let result = load.run(&*files, &mut |done, total| {
                events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(PixelEvent::Progress {
                        generation,
                        done,
                        total,
                    });
            });
            events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(PixelEvent::Done {
                    generation,
                    result: result.map_err(|error| error.to_string()),
                });
            take_arrived(state, window);
        }
    }
}

/// Runs `load` of load `generation` to its end, sending its progress (at
/// most a hundred updates) and its result through `send`; or, once
/// `wanted` says a later load replaced it, stops before the next file and
/// sends nothing more.
#[cfg(not(target_arch = "wasm32"))]
fn run_load(
    load: SeriesLoad,
    files: &dyn FileSource,
    generation: u64,
    wanted: &dyn Fn(u64) -> bool,
    send: &dyn Fn(PixelEvent),
) {
    let mut shown = 0;
    let result = load.run_while(
        files,
        &mut |done, total| {
            let step = (total / 100).max(1);
            if done >= shown + step || done == total {
                shown = done;
                send(PixelEvent::Progress {
                    generation,
                    done,
                    total,
                });
            }
        },
        &|| wanted(generation),
    );
    let result = match result {
        Ok(Some(pixels)) => Ok(pixels),
        Ok(None) => return,
        Err(error) => Err(error.to_string()),
    };
    send(PixelEvent::Done { generation, result });
}

/// The web build's load: one file per turn of the browser's event loop,
/// so the page stays responsive and the progress shows.
#[cfg(target_arch = "wasm32")]
fn load_in_steps(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    mut load: SeriesLoad,
    files: Arc<dyn FileSource>,
    generation: u64,
) {
    use slint::ComponentHandle;

    let state = state.clone();
    let weak = window.as_weak();
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            if !state.borrow().current(generation) {
                return;
            }
            let events = state.borrow().events();
            let step = load.step(&*files, &mut |done, total| {
                events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(PixelEvent::Progress {
                        generation,
                        done,
                        total,
                    });
            });
            let done = match step {
                Ok(None) => None,
                Ok(Some(pixels)) => Some(Ok(pixels)),
                Err(error) => Some(Err(error.to_string())),
            };
            if let Some(result) = done {
                events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(PixelEvent::Done { generation, result });
            }
            let Some(window) = weak.upgrade() else {
                return;
            };
            take_arrived(&state, &window);
            if !matches!(state.borrow().pixels(), PixelState::Loading { .. }) {
                return;
            }
            yield_to_browser().await;
        }
    });
}

/// Waits for the browser to run its other events, and to paint.
#[cfg(target_arch = "wasm32")]
async fn yield_to_browser() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 0);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Takes the events loads sent, shows where the latest stands, and once
/// it has loaded, draws its first frame.
pub(crate) fn take_arrived(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let events = std::mem::take(
        &mut *state
            .borrow()
            .arrived
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    );
    let mut finished = false;
    let mut dose = false;
    for event in events {
        let done = matches!(event, PixelEvent::Done { .. });
        let dose_done = matches!(event, PixelEvent::Dose { .. });
        if state.borrow_mut().take(event) {
            finished |= done;
            dose |= dose_done;
        }
    }
    show_load(&state.borrow(), window);
    if dose {
        show_dose(&state.borrow(), window);
    }
    if finished || dose {
        draw_views(state, window);
        show_native(&state.borrow(), window);
    }
}

/// Starts loading the pixels of the dose `file` of `workspace` through
/// `files`, as `mode` says: on the desktop's background, on a thread of
/// its own; inline, here, before returning; in the web build, here. Its
/// end arrives as [`PixelEvent::Dose`]. A dose is one file, so there is
/// nothing to stop between files; a later dose drops its result.
pub(crate) fn start_dose_load(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    file: FileId,
    workspace: &Workspace,
    files: Arc<dyn FileSource>,
    mode: LoadMode,
) {
    let load = SeriesLoad::new(workspace, &[file]);
    let events = state.borrow().events();
    let finish = move |result: Result<SeriesPixels, String>| PixelEvent::Dose {
        file,
        result: result.map(|pixels| pixels.frames().cloned().collect()),
    };
    match mode {
        #[cfg(not(target_arch = "wasm32"))]
        LoadMode::Background => {
            use slint::ComponentHandle;
            let weak = window.as_weak();
            std::thread::spawn(move || {
                let result = load.run(&*files, &mut |_, _| {});
                events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(finish(result.map_err(|error| error.to_string())));
                let _ = weak.upgrade_in_event_loop(|w| w.invoke_graphics_pixels_arrived());
            });
        }
        _ => {
            let result = load.run(&*files, &mut |_, _| {});
            events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(finish(result.map_err(|error| error.to_string())));
            take_arrived(state, window);
        }
    }
}

/// The native views of `info`'s series, whose pixels are `pixels`: one per
/// stack ([`SeriesInfo::stacks`]), none when it has no slice to show.
fn natives_of(info: &SeriesInfo, pixels: &SeriesPixels) -> Vec<NativeView> {
    if info.slices.is_empty() || info.rows == 0 || info.columns == 0 {
        return Vec::new();
    }
    let orientations = info.orientations_chip();
    info.stacks()
        .into_iter()
        .map(|stack| {
            let mut native = NativeView::new(stack, pixels);
            native.orientations = orientations.clone();
            native
        })
        .collect()
}

/// A reformat resampled for drawing: the plane's place along its normal it
/// was made at and its resolution, and the image.
#[derive(Clone, Debug)]
struct CachedReformat {
    /// The plane's distance along its normal, as bits, and whether it was
    /// resampled on the coarser grid of a drag.
    key: (u64, bool),
    /// Its grid.
    grid: Grid,
    /// Its values, in the display unit.
    image: SliceImage,
}

/// The native view of one stack of the loaded series: what its headers
/// say, the unit its values show in, its views, and its geometry's warnings.
#[derive(Clone, Debug)]
pub struct NativeView {
    /// What the stack's headers say of its slices.
    pub info: SeriesInfo,
    /// The unit its values show in.
    pub unit: DisplayUnit,
    /// The slice shown, the shared window/level, each view's zoom and pan,
    /// and with a stack, the crosshair.
    pub viewer: Viewer,
    /// The warning that the series has more than one orientation.
    pub orientations: Option<Chip>,
    /// The stack's geometry warnings.
    pub geometry: GeometryChips,
    /// The stack's missing-slice gaps.
    pub gaps: Vec<Gap>,
    /// The reformats last resampled, for views 1 and 2.
    reformats: [Option<CachedReformat>; 2],
    /// The dose last resampled to each view's plane.
    dose_planes: [Option<CachedDose>; VIEWS],
    /// Where each file of the series is in its pixels, made once for the
    /// series rather than once a resample.
    file_index: HashMap<FileId, usize>,
    /// Lets a drag resample the reformats at most once a frame.
    gate: FrameGate,
}

/// How a draw may resample the reformats: on the coarser grid of a drag,
/// and whether it may resample at all now (the [`FrameGate`] is open).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReformatPass {
    coarse: bool,
    may_resample: bool,
}

impl ReformatPass {
    /// At full resolution, whenever the plane moved.
    const FULL: ReformatPass = ReformatPass {
        coarse: false,
        may_resample: true,
    };
}

/// What a reformat drawn now is: resampled for this draw, taken from the
/// cache as it is, or taken from the cache though its plane has moved,
/// because the gate is shut until the next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reformatted {
    Resampled,
    Cached,
    Stale,
}

/// A dose resampled to a view's plane: the plane's place it was made at
/// with the dose's serial, the grid, and the values in the dose file's
/// units, [`BLANK`] outside the dose grid and in a missing-slice band; and
/// what was drawn from them, so a pan or zoom only moves it on screen (the
/// owner's decision on SE-72's review).
#[derive(Clone, Debug)]
struct CachedDose {
    /// The native slice's index, or a reformat's distance along its
    /// normal as bits; then the dose's serial, and whether it was made on
    /// the coarser grid of a drag.
    key: (u64, u64, bool),
    /// Its grid: the view's image's.
    grid: Grid,
    /// Its values.
    values: Vec<f32>,
    /// The isodose lines traced from them, in the view's mm, each at the
    /// dose in the file's units it was traced at, as bits: one entry for
    /// each level drawn, so a change of level, unit or reference traces
    /// only what it needs again.
    lines: Vec<(u64, Vec<Vec<ViewPoint>>)>,
    /// The colour wash's table of colours and the doses they run between,
    /// in the file's units, with what they were made for.
    wash: Option<(WashKey, WashTable)>,
}

/// A dose's colour wash's colours, and the doses in the file's units they
/// run between ([`Wash`]).
type WashTable = (Vec<[u8; 4]>, [f32; 2]);

/// What a dose's colour wash is made for: the reference dose that is 100%,
/// and the lowest and top levels shown, as bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WashKey {
    reference: u64,
    lowest: u64,
    top: u64,
}

impl CachedDose {
    /// The isodose lines at `at` (in the file's units), traced only the
    /// first time they are asked for; `traces` counts each tracing.
    fn lines_at(&mut self, at: f64, traces: &mut u64) -> &[Vec<ViewPoint>] {
        let key = at.to_bits();
        let index = match self.lines.iter().position(|(of, _)| *of == key) {
            Some(index) => index,
            None => {
                *traces += 1;
                self.lines
                    .push((key, isolines(&self.values, self.grid, at)));
                self.lines.len() - 1
            }
        };
        &self.lines[index].1
    }

    /// Drops the lines of every level but those at `kept`, so the cache
    /// holds only what is drawn.
    fn keep_lines(&mut self, kept: &[u64]) {
        self.lines.retain(|(of, _)| kept.contains(of));
    }

    /// The colour wash's table for `key`, made only when it was made for
    /// another: the renderer colours each dose it samples from the plane's
    /// values by it.
    fn wash_for(&mut self, key: WashKey) -> &WashTable {
        if self.wash.as_ref().is_none_or(|(of, _)| *of != key) {
            let reference = f64::from_bits(key.reference);
            let (colours, [from, to]) =
                wash_table(f64::from_bits(key.lowest), f64::from_bits(key.top));
            let range = [to_gy(from, reference) as f32, to_gy(to, reference) as f32];
            self.wash = Some((key, (colours, range)));
        }
        &self.wash.as_ref().expect("made above").1
    }
}

/// What a view needs to draw the dose shown.
struct DoseDraw<'a> {
    /// The dose's values.
    volume: &'a DoseVolume,
    /// Its serial: see [`GraphicsState`]'s `dose_serial`.
    serial: u64,
    /// The Dose section.
    overlays: &'a DoseOverlays,
    /// Whether the dose is selected: its isodose lines are drawn
    /// highlighted.
    selected: bool,
}

/// The files of `pixels` by id.
fn files_by_id(pixels: &SeriesPixels) -> HashMap<FileId, &FilePixels> {
    pixels.files.iter().map(|file| (file.id, file)).collect()
}

/// Where each file of `pixels` is in it, by id: made once for a series.
fn file_index(pixels: &SeriesPixels) -> HashMap<FileId, usize> {
    pixels
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.id, index))
        .collect()
}

impl NativeView {
    /// The native view of `info`'s stack, whose pixels are `pixels`, on its
    /// first slice, with its default window: in mm, with the reformats and
    /// the crosshair when its slices are a stack.
    pub fn new(info: SeriesInfo, pixels: &SeriesPixels) -> NativeView {
        let unit = info.display_unit();
        let window = Self::default_window(&info, &unit, pixels);
        let viewer = match StackFrame::of_series(&info) {
            Some(stack) => Viewer::stacked(stack, window),
            None => {
                let [between_rows, between_columns] = info.pixel_spacing;
                let image = Size::new(
                    (info.columns as f64 * between_columns) as f32,
                    (info.rows as f64 * between_rows) as f32,
                );
                Viewer::new(info.slices.len(), image, window)
                    .with_max_scale(max_scale(between_rows.min(between_columns)))
            }
        };
        NativeView {
            geometry: info.geometry_chips(),
            gaps: info.gaps(),
            orientations: None,
            info,
            unit,
            viewer,
            reformats: Default::default(),
            dose_planes: Default::default(),
            file_index: file_index(pixels),
            gate: FrameGate::default(),
        }
    }

    /// The file of `pixels` with `id`, through the index made for the
    /// series.
    fn file<'a>(&self, pixels: &'a SeriesPixels, id: FileId) -> Option<&'a FilePixels> {
        let file = pixels.files.get(*self.file_index.get(&id)?)?;
        (file.id == id).then_some(file)
    }

    /// The window `info`'s series starts on, its values shown in `unit`:
    /// the file's own, else Soft tissue for CT, else Auto over `pixels`.
    fn default_window(
        info: &SeriesInfo,
        unit: &DisplayUnit,
        pixels: &SeriesPixels,
    ) -> LinkedWindowLevel {
        let files = files_by_id(pixels);
        let total: usize = pixels.frames().map(|frame| frame.values.len()).sum();
        let stride = (total / AUTO_SAMPLES).max(1);
        let mut values = Vec::new();
        for slice in &info.slices {
            let Some(frame) = files
                .get(&slice.file)
                .and_then(|f| f.frames.get(slice.frame))
            else {
                continue;
            };
            let rescaled = rescale(frame, slice.rescale.slope, slice.rescale.intercept);
            values.extend(
                rescaled
                    .iter()
                    .step_by(stride)
                    .map(|value| (f64::from(*value) * unit.factor) as f32),
            );
        }
        let file_window = info.file_window.map(|window| {
            window_level::WindowLevel::new(window.center * unit.factor, window.width * unit.factor)
        });
        LinkedWindowLevel::new(info.modality, file_window, &values)
    }

    /// The frame slice `index` shows.
    fn frame<'a>(&self, pixels: &'a SeriesPixels, index: usize) -> Option<&'a Frame> {
        let slice = self.info.slices.get(index)?;
        self.file(pixels, slice.file)?.frames.get(slice.frame)
    }

    /// Whether its images are MONOCHROME1, whose lowest values are white:
    /// the ramp is turned round to draw them.
    pub fn inverted(&self, pixels: &SeriesPixels) -> bool {
        self.frame(pixels, self.viewer.slice)
            .is_some_and(|frame| frame.photometric.trim() == "MONOCHROME1")
    }

    /// Slice `index` as the renderer's slice, in the display unit.
    pub fn slice_image(&self, pixels: &SeriesPixels, index: usize) -> Option<SliceImage> {
        let frame = self.frame(pixels, index)?;
        let rescale_of = self.info.slices[index].rescale;
        let values: Vec<f32> = rescale(frame, rescale_of.slope, rescale_of.intercept)
            .into_iter()
            .map(|value| (f64::from(value) * self.unit.factor) as f32)
            .collect();
        Some(SliceImage {
            width: u32::from(frame.columns),
            height: u32::from(frame.rows),
            samples: Samples::F32(values),
        })
    }

    /// Reformat `view` (1 or 2) through the crosshair, as the renderer's
    /// slice in the display unit, [`sigiledit_render::BLANK`] where there
    /// is no data, with its grid. Resampled only when its plane has moved
    /// along its normal since the last; moving the crosshair within it
    /// reuses it. Always at full resolution.
    pub fn reformat_image(
        &mut self,
        pixels: &SeriesPixels,
        view: usize,
    ) -> Option<(SliceImage, Grid)> {
        self.reformat_for(pixels, view, ReformatPass::FULL)
            .map(|(image, grid, _)| (image, grid))
    }

    /// The pass the reformats are drawn with at `now` (ms): while any view
    /// is dragged, on the coarser grid, and only when the [`FrameGate`] is
    /// open; otherwise at full resolution whenever their planes moved.
    fn reformat_pass(&self, now: f64) -> ReformatPass {
        let coarse = (0..VIEWS).any(|view| self.viewer.dragging(view));
        ReformatPass {
            coarse,
            may_resample: !coarse || self.gate.should_resample(now),
        }
    }

    /// [`NativeView::reformat_image`] for `pass`: on the drag's coarser
    /// grid when it says so, and, when it may not resample now, the cached
    /// image even though the plane has moved (a [`Reformatted::Stale`]
    /// one, made again on the next frame). A view with no cached image yet
    /// is resampled whatever the pass.
    fn reformat_for(
        &mut self,
        pixels: &SeriesPixels,
        view: usize,
        pass: ReformatPass,
    ) -> Option<(SliceImage, Grid, Reformatted)> {
        let cache = view.checked_sub(1).filter(|index| *index < 2)?;
        let stack = self.viewer.stack()?;
        let frame = self.viewer.frame(view)?;
        let key = (
            dot(frame.origin, stack.plane_normal(view)).to_bits(),
            pass.coarse,
        );
        if let Some(cached) = &self.reformats[cache] {
            if cached.key == key {
                return Some((cached.image.clone(), cached.grid, Reformatted::Cached));
            }
            if !pass.may_resample {
                return Some((cached.image.clone(), cached.grid, Reformatted::Stale));
            }
        }
        let full = stack.grid(view);
        let grid = if pass.coarse {
            full.coarsened(DRAG_COARSENING)
        } else {
            full
        };
        let reformat = {
            let (volume, _) = self.volume(pixels);
            resample(&volume, &frame, grid, &self.gaps)
        };
        let image = SliceImage {
            width: grid.columns as u32,
            height: grid.rows as u32,
            samples: Samples::F32(reformat.values),
        };
        self.reformats[cache] = Some(CachedReformat {
            key,
            grid,
            image: image.clone(),
        });
        Some((image, grid, Reformatted::Resampled))
    }

    /// Whether a reformat shown is not yet what a draw at rest shows: made
    /// on a drag's coarser grid, or left behind its plane by the gate. Once
    /// the drag ends, the views are drawn again at full resolution.
    fn reformats_rough(&self) -> bool {
        self.reformats.iter().enumerate().any(|(index, cached)| {
            cached.as_ref().is_some_and(|cached| {
                let view = index + 1;
                let place = match (self.viewer.stack(), self.viewer.frame(view)) {
                    (Some(stack), Some(frame)) => {
                        dot(frame.origin, stack.plane_normal(view)).to_bits()
                    }
                    _ => return false,
                };
                cached.key != (place, false)
            })
        })
    }

    /// The series as a volume for reading values: every slice of a stack,
    /// each at its true position; or, for NM, whose frames are not a
    /// stack, or a series with a slice of no position, the slice shown
    /// alone.
    fn volume<'a>(&self, pixels: &'a SeriesPixels) -> (Volume<RescaledFrame<'a>>, usize) {
        let stacked = self.info.modality != Modality::Nm
            && self
                .info
                .slices
                .iter()
                .all(|slice| slice.position.is_some());
        let indexes: Vec<usize> = if stacked {
            (0..self.info.slices.len()).collect()
        } else {
            vec![self.viewer.slice]
        };
        let slices = indexes
            .iter()
            .filter_map(|&index| {
                let slice = self.info.slices.get(index)?;
                let frame = self.file(pixels, slice.file)?.frames.get(slice.frame)?;
                Some(VolumeSlice {
                    position: slice.position.unwrap_or_default(),
                    values: RescaledFrame {
                        frame,
                        slope: slice.rescale.slope,
                        intercept: slice.rescale.intercept,
                        factor: self.unit.factor,
                    },
                })
            })
            .collect();
        let shown = if stacked { self.viewer.slice } else { 0 };
        (
            Volume {
                geometry: self.info.geometry(),
                slices,
            },
            shown,
        )
    }

    /// The dose `dose` (of serial `serial`) on view `view`'s plane, on the
    /// view's image's grid, in the file's units: resampled only when the
    /// plane has moved along its normal or the dose has changed, so panning
    /// and zooming reuse it. [`BLANK`] outside the dose grid, and in a
    /// missing-slice band, where nothing is shown. None for a series that
    /// is no stack. A reformat's follows its image's `pass`: on a drag's
    /// coarser grid, and left as it was while the image is too.
    fn dose_plane(
        &mut self,
        view: usize,
        dose: &DoseVolume,
        serial: u64,
        pass: ReformatPass,
    ) -> Option<&mut CachedDose> {
        let stack = self.viewer.stack()?;
        let frame = self.viewer.frame(view)?;
        let (place, grid) = if view == NATIVE {
            let [between_rows, between_columns] = stack.pixel_spacing;
            let grid = Grid {
                columns: stack.columns,
                rows: stack.rows,
                spacing: [between_columns, between_rows],
            };
            (self.viewer.slice as u64, grid)
        } else {
            let place = dot(frame.origin, stack.plane_normal(view)).to_bits();
            let grid = stack.grid(view);
            let grid = if pass.coarse {
                grid.coarsened(DRAG_COARSENING)
            } else {
                grid
            };
            (place, grid)
        };
        let coarse = view != NATIVE && pass.coarse;
        let key = (place, serial, coarse);
        let cached = self.dose_planes.get(view)?;
        let stale_allowed = view != NATIVE
            && !pass.may_resample
            && cached.as_ref().is_some_and(|cached| cached.key.1 == serial);
        if !stale_allowed && cached.as_ref().is_none_or(|cached| cached.key != key) {
            let mut values = resample_plane(dose, &frame, grid);
            if view != NATIVE && !self.gaps.is_empty() {
                for row in 0..grid.rows {
                    let v = (row as f64 + 0.5) * grid.spacing[1];
                    for column in 0..grid.columns {
                        let u = (column as f64 + 0.5) * grid.spacing[0];
                        if self.in_gap(frame.point(u, v)) {
                            values[row * grid.columns + column] = BLANK;
                        }
                    }
                }
            }
            self.dose_planes[view] = Some(CachedDose {
                key,
                grid,
                values,
                lines: Vec::new(),
                wash: None,
            });
        }
        self.dose_planes[view].as_mut()
    }

    /// What the dose draws over view `view`, at `scale` physical pixels a
    /// logical one: its colour wash, when on, then each shown level's
    /// isodose lines, when on, in its colour. Nothing without a reference
    /// to take its levels' % of. The wash and the lines are made once for
    /// the plane, levels and reference ([`CachedDose`]), so a pan or zoom
    /// only moves them on screen; `traces` counts each tracing of lines.
    fn dose(
        &mut self,
        view: usize,
        scale: f32,
        dose: &DoseDraw,
        pass: ReformatPass,
        traces: &mut u64,
    ) -> Vec<Overlay> {
        let overlays = dose.overlays;
        let Some(reference) = overlays.reference() else {
            return Vec::new();
        };
        if !overlays.shown() {
            return Vec::new();
        }
        let transform = self.viewer.views[view];
        let Some(plane) = self.dose_plane(view, dose.volume, dose.serial, pass) else {
            return Vec::new();
        };
        let grid = plane.grid;
        let mut drawn = Vec::new();
        let levels = overlays.levels();
        let lowest = levels
            .iter()
            .filter(|level| level.visible)
            .map(|level| level.percent)
            .fold(f64::INFINITY, f64::min);
        if overlays.wash()
            && let (Some(top), true) = (levels.first(), lowest.is_finite())
        {
            let (colours, range) = plane
                .wash_for(WashKey {
                    reference: reference.dose.to_bits(),
                    lowest: lowest.to_bits(),
                    top: top.percent.to_bits(),
                })
                .clone();
            drawn.push(Overlay::Wash(Wash {
                width: grid.columns as u32,
                height: grid.rows as u32,
                values: plane.values.clone(),
                colours,
                range,
                scale: [
                    transform.scale * grid.spacing[0] as f32 * scale,
                    transform.scale * grid.spacing[1] as f32 * scale,
                ],
                pan: [transform.pan.x * scale, transform.pan.y * scale],
            }));
        }
        let lines = overlays.drawn_lines();
        let kept: Vec<u64> = lines
            .iter()
            .map(|level| to_gy(level.percent, reference.dose).to_bits())
            .collect();
        plane.keep_lines(&kept);
        for level in lines {
            let [r, g, b] = level.colour;
            let at = to_gy(level.percent, reference.dose);
            for line in plane.lines_at(at, traces) {
                let points = line
                    .iter()
                    .map(|&(u, v)| {
                        let at = transform.to_screen(Point::new(u as f32, v as f32));
                        (at.x * scale, at.y * scale)
                    })
                    .collect();
                drawn.extend(line_overlays(
                    points,
                    false,
                    [r, g, b, 255],
                    ISODOSE_WIDTH,
                    dose.selected,
                    scale,
                ));
            }
        }
        drawn
    }

    /// The isodose lines the dose draws on view `view`, in the view's mm:
    /// what a click there can hit. None while the lines are not drawn.
    /// Taken from the lines drawn, traced only if they are not yet.
    fn dose_lines(
        &mut self,
        view: usize,
        dose: &DoseDraw,
        traces: &mut u64,
    ) -> Vec<Vec<ViewPoint>> {
        let overlays = dose.overlays;
        let Some(reference) = overlays.reference() else {
            return Vec::new();
        };
        if !overlays.shown() {
            return Vec::new();
        }
        let Some(plane) = self.dose_plane(view, dose.volume, dose.serial, ReformatPass::FULL)
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for level in overlays.drawn_lines() {
            let at = to_gy(level.percent, reference.dose);
            found.extend(plane.lines_at(at, traces).iter().cloned());
        }
        found
    }

    /// Whether `point` lies in a missing-slice gap: no value is shown
    /// there, as none is drawn.
    fn in_gap(&self, point: Vec3) -> bool {
        let along = dot(point, self.info.normal());
        self.gaps
            .iter()
            .any(|gap| along > gap.from && along < gap.to)
    }

    /// The value readout and the status bar's cursor readout for the
    /// pointer, if it is over a view's image, and the view: *41 HU ·
    /// interp. 39.6 HU*, and *Cursor (12.4, −8.0, 31.5) mm · voxel (12, 8,
    /// 88) · 41 HU*. Empty when it is not, or in a missing-slice band.
    pub fn readouts(&self, pixels: &SeriesPixels) -> (usize, String, String) {
        let empty = |view: usize| (view, String::new(), String::new());
        let (view, point, volume, shown) = if self.viewer.stack().is_some() {
            let Some((view, point)) = self.viewer.cursor_point() else {
                return empty(NATIVE);
            };
            if self.in_gap(point) {
                return empty(view);
            }
            let (volume, shown) = self.volume(pixels);
            (view, point, volume, shown)
        } else {
            let Some(at) = self.viewer.cursor_on_image() else {
                return empty(NATIVE);
            };
            let (volume, shown) = self.volume(pixels);
            // The image is in mm: pixel `c` covers x from c to c + 1
            // columns' spacing, its centre at c + 0.5.
            let [between_rows, between_columns] = self.info.pixel_spacing;
            let column = f64::from(at.x) / between_columns - 0.5;
            let row = f64::from(at.y) / between_rows - 0.5;
            let Some(point) = volume.point(shown, column, row) else {
                return empty(NATIVE);
            };
            (NATIVE, point, volume, shown)
        };
        let Some(mut voxel) = nearest(&volume, point) else {
            return empty(view);
        };
        let interpolated = if self.viewer.stack().is_some() {
            trilinear(&volume, point, gap_test(&self.gaps))
        } else {
            trilinear(&volume, point, no_gaps)
        };
        let value = readout(
            voxel.value,
            interpolated,
            &self.unit.label,
            self.unit.decimals,
        );
        // A volume of the slice shown alone counts it from the slice's own
        // index.
        voxel.slice += self.viewer.slice - shown;
        let status = status_text(point, &voxel, &value);
        (view, value, status)
    }

    /// View `view`'s warning chips, in their order: the series'
    /// orientations, then the stack's tilt on every view, and on the
    /// reformats its missing slices and irregular spacing.
    pub fn chips(&self, view: usize) -> Vec<Chip> {
        if view != NATIVE && self.viewer.stack().is_none() {
            return Vec::new();
        }
        let mut chips: Vec<Chip> = self.orientations.iter().cloned().collect();
        chips.extend(self.geometry.tilt.clone());
        if view != NATIVE {
            chips.extend(self.geometry.gap.clone());
            chips.extend(self.geometry.irregular.clone());
        }
        chips
    }

    /// Reformat `view`'s title, the plane its normal is nearest (such as
    /// *Coronal*), and its position along that axis, such as *y −2.0 mm*;
    /// empty with no reformat.
    pub fn reformat_caption(&self, view: usize) -> (String, String) {
        let (Some(stack), Some(crosshair)) = (self.viewer.stack(), self.viewer.crosshair()) else {
            return (String::new(), String::new());
        };
        let plane = stack.plane(view);
        let at = crosshair.point[plane.axis_index()];
        (
            plane.title().to_owned(),
            format!("{} {} mm", plane.axis(), format_number(at, 1)),
        )
    }

    /// Each of `contours` on view `view`'s plane, in the view's mm, one
    /// [`Section`] each: on the native slice, those that lie on it, by its
    /// true position; on a reformat, each cut by its plane. None for a
    /// series that is no stack.
    fn sections(&self, view: usize, contours: &[Contour]) -> Vec<Section> {
        let (Some(stack), Some(frame)) = (self.viewer.stack(), self.viewer.frame(view)) else {
            return Vec::new();
        };
        let one = std::slice::from_ref;
        if view == NATIVE {
            let distances: Vec<f64> = (0..stack.len()).map(|i| stack.distance(i)).collect();
            let tolerance = on_slice_tolerance(&distances, self.viewer.slice);
            contours
                .iter()
                .map(|contour| native_section(one(contour), &frame, tolerance))
                .collect()
        } else {
            let half = stack.step(NATIVE) / 2.0;
            contours
                .iter()
                .map(|contour| plane_section(one(contour), &frame, half))
                .collect()
        }
    }

    /// The native slice, from 0, that `contour` lies on, as the Axial view
    /// draws it; `None` when it lies on none, or the series is no stack.
    pub fn slice_of(&self, contour: &Contour) -> Option<usize> {
        let stack = self.viewer.stack()?;
        let slice = stack.nearest_slice(*contour.points.first()?);
        let distances: Vec<f64> = (0..stack.len()).map(|i| stack.distance(i)).collect();
        let tolerance = on_slice_tolerance(&distances, slice);
        let on = native_section(
            std::slice::from_ref(contour),
            &stack.native(slice),
            tolerance,
        );
        (!on.is_empty()).then_some(slice)
    }

    /// The lines each contour of `drawn`, the structures shown, draws on
    /// view `view`, in the view's mm: what a click there can hit.
    fn contour_lines(&self, view: usize, drawn: &[Drawn]) -> Vec<ContourLines> {
        drawn
            .iter()
            .flat_map(|structure| {
                self.sections(view, structure.contours)
                    .into_iter()
                    .zip(structure.items)
                    .filter(|(section, _)| !section.lines.is_empty())
                    .map(|(section, item)| ContourLines {
                        roi_number: structure.roi_number.to_owned(),
                        item: *item,
                        lines: section.lines,
                    })
            })
            .collect()
    }

    /// What `drawn`, the structures shown, draw over view `view`, at
    /// `scale` physical pixels a logical one, `height` physical pixels
    /// high: each structure's fill, when filled, then its lines, in its
    /// colour; a line of `selected` thicker, over a [`HALO`]. On the
    /// native slice, the contours that lie on it, by its true position; on
    /// a reformat, the contours cut by its plane, each filled across its
    /// slice. None for a series that is no stack.
    fn contours(
        &self,
        view: usize,
        scale: f32,
        height: u32,
        drawn: &[Drawn],
        selected: Option<&Selected>,
    ) -> Vec<Overlay> {
        if drawn.is_empty() {
            return Vec::new();
        }
        let transform = self.viewer.views[view];
        let to_pixels = |(u, v): ViewPoint| {
            let at = transform.to_screen(Point::new(u as f32, v as f32));
            (at.x * scale, at.y * scale)
        };
        let mut overlays = Vec::new();
        for structure in drawn {
            let sections = self.sections(view, structure.contours);
            let [r, g, b] = structure.color;
            let fills: Vec<&Vec<ViewPoint>> =
                sections.iter().flat_map(|section| &section.fills).collect();
            if structure.style == DrawStyle::Fill && !fills.is_empty() {
                let polygons: Vec<Vec<ViewPoint>> = fills
                    .iter()
                    .map(|polygon| {
                        polygon
                            .iter()
                            .map(|point| {
                                let (x, y) = to_pixels(*point);
                                (f64::from(x), f64::from(y))
                            })
                            .collect()
                    })
                    .collect();
                let (top, bottom) = polygons
                    .iter()
                    .flatten()
                    .fold((f64::MAX, f64::MIN), |(lo, hi), (_, y)| {
                        (lo.min(*y), hi.max(*y))
                    });
                let first = top.floor().max(0.0) as u32;
                let last = (bottom.ceil().max(0.0) as u32).min(height);
                let rows = (first..last)
                    .map(|row| {
                        let spans = fill_spans(&polygons, f64::from(row) + 0.5)
                            .into_iter()
                            .map(|(start, end)| (start as f32, end as f32))
                            .collect::<Vec<_>>();
                        (row, spans)
                    })
                    .filter(|(_, spans)| !spans.is_empty())
                    .collect();
                overlays.push(Overlay::Fill(FillSpans {
                    rows,
                    colour: [r, g, b, FILL_ALPHA],
                }));
            }
            for (section, item) in sections.into_iter().zip(structure.items) {
                let highlighted = selected
                    .is_some_and(|selected| selected.highlights(structure.roi_number, *item));
                for line in section.lines {
                    let points: Vec<(f32, f32)> = line.points.into_iter().map(to_pixels).collect();
                    overlays.extend(line_overlays(
                        points,
                        line.closed,
                        [r, g, b, 255],
                        CONTOUR_WIDTH,
                        highlighted,
                        scale,
                    ));
                }
            }
        }
        overlays
    }

    /// The lines drawn over view `view`, at `scale` physical pixels a
    /// logical one: the dashed edges of each missing-slice band, then the
    /// crosshair's two dashed lines.
    fn lines(&self, view: usize, scale: f32) -> Vec<DashedLine> {
        let mut lines = Vec::new();
        let transform = self.viewer.views[view];
        let line = |axis: LineAxis, at: f32, colour: [u8; 3]| DashedLine {
            axis,
            at,
            width: scale.max(1.0),
            dash: DASH.0 * scale,
            gap: DASH.1 * scale,
            colour: [colour[0], colour[1], colour[2], 255],
        };
        if let (Some(stack), Some(crosshair)) = (self.viewer.stack(), self.viewer.crosshair()) {
            for (axis, at) in stack.gap_edges(view, crosshair.point, &self.gaps) {
                let at = at as f32 * transform.scale;
                lines.push(match axis {
                    Axis::Horizontal => line(
                        LineAxis::Horizontal,
                        (at + transform.pan.y) * scale,
                        GAP_EDGE,
                    ),
                    Axis::Vertical => {
                        line(LineAxis::Vertical, (at + transform.pan.x) * scale, GAP_EDGE)
                    }
                });
            }
        }
        if let Some(at) = self.viewer.crosshair_on_screen(view) {
            lines.push(line(LineAxis::Vertical, at.x * scale, crosshair::COLOUR));
            lines.push(line(LineAxis::Horizontal, at.y * scale, crosshair::COLOUR));
        }
        lines
    }
}

/// A line through `points`, in physical pixels, in `colour`, `width`
/// logical pixels wide at `scale`; when `highlighted`, [`SELECTED_WIDTH`]
/// wide over a [`HALO`] three pixels wider, so the selection stands out.
fn line_overlays(
    points: Vec<(f32, f32)>,
    closed: bool,
    colour: [u8; 4],
    width: f32,
    highlighted: bool,
    scale: f32,
) -> Vec<Overlay> {
    let line = |points: Vec<(f32, f32)>, width: f32, colour: [u8; 4]| {
        Overlay::Polyline(Polyline {
            points,
            closed,
            width: (width * scale).max(1.0),
            colour,
        })
    };
    if highlighted {
        vec![
            line(points.clone(), SELECTED_WIDTH + 3.0, HALO),
            line(points, SELECTED_WIDTH, colour),
        ]
    } else {
        vec![line(points, width, colour)]
    }
}

/// The raw input of a pointer event from a viewport: its kind (0 down, 1
/// up, 2 move, 3 cancelled), button (0 left, 1 middle, 2 right) and
/// modifiers, at `x`, `y` in the view; `touch` for a finger. `None` for
/// none the input layer reads.
pub fn pointer_input(
    kind: i32,
    button: i32,
    x: f32,
    y: f32,
    modifiers: Modifiers,
    touch: bool,
) -> Option<RawInput> {
    let at = Point::new(x, y);
    let button = match button {
        0 => Button::Left,
        1 => Button::Middle,
        2 => Button::Right,
        _ => Button::Other,
    };
    Some(match kind {
        0 => RawInput::Down {
            at,
            kind: if touch {
                PointerKind::Touch
            } else {
                PointerKind::Mouse
            },
            button,
            modifiers,
            target: Target::Image,
        },
        1 => RawInput::Up {
            at,
            button,
            modifiers,
        },
        2 => RawInput::Move { at, modifiers },
        3 => RawInput::Interrupted,
        _ => return None,
    })
}

/// The raw input of a wheel event of `dx`, `dy` pixels at `x`, `y`: up
/// (away from the user) is a positive `dy`, as Slint gives it.
pub fn wheel_input(x: f32, y: f32, dx: f32, dy: f32, modifiers: Modifiers) -> RawInput {
    RawInput::Wheel {
        at: Point::new(x, y),
        dx: dx / WHEEL_NOTCH_PX,
        dy: dy / WHEEL_NOTCH_PX,
        modifiers,
    }
}

/// Runs `input` to 2D view `view` through the native view's input layer,
/// and redraws what it changed.
pub(crate) fn view_input(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    view: usize,
    input: RawInput,
) {
    // A press in a view is a click outside the shortcut card: it closes,
    // and the press goes on to the view.
    if matches!(input, RawInput::Down { .. }) && state.borrow().card.is_open() {
        state.borrow_mut().card.close();
        show_shortcuts(&state.borrow(), window);
    }
    let changes = {
        let mut state = state.borrow_mut();
        let Some(native) = state.native_mut() else {
            return;
        };
        let was_dragging = native.viewer.dragging(view);
        let mut changes = native.viewer.input(view, input);
        // A drag drew the reformats on a coarser grid, perhaps a frame
        // behind: once it ends, they are drawn again at full resolution.
        if was_dragging && !native.viewer.dragging(view) && native.reformats_rough() {
            changes.redraw = true;
        }
        changes
    };
    let used = match input {
        RawInput::Down {
            kind: PointerKind::Touch,
            ..
        } => InputKind::Touch,
        _ => InputKind::Pointer,
    };
    apply_changes_from(state, window, changes, Some(used));
}

/// The key a viewport's key event's `text` names, as the key map reads it.
pub fn key_name(text: &str) -> Option<KeyName> {
    use slint::platform::Key;
    let is = |key: Key| text == SharedString::from(key).as_str();
    if is(Key::Escape) {
        return Some(KeyName::Escape);
    }
    if is(Key::Tab) {
        return Some(KeyName::Tab);
    }
    if is(Key::Backtab) {
        return Some(KeyName::BackTab);
    }
    for (key, name) in [
        (Key::LeftArrow, KeyName::Left),
        (Key::RightArrow, KeyName::Right),
        (Key::UpArrow, KeyName::Up),
        (Key::DownArrow, KeyName::Down),
        (Key::PageUp, KeyName::PageUp),
        (Key::PageDown, KeyName::PageDown),
        (Key::Home, KeyName::Home),
        (Key::End, KeyName::End),
    ] {
        if is(key) {
            return Some(name);
        }
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c) => {
            Some(KeyName::Char(c))
        }
        _ => None,
    }
}

/// A key pressed in 2D view `view`, its event's `text` with `modifiers`:
/// while the shortcut card is open, `?`, H, → and ← cycle its tabs and Esc
/// closes it; otherwise, and for every other key, the key map's command,
/// applied to the views. Gives whether the key was taken, so a key the
/// views do not use (or any key before a series is loaded) goes on as
/// before, and Esc with no drag and no card is left to others.
pub(crate) fn view_key(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    view: usize,
    text: &str,
    modifiers: Modifiers,
) -> bool {
    let Some(key) = key_name(text) else {
        return false;
    };
    let dragging = state
        .borrow()
        .native()
        .is_some_and(|native| native.viewer.dragging(view));
    if state.borrow().card.is_open() && !(modifiers.control || modifiers.alt || modifiers.meta) {
        let mut borrowed = state.borrow_mut();
        let card = &mut borrowed.card;
        let taken = match key {
            KeyName::Char('?' | 'h' | 'H') => {
                card.cycle(1);
                true
            }
            KeyName::Right if !modifiers.shift => {
                card.cycle(1);
                true
            }
            KeyName::Left if !modifiers.shift => {
                card.cycle(-1);
                true
            }
            KeyName::Escape if !dragging => {
                card.close();
                true
            }
            _ => false,
        };
        drop(borrowed);
        if taken {
            show_shortcuts(&state.borrow(), window);
            return true;
        }
    }
    let command = {
        let state = state.borrow();
        let Some(native) = state.native() else {
            return false;
        };
        let viewer = &native.viewer;
        let cursor = viewer
            .cursor
            .filter(|(over, _)| *over == view)
            .map(|(_, at)| at);
        keymap::command(key, modifiers, viewer.size(view), cursor)
    };
    let Some(command) = command else {
        return false;
    };
    if command == KeyCommand::Action(Action::Cancel) && !dragging {
        return false;
    }
    let step = match command {
        KeyCommand::Action(Action::ActiveView { step }) => Some(step),
        _ => None,
    };
    if let Some(step) = step.filter(|_| matches!(key, KeyName::Tab | KeyName::BackTab)) {
        let active = state
            .borrow()
            .native()
            .map_or(0, |native| native.viewer.active());
        if tab_leaves_views(active, step) {
            return false;
        }
    }
    let changes = match state.borrow_mut().native_mut() {
        Some(native) => native.viewer.key(view, command),
        None => return false,
    };
    if step.is_some() && changes.controls {
        // The newly active view takes focus, so the next key goes to it.
        window.set_graphics_focus_serial(window.get_graphics_focus_serial().wrapping_add(1));
    }
    apply_changes_from(state, window, changes, Some(InputKind::Keys));
    true
}

/// View `view` took keyboard focus, by a click, by Tab or Shift + Tab from
/// another control, or as the newly active view: it becomes the active
/// view, so the view a key acts on ([`view_key`]'s `view`) and the view
/// Tab steps from ([`Viewer::active`]) are always one (the owner's
/// decision on PR 411's review).
pub(crate) fn view_focused(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, view: usize) {
    let changes = match state.borrow_mut().native_mut() {
        Some(native) => native.viewer.activate(view),
        None => return,
    };
    apply_changes_from(state, window, changes, None);
}

/// Whether Tab (`step` 1) or Shift + Tab (−1) from the active view
/// `active` would wrap round the views: then it is left to move focus out
/// of them, so a keyboard user can leave the viewer. Q and E still wrap.
fn tab_leaves_views(active: usize, step: i32) -> bool {
    (step > 0 && active + 1 >= VIEWS) || (step < 0 && active == 0)
}

/// A button of view `view`'s toolbar: what it does, as `command`. The view
/// becomes the active one.
pub(crate) fn view_command(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    view: usize,
    command: KeyCommand,
) {
    let changes = match state.borrow_mut().native_mut() {
        Some(native) => {
            let mut changes = native.viewer.activate(view);
            let next = native.viewer.key(view, command);
            changes.redraw |= next.redraw;
            changes.readout |= next.readout;
            changes.controls |= next.controls;
            changes
        }
        None => return,
    };
    apply_changes_from(state, window, changes, Some(InputKind::Pointer));
}

/// The toolbar's + (`steps` 1) or − (−1) in view `view`: one wheel notch's
/// zoom about the view's centre.
pub(crate) fn view_zoom(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    view: usize,
    steps: i32,
) {
    let size = match state.borrow().native() {
        Some(native) => native.viewer.size(view),
        None => return,
    };
    let command = KeyCommand::Action(Action::ZoomAbout {
        anchor: Point::new(size.width / 2.0, size.height / 2.0),
        factor: wheel_zoom_factor(steps as f32),
    });
    view_command(state, window, view, command);
}

/// The toolbar's ? in a view, clicked by a finger when `touch`: opens the
/// shortcut card, or with it open, shows its next tab, as `?` does.
pub(crate) fn view_help(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, touch: bool) {
    {
        let card = &mut state.borrow_mut().card;
        if card.is_open() {
            card.cycle(1);
        } else {
            card.open(Some(if touch {
                InputKind::Touch
            } else {
                InputKind::Pointer
            }));
        }
    }
    show_shortcuts(&state.borrow(), window);
}

/// The shortcut card's tab `index` was clicked.
pub(crate) fn shortcuts_select(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    if let Some(tab) = Tab::at(index) {
        state.borrow_mut().card.select(tab);
        show_shortcuts(&state.borrow(), window);
    }
}

/// The shortcut card's × was clicked, or a click outside it.
pub(crate) fn shortcuts_close(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    state.borrow_mut().card.close();
    show_shortcuts(&state.borrow(), window);
}

/// The rows of `tab`, as the card shows them.
pub fn shortcut_rows(tab: Tab) -> Vec<ShortcutRow> {
    shortcuts::rows(tab)
        .into_iter()
        .map(|row| ShortcutRow {
            name: row.name.into(),
            text: row.text.into(),
        })
        .collect()
}

/// Shows the shortcut card as `state` has it: open or not, its tab and
/// that tab's rows.
pub(crate) fn show_shortcuts(state: &GraphicsState, window: &AppWindow) {
    let card = state.card;
    let tab = card.tab();
    window.set_graphics_shortcuts_open(card.is_open());
    if window.get_graphics_shortcuts_tab() != tab.index() as i32
        || window.get_graphics_shortcuts_rows().row_count() == 0
    {
        window.set_graphics_shortcuts_tab(tab.index() as i32);
        window.set_graphics_shortcuts_rows(ModelRc::new(VecModel::from(shortcut_rows(tab))));
    }
}

/// Shows the views' controls: the active view, the W/L tool and each
/// view's pointer shape.
fn show_controls(state: &GraphicsState, window: &AppWindow) {
    let Some(native) = state.native() else {
        return;
    };
    let viewer = &native.viewer;
    window.set_graphics_active_view(i32::try_from(viewer.active()).unwrap_or(0));
    window.set_graphics_wl_tool(viewer.window_level_tool());
    let cursors: Vec<i32> = (0..VIEWS)
        .map(|view| viewer.cursor_shape(view).index())
        .collect();
    let shown: Vec<i32> = window.get_graphics_view_cursors().iter().collect();
    if shown != cursors {
        window.set_graphics_view_cursors(ModelRc::new(VecModel::from(cursors)));
    }
}

/// The slider chose slice `index` of the native view.
pub(crate) fn go_to_slice(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) {
    let changed = state
        .borrow_mut()
        .native_mut()
        .is_some_and(|native| native.viewer.go_to(index));
    apply_changes(
        state,
        window,
        Changes {
            redraw: changed,
            readout: changed,
            ..Changes::default()
        },
    );
}

/// An NM selector (0 detector, 1 energy window, 2 gate) chose its
/// `index`th value: shows the frame with it, keeping the other two.
pub(crate) fn nm_choose(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    selector: usize,
    index: usize,
) {
    let target = {
        let state = state.borrow();
        state.native().and_then(|native| {
            let nm = native.info.nm.as_ref()?;
            let (selector, values) = match selector {
                0 => (NmSelector::Detector, nm.detectors()),
                1 => (NmSelector::EnergyWindow, nm.energy_windows()),
                2 => (NmSelector::Gate, nm.gates()),
                _ => return None,
            };
            let current = native.info.slices.get(native.viewer.slice)?.frame;
            let frame = nm.choose(current, selector, *values.get(index)?)?;
            native.info.slices.iter().position(|s| s.frame == frame)
        })
    };
    match target {
        Some(index) => go_to_slice(state, window, index),
        // No frame has that choice: show the selectors as they were.
        None => show_native(&state.borrow(), window),
    }
}

/// The toolbar's window/level menu chose its `index`th row: one of
/// [`window_level::PRESETS`], or the last, *From file*. The window is the
/// series', so every 2D view shows it.
pub(crate) fn choose_window(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) {
    let changed = state.borrow_mut().native_mut().is_some_and(|native| {
        let linked = &mut native.viewer.window;
        if index == window_level::PRESETS.len() {
            linked.choose_from_file()
        } else {
            linked.choose_preset(index)
        }
    });
    if changed {
        apply_changes(state, window, Changes::REDRAW);
    }
}

/// The window/level menu's rows: the presets, then *From file*.
fn window_choices(file: bool) -> Vec<String> {
    let mut rows: Vec<String> = window_level::PRESETS
        .iter()
        .map(|preset| preset.name.to_string())
        .collect();
    rows.push(if file {
        window_level::FROM_FILE.to_string()
    } else {
        format!("{} (none in this series)", window_level::FROM_FILE)
    });
    rows
}

/// The Stack select chose stack `index` of a series of more than one
/// orientation (11.25): the views show it, as it was left.
pub(crate) fn choose_stack(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) {
    if state.borrow_mut().choose_stack(index) {
        apply_changes(
            state,
            window,
            Changes {
                controls: true,
                ..Changes::REDRAW
            },
        );
    } else {
        show_native(&state.borrow(), window);
    }
}

/// Shows the Structures section: a row per structure of the structure set
/// shown, and whether its rows take clicks.
pub(crate) fn show_structures(state: &GraphicsState, window: &AppWindow) {
    let rows = state.structure_rows();
    let model = &state.structure_rows;
    if model.row_count() == rows.len() {
        for (index, row) in rows.into_iter().enumerate() {
            if model.row_data(index).as_ref() != Some(&row) {
                model.set_row_data(index, row);
            }
        }
    } else {
        model.set_vec(rows);
    }
    window.set_graphics_overlays_enabled(state.overlays.enabled());
}

/// The checkbox of structure `index` was clicked: shows it in every view
/// if hidden, else hides it.
pub(crate) fn toggle_structure(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    let changed = state.borrow_mut().overlays.toggle_visible(index);
    structure_changed(state, window, changed);
}

/// The draw style of structure `index` was clicked: switches it between
/// line and fill in every view.
pub(crate) fn toggle_structure_style(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    let changed = state.borrow_mut().overlays.toggle_style(index);
    structure_changed(state, window, changed);
}

/// Shows the Structures section, and redraws the views when `changed`.
fn structure_changed(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, changed: bool) {
    show_structures(&state.borrow(), window);
    if changed {
        draw_views(state, window);
    }
}

/// The scale bar's picture: [`scale_bar_pixels`], 8 × 96, the top level
/// at the top.
fn scale_bar_image() -> Image {
    let mut buffer =
        SharedPixelBuffer::<Rgba8Pixel>::new(SCALE_BAR_WIDTH as u32, SCALE_BAR_HEIGHT as u32);
    for (pixel, [r, g, b, a]) in buffer.make_mut_slice().iter_mut().zip(scale_bar_pixels()) {
        *pixel = Rgba8Pixel { r, g, b, a };
    }
    Image::from_rgba8(buffer)
}

/// Shows the Dose section: its toggle, checkboxes, a row per level and the
/// note line; and the views' scale bar while dose is shown.
pub(crate) fn show_dose(state: &GraphicsState, window: &AppWindow) {
    let rows = state.dose_rows();
    let model = &state.dose_rows;
    if model.row_count() == rows.len() {
        for (index, row) in rows.into_iter().enumerate() {
            if model.row_data(index).as_ref() != Some(&row) {
                model.set_row_data(index, row);
            }
        }
    } else {
        model.set_vec(rows);
    }
    let section = state.dose_section();
    if section.shown && window.get_graphics_scale_bar().size().width == 0 {
        window.set_graphics_scale_bar(scale_bar_image());
    }
    window.set_graphics_dose(section);
}

/// Shows the frame-of-reference check (11.15): the Layers panel's line or
/// box under the select, the status bar's status, and whether the views
/// are dimmed.
pub(crate) fn show_frame(state: &GraphicsState, window: &AppWindow) {
    let check = state.check();
    window.set_graphics_frame_text(state.frame_text().into());
    window.set_graphics_frame_mismatch(check.is_mismatch());
    window.set_graphics_frame_status(check.status_text().into());
    window.set_graphics_dimmed(state.dimmed());
}

/// Shows the Linked tags panel (11.14): the selection's lines and rows, or
/// its text with nothing selected.
pub(crate) fn show_linked(state: &GraphicsState, window: &AppWindow) {
    window.set_graphics_linked(state.linked());
}

/// The Linked tags panel's rows for the elements `paths` of `file` in
/// `workspace`, in their order, each with its path, as the tag table shows
/// them (pending values included); the row of tag `linked` highlighted.
/// A path the file no longer holds is left out.
pub fn linked_tag_rows(
    workspace: &Workspace,
    file: FileId,
    paths: &[NodePath],
    linked: u32,
) -> Vec<(NodePath, LinkedTagRow)> {
    let Some(open) = workspace.get(file) else {
        return Vec::new();
    };
    let mut expansion = TagExpansion::new();
    for path in paths {
        let mut above = path.parent();
        while let Some(parent) = above {
            if !expansion.is_open(&parent) {
                expansion.toggle(&parent);
            }
            above = parent.parent();
        }
    }
    let mut rows = tag_rows::rows(&open.file, &expansion, workspace.private_dictionaries());
    tag_rows::mark_pending(&mut rows, file, workspace);
    paths
        .iter()
        .filter_map(|path| {
            let row = rows.iter().find(|row| row.path == *path && !row.deleted)?;
            let tag = path.levels.last().map_or(0, |level| level.tag);
            Some((
                path.clone(),
                LinkedTagRow {
                    tag: row.tag.clone().into(),
                    name: row.name.clone().into(),
                    value: row.value.clone().into(),
                    linked: tag == linked,
                    pending: row.old_value.is_some(),
                    editable: workspace.can_edit_value(file, path),
                },
            ))
        })
        .collect()
}

/// Shows the Dose section and, when `changed`, draws the views again with
/// their readouts and chips.
fn dose_changed(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, changed: bool) {
    show_dose(&state.borrow(), window);
    if changed {
        draw_views(state, window);
        show_native(&state.borrow(), window);
    }
}

/// The units toggle chose % (`percent`) or Gy: the level labels, the note
/// line, the scale bar's top label and the dose at the cursor follow. Gy
/// is refused for a RELATIVE dose (11.23).
pub(crate) fn choose_dose_unit(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    percent: bool,
) {
    let unit = if percent { Unit::Percent } else { Unit::Gy };
    let changed = state.borrow_mut().dose_overlays.set_unit(unit);
    if changed {
        state.borrow_mut().dose_edit = None;
    }
    dose_changed(state, window, changed);
}

/// *Isodose lines* was clicked: turns them on or off in every view.
pub(crate) fn toggle_isodose(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let changed = state.borrow_mut().dose_overlays.toggle_isodose();
    dose_changed(state, window, changed);
}

/// *Color wash* was clicked: turns it on or off in every view.
pub(crate) fn toggle_wash(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let changed = state.borrow_mut().dose_overlays.toggle_wash();
    dose_changed(state, window, changed);
}

/// The checkbox of level `index` was clicked: shows or hides its line.
pub(crate) fn toggle_dose_level(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    let changed = state.borrow_mut().dose_overlays.toggle_level(index);
    dose_changed(state, window, changed);
}

/// *Edit levels…* was clicked: opens its editor with the levels in the
/// toggle's unit; clicked again, closes it.
pub(crate) fn edit_dose_levels(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    {
        let mut state = state.borrow_mut();
        if !state.dose_overlays.enabled() || state.dose_edit.is_some() {
            state.dose_edit = None;
        } else {
            let overlays = &state.dose_overlays;
            let text = levels_text(overlays.levels(), overlays.unit(), overlays.reference());
            state.dose_edit = Some((text, String::new()));
        }
    }
    show_dose(&state.borrow(), window);
}

/// *Edit levels…*'s Apply, with `text`: the levels it gives, in the
/// toggle's unit, take the place of the levels in every view; or the
/// editor stays open and says what is wrong.
pub(crate) fn apply_dose_levels(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    text: &str,
) {
    let changed = {
        let mut state = state.borrow_mut();
        let overlays = &state.dose_overlays;
        let parsed = parse_levels(
            text,
            overlays.unit(),
            overlays.reference(),
            overlays.gy_allowed(),
        );
        match parsed {
            Ok(percents) => {
                state.dose_edit = None;
                state.dose_overlays.set_levels(&percents)
            }
            Err(error) => {
                state.dose_edit = Some((text.to_owned(), error));
                false
            }
        }
    };
    dose_changed(state, window, changed);
}

/// *Edit levels…*'s Cancel: closes it, the levels as they were.
pub(crate) fn cancel_dose_levels(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    state.borrow_mut().dose_edit = None;
    show_dose(&state.borrow(), window);
}

/// View `view`'s context menu's *Move crosshair here*, at `x`, `y` in the
/// view: the crosshair jumps there, as Ctrl + click puts it.
pub(crate) fn move_crosshair_here(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    view: usize,
    x: f32,
    y: f32,
) {
    let at = Point::new(x, y);
    view_command(
        state,
        window,
        view,
        KeyCommand::Action(Action::JumpCrosshair { at }),
    );
}

/// The viewports changed size: a fitted view fits again. The three 2D
/// viewports are one size: a quarter of the grid.
pub(crate) fn native_resized(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let size = native_size(window);
    let changes = match state.borrow_mut().native_mut() {
        Some(native) => {
            let mut changes = Changes::default();
            for view in 0..VIEWS {
                changes.redraw |= native.viewer.resize(view, size).redraw;
            }
            changes
        }
        None => return,
    };
    apply_changes(state, window, changes);
}

/// The Axial viewport's size, in logical pixels: each 2D viewport's.
fn native_size(window: &AppWindow) -> Size {
    Size::new(
        window.get_graphics_native_width(),
        window.get_graphics_native_height(),
    )
}

/// Draws the native view again and shows all it shows.
pub(crate) fn refresh(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    apply_changes(state, window, Changes::REDRAW);
}

/// Redraws and shows again what `changes` says changed.
fn apply_changes(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, changes: Changes) {
    apply_changes_from(state, window, changes, None);
}

/// [`apply_changes`], after input of the kind `used`, if known: the
/// shortcut card it asks for opens on that input's tab, and the context
/// menu it asks for opens.
fn apply_changes_from(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    changes: Changes,
    used: Option<InputKind>,
) {
    if changes.controls {
        show_controls(&state.borrow(), window);
    }
    if let Some((view, at)) = changes.menu {
        let serial = {
            let mut state = state.borrow_mut();
            state.menu_serial = state.menu_serial.wrapping_add(1).max(1);
            state.menu_serial
        };
        window.set_graphics_menu_view(i32::try_from(view).unwrap_or(-1));
        window.set_graphics_menu_x(at.x);
        window.set_graphics_menu_y(at.y);
        window.set_graphics_menu_serial(serial);
    }
    if changes.shortcuts {
        {
            let card = &mut state.borrow_mut().card;
            if card.is_open() {
                card.cycle(1);
            } else {
                card.open(used);
            }
        }
        show_shortcuts(&state.borrow(), window);
    }
    let selected = changes
        .select
        .is_some_and(|(view, at, radius)| select_at(state, view, at, radius));
    if changes.redraw || selected {
        draw_views(state, window);
        show_native(&state.borrow(), window);
    } else if changes.readout {
        show_readouts(&state.borrow(), window);
    }
}

/// A plain click at `at` in view `view`, `radius` pixels its hit zone:
/// selects the contour or dose line nearest it, if within the zone, or, on
/// the contour already selected, its structure; a click on nothing selects
/// nothing ([`sigiledit_model::graphics::link`]). Only what the view draws
/// can be hit. Gives whether the selection changed, and marks it for the
/// session to show in the tag tree.
fn select_at(state: &Rc<RefCell<GraphicsState>>, view: usize, at: Point, radius: f32) -> bool {
    let mut state = state.borrow_mut();
    let state = &mut *state;
    let drawn = state.overlays.drawn(&state.structures);
    let Some(native) = state.natives.get_mut(state.stack) else {
        return false;
    };
    let transform = native.viewer.views[view];
    if transform.scale <= 0.0 {
        return false;
    }
    let point = transform.to_image(at);
    let radius = f64::from(radius / transform.scale);
    let contours = native.contour_lines(view, &drawn);
    let dose_lines = match &state.dose_volume {
        Some(volume) => native.dose_lines(
            view,
            &DoseDraw {
                volume,
                serial: state.dose_serial,
                overlays: &state.dose_overlays,
                selected: false,
            },
            &mut state.counts.isoline_traces,
        ),
        None => Vec::new(),
    };
    let hit = hit_test(
        &contours,
        &dose_lines,
        (f64::from(point.x), f64::from(point.y)),
        radius,
    );
    let next = clicked(state.selected.as_ref(), hit);
    let changed = state.select(next);
    state.clicked |= changed;
    changed
}

/// Shows the native view's title, readouts, chip, slider, colour bar and
/// NM selectors in `window`; with none, hides them.
pub(crate) fn show_native(state: &GraphicsState, window: &AppWindow) {
    show_frame(state, window);
    show_linked(state, window);
    let model = |values: Vec<String>| -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(
            values
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        ))
    };
    let chips = |chips: Vec<Chip>| -> ModelRc<ViewChip> {
        ModelRc::new(VecModel::from(
            chips
                .into_iter()
                .map(|chip| ViewChip {
                    text: chip.text.into(),
                    warning: chip.warning,
                })
                .collect::<Vec<_>>(),
        ))
    };
    let Some(native) = state.native() else {
        window.set_graphics_native_shown(false);
        window.set_graphics_native_image(Image::default());
        window.set_graphics_coronal_image(Image::default());
        window.set_graphics_sagittal_image(Image::default());
        window.set_graphics_coronal_title(SharedString::new());
        window.set_graphics_sagittal_title(SharedString::new());
        window.set_graphics_coronal_position(SharedString::new());
        window.set_graphics_sagittal_position(SharedString::new());
        for set in [
            AppWindow::set_graphics_native_chips,
            AppWindow::set_graphics_coronal_chips,
            AppWindow::set_graphics_sagittal_chips,
        ] {
            set(window, chips(Vec::new()));
        }
        window.set_graphics_stacks(model(Vec::new()));
        window.set_graphics_stack_index(0);
        window.set_graphics_crosshair(false);
        window.set_graphics_native_title(SharedString::new());
        window.set_graphics_position_text(SharedString::new());
        window.set_graphics_window_text(SharedString::new());
        window.set_graphics_value_text(SharedString::new());
        window.set_graphics_chip_text(SharedString::new());
        window.set_graphics_cursor_text(SharedString::new());
        window.set_graphics_slice_count(0);
        window.set_graphics_colour_bar(false);
        window.set_graphics_nm_detectors(model(Vec::new()));
        window.set_graphics_active_view(0);
        window.set_graphics_wl_tool(false);
        window.set_graphics_view_cursors(ModelRc::new(VecModel::from(vec![0; VIEWS])));
        return;
    };
    let (info, unit, viewer) = (&native.info, &native.unit, &native.viewer);
    let slice = viewer.slice;
    window.set_graphics_native_shown(true);
    window.set_graphics_native_title(info.title(unit).into());
    window.set_graphics_position_text(info.position_text(slice).into());
    window.set_graphics_window_text(viewer.window.label().into());
    let linked = &viewer.window;
    window.set_graphics_window_choice(linked.choice.name().into());
    window.set_graphics_window_choices(model(window_choices(linked.file.is_some())));
    window.set_graphics_window_choice_index(match linked.choice {
        WindowChoice::Preset(index) => i32::try_from(index).unwrap_or(-1),
        WindowChoice::FromFile => i32::try_from(window_level::PRESETS.len()).unwrap_or(-1),
        WindowChoice::Auto | WindowChoice::Custom => -1,
    });
    window.set_graphics_window_from_file(linked.file.is_some());
    let chip = info.chip(slice, unit);
    window.set_graphics_chip_text(chip.as_ref().map_or("", |c| c.text.as_str()).into());
    window.set_graphics_chip_warning(chip.is_some_and(|c| c.warning));
    let view_chips = |view: usize| {
        let mut list = native.chips(view);
        if state.dose_shown() && state.dose_overlays.units() == DoseUnits::Relative {
            list.push(Chip {
                text: RELATIVE_CHIP.to_owned(),
                warning: true,
            });
        }
        chips(list)
    };
    window.set_graphics_native_chips(view_chips(NATIVE));
    window.set_graphics_coronal_chips(view_chips(1));
    window.set_graphics_sagittal_chips(view_chips(2));
    let (coronal, coronal_at) = native.reformat_caption(1);
    let (sagittal, sagittal_at) = native.reformat_caption(2);
    window.set_graphics_coronal_title(coronal.into());
    window.set_graphics_coronal_position(coronal_at.into());
    window.set_graphics_sagittal_title(sagittal.into());
    window.set_graphics_sagittal_position(sagittal_at.into());
    window.set_graphics_crosshair(viewer.crosshair().is_some());
    let (stacks, shown_stack) = state.stacks();
    window.set_graphics_stacks(model(if stacks.len() > 1 { stacks } else { Vec::new() }));
    window.set_graphics_stack_index(i32::try_from(shown_stack).unwrap_or(0));
    window.set_graphics_slice_count(i32::try_from(viewer.slices).unwrap_or(i32::MAX));
    window.set_graphics_slice_index(i32::try_from(slice).unwrap_or(0));
    let shown = viewer.window.window;
    window.set_graphics_colour_bar(unit.suv);
    window.set_graphics_bar_top(short_number(shown.center + shown.width / 2.0).into());
    window.set_graphics_bar_bottom(short_number(shown.center - shown.width / 2.0).into());
    match &info.nm {
        Some(nm) => {
            let frame = info.slices.get(slice).map(|s| s.frame);
            let current = frame.and_then(|frame| nm.frames.get(frame)).copied();
            let names = |prefix: &str, values: &[u16]| -> Vec<String> {
                values.iter().map(|v| format!("{prefix} {v}")).collect()
            };
            let index = |values: &[u16], value: Option<u16>| {
                value
                    .and_then(|value| values.iter().position(|v| *v == value))
                    .map_or(0, |i| i32::try_from(i).unwrap_or(0))
            };
            let (detectors, windows, gates) = (nm.detectors(), nm.energy_windows(), nm.gates());
            window.set_graphics_nm_detectors(model(names("Detector", &detectors)));
            window.set_graphics_nm_energy_windows(model(names("Energy window", &windows)));
            window.set_graphics_nm_gates(model(names("Gate", &gates)));
            window.set_graphics_nm_detector_index(index(&detectors, current.map(|f| f.detector)));
            window.set_graphics_nm_energy_window_index(index(
                &windows,
                current.map(|f| f.energy_window),
            ));
            window.set_graphics_nm_gate_index(index(&gates, current.and_then(|f| f.gate)));
        }
        None => window.set_graphics_nm_detectors(model(Vec::new())),
    }
    show_controls(state, window);
    show_readouts(state, window);
}

/// Shows the value under the cursor, in the viewport and the status bar,
/// with the dose there, in the toggle's unit, while dose is shown (11.8):
/// under the image value in the view, after it in the status bar. The
/// Dose section's note line follows it.
fn show_readouts(state: &GraphicsState, window: &AppWindow) {
    let (view, mut value, mut status) = match (state.native(), &state.pixels) {
        (Some(native), PixelState::Loaded(pixels)) => native.readouts(pixels),
        _ => (NATIVE, String::new(), String::new()),
    };
    if !value.is_empty()
        && let Some((nearest, interpolated)) = state.dose_at_cursor()
    {
        let overlays = &state.dose_overlays;
        let dose = cursor_text(nearest, interpolated, overlays.unit(), overlays.reference());
        value = format!("{value}\n{dose}");
        status = format!("{status} · {dose}");
    }
    window.set_graphics_value_view(i32::try_from(view).unwrap_or(0));
    window.set_graphics_value_text(value.into());
    window.set_graphics_cursor_text(status.into());
    if state.dose_overlays.file().is_some() {
        window.set_graphics_dose(state.dose_section());
    }
}

/// What the renderer is asked to draw of one 2D view: the view, its image,
/// the window, how it is zoomed and panned, the output size in physical
/// pixels, and what is drawn over it, in order: the dose's colour wash and
/// isodose lines, the structures' contours, then the dashed lines. `fresh`
/// says its image is of its plane as it is now: false for a reformat left
/// behind its plane while the frame gate is shut ([`Reformatted::Stale`]).
struct ViewDraw {
    view: usize,
    fresh: bool,
    slice: SliceImage,
    window: WindowLevel,
    params: ViewParams,
    width: u32,
    height: u32,
    overlays: Vec<Overlay>,
}

/// What to draw of each 2D view in `window` now: the native slice, and
/// with a stack the two reformats. The views are sized to the viewports
/// first.
fn view_draws(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) -> Vec<ViewDraw> {
    use slint::ComponentHandle;

    let size = native_size(window);
    if size.is_empty() {
        return Vec::new();
    }
    let mut state = state.borrow_mut();
    let state = &mut *state;
    let Some(native) = state.natives.get_mut(state.stack) else {
        return Vec::new();
    };
    for view in 0..VIEWS {
        native.viewer.resize(view, size);
    }
    let PixelState::Loaded(pixels) = &state.pixels else {
        return Vec::new();
    };
    let scale = window.window().scale_factor();
    let shown = native.viewer.window.window;
    let colormap = if native.unit.suv {
        Colormap::Pet
    } else {
        Colormap::Gray
    };
    let invert = native.inverted(pixels);
    let drawn = state.overlays.drawn(&state.structures);
    let selected = state.selected.as_ref();
    let dose = state.dose_volume.as_ref().map(|volume| DoseDraw {
        volume,
        serial: state.dose_serial,
        overlays: &state.dose_overlays,
        selected: selected == Some(&Selected::Dose),
    });
    let now = (state.clock)();
    let pass = native.reformat_pass(now);
    let (mut resampled, mut stale) = (false, false);
    let mut draws = Vec::new();
    for view in 0..VIEWS {
        // The dose on a reformat follows its image: coarse while dragging,
        // and left as it is while the image is.
        let mut dose_pass = ReformatPass::FULL;
        let mut fresh = true;
        let (slice, spacing) = if view == NATIVE {
            let Some(slice) = native.slice_image(pixels, native.viewer.slice) else {
                continue;
            };
            let [between_rows, between_columns] = native.info.pixel_spacing;
            (slice, [between_columns, between_rows])
        } else {
            let Some((slice, grid, made)) = native.reformat_for(pixels, view, pass) else {
                continue;
            };
            match made {
                Reformatted::Resampled => {
                    resampled = true;
                    state.counts.resamples += 1;
                }
                Reformatted::Stale => {
                    stale = true;
                    fresh = false;
                }
                Reformatted::Cached => {}
            }
            dose_pass = ReformatPass {
                coarse: pass.coarse,
                may_resample: made != Reformatted::Stale,
            };
            (slice, grid.spacing)
        };
        let transform = native.viewer.views[view];
        let width = ((size.width * scale).round() as u32).max(1);
        let height = ((size.height * scale).round() as u32).max(1);
        let mut overlays = match &dose {
            Some(dose) => native.dose(
                view,
                scale,
                dose,
                dose_pass,
                &mut state.counts.isoline_traces,
            ),
            None => Vec::new(),
        };
        overlays.extend(native.contours(view, scale, height, &drawn, selected));
        overlays.extend(native.lines(view, scale).into_iter().map(Overlay::Dashed));
        draws.push(ViewDraw {
            view,
            fresh,
            slice,
            window: WindowLevel {
                center: shown.center as f32,
                width: shown.width as f32,
            },
            params: ViewParams {
                scale: [
                    transform.scale * spacing[0] as f32 * scale,
                    transform.scale * spacing[1] as f32 * scale,
                ],
                pan: [transform.pan.x * scale, transform.pan.y * scale],
                colormap,
                invert,
            },
            width,
            height,
            overlays,
        });
    }
    // One resample a frame while dragging: the gate shuts until the next.
    if pass.coarse && resampled {
        native.gate.resampled(now);
    }
    state.frame_wait = stale.then(|| native.gate.wait(now).max(1.0));
    draws
}

/// When the last draw left a reformat behind its plane, draws the views
/// again once the gate opens, unless input draws them first.
fn schedule_frame(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    use slint::ComponentHandle;

    let Some(wait) = state.borrow_mut().frame_wait.take() else {
        return;
    };
    let weak_state = Rc::downgrade(state);
    let weak_window = window.as_weak();
    state.borrow().frame_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_secs_f64(wait / 1000.0),
        move || {
            if let (Some(state), Some(window)) = (weak_state.upgrade(), weak_window.upgrade()) {
                draw_views(&state, &window);
            }
        },
    );
}

/// A line a 2D view draws over its image: a contour's or an isodose
/// line's, or the [`HALO`] under a selected one. What the views draw is
/// read from here, so a test checks it with or without a graphics adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnLine {
    /// The view: 0 Axial, 1 Coronal, 2 Sagittal.
    pub view: usize,
    /// Its colour.
    pub colour: [u8; 4],
    /// Its width, in logical pixels.
    pub width: f32,
    /// Its points, in patient mm.
    pub points: Vec<Vec3>,
    /// Whether its last point joins its first.
    pub closed: bool,
}

/// The lines each 2D view in `window` draws now over its image, in each
/// view's order: see [`DrawnLine`]. None before a series is loaded.
pub(crate) fn drawn_lines(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
) -> Vec<DrawnLine> {
    use slint::ComponentHandle;

    let draws = view_draws(state, window);
    let scale = window.window().scale_factor();
    let state = state.borrow();
    let Some(native) = state.native() else {
        return Vec::new();
    };
    draws
        .iter()
        .flat_map(|draw| {
            let frame = native.viewer.frame(draw.view);
            let transform = native.viewer.views[draw.view];
            draw.overlays.iter().filter_map(move |overlay| {
                let Overlay::Polyline(line) = overlay else {
                    return None;
                };
                let frame = frame.as_ref()?;
                Some(DrawnLine {
                    view: draw.view,
                    colour: line.colour,
                    width: line.width / scale,
                    points: line
                        .points
                        .iter()
                        .map(|(x, y)| {
                            let at = transform.to_image(Point::new(x / scale, y / scale));
                            frame.point(f64::from(at.x), f64::from(at.y))
                        })
                        .collect(),
                    closed: line.closed,
                })
            })
        })
        .collect()
}

/// Shows `image` in 2D view `view`.
fn show_view_image(window: &AppWindow, view: usize, image: Image) {
    match view {
        NATIVE => window.set_graphics_native_image(image),
        1 => window.set_graphics_coronal_image(image),
        _ => window.set_graphics_sagittal_image(image),
    }
}

/// `image` with `overlays` drawn over it, in order, as a Slint image.
fn with_overlays(mut image: RgbaImage, overlays: &[Overlay]) -> Image {
    for overlay in overlays {
        draw_overlay(&mut image, overlay);
    }
    slint_image(&image)
}

/// Draws the 2D views, when the renderer has started: the native slice in
/// the Axial viewport and, with a stack, the reformats in Coronal and
/// Sagittal; a view with nothing to draw is left black.
fn draw_views(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let draws = view_draws(state, window);
        schedule_frame(state, window);
        if draws.is_empty() {
            return;
        }
        // A frame, for the pilot gate's count, only when no reformat was
        // left behind its plane: a stale redraw shows nothing new.
        let fresh = draws.iter().all(|draw| draw.fresh);
        let mut drawn = [false; VIEWS];
        let shown = state.borrow();
        let Some(renderer) = shown.renderer() else {
            return;
        };
        for draw in draws {
            let rendered = renderer.render_view(
                &draw.slice,
                draw.window,
                draw.params,
                draw.width,
                draw.height,
            );
            if let Ok(image) = rendered {
                show_view_image(window, draw.view, with_overlays(image, &draw.overlays));
                drawn[draw.view] = true;
            }
        }
        for view in (0..VIEWS).filter(|view| !drawn[*view] && *view != NATIVE) {
            show_view_image(window, view, Image::default());
        }
        drop(shown);
        if drawn.contains(&true) && fresh {
            state.borrow_mut().counts.frames += 1;
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        use slint::ComponentHandle;
        // One draw at a time: a change while one is under way draws again
        // when it ends, with the views as they are then.
        let Some(renderer) = state.borrow_mut().renderer.take() else {
            state.borrow_mut().redraw_pending = true;
            return;
        };
        let draws = view_draws(state, window);
        schedule_frame(state, window);
        if draws.is_empty() {
            state.borrow_mut().renderer = Some(renderer);
            return;
        }
        let state = state.clone();
        let weak = window.as_weak();
        let generation = state.borrow().generation;
        wasm_bindgen_futures::spawn_local(async move {
            let mut images = Vec::new();
            for draw in &draws {
                let drawn = renderer
                    .render_view_async(
                        &draw.slice,
                        draw.window,
                        draw.params,
                        draw.width,
                        draw.height,
                    )
                    .await;
                images.push((draw.view, drawn));
            }
            state.borrow_mut().renderer = Some(renderer);
            let Some(window) = weak.upgrade() else {
                return;
            };
            if state.borrow().current(generation) {
                let mut drawn = [false; VIEWS];
                for ((view, image), draw) in images.into_iter().zip(&draws) {
                    if let Ok(image) = image {
                        show_view_image(&window, view, with_overlays(image, &draw.overlays));
                        drawn[view] = true;
                    }
                }
                for view in (0..VIEWS).filter(|view| !drawn[*view] && *view != NATIVE) {
                    show_view_image(&window, view, Image::default());
                }
                if drawn.contains(&true) && draws.iter().all(|draw| draw.fresh) {
                    state.borrow_mut().counts.frames += 1;
                }
            }
            if std::mem::take(&mut state.borrow_mut().redraw_pending) {
                draw_views(&state, &window);
            }
        });
    }
}

/// Starts the renderer and shows the test slice: on the desktop at once.
#[cfg(not(target_arch = "wasm32"))]
fn start(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let rendered = (state.borrow().start)();
    window.set_graphics_note(note_for(&rendered).into());
    if let Ok((renderer, image)) = rendered {
        window.set_graphics_image(slint_image(&image));
        state.borrow_mut().renderer = renderer;
        draw_views(state, window);
    }
}

/// Starts the renderer and shows the test slice: in the browser, once its
/// WebGPU answers, or the no-WebGPU panel at once when it has none.
#[cfg(target_arch = "wasm32")]
fn start(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    use sigiledit_render::RendererOptions;
    use slint::ComponentHandle;

    if web_gpu_state(webgpu_available(), None) == WebGpuState::Missing {
        window.set_webgpu_missing(true);
        return;
    }
    let state = state.clone();
    let weak = window.as_weak();
    wasm_bindgen_futures::spawn_local(async move {
        let renderer = Renderer::new_async(RendererOptions::default()).await;
        let Some(window) = weak.upgrade() else {
            return;
        };
        let renderer = match renderer {
            Ok(renderer) => renderer,
            Err(RenderError::NoAdapter) => {
                // `navigator.gpu` is there, but gives no adapter.
                window.set_webgpu_missing(web_gpu_state(true, Some(false)) == WebGpuState::Missing);
                return;
            }
            Err(error) => {
                window.set_graphics_note(note_for::<()>(&Err(error)).into());
                return;
            }
        };
        let drawn = draw_test_slice(&renderer).await;
        window.set_graphics_note(note_for(&drawn).into());
        if let Ok(image) = drawn {
            window.set_graphics_image(slint_image(&image));
            state.borrow_mut().renderer = Some(renderer);
            draw_views(&state, &window);
        }
    });
}

/// Whether the browser has WebGPU: `navigator.gpu` exists. Asks for no
/// adapter.
#[cfg(target_arch = "wasm32")]
pub fn webgpu_available() -> bool {
    web_sys::window()
        .map(|window| window.navigator())
        .is_some_and(|navigator| {
            js_sys::Reflect::has(&navigator, &wasm_bindgen::JsValue::from_str("gpu"))
                .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{BACKEND_READY, FakePicker, SessionDir, find, open_session};
    use crate::ui::{NoWebGpuStyle, Tokens};
    use slint::{ComponentHandle, Model};

    #[test]
    fn rendering_shows_no_note_and_no_adapter_shows_the_unavailable_note() {
        assert_eq!(note_for::<()>(&Ok(())), "");
        assert_eq!(
            note_for::<()>(&Err(RenderError::NoAdapter)),
            UNAVAILABLE_NOTE
        );
        assert_eq!(
            note_for::<()>(&Err(RenderError::Device("lost".into()))),
            UNAVAILABLE_NOTE
        );
    }

    // @req-1.18: a browser without WebGPU, or whose WebGPU gives no
    // adapter, gets the panel.
    #[test]
    fn the_panel_shows_without_navigator_gpu_or_without_an_adapter() {
        assert_eq!(web_gpu_state(false, None), WebGpuState::Missing);
        assert_eq!(web_gpu_state(false, Some(true)), WebGpuState::Missing);
        assert_eq!(web_gpu_state(true, Some(false)), WebGpuState::Missing);
        assert_eq!(web_gpu_state(true, None), WebGpuState::Viewports);
        assert_eq!(web_gpu_state(true, Some(true)), WebGpuState::Viewports);
    }

    #[test]
    fn a_rendered_image_becomes_a_slint_image_of_its_size() {
        let image = RgbaImage {
            width: 2,
            height: 1,
            pixels: vec![0, 0, 0, 255, 255, 255, 255, 255],
        };
        let shown = slint_image(&image);
        assert_eq!((shown.size().width, shown.size().height), (2, 1));
    }

    #[test]
    fn the_select_lists_the_image_series_and_keeps_the_one_chosen() {
        let dir = SessionDir::new("graphics-series");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let tree = sigiledit_model::tree::build(&session.workspace());

        let listed = image_series(&tree);
        let expected: Vec<_> = tree
            .series()
            .filter(|series| ["CT", "MR", "PT", "NM"].contains(&series.modality.as_str()))
            .map(|series| series.label.clone())
            .collect();
        assert!(!expected.is_empty(), "the session has an image series");
        assert_eq!(
            listed
                .iter()
                .map(|(_, label)| label.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(
            tree.series()
                .any(|series| series.modality.starts_with("RT")),
            "the session has RT objects, which are not listed"
        );

        let mut state = GraphicsState::new();
        assert_eq!(state.set_series(&tree), 0);
        assert_eq!(state.labels_model().row_count(), listed.len());
        assert_eq!(state.chosen(), None);
        let last = listed.len() - 1;
        state.choose(last);
        assert_eq!(state.chosen(), Some(&listed[last].0));
        assert_eq!(state.set_series(&tree), last);
        state.set_series(&PatientTree::default());
        assert_eq!(state.chosen(), None);
        assert_eq!(state.labels_model().row_count(), 0);
    }

    /// The files of each image series of `session`, in the select's order.
    fn listed_files(session: &crate::Session) -> Vec<Vec<sigiledit_model::FileId>> {
        let tree = sigiledit_model::tree::build(&session.workspace());
        image_series(&tree)
            .iter()
            .map(|(key, _)| {
                tree.find_series(key)
                    .unwrap()
                    .instances
                    .iter()
                    .map(|i| i.id)
                    .collect()
            })
            .collect()
    }

    fn loaded_files(session: &crate::Session) -> Vec<sigiledit_model::FileId> {
        match session.graphics().pixels() {
            PixelState::Loaded(pixels) => pixels.files.iter().map(|f| f.id).collect(),
            other => panic!("not loaded: {other:?}"),
        }
    }

    // @req-2.3: opening reads no pixels; choosing a series loads its
    // pixels, and only its.
    #[test]
    fn choosing_a_series_loads_its_pixels_and_only_its() {
        let dir = SessionDir::new("graphics-load");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(session.graphics().pixels(), &PixelState::Idle);
        let series = listed_files(&session);
        assert!(series.len() >= 2, "the session has two image series");
        let window = session.window();
        for (index, files) in series.iter().enumerate() {
            window.invoke_graphics_choose_series(index as i32);
            assert_eq!(&loaded_files(&session), files, "series {index}");
            assert!(!window.get_graphics_loading());
            assert_eq!(window.get_graphics_message(), "");
        }
        // Choosing the series shown again loads nothing again.
        let state = session.graphics();
        let generation = state.generation;
        drop(state);
        window.invoke_graphics_choose_series((series.len() - 1) as i32);
        assert_eq!(session.graphics().generation, generation);
        assert!(session.workspace().pending().is_empty());
    }

    #[test]
    fn progress_shows_while_loading_and_a_later_choice_drops_the_earlier() {
        let dir = SessionDir::new("graphics-progress");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let tree = sigiledit_model::tree::build(&session.workspace());
        let mut state = GraphicsState::new();
        state.set_series(&tree);
        assert_eq!(
            state.load_view(),
            (false, 0.0, String::new(), String::new())
        );

        let first = state.choose(0).unwrap();
        assert!(state.choose(0).is_none(), "already loading");
        assert!(state.take(PixelEvent::Progress {
            generation: first.generation,
            done: 1,
            total: 4,
        }));
        assert_eq!(
            state.load_view(),
            (true, 0.25, "Loading pixels… 1/4".to_owned(), String::new())
        );

        let second = state.choose(1).unwrap();
        assert!(second.generation > first.generation);
        for stale in [
            PixelEvent::Progress {
                generation: first.generation,
                done: 4,
                total: 4,
            },
            PixelEvent::Done {
                generation: first.generation,
                result: Ok(SeriesPixels::default()),
            },
        ] {
            assert!(!state.take(stale), "the first load's news is dropped");
        }
        assert_eq!(state.load_view().2, "Loading pixels… 0/0");
        assert!(state.take(PixelEvent::Done {
            generation: second.generation,
            result: Err("Pixels can't be shown: why.".into()),
        }));
        assert_eq!(
            state.load_view(),
            (
                false,
                0.0,
                String::new(),
                "Pixels can't be shown: why.".to_owned()
            )
        );
        // A failed series is loaded again when chosen again.
        let third = state.choose(1).unwrap();
        assert!(state.take(PixelEvent::Done {
            generation: third.generation,
            result: Ok(SeriesPixels::default()),
        }));
        assert_eq!(
            state.load_view(),
            (false, 0.0, String::new(), String::new())
        );
        // Closing the files drops the choice and the pixels.
        state.set_series(&PatientTree::default());
        assert_eq!(state.pixels(), &PixelState::Idle);
    }

    /// The index in the select of the first image series of `modality`.
    fn series_of(session: &crate::Session, modality: &str) -> i32 {
        let tree = sigiledit_model::tree::build(&session.workspace());
        image_series(&tree)
            .iter()
            .position(|(key, _)| tree.find_series(key).unwrap().modality == modality)
            .unwrap_or_else(|| panic!("a {modality} series")) as i32
    }

    /// The corpus's known-good objects whose names start with `prefix`.
    fn corpus(prefix: &str) -> Vec<test_corpus::CorpusFile> {
        test_corpus::generate(test_corpus::DEFAULT_SEED)
            .files
            .into_iter()
            .filter(|file| file.name.starts_with(prefix))
            .collect()
    }

    /// A session of `files`, in the Graphics tab at the minimum window,
    /// with series `modality` chosen and loaded.
    fn native_session(
        test: &str,
        files: Vec<test_corpus::CorpusFile>,
        modality: &str,
    ) -> (SessionDir, crate::Session) {
        let dir = SessionDir::with_files(test, files);
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        graphics_window(session.window());
        let index = series_of(&session, modality);
        session.window().invoke_graphics_choose_series(index);
        assert!(
            session.graphics().native().is_some(),
            "the native view is made"
        );
        (dir, session)
    }

    /// Where image point `at` of the native view is on screen.
    fn on_screen(session: &crate::Session, at: Point) -> Point {
        session.graphics().native().unwrap().viewer.views[NATIVE].to_screen(at)
    }

    fn hover(window: &AppWindow, at: Point) {
        window.invoke_graphics_view_pointer(0, 2, 3, at.x, at.y, false, false, false, false, false);
    }

    fn wheel(window: &AppWindow, dy: f32, shift: bool, control: bool) {
        let (x, y) = (
            window.get_graphics_native_width() / 2.0,
            window.get_graphics_native_height() / 2.0,
        );
        window.invoke_graphics_view_scrolled(0, x, y, 0.0, dy, shift, control, false);
    }

    // @req-11.1: the planning CT shows natively in the Axial viewport, in
    // HU, on the Soft tissue window, and the wheel scrolls it in the
    // acquired plane, slice by slice, with its position and index shown.
    #[test]
    fn the_native_view_scrolls_the_ct_and_reads_hu_under_the_cursor() {
        let dir = SessionDir::new("graphics-native-ct");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        graphics_window(window);
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        assert!(window.get_graphics_native_shown());
        assert_eq!(window.get_graphics_native_title(), "Axial");
        assert_eq!(window.get_graphics_position_text(), "z 0.0 mm · 1/3");
        assert_eq!(window.get_graphics_window_text(), "W 400 L 40");
        assert_eq!(window.get_graphics_slice_count(), 3);
        assert_eq!(window.get_graphics_chip_text(), "");
        assert!(!window.get_graphics_colour_bar());

        wheel(window, -WHEEL_NOTCH_PX, false, false);
        assert_eq!(window.get_graphics_position_text(), "z 2.0 mm · 2/3");
        assert_eq!(window.get_graphics_slice_index(), 1);
        wheel(window, -WHEEL_NOTCH_PX, true, false);
        assert_eq!(
            window.get_graphics_position_text(),
            "z 4.0 mm · 3/3",
            "Shift = 5, to the last"
        );
        window.invoke_graphics_slice_moved(0);
        assert_eq!(window.get_graphics_position_text(), "z 0.0 mm · 1/3");

        // The session's CT stores 1000 everywhere, Rescale Intercept −1024.
        // Its dose, one constant frame at z 0 and no prescription, is 100%
        // of its own maximum there (SE-72).
        hover(window, on_screen(&session, Point::new(3.5, 4.5)));
        assert_eq!(
            window.get_graphics_value_text(),
            "\u{2212}24 HU · interp. \u{2212}24.0 HU\n100.00% · interp. 100.00%"
        );
        assert_eq!(
            window.get_graphics_cursor_text(),
            "Cursor (\u{2212}5.0, \u{2212}4.0, 0.0) mm · voxel (3, 4, 1) · \u{2212}24 HU · interp. \u{2212}24.0 HU · 100.00% · interp. 100.00%"
        );
        window.invoke_graphics_view_left(0);
        assert_eq!(window.get_graphics_value_text(), "");
        assert_eq!(window.get_graphics_cursor_text(), "");

        // Ctrl+wheel zooms the Axial view only; double-click fits again.
        let fitted = session.graphics().native().unwrap().viewer.views;
        wheel(window, WHEEL_NOTCH_PX, false, true);
        let zoomed = session.graphics().native().unwrap().viewer.views;
        assert!(zoomed[0].scale > fitted[0].scale);
        assert_eq!(&zoomed[1..], &fitted[1..]);
        window.invoke_graphics_view_double_clicked(0, 5.0, 5.0);
        assert!(session.graphics().native().unwrap().viewer.views[0].fitted);
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    #[test]
    fn shift_drag_changes_the_shared_window_and_esc_cancels_it() {
        let dir = SessionDir::new("graphics-native-wl");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        graphics_window(window);
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        let press = |view: i32, kind: i32, x: f32, shift: bool| {
            window.invoke_graphics_view_pointer(
                view, kind, 0, x, 50.0, shift, false, false, false, false,
            );
        };
        // In the Coronal view: the window every 2D view shows changes.
        press(1, 0, 50.0, true);
        press(1, 2, 150.0, true);
        press(1, 1, 150.0, true);
        assert_eq!(window.get_graphics_window_text(), "W 600 L 40");
        // Esc during a drag puts it back; with no drag, Esc is not taken.
        press(0, 0, 50.0, true);
        press(0, 2, 150.0, true);
        assert_eq!(window.get_graphics_window_text(), "W 900 L 40");
        assert!(key(window, 0, ESCAPE));
        assert_eq!(window.get_graphics_window_text(), "W 600 L 40");
        press(0, 1, 150.0, true);
        assert!(!key(window, 0, ESCAPE));
    }

    const ESCAPE: &str = "\u{1b}";

    /// Presses the key of `text` in view `view`, with no modifier; gives
    /// whether the view took it.
    fn key(window: &AppWindow, view: i32, text: &str) -> bool {
        window.invoke_graphics_view_key(view, text.into(), false, false, false, false)
    }

    #[test]
    fn key_events_are_read_as_the_key_maps_keys() {
        use slint::platform::Key;
        let text = |key: Key| SharedString::from(key).to_string();
        assert_eq!(key_name(&text(Key::Escape)), Some(KeyName::Escape));
        assert_eq!(key_name(&text(Key::Tab)), Some(KeyName::Tab));
        assert_eq!(key_name(&text(Key::Backtab)), Some(KeyName::BackTab));
        assert_eq!(key_name(&text(Key::LeftArrow)), Some(KeyName::Left));
        assert_eq!(key_name(&text(Key::RightArrow)), Some(KeyName::Right));
        assert_eq!(key_name(&text(Key::UpArrow)), Some(KeyName::Up));
        assert_eq!(key_name(&text(Key::DownArrow)), Some(KeyName::Down));
        assert_eq!(key_name("z"), Some(KeyName::Char('z')));
        assert_eq!(key_name("?"), Some(KeyName::Char('?')));
        // The slice keys (SE-70).
        assert_eq!(key_name(&text(Key::PageUp)), Some(KeyName::PageUp));
        assert_eq!(key_name(&text(Key::PageDown)), Some(KeyName::PageDown));
        assert_eq!(key_name(&text(Key::Home)), Some(KeyName::Home));
        assert_eq!(key_name(&text(Key::End)), Some(KeyName::End));
        assert_eq!(key_name(&text(Key::Insert)), None, "not a view's key");
        assert_eq!(key_name(&text(Key::Return)), None);
        assert_eq!(key_name("ab"), None);
        assert_eq!(key_name(""), None);
    }

    #[test]
    fn tab_leaves_the_views_only_where_it_would_wrap() {
        assert!(!tab_leaves_views(0, 1));
        assert!(!tab_leaves_views(1, 1));
        assert!(tab_leaves_views(VIEWS - 1, 1));
        assert!(tab_leaves_views(0, -1));
        assert!(!tab_leaves_views(1, -1));
        assert!(!tab_leaves_views(VIEWS - 1, -1));
    }

    // SE-69b: the views' keys, through the window's key callback.
    #[test]
    fn keys_zoom_fit_choose_presets_and_the_active_view() {
        let (_dir, session) = native_session("graphics-keys", corpus("good/ct-"), "CT");
        let window = session.window();
        let views = || session.graphics().native().unwrap().viewer.views;
        let fitted = views();
        // No cursor in the view: Z zooms about its centre.
        assert!(key(window, 0, "z"));
        let zoomed = views()[0];
        assert!((zoomed.scale / fitted[0].scale - 1.15).abs() < 1e-4);
        let centre = Point::new(
            window.get_graphics_native_width() / 2.0,
            window.get_graphics_native_height() / 2.0,
        );
        assert!(
            zoomed.to_image(centre).distance(fitted[0].to_image(centre)) < 1e-3,
            "the centre stays put"
        );
        assert!(key(window, 0, "X"));
        assert!((views()[0].scale - fitted[0].scale).abs() < 1e-4);
        // With the cursor in the view, Z zooms about it.
        let at = Point::new(20.0, 30.0);
        hover(window, at);
        key(window, 0, "z");
        let image_at = fitted[0].to_image(at);
        assert!(views()[0].to_image(at).distance(image_at) < 1e-3);
        // Shift + → pans a tenth of the view.
        let before = views()[0].pan.x;
        assert!(window.invoke_graphics_view_key(
            0,
            SharedString::from(slint::platform::Key::RightArrow),
            true,
            false,
            false,
            false
        ));
        let tenth = window.get_graphics_native_width() / 10.0;
        assert!((views()[0].pan.x - before - tenth).abs() < 1e-3);
        assert!(key(window, 0, "f"));
        assert!(views()[0].fitted);

        // 1–5 and 0: the presets, for every view.
        for (digit, text) in [
            ("2", "W 1500 L \u{2212}600"),
            ("3", "W 2000 L 400"),
            ("4", "W 80 L 40"),
            ("5", "W 350 L 50"),
            ("1", "W 400 L 40"),
        ] {
            assert!(key(window, 1, digit), "{digit}");
            assert_eq!(window.get_graphics_window_text(), text, "{digit}");
        }
        assert!(key(window, 0, "0"), "taken, though the CT has no window");
        assert_eq!(window.get_graphics_window_text(), "W 400 L 40");

        // Tab, Q and E: the active view.
        assert_eq!(window.get_graphics_active_view(), 0);
        let tab = SharedString::from(slint::platform::Key::Tab);
        assert!(window.invoke_graphics_view_key(0, tab.clone(), false, false, false, false));
        assert_eq!(window.get_graphics_active_view(), 1);
        key(window, 1, "e");
        assert_eq!(window.get_graphics_active_view(), 2);
        key(window, 2, "q");
        key(window, 1, "q");
        assert_eq!(window.get_graphics_active_view(), 0);
        // Each change of the active view by key raises the focus count, so
        // the newly active view takes focus.
        let raised = window.get_graphics_focus_serial();
        assert!(raised >= 4, "{raised}");
        // Tab where it would wrap (from Sagittal) and Shift + Tab from
        // Axial are left to focus navigation, so the views can be left;
        // Q and E still wrap.
        let back =
            |view| window.invoke_graphics_view_key(view, tab.clone(), true, false, false, false);
        assert!(!back(0), "Shift + Tab from Axial leaves the views");
        assert_eq!(window.get_graphics_active_view(), 0);
        assert!(key(window, 0, "q"));
        assert_eq!(window.get_graphics_active_view(), 2, "Q wraps");
        assert!(!window.invoke_graphics_view_key(2, tab.clone(), false, false, false, false));
        assert_eq!(window.get_graphics_active_view(), 2, "Tab leaves the views");
        assert!(back(2));
        assert_eq!(window.get_graphics_active_view(), 1);
        assert!(key(window, 1, "e"));
        assert!(key(window, 2, "e"));
        assert_eq!(window.get_graphics_active_view(), 0, "E wraps");
        assert_eq!(window.get_graphics_focus_serial(), raised + 4);
        // A key with Ctrl is the menus', never the view's; nor is a key the
        // views do not use.
        assert!(!window.invoke_graphics_view_key(0, "z".into(), false, true, false, false));
        assert!(!key(window, 0, "b"));
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    // SE-69b: W turns the W/L tool on; a plain drag then changes the window,
    // and the pointer shows it.
    #[test]
    fn the_wl_tool_makes_a_plain_drag_change_the_window_and_esc_cancels_it() {
        let (_dir, session) = native_session("graphics-wl-tool", corpus("good/ct-"), "CT");
        let window = session.window();
        let cursors = || {
            window
                .get_graphics_view_cursors()
                .iter()
                .collect::<Vec<_>>()
        };
        assert_eq!(cursors(), [0, 0, 0], "open hands");
        assert!(key(window, 0, "w"));
        assert!(window.get_graphics_wl_tool());
        assert_eq!(cursors(), [2, 2, 2], "the W/L cursor");
        let press = |kind: i32, x: f32| {
            window.invoke_graphics_view_pointer(
                0, kind, 0, x, 50.0, false, false, false, false, false,
            );
        };
        press(0, 50.0);
        press(2, 150.0);
        assert_eq!(window.get_graphics_window_text(), "W 600 L 40");
        assert!(key(window, 0, ESCAPE), "cancels the drag");
        assert_eq!(window.get_graphics_window_text(), "W 400 L 40");
        press(1, 150.0);
        // The toolbar's button turns it off; a plain drag pans again, with
        // a closed hand while it does.
        window.invoke_graphics_view_tool(0);
        assert!(!window.get_graphics_wl_tool());
        press(0, 50.0);
        press(2, 150.0);
        assert_eq!(cursors(), [1, 0, 0]);
        assert_eq!(window.get_graphics_window_text(), "W 400 L 40");
        press(1, 150.0);
        assert_eq!(cursors(), [0, 0, 0]);
    }

    // SE-69b: the toolbar's +, −, Fit and the context menu.
    #[test]
    fn the_toolbar_zooms_fits_and_a_right_click_opens_the_menu() {
        let (_dir, session) = native_session("graphics-toolbar", corpus("good/ct-"), "CT");
        let window = session.window();
        let scale = || session.graphics().native().unwrap().viewer.views[0].scale;
        let fitted = scale();
        window.invoke_graphics_view_zoom(0, 1);
        assert!((scale() / fitted - 1.15).abs() < 1e-4);
        window.invoke_graphics_view_zoom(0, -1);
        window.invoke_graphics_view_zoom(0, 1);
        window.invoke_graphics_view_fit(0);
        assert!(session.graphics().native().unwrap().viewer.views[0].fitted);
        // A toolbar button makes its view active.
        window.invoke_graphics_view_fit(2);
        assert_eq!(window.get_graphics_active_view(), 2);

        assert_eq!(window.get_graphics_menu_serial(), 0);
        let right = |kind: i32| {
            window.invoke_graphics_view_pointer(
                0, kind, 2, 40.0, 60.0, false, false, false, false, false,
            );
        };
        right(0);
        right(1);
        assert_eq!(window.get_graphics_menu_serial(), 1);
        assert_eq!(window.get_graphics_menu_view(), 0);
        assert_eq!(
            (window.get_graphics_menu_x(), window.get_graphics_menu_y()),
            (40.0, 60.0)
        );
        assert_eq!(window.get_graphics_active_view(), 0, "pressed, made active");
    }

    // SE-69b: the shortcut card opens from ? and H and the toolbar's ?, on
    // the tab of the input just used; ?, → and ← cycle it; Esc, × and a
    // click in a view close it, and it keeps its tab.
    #[test]
    fn the_shortcut_card_opens_cycles_and_closes() {
        let (_dir, session) = native_session("graphics-card", corpus("good/ct-"), "CT");
        let window = session.window();
        let rows = || {
            window
                .get_graphics_shortcuts_rows()
                .iter()
                .map(|row| (row.name.to_string(), row.text.to_string()))
                .collect::<Vec<_>>()
        };
        let expected = |tab: Tab| {
            shortcuts::rows(tab)
                .into_iter()
                .map(|row| (row.name.to_owned(), row.text.to_owned()))
                .collect::<Vec<_>>()
        };
        assert!(!window.get_graphics_shortcuts_open());
        assert!(key(window, 0, "?"));
        assert!(window.get_graphics_shortcuts_open());
        assert_eq!(window.get_graphics_shortcuts_tab(), 1, "Keys, after a key");
        assert_eq!(rows(), expected(Tab::Keys));
        key(window, 0, "?");
        assert_eq!(window.get_graphics_shortcuts_tab(), 2);
        assert_eq!(rows(), expected(Tab::Touch));
        let arrow = |key: slint::platform::Key| {
            window.invoke_graphics_view_key(0, SharedString::from(key), false, false, false, false)
        };
        assert!(arrow(slint::platform::Key::RightArrow));
        assert_eq!(window.get_graphics_shortcuts_tab(), 0);
        assert!(arrow(slint::platform::Key::LeftArrow));
        assert_eq!(window.get_graphics_shortcuts_tab(), 2);
        // The views still take their keys while it is open.
        assert!(key(window, 0, "3"));
        assert_eq!(window.get_graphics_window_text(), "W 2000 L 400");
        assert!(key(window, 0, ESCAPE));
        assert!(!window.get_graphics_shortcuts_open());
        // Esc with no card and no drag is not taken.
        assert!(!key(window, 0, ESCAPE));

        // H, by keys again: the tab it last showed.
        assert!(key(window, 0, "H"));
        assert_eq!(window.get_graphics_shortcuts_tab(), 2);
        window.invoke_graphics_shortcuts_close();
        assert!(!window.get_graphics_shortcuts_open());

        // The toolbar's ?, clicked: Mouse.
        window.invoke_graphics_view_help(0, false);
        assert!(window.get_graphics_shortcuts_open());
        assert_eq!(
            window.get_graphics_shortcuts_tab(),
            0,
            "Mouse, after a click"
        );
        assert_eq!(rows(), expected(Tab::Mouse));
        window.invoke_graphics_shortcuts_select(1);
        assert_eq!(window.get_graphics_shortcuts_tab(), 1);
        // A press in a view closes it, and goes on to the view.
        window.invoke_graphics_view_pointer(1, 0, 0, 5.0, 5.0, false, false, false, false, false);
        assert!(!window.get_graphics_shortcuts_open());
        assert_eq!(window.get_graphics_active_view(), 1);
        window.invoke_graphics_view_pointer(1, 1, 0, 5.0, 5.0, false, false, false, false, false);
        // Tapped by a finger: Touch.
        window.invoke_graphics_view_help(1, true);
        assert_eq!(window.get_graphics_shortcuts_tab(), 2);
    }

    /// The PET files of `session`.
    fn pet_files(session: &crate::Session) -> Vec<sigiledit_model::FileId> {
        session
            .workspace()
            .files()
            .iter()
            .filter(|f| f.location.file_name().starts_with("pet-"))
            .map(|f| f.id)
            .collect()
    }

    /// Deletes the top-level `tag` of each of `files`, as the user does.
    fn delete_tag(session: &crate::Session, files: &[sigiledit_model::FileId], tag: u32) {
        let edits = files
            .iter()
            .map(|&file| sigiledit_model::Edit::DeleteElement {
                file,
                path: sigiledit_model::ElementPath::top(tag),
            })
            .collect();
        session
            .apply(
                sigiledit_model::CommandKind::DeleteElement,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
    }

    // The owner's comment on SE-69b: an edit to a header of the loaded PET
    // series shows at once, without loading its pixels again, keeping the
    // slice and the zoom; an edit to another series changes nothing.
    #[test]
    fn a_header_edit_to_the_loaded_series_shows_at_once() {
        let mut files = corpus("good/pet-");
        files.extend(corpus("good/ct-"));
        let (_dir, session) = native_session("graphics-refresh", files, "PT");
        let window = session.window();
        assert_eq!(window.get_graphics_native_title(), "PET · SUVbw");
        window.invoke_graphics_slice_moved(1);
        window.invoke_graphics_view_zoom(0, 1);
        let generation = session.graphics().generation;
        let kept = || {
            let state = session.graphics();
            let viewer = &state.native().unwrap().viewer;
            (viewer.slice, viewer.views)
        };
        let before = kept();

        // An edit to the CT changes nothing here.
        let ct: Vec<_> = session
            .workspace()
            .files()
            .iter()
            .filter(|f| f.location.file_name().starts_with("ct-"))
            .map(|f| f.id)
            .collect();
        let info = session.graphics().native().unwrap().info.clone();
        delete_tag(&session, &ct, 0x0018_0060);
        assert_eq!(session.graphics().native().unwrap().info, info);
        assert_eq!(window.get_graphics_native_title(), "PET · SUVbw");

        // Patient's Weight deleted from the PET: stored units at once.
        delete_tag(&session, &pet_files(&session), 0x0010_1030);
        assert_eq!(window.get_graphics_native_title(), "PET · Bq/ml");
        assert_eq!(
            window.get_graphics_chip_text(),
            "No SUV: Patient's Weight missing"
        );
        assert!(!window.get_graphics_colour_bar());
        assert_eq!(session.graphics().generation, generation, "no reload");
        assert!(matches!(session.graphics().pixels(), PixelState::Loaded(_)));
        assert_eq!(kept(), before, "the slice and zoom are kept");
        assert_eq!(
            session.graphics().native().unwrap().viewer.window.choice,
            WindowChoice::Auto,
            "Auto again, in the new unit"
        );

        // Undone: SUVbw again.
        assert!(session.undo());
        assert_eq!(window.get_graphics_native_title(), "PET · SUVbw");
        assert_eq!(window.get_graphics_chip_text(), "");
        assert_eq!(session.graphics().generation, generation);
        assert_eq!(kept(), before);
    }

    /// Rows of each frame of the chosen series' pixels, once loaded.
    fn loaded_rows(session: &crate::Session) -> Option<Vec<u16>> {
        match session.graphics().pixels() {
            PixelState::Loaded(pixels) => Some(pixels.frames().map(|frame| frame.rows).collect()),
            _ => None,
        }
    }

    /// Sets Rows of every file of `session` whose name starts with
    /// `prefix` to `rows`, as one edit.
    fn set_rows(session: &crate::Session, prefix: &str, rows: u16) {
        let edits = session
            .workspace()
            .files()
            .iter()
            .filter(|f| f.location.file_name().starts_with(prefix))
            .map(|f| sigiledit_model::Edit::SetValue {
                file: f.id,
                path: sigiledit_model::ElementPath::top(0x0028_0010),
                value: rows.to_le_bytes().to_vec(),
                overridden: false,
            })
            .collect();
        session
            .apply(
                sigiledit_model::CommandKind::SetValue,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
    }

    // The owner's decision on PR 411's review: an edit to Rows leaves the
    // pixels decoded with the old Rows meaningless, so they are decoded
    // again with the new; never shown cut to the new size.
    #[test]
    fn an_edit_to_rows_loads_the_pixels_again() {
        let (_dir, session) = native_session("graphics-refresh-rows", corpus("good/ct-"), "CT");
        let generation = session.graphics().generation;
        let before = loaded_rows(&session).expect("loaded");
        let new = before[0] / 2;
        set_rows(&session, "ct-", new);
        assert!(
            session.graphics().generation > generation,
            "the pixels are loaded again"
        );
        assert_eq!(
            loaded_rows(&session),
            Some(vec![new; before.len()]),
            "decoded with the new Rows"
        );
        assert_eq!(
            session
                .graphics()
                .native()
                .expect("a native view")
                .info
                .rows,
            usize::from(new)
        );

        // Undone: loaded again with the old Rows.
        let generation = session.graphics().generation;
        assert!(session.undo());
        assert!(session.graphics().generation > generation);
        assert_eq!(loaded_rows(&session), Some(before));
        assert!(session.graphics().native().is_some());
    }

    // PR 411's review: a wrong Rows whose pixels fail to decode does not
    // leave the series failed once it is undone or corrected.
    #[test]
    fn a_series_that_failed_after_an_edit_to_rows_loads_once_it_is_undone_or_corrected() {
        let (_dir, session) = native_session("graphics-refresh-failed", corpus("good/ct-"), "CT");
        let before = loaded_rows(&session).expect("loaded");
        let failed =
            |session: &crate::Session| matches!(session.graphics().pixels(), PixelState::Failed(_));

        // Twice the Rows: the pixel data is too short for them.
        set_rows(&session, "ct-", before[0] * 2);
        assert!(failed(&session), "{:?}", session.graphics().pixels());

        assert!(session.undo());
        assert_eq!(loaded_rows(&session), Some(before.clone()), "undone");
        assert!(session.graphics().native().is_some());

        assert!(session.redo());
        assert!(failed(&session), "{:?}", session.graphics().pixels());
        set_rows(&session, "ct-", before[0]);
        assert_eq!(loaded_rows(&session), Some(before), "corrected");
        assert!(session.graphics().native().is_some());
    }

    // PR 411's review: an edit to Rows while the series is still loading
    // replaces that load, which would decode with the old Rows, by one
    // with the new.
    #[test]
    fn an_edit_to_rows_while_loading_replaces_the_load() {
        let dir = SessionDir::new("graphics-refresh-loading");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let workspace = session.workspace();
        let tree = sigiledit_model::tree::build(&workspace);
        let mut state = GraphicsState::new();
        state.set_series(&tree);
        let first = state.choose(0).unwrap();
        let ids: Vec<_> = tree
            .find_series(&first.key)
            .unwrap()
            .instances
            .iter()
            .map(|instance| instance.id)
            .collect();
        let info = SeriesInfo::read(&workspace, &ids);
        state.set_loading_info(first.generation, info.clone());
        let wanted = state.still_wanted();

        let mut edited = info.clone();
        edited.rows /= 2;
        let Refreshed::Reload(again) = state.refresh_info(edited) else {
            panic!("loaded again");
        };
        assert_eq!(again.key, first.key);
        assert!(again.generation > first.generation);
        assert!(!wanted(first.generation), "the first load stops");
        assert!(
            !state.take(PixelEvent::Done {
                generation: first.generation,
                result: Ok(SeriesPixels::default()),
            }),
            "its pixels are dropped"
        );
        assert!(matches!(state.pixels(), PixelState::Loading { .. }));
    }

    #[test]
    fn refreshing_keeps_a_window_set_by_hand() {
        let mut files = corpus("good/pet-");
        files.extend(corpus("good/ct-"));
        let (_dir, session) = native_session("graphics-refresh-window", files, "PT");
        let window = session.window();
        window.invoke_graphics_view_pointer(0, 0, 0, 50.0, 50.0, true, false, false, false, false);
        window.invoke_graphics_view_pointer(0, 2, 0, 90.0, 50.0, true, false, false, false, false);
        window.invoke_graphics_view_pointer(0, 1, 0, 90.0, 50.0, true, false, false, false, false);
        let custom = session.graphics().native().unwrap().viewer.window;
        assert_eq!(custom.choice, WindowChoice::Custom);
        delete_tag(&session, &pet_files(&session), 0x0010_1030);
        assert_eq!(window.get_graphics_native_title(), "PET · Bq/ml");
        assert_eq!(session.graphics().native().unwrap().viewer.window, custom);
    }

    // SE-69b: the toolbar sits at the top right of each 2D view, clear of
    // the title, the position and NM's selectors, and the shortcut card
    // over the bottom of the views, in both themes at the minimum window.
    #[test]
    fn the_toolbar_and_the_card_fit_the_views_in_both_themes_at_the_minimum_window() {
        let (_dir, session) = native_session(
            "graphics-toolbar-layout",
            vec![test_corpus::gated_nm(test_corpus::DEFAULT_SEED)],
            "NM",
        );
        let window = session.window();
        window.invoke_graphics_view_help(0, false);
        let rect = |element: &i_slint_backend_testing::ElementHandle| {
            let (at, size) = (element.absolute_position(), element.size());
            (at.x, at.y, at.x + size.width, at.y + size.height)
        };
        let inside = |inner: (f32, f32, f32, f32), outer: (f32, f32, f32, f32)| {
            inner.0 >= outer.0 - 0.5
                && inner.1 >= outer.1 - 0.5
                && inner.2 <= outer.2 + 0.5
                && inner.3 <= outer.3 + 0.5
        };
        let apart = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
            a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1
        };
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let axial = rect(&find(window, "Axial view"));
            let buttons = [
                "Window/level tool",
                "Zoom in",
                "Zoom out",
                "Fit",
                "More",
                "Shortcuts",
            ]
            .map(|label| {
                let shown =
                    i_slint_backend_testing::ElementHandle::find_by_accessible_label(window, label)
                        .find(|button| inside(rect(button), axial))
                        .unwrap_or_else(|| panic!("{label} in the Axial view"));
                let r = rect(&shown);
                assert_eq!((r.2 - r.0, r.3 - r.1), (28.0, 28.0), "{label}");
                r
            });
            // In order, left to right, at the top right.
            for pair in buttons.windows(2) {
                assert!(pair[0].2 <= pair[1].0);
            }
            assert!(buttons[5].2 > axial.2 - 20.0 && buttons[0].1 < axial.1 + 12.0);
            let toolbar = (buttons[0].0, buttons[0].1, buttons[5].2, buttons[5].3);
            for label in [
                "NM · multi-frame".to_owned(),
                "Detector".to_owned(),
                "Energy window".to_owned(),
                "Gate".to_owned(),
                window.get_graphics_position_text().to_string(),
                "Axial slice".to_owned(),
            ] {
                let shown = rect(&find(window, &label));
                assert!(inside(shown, axial), "{label}");
                assert!(apart(shown, toolbar), "{label} is clear of the toolbar");
            }
            // The card: over the bottom of the views, inside them, leaving
            // their tops free.
            let card = rect(&find(window, "Keyboard and mouse shortcuts"));
            let three_d = rect(&find(window, "3D view"));
            let views = (axial.0, axial.1, three_d.2, three_d.3);
            assert!(inside(card, views));
            assert!(card.1 > (views.1 + views.3) / 2.0, "the bottom half");
            for label in ["Mouse", "Keys", "Touch", "Close shortcuts"] {
                assert!(inside(rect(&find(window, label)), card), "{label}");
            }
        }
        // Its colours are fixed: the same in both themes.
        let tokens = window.global::<Tokens>();
        let style = |tokens: &Tokens| {
            (
                tokens.get_viewport_button(),
                tokens.get_viewport_button_hover(),
                tokens.get_viewport_button_on(),
                tokens.get_viewport_card(),
                tokens.get_viewport_line(),
            )
        };
        tokens.set_dark(false);
        let light = style(&tokens);
        tokens.set_dark(true);
        assert_eq!(light, style(&tokens));
    }

    // @req-11.1: the toolbar's *W/L: …* menu picks a preset for every 2D
    // view of the series, and names where the window came from.
    #[test]
    fn the_window_menu_picks_a_preset() {
        let dir = SessionDir::new("graphics-native-presets");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        graphics_window(window);
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        assert_eq!(window.get_graphics_window_choice(), "Soft tissue");
        assert_eq!(window.get_graphics_window_choice_index(), 0);
        let rows: Vec<String> = window
            .get_graphics_window_choices()
            .iter()
            .map(|row| row.to_string())
            .collect();
        assert_eq!(
            rows,
            [
                "Soft tissue",
                "Lung",
                "Bone",
                "Brain",
                "Abdomen",
                "From file (none in this series)"
            ]
        );
        assert!(!window.get_graphics_window_from_file());

        window.invoke_graphics_choose_window(2);
        assert_eq!(window.get_graphics_window_text(), "W 2000 L 400");
        assert_eq!(window.get_graphics_window_choice(), "Bone");
        assert_eq!(window.get_graphics_window_choice_index(), 2);
        assert_eq!(
            session.graphics().native().unwrap().viewer.window.window,
            window_level::WindowLevel::new(400.0, 2000.0)
        );

        // The CT has no window of its own: *From file* changes nothing.
        window.invoke_graphics_choose_window(5);
        assert_eq!(window.get_graphics_window_text(), "W 2000 L 400");

        // A drag makes it Custom, which no row is.
        let press = |kind: i32, x: f32| {
            window.invoke_graphics_view_pointer(
                0, kind, 0, x, 50.0, true, false, false, false, false,
            );
        };
        press(0, 50.0);
        press(2, 150.0);
        press(1, 150.0);
        assert_eq!(window.get_graphics_window_choice(), "Custom");
        assert_eq!(window.get_graphics_window_choice_index(), -1);
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    #[test]
    fn the_window_menu_offers_the_files_window_when_there_is_one() {
        assert_eq!(window_choices(true)[5], "From file");
        assert_eq!(window_choices(true).len(), window_level::PRESETS.len() + 1);
    }

    // @req-1.19 @req-11.24: PET with every SUV tag shows SUVbw, with the
    // colour bar; without some, its stored unit and a note naming every
    // missing tag.
    #[test]
    fn pet_shows_suv_or_its_stored_unit_with_a_note() {
        let mut files = corpus("good/pet-");
        files.extend(corpus("good/ct-"));
        let (_dir, session) = native_session("graphics-native-pet", files, "PT");
        let window = session.window();
        assert_eq!(window.get_graphics_native_title(), "PET · SUVbw");
        assert!(window.get_graphics_colour_bar());
        assert_eq!(window.get_graphics_chip_text(), "");
        let stored = match session.graphics().pixels() {
            PixelState::Loaded(pixels) => pixels.files[0].frames[0].values.get(4 * 16 + 3).unwrap(),
            other => panic!("{other:?}"),
        };
        hover(window, on_screen(&session, Point::new(3.5, 4.5)));
        let suv = stored as f64 * test_corpus::PET_SUV_FACTOR;
        assert_eq!(
            window.get_graphics_value_text(),
            format!("{suv:.2} SUVbw · interp. {suv:.2} SUVbw")
        );

        // Weight and Series Time deleted: stored units, both named.
        let ids: Vec<_> = session
            .workspace()
            .files()
            .iter()
            .filter(|f| f.location.file_name().starts_with("pet-"))
            .map(|f| f.id)
            .collect();
        let edits = ids
            .iter()
            .flat_map(|&file| {
                [0x0010_1030, 0x0008_0031].map(|tag| sigiledit_model::Edit::DeleteElement {
                    file,
                    path: sigiledit_model::ElementPath::top(tag),
                })
            })
            .collect();
        session
            .apply(
                sigiledit_model::CommandKind::DeleteElement,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
        // Chosen again, it loads again with the edited headers.
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        window.invoke_graphics_choose_series(series_of(&session, "PT"));
        assert_eq!(window.get_graphics_native_title(), "PET · Bq/ml");
        assert!(!window.get_graphics_colour_bar());
        assert!(window.get_graphics_chip_warning());
        assert_eq!(
            window.get_graphics_chip_text(),
            "No SUV: Patient's Weight and Series Time missing"
        );
        hover(window, on_screen(&session, Point::new(3.5, 4.5)));
        assert_eq!(
            window.get_graphics_value_text(),
            format!("{stored} Bq/ml · interp. {stored}.0 Bq/ml")
        );
    }

    // @req-1.19: an NM image's frames are chosen by detector, energy window
    // and gate, and the chip says which is shown.
    #[test]
    fn nm_frames_are_chosen_by_detector_energy_window_and_gate() {
        let (_dir, session) = native_session(
            "graphics-native-nm",
            vec![test_corpus::gated_nm(test_corpus::DEFAULT_SEED)],
            "NM",
        );
        let window = session.window();
        assert_eq!(window.get_graphics_native_title(), "NM · multi-frame");
        let names =
            |model: ModelRc<SharedString>| model.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            names(window.get_graphics_nm_detectors()),
            ["Detector 1", "Detector 2"]
        );
        assert_eq!(
            names(window.get_graphics_nm_energy_windows()),
            ["Energy window 1"]
        );
        assert_eq!(names(window.get_graphics_nm_gates()), ["Gate 1", "Gate 2"]);
        assert_eq!(
            window.get_graphics_chip_text(),
            "Detector 1 · Energy window 1 · Gate 1 · Frame 1 / 4"
        );
        window.invoke_graphics_nm_choose(0, 1);
        assert_eq!(
            window.get_graphics_chip_text(),
            "Detector 2 · Energy window 1 · Gate 1 · Frame 3 / 4"
        );
        assert_eq!(window.get_graphics_nm_detector_index(), 1);
        window.invoke_graphics_nm_choose(2, 1);
        assert_eq!(
            window.get_graphics_chip_text(),
            "Detector 2 · Energy window 1 · Gate 2 · Frame 4 / 4"
        );
        assert_eq!(window.get_graphics_nm_gate_index(), 1);
        assert_eq!(window.get_graphics_position_text(), "4/4");
    }

    // The readouts, the chip and the slider sit inside the Axial viewport
    // and read alike in both themes at the minimum window.
    #[test]
    fn the_readouts_fit_the_axial_view_in_both_themes_at_the_minimum_window() {
        let (_dir, session) = native_session("graphics-native-themes", corpus("good/pet-"), "PT");
        let window = session.window();
        // A warning chip too: the note is the longest text.
        window.set_graphics_chip_text(
            "No SUV: Radiopharmaceutical Start Time, Patient's Weight and Decay Correction missing"
                .into(),
        );
        window.set_graphics_chip_warning(true);
        hover(window, on_screen(&session, Point::new(3.5, 4.5)));
        let value = window.get_graphics_value_text().to_string();
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let view = find(window, "Axial view");
            let (v_at, v_size) = (view.absolute_position(), view.size());
            for label in [
                "z 0.0 mm · 1/2".to_owned(),
                window.get_graphics_window_text().to_string(),
                value.clone(),
                window.get_graphics_chip_text().to_string(),
                "Axial slice".to_owned(),
            ] {
                let shown = find(window, &label);
                let (at, size) = (shown.absolute_position(), shown.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{label}");
                assert!(
                    at.x >= v_at.x && at.x + size.width <= v_at.x + v_size.width + 0.5,
                    "{label}"
                );
                assert!(
                    at.y >= v_at.y && at.y + size.height <= v_at.y + v_size.height + 0.5,
                    "{label}"
                );
            }
        }
        let tokens = window.global::<Tokens>();
        tokens.set_dark(false);
        let light = (
            tokens.get_viewport_chip_warning(),
            tokens.get_viewport_chip_warning_text(),
            tokens.get_viewport_accent(),
        );
        tokens.set_dark(true);
        assert_eq!(
            light,
            (
                tokens.get_viewport_chip_warning(),
                tokens.get_viewport_chip_warning_text(),
                tokens.get_viewport_accent()
            )
        );
    }

    // The owner's comment on SE-69: a series whose rows and columns are not
    // the same distance apart shows in millimetres, and the value under the
    // cursor is that of the pixel there.
    #[test]
    fn unequal_pixel_spacing_shows_in_millimetres_and_reads_the_right_pixel() {
        let (_dir, session) = native_session(
            "graphics-mm",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let window = session.window();
        {
            let state = session.graphics();
            let viewer = &state.native().unwrap().viewer;
            // 16 columns 1 mm apart, 16 rows 0.5 mm apart: 16 × 8 mm.
            assert_eq!(viewer.image(NATIVE), Some(Size::new(16.0, 8.0)));
            assert_eq!(viewer.max_scale(), 64.0, "32 px to the 0.5 mm row");
        }
        // 3.5 mm across is column 3; 2.25 mm down is row 4.
        hover(window, on_screen(&session, Point::new(3.5, 2.25)));
        let status = window.get_graphics_cursor_text().to_string();
        assert!(status.contains("voxel (3, 4, 1)"), "{status}");
        assert!(
            status.starts_with("Cursor (\u{2212}4.5, \u{2212}1.8, 0.0) mm"),
            "{status}"
        );
        assert_eq!(window.get_graphics_value_view(), 0);
        // Every pixel is 10 HU a mm of z: 0 on the first slice.
        assert_eq!(window.get_graphics_value_text(), "0 HU · interp. 0.0 HU");
    }

    // The owner's comment on SE-69: MONOCHROME1 is drawn with its ramp
    // turned round; its window and values stay in stored units.
    #[test]
    fn monochrome1_is_drawn_inverted_with_its_values_unchanged() {
        let (_dir, session) = native_session(
            "graphics-monochrome1",
            test_corpus::monochrome1_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let state = session.graphics();
        let PixelState::Loaded(pixels) = state.pixels() else {
            panic!("loaded");
        };
        let native = state.native().unwrap();
        assert!(native.inverted(pixels));
        assert_eq!(native.viewer.window.label(), "W 400 L 40");
        drop(state);
        let (_dir, session) = native_session("graphics-monochrome2", corpus("good/ct-"), "CT");
        let state = session.graphics();
        let PixelState::Loaded(pixels) = state.pixels() else {
            panic!("loaded");
        };
        assert!(!state.native().unwrap().inverted(pixels));
    }

    // @req-11.20 @req-11.21 @req-11.22: each view's chips, in their order;
    // the reformats' titles and positions; a stack of one keeps no select.
    #[test]
    fn each_view_lists_its_chips_and_the_reformats_their_planes() {
        let mut files = test_corpus::irregular_ct(test_corpus::DEFAULT_SEED);
        files.retain(|file| !file.name.ends_with("-20.dcm"));
        let (_dir, session) = native_session("graphics-chips", files, "CT");
        let window = session.window();
        let texts = |model: ModelRc<ViewChip>| -> Vec<String> {
            model.iter().map(|chip| chip.text.to_string()).collect()
        };
        assert!(texts(window.get_graphics_native_chips()).is_empty());
        assert_eq!(
            texts(window.get_graphics_coronal_chips()),
            ["Irregular spacing 2.0\u{2013}3.0 mm"]
        );
        assert_eq!(
            texts(window.get_graphics_sagittal_chips()),
            ["Irregular spacing 2.0\u{2013}3.0 mm"]
        );
        assert_eq!(window.get_graphics_coronal_title(), "Coronal");
        assert_eq!(window.get_graphics_sagittal_title(), "Sagittal");
        assert_eq!(window.get_graphics_coronal_position(), "y 0.0 mm");
        assert_eq!(window.get_graphics_stacks().row_count(), 0, "one stack");
        assert!(window.get_graphics_crosshair());
        // A native view with every chip: orientations, tilt, then the
        // reformats' gap and irregular spacing.
        let mut native = session.graphics().native().unwrap().clone();
        let chip = |text: &str| Chip {
            text: text.into(),
            warning: true,
        };
        native.orientations = Some(chip("O"));
        native.geometry = GeometryChips {
            tilt: Some(chip("T")),
            gap: Some(chip("G")),
            irregular: Some(chip("I")),
        };
        let order = |view: usize| -> Vec<String> {
            native.chips(view).into_iter().map(|c| c.text).collect()
        };
        assert_eq!(order(NATIVE), ["O", "T"]);
        assert_eq!(order(1), ["O", "T", "G", "I"]);
        // Choosing a stack that is not there changes nothing.
        assert!(!session.graphics_mut().choose_stack(1));
    }

    // SE-70: the reformats are resampled only when their plane moves along
    // its normal; moving the crosshair within it reuses them.
    #[test]
    fn a_reformat_is_resampled_only_when_its_plane_moves() {
        let (_dir, session) = native_session(
            "graphics-reformat-cache",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let mut state = session.graphics_mut();
        let state = &mut *state;
        let PixelState::Loaded(pixels) = &state.pixels else {
            panic!("loaded");
        };
        let native = state.natives.get_mut(0).unwrap();
        let (first, grid) = native.reformat_image(pixels, 1).unwrap();
        assert_eq!((grid.columns, grid.rows), (16, 40));
        let key = native.reformats[0].as_ref().unwrap().key;
        // Up and down the coronal view (along the normal) stays in its
        // plane: the same image.
        native.viewer.apply(
            1,
            Action::MoveCrosshair {
                dx: 0.0,
                dy: -30.0,
                axis: None,
            },
        );
        assert_eq!(native.reformat_image(pixels, 1).unwrap().0, first);
        assert_eq!(native.reformats[0].as_ref().unwrap().key, key);
        // A step along its normal moves the plane: resampled.
        native.viewer.apply(1, Action::Scroll { slices: 3 });
        native.reformat_image(pixels, 1).unwrap();
        assert_ne!(native.reformats[0].as_ref().unwrap().key, key);
        assert!(
            native.reformat_image(pixels, 0).is_none(),
            "no reformat in view 0"
        );
    }

    // SE-74 (the owner's decision on SE-70's review): while dragging, a
    // reformat is resampled on a grid 2× coarser, at most once a frame:
    // with the gate shut, the image cached is shown though its plane moved.
    // At rest it is resampled at full resolution again.
    #[test]
    fn a_drag_resamples_coarser_and_at_most_once_a_frame() {
        let (_dir, session) = native_session(
            "graphics-reformat-gate",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let mut state = session.graphics_mut();
        let state = &mut *state;
        let PixelState::Loaded(pixels) = &state.pixels else {
            panic!("loaded");
        };
        let native = state.natives.get_mut(0).unwrap();
        let (_, full, _) = native.reformat_for(pixels, 1, ReformatPass::FULL).unwrap();
        assert!(!native.reformats_rough());
        let drag = ReformatPass {
            coarse: true,
            may_resample: true,
        };
        let (image, coarse, made) = native.reformat_for(pixels, 1, drag).unwrap();
        assert_eq!(
            made,
            Reformatted::Resampled,
            "a coarse image is not the full one"
        );
        assert_eq!(coarse, full.coarsened(DRAG_COARSENING));
        assert_eq!((image.width, image.height), (8, 20));
        assert!(native.reformats_rough(), "coarse until the drag ends");
        let (_, _, made) = native.reformat_for(pixels, 1, drag).unwrap();
        assert_eq!(made, Reformatted::Cached, "the same plane");

        native.viewer.apply(1, Action::Scroll { slices: 2 });
        let shut = ReformatPass {
            coarse: true,
            may_resample: false,
        };
        let (_, grid, made) = native.reformat_for(pixels, 1, shut).unwrap();
        assert_eq!(made, Reformatted::Stale, "the gate is shut: the old image");
        assert_eq!(grid, coarse);
        let (_, _, made) = native.reformat_for(pixels, 1, drag).unwrap();
        assert_eq!(made, Reformatted::Resampled, "the next frame");
        let (_, grid, made) = native.reformat_for(pixels, 1, ReformatPass::FULL).unwrap();
        assert_eq!((grid, made), (full, Reformatted::Resampled));
        assert!(!native.reformats_rough());

        // The pass follows the drag and the gate.
        assert_eq!(native.reformat_pass(0.0), ReformatPass::FULL);
        native.gate.resampled(100.0);
        assert_eq!(
            native.reformat_pass(105.0),
            ReformatPass::FULL,
            "not dragging"
        );
    }

    // SE-74 (the owner's decision on SE-71's review): an edit reads again
    // only what it can change.
    #[test]
    fn an_edit_reads_the_contours_again_only_for_the_set_or_the_series() {
        let (set, series, dose, other) = (FileId(1), FileId(2), FileId(3), FileId(4));
        let read = |edited: &[(FileId, bool)]| overlay_read(edited, &[series], Some(set));
        assert_eq!(read(&[]), OverlayRead::Nothing);
        assert_eq!(read(&[(other, false)]), OverlayRead::Nothing, "a CBCT tag");
        assert_eq!(
            read(&[(dose, true)]),
            OverlayRead::Objects,
            "the dose or plan"
        );
        assert_eq!(read(&[(set, true)]), OverlayRead::Contours);
        assert_eq!(read(&[(series, false)]), OverlayRead::Contours);
        assert_eq!(
            read(&[(other, false), (dose, true), (series, false)]),
            OverlayRead::Contours,
            "the most any edited file needs"
        );
        assert_eq!(
            overlay_read(&[(set, true)], &[series], None),
            OverlayRead::Objects,
            "no set shown: another structure set is an RT object"
        );
    }

    // SE-74 (the owner's decision on SE-72's review): the isodose lines and
    // the wash are made once for the plane, levels and reference.
    #[test]
    fn the_dose_cache_traces_each_level_once_and_remakes_the_wash_only_when_its_key_changes() {
        let grid = Grid {
            columns: 3,
            rows: 3,
            spacing: [1.0, 1.0],
        };
        let mut plane = CachedDose {
            key: (0, 0, false),
            grid,
            values: vec![0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0],
            lines: Vec::new(),
            wash: None,
        };
        let mut traces = 0;
        let first = plane.lines_at(5.0, &mut traces).to_vec();
        assert!(!first.is_empty());
        assert_eq!(plane.lines_at(5.0, &mut traces), first.as_slice());
        assert_eq!(traces, 1, "traced once");
        plane.lines_at(2.0, &mut traces);
        assert_eq!(traces, 2, "another level is traced");
        plane.keep_lines(&[2.0f64.to_bits()]);
        plane.lines_at(5.0, &mut traces);
        assert_eq!(traces, 3, "a level dropped is traced again");

        let key = WashKey {
            reference: 10.0f64.to_bits(),
            lowest: 10.0f64.to_bits(),
            top: 100.0f64.to_bits(),
        };
        // The reference 10 is 100%: the lowest level, 10%, is a dose of 1
        // and the top, 100%, 10.
        let (colours, range) = plane.wash_for(key).clone();
        assert_eq!(range, [1.0, 10.0]);
        let wash = Wash {
            width: 3,
            height: 3,
            values: plane.values.clone(),
            colours,
            range,
            scale: [1.0, 1.0],
            pan: [0.0, 0.0],
        };
        assert_eq!(wash.colour(0.0), None, "under the lowest level");
        assert_ne!(wash.colour(10.0), None, "the peak, at 100%");
        plane.wash.as_mut().unwrap().1.0[0] = [1, 2, 3, 4];
        assert_eq!(
            plane.wash_for(key).0[0],
            [1, 2, 3, 4],
            "kept for the same key"
        );
        let higher = WashKey {
            reference: 20.0f64.to_bits(),
            ..key
        };
        assert_ne!(plane.wash_for(higher).0[0], [1, 2, 3, 4], "made again");
        assert_eq!(plane.wash_for(higher).1, [2.0, 20.0]);
    }

    // SE-70 review: a pending edit to Rescale Intercept keeps the unit (HU)
    // and the stacks' shape, but the reformats are resampled with it.
    #[test]
    fn an_edit_to_the_rescale_resamples_the_reformats() {
        let (_dir, session) = native_session(
            "graphics-reformat-rescale",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let mut state = session.graphics_mut();
        let state = &mut *state;
        let PixelState::Loaded(pixels) = &state.pixels else {
            panic!("loaded");
        };
        let (before, _) = state.natives[0].reformat_image(pixels, 1).unwrap();
        let mut info = state.loaded_info.clone().unwrap();
        for slice in &mut info.slices {
            slice.rescale.intercept += 100.0;
        }
        assert_eq!(state.refresh_info(info), Refreshed::Changed);
        let PixelState::Loaded(pixels) = &state.pixels else {
            panic!("loaded");
        };
        let (after, _) = state.natives[0].reformat_image(pixels, 1).unwrap();
        let (Samples::F32(before), Samples::F32(after)) = (&before.samples, &after.samples) else {
            panic!("float samples");
        };
        assert_eq!(before.len(), after.len());
        assert!(before.iter().any(|value| *value != sigiledit_render::BLANK));
        for (old, new) in before.iter().zip(after) {
            if *old == sigiledit_render::BLANK {
                assert_eq!(*new, sigiledit_render::BLANK);
            } else {
                assert!((new - (old + 100.0)).abs() < 1e-3, "{old} → {new}");
            }
        }
    }

    #[test]
    fn raw_input_maps_to_the_input_layers_events() {
        let none = Modifiers::default();
        assert_eq!(
            pointer_input(0, 2, 1.0, 2.0, none, false),
            Some(RawInput::Down {
                at: Point::new(1.0, 2.0),
                kind: PointerKind::Mouse,
                button: Button::Right,
                modifiers: none,
                target: Target::Image,
            })
        );
        assert!(matches!(
            pointer_input(0, 0, 1.0, 2.0, none, true),
            Some(RawInput::Down {
                kind: PointerKind::Touch,
                button: Button::Left,
                ..
            })
        ));
        assert_eq!(
            pointer_input(1, 1, 1.0, 2.0, none, false),
            Some(RawInput::Up {
                at: Point::new(1.0, 2.0),
                button: Button::Middle,
                modifiers: none
            })
        );
        assert_eq!(
            pointer_input(2, 3, 1.0, 2.0, Modifiers::SHIFT, false),
            Some(RawInput::Move {
                at: Point::new(1.0, 2.0),
                modifiers: Modifiers::SHIFT
            })
        );
        assert_eq!(
            pointer_input(3, 0, 0.0, 0.0, none, false),
            Some(RawInput::Interrupted)
        );
        assert_eq!(pointer_input(9, 0, 0.0, 0.0, none, false), None);
        assert_eq!(
            wheel_input(1.0, 2.0, 0.0, -120.0, none),
            RawInput::Wheel {
                at: Point::new(1.0, 2.0),
                dx: 0.0,
                dy: -2.0,
                modifiers: none
            }
        );
    }

    /// The real disk, counting the files opened for reading.
    #[cfg(not(target_arch = "wasm32"))]
    #[derive(Default)]
    struct CountingDisk(std::sync::atomic::AtomicUsize);

    #[cfg(not(target_arch = "wasm32"))]
    impl FileSource for CountingDisk {
        fn kind(
            &self,
            path: &std::path::Path,
        ) -> std::io::Result<sigiledit_model::open::EntryKind> {
            sigiledit_model::StdFs.kind(path)
        }
        fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
            sigiledit_model::StdFs.list(dir)
        }
        fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
            sigiledit_model::StdFs.read(path)
        }
        fn open(
            &self,
            path: &std::path::Path,
        ) -> std::io::Result<Box<dyn sigiledit_model::open::Source>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            sigiledit_model::StdFs.open(path)
        }
        fn canonical(&self, path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
            sigiledit_model::StdFs.canonical(path)
        }
        fn stamp(&self, path: &std::path::Path) -> std::io::Result<sigiledit_model::FileStamp> {
            sigiledit_model::StdFs.stamp(path)
        }
    }

    // A desktop load that a later choice replaces stops between files:
    // the rest of its series is never read or decoded, and it sends no
    // result.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_replaced_background_load_stops_between_files() {
        let dir = SessionDir::new("graphics-replaced");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let files = listed_files(&session);
        let ct_index = series_of(&session, "CT") as usize;
        let other = if ct_index == 0 { 1 } else { 0 };
        let ct = &files[ct_index];
        assert!(ct.len() >= 3);
        let mut state = GraphicsState::new();
        state.set_series(&sigiledit_model::tree::build(&session.workspace()));
        let first = state.choose(ct_index).unwrap();
        let wanted = state.still_wanted();
        let disk = CountingDisk::default();
        let sent = RefCell::new(Vec::new());
        let state = RefCell::new(state);
        run_load(
            SeriesLoad::new(&session.workspace(), ct),
            &disk,
            first.generation,
            &wanted,
            &|event| {
                // The user chooses another series while the first file
                // decodes.
                if sent.borrow().is_empty() {
                    assert!(state.borrow_mut().choose(other).is_some());
                }
                sent.borrow_mut().push(event);
            },
        );
        assert_eq!(
            disk.0.load(Ordering::Relaxed),
            1,
            "only the first file is read"
        );
        assert!(
            sent.borrow()
                .iter()
                .all(|event| matches!(event, PixelEvent::Progress { .. })),
            "no result is sent"
        );
        // A load still wanted runs to its end.
        let latest = state.borrow().generation;
        let all = CountingDisk::default();
        let done = RefCell::new(false);
        run_load(
            SeriesLoad::new(&session.workspace(), ct),
            &all,
            latest,
            &state.borrow().still_wanted(),
            &|event| {
                if matches!(event, PixelEvent::Done { result: Ok(_), .. }) {
                    *done.borrow_mut() = true;
                }
            },
        );
        assert_eq!(all.0.load(Ordering::Relaxed), ct.len());
        assert!(*done.borrow());
    }

    fn backend() {
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    }

    fn graphics_window(window: &AppWindow) {
        backend();
        window
            .window()
            .set_size(slint::LogicalSize::new(1024.0, 700.0));
        window.show().expect("the window shows");
        window.set_main_view(MainView::Graphics);
    }

    // @req-8.3: a transfer syntax with no decoder, or a corrupt frame,
    // leaves the series black with a message naming it, in both themes;
    // tags stay editable.
    #[test]
    fn series_that_cannot_be_shown_say_why_under_the_select() {
        use test_corpus::codecs::{FrameLayout, codec_image, fixture};
        let mut jxl = *fixture("j2k-16");
        jxl.transfer_syntax = "1.2.840.10008.1.2.4.112";
        let mut broken = *fixture("ls-12");
        let mut bytes = broken.bytes.to_vec();
        let middle = bytes.len() / 2;
        bytes.drain(middle..middle + 40);
        broken.bytes = Box::leak(bytes.into_boxed_slice());
        let dir = SessionDir::with_files(
            "graphics-messages",
            vec![
                codec_image(&jxl, 1, FrameLayout::OffsetTable),
                codec_image(&broken, 2, FrameLayout::OffsetTable),
            ],
        );
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        graphics_window(window);
        let labels: Vec<String> = window
            .get_graphics_series()
            .iter()
            .map(|label| label.to_string())
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        let mut messages = Vec::new();
        for index in 0..2 {
            window.invoke_graphics_choose_series(index);
            let message = window.get_graphics_message().to_string();
            assert!(message.starts_with("Pixels can't be shown: "), "{message}");
            messages.push(message.clone());
            assert!(!window.get_graphics_loading());
            let size = window.get_graphics_image().size();
            assert_eq!(
                (size.width, size.height),
                (0, 0),
                "the viewports stay black"
            );
            for dark in [false, true] {
                window.global::<Tokens>().set_dark(dark);
                let shown = find(window, &message);
                assert!(shown.size().width > 0.0 && shown.size().width <= 260.0);
            }
        }
        messages.sort();
        assert!(
            messages[0].ends_with("(ls-12.dcm, frame 1). Tags stay editable."),
            "{messages:?}"
        );
        assert_eq!(
            messages[1],
            "Pixels can't be shown: transfer syntax JPEG XL (1.2.840.10008.1.2.4.112) has no \
             decoder (j2k-16.dcm). Tags stay editable."
        );
        assert_eq!(session.workspace().files().len(), 2, "the files stay open");
    }

    // The progress indication is legible in both themes at the minimum
    // window: fixed viewport colours, centred in each 2D viewport.
    #[test]
    fn the_progress_shows_alike_in_both_themes_at_the_minimum_window() {
        backend();
        let window = crate::build_window(None).expect("the window opens");
        graphics_window(&window);
        window.set_graphics_loading(true);
        window.set_graphics_progress(0.25);
        window.set_graphics_progress_text(progress_text(50, 200).into());
        let text = "Loading pixels… 50/200";
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let views = ["Axial view", "Coronal view", "Sagittal view"].map(|v| find(&window, v));
            let shown: Vec<_> =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&window, text)
                    .collect();
            assert_eq!(shown.len(), 3, "one in each 2D viewport, dark {dark}");
            for (indicator, view) in shown.iter().zip(&views) {
                let (at, size) = (indicator.absolute_position(), indicator.size());
                let (v_at, v_size) = (view.absolute_position(), view.size());
                assert!(size.width > 0.0 && size.height > 0.0);
                assert!(at.x >= v_at.x && at.x + size.width <= v_at.x + v_size.width + 0.5);
                assert!(at.y >= v_at.y && at.y + size.height <= v_at.y + v_size.height + 0.5);
                assert_eq!(indicator.accessible_value().unwrap_or_default(), text);
            }
        }
        // Its colours are the fixed viewport ones, the same in both themes,
        // white on black (as the no-WebGPU test checks of the tokens).
        let tokens = window.global::<Tokens>();
        tokens.set_dark(false);
        let light = (tokens.get_viewport_text(), tokens.get_viewport_black());
        tokens.set_dark(true);
        assert_eq!(
            light,
            (tokens.get_viewport_text(), tokens.get_viewport_black())
        );
        window.set_graphics_loading(false);
        assert!(!crate::test_support::exists(&window, text), "cleared");
    }

    // @req-1.18: the panel's texts are the page's, and it is drawn alike in
    // both themes.
    #[test]
    fn the_no_webgpu_panel_says_the_pages_words_alike_in_both_themes() {
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let window = crate::build_window(None).expect("the window opens");
        window
            .window()
            .set_size(slint::LogicalSize::new(1024.0, 700.0));
        window.show().expect("the window shows");
        window.set_webgpu_missing(true);
        window.set_main_view(MainView::Graphics);

        let style = |window: &AppWindow| {
            let tokens = window.global::<Tokens>();
            (
                tokens.get_no_webgpu_panel(),
                tokens.get_viewport_text(),
                tokens.get_viewport_muted(),
            )
        };
        window.global::<Tokens>().set_dark(false);
        let light = style(&window);
        window.global::<Tokens>().set_dark(true);
        let dark = style(&window);
        assert_eq!(light, dark);
        assert_eq!(
            light,
            (
                slint::Color::from_rgb_u8(0x14, 0x14, 0x16),
                slint::Color::from_rgb_u8(0xED, 0xED, 0xEF),
                slint::Color::from_rgb_u8(0xA6, 0xA6, 0xAD),
            )
        );

        let texts = window.global::<NoWebGpuStyle>();
        assert_eq!(
            texts.get_heading(),
            "Graphics need a GPU with WebGPU support"
        );
        assert_eq!(
            texts.get_body(),
            "This browser has no WebGPU. Tags, search, saving and de-identification still work."
        );
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            find(&window, "No WebGPU");
            find(&window, "Graphics need a GPU with WebGPU support");
            find(
                &window,
                "This browser has no WebGPU. Tags, search, saving and de-identification still work.",
            );
        }
        assert!(
            !crate::test_support::exists(&window, "Axial view"),
            "no viewport is drawn"
        );

        window.set_webgpu_missing(false);
        find(&window, "Axial view");
        assert!(!crate::test_support::exists(&window, "No WebGPU"));
    }

    /// The small synthetic session in the Graphics tab at the minimum
    /// window, its CT chosen and loaded: the RT Structure Set's one
    /// structure, red, is an 8 mm square on its first slice.
    fn contour_session(test: &str) -> (SessionDir, crate::Session) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        graphics_window(window);
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        assert!(session.graphics().native().is_some(), "the CT is loaded");
        (dir, session)
    }

    /// The files of `session`'s series of modality `modality`, or named
    /// `modality` (such as *CT-Sim*).
    fn files_of(session: &crate::Session, modality: &str) -> Vec<FileId> {
        let tree = sigiledit_model::tree::build(&session.workspace());
        tree.series()
            .filter(|series| series.modality == modality || series.name == modality)
            .flat_map(|series| series.instances.iter().map(|i| i.id))
            .collect()
    }

    /// Sets `path` of `file` to `value`, as one pending edit.
    fn set_value(
        session: &crate::Session,
        files: &[FileId],
        path: &sigiledit_model::ElementPath,
        value: &str,
    ) {
        let edits = files
            .iter()
            .map(|&file| sigiledit_model::Edit::set_value(file, path.clone(), value))
            .collect();
        session
            .apply(
                sigiledit_model::CommandKind::SetValue,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
    }

    /// `tag` of the first item of the top-level sequence `sequence`.
    fn in_first_item(sequence: u32, tag: u32) -> sigiledit_model::ElementPath {
        sigiledit_model::ElementPath::nested(
            vec![sigiledit_model::PathStep { sequence, item: 0 }],
            tag,
        )
    }

    /// One view's contour lines' colours, then its fills' colours.
    type ViewColours = (Vec<[u8; 4]>, Vec<[u8; 4]>);

    /// What each 2D view draws over its image now: its contour lines'
    /// colours, and its fills' colours.
    fn drawn_overlays(session: &crate::Session) -> Vec<ViewColours> {
        let draws = view_draws(session.graphics_cell(), session.window());
        (0..VIEWS)
            .map(|view| {
                let overlays: Vec<&Overlay> = draws
                    .iter()
                    .filter(|draw| draw.view == view)
                    .flat_map(|draw| &draw.overlays)
                    .collect();
                let lines = overlays
                    .iter()
                    .filter_map(|overlay| match overlay {
                        Overlay::Polyline(line) => Some(line.colour),
                        _ => None,
                    })
                    .collect();
                let fills = overlays
                    .iter()
                    .filter_map(|overlay| match overlay {
                        Overlay::Fill(fill) if !fill.rows.is_empty() => Some(fill.colour),
                        _ => None,
                    })
                    .collect();
                (lines, fills)
            })
            .collect()
    }

    /// The colour of each view's contour lines, each once.
    fn line_colours(session: &crate::Session) -> Vec<Vec<[u8; 4]>> {
        drawn_overlays(session)
            .into_iter()
            .map(|(mut lines, _)| {
                lines.dedup();
                lines
            })
            .collect()
    }

    fn structure_rows(window: &AppWindow) -> Vec<StructureLayerRow> {
        window.get_graphics_structures().iter().collect()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];

    // @req-11.6 @unit: the structure's contour is drawn in its ROI Display
    // Color on the native slice it lies on and cut by both reformats; a
    // pending edit to the colour redraws all three views before saving.
    #[test]
    fn contours_draw_in_their_colour_and_a_colour_edit_redraws_every_view() {
        let (_dir, session) = contour_session("graphics-contours-colour");
        let window = session.window();
        let rows = structure_rows(window);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "PTV");
        assert!(rows[0].has_color);
        assert_eq!(rows[0].color, slint::Color::from_rgb_u8(255, 0, 0));
        assert!(rows[0].visible, "shown at first");
        assert_eq!(rows[0].style, "line", "as a line at first");
        assert!(window.get_graphics_overlays_enabled());
        assert_eq!(line_colours(&session), vec![vec![RED]; 3]);

        // On the second slice, 2 mm off it, the Axial view shows none; the
        // reformats still cut it at z 0.
        window.invoke_graphics_slice_moved(1);
        assert_eq!(line_colours(&session), [vec![], vec![RED], vec![RED]]);
        window.invoke_graphics_slice_moved(0);

        // A new ROI Display Color, pending: every view draws it at once.
        let rtstruct = files_of(&session, "RTSTRUCT");
        set_value(
            &session,
            &rtstruct,
            &in_first_item(0x3006_0039, 0x3006_002A),
            "0\\255\\0",
        );
        assert_eq!(line_colours(&session), vec![vec![GREEN]; 3]);
        assert_eq!(
            structure_rows(window)[0].color,
            slint::Color::from_rgb_u8(0, 255, 0)
        );
        // Drawing added no edit: only the colour is pending.
        assert_eq!(session.workspace().pending().len(), 1);

        // No colour at all: nothing drawn, no error, the row still shows.
        session.undo();
        let edits = vec![sigiledit_model::Edit::delete_element(
            rtstruct[0],
            in_first_item(0x3006_0039, 0x3006_002A),
        )];
        session
            .apply(
                sigiledit_model::CommandKind::DeleteElement,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
        assert_eq!(line_colours(&session), vec![Vec::<[u8; 4]>::new(); 3]);
        let rows = structure_rows(window);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].has_color);
    }

    // @req-11.6 @unit: a structure's checkbox hides and shows it in every
    // view; its style switches between line and fill; neither is an edit.
    #[test]
    fn a_structure_hides_shows_and_switches_between_line_and_fill() {
        let (_dir, session) = contour_session("graphics-contours-toggle");
        let window = session.window();
        window.invoke_graphics_structure_toggled(0);
        assert!(!structure_rows(window)[0].visible);
        assert!(
            drawn_overlays(&session)
                .iter()
                .all(|(lines, fills)| lines.is_empty() && fills.is_empty()),
            "hidden in every view"
        );
        window.invoke_graphics_structure_toggled(0);
        assert!(structure_rows(window)[0].visible);
        assert_eq!(line_colours(&session), vec![vec![RED]; 3]);

        window.invoke_graphics_structure_style(0);
        assert_eq!(structure_rows(window)[0].style, "fill");
        let fill = [255, 0, 0, FILL_ALPHA];
        for (view, (lines, fills)) in drawn_overlays(&session).into_iter().enumerate() {
            assert_eq!(fills, [fill], "view {view} is filled");
            assert!(lines.iter().all(|colour| *colour == RED), "with its line");
        }
        // The Axial fill covers the square's inside: 8 mm across.
        {
            let draws = view_draws(session.graphics_cell(), window);
            let axial = draws.iter().find(|draw| draw.view == NATIVE).unwrap();
            let Some(Overlay::Fill(spans)) = axial
                .overlays
                .iter()
                .find(|overlay| matches!(overlay, Overlay::Fill(_)))
            else {
                panic!("a fill");
            };
            let transform = session.graphics().native().unwrap().viewer.views[NATIVE];
            let scale = window.window().scale_factor();
            let (_, middle) = &spans.rows[spans.rows.len() / 2];
            let width = middle[0].1 - middle[0].0;
            let expected = 8.0 * transform.scale * scale;
            assert!((width - expected).abs() < 1.0, "{width} vs {expected}");
        }
        window.invoke_graphics_structure_style(0);
        assert_eq!(structure_rows(window)[0].style, "line");
        assert!(
            drawn_overlays(&session)
                .iter()
                .all(|(_, fills)| fills.is_empty())
        );
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    // @req-11.6 @unit: on a series of another Frame of Reference, nothing
    // is drawn and the rows take no clicks; they still show.
    #[test]
    fn another_frame_of_reference_draws_nothing_and_disables_the_rows() {
        let (_dir, session) = contour_session("graphics-contours-frame");
        let window = session.window();
        let ct = files_of(&session, "CT-Sim");
        assert_eq!(ct.len(), 3);
        set_value(
            &session,
            &ct,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        assert!(!window.get_graphics_overlays_enabled());
        assert_eq!(structure_rows(window).len(), 1, "the row still shows");
        assert_eq!(line_colours(&session), vec![Vec::<[u8; 4]>::new(); 3]);
        window.invoke_graphics_structure_toggled(0);
        window.invoke_graphics_structure_style(0);
        let row = &structure_rows(window)[0];
        assert!(row.visible && row.style == "line", "no click was taken");
        assert_eq!(session.workspace().pending().len(), 1, "only the edit made");
        // The same frame again: drawn.
        session.undo();
        assert!(window.get_graphics_overlays_enabled());
        assert_eq!(line_colours(&session), vec![vec![RED]; 3]);
    }

    // @req-11.6 @unit: a CBCT of the same patient, with its own Frame of
    // Reference, lists the structure set's rows, disabled, and draws none.
    #[test]
    fn a_cbct_with_its_own_frame_of_reference_lists_the_structures_disabled() {
        let (_dir, session) = contour_session("graphics-contours-cbct");
        let window = session.window();
        let cbct = window
            .get_graphics_series()
            .iter()
            .position(|label| label.starts_with("CBCT Fx1"))
            .expect("a CBCT") as i32;
        window.invoke_graphics_choose_series(cbct);
        assert!(session.graphics().native().is_some());
        assert!(!window.get_graphics_overlays_enabled());
        assert_eq!(structure_rows(window).len(), 1);
        assert_eq!(line_colours(&session), vec![Vec::<[u8; 4]>::new(); 3]);
        // Back on the planning CT, drawn again.
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        assert!(window.get_graphics_overlays_enabled());
        assert_eq!(line_colours(&session), vec![vec![RED]; 3]);
    }

    // A series with no structure set has no Structures section.
    #[test]
    fn a_series_with_no_structure_set_lists_no_structures() {
        let (_dir, session) = native_session("graphics-contours-none", corpus("good/pet-"), "PT");
        assert!(structure_rows(session.window()).is_empty());
        assert!(session.graphics().structures().is_empty());
        assert!(
            drawn_overlays(&session)
                .iter()
                .all(|(lines, _)| lines.is_empty())
        );
    }

    // The Structures section fits the Layers panel at the minimum window in
    // both themes, a long name cut with an ellipsis, its style at the right.
    #[test]
    fn the_structures_section_fits_the_panel_in_both_themes_at_the_minimum_window() {
        let (_dir, session) = contour_session("graphics-contours-layout");
        let window = session.window();
        let rtstruct = files_of(&session, "RTSTRUCT");
        let name = "PLANNING TARGET VOLUME WITH A VERY LONG NAME 7000";
        set_value(
            &session,
            &rtstruct,
            &in_first_item(0x3006_0020, 0x3006_0026),
            name,
        );
        assert_eq!(structure_rows(window)[0].name, name);
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let panel = find(window, "Layers");
            let (p_at, p_size) = (panel.absolute_position(), panel.size());
            find(window, "STRUCTURES");
            let checkbox = find(window, &format!("{name} show"));
            let style = find(window, &format!("{name} draw style, line"));
            let text = find(window, name);
            for element in [&checkbox, &style, &text] {
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "dark {dark}");
                assert!(
                    at.x >= p_at.x && at.x + size.width <= p_at.x + p_size.width + 0.5,
                    "within the panel, dark {dark}"
                );
            }
            // In order: checkbox, name, style at the right.
            assert!(checkbox.absolute_position().x < text.absolute_position().x);
            assert!(
                text.absolute_position().x + text.size().width <= style.absolute_position().x + 0.5
            );
            assert!(
                style.absolute_position().x + style.size().width >= p_at.x + p_size.width - 24.0,
                "the style at the right"
            );
            assert_eq!(checkbox.accessible_checked(), Some(true));
        }
        window.global::<Tokens>().set_dark(false);
    }

    /// The synthetic patient with `dose` in the Graphics tab at the minimum
    /// window, its planning CT chosen and loaded with the dose.
    fn dose_views_session(
        test: &str,
        dose: test_corpus::AnalyticDose,
    ) -> (SessionDir, crate::Session) {
        let (dir, session) = native_session(
            test,
            test_corpus::dose_session(test_corpus::DEFAULT_SEED, dose),
            "CT",
        );
        assert!(
            session.graphics().dose_volume().is_some(),
            "the dose is loaded"
        );
        (dir, session)
    }

    /// The default levels' colours, each with its level in %.
    fn level_colours() -> Vec<([u8; 4], f64)> {
        sigiledit_model::graphics::dose::levels::default_levels()
            .into_iter()
            .map(|level| {
                let [r, g, b] = level.colour;
                ([r, g, b, 255], level.percent)
            })
            .collect()
    }

    /// Each isodose line view `view` draws now, as its level in % and its
    /// points in patient mm.
    fn isodose_lines(session: &crate::Session, view: usize) -> Vec<(f64, Vec<Vec3>)> {
        let draws = view_draws(session.graphics_cell(), session.window());
        let scale = session.window().window().scale_factor();
        let graphics = session.graphics();
        let native = graphics.native().unwrap();
        let frame = native.viewer.frame(view).unwrap();
        let transform = native.viewer.views[view];
        let colours = level_colours();
        draws
            .iter()
            .filter(|draw| draw.view == view)
            .flat_map(|draw| &draw.overlays)
            .filter_map(|overlay| match overlay {
                Overlay::Polyline(line) => {
                    let percent = colours.iter().find(|(colour, _)| *colour == line.colour)?.1;
                    let points = line
                        .points
                        .iter()
                        .map(|(x, y)| {
                            let at = transform.to_image(Point::new(x / scale, y / scale));
                            frame.point(f64::from(at.x), f64::from(at.y))
                        })
                        .collect();
                    Some((percent, points))
                }
                _ => None,
            })
            .collect()
    }

    // @req-11.8 @unit: on a dose grid of another spacing and extent from
    // the CT, each view's isodose lines are drawn where the known dose has
    // their level: on the native slice and both reformats.
    #[test]
    fn isodose_lines_sit_where_the_known_dose_puts_them_in_every_view() {
        let (_dir, session) =
            dose_views_session("graphics-dose-lines", test_corpus::AnalyticDose::Resampled);
        let prescription = test_corpus::DOSE_PRESCRIPTION;
        for view in 0..VIEWS {
            let lines = isodose_lines(&session, view);
            assert!(!lines.is_empty(), "view {view} draws lines");
            for (percent, points) in lines {
                let level = percent / 100.0 * prescription;
                for point in points {
                    let dose = test_corpus::dose_field(point);
                    assert!(
                        (dose - level).abs() < 0.02,
                        "view {view}: the {percent}% line at {point:?} has {dose} Gy"
                    );
                    assert!(
                        test_corpus::AnalyticDose::Resampled
                            .known_at(point)
                            .is_some(),
                        "within the dose grid: {point:?}"
                    );
                }
            }
        }
        // Moving to the CT's slice at z 4, past the dose's last frame: none.
        session.window().invoke_graphics_slice_moved(2);
        assert!(isodose_lines(&session, NATIVE).is_empty());
    }

    // @req-11.8 @unit: the dose is drawn under the contours and the dashed
    // lines: its wash, then its isodose lines, then the rest.
    #[test]
    fn the_dose_draws_under_the_contours_and_the_dashed_lines() {
        let (_dir, session) =
            dose_views_session("graphics-dose-order", test_corpus::AnalyticDose::Gradient);
        let window = session.window();
        let kinds = |session: &crate::Session| -> Vec<char> {
            let colours = level_colours();
            view_draws(session.graphics_cell(), session.window())
                .iter()
                .filter(|draw| draw.view == NATIVE)
                .flat_map(|draw| &draw.overlays)
                .map(|overlay| match overlay {
                    Overlay::Wash(_) => 'w',
                    Overlay::Polyline(line)
                        if colours.iter().any(|(colour, _)| *colour == line.colour) =>
                    {
                        'i'
                    }
                    Overlay::Polyline(_) | Overlay::Fill(_) => 'c',
                    Overlay::Dashed(_) => 'd',
                })
                .collect()
        };
        let order = kinds(&session);
        assert!(!order.contains(&'w'), "the wash is off at first");
        window.invoke_graphics_dose_wash_toggled();
        let order = kinds(&session);
        let text: String = order.iter().collect();
        assert!(text.starts_with("wi"), "{text}");
        assert!(text.contains('c') && text.ends_with('d'), "{text}");
        let last_dose = text.rfind(['w', 'i']).unwrap();
        let first_other = text.find(['c', 'd']).unwrap();
        assert!(last_dose < first_other, "{text}");
        // Neither on: nothing of the dose, and no scale bar or cursor dose.
        window.invoke_graphics_dose_wash_toggled();
        window.invoke_graphics_dose_isodose_toggled();
        let text: String = kinds(&session).iter().collect();
        assert!(!text.contains(['w', 'i']), "{text}");
        assert!(!window.get_graphics_dose().shown);
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    // @req-11.8 @unit: a pending edit to Dose Grid Scaling redraws the dose
    // at once, from the pixels already loaded.
    #[test]
    fn an_edit_to_dose_grid_scaling_changes_the_dose_at_once() {
        let (_dir, session) =
            dose_views_session("graphics-dose-scaling", test_corpus::AnalyticDose::Gradient);
        let window = session.window();
        window.invoke_graphics_dose_unit(false);
        // The CT's centre voxel on slice 1: (0, 0, 2), 50 Gy.
        window.invoke_graphics_slice_moved(1);
        hover(window, on_screen(&session, Point::new(8.5, 8.5)));
        assert!(
            window
                .get_graphics_cursor_text()
                .ends_with(" · 50.00 Gy · interp. 50.00 Gy"),
            "{}",
            window.get_graphics_cursor_text()
        );
        let rtdose = files_of(&session, "RTDOSE");
        set_value(
            &session,
            &rtdose,
            &sigiledit_model::ElementPath::top(0x3004_000E),
            "0.004",
        );
        hover(window, on_screen(&session, Point::new(8.5, 8.5)));
        assert!(
            window
                .get_graphics_cursor_text()
                .ends_with(" · 100.00 Gy · interp. 100.00 Gy"),
            "{}",
            window.get_graphics_cursor_text()
        );
        assert_eq!(session.workspace().pending().len(), 1, "only the edit made");
    }

    // @req-11.8 @unit: on a series of another Frame of Reference the dose
    // is not drawn, the cursor shows none, and the section takes no clicks.
    #[test]
    fn another_frame_of_reference_draws_no_dose_and_dims_the_section() {
        let (_dir, session) =
            dose_views_session("graphics-dose-frame", test_corpus::AnalyticDose::Gradient);
        let window = session.window();
        let ct = files_of(&session, "CT-Sim");
        set_value(
            &session,
            &ct,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        let dose = window.get_graphics_dose();
        assert!(dose.present, "the section still shows");
        assert!(!dose.enabled && !dose.shown);
        assert!(isodose_lines(&session, NATIVE).is_empty());
        window.invoke_graphics_slice_moved(1);
        hover(window, on_screen(&session, Point::new(8.5, 8.5)));
        assert!(
            !window.get_graphics_cursor_text().contains('%'),
            "{}",
            window.get_graphics_cursor_text()
        );
        window.invoke_graphics_dose_wash_toggled();
        window.invoke_graphics_dose_unit(false);
        window.invoke_graphics_dose_edit_levels();
        let dose = window.get_graphics_dose();
        assert!(
            !dose.wash && dose.percent && !dose.editing,
            "no click was taken"
        );
        // The same frame again: drawn.
        session.undo();
        assert!(window.get_graphics_dose().enabled);
        assert!(!isodose_lines(&session, NATIVE).is_empty());
    }

    // A patient with no RT Dose has no Dose section, no scale bar and no
    // dose at the cursor.
    #[test]
    fn a_series_with_no_dose_has_no_dose_section() {
        let (_dir, session) = native_session("graphics-dose-none", corpus("good/pet-"), "PT");
        let window = session.window();
        assert!(!window.get_graphics_dose().present);
        assert!(!window.get_graphics_dose().shown);
        assert!(window.get_graphics_dose_levels().row_count() == 0);
        assert!(!crate::test_support::exists(window, "DOSE"));
    }

    // The Dose section fits the Layers panel at the minimum window in both
    // themes, *Edit levels…* open; each scale bar sits at its view's top
    // left.
    #[test]
    fn the_dose_section_and_scale_bar_fit_in_both_themes_at_the_minimum_window() {
        let (_dir, session) =
            dose_views_session("graphics-dose-layout", test_corpus::AnalyticDose::Relative);
        let window = session.window();
        window.invoke_graphics_dose_edit_levels();
        window.invoke_graphics_dose_apply_levels("not a level".into());
        assert!(window.get_graphics_dose().editing);
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let panel = find(window, "Layers");
            let (p_at, p_size) = (panel.absolute_position(), panel.size());
            for label in [
                "Dose units",
                "Dose in %",
                "Dose in Gy",
                "Isodose lines",
                "Color wash",
                "105% isodose line",
                "20% isodose line",
                "Edit levels\u{2026}",
                "Levels",
                "Apply",
                "Cancel",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(
                    size.width > 0.0 && size.height > 0.0,
                    "{label}, dark {dark}"
                );
                assert!(
                    at.x >= p_at.x - 0.5 && at.x + size.width <= p_at.x + p_size.width + 0.5,
                    "{label} within the panel, dark {dark}"
                );
            }
            assert_eq!(find(window, "Dose in Gy").accessible_enabled(), Some(false));
            for view in ["Axial view", "Coronal view", "Sagittal view"] {
                let view =
                    i_slint_backend_testing::ElementHandle::find_by_accessible_label(window, view)
                        .find(|e| {
                            e.accessible_role() == Some(i_slint_core::items::AccessibleRole::Image)
                        })
                        .unwrap();
                let (v_at, v_size) = (view.absolute_position(), view.size());
                let bar = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                    window,
                    "Dose scale bar, 105% to 0",
                )
                .find(|bar| {
                    let at = bar.absolute_position();
                    at.x >= v_at.x
                        && at.x < v_at.x + v_size.width
                        && at.y >= v_at.y
                        && at.y < v_at.y + v_size.height
                })
                .expect("a scale bar in each view");
                let (at, size) = (bar.absolute_position(), bar.size());
                assert_eq!(size.height, 96.0);
                // At the top left, under the view's title: at the minimum
                // window, with the Linked tags panel, the title sits under
                // the position readout, clear of the toolbar (SE-73).
                let title = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                    window,
                    view.accessible_label()
                        .unwrap_or_default()
                        .trim_end_matches(" view"),
                )
                .find(|title| {
                    let t = title.absolute_position();
                    t.x >= v_at.x && t.x < v_at.x + v_size.width && t.y >= v_at.y
                })
                .expect("the view's name, over it");
                let (t_at, t_size) = (title.absolute_position(), title.size());
                let bottom = t_at.y + t_size.height;
                // Just under the name, level with its left edge, at the
                // view's left: the design's place for it.
                assert!(at.y >= bottom, "under the title, dark {dark}");
                assert!(
                    at.y - bottom <= 12.0,
                    "just under the title, not {} px below it, dark {dark}",
                    at.y - bottom
                );
                assert!(
                    (at.x - t_at.x).abs() <= 0.5 && at.x - v_at.x <= 12.0,
                    "at the left, under the title's start, dark {dark}"
                );
                assert!(at.x + size.width < v_at.x + v_size.width / 2.0);
            }
            find(window, RELATIVE_CHIP);
        }
        window.global::<Tokens>().set_dark(false);
    }

    /// The screen point of 2D view `view` over patient point `point`, on
    /// its plane as it is now.
    fn over_point(session: &crate::Session, view: usize, point: Vec3) -> Point {
        let graphics = session.graphics();
        let native = graphics.native().unwrap();
        let (u, v) = native.viewer.frame(view).unwrap().to_view(point);
        native.viewer.views[view].to_screen(Point::new(u as f32, v as f32))
    }

    /// A plain left click at `at` in 2D view `view`.
    fn click_view(window: &AppWindow, view: usize, at: Point) {
        for kind in [0, 1] {
            window.invoke_graphics_view_pointer(
                view as i32,
                kind,
                0,
                at.x,
                at.y,
                false,
                false,
                false,
                false,
                false,
            );
        }
    }

    /// The tags of the Linked tags panel's rows, each with whether it is
    /// highlighted.
    fn linked_tags(window: &AppWindow) -> Vec<(String, bool)> {
        window
            .get_graphics_linked_rows()
            .iter()
            .map(|row| (row.tag.to_string(), row.linked))
            .collect()
    }

    /// Whether view `view` draws a line highlighted: the halo under a
    /// thicker line.
    fn highlighted(session: &crate::Session, view: usize) -> bool {
        session
            .graphics_lines()
            .iter()
            .any(|line| line.view == view && line.colour == HALO)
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

    /// Where the structure set `file` of `session` has its structures and
    /// contours in its tag tree.
    fn links_of(session: &crate::Session, file: FileId) -> StructureLinks {
        StructureLinks::of(&session.workspace().get(file).unwrap().file)
    }

    // @req-11.15 @unit: the structure set, dose and plan on their CT share
    // its frame: the Layers panel and the status bar say so, and nothing
    // is dimmed. The plan's frame is its structure set's.
    #[test]
    fn a_ct_of_the_plans_frame_shows_the_matching_text() {
        let (_dir, session) = contour_session("graphics-frame-match");
        let window = session.window();
        assert_eq!(session.graphics().check(), &ReferenceCheck::Match);
        assert_eq!(
            window.get_graphics_frame_text(),
            "Same frame of reference as plan, dose and structures"
        );
        assert!(!window.get_graphics_frame_mismatch());
        assert_eq!(
            window.get_graphics_frame_status(),
            "Frame of reference matches plan"
        );
        assert!(!window.get_graphics_dimmed());
        let workspace = session.workspace();
        let tree = sigiledit_model::tree::build(&workspace);
        let key = session.graphics().chosen().unwrap().clone();
        let index = ReferenceIndex::build(&workspace);
        let plan = plan_for(&workspace, &index, &tree, &key).expect("the plan is checked");
        assert_eq!(
            Some(plan.frame),
            series_frame(&workspace, &index, &tree, &key)
        );
    }

    // @req-11.15 @unit: on a CT given another Frame of Reference, the box
    // and the mismatch status show, the views are dimmed and draw nothing,
    // the selection goes and nothing can be selected, and the Linked tags
    // panel shows its image-only text.
    #[test]
    fn another_frame_shows_the_box_dims_the_views_and_clears_the_selection() {
        let (_dir, session) = contour_session("graphics-frame-mismatch");
        let window = session.window();
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [-4.0, 0.0, 0.0]),
        );
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        let ct = files_of(&session, "CT-Sim");
        set_value(
            &session,
            &ct,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        assert!(window.get_graphics_frame_mismatch());
        assert_eq!(
            window.get_graphics_frame_text(),
            "Structures, dose and beams can't be drawn on this series: it has its own frame \
             of reference. Registration display is part of Sigil RT."
        );
        assert_eq!(
            window.get_graphics_frame_status(),
            "Different frame of reference from the plan"
        );
        assert!(window.get_graphics_dimmed());
        assert!(!window.get_graphics_overlays_enabled());
        assert!(session.graphics_lines().is_empty(), "no overlay is drawn");
        assert_eq!(session.graphics_selected(), None);
        let linked = window.get_graphics_linked();
        assert!(!linked.shown);
        assert_eq!(linked.empty_text, IMAGE_ONLY_TEXT);
        // Neither a click nor the tag tree selects anything.
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [-4.0, 0.0, 0.0]),
        );
        let rtstruct = files_of(&session, "RTSTRUCT")[0];
        let row = links_of(&session, rtstruct).row_of(&contour(0)).unwrap();
        session.select_tag_row(rtstruct, &row);
        assert_eq!(session.graphics_selected(), None);
        // The same frame again: drawn, and the tag tree's row selects.
        session.undo();
        assert!(!window.get_graphics_frame_mismatch() && !window.get_graphics_dimmed());
        session.select_tag_row(rtstruct, &row);
        assert_eq!(session.graphics_selected(), Some(contour(0)));
    }

    // @req-11.15 @unit: a dose of another frame hides only the dose: the
    // structure set, on the CT's frame, is still drawn and its selection
    // kept, the views are not dimmed, and the dose can't be selected.
    #[test]
    fn a_mismatch_hides_only_the_object_of_another_frame() {
        let (_dir, session) =
            dose_views_session("graphics-frame-one", test_corpus::AnalyticDose::Gradient);
        let window = session.window();
        let rtstruct = files_of(&session, "RTSTRUCT")[0];
        let row = links_of(&session, rtstruct).row_of(&contour(0)).unwrap();
        session.select_tag_row(rtstruct, &row);
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        let rtdose = files_of(&session, "RTDOSE");
        set_value(
            &session,
            &rtdose,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        assert_eq!(
            session.graphics().check(),
            &ReferenceCheck::Mismatch(vec![Shown::Dose])
        );
        assert!(window.get_graphics_frame_mismatch());
        assert!(!window.get_graphics_dimmed());
        assert!(window.get_graphics_overlays_enabled());
        assert!(!window.get_graphics_dose().enabled);
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        assert!(
            window.get_graphics_linked().shown,
            "the panel lists the contour"
        );
        session.select_tag_row(
            rtdose[0],
            &sigiledit_model::NodePath::top(sigiledit_model::Part::Body, 0, 0x0008_0005),
        );
        assert_eq!(session.graphics_selected(), None);
    }

    // @req-11.14 @unit: a click on a contour selects it, and its Contour
    // Sequence item in the tag tree, with the Graphics tab kept; again, its
    // structure; on empty image, nothing. The selection is drawn over a
    // halo in every view, and the Linked tags panel lists its tags.
    #[test]
    fn a_click_on_a_contour_selects_it_here_and_in_the_tag_tree() {
        let (_dir, session) = contour_session("graphics-link-click");
        let window = session.window();
        let rtstruct = files_of(&session, "RTSTRUCT")[0];
        let links = links_of(&session, rtstruct);
        assert!(!window.get_graphics_linked().shown);
        assert_eq!(window.get_graphics_linked().empty_text, HINT_TEXT);

        let edge = over_point(&session, NATIVE, [-4.0, 0.0, 0.0]);
        click_view(window, NATIVE, edge);
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        assert_eq!(window.get_main_view(), MainView::Graphics, "the tab stays");
        assert_eq!(session.shown_file(), Some(rtstruct));
        assert_eq!(session.selected_tag(), links.row_of(&contour(0)));
        for view in 0..VIEWS {
            assert!(highlighted(&session, view), "view {view}");
            let lines: Vec<DrawnLine> = session
                .graphics_lines()
                .into_iter()
                .filter(|line| line.view == view && line.colour == RED)
                .collect();
            assert!(lines.iter().all(|line| line.width == SELECTED_WIDTH));
        }
        let linked = window.get_graphics_linked();
        assert!(linked.shown);
        assert_eq!(linked.selection, "Selected in view: PTV contour, slice 1");
        assert_eq!(
            linked.path,
            "RTSTRUCT \u{203A} ROI Contour Sequence [1] \u{203A} Contour Sequence [1]"
        );
        let tags = linked_tags(window);
        assert_eq!(tags[0], ("(3006,002A)".to_owned(), true));
        assert!(tags[1..].iter().all(|(_, linked)| !linked));
        assert!(tags.iter().any(|(tag, _)| tag == "(3006,0050)"));

        // Again: its structure.
        click_view(window, NATIVE, edge);
        assert_eq!(session.graphics_selected(), Some(ptv()));
        assert_eq!(session.selected_tag(), links.row_of(&ptv()));
        assert_eq!(
            window.get_graphics_linked().selection,
            "Selected in view: PTV"
        );
        assert!(linked_tags(window).contains(&("(3006,0026)".to_owned(), false)));

        // On empty image, inside the square far from its line: nothing.
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [0.0, 0.0, 0.0]),
        );
        assert_eq!(session.graphics_selected(), None);
        assert!(!window.get_graphics_linked().shown);
        assert!((0..VIEWS).all(|view| !highlighted(&session, view)));
        // A reformat's line selects too.
        let cut = session
            .graphics_lines()
            .into_iter()
            .find(|line| line.view == 1 && line.colour == RED)
            .expect("the coronal view cuts the contour");
        click_view(window, 1, over_point(&session, 1, cut.points[0]));
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        assert!(
            session.workspace().pending().is_empty(),
            "selecting edits nothing"
        );
    }

    // @req-11.14 @unit: selecting a structure's or contour's item in the
    // tag tree, or any row inside it, selects it in the views; a row in
    // nothing drawn selects nothing.
    #[test]
    fn a_row_selected_in_the_tag_tree_selects_its_object_in_the_views() {
        let (_dir, session) = contour_session("graphics-link-tags");
        let rtstruct = files_of(&session, "RTSTRUCT")[0];
        let links = links_of(&session, rtstruct);
        let item = links.row_of(&contour(0)).unwrap();
        session.select_tag_row(rtstruct, &item);
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        assert!((0..VIEWS).all(|view| highlighted(&session, view)));
        let deep = item.element_at(3, 0x3006_0050).unwrap();
        session.select_tag_row(rtstruct, &deep);
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        session.select_tag_row(rtstruct, &links.row_of(&ptv()).unwrap());
        assert_eq!(session.graphics_selected(), Some(ptv()));
        assert_eq!(
            window_selection(&session),
            "Selected in view: PTV",
            "the panel follows"
        );
        // A row outside every structure, or in a CT: nothing.
        session.select_tag_row(
            rtstruct,
            &sigiledit_model::NodePath::top(sigiledit_model::Part::Body, 0, 0x0008_0005),
        );
        assert_eq!(session.graphics_selected(), None);
        let ct = files_of(&session, "CT-Sim")[0];
        session.select_tag_row(
            ct,
            &sigiledit_model::NodePath::top(sigiledit_model::Part::Body, 0, 0x0008_0005),
        );
        assert_eq!(session.graphics_selected(), None);
    }

    fn window_selection(session: &crate::Session) -> String {
        session.window().get_graphics_linked().selection.to_string()
    }

    // @req-11.14 @unit: a colour edit redraws the selected contour in its
    // new colour at once, still selected, and the panel shows the pending
    // value; an edit in the panel goes to pending changes like one in the
    // Tags tab, one tag only, and a value that cannot be stored is not.
    #[test]
    fn edits_redraw_at_once_and_the_panels_edits_go_to_pending_changes() {
        let (_dir, session) = contour_session("graphics-link-edit");
        let window = session.window();
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [-4.0, 0.0, 0.0]),
        );
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        let colour_row = || window.get_graphics_linked_rows().row_data(0).unwrap();
        assert!(colour_row().editable && !colour_row().pending);
        window.invoke_graphics_linked_edit(0, "0\\255\\0".into());
        assert_eq!(session.workspace().pending().len(), 1);
        let pending = session.workspace().pending()[0].clone();
        assert_eq!(pending.kind, sigiledit_model::CommandKind::SetValue);
        assert_eq!(pending.changes.len(), 1, "one tag");
        assert_eq!(
            pending.changes[0].path(),
            &sigiledit_model::ElementPath::nested(
                vec![sigiledit_model::PathStep {
                    sequence: 0x3006_0039,
                    item: 0
                }],
                0x3006_002A
            )
        );
        // Redrawn green at once, still selected, in every view.
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        for view in 0..VIEWS {
            let colours: Vec<[u8; 4]> = session
                .graphics_lines()
                .iter()
                .filter(|line| line.view == view && line.colour != HALO)
                .map(|line| line.colour)
                .collect();
            assert!(!colours.is_empty() && colours.iter().all(|c| *c == GREEN));
        }
        assert!(colour_row().pending);
        assert_eq!(colour_row().value, "0\\255\\0");
        // A value that cannot be stored: not made, and the panel says why.
        window.invoke_graphics_linked_edit(0, "red".into());
        assert_eq!(session.workspace().pending().len(), 1);
        assert!(!window.get_graphics_linked().error.is_empty());
        // Undo, as after an edit in the Tags tab: red again, at once.
        session.undo();
        assert!(
            session
                .graphics_lines()
                .iter()
                .any(|line| line.colour == RED)
        );
        assert!(!colour_row().pending);
        // *Open in Tags*: the Tags tab, at the contour's item.
        window.invoke_graphics_open_in_tags();
        assert_eq!(window.get_main_view(), MainView::Tags);
        let rtstruct = files_of(&session, "RTSTRUCT")[0];
        assert_eq!(session.shown_file(), Some(rtstruct));
        assert_eq!(
            session.selected_tag(),
            links_of(&session, rtstruct).row_of(&contour(0))
        );
    }

    // @req-11.14 @unit: a click on an isodose line selects the dose: its
    // Dose Units in the tag tree, its lines drawn highlighted, and its RT
    // Dose module in the panel, Dose Units highlighted. Any row of the
    // dose file selects it back.
    #[test]
    fn a_click_on_an_isodose_line_selects_the_dose() {
        let (_dir, session) =
            dose_views_session("graphics-link-dose", test_corpus::AnalyticDose::Gradient);
        let window = session.window();
        // Off the contour's slice, so only dose lines are drawn there.
        window.invoke_graphics_slice_moved(1);
        let line = session
            .graphics_lines()
            .into_iter()
            .find(|line| line.view == NATIVE)
            .expect("an isodose line");
        let at = line.points[line.points.len() / 2];
        click_view(window, NATIVE, over_point(&session, NATIVE, at));
        assert_eq!(session.graphics_selected(), Some(Selected::Dose));
        let rtdose = files_of(&session, "RTDOSE")[0];
        assert_eq!(session.shown_file(), Some(rtdose));
        let file = session.workspace().get(rtdose).unwrap().file.clone();
        assert_eq!(session.selected_tag(), dose_row(&file));
        assert!(highlighted(&session, NATIVE));
        let tags = linked_tags(window);
        assert!(tags.contains(&("(3004,0002)".to_owned(), true)));
        assert!(tags.iter().all(|(tag, _)| tag.starts_with("(3004,")));
        assert_eq!(window.get_graphics_linked().path, "RTDOSE");
        // A click on nothing, then the tag tree: any row of the dose file.
        click_view(window, NATIVE, Point::new(1.0, 1.0));
        assert_eq!(session.graphics_selected(), None);
        session.select_tag_row(
            rtdose,
            &sigiledit_model::NodePath::top(sigiledit_model::Part::Body, 0, 0x0008_0005),
        );
        assert_eq!(session.graphics_selected(), Some(Selected::Dose));
    }

    // The Linked tags panel is the 300 px right column at the minimum
    // window in both themes, with the Layers panel and the views beside it,
    // never wrapping; the mismatch box fits the Layers panel.
    #[test]
    fn the_linked_tags_panel_and_the_frame_box_fit_in_both_themes_at_the_minimum_window() {
        let (_dir, session) = contour_session("graphics-link-layout");
        let window = session.window();
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [-4.0, 0.0, 0.0]),
        );
        let rect = |element: &i_slint_backend_testing::ElementHandle| {
            let (at, size) = (element.absolute_position(), element.size());
            (at.x, at.y, at.x + size.width, at.y + size.height)
        };
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let layers = rect(&find(window, "Layers"));
            let panel = rect(&find(window, "Linked tags"));
            let axial = rect(&find(window, "Axial view"));
            let coronal = rect(&find(window, "Coronal view"));
            assert_eq!(panel.2 - panel.0, 300.0, "dark {dark}");
            assert_eq!(layers.2 - layers.0, 260.0);
            assert!(layers.2 <= axial.0 && coronal.2 <= panel.0, "three columns");
            assert!(panel.2 <= 1024.5 && coronal.2 - axial.0 >= 360.0);
            for label in [
                "Open in Tags",
                "Selected in view: PTV contour, slice 1",
                "Linked tag list",
                "(3006,002A) ROI Display Color",
                "Edits here go to pending changes, like in the Tags tab.",
            ] {
                let shown = rect(&find(window, label));
                assert!(
                    shown.0 >= panel.0 - 0.5 && shown.2 <= panel.2 + 0.5,
                    "{label} within the panel, dark {dark}"
                );
            }
            let matched = rect(&find(window, MATCH_TEXT_FOR_TESTS));
            assert!(matched.0 >= layers.0 && matched.2 <= layers.2 + 0.5);
        }
        // The mismatch box, in both themes.
        let ct = files_of(&session, "CT-Sim");
        set_value(
            &session,
            &ct,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        let text = window.get_graphics_frame_text().to_string();
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let layers = rect(&find(window, "Layers"));
            let shown = rect(&find(window, &text));
            assert!(
                shown.0 >= layers.0 && shown.2 <= layers.2 + 0.5,
                "dark {dark}"
            );
            assert!(shown.3 > shown.1 + 30.0, "wrapped onto lines");
            find(window, IMAGE_ONLY_TEXT);
        }
        window.global::<Tokens>().set_dark(false);
    }

    const MATCH_TEXT_FOR_TESTS: &str = sigiledit_model::graphics::frames::MATCH_TEXT;
}
