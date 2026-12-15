// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The beam's-eye view's DRR background (requirement 11.13, SE-79): a
//! simulated X-ray ray-cast on the GPU through the CT the plan is shown on,
//! from the beam's source at the plan's Source-Axis Distance, laid under the
//! beam's-eye view's picture ([`super::bev`]).
//!
//! It is one layer behind one switch, *Show DRR background*, and one call
//! from the beam's-eye view ([`prepare`], then [`draw`]): with it off, or
//! when it cannot run, the beam's-eye view draws exactly as without it.
//!
//! - Its rays and grey are the model's pure rules
//!   (`sigiledit_model::graphics::drr`), for the beam and control point the
//!   beam's-eye view draws, so a gantry, collimator, couch or control-point
//!   change, a pending edit's among them, draws it again.
//! - It reads the 3D view's grid and texture ([`super::three_d::shown_grid`]
//!   and [`super::three_d::volume_texture`]), so a series is uploaded once
//!   for both, whichever asks first.
//! - It is drawn at the viewport's size in physical pixels, at most
//!   [`sigiledit_model::graphics::drr::DRR_MAX_SIDE`] a side, which the
//!   viewport scales.
//! - The last image is kept with what it was drawn for, so a redraw with
//!   nothing changed (a pending note, the legend) reuses it; only a real
//!   render counts towards the header's *DRR 14 fps*
//!   ([`sigiledit_model::graphics::drr::RateMeter`]), which falls back to
//!   *DRR – fps* a second after the last render.
//! - When it cannot run, *Show DRR background* is disabled with the reason
//!   ([`Unavailable`]). The renderer starts when it is first turned on, if
//!   the Graphics tab has not started it yet. A render the device failed
//!   says so in the same place ([`Unavailable::RenderFailed`]), the
//!   checkbox still enabled: it is not tried again for the same picture,
//!   and another beam, control point or setting renders afresh.
//! - It is cast through the Graphics tab's series. The beam's-eye view
//!   opens on the plan's CT when it is open (the session chooses it); when
//!   the Graphics tab is on another series, or the plan's CT is not open,
//!   the side panel says so under the checkbox
//!   ([`sigiledit_model::graphics::drr::series_note`]).
//!
//! In the web build the render is a future: one draw holds the renderer at
//! a time, as for the other views, and a draw asked for meanwhile draws
//! when it ends.
//!
//! Everything is in memory: nothing here edits a tag or writes a file, and
//! nothing goes over the network.

use std::cell::RefCell;
use std::rc::Rc;

use sigiledit_model::graphics::bev::Fit;
use sigiledit_model::graphics::drr::{
    DrrSettings, IDLE_RATE_TEXT, Preset, RateMeter, Unavailable, drr_rays, drr_size, hu_text,
    series_note,
};
use sigiledit_model::graphics::scene3d::volume_grid::VolumeGrid;
use sigiledit_model::graphics::series::Modality;
use sigiledit_model::graphics::volume::dot;
use sigiledit_render::{DrrParams, RgbaImage};
use slint::ComponentHandle;

use super::three_d::GridKey;
use super::{GraphicsState, PixelState, slint_image};
use crate::ui::{AppWindow, BevView};

/// What a DRR image was drawn for: its grid, its rays and settings, and its
/// size.
type DrrKey = (GridKey, DrrParams, u32, u32);

/// How long after the last render the header's rate is worked out again,
/// so it falls back to *DRR – fps* once redraws stop: a little over the
/// meter's second.
const RATE_REFRESH_MS: u64 = 1100;

/// The DRR's state: the side panel's settings, the redraw rate, and the
/// last image.
#[derive(Default)]
pub struct DrrState {
    /// The side panel's controls.
    settings: DrrSettings,
    /// Why the HU fields' last text was not taken; empty when it was.
    range_error: String,
    /// The redraws, for the header.
    meter: RateMeter,
    /// The last image drawn, and what for.
    last: Option<(DrrKey, RgbaImage)>,
    /// What a render failed for: not tried again.
    failed: Option<DrrKey>,
    /// Times it was rendered: not a reuse of the last image.
    renders: u64,
    /// Works the header's rate out again after the last render.
    rate_timer: slint::Timer,
}

