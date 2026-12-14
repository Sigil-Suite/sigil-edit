// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Layers panel's Structures section as state (requirement 11.6): for
//! the structure set shown on a series, whether each structure shows and
//! whether it is drawn as a line or filled, and whether overlays may be
//! drawn on the series at all.
//!
//! - Every structure shows, as a line, when a structure set is first
//!   shown. The choices are kept for the session, in memory only, while
//!   the same structure set is shown: across edits to it, such as a new
//!   colour, and across another series that shows it. A structure set put
//!   in its place starts afresh.
//! - Overlays are drawn only on a series that shares the structure set's
//!   Frame of Reference ([`frame_of_reference_matches`]); otherwise none
//!   is drawn and the section takes no clicks.
//! - [`StructureOverlays::drawn`] gives what to draw: each structure shown
//!   that has a colour and contours.
//!
//! Nothing here changes a file, and nothing is written anywhere.

use super::contours::{Contour, StructureContours};
use crate::FileId;
use crate::rt::same_number;

/// How a structure's contours are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawStyle {
    /// As lines, in its colour.
    #[default]
    Line,
    /// Filled, in its colour, see-through, with its lines.
    Fill,
}

impl DrawStyle {
    /// The word its row shows: *line* or *fill*.
    pub fn label(self) -> &'static str {
        match self {
            DrawStyle::Line => "line",
            DrawStyle::Fill => "fill",
        }
    }

    /// The other style.
    pub fn toggled(self) -> DrawStyle {
        match self {
            DrawStyle::Line => DrawStyle::Fill,
            DrawStyle::Fill => DrawStyle::Line,
        }
    }
}

/// One structure's row: its ROI Number, whether it shows and its style.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Layer {
    roi_number: String,
    visible: bool,
    style: DrawStyle,
}

/// One structure to draw: its ROI Number, its colour, its contours with
/// their Contour Sequence items, and its style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn<'a> {
    /// Its ROI Number.
    pub roi_number: &'a str,
    /// Its ROI Display Color.
    pub color: [u8; 3],
    /// Whether it is the patient's outline, drawn so that it never hides
    /// the anatomy ([`super::contours::is_external`]).
    pub external: bool,
    /// Its contours, in patient mm.
    pub contours: &'a [Contour],
    /// The Contour Sequence item of each of `contours`.
    pub items: &'a [usize],
    /// How it is drawn.
    pub style: DrawStyle,
}

/// The Structures section's state: see the module's description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureOverlays {
    /// The structure set shown, if any.
    set: Option<FileId>,
    /// One per structure, in its order.
    layers: Vec<Layer>,
    /// Whether overlays may be drawn on the series.
    enabled: bool,
}

impl StructureOverlays {
    /// No structure set shown.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows the structure set `set`, whose structures are `roi_numbers`
    /// in order, `enabled` when it may be drawn on the series. The same
    /// set keeps each structure's choices where its ROI Number is still
    /// there; a structure new to it, or another set, starts shown as a
    /// line.
    pub fn show(&mut self, set: FileId, roi_numbers: &[String], enabled: bool) {
        let old = if self.set == Some(set) {
            std::mem::take(&mut self.layers)
        } else {
            Vec::new()
        };
        self.layers = roi_numbers
            .iter()
            .map(|roi_number| {
                old.iter()
                    .find(|layer| same_number(&layer.roi_number, roi_number))
                    .map_or_else(
                        || Layer {
                            roi_number: roi_number.clone(),
                            visible: true,
                            style: DrawStyle::Line,
                        },
                        |layer| Layer {
                            roi_number: roi_number.clone(),
                            ..layer.clone()
                        },
                    )
            })
            .collect();
        self.set = Some(set);
        self.enabled = enabled;
    }

    /// Shows no structure set; the next one shown starts afresh.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The structure set shown, if any.
    pub fn set(&self) -> Option<FileId> {
        self.set
    }

