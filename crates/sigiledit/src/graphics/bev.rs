// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The beam's-eye view (requirement 11.12, SE-78; `ui/bev-view.slint`):
//! one beam of the RT Plan shown on the Graphics tab's series, seen from
//! its source, at the beam and control point selected there.
//!
//! It keeps no selection of its own: the beam and control point are the
//! beam list's ([`GraphicsState::beam_layers`]), so the beam's-eye view, the
//! 2D views, the 3D view and the tag tree stay in step, and it steps with
//! SE-77's rule ([`GraphicsState::step_control_point`], and
//! [`GraphicsState::set_control_point`] for its slider). Its plan is the
//! one the Graphics tab reads from the file as it is now, so it draws
//! pending edits; it is drawn only where the frame-of-reference check
//! (11.15) draws the plan, and is dimmed with the check's text where it
//! does not. A beam with a pending edit has the pending note, and an angle
//! with a pending edit at the control point shown is in the warn colour
//! ([`PlanPending`], worked out by the session from the workspace).
//!
//! The picture is drawn on the CPU into a black image, at the viewport's
//! size in physical pixels, from the model's pure rules
//! (`sigiledit_model::graphics::bev` and `::aperture`): the MLC's leaves as
//! bars ([`LEAF_COLOUR`]), the structures the Layers panel shows projected
//! in their colours, the jaws as a dashed rectangle ([`JAWS_COLOUR`]) and
//! the isocentre crosshair with its ticks ([`CROSSHAIR_COLOUR`]). The view
//! fits every control point's jaws, so stepping never moves it. Nothing
//! here needs the GPU.
//!
//! Each structure is one outline, its projected silhouette (bug 1034; one
//! line a contour hid the MLC and jaws with HNC_001's 49 structures). Its
//! projection is kept ([`BevStructures`]) while the structures, the beam's
//! geometry and those shown are the same, so a resize step, or a redraw
//! for the legend's selection, projects nothing again. The legend lists
//! every structure of the set, those hidden dimmed, with a checkbox each,
//! *Show all* and *Hide all*, and the rows chosen several at once by the
//! Structures section's rules: they act on the Structures section's state
//! itself, so the two never differ.
//!
//! With *Show DRR background* on (SE-79, [`super::drr`]), the DRR is a
//! layer of its own under the picture, which then starts clear rather than
//! black, so the leaves, structures, jaws and crosshair lie over it. With
//! it off, or when it cannot run, the picture is as it is without it.
//!
//! Nothing here edits a tag or writes a file.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use sigiledit_model::graphics::aperture::{Aperture, aperture};
use sigiledit_model::graphics::beam_geometry::{
    BeamGeometry, PlanBeam, PointGeometry, position_note,
};
use sigiledit_model::graphics::beams::BeamSelection;
use sigiledit_model::graphics::bev::{
    Fit, ProjectedStructure, angle_parts, jaw_text, open_leaves_text, pending_note,
    project_structures, scale_line, ticks, weight_text,
};
use sigiledit_model::graphics::drr::Unavailable;
use sigiledit_model::graphics::frames::Shown;
use sigiledit_model::graphics::stepping::Stepper;
use sigiledit_render::{FilledRect, Polyline, RgbaImage, draw_overlay, draw_polyline, draw_rect};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{GraphicsState, dashes, drr, slint_image};
use crate::ui::{AppWindow, BevBeam, BevLegend, BevView, MainView};

/// The MLC's leaves: a slate blue, as on the design's board.
pub const LEAF_COLOUR: [u8; 4] = [0x4A, 0x6A, 0x86, 0xE6];

/// The jaws' dashed rectangle and its legend entry: the warn colour,
/// #F2B36B, fixed, as the viewport is dark in both themes.
pub const JAWS_COLOUR: [u8; 4] = [0xF2, 0xB3, 0x6B, 255];

/// The isocentre crosshair and its ticks: the viewports' accent, #DB8FDB.
pub const CROSSHAIR_COLOUR: [u8; 4] = [0xDB, 0x8F, 0xDB, 255];

/// A tick's length across its line, in logical pixels.
const TICK_PX: f32 = 8.0;

/// A structure's line width, in logical pixels.
const STRUCTURE_WIDTH: f32 = 1.5;

/// What the beam's-eye view's structures were projected for: the structure
/// set's serial, the geometry of the control point shown, and the ROI
/// Numbers of the structures drawn, in order.
type ProjectionKey = (u64, BeamGeometry, Vec<String>);

/// The beam's-eye view's structures as last projected, and what for; and
/// how many times they were projected.
#[derive(Default)]
pub(crate) struct BevStructures {
    kept: RefCell<Option<(ProjectionKey, Rc<[ProjectedStructure]>)>>,
    projections: Cell<u64>,
}

/// The view's text with no RT Plan shown.
pub const NO_PLAN_TEXT: &str = "No RT Plan with beams is open. Open the beam's-eye view from a beam \
     in the tag tree, the RTPLAN view or the 3D view.";

/// The view's text for a plan whose beams it cannot draw: an RT Ion Plan,
/// a brachytherapy plan, or a plan with no beams.
pub const NO_BEAMS_TEXT: &str =
    "This plan has no photon or electron beams for the beam's-eye view to show.";

/// The view's text with a plan shown and no beam chosen.
pub const NO_BEAM_TEXT: &str = "Choose a beam above.";

/// The view's text for a plan none of whose patient's image series can
/// show it.
pub const NO_SERIES_TEXT: &str = "This plan can't be shown: open an image series of its patient \
     to see its beams.";

/// The view's text for a control point with no gantry angle, couch angle
/// or isocenter in force: nothing to draw from.
pub fn no_geometry_text(control_point: usize) -> String {
    format!(
        "Control point {} has no gantry angle, couch angle or isocenter in force: nothing to draw.",
        control_point + 1
    )
}

/// Which parts of the plan shown have pending edits, as the beam's-eye view
/// marks them: per beam, whether anything in its item has one; and per
/// control point, whether the gantry, collimator and couch angles in force
/// there were edited where they are held.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanPending {
    /// One per beam.
    pub beams: Vec<bool>,
    /// One per beam, one per control point: gantry, collimator, couch.
    pub angles: Vec<Vec<[bool; 3]>>,
}

impl PlanPending {
    /// Whether beam `beam` has a pending edit.
    pub fn beam(&self, beam: usize) -> bool {
        self.beams.get(beam).copied().unwrap_or(false)
    }

    /// The angles with a pending edit at `selection`.
    pub fn angles_at(&self, selection: BeamSelection) -> [bool; 3] {
        self.angles
            .get(selection.beam)
            .and_then(|points| points.get(selection.control_point))
            .copied()
            .unwrap_or_default()
    }
}