/// A DRR to draw: its grid and its key, its rays, and its size.
pub(super) struct DrrRequest {
    key: GridKey,
    grid: Rc<VolumeGrid>,
    params: DrrParams,
    width: u32,
    height: u32,
}

impl DrrRequest {
    fn key(&self) -> DrrKey {
        (self.key, self.params, self.width, self.height)
    }
}

/// What the DRR layer draws now.
pub(super) enum Layer {
    /// *Show DRR background* is off, or on before a renderer has started.
    Off,
    /// It is on, but cannot run.
    Unavailable(Unavailable),
    /// It is on: this.
    Draw(DrrRequest),
}

impl GraphicsState {
    /// The DRR's settings.
    pub fn drr_settings(&self) -> &DrrSettings {
        &self.drr.settings
    }

    /// Times the DRR was rendered, a reuse of the last image not counted.
    pub fn drr_renders(&self) -> u64 {
        self.drr.renders
    }

    /// The header's rate at the clock's time now: *DRR 14 fps*, or *DRR –
    /// fps* with no rate, the DRR off or unavailable.
    fn drr_rate_text(&self) -> String {
        if !self.drr.settings.show {
            return IDLE_RATE_TEXT.to_owned();
        }
        self.drr.meter.text((self.clock)() / 1000.0)
    }

    /// Why the DRR cannot run now, if it cannot; `None` when it can, or may
    /// once the renderer has started.
    fn drr_unavailable(&self) -> Option<Unavailable> {
        if let Err(reason) = self.bev_target() {
            return Some(reason);
        }
        if self.adapter_missing {
            return Some(Unavailable::NoAdapter);
        }
        match &self.pixels {
            PixelState::Loaded(_) => {}
            PixelState::Failed(_) => return Some(Unavailable::NoPixels),
            PixelState::Idle | PixelState::Loading { .. } => return Some(Unavailable::Loading),
        }
        let native = self.native()?;
        if native.info.modality != Modality::Ct {
            return Some(Unavailable::NotCt);
        }
        None
    }

    /// What the DRR says of the series it is cast through, the one chosen
    /// on the Graphics tab: nothing when that is the plan's CT; else that
    /// it is another, and whether the plan's CT is open to choose
    /// ([`series_note`]). `None` with no series chosen.
    pub fn drr_series_note(&self) -> Option<&'static str> {
        let shown = self.chosen.as_ref()?;
        let plan = self.plan_series();
        let open = plan.is_some_and(|plan| {
            self.series
                .iter()
                .any(|key| key.patient == shown.patient && key.series_uid == plan)
        });
        series_note(plan, &shown.series_uid, open)
    }
}

/// The DRR `st` asks for in a beam's-eye view `size` logical pixels drawn
/// at `scale`: see [`Layer`]. Makes the volume's grid if it must, once a
/// renderer has started.
/// The DRR's pixels across and down, for a viewport of `size` logical
/// pixels at `scale` physical pixels to one: a ray is cast for each. A
/// resize step's coarse draw casts it at [`super::RESIZE_COARSE_SCALE`] of
/// them each way; the picture over it is drawn on the CPU at full size
/// (story 937).
fn picture_size(size: (f32, f32), scale: f32, coarse: bool) -> (u32, u32) {
    let scale = if coarse {
        scale * super::RESIZE_COARSE_SCALE
    } else {
        scale
    };
    (
        ((size.0 * scale).round().max(0.0)) as u32,
        ((size.1 * scale).round().max(0.0)) as u32,
    )
}

