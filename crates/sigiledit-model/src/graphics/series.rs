// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What an image series' headers say of its slices (requirements 11.1,
//! 1.19, 11.24), read from the open files as the workspace holds them,
//! pending edits included, and never from Pixel Data.
//!
//! - Each frame of each file is a slice, at its true position: an
//!   enhanced multi-frame image's Plane Position (0020,9113) in its
//!   Per-Frame Functional Groups (5200,9230), else in its Shared
//!   Functional Groups (5200,9229), else the file's Image Position
//!   (Patient) (0020,0032). Orientation, Pixel Spacing and rescale come
//!   from the frame's group, the shared group or the file the same way.
//! - Slices are put in order along the slice normal (Image Orientation's
//!   row direction × column direction), so a slice's index and position
//!   come from where it is, not from file names or Instance Number. An NM
//!   image keeps its frame order: its frames are views by detector, energy
//!   window and gate ([`super::nm`]), not a stack.
//! - Each slice keeps its own orientation. A series whose slices have more
//!   than one (11.25) is grouped by orientation first, largest group first
//!   ([`super::geometry::group_by_orientation`]), each group in order along
//!   its own normal; [`SeriesInfo::stacks`] splits it into one stack per
//!   orientation for display, and the files are not changed.
//! - A stack's geometry gives its warning chips (11.20 to 11.22,
//!   [`SeriesInfo::geometry_chips`]): a gantry tilt, missing slices and
//!   irregular spacing ([`super::geometry`]).
//! - The plane a series was acquired in is the axis the normal is nearest:
//!   Axial, Coronal or Sagittal. A series of any plane shows natively in
//!   the Axial viewport, titled by its plane.
//! - The display unit ([`SeriesInfo::display_unit`]): HU for CT, stored
//!   values for MR and NM, and for PET SUVbw when it can be worked out,
//!   else its stored unit with a note naming what is missing.

use sigiledit_dicom::{ByteOrder, DataSet, DicomFile, Value};

use super::geometry::{
    self, Gap, find_gaps, gap_chip, irregular_chip, is_irregular, orientations_chip, spacing_range,
    tilt_chip, tilt_degrees, usual_spacing,
};
use super::nm::NmFrames;
use super::sample::{position_readout, readout_decimals};
use super::units::{SuvError, SuvInputs, SuvScale, parse_time, pet_unit, suv_bw};
use super::volume::{Geometry, Vec3, cross, dot, normalize};
use super::window_level::WindowLevel;
use crate::pixels::PixelParams;
use crate::rt::{plain, values};
use crate::workspace::{FileId, Workspace};

/// (0008,0031) Series Time.
const SERIES_TIME: u32 = 0x0008_0031;
/// (0008,0032) Acquisition Time.
const ACQUISITION_TIME: u32 = 0x0008_0032;
/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;
/// (0010,1030) Patient's Weight.
const PATIENT_WEIGHT: u32 = 0x0010_1030;
/// (0018,0050) Slice Thickness.
const SLICE_THICKNESS: u32 = 0x0018_0050;
/// (0018,1120) Gantry/Detector Tilt.
const GANTRY_TILT: u32 = 0x0018_1120;
/// (0018,1072) Radiopharmaceutical Start Time.
const START_TIME: u32 = 0x0018_1072;
/// (0018,1074) Radionuclide Total Dose.
const TOTAL_DOSE: u32 = 0x0018_1074;
/// (0018,1075) Radionuclide Half Life.
const HALF_LIFE: u32 = 0x0018_1075;
/// (0020,0032) Image Position (Patient).
const IMAGE_POSITION: u32 = 0x0020_0032;
/// (0020,0037) Image Orientation (Patient).
const IMAGE_ORIENTATION: u32 = 0x0020_0037;
/// (0020,9113) Plane Position Sequence.
const PLANE_POSITION: u32 = 0x0020_9113;
/// (0020,9116) Plane Orientation Sequence.
const PLANE_ORIENTATION: u32 = 0x0020_9116;
/// (0028,0009) Frame Increment Pointer.
const FRAME_INCREMENT_POINTER: u32 = 0x0028_0009;
/// (0028,0030) Pixel Spacing.
const PIXEL_SPACING: u32 = 0x0028_0030;
/// (0028,1050) Window Center.
const WINDOW_CENTER: u32 = 0x0028_1050;
/// (0028,1051) Window Width.
const WINDOW_WIDTH: u32 = 0x0028_1051;
/// (0028,1052) Rescale Intercept.
const RESCALE_INTERCEPT: u32 = 0x0028_1052;
/// (0028,1053) Rescale Slope.
const RESCALE_SLOPE: u32 = 0x0028_1053;
/// (0028,9110) Pixel Measures Sequence.
const PIXEL_MEASURES: u32 = 0x0028_9110;
/// (0028,9132) Frame VOI LUT Sequence.
const FRAME_VOI_LUT: u32 = 0x0028_9132;
/// (0028,9145) Pixel Value Transformation Sequence.
const PIXEL_VALUE_TRANSFORMATION: u32 = 0x0028_9145;
/// (0054,0016) Radiopharmaceutical Information Sequence.
const RADIOPHARMACEUTICAL_INFORMATION: u32 = 0x0054_0016;
/// (0054,0022) Detector Information Sequence.
const DETECTOR_INFORMATION: u32 = 0x0054_0022;
/// (0054,1001) Units.
const UNITS: u32 = 0x0054_1001;
/// (0054,1102) Decay Correction.
const DECAY_CORRECTION: u32 = 0x0054_1102;
/// (5200,9229) Shared Functional Groups Sequence.
const SHARED_GROUPS: u32 = 0x5200_9229;
/// (5200,9230) Per-Frame Functional Groups Sequence.
const PER_FRAME_GROUPS: u32 = 0x5200_9230;

