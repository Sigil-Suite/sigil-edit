// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The structure set view (requirement 5.1; RT views page): an RT Structure
//! Set's structures in the inspector, read-only, from
//! [`sigiledit_model::structures`].
//!
//! - **Line under the title:** *RTSTRUCT · N structures · on <series>*, the
//!   series named as the patient tree names it, or by its UID when it is not
//!   open; without a referenced series, no *on* part.
//! - **Rows:** one per structure, in the order of the Structure Set ROI
//!   Sequence: its colour swatch, its name (*—* without one) and type label,
//!   its contour count and the slices its contours cover.
//! - **Selection:** a row is selected while the tag table's selected row is
//!   inside one of its structure's items ([`crate::inspector_view::row_for`]).
//! - **Footer** (5.5): *Rename…* and *Change color…*, acting on the
//!   selected structure ([`footer`]). With none selected both are disabled;
//!   *Change color…* is disabled too for a structure with no ROI Contour
//!   item, with a tooltip saying why.
//!
//! The rows are read from the file as the workspace holds it, so a pending
//! edit shows at once. The model is set on the window once and refilled in
//! place.

use std::rc::Rc;

use slint::{Color, Model, ModelRc, VecModel};

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{NodePath, PatientTree, Structure, StructureSet};

use crate::inspector_view::row_for;
use crate::ui::StructureRow;

/// What shows for a structure with no name.
pub const NO_NAME: &str = "—";

/// The tooltip of a disabled *Change color…* for a structure with no ROI
/// Contour item.
pub const NO_CONTOUR_ITEM: &str = "This structure has no contour item to hold a colour.";

/// (3006,0039) ROI Contour Sequence.
const ROI_CONTOUR: u32 = 0x3006_0039;

/// Whether `structure` has a ROI Contour item, which holds its colour.
pub fn has_contour_item(structure: &Structure) -> bool {
    structure.paths.iter().any(|path| {
        path.levels
            .first()
            .is_some_and(|level| level.tag == ROI_CONTOUR)
    })
}

/// The footer's state for the selected structure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Footer {
    /// Whether *Rename…* is enabled.
    pub rename_enabled: bool,
    /// Whether *Change color…* is enabled.
    pub color_enabled: bool,
    /// The tooltip of *Change color…*: why it is disabled when a structure
    /// is selected, or empty.
    pub color_tooltip: String,
}

/// The footer for `selected`, the structure selected, if any: both buttons
/// disabled with none; *Change color…* disabled, with [`NO_CONTOUR_ITEM`],
/// for a structure with no ROI Contour item.
pub fn footer(selected: Option<&Structure>) -> Footer {
    let Some(structure) = selected else {
        return Footer::default();
    };
    let contour = has_contour_item(structure);
    Footer {
        rename_enabled: true,
        color_enabled: contour,
        color_tooltip: if contour {
            String::new()
        } else {
            NO_CONTOUR_ITEM.to_owned()
        },
    }
}

/// The line under the title: *RTSTRUCT · 1 structure* or *RTSTRUCT · N
/// structures*, then * · on <series>* when `on` names one.
pub fn subtitle_text(count: usize, on: Option<&str>) -> String {
    let mut text = format!(
        "RTSTRUCT · {}",
        count_text(count, "structure", "structures")
    );
    if let Some(series) = on {
        text.push_str(" · on ");
        text.push_str(series);
    }
    text
}

/// How the series `uid` is named: as the patient tree names the first open
/// series with that Series Instance UID, or by the UID when none is open.
pub fn series_shown(tree: &PatientTree, uid: &str) -> String {
    tree.series()
        .find(|series| series.key.series_uid == uid)
        .map_or_else(|| uid.to_owned(), |series| series.name.clone())
}

/// The texts of a structure's row: its name, its type label, its contour
/// count and its slices covered.
pub fn row_text(structure: &Structure) -> (String, String, String, String) {
    (
        structure.name.clone().unwrap_or_else(|| NO_NAME.to_owned()),
        structure.interpreted_type.clone().unwrap_or_default(),
        structure.contours.to_string(),
        structure.slices.to_string(),
    )
}

