// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The workspace window's layout rules (1.13): panel widths, resizing,
//! fitting the three panels to the window, and when the tag header moves its
//! optional controls into the » overflow menu.
//!
//! The rules are pure functions of plain numbers, in logical pixels, so they
//! can be unit tested without a window. The Slint UI calls them through the
//! `LayoutRules` global, which `build_window` connects to this module.

use crate::columns::ColumnWidths;

/// The smallest window width (Minimum window page).
pub const MIN_WINDOW_WIDTH: f32 = 1024.0;
/// The smallest window height (Minimum window page).
pub const MIN_WINDOW_HEIGHT: f32 = 700.0;
/// The width of a collapsed side panel's rail.
pub const RAIL_WIDTH: f32 = 36.0;
/// The width of the splitter between a side panel and the tag panel.
pub const SPLITTER_WIDTH: f32 = 4.0;
/// Both splitters, which stay in place when a side panel is collapsed.
pub const SPLITTERS_WIDTH: f32 = 2.0 * SPLITTER_WIDTH;
/// The narrowest the tag panel may become.
pub const MIN_TAG_PANEL_WIDTH: f32 = 360.0;
/// The patient panel's width on the Workspace board.
pub const DEFAULT_PATIENT_WIDTH: f32 = 268.0;
/// The inspector's width on the Workspace board.
pub const DEFAULT_INSPECTOR_WIDTH: f32 = 340.0;
/// The narrowest the open patient panel may be dragged. Not defined by the
/// design; chosen so the tree's labels stay readable.
pub const MIN_PATIENT_WIDTH: f32 = 200.0;
/// The narrowest the open inspector may be dragged. Not defined by the
/// design; chosen so the Plan view's three field columns still fit.
pub const MIN_INSPECTOR_WIDTH: f32 = 260.0;
/// At this tag-header width or less, the optional header controls move into
/// the » overflow menu.
pub const HEADER_OVERFLOW_WIDTH: f32 = 760.0;
/// The height of the view tab row under the menu bar, which every view
/// shares: the view tabs, the *Search tags* field and the moon/sun switch
/// (`ui/view-tab-row.slint`). One row since bug 1035, which merged the
/// 32 px top row and the 48 px view row.
pub const TAB_ROW_HEIGHT: f32 = 40.0;
/// At this window width or less the inspector is drawn as its rail, open
/// or not (Minimum window page): at the minimum window the right-hand
/// panel folds. The user's choice is kept, so a wider window brings the
/// open inspector back. Its rail's expand button still opens it, for the
/// session only ([`fit_with_fold`]).
pub const INSPECTOR_FOLD_WIDTH: f32 = MIN_WINDOW_WIDTH;

/// One of the two side panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The patient panel, on the left.
    Patient,
    /// The inspector, on the right.
    Inspector,
}

impl Side {
    /// The narrowest this panel may be while open.
    pub fn min_width(self) -> f32 {
        match self {
            Side::Patient => MIN_PATIENT_WIDTH,
            Side::Inspector => MIN_INSPECTOR_WIDTH,
        }
    }

    /// The panel's width on the Workspace board.
    pub fn default_width(self) -> f32 {
        match self {
            Side::Patient => DEFAULT_PATIENT_WIDTH,
            Side::Inspector => DEFAULT_INSPECTOR_WIDTH,
        }
    }
}

/// The side panels' sizes, and the tag table's column widths, as the user
/// left them. The preferred widths are kept while a panel is collapsed or
/// squeezed by a narrow window, so the panel returns to them when there is
/// room again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelPrefs {
    /// The patient panel's preferred width when open.
    pub patient_width: f32,
    /// Whether the patient panel is collapsed to its rail.
    pub patient_collapsed: bool,
    /// The inspector's preferred width when open.
    pub inspector_width: f32,
    /// Whether the inspector is collapsed to its rail.
    pub inspector_collapsed: bool,
    /// The tag table's preferred column widths ([`crate::columns`]), which
    /// [`fit`] does not use.
    pub columns: ColumnWidths,
}

impl Default for PanelPrefs {
    fn default() -> Self {
        Self {
            patient_width: DEFAULT_PATIENT_WIDTH,
            patient_collapsed: false,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            inspector_collapsed: false,
            columns: ColumnWidths::default(),
        }
    }
}

/// The widths the three panels are drawn at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelWidths {
    /// The patient panel, or its rail.
    pub patient: f32,
    /// The tag panel.
    pub tag: f32,
    /// The inspector, or its rail.
    pub inspector: f32,
}