impl GraphicsState {
    /// Keeps `pending`, the plan's pending marks for the beam's-eye view.
    /// Gives whether they changed.
    pub fn set_plan_pending(&mut self, pending: PlanPending) -> bool {
        if self.plan_pending == pending {
            return false;
        }
        self.plan_pending = pending;
        true
    }

    /// The plan's pending marks.
    pub fn plan_pending(&self) -> &PlanPending {
        &self.plan_pending
    }

    /// Says `note` in the beam's-eye view in place of the plan, as when the
    /// plan it was opened on can be shown on none of the patient's series;
    /// `None` clears it.
    pub fn set_bev_note(&mut self, note: Option<String>) {
        self.bev_note = note;
    }

    /// Times the beam's-eye view was drawn.
    pub fn bev_draws(&self) -> u64 {
        self.bev_draws
    }

    /// Times the beam's-eye view projected its structures.
    pub fn bev_projections(&self) -> u64 {
        self.bev_structures.projections.get()
    }

    /// The structures the Layers panel shows, in its order, projected for
    /// `geometry`: those kept, when nothing they are made from changed.
    fn projected_structures(&self, geometry: &BeamGeometry) -> Rc<[ProjectedStructure]> {
        let drawn = self.overlays.drawn(&self.structures);
        let key: ProjectionKey = (
            self.structure_serial,
            *geometry,
            drawn.iter().map(|d| d.roi_number.to_owned()).collect(),
        );
        let cache = &self.bev_structures;
        if let Some((kept, structures)) = cache.kept.borrow().as_ref()
            && *kept == key
        {
            return structures.clone();
        }
        let shown = self
            .structures
            .iter()
            .filter(|structure| drawn.iter().any(|d| d.roi_number == structure.roi_number));
        let structures: Rc<[ProjectedStructure]> = project_structures(geometry, shown).into();
        cache.projections.set(cache.projections.get() + 1);
        cache.kept.replace(Some((key, structures.clone())));
        structures
    }

    /// The legend's structure rows: every structure of the set, in the
    /// Structures section's order, shown or hidden, and chosen or not.
    fn legend_rows(&self) -> Vec<BevLegend> {
        self.structures
            .iter()
            .enumerate()
            .map(|(index, structure)| {
                let [r, g, b] = structure.color.unwrap_or_default();
                BevLegend {
                    label: structure
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("ROI {}", structure.roi_number))
                        .into(),
                    color: slint::Color::from_rgb_u8(r, g, b),
                    has_color: structure.color.is_some(),
                    dashed: false,
                    index: i32::try_from(index).unwrap_or(-1),
                    visible: self.overlays.visible(index),
                    selected: self.structure_selection.is_selected(index),
                }
            })
            .collect()
    }

    /// The slider's choice (SE-78): control point `index` of the beam
    /// selected, the last when past it, as stepping shows it
    /// ([`GraphicsState::show_control_point`]). Nothing while the stepper
    /// takes no clicks. Changes only the view and the selection. Gives
    /// whether it changed.
    pub fn set_control_point(&mut self, index: usize) -> bool {
        let stepper = self.stepper();
        let Some(selection) = self.beam_layers.selection().filter(|_| stepper.enabled) else {
            return false;
        };
        self.show_control_point(BeamSelection {
            beam: selection.beam,
            control_point: index.min(stepper.count.saturating_sub(1)),
        })
    }

    /// The beam and the geometry of the control point the beam's-eye view
    /// draws its picture for; else why it draws none, as the DRR says it.
    /// The same rules as [`GraphicsState::bev_view`]'s.
    pub(super) fn bev_target(&self) -> Result<(&PlanBeam, &BeamGeometry), Unavailable> {
        if self.bev_note.is_some() || self.beam_layers.plan().is_none() {
            return Err(Unavailable::NoBeam);
        }
        let selection = self.beam_layers.selection().ok_or(Unavailable::NoBeam)?;
        let beam = self.beams.get(selection.beam).ok_or(Unavailable::NoBeam)?;
        if !self.check.draws(Shown::Plan) {
            return Err(Unavailable::FrameMismatch);
        }
        let stepper = Stepper::of(&self.beams, Some(selection));
        let point = beam
            .points
            .get(stepper.index.unwrap_or(0))
            .ok_or(Unavailable::NoBeam)?;
        let geometry = point.geometry.as_ref().ok_or(Unavailable::NoGeometry)?;
        Ok((beam, geometry))
    }

    /// The beam's-eye view as it shows now in a viewport `size` logical
    /// pixels, drawn at `scale` physical pixels a logical one, without the
    /// DRR: see the module documentation.
    pub fn bev_view(&self, size: (f32, f32), scale: f32) -> BevView {
        self.bev_view_over(size, scale, false)
    }

    /// [`GraphicsState::bev_view`], its picture clear rather than black
    /// where nothing is drawn when `over_drr`, to lie over the DRR.
    fn bev_view_over(&self, size: (f32, f32), scale: f32, over_drr: bool) -> BevView {
        let selection = self.beam_layers.selection();
        let beams: Vec<BevBeam> = self
            .beams
            .iter()
            .enumerate()
            .map(|(index, beam)| BevBeam {
                label: beam.selector_label().into(),
                chosen: selection.is_some_and(|s| s.beam == index),
            })
            .collect();
        let mut view = BevView {
            beams: ModelRc::new(VecModel::from(beams)),
            legend: ModelRc::default(),
            legend_structures: ModelRc::default(),
            ..BevView::default()
        };
        if let Some(note) = &self.bev_note {
            view.message = note.into();
            return view;
        }
        if self.beam_layers.plan().is_none() {
            view.message = NO_PLAN_TEXT.into();
            return view;
        }
        if self.beams.is_empty() {
            view.message = NO_BEAMS_TEXT.into();
            return view;
        }
        let Some(selection) = selection else {
            view.message = NO_BEAM_TEXT.into();
            return view;
        };
        let Some(beam) = self.beams.get(selection.beam) else {
            view.message = NO_BEAM_TEXT.into();
            return view;
        };
        // The stepper as the Graphics tab's: none on another frame.
        let stepper = Stepper::of(&self.beams, Some(selection));
        let index = stepper.index.unwrap_or(0);
        let point = beam.points.get(index);
        if self.plan_pending.beam(selection.beam) {
            view.pending = pending_note(&beam.selector_label()).into();
        }
        side_panel(&mut view, &stepper, beam, point);
        view.stepper &= self.beam_layers.enabled() && self.check.draws(Shown::Plan);
        if !self.check.draws(Shown::Plan) {
            view.dimmed = true;
            view.message = self.frame_text().into();
            return view;
        }
        let Some(point) = point else {
            view.message = NO_BEAM_TEXT.into();
            return view;
        };
        let Some(geometry) = point.geometry.as_ref() else {
            view.message = no_geometry_text(index).into();
            return view;
        };
        let [gantry, collimator, couch] =
            angle_parts(point.held.gantry, point.held.collimator, point.held.couch);
        let pending = self.plan_pending.angles_at(BeamSelection {
            beam: selection.beam,
            control_point: index,
        });
        view.gantry = gantry.1.into();
        view.collimator = collimator.1.into();
        view.couch = couch.1.into();
        [
            view.gantry_pending,
            view.collimator_pending,
            view.couch_pending,
        ] = pending;
        view.scale = scale_line(geometry.sad).into();
        view.position_note = position_note([beam]).unwrap_or("").into();
        // The structures the Layers panel shows, in its order; the legend
        // lists them all.
        let structures = self.projected_structures(geometry);
        view.legend_structures = ModelRc::new(VecModel::from(self.legend_rows()));
        view.structures_enabled = self.overlays.enabled();
        let mut legend = Vec::new();
        if point.jaws.is_some() {
            let [r, g, b, _] = JAWS_COLOUR;
            legend.push(BevLegend {
                label: "Jaws".into(),
                color: slint::Color::from_rgb_u8(r, g, b),
                has_color: true,
                dashed: true,
                index: -1,
                visible: true,
                selected: false,
            });
        }
        view.legend = ModelRc::new(VecModel::from(legend));
        let width = ((size.0 * scale).round().max(0.0)) as u32;
        let height = ((size.1 * scale).round().max(0.0)) as u32;
        if width > 0 && height > 0 {
            let fit = Fit::for_beam(beam, f64::from(width), f64::from(height));
            let picture = picture(
                &Picture {
                    beam,
                    point,
                    structures: &structures,
                    fit,
                    scale,
                    clear: over_drr,
                },
                width,
                height,
            );
            view.image = slint_image(&picture);
        }
        view
    }
}

