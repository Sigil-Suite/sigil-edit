// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 11.6 (SE-71): an RT Structure Set's
//! contours on the corpus's tilted and gapped CTs, opened from a real
//! folder with a structure set on each ([`tilted_rtstruct`],
//! [`gap_rtstruct`]), put on each native slice by its true position and
//! cut by the reformats' planes, as the graphics view draws them.
//!
//! - Tilted: the contour lies in one slice's tilted plane, shows on that
//!   slice only, and both reformats cut it through that slice's centre.
//! - Gapped: of two contours, the one on a slice shows there; the one in
//!   the missing band shows on no slice, and the reformats still cut it,
//!   inside the blank band, where it lies.

use std::path::PathBuf;

use sigiledit_model::graphics::contours::{
    Section, StructureContours, native_section, on_slice_tolerance, plane_section,
    structure_contours,
};
use sigiledit_model::graphics::reformat::{StackFrame, ViewFrame};
use sigiledit_model::graphics::series::SeriesInfo;
use sigiledit_model::graphics::volume::{Vec3, add_scaled, dot, sub};
use sigiledit_model::rt::{RtKind, kind};
use sigiledit_model::{FileId, StdFs, Workspace, build_tree};
use test_corpus::{
    CorpusFile, DEFAULT_SEED, GAP_CONTOUR_SLICES, GAP_SPACING, GEOMETRY_ROI_COLOUR,
    GEOMETRY_ROI_HALF, TILTED_CONTOUR_SLICE, gap_ct, gap_rtstruct, tilted_ct, tilted_rtstruct,
    write_files,
};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-contours-{test}-{}", std::process::id()));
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

/// `files` opened from a folder of their own: the CT's headers and frame,
/// and the structure set's structures.
fn opened(test: &str, files: Vec<CorpusFile>) -> (TempDir, StackFrame, Vec<StructureContours>) {
    let dir = TempDir::new(test);
    let count = files.len();
    write_files(files, &dir.0).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(std::slice::from_ref(&dir.0), &StdFs);
    assert_eq!(report.opened, count, "{:?}", report.skipped);
    let tree = build_tree(&workspace);
    let ct: Vec<FileId> = tree
        .series()
        .filter(|series| series.modality == "CT")
        .flat_map(|series| series.instances.iter().map(|i| i.id))
        .collect();
    let info = SeriesInfo::read(&workspace, &ct);
    let stack = StackFrame::of_series(&info).expect("a stack");
    let rtstruct = workspace
        .files()
        .iter()
        .find(|open| kind(&open.file) == Some(RtKind::StructureSet))
        .expect("the structure set");
    let structures = structure_contours(&rtstruct.file);
    (dir, stack, structures)
}

