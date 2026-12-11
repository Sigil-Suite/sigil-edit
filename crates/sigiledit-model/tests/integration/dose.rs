// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 11.8 and 11.23 (SE-72), on the
//! synthetic patient with a dose of known values ([`dose_session`]),
//! opened from a real folder: the dose grid read from its headers and its
//! decoded pixels, as the graphics view reads them.
//!
//! - The dose at each named point is the known dose within 0.5%, nearest
//!   and interpolated, and there is none outside the grid.
//! - The dose on a grid of another spacing and extent, with uneven
//!   frames, resampled to the CT's axial, coronal and sagittal planes and
//!   to an oblique one: every isodose line lies where the known dose has
//!   its level.
//! - A RELATIVE dose has % levels only.

use std::path::PathBuf;

use sigiledit_model::graphics::dose::draw::isolines;
use sigiledit_model::graphics::dose::levels::{
    DoseUnits, Reference, ReferenceSource, Unit, effective, reference_dose, to_gy,
};
use sigiledit_model::graphics::dose::{DoseHeader, DoseVolume, prescription, resample_plane};
use sigiledit_model::graphics::reformat::{Grid, StackFrame, ViewFrame};
use sigiledit_model::graphics::series::SeriesInfo;
use sigiledit_model::graphics::volume::normalize;
use sigiledit_model::pixels::load_series;
use sigiledit_model::rt::{RtKind, kind};
use sigiledit_model::{FileId, StdFs, Workspace, build_tree};
use test_corpus::{
    AnalyticDose, DEFAULT_SEED, DOSE_PRESCRIPTION, DOSE_TEST_POINTS, dose_field, dose_session,
    write_files,
};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-dose-{test}-{}", std::process::id()));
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

/// The synthetic patient with `dose`, opened: the planning CT's stack,
/// the dose's header and volume, and its plan's prescription.
struct Opened {
    _dir: TempDir,
    stack: StackFrame,
    header: DoseHeader,
    volume: DoseVolume,
    prescription: Option<f64>,
}

fn opened(test: &str, dose: AnalyticDose) -> Opened {
    let dir = TempDir::new(test);
    let files = dose_session(DEFAULT_SEED, dose);
    let count = files.len();
    write_files(files, &dir.0).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(std::slice::from_ref(&dir.0), &StdFs);
    assert_eq!(report.opened, count, "{:?}", report.skipped);
    let tree = build_tree(&workspace);
    let ct: Vec<FileId> = tree
        .series()
        .find(|series| series.name == "CT-Sim")
        .expect("the planning CT")
        .instances
        .iter()
        .map(|i| i.id)
        .collect();
    let stack = StackFrame::of_series(&SeriesInfo::read(&workspace, &ct)).expect("a stack");
    let of_kind = |wanted: RtKind| {
        workspace
            .files()
            .iter()
            .find(|open| kind(&open.file) == Some(wanted))
            .expect("the file")
    };
    let dose_file = of_kind(RtKind::Dose);
    let header = DoseHeader::read(&dose_file.file).expect("a dose grid");
    let pixels = load_series(&workspace, &[dose_file.id], &StdFs, &mut |_, _| {}).unwrap();
    let frames: Vec<_> = pixels.frames().cloned().collect();
    let volume = DoseVolume::new(&header, &frames).expect("a dose volume");
    let prescription = prescription(&of_kind(RtKind::Plan).file);
    Opened {
        _dir: dir,
        stack,
        header,
        volume,
        prescription,
    }
}

fn within_half_a_percent(value: f64, known: f64) -> bool {
    (value - known).abs() <= known.abs() * 0.005
}

// @req-11.8: the dose at the cursor matches the synthetic dose's known
// value at each named point within 0.5%; outside the grid there is none.
#[test]
fn the_dose_at_each_named_point_is_the_known_dose() {
    let dose = opened("gradient", AnalyticDose::Gradient);
    assert_eq!(dose.prescription, Some(DOSE_PRESCRIPTION));
    for (name, point, _) in DOSE_TEST_POINTS {
        let known = AnalyticDose::Gradient.known_at(point).unwrap();
        let interpolated = dose.volume.value_at(point).expect(name);
        let nearest = dose.volume.nearest_at(point).expect(name);
        assert!(
            within_half_a_percent(interpolated, known),
            "{name}: {interpolated} vs {known}"
        );
        assert!(
            within_half_a_percent(nearest, known),
            "{name}: {nearest} vs {known}"
        );
    }
    // Between grid points, the interpolated dose is still the field's.
    let between = [1.3, -2.7, 3.1];
    assert!(within_half_a_percent(
        dose.volume.value_at(between).unwrap(),
        dose_field(between)
    ));
    // Past the CT's last slice, z 4, and its edge: none.
    assert_eq!(dose.volume.value_at([0.0, 0.0, 4.5]), None);
    assert_eq!(dose.volume.value_at([7.5, 0.0, 2.0]), None);
}

