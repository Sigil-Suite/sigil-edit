// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The dose view (requirement 5.3): an RT Dose in the inspector, read-only,
//! as a list of fields, from [`sigiledit_model::rt::dose`].
//!
//! | Field | Shows |
//! | --- | --- |
//! | *Dose Units*, *Dose Type*, *Summation Type* | The value as stored |
//! | *Grid size* | Columns × Rows × Number of Frames |
//! | *Grid spacing* | The column and row spacing from Pixel Spacing, and the step between frames from Grid Frame Offset Vector, in mm |
//! | *Grid origin (mm)* | Image Position (Patient) |
//! | *Frame offsets* | The number of offsets and the first and last of them, in mm |
//! | *Dose Grid Scaling* | The value as stored |
//! | *Referenced plan* | The plan's RT Plan Label and *· found* when it is open; its UID and *· not loaded*, in the error colour, when it is not. One row per referenced plan |
//!
//! When a pending semantic edit changed the geometry or MU of a plan the
//! dose references (5.7), a banner at the top of the body says so, one line
//! per plan ([`sigiledit_model::banner_text`]); with none, no banner shows.
//! Nothing in the dose is changed.
//!
//! A field whose element is absent or empty shows *—*. Values are shown as
//! stored, but that a leading `-` shows as a minus sign (−) in the grid
//! origin and frame offsets. The view has no edit controls and no
//! selection, and never reads the dose's pixel data. It is read from the
//! file as the workspace holds it, so a pending edit shows at once.

use std::rc::Rc;

use slint::{Model, ModelRc, SharedString, VecModel};

use sigiledit_model::references::summation_words;
use sigiledit_model::{DoseGrid, PlanLink, ReferencedPlan, StaleDoseInfo, banner_text};

use crate::plan_view::fixed;
use crate::ui::DoseField;

/// What shows for a value that is absent or empty, or cannot be worked
/// out.
pub const ABSENT: &str = "—";

/// How far apart two steps between frames may be and still be one
/// spacing, in mm.
const SPACING_TOLERANCE: f64 = 0.001;

/// `value` with a leading `-` shown as a minus sign (−); otherwise as
/// stored.
pub fn signed(value: &str) -> String {
    match value.strip_prefix('-') {
        Some(rest) => format!("−{rest}"),
        None => value.to_owned(),
    }
}

/// `value`, or *—* when there is none or it is empty.
fn or_absent(value: Option<&str>) -> String {
    value
        .filter(|value| !value.is_empty())
        .unwrap_or(ABSENT)
        .to_owned()
}

/// The `index`th of `values`, when there is one and it is not empty.
fn nth(values: Option<&Vec<String>>, index: usize) -> Option<&str> {
    values
        .and_then(|values| values.get(index))
        .map(String::as_str)
        .filter(|value| !value.is_empty())
}

/// *Grid size*: Columns × Rows × Number of Frames, *—* for each part that
/// is missing, or *—* alone when all are.
pub fn grid_size_text(grid: &DoseGrid) -> String {
    let parts = [
        grid.columns.as_deref(),
        grid.rows.as_deref(),
        nth(grid.frames.as_ref(), 0),
    ];
    if parts.iter().all(Option::is_none) {
        return ABSENT.to_owned();
    }
    parts.map(or_absent).join(" × ")
}