pub(super) fn prepare(st: &mut GraphicsState, size: (f32, f32), scale: f32) -> Layer {
    if !st.drr.settings.show {
        return Layer::Off;
    }
    if let Some(reason) = st.drr_unavailable() {
        return Layer::Unavailable(reason);
    }
    if !st.scene3d.renders() {
        // On, the renderer not started yet: the volume's grid, which only
        // a renderer draws from, is not made for nothing.
        return Layer::Off;
    }
    let Some((key, grid)) = super::three_d::shown_grid(st) else {
        return Layer::Unavailable(Unavailable::NoPixels);
    };
    if st.scene3d.upload_failed(key) {
        return Layer::Unavailable(Unavailable::UploadFailed);
    }
    let picture = picture_size(size, scale, st.resize_coarse);
    if picture.0 == 0 || picture.1 == 0 {
        return Layer::Off;
    }
    let Ok((beam, geometry)) = st.bev_target() else {
        return Layer::Unavailable(Unavailable::NoBeam);
    };
    let fit = Fit::for_beam(beam, f64::from(picture.0), f64::from(picture.1));
    let (width, height) = drr_size(picture.0, picture.1);
    let Some(rays) = drr_rays(geometry, &grid, &fit, width, height) else {
        return Layer::Unavailable(Unavailable::NoGeometry);
    };
    let settings = &st.drr.settings;
    // Points, and steps between them, in the grid's voxels.
    let point = |at| rays.voxel(at).map(|v| v as f32);
    let (rows, _) = rays.to_voxel;
    let step = |by| rows.map(|row| dot(row, by) as f32);
    let params = DrrParams {
        source: point(rays.source),
        base: point(rays.origin),
        across: step(rays.across),
        down: step(rays.down),
        plane: rays.plane.map(|v| v as f32),
        sad: rays.sad as f32,
        near: rays.near as f32,
        step: rays.step as f32,
        count: rays.count,
        hu_min: settings.hu_min as f32,
        hu_max: settings.hu_max as f32,
        gain: settings.gain_per_mm() as f32,
        offset: settings.offset() as f32,
    };
    Layer::Draw(DrrRequest {
        key,
        grid,
        params,
        width,
        height,
    })
}

/// The image `request` asks for, if it was drawn last, or `Some(None)` if
/// its render failed before, which is not tried again; `None` if neither.
fn cached(st: &GraphicsState, request: &DrrRequest) -> Option<Option<RgbaImage>> {
    let key = request.key();
    if st.drr.failed == Some(key) {
        return Some(None);
    }
    st.drr
        .last
        .as_ref()
        .filter(|(drawn, _)| *drawn == key)
        .map(|(_, image)| Some(image.clone()))
}

/// Keeps `drawn`, rendered for `key`, counting it for the header's rate.
fn rendered(st: &mut GraphicsState, key: DrrKey, drawn: Option<RgbaImage>) -> Option<RgbaImage> {
    match &drawn {
        Some(image) => {
            st.drr.renders += 1;
            let now = (st.clock)() / 1000.0;
            st.drr.meter.record(now);
            st.drr.last = Some((key, image.clone()));
            st.drr.failed = None;
        }
        None => st.drr.failed = Some(key),
    }
    drawn
}

/// What the DRR layer shows: its image, or why there is none.
pub(super) struct Drawn {
    /// The image to lay under the picture.
    pub(super) image: Option<RgbaImage>,
    /// Why there is none, when it cannot run or its render failed.
    pub(super) unavailable: Option<Unavailable>,
    /// Whether it was rendered now, not reused.
    pub(super) fresh: bool,
}

impl Drawn {
    /// What a render asked for gave, now (`fresh`) or kept from before:
    /// its image, or, when the device failed it, that it did.
    fn of_render(image: Option<RgbaImage>, fresh: bool) -> Drawn {
        Drawn {
            fresh: fresh && image.is_some(),
            unavailable: image.is_none().then_some(Unavailable::RenderFailed),
            image,
        }
    }
}

