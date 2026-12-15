// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Graphics tab's 3D view (SE-76; 11.4, 11.5, 11.7, 11.9, 11.10), in
//! the fourth cell of the grid (`ui/viewport-3d.slint`), and the Layers
//! panel's 3D choices.
//!
//! What it shows comes from the pure rules of
//! `sigiledit_model::graphics::scene3d`, from the loaded series' native
//! stack and the RT objects the 2D views draw, each only where the
//! frame-of-reference check lets the 2D views draw it (the Structures,
//! Dose and Plan sections' own enabled states, no second check):
//!
//! - the volume's box in patient coordinates, with the labels R, L, A, P,
//!   H and F, and the native slice shown in 2D as a translucent plane in
//!   the accent with its outline, which steps as the 2D views scroll, with
//!   *Slice plane n / N*;
//! - the volume's slab projection (MIP, MinIP or Average) with the 3D
//!   view's own window/level, drawn on the GPU (`sigiledit-render`) from a
//!   volume texture uploaded once a series ([`Scene3dState`]); with no
//!   adapter it is left out and the rest still draws;
//! - each structure drawn in 2D as its contour on the slice plane shown, in
//!   its colour, and with *Surfaces* on, its surface; the patient's outline
//!   (Body, an EXTERNAL structure) faint, so it never hides what is inside
//!   it (bug 1034: every slice's contour stacked drew stripes that hid the
//!   volume and cost some 50 ms a draw with HNC_001's 49 structures);
//! - the dose's isodose surface at the *3D surface level*;
//! - with *Beams & isocenter* on, each beam's isocentre and central axis at
//!   the plan's angles, the selected beam at its selected control point,
//!   and with *Field outlines* on, its field outline.
//!
//! When the volume is asked for and cannot be drawn, the view says why in a
//! note ([`Scene3dView`]'s `note`): the device refused its texture or its
//! slab, with the device's own words, its axes are flat, the slab misses it,
//! or the slab drawn holds none of its values. Before bug 1057 each of these
//! drew the box alone, with no word of why, and a device's refusal was
//! dropped.
//!
//! Each costly part is made again only when its input changes: the volume
//! grid and texture once a series (shared with the beam's-eye view's DRR,
//! [`shown_grid`] and [`volume_texture`]), the slab image when the camera, the
//! slab, the window or the size changes (not when only the 2D slice
//! moves), the isosurface when the dose or its level does, and the
//! structures' surfaces when the structure set does.
//!
//! Its controls (the Feature's 3D view controls) go through the model's
//! 3D input layer and key map. Everything is in memory: nothing here edits
//! a tag or writes a file.

use std::cell::RefCell;
use std::rc::Rc;

use sigiledit_model::graphics::beams::BeamSelection;
use sigiledit_model::graphics::contours::on_slice_tolerance;
use sigiledit_model::graphics::dose::levels::{level_label, to_gy};
use sigiledit_model::graphics::format_number;
use sigiledit_model::graphics::geometry::Gap;
use sigiledit_model::graphics::input::{Action3d, Modifiers, RawInput, Recognizer3d, Target3d};
use sigiledit_model::graphics::keymap::{self, KeyCommand3d, KeyName};
use sigiledit_model::graphics::sample::nearest;
use sigiledit_model::graphics::scene3d::beams::beams_3d;
use sigiledit_model::graphics::scene3d::camera::{Camera, SNAP_ORBIT_STEP, StandardView};
use sigiledit_model::graphics::scene3d::figure::{FigureInset, InsetHit};
use sigiledit_model::graphics::scene3d::isosurface::{Mesh, isosurface};
use sigiledit_model::graphics::scene3d::placement::{VolumeBox, slice_plane, slice_readout};
use sigiledit_model::graphics::scene3d::slab::{
    Ray, SLAB_STEP_MM, SlabMode, ray_samples, slab_value,
};
use sigiledit_model::graphics::scene3d::stacking::{occupancy, slice_contours};
use sigiledit_model::graphics::scene3d::volume_grid::{TEXTURE_LIMIT, VolumeGrid, volume_grid};
use sigiledit_model::graphics::scene3d::{
    DOSE_SURFACE_ALPHA, EXTERNAL_SURFACE_ALPHA, Layers3d, ProjectedScene, SURFACE_ALPHA,
    SceneInputs, ScreenCapsule, ScreenLine, Surface, project, scene, surface_level,
};
use sigiledit_model::graphics::shortcuts::InputKind;
use sigiledit_model::graphics::view::{Point, Size, wheel_zoom_factor};
use sigiledit_model::graphics::volume::{SliceValues, Vec3, Volume, dot, sub};
use sigiledit_model::graphics::window_level::{self, PRESETS, WindowLevel, drag_window_level};
use sigiledit_render::{
    Capsule, Colormap, Polyline, Projection, RgbaImage, Scene, SlabParams, Triangle, VolumeTexture,
    composite_scene, draw_marks,
};
use slint::{Image, ModelRc, SharedString, VecModel};

use super::{GraphicsState, PixelState, native_size, show_shortcuts, slint_image};
use crate::ui::{AppWindow, Label3d, Layers3dSection, Scene3dView};

/// The 3D view's grid and texture are for one series' stack at one device
/// limit: the load's generation, the stack, the limit. The DRR (SE-79)
/// shares them.
pub(super) type GridKey = (u64, usize, u32);

/// Each structure's surface, by ROI Number.
type StructureMeshes = Vec<(String, Rc<Mesh>)>;

/// What a slab image was drawn for: its grid, its rays and its size.
type SlabKey = (GridKey, SlabParams, u32, u32);

/// The 3D view's state: the camera and the Layers panel's and toolbar's
/// choices, the drag under way, and what is kept between draws.
#[derive(Default)]
pub struct Scene3dState {
    /// The camera.
    pub(super) camera: Camera,
    /// The choices.
    pub(super) layers: Layers3d,
    recognizer: Recognizer3d,
    /// What the camera was fitted for: the series' load generation, the
    /// stack, and the view's size in logical pixels.
    fitted: Option<(u64, usize, (u32, u32))>,
    /// The camera and window at the press of the drag under way, which Esc
    /// or a right-click puts back.
    drag_from: Option<(Camera, Option<WindowLevel>)>,
    /// The series on a regular grid, kept for its series.
    grid: Option<(GridKey, Rc<VolumeGrid>)>,
    /// Its texture on the renderer's device.
    texture: Option<(GridKey, VolumeTexture)>,
    /// A grid whose upload failed, not tried again, and why.
    failed: Option<(GridKey, String)>,
    /// The last slab drawn.
    slab: Option<(SlabKey, RgbaImage)>,
    /// The dose's isodose surface: for the dose's serial and the level in
    /// Gy.
    dose_surface: Option<((u64, u64), Rc<Mesh>)>,
    /// Each structure's surface, by ROI Number, for the structure set's
    /// serial.
    structure_surfaces: Option<(u64, StructureMeshes)>,
    /// The pixel under the pointer: its value and voxel.
    value_text: String,
    /// The largest 3D texture the renderer's device takes, once known:
    /// when a renderer has started, so a slab or a DRR can be drawn.
    pub(super) limit: Option<u32>,
    /// What the picture in the viewport was drawn from: a draw of the same
    /// is skipped. `None` when the viewport shows nothing, or a picture
    /// whose slab the device did not draw.
    drawn: RefCell<Option<SceneKey>>,
    /// The Layers panel's 3D choices as the window holds them: they are
    /// set again only when they change.
    layers_shown: RefCell<Option<LayersKey>>,
    /// Times the 3D view was drawn, for the tests.
    pub(super) draws: u64,
    /// A coarse draw's marks drawn apart at full size: one image, drawn
    /// again in place at each step of a resize, and let go once a
    /// full-size draw is shown.
    pub(super) marks_layer: Option<RgbaImage>,
}

/// Everything the 3D view's picture and the texts round it are drawn from.
/// Two draws with equal keys show the same, so the second is skipped.
#[derive(Clone, Debug, PartialEq)]
struct SceneKey {
    /// The series' load generation and the stack shown.
    series: (u64, usize),
    /// The volume's box, which a header edit moves.
    placed: VolumeBox,
    /// The slice shown, its quad and its readout.
    slice: (usize, Option<[Vec3; 4]>, String),
    /// The view's size in logical pixels and the window's scale factor.
    size: (Size, f32),
    /// The camera.
    camera: Camera,
    /// The Layers panel's and toolbar's choices, the window and slab among
    /// them.
    layers: Layers3d,
    /// The structure set's serial, and each structure drawn with its
    /// colour.
    structures: (u64, Vec<(String, [u8; 3])>),
    /// The isodose surface: the dose's serial and level, and its colour.
    dose: Option<((u64, u64), [u8; 3])>,
    /// The beams, as they are drawn.
    beams: Vec<sigiledit_model::graphics::scene3d::beams::Beam3d>,
    /// The slab asked for: its grid, colour map and whether it is
    /// inverted. Its rays follow from the camera, the choices and the size.
    slab: Option<(GridKey, bool, bool)>,
    /// The value under the pointer.
    value_text: String,
}