    /// Whether overlays may be drawn on the series: its Frame of Reference
    /// is the structure set's.
    pub fn enabled(&self) -> bool {
        self.set.is_some() && self.enabled
    }

    /// How many structures it has.
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Whether structure `index` shows.
    pub fn visible(&self, index: usize) -> bool {
        self.layers.get(index).is_some_and(|layer| layer.visible)
    }

    /// Structure `index`'s style.
    pub fn style(&self, index: usize) -> DrawStyle {
        self.layers
            .get(index)
            .map_or(DrawStyle::Line, |layer| layer.style)
    }

    /// Shows structure `index` if hidden, else hides it. Gives whether it
    /// changed: never while overlays are not enabled.
    pub fn toggle_visible(&mut self, index: usize) -> bool {
        let enabled = self.enabled();
        match self.layers.get_mut(index) {
            Some(layer) if enabled => {
                layer.visible = !layer.visible;
                true
            }
            _ => false,
        }
    }

    /// Shows every structure when `visible`, else hides every one: *Show
    /// all* and *Hide all*. Gives whether any changed: never while overlays
    /// are not enabled.
    pub fn set_visible_all(&mut self, visible: bool) -> bool {
        let rows: Vec<usize> = (0..self.layers.len()).collect();
        self.set_visible(&rows, visible)
    }

    /// Shows structures `rows` when `visible`, else hides them; a row past
    /// the list is passed over. Gives whether any changed: never while
    /// overlays are not enabled.
    pub fn set_visible(&mut self, rows: &[usize], visible: bool) -> bool {
        if !self.enabled() {
            return false;
        }
        let mut changed = false;
        for row in rows {
            if let Some(layer) = self.layers.get_mut(*row)
                && layer.visible != visible
            {
                layer.visible = visible;
                changed = true;
            }
        }
        changed
    }

    /// Toggles structures `rows` together: shows them all when any is
    /// hidden, else hides them all. Gives whether any changed: never while
    /// overlays are not enabled.
    pub fn toggle_visible_together(&mut self, rows: &[usize]) -> bool {
        let any_hidden = rows
            .iter()
            .any(|row| *row < self.layers.len() && !self.visible(*row));
        self.set_visible(rows, any_hidden)
    }

    /// How many structures show.
    pub fn visible_count(&self) -> usize {
        self.layers.iter().filter(|layer| layer.visible).count()
    }

    /// Switches structure `index` between line and fill. Gives whether it
    /// changed: never while overlays are not enabled.
    pub fn toggle_style(&mut self, index: usize) -> bool {
        let enabled = self.enabled();
        match self.layers.get_mut(index) {
            Some(layer) if enabled => {
                layer.style = layer.style.toggled();
                true
            }
            _ => false,
        }
    }

    /// What to draw of `structures`, the structure set's as it is now, in
    /// its order: each structure shown with a colour and contours. Nothing
    /// while overlays are not enabled.
    pub fn drawn<'a>(&self, structures: &'a [StructureContours]) -> Vec<Drawn<'a>> {
        if !self.enabled() {
            return Vec::new();
        }
        structures
            .iter()
            .zip(&self.layers)
            .filter(|(structure, layer)| {
                layer.visible
                    && !structure.contours.is_empty()
                    && same_number(&structure.roi_number, &layer.roi_number)
            })
            .filter_map(|(structure, layer)| {
                Some(Drawn {
                    roi_number: &structure.roi_number,
                    color: structure.color?,
                    external: structure.external,
                    contours: &structure.contours,
                    items: &structure.items,
                    style: layer.style,
                })
            })
            .collect()
    }
}