/// The axial orientation, for a file that gives none.
const AXIAL: [f64; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// The modalities the graphics view draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modality {
    /// CT.
    Ct,
    /// MR.
    Mr,
    /// PET (`PT`).
    Pet,
    /// NM.
    Nm,
    /// Any other.
    Other,
}

impl Modality {
    /// The modality of Modality (0008,0060)'s `text`.
    pub fn from_code(text: &str) -> Modality {
        match text.trim() {
            "CT" => Modality::Ct,
            "MR" => Modality::Mr,
            "PT" => Modality::Pet,
            "NM" => Modality::Nm,
            _ => Modality::Other,
        }
    }
}

/// The patient plane a series was acquired in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plane {
    /// Normal along z, head to foot.
    Axial,
    /// Normal along y, front to back.
    Coronal,
    /// Normal along x, side to side.
    Sagittal,
}

impl Plane {
    /// The plane whose normal `normal` is nearest.
    pub fn of_normal(normal: Vec3) -> Plane {
        let [x, y, z] = normal.map(f64::abs);
        if z >= x && z >= y {
            Plane::Axial
        } else if y >= x {
            Plane::Coronal
        } else {
            Plane::Sagittal
        }
    }

    /// Its title: *Axial*, *Coronal* or *Sagittal*.
    pub fn title(self) -> &'static str {
        match self {
            Plane::Axial => "Axial",
            Plane::Coronal => "Coronal",
            Plane::Sagittal => "Sagittal",
        }
    }

    /// The patient axis its slices step along: `z`, `y` or `x`.
    pub fn axis(self) -> char {
        match self {
            Plane::Axial => 'z',
            Plane::Coronal => 'y',
            Plane::Sagittal => 'x',
        }
    }

    /// The index of [`Plane::axis`] in a patient-space point: 0 for x, 1
    /// for y, 2 for z.
    pub fn axis_index(self) -> usize {
        match self {
            Plane::Axial => 2,
            Plane::Coronal => 1,
            Plane::Sagittal => 0,
        }
    }
}

/// Rescale Slope and Intercept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rescale {
    /// Rescale Slope; 1 when absent.
    pub slope: f64,
    /// Rescale Intercept; 0 when absent.
    pub intercept: f64,
}

impl Default for Rescale {
    fn default() -> Self {
        Rescale {
            slope: 1.0,
            intercept: 0.0,
        }
    }
}

/// One slice: a frame of a file, where it is, how it lies, and its
/// rescale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliceRef {
    /// The file.
    pub file: FileId,
    /// The frame in the file, from 0.
    pub frame: usize,
    /// Image Position (Patient), in mm; `None` when the headers give none.
    pub position: Option<Vec3>,
    /// Image Orientation (Patient) of this frame: its own, else the
    /// series'.
    pub orientation: [f64; 6],
    /// Its rescale.
    pub rescale: Rescale,
}

/// What a series' headers say of its slices: see the module's description.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesInfo {
    /// Its modality.
    pub modality: Modality,
    /// Whether it is an enhanced multi-frame image.
    pub enhanced: bool,
    /// Rows of each slice.
    pub rows: usize,
    /// Columns of each slice.
    pub columns: usize,
    /// Image Orientation (Patient): the row direction, then the column
    /// direction; of the largest group of slices, when they have more than
    /// one.
    pub orientation: [f64; 6],
    /// Pixel Spacing: between rows, then between columns, in mm; 1 when
    /// absent.
    pub pixel_spacing: [f64; 2],
    /// Slice Thickness, in mm, when given.
    pub slice_thickness: Option<f64>,
    /// Gantry/Detector Tilt (0018,1120), in degrees, when given.
    pub gantry_tilt: Option<f64>,
    /// The plane it was acquired in.
    pub plane: Plane,
    /// Its slices, in order along the normal (NM: in frame order); with
    /// more than one orientation, grouped by orientation, largest group
    /// first, each group in order along its own normal.
    pub slices: Vec<SliceRef>,
    /// The file's own Window Center and Width, in rescaled values.
    pub file_window: Option<WindowLevel>,
    /// Units (0054,1001), for PET.
    pub units: Option<String>,
    /// What SUVbw needs, for PET.
    pub suv: Option<SuvInputs>,
    /// The frames by detector, energy window and gate, for NM.
    pub nm: Option<NmFrames>,
}

/// The unit a series' values show in, and what they are multiplied by
/// after rescale to show in it.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayUnit {
    /// Its label: *HU*, *SUVbw*, *Bq/ml*, or empty for stored values with
    /// no unit.
    pub label: String,
    /// The factor on rescaled values: 1, or SUVbw's.
    pub factor: f64,
    /// Whether it is SUVbw.
    pub suv: bool,
    /// The warning note, such as *No SUV: Patient's Weight missing*.
    pub warning: Option<String>,
    /// The readout's decimals: the nearest value, then the interpolated.
    pub decimals: (usize, usize),
}