/// The slices, by index, whose native view shows a contour of
/// `structure`.
fn slices_shown(stack: &StackFrame, structure: &StructureContours) -> Vec<usize> {
    let distances: Vec<f64> = (0..stack.len()).map(|i| stack.distance(i)).collect();
    (0..stack.len())
        .filter(|&i| {
            let tolerance = on_slice_tolerance(&distances, i);
            !native_section(&structure.contours, &stack.native(i), tolerance).is_empty()
        })
        .collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

/// The patient points of `section`'s segments' ends, in `frame`.
fn segment_ends(section: &Section, frame: &ViewFrame) -> Vec<(Vec3, Vec3)> {
    section
        .lines
        .iter()
        .map(|line| {
            assert_eq!(line.points.len(), 2, "a segment");
            let [a, b] = [line.points[0], line.points[1]].map(|(u, v)| frame.point(u, v));
            (a, b)
        })
        .collect()
}

fn distance(a: Vec3, b: Vec3) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

// @req-11.6 @req-11.20: on a gantry-tilted CT, a contour in one slice's
// tilted plane shows on that slice only, by its true position, and each
// reformat cuts it where its plane passes through.
#[test]
fn on_a_tilted_ct_the_contour_shows_on_its_own_slice_and_in_the_reformats() {
    let mut files = tilted_ct(DEFAULT_SEED);
    files.push(tilted_rtstruct(DEFAULT_SEED));
    let (_dir, stack, structures) = opened("tilted", files);
    assert_eq!(structures.len(), 1);
    let structure = &structures[0];
    assert_eq!(structure.color, Some(GEOMETRY_ROI_COLOUR));
    assert_eq!(structure.contours.len(), 1);
    assert_eq!(slices_shown(&stack, structure), [TILTED_CONTOUR_SLICE]);

    // On its slice, the square sits about the slice's centre, its sides
    // along the slice's rows and columns: 16 mm across, from its corner.
    let half = GEOMETRY_ROI_HALF;
    let native = stack.native(TILTED_CONTOUR_SLICE);
    let section = native_section(&structure.contours, &native, 0.5);
    let corners = &section.lines[0].points;
    let expected = [
        (8.0 - half, 8.0 - half),
        (8.0 + half, 8.0 - half),
        (8.0 + half, 8.0 + half),
        (8.0 - half, 8.0 + half),
    ];
    for (corner, expected) in corners.iter().zip(expected) {
        assert!(
            close(corner.0, expected.0) && close(corner.1, expected.1),
            "{corner:?} vs {expected:?}"
        );
    }

    // The reformats through the slice's centre, (0, 0, 10): the coronal
    // plane cuts the square along x, the sagittal one along its tilted
    // columns, each 6 mm long through the centre.
    let centre = stack.centre(TILTED_CONTOUR_SLICE);
    assert!(distance(centre, [0.0, 0.0, 10.0]) < 1e-4);
    for (view, along) in [(1, stack.row_direction), (2, stack.column_direction)] {
        let frame = stack.reformat(view, centre);
        let section = plane_section(&structure.contours, &frame, stack.step(0) / 2.0);
        let ends = segment_ends(&section, &frame);
        assert_eq!(ends.len(), 1, "view {view}");
        let (a, b) = ends[0];
        let (low, high) = (
            add_scaled(centre, along, -half),
            add_scaled(centre, along, half),
        );
        let matches = |p: Vec3, q: Vec3| distance(p, q) < 1e-4;
        assert!(
            (matches(a, low) && matches(b, high)) || (matches(a, high) && matches(b, low)),
            "view {view}: {a:?} to {b:?}"
        );
        // Filled, it covers the slice's slab about the cut.
        assert_eq!(section.fills.len(), 1);
    }
    // A reformat whose plane misses the square cuts nothing.
    let aside = add_scaled(centre, stack.column_direction, half + 1.0);
    assert!(plane_section(&structure.contours, &stack.reformat(1, aside), 1.0).is_empty());
}

// @req-11.6 @req-11.22: on a CT with missing slices, a contour shows on
// the slice it lies on; one in the missing band shows on no slice, and the
// reformats still cut it there, inside the blank band, without anything
// drawn between the two.
#[test]
fn on_a_gapped_ct_contours_show_where_they_lie() {
    let mut files = gap_ct(DEFAULT_SEED);
    files.push(gap_rtstruct(DEFAULT_SEED));
    let (_dir, stack, structures) = opened("gap", files);
    let structure = &structures[0];
    assert_eq!(structure.contours.len(), GAP_CONTOUR_SLICES.len());
    // Slice 4 of 23 is there: the stack's 5th, at z 10.
    let shown = slices_shown(&stack, structure);
    assert_eq!(shown, [GAP_CONTOUR_SLICES[0]]);
    assert!(close(stack.distance(shown[0]), 10.0));

    let centre = stack.centre(0);
    for view in [1, 2] {
        let frame = stack.reformat(view, centre);
        let section = plane_section(&structure.contours, &frame, stack.step(0) / 2.0);
        let mut zs: Vec<f64> = segment_ends(&section, &frame)
            .into_iter()
            .map(|(a, b)| {
                assert!(close(a[2], b[2]), "each in its axial plane");
                assert!(close(distance(a, b), 2.0 * GEOMETRY_ROI_HALF));
                a[2]
            })
            .collect();
        zs.sort_by(f64::total_cmp);
        let expected: Vec<f64> = GAP_CONTOUR_SLICES
            .iter()
            .map(|&i| i as f64 * GAP_SPACING)
            .collect();
        assert_eq!(zs.len(), 2, "view {view}");
        assert!(
            close(zs[0], expected[0]) && close(zs[1], expected[1]),
            "{zs:?}"
        );
        // The second lies in the missing band, from z 22.5 to 32.5.
        assert!(zs[1] > 22.5 && zs[1] < 32.5);
    }
}
