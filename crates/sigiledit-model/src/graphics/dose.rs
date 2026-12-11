// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Dose on the 2D views (requirement 11.8): its grid read from the
//! headers, its values as a volume in patient space, the dose at a point,
//! and the dose resampled to any displayed plane.
//!
//! - [`DoseHeader::read`]: the grid as the file holds it now: Rows,
//!   Columns, Pixel Spacing, Image Position and Image Orientation
//!   (Patient), Grid Frame Offset Vector, Dose Grid Scaling and Dose
//!   Units. Pixel Data is not read. A grid of more than one frame with no
//!   usable offsets (absent, too few, not numbers, or not in order) has
//!   no place in space, so it is no dose to show (`None`).
//! - [`DoseVolume`]: the stored values × Dose Grid Scaling, each frame at
//!   `origin + (offset − first offset) · normal`, so uneven frame spacing
//!   keeps its true positions, as either form of the offsets (relative
//!   from 0, or absolute from the origin's place) gives them.
//! - [`DoseVolume::value_at`] and [`DoseVolume::nearest_at`]: the dose at
//!   a point, trilinear ([`super::sample::trilinear`]) and at the nearest
//!   grid point ([`super::sample::nearest`]). Only within the grid: a
//!   point past its outer grid points, in plane or beyond its first or
//!   last frame, has no dose, never 0.
//! - [`prescription`]: a plan's Target Prescription Dose, the % levels'
//!   reference where there is one.
//! - [`resample_plane`]: the dose on any plane ([`ViewFrame`]): the native
//!   slice, a reformat or an oblique plane, sampled at each pixel centre of
//!   a grid, [`BLANK`] outside the dose grid.
//!
//! The levels, units and the RELATIVE rule are in [`levels`]; the isodose
//! lines, colour wash and scale bar in [`draw`]. Nothing here changes a
//! file.

pub mod draw;
pub mod levels;

use sigiledit_dicom::DicomFile;

use self::levels::DoseUnits;
use super::reformat::{BLANK, Grid, ViewFrame};
use super::sample::{nearest, no_gaps, trilinear};
use super::volume::{Geometry, Vec3, Volume, VolumeSlice, add_scaled, cross, dot, normalize};
use crate::pixels::Frame;
use crate::rt::dose::dose_grid;
use crate::rt::{plain, top_items, values};

/// (0020,0037) Image Orientation (Patient).
const IMAGE_ORIENTATION: u32 = 0x0020_0037;
/// (300A,0010) Dose Reference Sequence.
const DOSE_REFERENCE: u32 = 0x300A_0010;
/// (300A,0026) Target Prescription Dose.
const TARGET_PRESCRIPTION_DOSE: u32 = 0x300A_0026;

/// How far past its first and last frame a point may be, along the normal,
/// and still be on the grid, in mm: only rounding, so the dose ends at its
/// end frames.
const EDGE_MM: f64 = 1e-3;

/// How far past its outer grid points a point may be, in plane, in pixels,
/// and still be on the grid: only rounding.
const EDGE_PIXELS: f64 = 1e-6;

/// An RT Dose's grid, as its headers say: see the module's description.
#[derive(Clone, Debug, PartialEq)]
pub struct DoseHeader {
    /// Dose Units (3004,0002).
    pub units: DoseUnits,
    /// Dose Grid Scaling (3004,000E): a stored value × this is the dose.
    pub scaling: f64,
    /// Rows (0028,0010).
    pub rows: usize,
    /// Columns (0028,0011).
    pub columns: usize,
    /// Number of Frames (0028,0008); 1 when absent.
    pub frames: usize,
    /// Pixel Spacing (0028,0030): between rows, then between columns, in
    /// mm.
    pub pixel_spacing: [f64; 2],
    /// Image Position (Patient) (0020,0032): the first frame's top-left
    /// grid point, in mm.
    pub origin: Vec3,
    /// The direction along a row: Image Orientation (Patient)'s first
    /// three values, one long.
    pub row_direction: Vec3,
    /// The direction down a column: its last three, one long.
    pub column_direction: Vec3,
    /// Each frame's distance from the first along the normal, in mm: Grid
    /// Frame Offset Vector less its first value; `[0]` for one frame.
    pub offsets: Vec<f64>,
}

