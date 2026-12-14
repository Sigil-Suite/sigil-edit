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
//! Opening files reads no pixel data (2.3). Opening the tab chooses the
//! series it shows when none is chosen, the one selected in the patient
//! tree or else the first, as does adding the first image series or
//! closing the chosen one while the tab is shown, so the select never
//! shows a series that is not loaded (bug 1032). Choosing a series in the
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
//! While the window is resized, the views fit their viewports at every
//! step but draw at most once a frame interval, and once more when the
//! size settles, showing their last pictures fitted in between
//! ([`ResizePacing`], story 867). After a resize's first step, the 2D and
//! 3D views draw coarse, at [`RESIZE_COARSE_SCALE`] of their pixels across
//! and from slices as coarse, the 2D views' overlays drawn apart at full
//! size over them, and the draw once the size settles is at full size;
//! where full-size draws are slow (the software adapter's, two in a
//! row), the first step draws coarse too. The beam's-eye view is paced
//! with them (story 937).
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
//! With dozens of structures (bug 1034, HNC_001's 49): a reformat draws
//! each structure as its outline where its plane cuts it
//! ([`plane_outline`]), not a stripe a slice, and the patient's outline
//! (Body, an EXTERNAL structure) filled is fainter, so it never hides the
//! anatomy. *Show all* and *Hide all* head the section, and rows are chosen
//! several at once (`sigiledit_model::selection`): a click on a row's name
//! selects it, Shift + click a range, Ctrl + click (Cmd + click) one more
//! or one less; a checkbox of a selected row shows or hides every row
//! selected. The beam's-eye view's legend lists the same rows, with the
//! same controls, on the same state. A resize step's coarse draw leaves the
//! structures out of the 2D views; the draw once the size settles draws
//! them again.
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
//! The RT Plan checked on the chosen series also has its beams drawn
//! (SE-75a): each beam's central axis where it crosses or lies in each 2D
//! view's plane, and its isocentre, ringed, filled when it lies on the
//! plane (`sigiledit_model::graphics::beams`, from the geometry of
//! `sigiledit_model::graphics::beam_geometry`), over the contours and under
//! the crosshair. A beam at a control point other than its first is drawn
//! there only while that control point is selected. The plan is read from
//! its file as it is now, so an angle edited moves the beam at once. Each
//! 2D view's toolbar has the *B* button while the plan has beams; it opens
//! the beam list, which shows or hides all beams or each, and selects one,
//! drawn thicker over a [`HALO`]. A row of a beam or control point selected
//! in the tag tree selects it too. Only a plan that shares the series'
//! Frame of Reference is drawn; on another, the list takes no clicks.
//!
//! The Layers panel's Plan section has the control-point stepper (SE-77;
//! 11.11, `sigiledit_model::graphics::stepping`): *‹* and *›* step the
//! selected beam one control point, stopping at its first and last
//! ([`step_control_point`]); the 2D and 3D views draw the beam there, the
//! session selects the control point's item in the tag tree, and the Linked
//! tags panel lists it ([`PanelFocus`]). Its label, *Control point 3 / 90*,
//! and the readout of the gantry, jaws and MLC in force there, inherited
//! ones included, follow a control point selected in the tag tree too
//! ([`show_beams`]). It takes no clicks without a beam of two control
//! points or more selected on a plan of the series' Frame of Reference.
//! Stepping changes the view and the selection only: no tag is written.
//! Selecting a beam scrolls the Layers panel to its end, so the stepper is
//! in view at the minimum window, where the Plan section is under the
//! fold; stepping scrolls nothing.
//!
//! *Oblique (active view)* (SE-75; 11.3) makes the active 2D view oblique
//! ([`toggle_oblique`]; `sigiledit_model::graphics::oblique`): its plane,
//! through the crosshair, is tilted from its orthogonal one and resampled
//! as a reformat is, the native view included. Its pan and zoom are of a
//! square covering the whole stack, but only the part of it that passes
//! through the stack is resampled and drawn ([`resampled_part`]); its
//! cache, and its dose's, are keyed by the whole plane ([`plane_key`]), so
//! a tilt alone resamples it. It draws the gap edges
//! where they meet the tilted plane, dashed, and two tilt handles on its
//! crosshair lines. Its title gains " · oblique", its readout gives its
//! offset along its normal and its tilt, its slider moves it along its
//! normal, and the header's angle fields show and set the tilt. *Snap to
//! beam* ([`GraphicsState::snap_to_beam`]) tilts the active view to contain
//! the selected beam's central axis at its control point, the crosshair at
//! its isocentre; it is disabled, its tooltip saying why
//! ([`GraphicsState::snap_state`]), without a beam it can snap to. Both
//! change only the view.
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
//! The fourth cell is the 3D view (SE-76; [`three_d`]): the volume in
//! patient coordinates with the current slice's plane, its slab (MIP,
//! MinIP, Average) with its own window/level, and the structures, dose and
//! beams the 2D views draw, each only where they may be drawn; the Layers
//! panel's *Surfaces*, *3D surface level* and Plan section act on it.
//!
//! The beam's-eye view (SE-78; [`bev`]) shows the plan this tab shows, at
//! the beam and control point selected here, so it steps with the
//! stepper; it is drawn with the views, while it is the view shown.
//!
//! Nothing here touches the workspace: tag editing, search, saving and
//! de-identification work the same with or without graphics.

pub mod bev;
pub mod drr;
pub mod three_d;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sigiledit_model::graphics::beam_geometry::{
    BeamGeometry, PlanBeam, plan_beams_on, position_note, series_position,
};
use sigiledit_model::graphics::beams::{BeamLayers, BeamSelection, DrawnBeam, Mark, beam_marks};
use sigiledit_model::graphics::contours::{
    Contour, Section, StructureContours, ViewPath, ViewPoint, fill_spans, native_section,
    on_slice_tolerance, plane_outline, plane_section, structure_contours,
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
    ContourLines, HINT_TEXT, IMAGE_ONLY_TEXT, Selected, StructureLinks, beam_listed,
    beam_path_text, beam_row, beam_selected_by, beam_selection_text, clicked, distance_to_path,
    dose_listed, dose_row, hit_test, selection_text,
};
use sigiledit_model::graphics::nm::NmSelector;
use sigiledit_model::graphics::oblique::{Tilt, snap_tilt};
use sigiledit_model::graphics::overlay::{
    DrawStyle, Drawn, StructureOverlays, frame_of_reference_matches,
};
use sigiledit_model::graphics::reformat::{
    BLANK, DRAG_COARSENING, FrameGate, Grid, StackFrame, ViewFrame, resample,
};
use sigiledit_model::graphics::sample::{
    gap_test, nearest, no_gaps, readout, status_text, trilinear,
};
use sigiledit_model::graphics::series::{Chip, DisplayUnit, GeometryChips, Modality, SeriesInfo};
use sigiledit_model::graphics::shortcuts::{self, InputKind, ShortcutCard, Tab};
use sigiledit_model::graphics::stepping::{self, Direction, Stepper, step, values_at};
use sigiledit_model::graphics::units::rescale;
use sigiledit_model::graphics::view::{Point, Size, max_scale, wheel_zoom_factor};
use sigiledit_model::graphics::viewer::{Changes, HANDLE_RADIUS_PX, NATIVE, VIEWS, Viewer};
use sigiledit_model::graphics::volume::{RescaledFrame, Vec3, Volume, VolumeSlice, dot};
use sigiledit_model::graphics::window_level::{self, LinkedWindowLevel, WindowChoice};
use sigiledit_model::graphics::{format_number, short_number};
use sigiledit_model::pixels::{FilePixels, Frame, SeriesLoad, SeriesPixels};
use sigiledit_model::references::Resolved;
use sigiledit_model::rt::dose::{PlanLink, referenced_plans};
use sigiledit_model::rt::plan::GANTRY_ANGLE;
use sigiledit_model::rt::{RtKind, structures::structures};
use sigiledit_model::selection::RowSelection;
use sigiledit_model::tags::{self as tag_rows, NodePath, TagExpansion};
use sigiledit_model::tree::rows::Selection;
use sigiledit_model::tree::{PatientTree, SeriesKey};
use sigiledit_model::{FileId, FileSource, ReferenceIndex, Workspace};
use sigiledit_render::{
    Colormap, DashedLine, FillSpans, LineAxis, Overlay, Polyline, RenderError, Renderer, RgbaImage,
    Samples, SliceImage, ViewParams, Wash, WindowLevel, draw_overlay,
};
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use crate::ui::{
    AppWindow, BeamRow, ControlPointStepper, DoseLevelRow, DoseSection, LinkedTagRow, LinkedTags,
    MainView, ShortcutRow, StructureLayerRow, ViewChip,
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

/// The patient's outline's fill's alpha (Body, an EXTERNAL structure):
/// about 12%, as it covers most of the image (bug 1034).
pub const EXTERNAL_FILL_ALPHA: u8 = 30;

/// An isodose line's width, in logical pixels.
const ISODOSE_WIDTH: f32 = 1.5;

/// The colour of a beam's central axis, its crossing and its isocentre
/// (SE-75a): #5AD2F4, a light blue apart from the crosshair's and a
/// missing-slice band's colours. The viewports are dark in both themes, so
/// it reads in both.
pub const BEAM_COLOUR: [u8; 3] = [0x5A, 0xD2, 0xF4];

/// A beam's lines' width, in logical pixels.
const BEAM_WIDTH: f32 = 1.5;

/// The alpha of a beam's axis that runs alongside a view's plane, crossing
/// it nowhere: about 55%, so it reads as put onto the plane.
const BEAM_ALONGSIDE_ALPHA: u8 = 140;

/// Half the size of a beam's crossing mark (×) and the radius of its
/// isocentre's ring, in logical pixels.
const BEAM_MARK_PX: f32 = 5.0;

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
/// first that shares the series' Frame of Reference and references the
/// plan `plan` (Referenced RT Plan Sequence), the plan shown beside it,
/// else the first that shares the frame, else the first; `None` when the
/// patient has none. A patient may have a dose for each of several plans
/// on one CT (bug 1032: HNC_001 has three), and the dose drawn with a plan's
/// beams is that plan's own. It is enabled only when it shares the series'
/// Frame of Reference, each read as [`structures_for`] reads it, with
/// `index`, the reference graph of `workspace` as it is now.
pub fn dose_for(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
    plan: Option<FileId>,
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
    let of_plan = |dose: FileId| {
        plan.is_some_and(|plan| {
            referenced_plans(index, workspace, dose)
                .into_iter()
                .any(|link| match link.link {
                    PlanLink::Found { files, .. } => files.contains(&plan),
                    PlanLink::Missing => false,
                })
        })
    };
    let dose = doses
        .iter()
        .find(|open| shares_frame(&open.file) && of_plan(open.id))
        .or_else(|| doses.iter().find(|open| shares_frame(&open.file)))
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

/// The RT Plan whose frame is checked on a series, and whose beams are
/// drawn on it: see [`plan_for`].
#[derive(Clone, Debug, PartialEq)]
pub struct PlanShown {
    /// Its file.
    pub file: FileId,
    /// Its Frame of Reference UID: its own, else its referenced structure
    /// set's.
    pub frame: String,
    /// Its beams with their geometry, as the file is now; none for an ion
    /// or brachytherapy plan.
    pub beams: Vec<PlanBeam>,
    /// The Series Instance UID of the plan's CT: the image series that the
    /// open RT Structure Set it references was drawn on. `None` when that
    /// structure set is not open or names no series.
    pub series: Option<String>,
}

/// The RT Plan checked against the series `key` of `tree` (11.15), among
/// `workspace`'s files as they are now, with its beams (SE-75a). A plan's
/// frame is its own Frame of Reference UID, as the reference graph reads
/// it, else that of the open RT Structure Set it references (Referenced
/// Structure Set Sequence), as the RT Plan module does not require one. A
/// plan whose frame cannot be found either way is not checked. Of the
/// patient's photon and ion plans that have one, in the tree's order: the
/// plan `wanted` when it shares the series' Frame of Reference, else the
/// first that does, else the first. A patient may have several plans on one
/// CT (bug 1032: HNC_001 has three), and the beam's-eye view opened on a
/// beam of any of them shows that plan. Read with `index`, the reference
/// graph of `workspace` as it is now.
///
/// Its beams are drawn for the patient position each one's setup in the
/// plan gives; one whose setup gives none takes the Patient Position
/// (0018,5100) of the plan's CT ([`PlanShown::series`]) when it is open,
/// else that of the series `key` when it shares the plan's frame; with
/// neither, head first supine is assumed, which the views say
/// (`sigiledit_model::graphics::beam_geometry::position_note`).
pub fn plan_for(
    workspace: &Workspace,
    index: &ReferenceIndex,
    tree: &PatientTree,
    key: &SeriesKey,
    wanted: Option<FileId>,
) -> Option<PlanShown> {
    tree.find_series(key)?;
    // Each plan with the open structure set it references, if any.
    let plans: Vec<(PlanShown, Option<FileId>)> = tree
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
            let set = index
                .references_of(workspace, open.id)
                .into_iter()
                .filter(|reference| {
                    reference.path.tag_path() == [REFERENCED_STRUCTURE_SET, REFERENCED_SOP]
                })
                .find_map(|reference| match reference.resolved {
                    Resolved::Found(files) => files.first().and_then(|id| workspace.get(*id)),
                    Resolved::Missing => None,
                });
            let frame = index
                .frame_of_reference(&open.file)
                .or_else(|| set.and_then(|set| index.frame_of_reference(&set.file)))?;
            Some((
                PlanShown {
                    file: open.id,
                    frame,
                    beams: Vec::new(),
                    series: None,
                },
                set.map(|set| set.id),
            ))
        })
        .collect();
    let series = series_frame(workspace, index, tree, key);
    let shares_frame =
        |plan: &PlanShown| frame_of_reference_matches(series.as_deref(), Some(&plan.frame));
    let (mut plan, set) = plans
        .iter()
        .find(|(plan, _)| Some(plan.file) == wanted && shares_frame(plan))
        .or_else(|| plans.iter().find(|(plan, _)| shares_frame(plan)))
        .or(plans.first())
        .cloned()?;
    plan.series = set
        .and_then(|set| workspace.get(set))
        .and_then(|set| structures(&set.file).referenced_series)
        .filter(|uid| !uid.is_empty());
    // The patient position a beam takes when its setup gives none.
    let position_of = |series: &sigiledit_model::tree::SeriesNode| {
        series
            .instances
            .iter()
            .find_map(|instance| workspace.get(instance.id))
            .and_then(|open| series_position(&open.file))
    };
    let position = plan
        .series
        .as_deref()
        .and_then(|uid| {
            tree.series()
                .find(|other| other.key.patient == key.patient && other.key.series_uid == uid)
        })
        .and_then(position_of)
        .or_else(|| {
            frame_of_reference_matches(series.as_deref(), Some(&plan.frame))
                .then(|| tree.find_series(key).and_then(position_of))
                .flatten()
        });
    plan.beams = workspace
        .get(plan.file)
        .map_or_else(Vec::new, |open| plan_beams_on(&open.file, position));
    Some(plan)
}

/// Which of the image series that show a plan the beam's-eye view opens
/// on, of `candidates`, each its place in the Graphics tab's select,
/// whether it shares the plan's Frame of Reference, and whether it is the
/// plan's CT ([`PlanShown::series`]): the plan's CT, so the DRR is cast
/// through the series the plan was made on; else the first that shares the
/// plan's frame; else the first. `None` with none.
pub fn series_for_plan(candidates: &[(usize, bool, bool)]) -> Option<usize> {
    candidates
        .iter()
        .find(|(_, _, referenced)| *referenced)
        .or_else(|| candidates.iter().find(|(_, same, _)| *same))
        .or(candidates.first())
        .map(|(at, _, _)| *at)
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
    /// Times the 2D views' draws were made, at a size they can be drawn
    /// at, with or without a renderer to draw them.
    pub view_draws: u64,
    /// Times one 2D view's structures, with any shown, were made into what
    /// it draws over its image: never in a resize step's coarse draw (bug
    /// 1034).
    pub structure_overlays: u64,
}

/// A clock in ms from a fixed start, for the [`FrameGate`].
pub type FrameClock = Rc<dyn Fn() -> f64>;

/// The least time, in ms, between the end of one draw of the 2D views and
/// the next while their viewports change size, and how long the size must
/// stay the same before the views draw at it: one frame at 60 Hz (story
/// 867). See [`ResizePacing`].
pub const RESIZE_FRAME_MS: f64 = 1000.0 / 60.0;

/// How much finer than its viewport a 2D view is drawn during a resize,
/// after the first step's draw (story 937): a quarter of the pixels across,
/// a sixteenth in all, so a draw on the software adapter, about 180 ms at
/// full size for a CT, is short enough for the window to keep up with an
/// edge drag. The draw once the size settles is at full size.
pub const RESIZE_COARSE_SCALE: f32 = 0.25;

/// How long, in ms, a full-size draw of a resize may take for the next
/// burst's first step to draw at full size too (story 937): a GPU's take
/// some 30 to 50 ms, the software adapter's some 400, which would stall
/// the window at the start of an edge drag. The first step draws coarse
/// only when the last two full-size draws both took longer, so that one
/// slow by a cost paid once, such as the first draw's setting up, does not
/// make a GPU's draws coarse.
pub const RESIZE_SLOW_FULL_MS: f64 = 100.0;

/// How a resize step draws the views: see [`ResizePacing::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeDraw {
    /// At full size: the first step of a burst, so a lone change (a panel
    /// shown, a maximize) draws as it did, unless full-size draws are slow.
    Full,
    /// At [`RESIZE_COARSE_SCALE`]: a later step, while the size keeps
    /// changing.
    Coarse,
}

/// When the 2D views draw while their viewports change size (story 867).
///
/// A window resize, by an edge drag or maximize, changes the viewports'
/// size many times in a row, and each draw of the views renders them on
/// the graphics adapter and copies them back: tens of ms on a GPU, over
/// 100 ms on the software adapter. Drawing at every step held the window
/// up. So a step draws only when a frame interval, [`RESIZE_FRAME_MS`], has
/// passed since the last draw ended, which leaves the window at least that
/// long to show itself between two draws; in between, the views show their
/// last pictures, fitted to the new size with their aspect ratio kept.
/// Once no step has come for a frame interval, the views draw once more at
/// the size they settled at, if a step was left undrawn.
///
/// The first step of a burst draws at full size; a later one draws coarse
/// ([`ResizeDraw::Coarse`]), so each draw while the size keeps changing is
/// quick on any adapter, and the draw once it settles, then always made,
/// is at full size (story 937).
///
/// A draw may end after it starts, as in the web build, whose draws are
/// asynchronous: a step while one is under way waits for it, and the views
/// show old pictures ([`stale`](Self::stale)) until the draw at the size
/// they settled at has ended.
///
/// It reads no clock and starts no timer: the caller passes the time, from
/// the Graphics tab's [`FrameClock`], so a test says when a frame passed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResizePacing {
    /// When the last draw of the burst ended, in ms; none before the first.
    last_draw: Option<f64>,
    /// Whether a step since then was not drawn.
    behind: bool,
    /// Whether a draw a step or the settling asked for has not ended yet.
    drawing: bool,
    /// Whether a step of the burst has drawn.
    stepped: bool,
    /// Whether a step of the burst drew coarse.
    coarse: bool,
    /// When the full-size draw under way started, in ms, if it started with
    /// no other draw under way, so that its time is its own.
    full_started: Option<f64>,
    /// How long the last two full-size draws took, in ms, the later last;
    /// kept from burst to burst.
    full_took: [Option<f64>; 2],
}

impl ResizePacing {
    /// A size change at `now` ms: whether to draw the views at it now, and
    /// how. The first step of a burst draws at once, at full size, so a
    /// lone change (a panel shown or hidden) draws as it did, unless the
    /// last two full-size draws took over [`RESIZE_SLOW_FULL_MS`]; a later
    /// one coarse. A clock that went back draws too.
    pub fn step(&mut self, now: f64) -> Option<ResizeDraw> {
        let due = !self.drawing
            && self
                .last_draw
                .is_none_or(|end| now < end || now - end >= RESIZE_FRAME_MS);
        self.behind = !due;
        if !due {
            return None;
        }
        self.drawing = true;
        let slow = self
            .full_took
            .iter()
            .all(|took| took.is_some_and(|ms| ms > RESIZE_SLOW_FULL_MS));
        if !std::mem::replace(&mut self.stepped, true) && !slow {
            self.full_started = Some(now);
            Some(ResizeDraw::Full)
        } else {
            self.coarse = true;
            Some(ResizeDraw::Coarse)
        }
    }

    /// The views' draw ended at `now` ms: if a step or the settling asked
    /// for it, the next step's frame interval counts from now. Another
    /// draw's end changes nothing.
    pub fn drawn(&mut self, now: f64) {
        if std::mem::take(&mut self.drawing) {
            self.last_draw = Some(now);
            if let Some(started) = self.full_started.take() {
                self.full_took = [self.full_took[1], Some(now - started)];
            }
        }
    }

    /// Whether a step was left undrawn since the last draw it asked for.
    pub fn behind(&self) -> bool {
        self.behind
    }

    /// Whether the views show pictures drawn at an older size: a step was
    /// left undrawn, or the draw at the newest size has not ended.
    pub fn stale(&self) -> bool {
        self.behind || self.drawing
    }

    /// No step came for a frame interval, at `now` ms: the burst ended.
    /// Gives whether the views must draw once more, at full size: a step
    /// was left undrawn, or one drew coarse. That draw then counts as under
    /// way until [`drawn`](Self::drawn); the next step starts a new burst.
    /// It is timed only if no draw is under way. In the web build one may
    /// be: the draw asked for then starts only once that one has ended, and
    /// [`drawn`](Self::drawn) is told once, when it ends, so timed from now
    /// it would count the wait for the other draw too, and read as slower
    /// than it is.
    pub fn settle(&mut self, now: f64) -> bool {
        let redraw = self.behind || self.coarse;
        let full_started = match (redraw, self.drawing) {
            (true, false) => Some(now),
            (true, true) => None,
            (false, _) => self.full_started,
        };
        *self = Self {
            drawing: self.drawing || redraw,
            full_started,
            full_took: self.full_took,
            ..Self::default()
        };
        redraw
    }
}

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

/// What the Linked tags panel lists (SE-77): an overlay selected in the
/// views (a structure, contour or the dose), or the beam and control point
/// selected. While both are selected, the one selected last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelFocus {
    /// The structure, contour or dose selected.
    Overlay,
    /// The beam and control point selected.
    Beam,
}