/// Draws `layer` on the desktop: from the last image when nothing it
/// depends on changed, else with the renderer, uploading the grid's
/// texture first if it is not there yet.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn draw(state: &Rc<RefCell<GraphicsState>>, layer: Layer) -> Drawn {
    let request = match layer {
        Layer::Off => {
            return Drawn {
                image: None,
                unavailable: None,
                fresh: false,
            };
        }
        Layer::Unavailable(reason) => {
            return Drawn {
                image: None,
                unavailable: Some(reason),
                fresh: false,
            };
        }
        Layer::Draw(request) => request,
    };
    if let Some(image) = cached(&state.borrow(), &request) {
        return Drawn::of_render(image, false);
    }
    let mut borrowed = state.borrow_mut();
    let st = &mut *borrowed;
    let Some(renderer) = st.renderer.as_ref() else {
        // Not started yet: it starts when the DRR is turned on.
        return Drawn {
            image: None,
            unavailable: None,
            fresh: false,
        };
    };
    let Ok(texture) =
        super::three_d::volume_texture(&mut st.scene3d, renderer, request.key, &request.grid)
    else {
        return Drawn {
            image: None,
            unavailable: Some(Unavailable::UploadFailed),
            fresh: false,
        };
    };
    let drawn = renderer
        .render_drr(texture, &request.params, request.width, request.height)
        .ok();
    let image = rendered(st, request.key(), drawn);
    Drawn::of_render(image, true)
}

/// [`draw`] in the web build: the last image while a render is under way,
/// of whatever size; the render, when one is needed, runs as a future holding the
/// renderer, and draws the beam's-eye view again when it ends.
#[cfg(target_arch = "wasm32")]
pub(super) fn draw(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, layer: Layer) -> Drawn {
    let request = match layer {
        Layer::Off => {
            return Drawn {
                image: None,
                unavailable: None,
                fresh: false,
            };
        }
        Layer::Unavailable(reason) => {
            return Drawn {
                image: None,
                unavailable: Some(reason),
                fresh: false,
            };
        }
        Layer::Draw(request) => request,
    };
    if let Some(image) = cached(&state.borrow(), &request) {
        return Drawn::of_render(image, false);
    }
    // The last image, until the new one is drawn: also one of another
    // size, as while the window is resized, which the view shows fitted
    // while it is of an older size (`resizing`), rather than nothing while
    // each render is under way.
    let last = state
        .borrow()
        .drr
        .last
        .as_ref()
        .map(|(_, image)| image.clone());
    // One draw at a time: one under way draws again when it ends.
    let Some(renderer) = state.borrow_mut().renderer.take() else {
        state.borrow_mut().redraw_pending = true;
        return Drawn {
            image: last,
            unavailable: None,
            fresh: false,
        };
    };
    let state = state.clone();
    let weak = window.as_weak();
    state.borrow_mut().draw_in_flight = true;
    // A resize step's coarse render is shown at its size, not asked for
    // again at full size, when it ends.
    let coarse = state.borrow().resize_coarse;
    wasm_bindgen_futures::spawn_local(async move {
        let texture = super::three_d::take_texture(&state, &renderer, request.key, &request.grid)
            .await
            .ok();
        let drawn = match &texture {
            Some((_, uploaded)) => renderer
                .render_drr_async(uploaded, &request.params, request.width, request.height)
                .await
                .ok(),
            None => None,
        };
        if let Some(texture) = texture {
            super::three_d::put_texture(&state, texture);
        }
        state.borrow_mut().renderer = Some(renderer);
        state.borrow_mut().draw_in_flight = false;
        let fresh = drawn.is_some();
        rendered(&mut state.borrow_mut(), request.key(), drawn);
        let Some(window) = weak.upgrade() else {
            return;
        };
        // Drawn again from the image kept now.
        state.borrow_mut().resize_coarse = coarse;
        super::bev::draw_bev(&state, &window);
        state.borrow_mut().resize_coarse = false;
        if fresh {
            schedule_rate(&state, &window);
        }
        if std::mem::take(&mut state.borrow_mut().redraw_pending) {
            super::draw_views(&state, &window);
        } else {
            // A resize step's draw ends with this one, unless the draw
            // just above started another.
            super::resize_draw_ended(&state, &window);
        }
    });
    Drawn {
        image: last,
        unavailable: None,
        fresh: false,
    }
}

