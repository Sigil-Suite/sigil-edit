// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 11.2, 11.20, 11.21, 11.22 and 11.25
//! (SE-70), on the corpus's geometry volumes opened from a real folder:
//! each case's rule read from the headers, and the reformats resampled
//! from the decoded pixels, as the graphics view does.
//!
//! Every pixel of those volumes is 10 HU a mm of its centre's z
//! ([`GEOMETRY_HU_PER_MM`]), so a reformat's value at a point, interpolated
//! between whichever slices are there, is the point's z × 10.
//!
//! - Gantry tilt: the chip, native slices in their own orientation, and a
//!   sheared reformat whose values are those of the true positions.
//! - Irregular spacing: the chip, and interpolation between the slices'
//!   actual positions.
//! - Missing slices: the chip, and a blank band with nothing interpolated
//!   across it.
//! - Mixed orientations: one stack each, the chip, and no file changed.
//! - The crosshair linking the three views, on a regular CT whose pixels
//!   are not square.

use std::path::PathBuf;

use sigiledit_model::graphics::input::{Action, Axis};
use sigiledit_model::graphics::reformat::{BLANK, StackFrame, resample};
use sigiledit_model::graphics::sample::{gap_test, trilinear};
use sigiledit_model::graphics::series::{Plane, SeriesInfo};
use sigiledit_model::graphics::view::{Point, Size};
use sigiledit_model::graphics::viewer::{NATIVE, Viewer};
use sigiledit_model::graphics::volume::{RescaledFrame, Volume, VolumeSlice, dot};
use sigiledit_model::graphics::window_level::LinkedWindowLevel;
use sigiledit_model::pixels::{SeriesPixels, load_series};
use sigiledit_model::{FileId, StdFs, Workspace, build_tree};
use test_corpus::{
    CorpusFile, DEFAULT_SEED, GAP_MISSING, GEOMETRY_HU_PER_MM, MIXED_COUNTS, anisotropic_ct,
    gap_ct, irregular_ct, mixed_orientation_ct, tilted_ct, write_files,
};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-reformat-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `files` opened from a folder of their own.
fn opened(test: &str, files: Vec<CorpusFile>) -> (TempDir, Workspace) {
    let dir = TempDir::new(test);
    let count = files.len();
    write_files(files, &dir.0).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(std::slice::from_ref(&dir.0), &StdFs);
    assert_eq!(report.opened, count, "{:?}", report.skipped);
    (dir, workspace)
}

/// The one CT series' files, its headers and its pixels.
fn read(workspace: &Workspace) -> (Vec<FileId>, SeriesInfo, SeriesPixels) {
    let tree = build_tree(workspace);
    let series: Vec<_> = tree.series().filter(|s| s.modality == "CT").collect();
    assert_eq!(series.len(), 1, "one CT series");
    let ids: Vec<FileId> = series[0].instances.iter().map(|i| i.id).collect();
    let info = SeriesInfo::read(workspace, &ids);
    let pixels = load_series(workspace, &ids, &StdFs, &mut |_, _| {}).unwrap();
    (ids, info, pixels)
}

/// The volume of `info`'s slices, in HU.
fn volume<'a>(info: &SeriesInfo, pixels: &'a SeriesPixels) -> Volume<RescaledFrame<'a>> {
    Volume {
        geometry: info.geometry(),
        slices: info
            .slices
            .iter()
            .map(|slice| {
                let file = pixels.files.iter().find(|f| f.id == slice.file).unwrap();
                VolumeSlice {
                    position: slice.position.unwrap(),
                    values: RescaledFrame {
                        frame: &file.frames[slice.frame],
                        slope: slice.rescale.slope,
                        intercept: slice.rescale.intercept,
                        factor: 1.0,
                    },
                }
            })
            .collect(),
    }
}

/// The HU the corpus gives a point at `z` mm.
fn hu(z: f64) -> f64 {
    z * GEOMETRY_HU_PER_MM
}