/// Fills in the side panel of `view` for control point `point` of `beam`,
/// as `stepper` shows it.
fn side_panel(
    view: &mut BevView,
    stepper: &Stepper,
    beam: &PlanBeam,
    point: Option<&PointGeometry>,
) {
    view.stepper = stepper.enabled;
    view.can_previous = stepper.can_previous;
    view.can_next = stepper.can_next;
    view.last = i32::try_from(stepper.count.saturating_sub(1)).unwrap_or(0);
    let Some(index) = stepper.index else {
        view.count = "of 0".into();
        return;
    };
    view.index = i32::try_from(index).unwrap_or(0);
    view.point = (index + 1).to_string().into();
    view.count = format!("of {}", stepper.count).into();
    view.tag_link = format!("Show control point {} in tag tree", index + 1).into();
    let Some(point) = point else {
        return;
    };
    view.weight = weight_text(point.cumulative_weight).into();
    view.jaw_x = jaw_text(point.jaws.map(|[x1, x2, _, _]| [x1, x2])).into();
    view.jaw_y = jaw_text(point.jaws.map(|[_, _, y1, y2]| [y1, y2])).into();
    view.open_leaves = open_leaves_text(&point_aperture(beam, point)).into();
}

/// The aperture of `beam` at `point`: within its jaws, or, without jaws
/// held, within no bound, so the leaves still draw.
fn point_aperture(beam: &PlanBeam, point: &PointGeometry) -> Aperture {
    let open = f64::MAX / 4.0;
    aperture(
        point.jaws.unwrap_or([-open, open, -open, open]),
        point.mlc.as_deref(),
        beam.mlc.as_ref(),
    )
}

/// What one picture of the beam's-eye view draws.
struct Picture<'a> {
    beam: &'a PlanBeam,
    point: &'a PointGeometry,
    structures: &'a [ProjectedStructure],
    fit: Fit,
    /// Physical pixels a logical one.
    scale: f32,
    /// Whether it starts clear, to lie over the DRR, rather than black.
    clear: bool,
}

/// `at` in the picture's pixels.
fn pixel(fit: &Fit, at: [f64; 2]) -> (f32, f32) {
    let (x, y) = fit.to_view(at);
    (x as f32, y as f32)
}

/// The beam's-eye view's picture, `width` × `height` physical pixels on
/// black, or clear over the DRR: the leaves, the structures, the jaws and
/// the crosshair, in that order.
fn picture(shown: &Picture<'_>, width: u32, height: u32) -> RgbaImage {
    let ground = if shown.clear { 0 } else { 255 };
    let mut image = RgbaImage {
        width,
        height,
        pixels: [0, 0, 0, ground].repeat((width * height) as usize),
    };
    let fit = &shown.fit;
    let scale = shown.scale;
    // The leaves: bars, a thin black gap between neighbours, each back to
    // the picture's edge however far the fit shows.
    let reach = fit.reach();
    for leaf in point_aperture(shown.beam, shown.point).leaves {
        let bar = leaf.bar_to(reach);
        let (left, top) = pixel(fit, [bar.x[0], bar.y[1]]);
        let (right, bottom) = pixel(fit, [bar.x[1], bar.y[0]]);
        let gap = 0.5 * scale;
        let (left, top, right, bottom) = if right - left > bottom - top {
            (left, top + gap, right, bottom - gap)
        } else {
            (left + gap, top, right - gap, bottom)
        };
        draw_rect(
            &mut image,
            &FilledRect {
                left,
                top,
                right,
                bottom,
                colour: LEAF_COLOUR,
            },
        );
    }
    // The structures.
    for structure in shown.structures {
        let [r, g, b] = structure.color;
        for (points, closed) in &structure.lines {
            draw_polyline(
                &mut image,
                &Polyline {
                    points: points.iter().map(|at| pixel(fit, *at)).collect(),
                    closed: *closed,
                    width: STRUCTURE_WIDTH * scale,
                    colour: [r, g, b, 255],
                },
            );
        }
    }
    // The jaws, dashed.
    if let Some([x1, x2, y1, y2]) = shown.point.jaws {
        let corners = [[x1, y1], [x2, y1], [x2, y2], [x1, y2]].map(|at| pixel(fit, at));
        for side in 0..4 {
            for dash in dashes(corners[side], corners[(side + 1) % 4], scale, JAWS_COLOUR) {
                draw_overlay(&mut image, &dash);
            }
        }
    }
    // The crosshair through the isocentre, and its ticks every centimetre
    // there.
    let (cx, cy) = pixel(fit, [0.0, 0.0]);
    let line = |image: &mut RgbaImage, from: (f32, f32), to: (f32, f32)| {
        draw_polyline(
            image,
            &Polyline {
                points: vec![from, to],
                closed: false,
                width: scale.max(1.0),
                colour: CROSSHAIR_COLOUR,
            },
        );
    };
    line(&mut image, (0.0, cy), (width as f32, cy));
    line(&mut image, (cx, 0.0), (cx, height as f32));
    let half = TICK_PX * scale / 2.0;
    let (reach_x, reach_y) = fit.reach();
    for x in ticks(reach_x) {
        let (at, _) = pixel(fit, [x, 0.0]);
        line(&mut image, (at, cy - half), (at, cy + half));
    }
    for y in ticks(reach_y) {
        let (_, at) = pixel(fit, [0.0, y]);
        line(&mut image, (cx - half, at), (cx + half, at));
    }
    image
}

