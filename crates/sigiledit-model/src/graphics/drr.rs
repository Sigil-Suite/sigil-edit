// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The beam's-eye view's DRR background (requirement 11.13, SE-79): a
//! simulated X-ray through the CT from the beam's source, worked out without
//! a UI or a GPU so every rule has a unit test. `sigiledit-render` casts the
//! rays on the GPU from what is worked out here.
//!
//! - [`Preset`] and [`preset_window`]: the side panel's *Bone*, *Soft
//!   tissue* and *Both*, each an HU window.
//! - [`DrrSettings`]: the side panel's controls. Exactly one preset is
//!   always chosen; choosing one writes its window into the *HU minimum*
//!   and *HU maximum* fields ([`DrrSettings::choose_preset`]), and editing
//!   the fields by hand keeps the preset chosen ([`DrrSettings::set_hu_text`],
//!   which takes only two finite numbers, the minimum below the maximum).
//!   *Contrast* and *Brightness* are kept within [`SLIDER_MIN`] to
//!   [`SLIDER_MAX`].
//! - [`drr_rays`]: each pixel's ray, in perspective from the source at the
//!   plan's Source-Axis Distance, through the field's plane at the
//!   isocentre, built on the beam's geometry ([`BeamGeometry`],
//!   [`eye_frame`]) so the gantry, collimator and couch all turn it. A
//!   pixel maps to the isocentre's plane as the beam's-eye view's [`Fit`]
//!   does, so the DRR lies under the jaws, structures and crosshair. Each
//!   ray is sampled by depth along the central axis, through the depths the
//!   CT's box spans.
//! - [`hu_weight`] and [`tone`]: a sample's weight is its HU's place in the
//!   window, 0 to 1; a ray's weights times the path length they stand for
//!   add up to its integral, in mm, which [`tone`] makes a grey: `1 −
//!   e^(−gain × integral)` plus the brightness, 0 to 1. Bone is bright.
//! - [`RateMeter`]: the header's *DRR 14 fps*, the redraws of the last
//!   second, from times it is given.
//! - [`Unavailable`]: why the DRR cannot be drawn, said beside its
//!   checkbox; [`series_note`]: what it says when the series it is drawn
//!   through is not the plan's CT.
//!
//! Pure functions: nothing here changes a file.

use std::collections::VecDeque;

use super::beam_geometry::{BeamGeometry, eye_frame};
use super::bev::{Fit, MIN_DEPTH_MM};
use super::format_number;
use super::scene3d::volume_grid::VolumeGrid;
use super::volume::{Vec3, add_scaled, dot, sub};

/// The DRR's HU-range presets: the side panel's segments, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Bone only.
    #[default]
    Bone,
    /// Soft tissue.
    SoftTissue,
    /// Soft tissue and bone.
    Both,
}

impl Preset {
    /// Every preset, in the side panel's order.
    pub const ALL: [Preset; 3] = [Preset::Bone, Preset::SoftTissue, Preset::Both];

    /// Its segment's label.
    pub fn label(self) -> &'static str {
        match self {
            Preset::Bone => "Bone",
            Preset::SoftTissue => "Soft tissue",
            Preset::Both => "Both",
        }
    }

    /// Its place in [`Preset::ALL`].
    pub fn index(self) -> usize {
        match self {
            Preset::Bone => 0,
            Preset::SoftTissue => 1,
            Preset::Both => 2,
        }
    }

    /// The preset at `index` of [`Preset::ALL`].
    pub fn from_index(index: usize) -> Option<Preset> {
        Preset::ALL.get(index).copied()
    }
}

/// An HU range: the values a DRR weighs from 0 at `min` to 1 at `max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HuWindow {
    /// Weighed 0 at and below it.
    pub min: f64,
    /// Weighed 1 at and above it.
    pub max: f64,
}

/// The HU window of `preset`: *Bone* 150 to 3000 (the design's board),
/// *Soft tissue* −100 to 300 and *Both* −100 to 3000.
pub fn preset_window(preset: Preset) -> HuWindow {
    match preset {
        Preset::Bone => HuWindow {
            min: 150.0,
            max: 3000.0,
        },
        Preset::SoftTissue => HuWindow {
            min: -100.0,
            max: 300.0,
        },
        Preset::Both => HuWindow {
            min: -100.0,
            max: 3000.0,
        },
    }
}

/// The *Contrast* and *Brightness* sliders' least value.
pub const SLIDER_MIN: f64 = 0.0;

/// Their greatest.
pub const SLIDER_MAX: f64 = 100.0;

/// *Contrast* at first: a little above the middle, as on the board.
pub const DEFAULT_CONTRAST: f64 = 60.0;

/// *Brightness* at first: the middle, which adds nothing.
pub const DEFAULT_BRIGHTNESS: f64 = 50.0;

/// The integral, in mm of fully weighed tissue, that [`tone`] takes to
/// `1 − 1/e` at the middle contrast.
pub const TONE_MM: f64 = 40.0;

/// How many times the gain doubles from the middle of the *Contrast*
/// slider to its end, either way.
const CONTRAST_DOUBLINGS: f64 = 2.0;