/// The Graphics tab's state: the series the select lists and the one
/// chosen, its pixels, and the renderer once it has started; and the
/// beam's-eye view's (SE-78), which shows the plan the tab shows.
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
    /// When the 2D views draw while their viewports change size.
    resize: ResizePacing,
    /// Whether the views' draw under way is a resize step's coarse one.
    resize_coarse: bool,
    /// Each 2D view's overlays drawn apart in a coarse draw: one image a
    /// view, drawn again in place at each step.
    overlay_layers: RefCell<[RgbaImage; VIEWS]>,
    /// Why each 2D view's last draw failed, if it did: the view is left
    /// black, and the error is written to the standard error.
    draw_errors: RefCell<[Option<String>; VIEWS]>,
    /// Draws the views once more when their viewports stopped changing
    /// size, if a size was left undrawn: apart from `frame_timer`, which
    /// each draw restarts.
    resize_timer: slint::Timer,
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
    /// Whether a draw of the views has been started and has not ended: in
    /// the web build, whose draws end after `draw_views` returns. A resize
    /// step's draw then ends with it ([`resize_draw_ended`]); with none in
    /// flight, at once. Never set on the desktop.
    draw_in_flight: bool,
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
    /// The structures chosen in the Structures section and the beam's-eye
    /// view's legend, which share it.
    structure_selection: RowSelection,
    /// The structures the beam's-eye view drew last, projected, and what
    /// for: reused while only the view's size changes (bug 1034).
    bev_structures: bev::BevStructures,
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
    /// The beams of the RT Plan shown on the chosen series, as its file is
    /// now, with their geometry; none without one (SE-75a).
    beams: Vec<PlanBeam>,
    /// Whether beams show, each beam shows, and the beam selected.
    beam_layers: BeamLayers,
    /// The Series Instance UID of that plan's CT, when its structure set
    /// names one ([`PlanShown::series`]).
    plan_series: Option<String>,
    /// The RT Plan the beam's-eye view was last opened on, which
    /// [`plan_for`] shows on a series sharing its frame in place of the
    /// first such plan: a patient may have several plans on one CT.
    wanted_plan: Option<FileId>,
    /// The beam list's rows, the window's model.
    beam_rows: Rc<VecModel<BeamRow>>,
    /// The beam whose control-point stepper the Layers panel was last
    /// scrolled to: a beam newly selected scrolls it into view once.
    stepper_shown_for: std::cell::Cell<Option<usize>>,
    /// Which selection the Linked tags panel lists while both a beam and
    /// an overlay are selected: the one selected last (SE-77).
    panel_focus: PanelFocus,
    /// Raised each time the structure set's structures change, so the 3D
    /// view's surfaces are made again.
    structure_serial: u64,
    /// The 3D view (SE-76).
    scene3d: three_d::Scene3dState,
    /// Whether the shortcut card was opened from the 3D view, and lists its
    /// rows.
    card_3d: bool,
    /// The plan's pending marks, for the beam's-eye view (SE-78).
    plan_pending: bev::PlanPending,
    /// What the beam's-eye view says in place of a plan it could not show.
    bev_note: Option<String>,
    /// Times the beam's-eye view was drawn.
    bev_draws: u64,
    /// Whether the Graphics tab's views were left undrawn while the
    /// beam's-eye view hid them: they draw when the tab shows again.
    views_stale: bool,
    /// The beam's-eye view's DRR (SE-79).
    drr: drr::DrrState,
    /// Whether starting the renderer found no adapter, or in the browser no
    /// WebGPU: the DRR cannot run.
    adapter_missing: bool,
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
            resize: ResizePacing::default(),
            resize_coarse: false,
            overlay_layers: RefCell::new(std::array::from_fn(|_| RgbaImage {
                width: 0,
                height: 0,
                pixels: Vec::new(),
            })),
            draw_errors: RefCell::default(),
            resize_timer: slint::Timer::default(),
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
            draw_in_flight: false,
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
            structure_selection: RowSelection::default(),
            bev_structures: bev::BevStructures::default(),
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
            beams: Vec::new(),
            beam_layers: BeamLayers::new(),
            plan_series: None,
            wanted_plan: None,
            beam_rows: Rc::new(VecModel::default()),
            stepper_shown_for: std::cell::Cell::new(None),
            panel_focus: PanelFocus::Overlay,
            structure_serial: 0,
            scene3d: three_d::Scene3dState::default(),
            card_3d: false,
            plan_pending: bev::PlanPending::default(),
            bev_note: None,
            bev_draws: 0,
            views_stale: false,
            drr: drr::DrrState::default(),
            adapter_missing: false,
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
    /// on it of another Frame of Reference, and no structure set, dose or
    /// plan's beams that share its frame left to draw. A plan that shares
    /// it counts only when one of its beams has a geometry to draw
    /// ([`BeamLayers::has_geometry`]): beams with no gantry angle, couch
    /// angle or isocentre in force draw nothing.
    pub fn dimmed(&self) -> bool {
        self.check.is_mismatch()
            && self.native().is_some()
            && !self.overlays.enabled()
            && !self.dose_overlays.enabled()
            && !self.beam_layers.has_geometry(&self.beams)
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
        if selected.is_some() {
            self.panel_focus = PanelFocus::Overlay;
        }
        self.selected = selected;
        changed
    }

    /// What the Linked tags panel lists now: the selection made last of
    /// an overlay and a beam, or whichever of them is selected; `None` with
    /// neither.
    pub fn panel_focus(&self) -> Option<PanelFocus> {
        let beam = self.beam_layers.selection().is_some();
        match (self.selected.is_some(), beam) {
            (true, true) => Some(self.panel_focus),
            (true, false) => Some(PanelFocus::Overlay),
            (false, true) => Some(PanelFocus::Beam),
            (false, false) => None,
        }
    }

    /// The tag-tree row of the beam selected, with its plan's file: its
    /// control point's Control Point Sequence item, else its Beam Sequence
    /// item (SE-77).
    pub fn selected_beam_row(&self) -> Option<(FileId, NodePath)> {
        let plan = self.beam_layers.plan()?;
        let selection = self.beam_layers.selection()?;
        Some((plan, beam_row(&self.beams, selection)?))
    }

    /// The file and the tag-tree row of what the Linked tags panel lists:
    /// [`GraphicsState::selected_row`] for an overlay, else
    /// [`GraphicsState::selected_beam_row`].
    pub fn linked_target(&self, workspace: &Workspace) -> Option<(FileId, NodePath)> {
        match self.panel_focus()? {
            PanelFocus::Overlay => self.selected_row(workspace),
            PanelFocus::Beam => self.selected_beam_row(),
        }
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
        if self.panel_focus() == Some(PanelFocus::Beam) {
            let listed = self.beam_layers.plan().zip(self.beam_layers.selection());
            let listed = listed.and_then(|(file, selection)| {
                let open = workspace.get(file)?;
                Some((file, beam_listed(&open.file, &self.beams, selection)))
            });
            self.show_linked_rows(workspace, listed, GANTRY_ANGLE);
            return;
        }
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
        self.show_linked_rows(workspace, listed, linked);
    }

    /// Lists the elements `listed` of a file in the Linked tags panel, tag
    /// `linked` highlighted; none without.
    fn show_linked_rows(
        &mut self,
        workspace: &Workspace,
        listed: Option<(FileId, Vec<NodePath>)>,
        linked: u32,
    ) {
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
        if self.panel_focus() == Some(PanelFocus::Beam)
            && let Some(selection) = self.beam_layers.selection()
        {
            let beam = self.beams.get(selection.beam);
            let control_point = beam
                .filter(|beam| selection.control_point < beam.points.len())
                .map(|_| selection.control_point);
            return LinkedTags {
                shown: true,
                selection: beam_selection_text(
                    beam.map_or("\u{2014}", |beam| beam.label.as_str()),
                    control_point,
                )
                .into(),
                path: beam_path_text(selection.beam, control_point).into(),
                empty_text: SharedString::new(),
                error: self.linked_error.clone().into(),
            };
        }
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
        if structures_before != self.structures {
            self.structure_serial += 1;
        }
        // Another structure set's rows are other structures: none chosen.
        if overlays_before.set() != self.overlays.set() {
            self.structure_selection.clear();
        }
        self.structure_selection.set_len(self.structures.len());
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
                    selected: self.structure_selection.is_selected(index),
                }
            })
            .collect()
    }

    /// Shows `shown`'s beams on the chosen series: the RT Plan file and its
    /// beams as the file is now; or, with `None`, no plan. They may be drawn
    /// only when the frame-of-reference check, taken first
    /// ([`GraphicsState::set_check`]), draws the plan. The same file keeps
    /// the beams' choices and selection. Gives whether what the views draw
    /// changed.
    pub fn set_plan(&mut self, shown: Option<PlanShown>) -> bool {
        let before = (
            self.beam_layers.clone(),
            std::mem::take(&mut self.beams),
            self.plan_series.take(),
        );
        match shown {
            Some(shown) => {
                let enabled = self.check.draws(Shown::Plan);
                self.beam_layers
                    .show(shown.file, shown.beams.len(), enabled);
                self.beams = shown.beams;
                self.plan_series = shown.series;
            }
            None => {
                self.beam_layers.clear();
                self.plan_series = None;
            }
        }
        before
            != (
                self.beam_layers.clone(),
                self.beams.clone(),
                self.plan_series.clone(),
            )
    }

    /// The Series Instance UID of the CT of the plan shown
    /// ([`PlanShown::series`]), if it is known.
    pub fn plan_series(&self) -> Option<&str> {
        self.plan_series.as_deref()
    }

    /// The RT Plan to show on a series that shares its frame, in place of
    /// the first such plan ([`plan_for`]), if one was asked for.
    pub fn wanted_plan(&self) -> Option<FileId> {
        self.wanted_plan
    }

    /// Shows the RT Plan `file` from now on on a series that shares its
    /// frame, as when the beam's-eye view opens on one of its beams. Gives
    /// whether it was not the plan wanted already.
    pub fn want_plan(&mut self, file: FileId) -> bool {
        self.wanted_plan.replace(file) != Some(file)
    }

    /// What the views say about the patient position the beams are drawn
    /// for: that head first supine is assumed, when a beam that is drawn
    /// has no position in the plan or its image series; `None` otherwise,
    /// and while the plan is not drawn on the series.
    pub fn position_note(&self) -> Option<&'static str> {
        if !self.beam_layers.enabled() || !self.check.draws(Shown::Plan) {
            return None;
        }
        position_note(
            self.beams
                .iter()
                .filter(|beam| beam.drawn_point(None).is_some()),
        )
    }

    /// The image series the select lists, in its order.
    pub fn series_keys(&self) -> &[SeriesKey] {
        &self.series
    }

    /// The beams of the plan shown, as its file is now.
    pub fn beams(&self) -> &[PlanBeam] {
        &self.beams
    }

    /// Whether beams show, each beam shows, and the beam selected.
    pub fn beam_layers(&self) -> &BeamLayers {
        &self.beam_layers
    }

    /// The beams the views draw now: each beam shown with a geometry, only
    /// while the plan shares the series' Frame of Reference.
    pub fn drawn_beams(&self) -> Vec<DrawnBeam<'_>> {
        if !self.check.draws(Shown::Plan) {
            return Vec::new();
        }
        self.beam_layers.drawn(&self.beams)
    }

    /// Selects `selection`, a beam of the plan shown and its control point,
    /// or none. Gives whether the selection changed.
    pub fn select_beam(&mut self, selection: Option<BeamSelection>) -> bool {
        let changed = self.beam_layers.select(selection);
        if self.beam_layers.selection().is_some() && selection.is_some() {
            self.panel_focus = PanelFocus::Beam;
        }
        changed
    }

    /// The control-point stepper (11.11, SE-77) for the beam selected, only
    /// while the plan shares the series' Frame of Reference.
    pub fn stepper(&self) -> Stepper {
        Stepper::of(&self.beams, self.stepper_selection())
    }

    /// The beam selection the stepper steps: none while the plan may not be
    /// drawn on the series.
    fn stepper_selection(&self) -> Option<BeamSelection> {
        self.beam_layers
            .selection()
            .filter(|_| self.beam_layers.enabled() && self.check.draws(Shown::Plan))
    }

    /// Steps the beam selected to its control point before or after
    /// (11.11, SE-77), stopping at its first and last: the 2D and 3D views
    /// draw the beam there ([`GraphicsState::show_control_point`]). Changes
    /// only the view and the selection, never a tag. Gives whether it
    /// stepped.
    pub fn step_control_point(&mut self, direction: Direction) -> bool {
        match step(&self.beams, self.stepper_selection(), direction) {
            Some(next) => self.show_control_point(next),
            None => false,
        }
    }

    /// The stepper as the Layers panel's Plan section shows it: its label,
    /// whether it and each button take clicks, and the readout of the
    /// gantry, jaws and MLC in force at the control point shown.
    pub fn control_point_stepper(&self) -> ControlPointStepper {
        let stepper = self.stepper();
        let values = self.stepper_selection().and_then(|selection| {
            let beam = self.beams.get(selection.beam)?;
            values_at(beam, stepper.index?)
        });
        let text = values.as_ref().map(stepping::readout).unwrap_or_default();
        ControlPointStepper {
            enabled: stepper.enabled,
            can_previous: stepper.can_previous,
            can_next: stepper.can_next,
            label: stepper.label().into(),
            angles: text.angles.into(),
            jaws: text.jaws.into(),
            mlc: text.mlc.into(),
        }
    }

    /// Whether *Snap to beam* can snap the active view now (11.3), and if
    /// not, why: no stack, no plan of the series' Frame of Reference (the
    /// 11.15 check), no beam selected, no geometry at its control point,
    /// or its isocentre outside the series' voxel centres, where the
    /// crosshair cannot go and the snapped plane would miss it.
    pub fn snap_state(&self) -> SnapState {
        let Some(native) = self
            .native()
            .filter(|native| native.viewer.stack().is_some())
        else {
            return SnapState::Disabled(SNAP_NO_STACK);
        };
        if !self.check.draws(Shown::Plan) || !self.beam_layers.enabled() {
            return SnapState::Disabled(SNAP_NO_PLAN);
        }
        let Some(selection) = self.beam_layers.selection() else {
            return SnapState::Disabled(SNAP_NO_BEAM);
        };
        native.snap_state_for(self.snap_geometry(selection))
    }

    /// The geometry *Snap to beam* snaps to for `selection`: its beam's at
    /// its control point, or at the first that has one.
    fn snap_geometry(&self, selection: BeamSelection) -> Option<&BeamGeometry> {
        self.beams
            .get(selection.beam)?
            .drawn_point(Some(selection.control_point))
            .map(|(_, geometry)| geometry)
    }

    /// *Snap to beam* (11.3): the active view made oblique, its plane
    /// containing the selected beam's central axis, through its isocentre,
    /// where the crosshair goes. Nothing when [`GraphicsState::snap_state`]
    /// says it cannot. Changes only the view.
    pub fn snap_to_beam(&mut self) -> Changes {
        if self.snap_state() != SnapState::Ready {
            return Changes::default();
        }
        let Some(geometry) = self
            .beam_layers
            .selection()
            .and_then(|selection| self.snap_geometry(selection))
            .copied()
        else {
            return Changes::default();
        };
        let Some(native) = self.native_mut() else {
            return Changes::default();
        };
        let Some(base) = native.viewer.orthogonal_frame(native.viewer.active()) else {
            return Changes::default();
        };
        let (tilt, point) = snap_tilt(&base, &geometry);
        native.viewer.snap(tilt, point)
    }

    /// What selecting row `node` of `file` in the tag tree selects of the
    /// beams: `Some` with the beam and control point it is in, or with
    /// none for another row of the plan; `None` for a row of another file,
    /// which leaves the beams' selection as it is.
    pub fn beam_selected_by(
        &self,
        file: FileId,
        node: Option<&NodePath>,
    ) -> Option<Option<BeamSelection>> {
        (self.beam_layers.plan() == Some(file))
            .then(|| node.and_then(|node| beam_selected_by(&self.beams, node)))
    }

    /// The beam list's rows, for the window's life.
    pub fn beam_rows_model(&self) -> ModelRc<BeamRow> {
        ModelRc::from(self.beam_rows.clone())
    }

    /// The beam list's rows as they should show now: each beam's name, its
    /// gantry and couch angles at the control point it is drawn at (the
    /// selected one for the beam selected), its checkbox, and whether it is
    /// selected.
    pub fn beam_rows(&self) -> Vec<BeamRow> {
        let selection = self.beam_layers.selection();
        self.beams
            .iter()
            .enumerate()
            .map(|(index, beam)| {
                let selected = selection.filter(|s| s.beam == index);
                let wanted = selected.map(|s| s.control_point);
                let angles = wanted
                    .and_then(|point| beam.points.get(point)?.angles)
                    .or_else(|| {
                        let (point, _) = beam.drawn_point(wanted)?;
                        beam.points[point].angles
                    })
                    .or_else(|| beam.points.iter().find_map(|point| point.angles));
                BeamRow {
                    name: beam.label.clone().into(),
                    angles: angles
                        .map_or_else(String::new, |angles| {
                            format!(
                                "G {} T {}",
                                crate::plan_view::angle_text(angles.gantry),
                                crate::plan_view::angle_text(angles.couch)
                            )
                        })
                        .into(),
                    visible: self.beam_layers.visible(index),
                    selected: selected.is_some(),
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
    /// the first is shown in the select: while the tab is shown the session
    /// then chooses the one [`GraphicsState::series_to_choose`] gives, so
    /// the series shown is the series loaded (bug 1032).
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

    /// The series to choose, by its index in the select, when the tab is
    /// shown with none chosen (bug 1032): the series `selection` in the
    /// patient tree is, or is in, when the select lists it; else the
    /// first. `None` when one is chosen already or none is listed, so
    /// opening the tab again starts no second load.
    pub fn series_to_choose(&self, tree: &PatientTree, selection: &Selection) -> Option<usize> {
        if self.chosen.is_some() || self.series.is_empty() {
            return None;
        }
        let selected = match selection {
            Selection::None => None,
            Selection::Series(key) => Some(key.clone()),
            Selection::Instances(files) => files.first().and_then(|file| {
                tree.series()
                    .find(|series| series.instances.iter().any(|i| i.id == *file))
                    .map(|series| series.key.clone())
            }),
        };
        let at = selected.and_then(|key| self.series.iter().position(|shown| *shown == key));
        Some(at.unwrap_or(0))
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

    /// Why 2D view `view`'s last draw failed, if it did.
    pub fn draw_error(&self, view: usize) -> Option<String> {
        self.draw_errors.borrow().get(view).cloned().flatten()
    }

    /// Keeps how 2D view `view`'s draw ended: an error is written to the
    /// standard error the first time it is met, not at each draw, as the
    /// view is left black without it.
    fn note_draw(&self, view: usize, error: Option<&RenderError>) {
        let error = error.map(ToString::to_string);
        let mut errors = self.draw_errors.borrow_mut();
        if error.is_some() && errors[view] != error {
            eprintln!(
                "SigilEdit could not draw 2D view {} of {VIEWS}: {}",
                view + 1,
                error.as_deref().unwrap_or_default()
            );
        }
        errors[view] = error;
    }
}

/// View › Graphics, Ctrl+2: shows the Graphics tab, starting the renderer
/// the first time.
pub(crate) fn open(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    window.set_main_view(MainView::Graphics);
    start_renderer_once(state, window);
    if state.borrow().views_stale {
        draw_views(state, window);
    }
}

/// Starts the renderer, unless it was started before: the Graphics tab's
/// first opening, or the beam's-eye view's DRR turned on (SE-79).
pub(crate) fn start_renderer_once(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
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

/// A reformat resampled for drawing: the plane it was made on and its
/// resolution, and the image.
#[derive(Clone, Debug)]
struct CachedReformat {
    /// The plane ([`plane_key`]), and whether it was resampled on the
    /// coarser grid of a drag.
    key: (u64, bool),
    /// Its grid.
    grid: Grid,
    /// Where its top-left corner is in the view, in mm across and down
    /// from the plane's: an oblique view's image covers only the part of
    /// its plane that passes through the stack ([`resampled_part`]).
    offset: [f64; 2],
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
    /// The reformats last resampled, for each view: views 1 and 2, and the
    /// native view while it is oblique.
    reformats: [Option<CachedReformat>; VIEWS],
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
    /// Where the grid's top-left corner is in the view, in mm across and
    /// down: the view's image's ([`resampled_part`]).
    offset: [f64; 2],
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
                let [across, down] = self.offset;
                let lines = isolines(&self.values, self.grid, at)
                    .into_iter()
                    .map(|line| {
                        line.into_iter()
                            .map(|(u, v)| (u + across, v + down))
                            .collect()
                    })
                    .collect();
                self.lines.push((key, lines));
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

/// What a cache knows a view's plane by: its corner, its axes and its
/// size, each to a millionth (of a mm, for the corner), as one number.
/// Moving the crosshair within a plane leaves it as it is, though the
/// corner of a tilted plane worked out again may differ in its last bits;
/// moving or tilting the plane changes it.
fn plane_key(frame: &ViewFrame) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    for value in frame
        .origin
        .iter()
        .chain(&frame.right)
        .chain(&frame.down)
        .chain(&frame.size)
    {
        ((value * 1e6).round() as i64).hash(&mut hasher);
    }
    hasher.finish()
}

/// What view `view`, on `frame`, is resampled over, at full resolution:
/// the plane, its grid, and where its top-left corner is in the view, in
/// mm across and down. A reformat is the whole of its plane; the `oblique`
/// view only the part of it that passes through the stack, on the same
/// pixels, the rest being blank (the owner's decision on PR 447's review).
fn resampled_part(
    stack: &StackFrame,
    view: usize,
    frame: ViewFrame,
    oblique: bool,
) -> (ViewFrame, Grid, [f64; 2]) {
    if oblique {
        let part = stack.oblique_footprint(&frame);
        (part.frame, part.grid, part.offset)
    } else {
        (frame, stack.grid(view), [0.0; 2])
    }
}

/// The text of `angle` degrees as the angle fields and the readout show it:
/// one decimal, with a true minus sign.
pub fn angle_text(angle: f64) -> String {
    format_number(angle, 1)
}

/// The angle a field's `text` gives, in degrees: a number, with an
/// optional ° and either minus sign. `None` for anything else.
pub fn parse_angle(text: &str) -> Option<f64> {
    let text = text
        .trim()
        .trim_end_matches('°')
        .trim()
        .replace('\u{2212}', "-");
    text.parse::<f64>().ok().filter(|angle| angle.is_finite())
}

/// Why *Snap to beam* cannot snap now, as its tooltip says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapState {
    /// It can: the selected beam's geometry is known and its isocentre is
    /// in the series.
    Ready,
    /// It cannot, for this reason.
    Disabled(&'static str),
}

/// *Snap to beam*'s tooltip when it can snap.
pub const SNAP_TOOLTIP: &str = "Tilt the active view to contain the selected beam's central axis";
/// Its tooltip with no stack to tilt.
pub const SNAP_NO_STACK: &str = "Load an image series whose slices form a stack to snap";
/// Its tooltip with no plan of the series' Frame of Reference.
pub const SNAP_NO_PLAN: &str = "No RT Plan in this series' frame of reference";
/// Its tooltip with no beam selected.
pub const SNAP_NO_BEAM: &str = "Select a beam to snap to";
/// Its tooltip for a beam with no gantry angle, couch angle or isocentre.
pub const SNAP_NO_GEOMETRY: &str =
    "The selected beam has no gantry angle, couch angle or isocentre to snap to";
/// Its tooltip for a beam whose isocentre is outside the series.
pub const SNAP_OUTSIDE: &str = "The beam's isocentre is outside this series";

/// How far outside the stack's voxel centres an isocentre may be and still
/// be snapped to, in mm: only what arithmetic leaves, far below a voxel.
const SNAP_REACH_MM: f64 = 1e-6;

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

    /// Reformat `view` (1 or 2, or the native view while it is oblique)
    /// through the crosshair, as the renderer's slice in the display unit,
    /// [`sigiledit_render::BLANK`] where there is no data, with its grid.
    /// Resampled only when its plane has moved along its normal or tilted
    /// since the last; moving the crosshair within it reuses it. Always at
    /// full resolution.
    pub fn reformat_image(
        &mut self,
        pixels: &SeriesPixels,
        view: usize,
    ) -> Option<(SliceImage, Grid)> {
        self.reformat_for(pixels, view, ReformatPass::FULL)
            .map(|(image, grid, _, _)| (image, grid))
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
    ) -> Option<(SliceImage, Grid, [f64; 2], Reformatted)> {
        if !self.resampled(view) {
            return None;
        }
        let stack = self.viewer.stack()?;
        let frame = self.viewer.frame(view)?;
        let key = (plane_key(&frame), pass.coarse);
        if let Some(cached) = &self.reformats[view] {
            let made = if cached.key == key {
                Reformatted::Cached
            } else if !pass.may_resample {
                Reformatted::Stale
            } else {
                Reformatted::Resampled
            };
            if made != Reformatted::Resampled {
                return Some((cached.image.clone(), cached.grid, cached.offset, made));
            }
        }
        let oblique = self.viewer.oblique_view() == Some(view);
        let (frame, full, offset) = resampled_part(stack, view, frame, oblique);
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
        self.reformats[view] = Some(CachedReformat {
            key,
            grid,
            offset,
            image: image.clone(),
        });
        Some((image, grid, offset, Reformatted::Resampled))
    }

    /// Whether a reformat shown is not yet what a draw at rest shows: made
    /// on a drag's coarser grid, or left behind its plane by the gate. Once
    /// the drag ends, the views are drawn again at full resolution.
    fn reformats_rough(&self) -> bool {
        self.reformats.iter().enumerate().any(|(view, cached)| {
            cached.as_ref().is_some_and(|cached| {
                if !self.resampled(view) {
                    return false;
                }
                match self.viewer.frame(view) {
                    Some(frame) => cached.key != (plane_key(&frame), false),
                    None => false,
                }
            })
        })
    }

    /// Whether view `view` shows a plane resampled from the stack: views 1
    /// and 2, and the oblique view (11.3); the native view otherwise shows
    /// its slice as it is.
    fn resampled(&self, view: usize) -> bool {
        view < VIEWS && (view != NATIVE || self.viewer.oblique_view() == Some(NATIVE))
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
    /// plane has moved along its normal or tilted, or the dose has changed, so panning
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
        let resampled = self.resampled(view);
        let (place, frame, grid, offset) = if !resampled {
            let [between_rows, between_columns] = stack.pixel_spacing;
            let grid = Grid {
                columns: stack.columns,
                rows: stack.rows,
                spacing: [between_columns, between_rows],
            };
            (self.viewer.slice as u64, frame, grid, [0.0; 2])
        } else {
            let place = plane_key(&frame);
            let oblique = self.viewer.oblique_view() == Some(view);
            let (frame, grid, offset) = resampled_part(stack, view, frame, oblique);
            let grid = if pass.coarse {
                grid.coarsened(DRAG_COARSENING)
            } else {
                grid
            };
            (place, frame, grid, offset)
        };
        let coarse = resampled && pass.coarse;
        let key = (place, serial, coarse);
        let cached = self.dose_planes.get(view)?;
        let stale_allowed = resampled
            && !pass.may_resample
            && cached.as_ref().is_some_and(|cached| cached.key.1 == serial);
        if !stale_allowed && cached.as_ref().is_none_or(|cached| cached.key != key) {
            let mut values = resample_plane(dose, &frame, grid);
            if resampled && !self.gaps.is_empty() {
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
                offset,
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
        let [across, down] = plane.offset;
        let pan = [
            (transform.pan.x + transform.scale * across as f32) * scale,
            (transform.pan.y + transform.scale * down as f32) * scale,
        ];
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
                pan,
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
        if self.resampled(view) {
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
        if let Some(position) = self.oblique_position(view) {
            return (format!("{}{OBLIQUE_SUFFIX}", plane.title()), position);
        }
        let at = crosshair.point[plane.axis_index()];
        (
            plane.title().to_owned(),
            format!("{} {} mm", plane.axis(), format_number(at, 1)),
        )
    }

    /// The oblique view `view`'s position readout (11.3), while it is
    /// oblique: its plane's offset along its normal from the stack's
    /// middle, and its tilt, such as *d 3.5 mm · H 30.0° V −15.0°*.
    pub fn oblique_position(&self, view: usize) -> Option<String> {
        let (oblique, tilt) = self.viewer.oblique()?;
        if oblique != view {
            return None;
        }
        let place = self.viewer.oblique_place()?;
        Some(format!(
            "d {} mm · H {}° V {}°",
            format_number(place.offset, 1),
            angle_text(tilt.about_right),
            angle_text(tilt.about_down)
        ))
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
        if !self.resampled(view) {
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
    /// view `view`, in the view's mm: what a click there can hit. On a
    /// reformat that is each structure's outline ([`Native::outline`]), not
    /// its contours' cuts, so a click inside a structure, away from its
    /// outline, hits nothing; each piece of the outline counts as the
    /// contour whose cut lies nearest it.
    fn contour_lines(&self, view: usize, drawn: &[Drawn]) -> Vec<ContourLines> {
        if self.resampled(view) {
            return drawn
                .iter()
                .flat_map(|structure| self.outline_lines(view, structure))
                .collect();
        }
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

    /// `structure`'s outline on reformat `view` as [`ContourLines`]: each
    /// segment of it given to the contour whose cut, on this plane, lies
    /// nearest the segment's middle, so a hit on the outline's side between
    /// two slices, or on an end half a slice out, selects a contour of one
    /// of those slices.
    fn outline_lines(&self, view: usize, structure: &Drawn) -> Vec<ContourLines> {
        let cuts: Vec<(usize, Vec<ViewPath>)> = self
            .sections(view, structure.contours)
            .into_iter()
            .zip(structure.items)
            .filter(|(section, _)| !section.lines.is_empty())
            .map(|(section, item)| (*item, section.lines))
            .collect();
        if cuts.is_empty() {
            return Vec::new();
        }
        let nearest = |at: ViewPoint| {
            cuts.iter()
                .enumerate()
                .map(|(index, (_, lines))| {
                    let distance = lines
                        .iter()
                        .map(|line| distance_to_path(at, &line.points, line.closed))
                        .fold(f64::INFINITY, f64::min);
                    (index, distance)
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(0, |(index, _)| index)
        };
        let mut pieces: Vec<Vec<ViewPath>> = vec![Vec::new(); cuts.len()];
        for path in self.outline(view, structure.contours) {
            let points = &path.points;
            let segments = match points.len() {
                0 => 0,
                1 => 1,
                count if path.closed => count,
                count => count - 1,
            };
            for i in 0..segments {
                let a = points[i];
                let b = points[(i + 1) % points.len()];
                let middle = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                pieces[nearest(middle)].push(ViewPath {
                    points: vec![a, b],
                    closed: false,
                });
            }
        }
        cuts.into_iter()
            .zip(pieces)
            .filter(|(_, lines)| !lines.is_empty())
            .map(|((item, _), lines)| ContourLines {
                roi_number: structure.roi_number.to_owned(),
                item,
                lines,
            })
            .collect()
    }

    /// What `drawn`, the structures shown, draw over view `view`, at
    /// `scale` physical pixels a logical one, `height` physical pixels
    /// high: each structure's fill, when filled, then its lines, in its
    /// colour; a line of `selected` thicker, over a [`HALO`]. On the
    /// native slice, the contours that lie on it, by its true position; on
    /// a reformat, each structure's outline where its plane cuts it, filled
    /// across each contour's slice; the patient's outline filled fainter
    /// ([`EXTERNAL_FILL_ALPHA`]). None for a series that is no stack.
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
        let resampled = self.resampled(view);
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
                let alpha = if structure.external {
                    EXTERNAL_FILL_ALPHA
                } else {
                    FILL_ALPHA
                };
                overlays.push(Overlay::Fill(FillSpans {
                    rows,
                    colour: [r, g, b, alpha],
                }));
            }
            let mut line = |points: Vec<(f32, f32)>, closed: bool, highlighted: bool| {
                overlays.extend(line_overlays(
                    points,
                    closed,
                    [r, g, b, 255],
                    CONTOUR_WIDTH,
                    highlighted,
                    scale,
                ));
            };
            if resampled {
                // On a reformat, its outline where the plane cuts it (bug
                // 1034); a contour selected, its cut, highlighted over it.
                let whole = selected.is_some_and(|s| s.is_structure(structure.roi_number));
                for path in self.outline(view, structure.contours) {
                    line(
                        path.points.into_iter().map(to_pixels).collect(),
                        path.closed,
                        whole,
                    );
                }
                if whole {
                    continue;
                }
                for (section, item) in sections.into_iter().zip(structure.items) {
                    if selected.is_some_and(|s| s.highlights(structure.roi_number, *item)) {
                        for cut in section.lines {
                            line(
                                cut.points.into_iter().map(to_pixels).collect(),
                                cut.closed,
                                true,
                            );
                        }
                    }
                }
                continue;
            }
            for (section, item) in sections.into_iter().zip(structure.items) {
                let highlighted = selected
                    .is_some_and(|selected| selected.highlights(structure.roi_number, *item));
                for path in section.lines {
                    line(
                        path.points.into_iter().map(to_pixels).collect(),
                        path.closed,
                        highlighted,
                    );
                }
            }
        }
        overlays
    }

    /// The outline of a structure of `contours` where reformat `view`'s
    /// plane cuts it, in the view's mm ([`plane_outline`]); none for a
    /// series that is no stack.
    fn outline(&self, view: usize, contours: &[Contour]) -> Vec<ViewPath> {
        let (Some(stack), Some(frame)) = (self.viewer.stack(), self.viewer.frame(view)) else {
            return Vec::new();
        };
        plane_outline(contours, &frame, stack.step(NATIVE) / 2.0)
    }

    /// How near a point must be to view `view`'s plane, in mm, to lie on
    /// it: on the native slice, as a contour's ([`on_slice_tolerance`]);
    /// on a reformat, half a voxel along its normal. `None` for a series
    /// that is no stack.
    fn plane_tolerance(&self, view: usize) -> Option<f64> {
        let stack = self.viewer.stack()?;
        Some(if !self.resampled(view) {
            let distances: Vec<f64> = (0..stack.len()).map(|i| stack.distance(i)).collect();
            on_slice_tolerance(&distances, self.viewer.slice)
        } else if self.viewer.oblique_view() == Some(view) {
            let normal = self.viewer.frame(view)?.normal();
            stack.voxel_along(normal) / 2.0
        } else {
            stack.step(view) / 2.0
        })
    }

    /// What `drawn`, the beams shown, draw over view `view`, at `scale`
    /// physical pixels a logical one, `height` physical pixels high (SE-75a):
    /// each beam's central axis where it lies in the plane, a cross where
    /// it crosses it, and its isocentre's ring, filled when it lies on the
    /// plane, in [`BEAM_COLOUR`]; an axis alongside the plane, crossing it
    /// nowhere, see-through. The beam selected is drawn last, thicker, over
    /// a [`HALO`]. None for a series that is no stack.
    fn beams(&self, view: usize, scale: f32, height: u32, drawn: &[DrawnBeam]) -> Vec<Overlay> {
        let (Some(frame), Some(tolerance)) = (self.viewer.frame(view), self.plane_tolerance(view))
        else {
            return Vec::new();
        };
        let transform = self.viewer.views[view];
        let to_pixels = |(u, v): ViewPoint| {
            let at = transform.to_screen(Point::new(u as f32, v as f32));
            (at.x * scale, at.y * scale)
        };
        let [r, g, b] = BEAM_COLOUR;
        let size = BEAM_MARK_PX * scale;
        let mut order: Vec<&DrawnBeam> = drawn.iter().collect();
        order.sort_by_key(|beam| beam.selected);
        let mut overlays = Vec::new();
        for beam in order {
            let line = |points, closed, alpha| {
                line_overlays(
                    points,
                    closed,
                    [r, g, b, alpha],
                    BEAM_WIDTH,
                    beam.selected,
                    scale,
                )
            };
            for mark in beam_marks(&frame, beam.geometry, tolerance) {
                match mark {
                    Mark::Axis { from, to, on_plane } => {
                        let alpha = if on_plane { 255 } else { BEAM_ALONGSIDE_ALPHA };
                        overlays.extend(line(vec![to_pixels(from), to_pixels(to)], false, alpha));
                    }
                    Mark::Crossing { at } => {
                        let (x, y) = to_pixels(at);
                        for (dx, dy) in [(size, size), (size, -size)] {
                            overlays.extend(line(
                                vec![(x - dx, y - dy), (x + dx, y + dy)],
                                false,
                                255,
                            ));
                        }
                    }
                    Mark::Isocentre { at, on_plane } => {
                        let (x, y) = to_pixels(at);
                        if on_plane {
                            overlays.push(disk((x, y), size, height, [r, g, b, FILL_ALPHA]));
                        }
                        let ring = (0..16)
                            .map(|step| {
                                let angle = f32::from(step as u8) * std::f32::consts::TAU / 16.0;
                                (x + size * angle.cos(), y + size * angle.sin())
                            })
                            .collect();
                        overlays.extend(line(ring, true, 255));
                    }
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
            width: scale,
            dash: DASH.0 * scale,
            gap: DASH.1 * scale,
            colour: [colour[0], colour[1], colour[2], 255],
        };
        if let (Some(stack), Some(crosshair)) = (self.viewer.stack(), self.viewer.crosshair())
            && self.viewer.oblique_view() != Some(view)
        {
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

    /// What the oblique view `view` draws over its image besides the
    /// crosshair (11.3), at `scale` physical pixels a logical one, `height`
    /// physical pixels high: each edge of each missing-slice band where it
    /// meets the tilted plane, dashed in [`GAP_EDGE`] (the orthogonal
    /// views draw theirs as [`DashedLine`]s); then the two tilt handles, a
    /// filled disk in the crosshair's colour inside a [`HANDLE_RING`]. Nothing for a
    /// view that is not oblique.
    fn oblique_overlays(&self, view: usize, scale: f32, height: u32) -> Vec<Overlay> {
        let mut overlays = Vec::new();
        if self.viewer.oblique_view() != Some(view) {
            return overlays;
        }
        let transform = self.viewer.views[view];
        let to_pixels = |(u, v): (f64, f64)| {
            let at = transform.to_screen(Point::new(u as f32, v as f32));
            (at.x * scale, at.y * scale)
        };
        if let (Some(stack), Some(frame)) = (self.viewer.stack(), self.viewer.frame(view)) {
            let [r, g, b] = GAP_EDGE;
            for line in stack.gap_lines(&frame, &self.gaps) {
                let Some((from, to)) = line.clipped(frame.size) else {
                    continue;
                };
                overlays.extend(dashes(
                    to_pixels(from),
                    to_pixels(to),
                    scale,
                    [r, g, b, 255],
                ));
            }
        }
        if let Some(handles) = self.viewer.tilt_handles(view) {
            let [r, g, b] = crosshair::COLOUR;
            let radius = HANDLE_RADIUS_PX * scale;
            for (_, at) in handles {
                let centre = (at.x * scale, at.y * scale);
                overlays.push(disk(centre, radius, height, [r, g, b, 255]));
                let ring = (0..16)
                    .map(|step| {
                        let angle = f32::from(step as u8) * std::f32::consts::TAU / 16.0;
                        let reach = radius + 1.5 * scale;
                        (
                            centre.0 + reach * angle.cos(),
                            centre.1 + reach * angle.sin(),
                        )
                    })
                    .collect();
                overlays.push(Overlay::Polyline(Polyline {
                    points: ring,
                    closed: true,
                    width: scale,
                    colour: HANDLE_RING,
                }));
            }
        }
        overlays
    }

    /// Whether *Snap to beam* can snap the active view to `beam`'s
    /// geometry `geometry` (`None` when its control point has none): see
    /// [`SnapState`].
    fn snap_state_for(&self, geometry: Option<&BeamGeometry>) -> SnapState {
        let Some(stack) = self.viewer.stack() else {
            return SnapState::Disabled(SNAP_NO_STACK);
        };
        let Some(geometry) = geometry else {
            return SnapState::Disabled(SNAP_NO_GEOMETRY);
        };
        // The plane passes through the crosshair, which stays within the
        // stack's voxel centres: the isocentre must be there itself, so
        // the crosshair goes to it and the plane passes through it exactly.
        // One outside, by however little, would have the crosshair kept at
        // the edge and the plane miss it.
        let kept = stack.clamp(geometry.isocentre);
        let off = sigiledit_model::graphics::volume::sub(kept, geometry.isocentre);
        if dot(off, off).sqrt() > SNAP_REACH_MM {
            return SnapState::Disabled(SNAP_OUTSIDE);
        }
        SnapState::Ready
    }
}

/// The thin dark ring round each tilt handle, so it shows on bright image
/// as on dark; never the selection's [`HALO`].
pub const HANDLE_RING: [u8; 4] = [0x14, 0x14, 0x18, 255];

/// What a view's title gains while it is oblique.
pub const OBLIQUE_SUFFIX: &str = " \u{00B7} oblique";

/// The line from `from` to `to`, in physical pixels, as dashes of
/// [`DASH`], one physical pixel per logical one wide, in `colour`.
fn dashes(from: (f32, f32), to: (f32, f32), scale: f32, colour: [u8; 4]) -> Vec<Overlay> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = (dx * dx + dy * dy).sqrt();
    let (dash, gap) = (DASH.0 * scale, DASH.1 * scale);
    if length <= 0.0 || dash <= 0.0 {
        return Vec::new();
    }
    let at = |t: f32| (from.0 + dx * t / length, from.1 + dy * t / length);
    let mut overlays = Vec::new();
    let mut start = 0.0;
    while start < length {
        let end = (start + dash).min(length);
        overlays.push(Overlay::Polyline(Polyline {
            points: vec![at(start), at(end)],
            closed: false,
            width: scale,
            colour,
        }));
        start += dash + gap;
    }
    overlays
}

/// A disk of `radius` centred on `centre`, in physical pixels, filled in
/// `colour`, over an image `height` pixels high.
fn disk(centre: (f32, f32), radius: f32, height: u32, colour: [u8; 4]) -> Overlay {
    let (x, y) = centre;
    let first = (y - radius).floor().max(0.0) as u32;
    let last = ((y + radius).ceil().max(0.0) as u32).min(height);
    let rows = (first..last)
        .filter_map(|row| {
            let dy = row as f32 + 0.5 - y;
            let half = (radius * radius - dy * dy).sqrt();
            half.is_finite().then(|| (row, vec![(x - half, x + half)]))
        })
        .collect();
    Overlay::Fill(FillSpans { rows, colour })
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
            width: width * scale,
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
    // The tilt keys are the oblique view's only: elsewhere they go on.
    if matches!(
        command,
        KeyCommand::Action(Action::Tilt { .. } | Action::ResetTilt)
    ) && state
        .borrow()
        .native()
        .and_then(|native| native.viewer.oblique_view())
        != Some(view)
    {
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
        let mut borrowed = state.borrow_mut();
        let was_3d = std::mem::replace(&mut borrowed.card_3d, false);
        let card = &mut borrowed.card;
        if card.is_open() && !was_3d {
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

/// The rows of `tab` for the 3D view (SE-76), as the card shows them.
pub fn shortcut_rows_3d(tab: Tab) -> Vec<ShortcutRow> {
    shortcuts::rows_3d(tab)
        .into_iter()
        .map(|row| ShortcutRow {
            name: row.name.into(),
            text: row.text.into(),
        })
        .collect()
}

/// Shows the shortcut card as `state` has it: open or not, its tab and
/// that tab's rows, the 3D view's when it was opened from there.
pub(crate) fn show_shortcuts(state: &GraphicsState, window: &AppWindow) {
    let card = state.card;
    let tab = card.tab();
    window.set_graphics_shortcuts_open(card.is_open());
    let rows = if state.card_3d {
        shortcut_rows_3d(tab)
    } else {
        shortcut_rows(tab)
    };
    let shown = window.get_graphics_shortcuts_rows();
    if window.get_graphics_shortcuts_tab() != tab.index() as i32
        || shown.row_count() != rows.len()
        || shown.row_data(0).map(|row| row.name) != rows.first().map(|row| row.name.clone())
    {
        window.set_graphics_shortcuts_tab(tab.index() as i32);
        window.set_graphics_shortcuts_rows(ModelRc::new(VecModel::from(rows)));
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
    three_d::show_layers_3d(state, window);
}

/// The checkbox of structure `index` was clicked: shows it in every view
/// if hidden, else hides it.
///
/// A checkbox of a row among several selected shows them all, or hides
/// them all, as it shows or hides its own (bug 1034).
pub(crate) fn toggle_structure(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    let changed = {
        let mut st = state.borrow_mut();
        let rows = st.structure_selection.acting_on(index);
        if rows.len() > 1 {
            let visible = !st.overlays.visible(index);
            st.overlays.set_visible(&rows, visible)
        } else {
            st.overlays.toggle_visible(index)
        }
    };
    structure_changed(state, window, changed);
}

/// *Show all* (`visible`) or *Hide all* of the Structures section or the
/// beam's-eye view's legend: every structure shown, or hidden, in every
/// view.
pub(crate) fn show_all_structures(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    visible: bool,
) {
    let changed = state.borrow_mut().overlays.set_visible_all(visible);
    structure_changed(state, window, changed);
}

/// A click on structure `index`'s row, Shift held (`shift`) or Ctrl or Cmd
/// held (`ctrl`): chooses it alone, a range from the anchor to it, or adds
/// or removes it ([`RowSelection`]). Draws nothing anew in the 2D and 3D
/// views: only the rows, and the beam's-eye view's legend, change.
pub(crate) fn click_structure(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
    shift: bool,
    ctrl: bool,
) {
    let changed = state
        .borrow_mut()
        .structure_selection
        .click_with(index, shift, ctrl);
    if changed {
        show_structures(&state.borrow(), window);
        bev::draw_bev(state, window);
    }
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

/// Shows the beam list (SE-75a): a row per beam of the plan shown, whether
/// beams show, and whether the list takes clicks.
pub(crate) fn show_beams(state: &GraphicsState, window: &AppWindow) {
    let rows = state.beam_rows();
    let model = &state.beam_rows;
    if model.row_count() == rows.len() {
        for (index, row) in rows.into_iter().enumerate() {
            if model.row_data(index).as_ref() != Some(&row) {
                model.set_row_data(index, row);
            }
        }
    } else {
        model.set_vec(rows);
    }
    let layers = &state.beam_layers;
    window.set_graphics_beams_shown(layers.shown());
    window.set_graphics_beams_enabled(layers.enabled() && state.check.draws(Shown::Plan));
    three_d::show_layers_3d(state, window);
    window.set_graphics_control_point(state.control_point_stepper());
    // A beam newly selected: its stepper, at the end of the Layers panel,
    // is brought into view. Stepping, which keeps the beam, scrolls nothing.
    let beam = layers.selection().map(|selection| selection.beam);
    if state.stepper_shown_for.replace(beam) != beam && beam.is_some() {
        window.invoke_graphics_reveal_control_point();
    }
    show_oblique(state, window);
}

/// The stepper's *Previous* or *Next* was clicked (11.11, SE-77): the beam
/// selected steps one control point that way, stopping at its first and
/// last, and every view draws it there. Gives whether it stepped; the
/// session then selects the control point's row in the tag tree. No tag is
/// written.
pub(crate) fn step_control_point(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    direction: Direction,
) -> bool {
    let changed = state.borrow_mut().step_control_point(direction);
    beams_changed(state, window, changed);
    changed
}

/// Shows the oblique controls (11.3): whether *Oblique (active view)* can
/// be turned on and is, the oblique view, its slider and its angle fields,
/// and whether *Snap to beam* can snap, with its tooltip.
pub(crate) fn show_oblique(state: &GraphicsState, window: &AppWindow) {
    let viewer = state.native().map(|native| &native.viewer);
    let oblique = viewer.and_then(Viewer::oblique);
    let place = viewer.and_then(Viewer::oblique_place);
    window.set_graphics_oblique_enabled(viewer.is_some_and(|viewer| viewer.stack().is_some()));
    window.set_graphics_oblique(oblique.is_some());
    window.set_graphics_oblique_view(
        oblique.map_or(-1, |(view, _)| i32::try_from(view).unwrap_or(-1)),
    );
    window.set_graphics_oblique_slice_count(
        place.map_or(0, |place| i32::try_from(place.count).unwrap_or(i32::MAX)),
    );
    window.set_graphics_oblique_slice_index(
        place.map_or(0, |place| i32::try_from(place.index).unwrap_or(0)),
    );
    let tilt = oblique.map(|(_, tilt)| tilt).unwrap_or_default();
    window.set_graphics_tilt_right(angle_text(tilt.about_right).into());
    window.set_graphics_tilt_down(angle_text(tilt.about_down).into());
    let snap = state.snap_state();
    window.set_graphics_snap_enabled(snap == SnapState::Ready);
    window.set_graphics_snap_tooltip(
        match snap {
            SnapState::Ready => SNAP_TOOLTIP,
            SnapState::Disabled(reason) => reason,
        }
        .into(),
    );
}

/// *Oblique (active view)* was clicked (11.3): the active view becomes
/// oblique, level at first; or, while one is, it is orthogonal again.
pub(crate) fn toggle_oblique(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let changes = match state.borrow_mut().native_mut() {
        Some(native) => {
            let on = native.viewer.oblique().is_none();
            native.viewer.set_oblique(on)
        }
        None => Changes::default(),
    };
    apply_changes(state, window, changes);
    show_oblique(&state.borrow(), window);
}

/// *Snap to beam* was clicked (11.3): see [`GraphicsState::snap_to_beam`].
pub(crate) fn snap_to_beam(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let changes = state.borrow_mut().snap_to_beam();
    apply_changes(state, window, changes);
    show_oblique(&state.borrow(), window);
}

/// An angle field was set to `text`: the tilt about the oblique view's
/// horizontal axis when `about_right`, else about its vertical axis. Text
/// that is no angle changes nothing, and the field shows the tilt again.
pub(crate) fn set_tilt_field(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    about_right: bool,
    text: &str,
) {
    let changes = match (state.borrow_mut().native_mut(), parse_angle(text)) {
        (Some(native), Some(angle)) => match native.viewer.oblique() {
            Some((view, tilt)) => {
                let tilt = if about_right {
                    Tilt::new(angle, tilt.about_down)
                } else {
                    Tilt::new(tilt.about_right, angle)
                };
                native.viewer.apply(
                    view,
                    Action::SetTilt {
                        about_right: tilt.about_right,
                        about_down: tilt.about_down,
                    },
                )
            }
            None => Changes::default(),
        },
        _ => Changes::default(),
    };
    apply_changes(state, window, changes);
    show_oblique(&state.borrow(), window);
}

/// The oblique view's slider chose step `index`: its plane moves there
/// along its normal, the crosshair with it.
pub(crate) fn oblique_slice_moved(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    let changed = state
        .borrow_mut()
        .native_mut()
        .is_some_and(|native| native.viewer.go_along_normal(index));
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

/// The beam list's *Show beams* was clicked: shows every beam shown in
/// every view if hidden, else hides them.
pub(crate) fn toggle_beams(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let changed = state.borrow_mut().beam_layers.toggle_shown();
    beams_changed(state, window, changed);
}

/// The checkbox of beam `index` was clicked: shows it in every view if
/// hidden, else hides it.
pub(crate) fn toggle_beam(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) {
    let changed = state.borrow_mut().beam_layers.toggle_visible(index);
    beams_changed(state, window, changed);
}

/// Beam `index`'s name was clicked in the beam list: selects it, at the
/// control point selected when it already is, else at its first; or, when
/// it is the beam selected, selects none.
pub(crate) fn choose_beam(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) {
    let changed = {
        let mut state = state.borrow_mut();
        let current = state.beam_layers.selection();
        let next = match current {
            Some(selection) if selection.beam == index => None,
            _ => Some(BeamSelection {
                beam: index,
                control_point: 0,
            }),
        };
        state.select_beam(next)
    };
    beams_changed(state, window, changed);
}

/// Shows the beam list, and redraws the views when `changed`.
pub(crate) fn beams_changed(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, changed: bool) {
    show_beams(&state.borrow(), window);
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
    three_d::show_layers_3d(state, window);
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
///
/// The views fit at every step, but draw at most once a frame interval
/// while the size keeps changing, and once more when it settles
/// ([`ResizePacing`]); in between they show their last pictures, fitted.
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
    if !changes.redraw {
        return;
    }
    // Behind the beam's-eye view the views are fitted but not drawn, and
    // draw when the Graphics tab shows again; the beam's-eye viewport's
    // change of size, at the same step, paces the resize.
    if window.get_main_view() == MainView::BeamsEye {
        state.borrow_mut().views_stale = true;
        return;
    }
    paced_resize(state, window, |state, window| {
        apply_changes(state, window, changes);
    });
}

/// The beam's-eye viewport changed size, while that view is shown: it
/// draws at most once a frame interval, and once more when the size
/// settles, as the Graphics tab's views do (story 937). Its picture is
/// drawn on the CPU, at full size; its DRR, when shown, is cast on the
/// device, coarse in a coarse step, and in the web build ends later.
pub(crate) fn bev_resized(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    if window.get_main_view() != MainView::BeamsEye {
        return;
    }
    paced_resize(state, window, bev::draw_bev);
}

/// A resize step, drawn by `draw` if [`ResizePacing`] says it is due: the
/// 2D views coarse if it says so. The step's draw ends when `draw`
/// returns, unless a draw is then in flight, as the web build's draws of
/// the views are, which mark their end themselves: so a step with nothing
/// to draw (no renderer yet) ends too. Then (re)starts the timer for the
/// settling draw.
fn paced_resize(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    draw: impl FnOnce(&Rc<RefCell<GraphicsState>>, &AppWindow),
) {
    use slint::ComponentHandle;

    let clock = state.borrow().clock.clone();
    let step = state.borrow_mut().resize.step(clock());
    if let Some(how) = step {
        state.borrow_mut().resize_coarse = how == ResizeDraw::Coarse;
        draw(state, window);
        state.borrow_mut().resize_coarse = false;
        if !state.borrow().draw_in_flight {
            state.borrow_mut().resize.drawn(clock());
        }
    }
    window.set_graphics_resizing(state.borrow().resize.stale());
    let weak_state = Rc::downgrade(state);
    let weak_window = window.as_weak();
    state.borrow().resize_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_secs_f64(RESIZE_FRAME_MS / 1000.0),
        move || {
            if let (Some(state), Some(window)) = (weak_state.upgrade(), weak_window.upgrade()) {
                resize_settled(&state, &window);
            }
        },
    );
}

/// No size change came for a frame interval: the views draw at the size
/// they settled at, at full size, if a change was left undrawn or drawn
/// coarse. They show their old
/// pictures fitted until that draw has ended: here on the desktop, when
/// [`resize_draw_ended`] is called in the web build.
fn resize_settled(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let clock = state.borrow().clock.clone();
    let redraw = state.borrow_mut().resize.settle(clock());
    if redraw {
        refresh(state, window);
        #[cfg(not(target_arch = "wasm32"))]
        state.borrow_mut().resize.drawn(clock());
    }
    window.set_graphics_resizing(state.borrow().resize.stale());
}

/// The web build's draw of the views ended, its pictures shown: the
/// resize's pacing counts from now, and the views show their pictures
/// unfitted once they are of the newest size.
#[cfg(target_arch = "wasm32")]
pub(super) fn resize_draw_ended(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    // Another draw it started is in flight: that one ends it.
    if state.borrow().draw_in_flight {
        return;
    }
    let clock = state.borrow().clock.clone();
    state.borrow_mut().resize.drawn(clock());
    window.set_graphics_resizing(state.borrow().resize.stale());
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
            let mut borrowed = state.borrow_mut();
            let was_3d = std::mem::replace(&mut borrowed.card_3d, false);
            let card = &mut borrowed.card;
            if card.is_open() && !was_3d {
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
        for view in 0..VIEWS {
            show_view_overlay(window, view, Image::default());
        }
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
        show_oblique(state, window);
        return;
    };
    let (info, unit, viewer) = (&native.info, &native.unit, &native.viewer);
    let slice = viewer.slice;
    window.set_graphics_native_shown(true);
    match native.oblique_position(NATIVE) {
        Some(position) => {
            window
                .set_graphics_native_title(format!("{}{OBLIQUE_SUFFIX}", info.title(unit)).into());
            window.set_graphics_position_text(position.into());
        }
        None => {
            window.set_graphics_native_title(info.title(unit).into());
            window.set_graphics_position_text(info.position_text(slice).into());
        }
    }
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
    show_oblique(state, window);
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
/// isodose lines, the structures' contours, the plan's beams, then the
/// dashed lines. `fresh`
/// says its image is of its plane as it is now: false for a reformat left
/// behind its plane while the frame gate is shut ([`Reformatted::Stale`]).
///
/// The overlays are always drawn at the view's full size, `full` (width,
/// height). A coarse draw of a resize (story 937) draws the image at
/// fewer pixels; its overlays are then drawn apart, on a see-through image
/// of their own at full size, laid over the stretched image, so that its
/// lines stay as thin and as solid as at full size (third review of PR
/// 449), all but the dose's colour wash, which is drawn into the image
/// ([`split_coarse_overlays`]). Its scale is set per axis so that the image, stretched to the
/// viewport, lies under them exactly.
struct ViewDraw {
    view: usize,
    fresh: bool,
    slice: SliceImage,
    window: WindowLevel,
    params: ViewParams,
    width: u32,
    height: u32,
    overlays: Vec<Overlay>,
    full: (u32, u32),
}

impl ViewDraw {
    /// Whether the overlays are drawn apart from the image, at full size.
    fn overlays_apart(&self) -> bool {
        (self.width, self.height) != self.full
    }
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
    state.counts.view_draws += 1;
    let Some(native) = state.natives.get_mut(state.stack) else {
        return Vec::new();
    };
    for view in 0..VIEWS {
        native.viewer.resize(view, size);
    }
    let PixelState::Loaded(pixels) = &state.pixels else {
        return Vec::new();
    };
    // A resize step's coarse draw draws the image at fewer pixels, which
    // the viewport shows stretched (story 937), and its overlays at full
    // size over it: see `ViewDraw`.
    let scale = window.window().scale_factor();
    let full = (
        ((size.width * scale).round() as u32).max(1),
        ((size.height * scale).round() as u32).max(1),
    );
    let (width, height) = if state.resize_coarse {
        let coarse = |pixels: u32| ((pixels as f32 * RESIZE_COARSE_SCALE).round() as u32).max(1);
        (coarse(full.0), coarse(full.1))
    } else {
        full
    };
    // The image's pixels per physical pixel, across and down.
    let image_scale = [
        scale * width as f32 / full.0 as f32,
        scale * height as f32 / full.1 as f32,
    ];
    let shown = native.viewer.window.window;
    let colormap = if native.unit.suv {
        Colormap::Pet
    } else {
        Colormap::Gray
    };
    let invert = native.inverted(pixels);
    let drawn = state.overlays.drawn(&state.structures);
    let beams = if state.check.draws(Shown::Plan) {
        state.beam_layers.drawn(&state.beams)
    } else {
        Vec::new()
    };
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
        let (slice, spacing, offset) = if !native.resampled(view) {
            let Some(slice) = native.slice_image(pixels, native.viewer.slice) else {
                continue;
            };
            let [between_rows, between_columns] = native.info.pixel_spacing;
            (slice, [between_columns, between_rows], [0.0; 2])
        } else {
            let Some((slice, grid, offset, made)) = native.reformat_for(pixels, view, pass) else {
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
            (slice, grid.spacing, offset)
        };
        let transform = native.viewer.views[view];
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
        // A resize step's coarse draw leaves the structures out: the draw
        // once the size settles draws them (bug 1034).
        if !state.resize_coarse && !drawn.is_empty() {
            state.counts.structure_overlays += 1;
            overlays.extend(native.contours(view, scale, full.1, &drawn, selected));
        }
        overlays.extend(native.beams(view, scale, full.1, &beams));
        overlays.extend(native.lines(view, scale).into_iter().map(Overlay::Dashed));
        overlays.extend(native.oblique_overlays(view, scale, full.1));
        let params = ViewParams {
            scale: [
                transform.scale * spacing[0] as f32 * image_scale[0],
                transform.scale * spacing[1] as f32 * image_scale[1],
            ],
            pan: [
                (transform.pan.x + transform.scale * offset[0] as f32) * image_scale[0],
                (transform.pan.y + transform.scale * offset[1] as f32) * image_scale[1],
            ],
            colormap,
            invert,
        };
        // A coarse draw takes the slice as coarse as its pixels: uploading
        // the slice is what a draw costs on a software adapter (story 937).
        let (slice, params) = if state.resize_coarse {
            slice.decimated_view(&params).unwrap_or((slice, params))
        } else {
            (slice, params)
        };
        draws.push(ViewDraw {
            view,
            fresh,
            slice,
            window: WindowLevel {
                center: shown.center as f32,
                width: shown.width as f32,
            },
            params,
            width,
            height,
            overlays,
            full,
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

/// Lays `image` over 2D view `view`'s image: its overlays drawn apart.
fn show_view_overlay(window: &AppWindow, view: usize, image: Image) {
    match view {
        NATIVE => window.set_graphics_native_overlay(image),
        1 => window.set_graphics_coronal_overlay(image),
        _ => window.set_graphics_sagittal_overlay(image),
    }
}

/// `image` with `overlays` drawn over it, in order, as a Slint image.
fn with_overlays(mut image: RgbaImage, overlays: &[Overlay]) -> Image {
    for overlay in overlays {
        draw_overlay(&mut image, overlay);
    }
    slint_image(&image)
}

/// `overlays`, drawn for a view `full` (width, height) physical pixels,
/// split for a coarse draw of `coarse` pixels: the colour washes it starts
/// with, scaled to the coarse image, to draw into it; then the rest, to
/// draw apart at full size over it. A wash is a smooth field, so drawing it
/// coarse loses nothing, and it costs a sample a pixel on the CPU, some 27
/// ms a view at full size (fourth review of PR 449). A wash after a line is
/// left with the rest, so that the order holds.
fn split_coarse_overlays(
    overlays: &[Overlay],
    full: (u32, u32),
    coarse: (u32, u32),
) -> (Vec<Overlay>, &[Overlay]) {
    let ratio = [
        coarse.0 as f32 / full.0 as f32,
        coarse.1 as f32 / full.1 as f32,
    ];
    let washes = overlays
        .iter()
        .take_while(|overlay| matches!(overlay, Overlay::Wash(_)))
        .count();
    let (first, rest) = overlays.split_at(washes);
    let scaled = first
        .iter()
        .filter_map(|overlay| match overlay {
            Overlay::Wash(wash) => Some(Overlay::Wash(Wash {
                scale: [wash.scale[0] * ratio[0], wash.scale[1] * ratio[1]],
                pan: [wash.pan[0] * ratio[0], wash.pan[1] * ratio[1]],
                ..wash.clone()
            })),
            _ => None,
        })
        .collect();
    (scaled, rest)
}

/// Makes `layer` a see-through image of `width` × `height`, in the memory
/// it has when that is enough.
fn clear_layer(layer: &mut RgbaImage, (width, height): (u32, u32)) {
    layer.width = width;
    layer.height = height;
    layer.pixels.clear();
    layer
        .pixels
        .resize((width as usize) * (height as usize) * 4, 0);
}

/// Shows `image`, drawn for `draw`, in its view, with its overlays: over
/// it, or, drawn apart, at full size on a see-through image over it,
/// `layer`, drawn again in place, all but its colour washes, which go into
/// the image ([`ViewDraw`], [`split_coarse_overlays`]). A full-size draw
/// empties `layer`.
fn show_view_draw(
    window: &AppWindow,
    draw: &ViewDraw,
    mut image: RgbaImage,
    layer: &mut RgbaImage,
) {
    if draw.overlays_apart() {
        let (washes, rest) =
            split_coarse_overlays(&draw.overlays, draw.full, (draw.width, draw.height));
        for wash in &washes {
            draw_overlay(&mut image, wash);
        }
        clear_layer(layer, draw.full);
        for overlay in rest {
            draw_overlay(layer, overlay);
        }
        show_view_image(window, draw.view, slint_image(&image));
        show_view_overlay(window, draw.view, slint_image(layer));
    } else {
        show_view_image(window, draw.view, with_overlays(image, &draw.overlays));
        show_view_overlay(window, draw.view, Image::default());
        // Kept for the next step of a resize, not once it has settled.
        *layer = RgbaImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
    }
}

/// Shows what the render of `draw` gave: its image, with its overlays, or,
/// when it failed, nothing new, keeping the error ([`GraphicsState::draw_error`]).
/// Whether it was drawn.
fn show_rendered(
    shown: &GraphicsState,
    window: &AppWindow,
    draw: &ViewDraw,
    rendered: Result<RgbaImage, RenderError>,
) -> bool {
    shown.note_draw(draw.view, rendered.as_ref().err());
    let Ok(image) = rendered else {
        return false;
    };
    let mut layers = shown.overlay_layers.borrow_mut();
    show_view_draw(window, draw, image, &mut layers[draw.view]);
    true
}

/// Draws the 2D views, when the renderer has started: the native slice in
/// the Axial viewport and, with a stack, the reformats in Coronal and
/// Sagittal; a view with nothing to draw is left black.
fn draw_views(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    // The beam's-eye view draws on the CPU, whatever the renderer does.
    bev::draw_bev(state, window);
    // While it is shown, the Graphics tab is only hidden, at its size: its
    // 2D and 3D views are not drawn unseen, and draw when it shows again.
    // The Layers panel's 3D choices, which the 3D view's draw shows, still
    // follow the beam and control point chosen.
    if window.get_main_view() == MainView::BeamsEye {
        state.borrow_mut().views_stale = true;
        three_d::show_layers_3d(&state.borrow(), window);
        #[cfg(target_arch = "wasm32")]
        resize_draw_ended(state, window);
        return;
    }
    state.borrow_mut().views_stale = false;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let draws = view_draws(state, window);
        schedule_frame(state, window);
        three_d::draw_3d(state, window);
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
            drawn[draw.view] |= show_rendered(&shown, window, &draw, rendered);
        }
        for view in (0..VIEWS).filter(|view| !drawn[*view] && *view != NATIVE) {
            show_view_image(window, view, Image::default());
            show_view_overlay(window, view, Image::default());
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
        // With no renderer and none in flight (not started, or its start
        // failed), there is nothing to draw with: the renderer's start
        // draws the views once it has one.
        let Some(renderer) = state.borrow_mut().renderer.take() else {
            state.borrow_mut().redraw_pending = true;
            return;
        };
        let draws = view_draws(state, window);
        schedule_frame(state, window);
        let three_d = match three_d::prepare_3d(state, window) {
            three_d::Prepared::Nothing => {
                three_d::clear_3d(&state.borrow(), window);
                None
            }
            three_d::Prepared::Unchanged => {
                three_d::show_layers_3d(&state.borrow(), window);
                None
            }
            three_d::Prepared::Draw(draw) => Some(*draw),
        };
        if draws.is_empty() && three_d.is_none() {
            state.borrow_mut().renderer = Some(renderer);
            resize_draw_ended(state, window);
            return;
        }
        let state = state.clone();
        let weak = window.as_weak();
        let generation = state.borrow().generation;
        state.borrow_mut().draw_in_flight = true;
        wasm_bindgen_futures::spawn_local(async move {
            let slab = match three_d.as_ref() {
                Some(draw) => match draw.slab_request() {
                    Some(request) => {
                        three_d::draw_slab_async(
                            &state,
                            &renderer,
                            request,
                            draw.width(),
                            draw.height(),
                        )
                        .await
                    }
                    None => None,
                },
                None => None,
            };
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
            state.borrow_mut().draw_in_flight = false;
            let Some(window) = weak.upgrade() else {
                return;
            };
            if state.borrow().current(generation) {
                if let Some(draw) = three_d {
                    three_d::finish_3d(&state, &window, draw, slab);
                }
                let mut drawn = [false; VIEWS];
                for ((view, image), draw) in images.into_iter().zip(&draws) {
                    drawn[view] |= show_rendered(&state.borrow(), &window, draw, image);
                }
                for view in (0..VIEWS).filter(|view| !drawn[*view] && *view != NATIVE) {
                    show_view_image(&window, view, Image::default());
                    show_view_overlay(&window, view, Image::default());
                }
                if drawn.contains(&true) && draws.iter().all(|draw| draw.fresh) {
                    state.borrow_mut().counts.frames += 1;
                }
            }
            // A change while this draw was under way draws now; else
            // this was the last, and the views show what it drew.
            if std::mem::take(&mut state.borrow_mut().redraw_pending) {
                draw_views(&state, &window);
            } else {
                resize_draw_ended(&state, &window);
            }
        });
    }
}

/// Starts the renderer and shows the test slice: on the desktop at once.
#[cfg(not(target_arch = "wasm32"))]
fn start(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let rendered = (state.borrow().start)();
    window.set_graphics_note(note_for(&rendered).into());
    state.borrow_mut().adapter_missing = !matches!(rendered, Ok((Some(_), _)));
    if let Ok((renderer, image)) = rendered {
        window.set_graphics_image(slint_image(&image));
        let mut borrowed = state.borrow_mut();
        borrowed.scene3d.limit = renderer.as_ref().map(Renderer::max_volume_size);
        borrowed.renderer = renderer;
        drop(borrowed);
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
        state.borrow_mut().adapter_missing = true;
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
                state.borrow_mut().adapter_missing = true;
                return;
            }
            Err(error) => {
                window.set_graphics_note(note_for::<()>(&Err(error)).into());
                state.borrow_mut().adapter_missing = true;
                return;
            }
        };
        let drawn = draw_test_slice(&renderer).await;
        window.set_graphics_note(note_for(&drawn).into());
        if let Ok(image) = drawn {
            window.set_graphics_image(slint_image(&image));
            state.borrow_mut().scene3d.limit = Some(renderer.max_volume_size());
            state.borrow_mut().renderer = Some(renderer);
            draw_views(&state, &window);
        } else {
            state.borrow_mut().adapter_missing = true;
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
    use crate::test_support::{BACKEND_READY, FakePicker, SessionDir, exists, find, open_session};
    use crate::ui::{NoWebGpuStyle, Tokens};
    use slint::{ComponentHandle, Model};

    /// The times of `steps` that [`ResizePacing`] draws at, each draw
    /// taking `draw_ms`.
    fn resize_draws(pacing: &mut ResizePacing, steps: &[f64], draw_ms: f64) -> Vec<f64> {
        let mut draws = Vec::new();
        for &now in steps {
            if pacing.step(now).is_some() {
                draws.push(now);
                pacing.drawn(now + draw_ms);
            }
        }
        draws
    }

    // Story 867: a drag's steps, 2 ms apart for 100 ms, draw once a frame
    // interval, and the size it settles at once more.
    #[test]
    fn a_resize_burst_draws_once_a_frame_and_once_more_when_it_settles() {
        let mut pacing = ResizePacing::default();
        let steps: Vec<f64> = (0..=50)
            .map(|step| 1_000.0 + 2.0 * f64::from(step))
            .collect();
        let draws = resize_draws(&mut pacing, &steps, 0.0);
        assert_eq!(
            draws,
            [1_000.0, 1_018.0, 1_036.0, 1_054.0, 1_072.0, 1_090.0]
        );
        assert!(pacing.behind(), "the last steps were not drawn");
        assert!(pacing.settle(1_100.0), "so the settled size draws");
        assert!(!pacing.behind());
        pacing.drawn(1_100.0);
        assert!(
            pacing.step(1_101.0).is_none(),
            "a frame from the settling draw's end"
        );
        assert!(pacing.step(1_117.0).is_some());
    }

    // Story 867: the frame interval counts from the end of a draw, so a
    // slow draw (the software adapter's) still leaves the window a frame
    // to show itself before the next.
    #[test]
    fn a_resize_waits_a_frame_after_a_slow_draw_ends() {
        let mut pacing = ResizePacing::default();
        let draws = resize_draws(&mut pacing, &[0.0, 105.0, 110.0, 116.0, 117.0], 100.0);
        assert_eq!(draws, [0.0, 117.0]);
    }

    // Story 867: one size change, such as a panel shown, draws at once and
    // not again when it settles.
    #[test]
    fn a_lone_resize_draws_at_once_and_not_again() {
        let mut pacing = ResizePacing::default();
        assert_eq!(resize_draws(&mut pacing, &[500.0], 30.0), [500.0]);
        assert!(!pacing.behind());
        assert!(!pacing.settle(547.0), "nothing was left undrawn");
    }

    // Review of PR 449: a draw that ends later, as the web build's do, is
    // waited for: a step while it is under way does not draw, however long
    // it has been, and the next draws a frame interval after it ended.
    #[test]
    fn a_resize_waits_for_a_draw_under_way() {
        let mut pacing = ResizePacing::default();
        assert!(pacing.step(0.0).is_some());
        assert!(pacing.step(30.0).is_none(), "the first draw has not ended");
        assert!(pacing.stale());
        pacing.drawn(40.0);
        assert!(pacing.stale(), "the step at 30 ms was not drawn");
        assert!(pacing.step(50.0).is_none());
        assert!(pacing.step(57.0).is_some());
    }

    // Review of PR 449: the views show their old pictures, fitted, until
    // the draw at the size they settled at has ended, not only until it
    // was asked for.
    #[test]
    fn the_views_stay_stale_until_the_settling_draw_ends() {
        let mut pacing = ResizePacing::default();
        assert_eq!(resize_draws(&mut pacing, &[0.0, 5.0], 2.0), [0.0]);
        assert!(pacing.settle(22.0), "the step at 5 ms was left undrawn");
        assert!(pacing.stale(), "its draw has not ended");
        pacing.drawn(30.0);
        assert!(!pacing.stale());
    }

    // Review of PR 449: a draw under way when the burst settles, at the
    // size it settled at, keeps the views stale until it ends; the end of
    // a draw the resize did not ask for changes nothing.
    #[test]
    fn a_draw_under_way_at_the_settling_keeps_the_views_stale() {
        let mut pacing = ResizePacing::default();
        assert!(pacing.step(0.0).is_some());
        assert!(!pacing.settle(17.0), "the one step is being drawn");
        assert!(pacing.stale());
        pacing.drawn(20.0);
        assert!(!pacing.stale());
        pacing.drawn(25.0);
        assert!(
            pacing.step(30.0).is_none(),
            "a frame from the draw's end at 20 ms"
        );
        assert!(pacing.step(37.0).is_some());
    }

    #[test]
    fn a_resize_draws_when_the_clock_goes_back() {
        let mut pacing = ResizePacing::default();
        assert_eq!(
            resize_draws(&mut pacing, &[1_000.0, 990.0], 0.0),
            [1_000.0, 990.0]
        );
        let mut pacing = ResizePacing::default();
        assert_eq!(resize_draws(&mut pacing, &[0.0, 0.0, 0.0], 0.0), [0.0]);
        assert!(pacing.settle(17.0));
    }

    // Story 937: the first step of a burst draws at full size, and a later
    // one coarse, so each draw while the size keeps changing is quick.
    #[test]
    fn a_burst_draws_at_full_size_first_and_coarse_after() {
        let mut pacing = ResizePacing::default();
        let mut kinds = Vec::new();
        for now in [0.0, 20.0, 40.0] {
            kinds.push(pacing.step(now));
            pacing.drawn(now + 1.0);
        }
        assert_eq!(
            kinds,
            [
                Some(ResizeDraw::Full),
                Some(ResizeDraw::Coarse),
                Some(ResizeDraw::Coarse)
            ]
        );
    }

    // Story 937: a burst that drew coarse draws once more at full size
    // when it settles, even with no step left undrawn; one that drew only
    // its first step at full size does not.
    #[test]
    fn a_burst_that_drew_coarse_draws_at_full_size_when_it_settles() {
        let mut pacing = ResizePacing::default();
        assert_eq!(resize_draws(&mut pacing, &[0.0, 20.0], 1.0), [0.0, 20.0]);
        assert!(!pacing.behind(), "both steps were drawn");
        assert!(pacing.settle(37.0), "the coarse picture is drawn again");
        pacing.drawn(40.0);
        assert!(!pacing.stale());
        assert_eq!(pacing.step(100.0), Some(ResizeDraw::Full), "a new burst");
        pacing.drawn(101.0);
        assert!(!pacing.settle(118.0), "its one draw was at full size");
    }

    // Story 937: where full-size draws take over RESIZE_SLOW_FULL_MS (the
    // software adapter's), the next burst starts coarse too, so an edge
    // drag does not stall at its first step; it draws at full size when it
    // settles, and starts at full size again once full-size draws are
    // quick. Second review of PR 449: two slow draws in a row, not one,
    // as one may be slow by a cost paid once.
    #[test]
    fn slow_full_size_draws_make_the_next_burst_start_coarse() {
        let mut pacing = ResizePacing::default();
        assert_eq!(pacing.step(0.0), Some(ResizeDraw::Full));
        pacing.drawn(400.0);
        assert!(!pacing.settle(417.0));
        assert_eq!(
            pacing.step(1_000.0),
            Some(ResizeDraw::Full),
            "one slow draw is not enough"
        );
        pacing.drawn(1_400.0);
        assert!(!pacing.settle(1_417.0));
        assert_eq!(pacing.step(2_000.0), Some(ResizeDraw::Coarse));
        pacing.drawn(2_016.0);
        assert!(pacing.settle(2_033.0), "the coarse picture is drawn again");
        pacing.drawn(2_433.0);
        assert_eq!(
            pacing.step(3_000.0),
            Some(ResizeDraw::Coarse),
            "the settling draw was slow too"
        );
        pacing.drawn(3_016.0);
        assert!(pacing.settle(3_033.0));
        pacing.drawn(3_050.0);
        assert_eq!(pacing.step(4_000.0), Some(ResizeDraw::Full));
        // At the threshold, still full.
        pacing.drawn(4_000.0 + RESIZE_SLOW_FULL_MS);
        assert!(!pacing.settle(4_200.0));
        assert_eq!(pacing.step(5_000.0), Some(ResizeDraw::Full));
    }

    // Second review of PR 449: a GPU's first full-size draw, slow by its
    // setting up, does not make the next burst start coarse.
    #[test]
    fn one_slow_full_size_draw_leaves_the_next_burst_full() {
        let mut pacing = ResizePacing::default();
        assert_eq!(pacing.step(0.0), Some(ResizeDraw::Full));
        pacing.drawn(600.0);
        assert!(!pacing.settle(617.0));
        assert_eq!(pacing.step(1_000.0), Some(ResizeDraw::Full));
        pacing.drawn(1_030.0);
        assert!(!pacing.settle(1_047.0));
        assert_eq!(pacing.step(2_000.0), Some(ResizeDraw::Full));
    }

    // Second review of PR 449, corrected in the third: in the web build,
    // a settling while a coarse draw is under way asks for a full-size
    // draw that starts only when the coarse one ends, and `drawn` is told
    // once, when the full-size one ends. Timed from the settling, it would
    // count the wait: 233 ms here for a full-size draw of some 30, so a
    // GPU's next burst could start coarse. It is not timed.
    #[test]
    fn a_settling_draw_asked_for_while_one_is_under_way_is_not_timed() {
        let mut pacing = ResizePacing::default();
        assert_eq!(pacing.step(0.0), Some(ResizeDraw::Full));
        pacing.drawn(30.0);
        assert_eq!(pacing.step(50.0), Some(ResizeDraw::Coarse));
        assert!(pacing.settle(67.0), "while the coarse draw is under way");
        // The coarse draw ends unreported; the full-size one, after it.
        pacing.drawn(300.0);
        assert!(!pacing.stale());
        assert_eq!(
            pacing.full_took,
            [None, Some(30.0)],
            "the first step's alone"
        );
    }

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

    // Bug 1032: with none chosen, the series to choose is the one selected
    // in the patient tree, else the first; choosing it gives its load, and
    // once one is chosen there is none to choose, so no second load.
    #[test]
    fn the_series_to_choose_is_the_one_selected_else_the_first() {
        let dir = SessionDir::new("graphics-to-choose");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let tree = sigiledit_model::tree::build(&session.workspace());
        let listed = image_series(&tree);
        assert!(listed.len() >= 2, "the session has two image series");
        let files = listed_files(&session);
        let rt = tree
            .series()
            .find(|series| series.modality.starts_with("RT"))
            .and_then(|series| series.instances.first())
            .map(|instance| instance.id)
            .expect("an RT object");

        let mut state = GraphicsState::new();
        assert_eq!(
            state.series_to_choose(&tree, &Selection::None),
            None,
            "none listed yet"
        );
        state.set_series(&tree);
        assert_eq!(state.series_to_choose(&tree, &Selection::None), Some(0));
        assert_eq!(
            state.series_to_choose(&tree, &Selection::Series(listed[1].0.clone())),
            Some(1)
        );
        assert_eq!(
            state.series_to_choose(&tree, &Selection::Instances(vec![files[1][0]])),
            Some(1),
            "the series of the instance selected"
        );
        assert_eq!(
            state.series_to_choose(&tree, &Selection::Instances(vec![rt])),
            Some(0),
            "an RT object is in no image series: the first"
        );

        let index = state.series_to_choose(&tree, &Selection::None).unwrap();
        let request = state.choose(index).expect("its load");
        assert_eq!(request.key, listed[index].0);
        assert_eq!(state.series_to_choose(&tree, &Selection::None), None);
        assert!(state.choose(index).is_none(), "loading already");
        // The chosen series closed: the first is to be chosen again.
        state.set_series(&PatientTree::default());
        state.set_series(&tree);
        assert_eq!(state.series_to_choose(&tree, &Selection::None), Some(0));
    }

    // Bug 1032: View › Graphics loads the series the select shows, with no
    // choice made; opening it again starts no second load.
    #[test]
    fn opening_graphics_loads_the_series_it_shows() {
        let dir = SessionDir::new("graphics-open-loads");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(session.graphics().pixels(), &PixelState::Idle, "2.3");
        let series = listed_files(&session);
        let window = session.window();
        window.invoke_open_graphics();
        assert_eq!(window.get_graphics_series_index(), 0);
        assert_eq!(loaded_files(&session), series[0]);
        assert!(window.get_graphics_native_shown());
        let generation = session.graphics().generation;
        window.set_main_view(MainView::Tags);
        window.invoke_open_graphics();
        assert_eq!(session.graphics().generation, generation, "not again");
        // Another series chosen stays chosen when the tab opens again.
        window.invoke_graphics_choose_series(1);
        window.invoke_open_graphics();
        assert_eq!(loaded_files(&session), series[1]);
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
        let key = native.reformats[1].as_ref().unwrap().key;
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
        assert_eq!(native.reformats[1].as_ref().unwrap().key, key);
        // A step along its normal moves the plane: resampled.
        native.viewer.apply(1, Action::Scroll { slices: 3 });
        native.reformat_image(pixels, 1).unwrap();
        assert_ne!(native.reformats[1].as_ref().unwrap().key, key);
        assert!(
            native.reformat_image(pixels, 0).is_none(),
            "no reformat in view 0"
        );

        // SE-75: a tilt alone, the crosshair where it was, resamples the
        // oblique view; within its plane it is reused again.
        native.viewer.activate(1);
        native.viewer.set_oblique(true);
        let (level, grid) = native.reformat_image(pixels, 1).unwrap();
        let whole = native
            .viewer
            .stack()
            .unwrap()
            .oblique_grid(&native.viewer.frame(1).unwrap());
        assert_eq!(grid.spacing, whole.spacing, "the oblique plane's pixels");
        let key = native.reformats[1].as_ref().unwrap().key;
        let crosshair = native.viewer.crosshair();
        native.viewer.apply(
            1,
            Action::Tilt {
                about_right: 20.0,
                about_down: 0.0,
            },
        );
        assert_eq!(native.viewer.crosshair(), crosshair);
        let (tilted, _) = native.reformat_image(pixels, 1).unwrap();
        let tilted_key = native.reformats[1].as_ref().unwrap().key;
        assert_ne!(tilted_key, key);
        assert_ne!(tilted, level, "drawn at the new angle");
        native.viewer.apply(
            1,
            Action::MoveCrosshair {
                dx: 12.0,
                dy: -9.0,
                axis: None,
            },
        );
        native.reformat_image(pixels, 1).unwrap();
        assert_eq!(native.reformats[1].as_ref().unwrap().key, tilted_key);
        // The native view, made oblique, is resampled as a reformat.
        native.viewer.activate(NATIVE);
        native.viewer.set_oblique(true);
        assert!(native.reformat_image(pixels, 0).is_some());
        assert!(
            native.reformat_image(pixels, 1).is_some(),
            "orthogonal again"
        );
        assert_eq!(
            native.reformat_image(pixels, 1).unwrap().1,
            native.viewer.stack().unwrap().grid(1)
        );
        native.viewer.set_oblique(false);
        assert!(native.reformat_image(pixels, 0).is_none());
    }

    // Second review of PR 449: a resize step whose draw leaves nothing in
    // flight (the web build with no renderer yet, as when the beam's-eye
    // view opens from the tag tree) ends at once, so the views do not stay
    // stale and later steps still draw; one whose draw is in flight, as
    // the web build's are, ends when that draw does.
    #[test]
    fn a_resize_step_ends_at_once_unless_its_draw_is_in_flight() {
        let (_dir, session) = native_session(
            "graphics-resize-in-flight",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let (state, window) = (session.graphics_cell(), session.window());
        let now = Rc::new(std::cell::Cell::new(1_000.0));
        let clock = now.clone();
        session.set_graphics_clock(Rc::new(move || clock.get()));

        paced_resize(state, window, |_, _| {});
        assert!(!state.borrow().resize.stale(), "nothing is in flight");
        assert!(!window.get_graphics_resizing());
        now.set(1_020.0);
        let mut drew = false;
        paced_resize(state, window, |_, _| drew = true);
        assert!(drew, "the next step draws");

        now.set(1_040.0);
        paced_resize(state, window, |state, _| {
            state.borrow_mut().draw_in_flight = true
        });
        assert!(state.borrow().resize.stale(), "its draw is in flight");
        assert!(window.get_graphics_resizing());
        now.set(1_060.0);
        let mut drew = false;
        paced_resize(state, window, |_, _| drew = true);
        assert!(!drew, "waits for the draw in flight");
        state.borrow_mut().draw_in_flight = false;
        state.borrow_mut().resize.drawn(1_061.0);
        now.set(1_080.0);
        paced_resize(state, window, |_, _| drew = true);
        assert!(drew, "draws once it has ended");
    }

    // Story 937: a coarse draw of a resize takes each slice as coarse as
    // the pixels it is drawn at, as uploading the slice is what a draw
    // costs on a software adapter. Third review of PR 449: its overlays are
    // the full-size draw's, drawn apart at full size, so its lines are as
    // thin and as solid as at full size; drawn coarse at a quarter of their
    // width, they were faint, and the dashes broke into dots. The image,
    // stretched to the viewport, lies under them exactly, also where its
    // pixels are not a quarter of the viewport's (rounded).
    // Story 937: a resize step's coarse draw draws each 2D view at a quarter
    // of its pixels each way, rounded, and keeps the full size its overlays
    // are drawn at.
    #[test]
    fn a_coarse_draw_draws_each_view_at_a_quarter_of_its_pixels() {
        let (_dir, session) = native_session(
            "graphics-coarse-size",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let window = session.window();
        let full = view_draws(session.graphics_cell(), window);
        session.graphics_mut().resize_coarse = true;
        let coarse = view_draws(session.graphics_cell(), window);
        assert_eq!(coarse.len(), 3);
        let quarter = |pixels: u32| ((f64::from(pixels) / 4.0).round() as u32).max(1);
        for (full, coarse) in full.iter().zip(&coarse) {
            assert_eq!(full.full, (full.width, full.height));
            assert_eq!(coarse.full, full.full);
            assert_eq!(
                (coarse.width, coarse.height),
                (quarter(full.width), quarter(full.height)),
                "view {}",
                coarse.view
            );
        }
    }

    // PR 449's CI: a view whose render failed shows nothing new, and the
    // error is kept, not dropped, until a render of it works.
    #[test]
    fn a_view_whose_render_failed_keeps_the_error() {
        let (_dir, session) = native_session(
            "graphics-render-failed",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let window = session.window();
        let draws = view_draws(session.graphics_cell(), window);
        let coronal = &draws[1];
        let failed = Err(RenderError::Device("lost".into()));
        assert!(!show_rendered(&session.graphics(), window, coronal, failed));
        let error = session.graphics().draw_error(1).expect("kept");
        assert!(error.contains("lost"), "{error}");
        assert_eq!(session.graphics().draw_error(2), None, "the view's own");
        assert!(window.get_graphics_coronal_image().to_rgba8().is_none());
        let image = RgbaImage {
            width: coronal.width,
            height: coronal.height,
            pixels: vec![255; (coronal.width * coronal.height * 4) as usize],
        };
        assert!(show_rendered(
            &session.graphics(),
            window,
            coronal,
            Ok(image)
        ));
        assert_eq!(session.graphics().draw_error(1), None, "cleared");
        assert_eq!(
            window.get_graphics_coronal_image().size().width,
            coronal.width
        );
    }

    #[test]
    fn a_coarse_draw_takes_each_slice_as_coarse_as_its_pixels() {
        let (_dir, session) = native_session(
            "graphics-coarse-slices",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        // Drawn small, so that the test series' slices of 16 × 16 and
        // 16 × 40 are drawn at fewer pixels than they have, as a CT's 512 ×
        // 512 are.
        view_draws(session.graphics_cell(), session.window());
        for transform in &mut session
            .graphics_mut()
            .natives
            .get_mut(0)
            .unwrap()
            .viewer
            .views
        {
            transform.scale = 0.5;
        }
        let full = view_draws(session.graphics_cell(), session.window());
        session.graphics_mut().resize_coarse = true;
        let coarse = view_draws(session.graphics_cell(), session.window());
        let slice = |draw: &ViewDraw| (draw.view, draw.slice.width, draw.slice.height);
        assert_eq!(
            full.iter().map(slice).collect::<Vec<_>>(),
            [(0, 16, 16), (1, 16, 40), (2, 16, 40)]
        );
        assert_eq!(
            coarse.iter().map(slice).collect::<Vec<_>>(),
            [(0, 3, 3), (1, 3, 6), (2, 2, 3)]
        );
        for (full, coarse) in full.iter().zip(&coarse) {
            assert!(!full.overlays_apart());
            assert!(coarse.overlays_apart());
            assert_eq!(coarse.full, (full.width, full.height));
            assert!(!full.overlays.is_empty(), "the crosshair at least");
            assert_eq!(coarse.overlays, full.overlays, "view {}", full.view);
            // Where the image's far edges are, stretched to the full size,
            // and where the full-size draw's are.
            for axis in 0..2 {
                let size = [full.slice.width, full.slice.height][axis] as f32;
                let coarse_size = [coarse.slice.width, coarse.slice.height][axis] as f32;
                let stretch = [full.width, full.height][axis] as f32
                    / [coarse.width, coarse.height][axis] as f32;
                let edge = full.params.pan[axis] + size * full.params.scale[axis];
                let drawn =
                    (coarse.params.pan[axis] + coarse_size * coarse.params.scale[axis]) * stretch;
                assert!(
                    (edge - drawn).abs() < 1e-3,
                    "view {}, axis {axis}: the image ends at {drawn}, the overlays' slice at {edge}",
                    full.view
                );
            }
        }
    }

    // Fourth review of PR 449: while the pictures are of an older size
    // (not filling their viewports), the overlay drawn apart is fitted at
    // its own aspect, and the coarse image, a little off it as its pixels
    // are rounded, is stretched into the same place, not fitted at its own,
    // which put the lines up to 2 pixels off the anatomy.
    #[test]
    fn a_coarse_image_lies_where_its_overlay_does_while_the_size_is_old() {
        let (_dir, session) = native_session(
            "graphics-coarse-fit",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let window = session.window();
        let blank = |width: u32, height: u32| {
            slint_image(&RgbaImage {
                width,
                height,
                pixels: vec![0; (width * height * 4) as usize],
            })
        };
        window.set_graphics_native_shown(true);
        window.set_graphics_resizing(true);
        // Of the overlay's 400 × 100, rounded to a quarter: 100 × 26.
        window.set_graphics_native_image(blank(100, 26));
        window.set_graphics_native_overlay(blank(400, 100));
        let rect = |element: &i_slint_backend_testing::ElementHandle| {
            let (at, size) = (element.absolute_position(), element.size());
            (at.x, at.y, size.width, size.height)
        };
        let pictures: Vec<_> =
            i_slint_backend_testing::ElementHandle::find_by_element_id(window, "Viewport::picture")
                .map(|element| rect(&element))
                .collect();
        let overlays: Vec<_> = i_slint_backend_testing::ElementHandle::find_by_element_id(
            window,
            "Viewport::drawn-apart",
        )
        .map(|element| rect(&element))
        .collect();
        assert_eq!(pictures.len(), overlays.len());
        assert_eq!(pictures, overlays);
        let fitted = overlays
            .iter()
            .filter(|(_, _, width, height)| *height > 0.0 && (width / height - 4.0).abs() < 1e-3)
            .count();
        assert_eq!(
            fitted, 1,
            "the Axial view's, at the overlay's aspect: {overlays:?}"
        );
    }

    // Fourth review of PR 449: the 3D view's coarse draw shows its image
    // coarse and its lines and orientation figure on an image of their own
    // at full size; a full-size draw, none apart. The web build draws the
    // 3D view in a future of its own: this draws it as the desktop does.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_3d_views_coarse_draw_shows_its_marks_at_full_size() {
        let (_dir, session) = native_session(
            "graphics-coarse-3d",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let window = session.window();
        session.graphics_mut().resize_coarse = true;
        three_d::draw_3d(session.graphics_cell(), window);
        let view = window.get_graphics_three_d();
        let (image, marks) = (view.image.size(), view.marks.size());
        assert!(marks.width > 0, "the marks apart");
        assert_eq!(
            (image.width, image.height),
            (
                ((marks.width as f32 * RESIZE_COARSE_SCALE).round() as u32).max(1),
                ((marks.height as f32 * RESIZE_COARSE_SCALE).round() as u32).max(1),
            )
        );
        let pixels = view.marks.to_rgba8().expect("pixels");
        let alphas: Vec<u8> = pixels.as_bytes().chunks(4).map(|pixel| pixel[3]).collect();
        assert!(alphas.contains(&0) && alphas.contains(&255));
        // Fifth review of PR 449: the next step draws its marks again in
        // the same image, held with room to spare as one made anew would
        // have none, and a full-size draw lets it go.
        let memory = {
            let mut state = session.graphics_mut();
            let layer = state.scene3d.marks_layer.as_mut().expect("the layer");
            layer.pixels.reserve(4096);
            layer.pixels.capacity()
        };
        // A change the 3D view draws again for: the camera turned.
        session.graphics_mut().scene3d.camera.orbit(0.1, 0.0);
        three_d::draw_3d(session.graphics_cell(), window);
        assert_eq!(
            session
                .graphics()
                .scene3d
                .marks_layer
                .as_ref()
                .map(|layer| layer.pixels.capacity()),
            Some(memory),
            "drawn in place"
        );
        session.graphics_mut().resize_coarse = false;
        three_d::draw_3d(session.graphics_cell(), window);
        let view = window.get_graphics_three_d();
        assert_eq!(view.marks.size().width, 0);
        assert_eq!(view.image.size().width, marks.width);
        assert!(session.graphics().scene3d.marks_layer.is_none(), "let go");
    }

    // Fourth review of PR 449: a coarse draw draws the colour washes it
    // starts with into its image, scaled to it, as sampling one on the CPU
    // at full size took some 27 ms a view; the lines, and a wash after one,
    // are drawn apart at full size.
    #[test]
    fn a_coarse_draw_draws_its_leading_washes_coarse() {
        let wash = |scale: f32, pan: f32| {
            Overlay::Wash(Wash {
                width: 2,
                height: 2,
                values: vec![1.0; 4],
                colours: vec![[255, 0, 0, 128]],
                range: [0.0, 1.0],
                scale: [scale, scale],
                pan: [pan, pan],
            })
        };
        let line = Overlay::Polyline(Polyline {
            points: vec![(0.0, 0.0), (8.0, 8.0)],
            closed: false,
            width: 1.0,
            colour: [255; 4],
        });
        let overlays = [wash(40.0, 8.0), line.clone(), wash(40.0, 0.0)];
        let (washes, rest) = split_coarse_overlays(&overlays, (100, 80), (25, 20));
        assert_eq!(washes, [wash(10.0, 2.0)]);
        assert_eq!(rest, [line, wash(40.0, 0.0)]);
        // Where the scaled wash colours the coarse image is where the
        // full-size one would, a quarter as many pixels across.
        let covered = |overlay: &Overlay, width: u32, height: u32| {
            let mut image = RgbaImage {
                width,
                height,
                pixels: vec![0; (width * height * 4) as usize],
            };
            draw_overlay(&mut image, overlay);
            let xs: Vec<u32> = (0..width)
                .filter(|x| image.pixels[(((height / 2) * width + x) * 4 + 3) as usize] > 0)
                .collect();
            (xs.first().copied(), xs.last().copied())
        };
        let full = covered(&overlays[0], 100, 80);
        let coarse = covered(&washes[0], 25, 20);
        assert_eq!(full, (Some(8), Some(87)));
        assert_eq!(coarse, (Some(2), Some(21)));
    }

    // Third review of PR 449: a coarse draw is shown with its overlays on
    // an image of their own at full size, see-through where nothing is
    // drawn, over the stretched image; a full-size draw with them drawn
    // into its image, and no overlay image.
    #[test]
    fn a_coarse_draw_shows_its_overlays_at_full_size_over_the_image() {
        let (_dir, session) = native_session(
            "graphics-coarse-overlay",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let window = session.window();
        let full = view_draws(session.graphics_cell(), window);
        session.graphics_mut().resize_coarse = true;
        let coarse = view_draws(session.graphics_cell(), window);
        let draw = &coarse[0];
        let image = RgbaImage {
            width: draw.width,
            height: draw.height,
            pixels: vec![255; (draw.width * draw.height * 4) as usize],
        };
        let mut layer = RgbaImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        show_view_draw(window, draw, image.clone(), &mut layer);
        let overlay = window.get_graphics_native_overlay();
        assert_eq!(
            (overlay.size().width, overlay.size().height),
            draw.full,
            "the overlays at full size"
        );
        assert_eq!(
            window.get_graphics_native_image().size().width,
            draw.width,
            "the image coarse"
        );
        let pixels = overlay.to_rgba8().expect("pixels");
        let alphas: Vec<u8> = pixels.as_bytes().chunks(4).map(|pixel| pixel[3]).collect();
        assert!(alphas.contains(&0), "see-through where nothing is drawn");
        assert!(alphas.contains(&255), "solid where a line is");
        // Fourth review of PR 449: the next step draws its overlays again
        // in the same image, none of the last step's left in it.
        // Held with room to spare: an image made anew would have none.
        layer.pixels.reserve(4096);
        let memory = layer.pixels.capacity();
        let mut bare = ViewDraw {
            overlays: Vec::new(),
            ..view_draws(session.graphics_cell(), window).remove(0)
        };
        show_view_draw(window, &bare, image.clone(), &mut layer);
        assert_eq!(layer.pixels.capacity(), memory, "drawn in place");
        let pixels = window
            .get_graphics_native_overlay()
            .to_rgba8()
            .expect("pixels");
        assert!(
            pixels.as_bytes().chunks(4).all(|pixel| pixel[3] == 0),
            "cleared"
        );
        bare.overlays = draw.overlays.clone();
        show_view_draw(window, &bare, image, &mut layer);
        assert_eq!(layer.pixels.capacity(), memory);
        let draw = &full[0];
        let image = RgbaImage {
            width: draw.width,
            height: draw.height,
            pixels: vec![255; (draw.width * draw.height * 4) as usize],
        };
        show_view_draw(window, draw, image, &mut layer);
        assert_eq!(window.get_graphics_native_overlay().size().width, 0);
        assert_eq!(window.get_graphics_native_image().size().width, draw.width);
        // Fifth review of PR 449: a full-size draw lets the layer's memory
        // go, which the next resize takes again.
        assert_eq!(layer.pixels.capacity(), 0, "let go");
    }

    // The owner's decision on PR 447's review: an oblique view resamples
    // only the part of its plane that passes through the stack, not the
    // square of the stack's diagonal, and draws it where it was: each
    // pixel drawn shows what the whole plane's pixel under it shows, and
    // the whole plane's pixels left out are blank.
    #[test]
    fn an_oblique_view_draws_the_same_picture_from_only_the_stacks_part_of_its_plane() {
        let (_dir, session) = native_session(
            "graphics-oblique-footprint",
            test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED),
            "CT",
        );
        let (whole, picture) = {
            let mut state = session.graphics_mut();
            let state = &mut *state;
            let PixelState::Loaded(pixels) = &state.pixels else {
                panic!("loaded");
            };
            let native = state.natives.get_mut(0).unwrap();
            native.viewer.activate(1);
            native.viewer.set_oblique(true);
            native.viewer.apply(
                1,
                Action::Tilt {
                    about_right: 20.0,
                    about_down: 10.0,
                },
            );
            let frame = native.viewer.frame(1).unwrap();
            let whole = native.viewer.stack().unwrap().oblique_grid(&frame);
            let (volume, _) = native.volume(pixels);
            let picture = resample(&volume, &frame, whole, &native.gaps);
            (whole, picture.values)
        };
        let draws = view_draws(session.graphics_cell(), session.window());
        let draw = draws.iter().find(|draw| draw.view == 1).unwrap();
        let (width, height) = (draw.slice.width as usize, draw.slice.height as usize);
        assert!(
            width * height * 2 < whole.columns * whole.rows,
            "{width} × {height} of the whole plane's {} × {}",
            whole.columns,
            whole.rows
        );
        let Samples::F32(values) = &draw.slice.samples else {
            panic!("a reformat's values");
        };
        let transform = session.graphics().native().unwrap().viewer.views[1];
        let scale = session.window().window().scale_factor();
        let (step, pan) = (draw.params.scale, draw.params.pan);
        let mut covered = vec![false; whole.columns * whole.rows];
        let mut held = 0;
        for row in 0..height {
            for column in 0..width {
                // Where the pixel's centre is drawn, in the view's mm.
                let x = pan[0] + step[0] * (column as f32 + 0.5);
                let y = pan[1] + step[1] * (row as f32 + 0.5);
                let u = f64::from((x / scale - transform.pan.x) / transform.scale);
                let v = f64::from((y / scale - transform.pan.y) / transform.scale);
                let under = [
                    (u / whole.spacing[0]).floor() as usize,
                    (v / whole.spacing[1]).floor() as usize,
                ];
                assert!(under[0] < whole.columns && under[1] < whole.rows);
                let index = under[1] * whole.columns + under[0];
                covered[index] = true;
                let (own, was) = (values[row * width + column], picture[index]);
                assert!(
                    own == was || (own - was).abs() < 1e-3,
                    "({column}, {row}) drawn at {under:?}: {own} for {was}"
                );
                held += usize::from(own != BLANK);
            }
        }
        assert!(held > 0, "the plane passes through the stack");
        for (index, value) in picture.iter().enumerate() {
            assert!(covered[index] || *value == BLANK, "pixel {index} left out");
        }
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
        let (_, full, _, _) = native.reformat_for(pixels, 1, ReformatPass::FULL).unwrap();
        assert!(!native.reformats_rough());
        let drag = ReformatPass {
            coarse: true,
            may_resample: true,
        };
        let (image, coarse, _, made) = native.reformat_for(pixels, 1, drag).unwrap();
        assert_eq!(
            made,
            Reformatted::Resampled,
            "a coarse image is not the full one"
        );
        assert_eq!(coarse, full.coarsened(DRAG_COARSENING));
        assert_eq!((image.width, image.height), (8, 20));
        assert!(native.reformats_rough(), "coarse until the drag ends");
        let (_, _, _, made) = native.reformat_for(pixels, 1, drag).unwrap();
        assert_eq!(made, Reformatted::Cached, "the same plane");

        native.viewer.apply(1, Action::Scroll { slices: 2 });
        let shut = ReformatPass {
            coarse: true,
            may_resample: false,
        };
        let (_, grid, _, made) = native.reformat_for(pixels, 1, shut).unwrap();
        assert_eq!(made, Reformatted::Stale, "the gate is shut: the old image");
        assert_eq!(grid, coarse);
        let (_, _, _, made) = native.reformat_for(pixels, 1, drag).unwrap();
        assert_eq!(made, Reformatted::Resampled, "the next frame");
        let (_, grid, _, made) = native.reformat_for(pixels, 1, ReformatPass::FULL).unwrap();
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
            offset: [0.0; 2],
            values: vec![0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0],
            lines: Vec::new(),
            wash: None,
        };
        let mut traces = 0;
        let first = plane.lines_at(5.0, &mut traces).to_vec();
        assert!(!first.is_empty());
        assert_eq!(plane.lines_at(5.0, &mut traces), first.as_slice());
        assert_eq!(traces, 1, "traced once");
        // An oblique view's dose covers only part of its plane: its lines
        // are where that part is in the view.
        let mut part = CachedDose {
            offset: [2.0, 3.0],
            lines: Vec::new(),
            ..plane.clone()
        };
        let moved: Vec<Vec<ViewPoint>> = first
            .iter()
            .map(|line| line.iter().map(|&(u, v)| (u + 2.0, v + 3.0)).collect())
            .collect();
        assert_eq!(part.lines_at(5.0, &mut 0), moved.as_slice());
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

    /// The HNC_001-shaped patient (`test_corpus::hnc_session`, its small
    /// CT) at the minimum window, its CT chosen in Graphics: 49
    /// structures, Body first, and its plans and doses.
    fn hnc_session(test: &str) -> (SessionDir, crate::Session) {
        let spec = test_corpus::HncSpec::QUICK;
        let dir = SessionDir::with_files(
            test,
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
        );
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        graphics_window(window);
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        assert!(session.graphics().native().is_some(), "the CT is loaded");
        assert_eq!(structure_rows(window).len(), spec.structures);
        (dir, session)
    }

    // Bug 1035: at the minimum window, with the HNC_001-shaped patient's
    // plans giving the toolbar its *B* button, each 2D view's title stays
    // clear of its toolbar (W/L, +, −, Fit, B, ⋯, ?), which every view
    // shows while it is the active one.
    #[test]
    fn the_toolbar_is_clear_of_each_title_at_the_minimum_window() {
        use i_slint_backend_testing::ElementHandle;
        let (_dir, session) = hnc_session("graphics-toolbar-title");
        let window = session.window();
        let rect = |element: &ElementHandle| {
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
        for (index, (view, title)) in [
            ("Axial view", window.get_graphics_native_title()),
            ("Coronal view", window.get_graphics_coronal_title()),
            ("Sagittal view", window.get_graphics_sagittal_title()),
        ]
        .into_iter()
        .enumerate()
        {
            window.invoke_graphics_view_focused(index as i32);
            slint::platform::update_timers_and_animations();
            let area = ElementHandle::find_by_accessible_label(window, view)
                .map(|e| rect(&e))
                .max_by(|a, b| (a.2 - a.0).total_cmp(&(b.2 - b.0)))
                .unwrap();
            let buttons: Vec<_> = ["Window/level tool", "Shortcuts"]
                .iter()
                .map(|label| {
                    ElementHandle::find_by_accessible_label(window, label)
                        .map(|b| rect(&b))
                        .find(|r| inside(*r, area))
                        .unwrap_or_else(|| panic!("{label} in the {view}"))
                })
                .collect();
            let toolbar = (buttons[0].0, buttons[0].1, buttons[1].2, buttons[1].3);
            let shown = ElementHandle::find_by_accessible_label(window, &title)
                .map(|t| rect(&t))
                .find(|r| inside(*r, area))
                .unwrap_or_else(|| panic!("the title {title:?} in the {view}"));
            assert!(
                apart(shown, toolbar),
                "{view}: the title {title:?} {shown:?} is clear of the toolbar {toolbar:?}"
            );
        }
    }

    /// Which rows show, and which are chosen.
    fn shown_and_chosen(rows: &[StructureLayerRow]) -> (Vec<bool>, Vec<usize>) {
        (
            rows.iter().map(|row| row.visible).collect(),
            rows.iter()
                .enumerate()
                .filter(|(_, row)| row.selected)
                .map(|(index, _)| index)
                .collect(),
        )
    }

    // Bug 1034: *Show all* and *Hide all* show or hide all 49 structures at
    // once; a click on a name chooses its row, Shift + click a range and
    // Ctrl + click one more or one less; a chosen row's checkbox shows or
    // hides every chosen row, another row's only its own. The beam's-eye
    // view's legend lists the same rows, chosen and shown alike, and its
    // own *Show all* acts on the same state. None is an edit.
    #[test]
    fn show_all_hide_all_and_several_rows_at_once_in_the_list_and_the_legend() {
        let (_dir, session) = hnc_session("graphics-structures-bulk");
        let window = session.window();
        let count = structure_rows(window).len();
        assert!(exists(window, "Show all structures"));
        assert!(exists(window, "Hide all structures"));
        window.invoke_graphics_structures_show_all(false);
        assert_eq!(
            shown_and_chosen(&structure_rows(window)).0,
            vec![false; count]
        );
        assert_eq!(session.graphics().overlays().visible_count(), 0);
        let colours: Vec<[u8; 4]> = session
            .graphics()
            .structures()
            .iter()
            .filter_map(|structure| structure.color)
            .map(|[r, g, b]| [r, g, b, 255])
            .collect();
        // An isodose line of a structure's colour is the dose's.
        let isodose: Vec<[u8; 4]> = window
            .get_graphics_dose_levels()
            .iter()
            .map(|level| {
                let c = level.color;
                [c.red(), c.green(), c.blue(), 255]
            })
            .collect();
        let colours: Vec<[u8; 4]> = colours
            .into_iter()
            .filter(|colour| !isodose.contains(colour))
            .collect();
        assert!(!colours.is_empty());
        assert!(
            session
                .graphics_lines()
                .iter()
                .all(|line| !colours.contains(&line.colour)),
            "no structure is drawn"
        );
        window.invoke_graphics_structures_show_all(true);
        assert_eq!(
            shown_and_chosen(&structure_rows(window)).0,
            vec![true; count]
        );

        // Choose 2, then 2 to 5, then leave 3 out.
        window.invoke_graphics_structure_clicked(2, false, false);
        assert_eq!(shown_and_chosen(&structure_rows(window)).1, [2]);
        window.invoke_graphics_structure_clicked(5, true, false);
        assert_eq!(shown_and_chosen(&structure_rows(window)).1, [2, 3, 4, 5]);
        window.invoke_graphics_structure_clicked(3, false, true);
        assert_eq!(shown_and_chosen(&structure_rows(window)).1, [2, 4, 5]);
        // A chosen row's checkbox: every chosen row.
        window.invoke_graphics_structure_toggled(4);
        let (shown, chosen) = shown_and_chosen(&structure_rows(window));
        assert_eq!(chosen, [2, 4, 5], "still chosen");
        let hidden: Vec<usize> = (0..count).filter(|index| !shown[*index]).collect();
        assert_eq!(hidden, [2, 4, 5]);
        // Another row's: its own.
        window.invoke_graphics_structure_toggled(0);
        let (shown, _) = shown_and_chosen(&structure_rows(window));
        let hidden: Vec<usize> = (0..count).filter(|index| !shown[*index]).collect();
        assert_eq!(hidden, [0, 2, 4, 5]);
        assert_eq!(session.graphics().overlays().visible_count(), count - 4);
        // Backwards from the anchor, row 3.
        window.invoke_graphics_structure_clicked(1, true, false);
        assert_eq!(shown_and_chosen(&structure_rows(window)).1, [1, 2, 3]);

        // The beam's-eye view's legend: the same rows, the same state.
        window.invoke_open_beams_eye();
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        let legend = |window: &AppWindow| -> (Vec<bool>, Vec<usize>) {
            let rows: Vec<crate::ui::BevLegend> =
                window.get_bev().legend_structures.iter().collect();
            assert_eq!(rows.len(), count, "every structure, those hidden too");
            (
                rows.iter().map(|row| row.visible).collect(),
                rows.iter()
                    .filter(|row| row.selected)
                    .map(|row| row.index as usize)
                    .collect(),
            )
        };
        assert_eq!(legend(window), shown_and_chosen(&structure_rows(window)));
        assert!(exists(window, "Legend show all"));
        assert!(exists(window, "Legend Body show"));
        // Its *Show all*, *Hide all*, a range and a checkbox are the list's.
        window.invoke_graphics_structures_show_all(true);
        assert_eq!(legend(window).0, vec![true; count]);
        window.invoke_graphics_structure_clicked(10, false, false);
        window.invoke_graphics_structure_clicked(12, true, false);
        window.invoke_graphics_structure_toggled(11);
        assert_eq!(legend(window), shown_and_chosen(&structure_rows(window)));
        assert_eq!(legend(window).1, [10, 11, 12]);
        assert_eq!(session.graphics().overlays().visible_count(), count - 3);
        window.invoke_graphics_structures_show_all(false);
        assert_eq!(legend(window).0, vec![false; count]);
        window.invoke_open_graphics();
        assert_eq!(
            shown_and_chosen(&structure_rows(window)).0,
            vec![false; count]
        );
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    // Bug 1034: on a reformat each structure is its outline where the plane
    // cuts it, not a stripe a slice, and Body filled is fainter than the
    // others, so it never hides the anatomy.
    #[test]
    fn a_reformat_draws_each_structure_as_its_outline_and_body_faint() {
        let (_dir, session) = hnc_session("graphics-structures-outline");
        let window = session.window();
        let structures = session.graphics().structures().to_vec();
        let body = &structures[0];
        assert!(body.external, "Body is the patient's outline");
        assert!(structures[1..].iter().all(|structure| !structure.external));
        let [r, g, b] = body.color.unwrap();
        for view in [1, 2] {
            let lines: Vec<DrawnLine> = session
                .graphics_lines()
                .into_iter()
                .filter(|line| line.view == view && line.colour == [r, g, b, 255])
                .collect();
            assert!(
                !lines.is_empty() && lines.len() <= 2,
                "view {view}: Body's outline, not one line for each of its {} slices: {}",
                body.contours.len(),
                lines.len()
            );
            assert!(lines.iter().all(|line| line.closed));
        }
        // Filled, Body is faint, another structure as before.
        window.invoke_graphics_structure_style(0);
        window.invoke_graphics_structure_style(1);
        let fills: Vec<[u8; 4]> = drawn_overlays(&session)[1].1.clone();
        assert!(fills.contains(&[r, g, b, EXTERNAL_FILL_ALPHA]), "{fills:?}");
        assert!(!fills.contains(&[r, g, b, FILL_ALPHA]));
    }

    // Bug 1034: a resize step's coarse draw leaves the structures out of
    // the 2D views, and makes none of their overlays; a full-size draw, as
    // once the size settles, draws them again.
    #[test]
    fn a_coarse_draw_leaves_the_structures_out_and_a_full_draw_draws_them() {
        let (_dir, session) = contour_session("graphics-coarse-structures");
        let made = session.graphics_counts().structure_overlays;
        session.graphics_mut().resize_coarse = true;
        assert!(
            drawn_overlays(&session)
                .iter()
                .all(|(lines, fills)| !lines.contains(&RED) && fills.is_empty()),
            "no structure in a coarse draw"
        );
        assert_eq!(session.graphics_counts().structure_overlays, made);
        session.graphics_mut().resize_coarse = false;
        assert_eq!(line_colours(&session), vec![vec![RED]; 3]);
        assert_eq!(
            session.graphics_counts().structure_overlays,
            made + VIEWS as u64,
            "made for each view of the full-size draw"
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

    // The owner's decision on PR 447's review: an oblique view's dose is
    // resampled over the part of its plane its image covers, and drawn
    // over that image: its wash on the image's pixels, its isodose lines
    // where the known dose has their level.
    #[test]
    fn the_dose_on_an_oblique_view_lies_over_its_image_where_the_known_dose_puts_it() {
        let (_dir, session) = dose_views_session(
            "graphics-dose-oblique",
            test_corpus::AnalyticDose::Resampled,
        );
        {
            let mut state = session.graphics_mut();
            let viewer = &mut state.natives.get_mut(0).unwrap().viewer;
            viewer.activate(1);
            viewer.set_oblique(true);
            viewer.apply(
                1,
                Action::Tilt {
                    about_right: 20.0,
                    about_down: 10.0,
                },
            );
        }
        session.window().invoke_graphics_dose_wash_toggled();
        let draws = view_draws(session.graphics_cell(), session.window());
        let draw = draws.iter().find(|draw| draw.view == 1).unwrap();
        let wash = draw
            .overlays
            .iter()
            .find_map(|overlay| match overlay {
                Overlay::Wash(wash) => Some(wash),
                _ => None,
            })
            .expect("the wash is on");
        assert_eq!(
            (wash.width, wash.height, wash.scale, wash.pan),
            (
                draw.slice.width,
                draw.slice.height,
                draw.params.scale,
                draw.params.pan
            ),
            "the wash lies on the image's pixels"
        );
        let transform = session.graphics().native().unwrap().viewer.views[1];
        let scale = session.window().window().scale_factor();
        assert_ne!(
            draw.params.pan,
            [transform.pan.x * scale, transform.pan.y * scale],
            "the image is part of its plane"
        );
        let prescription = test_corpus::DOSE_PRESCRIPTION;
        let lines = isodose_lines(&session, 1);
        assert!(!lines.is_empty(), "the oblique view draws lines");
        for (percent, points) in lines {
            let level = percent / 100.0 * prescription;
            for point in points {
                let dose = test_corpus::dose_field(point);
                assert!(
                    (dose - level).abs() < 0.02,
                    "the {percent}% line at {point:?} has {dose} Gy"
                );
            }
        }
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
                // Under the view tab row the panel is 40 px shorter: the
                // end of the open editor is reached by scrolling.
                let element = reveal_in_layers(window, label);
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
            assert_eq!(
                reveal_in_layers(window, "Dose in Gy").accessible_enabled(),
                Some(false)
            );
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
        let plan = plan_for(&workspace, &index, &tree, &key, None).expect("the plan is checked");
        assert_eq!(
            Some(plan.frame),
            series_frame(&workspace, &index, &tree, &key)
        );
    }

    // Bug 1032's review (PR 496): HNC_001 has three plans and three doses on
    // one CT, `rtdose-N` of `rtplan-N`. The dose shown beside a plan is that
    // plan's own, so a plan's beams are never drawn over another's dose;
    // with no plan, or one no dose references, the first dose on the frame.
    #[test]
    fn the_dose_shown_is_the_plans_own() {
        let files =
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &test_corpus::HncSpec::QUICK);
        let dir = SessionDir::with_files("graphics-hnc-dose-of-plan", files);
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        graphics_window(session.window());
        session.window().invoke_open_graphics();
        let key = session
            .graphics()
            .chosen()
            .expect("the CT is chosen")
            .clone();
        let workspace = session.workspace();
        let id = |name: &str| {
            workspace
                .files()
                .iter()
                .find(|f| f.location.file_name() == name)
                .unwrap_or_else(|| panic!("{name} is open"))
                .id
        };
        let tree = sigiledit_model::tree::build(&workspace);
        let index = ReferenceIndex::build(&workspace);
        let dose = |plan| {
            dose_for(&workspace, &index, &tree, &key, plan)
                .expect("a dose is shown")
                .file
        };
        for n in 1..=3 {
            let plan = id(&format!("rtplan-{n}.dcm"));
            assert_eq!(
                dose(Some(plan)),
                id(&format!("rtdose-{n}.dcm")),
                "plan {n}'s own dose"
            );
            let shown = plan_for(&workspace, &index, &tree, &key, Some(plan)).unwrap();
            assert_eq!(shown.file, plan, "plan {n} is shown");
        }
        assert_eq!(dose(None), id("rtdose-1.dcm"), "no plan: the first");
        assert_eq!(
            dose(Some(id("rtdose-2.dcm"))),
            id("rtdose-1.dcm"),
            "a file no dose references: the first"
        );
        // Opening the tab shows the first plan with its own dose.
        assert_eq!(
            session.graphics().dose_overlays().file(),
            Some(id("rtdose-1.dcm"))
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

    // Story 845 @req-11.15 @unit: with the structure set and dose of
    // another frame, a plan on the series' frame keeps the views undimmed
    // only when one of its beams has a geometry to draw. The corpus plan's
    // beams have no couch angle or isocentre: nothing is drawn, so the
    // views are dimmed.
    #[test]
    fn a_matching_plan_with_no_beam_geometry_leaves_the_views_dimmed() {
        let (_dir, session) = contour_session("graphics-dim-no-geometry");
        let window = session.window();
        let plan = session.graphics().beam_layers().plan().expect("the plan");
        let corpus = session.graphics().beams().to_vec();
        assert!(!corpus.is_empty(), "the plan has beams");
        assert!(
            corpus.iter().all(|beam| beam.drawn_point(None).is_none()),
            "none with a geometry"
        );
        let at = crosshair_point(&session);
        let show = |beams: Vec<PlanBeam>| {
            let mut graphics = session.graphics_mut();
            // Only the structure set and the dose are of another frame.
            graphics.set_check(
                ReferenceCheck::Mismatch(vec![Shown::Structures, Shown::Dose]),
                false,
            );
            graphics.keep_structures(false);
            graphics.set_dose(None);
            graphics.set_plan(Some(PlanShown {
                file: plan,
                frame: String::new(),
                beams,
                series: None,
            }));
            drop(graphics);
            show_frame(&session.graphics(), window);
        };
        show(corpus);
        assert!(
            session.graphics().beam_layers().enabled(),
            "the plan matches"
        );
        assert!(session.graphics().dimmed());
        assert!(window.get_graphics_dimmed());
        assert!(session.graphics().drawn_beams().is_empty());
        // The same plan with a beam that has a geometry: not dimmed.
        show(vec![made_beam("G40", &[40.0], at, None)]);
        assert!(!session.graphics().dimmed());
        assert!(!window.get_graphics_dimmed());
        assert_eq!(session.graphics().drawn_beams().len(), 1);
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
            if view == NATIVE {
                assert!(lines.iter().all(|line| line.width == SELECTED_WIDTH));
            } else {
                // A reformat draws the structure's outline (bug 1034), and
                // the contour's cut over it, highlighted.
                assert!(lines.iter().any(|line| line.width == SELECTED_WIDTH));
                assert!(lines.iter().any(|line| line.width == CONTOUR_WIDTH));
            }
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
        // A reformat's line selects too: its outline's left edge where the
        // contour's slice cuts it, after the corner half a slice out.
        let cut = session
            .graphics_lines()
            .into_iter()
            .find(|line| line.view == 1 && line.colour == RED)
            .expect("the coronal view cuts the contour");
        click_view(window, 1, over_point(&session, 1, cut.points[1]));
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        // Halfway along the outline's side, between the slice's cut and the
        // corner half a slice out: still that contour.
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [0.0, 0.0, 0.0]),
        );
        assert_eq!(session.graphics_selected(), None);
        let [a, b] = [cut.points[0], cut.points[1]];
        let side = [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
        click_view(window, 1, over_point(&session, 1, side));
        assert_eq!(session.graphics_selected(), Some(contour(0)));
        // Inside the outline, on the contour's cut but away from the
        // outline: nothing, as nothing is drawn there (bug 1034's review).
        click_view(
            window,
            NATIVE,
            over_point(&session, NATIVE, [0.0, 0.0, 0.0]),
        );
        assert_eq!(session.graphics_selected(), None);
        let outline: Vec<Vec<Point>> = session
            .graphics_lines()
            .into_iter()
            .filter(|line| line.view == 1 && line.colour == RED)
            .map(|line| {
                let mut points: Vec<Point> = line
                    .points
                    .iter()
                    .map(|p| over_point(&session, 1, *p))
                    .collect();
                if line.closed {
                    points.push(points[0]);
                }
                points
            })
            .collect();
        let corners: Vec<Point> = outline.iter().flatten().copied().collect();
        let (left, right) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p.x), hi.max(p.x))
        });
        let (top, bottom) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p.y), hi.max(p.y))
        });
        let inside = Point::new((left + right) / 2.0, (top + bottom) / 2.0);
        let to_segment = |p: Point, a: Point, b: Point| {
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let length = dx * dx + dy * dy;
            let t = if length > 0.0 {
                (((p.x - a.x) * dx + (p.y - a.y) * dy) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
        };
        let clearance = outline
            .iter()
            .flat_map(|points| points.windows(2).map(|w| to_segment(inside, w[0], w[1])))
            .fold(f32::INFINITY, f32::min);
        let zone = sigiledit_model::graphics::input::hit_zone_px(PointerKind::Mouse);
        assert!(
            clearance > zone,
            "the middle is {clearance} px from the outline, beyond the {zone} px hit zone"
        );
        click_view(window, 1, inside);
        assert_eq!(
            session.graphics_selected(),
            None,
            "a click inside a structure on a reformat, away from its outline, selects nothing"
        );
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

    // SE-75a: beams on the 2D views.

    use sigiledit_model::graphics::beam_geometry::{
        Angles, DEFAULT_SAD, HeldAngles, PatientPosition, PointGeometry, beam_geometry,
    };

    /// A beam at `gantries`, one per control point, couch and collimator at
    /// 0, its isocentre at `isocentre`, at the places in the tag tree of
    /// `like`'s, or made up without one.
    fn made_beam(
        label: &str,
        gantries: &[f64],
        isocentre: Vec3,
        like: Option<&PlanBeam>,
    ) -> PlanBeam {
        let path = like.map_or_else(
            || {
                NodePath::top(sigiledit_model::tags::Part::Body, 0, 0x300A_00B0)
                    .item_at(0)
                    .unwrap()
            },
            |beam| beam.path.clone(),
        );
        let points = gantries
            .iter()
            .enumerate()
            .map(|(index, &gantry)| {
                let angles = Angles {
                    gantry,
                    collimator: 0.0,
                    couch: 0.0,
                };
                PointGeometry {
                    path: like
                        .and_then(|beam| Some(beam.points.get(index)?.path.clone()))
                        .unwrap_or_else(|| path.element_at(0, 0x300A_0111).unwrap()),
                    angles: Some(angles),
                    geometry: Some(beam_geometry(
                        angles,
                        isocentre,
                        DEFAULT_SAD,
                        PatientPosition::Hfs,
                    )),
                    jaws: None,
                    held: HeldAngles {
                        gantry: Some(gantry),
                        collimator: Some(0.0),
                        couch: Some(0.0),
                    },
                    mlc: None,
                    cumulative_weight: None,
                }
            })
            .collect();
        PlanBeam {
            label: label.to_owned(),
            number: None,
            path,
            points,
            mlc: None,
            position: sigiledit_model::graphics::beam_geometry::BeamPosition::of(
                Some(PatientPosition::Hfs),
                None,
            ),
        }
    }

    /// The crosshair's point in `session`'s views: on the native slice and
    /// both reformats.
    fn crosshair_point(session: &crate::Session) -> Vec3 {
        session
            .graphics()
            .native()
            .and_then(|native| native.viewer.crosshair())
            .expect("a crosshair")
            .point
    }

    /// Shows `beams` as the beams of `session`'s plan, the corpus plan's
    /// file, checked as it is, and draws the views.
    fn show_made_plan(session: &crate::Session, beams: Vec<PlanBeam>) {
        let file = session
            .graphics()
            .beam_layers()
            .plan()
            .expect("the corpus plan");
        session.graphics_mut().set_plan(Some(PlanShown {
            file,
            frame: String::new(),
            beams,
            series: None,
        }));
        beams_changed(session.graphics_cell(), session.window(), true);
    }

    /// The lines the 2D views draw in the beams' colour.
    fn beam_lines(session: &crate::Session) -> Vec<DrawnLine> {
        session
            .graphics_lines()
            .into_iter()
            .filter(|line| line.colour[..3] == BEAM_COLOUR)
            .collect()
    }

    /// The straight lines of `lines` in view `view`: the axes drawn there,
    /// each as how far it runs along x, y and z.
    fn axes_in(lines: &[DrawnLine], view: usize) -> Vec<(Vec3, f32)> {
        lines
            .iter()
            .filter(|line| line.view == view && !line.closed && line.points.len() == 2)
            .map(|line| {
                let [a, b] = [line.points[0], line.points[1]];
                ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], line.width)
            })
            // An axis runs across the view (the corpus CT is 16 mm wide);
            // a crossing's mark is a few pixels.
            .filter(|(run, _)| dot(*run, *run).sqrt() > 8.0)
            .collect()
    }

    fn rows_of(window: &AppWindow) -> Vec<BeamRow> {
        window.get_graphics_beams().iter().collect()
    }

    // The first criterion: a beam's central axis and its isocentre in the
    // axial, coronal and sagittal views of a plan of the series' frame.
    #[test]
    fn a_beam_and_its_isocentre_are_drawn_in_every_2d_view() {
        let (_dir, session) = contour_session("graphics-beams-drawn");
        let window = session.window();
        // The corpus plan's beams have no couch angle or isocentre: listed,
        // but nothing drawn.
        assert_eq!(session.graphics().beams().len(), 2);
        assert_eq!(rows_of(window).len(), 2);
        assert!(beam_lines(&session).is_empty());
        let at = crosshair_point(&session);
        show_made_plan(&session, vec![made_beam("LAT", &[90.0], at, None)]);
        let lines = beam_lines(&session);
        for view in 0..VIEWS {
            // The isocentre's ring in each.
            assert!(
                lines.iter().any(|line| line.view == view && line.closed),
                "the isocentre in view {view}"
            );
        }
        // Gantry 90 runs along x: in the axial and coronal planes, and it
        // crosses the sagittal one.
        for view in [NATIVE, 1] {
            let axes = axes_in(&lines, view);
            assert_eq!(axes.len(), 1, "view {view}");
            let (run, width) = axes[0];
            assert!(
                run[0].abs() > 8.0 && run[1].abs() < 0.5 && run[2].abs() < 0.5,
                "{run:?}"
            );
            assert_eq!(width, BEAM_WIDTH);
        }
        assert!(axes_in(&lines, 2).is_empty());
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.view == 2 && !line.closed)
                .count(),
            2,
            "a cross where it crosses the sagittal plane"
        );
        assert!(lines.iter().all(|line| line.width == BEAM_WIDTH));
        assert_eq!(rows_of(window)[0].angles, "G 90.0° T 0.0°");
        assert!(window.get_graphics_beams_enabled() && window.get_graphics_beams_shown());
        assert!(session.workspace().pending().is_empty(), "nothing edited");
    }

    // The second criterion: the beam selected is drawn thicker over a halo,
    // the others plainly; and beams are shown or hidden from the list.
    #[test]
    fn the_selected_beam_is_highlighted_and_beams_show_or_hide() {
        let (_dir, session) = contour_session("graphics-beams-select");
        let window = session.window();
        let at = crosshair_point(&session);
        show_made_plan(
            &session,
            vec![
                made_beam("LAT", &[90.0], at, None),
                made_beam("AP", &[0.0], at, None),
            ],
        );
        assert!(!highlighted(&session, NATIVE));
        window.invoke_graphics_beam_chosen(1);
        assert_eq!(
            session.graphics().beam_layers().selection(),
            Some(BeamSelection {
                beam: 1,
                control_point: 0
            })
        );
        assert!(rows_of(window)[1].selected && !rows_of(window)[0].selected);
        let axes = axes_in(&beam_lines(&session), NATIVE);
        // AP runs along y, thicker; LAT along x, plain.
        assert!(axes.iter().all(|(run, width)| if run[1].abs() > 8.0 {
            *width == SELECTED_WIDTH
        } else {
            run[0].abs() > 8.0 && *width == BEAM_WIDTH
        }));
        assert!(axes.iter().any(|(_, width)| *width == SELECTED_WIDTH));
        assert!(highlighted(&session, NATIVE), "over a halo");
        // A click on it again selects none.
        window.invoke_graphics_beam_chosen(1);
        assert_eq!(session.graphics().beam_layers().selection(), None);
        assert!(!highlighted(&session, NATIVE));

        // A beam hidden is not drawn; *Show beams* hides them all.
        window.invoke_graphics_beam_toggled(0);
        assert!(!rows_of(window)[0].visible);
        let axes = axes_in(&beam_lines(&session), NATIVE);
        assert_eq!(axes.len(), 1);
        assert!(axes[0].0[1].abs() > 8.0, "only AP");
        window.invoke_graphics_beams_toggled();
        assert!(!window.get_graphics_beams_shown());
        assert!(beam_lines(&session).is_empty());
        window.invoke_graphics_beams_toggled();
        assert_eq!(axes_in(&beam_lines(&session), NATIVE).len(), 1);
        assert!(session.workspace().pending().is_empty(), "nothing edited");
    }

    // The third criterion: a multi-control-point beam is drawn at the
    // control point selected, here from its item in the tag tree.
    #[test]
    fn the_drawing_follows_the_control_point_selected_in_the_tag_tree() {
        let (_dir, session) = contour_session("graphics-beams-control-point");
        let at = crosshair_point(&session);
        let corpus = session.graphics().beams().to_vec();
        let plan = session.graphics().beam_layers().plan().unwrap();
        show_made_plan(
            &session,
            vec![made_beam("ARC", &[0.0, 90.0], at, Some(&corpus[0]))],
        );
        // At its first control point: gantry 0, along y.
        let axes = axes_in(&beam_lines(&session), NATIVE);
        assert!(axes.len() == 1 && axes[0].0[1].abs() > 8.0, "{axes:?}");
        session.select_tag_row(plan, &corpus[0].points[1].path);
        assert_eq!(
            session.graphics().beam_layers().selection(),
            Some(BeamSelection {
                beam: 0,
                control_point: 1
            })
        );
        // At the second: gantry 90, along x, highlighted.
        let axes = axes_in(&beam_lines(&session), NATIVE);
        assert!(axes.len() == 1 && axes[0].0[0].abs() > 8.0, "{axes:?}");
        assert_eq!(axes[0].1, SELECTED_WIDTH);
        assert_eq!(rows_of(session.window())[0].angles, "G 90.0° T 0.0°");
        // The beam's own item: its first control point again.
        session.select_tag_row(plan, &corpus[0].path);
        let axes = axes_in(&beam_lines(&session), NATIVE);
        assert!(axes.len() == 1 && axes[0].0[1].abs() > 8.0, "{axes:?}");
    }

    // The mismatch criterion: a plan of another frame draws no beam, and
    // the structures, on the series' frame, are drawn as before.
    #[test]
    fn a_plan_of_another_frame_draws_no_beam_and_leaves_the_structures() {
        let set = StructureShown {
            file: FileId(1),
            structures: Vec::new(),
            enabled: true,
            frame: Some("1.2.3".to_owned()),
            links: StructureLinks::default(),
        };
        let mut plan = PlanShown {
            file: FileId(2),
            frame: "9.9".to_owned(),
            beams: vec![made_beam("LAT", &[90.0], [0.0; 3], None)],
            series: None,
        };
        let mut state = GraphicsState::new();
        state.set_check(
            frame_check(Some("1.2.3"), Some(&set), None, Some(&plan)),
            false,
        );
        state.set_structures(Some(set.clone()));
        state.set_plan(Some(plan.clone()));
        assert!(state.drawn_beams().is_empty());
        assert!(!state.beam_layers().enabled());
        assert!(!state.select_beam(Some(BeamSelection::default())));
        assert!(state.overlays().enabled(), "the structures are drawn");
        assert!(state.check().draws(Shown::Structures));
        assert_eq!(state.beam_rows().len(), 1, "still listed");
        // On the series' frame, it is drawn.
        plan.frame = "1.2.3".to_owned();
        state.set_check(
            frame_check(Some("1.2.3"), Some(&set), None, Some(&plan)),
            false,
        );
        state.set_plan(Some(plan));
        assert_eq!(state.drawn_beams().len(), 1);
        assert!(state.select_beam(Some(BeamSelection::default())));
        assert!(state.beam_rows()[0].selected);
    }

    // The same in the app: a CT given another frame draws no beam, and the
    // list takes no clicks.
    #[test]
    fn a_ct_of_another_frame_draws_no_beam() {
        let (_dir, session) = contour_session("graphics-beams-mismatch");
        let window = session.window();
        let ct = files_of(&session, "CT-Sim");
        set_value(
            &session,
            &ct,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        assert!(!session.graphics().check().draws(Shown::Plan));
        let at = crosshair_point(&session);
        show_made_plan(&session, vec![made_beam("LAT", &[90.0], at, None)]);
        assert!(beam_lines(&session).is_empty());
        assert!(!window.get_graphics_beams_enabled());
        window.invoke_graphics_beam_toggled(0);
        window.invoke_graphics_beam_chosen(0);
        assert!(rows_of(window)[0].visible && !rows_of(window)[0].selected);
    }

    // The toolbar's *B* button fits each 2D view with the others at the
    // minimum window, in both themes, and opens the beam list.
    #[test]
    fn the_beams_button_fits_the_toolbar_and_opens_the_list() {
        let (_dir, session) = contour_session("graphics-beams-toolbar");
        let window = session.window();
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
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let axial = rect(&find(window, "Axial view"));
            let buttons = ["Fit", "Beams", "More", "Shortcuts"].map(|label| {
                let shown =
                    i_slint_backend_testing::ElementHandle::find_by_accessible_label(window, label)
                        .find(|button| inside(rect(button), axial))
                        .unwrap_or_else(|| panic!("{label} in the Axial view, dark {dark}"));
                rect(&shown)
            });
            for pair in buttons.windows(2) {
                assert!(pair[0].2 <= pair[1].0, "in order");
            }
            let position = rect(&find(window, &window.get_graphics_position_text()));
            assert!(
                position.1 >= buttons[1].3,
                "the position is under the toolbar"
            );
        }
        window.global::<Tokens>().set_dark(false);
        let button =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(window, "Beams")
                .next()
                .unwrap();
        button.invoke_accessible_default_action();
        find(window, "Show beams");
        let row = find(window, "Show beam BEAM1");
        row.invoke_accessible_default_action();
        assert!(!rows_of(window)[0].visible, "the checkbox takes a click");
    }

    // SE-77: control-point stepping.

    /// The tag table's selected row, as `(tag, item label)`.
    fn selected_tag_row(window: &AppWindow) -> Option<(String, String)> {
        window
            .get_tag_rows()
            .iter()
            .find(|row| row.selected)
            .map(|row| (row.tag.to_string(), row.item_label.to_string()))
    }

    /// The element labelled `label` in the Layers panel, scrolled into it
    /// when it is not in view: to the panel's end, else back to its top.
    fn reveal_in_layers(window: &AppWindow, label: &str) -> i_slint_backend_testing::ElementHandle {
        if !crate::test_support::exists(window, label) {
            scroll_layers(window, -2000.0);
        }
        if !crate::test_support::exists(window, label) {
            scroll_layers(window, 2000.0);
        }
        find(window, label)
    }

    /// Turns the wheel over the Layers panel far enough to scroll it to its
    /// end, where the Plan section is.
    fn scroll_layers_down(window: &AppWindow) {
        scroll_layers(window, -2000.0);
    }

    /// Turns the wheel over the Layers panel by `delta_y`.
    fn scroll_layers(window: &AppWindow, delta_y: f32) {
        use slint::platform::WindowEvent;
        let layers = find(window, "Layers");
        let (at, size) = (layers.absolute_position(), layers.size());
        let position =
            slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x: 0.0,
                delta_y,
            });
        slint::platform::update_timers_and_animations();
    }

    /// `session`'s plan made one beam, `ARC`, at gantry 0 and then 90, at
    /// the places of the corpus plan's first beam and its two control
    /// points; with the corpus beams as they were and the plan's file.
    fn arc_session(test: &str) -> (SessionDir, crate::Session, Vec<PlanBeam>, FileId) {
        let (dir, session) = contour_session(test);
        let at = crosshair_point(&session);
        let corpus = session.graphics().beams().to_vec();
        let plan = session.graphics().beam_layers().plan().unwrap();
        show_made_plan(
            &session,
            vec![made_beam("ARC", &[0.0, 90.0], at, Some(&corpus[0]))],
        );
        (dir, session, corpus, plan)
    }

    // Stepping draws the beam at the next control point, selects that
    // control point's item in the tag tree and lists it in the Linked tags
    // panel; it stops at the last and first, and writes no tag.
    #[test]
    fn stepping_draws_the_next_control_point_and_selects_its_row() {
        let (_dir, session, corpus, plan) = arc_session("graphics-stepping");
        let window = session.window();
        let stepper = || window.get_graphics_control_point();
        // No beam selected: disabled.
        assert!(!stepper().enabled);
        assert_eq!(stepper().label, "Control point \u{2014} / \u{2014}");
        window.invoke_graphics_control_point_step(true);
        assert_eq!(session.graphics().beam_layers().selection(), None);

        window.invoke_graphics_beam_chosen(0);
        assert!(stepper().enabled && stepper().can_next && !stepper().can_previous);
        assert_eq!(stepper().label, "Control point 1 / 2");
        assert_eq!(
            stepper().angles,
            "Gantry 0.0° \u{00B7} Coll 0.0° \u{00B7} Couch 0.0°"
        );
        assert_eq!(session.graphics().drawn_beams()[0].control_point, 0);

        window.invoke_graphics_control_point_step(true);
        let second = BeamSelection {
            beam: 0,
            control_point: 1,
        };
        assert_eq!(session.graphics().beam_layers().selection(), Some(second));
        assert_eq!(session.graphics().drawn_beams()[0].control_point, 1);
        // Gantry 90 runs along x in the Axial view, highlighted.
        let axes = axes_in(&beam_lines(&session), NATIVE);
        assert!(axes.len() == 1 && axes[0].0[0].abs() > 8.0, "{axes:?}");
        assert_eq!(axes[0].1, SELECTED_WIDTH);
        assert_eq!(stepper().label, "Control point 2 / 2");
        assert!(stepper().can_previous && !stepper().can_next);
        assert!(stepper().angles.starts_with("Gantry 90.0°"));
        // The control point's item is selected in the tag tree, the plan
        // shown there, and the Graphics tab stays shown.
        assert_eq!(
            session.graphics().selected_beam_row(),
            Some((plan, corpus[0].points[1].path.clone()))
        );
        assert_eq!(
            selected_tag_row(window).map(|(_, item)| item),
            Some("Item 2 of (300A,0111)".to_owned())
        );
        assert_eq!(window.get_main_view(), MainView::Graphics);
        // The Linked tags panel lists the item's elements.
        let linked = window.get_graphics_linked();
        assert!(linked.shown);
        assert_eq!(linked.selection, "Selected in view: ARC, control point 2");
        assert_eq!(
            linked.path,
            "RTPLAN \u{203A} Beam Sequence [1] \u{203A} Control Point Sequence [2]"
        );
        let tags: Vec<String> = window
            .get_graphics_linked_rows()
            .iter()
            .map(|row| row.tag.to_string())
            .collect();
        assert_eq!(tags, ["(300A,0112)", "(300A,0134)"]);
        assert_eq!(
            session
                .graphics()
                .linked_target(&session.workspace())
                .map(|(file, _)| file),
            Some(plan)
        );

        // At the last control point, Next does nothing.
        window.invoke_graphics_control_point_step(true);
        assert_eq!(session.graphics().beam_layers().selection(), Some(second));
        // Back to the first, and no further.
        window.invoke_graphics_control_point_step(false);
        window.invoke_graphics_control_point_step(false);
        assert_eq!(
            session.graphics().beam_layers().selection(),
            Some(BeamSelection::default())
        );
        assert_eq!(stepper().label, "Control point 1 / 2");
        assert_eq!(
            selected_tag_row(window).map(|(_, item)| item),
            Some("Item 1 of (300A,0111)".to_owned())
        );
        assert!(
            session.workspace().pending().is_empty(),
            "stepping writes no tag"
        );
    }

    // A control point selected in the tag tree moves the stepper to it.
    #[test]
    fn a_control_point_selected_in_the_tag_tree_moves_the_stepper() {
        let (_dir, session, corpus, plan) = arc_session("graphics-stepping-tree");
        let window = session.window();
        session.select_tag_row(plan, &corpus[0].points[1].path);
        let stepper = window.get_graphics_control_point();
        assert_eq!(stepper.label, "Control point 2 / 2");
        assert!(stepper.enabled && stepper.can_previous && !stepper.can_next);
        assert_eq!(
            window.get_graphics_linked().selection,
            "Selected in view: ARC, control point 2"
        );
        // The beam's own item: its first control point.
        session.select_tag_row(plan, &corpus[0].path);
        assert_eq!(
            window.get_graphics_control_point().label,
            "Control point 1 / 2"
        );
    }

    // The Linked tags panel lists the selection made last of a structure
    // and a beam, or whichever is selected.
    #[test]
    fn the_linked_tags_panel_lists_what_was_selected_last() {
        let (_dir, session, corpus, plan) = arc_session("graphics-stepping-focus");
        let set = files_of(&session, "RTSTRUCT")[0];
        let ptv_row = links_of(&session, set).row_of(&ptv()).unwrap();
        assert_eq!(session.graphics().panel_focus(), None);
        session.select_tag_row(plan, &corpus[0].points[1].path);
        assert_eq!(session.graphics().panel_focus(), Some(PanelFocus::Beam));
        // A structure selected after: it is listed; the beam stays selected.
        session.select_tag_row(set, &ptv_row);
        assert_eq!(session.graphics().panel_focus(), Some(PanelFocus::Overlay));
        assert!(session.graphics().beam_layers().selection().is_some());
        assert_eq!(
            session.window().get_graphics_linked().selection,
            "Selected in view: PTV"
        );
        // Stepping puts the beam back in the panel.
        session.window().invoke_graphics_control_point_step(false);
        assert_eq!(session.graphics().panel_focus(), Some(PanelFocus::Beam));
        assert_eq!(
            session.window().get_graphics_linked().selection,
            "Selected in view: ARC, control point 1"
        );
        // With the beam selected and nothing else, the beam; with neither,
        // nothing.
        let mut state = session.graphics_mut();
        state.select(None);
        assert_eq!(state.panel_focus(), Some(PanelFocus::Beam));
        assert!(state.select(Some(ptv())));
        assert_eq!(state.panel_focus(), Some(PanelFocus::Overlay));
        state.select_beam(Some(BeamSelection::default()));
        assert_eq!(state.panel_focus(), Some(PanelFocus::Beam));
        state.select_beam(None);
        assert_eq!(state.panel_focus(), Some(PanelFocus::Overlay));
        state.select(None);
        assert_eq!(state.panel_focus(), None);
        assert_eq!(state.selected_beam_row(), None);
    }

    // The selected beam's row is its control point's item, as the model's
    // rule gives it.
    #[test]
    fn the_selected_beam_row_is_its_control_points_item() {
        let (_dir, session, corpus, plan) = arc_session("graphics-stepping-row");
        let selection = BeamSelection {
            beam: 0,
            control_point: 1,
        };
        session.graphics_mut().select_beam(Some(selection));
        let state = session.graphics();
        assert_eq!(
            state.selected_beam_row(),
            Some((plan, beam_row(state.beams(), selection).unwrap()))
        );
        assert_eq!(
            state.selected_beam_row().unwrap().1,
            corpus[0].points[1].path
        );
    }

    // A plan of another frame: nothing can be selected, so the stepper is
    // disabled; on the series' frame it steps.
    #[test]
    fn a_plan_of_another_frame_disables_the_stepper() {
        let mut plan = PlanShown {
            file: FileId(2),
            frame: "9.9".to_owned(),
            beams: vec![made_beam("ARC", &[0.0, 90.0, 180.0], [0.0; 3], None)],
            series: None,
        };
        let mut state = GraphicsState::new();
        state.set_check(frame_check(Some("1.2.3"), None, None, Some(&plan)), false);
        state.set_plan(Some(plan.clone()));
        state.select_beam(Some(BeamSelection::default()));
        assert_eq!(state.stepper(), Stepper::default());
        assert!(!state.control_point_stepper().enabled);
        assert!(!state.step_control_point(Direction::Next));
        plan.frame = "1.2.3".to_owned();
        state.set_check(frame_check(Some("1.2.3"), None, None, Some(&plan)), false);
        state.set_plan(Some(plan));
        state.select_beam(Some(BeamSelection::default()));
        let stepper = state.control_point_stepper();
        assert!(stepper.enabled && stepper.can_next && !stepper.can_previous);
        assert_eq!(stepper.label, "Control point 1 / 3");
        assert!(state.step_control_point(Direction::Next));
        assert_eq!(state.drawn_beams()[0].control_point, 1);
    }

    // Story 845: at the minimum window, 1024 x 700, the Plan section is
    // under the fold of the Layers panel. Selecting a beam brings its
    // control-point stepper into view with no scrolling; stepping, and
    // choosing the beam again, leave the panel where it is.
    #[test]
    fn selecting_a_beam_brings_its_stepper_into_view() {
        let (_dir, session, _, _) = arc_session("graphics-stepper-in-view");
        let window = session.window();
        let size = window.window().size().to_logical(1.0);
        assert_eq!((size.width, size.height), (1024.0, 700.0));
        let rect = |label: &str| {
            let element = find(window, label);
            let (at, size) = (element.absolute_position(), element.size());
            (at.y, at.y + size.height)
        };
        let shown = |label: &str| {
            let (panel, part) = (rect("Layers"), rect(label));
            part.0 >= panel.0 - 0.5 && part.1 <= panel.1 + 0.5
        };
        // Under the fold, where the panel clips it, it is not shown at all.
        assert!(
            !crate::test_support::exists(window, "Control point"),
            "the stepper starts under the fold"
        );
        window.invoke_graphics_beam_chosen(0);
        for part in [
            "Control point",
            "Previous control point",
            "Next control point",
            "Control point 1 / 2",
        ] {
            assert!(
                shown(part),
                "{part} is in view: {:?} in {:?}",
                rect(part),
                rect("Layers")
            );
        }
        // It takes a click where it is, and stays there.
        let before = rect("Next control point");
        find(window, "Next control point")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(
            window.get_graphics_control_point().label,
            "Control point 2 / 2"
        );
        assert_eq!(
            rect("Next control point"),
            before,
            "stepping scrolls nothing"
        );
        assert!(shown("Control point 2 / 2"));
    }

    // Story 845: the corpus plan has no Patient Setup Sequence, so its
    // beams take the Patient Position of the plan's CT; a CT that gives
    // none, as the corpus CT, leaves them drawn head first supine, which
    // the Plan section says.
    #[test]
    fn a_plan_with_no_setup_takes_its_cts_position_or_says_it_assumes_hfs() {
        use sigiledit_model::graphics::beam_geometry::{
            BeamPosition, POSITION_ASSUMED_NOTE, PositionSource,
        };
        let (_dir, session) = contour_session("graphics-patient-position");
        let window = session.window();
        let at = crosshair_point(&session);
        let positions = || -> Vec<BeamPosition> {
            session
                .graphics()
                .beams()
                .iter()
                .map(|beam| beam.position)
                .collect()
        };
        let all = |position, source| {
            let positions = positions();
            assert!(!positions.is_empty(), "the corpus plan's beams");
            assert!(
                positions
                    .iter()
                    .all(|own| *own == BeamPosition { position, source }),
                "{positions:?}"
            );
        };
        // Neither the plan nor the CT gives one.
        all(PatientPosition::Hfs, PositionSource::Assumed);
        // The CT's own position, once it has one, whatever it is.
        let ct = files_of(&session, "CT-Sim");
        let position = sigiledit_model::ElementPath::top(0x0018_5100);
        let edits = ct
            .iter()
            .map(|&file| sigiledit_model::Edit::InsertElement {
                file,
                path: position.clone(),
                element: sigiledit_dicom::Element {
                    tag: 0x0018_5100,
                    vr: sigiledit_dicom::Vr(*b"CS"),
                    form: sigiledit_dicom::HeaderForm::Explicit16,
                    length: sigiledit_dicom::Length::Defined(4),
                    value: sigiledit_dicom::Value::Bytes(b"FFP ".to_vec()),
                    private_creator: None,
                    offset: 0,
                },
            })
            .collect();
        session
            .apply(
                sigiledit_model::CommandKind::AddElement,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
        all(PatientPosition::Ffp, PositionSource::Series);
        assert_eq!(window.get_graphics_layers_3d().plan_note, "");
        // One that is not drawn counts as none: HFS, assumed. A beam with
        // a geometry is drawn so, and the Plan section says it.
        set_value(&session, &ct, &position, "HFDR");
        all(PatientPosition::Hfs, PositionSource::Assumed);
        let mut beam = made_beam("G0", &[0.0], at, None);
        beam.position = BeamPosition::default();
        show_made_plan(&session, vec![beam]);
        assert_eq!(
            window.get_graphics_layers_3d().plan_note,
            POSITION_ASSUMED_NOTE
        );
        scroll_layers_down(window);
        find(window, POSITION_ASSUMED_NOTE);
        // With its position known, nothing is said.
        show_made_plan(&session, vec![made_beam("G0", &[0.0], at, None)]);
        assert_eq!(window.get_graphics_layers_3d().plan_note, "");
    }

    // The owner's decision on PR 447: the beam's-eye view opens on the
    // plan's CT, the series its structure set was drawn on, before any
    // other series of the plan's frame.
    #[test]
    fn the_plans_ct_is_chosen_before_another_series_of_its_frame() {
        // Its place in the select, same frame, the plan's CT.
        assert_eq!(
            series_for_plan(&[(0, true, false), (1, false, false), (2, true, true)]),
            Some(2),
            "the plan's CT"
        );
        assert_eq!(
            series_for_plan(&[(0, false, false), (1, true, false), (2, true, false)]),
            Some(1),
            "else the first of its frame"
        );
        assert_eq!(
            series_for_plan(&[(3, false, false), (4, false, false)]),
            Some(3),
            "else the first"
        );
        assert_eq!(series_for_plan(&[]), None);
    }

    // The owner's decision on PR 447: the DRR is cast through the series
    // the Graphics tab shows, and says so when that is not the plan's CT:
    // another series while the CT is open, or any while it is not.
    #[test]
    fn the_drr_names_a_series_that_is_not_the_plans_ct() {
        use sigiledit_model::graphics::drr::{CT_NOT_OPEN_NOTE, OTHER_SERIES_NOTE};
        let (_dir, session) = contour_session("graphics-drr-series");
        let window = session.window();
        let chosen = session.graphics().chosen().cloned().expect("the CT");
        assert_eq!(
            session.graphics().plan_series(),
            Some(chosen.series_uid.as_str()),
            "the plan's CT is the corpus CT"
        );
        assert_eq!(session.graphics().drr_series_note(), None);
        // Another series, the plan's CT still open.
        let tree = sigiledit_model::tree::build(&session.workspace());
        let other = image_series(&tree)
            .iter()
            .position(|(key, _)| *key != chosen)
            .expect("a CBCT");
        window.invoke_graphics_choose_series(other as i32);
        assert_ne!(session.graphics().chosen(), Some(&chosen));
        assert_eq!(
            session.graphics().drr_series_note(),
            Some(OTHER_SERIES_NOTE)
        );
        // The structure set names a series that is not open.
        window.invoke_graphics_choose_series(series_of(&session, "CT"));
        let set = files_of(&session, "RTSTRUCT");
        let step = |sequence| sigiledit_model::PathStep { sequence, item: 0 };
        set_value(
            &session,
            &set,
            &sigiledit_model::ElementPath::nested(
                vec![step(0x3006_0010), step(0x3006_0012), step(0x3006_0014)],
                0x0020_000E,
            ),
            "1.2.826.0.1.3680043.2.1125.77",
        );
        assert_eq!(
            session.graphics().plan_series(),
            Some("1.2.826.0.1.3680043.2.1125.77")
        );
        assert_eq!(session.graphics().drr_series_note(), Some(CT_NOT_OPEN_NOTE));
    }

    // PR 447's review: a redraw of the views with nothing of the 3D view's
    // changed leaves its picture, and the Layers panel's model of levels,
    // as they are; a change to anything it draws from draws it again.
    #[test]
    fn the_3d_view_draws_again_only_when_what_it_shows_changes() {
        let (_dir, session) = contour_session("graphics-3d-redraw");
        let window = session.window();
        let at = crosshair_point(&session);
        show_made_plan(&session, vec![made_beam("G0", &[0.0, 90.0], at, None)]);
        let draws = || session.graphics().draws_3d();
        let drawn = draws();
        assert!(drawn > 0, "the 3D view is drawn");
        let levels = window.get_graphics_layers_3d().levels;
        // The 2D views again, twice: nothing of the 3D view's changed.
        draw_views(session.graphics_cell(), window);
        draw_views(session.graphics_cell(), window);
        assert_eq!(draws(), drawn, "not drawn again");
        assert!(
            window.get_graphics_layers_3d().levels == levels,
            "the same model of levels, not one made anew"
        );
        assert!(window.get_graphics_three_d().shown);
        // Each thing it draws from draws it again, once: the beams, ...
        window.invoke_graphics_beams_toggled();
        assert_eq!(draws(), drawn + 1, "the beams were hidden");
        // ... a structure, ...
        window.invoke_graphics_structure_toggled(0);
        assert_eq!(draws(), drawn + 2, "a structure was hidden");
        // ... the slice shown, ...
        let slice = session.graphics().native().unwrap().viewer.slice;
        let page_down = SharedString::from(slint::platform::Key::PageDown).to_string();
        key(window, NATIVE as i32, &page_down);
        assert_ne!(session.graphics().native().unwrap().viewer.slice, slice);
        assert_eq!(draws(), drawn + 3, "another slice");
        // ... and the camera, turned a step.
        three_d::three_d_command(session.graphics_cell(), window, 6);
        assert_eq!(draws(), drawn + 4, "the camera turned");
        let after = draws();
        draw_views(session.graphics_cell(), window);
        assert_eq!(draws(), after, "and then not again");
    }

    // PR 447's review: the volume's grid, a copy of the series on a
    // regular grid, is what a renderer draws the slab and the DRR from.
    // With no renderer, as here, it is not made.
    #[test]
    fn the_volume_grid_is_not_made_without_a_renderer() {
        let (_dir, session) = contour_session("graphics-3d-no-grid");
        assert!(session.graphics_adapter().is_none(), "no renderer here");
        assert!(session.graphics().draws_3d() > 0, "the 3D view is drawn");
        assert!(session.graphics().layers_3d().volume, "its volume is on");
        assert!(!session.graphics().has_volume_grid());
        assert!(three_d::shown_grid(&mut session.graphics_mut()).is_none());
        assert!(!session.graphics().has_volume_grid(), "nor for the DRR");
    }

    // The stepper's buttons and label share one row inside the Layers
    // panel at the minimum window, in both themes, and take a plain click.
    #[test]
    fn the_stepper_fits_one_row_of_the_layers_panel() {
        let (_dir, session, _, _) = arc_session("graphics-stepping-layout");
        let window = session.window();
        window.invoke_graphics_beam_chosen(0);
        let rect = |element: &i_slint_backend_testing::ElementHandle| {
            let (at, size) = (element.absolute_position(), element.size());
            (at.x, at.y, at.x + size.width, at.y + size.height)
        };
        // The Plan section is under the fold of the Layers panel at the
        // minimum window: the panel scrolls to it.
        scroll_layers_down(window);
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let layers = rect(&find(window, "Layers"));
            let previous = rect(&find(window, "Previous control point"));
            let next = rect(&find(window, "Next control point"));
            let label = rect(&find(window, "Control point 1 / 2"));
            for part in [previous, next, label] {
                assert!(
                    part.0 >= layers.0 - 0.5 && part.2 <= layers.2 + 0.5,
                    "inside the panel, dark {dark}: {part:?} in {layers:?}"
                );
            }
            assert!(previous.2 <= next.0 && next.2 <= label.0, "in order");
            assert!(previous.3 <= layers.3 + 0.5, "scrolled into view");
            let middle = |r: (f32, f32, f32, f32)| (r.1 + r.3) / 2.0;
            assert!((middle(previous) - middle(label)).abs() < 2.0, "one row");
            assert!((middle(next) - middle(label)).abs() < 2.0, "one row");
            assert!(
                label.3 - label.1 <= previous.3 - previous.1 + 0.5,
                "the label does not wrap"
            );
            find(window, "Jaws \u{2014}");
        }
        window.global::<Tokens>().set_dark(false);
        find(window, "Next control point")
            .mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(
            window.get_graphics_control_point().label,
            "Control point 2 / 2"
        );
    }

    // SE-75: oblique reformats and *Snap to beam*.

    use sigiledit_model::graphics::oblique::{beam_axis, plane_contains_axis};

    /// The beam axis of `session`'s plan beam `index` at its first control
    /// point, and its isocentre.
    fn axis_of(session: &crate::Session, index: usize) -> (Vec3, Vec3) {
        let state = session.graphics();
        let geometry = state.beams()[index].points[0].geometry.unwrap();
        (geometry.axis, geometry.isocentre)
    }

    /// Presses the key of `key` in view `view` with Ctrl, and Shift when
    /// `shift`; gives whether the view took it.
    fn control_key(window: &AppWindow, view: i32, key: slint::platform::Key, shift: bool) -> bool {
        window.invoke_graphics_view_key(view, SharedString::from(key), shift, true, false, false)
    }

    // With no beam selected, no plan of the series' frame, or a beam that
    // cannot be snapped to, *Snap to beam* is disabled and says why.
    #[test]
    fn snap_to_beam_is_disabled_with_its_reason() {
        let (_dir, session) = contour_session("graphics-snap-disabled");
        let window = session.window();
        let tooltip = || window.get_graphics_snap_tooltip().to_string();
        assert!(window.get_graphics_oblique_enabled());
        // The corpus plan, on the CT's frame: no beam selected.
        assert!(!window.get_graphics_snap_enabled());
        assert_eq!(tooltip(), SNAP_NO_BEAM);
        // Its beams have no couch angle or isocentre.
        window.invoke_graphics_beam_chosen(0);
        assert!(!window.get_graphics_snap_enabled());
        assert_eq!(tooltip(), SNAP_NO_GEOMETRY);
        // A gantry-40° beam with its isocentre in the CT: ready.
        let at = crosshair_point(&session);
        show_made_plan(
            &session,
            vec![
                made_beam("G40", &[40.0], at, None),
                made_beam("FAR", &[40.0], [500.0, 0.0, 0.0], None),
            ],
        );
        // Beam 0 is still the one selected.
        assert_eq!(
            session.graphics().beam_layers().selection().map(|s| s.beam),
            Some(0)
        );
        assert!(window.get_graphics_snap_enabled());
        assert_eq!(tooltip(), SNAP_TOOLTIP);
        // One whose isocentre is outside the series.
        window.invoke_graphics_beam_chosen(1);
        assert!(!window.get_graphics_snap_enabled());
        assert_eq!(tooltip(), SNAP_OUTSIDE);
        assert!(session.graphics_mut().snap_to_beam().is_empty());
        assert_eq!(session.graphics().native().unwrap().viewer.oblique(), None);
        // A CT given another frame of reference: no plan to snap to, said
        // before the selection, which the mismatch clears.
        let ct = files_of(&session, "CT-Sim");
        set_value(
            &session,
            &ct,
            &sigiledit_model::ElementPath::top(0x0020_0052),
            "1.2.826.0.1.3680043.2.1125.9",
        );
        assert!(!window.get_graphics_snap_enabled());
        assert_eq!(tooltip(), SNAP_NO_PLAN);
        // With no series loaded: nothing to tilt.
        assert_eq!(
            GraphicsState::new().snap_state(),
            SnapState::Disabled(SNAP_NO_STACK)
        );
    }

    // Story 845: Snap puts the plane through the isocentre exactly. An
    // isocentre at the stack's last voxel centre snaps, and the crosshair
    // is on it; one a quarter voxel further out, where the crosshair cannot
    // go, is not snapped to, as the plane would miss it.
    #[test]
    fn snap_to_beam_at_the_stacks_edge_is_exact_or_disabled() {
        let (_dir, session) = contour_session("graphics-snap-edge");
        let window = session.window();
        let (edge, outside) = {
            let state = session.graphics();
            let stack = state.native().unwrap().viewer.stack().unwrap();
            let along = stack.row_direction;
            let far = sigiledit_model::graphics::volume::add_scaled(
                crosshair_point(&session),
                along,
                1e6,
            );
            let edge = stack.clamp(far);
            // Between columns, along the row direction.
            (
                edge,
                sigiledit_model::graphics::volume::add_scaled(
                    edge,
                    along,
                    stack.pixel_spacing[1] / 4.0,
                ),
            )
        };
        show_made_plan(
            &session,
            vec![
                made_beam("EDGE", &[40.0], edge, None),
                made_beam("OUT", &[40.0], outside, None),
            ],
        );
        window.invoke_graphics_view_focused(1);
        window.invoke_graphics_beam_chosen(1);
        assert_eq!(
            session.graphics().snap_state(),
            SnapState::Disabled(SNAP_OUTSIDE)
        );
        assert!(!window.get_graphics_snap_enabled());
        assert_eq!(window.get_graphics_snap_tooltip(), SNAP_OUTSIDE);
        window.invoke_graphics_snap_to_beam();
        assert_eq!(session.graphics().native().unwrap().viewer.oblique(), None);

        window.invoke_graphics_beam_chosen(0);
        assert_eq!(session.graphics().snap_state(), SnapState::Ready);
        window.invoke_graphics_snap_to_beam();
        let (axis, isocentre) = axis_of(&session, 0);
        assert_eq!(isocentre, edge);
        let state = session.graphics();
        let viewer = &state.native().unwrap().viewer;
        assert_eq!(viewer.oblique_view(), Some(1));
        let at = viewer.crosshair().unwrap().point;
        assert!(
            (0..3).all(|i| (at[i] - edge[i]).abs() < 1e-9),
            "the crosshair is on the isocentre: {at:?} vs {edge:?}"
        );
        let plane = viewer.frame(1).unwrap();
        assert!(plane_contains_axis(&plane, isocentre, axis, 1e-6));
    }

    // One click on *Snap to beam* makes the active view's plane contain the
    // selected beam's central axis, through its isocentre; nothing is
    // edited.
    #[test]
    fn snap_to_beam_puts_the_beams_axis_in_the_active_view() {
        let (_dir, session) = contour_session("graphics-snap");
        let window = session.window();
        let at = crosshair_point(&session);
        show_made_plan(&session, vec![made_beam("G40", &[40.0], at, None)]);
        window.invoke_graphics_beam_chosen(0);
        let (axis, isocentre) = axis_of(&session, 0);
        let g40 = beam_axis(sigiledit_model::graphics::beam_geometry::Angles {
            gantry: 40.0,
            collimator: 0.0,
            couch: 0.0,
        });
        assert!((0..3).all(|i| (axis[i] - g40[i]).abs() < 1e-9));
        for view in 0..VIEWS {
            window.invoke_graphics_view_focused(view as i32);
            let before = session
                .graphics()
                .native()
                .unwrap()
                .viewer
                .frame(view)
                .unwrap();
            // A beam at couch 0 lies in the axial plane already; not in
            // the coronal or sagittal.
            assert_eq!(
                plane_contains_axis(&before, isocentre, axis, 1e-3),
                view == NATIVE,
                "view {view}"
            );
            window.invoke_graphics_snap_to_beam();
            let state = session.graphics();
            let viewer = &state.native().unwrap().viewer;
            assert_eq!(viewer.oblique_view(), Some(view));
            let plane = viewer.frame(view).unwrap();
            assert!(
                plane_contains_axis(&plane, isocentre, axis, 1e-6),
                "view {view}"
            );
            assert_eq!(viewer.crosshair().unwrap().point, isocentre);
            drop(state);
            assert_eq!(window.get_graphics_oblique_view(), view as i32);
            assert!(window.get_graphics_oblique());
        }
        // The Sagittal view, snapped: its title and readout say so, and its
        // slider follows the plane.
        assert_eq!(
            window.get_graphics_sagittal_title(),
            "Sagittal \u{00B7} oblique"
        );
        assert!(
            window.get_graphics_sagittal_position().starts_with("d "),
            "{}",
            window.get_graphics_sagittal_position()
        );
        assert!(window.get_graphics_oblique_slice_count() > 1);
        // Turned off: the orthogonal plane again.
        window.invoke_graphics_oblique_toggled();
        assert_eq!(window.get_graphics_oblique_view(), -1);
        let state = session.graphics();
        let viewer = &state.native().unwrap().viewer;
        assert_eq!(viewer.frame(2), viewer.orthogonal_frame(2));
        drop(state);
        assert_eq!(window.get_graphics_sagittal_title(), "Sagittal");
        assert!(session.workspace().pending().is_empty(), "nothing edited");
    }

    // *Oblique (active view)*: the active view tilts by its handles, keys,
    // fields and slider; the others stay orthogonal; R resets it.
    #[test]
    fn the_oblique_toggle_tilts_the_active_view_by_handle_key_and_field() {
        use slint::platform::Key;
        let (_dir, session) = contour_session("graphics-oblique");
        let window = session.window();
        let tilt = || {
            session
                .graphics()
                .native()
                .unwrap()
                .viewer
                .oblique()
                .map(|(_, tilt)| tilt)
        };
        assert!(!window.get_graphics_oblique());
        assert!(
            !control_key(window, 0, Key::UpArrow, false),
            "not oblique: not taken"
        );
        window.invoke_graphics_view_focused(0);
        window.invoke_graphics_oblique_toggled();
        assert!(window.get_graphics_oblique());
        assert_eq!(window.get_graphics_oblique_view(), 0);
        assert_eq!(window.get_graphics_native_title(), "Axial \u{00B7} oblique");
        assert!(
            window
                .get_graphics_position_text()
                .ends_with("H 0.0° V 0.0°")
        );
        let orthogonal = session
            .graphics()
            .native()
            .unwrap()
            .viewer
            .orthogonal_frame(1);
        // Ctrl + ↑ tilts the oblique view 1°, Shift 5°; another view does
        // not take it.
        assert!(control_key(window, 0, Key::UpArrow, false));
        assert!(control_key(window, 0, Key::RightArrow, true));
        assert_eq!(tilt(), Some(Tilt::new(1.0, 5.0)));
        assert_eq!(window.get_graphics_tilt_right(), "1.0");
        assert_eq!(window.get_graphics_tilt_down(), "5.0");
        assert!(
            window
                .get_graphics_position_text()
                .ends_with("H 1.0° V 5.0°")
        );
        assert!(!control_key(window, 1, Key::UpArrow, false));
        assert_eq!(
            session.graphics().native().unwrap().viewer.frame(1),
            orthogonal
        );
        // The fields set it, with either minus; text that is no angle does
        // nothing.
        window.invoke_graphics_tilt_set(0, "\u{2212}12.5".into());
        window.invoke_graphics_tilt_set(1, "abc".into());
        assert_eq!(tilt(), Some(Tilt::new(-12.5, 5.0)));
        assert_eq!(window.get_graphics_tilt_right(), "\u{2212}12.5");
        // A drag on the horizontal line's handle, a quarter turn clockwise
        // round the centre, by mouse: about the vertical axis.
        let (handles, centre) = {
            let state = session.graphics();
            let viewer = &state.native().unwrap().viewer;
            (
                viewer.tilt_handles(0).unwrap(),
                viewer.crosshair_on_screen(0).unwrap(),
            )
        };
        let (axis, handle) = handles[0];
        assert_eq!(axis, Axis::Horizontal);
        let arm = handle.x - centre.x;
        let image = window.get_graphics_native_image();
        let pointer = |kind: i32, at: Point| {
            window.invoke_graphics_view_pointer(
                0, kind, 0, at.x, at.y, false, false, false, false, false,
            );
        };
        pointer(0, handle);
        pointer(2, Point::new(centre.x + arm, centre.y + arm.abs()));
        pointer(1, Point::new(centre.x + arm, centre.y + arm.abs()));
        let turned = tilt().unwrap();
        assert!(
            (turned.about_down.abs() - 50.0).abs() < 1e-3,
            "5° + 45°: {turned:?}"
        );
        assert_eq!(turned.about_right, -12.5);
        if image.size().width > 0 {
            assert!(
                window.get_graphics_native_image() != image,
                "redrawn at the new angle"
            );
        }
        // Its handles are drawn in the crosshair's colour.
        let rings = session
            .graphics_lines()
            .into_iter()
            .filter(|line| line.view == 0 && line.colour == HANDLE_RING)
            .count();
        assert_eq!(rings, 2);
        // The slider moves the plane along its normal.
        let position = window.get_graphics_position_text();
        window.invoke_graphics_oblique_slice_moved(0);
        assert_ne!(window.get_graphics_position_text(), position);
        // R puts it back level.
        assert!(key(window, 0, "r"));
        assert_eq!(tilt(), Some(Tilt::default()));
        assert!(!key(window, 1, "R"), "not in another view");
        // Off: the Axial view shows its native slice again.
        window.invoke_graphics_oblique_toggled();
        assert!(!window.get_graphics_oblique());
        assert_eq!(window.get_graphics_native_title(), "Axial");
        assert!(session.workspace().pending().is_empty(), "nothing edited");
    }

    #[test]
    fn angles_read_with_either_minus_and_an_optional_degree_sign() {
        assert_eq!(parse_angle("12.5"), Some(12.5));
        assert_eq!(parse_angle(" \u{2212}30° "), Some(-30.0));
        assert_eq!(parse_angle("-7"), Some(-7.0));
        assert_eq!(parse_angle(""), None);
        assert_eq!(parse_angle("NaN"), None);
        assert_eq!(parse_angle("north"), None);
        assert_eq!(angle_text(-12.5), "\u{2212}12.5");
        assert_eq!(angle_text(-0.01), "0.0");
    }

    // The toggle, *Snap to beam* and the angle fields fit the header at the
    // minimum window, in both themes, clear of each other.
    #[test]
    fn the_oblique_controls_fit_the_header_in_both_themes_at_the_minimum_window() {
        let (_dir, session) = contour_session("graphics-oblique-layout");
        let window = session.window();
        window.invoke_graphics_oblique_toggled();
        let rect = |element: &i_slint_backend_testing::ElementHandle| {
            let (at, size) = (element.absolute_position(), element.size());
            (at.x, at.y, at.x + size.width, at.y + size.height)
        };
        let width = window
            .window()
            .size()
            .to_logical(window.window().scale_factor())
            .width;
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            let shown: Vec<_> = [
                "Window/level",
                "Oblique (active view)",
                "Snap to beam",
                "Tilt about the horizontal axis, degrees",
                "Tilt about the vertical axis, degrees",
            ]
            .map(|label| (label, rect(&find(window, label))))
            .to_vec();
            for pair in shown.windows(2) {
                let ((a, first), (b, second)) = (pair[0], pair[1]);
                assert!(first.2 <= second.0, "{a} before {b}, dark {dark}");
                assert!(second.1 < 120.0, "{b} in the header");
            }
            let (label, last) = shown[shown.len() - 1];
            assert!(last.2 <= width, "{label} within the window, dark {dark}");
            let toggle = find(window, "Oblique (active view)");
            assert_eq!(toggle.accessible_checked(), Some(true));
            assert_eq!(
                toggle.accessible_description().unwrap_or_default(),
                "Tilt the active 2D view to any angle"
            );
            assert_eq!(
                find(window, "Snap to beam")
                    .accessible_description()
                    .unwrap_or_default(),
                SNAP_NO_BEAM
            );
        }
        window.global::<Tokens>().set_dark(false);
    }
}