/// The new width of the `side` panel after its splitter is dragged by `dx`
/// pixels from `start_width`. The patient panel grows as the splitter moves
/// right (positive `dx`), the inspector as it moves left.
///
/// The result is at least the panel's minimum width, and otherwise no wider
/// than leaves the tag panel its minimum width beside the splitters and the
/// other side panel, which is `other_panel_width` wide as drawn.
pub fn drag_width(
    side: Side,
    start_width: f32,
    dx: f32,
    window_width: f32,
    other_panel_width: f32,
) -> f32 {
    let wanted = match side {
        Side::Patient => start_width + dx,
        Side::Inspector => start_width - dx,
    };
    let max = window_width - SPLITTERS_WIDTH - MIN_TAG_PANEL_WIDTH - other_panel_width;
    wanted.min(max).max(side.min_width())
}

/// The widths to draw the panels at in a window `window_width` wide.
///
/// A collapsed panel is drawn as its rail, and so is the inspector in a
/// window [`INSPECTOR_FOLD_WIDTH`] wide or less ([`inspector_folded`]). An
/// open panel is drawn at its
/// preferred width, at least its minimum. When that leaves the tag panel less
/// than its minimum, the inspector gives way first and then the patient
/// panel, each down to its own minimum. `prefs` is not changed, so a wider
/// window brings the preferred widths back.
///
/// The three widths and the splitters add up to the window width, so the
/// panels always fit side by side in one row.
pub fn fit(window_width: f32, prefs: &PanelPrefs) -> PanelWidths {
    fit_with_fold(window_width, prefs, inspector_folded(window_width))
}

/// [`fit`], with whether the inspector is folded given by the caller rather
/// than by the window width: the window passes `false` at the minimum
/// width once the user opened the folded inspector from its rail, a choice
/// that lasts only while the window stays that narrow and is never saved.
pub fn fit_with_fold(window_width: f32, prefs: &PanelPrefs, fold_inspector: bool) -> PanelWidths {
    let open_width = |side: Side, width: f32| {
        if width.is_finite() {
            width.max(side.min_width())
        } else {
            side.default_width()
        }
    };
    let mut patient = if prefs.patient_collapsed {
        RAIL_WIDTH
    } else {
        open_width(Side::Patient, prefs.patient_width)
    };
    let inspector_rail = prefs.inspector_collapsed || fold_inspector;
    let mut inspector = if inspector_rail {
        RAIL_WIDTH
    } else {
        open_width(Side::Inspector, prefs.inspector_width)
    };

    let mut shortfall =
        MIN_TAG_PANEL_WIDTH - (window_width - SPLITTERS_WIDTH - patient - inspector);
    if shortfall > 0.0 && !inspector_rail {
        let give = shortfall.min(inspector - MIN_INSPECTOR_WIDTH).max(0.0);
        inspector -= give;
        shortfall -= give;
    }
    if shortfall > 0.0 && !prefs.patient_collapsed {
        let give = shortfall.min(patient - MIN_PATIENT_WIDTH).max(0.0);
        patient -= give;
    }

    let tag = (window_width - SPLITTERS_WIDTH - patient - inspector).max(0.0);
    PanelWidths {
        patient,
        tag,
        inspector,
    }
}

/// Whether the inspector folds to its rail in a window `window_width` wide,
/// whether or not the user collapsed it: at [`INSPECTOR_FOLD_WIDTH`] or
/// less.
pub fn inspector_folded(window_width: f32) -> bool {
    window_width <= INSPECTOR_FOLD_WIDTH
}