/// The note chip a viewport shows at its bottom left, over the
/// window/level readout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    /// Its text.
    pub text: String,
    /// A warning (amber), else information.
    pub warning: bool,
}

/// The first value of `tag`, without padding; `None` when absent or empty.
fn text(data_set: &DataSet, tag: u32) -> Option<String> {
    plain(data_set, tag).filter(|value| !value.is_empty())
}

/// Every value of the DS or IS `tag` as a number; `None` when absent,
/// empty, or any value is not a number.
fn numbers(data_set: &DataSet, tag: u32) -> Option<Vec<f64>> {
    let values = values(data_set, tag)?;
    let numbers: Option<Vec<f64>> = values.iter().map(|v| v.trim().parse().ok()).collect();
    numbers
        .filter(|numbers| !numbers.is_empty())
        .filter(|numbers| numbers.iter().all(|n: &f64| n.is_finite()))
}

/// The first value of the DS or IS `tag`.
fn number(data_set: &DataSet, tag: u32) -> Option<f64> {
    numbers(data_set, tag)?.first().copied()
}

/// The data set of item `index` of the sequence `tag`.
fn item(data_set: &DataSet, tag: u32, index: usize) -> Option<&DataSet> {
    match &data_set.get(tag)?.value {
        Value::Sequence(sequence) => sequence.items.get(index).map(|item| &item.data_set),
        _ => None,
    }
}

/// Each US value of `tag`, in `order`.
fn u16s(data_set: &DataSet, tag: u32, order: ByteOrder) -> Option<Vec<u16>> {
    let Value::Bytes(bytes) = &data_set.get(tag)?.value else {
        return None;
    };
    Some(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| match order {
                ByteOrder::Little => u16::from_le_bytes(pair),
                ByteOrder::Big => u16::from_be_bytes(pair),
            })
            .collect(),
    )
}

/// Each AT value of `tag`, as `gggg_eeee`, in `order`.
fn tags(data_set: &DataSet, tag: u32, order: ByteOrder) -> Vec<u32> {
    let Some(halves) = u16s(data_set, tag, order) else {
        return Vec::new();
    };
    halves
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[group, element]| (u32::from(group) << 16) | u32::from(element))
        .collect()
}

/// A file's functional groups for frame `frame`: its own per-frame item,
/// then the shared item, then the file itself; the first that has the
/// macro `sequence` (or, for the file, `tag`) gives the value.
fn grouped<T>(
    file: &DicomFile,
    frame: usize,
    sequence: u32,
    read: impl Fn(&DataSet) -> Option<T>,
) -> Option<T> {
    let body = &file.body;
    let in_group =
        |group: Option<&DataSet>| group.and_then(|g| item(g, sequence, 0)).and_then(&read);
    in_group(item(body, PER_FRAME_GROUPS, frame))
        .or_else(|| in_group(item(body, SHARED_GROUPS, 0)))
        .or_else(|| read(body))
}

/// `values` as a 3-vector, if there are at least three.
fn vec3(values: &[f64]) -> Option<Vec3> {
    Some([*values.first()?, *values.get(1)?, *values.get(2)?])
}

/// The window of a data set holding Window Center and Width.
fn window_in(data_set: &DataSet) -> Option<WindowLevel> {
    Some(WindowLevel::new(
        number(data_set, WINDOW_CENTER)?,
        number(data_set, WINDOW_WIDTH)?,
    ))
}

/// The rescale of a data set holding Rescale Slope or Intercept.
fn rescale_in(data_set: &DataSet) -> Option<Rescale> {
    let slope = number(data_set, RESCALE_SLOPE);
    let intercept = number(data_set, RESCALE_INTERCEPT);
    if slope.is_none() && intercept.is_none() {
        return None;
    }
    Some(Rescale {
        slope: slope.filter(|s| *s != 0.0).unwrap_or(1.0),
        intercept: intercept.unwrap_or(0.0),
    })
}

impl SeriesInfo {
    /// The series of the files `ids` of `workspace`; ids not open are left
    /// out, as the pixel load leaves them out. Reads no Pixel Data.
    pub fn read(workspace: &Workspace, ids: &[FileId]) -> SeriesInfo {
        let files: Vec<(FileId, &DicomFile)> = ids
            .iter()
            .filter_map(|&id| workspace.get(id))
            .map(|open| (open.id, &open.file))
            .collect();
        Self::of_files(&files)
    }