// @req-11.20: a gantry-tilted CT is noted as such, its slices show in
// their own orientation, and its reformat places each slice at its true
// position and orientation, so it is sheared.
#[test]
fn a_tilted_ct_is_noted_and_its_reformat_is_sheared_at_true_positions() {
    let (_dir, workspace) = opened("tilted", tilted_ct(DEFAULT_SEED));
    let (_, info, pixels) = read(&workspace);
    assert!(info.is_stack());
    let chips = info.geometry_chips();
    assert_eq!(
        chips.tilt.unwrap().text,
        "Tilted acquisition (gantry tilt 12°)"
    );
    assert_eq!(chips.gap, None);
    assert_eq!(chips.irregular, None);
    // Without the tag, the tilt is still found from the positions.
    let untagged = SeriesInfo {
        gantry_tilt: None,
        ..info.clone()
    };
    assert!((untagged.tilt().unwrap() - 12.0).abs() < 0.01);

    let stack = StackFrame::of_series(&info).unwrap();
    // The native slice is drawn in its own, tilted, orientation.
    let native = stack.native(0);
    let angle = 12f64.to_radians();
    assert!((native.down[1] - angle.cos()).abs() < 1e-6);
    assert!((native.down[2] - angle.sin()).abs() < 1e-6);

    // The sagittal reformat (along the tilted columns): where its data
    // starts across moves row by row, as each slice's origin does.
    let volume = volume(&info, &pixels);
    let frame = stack.reformat(2, stack.centre(10));
    let grid = stack.grid(2);
    let reformat = resample(&volume, &frame, grid, &info.gaps());
    let first_with_data =
        |row: usize| (0..grid.columns).find(|&c| reformat.values[row * grid.columns + c] != BLANK);
    let starts: Vec<usize> = (0..grid.rows).filter_map(first_with_data).collect();
    assert!(starts.len() > grid.rows / 2);
    assert!(
        starts.iter().min() != starts.iter().max(),
        "sheared, not a straight stack: {starts:?}"
    );
    // Each value is that of the point's true z: 10 HU a mm, within the
    // rounding of each pixel to a whole HU and, within half a pixel of a
    // slice's edge, the edge pixel's own value (up to 0.1 mm of z away).
    let mut checked = 0;
    for row in 0..grid.rows {
        for column in 0..grid.columns {
            let value = reformat.values[row * grid.columns + column];
            if value == BLANK {
                continue;
            }
            let point = frame.point(
                (column as f64 + 0.5) * grid.spacing[0],
                (row as f64 + 0.5) * grid.spacing[1],
            );
            // Past the end slices, within half a thickness, a point takes
            // the end slice's value, not one extrapolated.
            let along = dot(point, stack.normal);
            if along < stack.distance(0) || along > stack.distance(stack.len() - 1) {
                continue;
            }
            assert!(
                (f64::from(value) - hu(point[2])).abs() <= 2.0,
                "{value} at z {}",
                point[2]
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked}");
}

// @req-11.21: irregularly spaced slices are interpolated between their
// actual positions, and the viewport notes the range.
#[test]
fn irregular_spacing_is_interpolated_between_actual_positions_and_noted() {
    let (_dir, workspace) = opened("irregular", irregular_ct(DEFAULT_SEED));
    let (_, info, pixels) = read(&workspace);
    let chips = info.geometry_chips();
    assert_eq!(
        chips.irregular.unwrap().text,
        "Irregular spacing 2.0\u{2013}3.0 mm"
    );
    assert_eq!(chips.gap, None, "3.0 is under 1.5 × the usual 2.5");
    assert_eq!(chips.tilt, None);
    // Between the slices at z 2.0 and 5.0 (3 mm apart) and between 7.5
    // and 9.5 (2 mm): the value of the point's own z.
    let volume = volume(&info, &pixels);
    let gaps = info.gaps();
    for z in [3.5, 4.25, 8.0, 9.0] {
        let value = trilinear(&volume, [0.0, 0.0, z], gap_test(&gaps)).unwrap();
        assert!((f64::from(value) - hu(z)).abs() < 1e-3, "z {z}: {value}");
    }
    // Down the coronal reformat, every pixel likewise.
    let stack = StackFrame::of_series(&info).unwrap();
    let frame = stack.reformat(1, stack.centre(0));
    let grid = stack.grid(1);
    let reformat = resample(&volume, &frame, grid, &gaps);
    for row in 0..grid.rows {
        let value = reformat.values[row * grid.columns + grid.columns / 2];
        let z = frame.point(0.0, (row as f64 + 0.5) * grid.spacing[1])[2];
        let last = info.slices.last().unwrap().position.unwrap()[2];
        assert!(
            (f64::from(value) - hu(z.clamp(0.0, last))).abs() < 1e-3,
            "z {z}: {value}"
        );
    }
}

// @req-11.22: a gap over 1.5 × the usual spacing is missing slices: a
// blank band in the reformats, with a warning, and nothing interpolated
// across it.
#[test]
fn missing_slices_are_a_blank_band_never_interpolated_across() {
    let (_dir, workspace) = opened("gap", gap_ct(DEFAULT_SEED));
    let (_, info, pixels) = read(&workspace);
    let gaps = info.gaps();
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].missing, GAP_MISSING.len());
    assert_eq!(
        info.geometry_chips().gap.unwrap().text,
        "3 slices missing (z 22.5\u{2013}32.5 mm), not interpolated"
    );
    assert_eq!(info.geometry_chips().irregular, None);
    let volume = volume(&info, &pixels);
    // Across the gap: no value; on either side, the slices' own.
    let test = gap_test(&gaps);
    assert_eq!(trilinear(&volume, [0.0, 0.0, 27.5], &test), None);
    assert_eq!(trilinear(&volume, [0.0, 0.0, 22.6], &test), None);
    assert_eq!(
        trilinear(&volume, [0.0, 0.0, 22.5], &test),
        Some(hu(22.5) as f32)
    );
    assert_eq!(
        trilinear(&volume, [0.0, 0.0, 21.25], &test),
        Some(hu(21.25) as f32)
    );

    // In the coronal and sagittal reformats: blank between z 22.5 and
    // 32.5, the data's own values outside, and a line on each edge.
    let stack = StackFrame::of_series(&info).unwrap();
    for view in [1, 2] {
        let through = stack.centre(0);
        let frame = stack.reformat(view, through);
        let grid = stack.grid(view);
        let reformat = resample(&volume, &frame, grid, &gaps);
        let mut blank_rows = 0;
        for row in 0..grid.rows {
            let z = frame.point(0.0, (row as f64 + 0.5) * grid.spacing[1])[2];
            let values = &reformat.values[row * grid.columns..(row + 1) * grid.columns];
            if z > 22.5 && z < 32.5 {
                assert!(values.iter().all(|v| *v == BLANK), "view {view} z {z}");
                blank_rows += 1;
            } else {
                assert!(values.iter().all(|v| *v != BLANK), "view {view} z {z}");
            }
        }
        assert_eq!(
            blank_rows, 9,
            "the rows strictly between z 22.5 and 32.5, 1 mm apart"
        );
        let edges = stack.gap_edges(view, through, &gaps);
        let zs: Vec<f64> = edges
            .iter()
            .map(|(axis, at)| {
                assert_eq!(*axis, Axis::Horizontal);
                frame.point(0.0, *at)[2]
            })
            .collect();
        assert!((zs[0] - 22.5).abs() < 1e-9 && (zs[1] - 32.5).abs() < 1e-9);
    }
}

