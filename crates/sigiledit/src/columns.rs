// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tag table's column widths (Workspace page, Tag table): the widths the
//! user prefers, fitting them to the table, and dragging the borders between
//! the headings.
//!
//! *Tag · Name*, VR, VM and Length each have a width; Value takes what is
//! left. *Tag · Name*'s width is a top-level row's: an indented row's indent
//! comes out of it, so every row's later columns start at the same x. The
//! rules are pure functions of plain numbers, in logical pixels, like
//! [`crate::layout`]'s, and the Slint UI calls them through the `LayoutRules`
//! global. The smallest widths depend on the fonts, so the UI measures them
//! and passes them in.

/// *Tag · Name*'s default width: a fixed width, not a share of the table,
/// so a name shows beside its tag at the minimum window. It holds, at the
/// deepest common indent (an item's element, 2 × 18 px), the tag in 12 px
/// IBM Plex Mono (80 px measured), the 6 px spacing and 90 px left for a
/// short name such as "Patient's Name" in 12 px IBM Plex Sans.
pub const DEFAULT_NAME_WIDTH: f32 = 212.0;
/// VR's default width.
pub const DEFAULT_VR_WIDTH: f32 = 44.0;
/// VM's default width.
pub const DEFAULT_VM_WIDTH: f32 = 44.0;
/// Length's default width.
pub const DEFAULT_LENGTH_WIDTH: f32 = 72.0;
/// The narrowest Value may become, in fitting or in a drag.
pub const MIN_VALUE_WIDTH: f32 = 40.0;

/// A column with a border the user can drag: every column but Value, which
/// takes what is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// *Tag · Name* (or *Tag · Keyword*).
    Name,
    /// VR.
    Vr,
    /// VM.
    Vm,
    /// Length.
    Length,
}

impl Column {
    /// Every column with a border, left to right.
    pub const ALL: [Column; 4] = [Column::Name, Column::Vr, Column::Vm, Column::Length];
}

/// The widths of the four columns before Value: the user's preferred
/// widths, the smallest widths, or the widths drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnWidths {
    /// *Tag · Name* in a top-level row.
    pub name: f32,
    /// VR.
    pub vr: f32,
    /// VM.
    pub vm: f32,
    /// Length.
    pub length: f32,
}

impl Default for ColumnWidths {
    /// The default widths.
    fn default() -> Self {
        Self {
            name: DEFAULT_NAME_WIDTH,
            vr: DEFAULT_VR_WIDTH,
            vm: DEFAULT_VM_WIDTH,
            length: DEFAULT_LENGTH_WIDTH,
        }
    }
}

impl ColumnWidths {
    /// The width of `column`.
    pub fn get(&self, column: Column) -> f32 {
        match column {
            Column::Name => self.name,
            Column::Vr => self.vr,
            Column::Vm => self.vm,
            Column::Length => self.length,
        }
    }

    /// Sets the width of `column` to `width`.
    pub fn set(&mut self, column: Column, width: f32) {
        match column {
            Column::Name => self.name = width,
            Column::Vr => self.vr = width,
            Column::Vm => self.vm = width,
            Column::Length => self.length = width,
        }
    }

    /// The four widths added up.
    pub fn total(&self) -> f32 {
        self.name + self.vr + self.vm + self.length
    }

    /// These widths with any that is not a number, or is zero or less,
    /// replaced by its default. The smallest widths are not applied here,
    /// as they depend on the fonts: [`fit`] applies them.
    pub fn corrected(self) -> Self {
        let defaults = Self::default();
        let mut widths = self;
        for column in Column::ALL {
            let width = self.get(column);
            if !(width.is_finite() && width > 0.0) {
                widths.set(column, defaults.get(column));
            }
        }
        widths
    }
}

/// A smallest width as given, or zero when it is not a number.
fn min_of(mins: &ColumnWidths, column: Column) -> f32 {
    let min = mins.get(column);
    if min.is_finite() { min.max(0.0) } else { 0.0 }
}