    /// The series of `files`, in the order given before sorting.
    pub fn of_files(files: &[(FileId, &DicomFile)]) -> SeriesInfo {
        let first = files.first().map(|(_, file)| *file);
        let body = first.map(|file| &file.body);
        let modality = body
            .and_then(|b| text(b, MODALITY))
            .map_or(Modality::Other, |code| Modality::from_code(&code));
        let enhanced = body.is_some_and(|b| b.get(PER_FRAME_GROUPS).is_some());
        let params = first.and_then(|file| PixelParams::from_file(file).ok());
        let (rows, columns) = params
            .as_ref()
            .map_or((0, 0), |p| (usize::from(p.rows), usize::from(p.columns)));
        let orientation = first
            .and_then(|file| {
                grouped(file, 0, PLANE_ORIENTATION, |d| {
                    numbers(d, IMAGE_ORIENTATION)
                })
                .or_else(|| nm_detector(file, IMAGE_ORIENTATION))
            })
            .and_then(|values| <[f64; 6]>::try_from(values.get(..6)?).ok())
            .unwrap_or(AXIAL);
        let pixel_spacing = first
            .and_then(|file| grouped(file, 0, PIXEL_MEASURES, |d| numbers(d, PIXEL_SPACING)))
            .and_then(|values| Some([*values.first()?, *values.get(1)?]))
            .filter(|spacing| spacing.iter().all(|s| *s > 0.0))
            .unwrap_or([1.0, 1.0]);
        let slice_thickness = first
            .and_then(|file| grouped(file, 0, PIXEL_MEASURES, |d| number(d, SLICE_THICKNESS)))
            .filter(|t| *t > 0.0);
        let gantry_tilt = body.and_then(|b| number(b, GANTRY_TILT));

        let mut slices = Vec::new();
        for &(id, file) in files {
            let frames = PixelParams::from_file(file).map_or(1, |p| p.frames);
            for frame in 0..frames {
                let position = grouped(file, frame, PLANE_POSITION, |d| {
                    numbers(d, IMAGE_POSITION).and_then(|v| vec3(&v))
                })
                .or_else(|| nm_detector(file, IMAGE_POSITION).and_then(|v| vec3(&v)));
                let own = if modality == Modality::Nm {
                    None
                } else {
                    grouped(file, frame, PLANE_ORIENTATION, |d| {
                        numbers(d, IMAGE_ORIENTATION)
                    })
                    .and_then(|values| <[f64; 6]>::try_from(values.get(..6)?).ok())
                };
                let rescale = grouped(file, frame, PIXEL_VALUE_TRANSFORMATION, rescale_in)
                    .unwrap_or_default();
                slices.push(SliceRef {
                    file: id,
                    frame,
                    position,
                    orientation: own.unwrap_or(orientation),
                    rescale,
                });
            }
        }
        let mut orientation = orientation;
        if modality != Modality::Nm {
            // Grouped by orientation, largest group first; each group in
            // order along its own normal. Stable: slices at one place keep
            // the order given.
            let groups = geometry::group_by_orientation(
                &slices.iter().map(|s| s.orientation).collect::<Vec<_>>(),
            );
            if let Some(largest) = groups.first() {
                orientation = largest.orientation;
            }
            let mut ordered = Vec::with_capacity(slices.len());
            for group in &groups {
                let normal = normal_of(&group.orientation);
                let mut members: Vec<SliceRef> =
                    group.members.iter().map(|&index| slices[index]).collect();
                members.sort_by(|a, b| {
                    let along = |s: &SliceRef| s.position.map_or(0.0, |p| dot(p, normal));
                    along(a).total_cmp(&along(b))
                });
                ordered.extend(members);
            }
            slices = ordered;
        }
        let normal = normal_of(&orientation);

        let file_window = first.and_then(|file| grouped(file, 0, FRAME_VOI_LUT, window_in));
        let units = body.and_then(|b| text(b, UNITS));
        let suv = (modality == Modality::Pet).then(|| suv_inputs(files));
        let nm = (modality == Modality::Nm)
            .then(|| first.map(nm_frames))
            .flatten();
        SeriesInfo {
            modality,
            enhanced,
            rows,
            columns,
            orientation,
            pixel_spacing,
            slice_thickness,
            gantry_tilt,
            plane: Plane::of_normal(normal),
            slices,
            file_window,
            units,
            suv,
            nm,
        }
    }

    /// The slice normal.
    pub fn normal(&self) -> Vec3 {
        normal_of(&self.orientation)
    }

    /// The geometry the slices share, for sampling.
    pub fn geometry(&self) -> Geometry {
        Geometry {
            rows: self.rows,
            columns: self.columns,
            row_direction: [
                self.orientation[0],
                self.orientation[1],
                self.orientation[2],
            ],
            column_direction: [
                self.orientation[3],
                self.orientation[4],
                self.orientation[5],
            ],
            pixel_spacing: self.pixel_spacing,
            half_thickness: self.half_thickness(),
        }
    }

    /// Half the thickness an end slice counts for: half the Slice
    /// Thickness, else half the smallest spacing between slices, else
    /// half a millimetre.
    fn half_thickness(&self) -> f64 {
        if let Some(thickness) = self.slice_thickness {
            return thickness / 2.0;
        }
        let normal = self.normal();
        let along: Vec<f64> = self
            .slices
            .iter()
            .filter_map(|s| s.position.map(|p| dot(p, normal)))
            .collect();
        along
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .filter(|gap| *gap > 0.0)
            .min_by(f64::total_cmp)
            .map_or(0.5, |gap| gap / 2.0)
    }

    /// The unit its values show in: see [`DisplayUnit`].
    pub fn display_unit(&self) -> DisplayUnit {
        let whole = self
            .slices
            .iter()
            .all(|s| s.rescale.slope.fract() == 0.0 && s.rescale.intercept.fract() == 0.0);
        let stored = |label: String, warning: Option<String>| DisplayUnit {
            label,
            factor: 1.0,
            suv: false,
            warning,
            decimals: readout_decimals(whole),
        };
        match self.modality {
            Modality::Ct => stored("HU".to_owned(), None),
            Modality::Pet => match self.suv_scale() {
                Some(Ok(scale)) => DisplayUnit {
                    label: "SUVbw".to_owned(),
                    factor: scale.factor,
                    suv: true,
                    warning: None,
                    decimals: readout_decimals(false),
                },
                Some(Err(error)) => stored(pet_unit(self.units.as_deref()), Some(error.note())),
                None => stored(pet_unit(self.units.as_deref()), None),
            },
            Modality::Mr | Modality::Nm | Modality::Other => stored(String::new(), None),
        }
    }