/// Whether a tag header `header_width` wide moves its optional controls into
/// the » overflow menu: at 760 px or less, as on the Workspace page.
pub fn header_overflows(header_width: f32) -> bool {
    header_width <= HEADER_OVERFLOW_WIDTH
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(
        patient: f32,
        patient_collapsed: bool,
        inspector: f32,
        inspector_collapsed: bool,
    ) -> PanelPrefs {
        PanelPrefs {
            patient_width: patient,
            patient_collapsed,
            inspector_width: inspector,
            inspector_collapsed,
            columns: ColumnWidths::default(),
        }
    }

    // At the minimum window the open inspector folds to its rail (bug
    // 1035): 1024 − 8 − 268 − 36 leaves 712 for tags.
    #[test]
    fn minimum_window_folds_the_open_inspector_and_leaves_712_for_tags() {
        let widths = fit(MIN_WINDOW_WIDTH, &PanelPrefs::default());
        assert_eq!(widths.patient, 268.0);
        assert_eq!(widths.inspector, RAIL_WIDTH);
        assert_eq!(widths.tag, 712.0);
        assert!(inspector_folded(MIN_WINDOW_WIDTH));
    }

    // One pixel wider, the open inspector is back at its preferred width:
    // folding never changed the preference.
    #[test]
    fn a_wider_window_brings_the_open_inspector_back() {
        let prefs = PanelPrefs::default();
        let widths = fit(MIN_WINDOW_WIDTH + 1.0, &prefs);
        assert!(!inspector_folded(MIN_WINDOW_WIDTH + 1.0));
        assert_eq!(widths.inspector, DEFAULT_INSPECTOR_WIDTH);
        assert_eq!(widths.tag, 1025.0 - 8.0 - 268.0 - 340.0);
        let widths = fit(1100.0, &prefs);
        assert_eq!(widths.inspector, DEFAULT_INSPECTOR_WIDTH);
        assert_eq!(prefs, PanelPrefs::default());
    }

    // Opened from its rail at the minimum window, the inspector is back at
    // its preferred width, as before the fold: 1024 − 8 − 268 − 340 leaves
    // 408 for tags.
    #[test]
    fn an_unfolded_inspector_at_the_minimum_window_leaves_408_for_tags() {
        let widths = fit_with_fold(MIN_WINDOW_WIDTH, &PanelPrefs::default(), false);
        assert_eq!(widths.patient, 268.0);
        assert_eq!(widths.inspector, DEFAULT_INSPECTOR_WIDTH);
        assert_eq!(widths.tag, 408.0);
        // A collapsed inspector stays a rail, folded or not.
        let widths = fit_with_fold(MIN_WINDOW_WIDTH, &prefs(268.0, false, 340.0, true), false);
        assert_eq!(widths.inspector, RAIL_WIDTH);
    }

    #[test]
    fn minimum_window_with_inspector_collapsed_leaves_712_for_tags() {
        let widths = fit(MIN_WINDOW_WIDTH, &prefs(268.0, false, 340.0, true));
        assert_eq!(widths.inspector, RAIL_WIDTH);
        assert_eq!(widths.tag, 712.0);
    }

    #[test]
    fn header_overflows_at_760_or_less() {
        // With both panels at their board widths, a 1376 px window gives a
        // 760 px tag header, and 1377 px gives 761 px.
        let at_1376 = fit(1376.0, &PanelPrefs::default());
        assert_eq!(at_1376.tag, 760.0);
        assert!(header_overflows(at_1376.tag));

        let at_1377 = fit(1377.0, &PanelPrefs::default());
        assert_eq!(at_1377.tag, 761.0);
        assert!(!header_overflows(at_1377.tag));
    }

    #[test]
    fn minimum_window_header_overflows_even_with_inspector_collapsed() {
        let widths = fit(MIN_WINDOW_WIDTH, &prefs(268.0, false, 340.0, true));
        assert!(header_overflows(widths.tag));
    }

    #[test]
    fn patient_panel_grows_when_dragged_right() {
        assert_eq!(drag_width(Side::Patient, 268.0, 20.0, 1440.0, 340.0), 288.0);
        assert_eq!(
            drag_width(Side::Patient, 268.0, -20.0, 1440.0, 340.0),
            248.0
        );
    }

    #[test]
    fn inspector_grows_when_dragged_left() {
        assert_eq!(
            drag_width(Side::Inspector, 340.0, -30.0, 1440.0, 268.0),
            370.0
        );
        assert_eq!(
            drag_width(Side::Inspector, 340.0, 30.0, 1440.0, 268.0),
            310.0
        );
    }

    #[test]
    fn drag_stops_at_the_panel_minimum() {
        assert_eq!(
            drag_width(Side::Patient, 268.0, -500.0, 1440.0, 340.0),
            MIN_PATIENT_WIDTH
        );
        assert_eq!(
            drag_width(Side::Inspector, 340.0, 500.0, 1440.0, 268.0),
            MIN_INSPECTOR_WIDTH
        );
    }

    #[test]
    fn drag_stops_where_the_tag_panel_reaches_its_minimum() {
        // 1440 − 8 − 360 − 340 = 732.
        assert_eq!(
            drag_width(Side::Patient, 268.0, 2000.0, 1440.0, 340.0),
            732.0
        );
        // With the patient panel collapsed: 1440 − 8 − 360 − 36 = 1036.
        assert_eq!(
            drag_width(Side::Inspector, 340.0, -2000.0, 1440.0, RAIL_WIDTH),
            1036.0
        );
    }

    #[test]
    fn panel_minimum_wins_when_the_window_has_no_room() {
        // A window narrower than the minimum, as only a test can make it.
        assert_eq!(
            drag_width(Side::Patient, 268.0, 100.0, 600.0, 340.0),
            MIN_PATIENT_WIDTH
        );
    }

    #[test]
    fn fit_shrinks_the_inspector_before_the_patient_panel() {
        // 1100 − 8 − 360 = 732 for the side panels; 300 + 500 is 68 too much.
        let widths = fit(1100.0, &prefs(300.0, false, 500.0, false));
        assert_eq!(widths.patient, 300.0);
        assert_eq!(widths.inspector, 432.0);
        assert_eq!(widths.tag, MIN_TAG_PANEL_WIDTH);
    }

    #[test]
    fn fit_shrinks_the_patient_panel_once_the_inspector_is_at_its_minimum() {
        let widths = fit(1100.0, &prefs(600.0, false, 600.0, false));
        assert_eq!(widths.inspector, MIN_INSPECTOR_WIDTH);
        assert_eq!(widths.patient, 1100.0 - 8.0 - 360.0 - MIN_INSPECTOR_WIDTH);
        assert_eq!(widths.tag, MIN_TAG_PANEL_WIDTH);
    }

    // Folded at the minimum window, the inspector leaves the patient panel
    // its whole preferred width where it can.
    #[test]
    fn at_the_minimum_window_only_the_patient_panel_gives_way() {
        let widths = fit(MIN_WINDOW_WIDTH, &prefs(700.0, false, 600.0, false));
        assert_eq!(widths.inspector, RAIL_WIDTH);
        assert_eq!(widths.patient, 1024.0 - 8.0 - 360.0 - RAIL_WIDTH);
        assert_eq!(widths.tag, MIN_TAG_PANEL_WIDTH);
    }

    #[test]
    fn fit_keeps_the_preferred_widths_when_there_is_room() {
        let widths = fit(2000.0, &prefs(400.0, false, 400.0, false));
        assert_eq!(widths.patient, 400.0);
        assert_eq!(widths.inspector, 400.0);
        assert_eq!(widths.tag, 2000.0 - 8.0 - 800.0);
    }

    #[test]
    fn fit_raises_widths_below_the_minimum() {
        let widths = fit(1440.0, &prefs(10.0, false, 10.0, false));
        assert_eq!(widths.patient, MIN_PATIENT_WIDTH);
        assert_eq!(widths.inspector, MIN_INSPECTOR_WIDTH);
    }

    #[test]
    fn fit_draws_collapsed_panels_as_rails() {
        let widths = fit(1440.0, &prefs(268.0, true, 340.0, true));
        assert_eq!(widths.patient, RAIL_WIDTH);
        assert_eq!(widths.inspector, RAIL_WIDTH);
        assert_eq!(widths.tag, 1440.0 - 8.0 - 72.0);
    }

    #[test]
    fn fit_replaces_widths_that_are_not_numbers() {
        let widths = fit(1440.0, &prefs(f32::NAN, false, f32::INFINITY, false));
        assert_eq!(widths.patient, DEFAULT_PATIENT_WIDTH);
        assert_eq!(widths.inspector, DEFAULT_INSPECTOR_WIDTH);
    }

    /// The property behind "panels never wrap" (1.13): at every window width
    /// from the minimum up, whatever the user did to the side panels, the
    /// three panels and the splitters fill the window exactly, with room for
    /// the tag panel's minimum.
    #[test]
    fn panels_always_fill_the_window_in_one_row() {
        let stored = [0.0, 36.0, 200.0, 268.0, 340.0, 500.0, 900.0, 5000.0];
        for window in (MIN_WINDOW_WIDTH as u32)..=2560 {
            let window = window as f32;
            for &patient_width in &stored {
                for &inspector_width in &stored {
                    for patient_collapsed in [false, true] {
                        for inspector_collapsed in [false, true] {
                            let p = prefs(
                                patient_width,
                                patient_collapsed,
                                inspector_width,
                                inspector_collapsed,
                            );
                            let w = fit(window, &p);
                            assert_eq!(
                                w.patient + SPLITTERS_WIDTH + w.tag + w.inspector,
                                window,
                                "{p:?} at {window}"
                            );
                            assert!(w.patient >= 0.0 && w.inspector >= 0.0, "{p:?} at {window}");
                            assert!(w.tag >= MIN_TAG_PANEL_WIDTH, "{p:?} at {window}");
                            if window <= INSPECTOR_FOLD_WIDTH {
                                assert_eq!(w.inspector, RAIL_WIDTH, "{p:?} at {window}");
                            }
                        }
                    }
                }
            }
        }
    }
}