// @req-11.25: a series of axial and sagittal images is shown as two
// stacks, with a warning, and no file is changed.
#[test]
fn a_mixed_series_is_shown_as_two_stacks_and_no_file_changes() {
    let files = mixed_orientation_ct(DEFAULT_SEED);
    let (dir, workspace) = opened("mixed", files);
    let on_disk = |dir: &TempDir| -> Vec<(String, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![dir.0.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let name = path.strip_prefix(&dir.0).unwrap();
                    found.push((
                        name.to_string_lossy().replace('\\', "/"),
                        std::fs::read(&path).unwrap(),
                    ));
                }
            }
        }
        found.sort();
        found
    };
    let before = on_disk(&dir);
    let (_, info, pixels) = read(&workspace);
    let stacks = info.stacks();
    let summary: Vec<(Plane, usize)> = stacks.iter().map(|s| (s.plane, s.slices.len())).collect();
    let (axial, sagittal) = MIXED_COUNTS;
    assert_eq!(
        summary,
        [(Plane::Axial, axial), (Plane::Sagittal, sagittal)]
    );
    assert_eq!(
        info.orientations_chip().unwrap().text,
        "Series has 2 orientations: shown as Axial (60) and Sagittal (20). Files unchanged."
    );
    // Each stack is a stack of its own, with its own reformats.
    for stack in &stacks {
        assert!(stack.is_stack());
        let frame = StackFrame::of_series(stack).unwrap();
        let volume = volume(stack, &pixels);
        resample(
            &volume,
            &frame.reformat(1, frame.centre(0)),
            frame.grid(1),
            &[],
        );
    }
    assert_eq!(stacks[1].plane, Plane::Sagittal);
    assert_eq!(
        StackFrame::of_series(&stacks[1]).unwrap().plane(0),
        Plane::Sagittal
    );
    assert!(workspace.pending().is_empty(), "no edit");
    assert_eq!(on_disk(&dir), before, "no file changed");
}