    /// SUVbw's scale, or why there is none; `None` for a series that is
    /// not PET.
    pub fn suv_scale(&self) -> Option<Result<SuvScale, SuvError>> {
        self.suv.as_ref().map(suv_bw)
    }

    /// The native view's title: *PET · SUVbw* or *PET · Bq/ml* for PET,
    /// *NM · multi-frame* for NM, *MR · Enhanced* for an enhanced MR, and
    /// otherwise the plane it was acquired in.
    pub fn title(&self, unit: &DisplayUnit) -> String {
        match self.modality {
            Modality::Pet if !unit.label.is_empty() => format!("PET · {}", unit.label),
            Modality::Pet => "PET".to_owned(),
            Modality::Nm => "NM · multi-frame".to_owned(),
            Modality::Mr if self.enhanced => "MR · Enhanced".to_owned(),
            _ => self.plane.title().to_owned(),
        }
    }

    /// The position readout of slice `index`: *z 31.5 mm · 88/180*. NM's
    /// frames are not a stack, so its readout is the index alone.
    pub fn position_text(&self, index: usize) -> String {
        let Some(slice) = self.slices.get(index) else {
            return String::new();
        };
        let position = match self.modality {
            Modality::Nm => None,
            _ => slice.position.map(|p| p[self.plane.axis_index()]),
        };
        position_readout(self.plane.axis(), position, index, self.slices.len())
    }

    /// The chip of slice `index`, if any: the No-SUV warning, or for NM
    /// the detector, energy window, gate and frame, or for an enhanced
    /// image its frame of the frame count.
    pub fn chip(&self, index: usize, unit: &DisplayUnit) -> Option<Chip> {
        if let Some(warning) = &unit.warning {
            return Some(Chip {
                text: warning.clone(),
                warning: true,
            });
        }
        let slice = self.slices.get(index)?;
        if let Some(nm) = &self.nm {
            return Some(Chip {
                text: nm.chip(slice.frame),
                warning: false,
            });
        }
        if self.enhanced {
            return Some(Chip {
                text: format!("Frame {} / {}", slice.frame + 1, self.slices.len()),
                warning: false,
            });
        }
        None
    }

    /// Its slices' groups by orientation, largest first: see
    /// [`geometry::group_by_orientation`]. An NM image is one group, its
    /// frames in frame order.
    pub fn orientation_groups(&self) -> Vec<geometry::OrientationGroup> {
        if self.modality == Modality::Nm {
            return vec![geometry::OrientationGroup {
                orientation: self.orientation,
                plane: self.plane,
                members: (0..self.slices.len()).collect(),
            }];
        }
        geometry::group_by_orientation(
            &self
                .slices
                .iter()
                .map(|s| s.orientation)
                .collect::<Vec<_>>(),
        )
    }

    /// The series split for display, one stack per orientation (11.25),
    /// largest first, each its own series of one orientation; the series
    /// itself, whole, when its slices share one. The files are not changed.
    pub fn stacks(&self) -> Vec<SeriesInfo> {
        let groups = self.orientation_groups();
        if groups.len() < 2 {
            return vec![self.clone()];
        }
        groups
            .iter()
            .map(|group| {
                let normal = normal_of(&group.orientation);
                let mut slices: Vec<SliceRef> = group
                    .members
                    .iter()
                    .map(|&index| self.slices[index])
                    .collect();
                slices.sort_by(|a, b| {
                    let along = |s: &SliceRef| s.position.map_or(0.0, |p| dot(p, normal));
                    along(a).total_cmp(&along(b))
                });
                SeriesInfo {
                    orientation: group.orientation,
                    plane: Plane::of_normal(normal),
                    slices,
                    ..self.clone()
                }
            })
            .collect()
    }

    /// The plane and slice count of each stack ([`SeriesInfo::stacks`]),
    /// for the chip and the Stack select: *Axial (60)*.
    pub fn stack_summary(&self) -> Vec<(Plane, usize)> {
        self.orientation_groups()
            .iter()
            .map(|group| (group.plane, group.members.len()))
            .collect()
    }

    /// The warning that the series has more than one orientation, shown as
    /// one stack each, and that its files are unchanged (11.25).
    pub fn orientations_chip(&self) -> Option<Chip> {
        orientations_chip(&self.stack_summary())
    }

    /// Whether its slices are a stack: not NM, every slice placed, and one
    /// orientation.
    pub fn is_stack(&self) -> bool {
        self.modality != Modality::Nm
            && !self.slices.is_empty()
            && self.slices.iter().all(|s| s.position.is_some())
            && self.orientation_groups().len() == 1
    }

    /// How far each slice is along the normal, in order; empty when they
    /// are not a stack ([`SeriesInfo::is_stack`]).
    pub fn distances(&self) -> Vec<f64> {
        if !self.is_stack() {
            return Vec::new();
        }
        let normal = self.normal();
        self.slices
            .iter()
            .filter_map(|s| s.position.map(|p| dot(p, normal)))
            .collect()
    }

    /// Its missing-slice gaps (11.22): see [`geometry::find_gaps`].
    pub fn gaps(&self) -> Vec<Gap> {
        find_gaps(&self.distances())
    }

