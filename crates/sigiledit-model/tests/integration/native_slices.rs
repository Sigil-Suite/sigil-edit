// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 1.19 and 11.24 (SE-69), on the
//! synthetic patient's objects opened from a real folder: each image
//! series' native slices in order at their true positions, in their unit,
//! with the values the pixels give.
//!
//! - CT in HU; classic MR; enhanced multi-frame MR, frames in order at
//!   their own per-frame positions.
//! - PET in SUVbw matching the corpus's hand-computed values, and without
//!   the tags SUV needs, in Bq/ml with a note naming every missing one.
//! - NM frames chosen by detector, energy window and gate.

use std::path::PathBuf;

use sigiledit_model::graphics::nm::NmSelector;
use sigiledit_model::graphics::sample::{nearest, no_gaps, trilinear};
use sigiledit_model::graphics::series::{Modality, Plane, SeriesInfo};
use sigiledit_model::graphics::volume::{RescaledFrame, Volume, VolumeSlice};
use sigiledit_model::graphics::window_level::{LinkedWindowLevel, WindowChoice};
use sigiledit_model::pixels::{SeriesPixels, load_series};
use sigiledit_model::{
    CommandKind, Edit, ElementPath, FileId, Source, StdFs, Workspace, build_tree,
};
use test_corpus::{CorpusFile, DEFAULT_SEED, PET_SUV_FACTOR, gated_nm, generate, write_files};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-native-{test}-{}", std::process::id()));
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

/// The synthetic patient's known-good objects whose names start with
/// `prefix`.
fn objects(prefix: &str) -> Vec<CorpusFile> {
    generate(DEFAULT_SEED)
        .files
        .into_iter()
        .filter(|file| file.name.starts_with(prefix))
        .collect()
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

/// The files of the one series of `modality`, in the tree's order.
fn series(workspace: &Workspace, modality: &str) -> Vec<FileId> {
    let tree = build_tree(workspace);
    let series: Vec<_> = tree.series().filter(|s| s.modality == modality).collect();
    assert_eq!(series.len(), 1, "one {modality} series");
    series[0].instances.iter().map(|i| i.id).collect()
}

/// The series' headers and pixels, as the graphics view reads them.
fn read(workspace: &Workspace, modality: &str) -> (SeriesInfo, SeriesPixels) {
    let ids = series(workspace, modality);
    let info = SeriesInfo::read(workspace, &ids);
    let pixels = load_series(workspace, &ids, &StdFs, &mut |_, _| {}).unwrap();
    (info, pixels)
}

/// The volume of `info`'s slices, reading `pixels` rescaled into the
/// display unit.
fn volume<'a>(info: &SeriesInfo, pixels: &'a SeriesPixels) -> Volume<RescaledFrame<'a>> {
    let factor = info.display_unit().factor;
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
                        factor,
                    },
                }
            })
            .collect(),
    }
}

/// The stored value of pixel `column`, `row` of slice `index`.
fn stored(
    info: &SeriesInfo,
    pixels: &SeriesPixels,
    index: usize,
    column: usize,
    row: usize,
) -> i64 {
    let slice = info.slices[index];
    let file = pixels.files.iter().find(|f| f.id == slice.file).unwrap();
    file.frames[slice.frame]
        .values
        .get(row * info.columns + column)
        .unwrap()
}

/// The z of each slice, in order.
fn zs(info: &SeriesInfo) -> Vec<f64> {
    info.slices.iter().map(|s| s.position.unwrap()[2]).collect()
}