/// The widths to draw the columns at, in a table that leaves `available`
/// pixels to the five columns (its width less the padding, the caret and
/// the gaps).
///
/// Each column is drawn at its preferred width from `prefs`, or its default
/// when that is not a number or is zero or less, and at least its smallest
/// width from `mins`. When that leaves Value less than [`MIN_VALUE_WIDTH`],
/// *Tag · Name* gives up the shortfall, down to its smallest width: Value
/// gives way first, then *Tag · Name*. VR, VM and Length keep their widths.
/// `prefs` is not changed, so a wider table brings the preferred widths
/// back.
pub fn fit(available: f32, prefs: &ColumnWidths, mins: &ColumnWidths) -> ColumnWidths {
    let prefs = prefs.corrected();
    let mut widths = prefs;
    for column in Column::ALL {
        widths.set(column, prefs.get(column).max(min_of(mins, column)));
    }
    let shortfall = MIN_VALUE_WIDTH - (available - widths.total());
    if shortfall > 0.0 {
        widths.name = (widths.name - shortfall).max(min_of(mins, Column::Name));
    }
    widths
}

/// The new width of `column` after its border is dragged by `dx` pixels,
/// from its width as drawn in `fitted`. Dragging right widens it.
///
/// The result is no wider than leaves Value [`MIN_VALUE_WIDTH`] beside the
/// other columns as drawn, in a table that leaves `available` pixels to
/// the five columns, and at least the column's smallest width from `mins`.
pub fn drag(
    column: Column,
    fitted: &ColumnWidths,
    dx: f32,
    available: f32,
    mins: &ColumnWidths,
) -> f32 {
    let wanted = fitted.get(column) + dx;
    let others = fitted.total() - fitted.get(column);
    let max = available - others - MIN_VALUE_WIDTH;
    wanted.min(max).max(min_of(mins, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest widths the bundled fonts give: a tag at depth 0 and its
    /// spacing (wider than either *Tag · Name* heading), and the headings.
    const MINS: ColumnWidths = ColumnWidths {
        name: 92.0,
        vr: 15.0,
        vm: 16.0,
        length: 42.0,
    };

    fn widths(name: f32, vr: f32, vm: f32, length: f32) -> ColumnWidths {
        ColumnWidths {
            name,
            vr,
            vm,
            length,
        }
    }

    /// The width Value takes in a table leaving `available`.
    fn value(available: f32, fitted: &ColumnWidths) -> f32 {
        available - fitted.total()
    }

    #[test]
    fn the_defaults() {
        assert_eq!(
            ColumnWidths::default(),
            widths(DEFAULT_NAME_WIDTH, 44.0, 44.0, 72.0)
        );
        assert_eq!(DEFAULT_NAME_WIDTH, 212.0);
        assert_eq!(MIN_VALUE_WIDTH, 40.0);
    }

    #[test]
    fn at_the_minimum_window_value_gives_way_to_its_minimum_and_name_shows() {
        // A 408 px tag panel, about the narrowest with both side panels
        // open (409 px at 1025 × 700; at 1024 the inspector folds to its
        // rail), less the 22 px start, the 8 px right padding and four
        // 8 px gaps.
        let available = 408.0 - 22.0 - 8.0 - 32.0;
        assert_eq!(available, 346.0);
        let fitted = fit(available, &ColumnWidths::default(), &MINS);
        assert_eq!(fitted, widths(146.0, 44.0, 44.0, 72.0));
        assert_eq!(value(available, &fitted), MIN_VALUE_WIDTH);
    }

    #[test]
    fn fit_keeps_the_preferred_widths_when_there_is_room() {
        let prefs = widths(300.0, 60.0, 50.0, 90.0);
        let fitted = fit(1200.0, &prefs, &MINS);
        assert_eq!(fitted, prefs);
        assert_eq!(value(1200.0, &fitted), 700.0);
    }

    #[test]
    fn value_gives_way_before_name_and_neither_below_its_minimum() {
        let prefs = ColumnWidths::default();
        // Room for everything and 60 px of Value: only Value gives way.
        let fitted = fit(372.0 + 60.0, &prefs, &MINS);
        assert_eq!(fitted, prefs);
        assert_eq!(value(432.0, &fitted), 60.0);

        // 20 px less than Value's minimum: *Tag · Name* gives it up.
        let fitted = fit(372.0 + 20.0, &prefs, &MINS);
        assert_eq!(fitted.name, 192.0);
        assert_eq!(value(392.0, &fitted), MIN_VALUE_WIDTH);

        // Far too narrow: *Tag · Name* stops at its minimum, and VR, VM and
        // Length keep their widths.
        let fitted = fit(100.0, &prefs, &MINS);
        assert_eq!(fitted, widths(MINS.name, 44.0, 44.0, 72.0));
    }

    #[test]
    fn fit_raises_widths_below_their_minimum() {
        let fitted = fit(1200.0, &widths(10.0, 1.0, 2.0, 3.0), &MINS);
        assert_eq!(fitted, MINS);
    }

    #[test]
    fn fit_replaces_widths_that_are_not_numbers_or_not_positive() {
        let prefs = widths(f32::NAN, f32::INFINITY, -4.0, 0.0);
        assert_eq!(fit(1200.0, &prefs, &MINS), ColumnWidths::default());
        assert_eq!(prefs.corrected(), ColumnWidths::default());
        let mins = widths(f32::NAN, -1.0, f32::INFINITY, 0.0);
        assert_eq!(
            fit(1200.0, &ColumnWidths::default(), &mins),
            ColumnWidths::default()
        );
    }

    #[test]
    fn a_drag_widens_and_narrows_its_column() {
        let fitted = ColumnWidths::default();
        assert_eq!(drag(Column::Name, &fitted, 40.0, 1200.0, &MINS), 252.0);
        assert_eq!(drag(Column::Name, &fitted, -40.0, 1200.0, &MINS), 172.0);
        assert_eq!(drag(Column::Vr, &fitted, 8.0, 1200.0, &MINS), 52.0);
        assert_eq!(drag(Column::Vm, &fitted, -8.0, 1200.0, &MINS), 36.0);
        assert_eq!(drag(Column::Length, &fitted, 30.0, 1200.0, &MINS), 102.0);
    }

    #[test]
    fn a_drag_stops_at_the_column_minimum() {
        let fitted = ColumnWidths::default();
        for column in Column::ALL {
            assert_eq!(
                drag(column, &fitted, -1000.0, 1200.0, &MINS),
                MINS.get(column),
                "{column:?}"
            );
        }
    }

    #[test]
    fn a_drag_stops_where_value_reaches_its_minimum() {
        let fitted = ColumnWidths::default();
        // 1200 − 160 (VR, VM, Length) − 40 = 1000 for *Tag · Name*.
        assert_eq!(drag(Column::Name, &fitted, 5000.0, 1200.0, &MINS), 1000.0);
        // 1200 − 212 − 44 − 72 − 40 = 832 for VM.
        assert_eq!(drag(Column::Vm, &fitted, 5000.0, 1200.0, &MINS), 832.0);
    }

    #[test]
    fn a_drag_of_one_column_changes_no_other() {
        let prefs = ColumnWidths::default();
        let fitted = fit(1200.0, &prefs, &MINS);
        let mut dragged = prefs;
        dragged.set(Column::Vr, drag(Column::Vr, &fitted, 24.0, 1200.0, &MINS));
        let after = fit(1200.0, &dragged, &MINS);
        assert_eq!(after, widths(212.0, 68.0, 44.0, 72.0));
    }

    /// The property behind "a drag stops there" and "never below their
    /// smallest widths": for every table width that holds *Tag · Name*'s
    /// minimum, the other columns and Value's minimum, whatever widths the
    /// user left, each column is at least its minimum, and Value at least
    /// its own; and a drag of any column keeps it so.
    #[test]
    fn the_columns_always_keep_their_minimums() {
        let stored = [f32::NAN, -1.0, 0.0, 10.0, 44.0, 72.0, 212.0, 400.0, 5000.0];
        for available in 0..=1600 {
            let available = available as f32;
            for &name in &stored {
                for &other in &stored {
                    let prefs = widths(name, other, 44.0, other);
                    let fitted = fit(available, &prefs, &MINS);
                    for column in Column::ALL {
                        assert!(
                            fitted.get(column) >= MINS.get(column),
                            "{prefs:?} at {available}: {fitted:?}"
                        );
                    }
                    let room = MINS.name + fitted.vr + fitted.vm + fitted.length + MIN_VALUE_WIDTH;
                    if available >= room {
                        assert!(
                            value(available, &fitted) >= MIN_VALUE_WIDTH,
                            "{prefs:?} at {available}: {fitted:?}"
                        );
                        for column in Column::ALL {
                            for dx in [-500.0, -8.0, 8.0, 500.0] {
                                let mut after = fitted;
                                after.set(column, drag(column, &fitted, dx, available, &MINS));
                                assert!(
                                    after.get(column) >= MINS.get(column),
                                    "{column:?} by {dx} from {fitted:?} at {available}"
                                );
                                assert!(
                                    value(available, &after) >= MIN_VALUE_WIDTH - 0.001,
                                    "{column:?} by {dx} from {fitted:?} at {available}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