    /// Its gantry tilt in degrees, if it has one (11.20): see
    /// [`geometry::tilt_degrees`].
    pub fn tilt(&self) -> Option<f64> {
        if !self.is_stack() {
            return None;
        }
        let positions: Vec<Vec3> = self.slices.iter().filter_map(|s| s.position).collect();
        tilt_degrees(self.gantry_tilt, &positions, self.normal())
    }

    /// Its warning chips for a stack that is not a clean, regular one
    /// (11.20 to 11.22): see [`GeometryChips`].
    pub fn geometry_chips(&self) -> GeometryChips {
        let distances = self.distances();
        let gaps = find_gaps(&distances);
        let usual = usual_spacing(&geometry::spacings(&distances));
        let irregular = match (spacing_range(&distances, &gaps), usual) {
            (Some(range), Some(usual)) if is_irregular(range, usual) => Some(irregular_chip(range)),
            _ => None,
        };
        let gap = match (gaps.first(), gaps.last()) {
            (Some(first), Some(last)) => {
                let axis = self.plane.axis_index();
                let at = |index: usize| {
                    self.slices
                        .get(index)
                        .and_then(|s| s.position)
                        .map_or(0.0, |p| p[axis])
                };
                gap_chip(&gaps, self.plane.axis(), at(first.before), at(last.after))
            }
            _ => None,
        };
        GeometryChips {
            tilt: self.tilt().map(tilt_chip),
            gap,
            irregular,
        }
    }
}

/// A stack's geometry warnings (Graphics edge cases page), each `None` when
/// it does not apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GeometryChips {
    /// *Tilted acquisition (gantry tilt 12°)* (11.20).
    pub tilt: Option<Chip>,
    /// *3 slices missing (z 40.5–48.0 mm), not interpolated* (11.22).
    pub gap: Option<Chip>,
    /// *Irregular spacing 2.0–3.0 mm* (11.21).
    pub irregular: Option<Chip>,
}

/// The unit normal of an orientation's row and column directions.
fn normal_of(orientation: &[f64; 6]) -> Vec3 {
    let row = [orientation[0], orientation[1], orientation[2]];
    let column = [orientation[3], orientation[4], orientation[5]];
    normalize(cross(row, column))
}

/// `tag` of an NM file's first Detector Information item.
fn nm_detector(file: &DicomFile, tag: u32) -> Option<Vec<f64>> {
    numbers(item(&file.body, DETECTOR_INFORMATION, 0)?, tag)
}

/// An NM file's frames by detector, energy window and gate.
fn nm_frames(file: &DicomFile) -> NmFrames {
    let order = file.transfer_syntax.byte_order;
    let count = PixelParams::from_file(file).map_or(1, |p| p.frames);
    let pointer = tags(&file.body, FRAME_INCREMENT_POINTER, order);
    NmFrames::new(count, &pointer, |tag| u16s(&file.body, tag, order))
}