/// What a structure's row reads out: *ROI_01, ORGAN, 34 contours, 3
/// slices*, without the type label when it has none.
pub fn accessible_text(structure: &Structure) -> String {
    let (name, type_label, _, _) = row_text(structure);
    let mut parts = vec![name];
    if !type_label.is_empty() {
        parts.push(type_label);
    }
    parts.push(count_text(structure.contours, "contour", "contours"));
    parts.push(count_text(structure.slices, "slice", "slices"));
    parts.join(", ")
}

/// The window's row for `structure`, at `index`.
fn ui_row(index: usize, structure: &Structure, selected: bool) -> StructureRow {
    let (name, type_label, contours, slices) = row_text(structure);
    let [r, g, b] = structure.color.unwrap_or_default();
    StructureRow {
        index: index as i32,
        name: name.into(),
        type_label: type_label.into(),
        contours: contours.into(),
        slices: slices.into(),
        has_color: structure.color.is_some(),
        color: Color::from_rgb_u8(r, g, b),
        selected,
        accessible: accessible_text(structure).into(),
    }
}

/// The view's state: the rows the window draws, the structures they show
/// and the paths of each, the row selected, and the line under the title.
pub struct StructureViewState {
    model: Rc<VecModel<StructureRow>>,
    structures: Vec<Structure>,
    paths: Vec<Vec<NodePath>>,
    chosen: Option<usize>,
    subtitle: String,
}

impl Default for StructureViewState {
    fn default() -> Self {
        StructureViewState {
            model: Rc::new(VecModel::default()),
            structures: Vec::new(),
            paths: Vec::new(),
            chosen: None,
            subtitle: String::new(),
        }
    }
}

impl StructureViewState {
    /// No structures.
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows, for the window. The same model for the life of the state.
    pub fn model(&self) -> ModelRc<StructureRow> {
        ModelRc::from(self.model.clone())
    }

    /// Lists the structures of `set` again, or none when there is no
    /// structure set, naming its series from `tree`, and selects the row
    /// that `selected`, the tag table's selected row, lies in.
    pub fn refresh(
        &mut self,
        set: Option<&StructureSet>,
        tree: &PatientTree,
        selected: Option<&NodePath>,
    ) {
        let Some(set) = set else {
            self.structures.clear();
            self.paths.clear();
            self.chosen = None;
            self.subtitle.clear();
            self.model.set_vec(Vec::new());
            return;
        };
        self.paths = set
            .structures
            .iter()
            .map(|structure| structure.paths.clone())
            .collect();
        let on = set
            .referenced_series
            .as_deref()
            .map(|uid| series_shown(tree, uid));
        self.subtitle = subtitle_text(set.structures.len(), on.as_deref());
        self.structures = set.structures.clone();
        let chosen = selected.and_then(|node| row_for(&self.paths, node));
        self.chosen = chosen;
        let rows: Vec<StructureRow> = set
            .structures
            .iter()
            .enumerate()
            .map(|(index, structure)| ui_row(index, structure, chosen == Some(index)))
            .collect();
        // Refilled in place where the count is unchanged, so the list keeps
        // its scroll position while an edit shows.
        if rows.len() == self.model.row_count() {
            for (index, row) in rows.into_iter().enumerate() {
                if self.model.row_data(index).as_ref() != Some(&row) {
                    self.model.set_row_data(index, row);
                }
            }
        } else {
            self.model.set_vec(rows);
        }
    }

    /// Selects the row that `selected`, the tag table's selected row, lies
    /// in, and no other; changes only the rows whose selection changes.
    pub fn select(&mut self, selected: Option<&NodePath>) {
        let chosen = selected.and_then(|node| row_for(&self.paths, node));
        self.chosen = chosen;
        for index in 0..self.model.row_count() {
            let Some(mut row) = self.model.row_data(index) else {
                continue;
            };
            let is_chosen = chosen == Some(index);
            if row.selected != is_chosen {
                row.selected = is_chosen;
                self.model.set_row_data(index, row);
            }
        }
    }

    /// The tag-tree row that selecting row `index` selects: its structure's
    /// Structure Set ROI item.
    pub fn first_path(&self, index: usize) -> Option<NodePath> {
        self.paths.get(index)?.first().cloned()
    }