/// The side panel's DRR controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrrSettings {
    /// *Show DRR background*.
    pub show: bool,
    /// The preset chosen: always one.
    pub preset: Preset,
    /// *Contrast*, [`SLIDER_MIN`] to [`SLIDER_MAX`].
    pub contrast: f64,
    /// *Brightness*, [`SLIDER_MIN`] to [`SLIDER_MAX`].
    pub brightness: f64,
    /// *HU minimum*.
    pub hu_min: f64,
    /// *HU maximum*: above *HU minimum*.
    pub hu_max: f64,
}

impl Default for DrrSettings {
    /// Off, *Bone* with its window, the middle contrast and brightness.
    fn default() -> Self {
        let window = preset_window(Preset::Bone);
        DrrSettings {
            show: false,
            preset: Preset::Bone,
            contrast: DEFAULT_CONTRAST,
            brightness: DEFAULT_BRIGHTNESS,
            hu_min: window.min,
            hu_max: window.max,
        }
    }
}

/// Why the HU fields' text was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HuError {
    /// *HU minimum* is not a finite number.
    Minimum,
    /// *HU maximum* is not a finite number.
    Maximum,
    /// The minimum is not below the maximum.
    NotBelow,
}

impl HuError {
    /// What the side panel says.
    pub fn message(self) -> &'static str {
        match self {
            HuError::Minimum => "HU minimum must be a number.",
            HuError::Maximum => "HU maximum must be a number.",
            HuError::NotBelow => "HU minimum must be below HU maximum.",
        }
    }
}

/// `text` as an HU value: a finite number, a true minus sign (U+2212)
/// taken as `-`.
fn parse_hu(text: &str) -> Option<f64> {
    let value: f64 = text.trim().replace('\u{2212}', "-").parse().ok()?;
    value.is_finite().then_some(value)
}

/// `value` as an HU field shows it: whole numbers without decimals, else
/// one, with a true minus sign.
pub fn hu_text(value: f64) -> String {
    let decimals = if (value - value.round()).abs() < 1e-9 {
        0
    } else {
        1
    };
    format_number(value, decimals)
}

/// `value` within the sliders' range; the middle for a value that is not a
/// number.
fn slider(value: f64) -> f64 {
    if value.is_nan() {
        return (SLIDER_MIN + SLIDER_MAX) / 2.0;
    }
    value.clamp(SLIDER_MIN, SLIDER_MAX)
}

impl DrrSettings {
    /// Chooses `preset`, writing its window into the HU fields. Gives
    /// whether anything changed.
    pub fn choose_preset(&mut self, preset: Preset) -> bool {
        let window = preset_window(preset);
        let before = *self;
        self.preset = preset;
        self.hu_min = window.min;
        self.hu_max = window.max;
        *self != before
    }

    /// Sets *Contrast*, kept within the slider's range. Gives whether it
    /// changed.
    pub fn set_contrast(&mut self, value: f64) -> bool {
        let value = slider(value);
        let changed = value != self.contrast;
        self.contrast = value;
        changed
    }

    /// Sets *Brightness*, kept within the slider's range. Gives whether it
    /// changed.
    pub fn set_brightness(&mut self, value: f64) -> bool {
        let value = slider(value);
        let changed = value != self.brightness;
        self.brightness = value;
        changed
    }

    /// Takes the HU fields' text, `min` and `max`: both finite numbers,
    /// `min` below `max`; otherwise nothing changes and the error says why.
    /// The preset stays chosen. Gives whether anything changed.
    pub fn set_hu_text(&mut self, min: &str, max: &str) -> Result<bool, HuError> {
        let low = parse_hu(min).ok_or(HuError::Minimum)?;
        let high = parse_hu(max).ok_or(HuError::Maximum)?;
        if low >= high {
            return Err(HuError::NotBelow);
        }
        let changed = (low, high) != (self.hu_min, self.hu_max);
        self.hu_min = low;
        self.hu_max = high;
        Ok(changed)
    }

    /// The HU window the fields hold.
    pub fn window(&self) -> HuWindow {
        HuWindow {
            min: self.hu_min,
            max: self.hu_max,
        }
    }

    /// The gain [`tone`] gives an integral, per mm: 1 / [`TONE_MM`] at the
    /// middle of *Contrast*, doubling [`CONTRAST_DOUBLINGS`] times to
    /// either end.
    pub fn gain_per_mm(&self) -> f64 {
        let middle = (SLIDER_MIN + SLIDER_MAX) / 2.0;
        let from_middle = (slider(self.contrast) - middle) / (SLIDER_MAX - middle);
        2f64.powf(from_middle * CONTRAST_DOUBLINGS) / TONE_MM
    }

    /// What *Brightness* adds to each grey: nothing at the middle, −0.5 to
    /// 0.5 at the ends.
    pub fn offset(&self) -> f64 {
        let middle = (SLIDER_MIN + SLIDER_MAX) / 2.0;
        (slider(self.brightness) - middle) / (SLIDER_MAX - SLIDER_MIN)
    }
}

/// The weight of a sample of `hu` in `window`: 0 at and below its minimum,
/// 1 at and above its maximum, linear between.
pub fn hu_weight(hu: f64, window: HuWindow) -> f64 {
    let span = window.max - window.min;
    if span.is_nan() || span <= 0.0 || hu.is_nan() {
        return 0.0;
    }
    ((hu - window.min) / span).clamp(0.0, 1.0)
}

