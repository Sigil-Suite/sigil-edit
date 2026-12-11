// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! RT Doses whose every value is known, for the dose on images
//! (requirements 11.8 and 11.23).
//!
//! The session's own dose (`rt/rtdose-01.dcm`) is constant, and the
//! corpus's `good/rtdose.dcm` random, so neither can be checked point by
//! point. Each dose here holds one linear field, [`dose_field`]:
//! `48 + 1.5x + y + z` Gy at patient point (x, y, z) mm, stored as whole
//! numbers in steps of its Dose Grid Scaling. Trilinear interpolation of a linear
//! field is exact, so the dose anywhere within the grid, and each isodose
//! line's place, is known to the stored step (2 mGy).
//!
//! - [`AnalyticDose::Gradient`]: on the small session's planning CT's own
//!   grid: 16 × 16 points 1 mm apart from (−8, −8), three frames at z 0, 2
//!   and 4 mm. Its values range from 28 to 69.5 Gy.
//! - [`AnalyticDose::Resampled`]: another grid from the CT's: 6 columns
//!   2.5 mm apart from x −6, 7 rows 2 mm apart from y −7, and three frames
//!   at uneven offsets 0, 1.5 and 4 mm from z −1 (z −1, 0.5 and 3). It
//!   covers only part of the CT, and none of its slice at z 4.
//! - [`AnalyticDose::Relative`]: the gradient dose with Dose Units
//!   RELATIVE, each value the field ÷ [`DOSE_PRESCRIPTION`], so 1.0 is the
//!   prescription.
//!
//! [`dose_session`] is the small session with its dose replaced by one of
//! these, its plan given a Dose Reference Sequence whose Target
//! Prescription Dose is [`DOSE_PRESCRIPTION`], the % levels' reference.
//! [`DOSE_TEST_POINTS`] names points on the CT's voxel centres, where the
//! nearest grid point's value and the interpolated one agree.

use crate::CorpusFile;
use crate::encode::{EXPLICIT_LE, Object, encode};
use crate::objects::{native_pixels, seq, t, us};
use crate::session::{SessionSpec, session_objects};

/// The Target Prescription Dose of [`dose_session`]'s plan, in Gy: 100%.
pub const DOSE_PRESCRIPTION: f64 = 60.0;

/// The RT Plan [`dose_session`] gives a prescription.
pub const DOSE_PLAN: &str = "rt/rtplan-01.dcm";

/// The RT Dose [`dose_session`] replaces.
pub const DOSE_FILE: &str = "rt/rtdose-01.dcm";

/// Named points of the planning CT, each on a voxel centre, in patient
/// mm, with the slice of the CT they are on, from 0: where the tests read
/// the dose at the cursor.
pub const DOSE_TEST_POINTS: [(&str, [f64; 3], usize); 4] = [
    ("centre", [0.0, 0.0, 2.0], 1),
    ("low corner", [-6.0, -5.0, 0.0], 0),
    ("high corner", [7.0, 6.0, 4.0], 2),
    ("near 95%", [4.0, 3.0, 2.0], 1),
];

/// The dose of every analytic dose at `point`, in Gy: see the module's
/// description.
pub fn dose_field(point: [f64; 3]) -> f64 {
    48.0 + 1.5 * point[0] + point[1] + point[2]
}

/// One of the doses of known values: see the module's description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalyticDose {
    /// On the planning CT's grid, in Gy.
    Gradient,
    /// On a grid of another spacing and extent, uneven frames, in Gy.
    Resampled,
    /// On the planning CT's grid, Dose Units RELATIVE.
    Relative,
}

/// A dose grid: its columns and rows, spacing (rows, then columns), the
/// first frame's top-left point, and each frame's offset.
struct DoseGridSpec {
    columns: u16,
    rows: u16,
    spacing: [f64; 2],
    origin: [f64; 3],
    offsets: &'static [f64],
}

impl AnalyticDose {
    /// Its grid.
    fn grid(self) -> DoseGridSpec {
        match self {
            AnalyticDose::Gradient | AnalyticDose::Relative => DoseGridSpec {
                columns: 16,
                rows: 16,
                spacing: [1.0, 1.0],
                origin: [-8.0, -8.0, 0.0],
                offsets: &[0.0, 2.0, 4.0],
            },
            AnalyticDose::Resampled => DoseGridSpec {
                columns: 6,
                rows: 7,
                spacing: [2.0, 2.5],
                origin: [-6.0, -7.0, -1.0],
                offsets: &[0.0, 1.5, 4.0],
            },
        }
    }

