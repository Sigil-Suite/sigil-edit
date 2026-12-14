// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Choosing several rows of a list at once (Feature F16, decision 3): one
//! set of rules for every list that takes a multiple selection, kept apart
//! from any list or widget. The Graphics tab's structure list and the
//! beam's-eye view's legend use it (bug 1034), and so does the patient tree
//! (story 1044), through [`crate::tree::rows::TreeSelection`], which keeps
//! its rows by what they show as series open and close.
//!
//! The rows are counted from 0. The rules:
//!
//! - [`RowSelection::click`]: a plain click selects that row alone, and it
//!   becomes the anchor.
//! - [`RowSelection::shift_click`]: Shift + click selects the rows from the
//!   anchor to the row clicked, either way, in place of what was selected;
//!   the anchor stays, so another Shift + click moves the range's far end.
//!   With no anchor it is a plain click.
//! - [`RowSelection::ctrl_click`]: Ctrl + click adds the row, or removes it
//!   when it was selected, and keeps the rest; the row becomes the anchor,
//!   so a Shift + click after it ranges from there.
//!
//! Which key is Ctrl is the caller's to say: Cmd on macOS. The model knows
//! nothing of what the rows hold.

use std::collections::BTreeSet;

/// The rows selected of a list, its anchor and the row last clicked: see
/// the module's description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowSelection {
    /// How many rows the list has.
    len: usize,
    /// The rows selected, in order.
    selected: BTreeSet<usize>,
    /// Where a Shift + click's range starts.
    anchor: Option<usize>,
    /// The row last clicked.
    cursor: Option<usize>,
}

impl RowSelection {
    /// Nothing selected, of a list of `len` rows.
    pub fn new(len: usize) -> Self {
        RowSelection {
            len,
            ..Self::default()
        }
    }

    /// Rows `rows` selected of a list of `len` rows, the anchor at `anchor`
    /// and the row last clicked `cursor`: a list whose rows move, such as
    /// the patient tree's as series open and close, made again from what it
    /// holds before each click. Anything past the list is dropped, as
    /// [`Self::set_len`] drops it.
    pub fn from_rows(
        len: usize,
        rows: impl IntoIterator<Item = usize>,
        anchor: Option<usize>,
        cursor: Option<usize>,
    ) -> Self {
        let mut selection = RowSelection {
            len,
            selected: rows.into_iter().collect(),
            anchor,
            cursor,
        };
        selection.set_len(len);
        selection
    }

    /// How many rows the list has.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the list has no rows.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The list now has `len` rows: a row past them is no longer selected,
    /// and an anchor or cursor past them is dropped. Gives whether the
    /// selection changed.
    pub fn set_len(&mut self, len: usize) -> bool {
        let before = self.clone();
        self.len = len;
        self.selected.retain(|row| *row < len);
        self.anchor = self.anchor.filter(|row| *row < len);
        self.cursor = self.cursor.filter(|row| *row < len);
        before != *self
    }

    /// Selects nothing, and drops the anchor. Gives whether it changed.
    pub fn clear(&mut self) -> bool {
        let before = self.clone();
        *self = RowSelection::new(self.len);
        before != *self
    }

    /// Whether row `row` is selected.
    pub fn is_selected(&self, row: usize) -> bool {
        self.selected.contains(&row)
    }