/// The grey, 0 to 1, of a ray whose weighed path is `integral_mm`, as
/// `settings` set it: see the module documentation.
pub fn tone(integral_mm: f64, settings: &DrrSettings) -> f64 {
    let integral = if integral_mm.is_nan() {
        0.0
    } else {
        integral_mm.max(0.0)
    };
    (1.0 - (-settings.gain_per_mm() * integral).exp() + settings.offset()).clamp(0.0, 1.0)
}

/// The most samples a DRR ray takes: a longer ray is sampled more
/// coarsely.
pub const MAX_DRR_SAMPLES: u32 = 1024;

/// The least step between a ray's samples, in mm of depth.
pub const MIN_STEP_MM: f64 = 1.0;

/// The largest side of a DRR image, in pixels: the viewport shows it
/// scaled, so the ray-cast's cost stays bounded on a large screen.
pub const DRR_MAX_SIDE: u32 = 512;

/// The size of a DRR drawn for a picture of `width` × `height` pixels: the
/// same, or scaled down to [`DRR_MAX_SIDE`] along its longer side, at least
/// one pixel each way.
pub fn drr_size(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= DRR_MAX_SIDE {
        return (width, height);
    }
    let scale = f64::from(DRR_MAX_SIDE) / f64::from(longest);
    let scaled = |side: u32| ((f64::from(side) * scale).round() as u32).clamp(1, DRR_MAX_SIDE);
    (scaled(width), scaled(height))
}

/// Every pixel's ray of a DRR: see the module documentation. Pixel
/// coordinates run from the image's top-left corner, a pixel's centre at
/// `x + ½`, `y + ½`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrrRays {
    /// The source, in LPS mm.
    pub source: Vec3,
    /// The point of the isocentre's plane at the image's top-left corner,
    /// in LPS mm.
    pub origin: Vec3,
    /// One pixel to the right along the isocentre's plane, in LPS mm.
    pub across: Vec3,
    /// One pixel down.
    pub down: Vec3,
    /// The same in the plane's own mm, X across and Y up the beam's-eye
    /// view from the isocentre: X at the image's left edge and per pixel,
    /// then Y at its top edge and per pixel.
    pub plane: [f64; 4],
    /// The Source-Axis Distance, in mm.
    pub sad: f64,
    /// The depth along the central axis of the first sample less half a
    /// step, in mm from the source.
    pub near: f64,
    /// The step between samples, in mm of depth.
    pub step: f64,
    /// The samples each ray takes.
    pub count: u32,
    /// The patient-to-voxel map: rows of the matrix that takes `point −
    /// grid origin` to voxels, then the grid's origin.
    pub to_voxel: ([Vec3; 3], Vec3),
}

impl DrrRays {
    /// `point`, LPS mm, in the grid's voxels (centres at whole numbers).
    pub fn voxel(&self, point: Vec3) -> [f64; 3] {
        let (rows, origin) = self.to_voxel;
        let local = sub(point, origin);
        rows.map(|row| dot(row, local))
    }

    /// Where the ray through pixel coordinates `x`, `y` crosses the
    /// isocentre's plane, in LPS mm.
    pub fn plane_point(&self, x: f64, y: f64) -> Vec3 {
        add_scaled(add_scaled(self.origin, self.across, x), self.down, y)
    }

    /// The point of the ray through `x`, `y` at `depth` mm along the central
    /// axis from the source, in LPS mm: on the isocentre's plane at the
    /// Source-Axis Distance.
    pub fn ray_point(&self, x: f64, y: f64, depth: f64) -> Vec3 {
        let towards = sub(self.plane_point(x, y), self.source);
        add_scaled(self.source, towards, depth / self.sad)
    }

    /// How far along the ray through `x`, `y` one mm of depth goes, in mm:
    /// 1 on the central axis, more off it.
    pub fn path_per_depth(&self, x: f64, y: f64) -> f64 {
        let [u0, du, v0, dv] = self.plane;
        let (u, v) = (u0 + du * x, v0 + dv * y);
        (1.0 + (u * u + v * v) / (self.sad * self.sad)).sqrt()
    }
}