/// Fills in the DRR's part of `view`: its image under the picture, the
/// side panel's controls and the header's rate, as `st` holds them and
/// `drawn` drew.
pub(super) fn fill_view(st: &GraphicsState, view: &mut BevView, drawn: Drawn) {
    let settings = &st.drr.settings;
    view.drr_preset = i32::try_from(settings.preset.index()).unwrap_or(0);
    view.drr_contrast = settings.contrast as f32;
    view.drr_brightness = settings.brightness as f32;
    view.drr_min = hu_text(settings.hu_min).into();
    view.drr_max = hu_text(settings.hu_max).into();
    view.drr_error = st.drr.range_error.clone().into();
    view.drr_show = settings.show;
    // The reason it cannot run, worked out whether or not it is on, so the
    // checkbox is disabled before it is ticked.
    let unavailable = drawn.unavailable.or_else(|| st.drr_unavailable());
    view.drr_enabled = !unavailable.is_some_and(Unavailable::disables);
    view.drr_reason = unavailable.map(Unavailable::reason).unwrap_or("").into();
    // Which series it is cast through, while it is: only when that is not
    // the plan's CT.
    view.drr_note = if settings.show && unavailable.is_none() {
        st.drr_series_note().unwrap_or("").into()
    } else {
        "".into()
    };
    view.drr_rate = if unavailable.is_some() {
        IDLE_RATE_TEXT.into()
    } else {
        st.drr_rate_text().into()
    };
    if let Some(image) = drawn.image.filter(|_| settings.show) {
        view.drr_shown = true;
        view.drr_image = slint_image(&image);
    }
}

/// Works the header's rate out again [`RATE_REFRESH_MS`] after a render,
/// so it says *DRR – fps* once the redraws stop.
pub(super) fn schedule_rate(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let weak_state = Rc::downgrade(state);
    let weak_window = window.as_weak();
    state.borrow().drr.rate_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(RATE_REFRESH_MS),
        move || {
            if let (Some(state), Some(window)) = (weak_state.upgrade(), weak_window.upgrade()) {
                let st = state.borrow();
                let mut view = window.get_bev();
                if view.drr_enabled {
                    view.drr_rate = st.drr_rate_text().into();
                    window.set_bev(view);
                }
            }
        },
    );
}

/// The side panel's preset segment `index` was chosen: that preset, its
/// window written into the HU fields.
pub(crate) fn choose_preset(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) {
    let Some(preset) = Preset::from_index(index) else {
        return;
    };
    {
        let mut st = state.borrow_mut();
        st.drr.settings.choose_preset(preset);
        st.drr.range_error.clear();
    }
    super::bev::draw_bev(state, window);
}

/// The *Contrast* slider was moved to `value`.
pub(crate) fn set_contrast(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, value: f32) {
    if state
        .borrow_mut()
        .drr
        .settings
        .set_contrast(f64::from(value))
    {
        super::bev::draw_bev(state, window);
    }
}

/// The *Brightness* slider was moved to `value`.
pub(crate) fn set_brightness(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, value: f32) {
    if state
        .borrow_mut()
        .drr
        .settings
        .set_brightness(f64::from(value))
    {
        super::bev::draw_bev(state, window);
    }
}

/// The HU fields were left or Enter pressed in one, holding `min` and
/// `max`: taken if both are numbers, the minimum below; else the side panel
/// says why and nothing changes.
pub(crate) fn set_range(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    min: &str,
    max: &str,
) {
    {
        let mut st = state.borrow_mut();
        let result = st.drr.settings.set_hu_text(min, max);
        st.drr.range_error = match result {
            Ok(_) => String::new(),
            Err(error) => error.message().to_owned(),
        };
    }
    super::bev::draw_bev(state, window);
}