/// Draws the beam's-eye view again in `window`, while it is the view shown;
/// otherwise nothing, as it is drawn when it is shown. With *Show DRR
/// background* on, the DRR first ([`super::drr`]), its picture over it.
pub(crate) fn draw_bev(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow) {
    if window.get_main_view() != MainView::BeamsEye {
        return;
    }
    let size = (window.get_bev_width(), window.get_bev_height());
    let scale = window.window().scale_factor();
    let layer = drr::prepare(&mut state.borrow_mut(), size, scale);
    #[cfg(not(target_arch = "wasm32"))]
    let drawn = drr::draw(state, layer);
    #[cfg(target_arch = "wasm32")]
    let drawn = drr::draw(state, window, layer);
    let fresh = drawn.fresh;
    let view = {
        let st = state.borrow();
        let mut view = st.bev_view_over(size, scale, drawn.image.is_some());
        drr::fill_view(&st, &mut view, drawn);
        view
    };
    window.set_bev(view);
    state.borrow_mut().bev_draws += 1;
    if fresh {
        drr::schedule_rate(state, window);
    }
}

/// Shows the beam's-eye view in `window`, on `selection` when given, the
/// beam and its control point, which every view then shows.
pub fn open_beam(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    selection: Option<BeamSelection>,
) {
    state.borrow_mut().set_bev_note(None);
    let changed =
        selection.is_some_and(|selection| state.borrow_mut().show_control_point(selection));
    window.set_main_view(MainView::BeamsEye);
    super::show_beams(&state.borrow(), window);
    if changed {
        // Every view draws the beam there, this one included.
        super::refresh(state, window);
    } else {
        draw_bev(state, window);
    }
}

/// Shows the beam's-eye view with `note` in place of a plan.
pub fn open_with_note(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, note: &str) {
    state.borrow_mut().set_bev_note(Some(note.to_owned()));
    window.set_main_view(MainView::BeamsEye);
    draw_bev(state, window);
}

/// The beam selector's segment `index`: that beam, at its first control
/// point, unless it is the beam shown already. Gives whether the selection
/// changed.
pub(crate) fn choose_beam(
    state: &Rc<RefCell<GraphicsState>>,
    window: &AppWindow,
    index: usize,
) -> bool {
    let changed = {
        let mut st = state.borrow_mut();
        if index >= st.beams.len() || st.beam_layers.selection().is_some_and(|s| s.beam == index) {
            false
        } else {
            st.select_beam(Some(BeamSelection {
                beam: index,
                control_point: 0,
            }))
        }
    };
    super::beams_changed(state, window, changed);
    if !changed {
        draw_bev(state, window);
    }
    changed
}