/// The rays of a DRR `width` × `height` pixels through `grid`, seen from
/// the source of `geometry`, laid over a beam's-eye view picture that `fit`
/// maps: see the module documentation. `None` with no size, a grid whose
/// axes are flat, or a grid wholly at or behind the source.
pub fn drr_rays(
    geometry: &BeamGeometry,
    grid: &VolumeGrid,
    fit: &Fit,
    width: u32,
    height: u32,
) -> Option<DrrRays> {
    let positive = |value: f64| value > 0.0;
    if width == 0 || height == 0 || !positive(fit.scale) || !positive(geometry.sad) {
        return None;
    }
    let inverse = grid.inverse()?;
    let frame = eye_frame(geometry);
    // The picture's pixels per DRR pixel, each way, then the inverse of
    // `Fit::to_view`.
    let (picture_width, picture_height) = fit.size;
    let per_x = picture_width / f64::from(width);
    let per_y = picture_height / f64::from(height);
    let plane = [
        -picture_width / 2.0 / fit.scale,
        per_x / fit.scale,
        picture_height / 2.0 / fit.scale,
        -per_y / fit.scale,
    ];
    let origin = add_scaled(
        add_scaled(geometry.isocentre, frame.x, plane[0]),
        frame.y,
        plane[2],
    );
    let across = frame.x.map(|v| v * plane[1]);
    let down = frame.y.map(|v| v * plane[3]);
    // The depths the grid's box spans.
    let (mut nearest, mut furthest) = (f64::INFINITY, f64::NEG_INFINITY);
    for corner in 0..8 {
        let at = |bit: usize, axis: usize| {
            if corner & bit == 0 {
                -0.5
            } else {
                grid.size[axis] as f64 - 0.5
            }
        };
        let depth = geometry.depth_of(grid.to_patient([at(1, 0), at(2, 1), at(4, 2)]));
        nearest = nearest.min(depth);
        furthest = furthest.max(depth);
    }
    let near = nearest.max(MIN_DEPTH_MM);
    let span = furthest - near;
    if !span.is_finite() || span <= 0.0 {
        return None;
    }
    let step = grid.smallest_step().max(MIN_STEP_MM);
    let count = ((span / step).ceil() as u32).clamp(1, MAX_DRR_SAMPLES);
    Some(DrrRays {
        source: geometry.source,
        origin,
        across,
        down,
        plane,
        sad: geometry.sad,
        near,
        step: span / f64::from(count),
        count,
        to_voxel: (inverse, grid.origin),
    })
}

/// How long the redraw rate looks back, in seconds.
pub const RATE_WINDOW_S: f64 = 1.0;

/// The header's readout with no rate to show: idle, off or unavailable.
pub const IDLE_RATE_TEXT: &str = "DRR \u{2013} fps";

/// Counts the DRR's redraws, for the header's *DRR 14 fps*: the redraws
/// that ended within the last [`RATE_WINDOW_S`], at least two of them.
/// Its times are given, in seconds, so it needs no clock of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RateMeter {
    /// The times of the redraws still in the window, oldest first.
    times: VecDeque<f64>,
}

impl RateMeter {
    /// Notes a redraw that ended at `time`.
    pub fn record(&mut self, time: f64) {
        if !time.is_finite() {
            return;
        }
        self.times.push_back(time);
        while self
            .times
            .front()
            .is_some_and(|oldest| *oldest <= time - RATE_WINDOW_S)
        {
            self.times.pop_front();
        }
    }

    /// The redraws in the second up to `now`; `None` under two.
    pub fn rate(&self, now: f64) -> Option<usize> {
        let count = self
            .times
            .iter()
            .filter(|time| **time > now - RATE_WINDOW_S && **time <= now)
            .count();
        (count >= 2).then_some(count)
    }

    /// The header's readout at `now`: *DRR 14 fps*, or [`IDLE_RATE_TEXT`].
    pub fn text(&self, now: f64) -> String {
        self.rate(now).map_or_else(
            || IDLE_RATE_TEXT.to_owned(),
            |rate| format!("DRR {rate} fps"),
        )
    }

    /// Forgets every redraw.
    pub fn clear(&mut self) {
        self.times.clear();
    }
}

/// Why the DRR cannot be drawn: *Show DRR background* is disabled, with
/// the reason beside it, and the rest of the beam's-eye view draws as it
/// does without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No beam is drawn: no plan, no beam chosen, or a note in its place.
    NoBeam,
    /// No graphics adapter, or in the browser no WebGPU.
    NoAdapter,
    /// The series the plan is shown on is not a CT.
    NotCt,
    /// The CT's pixels are still loading.
    Loading,
    /// The CT's pixels could not be read.
    NoPixels,
    /// The frame-of-reference check does not draw the plan on the series.
    FrameMismatch,
    /// No gantry angle, couch angle or isocentre at the control point.
    NoGeometry,
    /// The CT could not be put on the graphics device.
    UploadFailed,
    /// The graphics device failed to draw the DRR asked for: this beam,
    /// control point and settings. Another may still draw, so *Show DRR
    /// background* stays enabled ([`Unavailable::disables`]).
    RenderFailed,
}

impl Unavailable {
    /// What the side panel says.
    pub fn reason(self) -> &'static str {
        match self {
            Unavailable::NoBeam => "No beam is shown.",
            Unavailable::NoAdapter => "No graphics adapter: the DRR needs one.",
            Unavailable::NotCt => "The DRR needs a CT: the plan is shown on another modality.",
            Unavailable::Loading => "The CT is still loading.",
            Unavailable::NoPixels => "The CT's pixels could not be read.",
            Unavailable::FrameMismatch => "The plan is not drawn on this series.",
            Unavailable::NoGeometry => "No beam geometry at this control point.",
            Unavailable::UploadFailed => "The CT is too large for the graphics device.",
            Unavailable::RenderFailed => "The graphics device could not draw this DRR.",
        }
    }

    /// Whether *Show DRR background* is disabled for it: every reason but a
    /// failed render, which is of one picture, not of the DRR.
    pub fn disables(self) -> bool {
        self != Unavailable::RenderFailed
    }
}

/// What the side panel says while the DRR is drawn through a series that
/// is not the plan's CT, which is open: the Graphics tab is on another.
pub const OTHER_SERIES_NOTE: &str =
    "Drawn through the series chosen in Graphics, not the plan's CT.";