/// *Show DRR background* was set to `on`. Turning it on starts the renderer
/// if the Graphics tab has not.
pub(crate) fn set_show(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, on: bool) {
    {
        let mut st = state.borrow_mut();
        if on && st.drr_unavailable().is_some() {
            return;
        }
        st.drr.settings.show = on;
        if !on {
            st.drr.meter.clear();
        }
    }
    if on {
        super::start_renderer_once(state, window);
    }
    super::bev::draw_bev(state, window);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::graphics::drr::tone;

    // Story 937: a resize step's coarse draw casts the DRR at a quarter of
    // its pixels each way, rounded; a full-size draw, at all of them.
    #[test]
    fn a_coarse_draw_casts_the_drr_at_a_quarter_of_its_pixels() {
        assert_eq!(picture_size((400.0, 300.0), 1.5, false), (600, 450));
        assert_eq!(picture_size((400.0, 300.0), 1.5, true), (150, 113));
        assert_eq!(
            picture_size((1.0, 1.0), 1.0, true),
            (0, 0),
            "nothing to cast"
        );
    }

    // A render the device failed says so under the checkbox, which stays
    // enabled: the failure is of one picture, and it is said again, not
    // tried again, while that picture is asked for.
    #[test]
    fn a_failed_render_says_why_under_the_checkbox() {
        let mut st = GraphicsState::new();
        st.drr.settings.show = true;
        let grid = Rc::new(VolumeGrid {
            size: [1, 1, 1],
            values: vec![0.0],
            origin: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        });
        let request = DrrRequest {
            key: Default::default(),
            grid,
            params: DrrParams {
                source: [0.0; 3],
                base: [0.0; 3],
                across: [0.0; 3],
                down: [0.0; 3],
                plane: [0.0; 4],
                sad: 1000.0,
                near: 0.0,
                step: 1.0,
                count: 1,
                hu_min: 0.0,
                hu_max: 1.0,
                gain: 1.0,
                offset: 0.0,
            },
            width: 8,
            height: 8,
        };
        assert!(cached(&st, &request).is_none(), "nothing drawn yet");
        // The device fails it.
        let image = rendered(&mut st, request.key(), None);
        let drawn = Drawn::of_render(image, true);
        assert_eq!(drawn.unavailable, Some(Unavailable::RenderFailed));
        assert!(!drawn.fresh && drawn.image.is_none());
        let mut view = BevView::default();
        fill_view(&st, &mut view, drawn);
        assert_eq!(view.drr_reason, Unavailable::RenderFailed.reason());
        assert!(
            view.drr_enabled,
            "it can still be turned off, or tried on another"
        );
        assert!(view.drr_show && !view.drr_shown);
        assert_eq!(view.drr_note, "");
        // Asked for again: not rendered again, and said again.
        let again = cached(&st, &request).expect("kept as failed");
        let drawn = Drawn::of_render(again, false);
        assert_eq!(drawn.unavailable, Some(Unavailable::RenderFailed));
        assert_eq!(st.drr_renders(), 0);
    }

    // The grey the shader gives a weighed path is the model's `tone`, for
    // the settings' gain and offset: the render crate's mirror of the
    // shader and the model agree.
    #[test]
    fn the_shaders_grey_is_the_models_tone() {
        let volume = sigiledit_render::VolumeData {
            size: [1, 1, 4],
            values: vec![500.0, 1200.0, 2000.0, 40.0],
        };
        for (contrast, brightness) in [(60.0, 50.0), (10.0, 80.0), (95.0, 20.0)] {
            let mut settings = DrrSettings::default();
            settings.set_contrast(contrast);
            settings.set_brightness(brightness);
            let params = DrrParams {
                source: [0.0, 0.0, -10.0],
                base: [0.0, 0.0, 4.0],
                across: [0.0; 3],
                down: [0.0; 3],
                plane: [0.0; 4],
                sad: 14.0,
                near: 9.5,
                step: 1.0,
                count: 4,
                hu_min: settings.hu_min as f32,
                hu_max: settings.hu_max as f32,
                gain: settings.gain_per_mm() as f32,
                offset: settings.offset() as f32,
            };
            let integral = sigiledit_render::drr_pixel(&volume, &params, 0, 0).unwrap();
            let grey = sigiledit_render::drr_grey(&volume, &params, 0, 0).unwrap();
            let model = tone(f64::from(integral), &settings);
            assert!((f64::from(grey) - model).abs() < 1e-5, "{grey} {model}");
        }
    }
}