// @req-11.2: on a regular CT, moving the crosshair in any one view moves
// the other two to the same patient point; the views are in millimetres.
#[test]
fn the_crosshair_links_the_three_views_of_a_regular_ct() {
    let (_dir, workspace) = opened("crosshair", anisotropic_ct(DEFAULT_SEED));
    let (_, info, _) = read(&workspace);
    assert_eq!(info.pixel_spacing, [0.5, 1.0]);
    assert_eq!(info.geometry_chips(), Default::default(), "regular");
    let stack = StackFrame::of_series(&info).unwrap();
    let mut viewer = Viewer::stacked(
        stack,
        LinkedWindowLevel::new(info.modality, info.file_window, &[]),
    );
    for view in 0..3 {
        viewer.resize(view, Size::new(300.0, 300.0));
    }
    // 16 columns 1 mm apart by 16 rows 0.5 mm apart: 16 × 8 mm.
    assert_eq!(viewer.image(NATIVE), Some(Size::new(16.0, 8.0)));
    let same_point_everywhere = |viewer: &Viewer| {
        let point = viewer.crosshair().unwrap().point;
        for view in 0..3 {
            let frame = viewer.frame(view).unwrap();
            let screen = viewer.crosshair_on_screen(view).unwrap();
            let image = viewer.views[view].to_image(screen);
            let shown = frame.point(f64::from(image.x), f64::from(image.y));
            for axis in 0..3 {
                assert!(
                    (shown[axis] - point[axis]).abs() < 1e-3,
                    "view {view}: {shown:?} for {point:?}"
                );
            }
        }
        point
    };
    // In the axial view: to the point 3 mm across and 2 mm down.
    let at = viewer.views[NATIVE].to_screen(Point::new(3.0, 2.0));
    viewer.apply(NATIVE, Action::JumpCrosshair { at });
    let point = same_point_everywhere(&viewer);
    assert!((point[0] - -5.0).abs() < 1e-6 && (point[1] - -2.0).abs() < 1e-6);
    // In the coronal view: up, to z 12, and the axial view's slice follows.
    let coronal = viewer.frame(1).unwrap();
    let (u, _) = coronal.to_view(point);
    let v = coronal.to_view([0.0, 0.0, 12.0]).1;
    let at = viewer.views[1].to_screen(Point::new(u as f32, v as f32));
    viewer.apply(1, Action::JumpCrosshair { at });
    let point = same_point_everywhere(&viewer);
    assert!((point[2] - 12.0).abs() < 1e-3);
    assert_eq!(viewer.slice, 6);
    let normal = viewer.stack().unwrap().normal;
    assert!((dot(point, normal) - viewer.stack().unwrap().distance(6)).abs() < 1e-3);
    // In the sagittal view, by dragging its centre 4 mm up.
    viewer.apply(
        2,
        Action::MoveCrosshair {
            dx: 0.0,
            dy: -4.0 * viewer.views[2].scale,
            axis: None,
        },
    );
    let point = same_point_everywhere(&viewer);
    assert!((point[2] - 16.0).abs() < 1e-3, "{point:?}");
    assert_eq!(viewer.slice, 8);
}