// @req-1.19 @req-11.1: CT shows in HU, its slices in order at their
// positions, on Soft tissue.
#[test]
fn ct_shows_in_hu_slices_in_order_at_their_positions() {
    let (_dir, workspace) = opened("ct", objects("good/ct-"));
    let (info, pixels) = read(&workspace, "CT");
    assert_eq!(info.modality, Modality::Ct);
    assert_eq!(info.plane, Plane::Axial);
    assert_eq!(zs(&info), [0.0, 2.0, 4.0]);
    assert_eq!(info.position_text(1), "z 2.0 mm · 2/3");
    let unit = info.display_unit();
    assert_eq!(unit.label, "HU");
    assert_eq!(info.title(&unit), "Axial");
    let window = LinkedWindowLevel::new(info.modality, info.file_window, &[]);
    assert_eq!(window.choice, WindowChoice::Preset(0));
    // Rescale Intercept −1024: the value is the stored value less 1024.
    let volume = volume(&info, &pixels);
    let point = volume.point(1, 5.0, 6.0).unwrap();
    let voxel = nearest(&volume, point).unwrap();
    assert_eq!((voxel.column, voxel.row, voxel.slice), (5, 6, 1));
    let hu = stored(&info, &pixels, 1, 5, 6) - 1024;
    assert_eq!(voxel.value, hu as f32);
    assert_eq!(trilinear(&volume, point, no_gaps), Some(hu as f32));
}

// @req-1.19: classic MR displays, in its stored values, on Auto.
#[test]
fn classic_mr_displays_in_its_stored_values() {
    let (_dir, workspace) = opened("mr", objects("good/mr-"));
    let (info, pixels) = read(&workspace, "MR");
    assert!(!info.enhanced);
    assert_eq!(zs(&info), [0.0, 2.0]);
    let unit = info.display_unit();
    assert_eq!((unit.label.as_str(), unit.factor), ("", 1.0));
    assert_eq!(info.title(&unit), "Axial");
    let values: Vec<f32> = pixels
        .frames()
        .flat_map(|f| f.values.to_i64())
        .map(|v| v as f32)
        .collect();
    let window = LinkedWindowLevel::new(info.modality, info.file_window, &values);
    assert_eq!(window.choice, WindowChoice::Auto);
    assert!(window.window.width >= 1.0);
    let volume = volume(&info, &pixels);
    let voxel = nearest(&volume, volume.point(0, 2.0, 3.0).unwrap()).unwrap();
    assert_eq!(voxel.value, stored(&info, &pixels, 0, 2, 3) as f32);
}

// @req-1.19: an enhanced multi-frame MR's frames display in order, each at
// its own per-frame position.
#[test]
fn enhanced_mr_frames_display_in_order_at_their_own_positions() {
    let (_dir, workspace) = opened("enhanced-mr", objects("good/enhanced-mr"));
    let (info, pixels) = read(&workspace, "MR");
    assert!(info.enhanced);
    assert_eq!(info.slices.len(), 2);
    assert_eq!(
        info.slices.iter().map(|s| s.frame).collect::<Vec<_>>(),
        [0, 1]
    );
    assert_eq!(zs(&info), [0.0, 2.0], "the per-frame positions");
    assert_eq!(info.position_text(1), "z 2.0 mm · 2/2");
    let unit = info.display_unit();
    assert_eq!(info.title(&unit), "MR · Enhanced");
    assert_eq!(info.chip(1, &unit).unwrap().text, "Frame 2 / 2");
    // Each frame is read at its own place: the second frame's values at z 2.
    let volume = volume(&info, &pixels);
    let voxel = nearest(&volume, [-8.0 + 4.0, -8.0 + 1.0, 2.0]).unwrap();
    assert_eq!((voxel.column, voxel.row, voxel.slice), (4, 1, 1));
    assert_eq!(voxel.value, stored(&info, &pixels, 1, 4, 1) as f32);
}

