// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The *Add missing attributes* panel (requirement 4.7; Editing page),
//! opened by Edit › Add Missing Attributes…: what it shows and what the user
//! asks it to add.
//!
//! [`AddMissingState`] holds the [`MissingList`] of the place the selection
//! is ([`Workspace::missing_attributes`](sigiledit_model::Workspace::missing_attributes)),
//! and for each row whether it is ticked and the value typed, checked as an
//! in-place edit checks it. [`AddMissingState::chosen`] gives the ticked
//! rows to the session, which adds them as one command;
//! [`AddMissingState::sync`] gives it all to the window. Nothing here
//! changes a file.
//!
//! - Every row starts ticked, and the primary button names how many are:
//!   *Add 3 attributes*. It is disabled when none is, and while a ticked
//!   row's value cannot be stored, whose reason the row shows.
//! - A sequence row, and one whose VR has no text form, has no value field:
//!   it is added empty, a sequence with no items.
//! - A ticked Type 1 row left empty says *Type 1: needs a value*; it can
//!   still be added empty.
//! - When nothing is missing the panel says so and offers only *Close*.

use slint::{Model, ModelRc, VecModel};

use sigiledit_model::validate::{self, Validity};
use sigiledit_model::{MissingAttribute, MissingChoice, MissingList, RequiredType};

use crate::ui::{AddMissingRow, AppWindow};

/// The note of a ticked Type 1 row left empty.
pub const NEEDS_A_VALUE: &str = "Type 1: needs a value";

/// One row of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    ticked: bool,
    value: String,
    /// What [`validate::check`] says of `value`; `None` while it is empty.
    validity: Option<Validity>,
}

/// The panel's state: see the module documentation.
#[derive(Clone, Debug, Default)]
pub struct AddMissingState {
    list: Option<MissingList>,
    rows: Vec<Row>,
    error: String,
}

impl AddMissingState {
    /// Nothing open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the panel on `list`: every row ticked, no value typed.
    pub fn open(&mut self, list: MissingList) {
        let rows = list
            .attributes
            .iter()
            .map(|_| Row {
                ticked: true,
                value: String::new(),
                validity: None,
            })
            .collect();
        *self = AddMissingState {
            list: Some(list),
            rows,
            error: String::new(),
        };
    }

    /// The list the panel shows.
    pub fn list(&self) -> Option<&MissingList> {
        self.list.as_ref()
    }

    fn attribute(&self, index: usize) -> Option<&MissingAttribute> {
        self.list.as_ref()?.attributes.get(index)
    }