/// What SUVbw needs, from a PET series' files: the first file's, with the
/// earliest Acquisition Time of them all.
fn suv_inputs(files: &[(FileId, &DicomFile)]) -> SuvInputs {
    let Some((_, first)) = files.first() else {
        return SuvInputs::default();
    };
    let body = &first.body;
    let drug = item(body, RADIOPHARMACEUTICAL_INFORMATION, 0);
    let time = |data_set: &DataSet, tag: u32| text(data_set, tag).and_then(|t| parse_time(&t));
    SuvInputs {
        total_dose: drug.and_then(|d| number(d, TOTAL_DOSE)),
        half_life: drug.and_then(|d| number(d, HALF_LIFE)),
        start_time: drug.and_then(|d| time(d, START_TIME)),
        weight: number(body, PATIENT_WEIGHT),
        acquisition_time: files
            .iter()
            .filter_map(|(_, file)| time(&file.body, ACQUISITION_TIME))
            .min_by(f64::total_cmp),
        series_time: time(body, SERIES_TIME),
        decay_correction: text(body, DECAY_CORRECTION),
        units: text(body, UNITS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::text as element;
    use sigiledit_dicom::{Element, Item, Length, Sequence};

    fn sequence(tag: u32, items: Vec<Vec<Element>>) -> Element {
        let mut element = element(tag, b"SQ", b"");
        element.value = Value::Sequence(Sequence {
            items: items
                .into_iter()
                .map(|elements| Item {
                    length: Length::Undefined,
                    data_set: DataSet { elements },
                    delimiter_length: None,
                })
                .collect(),
            delimiter_length: None,
        });
        element
    }

    fn ds(tag: u32, value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        element(tag, b"DS", &bytes)
    }

    #[test]
    fn planes_follow_the_normal() {
        assert_eq!(Plane::of_normal([0.0, 0.0, 1.0]), Plane::Axial);
        assert_eq!(Plane::of_normal([0.0, -1.0, 0.0]), Plane::Coronal);
        assert_eq!(Plane::of_normal([1.0, 0.0, 0.0]), Plane::Sagittal);
        // A tilted axial stack is still axial.
        assert_eq!(Plane::of_normal([0.0, 0.2, 0.98]), Plane::Axial);
        assert_eq!(
            normal_of(&[0.0, 1.0, 0.0, 0.0, 0.0, -1.0]),
            [-1.0, 0.0, 0.0]
        );
        assert_eq!(Modality::from_code("PT "), Modality::Pet);
    }

    // Enhanced MR frames are put in order by their own per-frame
    // positions, wherever they are in the file.
    #[test]
    fn enhanced_frames_are_ordered_by_their_per_frame_positions() {
        let per_frame = |z: &str| {
            vec![sequence(
                PLANE_POSITION,
                vec![vec![ds(IMAGE_POSITION, &format!("0\\0\\{z}"))]],
            )]
        };
        let file = file_of(vec![
            element(0x0008_0060, b"CS", b"MR"),
            element(0x0028_0002, b"US", &1u16.to_le_bytes()),
            ds(0x0028_0008, "3"),
            element(0x0028_0010, b"US", &4u16.to_le_bytes()),
            element(0x0028_0011, b"US", &4u16.to_le_bytes()),
            element(0x0028_0100, b"US", &16u16.to_le_bytes()),
            sequence(
                SHARED_GROUPS,
                vec![vec![
                    sequence(
                        PLANE_ORIENTATION,
                        vec![vec![ds(IMAGE_ORIENTATION, "1\\0\\0\\0\\1\\0")]],
                    ),
                    sequence(
                        PIXEL_VALUE_TRANSFORMATION,
                        vec![vec![ds(RESCALE_INTERCEPT, "0"), ds(RESCALE_SLOPE, "2")]],
                    ),
                ]],
            ),
            sequence(
                PER_FRAME_GROUPS,
                vec![per_frame("4"), per_frame("-2"), per_frame("1.5")],
            ),
        ]);
        let info = SeriesInfo::of_files(&[(FileId(7), &file)]);
        assert!(info.enhanced);
        assert_eq!(info.modality, Modality::Mr);
        assert_eq!((info.rows, info.columns), (4, 4));
        let order: Vec<(usize, f64)> = info
            .slices
            .iter()
            .map(|s| (s.frame, s.position.unwrap()[2]))
            .collect();
        assert_eq!(order, [(1, -2.0), (2, 1.5), (0, 4.0)]);
        assert!(info.slices.iter().all(|s| s.rescale.slope == 2.0));
        assert_eq!(info.position_text(0), "z \u{2212}2.0 mm · 1/3");
        let unit = info.display_unit();
        assert_eq!(unit.label, "");
        assert_eq!(info.title(&unit), "MR · Enhanced");
        assert_eq!(
            info.chip(2, &unit),
            Some(Chip {
                text: "Frame 1 / 3".into(),
                warning: false
            })
        );
        // Half the smallest spacing, with no Slice Thickness.
        assert_eq!(info.geometry().half_thickness, 1.25);
    }

    #[test]
    fn a_sagittal_series_is_titled_by_its_plane_and_steps_along_x() {
        let slice = |x: &str| {
            file_of(vec![
                element(0x0008_0060, b"CS", b"MR"),
                ds(IMAGE_POSITION, &format!("{x}\\0\\0")),
                ds(IMAGE_ORIENTATION, "0\\1\\0\\0\\0\\-1"),
                ds(RESCALE_INTERCEPT, "0"),
                ds(WINDOW_CENTER, "300\\200"),
                ds(WINDOW_WIDTH, "600\\400"),
            ])
        };
        let (a, b) = (slice("10"), slice("-5"));
        let info = SeriesInfo::of_files(&[(FileId(1), &a), (FileId(2), &b)]);
        assert_eq!(info.plane, Plane::Sagittal);
        assert_eq!(info.title(&info.display_unit()), "Sagittal");
        // The normal is −x, so x = 10 comes first.
        assert_eq!(info.slices[0].file, FileId(1));
        assert_eq!(info.position_text(1), "x \u{2212}5.0 mm · 2/2");
        assert_eq!(info.file_window, Some(WindowLevel::new(300.0, 600.0)));
        assert_eq!(info.chip(0, &info.display_unit()), None);
    }

    #[test]
    fn ct_is_in_hu_and_files_with_no_position_keep_their_order() {
        let slice = || {
            file_of(vec![
                element(0x0008_0060, b"CS", b"CT"),
                ds(RESCALE_INTERCEPT, "-1024"),
                ds(RESCALE_SLOPE, "1"),
            ])
        };
        let (a, b) = (slice(), slice());
        let info = SeriesInfo::of_files(&[(FileId(4), &a), (FileId(3), &b)]);
        assert_eq!(info.plane, Plane::Axial);
        assert_eq!(
            info.slices.iter().map(|s| s.file).collect::<Vec<_>>(),
            [FileId(4), FileId(3)]
        );
        assert_eq!(info.slices[0].rescale.intercept, -1024.0);
        let unit = info.display_unit();
        assert_eq!((unit.label.as_str(), unit.decimals), ("HU", (0, 1)));
        assert_eq!(info.title(&unit), "Axial");
        assert_eq!(info.position_text(1), "2/2");
        assert_eq!(info.position_text(2), "");
    }

    #[test]
    fn pet_reads_what_suv_needs_from_the_headers() {
        let pet = |time: &str| {
            file_of(vec![
                element(SERIES_TIME, b"TM", b"120000"),
                element(ACQUISITION_TIME, b"TM", time.as_bytes()),
                element(0x0008_0060, b"CS", b"PT"),
                ds(PATIENT_WEIGHT, "70"),
                sequence(
                    RADIOPHARMACEUTICAL_INFORMATION,
                    vec![vec![
                        element(START_TIME, b"TM", b"101000"),
                        ds(TOTAL_DOSE, "140000000"),
                        ds(HALF_LIFE, "6600"),
                    ]],
                ),
                element(UNITS, b"CS", b"BQML"),
                element(DECAY_CORRECTION, b"CS", b"START "),
            ])
        };
        let (a, b) = (pet("120500"), pet("120000"));
        let info = SeriesInfo::of_files(&[(FileId(1), &a), (FileId(2), &b)]);
        let inputs = info.suv.clone().unwrap();
        assert_eq!(inputs.acquisition_time, Some(43_200.0), "the earliest");
        assert_eq!(inputs.decay_correction.as_deref(), Some("START"));
        let unit = info.display_unit();
        assert!(unit.suv);
        assert!((unit.factor - 0.001).abs() < 1e-12);
        assert_eq!(info.title(&unit), "PET · SUVbw");
        assert_eq!(info.chip(0, &unit), None);
    }

    /// A CT slice at `position` with `orientation`, as header text.
    fn placed(position: &str, orientation: &str, extra: Vec<Element>) -> DicomFile {
        let mut elements = vec![
            element(0x0008_0060, b"CS", b"CT"),
            ds(IMAGE_POSITION, position),
            ds(IMAGE_ORIENTATION, orientation),
        ];
        elements.extend(extra);
        file_of(elements)
    }

    // @req-11.25: a series of two orientations is split into a stack each,
    // largest first, with the warning; the files are only read.
    #[test]
    fn a_series_of_two_orientations_is_two_stacks_largest_first() {
        let axial = |z: i32| placed(&format!("0\\0\\{z}"), "1\\0\\0\\0\\1\\0", vec![]);
        let sagittal = |x: i32| placed(&format!("{x}\\0\\0"), "0\\1\\0\\0\\0\\-1", vec![]);
        let files = [sagittal(4), axial(6), axial(0), sagittal(-2), axial(3)];
        let ids: Vec<(FileId, &DicomFile)> = files
            .iter()
            .enumerate()
            .map(|(i, file)| (FileId(i as u64), file))
            .collect();
        let info = SeriesInfo::of_files(&ids);
        // Grouped: the three axial first, in order along z, then the two
        // sagittal along their own normal (−x).
        let order: Vec<u64> = info.slices.iter().map(|s| s.file.0).collect();
        assert_eq!(order, [2, 4, 1, 0, 3]);
        assert_eq!(info.plane, Plane::Axial, "the largest group's");
        assert!(!info.is_stack());
        assert_eq!(
            info.stack_summary(),
            [(Plane::Axial, 3), (Plane::Sagittal, 2)]
        );
        assert_eq!(
            info.orientations_chip().unwrap().text,
            "Series has 2 orientations: shown as Axial (3) and Sagittal (2). Files unchanged."
        );
        let stacks = info.stacks();
        assert_eq!(stacks.len(), 2);
        assert_eq!(stacks[1].plane, Plane::Sagittal);
        assert_eq!(stacks[1].slices.len(), 2);
        assert!(stacks.iter().all(SeriesInfo::is_stack));
        assert_eq!(stacks[0].stacks(), [stacks[0].clone()], "one orientation");
        assert_eq!(stacks[0].orientations_chip(), None);
    }

    // @req-11.20 @req-11.21 @req-11.22: a stack's warnings from its headers.
    #[test]
    fn a_stacks_chips_name_its_tilt_gap_and_irregular_spacing() {
        let at =
            |z: f64, extra: Vec<Element>| placed(&format!("0\\0\\{z}"), "1\\0\\0\\0\\1\\0", extra);
        let series = |zs: &[f64], extra: fn() -> Vec<Element>| {
            let files: Vec<DicomFile> = zs.iter().map(|z| at(*z, extra())).collect();
            let ids: Vec<(FileId, &DicomFile)> = files
                .iter()
                .enumerate()
                .map(|(i, file)| (FileId(i as u64), file))
                .collect();
            SeriesInfo::of_files(&ids)
        };
        let regular = series(&[0.0, 2.0, 4.0, 6.0], Vec::new);
        assert_eq!(regular.geometry_chips(), GeometryChips::default());
        assert!(regular.gaps().is_empty());
        // Gantry/Detector Tilt from the header.
        let tilted = series(&[0.0, 2.0, 4.0], || vec![ds(GANTRY_TILT, "-12")]);
        assert_eq!(tilted.gantry_tilt, Some(-12.0));
        assert_eq!(
            tilted.geometry_chips().tilt.unwrap().text,
            "Tilted acquisition (gantry tilt 12°)"
        );
        // 2.5 mm slices with three missing between z 7.5 and 17.5.
        let gapped = series(&[0.0, 2.5, 5.0, 7.5, 17.5, 20.0, 22.5], Vec::new);
        assert_eq!(gapped.gaps().len(), 1);
        let chips = gapped.geometry_chips();
        assert_eq!(
            chips.gap.unwrap().text,
            "3 slices missing (z 7.5\u{2013}17.5 mm), not interpolated"
        );
        assert_eq!(chips.irregular, None, "the gap is not irregular spacing");
        let irregular = series(&[0.0, 2.0, 5.0, 7.5, 9.5, 12.5], Vec::new);
        assert_eq!(
            irregular.geometry_chips().irregular.unwrap().text,
            "Irregular spacing 2.0\u{2013}3.0 mm"
        );
    }
}