    /// Its Dose Units (3004,0002).
    pub fn units(self) -> &'static str {
        match self {
            AnalyticDose::Relative => "RELATIVE",
            _ => "GY",
        }
    }

    /// Its Dose Grid Scaling (3004,000E).
    pub fn scaling(self) -> &'static str {
        match self {
            AnalyticDose::Relative => "0.00004",
            _ => "0.002",
        }
    }

    /// Its value at `point` as the file holds it: [`dose_field`] in Gy, or
    /// for RELATIVE that ÷ [`DOSE_PRESCRIPTION`]; `None` outside its grid
    /// (past its outer grid points, or its first or last frame).
    pub fn known_at(self, point: [f64; 3]) -> Option<f64> {
        let grid = self.grid();
        let span = |at: f64, from: f64, count: u16, step: f64| {
            let last = from + f64::from(count - 1) * step;
            at >= from - 1e-6 && at <= last + 1e-6
        };
        let frames = grid.offsets;
        let inside = span(point[0], grid.origin[0], grid.columns, grid.spacing[1])
            && span(point[1], grid.origin[1], grid.rows, grid.spacing[0])
            && point[2] >= grid.origin[2] + frames[0] - 1e-6
            && point[2] <= grid.origin[2] + frames[frames.len() - 1] + 1e-6;
        if !inside {
            return None;
        }
        let gy = dose_field(point);
        Some(match self {
            AnalyticDose::Relative => gy / DOSE_PRESCRIPTION,
            _ => gy,
        })
    }

    /// The RT Dose's grid and pixels, in place of `object`'s, keeping its
    /// identifiers, Frame of Reference and referenced plan.
    fn apply(self, object: &mut Object) {
        let grid = self.grid();
        let replaced = [
            0x0018_0050,
            0x0020_0032,
            0x0020_0037,
            0x0028_0002,
            0x0028_0004,
            0x0028_0008,
            0x0028_0010,
            0x0028_0011,
            0x0028_0030,
            0x0028_0100,
            0x0028_0101,
            0x0028_0102,
            0x0028_0103,
            0x3004_0002,
            0x3004_000C,
            0x3004_000E,
            0x7FE0_0010,
        ];
        object.elements.retain(|e| !replaced.contains(&e.tag));
        let join = |values: &[f64]| {
            values
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\\")
        };
        let scaling: f64 = self.scaling().parse().expect("a number");
        let mut pixels = Vec::new();
        for offset in grid.offsets {
            for row in 0..grid.rows {
                for column in 0..grid.columns {
                    let point = [
                        grid.origin[0] + f64::from(column) * grid.spacing[1],
                        grid.origin[1] + f64::from(row) * grid.spacing[0],
                        grid.origin[2] + offset,
                    ];
                    let value = self.known_at(point).expect("on its grid");
                    pixels.push((value / scaling).round() as u16);
                }
            }
        }
        object.elements.extend([
            t(0x0020_0032, "DS", &join(&grid.origin)),
            t(0x0020_0037, "DS", "1\\0\\0\\0\\1\\0"),
            us(0x0028_0002, &[1]),
            t(0x0028_0004, "CS", "MONOCHROME2"),
            t(0x0028_0008, "IS", &grid.offsets.len().to_string()),
            us(0x0028_0010, &[grid.rows]),
            us(0x0028_0011, &[grid.columns]),
            t(0x0028_0030, "DS", &join(&grid.spacing)),
            us(0x0028_0100, &[16]),
            us(0x0028_0101, &[16]),
            us(0x0028_0102, &[15]),
            us(0x0028_0103, &[0]),
            t(0x3004_0002, "CS", self.units()),
            t(0x3004_000C, "DS", &join(grid.offsets)),
            t(0x3004_000E, "DS", self.scaling()),
            native_pixels(pixels),
        ]);
        object.sort_by_tag();
    }
}