/// The numbers of `text`, each a finite number; `None` when any is not.
fn parse_all(text: &[String]) -> Option<Vec<f64>> {
    text.iter()
        .map(|value| value.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect()
}

impl DoseHeader {
    /// `file`'s dose grid as it is now, pending edits included; `None`
    /// when it cannot be placed in space: see the module's description.
    /// Dose Grid Scaling is 1 when absent. Pixel Data is not read.
    pub fn read(file: &DicomFile) -> Option<DoseHeader> {
        let grid = dose_grid(file);
        let whole = |text: Option<&String>| -> Option<usize> {
            text?.split('\\').next()?.trim().parse::<usize>().ok()
        };
        let rows = whole(grid.rows.as_ref()).filter(|n| *n > 0)?;
        let columns = whole(grid.columns.as_ref()).filter(|n| *n > 0)?;
        let frames = match &grid.frames {
            Some(frames) => frames.first()?.trim().parse::<usize>().ok()?,
            None => 1,
        };
        if frames == 0 {
            return None;
        }
        let spacing = parse_all(grid.pixel_spacing.as_ref()?)?;
        let pixel_spacing = [*spacing.first()?, *spacing.get(1)?];
        if pixel_spacing.iter().any(|s| *s <= 0.0) {
            return None;
        }
        let origin = parse_all(grid.origin.as_ref()?)?;
        let origin = [*origin.first()?, *origin.get(1)?, *origin.get(2)?];
        let orientation = parse_all(&values(&file.body, IMAGE_ORIENTATION)?)?;
        if orientation.len() < 6 {
            return None;
        }
        let row_direction = normalize([orientation[0], orientation[1], orientation[2]]);
        let column_direction = normalize([orientation[3], orientation[4], orientation[5]]);
        let normal = cross(row_direction, column_direction);
        if dot(normal, normal) < 0.5 {
            return None;
        }
        let offsets = if frames == 1 {
            vec![0.0]
        } else {
            let given = parse_all(grid.offsets.as_ref()?)?;
            if given.len() < frames {
                return None;
            }
            let first = given[0];
            let offsets: Vec<f64> = given[..frames].iter().map(|o| o - first).collect();
            let rising = offsets.windows(2).all(|pair| pair[1] > pair[0]);
            let falling = offsets.windows(2).all(|pair| pair[1] < pair[0]);
            if !rising && !falling {
                return None;
            }
            offsets
        };
        let scaling = match &grid.scaling {
            Some(text) => text.trim().parse::<f64>().ok().filter(|s| s.is_finite())?,
            None => 1.0,
        };
        Some(DoseHeader {
            units: DoseUnits::of(grid.units.as_deref()),
            scaling,
            rows,
            columns,
            frames,
            pixel_spacing,
            origin,
            row_direction,
            column_direction,
            offsets,
        })
    }

    /// The normal: the row direction × the column direction.
    pub fn normal(&self) -> Vec3 {
        normalize(cross(self.row_direction, self.column_direction))
    }
}

/// An RT Dose's values in patient space: see the module's description.
#[derive(Clone, Debug)]
pub struct DoseVolume {
    /// The frames, in order along the normal, each at its true position;
    /// each value the stored value × Dose Grid Scaling.
    pub volume: Volume<Vec<f32>>,
    /// Dose Units.
    pub units: DoseUnits,
    /// The largest dose in the grid; 0 for an empty one.
    pub max: f64,
}

impl DoseVolume {
    /// The dose of `header`'s grid, whose decoded frames are `frames`;
    /// `None` when there are fewer frames than it says, or a frame is not
    /// its size.
    pub fn new(header: &DoseHeader, frames: &[Frame]) -> Option<DoseVolume> {
        let size = header.rows * header.columns;
        if frames.len() < header.frames {
            return None;
        }
        let normal = header.normal();
        let mut slices = Vec::with_capacity(header.frames);
        let mut max = 0.0_f64;
        for (frame, offset) in frames.iter().zip(&header.offsets) {
            if usize::from(frame.rows) != header.rows
                || usize::from(frame.columns) != header.columns
                || frame.values.len() < size
            {
                return None;
            }
            let values: Vec<f32> = (0..size)
                .map(|index| {
                    let stored = frame.values.get(index).unwrap_or(0) as f64;
                    let dose = stored * header.scaling;
                    max = max.max(dose);
                    dose as f32
                })
                .collect();
            slices.push(VolumeSlice {
                position: add_scaled(header.origin, normal, *offset),
                values,
            });
        }
        slices.sort_by(|a, b| dot(a.position, normal).total_cmp(&dot(b.position, normal)));
        Some(DoseVolume {
            volume: Volume {
                geometry: Geometry {
                    rows: header.rows,
                    columns: header.columns,
                    row_direction: header.row_direction,
                    column_direction: header.column_direction,
                    pixel_spacing: header.pixel_spacing,
                    half_thickness: EDGE_MM,
                },
                slices,
            },
            units: header.units,
            max,
        })
    }

    /// Whether `point` is within the grid: in plane, within its outer grid
    /// points; along the normal, from its first frame to its last.
    pub fn contains(&self, point: Vec3) -> bool {
        let volume = &self.volume;
        if volume.slices.is_empty() {
            return false;
        }
        let g = &volume.geometry;
        let (column, row) = volume.in_plane(0, point);
        let within =
            |at: f64, count: usize| at >= -EDGE_PIXELS && at <= (count - 1) as f64 + EDGE_PIXELS;
        let along = dot(point, g.normal());
        let last = volume.slices.len() - 1;
        within(column, g.columns)
            && within(row, g.rows)
            && along >= volume.distance(0) - EDGE_MM
            && along <= volume.distance(last) + EDGE_MM
    }

    /// The trilinear dose at `point`, in the file's units (Gy, or the
    /// relative value); `None` outside the grid.
    pub fn value_at(&self, point: Vec3) -> Option<f64> {
        if !self.contains(point) {
            return None;
        }
        trilinear(&self.volume, point, no_gaps).map(f64::from)
    }

    /// The dose of the grid point nearest `point`, in the file's units;
    /// `None` outside the grid.
    pub fn nearest_at(&self, point: Vec3) -> Option<f64> {
        if !self.contains(point) {
            return None;
        }
        nearest(&self.volume, point).map(|voxel| f64::from(voxel.value))
    }
}

/// The Target Prescription Dose (300A,0026) of `plan`, in Gy: the first
/// item of its Dose Reference Sequence (300A,0010) that gives a positive
/// number; `None` when none does.
pub fn prescription(plan: &DicomFile) -> Option<f64> {
    top_items(plan, DOSE_REFERENCE)
        .into_iter()
        .find_map(|(_, item)| {
            plain(&item.data_set, TARGET_PRESCRIPTION_DOSE)?
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|dose| dose.is_finite() && *dose > 0.0)
        })
}