/// The Layers panel's 3D choices, as [`Layers3dSection`] holds them, to
/// tell whether they changed.
#[derive(Clone, Debug, PartialEq)]
struct LayersKey {
    surfaces: bool,
    levels: Vec<SharedString>,
    level: i32,
    plan: [bool; 5],
    note: &'static str,
}

/// What [`prepare_3d`] found to draw.
pub(super) enum Prepared {
    /// Nothing: no series is loaded, or the view has no size.
    Nothing,
    /// What the viewport shows already.
    Unchanged,
    /// A new picture.
    Draw(Box<Draw3d>),
}

/// What the 3D view draws now: its size in physical pixels, the scene, the
/// slab to draw under it, and what the viewport shows round it.
pub(super) struct Draw3d {
    width: u32,
    height: u32,
    scene: Scene,
    /// In a coarse draw of a resize, its lines, isocentres and orientation
    /// figure, drawn apart at full size (width, height) over its stretched
    /// image; `scene` then has none.
    marks: Option<(u32, u32, Scene)>,
    slab: Option<SlabRequest>,
    view: Scene3dView,
    key: SceneKey,
}

#[cfg(target_arch = "wasm32")]
impl Draw3d {
    /// Its width, in physical pixels.
    pub(super) fn width(&self) -> u32 {
        self.width
    }

    /// Its height.
    pub(super) fn height(&self) -> u32 {
        self.height
    }

    /// The slab it asks for, if any.
    pub(super) fn slab_request(&self) -> Option<&SlabRequest> {
        self.slab.as_ref()
    }
}

/// A slab to draw: its grid, its key, and its rays.
pub(super) struct SlabRequest {
    key: GridKey,
    grid: Rc<VolumeGrid>,
    params: SlabParams,
}

/// The start of the 3D view's note when the volume cannot be drawn: it is
/// followed by the reason.
pub const NOT_DRAWN: &str = "Volume not drawn";

/// Why the volume is not drawn when the series' grid has no values.
pub const NO_PIXELS_REASON: &str = "the series has no pixels to draw";

/// Why it is not drawn when the grid's axes are flat: its rows, columns and
/// slices do not span a volume.
pub const FLAT_REASON: &str = "its rows, columns and slices do not span a volume";

/// Why it is not drawn when the slab has no depth inside the volume.
pub const OUTSIDE_REASON: &str = "the slab lies outside the volume";

/// Why it is not drawn when the slab came back with no pixel drawn: no ray
/// met a value of the volume.
pub const EMPTY_REASON: &str = "no value of the volume lies along the view's rays";

/// The 3D view's note for a volume not drawn because of `reason`.
pub fn not_drawn(reason: &str) -> String {
    format!("{NOT_DRAWN}: {reason}")
}

/// `error`'s reason, in the words of the 3D view's note: the device's own,
/// without the render crate's lead-in, which speaks of a slice.
fn reason_of(error: &sigiledit_render::RenderError) -> String {
    use sigiledit_render::RenderError;
    match error {
        RenderError::InvalidInput(reason) | RenderError::Render(reason) => reason.clone(),
        RenderError::NoAdapter | RenderError::Device(_) => error.to_string(),
    }
}

/// The 3D view with nothing to show: before a series is loaded.
fn empty_view() -> Scene3dView {
    Scene3dView {
        shown: false,
        image: Image::default(),
        marks: Image::default(),
        readout: SharedString::new(),
        window_text: SharedString::new(),
        value_text: SharedString::new(),
        slab: SharedString::new(),
        mode: SharedString::new(),
        volume: true,
        labels: ModelRc::default(),
        note: SharedString::new(),
    }
}

/// The render crate's line of `line`.
fn polyline(line: &ScreenLine) -> Polyline {
    Polyline {
        points: line.points.clone(),
        closed: line.closed,
        width: line.width,
        colour: line.colour,
    }
}

/// The render crate's capsule of `capsule`, outlined `width` pixels.
fn capsule(capsule: &ScreenCapsule, width: f32) -> Capsule {
    Capsule {
        a: capsule.a,
        b: capsule.b,
        radius: capsule.radius,
        depth: capsule.depth as f32,
        fill: capsule.fill,
        outline: capsule.outline,
        outline_width: width,
    }
}

/// `projected` as the render crate draws it, at `scale` physical pixels
/// a logical one.
fn render_scene(projected: &ProjectedScene, scale: f32) -> Scene {
    Scene {
        triangles: projected
            .faces
            .iter()
            .map(|face| Triangle {
                corners: face.corners,
                depth: face.depth as f32,
                colour: face.colour,
            })
            .collect(),
        lines: projected.lines.iter().map(polyline).collect(),
        dots: projected.dots.iter().map(|dot| capsule(dot, 0.0)).collect(),
        ring: projected.ring.as_ref().map(polyline),
        figure: projected
            .figure
            .iter()
            .map(|part| capsule(part, scale))
            .collect(),
    }
}

/// `full`, a scene drawn at `full_size`, split for a coarse draw of
/// `ratio` of its pixels across and down: its triangles, scaled to the
/// coarse image, to draw into it; and its lines, isocentres and figure,
/// to draw apart over it at full size. They are drawn after the
/// triangles, so the order holds.
fn split_marks(
    full: Scene,
    ratio: [f32; 2],
    full_size: (u32, u32),
) -> (Scene, Option<(u32, u32, Scene)>) {
    let Scene {
        triangles,
        lines,
        dots,
        ring,
        figure,
    } = full;
    let triangles = Scene {
        triangles: triangles
            .into_iter()
            .map(|triangle| Triangle {
                corners: triangle.corners.map(|(x, y)| (x * ratio[0], y * ratio[1])),
                ..triangle
            })
            .collect(),
        lines: Vec::new(),
        dots: Vec::new(),
        ring: None,
        figure: Vec::new(),
    };
    let marks = Scene {
        triangles: Vec::new(),
        lines,
        dots,
        ring,
        figure,
    };
    (triangles, Some((full_size.0, full_size.1, marks)))
}

/// The render crate's projection of `mode`.
fn projection(mode: SlabMode) -> Projection {
    match mode {
        SlabMode::Mip => Projection::Mip,
        SlabMode::MinIp => Projection::MinIp,
        SlabMode::Average => Projection::Average,
    }
}

/// The rays of a view of `size` logical pixels drawn at `scale` physical
/// pixels a logical one, across and down, as
/// `camera` shows `grid`, through the depths `near` to `far`: see
/// [`SlabParams`]. `None` when the grid's axes are flat.
pub fn slab_params(
    grid: &VolumeGrid,
    camera: &Camera,
    size: Size,
    scale: [f32; 2],
    (near, far): (f64, f64),
) -> Option<([[f32; 3]; 4], f32, f32, u32)> {
    let inverse = grid.inverse()?;
    let voxel = |point: Vec3| -> [f64; 3] {
        let local = sub(point, grid.origin);
        inverse.map(|row| dot(row, local))
    };
    let corner = camera.unproject(Point::new(0.0, 0.0), 0.0, size);
    let base = voxel(corner);
    let step_to = |at: Point| {
        let v = voxel(camera.unproject(at, 0.0, size));
        [0, 1, 2].map(|i| (v[i] - base[i]) as f32)
    };
    let across = step_to(Point::new(1.0 / scale[0], 0.0));
    let down = step_to(Point::new(0.0, 1.0 / scale[1]));
    let into = camera.axes()[2];
    let along = inverse.map(|row| dot(row, into) as f32);
    let (count, step) = ray_samples(grid, near, far);
    Some((
        [base.map(|v| v as f32), across, down, along],
        near as f32,
        step as f32,
        count,
    ))
}

impl GraphicsState {
    /// SE-77's hook: shows `selection`, a beam and its control point, in
    /// the 2D views and the 3D view, which draws the beam there. Gives
    /// whether it changed.
    pub fn show_control_point(&mut self, selection: BeamSelection) -> bool {
        self.select_beam(Some(selection))
    }

    /// The 3D view's choices.
    pub fn layers_3d(&self) -> &Layers3d {
        &self.scene3d.layers
    }

    /// The 3D view's camera.
    pub fn camera_3d(&self) -> &Camera {
        &self.scene3d.camera
    }

    /// How many times the 3D view was drawn.
    pub fn draws_3d(&self) -> u64 {
        self.scene3d.draws
    }

    /// Whether the volume's grid is made, for the tests.
    #[cfg(test)]
    pub(super) fn has_volume_grid(&self) -> bool {
        self.scene3d.grid.is_some()
    }

    /// The Layers panel's 3D choices as the window shows them.
    pub fn layers_3d_section(&self) -> Layers3dSection {
        let key = self.layers_3d_key();
        let [plan_present, plan_enabled, beams, outlines, beam_selected] = key.plan;
        Layers3dSection {
            surfaces: key.surfaces,
            levels: ModelRc::new(VecModel::from(key.levels)),
            level: key.level,
            plan_present,
            plan_enabled,
            beams,
            outlines,
            beam_selected,
            plan_note: key.note.into(),
        }
    }