/// The step between consecutive frame offsets, as an absolute value to at
/// most three decimals: `None` for fewer than two offsets or one that is
/// not a number, and *varies* when the steps differ by more than 0.001 mm.
pub fn frame_spacing(offsets: Option<&Vec<String>>) -> Option<String> {
    let offsets = offsets?
        .iter()
        .map(|offset| offset.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Option<Vec<f64>>>()?;
    let steps: Vec<f64> = offsets.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let first = *steps.first()?;
    if steps
        .iter()
        .any(|step| (step - first).abs() > SPACING_TOLERANCE)
    {
        return Some("varies".to_owned());
    }
    let text = fixed(first.abs(), 3);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some(text.to_owned())
}

/// *Grid spacing*: the column spacing (Pixel Spacing's second value), the
/// row spacing (its first) and the frame spacing ([`frame_spacing`]), in
/// mm, *—* for each part that is missing, or *—* alone when all are.
pub fn grid_spacing_text(grid: &DoseGrid) -> String {
    let column = nth(grid.pixel_spacing.as_ref(), 1).map(str::to_owned);
    let row = nth(grid.pixel_spacing.as_ref(), 0).map(str::to_owned);
    let frame = frame_spacing(grid.offsets.as_ref());
    let parts = [column, row, frame];
    if parts.iter().all(Option::is_none) {
        return ABSENT.to_owned();
    }
    let parts = parts.map(|part| or_absent(part.as_deref()));
    format!("{} mm", parts.join(" × "))
}

/// *Grid origin (mm)*: Image Position (Patient), its values joined by
/// commas; *—* when absent.
pub fn origin_text(origin: Option<&Vec<String>>) -> String {
    let Some(origin) = origin else {
        return ABSENT.to_owned();
    };
    origin
        .iter()
        .map(|value| signed(&or_absent(Some(value))))
        .collect::<Vec<_>>()
        .join(", ")
}

/// *Frame offsets*: the number of offsets, then the first and last as
/// stored, in mm: *2 · 0–2 mm*, or *1 · 0 mm* for one; *—* when absent.
pub fn frame_offsets_text(offsets: Option<&Vec<String>>) -> String {
    let Some(offsets) = offsets.filter(|offsets| !offsets.is_empty()) else {
        return ABSENT.to_owned();
    };
    let count = offsets.len();
    let first = signed(&or_absent(offsets.first().map(String::as_str)));
    if count == 1 {
        return format!("1 · {first} mm");
    }
    let last = signed(&or_absent(offsets.last().map(String::as_str)));
    format!("{count} · {first}–{last} mm")
}

/// *Referenced plan*: the plan's label and *· found* when it is open, its
/// UID in place of a label it lacks; its UID and *· not loaded* when it is
/// not. With whether it shows in the error colour: only when not loaded.
pub fn plan_link_text(plan: &ReferencedPlan) -> (String, bool) {
    match &plan.link {
        PlanLink::Found { label, .. } => {
            let name = label.as_deref().unwrap_or(&plan.uid);
            (format!("{name} · found"), false)
        }
        PlanLink::Missing => (format!("{} · not loaded", plan.uid), true),
    }
}

/// The line under the title: *RTDOSE · * and the Dose Summation Type in
/// words, as the reference graph names the dose (*Plan dose*); *RTDOSE ·
/// —* without one.
pub fn subtitle_text(grid: &DoseGrid) -> String {
    let name = grid
        .summation
        .as_deref()
        .map_or_else(|| ABSENT.to_owned(), summation_words);
    format!("RTDOSE · {name}")
}

/// One field row.
fn field(label: &str, value: String, error: bool) -> DoseField {
    DoseField {
        accessible: format!("{label}: {value}").into(),
        label: label.into(),
        value: value.into(),
        error,
    }
}

/// The view's fields, in the order the page lists them, with one
/// *Referenced plan* row per plan, or one *—* row for none.
pub fn fields(grid: &DoseGrid, plans: &[ReferencedPlan]) -> Vec<DoseField> {
    let mut fields = vec![
        field("Dose Units", or_absent(grid.units.as_deref()), false),
        field("Dose Type", or_absent(grid.dose_type.as_deref()), false),
        field(
            "Summation Type",
            or_absent(grid.summation.as_deref()),
            false,
        ),
        field("Grid size", grid_size_text(grid), false),
        field("Grid spacing", grid_spacing_text(grid), false),
        field("Grid origin (mm)", origin_text(grid.origin.as_ref()), false),
        field(
            "Frame offsets",
            frame_offsets_text(grid.offsets.as_ref()),
            false,
        ),
        field(
            "Dose Grid Scaling",
            or_absent(grid.scaling.as_deref()),
            false,
        ),
    ];
    if plans.is_empty() {
        fields.push(field("Referenced plan", ABSENT.to_owned(), false));
    }
    for plan in plans {
        let (value, error) = plan_link_text(plan);
        fields.push(field("Referenced plan", value, error));
    }
    fields
}

/// The view's state: the fields the window draws, the line under the
/// title, and the stale-dose banner's lines.
pub struct DoseViewState {
    fields: Rc<VecModel<DoseField>>,
    banner: Rc<VecModel<SharedString>>,
    subtitle: String,
}

impl Default for DoseViewState {
    fn default() -> Self {
        DoseViewState {
            fields: Rc::new(VecModel::default()),
            banner: Rc::new(VecModel::default()),
            subtitle: String::new(),
        }
    }
}

impl DoseViewState {
    /// Nothing shown.
    pub fn new() -> Self {
        Self::default()
    }

    /// The fields, for the window. The same model for the life of the
    /// state.
    pub fn model(&self) -> ModelRc<DoseField> {
        ModelRc::from(self.fields.clone())
    }

    /// The banner's lines, for the window. The same model for the life of
    /// the state.
    pub fn banner_model(&self) -> ModelRc<SharedString> {
        ModelRc::from(self.banner.clone())
    }

    /// The line under the title; empty with no dose.
    pub fn subtitle(&self) -> &str {
        &self.subtitle
    }

    /// Shows the stale-dose banner of the dose shown: one line per plan in
    /// `stale`, the flags of that dose; no banner when it is empty.
    pub fn set_stale(&mut self, stale: &[StaleDoseInfo]) {
        let lines: Vec<SharedString> = stale
            .iter()
            .map(|info| SharedString::from(banner_text(info)))
            .collect();
        let same = lines.len() == self.banner.row_count()
            && lines
                .iter()
                .enumerate()
                .all(|(index, line)| self.banner.row_data(index).as_ref() == Some(line));
        if !same {
            self.banner.set_vec(lines);
        }
    }

    /// Shows `dose`, a dose's grid and referenced plans as the workspace
    /// holds them now, or nothing. The fields are refilled in place when
    /// their count is unchanged.
    pub fn refresh(&mut self, dose: Option<(DoseGrid, Vec<ReferencedPlan>)>) {
        let (fields, subtitle) = match &dose {
            Some((grid, plans)) => (fields(grid, plans), subtitle_text(grid)),
            None => (Vec::new(), String::new()),
        };
        self.subtitle = subtitle;
        if fields.len() == self.fields.row_count() {
            for (index, field) in fields.into_iter().enumerate() {
                if self.fields.row_data(index).as_ref() != Some(&field) {
                    self.fields.set_row_data(index, field);
                }
            }
        } else {
            self.fields.set_vec(fields);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::FileId;

    fn strings(values: &[&str]) -> Option<Vec<String>> {
        Some(values.iter().map(|v| (*v).to_owned()).collect())
    }

    /// The synthetic dose's values.
    fn grid() -> DoseGrid {
        DoseGrid {
            units: Some("GY".into()),
            dose_type: Some("PHYSICAL".into()),
            summation: Some("PLAN".into()),
            scaling: Some("0.0001".into()),
            columns: Some("16".into()),
            rows: Some("16".into()),
            frames: strings(&["2"]),
            pixel_spacing: strings(&["1", "1"]),
            origin: strings(&["-8", "-8", "0"]),
            offsets: strings(&["0", "2"]),
        }
    }

    fn found(uid: &str, label: Option<&str>) -> ReferencedPlan {
        ReferencedPlan {
            uid: uid.into(),
            link: PlanLink::Found {
                label: label.map(Into::into),
                files: vec![FileId(1)],
            },
        }
    }

    fn missing(uid: &str) -> ReferencedPlan {
        ReferencedPlan {
            uid: uid.into(),
            link: PlanLink::Missing,
        }
    }

    #[test]
    fn grid_size_is_columns_rows_and_frames() {
        assert_eq!(grid_size_text(&grid()), "16 × 16 × 2");
        let partial = DoseGrid {
            columns: Some("160".into()),
            frames: strings(&[""]),
            ..DoseGrid::default()
        };
        assert_eq!(grid_size_text(&partial), "160 × — × —");
        assert_eq!(grid_size_text(&DoseGrid::default()), "—");
    }

    #[test]
    fn grid_spacing_is_column_row_and_frame_spacing() {
        assert_eq!(grid_spacing_text(&grid()), "1 × 1 × 2 mm");
        // Pixel Spacing is row spacing first: the column spacing shows first.
        let uneven = DoseGrid {
            pixel_spacing: strings(&["2.5", "1.25"]),
            offsets: strings(&["0", "-2.5", "-5.0"]),
            ..grid()
        };
        assert_eq!(grid_spacing_text(&uneven), "1.25 × 2.5 × 2.5 mm");
        // A single-frame dose.
        let single = DoseGrid {
            offsets: strings(&["0"]),
            ..grid()
        };
        assert_eq!(grid_spacing_text(&single), "1 × 1 × — mm");
        // Steps that differ.
        let varies = DoseGrid {
            offsets: strings(&["0", "2", "5"]),
            ..grid()
        };
        assert_eq!(grid_spacing_text(&varies), "1 × 1 × varies mm");
        // Steps within 0.001 mm of each other are one spacing.
        let close = DoseGrid {
            offsets: strings(&["0", "2.5", "5.0005"]),
            ..grid()
        };
        assert_eq!(grid_spacing_text(&close), "1 × 1 × 2.5 mm");
        // No Pixel Spacing, an offset that does not parse, nothing at all.
        let no_spacing = DoseGrid {
            pixel_spacing: None,
            ..grid()
        };
        assert_eq!(grid_spacing_text(&no_spacing), "— × — × 2 mm");
        let bad = DoseGrid {
            offsets: strings(&["0", "x"]),
            ..grid()
        };
        assert_eq!(grid_spacing_text(&bad), "1 × 1 × — mm");
        assert_eq!(grid_spacing_text(&DoseGrid::default()), "—");
    }

    #[test]
    fn frame_spacing_is_cut_to_three_decimals() {
        assert_eq!(
            frame_spacing(strings(&["0", "2.5"]).as_ref()),
            Some("2.5".into())
        );
        assert_eq!(
            frame_spacing(strings(&["0", "0.12345"]).as_ref()),
            Some("0.123".into())
        );
        assert_eq!(
            frame_spacing(strings(&["3", "0"]).as_ref()),
            Some("3".into())
        );
        assert_eq!(frame_spacing(strings(&[]).as_ref()), None);
        assert_eq!(frame_spacing(None), None);
    }

    #[test]
    fn the_origin_shows_minus_signs() {
        assert_eq!(origin_text(grid().origin.as_ref()), "−8, −8, 0");
        assert_eq!(
            origin_text(strings(&["-200", "-160", "-112.5"]).as_ref()),
            "−200, −160, −112.5"
        );
        assert_eq!(origin_text(strings(&["1", ""]).as_ref()), "1, —");
        assert_eq!(origin_text(None), "—");
    }

    #[test]
    fn frame_offsets_are_a_count_and_a_range() {
        assert_eq!(frame_offsets_text(grid().offsets.as_ref()), "2 · 0–2 mm");
        assert_eq!(
            frame_offsets_text(strings(&["0.0", "2.5", "222.5"]).as_ref()),
            "3 · 0.0–222.5 mm"
        );
        assert_eq!(frame_offsets_text(strings(&["0"]).as_ref()), "1 · 0 mm");
        assert_eq!(
            frame_offsets_text(strings(&["-10", "-5", "0"]).as_ref()),
            "3 · −10–0 mm"
        );
        assert_eq!(frame_offsets_text(None), "—");
    }

    #[test]
    fn dose_grid_scaling_and_the_plain_values_show_as_stored() {
        let fields = fields(
            &DoseGrid {
                scaling: Some("3.12E-05".into()),
                ..grid()
            },
            &[],
        );
        let value = |label: &str| {
            fields
                .iter()
                .find(|f| f.label == label)
                .unwrap()
                .value
                .to_string()
        };
        assert_eq!(value("Dose Grid Scaling"), "3.12E-05");
        assert_eq!(value("Dose Units"), "GY");
        assert_eq!(value("Dose Type"), "PHYSICAL");
        assert_eq!(value("Summation Type"), "PLAN");
        let none = super::fields(&DoseGrid::default(), &[]);
        assert!(none.iter().all(|f| f.value == "—" && !f.error));
    }

    #[test]
    fn a_referenced_plan_shows_its_link_state() {
        assert_eq!(
            plan_link_text(&found("1.2.3", Some("SYNPLAN"))),
            ("SYNPLAN · found".into(), false)
        );
        assert_eq!(
            plan_link_text(&found("1.2.3", None)),
            ("1.2.3 · found".into(), false)
        );
        assert_eq!(
            plan_link_text(&missing("2.25.99")),
            ("2.25.99 · not loaded".into(), true)
        );
    }

    #[test]
    fn the_fields_are_listed_in_order_with_a_row_per_plan() {
        let listed = fields(&grid(), &[found("1", Some("A")), missing("2.25.9")]);
        let labels: Vec<_> = listed.iter().map(|f| f.label.to_string()).collect();
        assert_eq!(
            labels,
            [
                "Dose Units",
                "Dose Type",
                "Summation Type",
                "Grid size",
                "Grid spacing",
                "Grid origin (mm)",
                "Frame offsets",
                "Dose Grid Scaling",
                "Referenced plan",
                "Referenced plan",
            ]
        );
        assert_eq!(listed[8].value, "A · found");
        assert!(!listed[8].error);
        assert_eq!(listed[9].value, "2.25.9 · not loaded");
        assert!(listed[9].error);
        assert_eq!(listed[7].accessible, "Dose Grid Scaling: 0.0001");
        // No plan: one row, *—*.
        let none = fields(&grid(), &[]);
        assert_eq!(none.len(), 9);
        assert_eq!(
            (
                none[8].label.as_str(),
                none[8].value.as_str(),
                none[8].error
            ),
            ("Referenced plan", "—", false)
        );
    }

    #[test]
    fn the_subtitle_names_the_summation_type() {
        assert_eq!(subtitle_text(&grid()), "RTDOSE · Plan dose");
        let beam = DoseGrid {
            summation: Some("BEAM".into()),
            ..grid()
        };
        assert_eq!(subtitle_text(&beam), "RTDOSE · Beam dose");
        assert_eq!(subtitle_text(&DoseGrid::default()), "RTDOSE · —");
    }

    // @req-5.7 @unit: the banner shows one line per flagged plan, and none
    // for a dose that matches.
    #[test]
    fn the_banner_shows_only_for_a_flagged_dose() {
        use sigiledit_model::PlanEffects;
        let mut state = DoseViewState::new();
        let banner = state.banner_model();
        state.set_stale(&[]);
        assert_eq!(banner.row_count(), 0);
        let info = |plan: &str, geometry, mu| StaleDoseInfo {
            dose: FileId(2),
            plan: FileId(1),
            plan_label: plan.to_owned(),
            effects: PlanEffects { geometry, mu },
        };
        state.set_stale(&[info("PHOTON", false, true), info("BOOST", true, true)]);
        let lines: Vec<String> = banner.iter().map(|line| line.to_string()).collect();
        assert_eq!(
            lines,
            [
                "This dose no longer matches plan \"PHOTON\": its MU has pending edits. \
                 It is not recalculated.",
                "This dose no longer matches plan \"BOOST\": its geometry and MU have \
                 pending edits. It is not recalculated.",
            ]
        );
        state.set_stale(&[]);
        assert_eq!(banner.row_count(), 0);
    }

    #[test]
    fn refresh_refills_in_place_and_clears_on_none() {
        let mut state = DoseViewState::new();
        let model = state.model();
        assert_eq!(model.row_count(), 0);
        state.refresh(Some((grid(), vec![found("1", Some("SYNPLAN"))])));
        assert_eq!(model.row_count(), 9);
        assert_eq!(state.subtitle(), "RTDOSE · Plan dose");
        // A pending edit: the same rows, one value changed.
        let edited = DoseGrid {
            scaling: Some("0.0002".into()),
            ..grid()
        };
        state.refresh(Some((edited, vec![missing("9.9")])));
        assert_eq!(model.row_count(), 9);
        assert_eq!(model.row_data(7).unwrap().value, "0.0002");
        let plan = model.row_data(8).unwrap();
        assert_eq!(
            (plan.value.as_str(), plan.error),
            ("9.9 · not loaded", true)
        );
        // No dose: nothing.
        state.refresh(None);
        assert_eq!(model.row_count(), 0);
        assert_eq!(state.subtitle(), "");
    }
}
