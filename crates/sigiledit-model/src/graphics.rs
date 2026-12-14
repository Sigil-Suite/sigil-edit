// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The graphics view's pure logic (requirements 11.1, 1.19, 11.24): what
//! the native-plane viewport shows of an image series, worked out without
//! a UI or a GPU so every rule has a unit test.
//!
//! - [`series`]: what a series' headers say of its slices: their order
//!   along the slice normal, each slice's true position, the plane it was
//!   acquired in, its rescale, the file's window and, for NM, which
//!   detector, energy window and gate each frame is. Read from the headers
//!   only, never from Pixel Data.
//! - [`units`]: rescale to Hounsfield units or stored values, and PET in
//!   SUVbw when every tag it needs is there, else in stored units with a
//!   note naming every missing tag.
//! - [`window_level`]: the presets, the default window, Auto, and
//!   window/level by dragging.
//! - [`view`]: zoom about a point, fit and pan, as pure functions.
//! - [`input`]: the one input layer: raw pointer, wheel, pinch and key
//!   input in, the Feature's 2D actions out. Views see only actions.
//! - [`keymap`]: the views' keys, as actions and the presets and W/L
//!   tool's commands.
//! - [`cursor`]: the pointer's shape over a view.
//! - [`shortcuts`]: the shortcut card's tabs, rows built from the input
//!   layer's action list, and whether it is open.
//! - [`viewer`]: one series' views: the slice shown, the window/level they
//!   share, and each view's own zoom and pan, changed by actions.
//! - [`volume`] and [`sample`]: the value at a point, nearest and
//!   trilinear, never across a missing-slice gap, and the readouts' text.
//! - [`geometry`]: the rules for a stack that is not clean and regular
//!   (11.20 to 11.22, 11.25): the usual spacing, missing slices, irregular
//!   spacing, gantry tilt and mixed orientations, and their warning chips.
//! - [`reformat`]: each 2D view's plane in the stack's own frame (the
//!   native slice, and the coronal and sagittal reformats, 11.2), and the
//!   reformats resampled from each slice's true position.
//! - [`crosshair`]: the crosshair's patient point, and where it shows in
//!   each view, so moving it in one moves the others (11.2).
//! - [`nm`]: an NM image's frames by detector, energy window and gate.
//! - [`contours`]: an RT Structure Set's contours on each 2D view (11.6):
//!   on the native slice they lie on, by its true position, and cut by a
//!   reformat's plane, as lines and as fill.
//! - [`overlay`]: the Layers panel's Structures section: each structure
//!   shown or hidden, as a line or filled, and no overlay on a series of
//!   another Frame of Reference.
//! - [`frames`]: the frame-of-reference check of the RT Structure Set, RT
//!   Dose and RT Plan shown on a series (11.15), and what the Layers panel
//!   and the status bar say of it.
//! - [`link`]: two-way linking between the views and the tag tree (11.14):
//!   what a click selects, and where a structure, contour or dose is in
//!   the tag tree, both ways.
//! - [`dose`]: an RT Dose on each 2D view (11.8, 11.23): its grid as a
//!   volume, the dose at a point and on any plane, the levels in % of a
//!   reference or Gy, the RELATIVE rule, the isodose lines, the colour
//!   wash and the scale bar.
//! - [`beam_geometry`]: a beam's source, central axis, isocentre and
//!   beam's-eye axes in patient space (IEC 61217, LPS), from an RT Plan's
//!   angles, at each control point (F15's shared helper).
//! - [`beams`]: an RT Plan's beams on each 2D view (SE-75a): which show,
//!   the beam and control point selected, and where each axis crosses or
//!   lies in a view's plane, with its isocentre.
//! - [`oblique`]: oblique reformats (11.3, SE-75): a view's plane tilted
//!   to any angle, a beam's central axis, whether a plane contains it, and
//!   the tilt that snaps a plane to it.
//! - [`scene3d`]: the 3D view (11.4, 11.5, 11.7, 11.9, 11.10, SE-76): the
//!   volume placed in patient coordinates with the current slice's plane,
//!   the volume on a regular grid for the GPU and its slab (MIP, MinIP,
//!   Average), structures as their contours on the slice plane and their
//!   surfaces, the dose's
//!   isodose surface, the plan's beams, the camera and the orientation
//!   figure.
//! - [`aperture`]: a beam's MLC leaves and the opening they leave within
//!   its jaws at a control point (SE-78), the one aperture the beam's-eye
//!   view and the 3D view's field outlines both draw.
//! - [`bev`]: the beam's-eye view (11.12, SE-78): points and structures
//!   projected from the beam's source onto the isocentre's plane, the
//!   crosshair's ticks, the fit that stays while stepping, and its texts.
//! - [`stepping`]: control-point stepping (11.11, SE-77): the selected
//!   beam's previous and next control point, stopping at its first and
//!   last, the stepper's label, and the gantry, jaws and MLC in force at
//!   the control point shown.
//! - [`drr`]: the beam's-eye view's DRR background (11.13, SE-79): the HU
//!   presets and the side panel's controls, each pixel's ray from the
//!   beam's source at the plan's Source-Axis Distance, the grey a ray's
//!   weighed path gives, the redraw-rate readout, and why the DRR cannot
//!   run.
//!
//! Nothing here changes a file.

pub mod aperture;
pub mod beam_geometry;
pub mod beams;
pub mod bev;
pub mod contours;
pub mod crosshair;
pub mod cursor;
pub mod dose;
pub mod drr;
pub mod frames;
pub mod geometry;
pub mod input;
pub mod keymap;
pub mod link;
pub mod nm;
pub mod oblique;
pub mod overlay;
pub mod reformat;
pub mod sample;
pub mod scene3d;
pub mod series;
pub mod shortcuts;
pub mod stepping;
pub mod units;
pub mod view;
pub mod viewer;
pub mod volume;
pub mod window_level;

/// `value` rounded to `decimals` places as the viewports show it, with a
/// true minus sign (U+2212), and never as *−0*.
pub fn format_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let unsigned = text.trim_start_matches('-');
    if unsigned.chars().all(|c| c == '0' || c == '.') {
        return unsigned.to_owned();
    }
    text.replacen('-', "\u{2212}", 1)
}

/// `value` with as few decimals as its size needs: none from 20 up, one
/// from 2, two below; trailing zeros dropped. For the window/level readout,
/// such as *W 400 L 40* or *W 6.2 L 3.1*.
pub fn short_number(value: f64) -> String {
    let size = value.abs();
    let decimals = if size >= 20.0 {
        0
    } else if size >= 2.0 {
        1
    } else {
        2
    };
    let text = format_number(value, decimals);
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_use_a_true_minus_and_never_show_minus_zero() {
        assert_eq!(format_number(-8.0, 1), "\u{2212}8.0");
        assert_eq!(format_number(31.5, 1), "31.5");
        assert_eq!(format_number(-0.01, 1), "0.0");
        assert_eq!(format_number(41.4, 0), "41");
    }

    #[test]
    fn short_numbers_keep_only_the_decimals_their_size_needs() {
        assert_eq!(short_number(400.0), "400");
        assert_eq!(short_number(-600.0), "\u{2212}600");
        assert_eq!(short_number(40.4), "40");
        assert_eq!(short_number(6.26), "6.3");
        assert_eq!(short_number(3.0), "3");
        assert_eq!(short_number(1.5), "1.5");
        assert_eq!(short_number(0.126), "0.13");
    }
}