    /// The rows selected, in order.
    pub fn rows(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    /// How many rows are selected.
    pub fn count(&self) -> usize {
        self.selected.len()
    }

    /// Where a Shift + click's range starts, if anywhere.
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// The row last clicked, if any.
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// A plain click on row `row`: it alone is selected, and is the anchor.
    /// A row past the list changes nothing. Gives whether the selection
    /// changed.
    pub fn click(&mut self, row: usize) -> bool {
        if row >= self.len {
            return false;
        }
        let before = self.clone();
        self.selected = BTreeSet::from([row]);
        self.anchor = Some(row);
        self.cursor = Some(row);
        before != *self
    }

    /// Shift + click on row `row`: the rows from the anchor to it, either
    /// way, are selected in place of what was; the anchor stays. With no
    /// anchor, a plain click. Gives whether the selection changed.
    pub fn shift_click(&mut self, row: usize) -> bool {
        if row >= self.len {
            return false;
        }
        let Some(anchor) = self.anchor else {
            return self.click(row);
        };
        let before = self.clone();
        self.selected = (anchor.min(row)..=anchor.max(row)).collect();
        self.cursor = Some(row);
        before != *self
    }

    /// Ctrl + click (Cmd + click on macOS) on row `row`: it is added, or
    /// removed when selected, the rest kept; it becomes the anchor. Gives
    /// whether the selection changed.
    pub fn ctrl_click(&mut self, row: usize) -> bool {
        if row >= self.len {
            return false;
        }
        if !self.selected.remove(&row) {
            self.selected.insert(row);
        }
        self.anchor = Some(row);
        self.cursor = Some(row);
        true
    }

    /// A click on row `row` with Shift held (`shift`) or Ctrl held
    /// (`ctrl`), as the list's widget reports it: Ctrl wins when both are.
    /// Gives whether the selection changed.
    pub fn click_with(&mut self, row: usize, shift: bool, ctrl: bool) -> bool {
        if ctrl {
            self.ctrl_click(row)
        } else if shift {
            self.shift_click(row)
        } else {
            self.click(row)
        }
    }

    /// The rows an action on row `row` acts on: the whole selection when
    /// `row` is in it, else `row` alone.
    pub fn acting_on(&self, row: usize) -> Vec<usize> {
        if self.is_selected(row) {
            self.rows()
        } else {
            vec![row]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_selects_one_row_and_anchors_there() {
        let mut selection = RowSelection::new(5);
        assert_eq!(selection.count(), 0);
        assert!(selection.click(2));
        assert_eq!(selection.rows(), [2]);
        assert_eq!(selection.anchor(), Some(2));
        assert_eq!(selection.cursor(), Some(2));
        assert!(!selection.click(2), "the same click again changes nothing");
        assert!(selection.click(4));
        assert_eq!(selection.rows(), [4], "in place of the other");
        assert!(!selection.click(5), "past the list");
        assert_eq!(selection.rows(), [4]);
    }

    #[test]
    fn a_shift_click_selects_the_range_from_the_anchor_either_way() {
        let mut selection = RowSelection::new(10);
        selection.click(3);
        assert!(selection.shift_click(6));
        assert_eq!(selection.rows(), [3, 4, 5, 6]);
        assert_eq!(selection.anchor(), Some(3), "the anchor stays");
        assert_eq!(selection.cursor(), Some(6));
        // Backwards from the same anchor: in place of the range before.
        assert!(selection.shift_click(1));
        assert_eq!(selection.rows(), [1, 2, 3]);
        // On the anchor itself: it alone.
        assert!(selection.shift_click(3));
        assert_eq!(selection.rows(), [3]);
        assert!(!selection.shift_click(10), "past the list");
    }

    #[test]
    fn a_shift_click_with_no_anchor_is_a_plain_click() {
        let mut selection = RowSelection::new(4);
        assert!(selection.shift_click(2));
        assert_eq!(selection.rows(), [2]);
        assert_eq!(selection.anchor(), Some(2));
    }

    #[test]
    fn a_ctrl_click_adds_or_removes_one_row_and_keeps_the_rest() {
        let mut selection = RowSelection::new(6);
        selection.click(1);
        assert!(selection.ctrl_click(4));
        assert_eq!(selection.rows(), [1, 4]);
        assert!(selection.ctrl_click(1));
        assert_eq!(selection.rows(), [4], "removed");
        assert_eq!(selection.anchor(), Some(1), "the row clicked anchors");
        assert!(selection.ctrl_click(1));
        assert_eq!(selection.rows(), [1, 4]);
        // Removing the last leaves nothing.
        selection.ctrl_click(1);
        selection.ctrl_click(4);
        assert_eq!(selection.count(), 0);
    }

    #[test]
    fn a_shift_click_after_a_ctrl_click_ranges_from_the_row_ctrl_clicked() {
        let mut selection = RowSelection::new(10);
        selection.click(0);
        selection.ctrl_click(5);
        assert_eq!(selection.rows(), [0, 5]);
        selection.shift_click(7);
        assert_eq!(selection.rows(), [5, 6, 7], "from the new anchor");
        // And backwards from it.
        selection.shift_click(3);
        assert_eq!(selection.rows(), [3, 4, 5]);
        // A Ctrl + click that removed its row still anchors there.
        selection.ctrl_click(4);
        assert_eq!(selection.rows(), [3, 5]);
        selection.shift_click(6);
        assert_eq!(selection.rows(), [4, 5, 6]);
    }

    #[test]
    fn modifiers_choose_the_rule_ctrl_first() {
        let mut selection = RowSelection::new(8);
        selection.click_with(2, false, false);
        selection.click_with(4, true, false);
        assert_eq!(selection.rows(), [2, 3, 4]);
        selection.click_with(7, true, true);
        assert_eq!(selection.rows(), [2, 3, 4, 7], "Ctrl wins");
        selection.click_with(1, false, false);
        assert_eq!(selection.rows(), [1]);
    }

    #[test]
    fn an_action_on_a_selected_row_acts_on_the_whole_selection() {
        let mut selection = RowSelection::new(6);
        selection.click(1);
        selection.shift_click(3);
        assert_eq!(selection.acting_on(2), [1, 2, 3]);
        assert_eq!(selection.acting_on(5), [5], "a row outside it alone");
    }

    #[test]
    fn a_selection_made_again_from_its_rows_clicks_as_the_one_it_was() {
        let mut kept = RowSelection::new(8);
        kept.click(2);
        kept.ctrl_click(5);
        let mut made = RowSelection::from_rows(8, kept.rows(), kept.anchor(), kept.cursor());
        assert_eq!(made, kept);
        kept.shift_click(7);
        made.shift_click(7);
        assert_eq!(made.rows(), [5, 6, 7]);
        assert_eq!(made, kept);
        // Rows past the list are dropped.
        let short = RowSelection::from_rows(3, [1, 4], Some(4), Some(1));
        assert_eq!(short.rows(), [1]);
        assert_eq!((short.anchor(), short.cursor()), (None, Some(1)));
    }

    #[test]
    fn a_shorter_list_drops_the_rows_past_it() {
        let mut selection = RowSelection::new(6);
        selection.click(1);
        selection.shift_click(5);
        assert!(selection.set_len(3));
        assert_eq!(selection.rows(), [1, 2]);
        assert_eq!(selection.anchor(), Some(1));
        assert_eq!(selection.cursor(), None, "row 5 is gone");
        assert!(!selection.set_len(3));
        assert!(selection.clear());
        assert_eq!(selection.count(), 0);
        assert_eq!(selection.anchor(), None);
        assert_eq!(selection.len(), 3);
        assert!(!selection.clear());
        assert!(RowSelection::new(0).is_empty());
    }
}