    /// [`GraphicsState::layers_3d_section`]'s values, comparable.
    fn layers_3d_key(&self) -> LayersKey {
        let overlays = &self.dose_overlays;
        let levels: Vec<(f64, bool)> = overlays
            .levels()
            .iter()
            .map(|level| (level.percent, level.visible))
            .collect();
        let chosen = surface_level(&levels, self.scene3d.layers.isodose_level);
        let labels: Vec<SharedString> = if overlays.file().is_some() {
            overlays
                .levels()
                .iter()
                .map(|level| {
                    level_label(level.percent, overlays.unit(), overlays.reference()).into()
                })
                .collect()
        } else {
            Vec::new()
        };
        let index = chosen
            .and_then(|chosen| levels.iter().position(|(p, _)| (p - chosen).abs() < 1e-9))
            .map_or(-1, |i| i32::try_from(i).unwrap_or(-1));
        let layers = &self.scene3d.layers;
        LayersKey {
            surfaces: layers.surfaces,
            levels: labels,
            level: index,
            plan: [
                !self.beams.is_empty(),
                self.beam_layers.enabled(),
                layers.beams_isocentre,
                layers.field_outlines,
                self.beam_layers.selection().is_some(),
            ],
            note: self.position_note().unwrap_or(""),
        }
    }
}

/// Shows the Layers panel's 3D choices in `window`, when they are not what
/// it holds already: its rows of levels are a model, made anew only when
/// one changes.
pub(crate) fn show_layers_3d(state: &GraphicsState, window: &AppWindow) {
    let key = state.layers_3d_key();
    if state.scene3d.layers_shown.borrow().as_ref() == Some(&key) {
        return;
    }
    window.set_graphics_layers_3d(state.layers_3d_section());
    state.scene3d.layers_shown.replace(Some(key));
}

/// The key of stack `stack`'s grid in load `generation`, at the device's
/// `limit` if known.
fn grid_key(generation: u64, stack: usize, limit: Option<u32>) -> GridKey {
    (generation, stack, limit.unwrap_or(TEXTURE_LIMIT as u32))
}

/// Makes `volume`'s grid, its missing-slice gaps `gaps`, for `key`, unless
/// `three_d` keeps it already.
fn keep_grid<S: SliceValues>(
    three_d: &mut Scene3dState,
    key: GridKey,
    volume: &Volume<S>,
    gaps: &[Gap],
) {
    if three_d.grid.as_ref().map(|(k, _)| *k) != Some(key) {
        three_d.grid = volume_grid(volume, gaps, key.2 as usize).map(|g| (key, Rc::new(g)));
    }
}

/// The grid of the stack shown, and its key, made if it must be: the 3D
/// view's volume, which the DRR (SE-79) shares, so it is made once a
/// series whichever asks first. `None` before a series is loaded, for a
/// stack with no pixels, or before a renderer has started: only a renderer
/// draws from it, so without one it is not made.
pub(super) fn shown_grid(st: &mut GraphicsState) -> Option<(GridKey, Rc<VolumeGrid>)> {
    st.scene3d.limit?;
    let native = st.natives.get(st.stack)?;
    let PixelState::Loaded(pixels) = &st.pixels else {
        return None;
    };
    let key = grid_key(st.generation, st.stack, st.scene3d.limit);
    if st.scene3d.grid.as_ref().map(|(k, _)| *k) != Some(key) {
        let (volume, _) = native.volume(pixels);
        keep_grid(&mut st.scene3d, key, &volume, &native.gaps);
    }
    st.scene3d.grid.clone()
}

impl Scene3dState {
    /// Whether uploading grid `key` failed: it is not tried again.
    pub(super) fn upload_failed(&self, key: GridKey) -> bool {
        self.failed_upload(key).is_some()
    }

    /// Why uploading grid `key` failed, if it did.
    fn failed_upload(&self, key: GridKey) -> Option<&str> {
        self.failed
            .as_ref()
            .filter(|(failed, _)| *failed == key)
            .map(|(_, reason)| reason.as_str())
    }

    /// Whether a renderer has started, so the volume's grid has a use.
    pub(super) fn renders(&self) -> bool {
        self.limit.is_some()
    }
}

/// The texture of grid `key`, `grid`, on `renderer`'s device, uploaded
/// first if `three_d` does not hold it yet: the 3D view's slab and the DRR
/// read the same one. Why not, when the upload failed, now or before.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn volume_texture<'a>(
    three_d: &'a mut Scene3dState,
    renderer: &sigiledit_render::Renderer,
    key: GridKey,
    grid: &VolumeGrid,
) -> Result<&'a VolumeTexture, String> {
    if three_d.texture.as_ref().map(|(k, _)| *k) != Some(key) {
        three_d.texture = None;
        if let Some(reason) = three_d.failed_upload(key) {
            return Err(reason.to_owned());
        }
        match renderer.upload_volume_values(volume_size(grid), &grid.values) {
            Ok(texture) => three_d.texture = Some((key, texture)),
            Err(error) => {
                let reason = reason_of(&error);
                three_d.failed = Some((key, reason.clone()));
                return Err(reason);
            }
        }
    }
    three_d
        .texture
        .as_ref()
        .map(|(_, texture)| texture)
        .ok_or_else(|| NO_PIXELS_REASON.to_owned())
}

/// [`volume_texture`] in the web build, with `renderer`, taken out of the
/// state for a draw: the texture is taken out too, to be put back with
/// [`put_texture`] once the draw is done. The upload is awaited, so that a
/// device that refuses it says why (bug 1057).
#[cfg(target_arch = "wasm32")]
pub(super) async fn take_texture(
    state: &Rc<RefCell<GraphicsState>>,
    renderer: &sigiledit_render::Renderer,
    key: GridKey,
    grid: &VolumeGrid,
) -> Result<(GridKey, VolumeTexture), String> {
    let texture = state.borrow_mut().scene3d.texture.take();
    if let Some(texture) = texture.filter(|(k, _)| *k == key) {
        return Ok(texture);
    }
    // Another series' texture is dropped before the new one uploads.
    if let Some(reason) = state.borrow().scene3d.failed_upload(key) {
        return Err(reason.to_owned());
    }
    match renderer
        .upload_volume_values_async(volume_size(grid), &grid.values)
        .await
    {
        Ok(uploaded) => Ok((key, uploaded)),
        Err(error) => {
            let reason = reason_of(&error);
            state.borrow_mut().scene3d.failed = Some((key, reason.clone()));
            Err(reason)
        }
    }
}

/// Puts back the texture [`take_texture`] took.
#[cfg(target_arch = "wasm32")]
pub(super) fn put_texture(state: &Rc<RefCell<GraphicsState>>, texture: (GridKey, VolumeTexture)) {
    state.borrow_mut().scene3d.texture = Some(texture);
}