// @req-11.24 @req-1.19: PET with the dose and timing tags shows SUVbw that
// matches the corpus's hand-computed values; without some of them, it
// shows in Bq/ml with a note naming each one missing.
#[test]
fn pet_shows_suv_when_it_can_and_stored_units_naming_what_is_missing_when_not() {
    let (_dir, mut workspace) = opened("pet", objects("good/pet-"));
    let (info, pixels) = read(&workspace, "PT");
    let unit = info.display_unit();
    assert!(unit.suv);
    assert!(
        (unit.factor - PET_SUV_FACTOR).abs() < 1e-12,
        "{}",
        unit.factor
    );
    assert_eq!(info.title(&unit), "PET · SUVbw");
    assert_eq!(info.chip(0, &unit), None);
    let suv = volume(&info, &pixels);
    for (slice, column, row) in [(0, 0, 0), (1, 7, 9), (1, 15, 15)] {
        let voxel = nearest(&suv, suv.point(slice, column as f64, row as f64).unwrap()).unwrap();
        // SUV by hand: Bq/ml × 70,000 g / 70e6 Bq, the stored value / 1000.
        let by_hand = stored(&info, &pixels, slice, column, row) as f64 / 1000.0;
        assert!(
            (f64::from(voxel.value) - by_hand).abs() < 1e-4,
            "{voxel:?} {by_hand}"
        );
    }

    // Patient's Weight, the Radiopharmaceutical Start Time and Series Time
    // taken out of every file.
    let ids = series(&workspace, "PT");
    let start_time = ElementPath::nested(
        vec![sigiledit_model::PathStep {
            sequence: 0x0054_0016,
            item: 0,
        }],
        0x0018_1072,
    );
    let edits = ids
        .iter()
        .flat_map(|&file| {
            [
                ElementPath::top(0x0010_1030),
                ElementPath::top(0x0008_0031),
                start_time.clone(),
            ]
            .map(|path| Edit::DeleteElement { file, path })
        })
        .collect();
    workspace
        .apply(CommandKind::DeleteElement, edits, Source::User)
        .unwrap();
    let (info, pixels) = read(&workspace, "PT");
    let unit = info.display_unit();
    assert!(!unit.suv);
    assert_eq!((unit.label.as_str(), unit.factor), ("Bq/ml", 1.0));
    assert_eq!(info.title(&unit), "PET · Bq/ml");
    let chip = info.chip(0, &unit).unwrap();
    assert!(chip.warning);
    assert_eq!(
        chip.text,
        "No SUV: Radiopharmaceutical Start Time, Patient's Weight and Series Time missing"
    );
    let volume = volume(&info, &pixels);
    let voxel = nearest(&volume, volume.point(0, 3.0, 3.0).unwrap()).unwrap();
    assert_eq!(
        voxel.value,
        stored(&info, &pixels, 0, 3, 3) as f32,
        "Bq/ml as stored"
    );
}

// @req-1.19: a multi-frame NM image's frames are chosen by detector,
// energy window and gate.
#[test]
fn nm_frames_are_chosen_by_detector_energy_window_and_gate() {
    // The synthetic patient's NM: two detectors, one energy window, not
    // gated.
    let (_dir, workspace) = opened("nm", objects("good/nm"));
    let (info, pixels) = read(&workspace, "NM");
    assert_eq!(pixels.frame_count(), 2);
    let nm = info.nm.clone().unwrap();
    assert_eq!(nm.detectors(), [1, 2]);
    assert_eq!(nm.energy_windows(), [1]);
    assert!(nm.gates().is_empty());
    assert_eq!(nm.frame_for(2, 1, None), Some(1));
    let unit = info.display_unit();
    assert_eq!(info.title(&unit), "NM · multi-frame");
    assert_eq!(
        info.chip(1, &unit).unwrap().text,
        "Detector 2 · Energy window 1 · Gate \u{2013} · Frame 2 / 2"
    );

    // Its gated variant: two detectors × two gates.
    let (_dir, workspace) = opened("nm-gated", vec![gated_nm(DEFAULT_SEED)]);
    let (info, pixels) = read(&workspace, "NM");
    assert_eq!(pixels.frame_count(), 4);
    let nm = info.nm.clone().unwrap();
    assert_eq!(nm.gates(), [1, 2]);
    for (frame, &(detector, window, gate)) in test_corpus::GATED_NM_FRAMES.iter().enumerate() {
        assert_eq!(nm.frame_for(detector, window, Some(gate)), Some(frame));
    }
    assert_eq!(nm.choose(0, NmSelector::Detector, 2), Some(2));
    assert_eq!(nm.choose(2, NmSelector::Gate, 2), Some(3));
    assert_eq!(
        info.chip(3, &unit).unwrap().text,
        "Detector 2 · Energy window 1 · Gate 2 · Frame 4 / 4"
    );
    // NM keeps its frame order.
    assert_eq!(
        info.slices.iter().map(|s| s.frame).collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
}