/// What the side panel says while the DRR is drawn through the Graphics
/// tab's series because the plan's CT is not among the open series.
pub const CT_NOT_OPEN_NOTE: &str =
    "The plan's CT is not open: drawn through the series chosen in Graphics.";

/// What the DRR says of the series it is drawn through, the Graphics tab's,
/// whose Series Instance UID is `shown`: nothing when it is the plan's CT,
/// `plan` (the image series the plan's structure set was drawn on); else
/// [`OTHER_SERIES_NOTE`] when that CT is `open`, or [`CT_NOT_OPEN_NOTE`]
/// when it is not, or the plan names none.
pub fn series_note(plan: Option<&str>, shown: &str, open: bool) -> Option<&'static str> {
    match plan {
        Some(plan) if plan == shown => None,
        Some(_) if open => Some(OTHER_SERIES_NOTE),
        _ => Some(CT_NOT_OPEN_NOTE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::beam_geometry::{Angles, DEFAULT_SAD, PatientPosition, beam_geometry};
    use crate::graphics::bev::project_point;
    use crate::graphics::volume::cross;

    fn close(a: Vec3, b: Vec3, tolerance: f64) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < tolerance)
    }

    fn geometry(gantry: f64, collimator: f64, couch: f64, sad: f64) -> BeamGeometry {
        beam_geometry(
            Angles {
                gantry,
                collimator,
                couch,
            },
            [0.0; 3],
            sad,
            PatientPosition::Hfs,
        )
    }

    /// A 100 × 100 × 50 grid, 2 mm apart, centred on the origin.
    fn grid() -> VolumeGrid {
        VolumeGrid {
            size: [100, 100, 50],
            values: Vec::new(),
            origin: [-99.0, -99.0, -49.0],
            axes: [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]],
        }
    }

    // @req-11.13: the presets' HU windows, exactly one chosen at a time,
    // and a preset writes its window into the fields.
    #[test]
    fn each_preset_has_its_window_and_writes_it_into_the_fields() {
        assert_eq!(
            preset_window(Preset::Bone),
            HuWindow {
                min: 150.0,
                max: 3000.0
            }
        );
        assert_eq!(
            preset_window(Preset::SoftTissue),
            HuWindow {
                min: -100.0,
                max: 300.0
            }
        );
        assert_eq!(
            preset_window(Preset::Both),
            HuWindow {
                min: -100.0,
                max: 3000.0
            }
        );
        let mut settings = DrrSettings::default();
        assert_eq!(settings.preset, Preset::Bone);
        assert!(!settings.show, "off at first");
        assert_eq!((settings.hu_min, settings.hu_max), (150.0, 3000.0));
        assert!(settings.choose_preset(Preset::SoftTissue));
        assert_eq!(settings.preset, Preset::SoftTissue);
        assert_eq!((settings.hu_min, settings.hu_max), (-100.0, 300.0));
        assert!(
            !settings.choose_preset(Preset::SoftTissue),
            "already chosen"
        );
        // A hand edit keeps the preset; choosing it again puts its window
        // back.
        assert_eq!(settings.set_hu_text("0", "500"), Ok(true));
        assert_eq!(settings.preset, Preset::SoftTissue);
        assert!(settings.choose_preset(Preset::SoftTissue));
        assert_eq!((settings.hu_min, settings.hu_max), (-100.0, 300.0));
        for (index, preset) in Preset::ALL.iter().enumerate() {
            assert_eq!(preset.index(), index);
            assert_eq!(Preset::from_index(index), Some(*preset));
        }
        assert_eq!(Preset::from_index(3), None);
        assert_eq!(
            Preset::ALL.map(Preset::label),
            ["Bone", "Soft tissue", "Both"]
        );
    }

    #[test]
    fn the_hu_fields_take_two_numbers_the_minimum_below() {
        let mut settings = DrrSettings::default();
        assert_eq!(settings.set_hu_text(" -50 ", "\u{2212}10"), Ok(true));
        assert_eq!((settings.hu_min, settings.hu_max), (-50.0, -10.0));
        assert_eq!(settings.set_hu_text("-50", "-10"), Ok(false));
        for (min, max, error) in [
            ("", "100", HuError::Minimum),
            ("abc", "100", HuError::Minimum),
            ("NaN", "100", HuError::Minimum),
            ("0", "inf", HuError::Maximum),
            ("0", "", HuError::Maximum),
            ("100", "100", HuError::NotBelow),
            ("200", "100", HuError::NotBelow),
        ] {
            assert_eq!(settings.set_hu_text(min, max), Err(error), "{min} {max}");
            assert_eq!((settings.hu_min, settings.hu_max), (-50.0, -10.0), "kept");
        }
        assert_eq!(
            HuError::NotBelow.message(),
            "HU minimum must be below HU maximum."
        );
        assert_eq!(hu_text(-100.0), "\u{2212}100");
        assert_eq!(hu_text(3000.0), "3000");
        assert_eq!(hu_text(12.25), "12.2");
    }

    #[test]
    fn the_sliders_are_kept_within_their_range() {
        let mut settings = DrrSettings::default();
        assert_eq!(
            (settings.contrast, settings.brightness),
            (DEFAULT_CONTRAST, DEFAULT_BRIGHTNESS)
        );
        assert!(settings.set_contrast(150.0));
        assert_eq!(settings.contrast, SLIDER_MAX);
        assert!(!settings.set_contrast(120.0), "still the most");
        assert!(settings.set_brightness(-3.0));
        assert_eq!(settings.brightness, SLIDER_MIN);
        assert!(settings.set_brightness(f64::NAN));
        assert_eq!(settings.brightness, 50.0);
        // The middle brightness adds nothing; the ends ±0.5.
        assert_eq!(settings.offset(), 0.0);
        settings.set_brightness(SLIDER_MAX);
        assert_eq!(settings.offset(), 0.5);
        // The gain doubles twice from the middle to each end.
        settings.set_contrast(50.0);
        assert!((settings.gain_per_mm() - 1.0 / TONE_MM).abs() < 1e-12);
        settings.set_contrast(SLIDER_MAX);
        assert!((settings.gain_per_mm() - 4.0 / TONE_MM).abs() < 1e-12);
        settings.set_contrast(SLIDER_MIN);
        assert!((settings.gain_per_mm() - 0.25 / TONE_MM).abs() < 1e-12);
    }

    #[test]
    fn the_weight_is_the_hus_place_in_the_window() {
        let window = preset_window(Preset::SoftTissue);
        assert_eq!(hu_weight(-1000.0, window), 0.0);
        assert_eq!(hu_weight(-100.0, window), 0.0);
        assert_eq!(hu_weight(100.0, window), 0.5);
        assert_eq!(hu_weight(300.0, window), 1.0);
        assert_eq!(hu_weight(2000.0, window), 1.0);
        assert_eq!(hu_weight(f64::NAN, window), 0.0);
        // Soft tissue weighs nothing in the bone window.
        assert_eq!(hu_weight(40.0, preset_window(Preset::Bone)), 0.0);
        let flat = HuWindow {
            min: 10.0,
            max: 10.0,
        };
        assert_eq!(hu_weight(20.0, flat), 0.0);
    }

    #[test]
    fn the_tone_rises_with_the_integral_contrast_and_brightness() {
        let settings = DrrSettings::default();
        assert_eq!(tone(0.0, &settings), 0.0, "nothing weighed: black");
        let mut last = 0.0;
        for integral in [1.0, 5.0, 20.0, 80.0, 400.0] {
            let grey = tone(integral, &settings);
            assert!(grey > last, "{integral}: {grey} after {last}");
            last = grey;
        }
        assert!(last <= 1.0);
        assert_eq!(tone(-5.0, &settings), 0.0);
        assert_eq!(tone(f64::NAN, &settings), 0.0);
        let mut sharper = settings;
        sharper.set_contrast(90.0);
        assert!(tone(20.0, &sharper) > tone(20.0, &settings));
        let mut brighter = settings;
        brighter.set_brightness(80.0);
        assert!(tone(20.0, &brighter) > tone(20.0, &settings));
        assert!((tone(0.0, &brighter) - 0.3).abs() < 1e-12);
        // Clamped at both ends.
        brighter.set_brightness(SLIDER_MAX);
        assert_eq!(tone(1.0e6, &brighter), 1.0);
        let mut darker = settings;
        darker.set_brightness(SLIDER_MIN);
        assert_eq!(tone(1.0, &darker), 0.0);
    }

    /// A fit of a 400 × 300 picture, 2 pixels a mm.
    fn fit() -> Fit {
        Fit {
            scale: 2.0,
            size: (400.0, 300.0),
            extent: 75.0,
        }
    }

    // @req-11.13: the rays start at the source, the plan's Source-Axis
    // Distance from the isocentre, for the gantry, collimator and couch.
    #[test]
    fn the_rays_come_from_the_source_at_the_plans_sad() {
        for (gantry, couch) in [(0.0, 0.0), (90.0, 0.0), (180.0, 0.0), (90.0, 30.0)] {
            let beam = geometry(gantry, 0.0, couch, DEFAULT_SAD);
            let rays = drr_rays(&beam, &grid(), &fit(), 400, 300).unwrap();
            assert_eq!(rays.source, beam.source);
            assert!((dot(rays.source, rays.source).sqrt() - DEFAULT_SAD).abs() < 1e-9);
            assert_eq!(rays.sad, DEFAULT_SAD);
            // The central pixel's ray goes through the isocentre, at the
            // SAD's depth.
            let centre = rays.ray_point(200.0, 150.0, DEFAULT_SAD);
            assert!(close(centre, beam.isocentre, 1e-9), "{centre:?}");
            assert!((rays.path_per_depth(200.0, 150.0) - 1.0).abs() < 1e-12);
            // Every ray starts at the source.
            assert!(close(rays.ray_point(13.0, 250.0, 0.0), beam.source, 1e-9));
        }
        // Gantry 90 puts the source on the patient's Left.
        let side = drr_rays(
            &geometry(90.0, 0.0, 0.0, DEFAULT_SAD),
            &grid(),
            &fit(),
            400,
            300,
        )
        .unwrap();
        assert!(close(side.source, [DEFAULT_SAD, 0.0, 0.0], 1e-9));
        // The couch moves the source round the patient.
        let turned = drr_rays(
            &geometry(90.0, 0.0, 30.0, DEFAULT_SAD),
            &grid(),
            &fit(),
            400,
            300,
        )
        .unwrap();
        assert!(!close(turned.source, side.source, 1.0));
    }

    // The DRR lies under the beam's-eye view's picture: each pixel's ray
    // crosses the isocentre's plane where the picture shows that point.
    #[test]
    fn a_pixels_ray_meets_the_plane_where_the_picture_shows_it() {
        let beam = geometry(30.0, 20.0, 10.0, 900.0);
        let fit = fit();
        // Half the picture's size each way.
        let rays = drr_rays(&beam, &grid(), &fit, 200, 150).unwrap();
        for (x, y) in [(0.5, 0.5), (100.0, 75.0), (37.5, 120.25), (199.5, 149.5)] {
            let point = rays.plane_point(x, y);
            let shown = project_point(&beam, point).unwrap();
            let (px, py) = fit.to_view(shown);
            assert!((px - x * 2.0).abs() < 1e-6, "x {x}: {px}");
            assert!((py - y * 2.0).abs() < 1e-6, "y {y}: {py}");
        }
        // A point along the ray projects to the same place.
        let deep = rays.ray_point(37.5, 120.25, 1100.0);
        let on = project_point(&beam, rays.plane_point(37.5, 120.25)).unwrap();
        let along = project_point(&beam, deep).unwrap();
        assert!((on[0] - along[0]).abs() < 1e-6 && (on[1] - along[1]).abs() < 1e-6);
        // Off the axis, a mm of depth is more than a mm of ray.
        assert!(rays.path_per_depth(0.5, 0.5) > 1.0);
        let towards = sub(rays.plane_point(0.5, 0.5), rays.source);
        let expected = dot(towards, towards).sqrt() / rays.sad;
        assert!((rays.path_per_depth(0.5, 0.5) - expected).abs() < 1e-9);
    }

    #[test]
    fn the_collimator_turns_the_pixel_grid_and_the_sad_scales_the_plane() {
        let plain = drr_rays(
            &geometry(0.0, 0.0, 0.0, DEFAULT_SAD),
            &grid(),
            &fit(),
            400,
            300,
        )
        .unwrap();
        let turned = drr_rays(
            &geometry(0.0, 90.0, 0.0, DEFAULT_SAD),
            &grid(),
            &fit(),
            400,
            300,
        )
        .unwrap();
        assert_eq!(
            turned.source, plain.source,
            "the collimator moves no source"
        );
        // At 90° the image's right is where its up was.
        let up = plain.down.map(|v| -v);
        let length = |v: Vec3| dot(v, v).sqrt();
        assert!(close(
            turned.across.map(|v| v / length(turned.across)),
            up.map(|v| v / length(up)),
            1e-9
        ));
        // Across and down are at right angles to the beam.
        let axis = geometry(0.0, 90.0, 0.0, DEFAULT_SAD).axis;
        assert!(dot(turned.across, axis).abs() < 1e-12);
        assert!(cross(turned.across, turned.down) != [0.0; 3]);
        // Half a mm a pixel at the isocentre, whatever the SAD; a shorter
        // SAD spreads the rays faster.
        for sad in [1000.0, 800.0] {
            let rays = drr_rays(&geometry(0.0, 0.0, 0.0, sad), &grid(), &fit(), 400, 300).unwrap();
            assert!((length(rays.across) - 0.5).abs() < 1e-12);
            assert_eq!(rays.plane, [-100.0, 0.5, 75.0, -0.5]);
            let corner = rays.ray_point(0.0, 0.0, sad / 2.0);
            let half = sub(corner, rays.ray_point(200.0, 150.0, sad / 2.0));
            assert!((length(half) - 125.0 / 2.0).abs() < 1e-9, "SAD {sad}");
            assert!(
                (rays.path_per_depth(0.0, 0.0) - (1.0 + 125.0f64.powi(2) / (sad * sad)).sqrt())
                    .abs()
                    < 1e-12
            );
        }
    }

    #[test]
    fn the_depths_span_the_grids_box_from_the_source() {
        // Gantry 0: the source is 1000 mm Anterior; the box is 200 mm deep
        // along y, from −100 to 100.
        let rays = drr_rays(
            &geometry(0.0, 0.0, 0.0, DEFAULT_SAD),
            &grid(),
            &fit(),
            400,
            300,
        )
        .unwrap();
        assert!((rays.near - 900.0).abs() < 1e-9);
        let far = rays.near + rays.step * f64::from(rays.count);
        assert!((far - 1100.0).abs() < 1e-9);
        assert_eq!(rays.count, 100, "every 2 mm, the grid's step");
        // The voxel map: the isocentre is the grid's middle.
        let middle = rays.voxel([0.0; 3]);
        assert!(close(middle, [49.5, 49.5, 24.5], 1e-9), "{middle:?}");
        // A grid with fine steps is sampled no finer than 1 mm, and a long
        // ray no more than the most samples.
        let mut fine = grid();
        fine.axes = [[0.2, 0.0, 0.0], [0.0, 0.2, 0.0], [0.0, 0.0, 0.2]];
        fine.origin = [-9.9, -9.9, -4.9];
        let rays = drr_rays(&geometry(0.0, 0.0, 0.0, DEFAULT_SAD), &fine, &fit(), 4, 3).unwrap();
        assert_eq!(rays.count, 20);
        let mut long = grid();
        long.size = [100, 5000, 50];
        long.origin = [-99.0, -4999.0, -49.0];
        let rays = drr_rays(&geometry(0.0, 0.0, 0.0, DEFAULT_SAD), &long, &fit(), 4, 3).unwrap();
        assert_eq!(rays.count, MAX_DRR_SAMPLES);
        // Nothing past the source: the near end is just past it.
        assert!((rays.near - MIN_DEPTH_MM).abs() < 1e-9);
    }

    #[test]
    fn no_rays_without_a_size_a_grid_or_anything_past_the_source() {
        let beam = geometry(0.0, 0.0, 0.0, DEFAULT_SAD);
        assert_eq!(drr_rays(&beam, &grid(), &fit(), 0, 10), None);
        let mut flat = grid();
        flat.axes[2] = [0.0; 3];
        assert_eq!(drr_rays(&beam, &flat, &fit(), 10, 10), None);
        let mut behind = grid();
        behind.origin = [-99.0, -1500.0, -49.0];
        behind.size = [100, 10, 50];
        assert_eq!(drr_rays(&beam, &behind, &fit(), 10, 10), None);
        let none = Fit {
            scale: 0.0,
            ..fit()
        };
        assert_eq!(drr_rays(&beam, &grid(), &none, 10, 10), None);
    }

    #[test]
    fn the_drr_is_drawn_at_most_512_pixels_a_side() {
        assert_eq!(drr_size(400, 300), (400, 300));
        assert_eq!(drr_size(1024, 512), (512, 256));
        assert_eq!(drr_size(700, 1400), (256, 512));
        assert_eq!(drr_size(5000, 1), (512, 1));
    }

    // @req-11.13: the header's readout of the measured redraw rate.
    #[test]
    fn the_rate_meter_counts_the_redraws_of_the_last_second() {
        let mut meter = RateMeter::default();
        assert_eq!(meter.text(0.0), "DRR \u{2013} fps", "idle");
        meter.record(10.0);
        assert_eq!(meter.rate(10.0), None, "one redraw is no rate");
        assert_eq!(meter.text(10.0), IDLE_RATE_TEXT);
        for k in 1..14 {
            meter.record(10.0 + f64::from(k) * 0.07);
        }
        assert_eq!(meter.rate(10.95), Some(14));
        assert_eq!(meter.text(10.95), "DRR 14 fps");
        // A second on, the oldest have dropped out; two seconds on, idle.
        assert_eq!(meter.rate(11.5), Some(6));
        assert_eq!(meter.text(13.0), IDLE_RATE_TEXT);
        // Old samples are dropped as new ones come.
        meter.record(20.0);
        meter.record(20.5);
        assert_eq!(meter.times.len(), 2);
        assert_eq!(meter.text(20.6), "DRR 2 fps");
        meter.record(f64::NAN);
        assert_eq!(meter.times.len(), 2);
        meter.clear();
        assert_eq!(meter.rate(20.6), None);
    }

    #[test]
    fn each_reason_the_drr_cannot_run_is_said() {
        let all = [
            Unavailable::NoBeam,
            Unavailable::NoAdapter,
            Unavailable::NotCt,
            Unavailable::Loading,
            Unavailable::NoPixels,
            Unavailable::FrameMismatch,
            Unavailable::NoGeometry,
            Unavailable::UploadFailed,
            Unavailable::RenderFailed,
        ];
        let reasons: Vec<&str> = all.iter().map(|u| u.reason()).collect();
        for (index, reason) in reasons.iter().enumerate() {
            assert!(reason.ends_with('.'), "{reason}");
            assert!(!reasons[..index].contains(reason), "each its own");
        }
        assert_eq!(
            Unavailable::NotCt.reason(),
            "The DRR needs a CT: the plan is shown on another modality."
        );
        // A failed render is of one picture: the checkbox stays enabled.
        for reason in all {
            assert_eq!(
                reason.disables(),
                reason != Unavailable::RenderFailed,
                "{reason:?}"
            );
        }
    }

    // The owner's decision on PR 447: the DRR is of the plan's CT when the
    // Graphics tab shows it; through any other series it says so, and
    // whether the plan's CT is open to be chosen.
    #[test]
    fn the_drr_says_when_its_series_is_not_the_plans_ct() {
        assert_eq!(series_note(Some("1.2.3"), "1.2.3", true), None);
        assert_eq!(
            series_note(Some("1.2.3"), "1.2.9", true),
            Some(OTHER_SERIES_NOTE)
        );
        assert_eq!(
            series_note(Some("1.2.3"), "1.2.9", false),
            Some(CT_NOT_OPEN_NOTE)
        );
        assert_eq!(series_note(None, "1.2.9", false), Some(CT_NOT_OPEN_NOTE));
        assert_eq!(
            series_note(None, "1.2.9", true),
            Some(CT_NOT_OPEN_NOTE),
            "no CT is named, so none is open"
        );
        assert_ne!(OTHER_SERIES_NOTE, CT_NOT_OPEN_NOTE);
    }
}