/// What the 3D view in `window` draws now, the volume grid made if it must
/// be: nothing before a series is loaded; and nothing new when all it is
/// drawn from ([`SceneKey`]) is what the viewport shows already, so a
/// redraw of the 2D views alone does not build, composite and upload the
/// 3D picture again.
pub(super) fn prepare_3d(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) -> Prepared {
    use slint::ComponentHandle;

    let size = native_size(window);
    if size.is_empty() {
        return Prepared::Nothing;
    }
    // A resize step's coarse draw draws fewer pixels, as the 2D views'
    // does (story 937), its lines and figure at full size over them; its
    // scene, of another scale, is drawn again at full size when the size
    // settles.
    let coarse = state.borrow().resize_coarse;
    let full_scale = window.window().scale_factor();
    let scale = if coarse {
        full_scale * super::RESIZE_COARSE_SCALE
    } else {
        full_scale
    };
    let mut borrowed = state.borrow_mut();
    let st = &mut *borrowed;
    let Some(native) = st.natives.get(st.stack) else {
        return Prepared::Nothing;
    };
    let PixelState::Loaded(pixels) = &st.pixels else {
        return Prepared::Nothing;
    };
    let (volume, shown) = native.volume(pixels);
    let Some(placed) = VolumeBox::of(&volume) else {
        return Prepared::Nothing;
    };
    let three_d = &mut st.scene3d;
    let pixels_size = (size.width.round() as u32, size.height.round() as u32);
    match three_d.fitted {
        Some((generation, stack, _)) if (generation, stack) == (st.generation, st.stack) => {
            if three_d.fitted.map(|f| f.2) != Some(pixels_size) {
                three_d.camera.fit(&placed, size);
            }
        }
        _ => {
            three_d.camera.reset(&placed, size);
            three_d.layers.window = None;
            three_d.layers.slab.offset = 0.0;
            three_d.value_text.clear();
        }
    }
    three_d.fitted = Some((st.generation, st.stack, pixels_size));
    let shown_window = native.viewer.window.window;
    let window_level = *three_d.layers.window.get_or_insert(shown_window);
    let depths = three_d.camera.depths(&placed);
    three_d.layers.slab.clamp(depths);

    // The volume's grid, once a series, and only when a renderer has
    // started to draw the slab from it.
    let key = grid_key(st.generation, st.stack, three_d.limit);
    if three_d.layers.volume && three_d.limit.is_some() {
        keep_grid(three_d, key, &volume, &native.gaps);
    }

    // The overlays, each as the 2D views draw it.
    let drawn = st.overlays.drawn(&st.structures);
    if three_d.layers.surfaces && !drawn.is_empty() {
        let serial = st.structure_serial;
        if three_d.structure_surfaces.as_ref().map(|(s, _)| *s) != Some(serial) {
            three_d.structure_surfaces = Some((serial, Vec::new()));
        }
        if let Some((_, made)) = &mut three_d.structure_surfaces {
            for structure in &drawn {
                if !made.iter().any(|(roi, _)| roi == structure.roi_number) {
                    let mesh = occupancy(structure.contours)
                        .map(|grid| isosurface(&grid, 0.5))
                        .unwrap_or_default();
                    made.push((structure.roi_number.to_owned(), Rc::new(mesh)));
                }
            }
        }
    }
    let structure_meshes: Vec<(Rc<Mesh>, [u8; 3], bool)> =
        match (&three_d.structure_surfaces, three_d.layers.surfaces) {
            (Some((_, made)), true) => drawn
                .iter()
                .filter_map(|structure| {
                    let (_, mesh) = made.iter().find(|(roi, _)| roi == structure.roi_number)?;
                    Some((mesh.clone(), structure.color, structure.external))
                })
                .collect(),
            _ => Vec::new(),
        };
    let overlays = &st.dose_overlays;
    let dose_mesh = match (&st.dose_volume, overlays.reference()) {
        (Some(dose), Some(reference)) if overlays.enabled() => {
            let levels: Vec<(f64, bool)> = overlays
                .levels()
                .iter()
                .map(|level| (level.percent, level.visible))
                .collect();
            surface_level(&levels, three_d.layers.isodose_level).map(|percent| {
                let gy = to_gy(percent, reference.dose);
                let dose_key = (st.dose_serial, gy.to_bits());
                if three_d.dose_surface.as_ref().map(|(k, _)| *k) != Some(dose_key) {
                    three_d.dose_surface = Some((dose_key, Rc::new(isosurface(&dose.volume, gy))));
                }
                let colour = overlays
                    .levels()
                    .iter()
                    .find(|level| (level.percent - percent).abs() < 1e-9)
                    .map_or([255, 255, 255], |level| level.colour);
                (
                    three_d.dose_surface.as_ref().map(|(_, m)| m.clone()),
                    colour,
                )
            })
        }
        _ => None,
    };
    let beams = if three_d.layers.beams_isocentre {
        beams_3d(&st.beams, &st.beam_layers)
    } else {
        Vec::new()
    };
    let colormap = if native.unit.suv {
        Colormap::Pet
    } else {
        Colormap::Gray
    };
    let invert = native.inverted(pixels);
    let plane = slice_plane(&volume, shown);
    let readout = slice_readout(native.viewer.slice, native.viewer.slices);
    let scene_key = SceneKey {
        series: (st.generation, st.stack),
        placed,
        slice: (shown, plane, readout.clone()),
        size: (size, scale),
        camera: three_d.camera,
        layers: three_d.layers,
        structures: (
            st.structure_serial,
            drawn
                .iter()
                .map(|structure| (structure.roi_number.to_owned(), structure.color))
                .collect(),
        ),
        dose: dose_mesh
            .as_ref()
            .and_then(|(_, colour)| Some((three_d.dose_surface.as_ref()?.0, *colour))),
        beams: beams.clone(),
        slab: (three_d.layers.volume)
            .then_some(three_d.grid.as_ref())
            .flatten()
            .map(|(key, _)| (*key, native.unit.suv, invert)),
        value_text: three_d.value_text.clone(),
    };
    if three_d.drawn.borrow().as_ref() == Some(&scene_key) {
        return Prepared::Unchanged;
    }
    // Each structure's contour on the slice plane shown, as the Axial view
    // draws it.
    let contours = match native.viewer.stack() {
        Some(stack) => {
            let distances: Vec<f64> = (0..stack.len()).map(|i| stack.distance(i)).collect();
            let slice = native.viewer.slice;
            let tolerance = on_slice_tolerance(&distances, slice);
            slice_contours(&drawn, &stack.native(slice), tolerance)
        }
        None => Vec::new(),
    };
    let mut surface_list: Vec<Surface> = structure_meshes
        .iter()
        .map(|(mesh, colour, external)| Surface {
            mesh,
            colour: *colour,
            alpha: if *external {
                EXTERNAL_SURFACE_ALPHA
            } else {
                SURFACE_ALPHA
            },
        })
        .collect();
    if let Some((Some(mesh), colour)) = &dose_mesh {
        surface_list.push(Surface {
            mesh,
            colour: *colour,
            alpha: DOSE_SURFACE_ALPHA,
        });
    }
    let built = scene(&SceneInputs {
        volume: placed,
        plane,
        contours,
        surfaces: surface_list,
        beams,
        field_outlines: three_d.layers.field_outlines,
    });
    // Projected at full size; a coarse draw's image is drawn at fewer
    // pixels, `ratio` of them across and down, so that, stretched to the
    // full size, it lies under its marks exactly.
    let projected = project(&built, &three_d.camera, size, full_scale);
    let full = (
        ((size.width * full_scale).round() as u32).max(1),
        ((size.height * full_scale).round() as u32).max(1),
    );
    let (width, height) = if coarse {
        let coarse =
            |pixels: u32| ((pixels as f32 * super::RESIZE_COARSE_SCALE).round() as u32).max(1);
        (coarse(full.0), coarse(full.1))
    } else {
        full
    };
    let ratio = [width as f32 / full.0 as f32, height as f32 / full.1 as f32];

    // The slab, when the volume is shown and a renderer can draw it; else
    // why it cannot be drawn, when it is asked for.
    let mut note = None;
    let slab = match &three_d.grid {
        _ if !three_d.layers.volume || three_d.limit.is_none() => None,
        None => {
            note = Some(not_drawn(NO_PIXELS_REASON));
            None
        }
        Some((key, grid)) => {
            let range = three_d.layers.slab.range(depths);
            match slab_params(
                grid,
                &three_d.camera,
                size,
                [full_scale * ratio[0], full_scale * ratio[1]],
                range,
            ) {
                None => {
                    note = Some(not_drawn(FLAT_REASON));
                    None
                }
                Some((.., 0)) => {
                    note = Some(not_drawn(OUTSIDE_REASON));
                    None
                }
                Some(([base, across, down, along], near, step, count)) => Some(SlabRequest {
                    key: *key,
                    grid: grid.clone(),
                    params: SlabParams {
                        base,
                        across,
                        down,
                        along,
                        near,
                        step,
                        count,
                        projection: projection(three_d.layers.slab.mode),
                        window: sigiledit_render::WindowLevel {
                            center: window_level.center as f32,
                            width: window_level.width as f32,
                        },
                        colormap,
                        invert,
                    },
                }),
            }
        }
    };
    let labels: Vec<Label3d> = projected
        .labels
        .iter()
        .filter(|label| {
            label.at.0 >= 0.0
                && label.at.1 >= 0.0
                && label.at.0 <= size.width
                && label.at.1 <= size.height
        })
        .map(|label| Label3d {
            text: label.text.into(),
            x: label.at.0,
            y: label.at.1,
        })
        .collect();
    let view = Scene3dView {
        shown: true,
        image: Image::default(),
        marks: Image::default(),
        readout: readout.into(),
        window_text: window_level::label(window_level).into(),
        value_text: three_d.value_text.clone().into(),
        slab: three_d.layers.slab.thickness.label().into(),
        mode: three_d.layers.slab.mode.label().into(),
        volume: three_d.layers.volume,
        labels: ModelRc::new(VecModel::from(labels)),
        note: note.unwrap_or_default().into(),
    };
    let rendered = render_scene(&projected, full_scale);
    let (scene, marks) = if coarse {
        split_marks(rendered, ratio, full)
    } else {
        (rendered, None)
    };
    Prepared::Draw(Box::new(Draw3d {
        width,
        height,
        scene,
        marks,
        slab,
        view,
        key: scene_key,
    }))
}

/// The slab image `request` asks for at `width` × `height`, if it was drawn
/// last; else `None`.
fn cached_slab(
    state: &GraphicsState,
    request: &SlabRequest,
    width: u32,
    height: u32,
) -> Option<RgbaImage> {
    let key = (request.key, request.params, width, height);
    state
        .scene3d
        .slab
        .as_ref()
        .filter(|(drawn, _)| *drawn == key)
        .map(|(_, image)| image.clone())
}