    /// The selected row's index and its structure, as last listed; `None`
    /// when no row is selected.
    pub fn selected(&self) -> Option<(usize, &Structure)> {
        let index = self.chosen?;
        Some((index, self.structures.get(index)?))
    }

    /// The footer for the selected structure: see [`footer`].
    pub fn footer(&self) -> Footer {
        footer(self.selected().map(|(_, structure)| structure))
    }

    /// The line under the title; empty with no structure set.
    pub fn subtitle(&self) -> &str {
        &self.subtitle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::tree::{InstanceNode, PatientNode, SeriesNode, StudyNode};
    use sigiledit_model::{FileId, Part, PatientKey, SeriesKey};

    fn structure(name: Option<&str>, kind: Option<&str>, roi: usize) -> Structure {
        let item = |tag: u32, element: usize| {
            NodePath::top(Part::Body, element, tag)
                .item_at(roi)
                .unwrap()
        };
        Structure {
            roi_number: (roi + 1).to_string(),
            name: name.map(str::to_owned),
            interpreted_type: kind.map(str::to_owned),
            color: roi.is_multiple_of(2).then_some([255, 128, 0]),
            contours: 34,
            slices: 3,
            paths: vec![item(0x3006_0020, 10), item(0x3006_0039, 11)],
        }
    }

    fn tree(series_uid: &str, name: &str) -> PatientTree {
        let key = SeriesKey {
            patient: PatientKey::NoPatientId,
            study_uid: "1.2".to_owned(),
            series_uid: series_uid.to_owned(),
        };
        PatientTree {
            patients: vec![PatientNode {
                key: PatientKey::NoPatientId,
                label: String::new(),
                right: String::new(),
                studies: vec![StudyNode {
                    uid: "1.2".to_owned(),
                    label: String::new(),
                    name: String::new(),
                    series: vec![SeriesNode {
                        key,
                        modality: "CT".to_owned(),
                        label: format!("{name} · 3 instances"),
                        name: name.to_owned(),
                        code: "CT".to_owned(),
                        dot: sigiledit_model::tree::labels::DotKind::Image,
                        instances: vec![InstanceNode {
                            id: FileId(0),
                            file_name: "ct-001.dcm".to_owned(),
                            instance_number: Some(1),
                        }],
                    }],
                }],
            }],
        }
    }

    #[test]
    fn the_line_counts_the_structures_and_names_the_series() {
        assert_eq!(subtitle_text(0, None), "RTSTRUCT · 0 structures");
        assert_eq!(
            subtitle_text(1, Some("CT-Sim")),
            "RTSTRUCT · 1 structure · on CT-Sim"
        );
        assert_eq!(subtitle_text(25, None), "RTSTRUCT · 25 structures");
        assert_eq!(
            subtitle_text(25, Some("1.2.3")),
            "RTSTRUCT · 25 structures · on 1.2.3"
        );
    }

    #[test]
    fn a_series_is_named_as_the_tree_names_it_or_by_its_uid() {
        let tree = tree("1.2.3", "CT-Sim");
        assert_eq!(series_shown(&tree, "1.2.3"), "CT-Sim");
        assert_eq!(series_shown(&tree, "1.2.4"), "1.2.4");
        assert_eq!(series_shown(&PatientTree::default(), "1.2.3"), "1.2.3");
    }

    #[test]
    fn a_row_reads_its_structure() {
        assert_eq!(
            row_text(&structure(Some("PTV"), Some("PTV"), 0)),
            ("PTV".into(), "PTV".into(), "34".into(), "3".into())
        );
        let unnamed = structure(None, None, 1);
        assert_eq!(
            row_text(&unnamed),
            ("—".into(), String::new(), "34".into(), "3".into())
        );
        assert_eq!(
            accessible_text(&structure(Some("ROI_01"), Some("ORGAN"), 0)),
            "ROI_01, ORGAN, 34 contours, 3 slices"
        );
        let mut one = unnamed;
        one.contours = 1;
        one.slices = 1;
        assert_eq!(accessible_text(&one), "—, 1 contour, 1 slice");
    }

    // @req-5.5 @unit: with no structure selected both buttons are
    // disabled; a structure with no ROI Contour item cannot be recoloured,
    // and the tooltip says why.
    #[test]
    fn the_footer_follows_the_selected_structure() {
        assert_eq!(
            footer(None),
            Footer {
                rename_enabled: false,
                color_enabled: false,
                color_tooltip: String::new(),
            }
        );
        let with_contour = structure(Some("PTV"), None, 0);
        assert!(has_contour_item(&with_contour));
        assert_eq!(
            footer(Some(&with_contour)),
            Footer {
                rename_enabled: true,
                color_enabled: true,
                color_tooltip: String::new(),
            }
        );
        let mut without = with_contour.clone();
        without.paths.truncate(1);
        assert!(!has_contour_item(&without));
        assert_eq!(
            footer(Some(&without)),
            Footer {
                rename_enabled: true,
                color_enabled: false,
                color_tooltip: "This structure has no contour item to hold a colour.".to_owned(),
            }
        );
    }

    #[test]
    fn the_selected_structure_follows_the_selection() {
        let set = StructureSet {
            structures: vec![
                structure(Some("PTV"), Some("PTV"), 0),
                structure(Some("CTV"), None, 1),
            ],
            referenced_series: None,
        };
        let tree = PatientTree::default();
        let mut state = StructureViewState::new();
        state.refresh(Some(&set), &tree, None);
        assert_eq!(state.selected(), None);
        assert!(!state.footer().rename_enabled);
        state.select(Some(&set.structures[1].paths[0]));
        let (index, structure) = state.selected().unwrap();
        assert_eq!((index, structure.name.as_deref()), (1, Some("CTV")));
        assert!(state.footer().rename_enabled);
        state.refresh(Some(&set), &tree, Some(&set.structures[0].paths[1]));
        assert_eq!(state.selected().map(|(index, _)| index), Some(0));
        state.select(None);
        assert_eq!(state.selected(), None);
        state.refresh(None, &tree, Some(&set.structures[0].paths[0]));
        assert_eq!(state.selected(), None);
    }

    #[test]
    fn the_state_lists_selects_and_clears() {
        let set = StructureSet {
            structures: vec![
                structure(Some("PTV"), Some("PTV"), 0),
                structure(Some("CTV"), None, 1),
            ],
            referenced_series: Some("1.2.3".to_owned()),
        };
        let tree = tree("1.2.3", "CT-Sim");
        let mut state = StructureViewState::new();
        let model = state.model();
        let second = set.structures[1].paths[1].clone();
        state.refresh(Some(&set), &tree, Some(&second));
        assert_eq!(state.subtitle(), "RTSTRUCT · 2 structures · on CT-Sim");
        assert_eq!(model.row_count(), 2);
        let first = model.row_data(0).unwrap();
        assert_eq!((first.name.as_str(), first.has_color), ("PTV", true));
        assert_eq!(first.color, Color::from_rgb_u8(255, 128, 0));
        assert!(!first.selected);
        let row = model.row_data(1).unwrap();
        assert!(!row.has_color && row.selected);
        assert_eq!(row.type_label, "");

        // The tag table selects inside the first structure's item.
        let inside = set.structures[0].paths[0]
            .element_at(2, 0x3006_0026)
            .unwrap();
        state.select(Some(&inside));
        let selected: Vec<bool> = model.iter().map(|row| row.selected).collect();
        assert_eq!(selected, [true, false]);
        state.select(Some(&NodePath::top(Part::Body, 0, 0x0008_0016)));
        assert!(model.iter().all(|row| !row.selected));
        state.select(None);
        assert!(model.iter().all(|row| !row.selected));

        assert_eq!(
            state.first_path(1),
            Some(set.structures[1].paths[0].clone())
        );
        assert_eq!(state.first_path(2), None);

        // A changed name shows in the same model.
        let mut renamed = set.clone();
        renamed.structures[0].name = Some("PTV_7000".to_owned());
        state.refresh(Some(&renamed), &tree, None);
        assert_eq!(model.row_data(0).unwrap().name, "PTV_7000");

        state.refresh(None, &tree, None);
        assert_eq!(model.row_count(), 0);
        assert_eq!(state.subtitle(), "");
        assert_eq!(state.first_path(0), None);
    }
}