    /// Ticks or unticks row `index`.
    pub fn set_ticked(&mut self, index: i32, ticked: bool) {
        if let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|i| self.rows.get_mut(i))
        {
            row.ticked = ticked;
            self.error.clear();
        }
    }

    /// Row `index`'s value field now holds `text`: checked against the
    /// attribute's VR and VM, and the file's character set, as an in-place
    /// edit checks it. A row with no value field keeps none.
    pub fn set_value(&mut self, index: i32, text: &str) {
        let Some(index) = usize::try_from(index).ok() else {
            return;
        };
        let (Some(list), Some(row)) = (&self.list, self.rows.get_mut(index)) else {
            return;
        };
        let attribute = &list.attributes[index];
        if !attribute.takes_value {
            return;
        }
        row.value = text.to_owned();
        row.validity = (!text.is_empty())
            .then(|| validate::check(&attribute.vr, &attribute.vm, &list.target.charset, text));
        self.error.clear();
    }

    /// The ticked rows, with their values, in the list's order.
    pub fn chosen(&self) -> Vec<MissingChoice> {
        let Some(list) = &self.list else {
            return Vec::new();
        };
        list.attributes
            .iter()
            .zip(&self.rows)
            .filter(|(_, row)| row.ticked)
            .map(|(attribute, row)| MissingChoice {
                tag: attribute.tag,
                value: row.value.clone(),
            })
            .collect()
    }

    fn ticked(&self) -> usize {
        self.rows.iter().filter(|row| row.ticked).count()
    }

    /// The primary button's text: *Add 1 attribute*, *Add 3 attributes*.
    pub fn primary_text(&self) -> String {
        match self.ticked() {
            1 => "Add 1 attribute".to_owned(),
            n => format!("Add {n} attributes"),
        }
    }

    /// Why row `index`'s value cannot be stored; `None` when it can, or is
    /// empty.
    pub fn blocked_reason(&self, index: usize) -> Option<&str> {
        match self.rows.get(index)?.validity.as_ref()? {
            Validity::Blocked(blocked) => Some(&blocked.reason),
            Validity::Valid(_) => None,
        }
    }

    /// Whether the primary button adds: a row is ticked, and no ticked
    /// row's value is blocked.
    pub fn can_add(&self) -> bool {
        self.ticked() > 0
            && self
                .rows
                .iter()
                .enumerate()
                .all(|(index, row)| !row.ticked || self.blocked_reason(index).is_none())
    }

    /// Whether nothing is missing at the place: the panel says so and
    /// offers only *Close*.
    pub fn nothing_missing(&self) -> bool {
        self.list
            .as_ref()
            .is_some_and(|list| list.attributes.is_empty())
    }

    /// The add was refused, for `reason`: the panel stays open and says so.
    pub fn refuse(&mut self, reason: String) {
        self.error = reason;
    }

    /// Why the last add was refused; empty when it was not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Row `index` as the panel draws it.
    fn row(&self, index: usize) -> Option<AddMissingRow> {
        let attribute = self.attribute(index)?;
        let row = self.rows.get(index)?;
        let error = self.blocked_reason(index).unwrap_or_default().to_owned();
        let note = if error.is_empty()
            && row.ticked
            && row.value.is_empty()
            && attribute.required == RequiredType::One
            && attribute.takes_value
        {
            NEEDS_A_VALUE
        } else {
            ""
        };
        Some(AddMissingRow {
            tag: attribute.tag_text.clone().into(),
            name: attribute.name.clone().into(),
            reason: attribute.required.reason().into(),
            note: note.into(),
            error: error.into(),
            takes_value: attribute.takes_value,
            value: row.value.clone().into(),
            ticked: row.ticked,
        })
    }

    /// Gives the panel's texts, rows and buttons to the window. Rows are
    /// changed in place when the list is the same, so a value field being
    /// typed in keeps its focus.
    pub fn sync(&self, window: &AppWindow) {
        window.set_add_missing_modules_text(
            self.list
                .as_ref()
                .map(MissingList::modules_text)
                .unwrap_or_default()
                .into(),
        );
        let rows: Vec<AddMissingRow> = (0..self.rows.len())
            .filter_map(|index| self.row(index))
            .collect();
        let model = window.get_add_missing_rows();
        let same_rows = model.row_count() == rows.len()
            && rows
                .iter()
                .enumerate()
                .all(|(i, row)| model.row_data(i).is_some_and(|old| old.tag == row.tag));
        if same_rows {
            for (index, row) in rows.into_iter().enumerate() {
                if model.row_data(index).as_ref() != Some(&row) {
                    model.set_row_data(index, row);
                }
            }
        } else {
            window.set_add_missing_rows(ModelRc::new(VecModel::from(rows)));
        }
        window.set_add_missing_primary_text(self.primary_text().into());
        window.set_add_missing_can_confirm(self.can_add());
        window.set_add_missing_nothing(self.nothing_missing());
        window.set_add_missing_error(self.error.clone().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SessionDir;
    use sigiledit_model::{FileId, StdFs, Workspace};

    const RT_PLAN_DATE: u32 = 0x300A_0006;

    /// The small session opened from `dir`, and its plan's id.
    fn opened(dir: &SessionDir) -> (Workspace, FileId) {
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &StdFs);
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name().starts_with("rtplan"))
            .unwrap()
            .id;
        (workspace, plan)
    }

    /// The panel on the plan's top level, with Patient's Birth Date and Sex
    /// and RT Plan Date deleted first (the design's three rows), so at least
    /// three rows are listed.
    fn state(workspace: &mut Workspace, file: FileId) -> AddMissingState {
        let edits = [0x0010_0030, 0x0010_0040, RT_PLAN_DATE]
            .into_iter()
            .filter(|&tag| workspace.get(file).unwrap().file.body.get(tag).is_some())
            .map(|tag| {
                sigiledit_model::Edit::delete_element(file, sigiledit_model::ElementPath::top(tag))
            })
            .collect();
        workspace
            .apply(
                sigiledit_model::CommandKind::DeleteElement,
                edits,
                sigiledit_model::Source::User,
            )
            .unwrap();
        let target = workspace.add_target(file, None).unwrap();
        let mut state = AddMissingState::new();
        state.open(workspace.missing_attributes(&target).unwrap());
        state
    }

    fn index_of(state: &AddMissingState, tag: u32) -> i32 {
        state
            .list()
            .unwrap()
            .attributes
            .iter()
            .position(|a| a.tag == tag)
            .unwrap() as i32
    }

    // @req-4.7 @unit: every row starts ticked; the primary button counts
    // the ticked ones and is disabled at zero.
    #[test]
    fn every_row_starts_ticked_and_the_button_counts_them() {
        let dir = SessionDir::new("missing-ticked");
        let (mut workspace, plan) = opened(&dir);
        let mut state = state(&mut workspace, plan);
        let count = state.list().unwrap().attributes.len();
        assert!(count >= 3, "{:?}", state.list());
        assert!(!state.nothing_missing());
        assert_eq!(state.chosen().len(), count);
        assert_eq!(state.primary_text(), format!("Add {count} attributes"));
        assert!(state.can_add());
        for index in 0..count as i32 {
            state.set_ticked(index, false);
        }
        assert_eq!(state.primary_text(), "Add 0 attributes");
        assert!(!state.can_add());
        assert!(state.chosen().is_empty());
        state.set_ticked(index_of(&state, RT_PLAN_DATE), true);
        assert_eq!(state.primary_text(), "Add 1 attribute");
        assert!(state.can_add());
        assert_eq!(state.chosen(), [MissingChoice::empty(RT_PLAN_DATE)]);
        // Out of range changes nothing.
        state.set_ticked(-1, true);
        state.set_ticked(10_000, true);
        assert_eq!(state.chosen().len(), 1);
    }

    // @req-4.7 @unit: a value that cannot be stored disables the add while
    // its row is ticked, and shows why.
    #[test]
    fn a_blocked_value_disables_the_add_while_its_row_is_ticked() {
        let dir = SessionDir::new("missing-blocked");
        let (mut workspace, plan) = opened(&dir);
        let mut state = state(&mut workspace, plan);
        let date = index_of(&state, RT_PLAN_DATE);
        state.set_value(date, "tomorrow");
        let reason = state.blocked_reason(date as usize).unwrap().to_owned();
        assert!(reason.starts_with("Can't be stored as DA"), "{reason}");
        assert!(!state.can_add());
        assert_eq!(state.row(date as usize).unwrap().error, reason.as_str());
        state.set_ticked(date, false);
        assert!(state.can_add());
        state.set_ticked(date, true);
        state.set_value(date, "20260102");
        assert!(state.can_add());
        assert!(state.chosen().contains(&MissingChoice {
            tag: RT_PLAN_DATE,
            value: "20260102".to_owned()
        }));
        // A refusal is shown until the next change.
        state.refuse("refused".to_owned());
        assert_eq!(state.error(), "refused");
        state.set_value(date, "");
        assert_eq!(state.error(), "");
    }

    // @req-4.7 @unit: a Type 1 row left empty notes it; a sequence row
    // takes no value.
    #[test]
    fn an_empty_type_1_row_is_noted_and_a_sequence_row_takes_no_value() {
        let dir = SessionDir::new("missing-type-1");
        let (mut workspace, plan) = opened(&dir);
        let mut state = state(&mut workspace, plan);
        let list = state.list().unwrap().clone();
        let date = index_of(&state, RT_PLAN_DATE) as usize;
        assert_eq!(state.row(date).unwrap().note, "");
        assert_eq!(state.row(date).unwrap().reason, "DICOM Type 2");
        if let Some(one) = list
            .attributes
            .iter()
            .position(|a| a.required == RequiredType::One && a.takes_value)
        {
            assert_eq!(state.row(one).unwrap().note, NEEDS_A_VALUE);
            state.set_value(one as i32, "1");
            assert_eq!(state.row(one).unwrap().note, "");
        }
        let mut sequence = list.clone();
        sequence.attributes = vec![MissingAttribute {
            tag: 0x300A_0111,
            tag_text: "(300A,0111)".to_owned(),
            name: "Control Point Sequence".to_owned(),
            vr: "SQ".to_owned(),
            vm: "1".to_owned(),
            required: RequiredType::One,
            takes_value: false,
        }];
        state.open(sequence);
        state.set_value(0, "x");
        assert_eq!(state.chosen(), [MissingChoice::empty(0x300A_0111)]);
        let row = state.row(0).unwrap();
        assert!(!row.takes_value);
        assert_eq!(row.note, "");
    }

    // @req-4.7 @unit: nothing missing.
    #[test]
    fn a_list_with_nothing_missing_says_so() {
        let dir = SessionDir::new("missing-nothing");
        let (mut workspace, plan) = opened(&dir);
        let mut list = state(&mut workspace, plan).list().unwrap().clone();
        list.attributes.clear();
        list.modules.clear();
        let mut state = AddMissingState::new();
        assert!(!state.nothing_missing());
        state.open(list);
        assert!(state.nothing_missing());
        assert!(!state.can_add());
        assert_eq!(state.list().unwrap().modules_text(), "");
    }
}