/// Every vertex of the isodose lines of `level` Gy on `frame`, sampled on
/// `grid`, as patient points; checks each lies where the known dose has
/// that level. Gives how many there were.
fn check_lines(
    volume: &DoseVolume,
    frame: &ViewFrame,
    grid: Grid,
    level: f64,
    what: &str,
) -> usize {
    let values = resample_plane(volume, frame, grid);
    let mut count = 0;
    for line in isolines(&values, grid, level) {
        for (u, v) in line {
            let p = frame.point(u, v);
            let known = AnalyticDose::Resampled.known_at(p);
            let Some(known) = known else {
                panic!("{what}: a line vertex outside the grid at {p:?}");
            };
            assert!(
                (known - level).abs() < 0.02,
                "{what}: at {p:?} the dose is {known}, not {level}"
            );
            count += 1;
        }
    }
    count
}

// @req-11.8: a dose grid with different spacing and extent from the CT,
// resampled to each displayed plane: its isodose lines sit where the
// known dose distribution puts them, on the axial, coronal and sagittal
// planes and on an oblique one.
#[test]
fn a_dose_on_another_grid_is_resampled_to_each_displayed_plane() {
    let dose = opened("resampled", AnalyticDose::Resampled);
    assert_eq!(dose.header.pixel_spacing, [2.0, 2.5]);
    assert_eq!(dose.header.offsets, [0.0, 1.5, 4.0]);
    let reference =
        reference_dose(dose.header.units, dose.prescription, dose.volume.max).expect("a reference");
    assert_eq!(reference.source, ReferenceSource::Prescription);
    let stack = &dose.stack;
    let through = [0.0, -1.0, 0.5];
    let mut planes: Vec<(String, ViewFrame, Grid)> = Vec::new();
    for slice in 0..stack.len() {
        let frame = stack.native(slice);
        let grid = Grid {
            columns: stack.columns,
            rows: stack.rows,
            spacing: [stack.pixel_spacing[1], stack.pixel_spacing[0]],
        };
        planes.push((format!("axial {slice}"), frame, grid));
    }
    for view in [1, 2] {
        planes.push((
            format!("view {view}"),
            stack.reformat(view, through),
            stack.grid(view),
        ));
    }
    // An oblique plane, tilted 25° from axial about y, through (0, −1, 1).
    let tilt = 25.0_f64.to_radians();
    let right = normalize([tilt.cos(), 0.0, tilt.sin()]);
    let oblique = ViewFrame {
        origin: [-7.0 * right[0], -8.0, 1.0 - 7.0 * right[2]],
        right,
        down: [0.0, 1.0, 0.0],
        size: [14.0, 16.0],
    };
    planes.push((
        "oblique".to_owned(),
        oblique,
        Grid {
            columns: 56,
            rows: 64,
            spacing: [0.25, 0.25],
        },
    ));
    let mut drawn = 0;
    for (what, frame, grid) in &planes {
        for percent in [105.0, 95.0, 80.0, 50.0] {
            let level = to_gy(percent, reference.dose);
            drawn += check_lines(&dose.volume, frame, *grid, level, what);
        }
    }
    assert!(drawn > 20, "lines were drawn: {drawn} vertices");
    // The CT's slice at z 4 is past the dose's last frame (z 3): no line.
    let values = resample_plane(
        &dose.volume,
        &stack.native(2),
        Grid {
            columns: 16,
            rows: 16,
            spacing: [1.0, 1.0],
        },
    );
    assert!(values.iter().all(|v| *v == f32::MIN), "blank");
}

// @req-11.23: a dose whose Dose Units is RELATIVE shows its levels and
// the dose at the cursor in % only; Gy is disabled.
#[test]
fn a_relative_dose_has_percent_levels_only() {
    let dose = opened("relative", AnalyticDose::Relative);
    assert_eq!(dose.header.units, DoseUnits::Relative);
    assert!(!dose.header.units.gy_allowed());
    let reference = reference_dose(dose.header.units, dose.prescription, dose.volume.max);
    assert_eq!(
        reference,
        Some(Reference {
            dose: 1.0,
            source: ReferenceSource::Relative
        })
    );
    assert_eq!(
        effective(Unit::Gy, dose.header.units, reference),
        Unit::Percent
    );
    for (name, point, _) in DOSE_TEST_POINTS {
        let known = dose_field(point) / DOSE_PRESCRIPTION;
        let value = dose.volume.value_at(point).expect(name);
        assert!(within_half_a_percent(value, known), "{name}");
    }
}