/// `grid`'s size as the render crate takes it; its values are uploaded
/// from where they are.
fn volume_size(grid: &VolumeGrid) -> [u32; 3] {
    grid.size.map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// What became of a slab asked for: drawn, or refused by the device, and
/// why. `None` in its place: none was drawn, as there is no renderer yet.
pub(super) type SlabDrawn = Option<Result<RgbaImage, String>>;

/// Draws the slab `request` asks for, on the desktop: from the last image
/// when nothing it depends on changed, else with the renderer, uploading
/// the grid's texture first if it is not there yet. `None` with no
/// renderer; why not, when the device refused.
#[cfg(not(target_arch = "wasm32"))]
fn draw_slab(
    state: &Rc<RefCell<GraphicsState>>,
    request: &SlabRequest,
    width: u32,
    height: u32,
) -> SlabDrawn {
    if let Some(image) = cached_slab(&state.borrow(), request, width, height) {
        return Some(Ok(image));
    }
    let mut borrowed = state.borrow_mut();
    let st = &mut *borrowed;
    // A grid the device refused is not tried again: why is known without
    // asking it.
    if let Some(reason) = st.scene3d.failed_upload(request.key) {
        return Some(Err(reason.to_owned()));
    }
    let renderer = st.renderer.as_ref()?;
    let texture = match volume_texture(&mut st.scene3d, renderer, request.key, &request.grid) {
        Ok(texture) => texture,
        Err(reason) => return Some(Err(reason)),
    };
    let image = match renderer.render_slab(texture, &request.params, width, height) {
        Ok(image) => image,
        Err(error) => return Some(Err(reason_of(&error))),
    };
    st.scene3d.slab = Some(((request.key, request.params, width, height), image.clone()));
    Some(Ok(image))
}

/// [`draw_slab`] in the web build, with `renderer`, taken out of the state
/// for the draw.
#[cfg(target_arch = "wasm32")]
pub(super) async fn draw_slab_async(
    state: &Rc<RefCell<GraphicsState>>,
    renderer: &sigiledit_render::Renderer,
    request: &SlabRequest,
    width: u32,
    height: u32,
) -> SlabDrawn {
    if let Some(image) = cached_slab(&state.borrow(), request, width, height) {
        return Some(Ok(image));
    }
    let (key, uploaded) = match take_texture(state, renderer, request.key, &request.grid).await {
        Ok(texture) => texture,
        Err(reason) => return Some(Err(reason)),
    };
    let drawn = renderer
        .render_slab_async(&uploaded, &request.params, width, height)
        .await
        .map_err(|error| reason_of(&error));
    put_texture(state, (key, uploaded));
    let mut st = state.borrow_mut();
    if let Ok(image) = &drawn {
        st.scene3d.slab = Some(((request.key, request.params, width, height), image.clone()));
    }
    Some(drawn)
}

/// The note for a slab that came back `slab`, if it says the volume is not
/// drawn: the device refused it, or it drew no pixel.
fn slab_note(slab: &SlabDrawn) -> Option<String> {
    match slab {
        Some(Err(reason)) => Some(not_drawn(reason)),
        Some(Ok(image)) if !image.pixels.chunks(4).any(|pixel| pixel[3] > 0) => {
            Some(not_drawn(EMPTY_REASON))
        }
        _ => None,
    }
}

/// Shows `draw` in the 3D viewport of `window`, over `slab` when there is
/// one, with the Layers panel's 3D choices; with a note of why the volume
/// is not drawn, when it is not.
pub(super) fn finish_3d(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    draw: Draw3d,
    slab: SlabDrawn,
) {
    let note = slab_note(&slab);
    let slab = slab.and_then(Result::ok);
    let image = composite_scene(draw.width, draw.height, slab.as_ref(), &draw.scene);
    let mut view = draw.view;
    if let Some(note) = note {
        view.note = note.into();
    }
    view.image = slint_image(&image);
    let mut st = state.borrow_mut();
    // The window/level as it is now: in the web build a draw prepared
    // before the last change may end after it, and its readout would go
    // back.
    if let Some(level) = st.scene3d.layers.window {
        view.window_text = window_level::label(level).into();
    }
    if let Some((width, height, marks)) = &draw.marks {
        let layer = st.scene3d.marks_layer.get_or_insert_with(|| RgbaImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        });
        super::clear_layer(layer, (*width, *height));
        draw_marks(layer, marks);
        view.marks = slint_image(layer);
    } else {
        st.scene3d.marks_layer = None;
    }
    window.set_graphics_three_d(view);
    st.scene3d.draws += 1;
    // Kept as drawn unless its slab is still to come: with no renderer yet,
    // or a render the device refused, the next draw tries again.
    let whole = draw.slab.is_none() || slab.is_some();
    st.scene3d.drawn.replace(whole.then_some(draw.key));
    show_layers_3d(&st, window);
}

/// Shows the 3D viewport with nothing in it, and the Layers panel's 3D
/// choices.
pub(super) fn clear_3d(state: &GraphicsState, window: &AppWindow) {
    state.scene3d.drawn.take();
    window.set_graphics_three_d(empty_view());
    show_layers_3d(state, window);
}

/// Draws the 3D view, on the desktop: the slab on the GPU when there is a
/// renderer, the rest over it.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn draw_3d(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    let draw = match prepare_3d(state, window) {
        Prepared::Nothing => {
            clear_3d(&state.borrow(), window);
            return;
        }
        Prepared::Unchanged => {
            show_layers_3d(&state.borrow(), window);
            return;
        }
        Prepared::Draw(draw) => *draw,
    };
    let slab = draw
        .slab
        .as_ref()
        .and_then(|request| draw_slab(state, request, draw.width, draw.height));
    finish_3d(state, window, draw, slab);
}

/// Shows the 3D view's own window/level in its readout at once, ahead of
/// the picture drawn with it: in the web build the picture is drawn in a
/// future, which may end only after more input, and the readout followed
/// only once one did (bug 1057). Nothing before the view shows a series.
pub(super) fn show_window_3d(state: &GraphicsState, window: &AppWindow) {
    let Some(level) = state.scene3d.layers.window else {
        return;
    };
    let text: SharedString = window_level::label(level).into();
    let mut view = window.get_graphics_three_d();
    if view.shown && view.window_text != text {
        view.window_text = text;
        window.set_graphics_three_d(view);
    }
}

/// Draws the 3D view again after a change to it alone: on the desktop the
/// 3D view only; in the web build every view, as one draw at a time holds
/// the renderer. Its window/level readout shows the change at once.
fn redraw_3d(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    show_window_3d(&state.borrow(), window);
    #[cfg(not(target_arch = "wasm32"))]
    draw_3d(state, window);
    #[cfg(target_arch = "wasm32")]
    super::draw_views(state, window);
}

/// What a press at `at` in a 3D view of `size` takes.
fn target_at(at: Point, size: Size) -> Target3d {
    let inset = FigureInset::of(size);
    match inset.hit(at) {
        Some(InsetHit::Figure) => Target3d::Figure,
        Some(InsetHit::Ring) => Target3d::Ring {
            centre: inset.centre,
        },
        None => Target3d::Scene,
    }
}

/// The point of the 3D view at `at` and the volume's value there: what the
/// slab drew at that pixel, from the CPU reference, with the voxel of the
/// series nearest the sample that gave it. `None` off the volume, or with
/// no slab drawn.
fn source_at(state: &GraphicsState, at: Point, size: Size) -> Option<(Vec3, String)> {
    let three_d = &state.scene3d;
    let (_, grid) = three_d.grid.as_ref().filter(|_| three_d.layers.volume)?;
    let native = state.native()?;
    let PixelState::Loaded(pixels) = &state.pixels else {
        return None;
    };
    let (volume, _) = native.volume(pixels);
    let placed = VolumeBox::of(&volume)?;
    let (near, far) = three_d.layers.slab.range(three_d.camera.depths(&placed));
    let ray: Ray = three_d.camera.ray(at, size);
    let sample = slab_value(grid, ray, near, far, three_d.layers.slab.mode)?;
    let voxel = nearest(&volume, sample.source)?;
    let (decimals, _) = native.unit.decimals;
    let mut value = format_number(f64::from(sample.value), decimals);
    if !native.unit.label.is_empty() {
        value = format!("{value} {}", native.unit.label);
    }
    let text = format!(
        "{} {value} · voxel ({}, {}, {})",
        three_d.layers.slab.mode.label(),
        voxel.column,
        voxel.row,
        voxel.slice + 1
    );
    Some((sample.source, text))
}

/// What one of the 3D view's actions changed: nothing, the 3D view, or
/// every view (the crosshair moved).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Redraw {
    Nothing,
    Readout,
    ThreeD,
    All,
}