/// The small session with [`DOSE_FILE`] replaced by `dose` (the same
/// file, identifiers and referenced plan, its grid, units and values
/// `dose`'s), and [`DOSE_PLAN`] given a Dose Reference Sequence whose
/// Target Prescription Dose is [`DOSE_PRESCRIPTION`].
pub fn dose_session(seed: u64, dose: AnalyticDose) -> Vec<CorpusFile> {
    session_objects(seed, &SessionSpec::SMALL)
        .map(|(name, mut object)| {
            if name == DOSE_FILE {
                dose.apply(&mut object);
            } else if name == DOSE_PLAN {
                object.elements.push(seq(
                    0x300A_0010,
                    vec![vec![
                        t(0x300A_0012, "IS", "1"),
                        t(0x300A_0014, "CS", "SITE"),
                        t(0x300A_0020, "CS", "TARGET"),
                        t(0x300A_0026, "DS", &DOSE_PRESCRIPTION.to_string()),
                    ]],
                ));
                object.sort_by_tag();
            }
            CorpusFile {
                bytes: encode(&object, &EXPLICIT_LE),
                name,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_dicom::{DataSet, LoadMode, Value, parse_bytes};

    fn parsed(files: &[CorpusFile], name: &str) -> sigiledit_dicom::DicomFile {
        let file = files.iter().find(|f| f.name == name).expect(name);
        parse_bytes(&file.bytes, LoadMode::Full).unwrap()
    }

    fn text(data_set: &DataSet, tag: u32) -> String {
        match data_set.get(tag).map(|e| &e.value) {
            Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                .trim_end_matches(['\0', ' '])
                .to_owned(),
            other => panic!("{tag:08X}: {other:?}"),
        }
    }

    /// The stored values of `file`'s Pixel Data.
    fn stored(file: &sigiledit_dicom::DicomFile) -> Vec<u16> {
        match &file.body.get(0x7FE0_0010).unwrap().value {
            Value::Bytes(bytes) => bytes
                .chunks(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_dose_replaces_the_sessions_and_keeps_its_references() {
        let plain = crate::session(crate::DEFAULT_SEED, &SessionSpec::SMALL);
        for dose in [
            AnalyticDose::Gradient,
            AnalyticDose::Resampled,
            AnalyticDose::Relative,
        ] {
            let files = dose_session(crate::DEFAULT_SEED, dose);
            let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
            let plain_names: Vec<&str> = plain.iter().map(|f| f.name.as_str()).collect();
            assert_eq!(names, plain_names, "the same files");
            let (new, old) = (parsed(&files, DOSE_FILE), parsed(&plain, DOSE_FILE));
            for tag in [0x0008_0018, 0x0020_000D, 0x0020_0052] {
                assert_eq!(text(&new.body, tag), text(&old.body, tag));
            }
            assert_eq!(text(&new.body, 0x3004_0002), dose.units());
            let grid = dose.grid();
            assert_eq!(
                stored(&new).len(),
                usize::from(grid.columns) * usize::from(grid.rows) * grid.offsets.len()
            );
            // The plan prescribes 60 Gy.
            let plan = parsed(&files, DOSE_PLAN);
            let Value::Sequence(references) = &plan.body.get(0x300A_0010).unwrap().value else {
                panic!("a sequence");
            };
            assert_eq!(
                text(&references.items[0].data_set, 0x300A_0026),
                DOSE_PRESCRIPTION.to_string()
            );
        }
    }

    #[test]
    fn the_stored_values_are_the_field_at_each_grid_point() {
        let files = dose_session(crate::DEFAULT_SEED, AnalyticDose::Resampled);
        let values = stored(&parsed(&files, DOSE_FILE));
        // Frame 2 (z 3), row 1 (y −5), column 3 (x 1.5).
        let index = 2 * 42 + 6 + 3;
        let gy = f64::from(values[index]) * 0.002;
        assert!((gy - dose_field([1.5, -5.0, 3.0])).abs() < 0.002);
        let files = dose_session(crate::DEFAULT_SEED, AnalyticDose::Relative);
        let values = stored(&parsed(&files, DOSE_FILE));
        // Frame 0, row 0, column 0: (−8, −8, 0).
        let relative = f64::from(values[0]) * 0.00004;
        assert!((relative - dose_field([-8.0, -8.0, 0.0]) / 60.0).abs() < 0.00004);
    }

    #[test]
    fn the_known_dose_is_none_outside_each_grid() {
        let gradient = AnalyticDose::Gradient;
        assert_eq!(gradient.known_at([0.0, 0.0, 2.0]), Some(50.0));
        assert_eq!(gradient.known_at([7.0, 7.0, 4.0]), Some(69.5));
        assert_eq!(gradient.known_at([0.0, 0.0, 4.5]), None);
        assert_eq!(gradient.known_at([7.5, 0.0, 2.0]), None);
        let resampled = AnalyticDose::Resampled;
        assert_eq!(
            resampled.known_at([6.5, 5.0, 3.0]),
            Some(dose_field([6.5, 5.0, 3.0]))
        );
        assert_eq!(resampled.known_at([7.0, 0.0, 2.0]), None);
        assert_eq!(
            resampled.known_at([0.0, 0.0, 4.0]),
            None,
            "the CT's slice at z 4"
        );
        assert_eq!(
            AnalyticDose::Relative.known_at([0.0, 0.0, 2.0]),
            Some(50.0 / 60.0)
        );
        for (name, point, slice) in DOSE_TEST_POINTS {
            assert!(gradient.known_at(point).is_some(), "{name}");
            assert_eq!(point[2], slice as f64 * 2.0, "{name} is on its slice");
            assert!(
                point[..2].iter().all(|c| c.fract() == 0.0),
                "{name}: a voxel centre"
            );
        }
    }
}