/// Whether a series of Frame of Reference UID `series` and a structure set
/// of `set` share one, so the set may be drawn on the series. A UID that
/// is missing or empty on either side shares none.
pub fn frame_of_reference_matches(series: Option<&str>, set: Option<&str>) -> bool {
    match (series.map(str::trim), set.map(str::trim)) {
        (Some(a), Some(b)) => !a.is_empty() && a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn square() -> Contour {
        Contour {
            points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            closed: true,
        }
    }

    fn structure(roi_number: &str, color: Option<[u8; 3]>, contours: usize) -> StructureContours {
        StructureContours {
            roi_number: roi_number.to_owned(),
            name: None,
            color,
            external: false,
            contours: vec![square(); contours],
            items: (0..contours).collect(),
        }
    }

    #[test]
    fn every_structure_starts_shown_as_a_line() {
        let mut overlays = StructureOverlays::new();
        assert!(!overlays.enabled());
        overlays.show(FileId(1), &numbers(&["1", "2"]), true);
        assert!(overlays.enabled());
        assert_eq!(overlays.len(), 2);
        assert!(overlays.visible(0) && overlays.visible(1));
        assert_eq!(overlays.style(0), DrawStyle::Line);
        assert_eq!(overlays.style(1).label(), "line");
        assert!(!overlays.visible(2), "no such row");
    }

    #[test]
    fn show_hide_and_style_toggle() {
        let mut overlays = StructureOverlays::new();
        overlays.show(FileId(1), &numbers(&["1", "2"]), true);
        assert!(overlays.toggle_visible(1));
        assert!(!overlays.visible(1));
        assert!(overlays.visible(0), "only its own row");
        assert!(overlays.toggle_visible(1));
        assert!(overlays.visible(1));
        assert!(overlays.toggle_style(0));
        assert_eq!(overlays.style(0), DrawStyle::Fill);
        assert_eq!(overlays.style(0).label(), "fill");
        assert_eq!(overlays.style(1), DrawStyle::Line);
        assert!(overlays.toggle_style(0));
        assert_eq!(overlays.style(0), DrawStyle::Line);
        assert!(!overlays.toggle_visible(5));
        assert!(!overlays.toggle_style(5));
    }

    #[test]
    fn show_all_hide_all_and_several_rows_at_once() {
        let mut overlays = StructureOverlays::new();
        overlays.show(FileId(1), &numbers(&["1", "2", "3", "4"]), true);
        assert_eq!(overlays.visible_count(), 4);
        assert!(!overlays.set_visible_all(true), "all shown already");
        assert!(overlays.set_visible_all(false));
        assert_eq!(overlays.visible_count(), 0);
        assert!(!overlays.set_visible_all(false));
        // Several rows, a row past the list passed over.
        assert!(overlays.set_visible(&[1, 3, 9], true));
        assert!(!overlays.visible(0) && overlays.visible(1));
        assert!(!overlays.visible(2) && overlays.visible(3));
        assert!(!overlays.set_visible(&[1, 3], true), "nothing changed");
        assert!(!overlays.set_visible(&[], false));
        // Together: one hidden among them shows them all; all shown hides
        // them all.
        assert!(overlays.toggle_visible_together(&[0, 1]));
        assert!(overlays.visible(0) && overlays.visible(1));
        assert!(overlays.toggle_visible_together(&[0, 1]));
        assert!(!overlays.visible(0) && !overlays.visible(1));
        assert!(overlays.visible(3), "the others kept");
        // The style is left as it was.
        overlays.toggle_style(2);
        overlays.set_visible_all(true);
        assert_eq!(overlays.style(2), DrawStyle::Fill);
    }

    #[test]
    fn bulk_changes_take_no_clicks_on_another_frame_of_reference() {
        let mut overlays = StructureOverlays::new();
        assert!(!overlays.set_visible_all(false), "no structure set");
        overlays.show(FileId(1), &numbers(&["1", "2"]), false);
        assert!(!overlays.set_visible_all(false));
        assert!(!overlays.set_visible(&[0], false));
        assert!(!overlays.toggle_visible_together(&[0, 1]));
        assert_eq!(overlays.visible_count(), 2, "still ticked");
    }

    #[test]
    fn only_shown_structures_with_a_colour_and_contours_are_drawn() {
        let mut overlays = StructureOverlays::new();
        let structures = [
            structure("1", Some([255, 0, 0]), 2),
            structure("2", None, 1),
            structure("3", Some([0, 0, 255]), 0),
            structure("4", Some([0, 255, 0]), 1),
        ];
        overlays.show(FileId(1), &numbers(&["1", "2", "3", "4"]), true);
        overlays.toggle_style(3);
        let drawn = overlays.drawn(&structures);
        assert_eq!(drawn.len(), 2);
        assert_eq!(drawn[0].roi_number, "1");
        assert_eq!(drawn[0].color, [255, 0, 0]);
        assert_eq!(drawn[0].contours.len(), 2);
        assert_eq!(drawn[0].items, [0, 1]);
        assert_eq!(drawn[0].style, DrawStyle::Line);
        assert_eq!(drawn[1].color, [0, 255, 0]);
        assert_eq!(drawn[1].style, DrawStyle::Fill);
        // Hidden: not drawn.
        overlays.toggle_visible(0);
        let colours: Vec<[u8; 3]> = overlays
            .drawn(&structures)
            .iter()
            .map(|d| d.color)
            .collect();
        assert_eq!(colours, [[0, 255, 0]]);
    }

    #[test]
    fn a_different_frame_of_reference_draws_nothing_and_takes_no_clicks() {
        let mut overlays = StructureOverlays::new();
        let structures = [structure("1", Some([255, 0, 0]), 1)];
        overlays.show(FileId(1), &numbers(&["1"]), false);
        assert!(!overlays.enabled());
        assert!(overlays.drawn(&structures).is_empty());
        assert!(!overlays.toggle_visible(0));
        assert!(!overlays.toggle_style(0));
        assert!(overlays.visible(0), "its row still shows it ticked");
        // Shown again on a matching series, it draws.
        overlays.show(FileId(1), &numbers(&["1"]), true);
        assert_eq!(overlays.drawn(&structures).len(), 1);
    }

    #[test]
    fn choices_survive_an_edit_and_reset_for_another_structure_set() {
        let mut overlays = StructureOverlays::new();
        overlays.show(FileId(1), &numbers(&["1", "2"]), true);
        overlays.toggle_visible(0);
        overlays.toggle_style(1);
        // The same set again after an edit (a new colour), its numbers
        // written another way: kept.
        overlays.show(FileId(1), &numbers(&["01", "2"]), true);
        assert!(!overlays.visible(0));
        assert_eq!(overlays.style(1), DrawStyle::Fill);
        let recoloured = [
            structure("1", Some([1, 2, 3]), 1),
            structure("2", Some([4, 5, 6]), 1),
        ];
        let drawn = overlays.drawn(&recoloured);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].color, [4, 5, 6]);
        // A structure removed and one added: the new one starts afresh.
        overlays.show(FileId(1), &numbers(&["2", "7"]), true);
        assert_eq!(overlays.style(0), DrawStyle::Fill);
        assert!(overlays.visible(1));
        assert_eq!(overlays.style(1), DrawStyle::Line);
        // Another structure set: all afresh.
        overlays.show(FileId(2), &numbers(&["2", "7"]), true);
        assert_eq!(overlays.set(), Some(FileId(2)));
        assert_eq!(overlays.style(0), DrawStyle::Line);
        overlays.clear();
        assert_eq!(overlays.set(), None);
        assert!(overlays.is_empty());
        assert!(!overlays.enabled());
    }

    #[test]
    fn frames_of_reference_match_only_when_both_are_there_and_equal() {
        assert!(frame_of_reference_matches(Some("1.2.3"), Some("1.2.3")));
        assert!(frame_of_reference_matches(Some("1.2.3"), Some(" 1.2.3 ")));
        assert!(!frame_of_reference_matches(Some("1.2.3"), Some("1.2.4")));
        assert!(!frame_of_reference_matches(None, Some("1.2.3")));
        assert!(!frame_of_reference_matches(Some("1.2.3"), None));
        assert!(!frame_of_reference_matches(Some(""), Some("")));
        assert!(!frame_of_reference_matches(None, None));
    }
}