/// Applies `action` to the 3D view in a view of `size`. Gives what to draw
/// again.
fn apply(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    action: Action3d,
    size: Size,
) -> Redraw {
    let placed = {
        let st = state.borrow();
        let Some(native) = st.native() else {
            return Redraw::Nothing;
        };
        let PixelState::Loaded(pixels) = &st.pixels else {
            return Redraw::Nothing;
        };
        let (volume, _) = native.volume(pixels);
        match VolumeBox::of(&volume) {
            Some(placed) => placed,
            None => return Redraw::Nothing,
        }
    };
    let mut st = state.borrow_mut();
    let three_d = &mut st.scene3d;
    let camera = &mut three_d.camera;
    match action {
        Action3d::Pan { dx, dy } => camera.pan_by(dx, dy),
        Action3d::Orbit { across, up } => camera.orbit(across, up),
        Action3d::Roll { degrees } => camera.roll(degrees),
        Action3d::Zoom { anchor, factor } => camera.zoom_about(anchor, factor, size),
        Action3d::MoveSlab { notches } => {
            let depths = camera.depths(&placed);
            if !three_d
                .layers
                .slab
                .step(f64::from(notches) * SLAB_STEP_MM, depths)
            {
                return Redraw::Nothing;
            }
        }
        Action3d::WindowLevel { dx, dy, slow } => {
            let now = three_d
                .layers
                .window
                .unwrap_or_else(|| WindowLevel::new(40.0, 400.0));
            three_d.layers.window =
                Some(drag_window_level(now, f64::from(dx), f64::from(dy), slow));
        }
        Action3d::Fit => camera.fit(&placed, size),
        Action3d::PickView { at } => {
            let view = FigureInset::of(size).view_at(at, camera.axes());
            camera.set_view(view);
        }
        Action3d::NextView => {
            let next = camera
                .standard_view()
                .map_or(StandardView::Anterior, StandardView::next);
            camera.set_view(next);
        }
        Action3d::Reset => camera.reset(&placed, size),
        Action3d::NextMode => three_d.layers.slab.mode = three_d.layers.slab.mode.next(),
        Action3d::JumpCrosshair { at } => {
            drop(st);
            let source = source_at(&state.borrow(), at, size).map(|(point, _)| point);
            let Some(point) = source else {
                return Redraw::Nothing;
            };
            let mut st = state.borrow_mut();
            let Some(native) = st.native_mut() else {
                return Redraw::Nothing;
            };
            return if native.viewer.jump_crosshair_to(point).redraw {
                Redraw::All
            } else {
                Redraw::Nothing
            };
        }
        Action3d::ReadValue { at } => {
            drop(st);
            let text = at
                .and_then(|at| source_at(&state.borrow(), at, size))
                .map(|(_, text)| text)
                .unwrap_or_default();
            let mut st = state.borrow_mut();
            if st.scene3d.value_text == text {
                return Redraw::Nothing;
            }
            st.scene3d.value_text = text;
            return Redraw::Readout;
        }
        Action3d::Cancel => match three_d.drag_from.take() {
            Some((camera, window)) => {
                three_d.camera = camera;
                three_d.layers.window = window;
            }
            None => return Redraw::Nothing,
        },
        Action3d::ShowShortcuts => {
            if st.card.is_open() && st.card_3d {
                st.card.cycle(1);
            } else {
                st.card.open(Some(InputKind::Keys));
            }
            st.card_3d = true;
            drop(st);
            show_shortcuts(&state.borrow(), window);
            return Redraw::Nothing;
        }
    }
    Redraw::ThreeD
}

/// Draws again what `redraw` says.
fn redraw(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, redraw: Redraw) {
    match redraw {
        Redraw::Nothing => {}
        Redraw::Readout => {
            let st = state.borrow();
            let text: SharedString = st.scene3d.value_text.clone().into();
            let mut view = window.get_graphics_three_d();
            view.value_text = text;
            window.set_graphics_three_d(view);
            // The picture shown is as drawn, with this readout.
            if let Some(drawn) = st.scene3d.drawn.borrow_mut().as_mut() {
                drawn.value_text.clone_from(&st.scene3d.value_text);
            }
        }
        Redraw::ThreeD => redraw_3d(state, window),
        Redraw::All => super::refresh(state, window),
    }
}

/// Raw input to the 3D view: run through the model's 3D input layer, and
/// its actions applied.
pub(crate) fn three_d_input(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    input: RawInput,
) {
    let size = native_size(window);
    // A press in the view is a click outside the shortcut card: it closes.
    if matches!(input, RawInput::Down { .. }) && state.borrow().card.is_open() {
        state.borrow_mut().card.close();
        show_shortcuts(&state.borrow(), window);
    }
    if state.borrow().native().is_none() {
        return;
    }
    let at = match input {
        RawInput::Down { at, .. } | RawInput::DoubleClick { at } => Some(at),
        _ => None,
    };
    let target = at.map_or(Target3d::Scene, |at| target_at(at, size));
    let actions = {
        let mut st = state.borrow_mut();
        let three_d = &mut st.scene3d;
        let was_dragging = three_d.recognizer.dragging();
        let actions = three_d.recognizer.feed(input, target);
        if matches!(input, RawInput::Down { .. }) && !was_dragging {
            three_d.drag_from = Some((three_d.camera, three_d.layers.window));
        }
        actions
    };
    let mut most = Redraw::Nothing;
    for action in actions {
        let done = apply(state, window, action, size);
        most = match (most, done) {
            (Redraw::All, _) | (_, Redraw::All) => Redraw::All,
            (Redraw::ThreeD, _) | (_, Redraw::ThreeD) => Redraw::ThreeD,
            (Redraw::Readout, _) | (_, Redraw::Readout) => Redraw::Readout,
            _ => Redraw::Nothing,
        };
    }
    redraw(state, window, most);
}

/// A key pressed in the 3D view, its event's `text` with `modifiers`: the
/// 3D key map's command, applied. Gives whether it was taken.
pub(crate) fn three_d_key(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    text: &str,
    modifiers: Modifiers,
) -> bool {
    let Some(key) = super::key_name(text) else {
        return false;
    };
    if state.borrow().native().is_none() {
        return false;
    }
    // With the card open, Esc closes it, as in the 2D views.
    if key == KeyName::Escape
        && !state.borrow().scene3d.recognizer.dragging()
        && state.borrow().card.is_open()
    {
        state.borrow_mut().card.close();
        show_shortcuts(&state.borrow(), window);
        return true;
    }
    let Some(command) = keymap::command_3d(key, modifiers, native_size(window)) else {
        return false;
    };
    match command {
        KeyCommand3d::Action(Action3d::Cancel) => {
            if !state.borrow().scene3d.recognizer.dragging() {
                return false;
            }
            three_d_input(
                state,
                window,
                RawInput::Key {
                    key: sigiledit_model::graphics::input::Key::Escape,
                },
            );
        }
        KeyCommand3d::Action(action) => {
            let done = apply(state, window, action, native_size(window));
            redraw(state, window, done);
        }
        KeyCommand3d::Preset(index) => {
            let Some(preset) = PRESETS.get(index) else {
                return false;
            };
            state.borrow_mut().scene3d.layers.window = Some(preset.window());
            redraw_3d(state, window);
        }
        KeyCommand3d::FromFile => {
            let file = state
                .borrow()
                .native()
                .and_then(|native| native.viewer.window.file);
            let Some(file) = file else {
                return false;
            };
            state.borrow_mut().scene3d.layers.window = Some(file);
            redraw_3d(state, window);
        }
    }
    true
}

/// A button of the 3D view's toolbar or a row of its menu: see
/// `Viewport3d`'s `command`.
pub(crate) fn three_d_command(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    command: i32,
) {
    if state.borrow().native().is_none() {
        return;
    }
    let size = native_size(window);
    let centre = Point::new(size.width / 2.0, size.height / 2.0);
    let action = match command {
        0 => {
            {
                let mut st = state.borrow_mut();
                let next = st.scene3d.layers.slab.thickness.next();
                // Kept inside the volume at the next draw.
                st.scene3d.layers.slab.thickness = next;
            }
            redraw_3d(state, window);
            return;
        }
        1 => Action3d::NextMode,
        2 => Action3d::Fit,
        3 => Action3d::Zoom {
            anchor: centre,
            factor: wheel_zoom_factor(1.0),
        },
        4 => Action3d::Zoom {
            anchor: centre,
            factor: wheel_zoom_factor(-1.0),
        },
        5 => Action3d::Orbit {
            across: -SNAP_ORBIT_STEP,
            up: 0.0,
        },
        6 => Action3d::Orbit {
            across: SNAP_ORBIT_STEP,
            up: 0.0,
        },
        7 => Action3d::Orbit {
            across: 0.0,
            up: SNAP_ORBIT_STEP,
        },
        8 => Action3d::Orbit {
            across: 0.0,
            up: -SNAP_ORBIT_STEP,
        },
        9 => Action3d::Roll {
            degrees: -SNAP_ORBIT_STEP,
        },
        10 => Action3d::Roll {
            degrees: SNAP_ORBIT_STEP,
        },
        11 => Action3d::NextView,
        12 => Action3d::Reset,
        13 => {
            {
                let layers = &mut state.borrow_mut().scene3d.layers;
                layers.volume = !layers.volume;
            }
            redraw_3d(state, window);
            return;
        }
        _ => return,
    };
    let done = apply(state, window, action, size);
    redraw(state, window, done);
}