/// `dose` on `frame`'s plane, sampled at the centre of each pixel of
/// `grid`, row by row from the top left, in the file's units; [`BLANK`]
/// outside the dose grid. The same for any plane: the native slice, a
/// reformat, or an oblique one.
pub fn resample_plane(dose: &DoseVolume, frame: &ViewFrame, grid: Grid) -> Vec<f32> {
    let mut values = Vec::with_capacity(grid.columns * grid.rows);
    for row in 0..grid.rows {
        let v = (row as f64 + 0.5) * grid.spacing[1];
        for column in 0..grid.columns {
            let u = (column as f64 + 0.5) * grid.spacing[0];
            let value = dose.value_at(frame.point(u, v));
            values.push(value.map_or(BLANK, |value| value as f32));
        }
    }
    values
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pixels::FrameValues;
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::text;
    use sigiledit_dicom::Element;

    /// A US element holding `value`, little endian.
    fn us(tag: u32, value: u16) -> Element {
        text(tag, b"US", &value.to_le_bytes())
    }

    /// A DS or CS element holding `value`, padded to an even length.
    fn ds(tag: u32, vr: &[u8; 2], value: &str) -> Element {
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(tag, vr, &bytes)
    }

    /// The linear dose the tests' grids hold: 30 + x + 2y + 3z Gy.
    pub(crate) fn field(p: Vec3) -> f64 {
        30.0 + p[0] + 2.0 * p[1] + 3.0 * p[2]
    }

    /// A dose file of `columns` × `rows` grid points, `spacing` apart (rows,
    /// then columns), from `origin`, oriented `orientation`, with
    /// `offsets` (none leaves the vector out) and `frames` frames.
    pub(crate) fn dose_file(
        size: [u16; 2],
        spacing: [f64; 2],
        origin: Vec3,
        orientation: [f64; 6],
        offsets: Option<&str>,
        frames: usize,
        units: &str,
    ) -> DicomFile {
        let join = |values: &[f64]| {
            values
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\\")
        };
        let mut elements = vec![
            ds(0x0020_0032, b"DS", &join(&origin)),
            ds(0x0020_0037, b"DS", &join(&orientation)),
            ds(0x0028_0008, b"IS", &frames.to_string()),
            us(0x0028_0010, size[1]),
            us(0x0028_0011, size[0]),
            ds(0x0028_0030, b"DS", &join(&spacing)),
            ds(0x3004_0002, b"CS", units),
            ds(0x3004_000E, b"DS", "0.001"),
        ];
        if let Some(offsets) = offsets {
            elements.push(ds(0x3004_000C, b"DS", offsets));
        }
        elements.sort_by_key(|element| element.tag);
        file_of(elements)
    }

    /// The frames of `header`'s grid holding [`field`], stored in steps of
    /// its Dose Grid Scaling.
    pub(crate) fn frames_of(header: &DoseHeader) -> Vec<Frame> {
        let normal = header.normal();
        header
            .offsets
            .iter()
            .map(|offset| {
                let corner = add_scaled(header.origin, normal, *offset);
                let mut values = Vec::new();
                for row in 0..header.rows {
                    for column in 0..header.columns {
                        let p = add_scaled(
                            add_scaled(
                                corner,
                                header.row_direction,
                                column as f64 * header.pixel_spacing[1],
                            ),
                            header.column_direction,
                            row as f64 * header.pixel_spacing[0],
                        );
                        values.push((field(p) / header.scaling).round() as u32);
                    }
                }
                Frame {
                    rows: header.rows as u16,
                    columns: header.columns as u16,
                    samples_per_pixel: 1,
                    photometric: "MONOCHROME2".into(),
                    values: FrameValues::U32(values),
                }
            })
            .collect()
    }

    const AXIAL: [f64; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    /// An axial grid of 5 × 4 points, 2.5 mm apart across and 2 mm down,
    /// from (−5, −4, −2), three frames at uneven offsets 0, 1.5 and 4 mm.
    pub(crate) fn uneven() -> (DoseHeader, DoseVolume) {
        let file = dose_file(
            [5, 4],
            [2.0, 2.5],
            [-5.0, -4.0, -2.0],
            AXIAL,
            Some("0\\1.5\\4"),
            3,
            "GY",
        );
        let header = DoseHeader::read(&file).expect("a grid");
        let volume = DoseVolume::new(&header, &frames_of(&header)).expect("a volume");
        (header, volume)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_header_gives_the_grid_and_its_true_frame_offsets() {
        let (header, volume) = uneven();
        assert_eq!((header.columns, header.rows, header.frames), (5, 4, 3));
        assert_eq!(header.pixel_spacing, [2.0, 2.5]);
        assert_eq!(header.offsets, [0.0, 1.5, 4.0]);
        assert_eq!(header.units, DoseUnits::Absolute);
        assert!(close(header.scaling, 0.001));
        let zs: Vec<f64> = volume.volume.slices.iter().map(|s| s.position[2]).collect();
        assert_eq!(zs, [-2.0, -0.5, 2.0]);
        // The largest is at the far corner: (5, 2, 2).
        assert!(close(volume.max, field([5.0, 2.0, 2.0])));
    }

    #[test]
    fn absolute_offsets_are_taken_from_their_first() {
        let file = dose_file(
            [2, 2],
            [1.0, 1.0],
            [0.0, 0.0, 30.0],
            AXIAL,
            Some("30\\32\\35"),
            3,
            "GY",
        );
        assert_eq!(DoseHeader::read(&file).unwrap().offsets, [0.0, 2.0, 5.0]);
        // Falling offsets are in order too; the frames are sorted by place.
        let file = dose_file(
            [2, 2],
            [1.0, 1.0],
            [0.0, 0.0, 0.0],
            AXIAL,
            Some("0\\-2\\-4"),
            3,
            "GY",
        );
        let header = DoseHeader::read(&file).unwrap();
        let volume = DoseVolume::new(&header, &frames_of(&header)).unwrap();
        let zs: Vec<f64> = volume.volume.slices.iter().map(|s| s.position[2]).collect();
        assert_eq!(zs, [-4.0, -2.0, 0.0]);
        assert!(close(
            volume.value_at([0.5, 0.5, -3.0]).unwrap(),
            field([0.5, 0.5, -3.0])
        ));
    }

    #[test]
    fn a_grid_of_several_frames_without_usable_offsets_is_no_dose() {
        let read = |offsets: Option<&str>, frames: usize| {
            DoseHeader::read(&dose_file(
                [2, 2],
                [1.0, 1.0],
                [0.0; 3],
                AXIAL,
                offsets,
                frames,
                "GY",
            ))
        };
        assert!(read(None, 2).is_none(), "missing");
        assert!(read(Some("0"), 2).is_none(), "too few");
        assert!(read(Some("0\\x"), 2).is_none(), "not a number");
        assert!(read(Some("0\\2\\1"), 3).is_none(), "not in order");
        assert!(read(Some("0\\0"), 2).is_none(), "two at one place");
        // One frame needs none.
        assert_eq!(read(None, 1).unwrap().offsets, [0.0]);
    }

    #[test]
    fn a_grid_without_its_geometry_is_no_dose() {
        let mut file = dose_file([2, 2], [1.0, 1.0], [0.0; 3], AXIAL, None, 1, "GY");
        file.body.elements.retain(|e| e.tag != IMAGE_ORIENTATION);
        assert!(DoseHeader::read(&file).is_none());
        let file = dose_file([2, 2], [0.0, 1.0], [0.0; 3], AXIAL, None, 1, "GY");
        assert!(DoseHeader::read(&file).is_none(), "no spacing");
    }

    #[test]
    fn the_dose_at_a_point_is_trilinear_between_uneven_frames() {
        let (_, volume) = uneven();
        // A linear field is exact anywhere within the grid, between
        // frames 1.5 and 2.5 mm apart.
        for p in [
            [-5.0, -4.0, -2.0],
            [0.0, 0.0, 0.0],
            [1.3, -2.2, -1.1],
            [4.9, 1.9, 1.9],
            [5.0, 2.0, 2.0],
        ] {
            let value = volume.value_at(p).expect("within the grid");
            assert!(close(value, field(p)), "{p:?}: {value} vs {}", field(p));
        }
        // On a grid point, nearest and trilinear agree.
        let p = [0.0, -2.0, -0.5];
        assert!(close(volume.nearest_at(p).unwrap(), field(p)));
        // Off one, the nearest grid point's: (2.5, 2.0, -0.5).
        assert!(close(
            volume.nearest_at([2.0, 1.2, -0.3]).unwrap(),
            field([2.5, 2.0, -0.5])
        ));
    }

    #[test]
    fn outside_the_grid_there_is_no_dose_not_zero() {
        let (_, volume) = uneven();
        for p in [
            [-5.1, 0.0, 0.0],
            [5.1, 0.0, 0.0],
            [0.0, -4.1, 0.0],
            [0.0, 2.1, 0.0],
            [0.0, 0.0, -2.1],
            [0.0, 0.0, 2.1],
            [0.0, 0.0, 30.0],
        ] {
            assert_eq!(volume.value_at(p), None, "{p:?}");
            assert_eq!(volume.nearest_at(p), None, "{p:?}");
        }
    }

    #[test]
    fn a_tilted_grid_places_its_frames_along_its_own_normal() {
        // Rows along x; columns tilted 20° about x; frames along the
        // tilted normal.
        let angle = 20.0_f64.to_radians();
        let orientation = [1.0, 0.0, 0.0, 0.0, angle.cos(), angle.sin()];
        let file = dose_file(
            [4, 4],
            [1.0, 1.0],
            [0.0; 3],
            orientation,
            Some("0\\2"),
            2,
            "GY",
        );
        let header = DoseHeader::read(&file).unwrap();
        let volume = DoseVolume::new(&header, &frames_of(&header)).unwrap();
        let normal = header.normal();
        assert!(close(normal[1], -angle.sin()) && close(normal[2], angle.cos()));
        let second = volume.volume.slices[1].position;
        assert!(close(second[1], 2.0 * normal[1]) && close(second[2], 2.0 * normal[2]));
        // Midway between the frames, inside: exact.
        let p = add_scaled(
            add_scaled(
                add_scaled([0.0; 3], [1.0, 0.0, 0.0], 1.5),
                header.column_direction,
                2.0,
            ),
            normal,
            1.0,
        );
        assert!(close(volume.value_at(p).unwrap(), field(p)));
        // Straight up from a grid point by 3 mm is past the last frame.
        assert_eq!(volume.value_at(add_scaled(p, normal, 1.5)), None);
    }

    #[test]
    fn the_prescription_is_the_first_positive_target_prescription_dose() {
        use crate::tags::path::tests::sq;
        let plan = |doses: &[&str]| {
            file_of(vec![sq(
                DOSE_REFERENCE,
                doses
                    .iter()
                    .map(|dose| vec![ds(TARGET_PRESCRIPTION_DOSE, b"DS", dose)])
                    .collect(),
            )])
        };
        assert_eq!(prescription(&plan(&["70"])), Some(70.0));
        assert_eq!(prescription(&plan(&["0", "x", "60.5"])), Some(60.5));
        assert_eq!(prescription(&plan(&[])), None);
        assert_eq!(prescription(&file_of(Vec::new())), None);
    }

    #[test]
    fn a_frame_of_the_wrong_size_is_no_dose() {
        let (header, _) = uneven();
        let mut frames = frames_of(&header);
        frames[1].rows = 3;
        assert!(DoseVolume::new(&header, &frames).is_none());
        assert!(DoseVolume::new(&header, &frames_of(&header)[..2]).is_none());
    }

    /// The axial plane at `z`, 20 × 20 mm from (−10, −10).
    fn axial_plane(z: f64) -> ViewFrame {
        ViewFrame {
            origin: [-10.0, -10.0, z],
            right: [1.0, 0.0, 0.0],
            down: [0.0, 1.0, 0.0],
            size: [20.0, 20.0],
        }
    }

    #[test]
    fn a_plane_is_resampled_from_the_grid_and_blank_outside_it() {
        let (_, volume) = uneven();
        let grid = Grid {
            columns: 20,
            rows: 20,
            spacing: [1.0, 1.0],
        };
        // Axial, at z 1 (between the second and third frames).
        let frame = axial_plane(1.0);
        let values = resample_plane(&volume, &frame, grid);
        assert_eq!(values.len(), 400);
        let at = |column: usize, row: usize| values[row * 20 + column];
        // Pixel (10, 11): its centre is (0.5, 1.5, 1).
        assert!(close(f64::from(at(10, 11)), field([0.5, 1.5, 1.0])));
        // x −9.5 is outside the grid's x −5 to 5.
        assert_eq!(at(0, 10), BLANK);
        // A coronal plane through y 0.5: z from −10 down; z within the
        // frames only.
        let coronal = ViewFrame {
            origin: [-10.0, 0.5, 10.0],
            right: [1.0, 0.0, 0.0],
            down: [0.0, 0.0, -1.0],
            size: [20.0, 20.0],
        };
        let values = resample_plane(&volume, &coronal, grid);
        for row in 0..20 {
            let z = 10.0 - (row as f64 + 0.5);
            let value = values[row * 20 + 10];
            if (-2.0..=2.0).contains(&z) {
                assert!(close(f64::from(value), field([0.5, 0.5, z])), "z {z}");
            } else {
                assert_eq!(value, BLANK, "z {z}");
            }
        }
    }

    #[test]
    fn an_oblique_plane_is_resampled_where_it_cuts_the_grid() {
        let (_, volume) = uneven();
        let tilt = 30.0_f64.to_radians();
        let frame = ViewFrame {
            origin: [-4.0, -3.0, -1.0],
            right: normalize([tilt.cos(), 0.0, tilt.sin()]),
            down: [0.0, 1.0, 0.0],
            size: [6.0, 6.0],
        };
        let grid = Grid {
            columns: 12,
            rows: 12,
            spacing: [0.5, 0.5],
        };
        let values = resample_plane(&volume, &frame, grid);
        let mut inside = 0;
        for row in 0..12 {
            for column in 0..12 {
                let p = frame.point((column as f64 + 0.5) * 0.5, (row as f64 + 0.5) * 0.5);
                let value = values[row * 12 + column];
                match volume.value_at(p) {
                    Some(expected) => {
                        inside += 1;
                        assert!(close(expected, field(p)));
                        assert!(close(f64::from(value), field(p)));
                    }
                    None => assert_eq!(value, BLANK),
                }
            }
        }
        assert!(inside > 50, "most of it cuts the grid: {inside}");
    }
}