/// The slider picked control point `index` of the beam shown. Gives
/// whether it changed.
pub(crate) fn slide(state: &Rc<RefCell<GraphicsState>>, window: &AppWindow, index: usize) -> bool {
    let changed = state.borrow_mut().set_control_point(index);
    super::beams_changed(state, window, changed);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakePicker, SessionDir, exists, find, open_session};
    use crate::ui::Tokens;
    use sigiledit_model::FileId;
    use sigiledit_model::graphics::beam_geometry::plan_beams;
    use sigiledit_model::tags::NodePath;
    use slint::Model;

    /// The beam's-eye view's session (`test_corpus::bev_session`) at the
    /// minimum window, 1024 × 700: the small session, its plan given the
    /// arc `ARC` with an MLC layout. With the plan's file and its beams.
    fn bev_session(test: &str) -> (SessionDir, crate::Session, FileId, Vec<PlanBeam>) {
        let dir = SessionDir::with_files(test, test_corpus::bev_session(test_corpus::DEFAULT_SEED));
        let session = open_session(Rc::new(FakePicker::default()));
        session
            .window()
            .window()
            .set_size(slint::LogicalSize::new(1024.0, 700.0));
        session.window().show().expect("the window shows");
        session.open_paths(vec![dir.path("patient")]);
        let (plan, beams) = session
            .workspace()
            .files()
            .iter()
            .find_map(|open| {
                let beams = plan_beams(&open.file);
                beams
                    .iter()
                    .any(|beam| beam.label == test_corpus::STEPPING_BEAM)
                    .then_some((open.id, beams))
            })
            .expect("the plan with the arc");
        (dir, session, plan, beams)
    }

    /// Opens the beam's-eye view from row `path` of `plan` in the tag tree,
    /// through its context menu's Beam's-Eye View.
    fn open_from_tag_tree(session: &crate::Session, plan: FileId, path: &NodePath) {
        session.select_tag_row(plan, path);
        let row = session
            .window()
            .get_tag_rows()
            .iter()
            .find(|row| row.selected)
            .expect("the row is selected");
        assert!(row.can_open_beam, "the context menu offers it");
        session.window().invoke_tag_row_context_beams_eye(row.index);
    }

    /// The labels of the beam selector's segments, and the one chosen.
    fn selector(view: &BevView) -> (Vec<String>, Option<usize>) {
        let beams: Vec<BevBeam> = view.beams.iter().collect();
        (
            beams.iter().map(|beam| beam.label.to_string()).collect(),
            beams.iter().position(|beam| beam.chosen),
        )
    }

    /// The picture's pixels, RGB.
    fn pixels(view: &BevView) -> (u32, u32, Vec<[u8; 3]>) {
        let buffer = view.image.to_rgba8().expect("a picture");
        let pixels = buffer
            .as_slice()
            .iter()
            .map(|pixel| [pixel.r, pixel.g, pixel.b])
            .collect();
        (buffer.width(), buffer.height(), pixels)
    }

    fn count(pixels: &[[u8; 3]], colour: [u8; 4]) -> usize {
        pixels
            .iter()
            .filter(|pixel| **pixel == [colour[0], colour[1], colour[2]])
            .count()
    }

    /// Leaf pixels: the slate blue over black.
    fn leaves(pixels: &[[u8; 3]]) -> usize {
        pixels
            .iter()
            .filter(|[r, g, b]| *b > r.saturating_add(40) && g > r && *r > 40)
            .count()
    }

    fn legend(view: &BevView) -> Vec<(String, bool)> {
        view.legend
            .iter()
            .map(|entry| (entry.label.to_string(), entry.dashed))
            .collect()
    }

    // @req-11.12: opened from a beam in the tag tree, the view shows that
    // beam at its control point: the jaws, the MLC's leaves, the projected
    // structure with its legend, the crosshair, the angles and the scale,
    // on black, in both themes, at the minimum window.
    #[test]
    fn a_beam_opened_from_the_tag_tree_shows_its_aperture_structures_and_crosshair() {
        let (_dir, session, plan, beams) = bev_session("bev-open");
        let window = session.window();
        assert!(
            window.get_beams_eye_available(),
            "a plan with beams is open"
        );
        open_from_tag_tree(&session, plan, &beams[2].path);
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        // The Graphics tab chose the plan's CT, so the plan is shown.
        assert_eq!(session.graphics().beam_layers().plan(), Some(plan));
        assert_eq!(
            session.graphics().beam_layers().selection(),
            Some(BeamSelection {
                beam: 2,
                control_point: 0,
            })
        );
        let view = window.get_bev();
        assert_eq!(view.message, "");
        assert_eq!(
            selector(&view),
            (
                vec![
                    "1 \u{00B7} BEAM1".to_owned(),
                    "2 \u{00B7} BEAM2".to_owned(),
                    "3 \u{00B7} ARC".to_owned()
                ],
                Some(2)
            ),
            "every beam of the plan"
        );
        assert_eq!(
            (
                view.gantry.as_str(),
                view.collimator.as_str(),
                view.couch.as_str()
            ),
            ("180.0°", "30.0°", "0.0°")
        );
        assert!(!view.gantry_pending && !view.collimator_pending && !view.couch_pending);
        assert_eq!(view.scale, "SAD 1000 mm \u{00B7} ticks 1 cm at isocenter");
        assert_eq!((view.point.as_str(), view.count.as_str()), ("1", "of 5"));
        assert_eq!(view.weight, "0.0000");
        assert_eq!(view.jaw_x, "\u{2212}50.0 / 50.0");
        assert_eq!(view.jaw_y, "\u{2212}60.0 / 60.0");
        assert_eq!(view.open_leaves, "4 of 4 pairs");
        assert_eq!(view.tag_link, "Show control point 1 in tag tree");
        assert_eq!(view.pending, "");
        assert_eq!(legend(&view), [("Jaws".to_owned(), true)]);
        let rows: Vec<BevLegend> = view.legend_structures.iter().collect();
        assert_eq!(rows.len(), 1, "the structure set's structure");
        assert!(rows[0].visible && !rows[0].selected && rows[0].has_color);
        assert_eq!(rows[0].index, 0);
        assert!(view.structures_enabled);
        // The picture: black, with leaves, the dashed jaws and the
        // crosshair.
        let (width, height, drawn) = pixels(&view);
        assert!(width >= 360 && height > 300, "{width} × {height}");
        assert_eq!(drawn[0], [0, 0, 0], "the corner is black");
        assert!(leaves(&drawn) > 1000, "the leaves are drawn");
        assert!(count(&drawn, JAWS_COLOUR) > 50, "the jaws are drawn");
        assert!(
            count(&drawn, CROSSHAIR_COLOUR) > width as usize,
            "the crosshair"
        );
        let [r, g, b] = test_corpus_structure_colour(&session);
        assert!(drawn.contains(&[r, g, b]), "the structure in its colour");
        // The tag tree's selection is the beam's item.
        assert_eq!(
            session.selected_tag(),
            Some(beams[2].points[0].path.clone())
        );

        // The viewport stays black, its texts light, in both themes, and
        // it and the side panel fit the minimum window.
        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            assert_eq!(
                window.global::<Tokens>().get_viewport_black(),
                slint::Color::from_rgb_u8(0, 0, 0)
            );
            let viewport = find(window, "Beam's-eye viewport");
            assert!(viewport.size().width >= 360.0, "{:?}", viewport.size());
            let panel = find(window, "Control point");
            assert!(
                panel.absolute_position().x + panel.size().width <= 1024.0 + 0.5,
                "the side panel fits"
            );
            for label in [
                "Previous control point",
                "Next control point",
                "Legend",
                "Jaws",
            ] {
                assert!(exists(window, label), "{label}, dark {dark}");
            }
            let link = find(window, "Show control point 1 in tag tree");
            assert!(link.absolute_position().y + link.size().height <= 700.0);
        }
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    /// The colour of the small session's structure.
    fn test_corpus_structure_colour(session: &crate::Session) -> [u8; 3] {
        session
            .graphics()
            .structures()
            .iter()
            .find_map(|structure| structure.color)
            .expect("a structure with a colour")
    }

    // Stepping, by the buttons and the slider, shows each control point's
    // gantry, jaws and aperture, inherited values included, keeps the fit,
    // selects its item in the tag tree, and writes no tag.
    #[test]
    fn stepping_shows_each_control_points_aperture_jaws_and_gantry() {
        let (_dir, session, plan, beams) = bev_session("bev-step");
        let window = session.window();
        open_from_tag_tree(&session, plan, &beams[2].path);
        let first = window.get_bev();
        let view = |window: &AppWindow| window.get_bev();
        window.invoke_bev_step(true);
        let second = view(window);
        assert_eq!(second.gantry, "225.0°");
        assert_eq!(second.jaw_y, "\u{2212}60.0 / 60.0", "inherited");
        assert_eq!(second.open_leaves, "4 of 4 pairs", "inherited");
        assert!(second.can_previous && second.can_next);
        assert_eq!(
            session.selected_tag(),
            Some(beams[2].points[1].path.clone())
        );
        window.invoke_bev_step(true);
        let third = view(window);
        assert_eq!(third.gantry, "270.0°");
        assert_eq!(third.jaw_y, "\u{2212}40.0 / 40.0");
        assert_eq!(third.open_leaves, "2 of 4 pairs", "the middle pairs closed");
        assert_eq!(third.tag_link, "Show control point 3 in tag tree");
        // The aperture changed, and the view did not move: the crosshair is
        // where it was.
        let (_, _, before) = pixels(&first);
        let (width, _, after) = pixels(&third);
        assert!(leaves(&after) > leaves(&before), "two pairs closed");
        let crosshair_row = |drawn: &[[u8; 3]]| {
            drawn
                .chunks(width as usize)
                .position(|row| count(row, CROSSHAIR_COLOUR) * 2 > row.len())
        };
        assert_eq!(crosshair_row(&before), crosshair_row(&after));
        window.invoke_bev_step(false);
        assert_eq!(view(window).gantry, "225.0°");
        // The slider: the last control point, and no further.
        window.invoke_bev_slide(9);
        let last = view(window);
        assert_eq!((last.point.as_str(), last.gantry.as_str()), ("5", "0.0°"));
        assert!(!last.can_next);
        assert_eq!(
            session.selected_tag(),
            Some(beams[2].points[4].path.clone())
        );
        window.invoke_bev_step(true);
        assert_eq!(view(window).point, "5", "it stops at the last");
        // The Graphics tab's stepper is the same one.
        assert_eq!(
            window.get_graphics_control_point().label,
            "Control point 5 / 5"
        );
        // Its link shows the control point in the tag tree.
        window.invoke_bev_show_in_tags();
        assert_eq!(window.get_main_view(), MainView::Tags);
        assert_eq!(
            session.selected_tag(),
            Some(beams[2].points[4].path.clone())
        );
        assert!(
            session.workspace().pending().is_empty(),
            "stepping writes no tag"
        );
    }

    // Story 937: while the window is resized with the beam's-eye view
    // shown, it draws at most once a frame interval, though its viewport and
    // the Graphics tab's both change size at each step, and once more when
    // the size settles.
    #[test]
    fn a_window_resize_draws_the_beams_eye_view_once_a_frame_and_once_more_when_it_settles() {
        let (_dir, session, plan, beams) = bev_session("bev-resize");
        let window = session.window();
        open_from_tag_tree(&session, plan, &beams[2].path);
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        let now = Rc::new(std::cell::Cell::new(1_000.0));
        let clock = now.clone();
        session.set_graphics_clock(Rc::new(move || clock.get()));
        let before = session.graphics().bev_draws();

        // An edge drag: 50 steps of 4 px, 2 ms apart, over 100 ms.
        for step in 1..=50 {
            now.set(now.get() + 2.0);
            window
                .window()
                .set_size(slint::LogicalSize::new(1024.0 + 4.0 * step as f32, 700.0));
            slint::platform::update_timers_and_animations();
        }
        assert_eq!(
            session.graphics().bev_draws() - before,
            6,
            "once a frame interval: at 2, 20, 38, 56, 74 and 92 ms"
        );
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(17));
        slint::platform::update_timers_and_animations();
        assert_eq!(
            session.graphics().bev_draws() - before,
            7,
            "once more when the size settles"
        );
    }

    // Second review of PR 449: one change of the window's size with the
    // beam's-eye view shown, though its viewport and the Graphics tab's
    // both change, draws it once, and not again when the size settles.
    #[test]
    fn a_lone_window_resize_draws_the_beams_eye_view_once() {
        let (_dir, session, plan, beams) = bev_session("bev-lone-resize");
        let window = session.window();
        open_from_tag_tree(&session, plan, &beams[2].path);
        let now = Rc::new(std::cell::Cell::new(1_000.0));
        let clock = now.clone();
        session.set_graphics_clock(Rc::new(move || clock.get()));
        let before = session.graphics().bev_draws();
        window
            .window()
            .set_size(slint::LogicalSize::new(1_100.0, 700.0));
        slint::platform::update_timers_and_animations();
        assert_eq!(session.graphics().bev_draws() - before, 1);
        now.set(1_017.0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(17));
        slint::platform::update_timers_and_animations();
        assert_eq!(
            session.graphics().bev_draws() - before,
            1,
            "nothing was left undrawn"
        );
        assert!(!window.get_graphics_resizing());
    }

    // While the beam's-eye view is shown, a step, a beam chosen or the
    // slider moved draws it alone: the Graphics tab's 2D and 3D views,
    // hidden behind it, draw once when that tab shows again (PR 447).
    #[test]
    fn stepping_in_the_view_leaves_the_hidden_graphics_views_undrawn() {
        let (_dir, session, plan, beams) = bev_session("bev-hidden");
        let window = session.window();
        let draws = |session: &crate::Session| {
            (
                session.graphics_counts().view_draws,
                session.graphics().draws_3d(),
            )
        };
        // In the Graphics tab, a step draws its views.
        window.invoke_open_graphics();
        window.invoke_graphics_choose_series(0);
        session.select_tag_row(plan, &beams[2].points[0].path);
        window.invoke_open_graphics();
        let before = draws(&session);
        window.invoke_graphics_control_point_step(true);
        let after = draws(&session);
        assert!(
            after.0 > before.0 && after.1 > before.1,
            "a step in the Graphics tab draws its 2D and 3D views: {before:?}, {after:?}"
        );

        open_from_tag_tree(&session, plan, &beams[2].path);
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        let hidden = draws(&session);
        let bev_draws = session.graphics().bev_draws();
        window.invoke_bev_step(true);
        window.invoke_bev_step(false);
        window.invoke_bev_slide(3);
        window.invoke_bev_choose_beam(0);
        assert_eq!(
            draws(&session),
            hidden,
            "no 2D or 3D draw while the beam's-eye view is shown"
        );
        assert!(
            session.graphics().bev_draws() >= bev_draws + 4,
            "the beam's-eye view drew each time"
        );
        assert!(
            window.get_graphics_layers_3d().beam_selected,
            "the Layers panel follows the beam chosen"
        );

        // Back in the Graphics tab, its views draw once.
        window.invoke_open_graphics();
        let shown = draws(&session);
        assert!(
            shown.0 > hidden.0 && shown.1 > hidden.1,
            "the Graphics tab draws its views when shown again: {hidden:?}, {shown:?}"
        );
    }

    /// Turns the wheel over the side panel far enough to scroll it to its
    /// end, where the pending edit's note is: at the minimum window it is
    /// below the panel's fold.
    fn scroll_side_panel_down(window: &crate::ui::AppWindow) {
        use slint::platform::WindowEvent;
        let panel = find(window, "Control point");
        let (at, size) = (panel.absolute_position(), panel.size());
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
                delta_y: -2000.0,
            });
        slint::platform::update_timers_and_animations();
    }

    // The view draws the plan with its pending edits; a beam with one has
    // the note, and the edited angle is marked. Another beam has neither.
    #[test]
    fn a_pending_edit_shows_in_the_view_with_its_note() {
        let (_dir, session, plan, beams) = bev_session("bev-pending");
        let window = session.window();
        open_from_tag_tree(&session, plan, &beams[2].path);
        let steps = beams[2].points[0]
            .path
            .item_steps(&session.workspace().get(plan).unwrap().file)
            .unwrap();
        let edit = |tag: u32, value: &str| {
            session
                .apply(
                    sigiledit_model::CommandKind::SetValue,
                    vec![sigiledit_model::Edit::set_value(
                        plan,
                        sigiledit_model::ElementPath::nested(steps.clone(), tag),
                        value,
                    )],
                    sigiledit_model::Source::Agent,
                )
                .unwrap();
        };
        edit(sigiledit_model::rt::plan::COLLIMATOR_ANGLE, "40");
        let view = window.get_bev();
        assert_eq!(view.collimator, "40.0°", "drawn with the edit");
        assert!(view.collimator_pending && !view.gantry_pending && !view.couch_pending);
        assert_eq!(
            view.pending,
            "Beam 3 \u{00B7} ARC has a pending edit. The view shows the edited plan;"
        );
        scroll_side_panel_down(window);
        assert!(exists(window, "review in pending changes"));
        // The next control point inherits the edited collimator angle: still
        // marked; its own gantry angle is not.
        window.invoke_bev_step(true);
        let next = window.get_bev();
        assert_eq!(
            (next.collimator.as_str(), next.gantry.as_str()),
            ("40.0°", "225.0°")
        );
        assert!(next.collimator_pending && !next.gantry_pending);
        // Another beam has no pending edit: no note.
        window.invoke_bev_choose_beam(0);
        let other = window.get_bev();
        assert_eq!(other.pending, "");
        assert!(!exists(window, "review in pending changes"));
        // BEAM1 has no couch angle or isocentre: nothing to draw, said why.
        assert_eq!(other.message, no_geometry_text(0));
        // The note's link shows the pending changes.
        window.invoke_bev_choose_beam(2);
        scroll_side_panel_down(window);
        find(window, "review in pending changes").invoke_accessible_default_action();
        assert_eq!(window.get_main_view(), MainView::Tags);
        assert!(!window.get_inspector_collapsed());
        assert_eq!(
            session.workspace().pending().len(),
            1,
            "the view edited nothing"
        );
    }

    // The RTPLAN view's BEV buttons and the 3D view's Plan section open it
    // on their beam too.
    #[test]
    fn the_rtplan_view_and_the_3d_view_open_it_on_their_beam() {
        let (_dir, session, plan, beams) = bev_session("bev-entries");
        let window = session.window();
        // The plan in the tag tree, so the inspector shows its RTPLAN view.
        session.select_tag_row(plan, &beams[0].path);
        window.set_main_view(MainView::Tags);
        let rows: Vec<String> = window
            .get_plan_rows()
            .iter()
            .map(|row| row.title.to_string())
            .collect();
        let arc = rows
            .iter()
            .position(|title| title.ends_with("ARC"))
            .expect("the arc's row");
        window.invoke_plan_row_beams_eye(arc as i32);
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        assert_eq!(selector(&window.get_bev()).1, Some(2));
        assert_eq!(
            session.selected_tag(),
            Some(beams[2].points[0].path.clone())
        );
        // From the 3D view: the beam selected there.
        window.invoke_bev_slide(2);
        window.set_main_view(MainView::Graphics);
        assert!(window.get_graphics_layers_3d().beam_selected);
        window.invoke_graphics_plan_beams_eye();
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        assert_eq!(window.get_bev().point, "3");
        assert_eq!(
            session.selected_tag(),
            Some(beams[2].points[2].path.clone())
        );
        // The menu item and the tab open it on the beam selected.
        window.set_main_view(MainView::Tags);
        window.invoke_open_beams_eye();
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        assert_eq!(window.get_bev().point, "3");
    }

    /// The picture's leaves, jaws, crosshair and structure, on black.
    fn assert_aperture_drawn(session: &crate::Session, view: &BevView) {
        let (width, _, drawn) = pixels(view);
        assert_eq!(drawn[0], [0, 0, 0], "the corner is black");
        assert!(leaves(&drawn) > 1000, "the leaves are drawn");
        assert!(count(&drawn, JAWS_COLOUR) > 50, "the jaws are drawn");
        assert!(
            count(&drawn, CROSSHAIR_COLOUR) > width as usize,
            "the crosshair"
        );
        let [r, g, b] = test_corpus_structure_colour(session);
        assert!(drawn.contains(&[r, g, b]), "the structure in its colour");
    }

    // @req-11.13 @req-1.14: with the DRR off, or on with no graphics
    // adapter (the unit tier opens none), the view draws the jaws, the
    // leaves, the structure and the crosshair on black as without it; the
    // checkbox is disabled with the reason, the header reads *DRR – fps*,
    // and the DRR's controls fit the minimum window in both themes.
    #[test]
    fn without_the_drr_the_view_still_shows_its_aperture_structures_and_crosshair() {
        use sigiledit_model::graphics::drr::{IDLE_RATE_TEXT, Unavailable};

        let (_dir, session, plan, beams) = bev_session("bev-drr-off");
        let window = session.window();
        open_from_tag_tree(&session, plan, &beams[2].path);
        let off = window.get_bev();
        assert!(!off.drr_show && !off.drr_shown, "off at first");
        assert!(
            off.drr_enabled,
            "it can be turned on: the renderer starts then"
        );
        assert_eq!(off.drr_reason, "");
        assert_eq!(off.drr_rate, IDLE_RATE_TEXT);
        assert_aperture_drawn(&session, &off);

        window.invoke_bev_drr_show(true);
        let unavailable = window.get_bev();
        assert!(!unavailable.drr_enabled);
        assert_eq!(unavailable.drr_reason, Unavailable::NoAdapter.reason());
        assert!(!unavailable.drr_shown, "no DRR layer");
        assert_eq!(unavailable.drr_rate, IDLE_RATE_TEXT);
        assert_aperture_drawn(&session, &unavailable);
        assert_eq!(
            pixels(&unavailable),
            pixels(&off),
            "the picture as without it"
        );
        assert_eq!(session.graphics().drr_renders(), 0);
        // Stepping still draws, without it.
        window.invoke_bev_step(true);
        assert_eq!(window.get_bev().gantry, "225.0°");
        assert_eq!(window.get_bev().drr_reason, Unavailable::NoAdapter.reason());

        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            for label in [
                "DRR",
                "Bone",
                "Soft tissue",
                "Both",
                "Contrast",
                "Brightness",
                "HU minimum",
                "HU maximum",
                "Show DRR background",
                Unavailable::NoAdapter.reason(),
            ] {
                assert!(exists(window, label), "{label}, dark {dark}");
            }
            let rate = find(window, "DRR redraw rate DRR \u{2013} fps");
            assert!(rate.absolute_position().x + rate.size().width <= 1024.0 + 0.5);
            assert!(rate.absolute_position().y < 120.0, "in the header");
            let section = find(window, "DRR");
            assert!(
                section.absolute_position().x + section.size().width <= 1024.0 + 0.5,
                "the DRR section fits"
            );
            let viewport = find(window, "Beam's-eye viewport");
            assert!(viewport.size().width >= 360.0, "{:?}", viewport.size());
        }
        assert!(
            session.workspace().pending().is_empty(),
            "nothing is edited"
        );
    }

    // @req-11.13: the DRR's controls: a preset writes its window into the
    // HU fields, exactly one chosen; the fields take two numbers, the
    // minimum below, else say why and keep what they had; the sliders stay
    // within 0 to 100. None edits a tag.
    #[test]
    fn the_drr_controls_set_its_preset_window_and_sliders() {
        use sigiledit_model::graphics::drr::HuError;

        let (_dir, session, plan, beams) = bev_session("bev-drr-controls");
        let window = session.window();
        open_from_tag_tree(&session, plan, &beams[2].path);
        let fields = |window: &AppWindow| {
            let view = window.get_bev();
            (
                view.drr_preset,
                view.drr_min.to_string(),
                view.drr_max.to_string(),
            )
        };
        assert_eq!(fields(window), (0, "150".to_owned(), "3000".to_owned()));
        window.invoke_bev_drr_preset(1);
        assert_eq!(
            fields(window),
            (1, "\u{2212}100".to_owned(), "300".to_owned())
        );
        window.invoke_bev_drr_preset(7);
        assert_eq!(fields(window).0, 1, "no such preset: unchanged");
        window.invoke_bev_drr_range("-50".into(), "250".into());
        assert_eq!(
            fields(window),
            (1, "\u{2212}50".to_owned(), "250".to_owned()),
            "the preset stays chosen"
        );
        assert_eq!(window.get_bev().drr_error, "");
        window.invoke_bev_drr_range("300".into(), "250".into());
        assert_eq!(window.get_bev().drr_error, HuError::NotBelow.message());
        assert!(exists(window, HuError::NotBelow.message()));
        assert_eq!(
            fields(window),
            (1, "\u{2212}50".to_owned(), "250".to_owned()),
            "kept"
        );
        window.invoke_bev_drr_preset(2);
        assert_eq!(
            fields(window),
            (2, "\u{2212}100".to_owned(), "3000".to_owned())
        );
        assert_eq!(window.get_bev().drr_error, "", "a preset clears the error");
        window.invoke_bev_drr_contrast(140.0);
        window.invoke_bev_drr_brightness(-5.0);
        let view = window.get_bev();
        assert_eq!((view.drr_contrast, view.drr_brightness), (100.0, 0.0));
        let settings = *session.graphics().drr_settings();
        assert_eq!(
            (settings.preset, settings.hu_min, settings.hu_max),
            (sigiledit_model::graphics::drr::Preset::Both, -100.0, 3000.0)
        );
        assert!(
            session.workspace().pending().is_empty(),
            "the DRR's controls edit no tag"
        );
    }

    // PR 447's review: a fit has no widest, so a leaf's bar 200 mm long
    // could end inside the picture. With jaws 400 mm either way the
    // picture shows 460 mm, and each leaf is drawn back to its edge.
    #[test]
    fn the_leaves_reach_the_pictures_edge_in_a_wide_fit() {
        use sigiledit_model::rt::plan::{MlcDevice, MlcKind};
        use sigiledit_model::tags::path::Part;

        let path = NodePath::top(Part::Body, 0, 0x300A_00B0);
        let point = PointGeometry {
            path: path.clone(),
            angles: None,
            geometry: None,
            jaws: Some([-400.0, 400.0, -400.0, 400.0]),
            held: Default::default(),
            mlc: Some(vec![-10.0, -10.0, 10.0, 10.0]),
            cumulative_weight: None,
        };
        let beam = PlanBeam {
            label: "WIDE".to_owned(),
            number: None,
            path,
            points: vec![point.clone()],
            mlc: Some(MlcDevice {
                kind: MlcKind::X,
                boundaries: Some(vec![-20.0, 0.0, 20.0]),
            }),
            position: Default::default(),
        };
        let (width, height) = (400, 400);
        let fit = Fit::for_beam(&beam, f64::from(width), f64::from(height));
        assert!(fit.reach().0 > 400.0, "the fit shows past the jaws");
        let drawn = picture(
            &Picture {
                beam: &beam,
                point: &point,
                structures: &[],
                fit,
                scale: 1.0,
                clear: false,
            },
            width,
            height,
        );
        let at = |x: u32, y: u32| {
            let i = ((y * width + x) * 4) as usize;
            [drawn.pixels[i], drawn.pixels[i + 1], drawn.pixels[i + 2]]
        };
        let is_leaf = |[r, g, b]: [u8; 3]| b > r.saturating_add(40) && g > r && r > 40;
        // A row through the upper pair, 15 mm above the isocentre, clear
        // of the dashed jaws, the crosshair and its ticks.
        let (_, row) = fit.to_view([0.0, 15.0]);
        let row = row as u32;
        assert!(is_leaf(at(0, row)), "bank A reaches the left edge");
        assert!(is_leaf(at(width - 1, row)), "bank B reaches the right edge");
        assert_eq!(at(width / 2 + 2, row), [0, 0, 0], "open between the tips");
    }

    // With no plan open, the menu item is disabled and the view says so.
    #[test]
    fn with_no_plan_the_view_says_so() {
        let dir = SessionDir::empty("bev-none");
        let session = open_session(Rc::new(FakePicker::default()));
        session.open_paths(vec![dir.path("")]);
        let window = session.window();
        assert!(!window.get_beams_eye_available());
        window.invoke_open_beams_eye();
        assert_eq!(window.get_main_view(), MainView::BeamsEye);
        let view = window.get_bev();
        assert_eq!(view.message, NO_PLAN_TEXT);
        assert_eq!(view.beams.row_count(), 0);
        assert!(!view.stepper);
    }

    #[test]
    fn the_pending_marks_answer_for_beams_and_control_points_they_have() {
        let pending = PlanPending {
            beams: vec![false, true],
            angles: vec![vec![], vec![[true, false, false]]],
        };
        assert!(pending.beam(1) && !pending.beam(0) && !pending.beam(5));
        let at = |beam, control_point| BeamSelection {
            beam,
            control_point,
        };
        assert_eq!(pending.angles_at(at(1, 0)), [true, false, false]);
        assert_eq!(pending.angles_at(at(1, 3)), [false; 3]);
        assert_eq!(pending.angles_at(at(0, 0)), [false; 3]);
        assert_eq!(
            no_geometry_text(2),
            "Control point 3 has no gantry angle, couch angle or isocenter in force: nothing to draw."
        );
    }
}