/// The 3D view's ? button, clicked by a finger when `touch`: opens the
/// shortcut card on the 3D view's rows, or with it open, its next tab.
pub(crate) fn three_d_help(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, touch: bool) {
    {
        let mut st = state.borrow_mut();
        if st.card.is_open() && st.card_3d {
            st.card.cycle(1);
        } else {
            st.card.open(Some(if touch {
                InputKind::Touch
            } else {
                InputKind::Pointer
            }));
        }
        st.card_3d = true;
    }
    show_shortcuts(&state.borrow(), window);
}

/// The Structures section's *Surfaces* was clicked: surfaces on or off,
/// while the structures may be drawn.
pub(crate) fn toggle_surfaces(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    {
        let mut st = state.borrow_mut();
        if !st.overlays.enabled() {
            return;
        }
        st.scene3d.layers.surfaces = !st.scene3d.layers.surfaces;
    }
    redraw_3d(state, window);
    show_layers_3d(&state.borrow(), window);
}

/// The Dose section's *3D surface level* chose level `index`.
pub(crate) fn choose_surface_level(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) {
    {
        let mut st = state.borrow_mut();
        if !st.dose_overlays.enabled() {
            return;
        }
        let Some(level) = st.dose_overlays.levels().get(index).map(|l| l.percent) else {
            return;
        };
        st.scene3d.layers.isodose_level = Some(level);
    }
    redraw_3d(state, window);
    show_layers_3d(&state.borrow(), window);
}

/// The Plan section's *Beams & isocenter* (`outlines` false) or *Field
/// outlines* (true) was clicked, while the plan may be drawn.
pub(crate) fn toggle_plan_layer(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    outlines: bool,
) {
    {
        let mut st = state.borrow_mut();
        if !st.beam_layers.enabled() {
            return;
        }
        let layers = &mut st.scene3d.layers;
        if outlines {
            layers.field_outlines = !layers.field_outlines;
        } else {
            layers.beams_isocentre = !layers.beams_isocentre;
        }
    }
    redraw_3d(state, window);
    show_layers_3d(&state.borrow(), window);
}

/// SE-78's hook: opens beam `selection` from the 3D view, selecting it
/// there and in the 2D views, so the beam's-eye view can open on it.
pub fn open_beam_in_3d(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    selection: BeamSelection,
) {
    if state.borrow_mut().show_control_point(selection) {
        super::refresh(state, window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_render::slab_pixel;

    /// A 6 × 5 × 4 grid, 1.5 mm apart across, 1 mm down, 2 mm between
    /// planes, from (−4, −3, 0), its values a ramp with a blank plane.
    fn grid() -> VolumeGrid {
        let size = [6, 5, 4];
        let values = (0..size[0] * size[1] * size[2])
            .map(|i| {
                let (column, row, plane) = (i % 6, (i / 6) % 5, i / 30);
                if plane == 2 {
                    sigiledit_render::BLANK
                } else {
                    (column * 7 + row * 3 + plane * 50) as f32
                }
            })
            .collect();
        VolumeGrid {
            size,
            values,
            origin: [-4.0, -3.0, 0.0],
            axes: [[1.5, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 2.0]],
        }
    }

    /// The box of `grid`'s voxels.
    fn placed(grid: &VolumeGrid) -> VolumeBox {
        let mut corners = [[0.0; 3]; 8];
        for (index, corner) in corners.iter_mut().enumerate() {
            let at = |bit: usize, axis: usize| {
                if index & bit == 0 {
                    -0.5
                } else {
                    grid.size[axis] as f64 - 0.5
                }
            };
            *corner = grid.to_patient([at(1, 0), at(2, 1), at(4, 2)]);
        }
        VolumeBox { corners }
    }

    // Fourth review of PR 449: a coarse draw's rays are spaced per axis,
    // so that its slab, stretched to the full size, lies under the marks
    // drawn apart at full size, also where its pixels are not a quarter of
    // the full size's exactly.
    #[test]
    fn the_rays_are_spaced_per_axis() {
        let grid = grid();
        let camera = Camera::new();
        let size = Size::new(40.0, 30.0);
        let depths = (-100.0, 100.0);
        let ([_, across, down, _], ..) =
            slab_params(&grid, &camera, size, [2.0, 1.0], depths).unwrap();
        let ([_, across_4, down_4, _], ..) =
            slab_params(&grid, &camera, size, [4.0, 4.0], depths).unwrap();
        for axis in 0..3 {
            assert!(
                (across[axis] - 2.0 * across_4[axis]).abs() < 1e-5,
                "{across:?}"
            );
            assert!((down[axis] - 4.0 * down_4[axis]).abs() < 1e-5, "{down:?}");
        }
    }

    // Story 937, fourth review of PR 449: a coarse draw draws its triangles
    // into its image, scaled to it across and down, and its lines,
    // isocentres and orientation figure apart, at full size, so that they
    // stay as thin and as solid as at full size; drawn coarse, the
    // figure's outline was a faint pixel.
    #[test]
    fn a_coarse_draw_draws_its_marks_apart_at_full_size() {
        let capsule = Capsule {
            a: (8.0, 8.0),
            b: (12.0, 8.0),
            radius: 3.0,
            depth: 0.0,
            fill: [255; 4],
            outline: [0, 0, 0, 255],
            outline_width: 1.0,
        };
        let line = Polyline {
            points: vec![(0.0, 0.0), (100.0, 80.0)],
            closed: false,
            width: 1.0,
            colour: [255; 4],
        };
        let full = Scene {
            triangles: vec![Triangle {
                corners: [(0.0, 0.0), (100.0, 0.0), (0.0, 80.0)],
                depth: 1.0,
                colour: [10, 20, 30, 128],
            }],
            lines: vec![line.clone()],
            dots: vec![capsule],
            ring: Some(line.clone()),
            figure: vec![capsule],
        };
        let (coarse, marks) = split_marks(full, [0.25, 0.3], (100, 80));
        assert_eq!(
            coarse.triangles[0].corners,
            [(0.0, 0.0), (25.0, 0.0), (0.0, 24.0)]
        );
        assert!(coarse.lines.is_empty() && coarse.dots.is_empty());
        assert!(coarse.ring.is_none() && coarse.figure.is_empty());
        let (width, height, marks) = marks.expect("the marks apart");
        assert_eq!((width, height), (100, 80));
        assert!(marks.triangles.is_empty());
        assert_eq!(marks.lines, std::slice::from_ref(&line));
        assert_eq!(marks.ring, Some(line));
        assert_eq!(marks.figure, [capsule]);
        assert_eq!(marks.dots, [capsule]);
    }

    // The rays given to the shader are the camera's rays, which the model's
    // CPU reference takes: the render crate's mirror of the shader and the
    // model's `slab_value` give the same value at every pixel, so the
    // shader (checked against the mirror on the software adapter) is in
    // step with the model.
    #[test]
    fn the_shaders_rays_are_the_cameras_and_give_the_models_values() {
        let grid = grid();
        let data = sigiledit_render::VolumeData {
            size: volume_size(&grid),
            values: grid.values.clone(),
        };
        let size = Size::new(40.0, 30.0);
        let scale = 2.0;
        for (mode, turn) in [
            (SlabMode::Mip, (0.0, 0.0)),
            (SlabMode::MinIp, (30.0, -20.0)),
            (SlabMode::Average, (75.0, 40.0)),
        ] {
            let mut camera = Camera::new();
            camera.fit(&placed(&grid), size);
            camera.orbit(turn.0, turn.1);
            camera.roll(10.0);
            let depths = camera.depths(&placed(&grid));
            let ([base, across, down, along], near, step, count) =
                slab_params(&grid, &camera, size, [scale, scale], depths).unwrap();
            let params = SlabParams {
                base,
                across,
                down,
                along,
                near,
                step,
                count,
                projection: projection(mode),
                window: sigiledit_render::WindowLevel {
                    center: 0.0,
                    width: 1.0,
                },
                colormap: Colormap::Gray,
                invert: false,
            };
            let (mut compared, mut grazing) = (0, 0);
            for y in (0..60).step_by(3) {
                for x in (0..80).step_by(3) {
                    let at = Point::new((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
                    let model = slab_value(&grid, camera.ray(at, size), depths.0, depths.1, mode)
                        .map(|sample| sample.value);
                    let shader = slab_pixel(&data, &params, x, y);
                    match (model, shader) {
                        (Some(a), Some(b)) => {
                            assert!(
                                (a - b).abs() < 0.05 * (1.0 + a.abs()),
                                "{mode:?} ({x}, {y}): {a} {b}"
                            );
                            compared += 1;
                        }
                        (None, None) => {}
                        // A ray grazing the volume's edge may meet it in
                        // one working and not the other: rarely.
                        _ => grazing += 1,
                    }
                }
            }
            assert!(compared > 50, "{mode:?}: {compared}");
            assert!(
                grazing * 20 <= compared,
                "{mode:?}: {grazing} of {compared}"
            );
        }
    }

    /// A session in the Graphics tab at the minimum window with the
    /// anisotropic CT loaded, and a device limit as a renderer would give,
    /// so the 3D view asks for its slab; the unit tier has no adapter to
    /// draw it with.
    #[cfg(not(target_arch = "wasm32"))]
    fn session_3d(test: &str) -> (crate::test_support::SessionDir, crate::Session) {
        use crate::test_support::{BACKEND_READY, FakePicker, SessionDir, open_session};
        use slint::ComponentHandle;

        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let dir =
            SessionDir::with_files(test, test_corpus::anisotropic_ct(test_corpus::DEFAULT_SEED));
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window
            .window()
            .set_size(slint::LogicalSize::new(1024.0, 700.0));
        window.show().expect("the window shows");
        window.set_main_view(crate::ui::MainView::Graphics);
        window.invoke_graphics_choose_series(0);
        assert!(session.graphics().native().is_some(), "the CT is loaded");
        session.graphics_mut().scene3d.limit = Some(TEXTURE_LIMIT as u32);
        (dir, session)
    }

    /// What [`prepare_3d`] draws now, which must be a new picture.
    #[cfg(not(target_arch = "wasm32"))]
    fn prepared(session: &crate::Session) -> Draw3d {
        match prepare_3d(session.graphics_cell(), session.window()) {
            Prepared::Draw(draw) => *draw,
            _ => panic!("a new picture"),
        }
    }

    /// A slab image of `draw`'s size, every pixel `alpha` opaque.
    #[cfg(not(target_arch = "wasm32"))]
    fn slab_image(draw: &Draw3d, alpha: u8) -> RgbaImage {
        RgbaImage {
            width: draw.width,
            height: draw.height,
            pixels: [90, 90, 90, alpha].repeat((draw.width * draw.height) as usize),
        }
    }

    // Bug 1057: a slab the device refused, an upload it refused, and a slab
    // that came back with no pixel drawn each say so in the view, with the
    // reason, rather than drawing the box alone; a slab drawn clears it, and
    // a refused one is not kept as drawn, so the next draw tries again.
    // The web build draws the 3D view in a future of its own: this
    // draws it as the desktop does.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_3d_view_says_why_its_volume_is_not_drawn() {
        let (_dir, session) = session_3d("three-d-not-drawn");
        let (state, window) = (session.graphics_cell(), session.window());

        let draw = prepared(&session);
        assert!(draw.slab.is_some(), "the slab is asked for");
        assert_eq!(draw.view.note, "", "nothing said before it is drawn");
        let reason = "Dawn: texture size exceeds the device's limit";
        finish_3d(state, window, draw, Some(Err(reason.into())));
        assert_eq!(
            window.get_graphics_three_d().note,
            not_drawn(reason).as_str(),
        );
        assert_eq!(
            window.get_graphics_three_d().note,
            "Volume not drawn: Dawn: texture size exceeds the device's limit"
        );
        assert!(
            matches!(prepare_3d(state, window), Prepared::Draw(_)),
            "a refused slab is not kept as drawn"
        );

        // Drawn: no note.
        let draw = prepared(&session);
        let image = slab_image(&draw, 255);
        finish_3d(state, window, draw, Some(Ok(image)));
        assert_eq!(window.get_graphics_three_d().note, "");
        assert!(matches!(prepare_3d(state, window), Prepared::Unchanged));

        // A slab with no pixel drawn: no ray met the volume.
        session.graphics_mut().scene3d.camera.orbit(1.0, 0.0);
        let draw = prepared(&session);
        let image = slab_image(&draw, 0);
        finish_3d(state, window, draw, Some(Ok(image)));
        assert_eq!(
            window.get_graphics_three_d().note,
            not_drawn(EMPTY_REASON).as_str()
        );

        // The grid's upload refused: said at each draw, and not tried
        // again, even before a renderer is asked.
        let key = session.graphics().scene3d.grid.as_ref().unwrap().0;
        let refused = "larger than the device's 8 voxels";
        session.graphics_mut().scene3d.failed = Some((key, refused.into()));
        session.graphics_mut().scene3d.camera.orbit(1.0, 0.0);
        draw_3d(state, window);
        assert_eq!(
            window.get_graphics_three_d().note,
            not_drawn(refused).as_str()
        );
        assert!(session.graphics().scene3d.upload_failed(key));

        // With the volume hidden, nothing is asked for and nothing said.
        three_d_command(state, window, 13);
        assert!(!session.graphics().scene3d.layers.volume);
        assert_eq!(window.get_graphics_three_d().note, "");
    }

    // Bug 1057: a slab that came back with pixels says nothing; one with
    // none, or refused, says why.
    #[test]
    fn a_slab_with_no_pixel_drawn_or_refused_gives_a_note() {
        let image = |alpha: u8| RgbaImage {
            width: 2,
            height: 1,
            pixels: vec![0, 0, 0, 0, 9, 9, 9, alpha],
        };
        assert_eq!(slab_note(&None), None);
        assert_eq!(slab_note(&Some(Ok(image(255)))), None);
        assert_eq!(
            slab_note(&Some(Ok(image(0)))),
            Some(not_drawn(EMPTY_REASON))
        );
        assert_eq!(
            slab_note(&Some(Err("lost".into()))),
            Some("Volume not drawn: lost".into())
        );
        assert_eq!(
            reason_of(&sigiledit_render::RenderError::InvalidInput(
                "larger than the device's 256 voxels".into()
            )),
            "larger than the device's 256 voxels"
        );
    }

    // Bug 1057, web build: the 3D view's window/level readout follows a
    // window/level drag at once, before the picture is drawn again; and a
    // picture prepared before the change and shown after it, as the web
    // build's draw in flight is, shows the window as it is now, not the
    // window it was prepared with.
    // The web build draws the 3D view in a future of its own: this
    // draws it as the desktop does.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_3d_window_readout_follows_window_level_at_once() {
        use sigiledit_model::graphics::input::{Button, PointerKind, Target};

        let (_dir, session) = session_3d("three-d-window-level");
        let (state, window) = (session.graphics_cell(), session.window());
        draw_3d(state, window);
        let before = window.get_graphics_three_d().window_text;
        let first = session.graphics().scene3d.layers.window.unwrap();

        // A picture prepared now, before the drag, and shown after it.
        let in_flight = prepared(&session);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let at = Point::new(100.0, 100.0);
        three_d_input(
            state,
            window,
            RawInput::Down {
                at,
                kind: PointerKind::Mouse,
                button: Button::Left,
                modifiers: shift,
                target: Target::Image,
            },
        );
        for step in 1..=4 {
            three_d_input(
                state,
                window,
                RawInput::Move {
                    at: Point::new(100.0 + 10.0 * step as f32, 100.0 + 5.0 * step as f32),
                    modifiers: shift,
                },
            );
        }
        three_d_input(
            state,
            window,
            RawInput::Up {
                at: Point::new(140.0, 120.0),
                button: Button::Left,
                modifiers: shift,
            },
        );
        let dragged = session.graphics().scene3d.layers.window.unwrap();
        assert_ne!(dragged, first, "the drag changes the window");
        let text: SharedString = window_level::label(dragged).into();
        assert_ne!(text, before);
        assert_eq!(window.get_graphics_three_d().window_text, text);

        // The drawn slab's window is the dragged one.
        let slab = prepared(&session).slab.expect("the slab is asked for");
        assert_eq!(
            (slab.params.window.center, slab.params.window.width),
            (dragged.center as f32, dragged.width as f32)
        );

        // The readout ahead of the picture: shown with no draw.
        let draws = session.graphics().scene3d.draws;
        session.graphics_mut().scene3d.layers.window = Some(first);
        show_window_3d(&session.graphics(), window);
        assert_eq!(window.get_graphics_three_d().window_text, before);
        assert_eq!(session.graphics().scene3d.draws, draws, "nothing drawn");
        session.graphics_mut().scene3d.layers.window = Some(dragged);

        // The picture prepared before the drag ends after it.
        assert_eq!(in_flight.view.window_text, before, "prepared before");
        finish_3d(state, window, in_flight, None);
        assert_eq!(
            window.get_graphics_three_d().window_text,
            text,
            "the readout does not go back"
        );
    }

    #[test]
    fn a_press_on_the_figure_or_its_ring_takes_it() {
        let size = Size::new(300.0, 260.0);
        let inset = FigureInset::of(size);
        assert_eq!(target_at(inset.centre, size), Target3d::Figure);
        assert_eq!(
            target_at(
                Point::new(inset.centre.x, inset.centre.y - inset.radius),
                size
            ),
            Target3d::Ring {
                centre: inset.centre
            }
        );
        assert_eq!(target_at(Point::new(5.0, 5.0), size), Target3d::Scene);
    }
}
